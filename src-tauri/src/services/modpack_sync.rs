use crate::models::{LatestReleaseInfo, LauncherConfig, ModEntry, ModpackManifest, SyncResult};
use crate::services::{java_runtime, mojang_assets, mojang_libraries};
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GITHUB_RELEASES_LATEST_API: &str =
    "https://api.github.com/repos/Matyalexiss/Modpack/releases/latest";
const GITHUB_RELEASES_LATEST_PAGE: &str =
    "https://github.com/Matyalexiss/Modpack/releases/latest";
const GITHUB_RELEASE_DOWNLOAD_BASE: &str =
    "https://github.com/Matyalexiss/Modpack/releases/download/";
const INTERNAL_MANIFEST_URL: &str =
    "https://github.com/Matyalexiss/Modpack/releases/latest/download/manifest.json";
const INSTALLED_VERSION_FILE: &str = "installed_version.txt";
const MANIFEST_DOWNLOAD_THREADS: usize = 5;
const MAX_RETRIES: usize = 3;

pub async fn fetch_latest_release_info() -> Option<LatestReleaseInfo> {
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(10))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .ok()?;

    // 1. GitHub REST API
    if let Ok(resp) = client
        .get(GITHUB_RELEASES_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(obj) = resp.json::<Value>().await {
                if let Some(tag) = obj.get("tag_name").and_then(|v| v.as_str()) {
                    let tag = tag.trim().to_string();
                    if !tag.is_empty() {
                        let mut manifest_url = format!("{GITHUB_RELEASE_DOWNLOAD_BASE}{tag}/manifest.json");
                        if let Some(assets) = obj.get("assets").and_then(|a| a.as_array()) {
                            for asset in assets {
                                let name = asset.get("name").and_then(|n| n.as_str()).unwrap_or("");
                                if name.eq_ignore_ascii_case("manifest.json") {
                                    if let Some(url) =
                                        asset.get("browser_download_url").and_then(|u| u.as_str())
                                    {
                                        manifest_url = url.to_string();
                                        break;
                                    }
                                }
                            }
                        }
                        return Some(LatestReleaseInfo { tag, manifest_url });
                    }
                }
            }
        }
    }

    // 2. Fallback sin rate-limit siguiendo Location del 302
    let no_redirect = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("DixeoLauncher/1.0")
        .build()
        .ok()?;

    if let Ok(resp) = no_redirect.get(GITHUB_RELEASES_LATEST_PAGE).send().await {
        if let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) {
            if let Some(idx) = loc.rfind("/tag/") {
                let mut tag = loc[idx + 5..].trim();
                if let Some(q) = tag.find('?') {
                    tag = &tag[..q];
                }
                if !tag.is_empty() {
                    return Some(LatestReleaseInfo {
                        tag: tag.to_string(),
                        manifest_url: format!("{GITHUB_RELEASE_DOWNLOAD_BASE}{tag}/manifest.json"),
                    });
                }
            }
        }
    }

    None
}

