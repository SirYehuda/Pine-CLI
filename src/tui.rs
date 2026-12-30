use crate::agent::Agent;
use crate::api;
use crate::config;
use crate::providers::PROVIDERS;
use crate::sessions::{self, Session};
use crate::theme::{self, Theme};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::tty::IsTty;
use crossterm::{cursor, execute, terminal};
use serde_json::{json, Value};
use std::io::{stdout, Write};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::Duration;

pub fn is_tty() -> bool {
    std::io::stdout().is_tty() && std::io::stdin().is_tty()
}

enum Ev {
    Delta(String),
    Tool(String, String),
    ToolResult(String),
    Done(Result<String, String>, Vec<Value>, (u64, u64)),
    Ask(String, Sender<bool>),
}

#[derive(Clone, Copy, PartialEq)]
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

#[derive(Clone, Copy, PartialEq)]
enum DlgKind {
    Palette,
    Connect,
    Sessions,
    Themes,
    Models,
}

struct Dlg {
    kind: DlgKind,
    title: String,
    items: Vec<(String, String)>,
    idx: usize,
    query: String,
    free_only: bool,
}

impl Dlg {
    fn new(kind: DlgKind, title: &str, items: Vec<(String, String)>) -> Self {
        Dlg { kind, title: title.to_string(), items, idx: 0, query: String::new(), free_only: false }
    }

    /// Items after applying the typed query (and the free-only toggle for models).
    fn visible(&self) -> Vec<(String, String)> {
        let q = self.query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|(label, hint)| {
                if self.kind == DlgKind::Models && self.free_only && !(label.to_lowercase().contains("free") || hint.to_lowercase().contains("free")) {
                    return false;
                }
                q.is_empty() || format!("{label} {hint}").to_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }
}

const HINTS: &str =
    " /help · Ctrl+P palette · Ctrl+T details · PgUp/PgDn scroll · Enter send · Ctrl+C quit";

fn vlen(s: &str) -> usize {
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
    dlg: Option<Dlg>,
    pending_ask: Option<(String, Sender<bool>)>,
    theme: Theme,
    model: String,
    last_prompt: String,
    usage: (u64, u64),
    completion: Option<Vec<String>>,
    completion_idx: usize,
    prompt: Option<(String, String, Box<dyn FnOnce(String)>)>,
}

impl Ui {
    fn new(theme_name: &str, model: &str) -> Self {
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
            dlg: None,
            pending_ask: None,
            theme: theme::get(theme_name),
            model: model.to_string(),
            last_prompt: String::new(),
            usage: (0, 0),
            completion: None,
            completion_idx: 0,
            prompt: None,
        }
    }

    /// Recompute the suggestion list for the current input.
    fn recompute_completion(&mut self, cwd: &std::path::Path) {
        self.completion = None;
        self.completion_idx = 0;
        let before = &self.input[..self.cursor.min(self.input.len())];
        if let Some(at) = before.rfind('@') {
            let frag = &before[at + 1..];
            if !frag.contains(' ') {
                let files = crate::tools::list_files(cwd, 800);
                let mut hits: Vec<String> = files.into_iter().filter(|f| f.starts_with(frag) && f != frag).collect();
                hits.truncate(30);
                if !hits.is_empty() {
                    self.completion = Some(hits);
                }
                return;
            }
        }
        if self.input.starts_with('/') && !self.input.contains(' ') {
            let hits: Vec<String> = COMMANDS
                .iter()
                .filter(|c| c.starts_with(self.input.as_str()) && **c != self.input.as_str())
                .map(|c| c.to_string())
                .collect();
            if !hits.is_empty() {
                self.completion = Some(hits);
            }
        }
    }

    fn refresh_completion(&mut self, cwd: &std::path::Path) {
        if self.input.contains('@') || self.input.starts_with('/') {
            self.recompute_completion(cwd);
        } else {
            self.completion = None;
        }
    }

    fn accept_completion(&mut self) {
        let Some(items) = self.completion.take() else { return };
        let Some(pick) = items.get(self.completion_idx).cloned() else { return };
        let before = &self.input[..self.cursor.min(self.input.len())];
        if let Some(at) = before.rfind('@') {
            let keep = &before[..at];
            let after = &self.input[self.cursor.min(self.input.len())..];
            self.input = format!("{keep}@{pick} {after}");
        } else {
            self.input = format!("{pick} ");
        }
        self.cursor = self.input.chars().count();
        self.completion_idx = 0;
    }

    fn push(&mut self, kind: Kind, text: &str) {
        self.items.push(Item {
            kind,
            text: text.to_string(),
            extra: String::new(),
        });
    }

