use std::fmt;
use std::io;
use std::ops::Range;
use std::path::PathBuf;

use crate::abbr::{ExpansionError, KeyError, Scope};
use crate::zsh;

/// Every failure a user can cause. Each maps to exit code 1 and a stable `code()` for `--json`.
#[derive(Debug)]
pub enum Error {
    NoConfigPath,
    NoZshrcPath,
    NoHistoryPath,
    Io {
        path: PathBuf,
        source: io::Error,
    },
    ConfigSyntax {
        path: PathBuf,
        at: Option<Snippet>,
        message: String,
    },
    ConfigInvalid {
        path: PathBuf,
        at: Snippet,
        message: String,
        hint: Option<String>,
    },
    ConfigUnsupported {
        path: PathBuf,
        message: String,
    },
    /// `path` is in the Nix store, or `target`, where writing it would go, is.
    ConfigInStore {
        path: PathBuf,
        target: PathBuf,
    },
    InvalidKey {
        input: String,
        error: KeyError,
    },
    InvalidExpansion {
        input: String,
        error: ExpansionError,
    },
    /// `config` is the file that holds the existing abbreviations.
    Conflict {
        config: PathBuf,
        conflicts: Vec<Conflict>,
    },
    ImportSyntax {
        line: usize,
        message: String,
    },
}

/// A key that already exists in a scope with a different expansion.
#[derive(Debug)]
pub struct Conflict {
    pub scope: Scope,
    pub key: String,
    pub existing: String,
    pub requested: String,
    /// Where the config file defines the existing key.
    pub at: Option<Snippet>,
}

/// The line of a file an error points at: the 1-based line and column, in characters, where the
/// span starts, how many terminal columns it covers on that line, and the line's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub line: usize,
    pub column: usize,
    pub width: usize,
    pub text: String,
}

