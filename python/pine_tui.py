"""Full-screen TUI for pine (Python build) — stdlib only (tty + ANSI)."""
import os
import queue
import select
import shutil
import sys
import termios
import threading
import time
import tty

import pine_api
import pine_config
import pine_sessions
import pine_tools
from pine_providers import PROVIDERS

THEMES = {
    "default": dict(fg=250, bg=16, accent=51, assistant=141, warn=220, err=196),
    "tokyo": dict(fg=250, bg=16, accent=111, assistant=141, warn=179, err=203),
    "gruvbox": dict(fg=250, bg=16, accent=109, assistant=175, warn=214, err=167),
    "solarized": dict(fg=250, bg=16, accent=37, assistant=104, warn=136, err=166),
    "matrix": dict(fg=151, bg=16, accent=115, assistant=157, warn=186, err=209),
    "mono": dict(fg=250, bg=16, accent=252, assistant=255, warn=250, err=255),
}

HINTS = " /help · Ctrl+P palette · Ctrl+T details · PgUp/PgDn scroll · Enter send · Ctrl+C quit"
LABEL = 6

PALETTE = [
    ("/help", "Show the command list"),
    ("/model", "Switch model"),
    ("/models", "List models from the endpoint"),
    ("/connect", "Connect a provider"),
    ("/key", "Set the API key"),
    ("/theme", "Colour theme"),
    ("/sessions", "Load a saved session"),
    ("/mode", "code | architect | ask | debug"),
    ("/cwd", "Working directory"),
    ("/allow", "Permission policy"),
    ("/diff", "Show what changed"),
    ("/doctor", "Environment report"),
    ("/stats", "Session info"),
    ("/clear", "Clear chat"),
    ("/exit", "Quit"),
]


def _tlen(s):
    """visible length, ignoring ANSI SGR"""
    n, i = 0, 0
    while i < len(s):
        if s[i] == "\x1b":
            j = s.find("m", i)
            i = j + 1 if j != -1 else len(s)
            continue
        n += 1
        i += 1
    return n


def _clip(s, w):
    out, n, i = [], 0, 0
    while i < len(s):
        if s[i] == "\x1b":
            j = s.find("m", i)
            if j == -1:
                break
            out.append(s[i:j + 1])
            i = j + 1
            continue
        if n >= w:
            break
        out.append(s[i])
        n += 1
        i += 1
    return "".join(out)


def _fit(s, w):
    n = _tlen(s)
    if n > w:
        return _clip(s, w)
    return s + " " * (w - n)


def _wrap(text, w):
    out = []
    for para in text.split("\n"):
        if not para.strip():
            out.append("")
            continue
        line = ""
        for word in para.split():
            if not line:
                line = word
            elif len(line) + 1 + len(word) <= w:
                line += " " + word
            else:
                out.append(line)
                line = word
        out.append(line)
    return out