    fn body_lines(&self, w: usize) -> Vec<String> {
        const LABEL: usize = 6;
        let body_w = w.saturating_sub(LABEL + 1).max(10);
        let mut out: Vec<String> = Vec::new();
        for it in &self.items {
            match it.kind {
                Kind::User | Kind::Assistant => {
                    let (name, color) = if it.kind == Kind::User {
                        ("you", self.theme.accent_code())
                    } else {
                        ("pine", self.theme.assistant_code())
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
                        "{:width$}{}⚙ {}\x1b[0m \x1b[2m{}\x1b[0m",
                        "",
                        self.theme.accent_code(),
                        it.text,
                        it.extra,
                        width = LABEL + 1
                    ));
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
                        out.push(format!(" {}{}\x1b[0m", self.theme.err_code(), l));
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
        out.push_str("\x1b[0m");
        out.push_str(&self.theme.fg_code());

        let title_left = format!(" pine {} ", crate::VERSION);
        let state = if self.busy { "working…" } else { "ready" };
        let usage = if self.usage.0 + self.usage.1 > 0 {
            format!(" · {}↑ {}↓", self.usage.0, self.usage.1)
        } else {
            String::new()
        };
        let right = format!("{}{} · {} ", self.model, usage, state);
        let gap = w.saturating_sub(vlen(&title_left) + vlen(&right)).max(1);
        let header = format!("\x1b[7m{}", fit(&format!("{title_left}{}{right}", " ".repeat(gap)), w));
        out.push_str(&format!("\x1b[1;1H{header}\x1b[0m"));
        out.push_str(&self.theme.fg_code());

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
            out.push_str(&format!("\x1b[{};1H{}", i + 2, fit(line, w)));
        }
        for i in view.len()..transcript_h {
            out.push_str(&format!("\x1b[{};1H{}", i + 2, " ".repeat(w)));
        }

        // input line
        let y_in = transcript_h + 2;
        let inner = w.saturating_sub(4);
        let shown_src: String = match &self.prompt {
            Some((_, value, _)) => value.clone(),
            None => self.input.clone(),
        };
        let shown = if shown_src.chars().count() > inner {
            shown_src.chars().skip(shown_src.chars().count() - inner).collect::<String>()
        } else {
            shown_src
        };
        let filled = format!("{}{}", shown, " ".repeat(inner.saturating_sub(vlen(&shown))));
        out.push_str(&format!(
            "\x1b[{};1H\x1b[2m│\x1b[0m{} › \x1b[0m{}\x1b[2m│\x1b[0m",
            y_in,
            self.theme.accent_code(),
            filled
        ));

        if let Some(items) = &self.completion {
            let max = items.len().min(6);
            let start = self.completion_idx.saturating_sub(2).min(items.len().saturating_sub(max));
            for i in 0..max {
                let idx = start + i;
                if idx >= items.len() {
                    break;
                }
                let text = format!("  {} {}", if idx == self.completion_idx { "▸" } else { " " }, items[idx]);
                let y = y_in.saturating_sub(max - i);
                let line = if idx == self.completion_idx {
                    format!("\x1b[7m{}\x1b[0m", fit(&text, w))
                } else {
                    format!("\x1b[2m{}\x1b[0m", fit(&text, w))
                };
                out.push_str(&format!("\x1b[{y};1H{line}"));
            }
        }

        // footer
        let y_foot = transcript_h + 3;
        let footer = if let Some((q, _, _)) = &self.prompt {
            format!(" {q}{}", "")
        } else if let Some((q, _)) = &self.pending_ask {
            format!(" {q} [y/N]")
        } else if !self.status.is_empty() {
            self.status.clone()
        } else if let Some(d) = &self.dlg {
            let extra = if d.kind == DlgKind::Models {
                format!("{}{}", if d.free_only { " · free only" } else { "" }, if d.query.is_empty() { String::new() } else { format!(" · ‘{}’", d.query) })
            } else if d.query.is_empty() { String::new() } else { format!(" · ‘{}’", d.query) };
            format!(" {}{} — ↑↓ choose · enter select · esc close", d.title, extra)
        } else {
            HINTS.to_string()
        };
        let footer_line = if self.pending_ask.is_some() {
            format!("{}{}\x1b[0m", self.theme.warn_code(), fit(&footer, w))
        } else {
            format!("\x1b[2m{}\x1b[0m", fit(&footer, w))
        };
        out.push_str(&format!("\x1b[{};1H{}", y_foot, footer_line));

        // dialog overlay
        if let Some(d) = &self.dlg {
            let items = d.visible();
            let max = items.len().min(7);
            let start = d.idx.saturating_sub(2).min(items.len().saturating_sub(max));
            for i in 0..max {
                let idx = start + i;
                if idx >= items.len() {
                    break;
                }
                let (label, hint) = &items[idx];
                let text = format!(
                    " {}{} {}",
                    if idx == d.idx { "▸ " } else { "  " },
                    label,
                    hint
                );
                let y = y_in.saturating_sub(max - i);
                let line = if idx == d.idx {
                    format!("\x1b[7m{}\x1b[0m", fit(&text, w))
                } else {
                    format!("\x1b[2m{}\x1b[0m", fit(&text, w))
                };
                out.push_str(&format!("\x1b[{};1H{}", y, line));
            }
        }

        let cx = match &self.prompt {
            Some((_, value, _)) => 4 + value.chars().count().min(inner),
            None => 4 + self.cursor.min(inner),
        };
        out.push_str(&format!("\x1b[{};{}H\x1b[?25h", y_in, cx));
        let mut stdout = stdout();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }
}

pub fn run(agent: &mut Agent) -> std::io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(stdout(), terminal::EnterAlternateScreen, cursor::Hide)?;
    let mut ui = Ui::new(&agent.cfg.theme, &agent.cfg.model);
    let (tx, rx) = channel::<Ev>();
    let mut session_id = sessions::new_id();

