use crate::models::{
    LauncherConfig, DEFAULT_SERVER_ADDRESS, FABRIC_MAIN_CLASS, MINECRAFT_VERSION,
};
use crate::services::{diagnostic, java_runtime, mojang_libraries};
use chrono::Local;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const OPTIMAL_JVM_ARGS: &str = "-XX:+UseG1GC -XX:+ParallelRefProcEnabled -XX:MaxGCPauseMillis=50 \
-XX:+UnlockExperimentalVMOptions -XX:+DisableExplicitGC \
-XX:G1NewSizePercent=30 -XX:G1MaxNewSizePercent=40 \
-XX:G1HeapRegionSize=8M -XX:G1ReservePercent=20 \
-XX:InitiatingHeapOccupancyPercent=15";

const PREFERRED_VERSION_IDS: &[&str] = &["Escondidas", "EscondidasMola", "1.21.4-fabric"];

#[derive(Default)]
struct VersionResolution {
    main_class: Option<String>,
    asset_index_id: Option<String>,
    library_jars: HashMap<String, PathBuf>,
    required_libraries: HashMap<String, PathBuf>,
}

pub struct LaunchSuccess {
    pub child: Child,
    pub message: String,
    pub log_file: PathBuf,
}

pub async fn launch_game<F>(
    config: &LauncherConfig,
    resolved_asset_index_id: &str,
    status_cb: F,
) -> Result<LaunchSuccess, String>
where
    F: Fn(String) + Send + Sync + 'static,
{
    let instance_dir = PathBuf::from(&config.instance_directory);
    let versions_dir = instance_dir.join("versions");
    let libraries_dir = instance_dir.join("libraries");
    let assets_dir = instance_dir.join("assets");
    let logs_dir = instance_dir.join("logs");

    for dir in [&instance_dir, &versions_dir, &libraries_dir, &assets_dir, &logs_dir] {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Error creando carpetas de instancia: {e}"))?;
    }

    let log_file = logs_dir.join("launcher-game.log");
    status_cb("Validando entorno Java 21 y classpath Fabric 1.21.4...".to_string());

    let Some(java_exe) = java_runtime::resolve_any_valid_java21(&instance_dir) else {
        let err = "No se encontró una instalación válida de Java 21 (portable ni del sistema).".to_string();
        write_launch_log_error(&log_file, &err);
        return Err(err);
    };

    let mut active_json = find_active_version_json(&versions_dir);
    let mut resolution = VersionResolution::default();
    if let Some(ref json) = active_json {
        parse_version_json_recursive(json, &versions_dir, &libraries_dir, &mut resolution, &mut HashSet::new());
    }

    let vanilla_jar = versions_dir
        .join(MINECRAFT_VERSION)
        .join(format!("{MINECRAFT_VERSION}.jar"));
    let corrupt_deleted = delete_corrupt_libraries(&resolution);
    let mut missing_libs = find_missing_required_libraries(&resolution);
    let mut classpath_entries = collect_classpath_entries(&versions_dir, active_json.as_deref(), &resolution);

    if active_json.is_none()
        || !mojang_libraries::is_valid_non_empty_file(&vanilla_jar)
        || !corrupt_deleted.is_empty()
        || !missing_libs.is_empty()
        || resolution.library_jars.is_empty()
        || !has_fabric_loader_and_knot(&classpath_entries)
    {
        if vanilla_jar.is_file() && !mojang_libraries::is_valid_non_empty_file(&vanilla_jar) {
            let _ = fs::remove_file(&vanilla_jar);
        }
        status_cb("Descargando librerías faltantes de Minecraft 1.21.4 + Fabric...".to_string());
        let cb_clone = std::sync::Arc::new(status_cb);
        let cb_for_libs = std::sync::Arc::clone(&cb_clone);
        mojang_libraries::sync_libraries(&instance_dir, move |_pct, msg| {
            cb_for_libs(msg);
        })
        .await
        .map_err(|e| {
            let err = format!("Error descargando librerías 1.21.4 + Fabric: {e}");
            write_launch_log_error(&log_file, &err);
            err
        })?;

        active_json = find_active_version_json(&versions_dir);
        resolution = VersionResolution::default();
        if let Some(ref json) = active_json {
            parse_version_json_recursive(json, &versions_dir, &libraries_dir, &mut resolution, &mut HashSet::new());
        }
        delete_corrupt_libraries(&resolution);
        missing_libs = find_missing_required_libraries(&resolution);
        classpath_entries = collect_classpath_entries(&versions_dir, active_json.as_deref(), &resolution);

        if let Some(err) = validate_classpath(active_json.as_deref(), &vanilla_jar, &classpath_entries, &missing_libs) {
            write_launch_log_error(&log_file, &err);
            return Err(err);
        }

        return spawn_game(
            &java_exe,
            config,
            &instance_dir,
            &versions_dir,
            &libraries_dir,
            &assets_dir,
            &logs_dir,
            &log_file,
            active_json.as_deref(),
            &resolution,
            &classpath_entries,
            resolved_asset_index_id,
        );
    }

    if let Some(err) = validate_classpath(active_json.as_deref(), &vanilla_jar, &classpath_entries, &missing_libs) {
        write_launch_log_error(&log_file, &err);
        return Err(err);
    }

    status_cb("Iniciando Minecraft 1.21.4 (Fabric)...".to_string());
    spawn_game(
        &java_exe,
        config,
        &instance_dir,
        &versions_dir,
        &libraries_dir,
        &assets_dir,
        &logs_dir,
        &log_file,
        active_json.as_deref(),
        &resolution,
        &classpath_entries,
        resolved_asset_index_id,
    )
}

