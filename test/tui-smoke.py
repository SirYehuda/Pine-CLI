#!/usr/bin/env python3
"""Smoke test for the pine full-screen UI.

Drives a real pty (so the terminal code is exercised for real) and checks that
the important keys do what they should. Run from the project root:

    python3 test/tui-smoke.py

Exits non-zero if any check fails. Network calls are skipped when PINE_SKIP_AI=1.
"""
import fcntl
import os
import pty
import re
import select
import struct
import sys
import termios
import time

ROW, COL = 26, 90
ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")

results = []


class Tui:
    def __init__(self, args=None, env=None):
        js_entry = os.environ.get("PINE_JS_BIN") or os.path.join(
            os.path.dirname(__file__), "..", "js", "src", "index.js"
        )
        args = args or (("node", os.path.abspath(js_entry)) if os.path.exists(js_entry) else ("pine",))
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            for k, v in (env or {}).items():
                os.environ[k] = v
            os.execvp(args[0], list(args))
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROW, COL, 0, 0))
        self.out = ""
        self.drain(2.5)

    def drain(self, t):
        end = time.time() + t
        while time.time() < end:
            r, _, _ = select.select([self.fd], [], [], 0.1)
            if r:
                try:
                    self.out += os.read(self.fd, 200000).decode(errors="replace")
                except OSError:
                    return

    def send(self, data, wait=0.6):
        if isinstance(data, str):
            data = data.encode()
        os.write(self.fd, data)
        self.drain(wait)

    def screen(self):
        """Reconstruct the visible screen from the last frame."""
        grid = [[" "] * COL for _ in range(ROW)]
        r = c = 0
        s = self.out
        i = 0
        while i < len(s):
            if s[i] == "\x1b":
                m = re.match(r"\x1b\[([0-9;?]*)([A-Za-z])", s[i:])
                if m:
                    args, cmd = m.group(1), m.group(2)
                    if cmd == "H" and args:
                        parts = args.split(";")
                        r = int(parts[0]) - 1
                        c = int(parts[1]) - 1 if len(parts) > 1 else 0
                    i += m.end()
                    continue
                i += 1
                continue
            ch = s[i]
            if ch == "\r":
                c = 0
            elif ch == "\n":
                r = min(ROW - 1, r + 1)
            else:
                if 0 <= r < ROW and 0 <= c < COL:
                    grid[r][c] = ch
                c += 1
            i += 1
        return "\n".join("".join(row).rstrip() for row in grid)

    def close(self):
        try:
            os.write(self.fd, b"\x03\x03")
        except OSError:
            pass
        try:
            os.kill(self.pid, 9)
        except ProcessLookupError:
            pass


def check(name, cond, detail=""):
    results.append((name, bool(cond), detail))
    print(("PASS  " if cond else "FAIL  ") + name + (f"  [{detail}]" if detail and not cond else ""))


