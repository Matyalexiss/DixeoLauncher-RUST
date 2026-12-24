use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MIN_RAM_MB: u32 = 2048;
pub const MAX_RAM_MB: u32 = 16384;
pub const DEFAULT_RAM_MB: u32 = 4096;
pub const DEFAULT_WIDTH: u32 = 1280;
pub const DEFAULT_HEIGHT: u32 = 720;
pub const DEFAULT_UI_VOLUME: u32 = 80;
pub const DEFAULT_SERVER_ADDRESS: &str = "104.224.55.87:25565";
pub const DEFAULT_DISCORD_URL: &str = "https://discord.gg/bH7yfdatn";
pub const DEFAULT_MODPACK_VERSION: &str = "1.0.3-EVENTO";
pub const MINECRAFT_VERSION: &str = "1.21.4";
pub const DEFAULT_FABRIC_LOADER_VERSION: &str = "0.18.4";
pub const FABRIC_MAIN_CLASS: &str = "net.fabricmc.loader.impl.launch.knot.KnotClient";
/// Hash SHA-256 de la contraseña de acceso al pulsar JUGAR (nunca se guarda en texto plano).
/// Para cambiarla desde PowerShell:
///   $b = [Text.Encoding]::UTF8.GetBytes("NUEVA_CLAVE")
///   ([Security.Cryptography.SHA256]::Create().ComputeHash($b) | % { $_.ToString("x2") }) -join ""
pub const PLAY_ACCESS_PASSWORD_SHA256: &str =
    "8d2f17f61099398204e8766e9d158fe68f5d31aeba36c65caab391ad97492822";

pub fn resolve_launcher_root_dir() -> PathBuf {
    if let Ok(app_data) = std::env::var("APPDATA") {
        if !app_data.trim().is_empty() {
            return PathBuf::from(app_data).join(".dixeolauncher");
        }
    }
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        return PathBuf::from(home).join(".dixeolauncher");
    }
    PathBuf::from(".dixeolauncher")
}

pub fn resolve_default_instance_dir() -> String {
    resolve_launcher_root_dir()
        .join("instance")
        .to_string_lossy()
        .to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherConfig {
    #[serde(default)]
    pub username: String,
    #[serde(default = "default_ram_mb")]
    pub ram_mb: u32,
    #[serde(default = "resolve_default_instance_dir")]
    pub instance_directory: String,
    #[serde(default = "default_width")]
    pub resolution_width: u32,
    #[serde(default = "default_height")]
    pub resolution_height: u32,
    #[serde(default = "default_ui_volume_opt")]
    pub ui_volume: Option<u32>,
    #[serde(default)]
    pub close_on_launch: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default = "default_true_opt")]
    pub optimize_jvm: Option<bool>,
    #[serde(default = "default_discord_url")]
    pub discord_invite_url: String,
    #[serde(default = "default_server_address")]
    pub server_address: String,
    #[serde(default = "default_modpack_version")]
    pub installed_modpack_version: String,
}

fn default_ram_mb() -> u32 {
    DEFAULT_RAM_MB
}
fn default_width() -> u32 {
    DEFAULT_WIDTH
}
fn default_height() -> u32 {
    DEFAULT_HEIGHT
}
fn default_ui_volume_opt() -> Option<u32> {
    Some(DEFAULT_UI_VOLUME)
}
fn default_true_opt() -> Option<bool> {
    Some(true)
}
fn default_discord_url() -> String {
    DEFAULT_DISCORD_URL.to_string()
}
fn default_server_address() -> String {
    DEFAULT_SERVER_ADDRESS.to_string()
}
fn default_modpack_version() -> String {
    DEFAULT_MODPACK_VERSION.to_string()
}

