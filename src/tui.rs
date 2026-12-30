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
    Note(String),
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
    Text,
    Settings,
}

struct Dlg {
    kind: DlgKind,
    title: String,
    items: Vec<(String, String)>,
    idx: usize,
    query: String,
    free_only: bool,
    text: Vec<String>,
    scroll: usize,
}

/// A palette group header is stored as a label starting with "== ".
fn is_header(label: &str) -> bool {
    label.starts_with("== ")
}

impl Dlg {
    fn new(kind: DlgKind, title: &str, items: Vec<(String, String)>) -> Self {
        Dlg {
            kind,
            title: title.to_string(),
            items,
            idx: 0,
            query: String::new(),
            free_only: false,
            text: Vec::new(),
            scroll: 0,
        }
    }

    /// Items after applying the typed query (and the free-only toggle for models).
    fn visible(&self) -> Vec<(String, String)> {
        let q = self.query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|(label, hint)| {
                if is_header(label) {
                    return q.is_empty();
                }
                if self.kind == DlgKind::Models
                    && self.free_only
                    && !(label.to_lowercase().contains("free")
                        || hint.to_lowercase().contains("free"))
                {
                    return false;
                }
                q.is_empty() || format!("{label} {hint}").to_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    /// Move the selection, skipping group headers.
    fn step(&mut self, delta: isize) {
        let vis = self.visible();
        if vis.is_empty() {
            return;
        }
        let mut i = self.idx as isize;
        for _ in 0..vis.len() {
            i += delta;
            if i < 0 || i >= vis.len() as isize {
                i = i.clamp(0, vis.len() as isize - 1);
                break;
            }
            if !is_header(&vis[i as usize].0) {
                break;
            }
        }
        self.idx = i.clamp(0, vis.len() as isize - 1) as usize;
    }
}

enum PromptAction {
    RenameSession(String),
    BaseUrl,
    Fallbacks,
    Formatter,
    Cwd,
}

struct Prompt {
    question: String,
    value: String,
    action: PromptAction,
}

const HINTS: &str =
    " /help · Ctrl+P palette · Ctrl+T details · PgUp/PgDn scroll · Enter send · Ctrl+C quit";

fn c_dim(x: &str) -> String {
    format!("\x1b[2m{x}\x1b[0m")
}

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
            // very long words (URLs, paths) are split so they never overrun the pane
            let chunks: Vec<String> = if word.chars().count() > w {
                word.chars().collect::<Vec<_>>().chunks(w.max(1)).map(|c| c.iter().collect()).collect()
            } else {
                vec![word.to_string()]
            };
            for chunk in chunks {
                if line.is_empty() {
                    line = chunk;
                } else if line.chars().count() + 1 + chunk.chars().count() <= w {
                    line.push(' ');
                    line.push_str(&chunk);
                } else {
                    out.push(std::mem::take(&mut line));
                    line = chunk;
                }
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
    mode: String,
    last_prompt: String,
    usage: (u64, u64),
    completion: Option<Vec<String>>,
    completion_idx: usize,
    prompt: Option<Prompt>,
    chord: bool,
    last_frame: Option<u64>,
    sessions_cache: Vec<String>,
    sessions_at: std::time::Instant,
    current_session: String,
}

impl Ui {
    fn new(theme_name: &str, model: &str, mode: &str) -> Self {
        Ui {
            items: Vec::new(),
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
            mode: mode.to_string(),
            last_prompt: String::new(),
            usage: (0, 0),
            completion: None,
            completion_idx: 0,
            prompt: None,
            chord: false,
            last_frame: None,
            sessions_cache: Vec::new(),
            sessions_at: std::time::Instant::now() - std::time::Duration::from_secs(10),
            current_session: String::new(),
        }
    }

    /// Session titles for the sidebar, refreshed at most every 2 seconds.
    fn session_titles(&mut self) -> Vec<String> {
        if self.sessions_at.elapsed() > std::time::Duration::from_secs(2) {
            self.sessions_cache = sessions::list().into_iter().map(|s| s.title).collect();
            self.sessions_at = std::time::Instant::now();
        }
        self.sessions_cache.clone()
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
                let mut hits: Vec<String> = files
                    .into_iter()
                    .filter(|f| f.starts_with(frag) && f != frag)
                    .collect();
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
        let Some(items) = self.completion.take() else {
            return;
        };
        let Some(pick) = items.get(self.completion_idx).cloned() else {
            return;
        };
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
                            out.push(format!(
                                "{:width$}\x1b[2m{}\x1b[0m",
                                "",
                                clip(l, body_w),
                                width = LABEL + 3
                            ));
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

    fn emit(&mut self, out: &str) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        out.hash(&mut h);
        let hash = h.finish();
        if self.last_frame == Some(hash) {
            return;
        }
        self.last_frame = Some(hash);
        let mut stdout = stdout();
        let _ = stdout.write_all(out.as_bytes());
        let _ = stdout.flush();
    }

    fn draw(&mut self, term_w: usize, term_h: usize) {
        let w = term_w.max(24);
        let h = term_h.max(8);
        let sb = if w >= 76 { 26 } else { 0 };
        let mw = if sb > 0 { w - sb - 1 } else { w };

        // ---- sidebar: session list -------------------------------------------
        let mut side: Vec<String> = vec![String::new(); h];
        if sb > 0 {
            side[0] = format!(" {} {} ", "❋", if self.busy { "working…" } else { "pine" });
            side[1] = format!(" v{}", crate::VERSION);
            let titles = self.session_titles();
            for (i, title) in titles.iter().take(h.saturating_sub(6)).enumerate() {
                let shown: String = title.chars().take(sb.saturating_sub(3)).collect();
                let mark = if !self.current_session.is_empty() && title == &self.current_session { "▸" } else { " " };
                side[i + 3] = format!(" {mark}{shown}");
            }
            side[h - 2] = "  + New session".into();
            side[h - 1] = format!("  {} sessions", titles.len());
        }

        // ---- main pane -------------------------------------------------------
        let mut main: Vec<String> = vec![String::new(); h];
        let state = if self.busy { "working…" } else { "ready" };
        let usage = if self.usage.0 + self.usage.1 > 0 {
            format!(" · {}↑ {}↓", self.usage.0, self.usage.1)
        } else {
            String::new()
        };
        let right = format!("{}{} · {} ", self.model, usage, state);
        let left = format!(" {} ", self.mode);
        let gap = mw.saturating_sub(vlen(&left) + vlen(&right)).max(1);
        main[0] = format!(
            "\x1b[7m{}",
            fit(&format!("{left}{}{right}", " ".repeat(gap)), mw)
        );

        let body = self.body_lines(mw);
        let transcript_h = h.saturating_sub(5).max(1);
        let max_scroll = body.len().saturating_sub(transcript_h);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
        let end = body.len().saturating_sub(self.scroll);
        let start = end.saturating_sub(transcript_h);
        let view: Vec<String> = body[start..end].to_vec();

        if body.is_empty() {
            // home: block logo + hint, centred
            let logo = ["█▀█ █ █▄░█ █▀▀", "█▀▀ █ █░▀█ ██▄"];
            let top = (transcript_h / 2).saturating_sub(2);
            for (i, line) in logo.iter().enumerate() {
                let pad = (mw.saturating_sub(vlen(line))) / 2;
                main[1 + top + i] = format!("{}{line}", " ".repeat(pad));
            }
            let hint = "type a task, or /help for commands";
            let pad = (mw.saturating_sub(hint.len())) / 2;
            main[1 + top + 3] = format!("{}{}", " ".repeat(pad), c_dim(hint));
            // little promo for my own MCP server
            for (i, tip) in [
                "hey — can you try my MCP?",
                "claude mcp add pine -- npx -y pine-mcp",
                "github.com/SirYehuda/pine-mcp",
            ]
            .iter()
            .enumerate()
            {
                let pad = (mw.saturating_sub(vlen(tip))) / 2;
                main[1 + top + 5 + i] = format!("{}{}", " ".repeat(pad), c_dim(tip));
            }
            // “button”: press d on an empty line to download and wire it up
            let button = "[ d — download pine-mcp for me ]";
            let pad = (mw.saturating_sub(vlen(button))) / 2;
            main[1 + top + 9] = format!("{}{}", " ".repeat(pad), self.theme.accent_code() + button + "\x1b[0m");
        } else {
            for (i, line) in view.iter().enumerate() {
                main[1 + i] = fit(line, mw);
            }
        }

        // input box
        let y_in = h - 3;
        let inner = mw.saturating_sub(4);
        let shown_src: String = match &self.prompt {
            Some(p) => p.value.clone(),
            None => self.input.clone(),
        };
        let shown = if shown_src.chars().count() > inner {
            shown_src
                .chars()
                .skip(shown_src.chars().count() - inner)
                .collect::<String>()
        } else {
            shown_src
        };
        let filled = format!(
            "{}{}",
            shown,
            " ".repeat(inner.saturating_sub(vlen(&shown)))
        );
        main[y_in - 1] = format!(
            "\x1b[2m{}\x1b[0m",
            fit(&format!("╭{}╮", "─".repeat(mw.saturating_sub(2))), mw)
        );
        main[y_in] = format!(
            "\x1b[2m│\x1b[0m{} › \x1b[0m{}\x1b[2m│\x1b[0m",
            self.theme.accent_code(),
            filled
        );
        main[y_in + 1] = format!(
            "\x1b[2m{}\x1b[0m",
            fit(&format!("╰{}╯", "─".repeat(mw.saturating_sub(2))), mw)
        );

        // footer
        let foot = if let Some(p) = &self.prompt {
            format!(" {}", p.question)
        } else if let Some((q, _)) = &self.pending_ask {
            format!(" {q} [y/N]")
        } else if !self.status.is_empty() {
            format!(" {}", self.status)
        } else if let Some(d) = &self.dlg {
            let extra = if d.kind == DlgKind::Models {
                format!(
                    "{}{}",
                    if d.free_only { " · free only" } else { "" },
                    if d.query.is_empty() {
                        String::new()
                    } else {
                        format!(" · ‘{}’", d.query)
                    }
                )
            } else if d.query.is_empty() {
                String::new()
            } else {
                format!(" · ‘{}’", d.query)
            };
            format!(" {}{} — ↑↓ · enter · esc", d.title, extra)
        } else {
            HINTS.to_string()
        };
        main[h - 1] = if self.pending_ask.is_some() || self.prompt.is_some() {
            format!("{}{}\x1b[0m", self.theme.warn_code(), fit(&foot, mw))
        } else {
            format!("\x1b[2m{}\x1b[0m", fit(&foot, mw))
        };

        // ---- dialog overlay (floating box inside the main pane) --------------
        if let Some(d) = &self.dlg {
            if d.kind == DlgKind::Text {
                let max_rows = h.saturating_sub(4).max(3);
                let s0 = d.scroll.min(d.text.len().saturating_sub(max_rows));
                for i in 0..max_rows.min(d.text.len().saturating_sub(s0)) {
                    main[1 + i] = fit(&d.text[s0 + i], mw);
                }
                main[0] = format!("\x1b[7m{}\x1b[0m", fit(&format!(" {} ", d.title), mw));
            } else {
                let items = d.visible();
                let max = items.len().min(h.saturating_sub(8).max(3));
                let bw = mw.saturating_sub(4).min(60).max(24);
                let bx = (mw - bw) / 2;
                let bh = max + 3;
                let by = (h.saturating_sub(bh)) / 2;
                let s0 = d.idx.saturating_sub(1).min(items.len().saturating_sub(max));
                let mut rows: Vec<String> = Vec::new();
                let head = if d.query.is_empty() {
                    d.title.clone()
                } else {
                    d.query.clone()
                };
                let inner = bw - 2;
                let leftpart = format!(" {} ", head);
                let gap = inner.saturating_sub(vlen(&leftpart) + 4).max(1);
                rows.push(format!(
                    " {}{}\x1b[2mesc \x1b[0m",
                    leftpart,
                    " ".repeat(gap)
                ));
                for i in 0..max {
                    let idx = s0 + i;
                    if idx >= items.len() {
                        break;
                    }
                    let (label, hint) = &items[idx];
                    if is_header(label) {
                        rows.push(format!(
                            "\x1b[2m{}\x1b[0m",
                            fit(&format!(" {}", label.trim_start_matches("== ")), bw - 2)
                        ));
                        continue;
                    }
                    let text = format!(
                        " {}{} {}",
                        if idx == d.idx { "▸ " } else { "  " },
                        label,
                        hint
                    );
                    let line = if idx == d.idx {
                        format!("\x1b[7m{}\x1b[0m", fit(&text, bw - 2))
                    } else {
                        format!("\x1b[2m{}\x1b[0m", fit(&text, bw - 2))
                    };
                    rows.push(line);
                }
                while rows.len() < max + 1 {
                    rows.push(" ".repeat(bw - 2));
                }
                // border + rows
                let top = format!("╭{}╮", "─".repeat(bw - 2));
                let bottom = format!("╰{}╯", "─".repeat(bw - 2));
                let put = |main: &mut Vec<String>, y: usize, s: &str| {
                    if y < main.len() {
                        main[y] = format!(
                            "{}{}{}",
                            " ".repeat(bx),
                            s,
                            " ".repeat(mw.saturating_sub(bx + bw))
                        );
                    }
                };
                put(&mut main, by, &format!("\x1b[2m{top}\x1b[0m"));
                for (i, r) in rows.iter().take(bh - 2).enumerate() {
                    put(
                        &mut main,
                        by + 1 + i,
                        &format!("\x1b[2m│\x1b[0m{r}\x1b[2m│\x1b[0m"),
                    );
                }
                put(&mut main, by + bh - 1, &format!("\x1b[2m{bottom}\x1b[0m"));
            }
        }

        // completion popup above the input box
        if let Some(items) = &self.completion {
            let max = items.len().min(6);
            let s0 = self
                .completion_idx
                .saturating_sub(2)
                .min(items.len().saturating_sub(max));
            for i in 0..max {
                let idx = s0 + i;
                if idx >= items.len() {
                    break;
                }
                let text = format!(
                    "  {} {}",
                    if idx == self.completion_idx {
                        "▸"
                    } else {
                        " "
                    },
                    items[idx]
                );
                let line = if idx == self.completion_idx {
                    format!("\x1b[7m{}\x1b[0m", fit(&text, mw))
                } else {
                    format!("\x1b[2m{}\x1b[0m", fit(&text, mw))
                };
                let y = y_in.saturating_sub(2 + max - i);
                if y > 1 {
                    main[y] = line;
                }
            }
        }

        // ---- bottom status bar ------------------------------------------------
        let mcp = crate::mcp::configured_count();
        let left_status = if mcp > 0 {
            format!(" ● {} MCP  /mcp", mcp)
        } else {
            " ● 0 MCP  /mcp".to_string()
        };
        let right_status = format!("v{} ", crate::VERSION);
        let gap = mw
            .saturating_sub(vlen(&left_status) + vlen(&right_status))
            .max(1);
        let bar = format!(
            "\x1b[2m{}{}{}\x1b[0m",
            left_status,
            " ".repeat(gap),
            right_status
        );

        // ---- compose and emit -------------------------------------------------
        let mut out = String::new();
        out.push_str("\x1b[0m");
        out.push_str(&self.theme.fg_code());
        for row in 0..h {
            let left = if sb > 0 {
                format!(
                    "\x1b[{};1H\x1b[2m{}\x1b[0m{}\x1b[2m│\x1b[0m{}",
                    row + 1,
                    fit(&side[row], sb),
                    self.theme.fg_code(),
                    fit(&main[row], mw)
                )
            } else {
                format!("\x1b[{};1H{}", row + 1, fit(&main[row], mw))
            };
            out.push_str(&left);
        }
        let cx = 3 + match &self.prompt {
            Some(p) => p.value.chars().count().min(mw.saturating_sub(4)),
            None => self.cursor.min(mw.saturating_sub(4)),
        };
        let cx = cx + sb + if sb > 0 { 1 } else { 0 };
        out.push_str(&format!("\x1b[{};{}H\x1b[?25h", h - 2, cx));
        // status bar as the last line
        out.push_str(&format!("\x1b[{};1H{}\x1b[0m", h, fit(&bar, w)));
        self.emit(&out);
    }
}

pub fn run(agent: &mut Agent) -> std::io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(
        stdout(),
        terminal::EnterAlternateScreen,
        cursor::Hide,
        crossterm::event::EnableMouseCapture
    )?;
    let mut ui = Ui::new(&agent.cfg.theme, &agent.cfg.model, &agent.mode);
    let (tx, rx) = channel::<Ev>();
    let mut session_id = sessions::new_id();

    'outer: loop {
        let (w, h) = terminal::size().unwrap_or((80, 24));
        ui.draw(w as usize, h as usize);

        if event::poll(Duration::from_millis(50))? {
            let ev = event::read()?;
            if let Event::Mouse(m) = &ev {
                match m.kind {
                    crossterm::event::MouseEventKind::ScrollUp => ui.scroll = (ui.scroll + 3).min(500),
                    crossterm::event::MouseEventKind::ScrollDown => ui.scroll = ui.scroll.saturating_sub(3),
                    _ => {}
                }
                continue;
            }
            if let Event::Key(KeyEvent {
                code, modifiers, ..
            }) = ev
            {
                // approval prompt takes priority
                if let Some((_, respond)) = ui.pending_ask.take() {
                    let yes = matches!(code, KeyCode::Char('y') | KeyCode::Char('Y'));
                    let _ = respond.send(yes);
                    continue;
                }
                if ui.prompt.is_some() {
                    match code {
                        KeyCode::Esc => ui.prompt = None,
                        KeyCode::Enter => {
                            let p = ui.prompt.take().unwrap();
                            apply_prompt(agent, &mut ui, p);
                        }
                        KeyCode::Backspace => {
                            if let Some(p) = ui.prompt.as_mut() {
                                p.value.pop();
                            }
                        }
                        KeyCode::Char('u') if modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Some(p) = ui.prompt.as_mut() {
                                p.value.clear();
                            }
                        }
                        KeyCode::Char(c) if !modifiers.contains(KeyModifiers::CONTROL) => {
                            if let Some(p) = ui.prompt.as_mut() {
                                p.value.push(c);
                            }
                        }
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
                            } else if ui.busy {
                                crate::api::request_abort();
                                ui.status = "aborting…".into();
                            } else {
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
                            ui.dlg = Some(Dlg::new(
                                DlgKind::Palette,
                                "Search commands".into(),
                                palette_items(),
                            ))
                        }
                        KeyCode::Char('u') => {
                            ui.input.clear();
                            ui.cursor = 0;
                        }
                        KeyCode::Char('x') => {
                            ui.chord = true;
                        }
                        _ => {}
                    }
                } else {
                    if ui.chord {
                        ui.chord = false;
                        match code {
                            KeyCode::Char('l') => {
                                let _ = run_slash(agent, "/sessions", &mut ui, &mut session_id);
                            }
                            KeyCode::Char('m') => {
                                let _ = run_slash(agent, "/models", &mut ui, &mut session_id);
                            }
                            KeyCode::Char('s') => open_settings(agent, &mut ui),
                            KeyCode::Char('t') => {
                                let _ = run_slash(agent, "/theme", &mut ui, &mut session_id);
                            }
                            KeyCode::Char('a') => {
                                let _ = run_slash(agent, "/allow all", &mut ui, &mut session_id);
                            }
                            _ => {}
                        }
                        continue;
                    }
                    if ui.input.is_empty()
                        && !ui.busy
                        && code == KeyCode::Char('d')
                        && ui.items.is_empty()
                    {
                        install_pine_mcp(&ui, &tx);
                        continue;
                    }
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
                                ui.completion_idx =
                                    (ui.completion_idx + 1).min(items.len().saturating_sub(1));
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
                Ev::Note(n) => ui.push(Kind::Info, &n),
                Ev::Ask(question, respond) => {
                    ui.pending_ask = Some((question, respond));
                }
                Ev::Done(res, msgs, usage) => {
                    ui.busy = false;
                    agent.messages = msgs;
                    ui.usage = usage;
                    match res {
                        Err(e) if e == "aborted" => {
                            ui.push(Kind::Info, "Request aborted.");
                        }
                        Ok(_) => {
                            let s = Session {
                                id: session_id.clone(),
                                title: sessions::title_of(&agent.messages),
                                updated_at: sessions::now_secs(),
                                model: agent.cfg.model.clone(),
                                turns: agent
                                    .messages
                                    .iter()
                                    .filter(|m| m["role"] == "user")
                                    .count(),
                                messages: agent.messages.clone(),
                            };
                            ui.current_session = s.title.clone();
                            sessions::save(&s);
                        }
                        Err(e) => ui.push(Kind::Error, &e),
                    }
                }
            }
        }
    }

    execute!(
        stdout(),
        crossterm::event::DisableMouseCapture,
        cursor::Show,
        terminal::LeaveAlternateScreen
    )?;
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

