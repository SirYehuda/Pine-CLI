import fs from "node:fs";
import path from "node:path";
import { exec } from "node:child_process";
import { promisify } from "node:util";

const execAsync = promisify(exec);
const def = (name, description, properties, required = []) => ({
  type: "function",
  function: { name, description, parameters: { type: "object", properties, required } }
});

export const toolDefinitions = [
  def("list_files", "List files and folders in a directory (recursive depth 1-4).",
    { path: { type: "string", description: "Directory path, default ." }, depth: { type: "integer" } }),
  def("read_file", "Read a text file with line numbers. Use offset/limit for big files.",
    { path: { type: "string" }, offset: { type: "integer" }, limit: { type: "integer" } }, ["path"]),
  def("write_file", "Create or overwrite a file with new content.",
    { path: { type: "string" }, content: { type: "string" } }, ["path", "content"]),
  def("edit_file", "Replace an exact text block in a file. old_text must match exactly once.",
    { path: { type: "string" }, old_text: { type: "string" }, new_text: { type: "string" } }, ["path", "old_text", "new_text"]),
  def("search_files", "Search file contents for a text or regex pattern.",
    { pattern: { type: "string" }, path: { type: "string" } }, ["pattern"]),
  def("run_command", "Run a shell command in the project directory and return its output.",
    { command: { type: "string" } }, ["command"])
];

// Permission categories: edits (write_file/edit_file) and bash (run_command).
const categoryOf = (name) => (name === "run_command" ? "bash" : (name === "write_file" || name === "edit_file") ? "edit" : null);

export function makeToolRunner({ cwd, ask, autoApprove, backupDir, readOnly = false, external, permissions, postWrite }) {
  let root = path.resolve(cwd);
  const resolve = (p) => path.resolve(root, p || ".");
  const inside = (p) => p === root || p.startsWith(root + path.sep);
  const setCwd = (dir) => { root = path.resolve(dir); };
  const perms = permissions || {};
  const confirm = async (q, toolName) => {
    const cat = categoryOf(toolName);
    if (cat && perms[cat] === "allow") return true;
    if (autoApprove) return true;
    return ask(q);
  };

  function backup(file) {
    if (!backupDir) return;
    try {
      if (!fs.existsSync(file)) return;
      const rel = path.relative(root, file);
      const dest = path.join(backupDir, rel);
      fs.mkdirSync(path.dirname(dest), { recursive: true });
      fs.copyFileSync(file, dest);
    } catch {}
  }

  async function run(name, args) {
    if (external) {
      const res = await external(name, args);
      if (res !== undefined) return res;
    }
    const cat = categoryOf(name);
    if (cat && perms[cat] === "deny") {
      throw new Error(`${name} denied: permission for "${cat}" is set to deny (see /allow).`);
    }
    if (readOnly && ["write_file", "edit_file", "run_command"].includes(name)) {
      throw new Error(`${name} is disabled in this mode (read-only).`);
    }
    switch (name) {
      case "list_files": {
        const dir = resolve(args.path || ".");
        if (!inside(dir)) throw new Error("Path is outside the project directory");
        const depth = Math.max(1, Math.min(4, args.depth ?? 2));
        const out = [];
        const walk = (d, level, prefix) => {
          let entries = [];
          try { entries = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
          entries = entries.filter(e => e.name !== ".git" && e.name !== "node_modules").slice(0, 80);
          for (const e of entries) {
            out.push(prefix + e.name + (e.isDirectory() ? "/" : ""));
            if (e.isDirectory() && level < depth) walk(path.join(d, e.name), level + 1, prefix + "  ");
          }
        };
        walk(dir, 1, "");
        return out.join("\n") || "(empty)";
      }
      case "read_file": {
        const file = resolve(args.path);
        if (!inside(file)) throw new Error("Path is outside the project directory");
        const lines = fs.readFileSync(file, "utf8").split("\n");
        const start = Math.max(1, args.offset ?? 1);
        const limit = Math.max(1, Math.min(2000, args.limit ?? 250));
        return lines.slice(start - 1, start - 1 + limit).map((l, i) => `${start + i}: ${l}`).join("\n");
      }
      case "write_file": {
        const file = resolve(args.path);
        if (!inside(file)) throw new Error("Path is outside the project directory");
        if (!(await confirm(`Write ${path.relative(root, file)} (${args.content.length} chars)?`, name))) return "Skipped by user";
        backup(file);
        fs.mkdirSync(path.dirname(file), { recursive: true });
        fs.writeFileSync(file, args.content, "utf8");
        if (postWrite) postWrite(file);
        return `Wrote ${args.content.length} chars to ${path.relative(root, file)}`;
      }
      case "edit_file": {
        const file = resolve(args.path);
        if (!inside(file)) throw new Error("Path is outside the project directory");
        const text = fs.readFileSync(file, "utf8");
        const first = text.indexOf(args.old_text);
        if (first === -1) throw new Error("old_text not found");
        if (text.indexOf(args.old_text, first + 1) !== -1) throw new Error("old_text matches more than once");
        if (!(await confirm(`Edit ${path.relative(root, file)}?`, name))) return "Skipped by user";
        backup(file);
        fs.writeFileSync(file, text.slice(0, first) + args.new_text + text.slice(first + args.old_text.length), "utf8");
        if (postWrite) postWrite(file);
        return `Edited ${path.relative(root, file)}`;
      }
      case "search_files": {
        const dir = resolve(args.path || ".");
        if (!inside(dir)) throw new Error("Path is outside the project directory");
        let re;
        try { re = new RegExp(args.pattern, "i"); } catch { re = new RegExp(args.pattern.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "i"); }
        const hits = [];
        const walk = (d) => {
          let entries = [];
          try { entries = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
          for (const e of entries) {
            if (e.name === ".git" || e.name === "node_modules") continue;
            const fp = path.join(d, e.name);
            if (e.isDirectory()) { walk(fp); continue; }
            if (hits.length >= 80) return;
            let text = "";
            try { text = fs.readFileSync(fp, "utf8"); } catch { continue; }
            text.split("\n").forEach((line, i) => {
              if (hits.length < 80 && re.test(line)) hits.push(`${path.relative(root, fp)}:${i + 1}: ${line.trim().slice(0, 200)}`);
            });
          }
        };
        walk(dir);
        return hits.join("\n") || "No matches";
      }
      case "run_command": {
        const cmd = args.command;
        if (!(await confirm(`Run: ${cmd}`, name))) return "Skipped by user";
        try {
          const { stdout, stderr } = await execAsync(cmd, { cwd: root, timeout: 120000, maxBuffer: 4 * 1024 * 1024 });
          return [stdout, stderr].filter(Boolean).join("\n").trim().slice(0, 20000) || "(no output)";
        } catch (e) {
          return `Exit ${e.code ?? "error"}\n${(e.stdout || "") + (e.stderr || e.message || "")}`.slice(0, 20000);
        }
      }
      default:
        throw new Error(`Unknown tool: ${name}`);
    }
  }
  return {
    run,
    setCwd,
    get root() { return root; },
    get permissions() { return perms; },
    setPermissions(next) { Object.assign(perms, next); }
  };
}
