use crate::models::MINECRAFT_VERSION;
use futures_util::stream::{self, StreamExt};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MOJANG_VERSION_MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const RESOURCES_BASE_URL: &str = "https://resources.download.minecraft.net/";
const PARALLEL_REQUESTS: usize = 16;

pub fn resolve_installed_asset_index_id(instance_dir: &Path) -> String {
    let indexes = instance_dir.join("assets").join("indexes");
    if indexes.join("17.json").is_file() {
        return "17".to_string();
    }
    if indexes.join("19.json").is_file() {
        return "19".to_string();
    }
    if let Some((id, _)) = read_asset_index_meta_from_local_version(instance_dir) {
        return id;
    }
    "17".to_string()
}

pub async fn sync_assets<F>(instance_dir: &Path, progress: F) -> Result<String, String>
where
    F: Fn(f64, String) + Send + Sync + 'static,
{
    let progress = Arc::new(progress);
    let assets_dir = instance_dir.join("assets");
    let indexes_dir = assets_dir.join("indexes");
    let objects_dir = assets_dir.join("objects");
    fs::create_dir_all(&indexes_dir).map_err(|e| format!("Error creando assets/indexes: {e}"))?;
    fs::create_dir_all(&objects_dir).map_err(|e| format!("Error creando assets/objects: {e}"))?;

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .map_err(|e| format!("Error creando cliente HTTP: {e}"))?;

    let (index_id, index_file) =
        resolve_and_ensure_asset_index(&client, instance_dir, &indexes_dir, &progress).await?;

    let index_text = fs::read_to_string(&index_file)
        .map_err(|e| format!("Error leyendo índice de assets: {e}"))?;
    let hashes = parse_asset_hashes(&index_text);

    if hashes.is_empty() {
        progress(1.0, "Assets verificados.".to_string());
        return Ok(index_id);
    }

    let missing: Vec<String> = hashes
        .into_iter()
        .filter(|h| {
            if h.len() < 4 {
                return false;
            }
            let prefix = &h[..2];
            !objects_dir.join(prefix).join(h).is_file()
        })
        .collect();

    if missing.is_empty() {
        progress(1.0, "Assets verificados.".to_string());
        return Ok(index_id);
    }

    let total = missing.len();
    let completed = Arc::new(AtomicUsize::new(0));
    let objects_dir = Arc::new(objects_dir);

    stream::iter(missing)
        .for_each_concurrent(PARALLEL_REQUESTS, |hash| {
            let client = client.clone();
            let objects_dir = Arc::clone(&objects_dir);
            let completed = Arc::clone(&completed);
            let progress = Arc::clone(&progress);
            async move {
                let prefix = &hash[..2];
                let target = objects_dir.join(prefix).join(&hash);
                if !target.is_file() {
                    if let Some(parent) = target.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let url = format!("{RESOURCES_BASE_URL}{prefix}/{hash}");
                    let _ = download_atomic(&client, &url, &target).await;
                }
                let current = completed.fetch_add(1, Ordering::Relaxed) + 1;
                if current % 25 == 0 || current == total {
                    progress(
                        current as f64 / total as f64,
                        format!("Sincronizando Assets [{current}/{total}]"),
                    );
                }
            }
        })
        .await;

    Ok(index_id)
}

async fn resolve_and_ensure_asset_index<F>(
    client: &reqwest::Client,
    instance_dir: &Path,
    indexes_dir: &Path,
    progress: &Arc<F>,
) -> Result<(String, PathBuf), String>
where
    F: Fn(f64, String) + Send + Sync,
{
    let idx17 = indexes_dir.join("17.json");
    if idx17.is_file() {
        return Ok(("17".to_string(), idx17));
    }
    let idx19 = indexes_dir.join("19.json");
    if idx19.is_file() {
        return Ok(("19".to_string(), idx19));
    }

    let meta = match read_asset_index_meta_from_local_version(instance_dir) {
        Some(m) => Some(m),
        None => {
            progress(0.02, "Consultando índice de assets 1.21.4...".to_string());
            fetch_asset_index_meta_from_mojang(client).await.ok().flatten()
        }
    };

    let (index_id, url_opt) = match meta {
        Some((id, url)) => (id, Some(url)),
        None => ("19".to_string(), None),
    };

    let target_file = indexes_dir.join(format!("{index_id}.json"));
    if !target_file.is_file() {
        if let Some(url) = url_opt {
            progress(0.04, format!("Descargando índice de assets ({index_id})..."));
            download_atomic(client, &url, &target_file).await?;
        }
    }

    if !target_file.is_file() {
        return Err("No se pudo obtener el índice de assets de Mojang para 1.21.4".to_string());
    }

    Ok((index_id, target_file))
}

fn read_asset_index_meta_from_local_version(instance_dir: &Path) -> Option<(String, String)> {
    let vanilla_json = instance_dir
        .join("versions")
        .join(MINECRAFT_VERSION)
        .join(format!("{MINECRAFT_VERSION}.json"));
    let text = fs::read_to_string(vanilla_json).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let ai = val.get("assetIndex")?;
    let id = ai.get("id")?.as_str()?.to_string();
    let url = ai.get("url")?.as_str()?.to_string();
    Some((id, url))
}

async fn fetch_asset_index_meta_from_mojang(
    client: &reqwest::Client,
) -> Result<Option<(String, String)>, String> {
    let manifest: Value = client
        .get(MOJANG_VERSION_MANIFEST_URL)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let versions = manifest.get("versions").and_then(|v| v.as_array());
    let version_url = versions.and_then(|arr| {
        arr.iter().find_map(|item| {
            let id = item.get("id")?.as_str()?;
            if id == MINECRAFT_VERSION {
                item.get("url")?.as_str().map(|s| s.to_string())
            } else {
                None
            }
        })
    });

    let Some(url) = version_url else {
        return Ok(None);
    };

    let version_json: Value = client
        .get(&url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    if let Some(ai) = version_json.get("assetIndex") {
        let id = ai.get("id").and_then(|v| v.as_str()).map(|s| s.to_string());
        let aurl = ai.get("url").and_then(|v| v.as_str()).map(|s| s.to_string());
        if let (Some(id), Some(aurl)) = (id, aurl) {
            return Ok(Some((id, aurl)));
        }
    }
    Ok(None)
}

fn parse_asset_hashes(json_text: &str) -> Vec<String> {
    let Ok(val) = serde_json::from_str::<Value>(json_text) else {
        return Vec::new();
    };
    let Some(objects) = val.get("objects").and_then(|v| v.as_object()) else {
        return Vec::new();
    };
    objects
        .values()
        .filter_map(|v| v.get("hash").and_then(|h| h.as_str()).map(|s| s.to_string()))
        .collect()
}

async fn download_atomic(client: &reqwest::Client, url: &str, target: &Path) -> Result<(), String> {
    let resp = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} descargando asset {url}", resp.status().as_u16()));
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    let temp = target.with_extension("part");
    fs::write(&temp, &bytes).map_err(|e| e.to_string())?;
    fs::rename(&temp, target).map_err(|e| e.to_string())?;
    Ok(())
}
