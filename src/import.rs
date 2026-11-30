//! Read abbreviations written as shell commands, one per line:
//!
//! - zsh-abbr user files: `abbr "gs"="git status"`, `abbr -g "G"="| grep"`.
//! - `alias` output: `gs='git status'` from zsh, or `alias -g G='| grep'` from `alias -L` and
//!   bash. Suffix aliases (`alias -s`) are skipped.
//!
//! Values are literal text: a `%` here is a percent sign, not a cursor marker.

use std::collections::HashMap;

use crate::abbr::{Expansion, Key, Scope};
use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    ZshAbbr,
    Aliases,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub line: usize,
    pub scope: Scope,
    pub key: Key,
    pub expansion: Expansion,
}

pub fn parse(format: Format, input: &str) -> Result<Vec<Imported>, Error> {
    let mut out = Vec::new();
    for (line, words) in commands(input)? {
        let err = |message: String| Error::ImportSyntax { line, message };
        if let Some(imported) = interpret(format, words).map_err(err)? {
            let (scope, key, value) = imported;
            let key = Key::parse(&key).map_err(|e| err(format!("{e}: {key:?}")))?;
            let expansion = Expansion::literal(&value).map_err(|e| err(format!("{key}: {e}")))?;
            out.push(Imported { line, scope, key, expansion });
        }
    }
    Ok(out)
}

/// Keep the last definition of each key and scope, as the shell does, in input order.
pub fn last_wins(items: Vec<Imported>) -> Vec<Imported> {
    let last: HashMap<(Scope, &Key), usize> =
        items.iter().enumerate().map(|(i, it)| ((it.scope, &it.key), i)).collect();
    let keep: Vec<bool> = (0..items.len()).map(|i| last[&(items[i].scope, &items[i].key)] == i).collect();
    items.into_iter().zip(keep).filter_map(|(it, k)| k.then_some(it)).collect()
}

/// One shell word after quote removal. `eq` is the byte offset of its first unquoted `=`.
#[derive(Debug, Default)]
struct Word {
    text: String,
    eq: Option<usize>,
}

fn interpret(format: Format, words: Vec<Word>) -> Result<Option<(Scope, String, String)>, String> {
    let keyword = match format {
        Format::ZshAbbr => "abbr",
        Format::Aliases => "alias",
    };
    let mut words = words.into_iter().peekable();
    let has_keyword = words.next_if(|w| w.eq.is_none() && w.text == keyword).is_some();
    if format == Format::ZshAbbr && !has_keyword {
        return Err("expected a line starting with `abbr`".to_owned());
    }
    let mut scope = Scope::Command;
    let mut options = true;
    for w in words.by_ref() {
        match (w.eq, w.text.as_str(), format) {
            (Some(eq), _, _) => {
                if let Some(extra) = words.next() {
                    return Err(format!("unexpected word after the definition: {:?}", extra.text));
                }
                let (key, value) = w.text.split_at(eq);
                return Ok(Some((scope, key.to_owned(), value[1..].to_owned())));
            }
            (None, "-g" | "--global", _) if options => scope = Scope::Global,
            (None, "-r", Format::Aliases) if options => scope = Scope::Command,
            (None, "-s", Format::Aliases) if options => return Ok(None),
            (None, "--", _) if options => options = false,
            (None, word, _) => return Err(format!("unsupported word {word:?}; expected KEY=VALUE")),
        }
    }
    Err("expected KEY=VALUE".to_owned())
}

/// Split `input` into commands (lists of words), each with the line it starts on. An unquoted
/// newline ends a command; `#` at the start of a word starts a comment.
fn commands(input: &str) -> Result<Vec<(usize, Vec<Word>)>, Error> {
    let mut out = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut line = 1;
    let mut start = 1;
    let mut chars = input.chars().peekable();
    let unclosed = |what: &str, line| Error::ImportSyntax { line, message: format!("unclosed {what}") };
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                if !words.is_empty() {
                    out.push((start, std::mem::take(&mut words)));
                }
                line += 1;
                continue;
            }
            c if c.is_whitespace() => continue,
            '#' => {
                while chars.next_if(|c| *c != '\n').is_some() {}
                continue;
            }
            _ => {}
        }
        if words.is_empty() {
            start = line;
        }
        let mut w = Word::default();
        let mut next = Some(c);
        while let Some(c) = next.take() {
            match c {
                '\'' => loop {
                    match chars.next().ok_or_else(|| unclosed("single quote", start))? {
                        '\'' => break,
                        c => {
                            line += usize::from(c == '\n');
                            w.text.push(c);
                        }
                    }
                },
                '"' => loop {
                    match chars.next().ok_or_else(|| unclosed("double quote", start))? {
                        '"' => break,
                        '\\' => match chars.next().ok_or_else(|| unclosed("double quote", start))? {
                            c @ ('\\' | '"' | '$' | '`') => w.text.push(c),
                            '\n' => line += 1,
                            c => {
                                w.text.push('\\');
                                w.text.push(c);
                            }
                        },
                        c => {
                            line += usize::from(c == '\n');
                            w.text.push(c);
                        }
                    }
                },
                '$' if chars.next_if_eq(&'\'').is_some() => loop {
                    match chars.next().ok_or_else(|| unclosed("$'...' quote", start))? {
                        '\'' => break,
                        '\\' => ansi_c_escape(&mut chars, &mut w.text),
                        c => {
                            line += usize::from(c == '\n');
                            w.text.push(c);
                        }
                    }
                },
                '\\' => match chars.next() {
                    Some('\n') => line += 1,
                    Some(c) => w.text.push(c),
                    None => {}
                },
                '=' if w.eq.is_none() => {
                    w.eq = Some(w.text.len());
                    w.text.push('=');
                }
                c => w.text.push(c),
            }
            next = chars.next_if(|c| !c.is_whitespace());
        }
        words.push(w);
    }
    if !words.is_empty() {
        out.push((start, words));
    }
    Ok(out)
}

