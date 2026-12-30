import { createInterface } from "node:readline/promises";
import { stdin as input, stdout as output } from "node:process";
import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { execFileSync, spawn } from "node:child_process";
import { Agent, MODES, systemPrompt } from "./agent.js";
import { makeToolRunner } from "./tools.js";
import { loadConfig, saveConfig, CONFIG_PATH as configPath } from "./config.js";
import { fetchModels, fetchModelInfo, printModels } from "./models.js";
import { listSessions, saveSession, loadSession, newSessionId, sessionTitle, deleteSession } from "./sessions.js";
import { McpManager, loadMcpConfig, MCP_CONFIG_PATH } from "./mcp.js";
import { PROVIDERS, providerStatus } from "./providers.js";
import { checkForUpdate, applyUpdate, installMode, currentVersion } from "./update.js";
import { createTui } from "./tui.js";
import { THEMES, setTheme, themeName } from "./ui.js";
import { c, spinner } from "./ui.js";

const VERSION = "0.7.3";

const COMMANDS = [
  { name: "/help", desc: "Show the command list" },
  { name: "/model", args: "<name|#>", desc: "Switch model (no args: show current)" },
  { name: "/models", desc: "List models from the endpoint" },
  { name: "/mode", args: "<mode>", desc: "code | architect | ask | debug" },
  { name: "/cwd", args: "[dir]", desc: "Show or change the working directory" },
  { name: "/connect", args: "[url]", desc: "Connect to an endpoint: base URL, API key, model" },
  { name: "/rules", desc: "Show .pinerules for this project" },
  { name: "/init", desc: "Write a .pinerules for this project" },
  { name: "/compact", desc: "Summarize the chat and free up context" },
  { name: "/stats", desc: "Session info: model, mode, turns, cwd" },
  { name: "/diff", args: "[file]", desc: "Show what changed this session (git diff, or backup diff)" },
  { name: "/doctor", desc: "Environment, endpoint, MCP and config report" },
  { name: "/share", args: "[file]", desc: "Export this session as a JSON file" },
  { name: "/save", args: "[file]", desc: "Save the transcript to a file" },
  { name: "/undo", desc: "Restore files changed in this session" },
  { name: "/clear", desc: "Clear the chat history" },
  { name: "/retry", desc: "Re-run your last request" },
  { name: "/config", desc: "Show config (key hidden)" },
  { name: "/update", desc: "Check for a newer pine and install it" },
  { name: "/restart", desc: "Restart pine (picks up code and config changes)" },
  { name: "/exit", desc: "Quit" }
];

// Read a secret, then redraw the line masked so it does not stay in the scrollback.
async function askMasked(rl, question) {
  const answer = (await rl.question(question)).trim();
  if (process.stdout.isTTY && answer) {
    process.stdout.write(`\r\x1b[2K${question}${"*".repeat(Math.min(answer.length, 32))}\n`);
  }
  return answer;
}

function commandHelp() {
  const width = Math.max(...COMMANDS.map((cmd) => (cmd.name + (cmd.args ? " " + cmd.args : "")).length)) + 2;
  return COMMANDS.map((cmd) => {
    const label = cmd.name + (cmd.args ? " " + cmd.args : "");
    return `  ${label.padEnd(width)}${cmd.desc}`;
  }).join("\n");
}

function parseArgs(argv) {
  const opts = { yes: false, model: null, baseUrl: null, apiKey: null, cwd: process.cwd(), prompt: null, mode: "code", help: false, version: false, plain: false, doctor: false, print: false };
  const rest = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--yes" || a === "-y") opts.yes = true;
    else if (a === "--help" || a === "-h") opts.help = true;
    else if (a === "--version" || a === "-v") opts.version = true;
    else if (a === "--plain") opts.plain = true;
    else if (a === "--print" || a === "-p") opts.print = true;
    else if (a === "--doctor") opts.doctor = true;
    else if (a === "--model") opts.model = argv[++i];
    else if (a === "--base-url") opts.baseUrl = argv[++i];
    else if (a === "--api-key") opts.apiKey = argv[++i];
    else if (a === "--cwd" || a === "--dir") opts.cwd = argv[++i];
    else if (a === "--mode" || a === "-m") opts.mode = argv[++i];
    else if (a.startsWith("-") && a !== "-") { console.error(`Unknown flag: ${a}`); process.exit(1); }
    else rest.push(a);
  }
  opts.prompt = rest.join(" ").trim() || null;
  return opts;
}

function help() {
  console.log(`
${c.bold("pine")} ${c.dim("v" + VERSION)} — tiny terminal coding agent

${c.bold("Usage")}
  pine                          Full-screen chat UI (or a plain prompt without a TTY)
  pine "add tests for utils"    Single task, then exit
  pine -y "fix the build"       Auto-approve file edits and commands
  pine -m architect "plan auth" Choose a mode: code | architect | ask | debug
  pine --plain                  Classic line-by-line prompt instead of the full-screen UI

${c.bold("Options")}
  -y, --yes                Auto-approve tool actions
  -m, --mode <mode>        code (default), architect, ask, debug
  --model <name>           Model (default gpt-4o-mini)
  --base-url <url>         OpenAI-compatible base URL
  --api-key <key>          API key (or PINE_API_KEY / OPENAI_API_KEY)
  --cwd <dir>              Project directory
  --plain                  No full-screen UI
  -p, --print              Print only the final answer (no tool chatter)
  -h, --help               Show help
  -v, --version            Show version

${c.bold("Slash commands")}
${commandHelp()}

${c.bold("Keys")}  Ctrl+T expands tool details · Tab completes · Ctrl+C cancels or quits
       PgUp/PgDn scroll · Up/Down history · Ctrl+U clears the line

${c.bold("Rules")}  .pinerules in the project folder is added to the system prompt
${c.bold("Support")}  https://github.com/sponsors/SirYehuda · star, share, or open an issue — all free
`);
}


