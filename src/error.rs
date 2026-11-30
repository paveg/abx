use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::abbr::{ExpansionError, KeyError, Scope};

/// Every failure a user can cause. Each maps to exit code 1 and a stable `code()` for `--json`.
#[derive(Debug)]
pub enum Error {
    NoConfigPath,
    Io { path: PathBuf, source: io::Error },
    ConfigSyntax { path: PathBuf, line: Option<usize>, message: String },
    ConfigInvalid { path: PathBuf, line: usize, message: String },
    ConfigUnsupported { path: PathBuf, message: String },
    InvalidKey(KeyError),
    InvalidExpansion(ExpansionError),
    Conflict(Vec<Conflict>),
    ImportSyntax { line: usize, message: String },
}

/// A key that already exists in a scope with a different expansion.
#[derive(Debug)]
pub struct Conflict {
    pub scope: Scope,
    pub key: String,
    pub existing: String,
    pub requested: String,
}

impl Error {
    pub fn code(&self) -> &'static str {
        match self {
            Error::NoConfigPath => "no_config_path",
            Error::Io { .. } => "io",
            Error::ConfigSyntax { .. } => "config_syntax",
            Error::ConfigInvalid { .. } => "config_invalid",
            Error::ConfigUnsupported { .. } => "config_unsupported",
            Error::InvalidKey(_) => "invalid_key",
            Error::InvalidExpansion(_) => "invalid_expansion",
            Error::Conflict(_) => "conflict",
            Error::ImportSyntax { .. } => "import_syntax",
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Error::Io { path, .. }
            | Error::ConfigSyntax { path, .. }
            | Error::ConfigInvalid { path, .. }
            | Error::ConfigUnsupported { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn line(&self) -> Option<usize> {
        match self {
            Error::ConfigSyntax { line, .. } => *line,
            Error::ConfigInvalid { line, .. } | Error::ImportSyntax { line, .. } => Some(*line),
            _ => None,
        }
    }

    pub fn conflicts(&self) -> &[Conflict] {
        match self {
            Error::Conflict(c) => c,
            _ => &[],
        }
    }

    /// The message without the path and line prefix.
    pub fn message(&self) -> String {
        match self {
            Error::NoConfigPath => {
                "cannot locate the config file: set ABX_CONFIG, XDG_CONFIG_HOME or HOME".to_owned()
            }
            Error::Io { source, .. } => source.to_string(),
            Error::ConfigSyntax { message, .. }
            | Error::ConfigInvalid { message, .. }
            | Error::ConfigUnsupported { message, .. }
            | Error::ImportSyntax { message, .. } => message.clone(),
            Error::InvalidKey(e) => e.to_string(),
            Error::InvalidExpansion(e) => e.to_string(),
            Error::Conflict(c) => {
                let keys: Vec<String> =
                    c.iter().map(|c| format!("{} ({})", c.key, c.scope.as_str())).collect();
                format!(
                    "already defined with a different expansion: {}; pass --force to replace",
                    keys.join(", ")
                )
            }
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(path) = self.path() {
            write!(f, "{}:", path.display())?;
            if let Some(line) = self.line() {
                write!(f, "{line}:")?;
            }
            f.write_str(" ")?;
        } else if let Some(line) = self.line() {
            write!(f, "line {line}: ")?;
        }
        f.write_str(&self.message())
    }
}

impl From<KeyError> for Error {
    fn from(e: KeyError) -> Self {
        Error::InvalidKey(e)
    }
}

impl From<ExpansionError> for Error {
    fn from(e: ExpansionError) -> Self {
        Error::InvalidExpansion(e)
    }
}
