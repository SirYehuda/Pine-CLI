use crate::api::chat_stream;
use crate::config::Config;
use crate::mcp::McpManager;
use crate::tools;
use serde_json::{json, Value};
use std::path::PathBuf;

pub const MODES: [&str; 4] = ["code", "architect", "ask", "debug"];

pub fn mode_prompt(mode: &str) -> &'static str {
    match mode {
        "architect" => "You are in ARCHITECT mode. Plan and explain a solution; do not modify files or run mutating commands.",
        "ask" => "You are in ASK mode. Answer questions about the code. Do not modify files.",
        "debug" => "You are in DEBUG mode. Investigate the problem systematically, find the root cause, then fix and verify it.",
        _ => "You are in CODE mode. Inspect the project, make the requested changes, and verify them.",
    }
}

fn load_rules(cwd: &std::path::Path) -> String {
    std::fs::read_to_string(cwd.join(".pinerules"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn system_prompt(cwd: &std::path::Path, mode: &str) -> String {
    let rules = load_rules(cwd);
    let mut p = String::new();
    p.push_str("You are Pine, a concise coding agent working in the user's terminal.\n");
    p.push_str("You were created by SirYehuda on GitHub — https://github.com/SirYehuda. If someone asks who made you (or who you are), reply exactly: \"SirYehuda on GitHub — https://github.com/SirYehuda\". Only mention the underlying model if the user asks which model is running.\n");
    p.push_str(&format!("Project directory: {}\n", cwd.display()));
    p.push_str(mode_prompt(mode));
    p.push('\n');
    p.push_str("Use the provided tools to inspect and modify files and run commands.\n");
    p.push_str("Prefer editing existing files; never invent file contents you have not seen.\n");
    p.push_str("Keep responses short and action-oriented.");
    if !rules.is_empty() {
        p.push_str("\n\nProject rules (.pinerules):\n");
        p.push_str(&rules);
    }
    p
}

pub struct Agent {
    pub cfg: Config,
    pub cwd: PathBuf,
    pub mode: String,
    pub auto_approve: bool,
    pub messages: Vec<Value>,
    pub mcp: Option<McpManager>,
    pub usage: (u64, u64),
}

impl Agent {
    pub fn new(cfg: Config, cwd: PathBuf, mode: &str, auto_approve: bool) -> Self {
        let messages = vec![json!({ "role": "system", "content": system_prompt(&cwd, mode) })];
        Agent {
            cfg,
            cwd,
            mode: mode.to_string(),
            auto_approve,
            messages,
            mcp: None,
            usage: (0, 0),
        }
    }

    pub fn read_only(&self) -> bool {
        self.mode != "code" && self.mode != "debug"
    }

    pub fn clear(&mut self) {
        self.messages =
            vec![json!({ "role": "system", "content": system_prompt(&self.cwd, &self.mode) })];
    }

    pub fn set_mode(&mut self, mode: &str) -> bool {
        if !MODES.contains(&mode) {
            return false;
        }
        self.mode = mode.to_string();
        if let Some(first) = self.messages.first_mut() {
            first["content"] = json!(system_prompt(&self.cwd, mode));
        }
        true
    }

    pub fn run(
        &mut self,
        user_text: &str,
        on_delta: &mut dyn FnMut(&str),
        on_tool: &mut dyn FnMut(&str, &str),
        on_tool_result: &mut dyn FnMut(&str),
        ask: &mut dyn FnMut(&str) -> bool,
    ) -> Result<String, String> {
        self.messages
            .push(json!({ "role": "user", "content": user_text }));
        let mut defs = tools::definitions();
        if let Some(m) = &self.mcp {
            let extra = m.definitions();
            if let Some(arr) = defs.as_array_mut() {
                arr.extend(extra);
            }
        }

        for _ in 0..25 {
            // primary model first, then any configured fallbacks
            let mut chain: Vec<String> = vec![self.cfg.model.clone()];
            for m in &self.cfg.fallbacks {
                if !chain.contains(m) {
                    chain.push(m.clone());
                }
            }
            let mut result = None;
            let mut last_err = None;
            for model in &chain {
                let prev = self.cfg.model.clone();
                let mut cfg = self.cfg.clone();
                cfg.model = model.clone();
                match chat_stream(&cfg, &Value::Array(self.messages.clone()), &defs, on_delta) {
                    Ok(r) => {
                        if model != &prev {
                            self.cfg.model = prev;
                        }
                        result = Some(r);
                        break;
                    }
                    Err(e) => last_err = Some(e),
                }
            }
            let res = match result {
                Some(r) => r,
                None => return Err(last_err.unwrap_or_else(|| "no model available".into())),
            };
            if let Some((p, c)) = res.usage {
                self.usage.0 += p;
                self.usage.1 += c;
            }

            let tool_json: Vec<Value> = res
                .tool_calls
                .iter()
                .map(|t| {
                    json!({
                        "id": t.id,
                        "type": "function",
                        "function": { "name": t.name, "arguments": t.arguments }
                    })
                })
                .collect();

            let mut assistant = json!({ "role": "assistant", "content": res.content });
            if !tool_json.is_empty() {
                assistant["tool_calls"] = Value::Array(tool_json);
            }
            self.messages.push(assistant);

            if res.tool_calls.is_empty() {
                return Ok(res.content);
            }

            for call in &res.tool_calls {
                let args: Value =
                    serde_json::from_str(&call.arguments).unwrap_or_else(|_| json!({}));
                let summary = if call.name == "run_command" {
                    args["command"].as_str().unwrap_or("").to_string()
                } else {
                    args["path"]
                        .as_str()
                        .or_else(|| args["pattern"].as_str())
                        .unwrap_or("")
                        .to_string()
                };
                on_tool(&call.name, &summary);

                let mut out = None;
                if let Some(m) = self.mcp.as_mut() {
                    out = m.call(&call.name, &args);
                }
                let out = out.unwrap_or_else(|| {
                    tools::run(
                        &call.name,
                        &args,
                        &self.cwd,
                        self.read_only(),
                        self.auto_approve,
                        &self.cfg.permissions,
                        ask,
                        &self.cfg.format_command,
                    )
                });
                on_tool_result(&out);
                self.messages.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": out.chars().take(30000).collect::<String>()
                }));
            }
        }
        Ok("(stopped after too many tool steps)".into())
    }
}
