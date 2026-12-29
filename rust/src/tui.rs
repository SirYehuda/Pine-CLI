use crate::agent::Agent;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::tty::IsTty;
use crossterm::{
    cursor, execute,
    terminal::{self, Clear, ClearType},
};
use std::io::{stdout, Write};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, Instant};

pub fn is_tty() -> bool {
    std::io::stdout().is_tty() && std::io::stdin().is_tty()
}

enum Ev {
    Delta(String),
    Tool(String, String),
    ToolResult(String),
    Done(Result<String, String>),
}

#[derive(PartialEq)]
enum Kind {
    User,
    Assistant,
    Tool,
    Result,
    Info,
    Error,
}

struct Item {
    kind: Kind,
    text: String,
    extra: String,
}

const HINTS: &str =
    " /help · Ctrl+P commands · Ctrl+T details · PgUp/PgDn scroll · Enter send · Ctrl+C quit";

fn vlen(s: &str) -> usize {
    // count visible chars, skipping ANSI escapes
    let mut n = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c2 in chars.by_ref() {
                if c2 == 'm' {
                    break;
                }
            }
        } else {
            n += 1;
        }
    }
    n
}

fn clip(s: &str, w: usize) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            out.push(c);
            for c2 in chars.by_ref() {
                out.push(c2);
                if c2 == 'm' {
                    break;
                }
            }
            continue;
        }
        if n >= w {
            break;
        }
        out.push(c);
        n += 1;
    }
    out
}

fn fit(s: &str, w: usize) -> String {
    let n = vlen(s);
    if n > w {
        return clip(s, w);
    }
    format!("{}{}", s, " ".repeat(w - n))
}

fn wrap(text: &str, w: usize) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut line = String::new();
        for word in para.split_whitespace() {
            if line.is_empty() {
                line = word.to_string();
            } else if line.chars().count() + 1 + word.chars().count() <= w {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push(line.clone());
                line = word.to_string();
            }
        }
        out.push(line);
    }
    out
}

struct Ui {
    items: Vec<Item>,
    input: String,
    cursor: usize,
    history: Vec<String>,
    hist_idx: Option<usize>,
    busy: bool,
    expanded: bool,
    scroll: usize,
    status: String,
    palette: bool,
    palette_idx: usize,
    spin: usize,
}

const PALETTE: [(&str, &str); 9] = [
    ("/help", "Show the command list"),
    ("/model", "Switch model"),
    ("/models", "List models from the endpoint"),
    ("/mode", "code | architect | ask | debug"),
    ("/cwd", "Change working directory"),
    ("/clear", "Clear chat history"),
    ("/stats", "Session info"),
    ("/rules", "Show .pinerules"),
    ("/exit", "Quit"),
];

impl Ui {
    fn new() -> Self {
        Ui {
            items: vec![Item {
                kind: Kind::Info,
                text: "pine (rust) ready — /help for commands, Ctrl+P for the palette".into(),
                extra: String::new(),
            }],
            input: String::new(),
            cursor: 0,
            history: Vec::new(),
            hist_idx: None,
            busy: false,
            expanded: false,
            scroll: 0,
            status: String::new(),
            palette: false,
            palette_idx: 0,
            spin: 0,
        }
    }

    fn body_lines(&self, w: usize) -> Vec<String> {
        const LABEL: usize = 6;
        let body_w = w.saturating_sub(LABEL + 1).max(10);
        let mut out: Vec<String> = Vec::new();
        for it in &self.items {
            match it.kind {
                Kind::User | Kind::Assistant => {
                    let (name, color) = if it.kind == Kind::User {
                        ("you", "\x1b[38;5;49m")
                    } else {
                        ("pine", "\x1b[38;5;115m")
                    };
                    for (i, l) in wrap(&it.text, body_w).iter().enumerate() {
                        let lead = if i == 0 {
                            format!("{color}{:<width$}\x1b[0m", name, width = LABEL)
                        } else {
                            " ".repeat(LABEL)
                        };
                        out.push(format!("{lead} {l}"));
                    }
                    out.push(String::new());
                }
                Kind::Tool => {
                    out.push(format!(
                        "{:width$}\x1b[38;5;115m⚙ {}\x1b[0m \x1b[2m{}\x1b[0m",
                        "",
                        it.text,
                        it.extra,
                        width = LABEL + 1
                    ));
                    if self.expanded {
                        for l in it.extra.lines().take(4) {
                            out.push(format!("{:width$}\x1b[2m{}\x1b[0m", "", l, width = LABEL + 3));
                        }
                    }
                }
                Kind::Result => {
                    if self.expanded {
                        for l in it.text.lines().take(8) {
                            out.push(format!("{:width$}\x1b[2m{}\x1b[0m", "", clip(l, body_w), width = LABEL + 3));
                        }
                    }
                }
                Kind::Info => {
                    for l in it.text.lines() {
                        out.push(format!(" \x1b[2m{l}\x1b[0m"));
                    }
                }
                Kind::Error => {
                    for l in wrap(&it.text, body_w) {
                        out.push(format!(" \x1b[31m{l}\x1b[0m"));
                    }
                }
            }
        }
        out
    }

