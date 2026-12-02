//! What the zsh widget does to the text left of the cursor, written once in Rust.
//!
//! `abx expand` runs these rules directly. The zsh script gets [`SEPARATORS`],
//! [`CONTROL_OPERATORS`], [`PRECOMMANDS`] and [`KEYWORDS`] emitted from here, so both sides
//! share one table. The zsh side walks the words of zsh's own lexer, `${(z)...}`; [`tokens`]
//! splits the line the same way for the cases the walk tells apart.

use serde::Serialize;

use crate::abbr::{AbbrSet, Expansion, Key, Scope};

/// These characters end the word before them, so `ls;gs` ends in the word `gs`. Whether the
/// word is then in command position is up to [`at_command_position`]: the `|` in `>|` or the
/// `(` in `x=(` ends a word but starts no command.
pub const SEPARATORS: &[char] = &[';', '|', '&', '(', '\n'];

/// The operators after which the next word is in command position, as zsh's lexer writes them.
/// A newline lexes as `;`.
pub const CONTROL_OPERATORS: &[&str] = &[";", ";;", ";&", ";|", "&", "&|", "&!", "|", "|&", "&&", "||"];

/// A command that runs the command after it, such as `sudo`.
pub struct Precommand {
    pub name: &'static str,
    /// Short options that take the next word as their argument, as `-u` does in `sudo -u root`.
    pub options_with_argument: &'static str,
    /// Short options after which the precommand runs no command, as `-v` in `command -v`.
    pub stop_options: &'static str,
    /// Long options after which the precommand runs no command, as `--list` in `sudo --list`.
    pub stop_long_options: &'static [&'static str],
    /// Whether the word after it is a command at all. `builtin` takes a builtin's name, which no
    /// abbreviation should replace.
    pub runs_command: bool,
}

const fn precommand(name: &'static str, options_with_argument: &'static str) -> Precommand {
    Precommand { name, options_with_argument, stop_options: "", stop_long_options: &[], runs_command: true }
}

/// Precommands. Their options and option arguments keep the next word in command position.
pub const PRECOMMANDS: &[Precommand] = &[
    Precommand {
        stop_options: "eKlv",
        stop_long_options: &["--edit", "--list", "--validate", "--remove-timestamp"],
        // -e edits files, the rest list, validate or forget credentials without a command.
        ..precommand("sudo", "CDRTUacgprtu")
    },
    precommand("env", "CPSu"),
    precommand("exec", "a"),
    Precommand { stop_options: "vV", ..precommand("command", "") },
    Precommand { runs_command: false, ..precommand("builtin", "") },
    precommand("nocorrect", ""),
    precommand("noglob", ""),
];

/// Reserved words that leave the next word in command position.
pub const KEYWORDS: &[&str] = &["if", "then", "else", "elif", "do", "while", "until", "!", "{", "time"];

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

/// Split `text` into words as zsh's lexer does for the walk in [`at_command_position`]: quotes
/// and escapes stay inside a word, a newline is `;`, control and redirection operators are words
/// of their own, `((` and `))` are one word each, and `name=(` opens an array. `$(`, `<(`, `>(`
/// and `=(` open a command, and `$((` arithmetic. zsh's lexer keeps the inside of `(( ))` as
/// words of its own, so a `;` in `for (( ; ; ))` is not a control operator on either side.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut chars = text.chars().peekable();
    fn flush(word: &mut String, out: &mut Vec<String>) {
        if !word.is_empty() {
            out.push(std::mem::take(word));
        }
    }
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => flush(&mut word, &mut out),
            '\n' => {
                flush(&mut word, &mut out);
                out.push(";".into());
            }
            '\\' => {
                word.push(c);
                word.extend(chars.next());
            }
            '\'' | '"' | '`' => {
                let ansi_c = c == '\'' && word.ends_with('$');
                word.push(c);
                while let Some(q) = chars.next() {
                    word.push(q);
                    if q == '\\' && (c != '\'' || ansi_c) {
                        word.extend(chars.next());
                    } else if q == c {
                        break;
                    }
                }
            }
            '&' if chars.peek() == Some(&'>') => {
                flush(&mut word, &mut out);
                out.push(redirection(String::from(c), &mut chars));
            }
            ';' | '|' | '&' => {
                flush(&mut word, &mut out);
                let mut op = String::from(c);
                if let Some(&n) = chars.peek() {
                    let pair = format!("{c}{n}");
                    if CONTROL_OPERATORS.contains(&pair.as_str()) {
                        op = pair;
                        chars.next();
                    }
                }
                out.push(op);
            }
            '<' | '>' if chars.peek() == Some(&'(') && word.is_empty() => {
                chars.next();
                out.push(format!("{c}("));
            }
            '<' | '>' => {
                // Digits that make up the whole word so far name the file descriptor: `2>`.
                let fd = if word.bytes().all(|b| b.is_ascii_digit()) {
                    std::mem::take(&mut word)
                } else {
                    String::new()
                };
                flush(&mut word, &mut out);
                out.push(redirection(fd + &c.to_string(), &mut chars));
            }
            '(' if word.ends_with('$') => {
                word.pop();
                flush(&mut word, &mut out);
                let arithmetic = chars.next_if_eq(&'(').is_some();
                out.push(if arithmetic { "$((" } else { "$(" }.into());
            }
            '(' if word == "=" => {
                word.clear();
                out.push("=(".into());
            }
            '(' if word.is_empty() => {
                let arithmetic = chars.next_if_eq(&'(').is_some();
                out.push(if arithmetic { "((" } else { "(" }.into());
            }
            '(' if word.ends_with('=') && is_assignment(&word) => {
                word.push(c);
                flush(&mut word, &mut out);
            }
            ')' if !word.contains('(') => {
                flush(&mut word, &mut out);
                let close = chars.next_if_eq(&')').is_some();
                out.push(if close { "))" } else { ")" }.into());
            }
            _ => word.push(c),
        }
    }
    flush(&mut word, &mut out);
    out
}