/// Button action: install pine-mcp with npm and register it in ~/.pine/mcp.json.
fn install_pine_mcp(ui: &Ui, tx: &Sender<Ev>) {
    let tx = tx.clone();
    ui_dummy(ui);
    std::thread::spawn(move || {
        use std::process::Command;
        let _ = tx.send(Ev::Note("Downloading pine-mcp…".into()));

        // already registered?
        let cfg_path = crate::config::pine_dir().join("mcp.json");
        let mut cfg: serde_json::Value = std::fs::read_to_string(&cfg_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| serde_json::json!({ "mcpServers": {} }));
        if cfg.get("mcpServers").is_none() {
            cfg["mcpServers"] = serde_json::json!({});
        }
        let already = cfg["mcpServers"].get("pine").is_some();

        let out = Command::new("npm")
            .args(["install", "-g", "pine-mcp"])
            .output();
        let npm_ok = out.as_ref().map(|o| o.status.success()).unwrap_or(false);

        cfg["mcpServers"]["pine"] = serde_json::json!({
            "command": "npx",
            "args": ["-y", "pine-mcp"]
        });
        let _ = std::fs::create_dir_all(crate::config::pine_dir());
        let _ = std::fs::write(&cfg_path, serde_json::to_string_pretty(&cfg).unwrap_or_default());

        let msg = if npm_ok {
            format!("pine-mcp installed and added to {} — it is ready on the next start (/mcp lists it).", cfg_path.display())
        } else if already {
            format!("pine-mcp was already in {} (npm install failed — npx will fetch it on first use).", cfg_path.display())
        } else {
            format!("added pine-mcp to {}; npm install failed, so npx will fetch it on first use.", cfg_path.display())
        };
        let _ = tx.send(Ev::Note(msg));
    });
}

