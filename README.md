# pine

A small terminal coding agent — **Rust first**, with JavaScript and Python builds that
share the same config, protocol, tools and slash commands. Bring your own
OpenAI-compatible endpoint (66 providers included).

```
pine                          full-screen UI
pine "add tests for utils"    one task, then exit
pine -p "explain src/api.rs"  only the final answer
```

## Support

[![Sponsor](https://img.shields.io/badge/sponsor-SirYehuda-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/SirYehuda)

pine is free and MIT-licensed. If it saves you time: **[sponsor it on GitHub](https://github.com/sponsors/SirYehuda)** —
or help for free by starring ⭐ the repo, telling one person, or opening an issue / PR (see [SPONSORS.md](SPONSORS.md)).

## Install

**Rust (main build)**
```sh
cargo install --path .        # → ~/.cargo/bin/pine
# or just build a single binary
cargo build --release         # → target/release/pine
```

**JavaScript** (Node 18+, zero dependencies)
```sh
cd js && npm link             # gives the `pine` command
```

**Python** (3.8+, stdlib only)
```sh
python3 python/pine.py --help
```

All three read and write the same `~/.pine/config.json`, `~/.pine/mcp.json` and
`~/.pine/sessions/`, so you can switch between them freely.

Prebuilt binaries for macOS (arm64/x86_64), Linux (x86_64/arm64) and Windows are
attached to every [release](https://github.com/SirYehuda/pine/releases).

## The UI

```
 pine 0.6.2                          deepseek-v4.1-flash:free · code · ready

 you    refactor the config loader

 pine   I'll start by reading the current loader.

        ⚙ read_file src/config.js

 pine   The loader swallows errors — here's the fix:

 ────────────────────────────────────────────────────────────────────
 │ › type here                                                      │
 ────────────────────────────────────────────────────────────────────
 /help · Ctrl+P palette · Ctrl+T details · PgUp/PgDn scroll · Enter send · Ctrl+C quit
```

- Transcript pane scrolls, wraps, streams answers token by token
- `@file` mentions with path completion; `/`-command completion (`Tab` accepts, ↑↓ moves)
- Token usage in the status bar (`822↑ 53↓`)
- `Ctrl+T` expands tool calls (full arguments + result lines)
- `Ctrl+P` command palette; `Ctrl+X` chords for models / sessions / settings / themes
- `@file` mentions and `/`-command completion with ↑↓ navigation
- Approval prompts in the footer; `/allow all` to skip them
- Token usage in the status bar, sessions auto-saved to `~/.pine/sessions`
- Themes: default · tokyo night · gruvbox · solarized · **matrix (green on black)** · monochrome

## Features

- **Modes** — `code` (default), `architect` (plan only), `ask` (read-only), `debug`
- **Project rules** — `.pinerules` in the project root is added to the prompt
- **Tools** — list/read/write/edit files, search, run shell commands
- **MCP** — stdio servers from `~/.pine/mcp.json`, tools exposed as `mcp__server__tool`
- **pine-mcp** — the same tools as an MCP server for other clients: [SirYehuda/pine-mcp](https://github.com/SirYehuda/pine-mcp) (`claude mcp add pine -- npx -y pine-mcp`)
- **Undo** — every write/edit is backed up; `/undo` restores, `/diff` shows the change
- **Providers** — `/connect` opens a picker of 66 OpenAI-compatible endpoints
- **Sessions** — auto-saved, reloadable, exportable with `/share`
- **Custom commands** — `review.md` in `.pine/commands/` becomes `/review`
- **Fallbacks** — `"fallbackModels": ["…"]` in config retries when a model fails

## Slash commands

| Command | What it does |
| --- | --- |
| `/help` | Show the command list |
| `/model`, `/models` | Switch / list models |
| `/mode <mode>` | code · architect · ask · debug |
| `/connect`, `/key` | Pick a provider, set its API key |
| `/cwd [dir]` | Working directory |
| `/theme` | Colour theme |
| `/sessions` | Saved sessions (load, rename, delete) |
| `/allow [all\|ask\|deny]` | Permission policy for edits and shell |
| `/diff [file]` | What changed this session |
| `/doctor` | Environment / endpoint / key report |
| `/compact` | Summarize the chat |
| `/save [file]`, `/share` | Transcript / session export |
| `/undo`, `/retry` | Restore files · re-run the last request |
| `/init`, `/rules` | Generate / show `.pinerules` |
| `/update`, `/restart` | Check for a newer pine · reload in place |
| `/mcp [reload]` | MCP servers and their tools |
| `/clear`, `/exit` | Clear chat · quit |
| `/new`, `/details`, `/editor`, `/abort`, `/redo`, `/themes` | opencode-style extras |
| `/agents`, `/bug`, `/config`, `/context`, `/cost`, `/export`, `/hooks`, `/login`, `/logout`, `/memory`, `/output-style`, `/permissions`, `/pr-comments`, `/release-notes`, `/reset`, `/resume`, `/review`, `/rewind`, `/status`, `/statusline`, `/terminal-setup`, `/todos`, `/usage`, `/vim` | Claude Code–style commands (mostly aliases — `/review` runs a real review pass) |

## Keys

| Key | What it does |
| --- | --- |
| `Ctrl+P` | Command palette |
| `Ctrl+T` | Expand / collapse tool details |
| `Ctrl+C` | Clear the line, **abort the running request**, or quit |
| `Ctrl+U` / `Ctrl+W` | Clear the line / delete a word |
| `↑` `↓` | Scroll the transcript, or history once you type |
| `PgUp` `PgDn` | Scroll 10 lines (mouse wheel works too) |
| `Esc` | Close a dialog / jump to the bottom |

## JavaScript build

`js/` holds the original implementation (Node 18+, no dependencies).

```sh
cd js
npm link            # `pine` on your PATH
npm test            # agent + tools
npm run test:mcp    # MCP client
npm run test:tui    # 27 pty checks against the full-screen UI
```

## Python build

`python/` is a third implementation — stdlib only, no pip installs.

```sh
python3 python/pine.py              # full-screen UI
python3 python/pine.py "explain src/cli.rs"
python3 python/pine.py --plain      # line-by-line prompt
python3 test/py-smoke.py            # pty smoke test
```

## Test

```sh
cargo test                    # Rust unit tests
python3 test/rust-smoke.py    # Rust UI in a real pty
npm --prefix js test          # JavaScript
python3 test/tui-smoke.py     # JavaScript UI in a real pty
python3 test/py-smoke.py      # Python UI in a real pty
```

## License

MIT
