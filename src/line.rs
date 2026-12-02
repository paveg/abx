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

/// The words after which the next word is in command position, as zsh's lexer writes them: the
/// control operators, and the `()` of a function definition, whose body follows. A newline
/// lexes as `;`.
pub const CONTROL_OPERATORS: &[&str] = &[";", ";;", ";&", ";|", "&", "&|", "&!", "|", "|&", "&&", "||", "()"];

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
pub const KEYWORDS: &[&str] =
    &["if", "then", "else", "elif", "do", "while", "until", "!", "{", "time", "coproc"];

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

/// A word of [`Lexer`]. `open` marks a word that a `$(`, `${`, `<(` or group starts and the text
/// never closes, such as `$( gs`: zsh's lexer keeps the rest of the line inside it, so the word
/// after it is not a word of its own.
struct Token {
    text: String,
    open: bool,
}

/// Splits text into words as zsh's lexer, `${(z)...}`, does for the walk in
/// [`at_command_position`]. Quotes, escapes, substitutions and glob groups stay inside a word, a
/// newline is `;`, and control and redirection operators are words of their own. The walk says
/// whether the next word is in command position, because the lexer reads `(` and `((` there as
/// a subshell, arithmetic or `name=(` array, and elsewhere as part of a word.
struct Lexer<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    /// A quote ran to the end of the text.
    unclosed_quote: bool,
}

/// What the walk knows about the next word, which changes how zsh's lexer reads `(` and `)`.
#[derive(Clone, Copy)]
struct Context {
    /// The next word is in command position: `(` is a subshell, `((` arithmetic, `name=(` an array.
    command_position: bool,
    /// The previous word is `for`: `((` starts a loop whose words follow.
    after_for: bool,
    /// Inside `for (( ))`: `))` closes it.
    arithmetic: bool,
    /// zsh's lexer splits a `(` at the start of a word off as its own word here, although the
    /// word is not a command: after a closing `]]` or `))`, after `repeat` and its count, after
    /// `for NAME`, and at the start of an array's line.
    paren_splits: bool,
    /// Inside `[[ ]]`: a `(` followed by a blank is a group of its own.
    test: bool,
}