fn ui_dummy(_ui: &Ui) {}

fn start_run(agent: &Agent, ui: &mut Ui, tx: &Sender<Ev>, text: &str) {
    crate::api::clear_abort();
    ui.last_prompt = text.to_string();
    let (expanded, attached) = expand_mentions(&agent.cwd, text);
    let shown = if attached.is_empty() {
        text.to_string()
    } else {
        format!(
            "{text}  (+{} file{})",
            attached.len(),
            if attached.len() > 1 { "s" } else { "" }
        )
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
        let res = a.run(
            &prompt,
            &mut on_delta,
            &mut on_tool,
            &mut on_result,
            &mut ask,
        );
        let _ = tx2.send(Ev::Done(res, a.messages.clone(), a.usage));
    });
}

const COMMANDS: &[&str] = &[
    "/help",
    "/model",
    "/models",
    "/connect",
    "/key",
    "/mode",
    "/cwd",
    "/theme",
    "/sessions",
    "/allow",
    "/compact",
    "/update",
    "/rules",
    "/stats",
    "/diff",
    "/doctor",
    "/save",
    "/share",
    "/undo",
    "/retry",
    "/init",
    "/clear",
    "/exit",
    // Claude Code–style commands
    "/add-dir",
    "/agents",
    "/bug",
    "/config",
    "/context",
    "/cost",
    "/export",
    "/hooks",
    "/login",
    "/logout",
    "/mcp",
    "/memory",
    "/output-style",
    "/permissions",
    "/pr-comments",
    "/release-notes",
    "/reset",
    "/resume",
    "/review",
    "/rewind",
    "/status",
    "/statusline",
    "/terminal-setup",
    "/todos",
    "/usage",
    "/vim",
    // opencode-style commands
    "/new",
    "/details",
    "/editor",
    "/abort",
    "/redo",
    "/themes",
];