/// Decode the escape after a `\` inside `$'...'`.
fn ansi_c_escape(chars: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) {
    let Some(c) = chars.next() else { return };
    let simple = match c {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'e' | 'E' => Some('\u{1b}'),
        'a' => Some('\u{7}'),
        'b' => Some('\u{8}'),
        'f' => Some('\u{c}'),
        'v' => Some('\u{b}'),
        '\\' | '\'' | '"' => Some(c),
        _ => None,
    };
    if let Some(s) = simple {
        out.push(s);
        return;
    }
    let (radix, max) = match c {
        'x' => (16, 2),
        '0'..='7' => (8, 3),
        _ => {
            out.push('\\');
            out.push(c);
            return;
        }
    };
    let mut digits = String::new();
    if radix == 8 {
        digits.push(c);
    }
    while digits.len() < max {
        match chars.next_if(|d| d.is_digit(radix)) {
            Some(d) => digits.push(d),
            None => break,
        }
    }
    match u8::from_str_radix(&digits, radix).ok().filter(|b| b.is_ascii()) {
        Some(b) => out.push(char::from(b)),
        None => {
            out.push('\\');
            out.push(c);
            out.push_str(if radix == 8 { &digits[1..] } else { &digits });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(format: Format, input: &str) -> Vec<(usize, Scope, String, String)> {
        parse(format, input)
            .unwrap()
            .into_iter()
            .map(|i| (i.line, i.scope, i.key.to_string(), i.expansion.text().to_owned()))
            .collect()
    }

    #[test]
    fn zsh_abbr_lines() {
        let input = r#"
# my abbreviations
abbr "gs"="git status"
abbr -g "G"="| grep"
abbr --global 'L'='| less'
abbr "gcm"="git commit -m \"wip\" \$HOME"
abbr "d"="date +%F"
abbr k=kubectl
"#;
        assert_eq!(
            import(Format::ZshAbbr, input),
            [
                (3, Scope::Command, "gs".into(), "git status".into()),
                (4, Scope::Global, "G".into(), "| grep".into()),
                (5, Scope::Global, "L".into(), "| less".into()),
                (6, Scope::Command, "gcm".into(), "git commit -m \"wip\" $HOME".into()),
                (7, Scope::Command, "d".into(), "date +%F".into()),
                (8, Scope::Command, "k".into(), "kubectl".into()),
            ]
        );
    }

    #[test]
    fn literal_percent_is_escaped_for_the_config() {
        let i = parse(Format::ZshAbbr, "abbr d='date +%F'").unwrap();
        assert_eq!(i[0].expansion.to_raw(), "date +%%F");
    }

    #[test]
    fn quoted_newlines_stay_in_the_value_and_lines_stay_right() {
        let input = "abbr \"two\"=\"line1\nline2\"\nabbr x=y\n";
        assert_eq!(
            import(Format::ZshAbbr, input),
            [
                (1, Scope::Command, "two".into(), "line1\nline2".into()),
                (3, Scope::Command, "x".into(), "y".into())
            ]
        );
    }

    #[test]
    fn alias_output_from_zsh_bash_and_alias_dash_l() {
        let input = r#"gs='git status'
l=ls
-='cd -'
q='it'\''s'
nl=$'a\nb\x41'
alias ll='ls -l'
alias -g G='| grep'
alias -s txt=vim
alias -- --x=y
"#;
        assert_eq!(
            import(Format::Aliases, input),
            [
                (1, Scope::Command, "gs".into(), "git status".into()),
                (2, Scope::Command, "l".into(), "ls".into()),
                (3, Scope::Command, "-".into(), "cd -".into()),
                (4, Scope::Command, "q".into(), "it's".into()),
                (5, Scope::Command, "nl".into(), "a\nbA".into()),
                (6, Scope::Command, "ll".into(), "ls -l".into()),
                (7, Scope::Global, "G".into(), "| grep".into()),
                (9, Scope::Command, "--x".into(), "y".into()),
            ]
        );
    }

    #[test]
    fn errors_name_the_line() {
        let cases = [
            (Format::ZshAbbr, "abbr a=b\nalias c=d\n", 2),
            (Format::ZshAbbr, "abbr a=b\nabbr -x c=d\n", 2),
            (Format::ZshAbbr, "\nabbr \"a b\"=c\n", 2),
            (Format::ZshAbbr, "abbr a=b\nabbr c='d\n", 2),
            (Format::ZshAbbr, "abbr a=b extra\n", 1),
            (Format::Aliases, "ok=1\nnoequals\n", 2),
        ];
        for (format, input, line) in cases {
            let err = parse(format, input).unwrap_err();
            assert_eq!((err.code(), err.line()), ("import_syntax", Some(line)), "{input:?}: {err}");
        }
    }
}
