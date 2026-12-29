# pine

A small terminal coding agent — like Kilo / opencode / Freepi, with zero dependencies (Node 18+).

```
pine                            # full-screen UI: transcript pane, input box, live streaming
pine "add tests for utils"      # one task, then exit
pine -m architect "plan auth"
pine --plain                    # classic line-by-line prompt
pine -p "fix the build"         # print only the final answer (no tool chatter)
```

## The UI

```
 pine · v0.2.0 · deepseek-v4.1-flash:free · code · ~/project · ask      ← status bar

 you    refactor the config loader

 pine   I'll start by reading the current loader.

 ⚙ read_file src/config.js

 pine   The loader swallows errors — here's the fix:

 ────────────────────────────────────────────────────────────────────────
 │ › type here                                                          │  ← input box
 ────────────────────────────────────────────────────────────────────────
 /help · Tab complete · Ctrl+T details · PgUp/PgDn scroll · Ctrl+C quit   ← hints
```

- Transcript pane scrolls, wraps, and streams the model's answer token by token
- Tool calls appear inline as `⚙ name summary`; `Ctrl+T` expands them with full arguments and result lines
- Approval questions ("Write file? [y/N]") are asked in the footer instead of interrupting the layout
- Typing `/` opens a completion list of slash commands (Tab to accept)
- `Ctrl+P` opens a command palette (search, ↑↓, Enter) with the pages below:

| Page | What it shows |
| --- | --- |
| Connect an integration (`/connect`) | 66 providers: Popular (TokenHarbor, OpenAI, OpenCode Zen, Kilo Gateway, OpenRouter, Vercel AI Gateway, Requesty, Gemini, Anthropic, Copilot, Ollama, LM Studio) + Services (Groq, Together, DeepSeek, Mistral, xAI, SiliconFlow, Z.AI, Ark, Qianfan, Hunyuan, StepFun, …, self-hosted vLLM/llama.cpp/LiteLLM/Jan) + "Custom endpoint"; picking one asks for a key and opens the model picker |
| Switch session (`Ctrl+X L`) | Saved conversations from `~/.pine/sessions` — Enter loads one, first row starts a new session |
| Switch model (`Ctrl+X M`) | Endpoint models with their provider, live filter |
| Settings (`Ctrl+X S`) | Model, mode, auto-approve, base URL, API key, working directory, theme — Enter edits in place |
| Themes (`Ctrl+X T`) | default · tokyo night · gruvbox · solarized · **matrix — forest (dark background, soft green text)** · monochrome — saved to config |
| Usage statistics | Model, mode, messages, turns, tool calls, session id, saved sessions |
| Help | Every command and key, scrollable with ↑↓ |
| Open diff viewer | `git diff --stat` of the project |
| Sessions | Auto-saved after every turn; history is restored when you load one |
- `--plain` (or no TTY) falls back to the old prompt

## Setup

```sh
export PINE_API_KEY="sk-..."     # or OPENAI_API_KEY
export PINE_MODEL="gpt-4o-mini"               # optional
export PINE_BASE_URL="https://api.openai.com/v1" # any OpenAI-compatible endpoint
```

Or save settings in `~/.pine/config.json` (`apiKey`, `model`, `baseUrl`).

## Features

- **Modes** — `code` (default), `architect` (plan only), `ask` (read-only), `debug`
- **Project rules** — `.pinerules` in the project root is added to the prompt
- **Tools** — list/read/write/edit files, search, run shell commands (with approval, `-y` skips)
- **Undo** — `/undo` restores files changed during the session
- **Models** — `/models` lists what the endpoint serves, `/model 12` or `/model <name>` switches and saves

## Slash commands

| Command | What it does |
| --- | --- |
| `/help` | Show the command list |
| `/model [name\|#]` | Show or switch the model (`/model 12` uses the `/models` numbering) |
| `/models` | List models from the configured endpoint |
| `/mode <mode>` | `code` · `architect` · `ask` · `debug` |
| `/cwd [dir]` | Show or change the working directory (clears the chat) |
| `/connect` | Opens the integration picker (providers + custom URL), asks for a key, then a model |
| `/rules` | Print this project's `.pinerules` |
| `/init` | Ask Pine to write a `.pinerules` for the project |
| `/compact` | Summarize the chat and drop the old messages |
| `/stats` | Model, mode, cwd, message and turn counts |
| `/save [file]` | Save the transcript as Markdown |
| `/retry` | Re-run your last request |
| `/undo` | Restore files changed in this session |
| `/clear` | Clear the chat history |
| `/allow [all\|ask\|deny]` | Permission policy for edits and shell commands |
| `/mcp [reload]` | List MCP servers + their tools, or reconnect them |
| `/update` | Check GitHub/npm for a newer pine, then `git pull` (clone) or `npm i -g pine-agent@latest`; suggested at startup when one exists |
| `/restart` | Restart pine in place — reloads code and config, fresh session |
| `/config` | Show config (API key hidden) |
| `/exit` | Quit |

### Keys