/// Copy text with whichever clipboard tool exists (pbcopy / wl-copy / xclip / clip).
fn copy_to_clipboard(text: &str) -> Option<String> {
    let candidates: Vec<(&str, Vec<&str>)> = if cfg!(target_os = "macos") {
        vec![("pbcopy", vec![])]
    } else if cfg!(target_os = "windows") {
        vec![("clip", vec![])]
    } else {
        vec![
            ("wl-copy", vec![]),
            ("xclip", vec!["-selection", "clipboard"]),
            ("xsel", vec!["-ib"]),
        ]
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
        ("== Suggested".into(), String::new()),
        ("Switch session".into(), "ctrl+x l".into()),
        ("Switch model".into(), "ctrl+x m".into()),
        ("Open settings".into(), "ctrl+x s".into()),
        ("== Session".into(), String::new()),
        ("New session".into(), "".into()),
        ("Clear chat".into(), "".into()),
        ("Save transcript".into(), "/save".into()),
        ("Share session".into(), "/share".into()),
        ("Undo last change".into(), "/undo".into()),
        ("Retry last request".into(), "/retry".into()),
        ("Compact history".into(), "/compact".into()),
        ("Exit pine".into(), "/exit".into()),
        ("== Project".into(), String::new()),
        ("Connect a provider".into(), "/connect".into()),
        ("Write .pinerules".into(), "/init".into()),
        ("Show .pinerules".into(), "/rules".into()),
        ("Change directory".into(), "/cwd".into()),
        ("== VCS".into(), String::new()),
        ("Open diff viewer".into(), "/diff".into()),
        ("== System".into(), String::new()),
        ("Themes".into(), "/theme".into()),
        ("Usage statistics".into(), "/stats".into()),
        ("Plugins / MCP".into(), "/mcp".into()),
        ("Doctor".into(), "/doctor".into()),
        ("Help".into(), "/help".into()),
        ("== Model tasks".into(), String::new()),
        ("List models".into(), "/models".into()),
        ("Set API key".into(), "/key".into()),
        ("Permission policy".into(), "/allow".into()),
    ]
}

