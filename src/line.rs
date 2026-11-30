//! What the zsh widget does to the text left of the cursor, written once in Rust.
//!
//! `abx expand` runs these rules directly. The zsh script gets [`SEPARATORS`] and
//! [`PREFIX_COMMANDS`] emitted from here, so both sides share one table.

use serde::Serialize;

use crate::abbr::{AbbrSet, Expansion, Key, Scope};

/// These characters end the word before them, and a word typed after one of them (and optional
/// blanks) is in command position. `&&` and `||` end in `&` and `|`, so they need no entry of
/// their own.
pub const SEPARATORS: &[char] = &[';', '|', '&', '(', '\n'];

/// Precommand words that leave the next word in command position.
pub const PREFIX_COMMANDS: &[&str] = &["sudo", "command", "builtin", "exec", "nocorrect", "noglob", "env"];

/// Split `lbuffer` into the text before the last word and the last word. The word is everything
/// after the last whitespace character or separator, so `ls;gs` ends in the word `gs`.
pub fn split_word(lbuffer: &str) -> (&str, &str) {
    let start = lbuffer
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || SEPARATORS.contains(c))
        .map_or(0, |(i, c)| i + c.len_utf8());
    lbuffer.split_at(start)
}

/// Whether a word typed right after `before` is in command position: at the start of the line,
/// after a separator, or after a precommand word that is itself in command position.
pub fn at_command_position(mut before: &str) -> bool {
    loop {
        before = before.trim_end_matches([' ', '\t']);
        match before.chars().next_back() {
            None => return true,
            Some(c) if SEPARATORS.contains(&c) => return true,
            Some(_) => {}
        }
        let (rest, word) = split_word(before);
        if !PREFIX_COMMANDS.contains(&word) {
            return false;
        }
        before = rest;
    }
}

/// Whether the word after `before` is not a shell word of its own: `before` leaves a quote open,
/// or ends in an escaped blank that glues the word to the previous one.
fn word_is_quoted(before: &str) -> bool {
    let mut open: Option<char> = None;
    let mut ansi_c = false;
    let mut escaped_tail = false;
    let mut prev = None;
    let mut chars = before.chars().peekable();
    while let Some(c) = chars.next() {
        match open {
            Some('\'') if ansi_c && c == '\\' => {
                chars.next();
            }
            Some('\'') if c == '\'' => open = None,
            Some('\'') => {}
            Some(_) if c == '\\' => {
                chars.next();
            }
            Some(q) if c == q => open = None,
            Some(_) => {}
            None if c == '\\' => escaped_tail = chars.next().is_some() && chars.peek().is_none(),
            None if matches!(c, '\'' | '"' | '`') => {
                open = Some(c);
                ansi_c = c == '\'' && prev == Some('$');
            }
            None => {}
        }
        prev = Some(c);
    }
    open.is_some() || escaped_tail
}

/// Why `expand` left the line alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    NoWord,
    NoMatch,
    NotCommandPosition,
    Quoted,
}