impl Lexer<'_> {
    fn new(text: &str) -> Lexer<'_> {
        Lexer { chars: text.chars().peekable(), unclosed_quote: false }
    }

    fn next(&mut self, cx: Context) -> Option<Token> {
        let mut word = String::new();
        let mut open = false;
        let op = |text: &str| Some(Token { text: text.into(), open: false });
        while let Some(&c) = self.chars.peek() {
            match c {
                ' ' | '\t' if word.is_empty() => {
                    self.chars.next();
                }
                '\\' if self.second() == Some('\n') => {
                    // A continued line joins the next one.
                    self.chars.next();
                    self.chars.next();
                }
                ' ' | '\t' => break,
                '{' if word.is_empty() && cx.command_position => {
                    // zsh splits a brace group's `{` from a word glued to it.
                    self.chars.next();
                    return op("{");
                }
                '<' if self.numeric_range() > 0 => {
                    // `<1-10>` is a glob that matches numbers, not a redirection.
                    for _ in 0..self.numeric_range() {
                        word.extend(self.chars.next());
                    }
                }
                '(' if !word.is_empty() && !word.ends_with('=') && self.second() == Some(')') => break,
                '<' | '>' if !word.is_empty() && self.second() == Some('(') => {
                    // `x=<(ls)` keeps a process substitution in the word.
                    self.chars.next();
                    self.chars.next();
                    word.push(c);
                    word.push('(');
                    open |= !self.substitution(&mut word, ')');
                }
                '\n' | ';' | '|' | '&' | '<' | '>' | ')' if !word.is_empty() => {
                    // `2>` names a file descriptor; any other word ends before an operator.
                    if matches!(c, '<' | '>') && word.len() == 1 && word.as_bytes()[0].is_ascii_digit() {
                        self.chars.next();
                        return Some(Token { text: self.redirection(word + &c.to_string()), open: false });
                    }
                    break;
                }
                '\n' => {
                    self.chars.next();
                    return op(";");
                }
                '&' => {
                    self.chars.next();
                    if self.chars.peek() == Some(&'>') {
                        return Some(Token { text: self.redirection("&".into()), open: false });
                    }
                    return op(&self.control(c));
                }
                ';' | '|' => {
                    self.chars.next();
                    return op(&self.control(c));
                }
                '<' | '>' => {
                    self.chars.next();
                    if self.chars.next_if_eq(&'(').is_some() {
                        // Process substitution, part of a word.
                        word.push(c);
                        word.push('(');
                        open |= !self.substitution(&mut word, ')');
                    } else {
                        return Some(Token { text: self.redirection(c.to_string()), open: false });
                    }
                }
                ')' => {
                    self.chars.next();
                    let close = cx.arithmetic && self.chars.next_if_eq(&')').is_some();
                    return op(if close { "))" } else { ")" });
                }
                '(' => {
                    self.chars.next();
                    if self.chars.next_if_eq(&')').is_some() {
                        // `name=()` is an empty array; otherwise `()` defines a function.
                        if word.is_empty() {
                            return op("()");
                        }
                        word.push_str("()");
                        break;
                    }
                    let start = word.is_empty();
                    if start && cx.after_for && self.chars.next_if_eq(&'(').is_some() {
                        // `for ((`: the lexer splits the arithmetic into words.
                        return op("((");
                    }
                    if start && cx.command_position {
                        if self.chars.peek() == Some(&'(') && self.arithmetic() {
                            word.push('(');
                            open |= !self.substitution(&mut word, ')');
                            continue;
                        }
                        return op("(");
                    }
                    if start && (cx.paren_splits || cx.test && matches!(self.chars.peek(), Some(' ' | '\t')))
                    {
                        return op("(");
                    }
                    if cx.command_position && word.ends_with('=') && is_assignment(&word) {
                        word.push('(');
                        return Some(Token { text: word, open: false });
                    }
                    word.push('(');
                    if word == "=(" {
                        open |= !self.substitution(&mut word, ')');
                    } else {
                        open |= !self.glob_group(&mut word);
                    }
                }
                _ => {
                    self.chars.next();
                    open |= !self.push(&mut word, c);
                }
            }
        }
        (!word.is_empty()).then_some(Token { text: word, open })
    }

    /// The length of a numeric range glob such as `<->` or `<1-10>` at the next character, or 0.
    fn numeric_range(&self) -> usize {
        let mut rest = self.chars.clone();
        if rest.next() != Some('<') {
            return 0;
        }
        let mut len = 1;
        let mut dash = false;
        for c in rest {
            len += 1;
            match c {
                '0'..='9' => {}
                '-' if !dash => dash = true,
                '>' if dash => return len,
                _ => return 0,
            }
        }
        0
    }

    /// The character after the next one.
    fn second(&self) -> Option<char> {
        let mut rest = self.chars.clone();
        rest.next();
        rest.next()
    }

    /// Push `c`, already taken, to `word`, with the rest of the quote, escape or substitution it
    /// starts. False when a substitution is still open at the end of the text.
    fn push(&mut self, word: &mut String, c: char) -> bool {
        // `$'...'` reads escapes, unless the `$` itself is escaped by an odd run of backslashes.
        let ansi_c = c == '\''
            && word.strip_suffix('$').is_some_and(|w| (w.len() - w.trim_end_matches('\\').len()) % 2 == 0);
        word.push(c);
        match c {
            '\\' => word.extend(self.chars.next()),
            '\'' | '`' => {
                let mut closed = false;
                while let Some(q) = self.chars.next() {
                    word.push(q);
                    if q == '\\' && (ansi_c || c == '`') {
                        word.extend(self.chars.next());
                    } else if q == c {
                        closed = true;
                        break;
                    }
                }
                self.unclosed_quote |= !closed;
            }
            '"' => {
                let mut closed = false;
                while let Some(q) = self.chars.next() {
                    if q == '"' {
                        word.push(q);
                        closed = true;
                        break;
                    }
                    if !self.push_in_double_quotes(word, q) {
                        return false;
                    }
                }
                self.unclosed_quote |= !closed;
            }
            '$' => return self.dollar(word),
            _ => {}
        }
        true
    }

    /// Inside double quotes: push `q`, with the escape or substitution it starts.
    fn push_in_double_quotes(&mut self, word: &mut String, q: char) -> bool {
        match q {
            '\\' | '`' => self.push(word, q),
            '$' => {
                word.push(q);
                self.dollar(word)
            }
            _ => {
                word.push(q);
                true
            }
        }
    }

    /// After a `$` already pushed: take `$(...)`, `$((...))`, `${...}` or `$[...]`.
    fn dollar(&mut self, word: &mut String) -> bool {
        let close = match self.chars.peek() {
            Some('(') => ')',
            Some('{') => '}',
            Some('[') => ']',
            _ => return true,
        };
        word.extend(self.chars.next());
        self.substitution(word, close)
    }

    /// Take a substitution's text up to `close`, after its opening character: nested
    /// substitutions, quotes and escapes are read whole, `(` and `)` nest inside `$(...)` except
    /// in a `case` pattern, and a `)` inside `${...}` or `$[...]` is plain text. False when the
    /// text ends first.
    fn substitution(&mut self, word: &mut String, close: char) -> bool {
        let mut depth = 0;
        let mut case = 0;
        let mut bare = String::new();
        // `case` and `esac` count only as a command's first word, so `$(ls case.txt)` stays an
        // argument. lead is the last non-blank character before the current bare word: `k`
        // after a keyword such as `then`, `a` after any other word, `g` after a `(` glued to a
        // word, as in the glob qualifier `ls(case)`.
        let mut lead = '(';
        let mut previous = '(';
        let (mut case_here, mut esac_here) = (true, true);
        while let Some(c) = self.chars.next() {
            if c.is_alphanumeric() || c == '_' {
                if bare.is_empty() {
                    case_here = matches!(lead, '(' | ';' | '&' | '|' | '\n' | '{' | '!' | 'k');
                    esac_here = case_here || matches!(lead, ')' | '}');
                }
                bare.push(c);
                lead = 'a';
            } else {
                if !bare.is_empty() {
                    let ends = c.is_whitespace() || matches!(c, ';' | '&' | '|' | ')');
                    match bare.as_str() {
                        "case" if ends && case_here => case += 1,
                        "esac" if ends && esac_here && case > 0 => case -= 1,
                        _ => {}
                    }
                    if ends && case_here && KEYWORDS.contains(&bare.as_str()) {
                        lead = 'k';
                    }
                    bare.clear();
                }
                if c == '(' && !matches!(previous, ' ' | '\t' | '\n' | '(' | ';' | '&' | '|') {
                    lead = 'g';
                } else if !matches!(c, ' ' | '\t') {
                    lead = c;
                }
            }
            previous = c;
            if c == close && depth == 0 && (close != ')' || case == 0) {
                word.push(c);
                return true;
            }
            match c {
                '(' if close == ')' && case == 0 => depth += 1,
                ')' if close == ')' && case == 0 => depth -= 1,
                _ => {}
            }
            if !self.push(word, c) {
                return false;
            }
        }
        false
    }

    /// Take a glob group, such as `(a|b)`, after its `(`. zsh's lexer ends it early at `;`,
    /// `&`, `<` or `>` (but not at a numeric range such as `<1-3>`), which then start the next
    /// word. False when the text ends first.
    fn glob_group(&mut self, word: &mut String) -> bool {
        let mut depth = 1;
        loop {
            let range = self.numeric_range();
            if range > 0 {
                for _ in 0..range {
                    word.extend(self.chars.next());
                }
                continue;
            }
            let Some(c) = self.chars.next_if(|c| !matches!(c, ';' | '&' | '<' | '>')) else { break };
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if !self.push(word, c) {
                return false;
            }
            if depth == 0 {
                return true;
            }
        }
        self.chars.peek().is_some()
    }

    /// After `(` in command position with `(` next: whether `((` is arithmetic. It is when its
    /// group closes with `))` or not at all; `((a) && b)` is two subshells.
    fn arithmetic(&self) -> bool {
        let mut rest = self.chars.clone();
        rest.next();
        let mut depth = 2;
        while let Some(c) = rest.next() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 1 {
                        return rest.peek() == Some(&')');
                    }
                }
                _ => {}
            }
        }
        true
    }

    /// The control operator that starts with `c`, already taken.
    fn control(&mut self, c: char) -> String {
        let mut op = String::from(c);
        if let Some(&n) = self.chars.peek() {
            let pair = format!("{c}{n}");
            if CONTROL_OPERATORS.contains(&pair.as_str()) {
                self.chars.next();
                op = if pair == "&!" { "&|".into() } else { pair };
            }
        }
        op
    }

    /// A redirection operator starting with `op`, taking the operator characters after it, as in
    /// `>|`, `>&`, `<<<` or `&>>`. A `-` belongs only to `<<-`: in `>&-` it is the word after.
    fn redirection(&mut self, mut op: String) -> String {
        while let Some(c) = self.chars.next_if(|c| "<>&|!".contains(*c)) {
            op.push(c);
        }
        if op.ends_with("<<") && self.chars.next_if_eq(&'-').is_some() {
            op.push('-');
        }
        op
    }
}

