use crate::models::{DEFAULT_FABRIC_LOADER_VERSION, FABRIC_MAIN_CLASS, MINECRAFT_VERSION};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const VERSION_MANIFEST_V2_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const PREFERRED_VERSION_ID: &str = "Escondidas";
const LIBRARIES_URL_PREFIX: &str = "https://libraries.minecraft.net/";
const FABRIC_MAVEN_PREFIX: &str = "https://maven.fabricmc.net/";
const MAVEN_CENTRAL_PREFIX: &str = "https://repo1.maven.org/maven2/";
const PARALLEL_THREADS: usize = 12;

#[derive(Clone)]
struct LibTask {
    url: String,
    target_path: PathBuf,
}

pub async fn sync_libraries<F>(instance_dir: &Path, progress: F) -> Result<u32, String>
where
    F: Fn(f64, String) + Send + Sync + 'static,
{
    let progress = Arc::new(progress);
    let versions_dir = instance_dir.join("versions");
    let libraries_dir = instance_dir.join("libraries");
    fs::create_dir_all(&versions_dir).map_err(|e| format!("Error creando versions/: {e}"))?;
    fs::create_dir_all(&libraries_dir).map_err(|e| format!("Error creando libraries/: {e}"))?;

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .map_err(|e| format!("Error creando cliente HTTP: {e}"))?;

    progress(0.05, format!("Verificando Minecraft {MINECRAFT_VERSION}..."));
    let vanilla_json = ensure_vanilla_version_json(&client, &versions_dir).await?;
    let vanilla_text = fs::read_to_string(&vanilla_json)
        .map_err(|e| format!("Error leyendo {MINECRAFT_VERSION}.json: {e}"))?;
    let vanilla_root: Value = serde_json::from_str(&vanilla_text)
        .map_err(|e| format!("JSON inválido en {MINECRAFT_VERSION}.json: {e}"))?;

    let mut downloaded_count = 0u32;
    if ensure_vanilla_client_jar(&client, &versions_dir, &vanilla_root).await? {
        downloaded_count += 1;
    }

    progress(0.15, format!("Verificando Fabric Loader {MINECRAFT_VERSION}..."));
    let fabric_json = ensure_fabric_version_json(&client, &versions_dir).await?;
    let fabric_text = fs::read_to_string(&fabric_json)
        .map_err(|e| format!("Error leyendo Fabric JSON: {e}"))?;
    let fabric_root: Value = serde_json::from_str(&fabric_text)
        .map_err(|e| format!("JSON inválido en Fabric profile: {e}"))?;

    let mut missing: HashMap<PathBuf, LibTask> = HashMap::new();
    if let Some(libs) = vanilla_root.get("libraries").and_then(|v| v.as_array()) {
        collect_missing_libraries(libs, &libraries_dir, LIBRARIES_URL_PREFIX, &mut missing);
    }
    if let Some(libs) = fabric_root.get("libraries").and_then(|v| v.as_array()) {
        collect_missing_libraries(libs, &libraries_dir, FABRIC_MAVEN_PREFIX, &mut missing);
    }

    if missing.is_empty() {
        progress(1.0, "Librerías 1.21.4 + Fabric verificadas.".to_string());
        return Ok(downloaded_count);
    }

    let tasks: Vec<LibTask> = missing.into_values().collect();
    let total = tasks.len();
    let completed = Arc::new(AtomicUsize::new(0));
    let downloaded = Arc::new(AtomicU32::new(downloaded_count));
    let first_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

    stream::iter(tasks)
        .for_each_concurrent(PARALLEL_THREADS, |task| {
            let client = client.clone();
            let completed = Arc::clone(&completed);
            let downloaded = Arc::clone(&downloaded);
            let first_err = Arc::clone(&first_err);
            let progress = Arc::clone(&progress);
            async move {
                if first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                    return;
                }
                match download_with_fallback(&client, &task.url, &task.target_path).await {
                    Ok(()) => {
                        downloaded.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        if let Ok(mut g) = first_err.lock() {
                            if g.is_none() {
                                *g = Some(e);
                            }
                        }
                    }
                }
                let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
                let pct = 0.20 + (0.80 * current as f64 / total as f64);
                progress(pct, format!("Descargando librerías [{current}/{total}]"));
            }
        })
        .await;

    if let Some(err) = first_err.lock().ok().and_then(|mut g| g.take()) {
        return Err(err);
    }

    progress(1.0, "Librerías 1.21.4 + Fabric instaladas.".to_string());
    Ok(downloaded.load(Ordering::Relaxed))
}

