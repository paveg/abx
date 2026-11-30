//! The zsh script that `abx init zsh` prints.
//!
//! Expansion on a keypress runs only zsh builtins and parameter expansion: no fork, no
//! subshell, no external command. The script holds the abbreviations in associative arrays and
//! mirrors the rules in `line.rs`, using the tables emitted from there.

use std::fmt::Write as _;
use std::path::Path;

use crate::abbr::{AbbrSet, Scope};
use crate::line::{KEYWORDS, PRECOMMANDS, SEPARATORS};

/// Quote `s` as one zsh word whose value is exactly `s`. Everything sits inside single quotes,
/// and each `'` is written as `'\''`. A quoted run never holds `''`, so the word reads the same
/// with or without the `RC_QUOTES` option.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// What the precmd hook needs to regenerate the cache and reload it in every open shell.
pub struct Sync<'a> {
    pub config: &'a Path,
    pub cache: &'a Path,
    pub bin: &'a Path,
}

/// The `.zshrc` snippet. It sources the cache and runs abx only when the cache is missing; the
/// cached script's precmd hook handles a config that changed since.
pub const LOADER: &str = r##"# abx: fish-style abbreviations. Sources the cached script and runs abx only
# when the cache is missing; the script regenerates itself when the config changes.
() {
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
}
"##;