/// A redirection operator, whose next word is a file, not a command: an optional digit, then
/// only the characters `<>&|!-`, with at least one `<` or `>`.
fn is_redirection(token: &str) -> bool {
    let op = token.trim_start_matches(|c: char| c.is_ascii_digit());
    // `<->` is a glob that matches any number.
    token != "<->" && op.contains(['<', '>']) && op.chars().all(|c| "<>&|!-".contains(c))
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
    /// `for (( ... ))`, or a glob group that zsh's lexer reads as `((`.
    Arithmetic,
    /// `name=( ... )`, after which the command position goes on.
    Array,
}

/// Whether a word typed right after `before` is in command position. The walk reads the words
/// of `before`. A control operator or a function's `()` starts a command. Assignments, keywords,
/// and precommands with their options keep command position, a redirection skips its file, and
/// any other word ends it. Nothing inside `[[ ]]`, `(( ))`, an array assignment or an unclosed
/// substitution is a command.
pub fn at_command_position(before: &str) -> bool {
    walk(before) == Some(true)
}

/// The walk behind [`at_command_position`]. None when `before` ends inside a word that a
/// substitution, process substitution, glob group or array leaves open, so the next word is
/// part of it.
fn walk(before: &str) -> Option<bool> {
    let mut lexer = Lexer::new(before);
    let mut position = Position::Command;
    let mut region = None;
    let mut redirect = false;
    let mut after_for = false;
    // zsh's lexer splits off a `(` that starts a word after a closing `]]` or `))`, within two
    // words after `repeat`, and right after `for NAME`, where it opens the word list.
    let mut closed = false;
    // After a `for NAME ( )` word list, zsh's lexer reads the rest of the command as if it were
    // not in command position: `(gs` and `A=(a` stay words.
    let (mut in_list, mut after_list) = (false, false);
    let mut nested = 0u32;
    let mut after_repeat = 0u8;
    let mut after_loop = 0u8;
    let mut last_was_separator = false;
    loop {
        let was_closed = std::mem::take(&mut closed);
        let Some(Token { text, open }) = lexer.next(Context {
            command_position: region.is_none()
                && !redirect
                && !after_list
                && matches!(position, Position::Command),
            after_for: std::mem::take(&mut after_for),
            arithmetic: region == Some(Region::Arithmetic),
            paren_splits: was_closed
                || region.is_none() && !after_list && (after_repeat > 0 || after_loop == 1)
                || region == Some(Region::Array) && last_was_separator,
            test: region == Some(Region::Test),
        }) else {
            break;
        };
        if open {
            return None;
        }
        let token = text.as_str();
        after_for = region.is_none() && token == "for";
        last_was_separator = token == ";";
        let word_list = after_loop == 1;
        let repeat_count = after_repeat == 2;
        after_repeat = after_repeat.saturating_sub(1);
        after_loop = after_loop.saturating_sub(1);
        if let Some(r) = region {
            match (r, token) {
                (Region::Test, "]]") | (Region::Arithmetic, "))") => {
                    region = None;
                    position = Position::Argument;
                    closed = true;
                }
                // After a newline in an array, zsh's lexer splits `(a|b)` into words.
                (Region::Array, "(") => nested += 1,
                (Region::Array, ")") if nested > 0 => nested -= 1,
                (Region::Array, ")") => {
                    region = None;
                    after_list = std::mem::take(&mut in_list);
                }
                _ => {}
            }
            continue;
        }
        if token.starts_with("((") && token.ends_with("))") {
            // `while (( i < 3 )) ( ...`: a `(` after the arithmetic is a subshell.
            closed = true;
        }
        if was_closed && KEYWORDS.contains(&token) {
            // `if [[ a ]] { cmd`, `for (( ... )) do cmd`: the keyword starts the body, and zsh's
            // lexer still splits a `(` after it.
            position = Position::Command;
            closed = true;
            continue;
        }
        if matches!(position, Position::Command) && !redirect {
            match token {
                "repeat" => after_repeat = 2,
                "for" | "foreach" | "select" => after_loop = 2,
                _ => {}
            }
        }
        if token == "(" && word_list {
            // `for f (a b) cmd`: the word list, then the command.
            region = Some(Region::Array);
            in_list = true;
            position = Position::Command;
        } else if word_list && token.len() > 1 && token.starts_with('(') {
            // The word list in one word, as zsh's lexer reads it after another word list, or
            // a word that the lexer ended early at `;`.
            if !token.ends_with(')') {
                region = Some(Region::Array);
                in_list = true;
            }
            position = Position::Command;
        } else if repeat_count && region.is_none() {
            // `repeat 3 cmd`: the count, then a command.
            position = Position::Command;
            continue;
        } else if token == "(" && !redirect {
            position = Position::Command;
        } else if CONTROL_OPERATORS.contains(&token) {
            position = Position::Command;
            redirect = false;
            after_list = false;
        } else if token == "((" {
            region = Some(Region::Arithmetic);
        } else if std::mem::take(&mut redirect) {
            // The redirection's file.
        } else if matches!(position, Position::Argument) {
            // Only a control operator matters until the command ends.
        } else if is_redirection(token) {
            redirect = true;
        } else {
            (position, region) = step(position, token);
        }
    }
    if region == Some(Region::Arithmetic) {
        // zsh's lexer reads `for ((`'s words up to `;`, so no word of its own ends the text.
        return None;
    }
    Some(region.is_none() && !redirect && matches!(position, Position::Command | Position::Options(_)))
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
    let name = name.strip_suffix('+').unwrap_or(name);
    // `name[key]=value` sets an element.
    let name = name.split_once('[').filter(|(_, key)| key.ends_with(']')).map_or(name, |(n, _)| n);
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Whether the word after `before` is not a shell word of its own: `before` leaves a quote,
/// a substitution, a glob group or an array open, or ends in an escaped blank that glues the
/// word to the previous one.
fn word_is_quoted(before: &str) -> bool {
    walk(before).is_none() || leaves_quote_open(before) || continues_word(before)
}

/// Whether `before` ends in a backslash-newline right after a word, which zsh joins to the
/// next word: `sudo\<newline>gs` is `sudogs`.
fn continues_word(before: &str) -> bool {
    let Some(rest) = before.strip_suffix("\\\n") else { return false };
    let escapes = rest.len() - rest.trim_end_matches('\\').len();
    escapes % 2 == 0 && rest.ends_with(|c: char| !c.is_whitespace() && !";|&()".contains(c))
}

fn leaves_quote_open(before: &str) -> bool {
    let mut lexer = Lexer::new(before);
    let mut word = String::new();
    while let Some(c) = lexer.chars.next() {
        if c == '\\' && lexer.chars.peek() == Some(&'\n') {
            lexer.chars.next();
            continue;
        }
        if !lexer.push(&mut word, c) {
            return true;
        }
        if c == '\\' && lexer.chars.peek().is_none() {
            return true;
        }
    }
    lexer.unclosed_quote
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
            "FOO=$(pwd) ",
            "FOO=${x:-a b} ",
            "x=$((1+2)) ",
            "x=<(ls) ",
            "FOO=$(echo \")\") ",
            "sudo -u $(whoami) ",
            "> $(echo x) ",
            "arr=($(ls)); ",
            "files=(*(.)); ",
            "arr=(\"${(@)x}\"); ",
            "x=(a(b)); ",
            "((echo hi) && ",
            "ls -d ((#i)readme)*; ",
            ">&- ",
            "2>&- ",
            "<&- ",
            "cat <<-EOF; ",
            "f() ( ",
            "f () ",
            "f() { ",
            "coproc ( ",
            "for ((i=0;i<3;i++)); do ",
            "(x=(a b)) && ",
            "f() (x=(a b)); ",
            "true && \\\n  ",
            "sudo \\\n  ",
            "FOO=\"$(echo \"a b\")\" ",
            "x=(\"$(echo \"a)b\")\" c) ",
            "x=$(case a in a) echo b;; esac) ",
            "cat $(ls case.txt); ",
            "repeat 3 ( ",
            "for x (a; b) ",
            "for x (a b) for y (c d) ",
            "coproc for x (a b) ",
            "ls (a > /dev/null | ",
            "case x in c) ( < f ls | ",
            "2>/dev/null <-> x [[ ; ",
            "<-> x [[\n",
            "if [[ -n $x ]] ( ",
            "while (( i < 3 )) ( ",
            "for f (a b) ",
            "assoc[key]=(a b) ",
            "x=$(if true; then case x in a) echo;; esac; fi) ",
            "x=$(time case x in a) echo;; esac) ",
            "x=$(case x in a) { echo; } esac) ",
            "echo $(ls(case)); ",
            "{x=1 ",
            "if true; then {command ",
            "x=*.<-> ",
            "echo \\\\$'a\\'b'; ",
            "cd $(dirname tests/case/x) && ",
            "echo \"$(echo case)\"; ",
            "diff <(sort case.txt) b && ",
            "vim =(cat case.md); ",
            "x=$(echo a; case a in (a) echo b;; esac) ",
            "x=$(echo ${y//)/}) ",
            "x=$[ 1 + 2 ] ",
            "echo \\$'a\\' >/dev/null; ",
            "arr=() ",
        ] {
            assert!(at_command_position(before), "{before:?}");
        }
        for before in [
            "<1-10>.txt ",
            "for f (",
            "for x (a; ",
            "for x in ",
            "echo for f (",
            "echo repeat 3 (",
            "case x in a) ls; x=(\ny=(b)\n",
            "x=(a\n(b|c) ",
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
            "arr=(a (b) ",
            "12> out ",
            "echo $( ",
            "echo $(ls; ",
            "diff <(",
            "tee >(",
            "cat =(",
            "x=$(",
            "echo ${x ",
            "(( x ",
            "sudo ( ",
            "[[ ( a || ",
            "for (( i = 0; ",
            "ls ((; ",
            "env -i x=( ",
            "diff =(ls; ",
            "echo $[a; ",
            "local arr=() ",
            "local -a arr=(\n ",
            "local -a arr=( a\n ",
            "ls \\\n",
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
        for input in [
            "echo \"foo G",
            "diff <(sort a G",
            "for (( i = 0; i < G",
            "for (( i=0; G",
            "vim =(ls G",
            "ls *.(c|h G",
            "local a=(x G",
            "echo 'foo G",
            "echo `foo G",
            "echo $'it\\'s G",
            "echo foo\\ G",
        ] {
            assert_eq!(reason(input), Reason::Quoted, "{input:?}");
        }
        for input in
            ["for f (a G", "select f (G", "[[ -n $a && ( -n G", "assoc[key]=(a G", "arr=(\n  one\n  (G"]
        {
            assert!(expanded(input).is_some(), "{input:?}");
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