/// Palette labels -> the slash command they run (None for built-in page actions).
fn palette_slash(label: &str) -> Option<&'static str> {
    Some(match label {
        "Switch session" => "/sessions",
        "Switch model" => "/models",
        "Clear chat" => "/clear",
        "Save transcript" => "/save",
        "Share session" => "/share",
        "Undo last change" => "/undo",
        "Retry last request" => "/retry",
        "Compact history" => "/compact",
        "Exit pine" => "/exit",
        "Connect a provider" => "/connect",
        "Write .pinerules" => "/init",
        "Show .pinerules" => "/rules",
        "Change directory" => "/cwd",
        "Open diff viewer" => "/diff",
        "Themes" => "/theme",
        "Usage statistics" => "/stats",
        "Plugins / MCP" => "/mcp",
        "Doctor" => "/doctor",
        "Help" => "/help",
        "List models" => "/models",
        "Set API key" => "/key",
        "Permission policy" => "/allow",
        _ => return None,
    })
}

#[derive(PartialEq)]
enum SlashOutcome {
    Continue,
    Quit,
    Run(String),
}

fn apply_prompt(agent: &mut Agent, ui: &mut Ui, p: Prompt) {
    let value = p.value.trim().to_string();
    match p.action {
        PromptAction::RenameSession(id) => {
            if value.is_empty() {
                return;
            }
            if let Some(mut s) = sessions::load(&id) {
                s.title = value.clone();
                sessions::save(&s);
                ui.push(Kind::Info, &format!("Renamed to: {value}"));
            }
        }
        PromptAction::BaseUrl => {
            if !value.is_empty() {
                agent.cfg.base_url = value.trim_end_matches('/').to_string();
                config::save(&agent.cfg);
                ui.push(Kind::Info, &format!("Base URL: {}", agent.cfg.base_url));
            }
            open_settings(agent, ui);
        }
        PromptAction::Fallbacks => {
            agent.cfg.fallbacks = value
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            config::save(&agent.cfg);
            open_settings(agent, ui);
        }
        PromptAction::Formatter => {
            agent.cfg.format_command = value.clone();
            config::save(&agent.cfg);
            open_settings(agent, ui);
        }
        PromptAction::Cwd => {
            if let Ok(dir) = std::fs::canonicalize(&value) {
                if dir.is_dir() {
                    agent.cwd = dir;
                    agent.clear();
                    ui.push(Kind::Info, &format!("cwd: {}", agent.cwd.display()));
                }
            }
            open_settings(agent, ui);
        }
    }
}

/// Dialog actions that need the agent thread only queue the text into the input box.
fn start_run_placeholder(ui: &mut Ui, prompt: &str) {
    ui.input = format!("/{}", prompt.trim_start_matches('/'));
    ui.cursor = ui.input.chars().count();
}

fn open_text(ui: &mut Ui, title: &str, lines: Vec<String>) {
    let mut d = Dlg::new(DlgKind::Text, title, Vec::new());
    d.text = lines;
    ui.dlg = Some(d);
}