    fn draw(&mut self, term_w: usize, term_h: usize) {
        let w = term_w.max(20);
        let h = term_h.max(6);
        let mut out = String::new();
        out.push_str("\x1b[48;5;16m\x1b[38;5;151m"); // dark background, soft green text

        let title_left = format!(" pine {} ", crate::VERSION);
        let state = if self.busy { "working…" } else { "ready" };
        let right = format!("{} · {} ", crate::tui::tui_model(), state);
        let gap = w.saturating_sub(vlen(&title_left) + vlen(&right)).max(1);
        let header = format!("\x1b[7m{}", fit(&format!("{title_left}{}{right}", " ".repeat(gap)), w));
        out.push_str(&format!("\x1b[1;1H{header}\x1b[0m\x1b[48;5;16m\x1b[38;5;151m"));

        let body = self.body_lines(w);
        let transcript_h = h.saturating_sub(3).max(1);
        let max_scroll = body.len().saturating_sub(transcript_h);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
        let end = body.len().saturating_sub(self.scroll);
        let start = end.saturating_sub(transcript_h);
        let view: Vec<String> = body[start..end].to_vec();

        for (i, line) in view.iter().enumerate() {
            let y = i + 2;
            out.push_str(&format!("\x1b[{y};1H{}", fit(line, w)));
        }
        for i in view.len()..transcript_h {
            let y = i + 2;
            out.push_str(&format!("\x1b[{y};1H{}", " ".repeat(w)));
        }

        // input line
        let y_in = transcript_h + 2;
        let inner = w.saturating_sub(4);
        let shown = if self.input.chars().count() > inner {
            self.input.chars().skip(self.input.chars().count() - inner).collect::<String>()
        } else {
            self.input.clone()
        };
        let filled = format!("{}{}", shown, " ".repeat(inner.saturating_sub(vlen(&shown))));
        out.push_str(&format!(
            "\x1b[{y_in};1H\x1b[2m│\x1b[0m \x1b[38;5;115m› \x1b[0m{filled}\x1b[2m│\x1b[0m"
        ));

        // footer
        let y_foot = transcript_h + 3;
        let footer = if !self.status.is_empty() {
            self.status.clone()
        } else if self.palette {
            " palette: ↑↓ choose · enter run · esc close".into()
        } else {
            HINTS.to_string()
        };
        out.push_str(&format!("\x1b[{y_foot};1H\x1b[2m{}\x1b[0m", fit(&footer, w)));

        if self.palette {
            let max = PALETTE.len().min(7);
            let start = self.palette_idx.saturating_sub(2).min(PALETTE.len().saturating_sub(max));
            for i in 0..max {
                let idx = start + i;
                if idx >= PALETTE.len() {
                    break;
                }
                let (cmd, desc) = PALETTE[idx];
                let text = format!(
                    " {}{} {}",
                    if idx == self.palette_idx { "▸ " } else { "  " },
                    cmd,
                    desc
                );
                let y = y_in.saturating_sub(max - i);
                let line = if idx == self.palette_idx {
                    format!("\x1b[7m{}\x1b[0m", fit(&text, w))
                } else {
                    format!("\x1b[2m{}\x1b[0m", fit(&text, w))
                };
                out.push_str(&format!("\x1b[{y};1H{line}"));
            }
        }

        let cx = 4 + self.cursor.min(inner);
        out.push_str(&format!("\x1b[{y_in};{cx}H\x1b[?25h"));
        let mut stdout = stdout();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }
}