impl Default for LauncherConfig {
    fn default() -> Self {
        Self {
            username: String::new(),
            ram_mb: DEFAULT_RAM_MB,
            instance_directory: resolve_default_instance_dir(),
            resolution_width: DEFAULT_WIDTH,
            resolution_height: DEFAULT_HEIGHT,
            ui_volume: Some(DEFAULT_UI_VOLUME),
            close_on_launch: false,
            fullscreen: false,
            optimize_jvm: Some(true),
            discord_invite_url: DEFAULT_DISCORD_URL.to_string(),
            server_address: DEFAULT_SERVER_ADDRESS.to_string(),
            installed_modpack_version: DEFAULT_MODPACK_VERSION.to_string(),
        }
    }
}

impl LauncherConfig {
    pub fn validate(&mut self) {
        let trimmed = self.username.trim();
        if trimmed == "Jugador" {
            self.username.clear();
        } else {
            self.username = trimmed.to_string();
        }

        if self.ram_mb < MIN_RAM_MB {
            self.ram_mb = MIN_RAM_MB;
        } else if self.ram_mb > MAX_RAM_MB {
            self.ram_mb = MAX_RAM_MB;
        }

        if self.instance_directory.trim().is_empty() {
            self.instance_directory = resolve_default_instance_dir();
        }

        if self.resolution_width < 640 {
            self.resolution_width = DEFAULT_WIDTH;
        }
        if self.resolution_height < 480 {
            self.resolution_height = DEFAULT_HEIGHT;
        }

        let vol = self.ui_volume.unwrap_or(DEFAULT_UI_VOLUME).min(100);
        self.ui_volume = Some(vol);

        self.discord_invite_url = DEFAULT_DISCORD_URL.to_string();

        if self.optimize_jvm.is_none() {
            self.optimize_jvm = Some(true);
        }

        let srv = self.server_address.trim();
        if srv.is_empty()
            || srv.eq_ignore_ascii_case("localhost")
            || srv.eq_ignore_ascii_case("kanosquidgames.ddns.net")
        {
            self.server_address = DEFAULT_SERVER_ADDRESS.to_string();
        } else {
            self.server_address = srv.to_string();
        }

        if self.installed_modpack_version.trim().is_empty() {
            self.installed_modpack_version = DEFAULT_MODPACK_VERSION.to_string();
        }
    }

    pub fn is_optimize_jvm(&self) -> bool {
        self.optimize_jvm.unwrap_or(true)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModpackManifest {
    #[serde(default = "default_modpack_version")]
    pub modpack_version: String,
    #[serde(default = "default_mc_version")]
    pub minecraft_version: String,
    #[serde(default = "default_fabric_version")]
    pub fabric_loader_version: String,
    #[serde(default = "default_server_address")]
    pub server_address: String,
    #[serde(default)]
    pub news_notice: String,
    #[serde(default)]
    pub mods: Vec<ModEntry>,
}

fn default_mc_version() -> String {
    MINECRAFT_VERSION.to_string()
}
fn default_fabric_version() -> String {
    DEFAULT_FABRIC_LOADER_VERSION.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModEntry {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub relative_path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressEvent {
    pub scope: String, // "launch" | "java" | "verify"
    pub progress: f64, // 0.0..1.0 or < 0.0 for indeterminate
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub online: bool,
    pub online_players: i32,
    pub max_players: i32,
    pub ping_ms: i64,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestReleaseInfo {
    pub tag: String,
    pub manifest_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemMemoryInfo {
    pub total_mb: u64,
    pub safe_max_mb: u32,
    pub recommended_mb: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub offline_mode: bool,
    pub verified_files: u32,
    pub downloaded_files: u32,
    pub modpack_version: String,
    pub asset_index_id: String,
    pub status_message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOutcome {
    pub process_started: bool,
    pub status_message: String,
    pub modpack_version: String,
}

pub fn format_clean_version(raw: &str, fallback: &str) -> String {
    let mut cleaned = raw.trim().replace("-EVENTO", "");
    if cleaned.starts_with('v') || cleaned.starts_with('V') {
        cleaned = cleaned[1..].trim().to_string();
    }
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

pub fn is_valid_username(username: &str) -> bool {
    let len = username.len();
    (3..=16).contains(&len) && username.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
