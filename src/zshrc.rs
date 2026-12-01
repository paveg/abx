//! What `abx setup` and `abx doctor` read in `.zshrc`: where it loads abx, and what comes after.
//! zsh reads bytes, so a line that is not UTF-8 is decoded lossily for matching, and spans stay
//! byte offsets into the file.

use std::borrow::Cow;
use std::ops::Range;

use crate::line::{KEYWORDS, PRECOMMANDS};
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
/// `abx init zsh`, such as the loader pasted from `abx init zsh --print-loader`, or sources
/// `abx.plugin.zsh`, as the home-manager module does. Comments never count.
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
    let loads = |words: &Vec<String>| match command(words) {
        [source, file, ..] if (source == "source" || source == ".") && file.ends_with("abx.plugin.zsh") => {
            true
        }
        _ => words[0] != "alias" && words.join(" ").contains("abx init zsh"),
    };
    lines(zshrc)
        .find(|line| commands(&line.text).iter().any(loads))
        .map(|line| Loader { managed: false, span: line.span, live: true })
        .or(block)
}

/// Whether a `.zshrc` line can change what Space, `;`, `|` or `&` run: a command on it that binds
/// or removes one of them in a keymap abx binds, or that loads oh-my-zsh, whose key bindings set
/// Space to magic-space.
pub fn rebinds_trigger(line: &str) -> bool {
    commands(line).iter().any(|words| match command(words) {
        [name, args @ ..] if name == "bindkey" => binds_trigger(args),
        words => words.iter().any(|w| w.contains("oh-my-zsh.sh")),
    })
}

/// The words from the command name on, after keywords such as `then` and precommands such as
/// `builtin`.
fn command(words: &[String]) -> &[String] {
    let leading = words
        .iter()
        .take_while(|w| KEYWORDS.contains(&w.as_str()) || PRECOMMANDS.iter().any(|p| p.name == *w))
        .count();
    &words[leading..]
}

/// Whether `bindkey ARGS` binds or removes Space, `;`, `|` or `&` in `main`, `emacs` or `viins`,
/// the keymaps abx binds. Listing and keymap commands such as `-l` and `-N` bind nothing.
fn binds_trigger(args: &[String]) -> bool {
    let mut rest = args;
    let mut keymap = "main";
    let (mut remove, mut range) = (false, false);
    while let [arg, tail @ ..] = rest {
        let Some(letters) = arg.strip_prefix('-').filter(|l| !l.is_empty()) else { break };
        rest = tail;
        if letters == "-" {
            break;
        }
        // -M takes the keymap from the rest of the word, or else the next word.
        let (flags, named) = letters.split_once('M').map_or((letters, None), |(f, k)| (f, Some(k)));
        if flags.contains(|c| "ANlLdDp".contains(c)) {
            return false;
        }
        for flag in flags.chars() {
            match flag {
                'r' => remove = true,
                'R' => range = true,
                'a' => keymap = "vicmd",
                'e' => keymap = "emacs",
                'v' => keymap = "viins",
                _ => {}
            }
        }
        match named {
            Some("") => {
                keymap = rest.first().map_or("", String::as_str);
                rest = rest.get(1..).unwrap_or_default();
            }
            Some(name) => keymap = name,
            None => {}
        }
    }
    if !matches!(keymap, "main" | "emacs" | "viins") {
        return false;
    }
    // -r removes every key it names; otherwise the first word is the key and the next its widget.
    let keys = if remove { rest } else { rest.get(..1).unwrap_or_default() };
    keys.iter().any(|key| {
        const TRIGGERS: [char; 4] = [' ', ';', '|', '&'];
        let mut chars = key.chars();
        match (chars.next(), chars.next(), chars.next(), chars.next()) {
            (Some(c), None, ..) => TRIGGERS.contains(&c),
            (Some(from), Some('-'), Some(to), None) if range => {
                TRIGGERS.iter().any(|t| (from..=to).contains(t))
            }
            _ => false,
        }
    })
}

/// The lines before byte `end` that load zsh-syntax-highlighting, by `source`, a plugin manager
/// or oh-my-zsh's `plugins`. It wraps the widgets that exist when it loads, so it must load
/// after abx.
pub fn syntax_highlighting_before(zshrc: &[u8], end: usize) -> Vec<usize> {
    lines(zshrc)
        .take_while(|line| line.span.start < end)
        .filter(|line| commands(&line.text).iter().flatten().any(|w| w.contains("zsh-syntax-highlighting")))
        .map(|line| line.number)
        .collect()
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
    fn sourcing_the_plugin_counts_as_a_loader() {
        let text = "export ABX_CONFIG=/c\nsource /nix/store/x-abx/share/zsh/plugins/abx/abx.plugin.zsh\n";
        let l = find_loader(text.as_bytes()).unwrap();
        assert!(!l.managed && l.live);
        assert_eq!(&text[l.span], "source /nix/store/x-abx/share/zsh/plugins/abx/abx.plugin.zsh\n");
        assert!(find_loader(b". ~/abx/abx.plugin.zsh\n").is_some());
        assert!(find_loader(b"# source abx.plugin.zsh\nvim abx.plugin.zsh\n").is_none());
    }

    #[test]
    fn sourcing_abx_init_output_counts_as_a_loader() {
        for line in ["source <(abx init zsh)", ". =(abx init zsh)", "source <(abx init zsh) # abx"] {
            let text = format!("{line}\n");
            assert!(find_loader(text.as_bytes()).is_some_and(|l| l.live), "{line}");
        }
        assert!(find_loader(b"source ~/.zsh/aliases.zsh\n").is_none());
    }

    #[test]
    fn finds_zsh_syntax_highlighting_loaded_before_a_point() {
        let text = "# zsh-syntax-highlighting\nplugins=(\n  git\n  zsh-syntax-highlighting\n)\nzinit light zsh-users/zsh-syntax-highlighting\nsource x\n";
        assert_eq!(syntax_highlighting_before(text.as_bytes(), text.len()), [4, 6]);
        let end = text.find("zinit").unwrap();
        assert_eq!(syntax_highlighting_before(text.as_bytes(), end), [4]);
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
        for line in [
            "bindkey ' ' magic-space",
            "  bindkey -M emacs \"|\" x",
            "bindkey -Mviins ';' x",
            "bindkey -v -- '&' x",
            "[[ -o interactive ]] && bindkey \" \" magic-space",
            "if true; then builtin bindkey $' ' x; fi",
            "bindkey -r '^X' '|'",
            "bindkey -R ' '-'~' self-insert",
            "bindkey -s ' ' 'x'",
            "source $ZSH/oh-my-zsh.sh",
        ] {
            assert!(rebinds_trigger(line), "{line}");
        }
        for line in [
            "bindkey '^ ' x",
            "# bindkey ' ' x",
            "x=1 # bindkey ' ' x",
            "bindkey -e",
            "echo ' '",
            "bindkey -s '^G' 'git status'",
            "bindkey \"^[[1;5C\" \"forward-word\"",
            "bindkey ';x' y",
            "bindkey -M vicmd ' ' x",
            "bindkey -a ' ' x",
            "bindkey -Mvicmd '|' x",
            "bindkey -N mine ' '",
            "bindkey -R 'a'-'z' self-insert",
            "bindkey x ' '",
        ] {
            assert!(!rebinds_trigger(line), "{line}");
        }
    }
}
