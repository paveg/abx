//! What `abx setup` and `abx doctor` read in `.zshrc`: where it loads abx, and what comes after.
//! zsh reads bytes, so a line that is not UTF-8 is decoded lossily for matching, and spans stay
//! byte offsets into the file.

use std::borrow::Cow;
use std::ops::Range;

use crate::zsh;

pub const BEGIN: &str = "# >>> abx >>>";
pub const END: &str = "# <<< abx <<<";

/// The loader as `abx setup --write` puts it in `.zshrc`, between markers that let a later run
/// find and update it.
pub fn block() -> String {
    format!("{BEGIN}\n{}{END}\n", zsh::LOADER)
}

/// One line of `.zshrc`.
pub struct Line<'a> {
    /// Counted from 1.
    pub number: usize,
    /// The byte range in the file, newline included.
    pub span: Range<usize>,
    /// The text without its newline, decoded lossily.
    pub text: Cow<'a, str>,
}

pub fn lines(zshrc: &[u8]) -> impl Iterator<Item = Line<'_>> {
    zshrc.split_inclusive(|b| *b == b'\n').zip(1..).scan(0, |end, (bytes, number)| {
        let start = *end;
        *end += bytes.len();
        let text = String::from_utf8_lossy(bytes.strip_suffix(b"\n").unwrap_or(bytes));
        Some(Line { number, span: start..*end, text })
    })
}

/// The simple commands on one line of shell code, each as its words with quotes removed. A
/// comment ends the line. `;`, `&` and `|` end a command, so `&&` and `||` do too. A quote left open
/// at the end of the line ends there.
pub fn commands(line: &str) -> Vec<Vec<String>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\r' => words.extend(word.take()),
            '#' if word.is_none() => break,
            ';' | '&' | '|' => {
                words.extend(word.take());
                if !words.is_empty() {
                    commands.push(std::mem::take(&mut words));
                }
            }
            '\\' => word.get_or_insert_default().extend(chars.next()),
            '\'' | '"' | '`' => {
                let w = word.get_or_insert_default();
                // $'...' reads backslash escapes; a plain '...' reads none.
                let escapes = c != '\'' || w.ends_with('$') && w.pop().is_some();
                while let Some(q) = chars.next() {
                    match q {
                        _ if q == c => break,
                        '\\' if escapes => w.extend(chars.next()),
                        _ => w.push(q),
                    }
                }
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    if !words.is_empty() {
        commands.push(words);
    }
    commands
}

/// Where `.zshrc` loads abx: a marker block from `abx setup`, or else the first line that runs
/// `abx init zsh`, such as the loader pasted from `abx init zsh --print-loader`. Comments never
/// count.
pub struct Loader {
    pub managed: bool,
    pub span: Range<usize>,
    /// Whether it loads abx. A marker block whose lines are all comments does not, but `abx setup
    /// --write` still updates it in place.
    pub live: bool,
}

pub fn find_loader(zshrc: &[u8]) -> Option<Loader> {
    let mut begin = None;
    let mut block = None;
    for line in lines(zshrc) {
        match (line.text.trim(), &mut begin) {
            (BEGIN, _) => begin = Some((line.span.start, false)),
            (END, Some((start, live))) => {
                block = Some(Loader { managed: true, span: *start..line.span.end, live: *live });
                break;
            }
            (_, Some((_, live))) => *live |= !commands(&line.text).is_empty(),
            _ => {}
        }
    }
    if block.as_ref().is_some_and(|b| b.live) {
        return block;
    }
    let runs_init = |words: &Vec<String>| words[0] != "alias" && words.join(" ").contains("abx init zsh");
    lines(zshrc)
        .find(|line| commands(&line.text).iter().any(runs_init))
        .map(|line| Loader { managed: false, span: line.span, live: true })
        .or(block)
}

/// Whether a `.zshrc` line can change what Space, `;`, `|` or `&` run: a `bindkey` of one of
/// them, or loading oh-my-zsh, whose key bindings set Space to magic-space.
pub fn rebinds_trigger(line: &str) -> bool {
    const KEYS: &[&str] = &["' '", "\" \"", "';'", "\";\"", "'|'", "\"|\"", "'&'", "\"&\""];
    let line = line.trim_start();
    !line.starts_with('#')
        && ((line.starts_with("bindkey") && KEYS.iter().any(|k| line.contains(k)))
            || line.contains("oh-my-zsh.sh"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        commands(line).iter().map(|c| c.join(",")).collect()
    }

    #[test]
    fn commands_split_on_separators_and_drop_quotes_and_comments() {
        assert_eq!(words("a 'b c' \"d e\" f\\ g # h"), ["a,b c,d e,f g"]);
        assert_eq!(words("[[ -o x ]] && bindkey ' ' w; y|z"), ["[[,-o,x,]]", "bindkey, ,w", "y", "z"]);
        assert_eq!(words("echo $# ${#x} a#b '#' ''#c"), ["echo,$#,${#x},a#b,#,#c"]);
        assert_eq!(words("bindkey $' ' x $'\\'' \"\\\"\""), ["bindkey, ,x,',\""]);
        assert_eq!(words("  # only a comment"), Vec::<String>::new());
        assert_eq!(words("echo 'open"), ["echo,open"]);
    }

    #[test]
    fn finds_the_marker_block_before_an_unmanaged_loader() {
        let text = format!("abx init zsh --output x\n{}", block());
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(l.managed && l.live);
        assert_eq!(&text[l.span], block());
        let text = "# abx init zsh\neval \"$(abx init zsh)\"\nfoo\n";
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(!l.managed);
        assert_eq!(&text[l.span], "eval \"$(abx init zsh)\"\n");
        assert!(find_loader(b"# abx init zsh\n").is_none());
    }

    #[test]
    fn a_commented_out_block_is_found_but_does_not_load_abx() {
        let text = format!("{BEGIN}\n# eval \"$(abx init zsh)\"\n{END}\n");
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(l.managed && !l.live);
        let with_line = format!("{text}abx init zsh --output x\n");
        let l = find_loader(with_line.as_bytes()).unwrap();
        assert!(!l.managed && l.live, "a live line wins over a dead block");
        assert!(find_loader(b"alias r='abx init zsh'\nx=1 # abx init zsh\n").is_none());
    }

    #[test]
    fn lines_keep_byte_spans_around_invalid_utf8() {
        let text = b"a\xe9\nabx init zsh\n";
        let l = find_loader(text).unwrap();
        assert_eq!(l.span, 3..text.len());
        let numbers: Vec<usize> = lines(text).map(|l| l.number).collect();
        assert_eq!(numbers, [1, 2]);
    }

    #[test]
    fn spots_lines_that_rebind_trigger_keys() {
        for line in ["bindkey ' ' magic-space", "  bindkey -M emacs \"|\" x", "source $ZSH/oh-my-zsh.sh"] {
            assert!(rebinds_trigger(line), "{line}");
        }
        for line in ["bindkey '^ ' x", "# bindkey ' ' x", "bindkey -e", "echo ' '"] {
            assert!(!rebinds_trigger(line), "{line}");
        }
    }
}
