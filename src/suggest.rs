//! `abx suggest`: abbreviation candidates from zsh history, ranked by the keystrokes they save.
//!
//! Runs only when the user asks for it. Nothing here reaches the generated script.

use std::collections::{HashMap, HashSet};

use crate::abbr::{AbbrSet, Expansion, Key};

/// zsh's history file escapes bytes it uses internally as `Meta` followed by the byte XOR 32.
const META: u8 = 0x83;

/// The longest command prefix counted, in words.
const MAX_WORDS: usize = 6;

/// A candidate must save at least this many characters each time it is used.
const MIN_SAVED_PER_USE: usize = 2;

/// A word with one of these is quoted, a glob, an expansion, a redirection or ends the command,
/// so it varies between uses or cannot be a literal expansion. A prefix stops before it.
const STOP: &[char] =
    &['\'', '"', '`', '$', ';', '|', '&', '<', '>', '(', ')', '{', '}', '\\', '*', '?', '[', ']', '#', '!'];

/// zsh reserved words and builtins a proposed key must not shadow. They are not on `PATH`, so the
/// `PATH` check misses them.
const SHELL_WORDS: &[&str] = &[
    "alias",
    "autoload",
    "bg",
    "bindkey",
    "break",
    "builtin",
    "bye",
    "case",
    "cd",
    "chdir",
    "command",
    "compadd",
    "comparguments",
    "compcall",
    "compctl",
    "compdescribe",
    "compfiles",
    "compgroups",
    "compquote",
    "compset",
    "comptags",
    "comptry",
    "compvalues",
    "continue",
    "coproc",
    "declare",
    "dirs",
    "disable",
    "disown",
    "do",
    "done",
    "echo",
    "echotc",
    "echoti",
    "elif",
    "else",
    "emulate",
    "enable",
    "end",
    "esac",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fc",
    "fg",
    "fi",
    "float",
    "for",
    "foreach",
    "function",
    "functions",
    "getln",
    "getopts",
    "hash",
    "history",
    "if",
    "integer",
    "jobs",
    "kill",
    "let",
    "limit",
    "local",
    "log",
    "logout",
    "nocorrect",
    "noglob",
    "popd",
    "print",
    "printf",
    "private",
    "pushd",
    "pushln",
    "pwd",
    "r",
    "read",
    "readonly",
    "rehash",
    "repeat",
    "return",
    "sched",
    "select",
    "set",
    "setopt",
    "shift",
    "source",
    "suspend",
    "test",
    "then",
    "time",
    "times",
    "trap",
    "true",
    "ttyctl",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unfunction",
    "unhash",
    "unlimit",
    "unset",
    "unsetopt",
    "until",
    "vared",
    "wait",
    "whence",
    "where",
    "which",
    "while",
    "zcompile",
    "zformat",
    "zle",
    "zmodload",
    "zparseopts",
    "zregexparse",
    "zstyle",
];

/// One proposed abbreviation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    pub key: Key,
    pub expansion: Expansion,
    /// History entries that start with the expansion.
    pub count: usize,
    /// Characters saved over all those entries.
    pub saved: usize,
}

/// The commands in a zsh history file, oldest first. Reads plain and `EXTENDED_HISTORY` lines
/// (`: <start>:<elapsed>;<command>`), joins lines that end in `\`, as zsh writes a newline inside
/// a command, and undoes zsh's metafication so that non-ASCII commands come out intact. Like zsh,
/// it splits lines before it unmetafies them, so a stray Meta byte cannot swallow a newline.
pub fn parse_history(bytes: &[u8]) -> Vec<String> {
    let mut entries = Vec::new();
    let mut pending: Option<Vec<u8>> = None;
    for line in bytes.split(|&b| b == b'\n') {
        let line = unmetafy(line.strip_suffix(b"\r").unwrap_or(line));
        let mut entry = match pending.take() {
            Some(mut prev) => {
                prev.push(b'\n');
                prev.extend_from_slice(&line);
                prev
            }
            None => strip_extended(&line).to_vec(),
        };
        if entry.last() == Some(&b'\\') {
            entry.pop();
            pending = Some(entry);
        } else {
            push_entry(&mut entries, entry);
        }
    }
    if let Some(entry) = pending {
        push_entry(&mut entries, entry);
    }
    entries
}

/// Keep `entry` unless it is blank or not UTF-8. zsh saves bytes in another encoding as they are,
/// and decoding them lossily would merge different commands under U+FFFD and suggest text that
/// nobody typed.
fn push_entry(entries: &mut Vec<String>, entry: Vec<u8>) {
    if let Ok(entry) = String::from_utf8(entry)
        && !entry.trim().is_empty()
    {
        entries.push(entry);
    }
}

