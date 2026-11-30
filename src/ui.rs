//! Human output: color, status marks, and error rendering. `--json` output never passes through
//! here.

use std::fmt::{self, Write as _};
use std::path::Path;

use clap::ValueEnum;
use serde::Serialize;
use unicode_width::UnicodeWidthChar;

use crate::error::{Error, Snippet};

/// `auto` colors a stream that is a terminal while NO_COLOR is unset or empty.
#[derive(Clone, Copy, Default, ValueEnum)]
pub enum ColorChoice {
    #[default]
    Auto,
    Always,
    Never,
}

/// An SGR parameter list, such as `1;31` for bold red.
#[derive(Clone, Copy)]
pub struct Style(&'static str);

pub const BOLD: Style = Style("1");
pub const DIM: Style = Style("2");
pub const ERROR: Style = Style("1;31");
pub const WARN: Style = Style("1;33");
pub const OK: Style = Style("1;32");
pub const HINT: Style = Style("1;36");
pub const KEY: Style = Style("36");
pub const CURSOR: Style = Style("1;35");
pub const GUTTER: Style = Style("1;34");

/// Whether one output stream gets ANSI colors.
#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn new(choice: ColorChoice, terminal: bool) -> Paint {
        Paint(match choice {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => terminal && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()),
        })
    }

    pub fn paint(self, style: Style, text: impl fmt::Display) -> String {
        if self.0 { format!("\x1b[{}m{text}\x1b[0m", style.0) } else { text.to_string() }
    }
}

/// The outcome of one step or check, shown as a mark at the start of its line.
#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Nothing to do, or not checked.
    Skip,
}

impl Status {
    /// `text` after the mark, then each hint on its own indented line.
    pub fn line(self, p: Paint, text: &str, hint: Option<&str>) -> String {
        let (mark, style) = match self {
            Status::Pass => ("✓", OK),
            Status::Warn => ("!", WARN),
            Status::Fail => ("✗", ERROR),
            Status::Skip => ("·", DIM),
        };
        let mut out = format!("{} {text}\n", p.paint(style, mark));
        if let Some(hint) = hint {
            let _ = writeln!(out, "  {}: {hint}", p.paint(HINT, "hint"));
        }
        out
    }
}

/// How many terminal columns `s` takes: two for a wide character such as 日, none for a combining
/// mark.
pub fn width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// `n` and the noun, plural unless `n` is 1.
pub fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

/// An expansion in raw config form, with the cursor marker colored and newlines shown as `\n`.
pub fn raw_expansion(raw: &str, p: Paint) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '%' if chars.next_if_eq(&'%').is_some() => out.push_str("%%"),
            '%' => out.push_str(&p.paint(CURSOR, '%')),
            '\n' => out.push_str(&p.paint(DIM, "\\n")),
            c => out.push(c),
        }
    }
    out
}

/// `error: message`, then the file location with the offending line and a caret under the span
/// when the error has one, then a hint with the fix.
pub fn error(e: &Error, p: Paint) -> String {
    let headline = match (e, e.conflicts()) {
        (Error::InvalidKey { input, error }, _) => format!("{error}: {input:?}"),
        (_, []) if e.path().is_some() => e.message(),
        (_, []) => e.to_string(),
        (_, [c]) => format!("{} is already defined with a different expansion", c.key),
        (_, all) => format!("{} abbreviations are already defined with different expansions", all.len()),
    };
    let mut out = format!("{}: {}\n", p.paint(ERROR, "error"), p.paint(BOLD, headline));
    if let Error::Conflict { config, conflicts } = e {
        for c in conflicts {
            let label = format!("has {:?}, requested {:?}", c.existing, c.requested);
            match &c.at {
                Some(at) => snippet(&mut out, p, config, at, &label),
                None => {
                    let _ = writeln!(out, "  {} ({}): {label}", c.key, c.scope.as_str());
                }
            }
        }
    } else if let Some(path) = e.path() {
        match e.snippet() {
            Some(at) => snippet(&mut out, p, path, at, ""),
            None => {
                let _ = writeln!(out, " {} {}", p.paint(GUTTER, "-->"), path.display());
            }
        }
    }
    if let Some(hint) = e.hint() {
        let _ = writeln!(out, "{}: {hint}", p.paint(HINT, "hint"));
    }
    out
}

/// The rustc layout: `--> path:line:column`, the line, and carets under the span.
fn snippet(out: &mut String, p: Paint, path: &Path, at: &Snippet, label: &str) {
    let number = at.line.to_string();
    let pad = " ".repeat(number.len());
    let bar = p.paint(GUTTER, "|");
    let _ = writeln!(out, "{pad}{} {}:{}:{}", p.paint(GUTTER, "-->"), path.display(), at.line, at.column);
    let _ = writeln!(out, "{pad} {bar}");
    let _ = writeln!(out, "{} {bar} {}", p.paint(GUTTER, &number), at.text);
    // A tab stays a tab so the carets line up under it. A wide character such as 日 takes two
    // spaces.
    let indent: String = at
        .text
        .chars()
        .take(at.column - 1)
        .map(|c| if c == '\t' { "\t".to_owned() } else { " ".repeat(c.width().unwrap_or(0)) })
        .collect();
    let marker = format!("{} {label}", "^".repeat(at.width));
    let _ = writeln!(out, "{pad} {bar} {indent}{}", p.paint(ERROR, marker.trim_end()));
}

/// What `abx` with no arguments prints.
pub fn guide(p: Paint) -> String {
    let steps = [
        ("abx setup", "create a config and show the loader for your .zshrc"),
        ("abx add gs 'git status'", "add an abbreviation"),
        ("abx ls", "list your abbreviations"),
    ];
    let width = steps.iter().map(|(cmd, _)| cmd.len()).max().unwrap_or(0);
    let mut out = String::from(
        "abx expands abbreviations as you type in zsh. Type gs, press Space, and the line reads git status.\n\nGet started:\n",
    );
    for (cmd, what) in steps {
        let _ = writeln!(out, "  {}{:pad$}  {what}", p.paint(BOLD, cmd), "", pad = width - cmd.len());
    }
    let _ = writeln!(
        out,
        "\n{} checks your setup. {} lists every command.",
        p.paint(BOLD, "abx doctor"),
        p.paint(BOLD, "abx --help")
    );
    out
}