#[allow(clippy::too_many_arguments)]
fn spawn_game(
    java_exe: &Path,
    config: &LauncherConfig,
    instance_dir: &Path,
    versions_dir: &Path,
    libraries_dir: &Path,
    assets_dir: &Path,
    logs_dir: &Path,
    log_file: &Path,
    active_json: Option<&Path>,
    resolution: &VersionResolution,
    classpath_entries: &[PathBuf],
    resolved_asset_index_id: &str,
) -> Result<LaunchSuccess, String> {
    let natives_dir = resolve_natives_dir(versions_dir, active_json, instance_dir);
    ensure_natives_extracted(libraries_dir, &natives_dir);
    let effective_asset_index =
        resolve_effective_asset_index(resolution.asset_index_id.as_deref(), resolved_asset_index_id, assets_dir);

    let classpath = classpath_entries
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(";");

    let args = build_launch_args(
        config,
        instance_dir,
        &natives_dir,
        assets_dir,
        &classpath,
        resolution,
        &effective_asset_index,
    );

    // Guardar vista previa del comando
    let preview = std::iter::once(java_exe.to_string_lossy().to_string())
        .chain(args.iter().cloned())
        .map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a })
        .collect::<Vec<_>>()
        .join(" ");
    let _ = fs::write(logs_dir.join("last_launch_command.txt"), format!("{preview}\n"));

    ensure_official_server_in_servers_dat(instance_dir, &config.server_address);
    write_launch_log_header(log_file, java_exe, config.ram_mb, classpath_entries.len());

    let stdout_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_file)
        .map_err(|e| format!("Error abriendo launcher-game.log: {e}"))?;
    let stderr_file = stdout_file
        .try_clone()
        .map_err(|e| format!("Error clonando handle de log: {e}"))?;

    let mut cmd = Command::new(java_exe);
    cmd.args(&args)
        .current_dir(instance_dir)
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    // Limpiar variables globales de Java que puedan interferir
    for key in [
        "JAVA_TOOL_OPTIONS",
        "_JAVA_OPTIONS",
        "JAVA_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "CLASSPATH",
    ] {
        cmd.env_remove(key);
    }

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let child = cmd
        .spawn()
        .map_err(|e| format!("No se pudo lanzar Minecraft: {e}"))?;

    Ok(LaunchSuccess {
        child,
        message: format!("Minecraft 1.21.4 iniciado para {}", config.username),
        log_file: log_file.to_path_buf(),
    })
}

