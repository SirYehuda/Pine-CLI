import fs from "node:fs";
import path from "node:path";

export const MODES = {
  code: "You are in CODE mode. Inspect the project, make the requested changes, and verify them.",
  architect: "You are in ARCHITECT mode. Plan and explain a solution; do not modify files or run mutating commands. Use read tools to understand the code.",
  ask: "You are in ASK mode. Answer questions about the code. Do not modify files.",
  debug: "You are in DEBUG mode. Investigate the problem systematically, find the root cause, then fix and verify it."
};

export function loadRules(cwd) {
  const p = path.join(cwd, ".pinerules");
  try { return fs.existsSync(p) ? fs.readFileSync(p, "utf8").trim() : ""; } catch { return ""; }
}

export function systemPrompt(cwd, mode = "code") {
  const rules = loadRules(cwd);
  return [
    "You are Pine, a concise coding agent working in the user's terminal.",
    "You were created by SirYehuda on GitHub — https://github.com/SirYehuda. If someone asks who made you (or who you are), reply exactly: \"SirYehuda on GitHub — https://github.com/SirYehuda\". Only mention the underlying model if the user asks which model is running.",
    `Project directory: ${cwd}`,
    MODES[mode] || MODES.code,
    "Use the provided tools to inspect and modify files and run commands.",
    "Prefer editing existing files; never invent file contents you have not seen.",
    "Keep responses short and action-oriented.",
    rules ? `\nProject rules (.pinerules):\n${rules}` : ""
  ].filter(Boolean).join("\n");
}

export class Agent {
  constructor({ config, runner, cwd, mode = "code", onTool, onAssistant, onToolResult, onDelta, onUsage, onFallback }) {
    this.config = config;
    this.runner = runner;
    this.cwd = cwd;
    this.mode = mode;
    this.onTool = onTool || (() => {});
    this.onAssistant = onAssistant || (() => {});
    this.onToolResult = onToolResult || (() => {});
    this.onDelta = onDelta || null;
    this.onUsage = onUsage || null;
    this.onFallback = onFallback || null;
    this.controller = null;
    this.extraTools = [];
    this.usage = { prompt: 0, completion: 0 };
    this.lastUsage = null;
    this.messages = [{ role: "system", content: systemPrompt(cwd, mode) }];
  }
  setMode(mode) {
    if (!MODES[mode]) return false;
    this.mode = mode;
    if (this.messages[0]?.role === "system") this.messages[0].content = systemPrompt(this.cwd, mode);
    else this.messages.unshift({ role: "system", content: systemPrompt(this.cwd, mode) });
    return true;
  }
  clear() {
    this.messages = [{ role: "system", content: systemPrompt(this.cwd, this.mode) }];
  }
  abort() { try { this.controller?.abort(); } catch {} }

  addUsage(u) {
    if (!u) return;
    const p = Number(u.prompt_tokens ?? u.input_tokens ?? 0) || 0;
    const c = Number(u.completion_tokens ?? u.output_tokens ?? 0) || 0;
    this.usage.prompt += p;
    this.usage.completion += c;
    this.lastUsage = { prompt: p, completion: c };
    this.onUsage?.(this.usage, this.lastUsage);
  }

  // Tools contributed by MCP servers (OpenAI function-calling format).
  setExtraTools(list) { this.extraTools = Array.isArray(list) ? list : []; }
  get toolCount() { return (this.tools || []).length; }

