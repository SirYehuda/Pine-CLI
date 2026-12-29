// Colour themes + tiny spinner. Every role resolves against the current theme at call time.
export const THEMES = {
  default: {
    label: "pine (default)",
    accent: "#22d3ee",   // cyan-ish
    assistant: "#c084fc",
    ok: "#22c55e",
    warn: "#eab308",
    err: "#ef4444"
  },
  tokyo: {
    label: "tokyo night",
    accent: "#7aa2f7",
    assistant: "#bb9af7",
    ok: "#9ece6a",
    warn: "#e0af68",
    err: "#f7768e"
  },
  gruvbox: {
    label: "gruvbox",
    accent: "#83a598",
    assistant: "#d3869b",
    ok: "#b8bb26",
    warn: "#fabd2f",
    err: "#fb4934"
  },
  solarized: {
    label: "solarized",
    accent: "#2aa198",
    assistant: "#6c71c4",
    ok: "#859900",
    warn: "#b58900",
    err: "#dc322f"
  },
  matrix: {
    label: "green on black",
    bg: "#0b0f0c",
    fg: "#9fd8a8",
    accent: "#7ecf94",
    assistant: "#b7e9c0",
    ok: "#8ce09a",
    warn: "#ddc078",
    err: "#e5897f"
  },
  mono: {
    label: "monochrome",
    accent: "#d0d0d0",
    assistant: "#f0f0f0",
    ok: "#c8c8c8",
    warn: "#b0b0b0",
    err: "#ffffff"
  }
};

let current = "default";

export function themeName() { return current; }
export function setTheme(name) {
  if (!THEMES[name]) return false;
  current = name;
  return true;
}

function rgbTriplet(hex) {
  const h = hex.replace("#", "");
  return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)];
}

// Terminals that do not advertise truecolor get a 256-colour approximation instead.
function truecolor() {
  if (process.env.PINE_COLOR) return process.env.PINE_COLOR === "24bit" || process.env.PINE_COLOR === "truecolor";
  return /truecolor|24bit/i.test(process.env.COLORTERM || "");
}

// nearest xterm-256 index for an #rrggbb colour
function to256(hex) {
  const [r, g, b] = rgbTriplet(hex);
  if (r === g && g === b) {
    if (r < 8) return 16;
    if (r > 248) return 231;
    return Math.round(((r - 8) / 247) * 24) + 232;
  }
  const q = (v) => Math.round((v / 255) * 5);
  return 16 + 36 * q(r) + 6 * q(g) + q(b);
}

function fgCode(hex) {
  return truecolor() ? `38;2;${rgbTriplet(hex).join(";")}` : `38;5;${to256(hex)}`;
}
function bgCode(hex) {
  return truecolor() ? `48;2;${rgbTriplet(hex).join(";")}` : `48;5;${to256(hex)}`;
}

// Theme foreground/background escapes ("" when the theme leaves them to the terminal).
export function fgEscape() {
  const t = THEMES[current];
  return t.fg ? `\x1b[${fgCode(t.fg)}m` : "";
}
export function bgEscape() {
  const t = THEMES[current];
  return t.bg ? `\x1b[${bgCode(t.bg)}m` : "";
}

// Reset everything, then re-apply the theme colours so padding keeps the theme look.
export function resetEscape() {
  return "\x1b[0m" + fgEscape() + bgEscape();
}

function rgb(hex, s) {
  return `\x1b[${fgCode(hex)}m${s}` + resetEscape();
}

export const c = {
  dim: (s) => `\x1b[2m${s}` + resetEscape(),
  bold: (s) => `\x1b[1m${s}` + resetEscape(),
  cyan: (s) => rgb(THEMES[current].accent, s),
  magenta: (s) => rgb(THEMES[current].assistant, s),
  green: (s) => rgb(THEMES[current].ok, s),
  yellow: (s) => rgb(THEMES[current].warn, s),
  red: (s) => rgb(THEMES[current].err, s)
};

export function spinner(text) {
  const frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
  let i = 0;
  const t = setInterval(() => process.stdout.write(`\r\x1b[2K${c.dim(frames[i++ % frames.length] + " " + text)}`), 80);
  let stopped = false;
  return () => {
    if (stopped) return;
    stopped = true;
    clearInterval(t);
    process.stdout.write("\r\x1b[2K");
  };
}