impl Snippet {
    /// The snippet for the byte range `span` of `src`. A span that runs past its first line is
    /// cut at the end of that line.
    pub fn new(src: &str, span: Range<usize>) -> Snippet {
        let start = src.floor_char_boundary(span.start);
        let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
        let line_end = src[start..].find('\n').map_or(src.len(), |i| start + i);
        let end = src.floor_char_boundary(span.end.clamp(start, line_end));
        Snippet {
            line: src[..start].matches('\n').count() + 1,
            column: src[line_start..start].chars().count() + 1,
            width: crate::ui::width(&src[start..end]).max(1),
            text: src[line_start..line_end].trim_end_matches('\r').to_owned(),
        }
    }
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::NoConfigPath => "no_config_path",
            Error::NoZshrcPath => "no_zshrc_path",
            Error::NoHistoryPath => "no_history_path",
            Error::Io { .. } => "io",
            Error::ConfigSyntax { .. } => "config_syntax",
            Error::ConfigInvalid { .. } => "config_invalid",
            Error::ConfigUnsupported { .. } => "config_unsupported",
            Error::ConfigInStore { .. } => "config_in_store",
            Error::InvalidKey { .. } => "invalid_key",
            Error::InvalidExpansion { .. } => "invalid_expansion",
            Error::Conflict { .. } => "conflict",
            Error::ImportSyntax { .. } => "import_syntax",
        }
    }

    /// The file the error is about. A conflict has none: the request is at fault, not the file.
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Error::Io { path, .. }
            | Error::ConfigSyntax { path, .. }
            | Error::ConfigInvalid { path, .. }
            | Error::ConfigUnsupported { path, .. }
            | Error::ConfigInStore { path, .. } => Some(path),
            _ => None,
        }
    }

    /// Where in `path()` the error is.
    pub fn snippet(&self) -> Option<&Snippet> {
        match self {
            Error::ConfigSyntax { at, .. } => at.as_ref(),
            Error::ConfigInvalid { at, .. } => Some(at),
            _ => None,
        }
    }

    pub fn line(&self) -> Option<usize> {
        match self {
            Error::ImportSyntax { line, .. } => Some(*line),
            _ => self.snippet().map(|at| at.line),
        }
    }

    pub fn conflicts(&self) -> &[Conflict] {
        match self {
            Error::Conflict { conflicts, .. } => conflicts,
            _ => &[],
        }
    }

    /// The message without the path and line prefix.
    pub fn message(&self) -> String {
        match self {
            Error::NoConfigPath => {
                "cannot locate the config file: set ABX_CONFIG, XDG_CONFIG_HOME or HOME".to_owned()
            }
            Error::NoZshrcPath => "cannot locate .zshrc: set ZDOTDIR or HOME".to_owned(),
            Error::NoHistoryPath => {
                "cannot locate the history file: pass it, as in `abx suggest \"$HISTFILE\"`".to_owned()
            }
            Error::Io { source, .. } => source.to_string(),
            Error::ConfigSyntax { message, .. }
            | Error::ConfigInvalid { message, .. }
            | Error::ConfigUnsupported { message, .. }
            | Error::ImportSyntax { message, .. } => message.clone(),
            Error::ConfigInStore { path, target } if path == target => {
                "the file is in the Nix store, so abx cannot edit it".to_owned()
            }
            Error::ConfigInStore { target, .. } => {
                format!("the file links into the Nix store, to {}, so abx cannot edit it", target.display())
            }
            Error::InvalidKey { error, .. } => error.to_string(),
            Error::InvalidExpansion { error, .. } => error.to_string(),
            Error::Conflict { conflicts, .. } => {
                let keys: Vec<String> =
                    conflicts.iter().map(|c| format!("{} ({})", c.key, c.scope.as_str())).collect();
                format!(
                    "already defined with a different expansion: {}; pass --force to replace",
                    keys.join(", ")
                )
            }
        }
    }

    /// The concrete next step, when there is one beyond the message.
    pub fn hint(&self) -> Option<String> {
        match self {
            Error::ConfigInvalid { hint, .. } => hint.clone(),
            Error::ConfigUnsupported { .. } => Some(
                "edit the abbr array by hand, or rewrite each entry as an [[abbr]] table so that abx can edit it"
                    .to_owned(),
            ),
            Error::ConfigInStore { .. } => Some(
                "home-manager links it from programs.abx.settings or programs.abx.configFile: change it there, or set configFile to config.lib.file.mkOutOfStoreSymlink with a file outside the store, which abx edits"
                    .to_owned(),
            ),
            Error::InvalidKey { input, error } => error.hint(input),
            Error::InvalidExpansion { input, error } => error.hint(input),
            Error::Conflict { conflicts, .. } => match conflicts.as_slice() {
                [c] => {
                    let global = if c.scope == Scope::Global { " --global" } else { "" };
                    Some(format!(
                        "pass --force to replace it, or remove it first with `abx rm{global} {}`",
                        zsh::word(&c.key)
                    ))
                }
                _ => Some("pass --force to replace them".to_owned()),
            },
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = self.path() {
            write!(f, "{}:", path.display())?;
            if let Some(at) = self.snippet() {
                write!(f, "{}:{}:", at.line, at.column)?;
            }
            f.write_str(" ")?;
        } else if let Some(line) = self.line() {
            write!(f, "line {line}: ")?;
        }
        f.write_str(&self.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippet_counts_columns_and_stays_on_one_line() {
        let src = "a = 1\nkey = \"日本 x\"\nb = 2\n";
        let start = src.find('"').unwrap();
        let at = Snippet::new(src, start..src.len());
        assert_eq!(at, Snippet { line: 2, column: 7, width: 8, text: "key = \"日本 x\"".to_owned() });
        let eof = Snippet::new(src, src.len()..src.len());
        assert_eq!((eof.line, eof.column, eof.width, eof.text.as_str()), (4, 1, 1, ""));
    }
}