    'outer: loop {
        let (w, h) = terminal::size().unwrap_or((80, 24));
        ui.draw(w as usize, h as usize);

        if event::poll(Duration::from_millis(50))? {
            if let Event::Key(KeyEvent { code, modifiers, .. }) = event::read()? {
                // approval prompt takes priority
                if let Some((_, respond)) = ui.pending_ask.take() {
                    let yes = matches!(code, KeyCode::Char('y') | KeyCode::Char('Y'));
                    let _ = respond.send(yes);
                    continue;
                }
                if ui.prompt.is_some() {
                    let (_, value, _) = ui.prompt.as_mut().unwrap();
                    match code {
                        KeyCode::Esc => ui.prompt = None,
                        KeyCode::Enter => {
                            let (_, value, cb) = ui.prompt.take().unwrap();
                            cb(value);
                        }
                        KeyCode::Backspace => {
                            value.pop();
                        }
                        KeyCode::Char('u') if modifiers.contains(KeyModifiers::CONTROL) => value.clear(),
                        KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => value.push(c),
                        _ => {}
                    }
                    continue;
                }
                if ui.dlg.is_some() {
                    if handle_dialog_key(agent, &mut ui, code, modifiers, &mut session_id) {
                        break 'outer;
                    }
                    continue;
                }
                if modifiers.contains(KeyModifiers::CONTROL) {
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
                            ui.dlg = Some(Dlg::new(DlgKind::Palette, "Commands".into(), palette_items()))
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
                                    match run_slash(agent, &text, &mut ui, &mut session_id) {
                                        SlashOutcome::Quit => break 'outer,
                                        SlashOutcome::Run(p) => start_run(agent, &mut ui, &tx, &p),
                                        SlashOutcome::Continue => {}
                                    }
                                } else {
                                    start_run(agent, &mut ui, &tx, &text);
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
                            ui.refresh_completion(&agent.cwd);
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
                            ui.refresh_completion(&agent.cwd);
                        }
                        KeyCode::Tab => {
                            ui.accept_completion();
                        }
                        KeyCode::Up => {
                            if ui.completion.is_some() {
                                ui.completion_idx = ui.completion_idx.saturating_sub(1);
                            } else if !ui.history.is_empty() && ui.input.is_empty() {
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
                            if let Some(items) = &ui.completion {
                                ui.completion_idx = (ui.completion_idx + 1).min(items.len().saturating_sub(1));
                            } else if let Some(i) = ui.hist_idx {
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
                            ui.push(Kind::Assistant, &t);
                        }
                    } else {
                        ui.push(Kind::Assistant, &t);
                    }
                }
                Ev::Tool(name, summary) => {
                    ui.push(Kind::Tool, &name);
                    if let Some(last) = ui.items.last_mut() {
                        last.extra = summary;
                    }
                }
                Ev::ToolResult(r) => ui.push(Kind::Result, &r),
                Ev::Ask(question, respond) => {
                    ui.pending_ask = Some((question, respond));
                }
                Ev::Done(res, msgs, usage) => {
                    ui.busy = false;
                    agent.messages = msgs;
                    ui.usage = usage;
                    match res {
                        Ok(_) => {
                            let s = Session {
                                id: session_id.clone(),
                                title: sessions::title_of(&agent.messages),
                                updated_at: sessions::now_secs(),
                                model: agent.cfg.model.clone(),
                                turns: agent.messages.iter().filter(|m| m["role"] == "user").count(),
                                messages: agent.messages.clone(),
                            };
                            sessions::save(&s);
                        }
                        Err(e) => ui.push(Kind::Error, &e),
                    }
                }
            }
        }
    }

    execute!(stdout(), cursor::Show, terminal::LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;
    Ok(())
}

/// Expand @path mentions by appending the referenced files to the prompt.
fn expand_mentions(cwd: &std::path::Path, text: &str) -> (String, Vec<String>) {
    let mut attached = Vec::new();
    let mut parts = String::new();
    for word in text.split_whitespace() {
        if let Some(rest) = word.strip_prefix('@') {
            let path = cwd.join(rest);
            if path.is_file() {
                if let Ok(body) = std::fs::read_to_string(&path) {
                    let body: String = body.chars().take(40000).collect();
                    parts.push_str(&format!("--- {rest} ---\n{body}\n\n"));
                    attached.push(rest.to_string());
                }
            }
        }
    }
    if parts.is_empty() {
        (text.to_string(), attached)
    } else {
        (format!("{text}\n\nAttached files:\n{parts}"), attached)
    }
}

