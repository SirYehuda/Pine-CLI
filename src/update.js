// Version check + self-update (git pull for a clone, npm for a global install).
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";

export const PKG_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const REMOTE_PKG = "https://raw.githubusercontent.com/SirYehuda/pine/main/package.json";
const NPM_PKG = "https://registry.npmjs.org/pine-agent/latest";

export function currentVersion() {
  try { return JSON.parse(fs.readFileSync(path.join(PKG_ROOT, "package.json"), "utf8")).version || "0.0.0"; }
  catch { return "0.0.0"; }
}

// how this copy was installed
export function installMode() {
  if (fs.existsSync(path.join(PKG_ROOT, ".git"))) return "git";
  return "npm";
}

function cmp(a, b) {
  const pa = String(a).replace(/^v/, "").split(/[.-]/).map((x) => parseInt(x, 10) || 0);
  const pb = String(b).replace(/^v/, "").split(/[.-]/).map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const x = pa[i] || 0, y = pb[i] || 0;
    if (x !== y) return x < y ? -1 : 1;
  }
  return 0;
}

export async function checkForUpdate(timeout = 8000) {
  const current = currentVersion();
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeout);
  try {
    for (const url of [NPM_PKG, REMOTE_PKG]) {
      try {
        const res = await fetch(url, { signal: controller.signal, headers: { Accept: "application/json" } });
        if (!res.ok) continue;
        const data = await res.json();
        const latest = data.version;
        if (!latest) continue;
        return { current, latest, available: cmp(latest, current) > 0, source: url === NPM_PKG ? "npm" : "github" };
      } catch { /* try next source */ }
    }
    throw new Error("could not reach npm or GitHub");
  } finally {
    clearTimeout(timer);
  }
}

export function applyUpdate(mode = installMode()) {
  if (mode === "git") {
    return execFileSync("git", ["pull", "--ff-only"], { cwd: PKG_ROOT, encoding: "utf8", timeout: 60000 }).trim();
  }
  return execFileSync("npm", ["install", "-g", "pine-agent@latest"], { encoding: "utf8", timeout: 180000 }).trim();
}