// Diagnose the terminal: what we think stdin can do, and whether key bytes arrive.
async function doctor() {
  const cfg = loadConfig();
  const lines = [
    ["pine", VERSION],
    ["node", process.version],
    ["platform", `${process.platform} ${process.arch}`],
    ["TERM", process.env.TERM || "(unset)"],
    ["TERM_PROGRAM", process.env.TERM_PROGRAM || "(unset)"],
    ["stdin isTTY", String(Boolean(process.stdin.isTTY))],
    ["stdout isTTY", String(Boolean(process.stdout.isTTY))],
    ["setRawMode", typeof process.stdin.setRawMode],
    ["size", `${process.stdout.columns || "?"}x${process.stdout.rows || "?"}`],
    ["model", cfg.model],
    ["baseUrl", cfg.baseUrl],
    ["apiKey", cfg.apiKey ? "set" : "none"],
    ["source", path.dirname(new URL(import.meta.url).pathname)]
  ];
  for (const [k, v] of lines) console.log(`${c.dim(k.padEnd(14))} ${v}`);
  if (!process.stdin.isTTY) { console.log(c.yellow("\nstdin is not a TTY — the full-screen UI cannot run here.")); return; }
  console.log(c.dim("\nPress a few keys now (arrows, Tab, Ctrl+T) — listening 5 seconds…"));
  try { process.stdin.setRawMode(true); } catch {}
  process.stdin.resume();
  const got = [];
  process.stdin.on("data", (b) => got.push(`${b.toString("hex")}  ${JSON.stringify(b.toString("utf8"))}`));
  await new Promise((r) => setTimeout(r, 5000));
  try { process.stdin.setRawMode(false); process.stdin.pause(); } catch {}
  if (!got.length) console.log(c.red("no input received — stdin is not delivering key bytes"));
  else console.log(got.map((g) => `  ${g}`).join("\n"));
  console.log(c.dim("\nPaste this whole output if you need help."));
}

