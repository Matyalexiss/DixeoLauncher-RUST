use futures_util::StreamExt;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const REQUIRED_JAVA_MAJOR: u32 = 21;
pub const JAVA_21_JRE_URL: &str =
    "https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.6%2B7/OpenJDK21U-jre_x64_windows_hotspot_21.0.6_7.zip";

pub fn resolve_java_executable(instance_dir: &Path) -> PathBuf {
    instance_dir.join("runtime").join("bin").join("javaw.exe")
}

pub fn resolve_console_java_executable(instance_dir: &Path) -> PathBuf {
    instance_dir.join("runtime").join("bin").join("java.exe")
}

pub fn is_runtime_installed(instance_dir: &Path) -> bool {
    let runtime_dir = instance_dir.join("runtime");
    let javaw = resolve_java_executable(instance_dir);
    let java = resolve_console_java_executable(instance_dir);

    if !javaw.is_file() || !java.is_file() {
        return false;
    }

    if read_release_major_version(&runtime_dir) != Some(REQUIRED_JAVA_MAJOR) {
        return false;
    }

    detect_executable_major_version(&java) == Some(REQUIRED_JAVA_MAJOR)
}

pub fn resolve_any_valid_java21(instance_dir: &Path) -> Option<PathBuf> {
    if is_runtime_installed(instance_dir) {
        return Some(resolve_java_executable(instance_dir));
    }
    find_system_java21()
}

pub fn find_system_java21() -> Option<PathBuf> {
    let mut candidate_roots: Vec<PathBuf> = Vec::new();

    if let Ok(java_home) = std::env::var("JAVA_HOME") {
        if !java_home.trim().is_empty() {
            candidate_roots.push(PathBuf::from(java_home.trim()));
        }
    }

    let program_files = std::env::var("ProgramFiles")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| r"C:\Program Files".to_string());
    let pf = PathBuf::from(&program_files);

    let mut vendor_bases = vec![
        pf.join("Java"),
        pf.join("Eclipse Adoptium"),
        pf.join("Adoptium"),
        pf.join("Zulu"),
        pf.join("Microsoft"),
        pf.join("BellSoft"),
        pf.join("Amazon Corretto"),
    ];

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        if !local_app_data.trim().is_empty() {
            vendor_bases.push(
                PathBuf::from(local_app_data)
                    .join("Programs")
                    .join("Eclipse Adoptium"),
            );
        }
    }

    for base in vendor_bases {
        if let Ok(entries) = fs::read_dir(&base) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    candidate_roots.push(path);
                }
            }
        }
    }

    for root in candidate_roots {
        let javaw = root.join("bin").join("javaw.exe");
        let java = root.join("bin").join("java.exe");
        if javaw.is_file()
            && java.is_file()
            && detect_executable_major_version(&java) == Some(REQUIRED_JAVA_MAJOR)
        {
            return Some(javaw);
        }
    }

    None
}

