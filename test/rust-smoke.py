#!/usr/bin/env python3
"""Smoke test for the Rust build of pine (drives a real pty).

    cargo build --release
    python3 test/rust-smoke.py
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

BIN = os.environ.get("PINE_BIN") or os.path.join(
    os.path.dirname(__file__), "..", "target", "release", "pine"
)
if not os.path.exists(BIN):
    BIN = os.path.join(os.path.dirname(__file__), "..", "target", "debug", "pine")
ROW, COL = 22, 90

results = []


class Tui:
    def __init__(self):
        self.pid, self.fd = pty.fork()
        if self.pid == 0:
            os.execvp(BIN, [BIN])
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
        os.write(self.fd, data.encode() if isinstance(data, str) else data)
        self.drain(wait)

    def screen(self):
        grid = [[" "] * COL for _ in range(ROW)]
        r = c = 0
        s, i = self.out, 0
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
        finally:
            try:
                os.kill(self.pid, 9)
            except ProcessLookupError:
                pass


def check(name, cond):
    results.append((name, bool(cond)))
    print(("PASS  " if cond else "FAIL  ") + name)


def main():
    t = Tui()
    try:
        scr = t.screen()
        check("starts in the full-screen UI", "pine" in scr and "ready" in scr)
        t.send("hello")
        check("typing lands in the input", "hello" in t.screen())
        t.send("\x15")
        check("ctrl+u clears the line", "hello" not in t.screen())

        t.send("/stats\r")
        check("/stats prints model and cwd", "model" in t.screen() and "cwd" in t.screen())
        t.send("\x1b", 0.5)  # close the stats page
        t.send("/connect\r", 1.0)
        scr = t.screen()
        check("/connect opens the provider list", "Connect a provider" in scr and "TokenHarbor" in scr)
        t.send("kilo", 0.6)
        check("provider search filters", "Kilo Gateway" in t.screen())
        t.send("\x1b", 0.5)

        t.send("/theme\r", 1.0)
        check("/theme opens the theme list", "Themes" in t.screen() and "matrix" in t.screen())
        t.send("\x1b", 0.5)

        t.send("/sessions\r", 1.0)
        scr = t.screen()
        check("/sessions lists saved chats", "Sessions" in scr or "No saved sessions" in scr)
        t.send("\x1b", 0.5)

        t.send("/doctor\r", 0.8)
        check("/doctor prints a report", "baseUrl" in t.screen() and "sessions" in t.screen())
        t.send("\x1b", 0.5)  # close the doctor page

        t.send("\x10", 0.6)
        scr = t.screen()
        check("ctrl+p opens the palette", "Search commands" in scr or "Switch session" in scr)
        t.send("\x1b", 0.5)

        t.send("!echo smoke-ok\r", 0.6)  # not a slash command: goes to the model
        check("input box is still usable", "›" in t.screen())

        if not os.environ.get("PINE_SKIP_AI"):
            t.send("reply with the single word: banana\r", 12)
            check("assistant answers into the transcript", "banana" in t.screen().lower())
    finally:
        t.close()

    failed = [n for n, ok in results if not ok]
    print(f"\n{len(results) - len(failed)}/{len(results)} checks passed")
    if failed:
        print("failed: " + ", ".join(failed))
        sys.exit(1)


if __name__ == "__main__":
    main()