| Key | What it does |
| --- | --- |
| `Ctrl+P` | Command palette: searchable list of everything pine can do (Enter runs it) |
| `Ctrl+Y` | Copy the last answer to the clipboard (pbcopy / clip / xclip / wl-copy) |
| `Ctrl+X M` / `Ctrl+X L` / `Ctrl+X S` / `Ctrl+X T` | Model picker · Sessions · Settings · Themes |
| `Ctrl+X A` | Toggle "allow all commands" (edits + shell) on/off |
| In the model picker | `Ctrl+F` pin/unpin (★, saved in config), `Ctrl+O` free-only filter, type to filter, `Tab` completes model names after `/model ` |
| In the sessions page | `Ctrl+R` rename, `Del` / `Ctrl+D` delete |
| `!cmd` | Run a shell command yourself, straight into the transcript |
| `Ctrl+T` | Expand / collapse tool details (full arguments + result lines) |
| `Tab` | Complete slash commands (and model names in the plain prompt) |
| `Enter` | Send · `Ctrl+J` newline · `Ctrl+U` clear the line · `Ctrl+W` delete a word |
| `↑` / `↓` | Scroll the transcript on an empty line, recall history once you have typed |
| `PgUp` / `PgDn`, wheel | Scroll the transcript (a counter in the footer, `Esc` jumps back to the bottom) |
| `Ctrl+P` / `Ctrl+N` | History, always |
| `Ctrl+C` | Clear the line, cancel a running request, or quit |
| `Ctrl+D` | Quit (on an empty line) |

Slash commands tab-complete, and the base URL also falls back to `OPENAI_BASE_URL` / `OPENAI_API_BASE`,
so any OpenAI-compatible endpoint (TokenHarbor, OpenRouter, Ollama, vLLM...) works out of the box.

## Support

[![Sponsor](https://img.shields.io/badge/sponsor-SirYehuda-ea4aaa?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/SirYehuda)

pine is free and MIT-licensed. If it saves you time: **[sponsor it on GitHub](https://github.com/sponsors/SirYehuda)** —
or help for free by starring ⭐ the repo, telling one person, or opening an issue / PR (see [SPONSORS.md](SPONSORS.md)).

## What's new in 0.5

- **`@file` mentions** — type `@` in the input, `Tab` completes paths; the file's contents are attached to your message
- **Token usage** in the status bar (`1.2k↑ 300↓`) and per-session totals in `/stats`
- **`/diff [file]`** — colourised `git diff` of what changed (falls back to comparing this session's backups)
- **`/doctor`** — environment, endpoint, keys, MCP and config report
- **`/share`** — export the current session as JSON
- **Custom commands** — drop `review.md` into `.pine/commands/` and it becomes `/review` (`$ARGUMENTS` is replaced)
- **Formatter hook** — `"formatCommand": "npx prettier --write {file}"` in `~/.pine/config.json` runs after each edit
- **Model fallback chain** — `"fallbackModels": ["…"]` or `PINE_FALLBACK_MODELS=…` retries the next model on failure
- **Rust build**: `-p/--print`, `/init`, `/save`, `/undo`, `/retry`, `/doctor`, custom commands, file backups

## Install

```sh
# npm (from GitHub)
npm install -g github:SirYehuda/pine

# or from the npm registry once published
npm install -g pine-agent

# or Homebrew
brew tap siryehuda/pine https://github.com/SirYehuda/pine
brew install pine

# or from a clone
git clone https://github.com/SirYehuda/pine && cd pine && npm link
```

Any of these gives you the `pine` command. Needs Node 18+ (no dependencies to install).

Then:

```sh
pine                      # full-screen UI
pine "add tests"          # one task
pine --doctor             # check terminal / endpoint / keys
```

## Test

```sh
npm test          # agent + tools
npm run test:tui  # drives the full-screen UI in a real pty (24 key checks)
```

## License

MIT

## Python version

`python/` is a third implementation with the same config, protocol, tools and
commands (stdlib only — no pip installs):

```sh
python3 python/pine.py              # full-screen UI
python3 python/pine.py "explain src/cli.js"
python3 python/pine.py --plain      # line-by-line prompt
```

## Rust version

`rust/` holds a native rewrite of pine (same command name, same config, same
OpenAI-compatible protocol, streaming + tools + full-screen UI in crossterm).

```sh
cd rust
cargo build --release      # -> rust/target/release/pine
./target/release/pine      # full-screen UI
./target/release/pine "explain src/tools.rs"
```

It reads the same `~/.pine/config.json`, `~/.pine/mcp.json` and `~/.pine/sessions/`,
supports the same tools (`list_files`, `read_file`, `write_file`, `edit_file`,
`search_files`, `run_command`, plus every MCP tool as `mcp__server__tool`), the
same modes and permissions, the same themes, and the same slash commands
(`/model`, `/models`, `/connect`, `/key`, `/mode`, `/cwd`, `/theme`, `/sessions`,
`/allow`, `/compact`, `/update`, `/rules`, `/stats`, `/clear`, `/exit`).

