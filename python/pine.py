#!/usr/bin/env python3
"""pine (Python build) — a small terminal coding agent.

Same config (~/.pine/config.json), same OpenAI-compatible protocol, same tools
and slash commands as the JavaScript and Rust builds.
"""
import argparse
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import pine_api  # noqa: E402
import pine_config  # noqa: E402
import pine_sessions  # noqa: E402
import pine_tools  # noqa: E402
from pine_agent import Agent, MODES  # noqa: E402

VERSION = "0.7.3"

HELP = """pine {v} — a small terminal coding agent (Python)

Usage
  pine                          Full-screen chat UI
  pine "add tests for utils"    Single task, then exit
  pine -y "fix the build"       Auto-approve file edits and commands
  pine -m architect "plan auth" Choose a mode: code | architect | ask | debug
  pine --plain                  Classic line-by-line prompt

Options
  -y, --yes              Auto-approve tool actions
  -m, --mode <mode>      code (default), architect, ask, debug
      --model <name>     Model to use
      --base-url <url>   OpenAI-compatible base URL
      --api-key <key>    API key (or PINE_API_KEY / OPENAI_API_KEY)
      --cwd <dir>        Project directory
  -p, --print            Print only the final answer
      --plain            No full-screen UI
  -h, --help             Show help
  -v, --version          Show version

Support  https://github.com/sponsors/SirYehuda
"""


def parse_args():
    p = argparse.ArgumentParser(add_help=False)
    p.add_argument("-y", "--yes", action="store_true")
    p.add_argument("--plain", action="store_true")
    p.add_argument("-p", "--print", dest="print_only", action="store_true")
    p.add_argument("-m", "--mode", default="code")
    p.add_argument("--model")
    p.add_argument("--base-url")
    p.add_argument("--api-key")
    p.add_argument("--cwd", "--dir", dest="cwd", default=os.getcwd())
    p.add_argument("-h", "--help", action="store_true")
    p.add_argument("-v", "--version", action="store_true")
    p.add_argument("prompt", nargs="*")
    return p.parse_args()


def make_ask():
    def ask(question):
        try:
            return input("\n? %s [y/N] " % question).strip().lower() in ("y", "yes")
        except EOFError:
            return False

    return ask


def print_tool(name, summary):
    print("\n\x1b[2m⚙ %s %s\x1b[0m" % (name, summary), flush=True)


def main():
    args = parse_args()
    if args.help:
        print(HELP.format(v=VERSION))
        return 0
    if args.version:
        print(VERSION)
        return 0

    cwd = os.path.abspath(args.cwd)
    if not os.path.isdir(cwd):
        print("No such directory: %s" % cwd, file=sys.stderr)
        return 1

    cfg = pine_config.load()
    if args.model:
        cfg["model"] = args.model
    if args.base_url:
        cfg["base_url"] = args.base_url
    if args.api_key:
        cfg["api_key"] = args.api_key
    if os.environ.get("PINE_FALLBACK_MODELS"):
        cfg["fallbacks"] = [m.strip() for m in os.environ["PINE_FALLBACK_MODELS"].split(",") if m.strip()]

    mode = args.mode if args.mode in MODES else "code"
    agent = Agent(cfg, cwd, mode, args.yes)

    # fresh backups for /undo
    import shutil
    shutil.rmtree(pine_config.backups_dir(), ignore_errors=True)
    os.makedirs(pine_config.backups_dir(), exist_ok=True)

    if args.prompt:
        prompt = " ".join(args.prompt)
        quiet = args.print_only
        agent.ask = make_ask()
        if not quiet:
            agent.on_delta = lambda t: (sys.stdout.write(t), sys.stdout.flush())
            agent.on_tool = print_tool
        try:
            text = agent.run(prompt)
            if quiet:
                print(text)
            else:
                print()
        except Exception as e:
            print("\nerror: %s" % e, file=sys.stderr)
            return 1
        return 0

    if args.plain or not (sys.stdin.isatty() and sys.stdout.isatty()):
        return plain_repl(agent)

    import pine_tui
    pine_tui.run(agent)
    return 0


