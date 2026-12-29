use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Config {
    #[serde(rename = "apiKey", default)]
    pub api_key: String,
    #[serde(rename = "baseUrl", default)]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub theme: String,
}

pub fn home() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."))
}

pub fn pine_dir() -> PathBuf {
    home().join(".pine")
}

pub fn config_path() -> PathBuf {
    pine_dir().join("config.json")
}

pub fn load() -> Config {
    let mut c: Config = std::fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    // Saved connection (from /connect) wins over the ambient OPENAI_* env;
    // PINE_* env still overrides everything.
    // priority: PINE_* env  >  saved config file  >  OPENAI_* env
    if let Ok(k) = std::env::var("PINE_API_KEY") {
        if !k.is_empty() {
            c.api_key = k;
        }
    }
    if c.api_key.is_empty() {
        if let Ok(k) = std::env::var("OPENAI_API_KEY") {
            c.api_key = k;
        }
    }
    if let Ok(u) = std::env::var("PINE_BASE_URL") {
        if !u.is_empty() {
            c.base_url = u;
        }
    }
    if c.base_url.is_empty() {
        if let Ok(u) = std::env::var("OPENAI_BASE_URL").or_else(|_| std::env::var("OPENAI_API_BASE")) {
            c.base_url = u;
        }
    }
    if let Ok(m) = std::env::var("PINE_MODEL") {
        if !m.is_empty() {
            c.model = m;
        }
    }
    if c.base_url.is_empty() {
        c.base_url = "https://api.openai.com/v1".into();
    }
    if c.model.is_empty() {
        c.model = "gpt-4o-mini".into();
    }
    c
}

pub fn save(c: &Config) {
    let _ = std::fs::create_dir_all(pine_dir());
    if let Ok(s) = serde_json::to_string_pretty(c) {
        let _ = std::fs::write(config_path(), s);
    }
}