fn start_run(agent: &Agent, ui: &mut Ui, tx: &Sender<Ev>, text: &str) {
    ui.last_prompt = text.to_string();
    let (expanded, attached) = expand_mentions(&agent.cwd, text);
    let shown = if attached.is_empty() {
        text.to_string()
    } else {
        format!("{text}  (+{} file{})", attached.len(), if attached.len() > 1 { "s" } else { "" })
    };
    ui.push(Kind::User, &shown);
    ui.busy = true;
    ui.status.clear();
    let tx2 = tx.clone();
    let prompt = expanded;
    let cfg = agent.cfg.clone();
    let cwd = agent.cwd.clone();
    let mode = agent.mode.clone();
    let auto = agent.auto_approve;
    let history = agent.messages.clone();
    thread::spawn(move || {
        let mut a = Agent::new(cfg, cwd, &mode, auto);
        a.messages = history;
        a.mcp = Some(crate::mcp::McpManager::load());
        let (ask_tx, ask_rx) = channel::<bool>();
        let mut ask = |q: &str| {
            let _ = tx2.send(Ev::Ask(q.to_string(), ask_tx.clone()));
            ask_rx.recv().unwrap_or(false)
        };
        let tx3 = tx2.clone();
        let mut on_delta = |t: &str| {
            let _ = tx3.send(Ev::Delta(t.to_string()));
        };
        let tx4 = tx2.clone();
        let mut on_tool = |n: &str, s: &str| {
            let _ = tx4.send(Ev::Tool(n.to_string(), s.to_string()));
        };
        let tx5 = tx2.clone();
        let mut on_result = |r: &str| {
            let _ = tx5.send(Ev::ToolResult(r.to_string()));
        };
        let res = a.run(&prompt, &mut on_delta, &mut on_tool, &mut on_result, &mut ask);
        let _ = tx2.send(Ev::Done(res, a.messages.clone(), a.usage));
    });
}

const COMMANDS: &[&str] = &[
    "/help", "/model", "/models", "/connect", "/key", "/mode", "/cwd", "/theme", "/sessions",
    "/allow", "/compact", "/update", "/rules", "/stats", "/diff", "/doctor", "/save", "/share",
    "/undo", "/retry", "/init", "/clear", "/exit",
];

/// Copy text with whichever clipboard tool exists (pbcopy / wl-copy / xclip / clip).
fn copy_to_clipboard(text: &str) -> Option<String> {
    let candidates: Vec<(&str, Vec<&str>)> = if cfg!(target_os = "macos") {
        vec![("pbcopy", vec![])]
    } else if cfg!(target_os = "windows") {
        vec![("clip", vec![])]
    } else {
        vec![("wl-copy", vec![]), ("xclip", vec!["-selection", "clipboard"]), ("xsel", vec!["-ib"])]
    };
    for (cmd, args) in candidates {
        use std::io::Write;
        if let Ok(mut child) = std::process::Command::new(cmd)
            .args(&args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            if child.wait().map(|s| s.success()).unwrap_or(false) {
                return Some(cmd.to_string());
            }
        }
    }
    None
}

fn palette_items() -> Vec<(String, String)> {
    vec![
        ("/help".into(), "Show the command list".into()),
        ("/model <name>".into(), "Switch model".into()),
        ("/models".into(), "List models from the endpoint".into()),
        ("/connect".into(), "Pick a provider and set its key".into()),
        ("/key <key>".into(), "Set the API key for the current provider".into()),
        ("/mode <mode>".into(), "code | architect | ask | debug".into()),
        ("/cwd [dir]".into(), "Change working directory".into()),
        ("/theme".into(), "Choose a colour theme".into()),
        ("/sessions".into(), "Load a saved session".into()),
        ("/allow [all|ask|deny]".into(), "Permission policy".into()),
        ("/compact".into(), "Summarize the chat".into()),
        ("/update".into(), "Check for a newer pine".into()),
        ("/rules".into(), "Show .pinerules".into()),
        ("/stats".into(), "Session info".into()),
        ("/clear".into(), "Clear chat history".into()),
        ("/exit".into(), "Quit".into()),
    ]
}

#[derive(PartialEq)]
enum SlashOutcome {
    Continue,
    Quit,
    Run(String),
}