fn unmetafy(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut it = bytes.iter();
    while let Some(&b) = it.next() {
        if b == META {
            // A Meta that ends the line is a raw byte, as zsh's own unmetafy leaves it.
            out.push(it.next().map_or(META, |&next| next ^ 32));
        } else {
            out.push(b);
        }
    }
    out
}

/// `line` without an `EXTENDED_HISTORY` header, `: 1700000000:0;`.
fn strip_extended(line: &[u8]) -> &[u8] {
    let Some(rest) = line.strip_prefix(b": ") else { return line };
    let Some(rest) = after_number(rest).and_then(|r| r.strip_prefix(b":")) else { return line };
    after_number(rest).and_then(|r| r.strip_prefix(b";")).unwrap_or(line)
}

/// `s` after the decimal number it starts with. The number may be negative: zsh writes the elapsed
/// time as end minus start, which is below zero when the clock steps back during a command.
fn after_number(s: &[u8]) -> Option<&[u8]> {
    let s = s.strip_prefix(b"-").unwrap_or(s);
    let n = s.iter().position(|b| !b.is_ascii_digit()).filter(|&n| n > 0)?;
    Some(&s[n..])
}

/// The literal words a history entry starts with: its first line, split on blanks, up to the
/// first word that varies between uses, is shell syntax or holds a control character, which
/// would reach the terminal raw. None when it starts with an assignment.
fn literal_words(entry: &str) -> Vec<&str> {
    let first = entry.split('\n').next().unwrap_or_default();
    let mut words = Vec::new();
    for w in first.split([' ', '\t']).filter(|w| !w.is_empty()) {
        if w.contains(STOP)
            || w.contains(char::is_control)
            || (words.is_empty() && w.contains('='))
            || words.len() == MAX_WORDS
        {
            break;
        }
        words.push(w);
    }
    words
}

/// Count every command prefix of every entry, at most once per entry.
fn count_prefixes(entries: &[String]) -> HashMap<String, usize> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for entry in entries {
        let words = literal_words(entry);
        let mut prefix = String::new();
        for w in words {
            if !prefix.is_empty() {
                prefix.push(' ');
            }
            prefix.push_str(w);
            *counts.entry(prefix.clone()).or_default() += 1;
        }
    }
    counts
}