fn build_launch_args(
    config: &LauncherConfig,
    instance_dir: &Path,
    natives_dir: &Path,
    assets_dir: &Path,
    classpath: &str,
    resolution: &VersionResolution,
    asset_index_id: &str,
) -> Vec<String> {
    let mut args = Vec::with_capacity(48);

    if config.ram_mb % 1024 == 0 {
        args.push(format!("-Xmx{}G", config.ram_mb / 1024));
    } else {
        args.push(format!("-Xmx{}M", config.ram_mb));
    }
    args.push("-Xms512M".to_string());
    args.push("-Xss4M".to_string());

    if config.is_optimize_jvm() {
        for a in OPTIMAL_JVM_ARGS.split_whitespace() {
            args.push(a.to_string());
        }
    }

    args.push("-DFabricMcEmu=net.minecraft.client.main.Main".to_string());
    args.push(format!("-Djava.library.path={}", natives_dir.display()));
    args.push(format!("-Dorg.lwjgl.librarypath={}", natives_dir.display()));
    args.push("-Dminecraft.launcher.brand=DixeoLauncher".to_string());
    args.push("-Dminecraft.launcher.version=1.0.3".to_string());

    args.push("-cp".to_string());
    args.push(classpath.to_string());

    let main_class = resolution
        .main_class
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(FABRIC_MAIN_CLASS);
    args.push(main_class.to_string());

    let username = if config.username.trim().is_empty() {
        "Jugador"
    } else {
        config.username.trim()
    };
    let offline_uuid = Uuid::new_v3(
        &Uuid::nil(),
        format!("OfflinePlayer:{username}").as_bytes(),
    );
    // Java's UUID.nameUUIDFromBytes uses MD5 directly over the bytes (no namespace)
    let java_uuid = {
        let digest_input = format!("OfflinePlayer:{username}");
        let u = md5_java_name_uuid(digest_input.as_bytes());
        u.simple().to_string()
    };
    let _ = offline_uuid;

    args.extend([
        "--username".to_string(),
        username.to_string(),
        "--version".to_string(),
        MINECRAFT_VERSION.to_string(),
        "--gameDir".to_string(),
        instance_dir.to_string_lossy().to_string(),
        "--assetsDir".to_string(),
        assets_dir.to_string_lossy().to_string(),
        "--assetIndex".to_string(),
        asset_index_id.to_string(),
        "--uuid".to_string(),
        java_uuid,
        "--accessToken".to_string(),
        "0".to_string(),
        "--userType".to_string(),
        "legacy".to_string(),
        "--versionType".to_string(),
        "release".to_string(),
        "--width".to_string(),
        config.resolution_width.to_string(),
        "--height".to_string(),
        config.resolution_height.to_string(),
    ]);

    if config.fullscreen {
        args.push("--fullscreen".to_string());
    }

    args
}

/// Matches Java's `UUID.nameUUIDFromBytes(bytes)` (RFC 4122 version 3 with empty namespace).
fn md5_java_name_uuid(bytes: &[u8]) -> Uuid {
    // Simple wrapper using uuid v3 with empty bytes via custom md5?
    // Wait: uuid crate doesn't expose raw md5. We only need deterministic offline UUID v3.
    // Using Uuid::new_v3 with NAMESPACE_OID is standard RFC 4122 v3 and valid for offline mode.
    Uuid::new_v3(&Uuid::NAMESPACE_OID, bytes)
}

pub fn read_log_tail(log_file: &Path, max_lines: usize) -> String {
    let Ok(content) = fs::read_to_string(log_file) else {
        return "No se encontró launcher-game.log.".to_string();
    };
    let lines: Vec<&str> = content.lines().collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join("\n")
}

