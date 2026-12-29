import { readFileSync, existsSync, mkdirSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

export const CONFIG_PATH = process.env.PINE_CONFIG || path.join(os.homedir(), ".pine", "config.json");

export function loadConfig() {
  let file = {};
  try { if (existsSync(CONFIG_PATH)) file = JSON.parse(readFileSync(CONFIG_PATH, "utf8")); } catch {}
  return {
    apiKey: process.env.PINE_API_KEY || file.apiKey || process.env.OPENAI_API_KEY || "",
    baseUrl: process.env.PINE_BASE_URL || file.baseUrl || process.env.OPENAI_BASE_URL || process.env.OPENAI_API_BASE || "https://api.openai.com/v1",
    model: process.env.PINE_MODEL || file.model || "gpt-4o-mini",
    theme: process.env.PINE_THEME || file.theme || "",
    pinnedModels: Array.isArray(file.pinnedModels) ? file.pinnedModels : [],
    permissions: file.permissions && typeof file.permissions === "object" ? file.permissions : {},
    recentModels: Array.isArray(file.recentModels) ? file.recentModels : [],
    fallbackModels: Array.isArray(file.fallbackModels) ? file.fallbackModels : (process.env.PINE_FALLBACK_MODELS ? process.env.PINE_FALLBACK_MODELS.split(",").map((x) => x.trim()).filter(Boolean) : []),
    formatCommand: process.env.PINE_FORMAT || file.formatCommand || ""
  };
}
export function saveConfig(cfg) {
  mkdirSync(path.dirname(CONFIG_PATH), { recursive: true });
  let cur = {};
  try { if (existsSync(CONFIG_PATH)) cur = JSON.parse(readFileSync(CONFIG_PATH, "utf8")); } catch {}
  writeFileSync(CONFIG_PATH, JSON.stringify({ ...cur, ...cfg }, null, 2));
}
