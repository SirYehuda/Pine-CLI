mod agent;
mod api;
mod config;
mod mcp;
mod providers;
mod sessions;
mod theme;
mod tools;
mod tui;

use agent::Agent;
use config::Config;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

pub const VERSION: &str = "0.7.3";

fn help() {
    println!(
        "\npine {VERSION} — a small terminal coding agent (Rust)\n
Usage
  pine                          Full-screen chat UI
  pine \"add tests for utils\"    Single task, then exit
  pine -y \"fix the build\"       Auto-approve file edits and commands
  pine -m architect \"plan auth\" Choose a mode: code | architect | ask | debug
  pine --plain                  Classic line-by-line prompt

Options
  -y, --yes                Auto-approve tool actions
  -m, --mode <mode>        code (default), architect, ask, debug
      --model <name>       Model to use
      --base-url <url>     OpenAI-compatible base URL
      --api-key <key>      API key (or PINE_API_KEY / OPENAI_API_KEY)
      --cwd <dir>          Project directory
      --plain              No full-screen UI
  -h, --help               Show help
  -v, --version            Show version

Keys (full-screen UI)
  Enter send · Ctrl+C quit/cancel · Ctrl+T expand tool details · PgUp/PgDn scroll
  Up/Down history · Ctrl+U clear line · Ctrl+P command palette
"
    );
}

struct Args {
    yes: bool,
    plain: bool,
    print: bool,
    doctor: bool,
    mode: String,
    model: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    cwd: String,
    prompt: Option<String>,
}

fn parse_args() -> Option<Args> {
    let mut a = Args {
        yes: false,
        plain: false,
        print: false,
        doctor: false,
        mode: "code".into(),
        model: None,
        base_url: None,
        api_key: None,
        cwd: std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".into()),
        prompt: None,
    };
    let mut rest: Vec<String> = Vec::new();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "-h" | "--help" => {
                help();
                return None;
            }
            "-v" | "--version" => {
                println!("{VERSION}");
                return None;
            }
            "-y" | "--yes" => a.yes = true,
            "--plain" => a.plain = true,
            "-p" | "--print" => a.print = true,
            "--doctor" => a.doctor = true,
            "-m" | "--mode" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    a.mode = v.clone();
                }
            }
            "--model" => {
                i += 1;
                a.model = argv.get(i).cloned();
            }
            "--base-url" => {
                i += 1;
                a.base_url = argv.get(i).cloned();
            }
            "--api-key" => {
                i += 1;
                a.api_key = argv.get(i).cloned();
            }
            "--cwd" | "--dir" => {
                i += 1;
                if let Some(v) = argv.get(i) {
                    a.cwd = v.clone();
                }
            }
            other => rest.push(other.to_string()),
        }
        i += 1;
    }
    if !rest.is_empty() {
        a.prompt = Some(rest.join(" "));
    }
    Some(a)
}

fn doctor(cfg: &Config, cwd: &PathBuf) {
    let rows: Vec<(&str, String)> = vec![
        ("pine", VERSION.to_string()),
        (
            "platform",
            format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH),
        ),
        (
            "TERM",
            std::env::var("TERM").unwrap_or_else(|_| "(unset)".into()),
        ),
        ("model", cfg.model.clone()),
        ("baseUrl", cfg.base_url.clone()),
        (
            "apiKey",
            if cfg.api_key.is_empty() {
                "none".into()
            } else {
                "set".into()
            },
        ),
        ("theme", cfg.theme.clone()),
        ("edits", cfg.permissions.edit.clone()),
        ("shell", cfg.permissions.bash.clone()),
        (
            "fallbacks",
            if cfg.fallbacks.is_empty() {
                "(none)".into()
            } else {
                cfg.fallbacks.join(", ")
            },
        ),
        (
            "format",
            if cfg.format_command.is_empty() {
                "(none)".into()
            } else {
                cfg.format_command.clone()
            },
        ),
        ("sessions", sessions::list().len().to_string()),
        ("cwd", cwd.display().to_string()),
        ("mcp.json", mcp::config_path().display().to_string()),
    ];
    for (k, v) in rows {
        println!("{:<12} {}", k, v);
    }
}

