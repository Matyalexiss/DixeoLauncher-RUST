pub mod models;
pub mod services;

use models::{
    format_clean_version, is_valid_username, LauncherConfig, LaunchOutcome, ProgressEvent,
    ServerStatus, SystemMemoryInfo, DEFAULT_DISCORD_URL, PLAY_ACCESS_PASSWORD_SHA256,
};
use services::{config, diagnostic as diag, java_runtime, launcher, modpack_sync, server_status, skin};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

pub struct AppState {
    pub game_running: Arc<AtomicBool>,
}

#[tauri::command]
fn load_launcher_config() -> LauncherConfig {
    config::load_config()
}

#[tauri::command]
fn save_launcher_config(cfg: LauncherConfig) -> Result<(), String> {
    config::save_config(&cfg)
}

#[tauri::command]
fn get_default_config() -> LauncherConfig {
    LauncherConfig::default()
}

#[tauri::command]
fn get_system_memory() -> SystemMemoryInfo {
    diag::get_system_memory_info()
}

#[tauri::command]
fn verify_play_password(password: String) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    let actual = hex::encode(hasher.finalize());
    constant_time_eq(actual.as_bytes(), PLAY_ACCESS_PASSWORD_SHA256.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[tauri::command]
async fn ping_mc_server(address: String) -> ServerStatus {
    server_status::ping_server(&address).await
}

#[tauri::command]
async fn fetch_latest_release_version() -> Option<String> {
    modpack_sync::fetch_latest_release_info()
        .await
        .map(|info| format_clean_version(&info.tag, "1.0.3"))
}

#[tauri::command]
async fn fetch_skin_avatar(username: String) -> Option<String> {
    skin::fetch_avatar_data_url(&username).await
}

#[tauri::command]
fn open_discord(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url(DEFAULT_DISCORD_URL, None::<&str>)
        .map_err(|e| format!("No se pudo abrir Discord: {e}"))
}

#[tauri::command]
fn open_folder(app: AppHandle, path: String) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("No hay una carpeta de instalación configurada.".to_string());
    }
    let target = PathBuf::from(trimmed);
    if !target.exists() {
        std::fs::create_dir_all(&target).map_err(|e| {
            format!("No se pudo acceder o crear la carpeta de instalación: {e}")
        })?;
    }
    app.opener()
        .open_path(target.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("No se pudo abrir la carpeta: {e}"))
}

#[tauri::command]
async fn verify_modpack_only(app: AppHandle, cfg: LauncherConfig) -> Result<String, String> {
    let mut cfg = cfg;
    cfg.validate();
    let app_clone = app.clone();
    let res = modpack_sync::sync_modpack(&cfg, false, move |progress, message| {
        let _ = app_clone.emit(
            "launcher://progress",
            ProgressEvent {
                scope: "verify".to_string(),
                progress,
                message,
            },
        );
    })
    .await?;

    cfg.installed_modpack_version = res.modpack_version.clone();
    let _ = config::save_config(&cfg);
    Ok(format!(
        "{}|{}",
        res.modpack_version, res.verified_files
    ))
}

#[tauri::command]
async fn check_java_installed(instance_dir: String) -> bool {
    let p = PathBuf::from(instance_dir);
    tokio::task::spawn_blocking(move || java_runtime::is_runtime_installed(&p))
        .await
        .unwrap_or(false)
}

#[tauri::command]
async fn ensure_java_runtime(app: AppHandle, instance_dir: String) -> Result<bool, String> {
    let p = PathBuf::from(instance_dir);
    let app_clone = app.clone();
    let res = java_runtime::ensure_java_runtime(&p, move |progress, message| {
        let _ = app_clone.emit(
            "launcher://progress",
            ProgressEvent {
                scope: "java".to_string(),
                progress,
                message,
            },
        );
    })
    .await;

    match res {
        Ok(_) => Ok(true),
        Err(err) => {
            if java_runtime::find_system_java21().is_some() {
                Ok(true)
            } else {
                Err(err)
            }
        }
    }
}

#[tauri::command]
async fn sync_and_launch(
    app: AppHandle,
    state: State<'_, AppState>,
    cfg: LauncherConfig,
) -> Result<LaunchOutcome, String> {
    let mut cfg = cfg;
    cfg.validate();

    if !is_valid_username(&cfg.username) {
        return Err("Nombre inválido: usa 3–16 letras, números o _".to_string());
    }

    let _ = config::save_config(&cfg);

    let app_sync = app.clone();
    let sync_result = modpack_sync::sync_modpack(&cfg, true, move |progress, message| {
        let _ = app_sync.emit(
            "launcher://progress",
            ProgressEvent {
                scope: "launch".to_string(),
                progress,
                message,
            },
        );
    })
    .await?;

    cfg.installed_modpack_version = sync_result.modpack_version.clone();
    let _ = config::save_config(&cfg);

    let app_launch = app.clone();
    let launched = launcher::launch_game(&cfg, &sync_result.asset_index_id, move |msg| {
        let _ = app_launch.emit(
            "launcher://progress",
            ProgressEvent {
                scope: "launch".to_string(),
                progress: 0.99,
                message: msg,
            },
        );
    })
    .await?;

    state.game_running.store(true, Ordering::SeqCst);

    let flag_crash = Arc::clone(&state.game_running);
    let flag_exit = Arc::clone(&state.game_running);
    let app_crash = app.clone();
    let app_exit = app.clone();

    launcher::monitor_child_process(
        launched.child,
        launched.log_file,
        move |reason| {
            flag_crash.store(false, Ordering::SeqCst);
            if let Some(main_win) = app_crash.get_webview_window("main") {
                let _ = main_win.unminimize();
                let _ = main_win.show();
                let _ = main_win.set_focus();
            }
            let _ = app_crash.emit("launcher://game-crash", reason);
        },
        move || {
            flag_exit.store(false, Ordering::SeqCst);
            if let Some(main_win) = app_exit.get_webview_window("main") {
                let _ = main_win.unminimize();
                let _ = main_win.show();
                let _ = main_win.set_focus();
            }
            let _ = app_exit.emit("launcher://game-exit", ());
        },
    );

    // Show splash overlay window (350ms fade-in + 1.5s hold + 350ms fade-out)
    let app_splash = app.clone();
    let close_on_launch = cfg.close_on_launch;
    if let Some(main_win) = app.get_webview_window("main") {
        let _ = main_win.minimize();
    }
    if let Some(splash_win) = app.get_webview_window("splash") {
        let _ = splash_win.center();
        let _ = splash_win.show();
        let _ = splash_win.emit("launcher://play-splash", ());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2350));
            let _ = splash_win.hide();
            if close_on_launch {
                app_splash.exit(0);
            }
        });
    } else if close_on_launch {
        app.exit(0);
    }

    Ok(LaunchOutcome {
        process_started: true,
        status_message: launched.message,
        modpack_version: sync_result.modpack_version,
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            game_running: Arc::new(AtomicBool::new(false)),
        })
        .invoke_handler(tauri::generate_handler![
            load_launcher_config,
            save_launcher_config,
            get_default_config,
            get_system_memory,
            verify_play_password,
            ping_mc_server,
            fetch_latest_release_version,
            fetch_skin_avatar,
            open_discord,
            open_folder,
            verify_modpack_only,
            check_java_installed,
            ensure_java_runtime,
            sync_and_launch,
        ])
        .run(tauri::generate_context!())
        .expect("error while running DixeoLauncher");
}