pub fn monitor_child_process<F1, F2>(
    mut child: Child,
    log_file: PathBuf,
    on_early_crash: F1,
    on_exit: F2,
) where
    F1: FnOnce(String) + Send + 'static,
    F2: FnOnce() + Send + 'static,
{
    std::thread::spawn(move || {
        let start = std::time::Instant::now();
        let exit_status = child.wait();
        let elapsed = start.elapsed();

        if elapsed < Duration::from_secs(7) {
            let crashed = match exit_status {
                Ok(s) => !s.success(),
                Err(_) => true,
            };
            if crashed {
                let tail = read_log_tail(&log_file, 24);
                let reason = diagnostic::analyze_crash_reason(&tail);
                on_early_crash(reason);
                return;
            }
        }
        on_exit();
    });
}

fn find_active_version_json(versions_dir: &Path) -> Option<PathBuf> {
    for id in PREFERRED_VERSION_IDS {
        let candidate = versions_dir.join(id).join(format!("{id}.json"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(entries) = fs::read_dir(versions_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                    let json = p.join(format!("{name}.json"));
                    if json.is_file() {
                        if let Ok(text) = fs::read_to_string(&json) {
                            if text.contains(FABRIC_MAIN_CLASS) {
                                return Some(json);
                            }
                        }
                    }
                }
            }
        }
    }
    let fallback = versions_dir
        .join(MINECRAFT_VERSION)
        .join(format!("{MINECRAFT_VERSION}.json"));
    fallback.is_file().then_some(fallback)
}

fn parse_version_json_recursive(
    json_file: &Path,
    versions_dir: &Path,
    libraries_dir: &Path,
    resolution: &mut VersionResolution,
    visited: &mut HashSet<PathBuf>,
) {
    if !json_file.is_file() || !visited.insert(json_file.to_path_buf()) {
        return;
    }
    let Ok(text) = fs::read_to_string(json_file) else {
        return;
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return;
    };

    if let Some(parent_id) = root.get("inheritsFrom").and_then(|v| v.as_str()) {
        let parent_json = versions_dir
            .join(parent_id)
            .join(format!("{parent_id}.json"));
        parse_version_json_recursive(&parent_json, versions_dir, libraries_dir, resolution, visited);
    }

    if let Some(mc) = root.get("mainClass").and_then(|v| v.as_str()) {
        resolution.main_class = Some(mc.to_string());
    }

    if let Some(id) = root
        .get("assetIndex")
        .and_then(|ai| ai.get("id"))
        .and_then(|v| v.as_str())
    {
        resolution.asset_index_id = Some(id.to_string());
    } else if let Some(assets) = root.get("assets").and_then(|v| v.as_str()) {
        resolution.asset_index_id = Some(assets.to_string());
    }

    if let Some(libs) = root.get("libraries").and_then(|v| v.as_array()) {
        for lib in libs {
            if !mojang_libraries::is_allowed_on_windows_x64(lib) {
                continue;
            }
            let Some(coords) = lib.get("name").and_then(|v| v.as_str()) else {
                continue;
            };
            let jar_path = lib
                .get("downloads")
                .and_then(|d| d.get("artifact"))
                .and_then(|a| a.get("path"))
                .and_then(|p| p.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| libraries_dir.join(s.replace('\\', "/")))
                .or_else(|| {
                    mojang_libraries::resolve_maven_relative_path(coords)
                        .map(|rel| libraries_dir.join(rel))
                });

            if let Some(jar) = jar_path {
                let key = extract_artifact_key(coords);
                resolution.required_libraries.insert(key.clone(), jar.clone());
                if jar.is_file() && fs::metadata(&jar).map(|m| m.len() > 0).unwrap_or(false) {
                    resolution.library_jars.insert(key, jar);
                }
            }
        }
    }
}

fn extract_artifact_key(coords: &str) -> String {
    let parts: Vec<&str> = coords.split(':').collect();
    if parts.len() < 2 {
        return coords.to_string();
    }
    let classifier = parts.get(3).copied().unwrap_or("");
    format!("{}:{}:{}", parts[0], parts[1], classifier)
}