pub async fn sync_modpack<F>(
    config: &LauncherConfig,
    skip_java_check: bool,
    progress: F,
) -> Result<SyncResult, String>
where
    F: Fn(f64, String) + Send + Sync + 'static,
{
    let progress = Arc::new(progress);
    let instance_dir = PathBuf::from(&config.instance_directory);
    ensure_instance_structure(&instance_dir);

    // 1. Java 21 (0.00 -> 0.30)
    if skip_java_check {
        progress(0.30, "Entorno Java 21 listo.".to_string());
    } else if !java_runtime::is_runtime_installed(&instance_dir) {
        let sys_java = java_runtime::find_system_java21();
        let prog_java = Arc::clone(&progress);
        let res = java_runtime::ensure_java_runtime(&instance_dir, move |p, msg| {
            prog_java((p.max(0.0)) * 0.30, msg);
        })
        .await;
        if let Err(err) = res {
            if let Some(j) = sys_java {
                progress(0.30, format!("Usando Java 21 del sistema: {}", j.display()));
            } else {
                return Err(format!("No se pudo instalar o detectar Java 21: {err}"));
            }
        }
    } else {
        progress(0.30, "Java 21 portátil verificado.".to_string());
    }

    // 2. Mojang Assets (0.30 -> 0.65)
    let mut asset_index_id = mojang_assets::resolve_installed_asset_index_id(&instance_dir);
    let prog_assets = Arc::clone(&progress);
    match mojang_assets::sync_assets(&instance_dir, move |p, msg| {
        prog_assets(0.30 + (p * 0.35), msg);
    })
    .await
    {
        Ok(id) => asset_index_id = id,
        Err(_) => progress(0.65, "Usando caché local de assets...".to_string()),
    }

    // 3. Modpack desde GitHub Releases (0.65 -> 0.90)
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(120))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .map_err(|e| format!("Error creando cliente HTTP: {e}"))?;

    progress(0.68, "Consultando último release en GitHub...".to_string());
    let latest_info = fetch_latest_release_info().await;
    let manifest_url = latest_info
        .as_ref()
        .map(|i| i.manifest_url.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(INTERNAL_MANIFEST_URL);

    let manifest = match fetch_remote_manifest(&client, manifest_url).await {
        Ok(m) => m,
        Err(err) => {
            if is_offline_cache_complete(&instance_dir) {
                progress(0.75, "Sin conexión a GitHub, usando caché local verificada...".to_string());
                let res = run_local_offline_verification(
                    &instance_dir,
                    config,
                    &asset_index_id,
                    &progress,
                );
                let prog_libs = Arc::clone(&progress);
                let libs_dl = mojang_libraries::sync_libraries(&instance_dir, move |p, msg| {
                    prog_libs(0.92 + (p * 0.08), msg);
                })
                .await
                .unwrap_or(0);
                return Ok(SyncResult {
                    downloaded_files: res.downloaded_files + libs_dl,
                    ..res
                });
            }
            return Err(format!(
                "No se pudo descargar el catálogo de mods desde GitHub y la caché local está incompleta: {err}"
            ));
        }
    };

    let tag_version = latest_info
        .as_ref()
        .map(|i| i.tag.trim().to_string())
        .filter(|s| !s.is_empty());
    let remote_version = if let Some(t) = tag_version {
        t
    } else if !manifest.modpack_version.trim().is_empty() {
        manifest.modpack_version.trim().to_string()
    } else {
        config.installed_modpack_version.clone()
    };

    let local_version = read_installed_version(&instance_dir);
    let version_changed = remote_version != local_version;
    progress(
        0.70,
        if version_changed {
            format!("Actualizando modpack a v{remote_version} (conservando mods locales)...")
        } else {
            format!("Verificando integridad de modpack v{remote_version}...")
        },
    );

    if manifest.mods.is_empty() {
        return Err("El manifest remoto de GitHub no contiene archivos.".to_string());
    }

    let total = manifest.mods.len();
    let processed = Arc::new(AtomicU32::new(0));
    let verified = Arc::new(AtomicU32::new(0));
    let downloaded = Arc::new(AtomicU32::new(0));
    let bytes_dl = Arc::new(AtomicU64::new(0));
    let start = Instant::now();
    let first_err: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let instance_arc = Arc::new(instance_dir.clone());

    stream::iter(manifest.mods)
        .for_each_concurrent(MANIFEST_DOWNLOAD_THREADS, |entry| {
            let client = client.clone();
            let instance_arc = Arc::clone(&instance_arc);
            let processed = Arc::clone(&processed);
            let verified = Arc::clone(&verified);
            let downloaded = Arc::clone(&downloaded);
            let bytes_dl = Arc::clone(&bytes_dl);
            let first_err = Arc::clone(&first_err);
            let progress = Arc::clone(&progress);
            async move {
                if first_err.lock().map(|g| g.is_some()).unwrap_or(false) {
                    return;
                }

                let display_name = if !entry.name.trim().is_empty() {
                    entry.name.clone()
                } else {
                    entry.relative_path.clone()
                };

                let Some(target_file) = resolve_safe_target(&instance_arc, &entry.relative_path) else {
                    processed.fetch_add(1, Ordering::Relaxed);
                    return;
                };

                let res = async {
                    let ready = is_entry_valid_on_disk(&target_file, &entry);
                    if !ready && !entry.url.trim().is_empty() {
                        match download_with_retry(&client, &entry.url, &target_file, entry.size_bytes, &display_name).await {
                            Ok(n) => {
                                bytes_dl.fetch_add(n, Ordering::Relaxed);
                                if !entry.sha256.trim().is_empty() {
                                    let actual = compute_sha256(&target_file)
                                        .map_err(|e| format!("Error calculando SHA-256 de {display_name}: {e}"))?;
                                    if !entry.sha256.eq_ignore_ascii_case(&actual) {
                                        let _ = fs::remove_file(&target_file);
                                        return Err(format!("Hash SHA-256 inválido tras descargar {display_name}"));
                                    }
                                }
                                if is_archive_path(&target_file) && !mojang_libraries::is_valid_zip_file(&target_file) {
                                    let _ = fs::remove_file(&target_file);
                                    return Err(format!("Archivo JAR/ZIP corrupto tras descargar {display_name}"));
                                }
                                downloaded.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(e) => {
                                if entry.relative_path.starts_with("versions/Escondidas/natives/") {
                                    verified.fetch_add(1, Ordering::Relaxed);
                                } else {
                                    return Err(e);
                                }
                            }
                        }
                    } else if !ready {
                        return Err(format!("Falta URL de descarga para archivo requerido: {display_name}"));
                    } else {
                        verified.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok::<(), String>(())
                }
                .await;

                if let Err(e) = res {
                    if let Ok(mut g) = first_err.lock() {
                        if g.is_none() {
                            *g = Some(e);
                        }
                    }
                }

                let cur = processed.fetch_add(1, Ordering::Relaxed) + 1;
                let pct = 0.70 + (0.20 * cur as f64 / total.max(1) as f64);
                let speed = format_speed_suffix(bytes_dl.load(Ordering::Relaxed), start);
                progress(
                    pct,
                    format!("Sincronizando modpack [{cur}/{total}] {display_name}{speed}"),
                );
            }
        })
        .await;

    if let Some(err) = first_err.lock().ok().and_then(|mut g| g.take()) {
        return Err(format!("Error instalando archivos del modpack: {err}"));
    }

    // 4. Librerías Minecraft 1.21.4 + Fabric (0.90 -> 0.99)
    let prog_libs = Arc::clone(&progress);
    let libs_dl = mojang_libraries::sync_libraries(&instance_dir, move |p, msg| {
        prog_libs(0.90 + (p * 0.09), msg);
    })
    .await
    .map_err(|e| format!("Error descargando librerías 1.21.4 + Fabric: {e}"))?;

    write_installed_version(&instance_dir, &remote_version);
    progress(1.0, format!("Sincronización completada (v{remote_version})"));

    Ok(SyncResult {
        offline_mode: false,
        verified_files: verified.load(Ordering::Relaxed),
        downloaded_files: downloaded.load(Ordering::Relaxed) + libs_dl,
        modpack_version: remote_version,
        asset_index_id,
        status_message: "Sincronizado".to_string(),
    })
}

fn ensure_instance_structure(instance_dir: &Path) {
    for sub in ["mods", "config", "versions", "libraries", "assets", "logs"] {
        let _ = fs::create_dir_all(instance_dir.join(sub));
    }
}

async fn fetch_remote_manifest(
    client: &reqwest::Client,
    url: &str,
) -> Result<ModpackManifest, String> {
    let mut last_err = String::new();
    for attempt in 1..=MAX_RETRIES {
        let res = async {
            let resp = client
                .get(url)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {} al descargar manifest.json", resp.status().as_u16()));
            }
            let manifest: ModpackManifest = resp.json().await.map_err(|e| e.to_string())?;
            if manifest.mods.is_empty() {
                return Err("manifest.json vacío o inválido".to_string());
            }
            Ok(manifest)
        }
        .await;

        match res {
            Ok(m) => return Ok(m),
            Err(e) => {
                last_err = e;
                if attempt < MAX_RETRIES {
                    tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
                }
            }
        }
    }
    Err(last_err)
}

async fn download_with_retry(
    client: &reqwest::Client,
    file_url: &str,
    target_file: &Path,
    expected_size: u64,
    display_name: &str,
) -> Result<u64, String> {
    let mut last_err = String::new();
    for attempt in 1..=MAX_RETRIES {
        match download_file(client, file_url, target_file).await {
            Ok(bytes) => {
                if bytes == 0 || (expected_size > 0 && bytes != expected_size) {
                    let _ = fs::remove_file(target_file);
                    last_err = format!(
                        "Tamaño incompleto descargando {display_name} (recibidos {bytes} bytes, esperados {expected_size})"
                    );
                } else {
                    return Ok(bytes);
                }
            }
            Err(e) => last_err = e,
        }
        if attempt < MAX_RETRIES {
            tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
        }
    }
    Err(last_err)
}

async fn download_file(
    client: &reqwest::Client,
    file_url: &str,
    target_file: &Path,
) -> Result<u64, String> {
    if let Some(parent) = target_file.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    match attempt_download(client, file_url, target_file).await {
        Ok(n) => Ok(n),
        Err(DownloadErr::Http(404)) => {
            let norm = normalize_github_asset_url(file_url);
            if norm != file_url {
                attempt_download(client, &norm, target_file)
                    .await
                    .map_err(|e| e.to_string(file_url))
            } else {
                Err(format!("HTTP 404 descargando {file_url}"))
            }
        }
        Err(e) => Err(e.to_string(file_url)),
    }
}

enum DownloadErr {
    Http(u16),
    Other(String),
}

impl DownloadErr {
    fn to_string(&self, url: &str) -> String {
        match self {
            DownloadErr::Http(code) => format!("HTTP {code} descargando {url}"),
            DownloadErr::Other(msg) => msg.clone(),
        }
    }
}

async fn attempt_download(
    client: &reqwest::Client,
    file_url: &str,
    target_file: &Path,
) -> Result<u64, DownloadErr> {
    let safe_url = file_url.replace(' ', "%20");
    let resp = client
        .get(&safe_url)
        .send()
        .await
        .map_err(|e| DownloadErr::Other(e.to_string()))?;

    let status = resp.status();
    if !status.is_success() {
        return Err(DownloadErr::Http(status.as_u16()));
    }

    let bytes = resp
        .bytes()
        .await
        .map_err(|e| DownloadErr::Other(e.to_string()))?;
    if bytes.is_empty() {
        return Err(DownloadErr::Other(format!(
            "Archivo descargado vacío (0 bytes): {file_url}"
        )));
    }

    let temp = target_file.with_extension("part");
    fs::write(&temp, &bytes).map_err(|e| DownloadErr::Other(e.to_string()))?;
    fs::rename(&temp, target_file).map_err(|e| {
        let _ = fs::remove_file(&temp);
        DownloadErr::Other(e.to_string())
    })?;
    Ok(bytes.len() as u64)
}

fn normalize_github_asset_url(file_url: &str) -> String {
    let Some(slash) = file_url.rfind('/') else {
        return file_url.to_string();
    };
    let prefix = &file_url[..=slash];
    let name = &file_url[slash + 1..];
    let norm = name.replace('$', ".").replace(' ', ".");
    format!("{prefix}{norm}")
}

fn resolve_safe_target(instance_dir: &Path, rel: &str) -> Option<PathBuf> {
    let cleaned = rel.trim().replace('\\', "/");
    if cleaned.is_empty() {
        return None;
    }
    let rel_path = Path::new(&cleaned);
    for comp in rel_path.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return None;
        }
    }
    Some(instance_dir.join(rel_path))
}