fn open_settings(agent: &Agent, ui: &mut Ui) {
    let fb = if agent.cfg.fallbacks.is_empty() {
        "(none)".to_string()
    } else {
        agent.cfg.fallbacks.join(", ")
    };
    let fmt = if agent.cfg.format_command.is_empty() {
        "(none)".to_string()
    } else {
        agent.cfg.format_command.clone()
    };
    let items = vec![
        ("Model".to_string(), agent.cfg.model.clone()),
        ("Mode".to_string(), agent.mode.clone()),
        (
            "Edits permission".to_string(),
            agent.cfg.permissions.edit.clone(),
        ),
        (
            "Shell permission".to_string(),
            agent.cfg.permissions.bash.clone(),
        ),
        ("Theme".to_string(), agent.cfg.theme.clone()),
        ("Base URL".to_string(), agent.cfg.base_url.clone()),
        ("Fallbacks".to_string(), fb),
        ("Formatter".to_string(), fmt),
        (
            "Working directory".to_string(),
            agent.cwd.display().to_string(),
        ),
    ];
    ui.dlg = Some(Dlg::new(DlgKind::Settings, "Settings", items));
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
                let picked = ui
                    .dlg
                    .as_ref()
                    .and_then(|d| d.visible().get(d.idx).cloned());
                if let Some((id, _)) = picked {
                    let id = id.trim_start_matches("★ ").to_string();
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
    if kind == DlgKind::Sessions
        && mods.contains(KeyModifiers::CONTROL)
        && code == KeyCode::Char('r')
    {
        let picked = ui
            .dlg
            .as_ref()
            .and_then(|d| d.visible().get(d.idx).cloned());
        if let Some((id, _)) = picked {
            if let Some(mut s) = sessions::load(&id) {
                ui.prompt = Some(Prompt {
                    question: "New title: ".into(),
                    value: s.title.clone(),
                    action: PromptAction::RenameSession(id.clone()),
                });
                ui.dlg = None;
            }
        }
        return false;
    }
    if kind == DlgKind::Sessions
        && (code == KeyCode::Delete
            || (mods.contains(KeyModifiers::CONTROL) && code == KeyCode::Char('d')))
    {
        let picked = ui
            .dlg
            .as_ref()
            .and_then(|d| d.visible().get(d.idx).cloned());
        if let Some((id, _)) = picked {
            sessions::delete(&id);
            let list = sessions::list();
            ui.dlg = Some(Dlg::new(
                DlgKind::Sessions,
                "Sessions",
                list.iter()
                    .map(|s| (s.id.clone(), format!("{} · {} turns", s.title, s.turns)))
                    .collect(),
            ));
            ui.push(Kind::Info, "Deleted session.");
        }
        return false;
    }

    if kind == DlgKind::Text {
        match code {
            KeyCode::Esc => ui.dlg = None,
            KeyCode::Up => {
                if let Some(d) = ui.dlg.as_mut() {
                    d.scroll = d.scroll.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if let Some(d) = ui.dlg.as_mut() {
                    d.scroll += 1;
                }
            }
            KeyCode::PageUp => {
                if let Some(d) = ui.dlg.as_mut() {
                    d.scroll = d.scroll.saturating_sub(10);
                }
            }
            KeyCode::PageDown => {
                if let Some(d) = ui.dlg.as_mut() {
                    d.scroll += 10;
                }
            }
            _ => {}
        }
        return false;
    }
    match code {
        KeyCode::Esc => ui.dlg = None,
        KeyCode::Up => {
            if let Some(d) = ui.dlg.as_mut() {
                d.step(-1);
            }
        }
        KeyCode::Down => {
            if let Some(d) = ui.dlg.as_mut() {
                d.step(1);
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
            let chosen = ui
                .dlg
                .as_ref()
                .and_then(|d| d.visible().get(d.idx).cloned());
            ui.dlg = None;
            if let Some((label, _)) = chosen.filter(|(l, _)| !is_header(l)) {
                match kind {
                    DlgKind::Palette => {
                        if label == "Open settings" {
                            open_settings(agent, ui);
                        } else if label == "New session" {
                            agent.clear();
                            ui.items.clear();
                            *session_id = sessions::new_id();
                            ui.push(Kind::Info, "New session.");
                        } else if let Some(cmd) = palette_slash(&label) {
                            match run_slash(agent, cmd, ui, session_id) {
                                SlashOutcome::Quit => return true,
                                SlashOutcome::Run(p) => start_run_placeholder(ui, &p),
                                SlashOutcome::Continue => {}
                            }
                        }
                    }
                    DlgKind::Settings => match label.as_str() {
                        "Model" => {
                            let _ = run_slash(agent, "/models", ui, session_id);
                        }
                        "Mode" => {
                            let modes = ["code", "architect", "ask", "debug"];
                            let cur = modes.iter().position(|m| *m == agent.mode).unwrap_or(0);
                            let next = modes[(cur + 1) % modes.len()];
                            agent.set_mode(next);
                            ui.push(Kind::Info, &format!("Mode: {next}"));
                            open_settings(agent, ui);
                        }
                        "Edits permission" | "Shell permission" => {
                            let cat = if label.starts_with("Edits") {
                                "edit"
                            } else {
                                "bash"
                            };
                            let v = agent.cfg.permissions.cycle(cat);
                            config::save(&agent.cfg);
                            ui.push(Kind::Info, &format!("{label}: {v}"));
                            open_settings(agent, ui);
                        }
                        "Theme" => {
                            let _ = run_slash(agent, "/theme", ui, session_id);
                        }
                        "Base URL" => {
                            let cur = agent.cfg.base_url.clone();
                            ui.prompt = Some(Prompt {
                                question: "Base URL: ".into(),
                                value: cur,
                                action: PromptAction::BaseUrl,
                            });
                        }
                        "Fallbacks" => {
                            let cur = agent.cfg.fallbacks.join(", ");
                            ui.prompt = Some(Prompt {
                                question: "Fallback models (comma separated): ".into(),
                                value: cur,
                                action: PromptAction::Fallbacks,
                            });
                        }
                        "Formatter" => {
                            let cur = agent.cfg.format_command.clone();
                            ui.prompt = Some(Prompt {
                                question: "Format command ({file} placeholder): ".into(),
                                value: cur,
                                action: PromptAction::Formatter,
                            });
                        }
                        "Working directory" => {
                            let cur = agent.cwd.display().to_string();
                            ui.prompt = Some(Prompt {
                                question: "Working directory: ".into(),
                                value: cur,
                                action: PromptAction::Cwd,
                            });
                        }
                        _ => {}
                    },
                    DlgKind::Connect => {
                        if let Some(p) = PROVIDERS.iter().find(|p| p.name == label) {
                            agent.cfg.base_url = p.base_url.to_string();
                            config::save(&agent.cfg);
                            ui.push(
                                Kind::Info,
                                &format!("Provider: {} — {}", p.name, p.base_url),
                            );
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
                        let mut recent = agent.cfg.recent.clone();
                        recent.retain(|m| m != &chosen);
                        recent.insert(0, chosen.clone());
                        recent.truncate(6);
                        agent.cfg.recent = recent;
                        config::save(&agent.cfg);
                        ui.model = chosen.clone();
                        ui.push(Kind::Info, &format!("Model: {chosen}"));
                    }
                    DlgKind::Text => {}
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
                            ui.current_session = s.title.clone();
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
    let (raw_cmd, arg) = match rest.split_once(' ') {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    // Claude Code style aliases
    let cmd = match raw_cmd {
        "resume" => "sessions",
        "export" => "save",
        "rewind" => "undo",
        "login" => "connect",
        "memory" => "rules",
        "output-style" => "theme",
        "permissions" => "allow",
        "usage" | "status" | "statusline" => "stats",
        "reset" => "clear",
        "add-dir" => "cwd",
        "agents" => "mode",
        "themes" => "theme",
        "new" => "clear",
        other => other,
    };
    match cmd {
        "exit" | "quit" => return SlashOutcome::Quit,
        "help" => {
            let mut lines: Vec<String> = vec!["  Commands".into()];
            for c in COMMANDS {
                lines.push(format!("    {c}"));
            }
            lines.push(String::new());
            lines.push("  Keys".into());
            lines.push("    Ctrl+P            command palette".into());
            lines.push("    Ctrl+X L / M / S  sessions · models · settings".into());
            lines.push("    Ctrl+T            expand tool details".into());
            lines.push("    Tab               accept a completion".into());
            lines.push("    ↑ ↓               scroll · history once you type".into());
            lines.push("    PgUp PgDn         scroll 10 lines".into());
            lines.push("    Ctrl+Y            copy the last answer".into());
            lines.push("    Ctrl+C            clear · cancel · quit".into());
            lines.push("    Esc               close a page · jump to the bottom".into());
            open_text(ui, "Help", lines);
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
                ui.push(
                    Kind::Info,
                    &format!(
                        "Modes: code, architect, ask, debug (current: {})",
                        agent.mode
                    ),
                );
            } else if agent.set_mode(arg) {
                ui.mode = arg.to_string();
                ui.push(Kind::Info, &format!("Mode: {arg}"));
            } else {
                ui.push(
                    Kind::Info,
                    "Unknown mode — use code, architect, ask or debug",
                );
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
                let mut seen: Vec<String> = Vec::new();
                agent.cfg.pinned = agent
                    .cfg
                    .pinned
                    .iter()
                    .map(|p| p.trim_start_matches("★ ").to_string())
                    .filter(|p| {
                        let fresh = !seen.contains(p);
                        seen.push(p.clone());
                        fresh
                    })
                    .collect();
                if !agent.cfg.pinned.is_empty() {
                    items.push(("== Pinned".into(), String::new()));
                }
                for pinned in agent.cfg.pinned.iter() {
                    let hint = list
                        .iter()
                        .find(|(id, _)| id == pinned)
                        .map(|(_, p)| p.clone())
                        .unwrap_or_default();
                    items.push((format!("★ {pinned}"), hint));
                }
                let recent: Vec<String> = agent
                    .cfg
                    .recent
                    .iter()
                    .filter(|m| !agent.cfg.pinned.contains(m))
                    .cloned()
                    .collect();
                if !recent.is_empty() {
                    items.push(("== Recent".into(), String::new()));
                    for m in recent {
                        let hint = list
                            .iter()
                            .find(|(id, _)| id == &m)
                            .map(|(_, p)| p.clone())
                            .unwrap_or_default();
                        items.push((m, hint));
                    }
                }
                items.push(("== All models".into(), String::new()));
                for (id, p) in list {
                    if !agent.cfg.pinned.contains(&id) && !agent.cfg.recent.contains(&id) {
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
                let hint = if p.base_url == agent.cfg.base_url {
                    "current".to_string()
                } else {
                    p.base_url.to_string()
                };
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
                .map(|t| {
                    (
                        t.name.to_string(),
                        if t.name == agent.cfg.theme {
                            "current".into()
                        } else {
                            String::new()
                        },
                    )
                })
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
                "edit" => {
                    agent.cfg.permissions.cycle("edit");
                }
                "bash" => {
                    agent.cfg.permissions.cycle("bash");
                }
                "" => {}
                _ => {
                    ui.push(Kind::Info, "Use /allow all | ask | deny | edit | bash");
                    return SlashOutcome::Continue;
                }
            }
            config::save(&agent.cfg);
            ui.push(
                Kind::Info,
                &format!(
                    "edits: {} · shell: {}",
                    agent.cfg.permissions.edit, agent.cfg.permissions.bash
                ),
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
            let tail: String = convo
                .chars()
                .rev()
                .take(60000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let req = json!([
                {"role": "system", "content": "You compress coding-agent conversations into short notes."},
                {"role": "user", "content": format!("Summarize this conversation into concise notes: the goal, decisions, files touched, and open next steps. Under 200 words.\n\n{tail}")}
            ]);
            match api::chat_stream(&agent.cfg, &req, &json!([]), &mut |_| {}) {
                Ok(r) => {
                    let sys = agent
                        .messages
                        .first()
                        .cloned()
                        .unwrap_or(json!({"role":"system","content":""}));
                    agent.messages = vec![
                        sys,
                        json!({"role":"user","content": format!("Summary of the conversation so far:\n{}", r.content)}),
                    ];
                    ui.push(Kind::Info, "Compacted the conversation into a summary.");
                }
                Err(e) => ui.push(Kind::Error, &format!("compact failed: {e}")),
            }
        }
        "update" => match check_update() {
            Ok(Some(latest)) => {
                ui.push(Kind::Info, &format!("newer version available: {latest}"));
                ui.push(
                    Kind::Info,
                    "Run: git pull  (from the repo) or npm i -g pine-agent@latest",
                );
            }
            Ok(None) => ui.push(Kind::Info, "Already up to date."),
            Err(e) => ui.push(Kind::Error, &format!("update check failed: {e}")),
        },
        "save" => {
            let name = if arg.is_empty() {
                "pine-transcript.md".to_string()
            } else {
                arg.to_string()
            };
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
                ui.push(
                    Kind::Info,
                    &format!("Restored {restored} file(s) from the last change."),
                );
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
                ui.push(
                    Kind::Info,
                    ".pinerules already exists — delete it first to regenerate.",
                );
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
                            ui.items.push(Item {
                                kind: Kind::Info,
                                text: colored,
                                extra: String::new(),
                            });
                        }
                    }
                }
                _ => ui.push(Kind::Info, "No changes in this session."),
            }
        }
        "share" => {
            let name = if arg.is_empty() {
                "pine-session.json".to_string()
            } else {
                arg.to_string()
            };
            let path = agent.cwd.join(name);
            let payload = serde_json::json!({
                "id": session_id,
                "title": sessions::title_of(&agent.messages),
                "updatedAt": sessions::now_secs(),
                "model": agent.cfg.model,
                "messages": agent.messages,
            });
            match std::fs::write(
                &path,
                serde_json::to_string_pretty(&payload).unwrap_or_default(),
            ) {
                Ok(_) => ui.push(Kind::Info, &format!("Shared session → {}", path.display())),
                Err(e) => ui.push(Kind::Error, &format!("share failed: {e}")),
            }
        }
        "mcp" => {
            let mut page: Vec<String> = Vec::new();
            let path = crate::mcp::config_path();
            if !path.exists() {
                ui.push(
                    Kind::Info,
                    &format!("No MCP servers configured ({}).", path.display()),
                );
                ui.push(Kind::Info, "Add them to ~/.pine/mcp.json: { \"mcpServers\": { \"files\": { \"command\": \"npx\", \"args\": [\"-y\", \"@modelcontextprotocol/server-filesystem\", \"/tmp\"] } } }");
            } else {
                let mgr = crate::mcp::McpManager::load();
                for e in &mgr.errors {
                    page.push(format!("  ✗ {} — {}", e.0, e.1));
                }
                if mgr.servers.is_empty() && mgr.errors.is_empty() {
                    page.push("  No MCP servers configured.".into());
                }
                for srv in &mgr.servers {
                    page.push(format!("  {}  —  {} tool(s)", srv.name, srv.tools.len()));
                    for (t, desc, _) in &srv.tools {
                        page.push(format!("      · {} — {}", t, desc));
                    }
                }
                open_text(ui, "Plugins / MCP", page);
            }
        }
        "doctor" => {
            let lines = vec![
                format!("  pine        {}", crate::VERSION),
                format!(
                    "  platform    {} / {}",
                    std::env::consts::OS,
                    std::env::consts::ARCH
                ),
                format!(
                    "  TERM        {}",
                    std::env::var("TERM").unwrap_or_else(|_| "(unset)".into())
                ),
                format!("  model       {}", agent.cfg.model),
                format!("  baseUrl     {}", agent.cfg.base_url),
                format!(
                    "  apiKey      {}",
                    if agent.cfg.api_key.is_empty() {
                        "none"
                    } else {
                        "set"
                    }
                ),
                format!("  theme       {}", agent.cfg.theme),
                format!("  edits       {}", agent.cfg.permissions.edit),
                format!("  shell       {}", agent.cfg.permissions.bash),
                format!(
                    "  fallbacks   {}",
                    if agent.cfg.fallbacks.is_empty() {
                        "(none)".into()
                    } else {
                        agent.cfg.fallbacks.join(", ")
                    }
                ),
                format!(
                    "  formatter   {}",
                    if agent.cfg.format_command.is_empty() {
                        "(none)".into()
                    } else {
                        agent.cfg.format_command.clone()
                    }
                ),
                format!("  sessions    {}", sessions::list().len()),
                format!("  cwd         {}", agent.cwd.display()),
                format!("  mcp.json    {}", crate::mcp::config_path().display()),
            ];
            open_text(ui, "Doctor", lines);
        }
        "details" => {
            ui.expanded = !ui.expanded;
            ui.push(
                Kind::Info,
                &format!(
                    "tool details: {}",
                    if ui.expanded { "expanded" } else { "collapsed" }
                ),
            );
        }
        "editor" => {
            ui.push(
                Kind::Info,
                "pine edits files with its own tools — no external $EDITOR integration.",
            );
        }
        "abort" => {
            ui.push(Kind::Info, "No request is running.");
        }
        "redo" => {
            ui.push(
                Kind::Info,
                "Redo isn't tracked — pine backs up each edit, /undo restores the last ones.",
            );
        }
        "bug" => {
            ui.push(
                Kind::Info,
                "Report a bug: https://github.com/SirYehuda/pine/issues",
            );
        }
        "logout" => {
            agent.cfg.api_key.clear();
            config::save(&agent.cfg);
            ui.push(Kind::Info, "Logged out — API key cleared.");
        }
        "config" => open_settings(agent, ui),
        "context" => {
            let chars: usize = agent
                .messages
                .iter()
                .filter_map(|m| m["content"].as_str())
                .map(|c| c.len())
                .sum();
            ui.push(Kind::Info, &format!("messages  {}", agent.messages.len()));
            ui.push(Kind::Info, &format!("chars     {chars}"));
            ui.push(
                Kind::Info,
                &format!(
                    "tokens    {} in / {} out (this session)",
                    agent.usage.0, agent.usage.1
                ),
            );
        }
        "cost" => {
            ui.push(Kind::Info, &format!("tokens in   {}", agent.usage.0));
            ui.push(Kind::Info, &format!("tokens out  {}", agent.usage.1));
            ui.push(
                Kind::Info,
                "Your provider bills the account directly — see its dashboard for cost.",
            );
        }
        "hooks" => {
            ui.push(
                Kind::Info,
                &format!(
                    "formatter hook  {}",
                    if agent.cfg.format_command.is_empty() {
                        "(none)".to_string()
                    } else {
                        agent.cfg.format_command.clone()
                    }
                ),
            );
            ui.push(
                Kind::Info,
                "Set it in Settings or with \"formatCommand\" in ~/.pine/config.json",
            );
        }
        "pr-comments" => {
            ui.push(
                Kind::Info,
                "PR comments need the GitHub CLI (gh) — this build doesn't call it.",
            );
        }
        "release-notes" => {
            ui.push(
                Kind::Info,
                &format!(
                    "pine {} — https://github.com/SirYehuda/pine/releases",
                    crate::VERSION
                ),
            );
        }
        "review" => {
            let prompt = "Review the current changes in this repository: run git diff if useful, list bugs, risky code and missing tests, then suggest concrete fixes. Do not modify files.";
            return SlashOutcome::Run(prompt.to_string());
        }
        "terminal-setup" => {
            ui.push(
                Kind::Info,
                "pine works in any xterm-256color terminal, tmux and SSH.",
            );
            ui.push(
                Kind::Info,
                "If arrow keys look wrong, run: export TERM=xterm-256color",
            );
        }
        "todos" => {
            ui.push(Kind::Info, "No task list is open in this session.");
        }
        "vim" => {
            ui.push(
                Kind::Info,
                "vim keybindings are not implemented — pine uses its own editing keys.",
            );
        }
        "stats" => {
            let lines = vec![
                format!("  model      {}", agent.cfg.model),
                format!("  mode       {}", agent.mode),
                format!("  cwd        {}", agent.cwd.display()),
                format!("  baseUrl    {}", agent.cfg.base_url),
                format!("  messages   {}", agent.messages.len()),
                format!(
                    "  turns      {}",
                    agent
                        .messages
                        .iter()
                        .filter(|m| m["role"] == "user")
                        .count()
                ),
                format!("  tokens     {} in / {} out", agent.usage.0, agent.usage.1),
                format!("  edits      {}", agent.cfg.permissions.edit),
                format!("  shell      {}", agent.cfg.permissions.bash),
                format!("  theme      {}", agent.cfg.theme),
                format!("  sessions   {}", sessions::list().len()),
                format!(
                    "  fallbacks  {}",
                    if agent.cfg.fallbacks.is_empty() {
                        "(none)".into()
                    } else {
                        agent.cfg.fallbacks.join(", ")
                    }
                ),
            ];
            open_text(ui, "Usage statistics", lines);
        }
        other => {
            let custom = load_custom_command(&agent.cwd, other);
            match custom {
                Some(body) => {
                    let args = arg.to_string();
                    let prompt = body.replace("$ARGUMENTS", &args);
                    return SlashOutcome::Run(prompt);
                }
                None => ui.push(
                    Kind::Info,
                    &format!("Unknown command: /{other} — try /help"),
                ),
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