async fn ensure_vanilla_version_json(
    client: &reqwest::Client,
    versions_dir: &Path,
) -> Result<PathBuf, String> {
    let vanilla_dir = versions_dir.join(MINECRAFT_VERSION);
    let vanilla_json = vanilla_dir.join(format!("{MINECRAFT_VERSION}.json"));
    if is_valid_json_file(&vanilla_json) {
        return Ok(vanilla_json);
    }

    fs::create_dir_all(&vanilla_dir).map_err(|e| format!("Error creando carpeta 1.21.4: {e}"))?;
    let manifest_text = fetch_string_with_retry(client, VERSION_MANIFEST_V2_URL).await?;
    let manifest: Value = serde_json::from_str(&manifest_text)
        .map_err(|e| format!("Error parseando version_manifest_v2: {e}"))?;

    let version_url = manifest
        .get("versions")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter().find_map(|el| {
                if el.get("id").and_then(|v| v.as_str()) == Some(MINECRAFT_VERSION) {
                    el.get("url").and_then(|u| u.as_str()).map(|s| s.to_string())
                } else {
                    None
                }
            })
        })
        .ok_or_else(|| {
            format!("No se encontró Minecraft {MINECRAFT_VERSION} en piston-meta.mojang.com")
        })?;

    download_file_atomic(client, &version_url, &vanilla_json).await?;
    Ok(vanilla_json)
}

async fn ensure_vanilla_client_jar(
    client: &reqwest::Client,
    versions_dir: &Path,
    vanilla_root: &Value,
) -> Result<bool, String> {
    let jar_path = versions_dir
        .join(MINECRAFT_VERSION)
        .join(format!("{MINECRAFT_VERSION}.jar"));
    if is_valid_non_empty_file(&jar_path) {
        return Ok(false);
    }
    let client_url = vanilla_root
        .get("downloads")
        .and_then(|d| d.get("client"))
        .and_then(|c| c.get("url"))
        .and_then(|u| u.as_str())
        .ok_or_else(|| "1.21.4.json no contiene downloads.client.url".to_string())?;
    download_file_atomic(client, client_url, &jar_path).await?;
    Ok(true)
}

async fn ensure_fabric_version_json(
    client: &reqwest::Client,
    versions_dir: &Path,
) -> Result<PathBuf, String> {
    let preferred_dir = versions_dir.join(PREFERRED_VERSION_ID);
    let preferred_json = preferred_dir.join(format!("{PREFERRED_VERSION_ID}.json"));
    if is_valid_json_file(&preferred_json) {
        if let Ok(content) = fs::read_to_string(&preferred_json) {
            if content.contains(FABRIC_MAIN_CLASS) {
                return Ok(preferred_json);
            }
        }
    }

    if let Ok(entries) = fs::read_dir(versions_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let candidate = p.join(format!("{name}.json"));
                    if is_valid_json_file(&candidate) {
                        if let Ok(content) = fs::read_to_string(&candidate) {
                            if content.contains(FABRIC_MAIN_CLASS) {
                                return Ok(candidate);
                            }
                        }
                    }
                }
            }
        }
    }

    fs::create_dir_all(&preferred_dir)
        .map_err(|e| format!("Error creando carpeta Fabric: {e}"))?;
    let profile_url = format!(
        "https://meta.fabricmc.net/v2/versions/loader/{MINECRAFT_VERSION}/{DEFAULT_FABRIC_LOADER_VERSION}/profile/json"
    );
    download_file_atomic(client, &profile_url, &preferred_json).await?;
    Ok(preferred_json)
}

fn collect_missing_libraries(
    libs: &[Value],
    libraries_dir: &Path,
    default_repo_url: &str,
    missing: &mut HashMap<PathBuf, LibTask>,
) {
    for lib_obj in libs {
        if !is_allowed_on_windows_x64(lib_obj) {
            continue;
        }
        let coords = lib_obj.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let mut target_file: Option<PathBuf> = None;
        let mut url: Option<String> = None;

        if let Some(artifact) = lib_obj
            .get("downloads")
            .and_then(|d| d.get("artifact"))
            .and_then(|a| a.as_object())
        {
            if let Some(u) = artifact.get("url").and_then(|v| v.as_str()) {
                if !u.is_empty() {
                    url = Some(u.to_string());
                }
            }
            if let Some(rel) = artifact.get("path").and_then(|v| v.as_str()) {
                if !rel.is_empty() {
                    let normalized = rel.replace('\\', "/");
                    let candidate = libraries_dir.join(normalized);
                    target_file = Some(candidate);
                }
            }
        }

        if target_file.is_none() && !coords.is_empty() {
            if let Some(rel) = resolve_maven_relative_path(coords) {
                target_file = Some(libraries_dir.join(&rel));
                if url.is_none() {
                    let mut base = lib_obj
                        .get("url")
                        .and_then(|v| v.as_str())
                        .unwrap_or(default_repo_url)
                        .to_string();
                    if !base.ends_with('/') {
                        base.push('/');
                    }
                    url = Some(format!("{base}{rel}"));
                }
            }
        }

        if let (Some(target), Some(u)) = (target_file, url) {
            if !u.is_empty() && !is_valid_non_empty_file(&target) {
                missing.entry(target.clone()).or_insert(LibTask {
                    url: u,
                    target_path: target,
                });
            }
        }
    }
}

