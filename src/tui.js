// Full-screen terminal UI (alternate screen buffer, panes, live streaming).
// Zero dependencies: raw ANSI + keypress events.
import { StringDecoder } from "node:string_decoder";
import fs from "node:fs";
import { spawnSync } from "node:child_process";
import os from "node:os";
import path from "node:path";
import { c, bgEscape, fgEscape, resetEscape } from "./ui.js";

const ESC = "\x1b";
const ANSI = /\x1b\[[0-9;]*m/g;
const vlen = (s) => [...String(s).replace(ANSI, "")].length;

function clip(s, w) {
  let out = "", n = 0, i = 0;
  while (i < s.length && n < w) {
    if (s[i] === ESC) {
      const m = s.slice(i).match(/^\x1b\[[0-9;]*m/);
      if (m) { out += m[0]; i += m[0].length; continue; }
    }
    out += s[i++]; n++;
  }
  return out + resetEscape();
}
function fit(s, w) {
  const n = vlen(s);
  if (n > w) return clip(s, w);
  return s + " ".repeat(Math.max(0, w - n));
}
function wrapPlain(text, w) {
  const out = [];
  for (const para of String(text).split("\n")) {
    if (!para.trim()) { out.push(""); continue; }
    let line = "";
    for (const word of para.split(/\s+/)) {
      if (!line) line = word;
      else if (vlen(line) + 1 + vlen(word) <= w) line += " " + word;
      else { out.push(line); line = word; }
    }
    out.push(line);
  }
  return out;
}

const SPIN = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const LABEL_W = 6;

export function createTui({ version, config, commands, getCwd, getMode, getAutoApprove, getModels, getFiles }) {
  const items = [];
  const history = [];
  let histIdx = -1;
  let input = "", cursor = 0;
  let scroll = 0;
  let maxScroll = 0;
  let mouseBuf = null;
  let dialog = null; // { kind: "commands"|"models", query, idx, items, loading, error }
  let modelNameCache = [];
  let usageText = "";
  let modelCacheLoading = false;
  let lastKey = { name: "", ctrl: false, at: 0 };

  const PALETTE = [
    { group: "Suggested", label: "Switch session", hint: "ctrl+x l", action: { type: "page", page: "sessions" } },
    { group: "Suggested", label: "Switch model", hint: "ctrl+x m", action: { type: "models" } },
    { group: "Suggested", label: "Open settings", hint: "ctrl+x s", action: { type: "page", page: "settings" } },
    { group: "Session", label: "New session", action: { type: "session-new" } },
    { group: "Session", label: "Clear chat", action: { type: "slash", text: "/clear" } },
    { group: "Session", label: "Compact history", action: { type: "slash", text: "/compact" } },
    { group: "Session", label: "Save transcript", action: { type: "slash", text: "/save" } },
    { group: "Session", label: "Undo last change", action: { type: "slash", text: "/undo" } },
    { group: "Session", label: "Retry last request", action: { type: "slash", text: "/retry" } },
    { group: "Session", label: "Restart pine", action: { type: "slash", text: "/restart" } },
    { group: "Session", label: "Exit pine", action: { type: "slash", text: "/exit" } },
    { group: "Project", label: "Write .pinerules", action: { type: "slash", text: "/init" } },
    { group: "Project", label: "Show .pinerules", action: { type: "slash", text: "/rules" } },
    { group: "Project", label: "Change working directory", action: { type: "slash", text: "/cwd" } },
    { group: "Project", label: "Connect an integration", action: { type: "page", page: "connect" } },
    { group: "VCS", label: "Show the diff", hint: "/diff", action: { type: "slash", text: "/diff" } },
    { group: "System", label: "Doctor", hint: "/doctor", action: { type: "slash", text: "/doctor" } },
    { group: "Session", label: "Share session", hint: "/share", action: { type: "slash", text: "/share" } },
    { group: "VCS", label: "Open diff viewer", hint: "git diff --stat", action: { type: "diff" } },
    { group: "Permissions", label: "Allow all commands", hint: "ctrl+x a", action: { type: "perm", value: "allow" } },
    { group: "Permissions", label: "Ask before every tool", action: { type: "perm", value: "ask" } },
    { group: "Permissions", label: "Deny edits and shell", action: { type: "perm", value: "deny" } },
    { group: "System", label: "Check for updates", hint: "/update", action: { type: "slash", text: "/update" } },
    { group: "System", label: "MCP servers", hint: "/mcp", action: { type: "page", page: "mcp" } },
    { group: "System", label: "Themes", action: { type: "page", page: "themes" } },
    { group: "System", label: "Usage statistics", action: { type: "page", page: "usage" } },
    { group: "System", label: "List models", action: { type: "slash", text: "/models" } },
    { group: "System", label: "Config", action: { type: "slash", text: "/config" } },
    { group: "System", label: "Help", action: { type: "page", page: "help" } }
  ];

  function openPalette() { dialog = { kind: "commands", query: "", idx: 0, items: PALETTE }; requestRender(); }
  function buildModelItems(list) {
    const meta = handlers.getModelMeta ? handlers.getModelMeta() : { pinned: [], recent: [] };
    const pinned = meta.pinned || [];
    const recent = meta.recent || [];
    const byId = new Map((list || []).map((m) => [m.id || m, m]));
    const items = [];
    const seen = new Set();
    const pushItem = (id, group) => {
      const m = byId.get(id) || { id };
      if (seen.has(id)) return;
      seen.add(id);
      items.push({ label: m.id, hint: m.provider || "", value: m.id, group, pinned: pinned.includes(id) });
    };
    for (const id of pinned) pushItem(id, "Pinned");
    for (const id of recent) pushItem(id, "Recent");
    for (const m of list || []) pushItem(m.id || m, "All models");
    return items;
  }

  function openModels() {
    dialog = { kind: "models", query: "", idx: 0, items: [], loading: true, freeOnly: false, models: [] };
    requestRender();
    Promise.resolve()
      .then(() => (getModels ? getModels() : []))
      .then((list) => {
        if (!dialog || dialog.kind !== "models") return;
        dialog.models = list || [];
        dialog.items = buildModelItems(dialog.models);
        dialog.loading = false;
        requestRender();
      })
      .catch((e) => {
        if (!dialog || dialog.kind !== "models") return;
        dialog.items = [];
        dialog.loading = false;
        dialog.error = e.message || String(e);
        requestRender();
      });
  }

  function dialogItems() {
    if (!dialog || dialog.kind === "text") return [];
    const q = dialog.query.trim().toLowerCase();
    let pool = dialog.items || [];
    if (dialog.kind === "models" && dialog.freeOnly) pool = pool.filter((it) => /free/i.test(it.label) || /free/i.test(it.hint || ""));
    if (!q) return pool;
    return pool.filter((it) => `${it.label} ${it.hint || ""} ${it.group || ""}`.toLowerCase().includes(q));
  }

  function openList(kind, title, items) {
    dialog = { kind, title, query: "", idx: 0, items };
    requestRender();
  }

  function openText(title, lines) {
    dialog = { kind: "text", title, text: Array.isArray(lines) ? lines : [String(lines)], scroll: 0 };
    requestRender();
  }

  function helpLines() {
    const out = ["Commands"];
    const w = Math.max(...commands.map((x) => (x.name + (x.args ? " " + x.args : "")).length)) + 2;
    for (const cmd of commands) out.push("  " + (cmd.name + (cmd.args ? " " + cmd.args : "")).padEnd(w) + cmd.desc);
    out.push("", "Keys");
    out.push("  Ctrl+P          command palette");
    out.push("  Ctrl+X M        model picker");
    out.push("  Ctrl+X L        sessions");
    out.push("  Ctrl+X S        settings");
    out.push("  Ctrl+T          expand tool details");
    out.push("  Tab             complete slash commands");
    out.push("  Up / Down       scroll transcript, or history once you type");
    out.push("  PgUp / PgDn     scroll 10 lines · wheel works too");
    out.push("  Esc             close a dialog / jump to the bottom");
    out.push("  Ctrl+C          clear the line, cancel a request, or quit");
    out.push("  Ctrl+D          quit on an empty line");
    out.push("  Ctrl+J          newline in the input");
    out.push("  Ctrl+U / Ctrl+W delete the line / a word");
    out.push("", "Input");
    out.push("  /command        any slash command runs through the same registry");
    out.push("  !cmd            runs a shell command without asking the model");
    return out;
  }

  function openPage(page) {
    if (page === "sessions") {
      const list = handlers.getSessions ? handlers.getSessions() : [];
      const items = [{ label: "New session", hint: "start fresh", action: { type: "session-new" } }];
      for (const sess of list) {
        items.push({
          label: sess.title,
          hint: `${sess.turns || 0} turns${sess.model ? " · " + sess.model : ""}`,
          action: { type: "session", id: sess.id }
        });
      }
      if (items.length === 1) items.push({ label: "No saved sessions yet", hint: "", action: null });
      openList("sessions", "Sessions", items);
      return;
    }
    if (page === "settings") {
      const rows = handlers.getSettings ? handlers.getSettings() : [];
      openList("settings", "Settings", rows.map((r) => ({ label: r.label, hint: r.value, action: { type: "setting", key: r.key } })));
      return;
    }
    if (page === "themes") {
      const list = handlers.getThemes ? handlers.getThemes() : [];
      openList("themes", "Themes", list.map((t) => ({ label: t.label, hint: t.id === t.current ? "current" : t.id, action: { type: "theme", name: t.id } })));
      return;
    }
    if (page === "connect") {
      const list = handlers.getProviders ? handlers.getProviders() : [];
      const items = [];
      for (const p of list.filter((x) => x.popular)) items.push({ group: "Popular", label: p.name, hint: p.hint, action: { type: "provider", id: p.id } });
      items.push({ group: "Services", label: "Custom endpoint (enter a URL)", hint: "any OpenAI-compatible", action: { type: "custom-endpoint" } });
      for (const p of list.filter((x) => !x.popular)) items.push({ group: "Services", label: p.name, hint: p.hint, action: { type: "provider", id: p.id } });
      openList("connect", "Connect an integration", items);
      return;
    }
    if (page === "mcp") {
      openText("MCP servers", handlers.getMcp ? handlers.getMcp() : ["No MCP servers configured."]);
      return;
    }
    if (page === "usage") {
      openText("Usage statistics", handlers.getStats ? handlers.getStats() : ["(no statistics)"]);
      return;
    }
    openText("Help", helpLines());
  }

  function closeDialog() { dialog = null; requestRender(); }

  function chooseDialog() {
    const items = dialogItems();
    const it = items[dialog.idx];
    if (!it) return;
    if (dialog.kind === "models") {
      const value = it.value;
      closeDialog();
      handlers.onAction?.({ type: "model", id: value });
      return;
    }
    if (!it.action) return;
    if (it.action.type === "models") { openModels(); return; }
    if (it.action.type === "page") { openPage(it.action.page); return; }
    const action = it.action;
    closeDialog();
    handlers.onAction?.(action);
  }
  let busy = false, spin = 0;
  let expanded = false;
  let status = "";
  let pending = null;
  let completion = null;
  let closed = false;
  let scheduled = false;
  let timer = null;

  const handlers = { onSubmit: async () => {}, onQuit: () => {}, onAbort: () => {} };

  // ---------- transcript model ----------
  const push = (item) => { items.push(item); requestRender(); };

  const PAD = " ".repeat(LABEL_W + 1); // text column

  function buildLines(W) {
    const out = [];
    const bodyW = Math.max(10, W - LABEL_W - 1);
    const label = (name, color) => color(name.padEnd(LABEL_W).slice(0, LABEL_W));
    for (const it of items) {
      if (it.type === "user" || it.type === "assistant") {
        const isUser = it.type === "user";
        const lines = wrapPlain(it.text, bodyW);
        lines.forEach((l, i) => {
          const lead = i === 0 ? label(isUser ? "you" : "pine", isUser ? c.cyan : c.magenta) : " ".repeat(LABEL_W);
          out.push(lead + " " + (isUser ? c.bold(l) : l));
        });
        out.push("");
      } else if (it.type === "tool") {
        const head = `${c.cyan("⚙ " + it.name)} ${c.dim(it.summary)}`;
        out.push(PAD + head);
        if (expanded) {
          for (const l of String(it.args).split("\n").slice(0, 24)) out.push(c.dim(PAD + "  " + l.slice(0, bodyW - 2)));
        }
      } else if (it.type === "result") {
        if (!expanded) continue;
        const lines = it.lines.slice(0, 8);
        for (const l of lines) out.push(c.dim(PAD + "  " + l.slice(0, bodyW - 2)));
        if (it.lines.length > 8) out.push(c.dim(PAD + `  … ${it.lines.length - 8} more line(s)`));
      } else if (it.type === "info") {
        for (const raw of it.lines) {
          for (const l of String(raw).split("\n")) {
            for (const w of wrapPlain(l, W - 2)) out.push(" " + c.dim(w));
          }
        }
        out.push("");
      } else if (it.type === "error") {
        for (const l of wrapPlain(it.text, bodyW)) out.push(" " + c.red(l));
        out.push("");
      } else if (it.type === "rule") {
        out.push(c.dim("─".repeat(W)));
      }
    }
    return out;
  }

  // ---------- rendering ----------
  function header(W) {
    const left = ` pine v${version} `;
    const raw = typeof getAutoApprove === "function" ? getAutoApprove() : getAutoApprove;
    const modeText = typeof raw === "string" ? raw : (raw ? "auto" : "ask");
    const flags = `${config.model} · ${getMode()} · ${modeText}${usageText ? " · " + usageText : ""} `;
    const room = Math.max(0, W - vlen(left) - 1);
    let right = `${flags.trimEnd()} · ${shortPath(getCwd())} `;
    if (vlen(right) > room) right = flags;
    if (vlen(right) > room) right = clip(right, room);
    const gap = Math.max(1, W - vlen(left) - vlen(right));
    return `\x1b[7m${fit(left + " ".repeat(gap) + right, W)}` + resetEscape();
  }
  const shortPath = (p) => (p.length > 30 ? "…" + p.slice(-29) : p);

  const HINTS = " /help · Ctrl+P commands · Ctrl+X M models · Ctrl+T details · ^Y copy · Ctrl+C quit";

  function footer(W) {
    if (pending) {
      const q = pending.kind === "confirm" ? `${pending.question} [y/N]` : `${pending.question}`;
      return c.yellow(fit(" " + q, W));
    }
    if (busy) return c.dim(fit(` ${SPIN[spin % SPIN.length]} ${status || "working…"}`, W));
    if (status) return c.dim(fit(" " + status, W));
    if (scroll > 0) return c.dim(fit(` ↑ ${scroll} line(s) scrolled · Esc jumps back to the bottom`, W));
    return c.dim(fit(HINTS, W));
  }

  function inputLines(W) {
    const inner = Math.max(10, W - 6);
    const raw = pending?.kind === "prompt" ? (pending.value || "") : input;
    const shown = pending?.secret ? "*".repeat(vlen(raw)) : raw;
    const chunks = [];
    const chars = [...shown];
    for (let i = 0; i < chars.length; i += inner) chunks.push(chars.slice(i, i + inner).join(""));
    if (!chunks.length) chunks.push("");
    return { chunks, inner };
  }


  // ---------- modal dialogs (command palette / model picker) ----------
  let overlayCursor = null;

  function drawDialogInto(lines, W, H) {
    const bw = Math.max(34, Math.min(W - 4, 78));
    const left = Math.max(0, Math.floor((W - bw) / 2));
    const inner = bw - 2;
    const out = [];
    const push = (o) => out.push(o);

    const isModels = dialog.kind === "models";
    const defaultTitle = dialog.kind === "commands" ? "Search commands"
      : dialog.kind === "models" ? `Select a model${dialog.freeOnly ? " · free only" : ""}`
      : (dialog.title || "Select a model");
    const title = dialog.query || defaultTitle;
    push({ text: " " + title, right: "esc ", search: true });
    push({ rule: true });

    if (dialog.kind === "text") {
      const rowsText = [];
      for (const line of dialog.text) {
        if (vlen(line) <= inner - 1) rowsText.push(line);
        else for (const w of wrapPlain(line, inner - 1)) rowsText.push(w);
      }
      const maxText = Math.max(3, Math.min(H - 9, 20));
      dialog.scroll = Math.max(0, Math.min(dialog.scroll || 0, Math.max(0, rowsText.length - maxText)));
      for (const line of rowsText.slice(dialog.scroll, dialog.scroll + maxText)) push({ text: " " + line });
      push({ rule: true });
      push({ text: " ↑↓ scroll · esc close", dim: true });
    } else if (isModels && dialog.loading) push({ text: " loading models…", dim: true });
    else if (isModels && dialog.error) push({ text: " " + dialog.error, dim: true });
    else {
      const items = dialogItems();
      if (!items.length) push({ text: isModels && dialog.query ? " no matching models" : " no matches", dim: true });
      const disp = [];
      let lastGroup = null, selRow = 0, count = 0;
      for (const it of items) {
        if (it.group && it.group !== lastGroup) { disp.push({ header: it.group }); lastGroup = it.group; }
        if (count === dialog.idx) selRow = disp.length;
        disp.push({ item: it });
        count++;
      }
      const maxRows = Math.max(3, Math.min(H - 9, 14));
      const startRow = Math.max(0, Math.min(selRow - Math.floor(maxRows / 2), disp.length - maxRows));
      const window = disp.slice(startRow, startRow + maxRows);
      for (const d of window) {
        if (d.header) { push({ text: " " + d.header, dim: true }); continue; }
        const it = d.item;
        const active = d === disp[selRow];
        const star = it.pinned ? "★ " : "";
        push({ text: (active ? " ▸ " : "   ") + star + it.label, right: it.hint ? it.hint + " " : "", sel: active });
      }
    }
    push({ rule: true });
    if (dialog.kind !== "text") {
      push({
        text: isModels ? " enter choose · ^F pin · ^O free only · esc close"
          : dialog.kind === "sessions" ? " enter open · ^R rename · del delete · esc close"
          : dialog.kind === "settings" ? " enter edit · esc close"
          : dialog.kind === "themes" ? " enter apply · esc close"
          : dialog.kind === "connect" ? " enter connect · type to search · esc close"
          : " enter run · type to search · esc close",
        dim: true
      });
    }

    const rows = out.map((o) => {
      if (o.rule) return c.dim("│" + "─".repeat(inner) + "│");
      let body = o.text;
      let right = o.right || "";
      const fill = Math.max(1, inner - vlen(body) - vlen(right));
      let content = body + " ".repeat(fill) + right;
      if (vlen(content) > inner) content = clip(content, inner);
      content = fit(content, inner);
      if (o.sel) return `\x1b[7m│${content}│` + resetEscape();
      if (o.dim) return c.dim("│" + content + "│");
      return "│" + (o.search ? c.bold(content) : content) + "│";
    });

    const top = Math.max(1, Math.floor((H - rows.length) / 2));
    for (let i = 0; i < rows.length; i++) {
      const row = top + i;
      if (row >= lines.length) break;
      const padL = " ".repeat(left);
      const padR = " ".repeat(Math.max(0, W - left - bw));
      lines[row] = fit(padL + rows[i] + padR, W);
    }
    overlayCursor = { row: top + 2, col: left + 2 + vlen(dialog.query) }; // +2: border
  }

  function render() {
    if (closed) return;
    scheduled = false;
    const W = process.stdout.columns || 80;
    const H = process.stdout.rows || 24;
    const body = buildLines(W);
    const { chunks, inner } = inputLines(W);
    const boxH = chunks.length + 2;
    const sug = completion && completion.items.length ? Math.min(6, completion.items.length) : 0;
    const sugH = sug ? sug + 1 : 0;
    const transcriptH = Math.max(3, H - 1 - boxH - 1 - sugH);

    maxScroll = Math.max(0, body.length - transcriptH);
    if (scroll > maxScroll) scroll = maxScroll;
    const end = body.length - scroll;
    const start = Math.max(0, end - transcriptH);
    const view = body.slice(start, end);
    while (view.length < transcriptH) view.push("");

    const lines = [header(W)];
    for (const l of view) lines.push(fit(l, W));

    if (sug) {
      const total = completion.items.length;
      const start = Math.max(0, Math.min(completion.idx - Math.floor(sug / 2), total - sug));
      completion.items.slice(start, start + sug).forEach((name, i) => {
        const index = start + i;
        const cmd = commands.find((x) => x.name === name);
        const active = index === completion.idx;
        const label = completion.kind === "file" ? name : (cmd ? `${cmd.name}${cmd.args ? " " + cmd.args : ""}` : name);
        const w = completion.kind === "command" ? 17 : Math.min(46, Math.max(17, W - 14));
        const counter = active && total > sug ? ` ${index + 1}/${total}` : "";
        const text = `${active ? "▸ " : "  "}${label.padEnd(w)} ${cmd ? cmd.desc : ""}${counter}`;
        lines.push(fit(active ? `\x1b[7m${clip(text, W)}` : c.dim(clip(text, W)), W));
      });
      lines.push(fit(c.dim("  " + "─".repeat(Math.max(0, W - 4))), W));
    }

    const border = c.dim("─".repeat(W));
    const edge = c.dim("│");
    const marker = pending?.kind === "prompt" ? c.yellow("› ") : c.cyan("› ");
    lines.push(fit(border, W));
    chunks.forEach((chunk, i) => {
      const lead = i === 0 ? marker : "  ";
      const filled = chunk + " ".repeat(Math.max(0, inner - vlen(chunk)));
      lines.push(fit(edge + " " + lead + filled + " " + edge, W));
    });
    lines.push(fit(border, W));
    lines.push(footer(W));

    // cursor position inside the input box
    const raw = pending?.kind === "prompt" ? (pending.value || "") : input;
    const pos = pending?.kind === "prompt" ? [...(pending.value || "")].length : cursor;
    const rowIn = Math.min(chunks.length - 1, Math.floor(pos / inner));
    const colIn = pos % inner;
    let cursorRow = 1 + transcriptH + sugH + 1 + 1 + rowIn; // header + body + sug + border
    let cursorCol = 5 + colIn; // “│ ” + “› ”
    if (overlayCursor) { cursorRow = overlayCursor.row; cursorCol = overlayCursor.col; }

    if (dialog) drawDialogInto(lines, W, H); else overlayCursor = null;

    // Absolute positioning + autowrap off: a full-width line can never push the frame down.
    let buf = ESC + "[?7l" + fgEscape() + bgEscape();
    for (let i = 0; i < lines.length; i++) buf += ESC + `[${i + 1};1H` + fit(lines[i], W);
    buf += resetEscape() + ESC + "[?7h" + ESC + `[${cursorRow};${cursorCol}H` + ESC + "[?25h";
    process.stdout.write(buf);
  }

  function requestRender() {
    if (scheduled || closed) return;
    scheduled = true;
    setImmediate(render);
  }

  // ---------- scrolling / history ----------
  function scrollBy(delta) {
    const next = Math.max(0, Math.min(maxScroll, scroll + delta));
    if (next !== scroll) { scroll = next; requestRender(); }
  }
  function historyMove(dir) {
    if (!history.length) return;
    if (histIdx < 0) { if (dir > 0) return; histIdx = history.length - 1; }
    else histIdx = histIdx + dir;
    if (histIdx >= history.length) { histIdx = -1; input = ""; }
    else { histIdx = Math.max(0, histIdx); input = history[histIdx] || ""; }
    cursor = [...input].length;
    onEdit();
  }
  // ---------- input editing ----------
  function insert(str) {
    const chars = [...input];
    chars.splice(cursor, 0, ...str);
    input = chars.join("");
    cursor += [...str].length;
    onEdit();
  }
  function fileMention() {
    const before = input.slice(0, cursor);
    const m = before.match(/@([^\s@]*)$/);
    if (!m) return null;
    return { frag: m[1], start: cursor - m[0].length };
  }

  function onEdit() {
    completion = null;
    const mention = fileMention();
    if (mention && getFiles) {
      const files = getFiles() || [];
      const matches = files.filter((f) => f.startsWith(mention.frag) && f !== mention.frag).slice(0, 40);
      if (matches.length) {
        completion = { items: matches, idx: 0, kind: "file", from: mention.start };
        requestRender();
        return;
      }
    }
    if (input.startsWith("/model ")) {
      const frag = input.slice(7);
      if (!modelNameCache.length) {
        if (!modelCacheLoading && getModels) {
          modelCacheLoading = true;
          Promise.resolve().then(() => getModels()).then((list) => {
            modelNameCache = (list || []).map((m) => m.id || m);
            modelCacheLoading = false;
            if (input.startsWith("/model ")) onEdit();
          }).catch(() => { modelCacheLoading = false; });
        }
      } else if (frag) {
        const matches = modelNameCache.filter((n) => n.startsWith(frag));
        if (matches.length) completion = { items: matches, idx: 0, prefix: "/model ", kind: "model" };
      }
    } else if (input.startsWith("/") && !input.includes(" ")) {
      const matches = commands.map((x) => x.name).filter((n) => n.startsWith(input));
      if (matches.length && matches[0] !== input) completion = { items: matches, idx: 0, prefix: "", kind: "command" };
    }
    requestRender();
  }

  function editing(key, str) {
    const chars = [...input];
    if (key.name === "backspace") { if (cursor > 0) { chars.splice(cursor - 1, 1); input = chars.join(""); cursor--; onEdit(); } return true; }
    if (key.name === "delete") { if (cursor < chars.length) { chars.splice(cursor, 1); input = chars.join(""); onEdit(); } return true; }
    if (key.name === "left") { cursor = Math.max(0, cursor - 1); requestRender(); return true; }
    if (key.name === "right") { cursor = Math.min(chars.length, cursor + 1); requestRender(); return true; }
    if (key.name === "home" || (key.ctrl && key.name === "a")) { cursor = 0; requestRender(); return true; }
    if (key.name === "end" || (key.ctrl && key.name === "e")) { cursor = chars.length; requestRender(); return true; }
    if (key.ctrl && key.name === "u") { input = ""; cursor = 0; onEdit(); return true; }
    if (key.ctrl && key.name === "w") {
      const before = chars.slice(0, cursor).join("").replace(/\S*\s*$/, "");
      input = before + chars.slice(cursor).join("");
      cursor = [...before].length;
      onEdit();
      return true;
    }
    if (key.ctrl && (key.name === "j" || key.name === "m")) { insert("\n"); return true; }
    return false;
  }

  // ---------- modal keys ----------
  let chord = 0; // remember a Ctrl+X prefix

  function handleDialogKey(str, key) {
    if (dialog.kind === "text") {
      if (key.name === "escape" || (key.ctrl && key.name === "c")) { closeDialog(); return; }
      if (key.name === "up" || key.name === "pageup") { dialog.scroll = Math.max(0, (dialog.scroll || 0) - (key.name === "pageup" ? 10 : 1)); requestRender(); return; }
      if (key.name === "down" || key.name === "pagedown") { dialog.scroll = (dialog.scroll || 0) + (key.name === "pagedown" ? 10 : 1); requestRender(); return; }
      return;
    }
    const n = dialogItems().length;
    if (dialog.kind === "models" && key.ctrl && key.name === "f") {
      const it = dialogItems()[dialog.idx];
      if (it && it.value) { handlers.onAction?.({ type: "model-pin", id: it.value }); openModels(); }
      return;
    }
    if (dialog.kind === "models" && key.ctrl && key.name === "o") {
      dialog.freeOnly = !dialog.freeOnly;
      dialog.idx = 0;
      requestRender();
      return;
    }
    if (dialog.kind === "sessions" && (key.name === "delete" || (key.ctrl && key.name === "d"))) {
      const it = dialogItems()[dialog.idx];
      if (it?.action?.type === "session") { closeDialog(); handlers.onAction?.({ type: "session-delete", id: it.action.id }); }
      return;
    }
    if (dialog.kind === "sessions" && key.ctrl && key.name === "r") {
      const it = dialogItems()[dialog.idx];
      if (it?.action?.type === "session") { closeDialog(); handlers.onAction?.({ type: "session-rename", id: it.action.id }); }
      return;
    }
    if (key.name === "escape" || (key.ctrl && key.name === "c")) { closeDialog(); return; }
    if (key.name === "up") { dialog.idx = Math.max(0, dialog.idx - 1); requestRender(); return; }
    if (key.name === "down") { dialog.idx = Math.min(Math.max(0, n - 1), dialog.idx + 1); requestRender(); return; }
    if (key.name === "pageup") { dialog.idx = Math.max(0, dialog.idx - 8); requestRender(); return; }
    if (key.name === "pagedown") { dialog.idx = Math.min(Math.max(0, n - 1), dialog.idx + 8); requestRender(); return; }
    if (key.name === "return" || key.name === "enter") { chooseDialog(); return; }
    if (key.name === "backspace") { dialog.query = [...dialog.query].slice(0, -1).join(""); dialog.idx = 0; requestRender(); return; }
    if (key.name === "tab") return;
    if (str && !key.ctrl && !key.meta) { dialog.query += str; dialog.idx = 0; requestRender(); }
  }

  // ---------- key handling ----------
  function onKey(str, key) {
    if (!key) return;
    if (dialog) return handleDialogKey(str, key);
    if (pending) return handlePendingKey(str, key);
    if (chord) {
      const fresh = Date.now() - chord < 2000;
      chord = 0;
      if (fresh && key.name === "m") { openModels(); return; }
      if (fresh && key.name === "p") { openPalette(); return; }
      if (fresh && key.name === "l") { openPage("sessions"); return; }
      if (fresh && key.name === "s") { openPage("settings"); return; }
      if (fresh && key.name === "t") { openPage("themes"); return; }
      if (fresh && key.name === "a") {
        const state = typeof getAutoApprove === "function" ? getAutoApprove() : "";
        handlers.onAction?.({ type: "perm", value: state === "allow all" ? "ask" : "allow" });
        return;
      }
    }
    if (key.ctrl && key.name === "x") { chord = Date.now(); requestRender(); return; }
    if (key.ctrl && key.name === "p") { openPalette(); return; }
    if (key.ctrl && key.name === "y") { copyLastAnswer(); return; }
    if (key.ctrl && key.name === "up") { historyMove(-1); return; }
    if (key.ctrl && key.name === "down") { historyMove(1); return; }
    if (key.ctrl && key.name === "c") {
      if (busy) { handlers.onAbort(); status = "aborting…"; requestRender(); }
      else if (input) { input = ""; cursor = 0; completion = null; requestRender(); }
      else handlers.onQuit();
      return;
    }
    if (key.ctrl && key.name === "d") { if (!input) handlers.onQuit(); return; }
    if (key.ctrl && key.name === "t") { expanded = !expanded; requestRender(); return; }
    if (key.name === "escape") { completion = null; scrollBy(-scroll); requestRender(); return; }
    if (key.name === "pageup") { scrollBy(10); return; }
    if (key.name === "pagedown") { scrollBy(-10); return; }
    if (key.shift && key.name === "up") { scrollBy(1); return; }
    if (key.shift && key.name === "down") { scrollBy(-1); return; }
    if (key.ctrl && key.name === "n") { historyMove(1); return; }
    if (completion && (key.name === "up" || key.name === "down")) {
      const total = completion.items.length || 1;
      completion.idx = (completion.idx + (key.name === "up" ? -1 : 1) + total) % total;
      requestRender();
      return;
    }
    if (completion && (key.name === "return" || key.name === "enter")) { acceptCompletion(); return; }
    if (key.name === "up") {
      // empty line: scroll the transcript; with text typed: recall history
      if (!input && maxScroll > 0) { scrollBy(1); return; }
      historyMove(-1);
      return;
    }
    if (key.name === "down") {
      if (scroll > 0) { scrollBy(-1); return; }
      historyMove(1);
      return;
    }
    if (key.name === "tab") {
      if (completion) acceptCompletion();
      return;
    }
    if (key.name === "return" || key.name === "enter") { submit(); return; }
    if (editing(key, str)) return;
    if (str && !key.ctrl && !key.meta) insert(str);
  }

  function handlePendingKey(str, key) {
    const p = pending;
    if (p.kind === "confirm") {
      if (key.name === "escape" || (key.ctrl && key.name === "c")) { pending = null; p.resolve(false); requestRender(); return; }
      const ch = (str || "").toLowerCase();
      if (ch === "y") { pending = null; p.resolve(true); requestRender(); }
      else if (ch === "n" || key.name === "return" || key.name === "enter") { pending = null; p.resolve(false); requestRender(); }
      return;
    }
    // text prompt
    if (key.ctrl && key.name === "c") { pending = null; p.resolve(""); requestRender(); return; }
    if (key.name === "return" || key.name === "enter") { const v = p.value || ""; pending = null; p.resolve(v.trim()); requestRender(); return; }
    if (key.name === "backspace") { p.value = ([...(p.value || "")].slice(0, -1)).join(""); requestRender(); return; }
    if (str && !key.ctrl && !key.meta) { p.value = (p.value || "") + str; requestRender(); }
  }

  function copyLastAnswer() {
    let text = "";
    for (let i = items.length - 1; i >= 0; i--) {
      if (items[i].type === "assistant" && items[i].text) { text = items[i].text; break; }
    }
    if (!text) { status = "nothing to copy yet"; requestRender(); return; }
    const tools = process.platform === "darwin" ? [["pbcopy", []]]
      : process.platform === "win32" ? [["clip", []]]
      : [["wl-copy", []], ["xclip", ["-selection", "clipboard"]], ["xsel", ["-ib"]]];
    for (const [cmd, args] of tools) {
      try {
        const r = spawnSync(cmd, args, { input: text, timeout: 3000 });
        if (r.status === 0) { status = `copied ${text.length} chars to the clipboard`; requestRender(); return; }
      } catch {}
    }
    status = "no clipboard tool found";
    requestRender();
  }

  function acceptCompletion() {
    if (!completion) return;
    const pick = completion.items[completion.idx] || "";
    if (completion.kind === "file") {
      const before = input.slice(0, completion.from);
      const after = input.slice(cursor);
      input = before + "@" + pick + " " + after;
      cursor = [...(before + "@" + pick + " ")].length;
      completion = null;
      onEdit();
      requestRender();
      return;
    }
    input = (completion.prefix || "") + pick + (completion.kind === "model" ? "" : " ");
    cursor = [...input].length;
    completion = null;
    onEdit();
    requestRender();
  }

  function submit() {
    const text = input.trim();
    if (!text) { input = ""; cursor = 0; return; }
    if (completion && input === "" ) return;
    history.push(text);
    histIdx = -1;
    input = ""; cursor = 0; completion = null; scroll = 0;
    requestRender();
    handlers.onSubmit(text);
  }

  // ---------- input decoder (does not rely on readline) ----------
  const SEQ = {
    "\x1b[A": "up", "\x1bOA": "up", "\x1b[B": "down", "\x1bOB": "down",
    "\x1b[C": "right", "\x1bOC": "right", "\x1b[D": "left", "\x1bOD": "left",
    "\x1b[H": "home", "\x1bOH": "home", "\x1b[1~": "home", "\x1b[7~": "home",
    "\x1b[F": "end", "\x1bOF": "end", "\x1b[4~": "end", "\x1b[8~": "end",
    "\x1b[5~": "pageup", "\x1b[6~": "pagedown", "\x1b[3~": "delete",
    "\x1b[Z": "shift-tab", "\x1b[2~": "insert"
  };
  const MODES = { A: "up", B: "down", C: "right", D: "left", F: "end", H: "home" };
  const decoder = new StringDecoder("utf8");
  const debugKeys = Boolean(process.env.PINE_DEBUG_KEYS);
  let inBuf = "";
  let escTimer = null;

  function dispatch(str, key) {
    if (debugKeys) {
      try { fs.appendFileSync(path.join(os.homedir(), ".pine", "keys.log"), JSON.stringify(key) + "\n"); } catch {}
    }
    onKey(str, key);
  }

  function feed(chunk) {
    inBuf += chunk;
    drainBuf();
    if (inBuf && !escTimer) {
      escTimer = setTimeout(() => {
        escTimer = null;
        const rest = inBuf;
        inBuf = "";
        if (rest === "\x1b") dispatch("\x1b", { name: "escape", sequence: "\x1b" });
      }, 45);
    }
  }

  function controlKey(cp) {
    if (cp === 13 || cp === 10) return { name: "return", sequence: "\r" };
    if (cp === 9) return { name: "tab", sequence: "\t" };
    if (cp === 127 || cp === 8) return { name: "backspace", sequence: "\x7f" };
    return { name: String.fromCharCode(cp + 96), ctrl: true, sequence: String.fromCharCode(cp) };
  }

  // returns "ok" when something was consumed, "more" to wait for the rest
  function parseEscape() {
    let m = /^\x1b\[<(\d+);(\d+);(\d+)([Mm])/.exec(inBuf);
    if (m) {
      inBuf = inBuf.slice(m[0].length);
      const b = Number(m[1]);
      if (b === 64) scrollBy(3);
      else if (b === 65) scrollBy(-3);
      return "ok";
    }
    if (inBuf.startsWith("\x1b[<")) return "more";
    m = /^\x1b\[1;(\d+)([A-DFHPQ])/.exec(inBuf);
    if (m) {
      inBuf = inBuf.slice(m[0].length);
      const mod = Number(m[1]);
      const name = MODES[m[2]];
      if (name) dispatch("", { name, ctrl: mod === 5, shift: mod === 2, meta: mod === 3, sequence: m[0] });
      return "ok";
    }
    if (/^\x1b\[1;\d*$/.test(inBuf)) return "more";
    for (const seq of Object.keys(SEQ)) {
      if (inBuf.startsWith(seq)) {
        inBuf = inBuf.slice(seq.length);
        dispatch("", { name: SEQ[seq], sequence: seq });
        return "ok";
      }
    }
    if (Object.keys(SEQ).some((seq) => seq.startsWith(inBuf))) return "more";
    if (inBuf.length === 1) return "more"; // bare ESC: decided by the 45ms timer
    if (inBuf[1] !== "[") {
      const c = inBuf[1];
      inBuf = inBuf.slice(2);
      dispatch(c, { name: c, meta: true, sequence: "\x1b" + c });
      return "ok";
    }
    return "ok"; // unknown CSI: swallow it
  }

  function drainBuf() {
    while (inBuf.length) {
      if (inBuf[0] === "\x1b") {
        const before = inBuf.length;
        const r = parseEscape();
        if (r === "more") return;
        if (r === "ok" && inBuf.length === before) { inBuf = inBuf.slice(1); dispatch("\x1b", { name: "escape", sequence: "\x1b" }); }
        continue;
      }
      const cp = inBuf.codePointAt(0);
      if (cp < 32 || cp === 127) {
        inBuf = inBuf.slice(1);
        dispatch(String.fromCodePoint(cp), controlKey(cp));
        continue;
      }
      let i = 0;
      while (i < inBuf.length) {
        const c = inBuf.codePointAt(i);
        if (c < 32 || c === 127 || c === 27) break;
        i += c > 0xffff ? 2 : 1;
      }
      const text = inBuf.slice(0, i);
      inBuf = inBuf.slice(i);
      dispatch(text, { name: text, sequence: text, text });
    }
  }

  // ---------- public api ----------
  const tick = () => {
    if (closed) return;
    if (busy) { spin++; requestRender(); }
  };

  return {
    start() {
      if (typeof process.stdin.setRawMode === "function") process.stdin.setRawMode(true);
      process.stdin.resume();
      this._onData = (chunk) => feed(decoder.write(chunk));
      process.stdin.on("data", this._onData);
      this._onResize = () => { requestRender(); };
      process.stdout.on("resize", this._onResize);
      process.stdout.write(ESC + "[?1049h" + ESC + "[?25l" + ESC + "[2J" + ESC + "[H" + ESC + "[?1000h" + ESC + "[?1006h");
      timer = setInterval(tick, 90);
      requestRender();
    },
    stop() {
      if (closed) return;
      closed = true;
      clearInterval(timer);
      try { process.stdin.off("data", this._onData); } catch {}
      if (escTimer) { clearTimeout(escTimer); escTimer = null; }
      try { process.stdout.off("resize", this._onResize); } catch {}
      try { if (process.stdin.isTTY) process.stdin.setRawMode(false); process.stdin.pause(); } catch {}
      process.stdout.write(ESC + "[?1006l" + ESC + "[?1000l" + ESC + "[?25h" + ESC + "[?1049l");
    },
    on(handlers2) { Object.assign(handlers, handlers2); },
    setUsage(text) { usageText = text; requestRender(); },
    openPage(page) { openPage(page); },
    openModels() { openModels(); },
    openPalette() { openPalette(); },
    reset() { items.length = 0; scroll = 0; history.length = 0; histIdx = -1; requestRender(); },
    load(messages) {
      items.length = 0;
      for (const m of messages || []) {
        if (m.role === "user" && typeof m.content === "string") items.push({ type: "user", text: m.content });
        else if (m.role === "assistant" && typeof m.content === "string" && m.content.trim()) items.push({ type: "assistant", text: m.content });
      }
      scroll = 0;
      requestRender();
    },
    user(text) { push({ type: "user", text }); },
    assistant(text) { push({ type: "assistant", text }); },
    delta(text) {
      const last = items[items.length - 1];
      if (last && last.type === "assistant" && last.streaming) last.text += text;
      else items.push({ type: "assistant", text, streaming: true });
      requestRender();
    },
    endStream() { const last = items[items.length - 1]; if (last && last.streaming) { last.streaming = false; requestRender(); } },
    tool(name, args) {
      const summary = name === "run_command" ? args.command : (args.path || args.pattern || "");
      push({ type: "tool", name, summary: String(summary || "").slice(0, 120), args: JSON.stringify(args, null, 2) });
    },
    toolResult(res) { push({ type: "result", lines: String(res).split("\n") }); },
    info(lines) { push({ type: "info", lines: Array.isArray(lines) ? lines : [String(lines)] }); },
    error(text) { push({ type: "error", text }); },
    setBusy(v, text) { busy = v; status = text || ""; requestRender(); },
    setStatus(text) { status = text; requestRender(); },
    isExpanded() { return expanded; },
    confirm(question) { return new Promise((resolve) => { pending = { kind: "confirm", question, resolve }; requestRender(); }); },
        prompt(question, opts2 = {}) { return new Promise((resolve) => { pending = { kind: "prompt", question, value: "", secret: Boolean(opts2.secret), resolve }; requestRender(); }); }
  };
}