def plain_repl(agent):
    agent.ask = make_ask()
    agent.on_delta = lambda t: (sys.stdout.write(t), sys.stdout.flush())
    agent.on_tool = print_tool
    while True:
        try:
            line = input("\n\x1b[36m›\x1b[0m ")
        except (EOFError, KeyboardInterrupt):
            print()
            return 0
        text = line.strip()
        if not text:
            continue
        if text.startswith("/"):
            cmd, _, arg = text[1:].partition(" ")
            arg = arg.strip()
            cmd = {"resume": "sessions", "export": "save", "rewind": "undo", "login": "connect",
                   "memory": "rules", "output-style": "theme", "permissions": "allow", "usage": "stats",
                   "status": "stats", "statusline": "stats", "reset": "clear", "add-dir": "cwd",
                   "agents": "mode", "themes": "theme", "new": "clear"}.get(cmd, cmd)
            if cmd in ("exit", "quit"):
                return 0
            if cmd == "help":
                print("Commands: /help /model /models /mode /cwd /rules /stats /clear /exit")
            elif cmd == "clear":
                agent.clear()
                print("Chat cleared.")
            elif cmd == "mode":
                if not arg:
                    print("Modes: code, architect, ask, debug (current: %s)" % agent.mode)
                elif agent.set_mode(arg):
                    print("Mode: %s" % arg)
                else:
                    print("Unknown mode — use code, architect, ask or debug")
            elif cmd == "cwd":
                if not arg:
                    print("cwd: %s" % agent.cwd)
                else:
                    target = os.path.abspath(os.path.join(agent.cwd, arg))
                    if os.path.isdir(target):
                        agent.cwd = target
                        agent.clear()
                        print("cwd: %s" % agent.cwd)
                    else:
                        print("No such directory")
            elif cmd == "models":
                try:
                    for i, (mid, prov) in enumerate(pine_api.list_models(agent.cfg), 1):
                        print("%3d. %s  %s" % (i, mid, prov))
                except Exception as e:
                    print("error: %s" % e)
            elif cmd == "model":
                if arg:
                    agent.cfg["model"] = arg
                    pine_config.save(agent.cfg)
                print("Model: %s" % agent.cfg["model"])
            elif cmd == "stats":
                print("model:    %s" % agent.cfg["model"])
                print("mode:     %s" % agent.mode)
                print("cwd:      %s" % agent.cwd)
                print("messages: %d" % len(agent.messages))
                print("tokens:   %d↑ %d↓" % (agent.usage["prompt"], agent.usage["completion"]))
            elif cmd == "rules":
                p = os.path.join(agent.cwd, ".pinerules")
                print(open(p, encoding="utf-8").read() if os.path.exists(p) else "No .pinerules file in this project.")
            elif cmd == "sessions":
                for s in pine_sessions.list_all():
                    print("%s  %s  (%s turns)" % (s.get("id"), s.get("title"), s.get("turns", 0)))
            elif cmd == "bug":
                print("Report a bug: https://github.com/SirYehuda/pine/issues")
            elif cmd == "context":
                chars = sum(len(m.get("content") or "") for m in agent.messages if isinstance(m.get("content"), str))
                print("messages %d · chars %d · tokens %d in / %d out" % (len(agent.messages), chars, agent.usage["prompt"], agent.usage["completion"]))
            elif cmd == "cost":
                print("tokens in %d · out %d" % (agent.usage["prompt"], agent.usage["completion"]))
            elif cmd == "release-notes":
                print("pine %s — https://github.com/SirYehuda/pine/releases" % VERSION)
            elif cmd == "logout":
                agent.cfg["api_key"] = ""
                pine_config.save(agent.cfg)
                print("Logged out — API key cleared.")
            elif cmd == "todos":
                print("No task list is open in this session.")
            else:
                print("Unknown command — try /help")
            continue
        try:
            agent.run(text)
        except Exception as e:
            print("\nerror: %s" % e, file=sys.stderr)
        print()


if __name__ == "__main__":
    sys.exit(main())