const WIDGETS: &str = r##"
  # Status 0 when $1, the text before the word, puts the word in command position. Reads the
  # words after the last separator. Assignments, keywords, and precommands with their options
  # keep command position. Any other word ends it. s says what comes next: c a command,
  # o an option of the precommand or a command, a the argument of the last option.
  _abx_cmdpos() {
    local t s=c p IFS=$' \t'
    for t in ${=${1##*@SEPARATOR@}}; do
      case $s in
        (a) s=o; continue ;;
        (o)
          case $t in
            (--) s=c; continue ;;
            (--*) continue ;;
            (-*)
              # The first letter that takes an argument takes the rest of the word, or the next
              # word when it is the last letter.
              t=${t#-}
              [[ -n $p && -n $t && -z ${t#*${~p}} ]] && s=a
              continue ;;
          esac ;;
      esac
      s=c
      case $t in
@PRECOMMANDS@
        (@KEYWORDS@) ;;
        ([[:alpha:]_]*=*) [[ ${${t%%=*}%+} != *[^[:alnum:]_]* ]] || return 1 ;;
        (*) return 1 ;;
      esac
    done
    [[ $s != a ]]
  }

  # Expand the word left of the cursor. Status 0: expanded. 1: left alone.
  # 2: expanded and the cursor moved to the marker, so the trigger key is dropped.
  _abx_expand() {
    emulate -L zsh
    local w=${LBUFFER##*@WORD_END@}
    [[ -n $w ]] || return 1
    local pre=${LBUFFER[1,${#LBUFFER}-${#w}]} v r
    integer m=0
    if (( ${+_abx_cmd[$w]} )) && _abx_cmdpos "$pre"; then
      v=${_abx_cmd[$w]}
      if (( ${+_abx_cmd_r[$w]} )); then r=${_abx_cmd_r[$w]}; m=1; fi
    elif (( ${+_abx_glo[$w]} )); then
      v=${_abx_glo[$w]}
      if (( ${+_abx_glo_r[$w]} )); then r=${_abx_glo_r[$w]}; m=1; fi
    else
      return 1
    fi
    # zsh's own lexer: the last word differs from $w inside a quote or after an escaped blank.
    # Assign to an array first: a one-word ${(z)...} nested in ${...[-1]} is a scalar, so it would index a character.
    local -a lex
    lex=(${(z)LBUFFER})
    [[ ${lex[-1]} == "$w" ]] || return 1
    LBUFFER=$pre$v
    (( m )) || return 0
    RBUFFER=$r$RBUFFER
    return 2
  }

  # An expansion inserts the key as typed. A key that does not expand runs the widget it had
  # before abx loaded, so magic-space still expands history.
  _abx_widget_expand() {
    _abx_expand
    case $? in
      (0) zle .self-insert ;;
      (1) zle ${_abx_next[$KEYS]:-.self-insert} ;;
    esac
  }

  _abx_widget_space() {
    LBUFFER+=' '
  }

  _abx_widget_accept() {
    _abx_expand
    (( $? == 2 )) || zle $_abx_accept -- "$@"
  }

  if [[ -o interactive ]] && (( ! ${+_abx_bound} )); then
    typeset -g _abx_bound=1
    zmodload zsh/zleparameter 2>/dev/null
    zle -N abx-expand _abx_widget_expand
    zle -N abx-literal-space _abx_widget_space
    # Wrap accept-line by name so plugins that wrap it keep working.
    case ${widgets[accept-line]-} in
      (user:*)
        zle -N _abx_orig_accept_line ${widgets[accept-line]#user:}
        typeset -g _abx_accept=_abx_orig_accept_line ;;
      (*)
        typeset -g _abx_accept=.accept-line ;;
    esac
    zle -N accept-line _abx_widget_accept
    # Record what each trigger key runs in the main keymap. A builtin widget such as magic-space
    # is recorded by its dot name: plugins that wrap every widget also wrap abx-expand, so they
    # would otherwise run twice. This subshell is the only process abx starts at startup.
    typeset -gA _abx_next
    local line w k km
    for line in ${(f)"$(for k in ' ' ';' '|' '&'; do bindkey -M main $k; done)"}; do
      w=${line##* } k=${line[2]}
      [[ $line == \"?\"\ * && $w != (abx-expand|undefined-key) ]] && (( ${+widgets[$w]} )) || continue
      (( ${+widgets[.$w]} )) && w=.$w
      _abx_next[$k]=$w
    done
    for km in emacs viins; do
      for k in ' ' ';' '|' '&'; do
        bindkey -M $km $k abx-expand
      done
      bindkey -M $km '^ ' abx-literal-space
    done
    for k in ' ' ';' '|' '&'; do
      bindkey -M isearch $k self-insert
    done
  fi
"##;

const SYNC: &str = r##"
  # Before each prompt: regenerate the cache if the config or abx changed, then reload it if
  # this shell runs an older generation. Costs a few stat calls and one short read.
  _abx_sync() {
    emulate -L zsh
    if [[ ! -e $_abx_cache || $_abx_conf -nt $_abx_cache || $_abx_bin -nt $_abx_cache ]]; then
      local bin=$_abx_bin
      [[ -x $bin ]] || bin=abx
      ABX_CONFIG=$_abx_conf $bin init zsh --output $_abx_cache || return 0
    fi
    local head
    { IFS= read -r head <$_abx_cache; } 2>/dev/null
    [[ $head == "# abx $_abx_gen" ]] || source $_abx_cache
  }
  (( ${precmd_functions[(Ie)_abx_sync]} )) || precmd_functions+=(_abx_sync)
"##;

/// The whole script. The first line, `# abx <generation>`, changes whenever anything below it
/// changes; the precmd hook compares it to decide whether to reload.
pub fn script(abbrs: &AbbrSet, sync: Option<&Sync>) -> String {
    let mut body = String::with_capacity(4096 + abbrs.len() * 64);
    body.push_str("() {\n  emulate -L zsh\n  typeset -gA _abx_cmd _abx_cmd_r _abx_glo _abx_glo_r\n");
    for (scope, name) in [(Scope::Command, "_abx_cmd"), (Scope::Global, "_abx_glo")] {
        let mut left = format!("  {name}=(\n");
        let mut right = format!("  {name}_r=(\n");
        for (key, expansion) in abbrs.scope(scope) {
            let (l, r) = expansion.split();
            let key = quote(key.as_str());
            let _ = writeln!(left, "    {key} {}", quote(l));
            if expansion.has_cursor() {
                let _ = writeln!(right, "    {key} {}", quote(r));
            }
        }
        body.push_str(&left);
        body.push_str("  )\n");
        body.push_str(&right);
        body.push_str("  )\n");
    }
    body.push_str(&widgets());
    if let Some(sync) = sync {
        let path = |p: &Path| quote(&p.to_string_lossy());
        let _ = write!(
            body,
            "\n  typeset -g _abx_conf={} _abx_cache={} _abx_bin={}\n",
            path(sync.config),
            path(sync.cache),
            path(sync.bin)
        );
        body.push_str(SYNC);
    }
    body.push_str("}\n");

    let generation = fnv1a(body.as_bytes());
    format!(
        "# abx {generation:016x}\n# Generated by abx {}. Do not edit: abx regenerates this file.\ntypeset -g _abx_gen={generation:016x}\n{body}",
        env!("CARGO_PKG_VERSION")
    )
}

/// The widget functions, with the line rules from `line.rs` filled in.
fn widgets() -> String {
    let separators: String = SEPARATORS.iter().collect();
    let blank_separators: String = SEPARATORS.iter().filter(|c| !c.is_whitespace()).collect();
    let precommands: Vec<String> = PRECOMMANDS
        .iter()
        .map(|p| {
            let letters = p.options_with_argument;
            let pattern = if letters.is_empty() { quote("") } else { quote(&format!("[{letters}]")) };
            format!("        ({}) s=o p={pattern} ;;", quote(p.name))
        })
        .collect();
    let keywords: Vec<String> = KEYWORDS.iter().map(|k| quote(k)).collect();
    WIDGETS
        .replace("@WORD_END@", &format!("[[:space:]{}]", quote(&blank_separators)))
        .replace("@SEPARATOR@", &format!("[{}]", quote(&separators)))
        .replace("@PRECOMMANDS@", &precommands.join("\n"))
        .replace("@KEYWORDS@", &keywords.join("|"))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abbr::{Expansion, Key};
    use proptest::prelude::*;
    use std::collections::BTreeMap;
    use std::process::Command;

    /// zsh's reading of a word made of single-quoted runs and `\'`, with and without RC_QUOTES.
    fn unquote(word: &str, rc_quotes: bool) -> Option<String> {
        let mut out = String::new();
        let mut chars = word.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\'' => loop {
                    match chars.next()? {
                        '\'' if rc_quotes && chars.peek() == Some(&'\'') => {
                            chars.next();
                            out.push('\'');
                        }
                        '\'' => break,
                        c => out.push(c),
                    }
                },
                '\\' => out.push(chars.next()?),
                _ => return None,
            }
        }
        Some(out)
    }

    proptest! {
        #[test]
        fn quote_round_trips_with_and_without_rc_quotes(s in "[^\0]*") {
            let q = quote(&s);
            prop_assert_eq!(unquote(&q, false), Some(s.clone()));
            prop_assert_eq!(unquote(&q, true), Some(s.clone()));
        }

        #[test]
        fn quote_round_trips_through_shell_metacharacters(s in "['\"`$\\\\%!*?\\[\\]{}()|&;<> \n\ta-z]*") {
            let q = quote(&s);
            prop_assert_eq!(unquote(&q, false), Some(s.clone()));
            prop_assert_eq!(unquote(&q, true), Some(s.clone()));
        }
    }

    /// A real POSIX shell reads `'...'\''...'` the same way zsh does without RC_QUOTES.
    #[test]
    fn quote_round_trips_through_a_real_shell() {
        let Ok(probe) = Command::new("sh").arg("-c").arg("true").status() else {
            eprintln!("skipping: no sh");
            return;
        };
        assert!(probe.success());
        let samples = [
            "",
            "'",
            "''",
            "a'b",
            "it's",
            "$HOME",
            "`id`",
            "$(id)",
            "\"q\"",
            "\\",
            "\\'",
            "%%",
            "!!",
            "a\nb",
            "\t",
            "*?[x]",
            "日本語",
            "'\\''",
            "end'",
        ];
        let script: String = samples.iter().map(|s| format!("printf '%s\\0' {}\n", quote(s))).collect();
        let out = Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert!(out.status.success());
        let got: Vec<&str> = std::str::from_utf8(&out.stdout).unwrap().split_terminator('\0').collect();
        assert_eq!(got, samples);
    }

    /// Read back `name=( 'k' 'v' ... )` blocks from the generated script.
    fn arrays(script: &str) -> BTreeMap<String, BTreeMap<String, String>> {
        let mut arrays = BTreeMap::new();
        let mut rest = script;
        while let Some(start) = rest.find("  _abx_") {
            let after = &rest[start + 2..];
            let Some(open) = after.find("=(\n") else { break };
            let name = &after[..open];
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                rest = &after[open..];
                continue;
            }
            let block = &after[open + 3..];
            let mut map = BTreeMap::new();
            let mut words = Vec::new();
            let mut i = 0;
            let bytes = block.as_bytes();
            loop {
                while bytes[i] == b' ' || bytes[i] == b'\n' {
                    i += 1;
                }
                if bytes[i] == b')' {
                    break;
                }
                let mut j = i;
                loop {
                    if bytes[j] == b'\'' {
                        j += 1 + block[j + 1..].find('\'').unwrap() + 1;
                    } else if bytes[j] == b'\\' {
                        j += 2;
                    } else {
                        break;
                    }
                }
                words.push(unquote(&block[i..j], false).unwrap());
                i = j;
            }
            for pair in words.chunks(2) {
                map.insert(pair[0].clone(), pair[1].clone());
            }
            arrays.insert(name.to_owned(), map);
            rest = &block[i..];
        }
        arrays
    }

    fn sample() -> AbbrSet {
        let mut set = AbbrSet::default();
        let mut add = |scope, k: &str, e: &str| {
            set.insert(scope, Key::parse(k).unwrap(), Expansion::parse(e).unwrap());
        };
        add(Scope::Command, "gs", "git status");
        add(Scope::Command, "gcm", "git commit -m \"%\"");
        add(Scope::Command, "q", "echo 'it'\\''s' $HOME `id` 100%% \n done");
        add(Scope::Global, "G", "| grep");
        add(Scope::Global, "*", "%x");
        set
    }

    #[test]
    fn script_defines_left_and_right_parts_per_scope() {
        let a = arrays(&script(&sample(), None));
        let map = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
        };
        assert_eq!(
            a["_abx_cmd"],
            map(&[
                ("gs", "git status"),
                ("gcm", "git commit -m \""),
                ("q", "echo 'it'\\''s' $HOME `id` 100% \n done")
            ])
        );
        assert_eq!(a["_abx_cmd_r"], map(&[("gcm", "\"")]));
        assert_eq!(a["_abx_glo"], map(&[("G", "| grep"), ("*", "")]));
        assert_eq!(a["_abx_glo_r"], map(&[("*", "x")]));
    }

    #[test]
    fn generation_line_tracks_content() {
        let a = script(&sample(), None);
        assert_eq!(a, script(&sample(), None), "output must be deterministic");
        let mut changed = sample();
        changed.insert(Scope::Command, Key::parse("gd").unwrap(), Expansion::parse("git diff").unwrap());
        let b = script(&changed, None);
        let head = |s: &str| s.lines().next().unwrap().to_owned();
        assert!(head(&a).starts_with("# abx "));
        assert_ne!(head(&a), head(&b));
        let generation = head(&a)["# abx ".len()..].to_owned();
        assert!(a.contains(&format!("typeset -g _abx_gen={generation}\n")));
    }

    #[test]
    fn sync_hook_only_with_a_cache() {
        let sync = Sync {
            config: Path::new("/c/it's.toml"),
            cache: Path::new("/x/init.zsh"),
            bin: Path::new("/b/abx"),
        };
        assert!(!script(&sample(), None).contains("_abx_sync"));
        let s = script(&sample(), Some(&sync));
        assert!(s.contains("precmd_functions+=(_abx_sync)"));
        assert!(s.contains(&format!("_abx_conf={}", quote("/c/it's.toml"))));
    }

    #[test]
    fn tables_from_line_rs_are_emitted() {
        let s = script(&AbbrSet::default(), None);
        assert!(s.contains("local w=${LBUFFER##*[[:space:]';|&(']}\n"));
        assert!(s.contains("for t in ${=${1##*[';|&(\n']}}; do\n"));
        assert!(s.contains("        ('sudo') s=o p='[CDRTUacgprtu]' ;;\n"));
        assert!(s.contains("        ('noglob') s=o p='' ;;\n"));
        assert!(s.contains("        ('if'|'then'|'else'|'elif'|'do'|'while'|'until'|'!'|'{'|'time') ;;\n"));
    }
}
