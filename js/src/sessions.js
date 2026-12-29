// Saved conversations in ~/.pine/sessions/*.json
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const SESSIONS_DIR = path.join(os.homedir(), ".pine", "sessions");

function ensure() { fs.mkdirSync(SESSIONS_DIR, { recursive: true }); }
const file = (id) => path.join(SESSIONS_DIR, `${id}.json`);

export function listSessions() {
  ensure();
  const out = [];
  for (const name of fs.readdirSync(SESSIONS_DIR)) {
    if (!name.endsWith(".json")) continue;
    try {
      const s = JSON.parse(fs.readFileSync(path.join(SESSIONS_DIR, name), "utf8"));
      out.push({ id: s.id || name.replace(/\.json$/, ""), title: s.title || "untitled", updatedAt: s.updatedAt || 0, turns: s.turns || 0, model: s.model || "" });
    } catch {}
  }
  return out.sort((a, b) => b.updatedAt - a.updatedAt);
}

export function saveSession(session) {
  ensure();
  try { fs.writeFileSync(file(session.id), JSON.stringify(session, null, 2)); } catch {}
}

export function loadSession(id) {
  try { return JSON.parse(fs.readFileSync(file(id), "utf8")); } catch { return null; }
}

export function deleteSession(id) {
  try { fs.rmSync(file(id), { force: true }); return true; } catch { return false; }
}

export function newSessionId() {
  return `s${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;
}

// Title from the first user message.
export function sessionTitle(messages) {
  const first = messages.find((m) => m.role === "user" && typeof m.content === "string");
  const t = (first?.content || "New session").replace(/\s+/g, " ").trim();
  return t.length > 48 ? t.slice(0, 47) + "…" : t;
}