pub fn run(agent: &mut Agent) -> std::io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(stdout(), terminal::EnterAlternateScreen, cursor::Hide)?;
    let mut ui = Ui::new();
    let (tx, rx) = channel::<Ev>();

    'outer: loop {
        let (w, h) = terminal::size().unwrap_or((80, 24));
        ui.draw(w as usize, h as usize);

        if event::poll(Duration::from_millis(60))? {
            if let Event::Key(KeyEvent { code, modifiers, .. }) = event::read()? {
                if ui.palette {
                    match code {
                        KeyCode::Esc => ui.palette = false,
                        KeyCode::Up => ui.palette_idx = ui.palette_idx.saturating_sub(1),
                        KeyCode::Down => {
                            ui.palette_idx = (ui.palette_idx + 1).min(PALETTE.len() - 1)
                        }
                        KeyCode::Enter => {
                            ui.palette = false;
                            ui.input = PALETTE[ui.palette_idx].0.to_string();
                            ui.cursor = ui.input.len();
                        }
                        _ => {}
                    }
                } else if modifiers.contains(KeyModifiers::CONTROL) {
                    match code {
                        KeyCode::Char('c') => {
                            if !ui.input.is_empty() {
                                ui.input.clear();
                                ui.cursor = 0;
                            } else if !ui.busy {
                                break 'outer;
                            }
                        }
                        KeyCode::Char('d') => {
                            if ui.input.is_empty() && !ui.busy {
                                break 'outer;
                            }
                        }
                        KeyCode::Char('t') => ui.expanded = !ui.expanded,
                        KeyCode::Char('p') => {
                            ui.palette = true;
                            ui.palette_idx = 0;
                        }
                        KeyCode::Char('u') => {
                            ui.input.clear();
                            ui.cursor = 0;
                        }
                        _ => {}
                    }
                } else {
                    match code {
                        KeyCode::Enter => {
                            let text = ui.input.trim().to_string();
                            if !text.is_empty() && !ui.busy {
                                ui.input.clear();
                                ui.cursor = 0;
                                ui.history.push(text.clone());
                                ui.hist_idx = None;
                                ui.scroll = 0;
                                if text.starts_with('/') {
                                    match handle_slash(agent, &text, &mut ui) {
                                        SlashAction::Quit => break 'outer,
                                        SlashAction::Text(lines) => {
                                            for l in lines {
                                                ui.items.push(Item {
                                                    kind: Kind::Info,
                                                    text: l,
                                                    extra: String::new(),
                                                });
                                            }
                                        }
                                    }
                                } else {
                                    ui.items.push(Item {
                                        kind: Kind::User,
                                        text: text.clone(),
                                        extra: String::new(),
                                    });
                                    ui.busy = true;
                                    let tx2 = tx.clone();
                                    let prompt = text.clone();
                                    let cfg = agent.cfg.clone();
                                    let cwd = agent.cwd.clone();
                                    let mode = agent.mode.clone();
                                    let auto = agent.auto_approve;
                                    let mut history = std::mem::take(&mut agent.messages);
                                    thread::spawn(move || {
                                        let mut a = Agent::new(cfg, cwd, &mode, auto);
                                        a.messages = std::mem::take(&mut history);
                                        let mut ask = |_q: &str| false;
                                        let mut on_delta = |t: &str| {
                                            let _ = tx2.send(Ev::Delta(t.to_string()));
                                        };
                                        let mut on_tool = |n: &str, s: &str| {
                                            let _ = tx2.send(Ev::Tool(n.to_string(), s.to_string()));
                                        };
                                        let mut on_result = |r: &str| {
                                            let _ = tx2.send(Ev::ToolResult(r.to_string()));
                                        };
                                        let res = a.run(&prompt, &mut on_delta, &mut on_tool, &mut on_result, &mut ask);
                                        let _ = tx2.send(Ev::Done(res.map(|_| String::new())));
                                    });
                                }
                            }
                        }
                        KeyCode::Backspace => {
                            if ui.cursor > 0 {
                                ui.cursor -= 1;
                                let mut chars: Vec<char> = ui.input.chars().collect();
                                chars.remove(ui.cursor);
                                ui.input = chars.into_iter().collect();
                            }
                        }
                        KeyCode::Left => ui.cursor = ui.cursor.saturating_sub(1),
                        KeyCode::Right => {
                            if ui.cursor < ui.input.chars().count() {
                                ui.cursor += 1
                            }
                        }
                        KeyCode::Char(c) => {
                            let mut chars: Vec<char> = ui.input.chars().collect();
                            chars.insert(ui.cursor.min(chars.len()), c);
                            ui.input = chars.into_iter().collect();
                            ui.cursor += 1;
                        }
                        KeyCode::Up => {
                            if !ui.history.is_empty() && ui.input.is_empty() {
                                let idx = match ui.hist_idx {
                                    None => ui.history.len() - 1,
                                    Some(i) => i.saturating_sub(1),
                                };
                                ui.hist_idx = Some(idx);
                                ui.input = ui.history[idx].clone();
                                ui.cursor = ui.input.chars().count();
                            } else {
                                ui.scroll = (ui.scroll + 1).min(400);
                            }
                        }
                        KeyCode::Down => {
                            if let Some(i) = ui.hist_idx {
                                if i + 1 < ui.history.len() {
                                    ui.hist_idx = Some(i + 1);
                                    ui.input = ui.history[i + 1].clone();
                                } else {
                                    ui.hist_idx = None;
                                    ui.input.clear();
                                }
                                ui.cursor = ui.input.chars().count();
                            } else {
                                ui.scroll = ui.scroll.saturating_sub(1);
                            }
                        }
                        KeyCode::PageUp => ui.scroll = (ui.scroll + 10).min(400),
                        KeyCode::PageDown => ui.scroll = ui.scroll.saturating_sub(10),
                        KeyCode::Esc => ui.scroll = 0,
                        _ => {}
                    }
                }
            }
        }

        while let Ok(ev) = rx.try_recv() {
            match ev {
                Ev::Delta(t) => {
                    if let Some(last) = ui.items.last_mut() {
                        if last.kind == Kind::Assistant {
                            last.text.push_str(&t);
                        } else {
                            ui.items.push(Item {
                                kind: Kind::Assistant,
                                text: t,
                                extra: String::new(),
                            });
                        }
                    } else {
                        ui.items.push(Item {
                            kind: Kind::Assistant,
                            text: t,
                            extra: String::new(),
                        });
                    }
                }
                Ev::Tool(name, summary) => ui.items.push(Item {
                    kind: Kind::Tool,
                    text: name,
                    extra: summary,
                }),
                Ev::ToolResult(r) => ui.items.push(Item {
                    kind: Kind::Result,
                    text: r,
                    extra: String::new(),
                }),
                Ev::Done(res) => {
                    ui.busy = false;
                    if let Err(e) = res {
                        ui.items.push(Item {
                            kind: Kind::Error,
                            text: e,
                            extra: String::new(),
                        });
                    }
                }
            }
        }
    }

    execute!(stdout(), cursor::Show, terminal::LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;
    Ok(())
}

