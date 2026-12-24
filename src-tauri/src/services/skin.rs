use crate::models::is_valid_username;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

static SKIN_CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

pub async fn fetch_avatar_data_url(raw_username: &str) -> Option<String> {
    let username = raw_username.trim();
    if !is_valid_username(username) {
        return None;
    }

    let key = username.to_ascii_lowercase();
    if let Ok(guard) = SKIN_CACHE.lock() {
        if let Some(map) = guard.as_ref() {
            if let Some(cached) = map.get(&key) {
                return Some(cached.clone());
            }
        }
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(4))
        .user_agent("DixeoLauncher/1.0")
        .build()
        .ok()?;

    let urls = [
        format!("https://mc-heads.net/avatar/{username}/64"),
        format!("https://minotar.net/helm/{username}/64.png"),
    ];

    for url in urls {
        if let Ok(resp) = client.get(&url).send().await {
            if resp.status().is_success() {
                if let Ok(bytes) = resp.bytes().await {
                    if bytes.len() >= 32 {
                        let b64 = STANDARD.encode(&bytes);
                        let data_url = format!("data:image/png;base64,{b64}");
                        if let Ok(mut guard) = SKIN_CACHE.lock() {
                            guard
                                .get_or_insert_with(HashMap::new)
                                .insert(key, data_url.clone());
                        }
                        return Some(data_url);
                    }
                }
            }
        }
    }

    None
}
