use crate::config::Config;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set to true by the UI to abort the request that is currently streaming.
pub static ABORT: AtomicBool = AtomicBool::new(false);

pub fn request_abort() {
    ABORT.store(true, Ordering::Relaxed);
}
pub fn clear_abort() {
    ABORT.store(false, Ordering::Relaxed);
}
pub fn aborted() -> bool {
    ABORT.load(Ordering::Relaxed)
}

#[derive(Clone, Debug)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

pub struct ChatResult {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Option<(u64, u64)>,
}

fn auth(mut req: ureq::Request, cfg: &Config) -> ureq::Request {
    if !cfg.api_key.is_empty() {
        req = req.set("Authorization", &format!("Bearer {}", cfg.api_key));
    }
    req
}

fn endpoint(cfg: &Config, path: &str) -> String {
    format!(
        "{}/{}",
        cfg.base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

/// GET /models -> (id, provider)
pub fn list_models(cfg: &Config) -> Result<Vec<(String, String)>, String> {
    let req = auth(ureq::get(&endpoint(cfg, "models")), cfg);
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            return Err(format!(
                "HTTP {}: {}",
                code,
                body.chars().take(300).collect::<String>()
            ));
        }
        Err(e) => return Err(format!("request failed: {e}")),
    };
    let v: Value = resp.into_json().map_err(|e| format!("bad JSON: {e}"))?;
    let arr = v["data"].as_array().cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap_or("").to_string(),
                m["owned_by"].as_str().unwrap_or("").to_string(),
            )
        })
        .filter(|(id, _)| !id.is_empty())
        .collect())
}

/// Stream a chat completion, calling `on_delta` for each content chunk.
pub fn chat_stream(
    cfg: &Config,
    messages: &Value,
    tools: &Value,
    on_delta: &mut dyn FnMut(&str),
) -> Result<ChatResult, String> {
    let body = json!({
        "model": cfg.model,
        "messages": messages,
        "stream": true,
        "stream_options": { "include_usage": true },
        "tools": tools,
        "tool_choice": "auto"
    });

    // retry 429 / 5xx a couple of times with a short backoff
    let mut resp = None;
    for attempt in 1..=3 {
        let call = auth(ureq::post(&endpoint(cfg, "chat/completions")), cfg)
            .set("Content-Type", "application/json")
            .send_json(body.clone());
        match call {
            Ok(r) => {
                resp = Some(r);
                break;
            }
            Err(ureq::Error::Status(code, r)) if (code == 429 || code >= 500) && attempt < 3 => {
                let retry_after = r
                    .header("retry-after")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(attempt as u64);
                std::thread::sleep(std::time::Duration::from_secs(retry_after.min(5)));
                continue;
            }
            Err(ureq::Error::Status(code, r)) => {
                let body = r.into_string().unwrap_or_default();
                let msg = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(|s| s.to_string()))
                    .unwrap_or_else(|| body.chars().take(400).collect());
                return Err(format!("API error HTTP {code}: {msg}"));
            }
            Err(e) => return Err(format!("request failed: {e}")),
        }
    }
    let resp = match resp {
        Some(r) => r,
        None => return Err("request failed after retries".into()),
    };

    let reader = BufReader::new(resp.into_reader());
    let mut content = String::new();
    let mut tool_calls: Vec<ToolCall> = Vec::new();
    let mut usage: Option<(u64, u64)> = None;

    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => return Err(format!("stream error: {e}")),
        };
        if ABORT.load(Ordering::Relaxed) {
            return Err("aborted".into());
        }
        if !line.starts_with("data:") {
            continue;
        }
        let payload = line[5..].trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        let v: Value = match serde_json::from_str(payload) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if v.get("usage").map(|u| !u.is_null()).unwrap_or(false) {
            let u = &v["usage"];
            let p = u["prompt_tokens"]
                .as_u64()
                .or_else(|| u["input_tokens"].as_u64())
                .unwrap_or(0);
            let c = u["completion_tokens"]
                .as_u64()
                .or_else(|| u["output_tokens"].as_u64())
                .unwrap_or(0);
            usage = Some((p, c));
        }
        let delta = &v["choices"][0]["delta"];
        if let Some(t) = delta["content"].as_str() {
            content.push_str(t);
            on_delta(t);
        }
        if let Some(arr) = delta["tool_calls"].as_array() {
            for tc in arr {
                let idx = tc["index"].as_u64().unwrap_or(0) as usize;
                while tool_calls.len() <= idx {
                    tool_calls.push(ToolCall {
                        id: String::new(),
                        name: String::new(),
                        arguments: String::new(),
                    });
                }
                let c = &mut tool_calls[idx];
                if let Some(id) = tc["id"].as_str() {
                    if !id.is_empty() {
                        c.id = id.to_string();
                    }
                }
                if let Some(n) = tc["function"]["name"].as_str() {
                    c.name.push_str(n);
                }
                if let Some(a) = tc["function"]["arguments"].as_str() {
                    c.arguments.push_str(a);
                }
            }
        }
    }

    Ok(ChatResult {
        content,
        tool_calls,
        usage,
    })
}