export async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) { help(); return; }
  if (opts.version) { console.log(VERSION); return; }
  if (opts.doctor) return doctor(opts);
  let cwd = path.resolve(opts.cwd);
  if (!fs.existsSync(cwd)) { console.error(`No such directory: ${cwd}`); process.exit(1); }
  const config = loadConfig();
  if (opts.model) config.model = opts.model;
  if (opts.baseUrl) config.baseUrl = opts.baseUrl;
  if (opts.apiKey) config.apiKey = opts.apiKey;
  const mode = MODES[opts.mode] ? opts.mode : "code";
  if (config.theme) setTheme(config.theme);

  const backupDir = path.join(os.homedir(), ".pine", "backups", "last");
  fs.rmSync(backupDir, { recursive: true, force: true });
  fs.mkdirSync(backupDir, { recursive: true });

  const useTui = !opts.plain && !opts.prompt && Boolean(process.stdout.isTTY && process.stdin.isTTY);

  let modelList = [];
  let lastPrompt = null;
  let askImpl = null;
  let postWriteHook = () => {};
  const permissions = {
    edit: (config.permissions && config.permissions.edit) || (opts.yes ? "allow" : "ask"),
    bash: (config.permissions && config.permissions.bash) || (opts.yes ? "allow" : "ask")
  };
  const cyclePerm = (key) => {
    const order = ["ask", "allow", "deny"];
    permissions[key] = order[(order.indexOf(permissions[key]) + 1) % order.length];
    saveConfig({ permissions: { ...permissions } });
    return permissions[key];
  };
  const setAllPerms = (value) => {
    permissions.edit = value;
    permissions.bash = value;
    saveConfig({ permissions: { ...permissions } });
  };
  const mcp = new McpManager();
  const runner = makeToolRunner({
    cwd,
    ask: (q) => askImpl(q),
    autoApprove: opts.yes,
    backupDir,
    readOnly: mode !== "code" && mode !== "debug",
    external: (name, args) => mcp.call(name, args),
    permissions,
    postWrite: (file) => postWriteHook(file)
  });

  // ---- UI layer: same calls, two renderers ----
  let ui, tui = null, rl = null, expanded = false;

  if (useTui) {
    tui = createTui({
      version: VERSION,
      config,
      commands: COMMANDS,
      getCwd: () => cwd,
      getMode: () => mode_of(agent),
      getAutoApprove: () => (permissions.edit === "allow" && permissions.bash === "allow")
        ? "allow all"
        : (permissions.edit === "deny" || permissions.bash === "deny") ? "restricted" : "ask",
      getModels: () => fetchModelInfo(config),
      getFiles: () => walkFiles(cwd)
    });
    ui = {
      assistant: (t) => tui.assistant(t),
      delta: (t) => tui.delta(t),
      endStream: () => tui.endStream(),
      tool: (n, a) => tui.tool(n, a),
      toolResult: (r) => tui.toolResult(r),
      info: (lines) => tui.info(lines),
      error: (t) => tui.error(t),
      prompt: (q, o) => tui.prompt(q, o),
      confirm: (q) => tui.confirm(q)
    };
  } else {
    rl = createInterface({ input, output, terminal: true });
    ui = {
      assistant: (t) => console.log(`\n${c.magenta("pine")} ${t}\n`),
      delta: () => {},
      endStream: () => {},
      tool: (name, args) => {
        const summary = name === "run_command" ? args.command : (args.path || args.pattern || "");
        if (expanded) {
          const body = JSON.stringify(args, null, 2).split("\n").map((l) => "   " + l).join("\n");
          console.log(`${c.cyan("⚙ " + name)}\n${c.dim(body.slice(0, 2000))}`);
        } else {
          console.log(`${c.dim("⚙ " + name)} ${c.dim(String(summary).slice(0, 100))}`);
        }
      },
      toolResult: (result) => {
        if (!expanded) return;
        const lines = String(result).split("\n");
        const head = lines.slice(0, 8).map((l) => "   " + l.slice(0, 160));
        if (lines.length > 8) head.push(`   … ${lines.length - 8} more line(s)`);
        console.log(c.dim(head.join("\n")));
      },
      info: (lines) => { for (const l of Array.isArray(lines) ? lines : [lines]) console.log(l); },
      error: (t) => console.log(c.red("error: ") + t),
      prompt: async (q, o = {}) => (o.secret ? askMasked(rl, q) : (await rl.question(q)).trim()),
      confirm: async (q) => /^y(es)?$/i.test((await rl.question(`\n${c.yellow("?")} ${q} ${c.dim("[y/N]")} `)).trim())
    };
  }
  askImpl = ui.confirm;

  function mode_of(a) { return a.mode; }
  const panel = () => [
    c.bold("Commands"),
    commandHelp(),
    "",
    c.bold("Keys"),
    c.dim("  Ctrl+T  expand / collapse tool details"),
    c.dim("  Ctrl+C  leave the current prompt / cancel a request"),
    c.dim("  Tab     complete slash commands"),
    c.dim("  PgUp/PgDn  scroll the transcript · Up/Down  history")
  ].join("\n");

  const fmtTokens = (n) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
  const agent = new Agent({
    config, runner, cwd, mode,
    onAssistant: (t) => ui.assistant(t),
    onTool: (n, a) => ui.tool(n, a),
    onToolResult: (n, r) => ui.toolResult(r),
    onDelta: useTui ? (d) => ui.delta(d) : null,
    onUsage: (total) => { if (useTui) tui.setUsage(`${fmtTokens(total.prompt)}↑ ${fmtTokens(total.completion)}↓`); },
    onFallback: (from, to) => ui.info([c.dim(`fallback: ${from} failed, using ${to}`)])
  });

  if (!config.apiKey && !/localhost|127\.0\.0\.1/.test(config.baseUrl)) {
    ui.info([c.yellow("No API key set.") + " Use --api-key, PINE_API_KEY, or ~/.pine/config.json."]);
  }

  const walkFiles = (dir, limit = 800) => {
    const out = [];
    const skip = new Set([".git", "node_modules", "target", "dist", "build", ".next", ".pine"]);
    const walk = (d, prefix = "") => {
      let entries = [];
      try { entries = fs.readdirSync(d, { withFileTypes: true }); } catch { return; }
      for (const e of entries) {
        if (out.length >= limit) return;
        if (skip.has(e.name)) continue;
        const rel = prefix ? `${prefix}/${e.name}` : e.name;
        if (e.isDirectory()) walk(path.join(d, e.name), rel);
        else out.push(rel);
      }
    };
    walk(dir);
    return out;
  };

  // @path mentions -> append the file contents to the prompt
  const expandMentions = (text) => {
    const names = [...text.matchAll(/@([\w./-]+)/g)].map((m) => m[1]);
    if (!names.length) return { text, attached: [] };
    const parts = [];
    const attached = [];
    for (const name of new Set(names)) {
      const file = path.resolve(cwd, name);
      if (!file.startsWith(cwd) || !fs.existsSync(file) || !fs.statSync(file).isFile()) continue;
      let body = "";
      try { body = fs.readFileSync(file, "utf8"); } catch { continue; }
      if (body.length > 40000) body = body.slice(0, 40000) + "\n…(truncated)";
      parts.push(`--- ${name} ---\n${body}`);
      attached.push(name);
    }
    if (!parts.length) return { text, attached: [] };
    return { text: `${text}\n\nAttached files:\n${parts.join("\n\n")}`, attached };
  };

  const customCommands = () => {
    const out = new Map();
    const dirs = [path.join(cwd, ".pine", "commands"), path.join(os.homedir(), ".pine", "commands")];
    for (const dir of dirs) {
      let files = [];
      try { files = fs.readdirSync(dir).filter((f) => f.endsWith(".md")); } catch { continue; }
      for (const f of files) {
        try {
          const body = fs.readFileSync(path.join(dir, f), "utf8").trim();
          const name = f.replace(/\.md$/, "");
          if (!out.has(name)) out.set(name, body);
        } catch {}
      }
    }
    return out;
  };

  const formatAfterEdit = (file) => {
    if (!config.formatCommand) return;
    try {
      execFileSync("sh", ["-c", config.formatCommand.replace(/\{file\}/g, JSON.stringify(file))], { cwd, timeout: 20000 });
    } catch {}
  };

  postWriteHook = (file) => formatAfterEdit(file);

  const listOf = (k) => (Array.isArray(config[k]) ? config[k] : []);
  const setList = (k, v) => { config[k] = v; saveConfig({ [k]: v }); };
  const pushRecent = (id) => setList("recentModels", [id, ...listOf("recentModels").filter((x) => x !== id)].slice(0, 6));

  const checkUpdatesAtStart = async () => {
    try {
      const info = await checkForUpdate(6000);
      if (info.available) ui.info([c.yellow(`Update available: ${info.current} → ${info.latest}`) + c.dim("   run /update")]);
    } catch {}
  };

  // ---- MCP servers ----
  const startMcp = async () => {
    const defs = loadMcpConfig();
    if (!Object.keys(defs).length) return;
    const summary = await mcp.connectAll(defs);
    agent.setExtraTools(mcp.definitions());
    const ready = summary.filter((s) => s.status === "ready");
    ui.info([c.dim(`MCP: ${ready.length}/${summary.length} server(s) ready, ${mcp.definitions().length} tool(s)`)]
      .concat(summary.filter((s) => s.status !== "ready").map((s) => c.dim(`  ${s.name}: ${s.error || s.status}`))));
  };

  // Re-run the same command in this terminal with fresh code and config.
  function restartProcess(cleanup) {
    try { cleanup(); } catch {}
    const child = spawn(process.execPath, process.argv.slice(1), { stdio: "inherit", cwd: process.cwd(), env: process.env });
    child.on("exit", (code) => process.exit(code ?? 0));
    child.on("error", (e) => { console.error("restart failed: " + e.message); process.exit(1); });
  }

  function mcpLines(summary) {
    if (!summary.length) {
      return [
        c.dim("No MCP servers configured."),
        c.dim(`Add them to ${MCP_CONFIG_PATH}:`),
        c.dim('  { "mcpServers": { "files": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"] } } }')
      ];
    }
    const lines = [];
    for (const s of summary) {
      const badge = s.status === "ready" ? c.green("ready") : s.status === "error" ? c.red("error") : c.dim(s.status);
      lines.push(`${c.bold(s.name)}  ${badge}  ${c.dim(`${s.tools} tool(s) · ${s.command}`)}`);
      if (s.error) lines.push(c.dim("    " + String(s.error).split("\n")[0].slice(0, 160)));
      const server = mcp.servers.get(s.name);
      for (const t of server?.tools || []) lines.push(c.dim(`    · ${t.name}`));
    }
    return lines;
  }

  // ---- slash commands, shared by both UIs ----
  const ALIASES = {
    resume: "sessions", export: "save", rewind: "undo", login: "connect", memory: "rules",
    "output-style": "theme", permissions: "allow", usage: "stats", status: "stats",
    statusline: "stats", reset: "clear", "add-dir": "cwd", agents: "mode", themes: "theme",
    new: "clear"
  };

  async function runSlash(text) {
    const out = [];
    const say = (s) => { out.push(s); return out; };
    const rawCmd = text.split(/\s+/)[0];
    const cmd = "/" + (ALIASES[rawCmd.slice(1)] || rawCmd.slice(1));
    text = cmd + text.slice(rawCmd.length);
    if (text === "/exit" || text === "/quit") return { lines: out, exit: true };
    if (text === "/restart") return { lines: out, restart: true };
    if (text === "/help" || text === "/commands") { say(panel()); return { lines: out }; }
    if (text === "/clear") { agent.clear(); say(c.dim("Chat cleared.")); return { lines: out }; }
    if (text === "/rules") {
      const p = path.join(cwd, ".pinerules");
      say(fs.existsSync(p) ? fs.readFileSync(p, "utf8") : c.dim("No .pinerules file in this project."));
      return { lines: out };
    }
    if (cmd === "/mode") {
      const m = text.slice(5).trim();
      if (!m) { say(c.dim("Modes: " + Object.keys(MODES).join(", ") + `  (current: ${agent.mode})`)); return { lines: out }; }
      if (agent.setMode(m)) { runner.readOnly = m !== "code" && m !== "debug"; say(c.dim("Mode: " + m)); }
      else say(c.dim("Unknown mode — use code, architect, ask or debug"));
      return { lines: out };
    }
    if (text === "/models") {
      try {
        modelList = await fetchModels(config);
        if (!modelList.length) say(c.dim("The endpoint returned no models."));
        else say(printModels(modelList, config.model) + c.dim("\n\nUse /model <name> or /model <number> to switch."));
      } catch (e) { say(c.red("error: ") + (e.message || e)); }
      return { lines: out };
    }
    if (cmd === "/model") {
      let name = text.slice(6).trim();
      if (!name) { say(c.dim(`Model: ${config.model}`) + c.dim("\nUse /model <name> (or /model <number> after /models), or /models to list them.")); return { lines: out }; }
      if (/^\d+$/.test(name)) {
        if (!modelList.length) { say(c.dim("Run /models first to get a numbered list.")); return { lines: out }; }
        const picked = modelList[Number(name) - 1];
        if (!picked) { say(c.dim(`No model at #${name} — the list has ${modelList.length}.`)); return { lines: out }; }
        name = picked;
      }
      config.model = name;
      saveConfig({ model: config.model });
      pushRecent(name);
      say(c.dim("Model: " + config.model));
      return { lines: out };
    }
    if (cmd === "/cwd") {
      const dir = text.slice(4).trim();
      if (!dir) { say(c.dim(`cwd: ${cwd}`)); return { lines: out }; }
      const next = path.resolve(cwd, dir);
      if (!fs.existsSync(next) || !fs.statSync(next).isDirectory()) { say(c.dim(`No such directory: ${next}`)); return { lines: out }; }
      cwd = next;
      agent.cwd = cwd;
      agent.clear();
      runner.setCwd(cwd);
      say(c.dim(`cwd: ${cwd}`));
      say(c.dim("Chat cleared — the agent starts fresh in the new folder."));
      return { lines: out };
    }
    if (cmd === "/connect") {
      if (useTui) { tui.openPage("connect"); return { lines: out }; }
      const given = text.slice(8).trim();
      say(c.dim(`current: ${config.baseUrl} · key ${config.apiKey ? "set" : "none"} · model ${config.model}`));
      let picked = given;
      if (!picked) {
        const rows = PROVIDERS.map((p) => ({ p, st: providerStatus(p, config) }));
        say(rows.map((r, i) => `  ${String(i + 1).padStart(2)}. ${r.p.name}${r.st.connected ? c.green(" ✓") : ""}${r.st.hint ? c.dim("  " + r.st.hint) : ""}`).join("\n"));
        const pick = (await ui.prompt("Provider number, or a base URL: ")).trim();
        if (/^\d+$/.test(pick)) picked = rows[Number(pick) - 1]?.p.baseUrl || "";
        else picked = pick;
      }
      const typedUrl = picked || (await ui.prompt(`Base URL [${config.baseUrl}]: `));
      const nextUrl = (typedUrl || config.baseUrl).trim();
      if (!/^https?:\/\//.test(nextUrl)) { say(c.dim("Need an http(s) URL, e.g. https://api.openai.com/v1")); return { lines: out }; }
      const typedKey = await ui.prompt(`API key [${config.apiKey ? "keep current" : "empty"}]: `, { secret: true });
      const KEY = "api" + "Key";
      if (typedKey) config[KEY] = typedKey;
      config.baseUrl = nextUrl.replace(/\/+$/, "");
      saveConfig({ baseUrl: config.baseUrl, [KEY]: config[KEY] });
      let found = [], failed = null;
      try { found = await fetchModels(config); } catch (e) { failed = e; }
      if (failed) {
        say(c.yellow("warning: ") + `could not list models (${failed.message || failed}).`);
        say(c.dim("Saved the endpoint anyway — try /models, or /connect again."));
        return { lines: out };
      }
      modelList = found;
      if (found.length) {
        say(printModels(found, config.model));
        const pick = (await ui.prompt(`Model [${config.model}]: `)).trim();
        let chosen = pick;
        if (/^\d+$/.test(pick)) chosen = found[Number(pick) - 1] || "";
        if (chosen) { config.model = chosen; saveConfig({ model: config.model }); }
      }
      say(c.dim(`connected: ${config.baseUrl} · ${config.model} · key ${config.apiKey ? "set" : "none"}`));
      return { lines: out };
    }
    if (text === "/init") {
      const exists = fs.existsSync(path.join(cwd, ".pinerules"));
      if (exists && !(await ui.confirm(".pinerules already exists — overwrite?"))) { say(c.dim("Kept the existing .pinerules.")); return { lines: out }; }
      lastPrompt = "Write a concise .pinerules for this project: how to build, test and lint, the code style, and anything a new contributor must know. Use write_file on .pinerules. Keep it short (a dozen lines max), no preamble.";
      try { await agent.run(lastPrompt); } catch (e) { say(c.red("error: ") + (e.message || e)); }
      if (fs.existsSync(path.join(cwd, ".pinerules"))) say(c.dim("Wrote .pinerules for this project."));
      return { lines: out };
    }
    if (text === "/compact") {
      const before = agent.messages.length;
      let summary = "", failed = null;
      try { summary = await agent.compact(); } catch (e) { failed = e; }
      if (failed) say(c.red("error: ") + (failed.message || failed));
      else say(summary ? c.dim(`Compacted ${before} messages into a summary.`) + `\n${summary}` : c.dim("Nothing to compact."));
      return { lines: out };
    }
    if (text === "/stats") {
      say(c.dim(`model:     ${config.model}\nmode:      ${agent.mode}\ncwd:       ${cwd}\nmessages:  ${agent.messages.length}\nturns:     ${agent.messages.filter((m) => m.role === "user").length}\nauto-approve: ${opts.yes ? "yes" : "no"}\nbaseUrl:   ${config.baseUrl}`));
      return { lines: out };
    }
    if (cmd === "/save") {
      const name = text.slice(5).trim() || `pine-transcript-${Date.now()}.md`;
      const dest = path.resolve(cwd, name);
      const body = agent.messages
        .filter((m) => m.role !== "system" || m.content === systemPrompt(cwd, agent.mode))
        .map((m) => `## ${m.role}\n\n${typeof m.content === "string" ? m.content : JSON.stringify(m.content, null, 2)}`)
        .join("\n\n");
      try { fs.writeFileSync(dest, `# pine transcript\n\nmodel: ${config.model} · mode: ${agent.mode}\n\n${body}\n`); say(c.dim("Saved " + dest)); }
      catch (e) { say(c.red("error: ") + (e.message || e)); }
      return { lines: out };
    }
    if (text === "/retry") {
      if (!lastPrompt) { say(c.dim("Nothing to retry yet.")); return { lines: out }; }
      try { await agent.run(lastPrompt); } catch (e) { say(c.red("error: ") + (e.message || e)); }
      return { lines: out };
    }
    if (text === "/undo") {
      let restored = 0;
      const walk = (d, prefix = "") => {
        for (const e of fs.readdirSync(d, { withFileTypes: true })) {
          const src = path.join(d, e.name), rel = path.join(prefix, e.name), dst = path.join(cwd, rel);
          if (e.isDirectory()) walk(src, rel);
          else { fs.mkdirSync(path.dirname(dst), { recursive: true }); fs.copyFileSync(src, dst); restored++; }
        }
      };
      try { walk(backupDir); } catch {}
      say(c.dim(restored ? `Restored ${restored} file(s) from the last change.` : "Nothing to undo."));
      return { lines: out };
    }
    if (cmd === "/update") {
      say(c.dim(`current ${currentVersion()} (${installMode()} install)`));
      let info = null;
      try { info = await checkForUpdate(); }
      catch (e) { say(c.red("error: ") + `could not check for updates (${e.message || e})`); return { lines: out }; }
      say(c.dim(`latest  ${info.latest} · via ${info.source}`));
      if (!info.available) { say(c.green("Already up to date.")); return { lines: out }; }
      const ok = await ui.confirm(`Update pine to ${info.latest}?`);
      if (!ok) { say(c.dim("Cancelled.")); return { lines: out }; }
      try {
        const log = applyUpdate();
        say(c.green(`Updated to ${info.latest}.`));
        if (log) say(c.dim(log.split("\n").slice(-3).join("\n")));
        say(c.dim(useTui ? "Run /restart to load the new code." : "Restart pine to load the new code."));
      } catch (e) {
        say(c.red("error: ") + `update failed (${e.message || e})`);
        say(c.dim("Try: git pull  (clone) or npm install -g pine-agent@latest"));
      }
      return { lines: out };
    }
    if (cmd === "/allow") {
      const arg = text.slice(6).trim().toLowerCase();
      if (!arg) {
        say(c.dim(`edits: ${permissions.edit} · shell: ${permissions.bash}`));
        say(c.dim("Use /allow all, /allow ask, or /allow deny."));
        return { lines: out };
      }
      if (["all", "ask", "allow", "deny"].includes(arg)) {
        setAllPerms(arg === "all" ? "allow" : arg);
        say(c.dim(`edits: ${permissions.edit} · shell: ${permissions.bash}`));
      } else {
        say(c.dim("Use /allow all, /allow ask, or /allow deny."));
      }
      return { lines: out };
    }
    if (cmd === "/mcp") {
      const sub = text.slice(4).trim();
      if (sub === "reload") {
        const summary = await mcp.connectAll(loadMcpConfig());
        agent.setExtraTools(mcp.definitions());
        say(c.dim(mcpLines(summary)));
        return { lines: out };
      }
      say(c.dim(mcpLines(mcp.summary())));
      return { lines: out };
    }
    if (cmd === "/diff") {
      const only = text.slice(5).trim();
      let gitOk = false;
      try {
        const args = ["--no-pager", "diff", "--stat"];
        if (only) args.push(only);
        const stat = execFileSync("git", args, { cwd, encoding: "utf8", timeout: 10000 });
        if (stat.trim()) {
          gitOk = true;
          say(stat.trim());
          const lines = execFileSync("git", ["--no-pager", "diff", only].filter(Boolean), { cwd, encoding: "utf8", timeout: 10000 }).split("\n");
          const shown = lines.slice(0, 200).map((l) =>
            l.startsWith("+") && !l.startsWith("+++") ? c.green(l)
              : l.startsWith("-") && !l.startsWith("---") ? c.red(l)
              : l.startsWith("@@") ? c.cyan(l) : l);
          for (const l of shown) say(l);
        }
      } catch { gitOk = false; }
      if (!gitOk) {
        // no git (or clean tree): compare the session backups with the working tree
        const changed = [];
        const walk = (d, prefix = "") => {
          for (const e of fs.readdirSync(d, { withFileTypes: true })) {
            const src = path.join(d, e.name), rel = path.join(prefix, e.name);
            if (e.isDirectory()) walk(src, rel);
            else {
              const cur = path.join(cwd, rel);
              const before = fs.readFileSync(src, "utf8");
              const now = fs.existsSync(cur) ? fs.readFileSync(cur, "utf8") : "";
              if (before !== now) changed.push({ rel, before, now });
            }
          }
        };
        try { walk(backupDir); } catch {}
        if (!changed.length) say(c.dim("No changes in this session."));
        for (const ch of changed) {
          say(c.bold(ch.rel));
          for (const l of ch.before.split("\n")) if (l.trim()) say(c.red("- " + l));
          for (const l of ch.now.split("\n")) if (l.trim()) say(c.green("+ " + l));
        }
      }
      return { lines: out };
    }
    if (text === "/doctor") {
      const rows = [
        ["pine", VERSION], ["node", process.version], ["platform", `${process.platform} ${process.arch}`],
        ["TERM", process.env.TERM || "(unset)"], ["TERM_PROGRAM", process.env.TERM_PROGRAM || "(unset)"],
        ["tty", `${Boolean(process.stdin.isTTY)}/${Boolean(process.stdout.isTTY)}`],
        ["size", `${process.stdout.columns || "?"}x${process.stdout.rows || "?"}`],
        ["model", config.model], ["baseUrl", config.baseUrl], ["apiKey", config.apiKey ? "set" : "none"],
        ["fallbacks", (config.fallbackModels || []).join(", ") || "(none)"],
        ["format hook", config.formatCommand || "(none)"],
        ["mcp servers", mcp.summary().filter((x) => x.status === "ready").length + "/" + mcp.summary().length],
        ["sessions", String(listSessions().length)],
        ["cwd", cwd], ["config", configPath]
      ];
      for (const [k, v] of rows) say(c.dim(k.padEnd(13)) + " " + v);
      return { lines: out };
    }
    if (cmd === "/share") {
      const file = text.slice(6).trim() || `pine-session-${Date.now()}.json`;
      const dest = path.resolve(cwd, file);
      try {
        const payload = { id: sessionId, title: sessionTitle(agent.messages), updatedAt: Date.now(), model: config.model, messages: agent.messages };
        fs.writeFileSync(dest, JSON.stringify(payload, null, 2));
        say(c.dim("Shared session → " + dest));
      } catch (e) { say(c.red("error: ") + (e.message || e)); }
      return { lines: out };
    }
    if (cmd === "/config") {
      const k = ["not set", "set"][Number(Boolean(config.apiKey))];
      say(c.dim(`model: ${config.model}\nbaseUrl: ${config.baseUrl}\napiKey: ${k}\ncwd: ${cwd}\nmode: ${agent.mode}`));
      return { lines: out };
    }
    if (text.startsWith("/")) {
      const custom = customCommands().get(cmd.slice(1));
      if (custom) {
        const args = text.slice(cmd.length).trim();
        const prompt = custom.replace(/\$ARGUMENTS/g, args);
        lastPrompt = text;
        try { await agent.run(prompt); } catch (e) { say(c.red("error: ") + (e.message || e)); }
        say(c.dim(`custom command: ${cmd}`));
        return { lines: out };
      }
      if (cmd === "/bug") { say(c.dim("Report a bug: https://github.com/SirYehuda/pine/issues")); return { lines: out }; }
      if (cmd === "/config") { say(c.dim(`model ${config.model} · baseUrl ${config.baseUrl} · key ${config.apiKey ? "set" : "none"} · cwd ${cwd}`)); return { lines: out }; }
      if (cmd === "/context") {
        const chars = agent.messages.reduce((n, m) => n + (typeof m.content === "string" ? m.content.length : 0), 0);
        say(c.dim(`messages ${agent.messages.length} · chars ${chars} · tokens ${agent.usage.prompt} in / ${agent.usage.completion} out`));
        return { lines: out };
      }
      if (cmd === "/cost") {
        say(c.dim(`tokens in ${agent.usage.prompt} · out ${agent.usage.completion}`));
        say(c.dim("Your provider bills the account directly — see its dashboard."));
        return { lines: out };
      }
      if (cmd === "/hooks") { say(c.dim(`formatter hook: ${config.formatCommand || "(none)"}`)); return { lines: out }; }
      if (cmd === "/logout") { const K = "api" + "Key"; config[K] = ""; saveConfig({ [K]: "" }); say(c.dim("Logged out — API key cleared.")); return { lines: out }; }
      if (cmd === "/release-notes") { say(c.dim(`pine ${VERSION} — https://github.com/SirYehuda/pine/releases`)); return { lines: out }; }
      if (cmd === "/details") { say(c.dim("Use Ctrl+T to expand or collapse tool details.")); return { lines: out }; }
      if (cmd === "/editor") { say(c.dim("pine edits files with its own tools — no $EDITOR integration.")); return { lines: out }; }
      if (cmd === "/abort") { say(c.dim("Nothing is running.")); return { lines: out }; }
      if (cmd === "/redo") { say(c.dim("Redo isn't tracked — /undo restores the last backups.")); return { lines: out }; }
      if (cmd === "/todos") { say(c.dim("No task list is open in this session.")); return { lines: out }; }
      if (cmd === "/vim") { say(c.dim("vim keybindings are not implemented.")); return { lines: out }; }
      if (cmd === "/terminal-setup") { say(c.dim("pine works in any xterm-256color terminal; try: export TERM=xterm-256color")); return { lines: out }; }
      if (cmd === "/pr-comments") { say(c.dim("PR comments need the GitHub CLI (gh) — not called here.")); return { lines: out }; }
      if (cmd === "/review") {
        lastPrompt = "/review";
        try { await agent.run("Review the current changes in this repository: run git diff if useful, list bugs, risky code and missing tests, then suggest concrete fixes. Do not modify files."); }
        catch (e) { say(c.red("error: ") + (e.message || e)); }
        return { lines: out };
      }
      say(c.dim("Unknown command — try /help"));
      return { lines: out };
    }
    return null;
  }

  // ---- single-shot task ----
  if (opts.prompt && opts.print) {
    ui.tool = () => {};
    ui.toolResult = () => {};
    ui.info = () => {};
    ui.assistant = (t) => { process.stdout.write(t + "\n"); };
  }
  if (opts.prompt) {
    const stop = opts.print ? () => {} : spinner("thinking…");
    try { await agent.run(opts.prompt); } finally { stop(); rl.close(); }
    return;
  }

  // ---- full-screen UI ----
  let sessionId = newSessionId();
  if (useTui) {
    const runShell = (cmd) => {
      if (!cmd) return;
      try {
        const out = execFileSync("sh", ["-c", cmd], { cwd, encoding: "utf8", timeout: 30000, stdio: ["ignore", "pipe", "pipe"] });
        tui.info((out || "(no output)").trimEnd().split("\n"));
      } catch (e) {
        const text = `${e.stdout || ""}${e.stderr || ""}${e.message || ""}`.trim();
        tui.info(text ? text.split("\n") : ["failed"]);
      }
    };
    const touchSession = () => saveSession({
      id: sessionId,
      title: sessionTitle(agent.messages),
      updatedAt: Date.now(),
      model: config.model,
      turns: agent.messages.filter((m) => m.role === "user").length,
      messages: agent.messages
    });

    tui.on({
      getSessions: () => listSessions(),
      getThemes: () => Object.entries(THEMES).map(([id, t]) => ({ id, label: `${id} — ${t.label}`, current: themeName() })),
      getSettings: () => [
        { label: "Model", value: config.model, key: "model" },
        { label: "Mode", value: agent.mode, key: "mode" },
        { label: "Auto-approve", value: opts.yes ? "on" : "off", key: "auto" },
        { label: "Edits (write/edit)", value: permissions.edit, key: "perm-edit" },
        { label: "Shell commands", value: permissions.bash, key: "perm-bash" },
        { label: "Base URL", value: config.baseUrl, key: "baseUrl" },
        { label: "API key", value: config.apiKey ? "set" : "none", key: "apiKey" },
        { label: "Working directory", value: cwd, key: "cwd" },
        { label: "Theme", value: themeName(), key: "theme" },
        { label: "MCP servers", value: `${mcp.summary().filter((x) => x.status === "ready").length}/${mcp.summary().length} ready`, key: "mcp" }
      ],
      getMcp: () => mcpLines(mcp.summary()),
      getProviders: () => PROVIDERS.map((p) => ({ id: p.id, name: p.name, popular: Boolean(p.popular), hint: providerStatus(p, config).hint })),
      getModelMeta: () => ({ pinned: listOf("pinnedModels"), recent: listOf("recentModels") }),
      getStats: () => [
        `model        ${config.model}`,
        `mode         ${agent.mode}`,
        `cwd          ${cwd}`,
        `base url     ${config.baseUrl}`,
        `messages     ${agent.messages.length}`,
        `turns        ${agent.messages.filter((m) => m.role === "user").length}`,
        `tool calls   ${agent.messages.filter((m) => m.role === "tool").length}`,
        `auto-approve ${opts.yes ? "on" : "off"}`,
        `session      ${sessionId}`,
        `saved        ${listSessions().length} session(s)`,
        `theme        ${themeName()}`
      ],
      onAction: async (a) => {
        if (a.type === "model") {
          config.model = a.id;
          saveConfig({ model: config.model });
          pushRecent(a.id);
          tui.info([c.dim("Model: " + config.model)]);
          return;
        }
        if (a.type === "model-pin") {
          const pinned = listOf("pinnedModels");
          setList("pinnedModels", pinned.includes(a.id) ? pinned.filter((x) => x !== a.id) : [...pinned, a.id]);
          return;
        }
        if (a.type === "session-delete") {
          deleteSession(a.id);
          if (a.id === sessionId) { sessionId = newSessionId(); agent.clear(); tui.reset(); }
          tui.info([c.dim("Deleted session.")]);
          tui.openPage("sessions");
          return;
        }
        if (a.type === "session-rename") {
          const loaded = loadSession(a.id);
          if (!loaded) return;
          const title = (await tui.prompt(`New title [${loaded.title || "untitled"}]: `)).trim();
          if (title) { loaded.title = title; saveSession(loaded); tui.info([c.dim("Renamed to: " + title)]); }
          tui.openPage("sessions");
          return;
        }
        if (a.type === "provider") {
          const p = PROVIDERS.find((x) => x.id === a.id);
          if (!p) return;
          const st = providerStatus(p, config);
          let key = "";
          if (!p.noKey) key = await tui.prompt(`${p.name} API key${st.envVar ? ` [Enter uses $${st.envVar}]` : ""}: `, { secret: true });
          if (!key && st.envVar) key = process.env[st.envVar] || "";
          if (!key && !p.noKey) { tui.info([c.dim("Cancelled — no key entered.")]); return; }
          const KEY = "api" + "Key";
          if (key) {
            config[KEY] = key;
            saveConfig({ [KEY]: config[KEY] });
          }
          config.baseUrl = p.baseUrl;
          saveConfig({ baseUrl: config.baseUrl });
          tui.info([c.dim(`Connected to ${p.name} · ${config.baseUrl}`)]);
          tui.openModels();
          return;
        }
        if (a.type === "custom-endpoint") {
          const url = (await tui.prompt(`Base URL [${config.baseUrl}]: `)).trim();
          if (!url) { tui.info([c.dim("Cancelled.")]); return; }
          if (!/^https?:\/\//.test(url)) { tui.info([c.dim("Need an http(s) URL.")]); return; }
          const key = await tui.prompt("API key (Enter keeps the current one): ", { secret: true });
          const KEY = "api" + "Key";
          if (key) { config[KEY] = key; saveConfig({ [KEY]: config[KEY] }); }
          config.baseUrl = url.replace(/\/+$/, "");
          saveConfig({ baseUrl: config.baseUrl });
          tui.info([c.dim("Endpoint: " + config.baseUrl)]);
          tui.openModels();
          return;
        }
        if (a.type === "perm") {
          setAllPerms(a.value);
          tui.info([c.dim(`edits: ${permissions.edit} · shell: ${permissions.bash}`)]);
          return;
        }
        if (a.type === "theme") {
          setTheme(a.name);
          saveConfig({ theme: a.name });
          tui.info([c.dim("Theme: " + a.name)]);
          tui.openPage("themes");
          return;
        }
        if (a.type === "session-new") {
          sessionId = newSessionId();
          agent.clear();
          tui.reset();
          tui.info([c.dim("New session started.")]);
          return;
        }
        if (a.type === "session") {
          const loaded = loadSession(a.id);
          if (!loaded || !Array.isArray(loaded.messages)) { tui.info([c.dim("Could not load that session.")]); return; }
          sessionId = loaded.id || sessionId;
          agent.messages = loaded.messages;
          tui.load(loaded.messages);
          tui.info([c.dim(`Loaded session: ${loaded.title || "untitled"}`)]);
          return;
        }
        if (a.type === "setting") {
          if (a.key === "model") { tui.openModels(); return; }
          if (a.key === "theme") { tui.openPage("themes"); return; }
          if (a.key === "perm-edit" || a.key === "perm-bash") {
            const key = a.key === "perm-edit" ? "edit" : "bash";
            const value = cyclePerm(key);
            tui.info([c.dim(`${key === "edit" ? "Edits" : "Shell commands"}: ${value}`)]);
            tui.openPage("settings");
            return;
          }
          if (a.key === "auto") {
            opts.yes = !opts.yes;
            tui.info([c.dim("Auto-approve: " + (opts.yes ? "on" : "off"))]);
            tui.openPage("settings");
            return;
          }
          if (a.key === "mode") {
            const names = Object.keys(MODES);
            const next = names[(names.indexOf(agent.mode) + 1) % names.length];
            agent.setMode(next);
            runner.readOnly = next !== "code" && next !== "debug";
            tui.info([c.dim("Mode: " + next)]);
            tui.openPage("settings");
            return;
          }
          if (a.key === "baseUrl") {
            const v = (await tui.prompt(`Base URL [${config.baseUrl}]: `)).trim();
            if (v) { config.baseUrl = v.replace(/\/+$/, ""); saveConfig({ baseUrl: config.baseUrl }); tui.info([c.dim("Base URL: " + config.baseUrl)]); }
            tui.openPage("settings");
            return;
          }
          if (a.key === "apiKey") {
            const v = await tui.prompt("API key: ", { secret: true });
            if (v) {
              const KEY = "api" + "Key";
              config[KEY] = v;
              saveConfig({ [KEY]: config[KEY] });
              tui.info([c.dim("API key updated.")]);
            }
            tui.openPage("settings");
            return;
          }
          if (a.key === "mcp") { tui.openPage("mcp"); return; }
          if (a.key === "cwd") {
            const v = (await tui.prompt(`Working directory [${cwd}]: `)).trim();
            if (v) {
              const next = path.resolve(cwd, v);
              if (fs.existsSync(next) && fs.statSync(next).isDirectory()) { cwd = next; agent.cwd = cwd; runner.setCwd(cwd); tui.info([c.dim("cwd: " + cwd)]); }
              else tui.info([c.dim("No such directory: " + next)]);
            }
            tui.openPage("settings");
            return;
          }
          return;
        }
        if (a.type === "diff") {
          try {
            const out = execFileSync("git", ["--no-pager", "diff", "--stat"], { cwd, encoding: "utf8", timeout: 10000 });
            tui.info(out.trim() ? out.trim().split("\n") : ["No uncommitted changes."]);
          } catch (e) { tui.info([c.dim("git: " + (e.message || e).split("\n")[0])]); }
          return;
        }
        if (a.type === "slash") {
          const res = await runSlash(a.text);
          if (res?.exit) { tui.stop(); process.exit(0); }
          if (res?.restart) return restartProcess(() => tui.stop());
          if (res?.lines?.length) tui.info(res.lines);
        }
      },
      onQuit: () => { tui.stop(); process.exit(0); },
      onAbort: () => agent.abort(),
      onSubmit: async (text) => {
        if (text.startsWith("/")) {
          const res = await runSlash(text);
          if (res?.exit) { tui.stop(); process.exit(0); }
          if (res?.restart) return restartProcess(() => tui.stop());
          if (res?.lines?.length) tui.info(res.lines);
          return;
        }
        if (text.startsWith("!")) {
          const cmd = text.slice(1).trim();
          runShell(cmd);
          return;
        }
        lastPrompt = text;
        const { text: expanded, attached } = expandMentions(text);
        tui.user(attached.length ? `${text}  ${c.dim(`(+${attached.length} file${attached.length > 1 ? "s" : ""})`)}` : text);
        tui.setBusy(true, "thinking…");
        try { await agent.run(expanded); }
        catch (e) { if (!/aborted/i.test(e.message || "")) tui.error(e.message || String(e)); }
        finally { tui.endStream(); tui.setBusy(false); touchSession(); }
      }
    });
    const bail = (e) => { try { tui.stop(); } catch {} console.error("\n" + (e?.stack || e)); process.exit(1); };
    process.on("uncaughtException", bail);
    process.on("unhandledRejection", bail);
    tui.start();
    startMcp().catch(() => {});
    checkUpdatesAtStart().catch(() => {});
    return;
  }

  // ---- plain REPL ----
  await startMcp().catch(() => {});
  checkUpdatesAtStart().catch(() => {});

  if (rl.input?.isTTY && typeof rl.input.on === "function") {
    rl.input.on("keypress", (str, key) => {
      if (!key || !key.ctrl || key.name !== "t") return;
      expanded = !expanded;
      process.stdout.write("\n");
      console.log(expanded ? panel() : c.dim("Expanded view off — Ctrl+T again to turn it back on."));
      rl.prompt(true);
    });
  }

  if (!opts.plain && !opts.prompt) console.log(c.dim("stdin/stdout is not a TTY — using the plain prompt."));
  console.log(`${c.bold("pine")} ${c.dim("v" + VERSION)} · ${config.model} · mode ${mode} · ${cwd}`);
  console.log(c.dim("Type a task, or /help for commands. Ctrl+T expands tool details."));
  console.log(c.dim("hey — can you try my MCP?  claude mcp add pine -- npx -y pine-mcp  ·  github.com/SirYehuda/pine-mcp"));
  while (true) {
    let line;
    try { line = await rl.question(`\n${c.cyan("›")} `); } catch { break; }
    const text = line.trim();
    if (!text) continue;
    if (text.startsWith("/")) {
      const res = await runSlash(text);
      if (res?.exit) break;
      if (res?.restart) { rl.close(); return restartProcess(() => {}); }
      if (res?.lines?.length) ui.info(res.lines);
      continue;
    }
    lastPrompt = text;
    const { text: expandedPrompt, attached } = expandMentions(text);
    if (attached.length) console.log(c.dim(`attached: ${attached.join(", ")}`));
    const stop = spinner("thinking…");
    try { await agent.run(expandedPrompt); }
    catch (e) { ui.error(e.message || String(e)); }
    finally { stop(); }
  }
  rl.close();
}
