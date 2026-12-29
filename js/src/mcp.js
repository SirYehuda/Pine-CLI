// Minimal MCP client (stdio transport, JSON-RPC 2.0 over newline-delimited JSON).
// Config: ~/.pine/mcp.json  { "mcpServers": { "name": { "command": "...", "args": [...], "env": {} } } }
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const MCP_CONFIG_PATH = path.join(os.homedir(), ".pine", "mcp.json");
const PROTOCOL = "2024-11-05";

export function loadMcpConfig() {
  try {
    if (!fs.existsSync(MCP_CONFIG_PATH)) return {};
    const raw = JSON.parse(fs.readFileSync(MCP_CONFIG_PATH, "utf8"));
    return raw.mcpServers || raw.servers || {};
  } catch { return {}; }
}

export class McpServer {
  constructor(name, def) {
    this.name = name;
    this.def = def || {};
    this.tools = [];
    this.status = "stopped"; // stopped | starting | ready | error
    this.error = null;
    this.stderr = "";
    this.proc = null;
    this.pending = new Map();
    this.nextId = 1;
    this.buffer = "";
  }

  fail(e) {
    const msg = e?.message || String(e);
    if (this.status === "ready") this.status = "error";
    this.error = msg;
    for (const [, p] of this.pending) {
      clearTimeout(p.timer);
      p.reject(new Error(`${this.name}: ${msg}`));
    }
    this.pending.clear();
  }

  onData(chunk) {
    this.buffer += chunk;
    let nl;
    while ((nl = this.buffer.indexOf("\n")) >= 0) {
      const line = this.buffer.slice(0, nl).trim();
      this.buffer = this.buffer.slice(nl + 1);
      if (!line) continue;
      let msg;
      try { msg = JSON.parse(line); } catch { continue; }
      const p = msg.id != null ? this.pending.get(msg.id) : null;
      if (!p) continue;
      clearTimeout(p.timer);
      this.pending.delete(msg.id);
      if (msg.error) p.reject(new Error(msg.error.message || JSON.stringify(msg.error)));
      else p.resolve(msg.result);
    }
  }

  request(method, params, timeout = 20000) {
    if (!this.proc) return Promise.reject(new Error(`${this.name}: not running`));
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`${method} timed out after ${timeout}ms`));
      }, timeout);
      this.pending.set(id, { resolve, reject, timer });
      try {
        this.proc.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
      } catch (e) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(e);
      }
    });
  }

  notify(method, params) {
    try { this.proc?.stdin.write(JSON.stringify({ jsonrpc: "2.0", method, params }) + "\n"); } catch {}
  }

  async connect(timeout = 15000) {
    const { command, args = [], env = {}, cwd } = this.def;
    if (!command) throw new Error(`${this.name}: no "command" in mcp.json`);
    this.status = "starting";
    this.error = null;
    this.proc = spawn(command, args, { cwd, env: { ...process.env, ...env }, stdio: ["pipe", "pipe", "pipe"] });
    this.proc.on("error", (e) => this.fail(e));
    this.proc.on("exit", (code, sig) => this.fail(new Error(`server exited (${code ?? sig})`)));
    this.proc.stdout.setEncoding("utf8");
    this.proc.stdout.on("data", (c) => this.onData(c));
    this.proc.stderr.setEncoding("utf8");
    this.proc.stderr.on("data", (d) => { this.stderr = (this.stderr + d).slice(-4000); });

    await this.request("initialize", {
      protocolVersion: PROTOCOL,
      capabilities: { tools: {} },
      clientInfo: { name: "pine", version: "0.2.0" }
    }, timeout);
    this.notify("notifications/initialized");
    const listed = await this.request("tools/list", {}, timeout);
    this.tools = (listed.tools || []).map((t) => ({
      name: t.name,
      description: t.description || "",
      inputSchema: t.inputSchema || { type: "object", properties: {} }
    }));
    this.status = "ready";
    return this.tools;
  }

  async callTool(tool, args) {
    const res = await this.request("tools/call", { name: tool, arguments: args || {} });
    const parts = (res?.content || []).map((c) => (c.type === "text" ? c.text : `[${c.type}${c.mimeType ? " " + c.mimeType : ""}]`));
    const text = parts.join("\n").trim();
    if (res?.isError) return `Error: ${text || "(tool failed)"}`;
    return text || "(no output)";
  }

  close() {
    try { this.proc?.kill(); } catch {}
    this.proc = null;
    this.status = "stopped";
    for (const [, p] of this.pending) { clearTimeout(p.timer); p.reject(new Error("closed")); }
    this.pending.clear();
  }
}

export class McpManager {
  constructor() {
    this.servers = new Map();
    this.byToolName = new Map();
  }

  // Connect every configured server; failures are recorded, never thrown.
  async connectAll(defs = loadMcpConfig()) {
    this.closeAll();
    const names = Object.keys(defs);
    await Promise.all(names.map(async (name) => {
      const server = new McpServer(name, defs[name]);
      this.servers.set(name, server);
      try {
        await server.connect();
      } catch (e) {
        server.status = "error";
        server.error = e.message || String(e);
        try { server.close(); } catch {}
        server.status = "error";
      }
    }));
    this.rebuildToolIndex();
    return this.summary();
  }

  rebuildToolIndex() {
    this.byToolName.clear();
    for (const server of this.servers.values()) {
      for (const t of server.tools) this.byToolName.set(toolName(server.name, t.name), { server: server.name, tool: t.name });
    }
  }

  definitions() {
    const out = [];
    for (const server of this.servers.values()) {
      if (server.status !== "ready") continue;
      for (const t of server.tools) {
        out.push({
          type: "function",
          function: {
            name: toolName(server.name, t.name),
            description: `[mcp:${server.name}] ${t.description}`.slice(0, 1000),
            parameters: t.inputSchema || { type: "object", properties: {} }
          }
        });
      }
    }
    return out;
  }

  has(fullName) { return this.byToolName.has(fullName); }

  async call(fullName, args) {
    const ref = this.byToolName.get(fullName);
    if (!ref) return undefined;
    const server = this.servers.get(ref.server);
    if (!server || server.status !== "ready") return `Error: MCP server "${ref.server}" is not connected.`;
    try { return await server.callTool(ref.tool, args); }
    catch (e) { return `Error: ${e.message || e}`; }
  }

  summary() {
    return [...this.servers.values()].map((s) => ({
      name: s.name,
      status: s.status,
      tools: s.tools.length,
      error: s.error,
      command: [s.def.command, ...(s.def.args || [])].join(" ")
    }));
  }

  closeAll() {
    for (const s of this.servers.values()) s.close();
    this.servers.clear();
    this.byToolName.clear();
  }
}

// OpenAI tool names: letters, digits, _ and - only.
export function toolName(server, tool) {
  const clean = (s) => String(s).replace(/[^a-zA-Z0-9_-]/g, "_");
  return `mcp__${clean(server)}__${clean(tool)}`.slice(0, 64);
}
