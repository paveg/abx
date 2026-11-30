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

/// Where `.zshrc` loads abx: a marker block from `abx setup`, or else the first uncommented line
/// that runs `abx init zsh`, such as the loader pasted from `abx init zsh --print-loader`.
pub struct Loader {
    pub managed: bool,
    pub span: Range<usize>,
}

pub fn find_loader(zshrc: &[u8]) -> Option<Loader> {
    let mut begin = None;
    for line in lines(zshrc) {
        match line.text.trim() {
            BEGIN => begin = Some(line.span.start),
            END if begin.is_some() => {
                let start = begin.unwrap_or_default();
                return Some(Loader { managed: true, span: start..line.span.end });
            }
            _ => {}
        }
    }
    lines(zshrc)
        .find(|line| {
            let text = line.text.trim();
            !text.starts_with('#') && text.contains("abx init zsh")
        })
        .map(|line| Loader { managed: false, span: line.span })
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

    #[test]
    fn finds_the_marker_block_before_an_unmanaged_loader() {
        let text = format!("abx init zsh --output x\n{}", block());
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(l.managed);
        assert_eq!(&text[l.span], block());
        let text = "# abx init zsh\neval \"$(abx init zsh)\"\nfoo\n";
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(!l.managed);
        assert_eq!(&text[l.span], "eval \"$(abx init zsh)\"\n");
        assert!(find_loader(b"# abx init zsh\n").is_none());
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
