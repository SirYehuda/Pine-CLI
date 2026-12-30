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
    #[serde(rename = "pinnedModels", default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(rename = "fallbackModels", default)]
    pub fallbacks: Vec<String>,
    #[serde(rename = "formatCommand", default)]
    pub format_command: String,
    #[serde(rename = "recentModels", default)]
    pub recent: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Permissions {
    #[serde(default = "default_perm")]
    pub edit: String,
    #[serde(default = "default_perm")]
    pub bash: String,
}

fn default_perm() -> String {
    "ask".into()
}

impl Default for Permissions {
    fn default() -> Self {
        Permissions {
            edit: "ask".into(),
            bash: "ask".into(),
        }
    }
}

impl Permissions {
    /// "allow" skips the prompt, "deny" blocks, "ask" prompts.
    pub fn allows(&self, category: &str) -> bool {
        let p = if category == "bash" {
            &self.bash
        } else {
            &self.edit
        };
        p == "allow"
    }
    pub fn denies(&self, category: &str) -> bool {
        let p = if category == "bash" {
            &self.bash
        } else {
            &self.edit
        };
        p == "deny"
    }
    pub fn cycle(&mut self, category: &str) -> String {
        let next = {
            let cur = if category == "bash" {
                &self.bash
            } else {
                &self.edit
            };
            match cur.as_str() {
                "ask" => "allow",
                "allow" => "deny",
                _ => "ask",
            }
        };
        if category == "bash" {
            self.bash = next.into()
        } else {
            self.edit = next.into()
        }
        next.to_string()
    }
}

pub fn home() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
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
        if let Ok(u) =
            std::env::var("OPENAI_BASE_URL").or_else(|_| std::env::var("OPENAI_API_BASE"))
        {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_cycle() {
        let mut p = Permissions::default();
        assert_eq!(p.edit, "ask");
        assert!(!p.allows("edit"));
        if p.cycle("edit") == "allow" {
            assert!(p.allows("edit"));
        }
        p.cycle("edit"); // -> deny
        assert!(p.denies("edit"));
        p.cycle("edit"); // -> ask
        assert_eq!(p.edit, "ask");
    }

    #[test]
    fn permissions_serialize() {
        let p = Permissions {
            edit: "allow".into(),
            bash: "deny".into(),
        };
        let json = serde_json::to_string(&p).unwrap();
        let back: Permissions = serde_json::from_str(&json).unwrap();
        assert_eq!(back.edit, "allow");
        assert_eq!(back.bash, "deny");
    }
}