class Tui:
    def __init__(self, agent):
        self.agent = agent
        self.theme = THEMES.get(agent.cfg.get("theme", "matrix"), THEMES["matrix"])
        self.items = [
            ("info", "pine (python) ready — /help for commands", ""),
            ("info", "hey — can you try my MCP?  claude mcp add pine -- npx -y pine-mcp", ""),
        ]
        self.input = ""
        self.cursor = 0
        self.history = []
        self.hist_idx = None
        self.busy = False
        self.expanded = False
        self.scroll = 0
        self.status = ""
        self.dialog = None          # (kind, title, [(label, hint)], idx)
        self.pending_ask = None     # (question, reply_fn)
        self.session_id = pine_sessions.new_id()
        self.events = queue.Queue()
        self.running = True

    # ---------- rendering ----------
    def color(self, key):
        return "\x1b[38;5;%dm" % self.theme[key]

    def body_lines(self, w):
        out = []
        body_w = max(10, w - LABEL - 1)
        for kind, text, extra in self.items:
            if kind in ("user", "assistant"):
                name = "you" if kind == "user" else "pine"
                col = self.color("accent" if kind == "user" else "assistant")
                for i, line in enumerate(_wrap(text, body_w)):
                    lead = ("%s%-*s\x1b[0m" % (col, LABEL, name)) if i == 0 else " " * LABEL
                    out.append(lead + " " + line)
                out.append("")
            elif kind == "tool":
                out.append("%s%s⚙ %s\x1b[0m \x1b[2m%s\x1b[0m" % (" " * (LABEL + 1), self.color("accent"), text, extra))
            elif kind == "result":
                if self.expanded:
                    for line in text.split("\n")[:8]:
                        out.append("%s\x1b[2m%s\x1b[0m" % (" " * (LABEL + 3), line[:body_w]))
            elif kind == "error":
                out.append(" %s%s\x1b[0m" % (self.color("err"), text))
            else:
                for line in text.split("\n"):
                    out.append(" \x1b[2m%s\x1b[0m" % line)
        return out

    def draw(self):
        w, h = shutil.get_terminal_size((80, 24))
        w = max(20, w)
        h = max(8, h)
        buf = []
        title = " pine 0.7.3 "
        right = "%s · %s " % (self.agent.cfg["model"], "working…" if self.busy else "ready")
        gap = max(1, w - _tlen(title) - _tlen(right))
        buf.append("\x1b[1;1H\x1b[7m%s\x1b[0m" % _fit(title + " " * gap + right, w))

        body = self.body_lines(w)
        transcript_h = max(1, h - 3)
        max_scroll = max(0, len(body) - transcript_h)
        self.scroll = min(self.scroll, max_scroll)
        end = len(body) - self.scroll
        start = max(0, end - transcript_h)
        view = body[start:end]
        for i in range(transcript_h):
            line = view[i] if i < len(view) else ""
            buf.append("\x1b[%d;1H%s" % (i + 2, _fit(line, w)))

        y_in = transcript_h + 2
        inner = max(10, w - 4)
        shown = self.input[-inner:] if len(self.input) > inner else self.input
        filled = shown + " " * (inner - _tlen(shown))
        buf.append("\x1b[%d;1H\x1b[2m│\x1b[0m%s › \x1b[0m%s\x1b[2m │\x1b[0m" % (y_in, self.color("accent"), filled))

        if self.pending_ask:
            footer = " %s [y/N]" % self.pending_ask[0]
            foot_line = self.color("warn") + _fit(footer, w) + "\x1b[0m"
        elif self.status:
            foot_line = "\x1b[2m%s\x1b[0m" % _fit(" " + self.status, w)
        elif self.dialog:
            foot_line = "\x1b[2m%s\x1b[0m" % _fit(" %s — ↑↓ choose · enter select · esc close" % self.dialog[1], w)
        else:
            foot_line = "\x1b[2m%s\x1b[0m" % _fit(HINTS, w)
        buf.append("\x1b[%d;1H%s" % (transcript_h + 3, foot_line))

        if self.dialog:
            _, _, items, idx = self.dialog
            max_rows = min(7, len(items))
            start_row = max(0, min(idx - 2, len(items) - max_rows))
            for i in range(max_rows):
                j = start_row + i
                if j >= len(items):
                    break
                label, hint = items[j]
                text = " %s%s %s" % ("▸ " if j == idx else "  ", label, hint)
                y = y_in - (max_rows - i)
                line = ("\x1b[7m%s\x1b[0m" % _fit(text, w)) if j == idx else ("\x1b[2m%s\x1b[0m" % _fit(text, w))
                buf.append("\x1b[%d;1H%s" % (y, line))

        cx = 4 + min(self.cursor, inner)
        buf.append("\x1b[%d;%dH\x1b[?25h" % (y_in, cx))
        sys.stdout.write("".join(buf))
        sys.stdout.flush()

    # ---------- agent thread ----------
    def start_run(self, text):
        self.items.append(("user", text, ""))
        self.busy = True
        self.status = ""
        self.agent.messages = list(self.agent.messages)
        threading.Thread(target=self._run_thread, args=(text,), daemon=True).start()

    def _run_thread(self, text):
        a = self.agent
        a.on_delta = lambda t: self.events.put(("delta", t))
        a.on_tool = lambda n, s: self.events.put(("tool", n, s))
        a.on_tool_result = lambda r: self.events.put(("result", r))
        a.ask = self._ask
        try:
            a.run(text)
            self.events.put(("done", None))
        except Exception as e:
            self.events.put(("done", str(e)))

    def _ask(self, question):
        """Called from the agent thread; blocks until the user answers y/n."""
        done = threading.Event()
        holder = {}

        def reply(v):
            holder["v"] = v
            done.set()

        self.events.put(("ask", question, reply))
        done.wait()
        return holder.get("v", False)

    def drain_events(self):
        while True:
            try:
                ev = self.events.get_nowait()
            except queue.Empty:
                break
            kind = ev[0]
            if kind == "delta":
                if self.items and self.items[-1][0] == "assistant":
                    self.items[-1] = ("assistant", self.items[-1][1] + ev[1], "")
                else:
                    self.items.append(("assistant", ev[1], ""))
            elif kind == "tool":
                self.items.append(("tool", ev[1], ev[2]))
            elif kind == "result":
                self.items.append(("result", ev[1], ""))
            elif kind == "ask":
                self.pending_ask = (ev[1], ev[2])
            elif kind == "done":
                self.busy = False
                if ev[1]:
                    self.items.append(("error", ev[1], ""))
                else:
                    pine_sessions.save({
                        "id": self.session_id,
                        "title": pine_sessions.title_of(self.agent.messages),
                        "updatedAt": int(time.time()),
                        "model": self.agent.cfg["model"],
                        "turns": sum(1 for m in self.agent.messages if m.get("role") == "user"),
                        "messages": self.agent.messages,
                    })

    # ---------- keys ----------
    def on_key(self, key, ch):
        if self.pending_ask:
            q, reply = self.pending_ask
            self.pending_ask = None
            reply(ch.lower() == "y")
            return
        if self.dialog:
            kind, title, items, idx = self.dialog
            if key == "esc":
                self.dialog = None
            elif key == "up":
                self.dialog = (kind, title, items, max(0, idx - 1))
            elif key == "down":
                self.dialog = (kind, title, items, min(len(items) - 1, idx + 1))
            elif key == "enter":
                self.dialog = None
                self.choose(kind, items[idx][0])
            return

        if key == "ctrl-c":
            if self.input:
                self.input = ""
                self.cursor = 0
            elif not self.busy:
                self.running = False
            return
        if key == "ctrl-d":
            if not self.input and not self.busy:
                self.running = False
            return
        if key == "ctrl-t":
            self.expanded = not self.expanded
            return
        if key == "ctrl-p":
            self.dialog = ("palette", "Commands", PALETTE, 0)
            return
        if key == "ctrl-u":
            self.input = ""
            self.cursor = 0
            return
        if key == "enter":
            text = self.input.strip()
            self.input = ""
            self.cursor = 0
            if text and not self.busy:
                self.history.append(text)
                self.hist_idx = None
                self.scroll = 0
                if text.startswith("/"):
                    self.slash(text)
                else:
                    self.start_run(text)
            return
        if key == "backspace":
            if self.cursor > 0:
                self.input = self.input[:self.cursor - 1] + self.input[self.cursor:]
                self.cursor -= 1
            return
        if key == "left":
            self.cursor = max(0, self.cursor - 1)
            return
        if key == "right":
            self.cursor = min(len(self.input), self.cursor + 1)
            return
        if key == "up":
            if self.history and not self.input:
                self.hist_idx = len(self.history) - 1 if self.hist_idx is None else max(0, self.hist_idx - 1)
                self.input = self.history[self.hist_idx]
                self.cursor = len(self.input)
            else:
                self.scroll = min(self.scroll + 1, 500)
            return
        if key == "down":
            if self.hist_idx is not None:
                if self.hist_idx + 1 < len(self.history):
                    self.hist_idx += 1
                    self.input = self.history[self.hist_idx]
                else:
                    self.hist_idx = None
                    self.input = ""
                self.cursor = len(self.input)
            else:
                self.scroll = max(0, self.scroll - 1)
            return
        if key == "pgup":
            self.scroll = min(self.scroll + 10, 500)
            return
        if key == "pgdn":
            self.scroll = max(0, self.scroll - 10)
            return
        if key == "esc":
            self.scroll = 0
            return
        if ch and ch.isprintable():
            self.input = self.input[:self.cursor] + ch + self.input[self.cursor:]
            self.cursor += len(ch)

    def choose(self, kind, label):
        if kind == "palette":
            self.input = label.split(" ")[0]
            self.cursor = len(self.input)
        elif kind == "connect":
            for p in PROVIDERS:
                if p["name"] == label:
                    self.agent.cfg["base_url"] = p["baseUrl"]
                    pine_config.save(self.agent.cfg)
                    self.info("Provider: %s — %s" % (p["name"], p["baseUrl"]))
                    self.info("Now run: /key <your-api-key>")
        elif kind == "theme":
            if label in THEMES:
                self.theme = THEMES[label]
                self.agent.cfg["theme"] = label
                pine_config.save(self.agent.cfg)
                self.info("Theme: %s" % label)
        elif kind == "sessions":
            s = pine_sessions.load(label)
            if s:
                self.session_id = s.get("id") or pine_sessions.new_id()
                self.agent.messages = s.get("messages", [])
                self.items = []
                for m in self.agent.messages:
                    role, content = m.get("role"), m.get("content") or ""
                    if role == "user" and content:
                        self.items.append(("user", content, ""))
                    elif role == "assistant" and content.strip():
                        self.items.append(("assistant", content, ""))
                self.info("Loaded session: %s" % s.get("title", "untitled"))

    def info(self, text):
        for line in str(text).split("\n"):
            self.items.append(("info", line, ""))

    # ---------- slash commands ----------
    ALIASES = {
        "resume": "sessions", "export": "save", "rewind": "undo", "login": "connect",
        "memory": "rules", "output-style": "theme", "permissions": "allow", "usage": "stats",
        "status": "stats", "statusline": "stats", "reset": "clear", "add-dir": "cwd",
        "agents": "mode", "themes": "theme", "new": "clear",
    }

    def slash(self, text):
        cmd, _, arg = text[1:].partition(" ")
        arg = arg.strip()
        cmd = self.ALIASES.get(cmd, cmd)
        a = self.agent
        if cmd in ("exit", "quit"):
            self.running = False
        elif cmd == "help":
            self.info("Commands: /help /model /models /connect /key /theme /sessions /mode /cwd /allow /diff /doctor /stats /clear /exit")
        elif cmd == "clear":
            a.clear()
            self.items = []
            self.session_id = pine_sessions.new_id()
            self.info("Chat cleared.")
        elif cmd == "rules":
            self.info(pine_agent_rules(a.cwd))
        elif cmd == "mode":
            if not arg:
                self.info("Modes: code, architect, ask, debug (current: %s)" % a.mode)
            elif a.set_mode(arg):
                self.info("Mode: %s" % arg)
            else:
                self.info("Unknown mode — use code, architect, ask or debug")
        elif cmd == "cwd":
            if not arg:
                self.info("cwd: " + a.cwd)
            else:
                target = os.path.join(a.cwd, arg)
                if os.path.isdir(target):
                    a.cwd = os.path.abspath(target)
                    a.clear()
                    self.info("cwd: " + a.cwd)
                else:
                    self.info("No such directory")
        elif cmd == "models":
            try:
                for i, (mid, prov) in enumerate(pine_api.list_models(a.cfg), 1):
                    self.info("%3d. %s  %s" % (i, mid, prov))
            except Exception as e:
                self.info("error: %s" % e)
        elif cmd == "model":
            if not arg:
                self.info("Model: " + a.cfg["model"])
            else:
                a.cfg["model"] = arg
                pine_config.save(a.cfg)
                self.info("Model: " + arg)
        elif cmd == "connect":
            items = [(p["name"], "current" if p["baseUrl"] == a.cfg["base_url"] else p["baseUrl"]) for p in PROVIDERS]
            self.dialog = ("connect", "Connect a provider", items, 0)
        elif cmd == "key":
            if not arg:
                self.info("Usage: /key <api-key>")
            else:
                a.cfg["api_key"] = arg
                pine_config.save(a.cfg)
                self.info("API key saved.")
        elif cmd == "theme":
            items = [(t, "current" if t == a.cfg.get("theme") else "") for t in THEMES]
            self.dialog = ("theme", "Themes", items, 0)
        elif cmd == "sessions":
            rows = pine_sessions.list_all()
            if not rows:
                self.info("No saved sessions yet.")
            else:
                items = [(s["id"], "%s · %s turns" % (s.get("title", ""), s.get("turns", 0))) for s in rows]
                self.dialog = ("sessions", "Sessions", items, 0)
        elif cmd == "allow":
            if arg in ("all", "ask", "deny"):
                v = "allow" if arg == "all" else arg
                pine_config.set_perm(a.cfg, "edit", v)
                pine_config.set_perm(a.cfg, "bash", v)
            elif arg in ("edit", "bash"):
                cur = pine_config.perm(a.cfg, arg)
                nxt = {"ask": "allow", "allow": "deny"}.get(cur, "ask")
                pine_config.set_perm(a.cfg, arg, nxt)
            self.info("edits: %s · shell: %s" % (pine_config.perm(a.cfg, "edit"), pine_config.perm(a.cfg, "bash")))
        elif cmd == "doctor":
            for line in [
                "model    %s" % a.cfg["model"],
                "baseUrl  %s" % a.cfg["base_url"],
                "apiKey   %s" % ("set" if a.cfg["api_key"] else "none"),
                "theme    %s" % a.cfg.get("theme"),
                "cwd      %s" % a.cwd,
                "python   %s" % sys.version.split()[0],
            ]:
                self.info(line)
        elif cmd == "diff":
            self.info(self._diff(arg))
        elif cmd == "stats":
            for line in [
                "model    %s" % a.cfg["model"],
                "mode     %s" % a.mode,
                "cwd      %s" % a.cwd,
                "messages %d" % len(a.messages),
                "tokens   %d↑ %d↓" % (a.usage["prompt"], a.usage["completion"]),
            ]:
                self.info(line)
        elif cmd == "save":
            name = arg or "pine-transcript.md"
            path = os.path.join(a.cwd, name)
            body = ["# pine transcript\n"]
            for m in a.messages[1:]:
                if m.get("content"):
                    body.append("## %s\n\n%s\n" % (m.get("role"), m.get("content")))
            try:
                with open(path, "w", encoding="utf-8") as f:
                    f.write("\n".join(body))
                self.info("Saved " + path)
            except Exception as e:
                self.info("save failed: %s" % e)
        elif cmd == "undo":
            n = 0
            base = pine_config.backups_dir()
            for root, _, files in os.walk(base):
                for fn in files:
                    src = os.path.join(root, fn)
                    rel = os.path.relpath(src, base)
                    dst = os.path.join(a.cwd, rel)
                    try:
                        os.makedirs(os.path.dirname(dst), exist_ok=True)
                        shutil.copyfile(src, dst)
                        n += 1
                    except Exception:
                        pass
            self.info("Restored %d file(s) from the last change." % n if n else "Nothing to undo.")
        elif cmd == "bug":
            self.info("Report a bug: https://github.com/SirYehuda/pine/issues")
        elif cmd == "context":
            chars = sum(len(m.get("content") or "") for m in a.messages if isinstance(m.get("content"), str))
            self.info("messages %d · chars %d · tokens %d in / %d out" % (len(a.messages), chars, a.usage["prompt"], a.usage["completion"]))
        elif cmd == "cost":
            self.info("tokens in %d · out %d" % (a.usage["prompt"], a.usage["completion"]))
            self.info("Your provider bills the account directly.")
        elif cmd == "hooks":
            self.info("formatter hook: %s" % (a.cfg.get("format_command") or "(none)"))
        elif cmd == "logout":
            a.cfg["api_key"] = ""
            pine_config.save(a.cfg)
            self.info("Logged out — API key cleared.")
        elif cmd == "release-notes":
            self.info("pine 0.7.1 — https://github.com/SirYehuda/pine/releases")
        elif cmd == "details":
            self.expanded = not self.expanded
            self.info("tool details: %s" % ("expanded" if self.expanded else "collapsed"))
        elif cmd == "editor":
            self.info("pine edits files with its own tools — no $EDITOR integration.")
        elif cmd == "abort":
            self.info("No request is running.")
        elif cmd == "redo":
            self.info("Redo isn't tracked — /undo restores the last backups.")
        elif cmd == "todos":
            self.info("No task list is open in this session.")
        elif cmd == "vim":
            self.info("vim keybindings are not implemented.")
        elif cmd == "terminal-setup":
            self.info("pine works in any xterm-256color terminal; try: export TERM=xterm-256color")
        elif cmd == "pr-comments":
            self.info("PR comments need the GitHub CLI (gh) — not called here.")
        elif cmd == "review":
            self.start_run("Review the current changes: run git diff if useful, list bugs, risky code and missing tests, then suggest concrete fixes.")
        else:
            self.info("Unknown command: /%s — try /help" % cmd)

    def _diff(self, arg):
        import subprocess
        try:
            out = subprocess.run(["git", "--no-pager", "diff", "--stat"] + ([arg] if arg else []),
                                 cwd=self.agent.cwd, capture_output=True, text=True, timeout=10).stdout
            if out.strip():
                return out.strip()
        except Exception:
            pass
        return "No changes in this session."

    # ---------- loop ----------
    def loop(self):
        fd = sys.stdin.fileno()
        old = termios.tcgetattr(fd)
        tty.setraw(fd)
        sys.stdout.write("\x1b[?1049h\x1b[?25l\x1b[2J")
        sys.stdout.flush()
        buf = ""
        esc_at = None
        try:
            while self.running:
                self.drain_events()
                self.draw()
                r, _, _ = select.select([fd], [], [], 0.05)
                if r:
                    data = os.read(fd, 1024).decode("utf-8", "replace")
                    buf += data
                    esc_at = time.time() if buf.startswith("\x1b") else None
                    while buf:
                        consumed = self._consume(buf)
                        if consumed == buf:
                            break  # wait for more bytes of an escape sequence
                        buf = consumed
                elif buf.startswith("\x1b") and esc_at and time.time() - esc_at > 0.06:
                    # a lone ESC never got a follow-up: it is the Escape key
                    buf = ""
                    esc_at = None
                    self.on_key("esc", "")
        finally:
            termios.tcsetattr(fd, termios.TCSADRAIN, old)
            sys.stdout.write("\x1b[?25h\x1b[?1049l")
            sys.stdout.flush()

    KEYS = {
        "\x1b[A": "up", "\x1bOA": "up", "\x1b[B": "down", "\x1bOB": "down",
        "\x1b[C": "right", "\x1bOC": "right", "\x1b[D": "left", "\x1bOD": "left",
        "\x1b[5~": "pgup", "\x1b[6~": "pgdn", "\x1b[H": "home", "\x1b[F": "end",
    }

    def _consume(self, buf):
        if buf.startswith("\x1b"):
            for seq, name in self.KEYS.items():
                if buf.startswith(seq):
                    self.on_key(name, "")
                    return buf[len(seq):]
            if len(buf) == 1:
                return buf  # wait for the rest (or the ESC timeout in loop())
            if buf[1] != "[":
                self.on_key("esc", "")
                return buf[1:]
            if buf.startswith("\x1b[") and (len(buf) < 3 or buf[-1].isalpha() or buf[-1] == "~"):
                self.on_key("esc", "")
                return buf[3:]
            return buf[1:]
        ch = buf[0]
        rest = buf[1:]
        if ch == "\r" or ch == "\n":
            self.on_key("enter", "")
        elif ch == "\x7f" or ch == "\x08":
            self.on_key("backspace", "")
        elif ch == "\t":
            self.on_key("tab", "")
        elif ch == "\x03":
            self.on_key("ctrl-c", "")
        elif ch == "\x04":
            self.on_key("ctrl-d", "")
        elif ch == "\x14":
            self.on_key("ctrl-t", "")
        elif ch == "\x10":
            self.on_key("ctrl-p", "")
        elif ch == "\x15":
            self.on_key("ctrl-u", "")
        elif ch == "\x1b":
            self.on_key("esc", "")
        else:
            self.on_key("char", ch)
        return rest


def pine_agent_rules(cwd):
    p = os.path.join(cwd, ".pinerules")
    try:
        with open(p, "r", encoding="utf-8") as f:
            return f.read().strip()
    except Exception:
        return "No .pinerules file in this project."


def run(agent):
    Tui(agent).loop()