fn handle_dialog_key(
    agent: &mut Agent,
    ui: &mut Ui,
    code: KeyCode,
    mods: KeyModifiers,
    session_id: &mut String,
) -> bool {
    let (kind, idx) = match &ui.dlg {
        Some(d) => (d.kind, d.idx),
        None => return false,
    };

    // Ctrl+F pins a model, Ctrl+O toggles the free-only filter
    if kind == DlgKind::Models && mods.contains(KeyModifiers::CONTROL) {
        match code {
            KeyCode::Char('o') => {
                if let Some(d) = ui.dlg.as_mut() {
                    d.free_only = !d.free_only;
                    d.idx = 0;
                }
                return false;
            }
            KeyCode::Char('f') => {
                let picked = ui.dlg.as_ref().and_then(|d| d.visible().get(d.idx).cloned());
                if let Some((id, _)) = picked {
                    if let Some(pos) = agent.cfg.pinned.iter().position(|p| p == &id) {
                        agent.cfg.pinned.remove(pos);
                        ui.push(Kind::Info, &format!("Unpinned {id}"));
                    } else {
                        agent.cfg.pinned.push(id.clone());
                        ui.push(Kind::Info, &format!("Pinned {id}"));
                    }
                    config::save(&agent.cfg);
                }
                return false;
            }
            _ => {}
        }
    }

    // sessions: Del deletes, Ctrl+R renames
    if kind == DlgKind::Sessions && mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('r') {
        let picked = ui.dlg.as_ref().and_then(|d| d.visible().get(d.idx).cloned());
        if let Some((id, _)) = picked {
            if let Some(mut s) = sessions::load(&id) {
                ui.prompt = Some(("New title: ".into(), s.title.clone(), Box::new(move |name| {
                    if !name.trim().is_empty() {
                        s.title = name.trim().to_string();
                        sessions::save(&s);
                    }
                })));
                ui.dlg = None;
            }
        }
        return false;
    }
    if kind == DlgKind::Sessions && (code == KeyCode::Delete || (mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('d'))) {
        let picked = ui.dlg.as_ref().and_then(|d| d.visible().get(d.idx).cloned());
        if let Some((id, _)) = picked {
            sessions::delete(&id);
            let list = sessions::list();
            ui.dlg = Some(Dlg::new(DlgKind::Sessions, "Sessions",
                list.iter().map(|s| (s.id.clone(), format!("{} · {} turns", s.title, s.turns))).collect()));
            ui.push(Kind::Info, "Deleted session.");
        }
        return false;
    }

    match code {
        KeyCode::Esc => ui.dlg = None,
        KeyCode::Up => {
            if let Some(d) = ui.dlg.as_mut() {
                d.idx = d.idx.saturating_sub(1);
            }
        }
        KeyCode::Down => {
            if let Some(d) = ui.dlg.as_mut() {
                let n = d.visible().len();
                d.idx = (d.idx + 1).min(n.saturating_sub(1));
            }
        }
        KeyCode::Backspace => {
            if let Some(d) = ui.dlg.as_mut() {
                d.query.pop();
                d.idx = 0;
            }
        }
        KeyCode::Char(c) if !mods.contains(KeyModifiers::CONTROL) => {
            if let Some(d) = ui.dlg.as_mut() {
                d.query.push(c);
                d.idx = 0;
            }
        }
        KeyCode::Enter => {
            let chosen = ui.dlg.as_ref().and_then(|d| d.visible().get(d.idx).cloned());
            ui.dlg = None;
            if let Some((label, _)) = chosen {
                match kind {
                    DlgKind::Palette => {
                        ui.input = label.split_whitespace().next().unwrap_or("").to_string();
                        ui.cursor = ui.input.chars().count();
                    }
                    DlgKind::Connect => {
                        if let Some(p) = PROVIDERS.iter().find(|p| p.name == label) {
                            agent.cfg.base_url = p.base_url.to_string();
                            config::save(&agent.cfg);
                            ui.push(Kind::Info, &format!("Provider: {} — {}", p.name, p.base_url));
                            ui.push(Kind::Info, "Now run: /key <your-api-key>");
                        }
                    }
                    DlgKind::Themes => {
                        for t in theme::THEMES {
                            if t.name == label {
                                ui.theme = *t;
                                agent.cfg.theme = t.name.to_string();
                                config::save(&agent.cfg);
                                ui.push(Kind::Info, &format!("Theme: {}", t.name));
                            }
                        }
                    }
                    DlgKind::Models => {
                        let chosen = label.trim_start_matches("★ ").to_string();
                        agent.cfg.model = chosen.clone();
                        config::save(&agent.cfg);
                        ui.model = chosen.clone();
                        ui.push(Kind::Info, &format!("Model: {chosen}"));
                    }
                    DlgKind::Sessions => {
                        if let Some(s) = sessions::load(&label) {
                            *session_id = s.id.clone();
                            agent.messages = s.messages.clone();
                            ui.items.clear();
                            for m in &s.messages {
                                let role = m["role"].as_str().unwrap_or("");
                                let text = m["content"].as_str().unwrap_or("");
                                if role == "user" && !text.is_empty() {
                                    ui.push(Kind::User, text);
                                } else if role == "assistant" && !text.trim().is_empty() {
                                    ui.push(Kind::Assistant, text);
                                }
                            }
                            ui.push(Kind::Info, &format!("Loaded session: {}", s.title));
                        }
                    }
                }
            }
        }
        _ => {}
    }
    false
}

