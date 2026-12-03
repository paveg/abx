//! Domain types. Everything past the config and CLI boundary works with these.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;

/// Characters a key may not contain. Each one either ends a shell word, opens a quote, or
/// escapes the next character, so a key containing it could never be the word before the cursor.
pub const KEY_FORBIDDEN: &[char] = &[';', '|', '&', '(', ')', '<', '>', '\'', '"', '`', '\\'];

/// The word a user types. Non-empty, no whitespace, no control characters, nothing from
/// [`KEY_FORBIDDEN`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    Empty,
    Whitespace,
    Control,
    Forbidden(char),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyError::Empty => f.write_str("key is empty"),
            KeyError::Whitespace => f.write_str("key contains whitespace"),
            KeyError::Control => f.write_str("key contains a control character"),
            KeyError::Forbidden(c) => write!(f, "key contains {c:?}, which zsh treats as syntax"),
        }
    }
}

impl KeyError {
    /// A fix for `raw`, the text that failed: the same text without the characters a key cannot
    /// contain.
    pub fn hint(&self, raw: &str) -> Option<String> {
        let fixed: String = raw.chars().filter(|c| key_char(*c).is_ok()).collect();
        (!fixed.is_empty()).then(|| format!("try {fixed:?} instead"))
    }
}

fn key_char(c: char) -> Result<(), KeyError> {
    if c.is_whitespace() {
        Err(KeyError::Whitespace)
    } else if c.is_control() {
        Err(KeyError::Control)
    } else if KEY_FORBIDDEN.contains(&c) {
        Err(KeyError::Forbidden(c))
    } else {
        Ok(())
    }
}

impl Key {
    pub fn parse(s: &str) -> Result<Key, KeyError> {
        if s.is_empty() {
            return Err(KeyError::Empty);
        }
        s.chars().try_for_each(key_char)?;
        Ok(Key(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Lets maps keyed by `Key` be searched with a plain `&str`. `Key` orders like its string.
impl Borrow<str> for Key {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where an abbreviation expands: only in command position, or anywhere on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Command,
    Global,
}

impl Scope {
    pub fn from_global(global: bool) -> Scope {
        if global { Scope::Global } else { Scope::Command }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Scope::Command => "command",
            Scope::Global => "global",
        }
    }
}

/// The text that replaces a key, with the cursor marker already resolved.
///
/// In raw form (config files and `abx add`), the first lone `%` marks the cursor and `%%` is a
/// literal `%`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    text: String,
    /// Byte offset into `text`, always on a char boundary.
    cursor: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpansionError {
    Nul,
    MultipleCursors,
}

impl fmt::Display for ExpansionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExpansionError::Nul => f.write_str("expansion contains a NUL character"),
            ExpansionError::MultipleCursors => {
                f.write_str("expansion has more than one cursor marker '%'; write '%%' for a literal '%'")
            }
        }
    }
}

impl ExpansionError {
    /// A fix for `raw`, the text that failed. For two cursor markers: the text with every `%`
    /// written as a literal `%%`.
    pub fn hint(&self, raw: &str) -> Option<String> {
        match self {
            ExpansionError::Nul => None,
            ExpansionError::MultipleCursors => {
                let mut literal = String::with_capacity(raw.len() + 4);
                let mut chars = raw.chars().peekable();
                while let Some(c) = chars.next() {
                    if c == '%' {
                        chars.next_if_eq(&'%');
                        literal.push_str("%%");
                    } else {
                        literal.push(c);
                    }
                }
                Some(format!("if every % is a literal percent sign, write {literal:?}"))
            }
        }
    }
}

impl Expansion {
    /// Parse the raw marker syntax.
    pub fn parse(raw: &str) -> Result<Expansion, ExpansionError> {
        if raw.contains('\0') {
            return Err(ExpansionError::Nul);
        }
        let mut text = String::with_capacity(raw.len());
        let mut cursor = None;
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                text.push(c);
            } else if chars.next_if_eq(&'%').is_some() {
                text.push('%');
            } else if cursor.replace(text.len()).is_some() {
                return Err(ExpansionError::MultipleCursors);
            }
        }
        Ok(Expansion { text, cursor })
    }

    /// Take `text` as is, with no cursor marker. Importers use this for text whose `%` is literal.
    pub fn literal(text: &str) -> Result<Expansion, ExpansionError> {
        if text.contains('\0') {
            return Err(ExpansionError::Nul);
        }
        Ok(Expansion { text: text.to_owned(), cursor: None })
    }

    /// The text before and after the cursor marker. Without a marker, the right side is empty.
    pub fn split(&self) -> (&str, &str) {
        self.text.split_at(self.cursor.unwrap_or(self.text.len()))
    }

    pub fn has_cursor(&self) -> bool {
        self.cursor.is_some()
    }

    /// Render back to the raw marker syntax. `Expansion::parse(&e.to_raw()) == Ok(e)`.
    pub fn to_raw(&self) -> String {
        let (left, right) = self.split();
        let mut raw = left.replace('%', "%%");
        if self.cursor.is_some() {
            raw.push('%');
        }
        raw.push_str(&right.replace('%', "%%"));
        raw
    }
}

/// All abbreviations, one map per scope. A key appears at most once per scope.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AbbrSet {
    command: BTreeMap<Key, Expansion>,
    global: BTreeMap<Key, Expansion>,
}

impl AbbrSet {
    pub fn scope(&self, scope: Scope) -> &BTreeMap<Key, Expansion> {
        match scope {
            Scope::Command => &self.command,
            Scope::Global => &self.global,
        }
    }