pub fn tui_model() -> String {
    let cfg = crate::config::load();
    cfg.model
}

enum SlashAction {
    Quit,
    Text(Vec<String>),
}

fn handle_slash(agent: &mut Agent, text: &str, ui: &mut Ui) -> SlashAction {
    let rest = &text[1..];
    let (cmd, arg) = match rest.split_once(' ') {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    match cmd {
        "exit" | "quit" => SlashAction::Quit,
        "help" => SlashAction::Text(vec![
            "Commands: /help /model /models /mode /cwd /rules /stats /clear /exit".into(),
            "Keys: Enter send · Ctrl+C quit/cancel · Ctrl+T details · PgUp/PgDn scroll · Ctrl+P palette".into(),
        ]),
        "clear" => {
            agent.clear();
            ui.items.clear();
            SlashAction::Text(vec!["Chat cleared.".into()])
        }
        "rules" => {
            let p = agent.cwd.join(".pinerules");
            match std::fs::read_to_string(&p) {
                Ok(s) => SlashAction::Text(s.lines().map(|l| l.to_string()).collect()),
                Err(_) => SlashAction::Text(vec!["No .pinerules file in this project.".into()]),
            }
        }
        "mode" => {
            if arg.is_empty() {
                SlashAction::Text(vec![format!("Modes: code, architect, ask, debug (current: {})", agent.mode)])
            } else if agent.set_mode(arg) {
                SlashAction::Text(vec![format!("Mode: {arg}")])
            } else {
                SlashAction::Text(vec!["Unknown mode — use code, architect, ask or debug".into()])
            }
        }
        "cwd" => {
            if arg.is_empty() {
                SlashAction::Text(vec![format!("cwd: {}", agent.cwd.display())])
            } else {
                let next = agent.cwd.join(arg);
                match next.canonicalize() {
                    Ok(p) if p.is_dir() => {
                        agent.cwd = p;
                        agent.clear();
                        SlashAction::Text(vec![format!("cwd: {}", agent.cwd.display())])
                    }
                    _ => SlashAction::Text(vec!["No such directory".into()]),
                }
            }
        }
        "models" => match crate::api::list_models(&agent.cfg) {
            Ok(list) => SlashAction::Text(
                list.iter()
                    .enumerate()
                    .map(|(i, (id, p))| format!("{:>3}. {id}  {p}", i + 1))
                    .collect(),
            ),
            Err(e) => SlashAction::Text(vec![format!("error: {e}")]),
        },
        "model" => {
            if arg.is_empty() {
                SlashAction::Text(vec![format!("Model: {}", agent.cfg.model)])
            } else {
                agent.cfg.model = arg.to_string();
                crate::config::save(&agent.cfg);
                SlashAction::Text(vec![format!("Model: {}", agent.cfg.model)])
            }
        }
        "stats" => SlashAction::Text(vec![
            format!("model    {}", agent.cfg.model),
            format!("mode     {}", agent.mode),
            format!("cwd      {}", agent.cwd.display()),
            format!("messages {}", agent.messages.len()),
            format!("baseUrl  {}", agent.cfg.base_url),
        ]),
        _ => SlashAction::Text(vec![format!("Unknown command: /{cmd} — try /help")]),
    }
}

#[allow(dead_code)]
fn _unused(_: Instant, _: Sender<Ev>, _: &mut dyn Write, _: Clear, _: ClearType) {}
