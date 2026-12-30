// Conversations saved to ~/.pine/sessions/<id>.json
use crate::config::pine_dir;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct Session {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "updatedAt", default)]
    pub updated_at: u64,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub turns: usize,
    #[serde(default)]
    pub messages: Vec<Value>,
}

pub fn dir() -> PathBuf {
    pine_dir().join("sessions")
}

pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("s{:x}", nanos)
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Title from the first user message.
pub fn title_of(messages: &[Value]) -> String {
    for m in messages {
        if m["role"] == "user" {
            if let Some(s) = m["content"].as_str() {
                let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
                return if t.chars().count() > 48 {
                    format!("{}…", t.chars().take(47).collect::<String>())
                } else {
                    t
                };
            }
        }
    }
    "New session".into()
}

pub fn save(s: &Session) {
    let _ = std::fs::create_dir_all(dir());
    if let Ok(text) = serde_json::to_string_pretty(s) {
        let _ = std::fs::write(dir().join(format!("{}.json", s.id)), text);
    }
}

pub fn load(id: &str) -> Option<Session> {
    let text = std::fs::read_to_string(dir().join(format!("{id}.json"))).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn delete(id: &str) -> bool {
    std::fs::remove_file(dir().join(format!("{id}.json"))).is_ok()
}

pub fn list() -> Vec<Session> {
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(dir()) {
        Ok(e) => e,
        Err(_) => return out,
    };
    for e in entries.filter_map(|e| e.ok()) {
        if let Ok(text) = std::fs::read_to_string(e.path()) {
            if let Ok(s) = serde_json::from_str::<Session>(&text) {
                out.push(s);
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

#[cfg(test)]
mod tests {
    use super::title_of;
    use serde_json::json;

    #[test]
    fn title_from_first_user_message() {
        let msgs = vec![
            json!({"role":"system","content":"sys"}),
            json!({"role":"user","content":"  fix   the build "}),
        ];
        assert_eq!(title_of(&msgs), "fix the build");
    }

    #[test]
    fn long_titles_are_truncated() {
        let msgs = vec![json!({"role":"user","content":"x".repeat(80)})];
        let t = title_of(&msgs);
        assert!(t.chars().count() <= 48);
        assert!(t.ends_with('…'));
    }
}

#[cfg(test)]
mod roundtrip {
    use super::*;
    use serde_json::json;

    #[test]
    fn save_load_delete() {
        let id = format!("test-{}", std::process::id());
        let s = Session {
            id: id.clone(),
            title: "unit test".into(),
            updated_at: 1,
            model: "m".into(),
            turns: 1,
            messages: vec![json!({"role":"user","content":"hi"})],
        };
        save(&s);
        let back = load(&id).expect("session saved");
        assert_eq!(back.title, "unit test");
        assert_eq!(back.messages.len(), 1);
        assert!(list().iter().any(|x| x.id == id));
        assert!(delete(&id));
        assert!(load(&id).is_none());
    }
}