pub async fn ensure_java_runtime<F>(instance_dir: &Path, mut progress: F) -> Result<PathBuf, String>
where
    F: FnMut(f64, String) + Send,
{
    let javaw = resolve_java_executable(instance_dir);
    if is_runtime_installed(instance_dir) {
        progress(1.0, "Java 21 verificado.".to_string());
        return Ok(javaw);
    }

    fs::create_dir_all(instance_dir)
        .map_err(|e| format!("No se pudo crear la carpeta de instancia: {e}"))?;

    let runtime_dir = instance_dir.join("runtime");
    if runtime_dir.exists() {
        progress(-1.0, "Limpiando runtime anterior...".to_string());
        let _ = fs::remove_dir_all(&runtime_dir);
    }

    let temp_zip = instance_dir.join("java21_runtime.zip");
    let download_result = download_with_progress(JAVA_21_JRE_URL, &temp_zip, &mut progress).await;

    let result = match download_result {
        Ok(()) => {
            progress(-1.0, "Instalando Java 21...".to_string());
            let zip_clone = temp_zip.clone();
            let runtime_clone = runtime_dir.clone();
            let extract_res = tokio::task::spawn_blocking(move || {
                extract_zip(&zip_clone, &runtime_clone)?;
                flatten_nested_jdk_folder(&runtime_clone)?;
                Ok::<(), String>(())
            })
            .await
            .map_err(|e| format!("Error extrayendo Java 21: {e}"))?;

            match extract_res {
                Ok(()) if is_runtime_installed(instance_dir) => {
                    progress(1.0, "Java 21 instalado correctamente.".to_string());
                    Ok(javaw)
                }
                Ok(()) => Err("La verificación de Java 21 falló tras instalar runtime/bin/javaw.exe.".to_string()),
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    };

    let _ = fs::remove_file(&temp_zip);

    match result {
        Ok(p) => Ok(p),
        Err(err) => {
            if let Some(sys_java) = find_system_java21() {
                progress(1.0, "Usando Java 21 detectado en el sistema.".to_string());
                Ok(sys_java)
            } else {
                Err(err)
            }
        }
    }
}

async fn download_with_progress<F>(url: &str, target: &Path, progress: &mut F) -> Result<(), String>
where
    F: FnMut(f64, String) + Send,
{
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .map_err(|e| format!("Error creando cliente HTTP: {e}"))?;

    progress(0.0, "Descargando Java 21 Interno... 0%".to_string());

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Error descargando Java 21: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {} al descargar Java 21", resp.status().as_u16()));
    }

    let total_bytes = resp.content_length().unwrap_or(0);
    let mut file =
        File::create(target).map_err(|e| format!("Error creando archivo temporal: {e}"))?;
    let mut downloaded: u64 = 0;
    let mut last_percent: i32 = -1;
    let start = Instant::now();

    let mut stream = resp.bytes_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|e| format!("Error leyendo descarga de Java 21: {e}"))?;
        file.write_all(&chunk)
            .map_err(|e| format!("Error escribiendo Java 21: {e}"))?;
        downloaded += chunk.len() as u64;

        if total_bytes > 0 {
            let pct = ((downloaded * 100) / total_bytes).min(100) as i32;
            if pct != last_percent {
                last_percent = pct;
                let elapsed = start.elapsed().as_secs_f64().max(0.25);
                let speed_mb = (downloaded as f64 / (1024.0 * 1024.0)) / elapsed;
                progress(
                    pct as f64 / 100.0,
                    format!("Descargando Java 21 Interno... {pct}% · {speed_mb:.1} MB/s"),
                );
            }
        }
    }

    file.flush()
        .map_err(|e| format!("Error finalizando Java 21: {e}"))?;
    Ok(())
}

fn extract_zip(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("Error creando runtime/: {e}"))?;
    let file = File::open(zip_path).map_err(|e| format!("Error abriendo zip: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("Zip inválido: {e}"))?;

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Error leyendo entrada zip: {e}"))?;
        let Some(rel_path) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let out_path = dest_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Error creando carpeta: {e}"))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Error creando carpeta padre: {e}"))?;
            }
            let mut out_file =
                File::create(&out_path).map_err(|e| format!("Error creando archivo: {e}"))?;
            io::copy(&mut entry, &mut out_file)
                .map_err(|e| format!("Error extrayendo archivo: {e}"))?;
        }
    }
    Ok(())
}

fn flatten_nested_jdk_folder(runtime_dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(runtime_dir).map_err(|e| format!("Error listando runtime/: {e}"))?;
    let mut nested: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with("jdk-21") {
                    nested = Some(path);
                    break;
                }
            }
        }
    }

    let Some(nested_dir) = nested else {
        return Ok(());
    };

    for entry in fs::read_dir(&nested_dir).map_err(|e| format!("Error leyendo jdk-21: {e}"))?.flatten() {
        let src = entry.path();
        let dest = runtime_dir.join(entry.file_name());
        if dest.exists() {
            if dest.is_dir() {
                let _ = fs::remove_dir_all(&dest);
            } else {
                let _ = fs::remove_file(&dest);
            }
        }
        fs::rename(&src, &dest).map_err(|e| format!("Error moviendo runtime: {e}"))?;
    }
    let _ = fs::remove_dir_all(&nested_dir);
    Ok(())
}

fn read_release_major_version(runtime_dir: &Path) -> Option<u32> {
    let release_file = runtime_dir.join("release");
    let content = fs::read_to_string(release_file).ok()?;
    for line in content.lines() {
        if let Some(val) = line.strip_prefix("JAVA_VERSION=") {
            let cleaned = val.trim().trim_matches('"');
            return parse_major_version(cleaned);
        }
    }
    None
}

fn detect_executable_major_version(java_exe: &Path) -> Option<u32> {
    let mut cmd = Command::new(java_exe);
    cmd.arg("-version");
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let first_quote = combined.find('"')?;
    let rest = &combined[first_quote + 1..];
    let second_quote = rest.find('"')?;
    parse_major_version(&rest[..second_quote])
}

fn parse_major_version(version_str: &str) -> Option<u32> {
    let cleaned = version_str.trim();
    if cleaned.is_empty() {
        return None;
    }
    let parts: Vec<&str> = cleaned.split('.').collect();
    let first: u32 = parts.first()?.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()?;
    if first == 1 {
        let second: u32 = parts.get(1)?.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()?;
        Some(second)
    } else {
        Some(first)
    }
}
