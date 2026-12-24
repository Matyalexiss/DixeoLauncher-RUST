use crate::models::{resolve_launcher_root_dir, LauncherConfig};
use std::fs;
use std::path::PathBuf;

const CONFIG_FILE_NAME: &str = "launcher_config.json";

pub fn config_file_path() -> PathBuf {
    resolve_launcher_root_dir().join(CONFIG_FILE_NAME)
}

pub fn load_config() -> LauncherConfig {
    let path = config_file_path();
    if path.is_file() {
        if let Ok(content) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = serde_json::from_str::<LauncherConfig>(&content) {
                parsed.validate();
                return parsed;
            }
        }
    }

    let mut defaults = LauncherConfig::default();
    defaults.validate();
    let _ = save_config(&defaults);
    defaults
}

pub fn save_config(config: &LauncherConfig) -> Result<(), String> {
    let mut snapshot = config.clone();
    snapshot.validate();
    let path = config_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Error creando directorio de config: {e}"))?;
    }
    let json = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| format!("Error serializando configuración: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Error guardando launcher_config.json: {e}"))
}