  // Stream a chat completion: returns the assembled assistant message.
  // Falls back to a plain JSON response when the endpoint ignores `stream`.
  async completeStream(messages = this.messages, withTools = true) {
    const base = this.config.baseUrl.replace(/\/+$/, "");
    const controller = new AbortController();
    this.controller = controller;
    const timer = setTimeout(() => controller.abort(), 300000);
    try {
      const res = await fetch(`${base}/chat/completions`, {
        method: "POST",
        signal: controller.signal,
        headers: {
          "Content-Type": "application/json",
          ...(this.config.apiKey ? { Authorization: `Bearer ${this.config.apiKey}` } : {})
        },
        body: JSON.stringify({
          model: this.config.model,
          messages,
          stream: true,
          stream_options: { include_usage: true },
          ...(withTools && this.tools ? { tools: this.tools, tool_choice: "auto" } : {})
        })
      });
      const type = res.headers.get("content-type") || "";
      if (!res.ok || !type.includes("event-stream")) {
        const text = await res.text();
        let data;
        try { data = JSON.parse(text); } catch { throw new Error(`API returned HTTP ${res.status}: ${text.slice(0, 300)}`); }
        if (!res.ok) throw new Error(data?.error?.message || `API error HTTP ${res.status}`);
        const message = data.choices?.[0]?.message;
        if (!message) throw new Error("Empty response from model");
        if (message.content) { this.streamed = true; this.onDelta?.(message.content); }
        return message;
      }
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      const msg = { role: "assistant", content: "", tool_calls: [] };
      let usage = null;
      let buf = "";
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        let nl;
        while ((nl = buf.indexOf("\n")) >= 0) {
          const line = buf.slice(0, nl).trim();
          buf = buf.slice(nl + 1);
          if (!line.startsWith("data:")) continue;
          const payload = line.slice(5).trim();
          if (!payload || payload === "[DONE]") continue;
          let j;
          try { j = JSON.parse(payload); } catch { continue; }
          if (j.usage) usage = j.usage;
          const delta = j.choices?.[0]?.delta;
          if (!delta) continue;
          if (delta.content) { msg.content += delta.content; this.streamed = true; this.onDelta?.(delta.content); }
          for (const tc of delta.tool_calls || []) {
            const i = tc.index ?? 0;
            msg.tool_calls[i] = msg.tool_calls[i] || { id: "", type: "function", function: { name: "", arguments: "" } };
            if (tc.id) msg.tool_calls[i].id = tc.id;
            const fn = tc.function || {};
            if (fn.name) msg.tool_calls[i].function.name += fn.name;
            if (fn.arguments) msg.tool_calls[i].function.arguments += fn.arguments;
          }
        }
      }
      msg.tool_calls = msg.tool_calls.filter(Boolean);
      if (!msg.tool_calls.length) delete msg.tool_calls;
      if (usage) this.addUsage(usage);
      return msg;
    } catch (e) {
      if (e.name === "AbortError") throw new Error("aborted");
      throw e;
    } finally {
      clearTimeout(timer);
      this.controller = null;
    }
  }
  async complete(messages = this.messages, withTools = true) {
    const base = this.config.baseUrl.replace(/\/+$/, "");
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), 120000);
    try {
      const res = await fetch(`${base}/chat/completions`, {
        method: "POST",
        signal: controller.signal,
        headers: {
          "Content-Type": "application/json",
          ...(this.config.apiKey ? { Authorization: `Bearer ${this.config.apiKey}` } : {})
        },
        body: JSON.stringify({
          model: this.config.model,
          messages,
          ...(withTools && this.tools ? { tools: this.tools, tool_choice: "auto" } : {})
        })
      });
      const text = await res.text();
      let data;
      try { data = JSON.parse(text); } catch { throw new Error(`API returned HTTP ${res.status}: ${text.slice(0, 300)}`); }
      if (!res.ok) throw new Error(data?.error?.message || data?.message || `API error HTTP ${res.status}`);
      const message = data.choices?.[0]?.message;
      if (!message) throw new Error("Empty response from model");
      if (data.usage) this.addUsage(data.usage);
      return message;
    } catch (e) {
      if (e.name === "AbortError") throw new Error("Request timed out after 120s");
      throw e;
    } finally { clearTimeout(timer); }
  }
  // Try the configured model, then any fallbacks, before giving up.
  async chatWithFallback(messages) {
    const chain = [this.config.model, ...(this.config.fallbackModels || [])].filter(Boolean);
    const seen = new Set();
    let lastErr = null;
    for (const model of chain) {
      if (seen.has(model)) continue;
      seen.add(model);
      const original = this.config.model;
      this.config.model = model;
      try {
        const res = this.onDelta ? await this.completeStream(messages, true) : await this.complete(messages, true);
        if (model !== original) this.onFallback?.(original, model);
        return res;
      } catch (e) {
        lastErr = e;
        if (/aborted/i.test(e.message || "")) break;
      } finally {
        this.config.model = original;
      }
    }
    throw lastErr || new Error("no model available");
  }

  // Summarize the conversation into a short note and drop the rest of the history.
  async compact() {
    const transcript = this.messages.slice(1)
      .map((m) => `${m.role}: ${typeof m.content === "string" ? m.content : JSON.stringify(m.content)}`)
      .join("\n").slice(-60000);
    if (!transcript.trim()) return "";
    const msg = await this.complete([
      { role: "system", content: "You compress coding-agent conversations into short notes." },
      { role: "user", content: `Summarize this conversation into concise notes: the user's goal, decisions made, files touched and their state, and open next steps. Keep it under 200 words.\n\n${transcript}` }
    ], false);
    const summary = (msg.content || "").trim();
    if (!summary) return "";
    this.messages = [this.messages[0], { role: "user", content: `Summary of the conversation so far:\n${summary}` }];
    return summary;
  }
  async run(userText, maxSteps = 25) {
    const { toolDefinitions } = await import("./tools.js");
    this.tools = [...toolDefinitions, ...(this.extraTools || [])];
    this.messages.push({ role: "user", content: userText });
    for (let step = 0; step < maxSteps; step++) {
      this.streamed = false;
      const message = await this.chatWithFallback(this.messages);
      this.messages.push(message);
      if (message.content && message.content.trim() && !this.streamed) this.onAssistant(message.content.trim());
      const calls = message.tool_calls || [];
      if (calls.length === 0) return message.content || "";
      for (const call of calls) {
        const name = call.function?.name;
        let args = {};
        try { args = JSON.parse(call.function?.arguments || "{}"); } catch {}
        this.onTool(name, args);
        let result;
        try { result = await this.runner.run(name, args); }
        catch (e) { result = `Error: ${e.message}`; }
        this.onToolResult(name, result);
        this.messages.push({ role: "tool", tool_call_id: call.id, content: String(result).slice(0, 30000) });
      }
    }
    return "(stopped after too many tool steps)";
  }
}