fn run_slash(agent: &mut Agent, text: &str, ui: &mut Ui, session_id: &mut String) -> SlashOutcome {
    let rest = &text[1..];
    let (cmd, arg) = match rest.split_once(' ') {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    match cmd {
        "exit" | "quit" => return SlashOutcome::Quit,
        "help" => {
            for l in [
                "Commands: /help /model /models /connect /key /mode /cwd /theme /sessions /allow /compact /update /rules /stats /clear /exit",
                "Keys: Enter send · Ctrl+C quit · Ctrl+T details · PgUp/PgDn scroll · Ctrl+P palette",
            ] {
                ui.push(Kind::Info, l);
            }
        }
        "clear" => {
            agent.clear();
            ui.items.clear();
            *session_id = sessions::new_id();
            ui.push(Kind::Info, "Chat cleared.");
        }
        "rules" => {
            let p = agent.cwd.join(".pinerules");
            match std::fs::read_to_string(&p) {
                Ok(s) => {
                    for l in s.lines() {
                        ui.push(Kind::Info, l);
                    }
                }
                Err(_) => ui.push(Kind::Info, "No .pinerules file in this project."),
            }
        }
        "mode" => {
            if arg.is_empty() {
                ui.push(Kind::Info, &format!("Modes: code, architect, ask, debug (current: {})", agent.mode));
            } else if agent.set_mode(arg) {
                ui.push(Kind::Info, &format!("Mode: {arg}"));
            } else {
                ui.push(Kind::Info, "Unknown mode — use code, architect, ask or debug");
            }
        }
        "cwd" => {
            if arg.is_empty() {
                ui.push(Kind::Info, &format!("cwd: {}", agent.cwd.display()));
            } else {
                let next = agent.cwd.join(arg);
                match next.canonicalize() {
                    Ok(p) if p.is_dir() => {
                        agent.cwd = p;
                        agent.clear();
                        ui.push(Kind::Info, &format!("cwd: {}", agent.cwd.display()));
                    }
                    _ => ui.push(Kind::Info, "No such directory"),
                }
            }
        }
        "models" => match api::list_models(&agent.cfg) {
            Ok(list) => {
                let mut items: Vec<(String, String)> = Vec::new();
                for pinned in agent.cfg.pinned.iter() {
                    let hint = list.iter().find(|(id, _)| id == pinned).map(|(_, p)| p.clone()).unwrap_or_default();
                    items.push((format!("★ {pinned}"), hint));
                }
                for (id, p) in list {
                    if !agent.cfg.pinned.contains(&id) {
                        items.push((id, p));
                    }
                }
                ui.dlg = Some(Dlg::new(DlgKind::Models, "Select a model", items));
            }
            Err(e) => ui.push(Kind::Error, &format!("error: {e}")),
        },
        "model" => {
            if arg.is_empty() {
                ui.push(Kind::Info, &format!("Model: {}", agent.cfg.model));
            } else {
                agent.cfg.model = arg.to_string();
                config::save(&agent.cfg);
                ui.model = agent.cfg.model.clone();
                ui.push(Kind::Info, &format!("Model: {}", agent.cfg.model));
            }
        }
        "connect" => {
            let mut items: Vec<(String, String)> = Vec::new();
            for p in PROVIDERS {
                let hint = if p.base_url == agent.cfg.base_url { "current".to_string() } else { p.base_url.to_string() };
                items.push((p.name.to_string(), hint));
            }
            ui.dlg = Some(Dlg::new(DlgKind::Connect, "Connect a provider", items));
        }
        "key" => {
            if arg.is_empty() {
                ui.push(Kind::Info, "Usage: /key <api-key>");
            } else {
                agent.cfg.api_key = arg.to_string();
                config::save(&agent.cfg);
                ui.push(Kind::Info, "API key saved.");
            }
        }
        "theme" => {
            let items: Vec<(String, String)> = theme::THEMES
                .iter()
                .map(|t| (t.name.to_string(), if t.name == agent.cfg.theme { "current".into() } else { String::new() }))
                .collect();
            ui.dlg = Some(Dlg::new(DlgKind::Themes, "Themes", items));
        }
        "sessions" => {
            let list = sessions::list();
            let items: Vec<(String, String)> = list
                .iter()
                .map(|s| (s.id.clone(), format!("{} · {} turns", s.title, s.turns)))
                .collect();
            if items.is_empty() {
                ui.push(Kind::Info, "No saved sessions yet.");
            } else {
                ui.dlg = Some(Dlg::new(DlgKind::Sessions, "Sessions", items));
            }
        }
        "allow" => {
            match arg {
                "all" => {
                    agent.cfg.permissions.edit = "allow".into();
                    agent.cfg.permissions.bash = "allow".into();
                }
                "ask" | "deny" => {
                    agent.cfg.permissions.edit = arg.to_string();
                    agent.cfg.permissions.bash = arg.to_string();
                }
                "edit" => { agent.cfg.permissions.cycle("edit"); }
                "bash" => { agent.cfg.permissions.cycle("bash"); }
                "" => {}
                _ => {
                    ui.push(Kind::Info, "Use /allow all | ask | deny | edit | bash");
                    return SlashOutcome::Continue;
                }
            }
            config::save(&agent.cfg);
            ui.push(
                Kind::Info,
                &format!("edits: {} · shell: {}", agent.cfg.permissions.edit, agent.cfg.permissions.bash),
            );
        }
        "compact" => {
            let convo: String = agent
                .messages
                .iter()
                .skip(1)
                .filter_map(|m| {
                    let role = m["role"].as_str()?;
                    let content = m["content"].as_str().unwrap_or("");
                    if content.is_empty() {
                        None
                    } else {
                        Some(format!("{role}: {content}"))
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let tail: String = convo.chars().rev().take(60000).collect::<Vec<_>>().into_iter().rev().collect();
            let req = json!([
                {"role": "system", "content": "You compress coding-agent conversations into short notes."},
                {"role": "user", "content": format!("Summarize this conversation into concise notes: the goal, decisions, files touched, and open next steps. Under 200 words.\n\n{tail}")}
            ]);
            match api::chat_stream(&agent.cfg, &req, &json!([]), &mut |_| {}) {
                Ok(r) => {
                    let sys = agent.messages.first().cloned().unwrap_or(json!({"role":"system","content":""}));
                    agent.messages = vec![sys, json!({"role":"user","content": format!("Summary of the conversation so far:\n{}", r.content)})];
                    ui.push(Kind::Info, "Compacted the conversation into a summary.");
                }
                Err(e) => ui.push(Kind::Error, &format!("compact failed: {e}")),
            }
        }
        "update" => {
            match check_update() {
                Ok(Some(latest)) => {
                    ui.push(Kind::Info, &format!("newer version available: {latest}"));
                    ui.push(Kind::Info, "Run: git pull  (from the repo) or npm i -g pine-agent@latest");
                }
                Ok(None) => ui.push(Kind::Info, "Already up to date."),
                Err(e) => ui.push(Kind::Error, &format!("update check failed: {e}")),
            }
        }
        "save" => {
            let name = if arg.is_empty() { "pine-transcript.md".to_string() } else { arg.to_string() };
            let path = agent.cwd.join(&name);
            let mut body = String::from("# pine transcript\n\n");
            for m in agent.messages.iter().skip(1) {
                let role = m["role"].as_str().unwrap_or("");
                if let Some(content) = m["content"].as_str() {
                    if !content.trim().is_empty() {
                        body.push_str(&format!("## {role}\n\n{content}\n\n"));
                    }
                }
            }
            match std::fs::write(&path, body) {
                Ok(_) => ui.push(Kind::Info, &format!("Saved {}", path.display())),
                Err(e) => ui.push(Kind::Error, &format!("save failed: {e}")),
            }
        }
        "undo" => {
            let dir = crate::tools::backup_dir();
            let mut restored = 0usize;
            fn walk(from: &std::path::Path, to: &std::path::Path, restored: &mut usize) {
                let entries = match std::fs::read_dir(from) {
                    Ok(e) => e,
                    Err(_) => return,
                };
                for e in entries.filter_map(|e| e.ok()) {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, &to.join(e.file_name()), restored);
                    } else {
                        let dst = to.join(e.file_name());
                        if let Some(parent) = dst.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if std::fs::copy(&p, &dst).is_ok() {
                            *restored += 1;
                        }
                    }
                }
            }
            walk(&dir, &agent.cwd, &mut restored);
            if restored == 0 {
                ui.push(Kind::Info, "Nothing to undo.");
            } else {
                ui.push(Kind::Info, &format!("Restored {restored} file(s) from the last change."));
            }
        }
        "retry" => {
            if ui.last_prompt.is_empty() {
                ui.push(Kind::Info, "Nothing to retry yet.");
            } else {
                return SlashOutcome::Run(ui.last_prompt.clone());
            }
        }
        "init" => {
            let p = agent.cwd.join(".pinerules");
            if p.exists() {
                ui.push(Kind::Info, ".pinerules already exists — delete it first to regenerate.");
            } else {
                return SlashOutcome::Run("Write a concise .pinerules for this project: how to build, test and lint, the code style, and anything a new contributor must know. Use write_file on .pinerules. Keep it a dozen lines max, no preamble.".into());
            }
        }
        "diff" => {
            let out = std::process::Command::new("git")
                .args(["--no-pager", "diff"])
                .current_dir(&agent.cwd)
                .output();
            match out {
                Ok(o) if o.status.success() => {
                    let text = String::from_utf8_lossy(&o.stdout).to_string();
                    if text.trim().is_empty() {
                        ui.push(Kind::Info, "No changes in this session.");
                    } else {
                        for line in text.lines().take(200) {
                            let colored = if line.starts_with('+') && !line.starts_with("+++") {
                                format!("{}{}\x1b[0m", "\x1b[38;5;114m", line)
                            } else if line.starts_with('-') && !line.starts_with("---") {
                                format!("{}{}\x1b[0m", "\x1b[38;5;203m", line)
                            } else if line.starts_with("@@") {
                                format!("{}{}\x1b[0m", "\x1b[38;5;111m", line)
                            } else {
                                line.to_string()
                            };
                            ui.items.push(Item { kind: Kind::Info, text: colored, extra: String::new() });
                        }
                    }
                }
                _ => ui.push(Kind::Info, "No changes in this session."),
            }
        }
        "share" => {
            let name = if arg.is_empty() { "pine-session.json".to_string() } else { arg.to_string() };
            let path = agent.cwd.join(name);
            let payload = serde_json::json!({
                "id": session_id,
                "title": sessions::title_of(&agent.messages),
                "updatedAt": sessions::now_secs(),
                "model": agent.cfg.model,
                "messages": agent.messages,
            });
            match std::fs::write(&path, serde_json::to_string_pretty(&payload).unwrap_or_default()) {
                Ok(_) => ui.push(Kind::Info, &format!("Shared session → {}", path.display())),
                Err(e) => ui.push(Kind::Error, &format!("share failed: {e}")),
            }
        }
        "mcp" => {
            let path = crate::mcp::config_path();
            if !path.exists() {
                ui.push(Kind::Info, &format!("No MCP servers configured ({}).", path.display()));
                ui.push(Kind::Info, "Add them to ~/.pine/mcp.json: { \"mcpServers\": { \"files\": { \"command\": \"npx\", \"args\": [\"-y\", \"@modelcontextprotocol/server-filesystem\", \"/tmp\"] } } }");
            } else {
                let mgr = crate::mcp::McpManager::load();
                for e in &mgr.errors {
                    ui.push(Kind::Error, &format!("{} — {}", e.0, e.1));
                }
                if mgr.servers.is_empty() && mgr.errors.is_empty() {
                    ui.push(Kind::Info, "No MCP servers configured.");
                }
                for srv in &mgr.servers {
                    ui.push(Kind::Info, &format!("{} — {} tool(s)", srv.name, srv.tools.len()));
                    for (t, desc, _) in &srv.tools {
                        ui.push(Kind::Info, &format!("    · {} — {}", t, desc));
                    }
                }
            }
        }
        "doctor" => {
            for l in [
                format!("pine     {}", crate::VERSION),
                format!("platform {} / {}", std::env::consts::OS, std::env::consts::ARCH),
                format!("model    {}", agent.cfg.model),
                format!("baseUrl  {}", agent.cfg.base_url),
                format!("apiKey   {}", if agent.cfg.api_key.is_empty() { "none" } else { "set" }),
                format!("theme    {}", agent.cfg.theme),
                format!("edits    {}", agent.cfg.permissions.edit),
                format!("shell    {}", agent.cfg.permissions.bash),
                format!("sessions {}", sessions::list().len()),
                format!("cwd      {}", agent.cwd.display()),
                format!("mcp.json {}", crate::mcp::config_path().display()),
            ] {
                ui.push(Kind::Info, &l);
            }
        }
        "stats" => {
            for l in [
                format!("model    {}", agent.cfg.model),
                format!("mode     {}", agent.mode),
                format!("cwd      {}", agent.cwd.display()),
                format!("messages {}", agent.messages.len()),
                format!("baseUrl  {}", agent.cfg.base_url),
                format!("edits    {}", agent.cfg.permissions.edit),
                format!("shell    {}", agent.cfg.permissions.bash),
            ] {
                ui.push(Kind::Info, &l);
            }
        }
        other => {
            let custom = load_custom_command(&agent.cwd, other);
            match custom {
                Some(body) => {
                    let args = arg.to_string();
                    let prompt = body.replace("$ARGUMENTS", &args);
                    return SlashOutcome::Run(prompt);
                }
                None => ui.push(Kind::Info, &format!("Unknown command: /{other} — try /help")),
            }
        }
    }
    SlashOutcome::Continue
}

/// Markdown prompt templates from .pine/commands/<name>.md (project, then home).
fn load_custom_command(cwd: &std::path::Path, name: &str) -> Option<String> {
    let mut dirs = vec![cwd.join(".pine").join("commands")];
    dirs.push(crate::config::pine_dir().join("commands"));
    for d in dirs {
        for ext in ["md", "txt"] {
            if let Ok(text) = std::fs::read_to_string(d.join(format!("{name}.{ext}"))) {
                if !text.trim().is_empty() {
                    return Some(text.trim().to_string());
                }
            }
        }
    }
    None
}

fn check_update() -> Result<Option<String>, String> {
    let resp = ureq::get("https://raw.githubusercontent.com/SirYehuda/pine/main/package.json")
        .call()
        .map_err(|e| e.to_string())?;
    let v: Value = resp.into_json().map_err(|e| e.to_string())?;
    let latest = v["version"].as_str().unwrap_or("").to_string();
    if latest.is_empty() {
        return Ok(None);
    }
    if latest != crate::VERSION {
        Ok(Some(latest))
    } else {
        Ok(None)
    }
}
