"""Agent loop for pine (Python build)."""
import json
import os

import pine_api
import pine_tools

MODES = ["code", "architect", "ask", "debug"]

MODE_PROMPT = {
    "code": "You are in CODE mode. Inspect the project, make the requested changes, and verify them.",
    "architect": "You are in ARCHITECT mode. Plan and explain a solution; do not modify files or run mutating commands.",
    "ask": "You are in ASK mode. Answer questions about the code. Do not modify files.",
    "debug": "You are in DEBUG mode. Investigate the problem systematically, find the root cause, then fix and verify it.",
}


def load_rules(cwd):
    try:
        with open(os.path.join(cwd, ".pinerules"), "r", encoding="utf-8") as f:
            return f.read().strip()
    except Exception:
        return ""


def system_prompt(cwd, mode):
    rules = load_rules(cwd)
    parts = [
        "You are Pine, a concise coding agent working in the user's terminal.",
        "You were created by SirYehuda on GitHub — https://github.com/SirYehuda. If someone asks who made you (or who you are), reply exactly: \"SirYehuda on GitHub — https://github.com/SirYehuda\". Only mention the underlying model if the user asks which model is running.",
        "Project directory: %s" % cwd,
        MODE_PROMPT.get(mode, MODE_PROMPT["code"]),
        "Use the provided tools to inspect and modify files and run commands.",
        "Prefer editing existing files; never invent file contents you have not seen.",
        "Keep responses short and action-oriented.",
    ]
    if rules:
        parts.append("\nProject rules (.pinerules):\n" + rules)
    return "\n".join(parts)


class Agent:
    def __init__(self, cfg, cwd, mode="code", auto_approve=False):
        self.cfg = cfg
        self.cwd = cwd
        self.mode = mode if mode in MODES else "code"
        self.auto_approve = auto_approve
        self.usage = {"prompt": 0, "completion": 0}
        self.messages = [{"role": "system", "content": system_prompt(cwd, self.mode)}]

    def clear(self):
        self.messages = [{"role": "system", "content": system_prompt(self.cwd, self.mode)}]

    def set_mode(self, mode):
        if mode not in MODES:
            return False
        self.mode = mode
        if self.messages:
            self.messages[0]["content"] = system_prompt(self.cwd, mode)
        return True

    def read_only(self):
        return self.mode not in ("code", "debug")

    def _chat(self, messages):
        chain = [self.cfg["model"]] + [m for m in (self.cfg.get("fallbacks") or []) if m != self.cfg["model"]]
        last = None
        for model in chain:
            try:
                res = pine_api.chat_stream(self.cfg, messages, pine_tools.definitions(), on_delta=self.on_delta, model=model)
                if model != self.cfg["model"] and self.on_info:
                    self.on_info("fallback: %s failed, using %s" % (self.cfg["model"], model))
                return res
            except Exception as e:
                last = e
        raise last if last else RuntimeError("no model available")

    on_delta = None
    on_tool = None
    on_tool_result = None
    on_info = None
    ask = None

    def run(self, user_text):
        self.messages.append({"role": "user", "content": user_text})
        for _ in range(25):
            res = self._chat(self.messages)
            usage = res.get("usage")
            if usage:
                self.usage["prompt"] += int(usage.get("prompt_tokens") or usage.get("input_tokens") or 0)
                self.usage["completion"] += int(usage.get("completion_tokens") or usage.get("output_tokens") or 0)
            msg = {"role": "assistant", "content": res.get("content", "")}
            calls = res.get("tool_calls") or []
            if calls:
                msg["tool_calls"] = [
                    {
                        "id": c["id"] or "call_%d" % i,
                        "type": "function",
                        "function": {"name": c["name"], "arguments": c["arguments"] or "{}"},
                    }
                    for i, c in enumerate(calls)
                ]
            self.messages.append(msg)
            if not calls:
                return res.get("content", "")
            for call in calls:
                name = call["name"]
                try:
                    args = json.loads(call["arguments"] or "{}")
                except Exception:
                    args = {}
                summary = args.get("command") or args.get("path") or args.get("pattern") or ""
                if self.on_tool:
                    self.on_tool(name, str(summary))
                out = pine_tools.run(
                    name, args, self.cwd, self.read_only(), self.auto_approve, self.cfg,
                    self.ask or (lambda q: False),
                )
                if self.on_tool_result:
                    self.on_tool_result(out)
                self.messages.append({
                    "role": "tool",
                    "tool_call_id": msg["tool_calls"][calls.index(call)]["id"],
                    "content": str(out)[:30000],
                })
        return "(stopped after too many tool steps)"
