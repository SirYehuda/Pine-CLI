// Colour themes (256-colour codes, matching the JS build's palette names).

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub fg: u8,
    pub bg: u8,
    pub accent: u8,
    pub assistant: u8,
    pub warn: u8,
    pub err: u8,
}

pub const THEMES: &[Theme] = &[
    Theme {
        name: "default",
        fg: 250,
        bg: 16,
        accent: 51,
        assistant: 141,
        warn: 220,
        err: 196,
    },
    Theme {
        name: "tokyo",
        fg: 250,
        bg: 16,
        accent: 111,
        assistant: 141,
        warn: 179,
        err: 203,
    },
    Theme {
        name: "gruvbox",
        fg: 250,
        bg: 16,
        accent: 109,
        assistant: 175,
        warn: 214,
        err: 167,
    },
    Theme {
        name: "solarized",
        fg: 250,
        bg: 16,
        accent: 37,
        assistant: 104,
        warn: 136,
        err: 166,
    },
    Theme {
        name: "matrix",
        fg: 151,
        bg: 16,
        accent: 115,
        assistant: 157,
        warn: 186,
        err: 209,
    },
    Theme {
        name: "mono",
        fg: 250,
        bg: 16,
        accent: 252,
        assistant: 255,
        warn: 250,
        err: 255,
    },
];

pub fn get(name: &str) -> Theme {
    THEMES
        .iter()
        .find(|t| t.name == name)
        .copied()
        .unwrap_or_else(|| THEMES.iter().find(|t| t.name == "matrix").copied().unwrap())
}

impl Theme {
    pub fn fg_code(&self) -> String {
        format!("\x1b[38;5;{}m\x1b[48;5;{}m", self.fg, self.bg)
    }
    pub fn accent_code(&self) -> String {
        format!("\x1b[38;5;{}m", self.accent)
    }
    pub fn assistant_code(&self) -> String {
        format!("\x1b[38;5;{}m", self.assistant)
    }
    pub fn warn_code(&self) -> String {
        format!("\x1b[38;5;{}m", self.warn)
    }
    pub fn err_code(&self) -> String {
        format!("\x1b[38;5;{}m", self.err)
    }
}