pub fn is_allowed_on_windows_x64(lib_obj: &Value) -> bool {
    let coords = lib_obj
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if coords.ends_with(":natives-windows-arm64") || coords.ends_with(":natives-windows-x86") {
        return false;
    }

    let Some(rules) = lib_obj.get("rules").and_then(|r| r.as_array()) else {
        return true;
    };

    let mut allowed = false;
    for rule in rules {
        let action = rule
            .get("action")
            .and_then(|a| a.as_str())
            .unwrap_or("allow");
        let mut matches_os = true;
        if let Some(os) = rule.get("os").and_then(|o| o.as_object()) {
            if let Some(name) = os.get("name").and_then(|n| n.as_str()) {
                matches_os = name.eq_ignore_ascii_case("windows");
            }
            if matches_os {
                if let Some(arch) = os.get("arch").and_then(|a| a.as_str()) {
                    let a = arch.to_ascii_lowercase();
                    matches_os = a == "x64" || a == "x86_64" || a == "amd64";
                }
            }
        }
        if matches_os {
            allowed = action.eq_ignore_ascii_case("allow");
        }
    }
    allowed
}

pub fn resolve_maven_relative_path(coords: &str) -> Option<String> {
    let parts: Vec<&str> = coords.split(':').collect();
    if parts.len() < 3 {
        return None;
    }
    let group_path = parts[0].replace('.', "/");
    let artifact = parts[1];
    let mut version = parts[2];
    let mut classifier = parts.get(3).copied().unwrap_or("");
    let mut ext = "jar";

    if let Some(idx) = version.find('@') {
        ext = &version[idx + 1..];
        version = &version[..idx];
    }
    if !classifier.is_empty() {
        if let Some(idx) = classifier.find('@') {
            ext = &classifier[idx + 1..];
            classifier = &classifier[..idx];
        }
    }

    let jar_name = if classifier.is_empty() {
        format!("{artifact}-{version}.{ext}")
    } else {
        format!("{artifact}-{version}-{classifier}.{ext}")
    };
    Some(format!("{group_path}/{artifact}/{version}/{jar_name}"))
}

async fn download_with_fallback(
    client: &reqwest::Client,
    url: &str,
    target: &Path,
) -> Result<(), String> {
    match download_file_atomic(client, url, target).await {
        Ok(()) => Ok(()),
        Err(primary_err) => {
            if let Some(rest) = url.strip_prefix(LIBRARIES_URL_PREFIX) {
                let fallback = format!("{MAVEN_CENTRAL_PREFIX}{rest}");
                download_file_atomic(client, &fallback, target).await
            } else if let Some(rest) = url.strip_prefix(FABRIC_MAVEN_PREFIX) {
                let fallback = format!("{MAVEN_CENTRAL_PREFIX}{rest}");
                download_file_atomic(client, &fallback, target).await
            } else {
                Err(primary_err)
            }
        }
    }
}

async fn fetch_string_with_retry(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let mut last_err = String::new();
    for attempt in 1..=3 {
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => match resp.text().await {
                Ok(text) => return Ok(text),
                Err(e) => last_err = e.to_string(),
            },
            Ok(resp) => last_err = format!("HTTP {} consultando {url}", resp.status().as_u16()),
            Err(e) => last_err = e.to_string(),
        }
        if attempt < 3 {
            tokio::time::sleep(Duration::from_millis(350 * attempt)).await;
        }
    }
    Err(last_err)
}

async fn download_file_atomic(
    client: &reqwest::Client,
    url: &str,
    target: &Path,
) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Error creando carpeta: {e}"))?;
    }

    let is_jar = target
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase().ends_with(".jar"))
        .unwrap_or(false);

    let mut last_err = String::new();
    for attempt in 1..=3 {
        let temp = target.with_extension("part");
        let res = async {
            let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {} descargando {url}", resp.status().as_u16()));
            }
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            if bytes.is_empty() {
                return Err(format!("Archivo vacío descargado desde {url}"));
            }
            fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
            if is_jar && !is_valid_zip_file(&temp) {
                let _ = fs::remove_file(&temp);
                return Err(format!("JAR corrupto descargado desde {url}"));
            }
            fs::rename(&temp, target).map_err(|e| e.to_string())?;
            Ok::<(), String>(())
        }
        .await;

        match res {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&temp);
                last_err = e;
                if attempt < 3 {
                    tokio::time::sleep(Duration::from_millis(400 * attempt)).await;
                }
            }
        }
    }
    Err(last_err)
}

pub fn is_valid_non_empty_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let is_jar = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase().ends_with(".jar"))
        .unwrap_or(false);
    if is_jar {
        is_valid_zip_file(path)
    } else {
        true
    }
}

pub fn is_valid_zip_file(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    zip::ZipArchive::new(file)
        .map(|a| !a.is_empty())
        .unwrap_or(false)
}

fn is_valid_json_file(path: &Path) -> bool {
    if !is_valid_non_empty_file(path) {
        return false;
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .map(|v| v.is_object())
        .unwrap_or(false)
}