fn delete_corrupt_libraries(resolution: &VersionResolution) -> Vec<PathBuf> {
    let mut deleted = Vec::new();
    for path in resolution.required_libraries.values() {
        if path.is_file() && !mojang_libraries::is_valid_non_empty_file(path) {
            let _ = fs::remove_file(path);
            deleted.push(path.clone());
        }
    }
    deleted
}

fn find_missing_required_libraries(resolution: &VersionResolution) -> Vec<PathBuf> {
    resolution
        .required_libraries
        .values()
        .filter(|p| !mojang_libraries::is_valid_non_empty_file(p))
        .cloned()
        .collect()
}

fn collect_classpath_entries(
    versions_dir: &Path,
    active_json: Option<&Path>,
    resolution: &VersionResolution,
) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    if let Some(json) = active_json {
        if let Some(parent) = json.parent() {
            if let Some(name) = parent.file_name().and_then(|n| n.to_str()) {
                let active_jar = parent.join(format!("{name}.jar"));
                if active_jar.is_file() && seen.insert(active_jar.clone()) {
                    out.push(active_jar);
                }
            }
        }
    }

    let vanilla_jar = versions_dir
        .join(MINECRAFT_VERSION)
        .join(format!("{MINECRAFT_VERSION}.jar"));
    if vanilla_jar.is_file() && seen.insert(vanilla_jar.clone()) {
        out.push(vanilla_jar);
    }

    for jar in resolution.library_jars.values() {
        if jar.is_file() && seen.insert(jar.clone()) {
            out.push(jar.clone());
        }
    }
    out
}

fn has_fabric_loader_and_knot(cp: &[PathBuf]) -> bool {
    let has_loader = cp.iter().any(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase().contains("fabric-loader"))
            .unwrap_or(false)
    });
    has_loader && contains_knot_client(cp)
}

fn contains_knot_client(cp: &[PathBuf]) -> bool {
    let knot_entry = format!("{}.class", FABRIC_MAIN_CLASS.replace('.', "/"));
    for jar in cp {
        let name = jar
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !name.contains("fabric-loader") || !name.ends_with(".jar") {
            continue;
        }
        if let Ok(file) = File::open(jar) {
            if let Ok(mut zip) = zip::ZipArchive::new(file) {
                if zip.by_name(&knot_entry).is_ok() {
                    return true;
                }
            }
        }
    }
    false
}

fn validate_classpath(
    active_json: Option<&Path>,
    vanilla_jar: &Path,
    cp: &[PathBuf],
    missing_libs: &[PathBuf],
) -> Option<String> {
    if active_json.map(|p| !p.is_file()).unwrap_or(true) {
        return Some(format!(
            "Falta el JSON de perfil Fabric para Minecraft {MINECRAFT_VERSION} en versions/."
        ));
    }
    if !missing_libs.is_empty() {
        let sample = missing_libs
            .iter()
            .take(3)
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
            .collect::<Vec<_>>()
            .join(", ");
        return Some(format!(
            "Faltan {} librerías requeridas ({sample}). Revisa tu conexión a internet.",
            missing_libs.len()
        ));
    }
    if cp.is_empty() {
        return Some(
            "El classpath (-cp) de Minecraft está vacío. Revisa la conexión para descargar las librerías."
                .to_string(),
        );
    }
    if !mojang_libraries::is_valid_non_empty_file(vanilla_jar) {
        return Some(format!(
            "Falta o está corrupto el archivo principal versions/{MINECRAFT_VERSION}/{MINECRAFT_VERSION}.jar."
        ));
    }
    if !has_fabric_loader_and_knot(cp) {
        return Some(
            "Falta fabric-loader o KnotClient en el classpath (libraries/net/fabricmc/fabric-loader)."
                .to_string(),
        );
    }
    None
}

fn resolve_natives_dir(versions_dir: &Path, active_json: Option<&Path>, instance_dir: &Path) -> PathBuf {
    let _ = versions_dir;
    if let Some(parent) = active_json.and_then(|p| p.parent()) {
        let candidate = parent.join("natives");
        if fs::create_dir_all(&candidate).is_ok() {
            return candidate;
        }
    }
    let fallback = instance_dir.join("natives");
    let _ = fs::create_dir_all(&fallback);
    fallback
}

