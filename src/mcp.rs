// Minimal MCP client over stdio (JSON-RPC 2.0, newline-delimited),
// reading the same ~/.pine/mcp.json as the JavaScript build.
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

pub fn config_path() -> PathBuf {
    crate::config::pine_dir().join("mcp.json")
}

pub struct McpServer {
    pub name: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    pub tools: Vec<(String, String, Value)>, // name, description, schema
}

impl McpServer {
    pub fn connect(name: &str, def: &Value) -> Result<Self, String> {
        let command = def["command"]
            .as_str()
            .ok_or_else(|| format!("{name}: no \"command\" in mcp.json"))?;
        let args: Vec<String> = def["args"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        let mut cmd = Command::new(command);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(env) = def["env"].as_object() {
            for (k, v) in env {
                if let Some(s) = v.as_str() {
                    cmd.env(k, s);
                }
            }
        }

        let mut child = cmd.spawn().map_err(|e| format!("{name}: {e}"))?;
        let stdin = child.stdin.take().ok_or("no stdin")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no stdout")?);

        let mut server = McpServer {
            name: name.to_string(),
            child,
            stdin,
            stdout,
            next_id: 1,
            tools: Vec::new(),
        };

        server.request(
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "clientInfo": { "name": "pine", "version": crate::VERSION }
            }),
        )?;
        let _ = server.notify("notifications/initialized", json!({}));
        let listed = server.request("tools/list", json!({}))?;
        if let Some(arr) = listed["tools"].as_array() {
            for t in arr {
                let tool_name = t["name"].as_str().unwrap_or("").to_string();
                if tool_name.is_empty() {
                    continue;
                }
                server.tools.push((
                    tool_name,
                    t["description"].as_str().unwrap_or("").to_string(),
                    t["inputSchema"].clone(),
                ));
            }
        }
        Ok(server)
    }

    fn notify(&mut self, method: &str, params: Value) -> Result<(), String> {
        let line = json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string();
        writeln!(self.stdin, "{line}").map_err(|e| e.to_string())?;
        let _ = self.stdin.flush();
        Ok(())
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let line =
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string();
        writeln!(self.stdin, "{line}").map_err(|e| e.to_string())?;
        let _ = self.stdin.flush();

        loop {
            let mut buf = String::new();
            let n = self.stdout.read_line(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                return Err(format!("{}: server closed", self.name));
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() {
                continue;
            }
            let msg: Value = match serde_json::from_str(trimmed) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if msg["id"].as_u64() == Some(id) {
                if let Some(err) = msg.get("error") {
                    return Err(err["message"].as_str().unwrap_or("mcp error").to_string());
                }
                return Ok(msg["result"].clone());
            }
        }
    }

    pub fn call(&mut self, tool: &str, args: &Value) -> Result<String, String> {
        let res = self.request("tools/call", json!({ "name": tool, "arguments": args }))?;
        let text = res["content"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|c| match c["type"].as_str() {
                        Some("text") => c["text"].as_str().unwrap_or("").to_string(),
                        other => format!("[{}]", other.unwrap_or("content")),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        if res["isError"].as_bool().unwrap_or(false) {
            Ok(format!("Error: {text}"))
        } else if text.trim().is_empty() {
            Ok("(no output)".into())
        } else {
            Ok(text)
        }
    }

    pub fn close(&mut self) {
        let _ = self.child.kill();
    }
}

/// Number of configured MCP servers (no connections made).
pub fn configured_count() -> usize {
    let text = match std::fs::read_to_string(config_path()) {
        Ok(t) => t,
        Err(_) => return 0,
    };
    let cfg: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return 0,
    };
    cfg.get("mcpServers")
        .or_else(|| cfg.get("servers"))
        .and_then(|d| d.as_object())
        .map(|m| m.len())
        .unwrap_or(0)
}

pub struct McpManager {
    pub servers: Vec<McpServer>,
    pub errors: Vec<(String, String)>,
}

impl McpManager {
    pub fn load() -> Self {
        let mut mgr = McpManager {
            servers: Vec::new(),
            errors: Vec::new(),
        };
        let text = match std::fs::read_to_string(config_path()) {
            Ok(t) => t,
            Err(_) => return mgr,
        };
        let cfg: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => return mgr,
        };
        let defs = cfg.get("mcpServers").or_else(|| cfg.get("servers"));
        if let Some(map) = defs.and_then(|d| d.as_object()) {
            for (name, def) in map {
                match McpServer::connect(name, def) {
                    Ok(s) => mgr.servers.push(s),
                    Err(e) => mgr.errors.push((name.clone(), e)),
                }
            }
        }
        mgr
    }

    /// OpenAI tool definitions for every MCP tool.
    pub fn definitions(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for s in &self.servers {
            for (tool, desc, schema) in &s.tools {
                let params = if schema.is_object() {
                    schema.clone()
                } else {
                    json!({ "type": "object", "properties": {} })
                };
                out.push(json!({
                    "type": "function",
                    "function": {
                        "name": tool_name(&s.name, tool),
                        "description": format!("[mcp:{}] {}", s.name, desc),
                        "parameters": params
                    }
                }));
            }
        }
        out
    }

    /// Returns None when the name is not an MCP tool.
    pub fn call(&mut self, full: &str, args: &Value) -> Option<String> {
        for s in &mut self.servers {
            let matched: Option<String> = s
                .tools
                .iter()
                .map(|(t, _, _)| t.clone())
                .find(|t| tool_name(&s.name, t) == full);
            if let Some(tool) = matched {
                return Some(match s.call(&tool, args) {
                    Ok(t) => t,
                    Err(e) => format!("Error: {e}"),
                });
            }
        }
        None
    }
}

pub fn tool_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let full = format!("mcp__{}__{}", clean(server), clean(tool));
    full.chars().take(64).collect()
}

#[cfg(test)]
mod tests {
    use super::tool_name;

    #[test]
    fn tool_names_are_sanitised() {
        assert_eq!(tool_name("mock", "add"), "mcp__mock__add");
        assert_eq!(
            tool_name("my server", "do.thing"),
            "mcp__my_server__do_thing"
        );
        assert!(tool_name("x", &"a".repeat(100)).len() <= 64);
    }
}
