use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn def(name: &str, desc: &str, params: Value, required: &[&str]) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": name,
            "description": desc,
            "parameters": { "type": "object", "properties": params, "required": required }
        }
    })
}

pub fn definitions() -> Value {
    json!([
        def(
            "list_files",
            "List files in the project directory tree.",
            json!({ "path": { "type": "string" }, "depth": { "type": "integer" } }),
            &[]
        ),
        def(
            "read_file",
            "Read a text file with line numbers.",
            json!({ "path": { "type": "string" }, "offset": { "type": "integer" }, "limit": { "type": "integer" } }),
            &["path"]
        ),
        def(
            "write_file",
            "Create or overwrite a file with the given content.",
            json!({ "path": { "type": "string" }, "content": { "type": "string" } }),
            &["path", "content"]
        ),
        def(
            "edit_file",
            "Replace an exact text block in a file.",
            json!({ "path": { "type": "string" }, "old_text": { "type": "string" }, "new_text": { "type": "string" } }),
            &["path", "old_text", "new_text"]
        ),
        def(
            "search_files",
            "Search file contents for a text or regex pattern.",
            json!({ "pattern": { "type": "string" }, "path": { "type": "string" } }),
            &["pattern"]
        ),
        def(
            "run_command",
            "Run a shell command in the project directory and return its output.",
            json!({ "command": { "type": "string" } }),
            &["command"]
        )
    ])
}

pub fn backup_dir() -> std::path::PathBuf {
    crate::config::pine_dir().join("backups").join("last")
}

fn backup(root: &Path, file: &Path) {
    if !file.exists() {
        return;
    }
    let rel = file.strip_prefix(root).unwrap_or(file);
    let dest = backup_dir().join(rel);
    if let Some(parent) = dest.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::copy(file, dest);
}