/// The first ASCII letter or digit of each word, lowercased, so the key is easy to type: `git commit -m` is `gcm`. A word that is
/// a path counts from its last component.
fn initials(expansion: &str) -> String {
    expansion
        .split(' ')
        .filter_map(|w| {
            let base = w.rsplit('/').find(|s| !s.is_empty()).unwrap_or(w);
            base.chars().find(char::is_ascii_alphanumeric)
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Rank the candidates in `entries`. `abbrs` is the current config: a candidate it already
/// expands to is left out, and no proposed key reuses one of its keys. No key is a word the
/// history runs as a command, as an alias or a function would be. `on_path` says whether a
/// key would hide a command.
pub fn suggest(
    entries: &[String],
    abbrs: &AbbrSet,
    min_count: usize,
    on_path: impl Fn(&str) -> bool,
) -> Vec<Suggestion> {
    let counts = count_prefixes(entries);
    // A prefix always followed by the same next word is covered by the longer one.
    let mut longest_child: HashMap<&str, usize> = HashMap::new();
    for (text, &count) in &counts {
        if let Some((parent, _)) = text.rsplit_once(' ') {
            let c = longest_child.entry(parent).or_default();
            *c = (*c).max(count);
        }
    }
    // An expansion with a cursor marker, such as `git commit -m "%"`, covers the commands that
    // start with its literal words before the marker, `git commit -m`.
    let existing: HashSet<String> = abbrs
        .iter()
        .flat_map(|(_, _, e)| {
            let before = e.has_cursor().then(|| literal_words(e.split().0).join(" "));
            std::iter::once(e.text().to_owned()).chain(before)
        })
        .collect();
    // A first word the user runs is an alias, function or command; a key must not hide it.
    let typed: HashSet<&str> =
        entries.iter().filter_map(|e| e.split([' ', '\t', '\n']).find(|w| !w.is_empty())).collect();
    let mut candidates: Vec<(&str, usize, String)> = counts
        .iter()
        .filter(|&(text, &count)| {
            count >= min_count.max(1)
                && longest_child.get(text.as_str()) != Some(&count)
                && !existing.contains(text)
        })
        .map(|(text, &count)| (text.as_str(), count, initials(text)))
        .filter(|(text, _, key)| !key.is_empty() && saved_per_use(text, key) >= MIN_SAVED_PER_USE)
        .collect();
    // Highest saving first; ties by expansion, so the output is stable.
    candidates.sort_by(|a, b| {
        let score = |c: &(&str, usize, String)| c.1 * saved_per_use(c.0, &c.2);
        score(b).cmp(&score(a)).then_with(|| a.0.cmp(b.0))
    });

    let mut taken: HashSet<String> = abbrs.iter().map(|(_, k, _)| k.to_string()).collect();
    let mut out = Vec::new();
    for (text, count, base) in candidates {
        let free =
            |k: &str| !taken.contains(k) && !SHELL_WORDS.contains(&k) && !typed.contains(k) && !on_path(k);
        let Some(key) = std::iter::once(base.clone())
            .chain((2..=9).map(|n| format!("{base}{n}")))
            .find(|k| free(k) && saved_per_use(text, k) >= MIN_SAVED_PER_USE)
        else {
            continue;
        };
        let (Ok(parsed), Ok(expansion)) = (Key::parse(&key), Expansion::literal(text)) else {
            continue;
        };
        let saved = count * saved_per_use(text, &key);
        taken.insert(key);
        out.push(Suggestion { key: parsed, expansion, count, saved });
    }
    out.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.expansion.text().cmp(b.expansion.text())));
    out
}

/// Characters saved each time `key` and a space replace `expansion`: the expansion's length,
/// less the key and the space that expands it.
fn saved_per_use(expansion: &str, key: &str) -> usize {
    expansion.chars().count().saturating_sub(key.chars().count() + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abbr::Scope;

    fn entries(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|s| (*s).to_owned()).collect()
    }

    fn keys(s: &[Suggestion]) -> Vec<(&str, &str, usize)> {
        s.iter().map(|s| (s.key.as_str(), s.expansion.text(), s.count)).collect()
    }

    #[test]
    fn parses_plain_lines() {
        assert_eq!(parse_history(b"ls -la\ngit status\n\n"), ["ls -la", "git status"]);
    }

    #[test]
    fn parses_extended_lines() {
        let h = b": 1700000000:0;git status\n: 1700000001:12;cargo test\n";
        assert_eq!(parse_history(h), ["git status", "cargo test"]);
    }

    #[test]
    fn keeps_a_command_that_only_looks_like_a_header() {
        assert_eq!(parse_history(b": not a header\n: 1:x;y\n"), [": not a header", ": 1:x;y"]);
    }

    #[test]
    fn joins_multi_line_entries() {
        let h = b": 1700000000:0;for f in a b\\\ndo echo $f\\\ndone\nls\n";
        assert_eq!(parse_history(h), ["for f in a b\ndo echo $f\ndone", "ls"]);
    }

    #[test]
    fn unmetafies_non_ascii() {
        // "日" is E6 97 A5; zsh writes 0x97 as Meta followed by 0x97 ^ 32.
        let h = [b"echo \xe6".as_slice(), &[META, 0x97 ^ 32], b"\xa5\n"].concat();
        assert_eq!(parse_history(&h), ["echo 日"]);
    }

    #[test]
    fn literal_words_stop_at_syntax_and_assignments() {
        assert_eq!(literal_words("git commit -m \"fix\""), ["git", "commit", "-m"]);
        assert_eq!(literal_words("ls *.rs"), ["ls"]);
        assert_eq!(literal_words("cat a | grep b"), ["cat", "a"]);
        assert!(literal_words("FOO=1 make").is_empty());
        assert_eq!(literal_words("make FOO=1"), ["make", "FOO=1"]);
        assert_eq!(literal_words("a b c d e f g h"), ["a", "b", "c", "d", "e", "f"]);
    }

    #[test]
    fn initials_take_the_first_letter_of_each_word() {
        assert_eq!(initials("git commit -m"), "gcm");
        assert_eq!(initials("docker compose up -d"), "dcud");
        assert_eq!(initials("./bin/rails test"), "rt");
        assert_eq!(initials("Make --All"), "ma");
        assert_eq!(initials("echo 日本 x"), "ex");
    }

    #[test]
    fn ranks_by_characters_saved() {
        let mut lines = vec!["git commit -m \"a\""; 10];
        lines.extend(["docker compose up -d"; 4]);
        lines.extend(["git status"; 3]);
        let s = suggest(&entries(&lines), &AbbrSet::default(), 3, |_| false);
        assert_eq!(
            keys(&s),
            [("gcm", "git commit -m", 10), ("dcud", "docker compose up -d", 4), ("gs", "git status", 3)]
        );
        // 10 × (13 − 3 − 1), and `git` alone saves 1 per use, under the minimum.
        assert_eq!(s[0].saved, 90);
    }

    #[test]
    fn a_prefix_shared_by_different_commands_surfaces() {
        let lines = ["kubectl get pods", "kubectl get svc", "kubectl get nodes"];
        let s = suggest(&entries(&lines), &AbbrSet::default(), 3, |_| false);
        // `kubectl` is always followed by `get`, so only the longer prefix is proposed.
        assert_eq!(keys(&s), [("kg", "kubectl get", 3)]);
    }

    #[test]
    fn min_count_filters_rare_commands() {
        let lines = ["terraform plan", "terraform plan"];
        assert!(suggest(&entries(&lines), &AbbrSet::default(), 3, |_| false).is_empty());
        assert_eq!(suggest(&entries(&lines), &AbbrSet::default(), 2, |_| false).len(), 1);
    }

    #[test]
    fn leaves_out_expansions_already_in_the_config() {
        let mut abbrs = AbbrSet::default();
        abbrs.insert(Scope::Command, Key::parse("st").unwrap(), Expansion::parse("git status").unwrap());
        let s = suggest(&entries(&["git status"; 5]), &abbrs, 3, |_| false);
        assert!(s.is_empty(), "{s:?}");
    }

    #[test]
    fn proposes_another_key_on_a_collision() {
        let mut abbrs = AbbrSet::default();
        abbrs.insert(Scope::Global, Key::parse("gs").unwrap(), Expansion::parse("| grep -s").unwrap());
        let mut lines = vec!["git status"; 5];
        lines.extend(["go source"; 4]);
        lines.extend(["grep -rn"; 3]);
        let s = suggest(&entries(&lines), &abbrs, 3, |k| k == "gr");
        assert_eq!(keys(&s), [("gs2", "git status", 5), ("gs3", "go source", 4), ("gr2", "grep -rn", 3)]);
    }

    #[test]
    fn skips_shell_builtins_as_keys() {
        let s = suggest(&entries(&["cargo doc --open"; 3]), &AbbrSet::default(), 3, |_| false);
        assert_eq!(keys(&s), [("cdo", "cargo doc --open", 3)]);
        let s = suggest(&entries(&["cargo doc"; 3]), &AbbrSet::default(), 3, |_| false);
        assert_eq!(keys(&s), [("cd2", "cargo doc", 3)]);
    }

    #[test]
    fn a_percent_stays_literal() {
        let s = suggest(&entries(&["date +%Y-%m"; 3]), &AbbrSet::default(), 3, |_| false);
        assert_eq!(s[0].expansion.to_raw(), "date +%%Y-%%m");
        assert!(!s[0].expansion.has_cursor());
    }

    #[test]
    fn a_stray_meta_byte_does_not_join_lines() {
        // Raw UTF-8 "ă" is C4 83; zsh splits lines before it unmetafies, so the newline stays.
        let h = "echo ă\nmake test\n".as_bytes();
        assert_eq!(parse_history(h), ["echo ă", "make test"]);
    }

    #[test]
    fn parses_a_negative_elapsed_time() {
        assert_eq!(parse_history(b": 1700000000:-3;terraform plan\n"), ["terraform plan"]);
    }

    #[test]
    fn leaves_out_entries_that_are_not_utf8() {
        assert_eq!(parse_history(b"cat caf\xe9.txt\ncat caf\xe8.txt\nls\n"), ["ls"]);
    }

    #[test]
    fn a_control_character_ends_the_prefix() {
        assert_eq!(literal_words("echo hi x\x1bc"), ["echo", "hi"]);
    }

    #[test]
    fn skips_rarer_zsh_builtins_as_keys() {
        let s = suggest(&entries(&["rsync -e host -a src host2"; 3]), &AbbrSet::default(), 3, |_| false);
        assert_eq!(keys(&s), [("rehash2", "rsync -e host -a src host2", 3)]);
    }

    #[test]
    fn an_expansion_with_a_cursor_covers_its_literal_words() {
        let mut abbrs = AbbrSet::default();
        let e = Expansion::parse("git commit -m \"%\"").unwrap();
        abbrs.insert(Scope::Command, Key::parse("gcm").unwrap(), e);
        let s = suggest(&entries(&["git commit -m \"fix\""; 5]), &abbrs, 3, |_| false);
        assert!(s.is_empty(), "{s:?}");
    }

    #[test]
    fn a_key_does_not_hide_a_command_the_history_runs() {
        let mut lines = vec!["gcm"; 3];
        lines.extend(["git commit -m \"wip\""; 5]);
        let s = suggest(&entries(&lines), &AbbrSet::default(), 3, |_| false);
        assert_eq!(keys(&s), [("gcm2", "git commit -m", 5)]);
    }
}