/// A redirection operator starting with `op`, taking the operator characters after it, as in
/// `>|`, `>&`, `<<<` or `&>>`.
fn redirection(mut op: String, chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    while let Some(c) = chars.next_if(|c| "<>&|!-".contains(*c)) {
        op.push(c);
    }
    op
}

/// A redirection operator, whose next word is a file, not a command: digits, then only the
/// characters `<>&|!-`, with at least one `<` or `>`.
fn is_redirection(token: &str) -> bool {
    let op = token.trim_start_matches(|c: char| c.is_ascii_digit());
    op.contains(['<', '>']) && op.chars().all(|c| "<>&|!-".contains(c))
}

/// What the next word is, given the words before it.
#[derive(Clone, Copy)]
enum Position {
    Command,
    /// An option of the precommand, or a command.
    Options(&'static Precommand),
    /// The argument of the precommand's last option.
    OptionArgument(&'static Precommand),
    /// An argument, until the next control operator.
    Argument,
}

/// A region whose words are not commands, open until its closing word.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Region {
    /// `[[ ... ]]`
    Test,
    /// `(( ... ))` and `$(( ... ))`
    Arithmetic,
    /// `name=( ... )`, after which the command position goes on.
    Array,
}

/// Whether a word typed right after `before` is in command position. The walk reads the words
/// of `before`. A control operator starts a command. Assignments, keywords, and precommands
/// with their options keep command position, a redirection skips its file, and any other word
/// ends it. Nothing inside `[[ ]]`, `(( ))` or an array assignment is a command.
pub fn at_command_position(before: &str) -> bool {
    let mut position = Position::Command;
    let mut region = None;
    let mut redirect = false;
    for token in tokens(before) {
        let token = token.as_str();
        if let Some(r) = region {
            match (r, token) {
                (Region::Test, "]]") | (Region::Arithmetic, "))") => {
                    region = None;
                    position = Position::Argument;
                }
                (Region::Array, ")") => region = None,
                _ => {}
            }
            continue;
        }
        if CONTROL_OPERATORS.contains(&token) || matches!(token, "$(" | "<(" | ">(" | "=(") {
            position = Position::Command;
            redirect = false;
        } else if matches!(token, "((" | "$((") {
            region = Some(Region::Arithmetic);
        } else if std::mem::take(&mut redirect) {
            // The redirection's file.
        } else if matches!(position, Position::Argument) {
            // Only a control operator or `((` matters until the command ends.
        } else if is_redirection(token) {
            redirect = true;
        } else {
            (position, region) = step(position, token);
        }
    }
    region.is_none() && !redirect && matches!(position, Position::Command | Position::Options(_))
}

/// The position after `word`, and the region it opens.
fn step(position: Position, word: &str) -> (Position, Option<Region>) {
    let next = match position {
        Position::OptionArgument(p) => return (Position::Options(p), None),
        Position::Options(_) if word == "--" => return (Position::Command, None),
        Position::Options(p) if word.starts_with("--") => {
            let stop = p.stop_long_options.contains(&word);
            return (if stop { Position::Argument } else { position }, None);
        }
        Position::Options(p) if word.starts_with('-') => {
            let letters = &word[1..];
            // The first letter that takes an argument takes the rest of the word, or the next
            // word when it is the last letter. Letters before it are flags.
            let first = letters.find(|c| p.options_with_argument.contains(c));
            if letters[..first.unwrap_or(letters.len())].contains(|c| p.stop_options.contains(c)) {
                return (Position::Argument, None);
            }
            let next_is_argument = first.is_some_and(|i| i + 1 == letters.len());
            return (if next_is_argument { Position::OptionArgument(p) } else { position }, None);
        }
        _ => Position::Command,
    };
    match word {
        "(" => (next, None),
        "[[" => (next, Some(Region::Test)),
        _ if is_assignment(word) => (next, word.ends_with("=(").then_some(Region::Array)),
        _ if KEYWORDS.contains(&word) => (next, None),
        _ => match PRECOMMANDS.iter().find(|p| p.name == word) {
            Some(p) if p.runs_command => (Position::Options(p), None),
            _ => (Position::Argument, None),
        },
    }
}

/// `NAME=value` or `NAME+=value`, which sets a variable for the command after it.
fn is_assignment(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else { return false };
    let mut chars = name.strip_suffix('+').unwrap_or(name).chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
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
    fn assignments_precommand_options_and_keywords_keep_command_position() {
        for before in [
            "FOO=1 ",
            "A=1 B=2 ",
            "PATH+=:/x ",
            "_x=\"a\" ",
            "FOO=1 sudo ",
            "sudo FOO=1 ",
            "sudo -u root ",
            "sudo -uroot ",
            "sudo -Eu root ",
            "sudo -E ",
            "sudo -E -g wheel -H ",
            "sudo --preserve-env ",
            "sudo --user=root ",
            "sudo -- ",
            "sudo -u root env -i FOO=1 ",
            "env -i ",
            "env - ",
            "env -u HOME -C /tmp ",
            "exec -a name ",
            "command -p ",
            "if ",
            "if true; then ",
            "else ",
            "elif ",
            "for x in a b; do ",
            "while ",
            "until ",
            "! ",
            "{ ",
            "time ",
            "if ! FOO=1 sudo -u root ",
        ] {
            let line = format!("{before}gs");
            assert_eq!(expanded(&line), Some(format!("{before}git status")), "{line:?}");
        }
    }

    #[test]
    fn command_abbreviation_stays_put_in_argument_position() {
        for input in [
            "echo gs",
            "git gs",
            "echo sudo gs",
            "sudo -u gs",
            "sudo -Eu gs",
            "env -C gs",
            "exec -a gs",
            "echo FOO=1 gs",
            "1A=1 gs",
            "A-B=1 gs",
            "=1 gs",
            "if true gs",
            "echo if gs",
            "echo { gs",
        ] {
            assert_eq!(reason(input), Reason::NotCommandPosition, "{input:?}");
        }
    }

    #[test]
    fn operators_regions_and_stop_options_decide_command_position() {
        for before in [
            "> out ",
            "2>/dev/null ",
            "ls 2>&1 | ",
            "ls >|out; ",
            "arr=(a b) ",
            "x=1 arr+=(a) ",
            "[[ -n x ]] && ",
            "echo [[ a || ",
            "(( x )); ",
            "for (( i = 0; i < 3; i++ )); do ",
            "echo \"a; b\"; ",
            "sudo -u root -E ",
            "sudo -ue ",
            "sudo -k ",
            "command -p ",
            "a &| ",
            "a ;; ",
        ] {
            assert!(at_command_position(before), "{before:?}");
        }
        for before in [
            "for (( ",
            "for (( k = 0; k < 3; ",
            "(( ",
            "echo $(( 1 + ",
            "print data >| ",
            "print data >& ",
            "print data &> ",
            "print data &>> ",
            "print data 2>",
            "cat <<< ",
            "arr=(",
            "arr=(g ",
            "[[ a -eq 1 || ",
            "[[ x ]] ",
            "command -v ",
            "command -V ",
            "sudo -e ",
            "sudo -El ",
            "sudo --list ",
            "sudo -u root --validate ",
            "builtin ",
            "echo ( ",
            "echo \"a; b\" ",
            "echo 'a|' ",
        ] {
            assert!(!at_command_position(before), "{before:?}");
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
        assert_eq!(reason("echo a\\;gs"), Reason::NotCommandPosition);
        assert_eq!(reason("echo a\\;G"), Reason::Quoted);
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

    fn prefixes() -> Vec<&'static str> {
        PRECOMMANDS
            .iter()
            .filter(|p| p.runs_command)
            .map(|p| p.name)
            .chain(KEYWORDS.iter().copied())
            .collect()
    }

    proptest! {
        #[test]
        fn precommands_and_keywords_keep_command_position(
            head in "[a-z ;|&(]{0,12}",
            prefix in prop::sample::select(prefixes()),
        ) {
            let line = format!("{head} ");
            if at_command_position(&line) {
                let with_prefix = format!("{line}{prefix} ");
                prop_assert!(at_command_position(&with_prefix));
            }
        }

        #[test]
        fn a_plain_word_ends_command_position(head in "[a-z ;|&(]{0,12}", word in "[a-z]{1,8}") {
            prop_assume!(!prefixes().contains(&word.as_str()));
            let line = format!("{head} {word} ");
            prop_assert!(!at_command_position(&line));
        }

        #[test]
        fn a_control_operator_starts_a_new_command(
            head in "[a-z -]{0,16}",
            sep in prop::sample::select(&[";", "|", "&", "&&", "||", "|&", ";;", "\n"][..]),
        ) {
            let line = format!("{head}{sep}");
            prop_assert!(at_command_position(&line));
        }
    }
}