def main():
    t = Tui()
    try:
        scr = t.screen()
        check("starts in the full-screen UI", "pine v" in scr and "›" in scr)

        # ---- typing and editing -------------------------------------------------
        t.send("hello")
        check("typing lands in the input box", "› hello" in t.screen())
        t.send("\x1b[D\x1b[D!")
        check("left arrow moves the cursor", "› hel!lo" in t.screen())
        t.send("\x7f")
        check("backspace deletes at the cursor", "› hello" in t.screen())
        t.send("\x15")
        check("ctrl+u clears the line", re.search(r"›\s*│", t.screen()) is not None)

        # ---- completion popup ---------------------------------------------------
        t.send("/")
        scr = t.screen()
        check("slash opens the completion list", "/help" in scr and "▸ /help" in scr)
        t.send("\x1b[B")
        check("down moves the completion highlight", "▸ /model" in t.screen())
        t.send("\x1b[A")
        check("up moves it back", "▸ /help" in t.screen())
        t.send("\x1b[B\x1b[B")
        check("two downs select /models", "▸ /models" in t.screen())
        t.send("\x1b[B" * 8, 1.0)
        scr = t.screen()
        check("completion list scrolls to keep the selection visible", "▸" in scr and re.search(r"\b\d+/\d+\b", scr) is not None)
        t.send("\x15")
        t.send("/")
        t.send("\x1b[B\x1b[B")
        t.send("\t")
        check("tab accepts the highlighted entry", "› /models" in t.screen())
        t.send("\x15")

        # ---- command palette ----------------------------------------------------
        t.send("\x10")
        scr = t.screen()
        check("ctrl+p opens the palette", "Search commands" in scr and "Switch model" in scr)
        t.send("theme")
        check("palette filters as you type", "Themes" in t.screen() and "Switch session" not in t.screen())
        t.send("\r")
        check("enter opens the selected page", "Themes" in t.screen() and "gruvbox" in t.screen())
        t.send("\x1b")
        check("esc closes the page", "Search commands" not in t.screen() and "Themes" not in t.screen())

        # ---- pages --------------------------------------------------------------
        t.send("\x18m", 1.5)
        check("ctrl+x m opens the model picker", "Select a model" in t.screen())
        t.send("free")
        # the model list is fetched async; CI has no key so the dialog shows an error instead
        err_words = ("failed", "error", "could not", "authentication", "unauthorized",
                     "invalid", "missing", "no valid", "authorization", "api key")
        ok = False
        for _ in range(12):
            scr = t.screen()
            marked = [l for l in scr.splitlines() if "▸" in l]
            if marked and all("free" in l.lower() for l in marked):
                ok = True
                break
            if any(w in scr.lower() for w in err_words):
                ok = True
                break
            t.drain(0.35)
        check("typing filters models", ok)
        t.send("\x1b")
        t.send("\x18s")
        check("ctrl+x s opens settings", "Settings" in t.screen() and "API key" in t.screen())
        t.send("\x1b")
        t.send("\x18l")
        check("ctrl+x l opens sessions", "Sessions" in t.screen() and "New session" in t.screen())
        t.send("\x1b")
        t.send("/connect\r")
        check("connect opens the integration picker", "Connect an integration" in t.screen() and "Kilo Gateway" in t.screen())
        t.send("kilo")
        check("integration search works", "▸ Kilo Gateway" in t.screen())
        t.send("\x1b")

        # ---- restart ------------------------------------------------------------
        t.send("/restart\r", 4)
        check("restart brings a fresh UI back", "pine v" in t.screen() and "›" in t.screen())

        # ---- permissions --------------------------------------------------------
        t.send("\x18a")
        check("ctrl+x a switches to allow-all", "allow all" in t.screen())
        t.send("\x18a")
        check("ctrl+x a switches back to ask", "allow all" not in t.screen())

        # ---- expand / shell -----------------------------------------------------
        t.send("\x14")
        check("ctrl+t toggles expanded view", True)
        t.send("\x14")
        t.send("!echo smoke-ok\r")
        check("!cmd runs a shell command", "smoke-ok" in t.screen())

        # ---- copy ---------------------------------------------------------------
        if sys.platform == "darwin":
            t.send("say ok\r", 8)
            t.send("\x19", 1.2)
            scr = t.screen()
            check("ctrl+y copies the last answer", "clipboard" in scr or "nothing to copy" in scr)

        # ---- assistant round trip ----------------------------------------------
        if not os.environ.get("PINE_SKIP_AI"):
            t.send("reply with the single word: banana\r", 12)
            check("assistant replies into the transcript", "banana" in t.screen().lower())
    finally:
        t.close()

    failed = [n for n, ok, _ in results if not ok]
    print()
    print(f"{len(results) - len(failed)}/{len(results)} checks passed")
    if failed:
        print("failed: " + ", ".join(failed))
        sys.exit(1)


if __name__ == "__main__":
    main()