impl Reason {
    pub fn describe(self) -> &'static str {
        match self {
            Reason::NoWord => "no word before the cursor",
            Reason::NoMatch => "no abbreviation matches the word",
            Reason::NotCommandPosition => "the word is a command abbreviation but not in command position",
            Reason::Quoted => "the word is inside a quote or escape",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    Expanded {
        scope: Scope,
        key: &'a Key,
        /// The line after expansion.
        line: String,
        /// Cursor position in `line`, in characters, as zsh's `$CURSOR` counts.
        cursor: usize,
    },
    Skipped(Reason),
}

/// Expand the last word of `lbuffer`, with the cursor at the end, the way the zsh widget does.
pub fn expand<'a>(abbrs: &'a AbbrSet, lbuffer: &str) -> Outcome<'a> {
    let (before, word) = split_word(lbuffer);
    if word.is_empty() {
        return Outcome::Skipped(Reason::NoWord);
    }
    let lookup = |scope| abbrs.scope(scope).get_key_value(word).map(|(k, e)| (scope, k, e));
    let found: Option<(Scope, &Key, &Expansion)> =
        lookup(Scope::Command).filter(|_| at_command_position(before)).or_else(|| lookup(Scope::Global));
    let Some((scope, key, expansion)) = found else {
        let reason = match lookup(Scope::Command) {
            Some(_) => Reason::NotCommandPosition,
            None => Reason::NoMatch,
        };
        return Outcome::Skipped(reason);
    };
    if word_is_quoted(before) {
        return Outcome::Skipped(Reason::Quoted);
    }
    let (left, right) = expansion.split();
    Outcome::Expanded {
        scope,
        key,
        line: format!("{before}{left}{right}"),
        cursor: before.chars().count() + left.chars().count(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn abbrs() -> AbbrSet {
        let mut set = AbbrSet::default();
        let mut add = |scope, k: &str, e: &str| {
            set.insert(scope, Key::parse(k).unwrap(), Expansion::parse(e).unwrap());
        };
        add(Scope::Command, "gs", "git status");
        add(Scope::Command, "gcm", "git commit -m \"%\"");
        add(Scope::Command, "x", "command-x");
        add(Scope::Global, "x", "global-x");
        add(Scope::Global, "G", "| grep");
        add(Scope::Command, "日本", "echo 日本語 %");
        set
    }

    fn expanded(line: &str) -> Option<String> {
        match expand(&abbrs(), line) {
            Outcome::Expanded { line, .. } => Some(line),
            Outcome::Skipped(_) => None,
        }
    }

    fn reason(line: &str) -> Reason {
        match expand(&abbrs(), line) {
            Outcome::Skipped(r) => r,
            other => panic!("{line:?} expanded: {other:?}"),
        }
    }

    #[test]
    fn command_abbreviation_expands_in_command_position() {
        for (input, want) in [
            ("gs", "git status"),
            ("  gs", "  git status"),
            ("sudo gs", "sudo git status"),
            ("sudo env gs", "sudo env git status"),
            ("noglob command gs", "noglob command git status"),
            ("ls | gs", "ls | git status"),
            ("ls |& gs", "ls |& git status"),
            ("make && gs", "make && git status"),
            ("make || gs", "make || git status"),
            ("make; gs", "make; git status"),
            ("make & gs", "make & git status"),
            ("( gs", "( git status"),
            ("echo $( gs", "echo $( git status"),
            ("make\ngs", "make\ngit status"),
            ("ls |\tgs", "ls |\tgit status"),
            ("ls;gs", "ls;git status"),
            ("a&&gs", "a&&git status"),
            ("a||gs", "a||git status"),
            ("a|gs", "a|git status"),
            ("a&gs", "a&git status"),
            ("(gs", "(git status"),
        ] {
            assert_eq!(expanded(input).as_deref(), Some(want), "{input:?}");
        }
    }

    #[test]
    fn command_abbreviation_stays_put_in_argument_position() {
        for input in ["echo gs", "git gs", "echo sudo gs", "sudo -u root gs", "FOO=1 gs"] {
            assert_eq!(reason(input), Reason::NotCommandPosition, "{input:?}");
        }
    }

    #[test]
    fn global_abbreviation_expands_anywhere() {
        assert_eq!(expanded("ls G").as_deref(), Some("ls | grep"));
        assert_eq!(expanded("G").as_deref(), Some("| grep"));
        assert_eq!(expanded("echo a b G").as_deref(), Some("echo a b | grep"));
        assert_eq!(expanded("echo a|G").as_deref(), Some("echo a|| grep"));
    }

    #[test]
    fn command_scope_wins_in_command_position_and_global_elsewhere() {
        assert_eq!(expanded("x").as_deref(), Some("command-x"));
        assert_eq!(expanded("echo x").as_deref(), Some("echo global-x"));
    }

    #[test]
    fn no_expansion_inside_quotes_or_escapes() {
        for input in ["echo \"foo G", "echo 'foo G", "echo `foo G", "echo $'it\\'s G", "echo foo\\ G"] {
            assert_eq!(reason(input), Reason::Quoted, "{input:?}");
        }
        for input in ["echo \"a\" G", "echo 'it'\\''s' G", "echo \\\\ G", "echo \"a\\\"b\" G"] {
            assert!(expanded(input).is_some(), "{input:?}");
        }
    }

    #[test]
    fn other_skips() {
        assert_eq!(reason(""), Reason::NoWord);
        assert_eq!(reason("gs "), Reason::NoWord);
        assert_eq!(reason("nope"), Reason::NoMatch);
        assert_eq!(reason("ls;"), Reason::NoWord);
        assert_eq!(reason("echo a\\;gs"), Reason::Quoted);
    }

    #[test]
    fn cursor_lands_on_the_marker_counted_in_characters() {
        let set = abbrs();
        let Outcome::Expanded { line, cursor, scope, .. } = expand(&set, "sudo gcm") else {
            panic!("gcm did not expand")
        };
        assert_eq!((line.as_str(), cursor, scope), ("sudo git commit -m \"\"", 20, Scope::Command));
        let Outcome::Expanded { line, cursor, .. } = expand(&set, "日本") else { panic!() };
        assert_eq!((line.as_str(), cursor), ("echo 日本語 ", 9));
        let Outcome::Expanded { cursor, .. } = expand(&set, "gs") else { panic!() };
        assert_eq!(cursor, "git status".len());
    }

    proptest! {
        #[test]
        fn prefix_commands_keep_command_position(
            head in "[a-z ;|&(]{0,12}",
            prefix in prop::sample::select(PREFIX_COMMANDS),
        ) {
            let line = format!("{head} ");
            if at_command_position(&line) {
                let with_prefix = format!("{line}{prefix} ");
                prop_assert!(at_command_position(&with_prefix));
            }
        }

        #[test]
        fn a_plain_word_ends_command_position(head in "[a-z ;|&(]{0,12}", word in "[a-z]{1,8}") {
            prop_assume!(!PREFIX_COMMANDS.contains(&word.as_str()));
            let line = format!("{head} {word} ");
            prop_assert!(!at_command_position(&line));
        }
    }
}