fn normalize(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn inside(root: &Path, p: &Path) -> bool {
    let r = normalize(root);
    let q = normalize(p);
    q == r || q.starts_with(&r)
}

fn resolve(root: &Path, p: &str) -> PathBuf {
    let path = Path::new(p);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn walk(dir: &Path, level: usize, depth: usize, prefix: &str, out: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    let mut items: Vec<_> = entries.filter_map(|e| e.ok()).collect();
    items.sort_by_key(|e| e.file_name());
    items.truncate(80);
    for e in items {
        let name = e.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "node_modules" || name == "target" {
            continue;
        }
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        out.push(format!(
            "{}{}{}",
            prefix,
            name,
            if is_dir { "/" } else { "" }
        ));
        if is_dir && level < depth {
            walk(&e.path(), level + 1, depth, &format!("{}  ", prefix), out);
        }
    }
}

/// Flat list of project files (for @-mentions completion).
pub fn list_files(root: &Path, limit: usize) -> Vec<String> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>, limit: usize) {
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return,
        };
        let mut items: Vec<_> = entries.filter_map(|e| e.ok()).collect();
        items.sort_by_key(|e| e.file_name());
        for e in items {
            if out.len() >= limit {
                return;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if matches!(
                name.as_str(),
                ".git" | "node_modules" | "target" | "dist" | "build" | ".pine"
            ) {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                walk(&e.path(), &rel, out, limit);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, "", &mut out, limit);
    out
}

/// Run the configured formatter (e.g. "cargo fmt -- {file}") after an edit.
fn run_formatter(cmd: &str, root: &Path, file: &Path) {
    if cmd.trim().is_empty() {
        return;
    }
    let quoted = format!("{}", file.display());
    let full = cmd.replace("{file}", &quoted);
    let _ = Command::new("sh")
        .arg("-c")
        .arg(full)
        .current_dir(root)
        .output();
}

/// Execute a tool. `ask` is called for mutating tools; returns its answer.
pub fn run(
    name: &str,
    args: &Value,
    root: &Path,
    read_only: bool,
    auto_approve: bool,
    perms: &crate::config::Permissions,
    ask: &mut dyn FnMut(&str) -> bool,
    format_cmd: &str,
) -> String {
    let s = |k: &str| args[k].as_str().unwrap_or("").to_string();
    let root_c = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let root = root_c.as_path();

    if read_only && matches!(name, "write_file" | "edit_file" | "run_command") {
        return format!("Error: {name} is disabled in this mode (read-only).");
    }
    let category = match name {
        "run_command" => "bash",
        "write_file" | "edit_file" => "edit",
        _ => "",
    };
    if !category.is_empty() && perms.denies(category) {
        return format!("{name} denied: permission for \"{category}\" is set to deny.");
    }

    match name {
        "list_files" => {
            let path_arg = s("path");
            let dir = resolve(root, if path_arg.is_empty() { "." } else { &path_arg });
            if !inside(root, &dir) {
                return "Error: path is outside the project directory".into();
            }
            let depth = args["depth"].as_u64().unwrap_or(2).clamp(1, 4) as usize;
            let mut out = Vec::new();
            walk(&dir, 1, depth, "", &mut out);
            if out.is_empty() {
                "(empty)".into()
            } else {
                out.join("\n")
            }
        }
        "read_file" => {
            let file = resolve(root, &s("path"));
            if !inside(root, &file) {
                return "Error: path is outside the project directory".into();
            }
            match fs::read_to_string(&file) {
                Ok(text) => {
                    let start = args["offset"].as_u64().unwrap_or(1).max(1) as usize;
                    let limit = args["limit"].as_u64().unwrap_or(250).clamp(1, 2000) as usize;
                    text.lines()
                        .skip(start - 1)
                        .take(limit)
                        .enumerate()
                        .map(|(i, l)| format!("{}: {}", start + i, l))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                Err(e) => format!("Error: {e}"),
            }
        }
        "write_file" => {
            let file = resolve(root, &s("path"));
            if !inside(root, &file) {
                return "Error: path is outside the project directory".into();
            }
            let content = s("content");
            if !auto_approve
                && !perms.allows(category)
                && !ask(&format!(
                    "Write {} ({} chars)?",
                    file.display(),
                    content.len()
                ))
            {
                return "Skipped by user".into();
            }
            backup(root, &file);
            if let Some(parent) = file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&file, &content) {
                Ok(_) => {
                    run_formatter(format_cmd, root, &file);
                    format!("Wrote {} bytes to {}", content.len(), file.display())
                }
                Err(e) => format!("Error: {e}"),
            }
        }
        "edit_file" => {
            let file = resolve(root, &s("path"));
            if !inside(root, &file) {
                return "Error: path is outside the project directory".into();
            }
            let old = s("old_text");
            let new = s("new_text");
            if !auto_approve
                && !perms.allows(category)
                && !ask(&format!("Edit {}?", file.display()))
            {
                return "Skipped by user".into();
            }
            backup(root, &file);
            match fs::read_to_string(&file) {
                Ok(text) => {
                    if !text.contains(&old) {
                        return "Error: old_text not found in file".into();
                    }
                    let replaced = text.replacen(&old, &new, 1);
                    match fs::write(&file, replaced) {
                        Ok(_) => {
                            run_formatter(format_cmd, root, &file);
                            format!("Edited {}", file.display())
                        }
                        Err(e) => format!("Error: {e}"),
                    }
                }
                Err(e) => format!("Error: {e}"),
            }
        }
        "search_files" => {
            let pat = s("pattern");
            let path_arg = s("path");
            let dir = resolve(root, if path_arg.is_empty() { "." } else { &path_arg });
            if !inside(root, &dir) {
                return "Error: path is outside the project directory".into();
            }
            let mut hits = Vec::new();
            fn scan(dir: &Path, pat: &str, hits: &mut Vec<String>) {
                let entries = match fs::read_dir(dir) {
                    Ok(e) => e,
                    Err(_) => return,
                };
                for e in entries.filter_map(|e| e.ok()) {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name == ".git" || name == "node_modules" || name == "target" {
                        continue;
                    }
                    if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        scan(&e.path(), pat, hits);
                    } else if let Ok(text) = fs::read_to_string(e.path()) {
                        for (i, line) in text.lines().enumerate() {
                            if line.contains(pat) {
                                hits.push(format!(
                                    "{}:{}: {}",
                                    e.path().display(),
                                    i + 1,
                                    line.trim()
                                ));
                                if hits.len() > 200 {
                                    return;
                                }
                            }
                        }
                    }
                }
            }
            scan(&dir, &pat, &mut hits);
            if hits.is_empty() {
                "(no matches)".into()
            } else {
                hits.join("\n")
            }
        }
        "run_command" => {
            let cmd = s("command");
            if !auto_approve && !perms.allows(category) && !ask(&format!("Run: {cmd}")) {
                return "Skipped by user".into();
            }
            match Command::new("sh")
                .arg("-c")
                .arg(&cmd)
                .current_dir(root)
                .output()
            {
                Ok(out) => {
                    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
                    let err = String::from_utf8_lossy(&out.stderr);
                    if !err.trim().is_empty() {
                        text.push_str("\n[stderr]\n");
                        text.push_str(&err);
                    }
                    if text.trim().is_empty() {
                        format!("(exit {})", out.status.code().unwrap_or(-1))
                    } else {
                        text
                    }
                }
                Err(e) => format!("Error: {e}"),
            }
        }
        other => format!("Error: unknown tool {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pine-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn definitions_are_six_tools() {
        assert_eq!(definitions().as_array().unwrap().len(), 6);
    }

    #[test]
    fn write_then_read_roundtrip() {
        let root = tmp("rw");
        let mut ask = |_: &str| true;
        let perms = crate::config::Permissions::default();
        let w = run(
            "write_file",
            &json!({"path":"a.txt","content":"hello\nworld"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(w.starts_with("Wrote"));
        let r = run(
            "read_file",
            &json!({"path":"a.txt"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(r.contains("1: hello"));
        assert!(r.contains("2: world"));
    }

    #[test]
    fn read_only_blocks_writes() {
        let root = tmp("ro");
        let mut ask = |_: &str| true;
        let perms = crate::config::Permissions::default();
        let out = run(
            "write_file",
            &json!({"path":"x.txt","content":"x"}),
            &root,
            true,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(out.contains("read-only"));
    }

    #[test]
    fn deny_permission_blocks() {
        let root = tmp("deny");
        let mut ask = |_: &str| true;
        let mut perms = crate::config::Permissions::default();
        perms.bash = "deny".into();
        let out = run(
            "run_command",
            &json!({"command":"echo hi"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(out.contains("denied"));
    }

    #[test]
    fn edit_replaces_once() {
        let root = tmp("edit");
        let mut ask = |_: &str| true;
        let perms = crate::config::Permissions::default();
        run(
            "write_file",
            &json!({"path":"b.txt","content":"a b a"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        let out = run(
            "edit_file",
            &json!({"path":"b.txt","old_text":"b","new_text":"B"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(out.starts_with("Edited"));
        assert_eq!(fs::read_to_string(root.join("b.txt")).unwrap(), "a B a");
    }

    #[test]
    fn escapes_are_rejected() {
        let root = tmp("escape");
        let mut ask = |_: &str| true;
        let perms = crate::config::Permissions::default();
        let out = run(
            "read_file",
            &json!({"path":"../../etc/passwd"}),
            &root,
            false,
            true,
            &perms,
            &mut ask,
            "",
        );
        assert!(out.contains("outside"));
    }
}