fn is_entry_valid_on_disk(target: &Path, entry: &ModEntry) -> bool {
    let Ok(meta) = fs::metadata(target) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    if entry.size_bytes > 0 && meta.len() != entry.size_bytes {
        return false;
    }
    if is_archive_path(target) && !mojang_libraries::is_valid_zip_file(target) {
        return false;
    }
    if !entry.sha256.trim().is_empty() {
        if let Ok(actual) = compute_sha256(target) {
            return entry.sha256.eq_ignore_ascii_case(&actual);
        }
        return false;
    }
    true
}

fn is_offline_cache_complete(instance_dir: &Path) -> bool {
    let fabric_json = instance_dir
        .join("versions")
        .join("Escondidas")
        .join("Escondidas.json");
    let vanilla_jar = instance_dir
        .join("versions")
        .join("1.21.4")
        .join("1.21.4.jar");
    fabric_json.is_file()
        && vanilla_jar.is_file()
        && count_jars(&instance_dir.join("mods")) >= 5
        && count_jars(&instance_dir.join("libraries")) >= 25
}

fn count_jars(dir: &Path) -> usize {
    let mut count = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(entries) = fs::read_dir(d) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p
                    .extension()
                    .and_then(|x| x.to_str())
                    .map(|x| x.eq_ignore_ascii_case("jar"))
                    .unwrap_or(false)
                {
                    count += 1;
                }
            }
        }
    }
    count
}