fn main() {
    let args = match parse_args() {
        Some(a) => a,
        None => return,
    };

    let cwd = PathBuf::from(&args.cwd);
    if !cwd.is_dir() {
        eprintln!("No such directory: {}", cwd.display());
        std::process::exit(1);
    }

    let mut cfg: Config = config::load();
    if let Some(m) = &args.model {
        cfg.model = m.clone();
    }
    if let Some(u) = &args.base_url {
        cfg.base_url = u.clone();
    }
    if let Some(k) = &args.api_key {
        cfg.api_key = k.clone();
    }
    let mode = if agent::MODES.contains(&args.mode.as_str()) {
        args.mode.clone()
    } else {
        "code".into()
    };

    if args.doctor {
        doctor(&cfg, &cwd);
        return;
    }

    let _ = std::fs::remove_dir_all(tools::backup_dir());
    let _ = std::fs::create_dir_all(tools::backup_dir());

    let mut agent = Agent::new(cfg, cwd.clone(), &mode, args.yes);
    // The full-screen UI loads MCP servers lazily (on the first request) so a slow
    // server can never block startup; the line modes can connect right away.
    let interactive_tty = tui::is_tty();
    if args.plain || !interactive_tty || args.prompt.is_some() {
        agent.mcp = Some(mcp::McpManager::load());
    }

    if let Some(prompt) = &args.prompt {
        let quiet = args.print;
        let mut ask = |q: &str| {
            print!("\n? {q} [y/N] ");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().read_line(&mut line);
            matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
        };
        let mut on_delta = |t: &str| {
            if !quiet {
                print!("{t}");
                let _ = io::stdout().flush();
            }
        };
        let mut on_tool = |name: &str, summary: &str| {
            if !quiet {
                println!("\n\x1b[2m⚙ {name} {summary}\x1b[0m");
            }
        };
        let mut on_result = |_r: &str| {};
        match agent.run(
            prompt,
            &mut on_delta,
            &mut on_tool,
            &mut on_result,
            &mut ask,
        ) {
            Ok(text) => {
                if quiet {
                    println!("{text}");
                } else {
                    println!();
                }
            }
            Err(e) => eprintln!("\nerror: {e}"),
        }
        return;
    }

    let interactive_tty = tui::is_tty();
    if args.plain || !interactive_tty {
        plain_repl(&mut agent);
    } else if let Err(e) = tui::run(&mut agent) {
        eprintln!("ui error: {e}");
    }
}

fn plain_repl(agent: &mut Agent) {
    let stdin = io::stdin();
    loop {
        print!("\n\x1b[36m›\x1b[0m ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let text = line.trim().to_string();
        if text.is_empty() {
            continue;
        }
        if let Some(rest) = text.strip_prefix('/') {
            let (cmd, arg) = match rest.split_once(' ') {
                Some((c, a)) => (c, a.trim()),
                None => (rest, ""),
            };
            match cmd {
                "exit" | "quit" => break,
                "help" => help(),
                "clear" => {
                    agent.clear();
                    println!("Chat cleared.");
                }
                "rules" => {
                    let p = agent.cwd.join(".pinerules");
                    match std::fs::read_to_string(&p) {
                        Ok(s) => println!("{s}"),
                        Err(_) => println!("No .pinerules file in this project."),
                    }
                }
                "mode" => {
                    if arg.is_empty() {
                        println!(
                            "Modes: code, architect, ask, debug (current: {})",
                            agent.mode
                        );
                    } else if agent.set_mode(arg) {
                        println!("Mode: {arg}");
                    } else {
                        println!("Unknown mode — use code, architect, ask or debug");
                    }
                }
                "cwd" => {
                    if arg.is_empty() {
                        println!("cwd: {}", agent.cwd.display());
                    } else {
                        let next = agent.cwd.join(arg);
                        match next.canonicalize() {
                            Ok(p) if p.is_dir() => {
                                agent.cwd = p;
                                agent.clear();
                                println!("cwd: {}", agent.cwd.display());
                            }
                            _ => println!("No such directory"),
                        }
                    }
                }
                "models" => match api::list_models(&agent.cfg) {
                    Ok(list) => {
                        for (i, (id, provider)) in list.iter().enumerate() {
                            let mark = if *id == agent.cfg.model { "*" } else { " " };
                            println!("{mark} {:>3}. {id}  {}", i + 1, provider);
                        }
                    }
                    Err(e) => println!("error: {e}"),
                },
                "model" => {
                    if arg.is_empty() {
                        println!("Model: {}", agent.cfg.model);
                    } else {
                        agent.cfg.model = arg.to_string();
                        config::save(&agent.cfg);
                        println!("Model: {}", agent.cfg.model);
                    }
                }
                "stats" => {
                    println!("model:    {}", agent.cfg.model);
                    println!("mode:     {}", agent.mode);
                    println!("cwd:      {}", agent.cwd.display());
                    println!("messages: {}", agent.messages.len());
                    println!("baseUrl:  {}", agent.cfg.base_url);
                }
                "allow" => println!("Use -y at launch to auto-approve in the Rust build."),
                other => println!("Unknown command: /{other} — try /help"),
            }
            continue;
        }

        let mut ask = |q: &str| {
            print!("\n? {q} [y/N] ");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().read_line(&mut line);
            matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
        };
        let mut on_delta = |t: &str| {
            print!("{t}");
            let _ = io::stdout().flush();
        };
        let mut on_tool = |name: &str, summary: &str| {
            println!("\n\x1b[2m⚙ {name} {summary}\x1b[0m");
        };
        let mut on_result = |_r: &str| {};
        if let Err(e) = agent.run(&text, &mut on_delta, &mut on_tool, &mut on_result, &mut ask) {
            eprintln!("\nerror: {e}");
        }
        println!();
    }
}