    fn scope_mut(&mut self, scope: Scope) -> &mut BTreeMap<Key, Expansion> {
        match scope {
            Scope::Command => &mut self.command,
            Scope::Global => &mut self.global,
        }
    }

    pub fn get(&self, scope: Scope, key: &Key) -> Option<&Expansion> {
        self.scope(scope).get(key)
    }

    /// Insert or replace. Returns the previous expansion.
    pub fn insert(&mut self, scope: Scope, key: Key, expansion: Expansion) -> Option<Expansion> {
        self.scope_mut(scope).insert(key, expansion)
    }

    pub fn remove(&mut self, scope: Scope, key: &Key) -> Option<Expansion> {
        self.scope_mut(scope).remove(key)
    }

    /// Command scope first, then global, each sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = (Scope, &Key, &Expansion)> {
        let command = self.command.iter().map(|(k, e)| (Scope::Command, k, e));
        let global = self.global.iter().map(|(k, e)| (Scope::Global, k, e));
        command.chain(global)
    }

    pub fn len(&self) -> usize {
        self.command.len() + self.global.len()
    }
}

impl Expansion {
    /// The text with the cursor marker removed.
    pub fn text(&self) -> &str {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn key_accepts_ordinary_words() {
        for k in ["gs", "..", "-", "g++", "k8s/ctx", "日本", "a=b", "$x", "g*"] {
            assert!(Key::parse(k).is_ok(), "{k}");
        }
    }

    #[test]
    fn key_rejects_words_that_cannot_be_typed_as_one_word() {
        assert_eq!(Key::parse(""), Err(KeyError::Empty));
        assert_eq!(Key::parse("g s"), Err(KeyError::Whitespace));
        assert_eq!(Key::parse("g\ts"), Err(KeyError::Whitespace));
        assert_eq!(Key::parse("g\0"), Err(KeyError::Control));
        assert_eq!(Key::parse("g\u{1b}"), Err(KeyError::Control));
        for c in KEY_FORBIDDEN {
            assert_eq!(Key::parse(&format!("g{c}")), Err(KeyError::Forbidden(*c)));
        }
    }

    #[test]
    fn errors_suggest_a_value_that_parses() {
        let hint = |raw: &str| Key::parse(raw).unwrap_err().hint(raw).unwrap();
        assert_eq!(hint("g s"), "try \"gs\" instead");
        assert_eq!(hint("g|"), "try \"g\" instead");
        assert_eq!(KeyError::Whitespace.hint(" "), None);
        let raw = "date +%Y-%%m %d";
        let hint = Expansion::parse(raw).unwrap_err().hint(raw).unwrap();
        assert_eq!(hint, "if every % is a literal percent sign, write \"date +%%Y-%%m %%d\"");
        assert_eq!(Expansion::parse("date +%%Y-%%m %%d").unwrap().text(), "date +%Y-%m %d");
    }

    #[test]
    fn expansion_marks_cursor_at_first_lone_percent() {
        let e = Expansion::parse(r#"git commit -m "%""#).unwrap();
        assert_eq!(e.text(), r#"git commit -m """#);
        assert_eq!(e.split(), (r#"git commit -m ""#, r#"""#));
    }

    #[test]
    fn expansion_double_percent_is_literal() {
        let e = Expansion::parse("date +%%F").unwrap();
        assert_eq!(e.text(), "date +%F");
        assert!(!e.has_cursor());
        let e = Expansion::parse("%%%").unwrap();
        assert_eq!(e.split(), ("%", ""));
        assert!(e.has_cursor());
    }

    #[test]
    fn expansion_rejects_second_marker_and_nul() {
        assert_eq!(Expansion::parse("date +%Y-%m"), Err(ExpansionError::MultipleCursors));
        assert_eq!(Expansion::parse("a\0b"), Err(ExpansionError::Nul));
        assert_eq!(Expansion::literal("a\0b"), Err(ExpansionError::Nul));
    }

    #[test]
    fn literal_expansion_keeps_percent_and_escapes_it_in_raw_form() {
        let e = Expansion::literal("date +%F").unwrap();
        assert_eq!(e.text(), "date +%F");
        assert_eq!(e.to_raw(), "date +%%F");
    }

    #[test]
    fn set_iterates_command_scope_first_in_key_order() {
        let mut set = AbbrSet::default();
        let e = |s| Expansion::parse(s).unwrap();
        set.insert(Scope::Global, Key::parse("G").unwrap(), e("| grep"));
        set.insert(Scope::Command, Key::parse("gs").unwrap(), e("git status"));
        set.insert(Scope::Command, Key::parse("ga").unwrap(), e("git add"));
        let keys: Vec<_> = set.iter().map(|(s, k, _)| (s, k.as_str())).collect();
        assert_eq!(keys, [(Scope::Command, "ga"), (Scope::Command, "gs"), (Scope::Global, "G")]);
    }

    proptest! {
        #[test]
        fn raw_form_round_trips(raw in "([^\0%]|%)*") {
            if let Ok(e) = Expansion::parse(&raw) {
                prop_assert_eq!(Expansion::parse(&e.to_raw()), Ok(e));
            }
        }

        #[test]
        fn literal_text_round_trips(text in "[^\0]*") {
            let e = Expansion::literal(&text).unwrap();
            prop_assert_eq!(Expansion::parse(&e.to_raw()), Ok(e));
        }
    }
}