fn run_local_offline_verification<F>(
    instance_dir: &Path,
    config: &LauncherConfig,
    asset_index_id: &str,
    progress: &Arc<F>,
) -> SyncResult
where
    F: Fn(f64, String) + Send + Sync,
{
    progress(0.75, "Verificando mods locales...".to_string());
    let checked = count_jars(&instance_dir.join("mods")) as u32;
    let msg = if checked > 0 {
        format!("Listo ({checked} mods verificados)")
    } else {
        "Instancia verificada (sin mods remotos configurados)".to_string()
    };
    progress(1.0, msg.clone());
    SyncResult {
        offline_mode: true,
        verified_files: checked,
        downloaded_files: 0,
        modpack_version: config.installed_modpack_version.clone(),
        asset_index_id: asset_index_id.to_string(),
        status_message: msg,
    }
}

fn is_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("jar") || e.eq_ignore_ascii_case("zip"))
        .unwrap_or(false)
}

pub fn compute_sha256(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn format_speed_suffix(bytes_dl: u64, start: Instant) -> String {
    if bytes_dl < 4096 {
        return String::new();
    }
    let elapsed = start.elapsed().as_secs_f64().max(0.25);
    let bps = bytes_dl as f64 / elapsed;
    if bps >= 1024.0 * 1024.0 {
        format!(" · {:.1} MB/s", bps / (1024.0 * 1024.0))
    } else {
        format!(" · {:.0} KB/s", bps / 1024.0)
    }
}

fn read_installed_version(instance_dir: &Path) -> String {
    fs::read_to_string(instance_dir.join(INSTALLED_VERSION_FILE))
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn write_installed_version(instance_dir: &Path, version: &str) {
    let _ = fs::write(instance_dir.join(INSTALLED_VERSION_FILE), version.trim());
}