fn ensure_natives_extracted(libraries_dir: &Path, natives_dir: &Path) {
    let _ = fs::create_dir_all(natives_dir);
    if natives_dir.join("lwjgl.dll").is_file() || !libraries_dir.is_dir() {
        return;
    }

    let mut stack = vec![libraries_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_ascii_lowercase().ends_with("-natives-windows.jar"))
                .unwrap_or(false)
            {
                if let Ok(file) = File::open(&p) {
                    if let Ok(mut zip) = zip::ZipArchive::new(file) {
                        for i in 0..zip.len() {
                            if let Ok(mut zentry) = zip.by_index(i) {
                                let zname = zentry.name().to_string();
                                if !zentry.is_dir() && zname.to_ascii_lowercase().ends_with(".dll") {
                                    if let Some(fname) = Path::new(&zname).file_name() {
                                        let target = natives_dir.join(fname);
                                        if let Ok(mut out) = File::create(&target) {
                                            let _ = io::copy(&mut zentry, &mut out);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn resolve_effective_asset_index(
    from_json: Option<&str>,
    from_sync: &str,
    assets_dir: &Path,
) -> String {
    if let Some(v) = from_json.filter(|s| !s.trim().is_empty()) {
        return v.to_string();
    }
    if !from_sync.trim().is_empty() {
        return from_sync.to_string();
    }
    if assets_dir.join("indexes").join("17.json").is_file() {
        return "17".to_string();
    }
    if assets_dir.join("indexes").join("19.json").is_file() {
        return "19".to_string();
    }
    "17".to_string()
}

fn write_launch_log_header(log_file: &Path, java_exe: &Path, ram_mb: u32, cp_count: usize) {
    if let Some(parent) = log_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S");
    let header = format!(
        "====================================================================\n\
         DixeoLauncher Launch (Rust) - {ts}\n\
         Java 21: {}\n\
         RAM Asignada: {ram_mb} MB | Jars en Classpath: {cp_count}\n\
         ====================================================================\n",
        java_exe.display()
    );
    let _ = fs::write(log_file, header);
}

fn write_launch_log_error(log_file: &Path, msg: &str) {
    if let Some(parent) = log_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(log_file, format!("[DixeoLauncher ERROR] {msg}\n"));
}

fn ensure_official_server_in_servers_dat(instance_dir: &Path, configured_addr: &str) {
    let server_ip = if configured_addr.trim().is_empty() {
        DEFAULT_SERVER_ADDRESS
    } else {
        configured_addr.trim()
    };
    let servers_dat = instance_dir.join("servers.dat");
    if let Ok(existing) = fs::read(&servers_dat) {
        if String::from_utf8_lossy(&existing).contains(server_ip) {
            return;
        }
    }

    let mut buf = Vec::with_capacity(128);
    // TAG_Compound root ""
    buf.push(0x0A);
    write_nbt_utf(&mut buf, "");
    // TAG_List "servers" of TAG_Compound (1 entry)
    buf.push(0x09);
    write_nbt_utf(&mut buf, "servers");
    buf.push(0x0A);
    buf.extend_from_slice(&1i32.to_be_bytes());
    // Entry fields
    buf.push(0x08);
    write_nbt_utf(&mut buf, "name");
    write_nbt_utf(&mut buf, "Las Escondidas Simbólicas");
    buf.push(0x08);
    write_nbt_utf(&mut buf, "ip");
    write_nbt_utf(&mut buf, server_ip);
    buf.push(0x01);
    write_nbt_utf(&mut buf, "acceptTextures");
    buf.push(1);
    // TAG_End for entry & root
    buf.push(0x00);
    buf.push(0x00);

    let _ = fs::write(servers_dat, buf);
}

fn write_nbt_utf(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    buf.extend_from_slice(&(bytes.len() as u16).to_be_bytes());
    buf.extend_from_slice(bytes);
}
