//! The zsh script that `abx init zsh` prints.
//!
//! Expansion on a keypress runs only zsh builtins and parameter expansion: no fork, no
//! subshell, no external command. The script holds the abbreviations in associative arrays and
//! mirrors the rules in `line.rs`, using the tables emitted from there.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::abbr::{AbbrSet, Expansion, Key, Scope, layered};
use crate::config::{Dirs, Options, Style};
use crate::line::{CONTROL_OPERATORS, KEYWORDS, PRECOMMANDS, SEPARATORS};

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

/// `s` as one shell word: as is when it holds only characters no shell treats as syntax,
/// otherwise quoted. For commands that abx prints for a person to copy.
pub fn word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+' | '=' | ',' | '/' | ':' | '@')
        });
    if plain { s.to_owned() } else { quote(s) }
}

/// What the precmd hook needs: the cache to rebuild, and the identity of the abx and the config
/// the script is built from, from [`identity`].
pub struct Sync<'a> {
    pub cache: &'a Path,
    pub identity: &'a str,
}

/// The `.zshrc` snippet. It sources the cache and runs abx only when the cache is missing; the
/// cached script's precmd hook handles a config that changed since.
///
/// A cache from an abx before the identity check sets no `_abx_id`, and its hook compares
/// modification times, which miss a Nix upgrade. The loader replaces it, unless the abx on PATH
/// is the one that built it (`_abx_bin`), as after a rollback: then rebuilding would only write
/// the same kind of cache again, at every startup.
pub const LOADER: &str = r##"# abx: fish-style abbreviations. Sources the cached script and runs abx only
# when the cache is missing or older; the script regenerates itself when the config changes.
() {
  emulate -L zsh -o no_hash_dirs -o no_nomatch
  local cache=${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh exe==abx
  [[ -r $cache ]] || abx init zsh --output $cache || return
  source $cache
  (( ${+_abx_id} )) || [[ $exe == '=abx' || $exe:A == ${_abx_bin-} ]] ||
    { abx init zsh --output $cache && source $cache }
}
"##;

/// The cache file the loader uses: `${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh`, read the way
/// zsh reads that expansion, where an empty variable counts as unset. It is made absolute the way
/// `abx init zsh --output` makes the path the loader passes, so both name the file alike.
pub fn cache_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))?;
    std::path::absolute(dir.join("abx/init.zsh")).ok()
}

/// The generation a script was built with, from its first line, `# abx <generation>`.
pub fn generation(script: &str) -> Option<&str> {
    let line = script.lines().next()?.strip_prefix("# abx ")?;
    line.split(' ').next()
}

/// The identity a cache was built for, from its first line, `# abx <generation> <identity>`.
pub fn recorded_identity(script: &str) -> Option<&str> {
    Some(script.lines().next()?.strip_prefix("# abx ")?.split_once(' ')?.1)
}

/// What the precmd hook compares to decide whether the cache is current: the [`file_id`] of the
/// abx binary, then of the config.
pub fn identity(bin: &Path, config: &Path) -> String {
    format!("{} {}", file_id(bin), file_id(config))
}

/// The file at `path`, symlinks followed, as the fields of zsh's `zstat` that `_abx_sync` keeps,
/// in its order: device, inode, mode, links, owner, group, device type, size, and the modification
/// and change times in whole seconds. `-` when it cannot be read. Any write, rename, chmod or
/// touch changes the change time, and another file at the same path has another inode.
pub fn file_id(path: &Path) -> String {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(m) = std::fs::metadata(path) else { return "-".to_owned() };
    let (dev, ino, mode, nlink, uid, gid) = (m.dev(), m.ino(), m.mode(), m.nlink(), m.uid(), m.gid());
    format!("{dev} {ino} {mode} {nlink} {uid} {gid} {} {} {} {}", m.rdev(), m.size(), m.mtime(), m.ctime())
}

/// [`quote`] for a path, byte for byte. A path that is not UTF-8 becomes one `$'...'` word, with
/// each byte outside printable ASCII, and each `'` and `\`, written as `\xHH`.
pub fn quote_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    if let Some(s) = p.to_str() {
        return quote(s);
    }
    let mut out = String::from("$'");
    for &b in p.as_os_str().as_bytes() {
        if (b.is_ascii_graphic() || b == b' ') && b != b'\'' && b != b'\\' {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "\\x{b:02x}");
        }
    }
    out.push('\'');
    out
}

const WIDGETS: &str = r##"
  # Status 0 when lex[1,$1], zsh's lexer's words before the word in the caller's lex, put the
  # word in command position. A control operator starts a command. Assignments, keywords, and precommands with
  # their options keep command position, a redirection skips its file, and any other word ends
  # it. s says what comes next: c a command, o an option of the precommand or a command, a the
  # argument of the last option, n an argument, k a keyword or an argument after ]] or )), f and
  # l the NAME and word list of for, r the count of repeat. x is the
  # open region: 1 [[ ]], 2 (( )), 3 an array assignment or a for word list. r: the next word is
  # a redirection's file.
  # The walk visits only words that can change the state: array searches jump over a region to
  # its closing word, and over arguments to the next word that starts a command or a region, or
  # to the last control operator k when no word on the way could open a region. So a long line
  # costs a few searches, not a step per word. c matches a control operator, e also () and ((,
  # and o a word that may open a region.
  # Set z to the index of the ) that closes the array whose first word is at $1. After a newline
  # in an array, ${(z)} splits a glob group such as (a|b) into words, so a ( or name=( word
  # nests. Past the end when it is still open.
  _abx_close() {
    integer a=$1 b=1 g
    while (( b )); do
      z=${lex[(ib:a:)\)]} g=${lex[(ib:a:)(\(|*=\()]}
      if (( g < z )); then b+=1 a=g+1; else b=b-1 a=z+1; fi
      (( z <= $#lex )) || return
    done
  }
  _abx_cmdpos() {
    local t u s=c p q l c=@CONTROL_PATTERN@ e=@STOP_PATTERN@ o='(\[\[|\(\(|*=\(|\()'
    integer x=0 r=0 n=$1 i j k m f g h z
    i=1
    if (( n > 2 )); then
      # Start after the last control operator j that no region spans. In valid shell only &&
      # and || sit inside [[ ]], and only ; (or a newline) inside (( )), an array or a for
      # NAME ( ) word list, so j's kind says which regions to check. Of each kind, the last
      # opener before j closes last, so a few searches tell whether j is inside one; if it is,
      # step back before that opener.
      k=${lex[(Ib:n:)$~c]}
      j=k
      while (( j )); do
        h=0
        case $lex[j] in
          ('&&'|'||')
            g=${lex[(Ib:j:)\[\[]}
            (( g )) && f=g h=${lex[(ib:g:)\]\]]} ;;
          (';')
            # A newline inside [[ ]] is a ; word too.
            if [[ $LBUFFER == *$'\n'* ]]; then
              g=${lex[(Ib:j:)\[\[]}
              (( g )) && f=g h=${lex[(ib:g:)\]\]]}
            fi
            g=${lex[(Ib:j:)\(\(]}
            (( g )) && { m=${lex[(ib:g:)\)\)]}; (( m > h )) && f=g h=m }
            g=${lex[(Ib:j:)(for|foreach|select)]}
            # The word list is a ( word, or a word that ${(z)} began with ( and ended at ;.
            if (( g )) && [[ $lex[g+2] == \(* && $lex[g+2] != \(*\) ]]; then
              m=${lex[(ib:g+3:)\)]}
              (( m > h )) && f=g h=m
            fi
            g=${lex[(Ib:j:)*=\(]}
            if (( g )) && [[ $LBUFFER == *$'\n'* ]]; then
              # After a newline inside an array, ${(z)} splits name=( and ( words, so arrays
              # can nest and the last one need not be the outermost: go over the outermost
              # arrays from the start, each jumping to its closing ), to find one spanning j.
              g=${lex[(i)*=\(]}
              while (( g < j )); do
                _abx_close $(( g + 1 ))
                (( z > j )) && break
                g=${lex[(ib:z:)*=\(]}
              done
              (( g < j && z > h )) && f=g h=z
            elif (( g )); then
              _abx_close $(( g + 1 ))
              (( z > h )) && f=g h=z
            fi ;;
        esac
        (( h < j )) && { i=j+1; break }
        # A bounded number of steps back; past that, walk from the start, which costs one pass.
        (( ++r > 16 )) && break
        j=${lex[(Ib:f:)$~c]}
      done
      r=0
      m=0
    fi
    for (( ; i <= n; i++ )); do
      if (( x )); then
        case $x in
          (1) j=${lex[(ib:i:)\]\]]} ;;
          (2) j=${lex[(ib:i:)\)\)]} ;;
          (*) _abx_close i; j=z ;;
        esac
        (( j <= n )) || return 1
        (( x == 3 )) || s=k
        x=0 i=j
        continue
      fi
      t=$lex[i]
      case $t in
        # () after name= is an empty array, else a function's body follows.
        ('()') [[ $lex[i-1] == *= ]] || s=c r=0; continue ;;
        (@CONTROL@) s=c r=0; continue ;;
        ('((') x=2; continue ;;
        # zsh's lexer splits off this ( only where it starts a subshell, or for NAME's word list.
        ('(')
          if (( i > 2 )) && [[ $lex[i-2] == (for|foreach|select) ]] &&
            [[ i -eq 3 || $lex[i-3] == ($~c|\(|\)|\{|\!|then|else|elif|do|if|while|until|time|coproc) ]]; then
            x=3
          fi
          s=c r=0; continue ;;
      esac
      if (( r )); then r=0; continue; fi
      # f: the NAME after for; l: a word list that ${(z)} kept in one word, such as (c d) after
      # another short for, or in.
      case $s in
        # k: right after ]] or )), where a keyword such as { or then starts the body.
        (k)
          case $t in
            (@KEYWORDS@) s=c; continue ;;
          esac
          s=n ;;
        (f) s=l; continue ;;
        (r) s=c; continue ;;
        (l)
          # A word list that ${(z)} ended early at ; runs on to its own ) word.
          if [[ $t == \(*\) ]]; then s=c
          elif [[ $t == \(* ]]; then s=c x=3
          else s=n; fi
          continue ;;
      esac
      # ${(z)} makes a name=( word only for an array, even as an argument (repeat 3 a=(x)).
      if [[ $s == n && $t == *=\( ]]; then x=3; continue; fi
      if [[ $s == n ]]; then
        # m caches the next region opener, so a long line is searched once, not per command.
        (( m >= i )) || m=${lex[(ib:i:)$~o]}
        if (( k > i && m > k )); then
          i=k-1
        else
          j=${lex[(ib:i:)$~e]}
          (( j <= n )) || return 1
          i=j-1
        fi
        continue
      fi
      case $t in
        (*[\<\>]*)
          # Digits, then only operator characters, but not the glob <->.
          u=${t#${t%%[^0-9]*}}
          [[ $u == *[^\<\>\&\|\!-]* || $t == '<->' ]] || { r=1; continue } ;;
      esac
      case $s in
        (a) s=o; continue ;;
        (o)
          case $t in
            (--) s=c; continue ;;
            (--*) [[ -n $l && $t == ${~l} ]] && s=n; continue ;;
            (-*)
              # The first letter that takes an argument takes the rest of the word, or the next
              # word when it is the last letter. A stop letter before it ends command position.
              t=${t#-} u=$t
              [[ -n $p ]] && u=${t%%${~p}*}
              if [[ -n $q && $u == *${~q}* ]]; then
                s=n
              elif [[ -n $p && -n $t && -z ${t#*${~p}} ]]; then
                s=a
              fi
              continue ;;
          esac ;;
      esac
      s=c
      case $t in
@PRECOMMANDS@
        (@KEYWORDS@|'(') ;;
        (for|foreach|select) s=f ;;
        (repeat) s=r ;;
        ('[[') x=1 ;;
        ([[:alpha:]_]*=*)
          # name[key]=value sets an element.
          u=${${t%%=*}%+}
          [[ $u == *\[*\] ]] && u=${u%%\[*}
          if [[ $u == *[^[:alnum:]_]* ]]; then
            s=n
          elif [[ $t == "${t%%=*}=(" ]]; then
            x=3
          fi ;;
        ('(('*'))') s=k ;;
        (*) s=n ;;
      esac
    done
    [[ $s == [co] ]] && (( ! x && ! r ))
  }

  # Expand the word left of the cursor. Status 0: expanded. 1: left alone.
  # 2: expanded and the cursor moved to the marker, so the trigger key is dropped.
  # $1 is key when a trigger key calls and the expansion may be highlighted, or peek to only
  # check: status 0 and REPLY set to the length of the word when it would expand.
  # Only at the primary prompt, not on a continuation line or in vared, and only when the word
  # ends at the cursor: a word character right of it would join the expansion.
  _abx_expand() {
    emulate -L zsh
    [[ $CONTEXT == start && $RBUFFER != @WORD_CHAR@* ]] || return 1
    local w=${LBUFFER##*@WORD_END@}
    [[ -n $w ]] && (( ${+_abx_cmd[$w]} || ${+_abx_glo[$w]} )) || return 1
    local pre=${LBUFFER[1,${#LBUFFER}-${#w}]} v r
    integer m=0
    # zsh's own lexer: the last word differs from $w inside a quote or after an escaped blank.
    # Assign to an array first: a one-word ${(z)...} nested in ${...[-1]} is a scalar, so it would index a character.
    local -a lex
    lex=(${(z)LBUFFER})
    [[ ${lex[-1]} == "$w" ]] || return 1
    if (( ${+_abx_cmd[$w]} )) && _abx_cmdpos $(( $#lex - 1 )); then
      v=${_abx_cmd[$w]}
      if (( ${+_abx_cmd_r[$w]} )); then r=${_abx_cmd_r[$w]}; m=1; fi
    elif (( ${+_abx_glo[$w]} )) && [[ ${lex[(I)\(\(]} -le ${lex[(I)\)\)]} ]]; then
      # Not inside an open for ((, whose words ${(z)} splits at ;.
      v=${_abx_glo[$w]}
      if (( ${+_abx_glo_r[$w]} )); then r=${_abx_glo_r[$w]}; m=1; fi
    else
      return 1
    fi
@PEEK@    LBUFFER=$pre$v
@MARK_EXPANDED@    (( m )) || return 0
    RBUFFER=$r$RBUFFER
    return 2
  }

  # An expansion inserts the key as typed. A key that does not expand runs the widget it had
  # before abx loaded, so magic-space still expands history. Without the highlight hook, nothing
  # would remove a highlight, so the key asks for one only when the hook is installed.
  _abx_widget_expand() {
    _abx_expand ${_abx_hooked+key}
    case $? in
      (0) zle .self-insert ;;
      (1)
        (( ${+_abx_next} )) || _abx_next_init
        zle ${_abx_next[$KEYS]:-.self-insert} ;;
    esac
  }

  # Record what each trigger key ran before abx, from the _abx_prev keymap. A builtin widget such
  # as magic-space is recorded by its dot name: plugins that wrap every widget also wrap
  # abx-expand, so they would otherwise run twice. bindkey can only print, so its output goes
  # through a temp file: $(<file) and zf_rm run in this shell, so even this one-time read forks
  # nothing.
  _abx_next_init() {
    emulate -L zsh
    typeset -gA _abx_next
    local line w k f=${TMPPREFIX:-/tmp/zsh}abx.$$
    { for k in ' ' ';' '|' '&'; do bindkey -M _abx_prev $k; done } >| $f 2>/dev/null
    local -a lines=(${(f)"$(<$f)"})
    zmodload -F zsh/files b:zf_rm 2>/dev/null && zf_rm -f -- $f
    for line in $lines; do
      w=${line##* } k=${line[2]}
      [[ $line == \"?\"\ * && $w != (abx-expand|undefined-key) ]] && (( ${+widgets[$w]} )) || continue
      (( ${+widgets[.$w]} )) && w=.$w
      _abx_next[$k]=$w
    done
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
    # A copy of the main keymap as it was before abx binds its keys. The first key that does not
    # expand reads from it what to run (_abx_next_init), so loading does no I/O.
    bindkey -N _abx_prev main
    local k km
    for km in emacs viins; do
      for k in ' ' ';' '|' '&'; do
        bindkey -M $km $k abx-expand
      done
    done
    for k in ' ' ';' '|' '&'; do
      bindkey -M isearch $k self-insert
    done
  fi
"##;

/// Placed in `_abx_expand` when `highlight_pending` is on.
const PEEK: &str = r##"    if [[ $1 == peek ]]; then
      REPLY=${#w}
      return 0
    fi
"##;

/// Placed in `_abx_expand` when `highlight_expanded` is on. `@STYLE@` is the style.
const MARK_EXPANDED: &str = r##"    if [[ $1 == key ]]; then
      # Applied by _abx_redraw: zle stretches a region whose end is where the key gets inserted.
      _abx_mark="${#pre} $(( ${#pre} + ${#v} + ${#r} )) @STYLE@ memo=abx"
      _abx_hl=1 _abx_hl_keep=1
    fi
"##;

/// The pre-redraw hook, installed only when a highlight option is on. abx's `region_highlight`
/// entries carry `memo=abx`, so entries from other plugins stay put.
const REDRAW: &str = r##"
  # Before each redraw: keep a fresh expansion's highlight for this redraw only, then replace
  # abx's region_highlight entries.
  typeset -gi _abx_hl _abx_hl_keep
  typeset -g _abx_mark
  _abx_redraw() {
    emulate -L zsh
    if (( _abx_hl_keep )); then
      region_highlight=("${(@)region_highlight:#*memo=abx}" "$_abx_mark")
      _abx_hl_keep=0
      return 0
    fi
    if (( _abx_hl )); then
      region_highlight=("${(@)region_highlight:#*memo=abx}")
      _abx_hl=0
    fi
@PENDING@    return 0
  }
  # memo= in region_highlight needs zsh 5.9. add-zle-hook-widget chains with other hooks.
  if [[ -o interactive ]] && (( ! ${+_abx_hooked} )) && autoload -Uz is-at-least add-zle-hook-widget &&
    is-at-least 5.9; then
    typeset -g _abx_hooked=1
    zle -N _abx_redraw
    add-zle-hook-widget line-pre-redraw _abx_redraw
  fi
"##;

/// Placed in `_abx_redraw` when `highlight_pending` is on. `@STYLE@` is the style.
const PENDING: &str = r##"    local REPLY
    if _abx_expand peek; then
      region_highlight+=("$(( CURSOR - REPLY )) $CURSOR @STYLE@ memo=abx")
      _abx_hl=1
    fi
"##;

/// With every highlight off: remove the hook a reload left from a config that had one on.
const UNHOOK: &str = r##"
  if (( ${+_abx_hooked} )); then
    unset _abx_hooked
    add-zle-hook-widget -d line-pre-redraw _abx_redraw
    zle -D _abx_redraw
  fi
"##;

/// The precmd hook, installed only in a script written to a cache. Before each prompt, the first
/// one included, it compares the abx that running `abx` would run and the config that abx would
/// read with the files the script was built from, as [`identity`] records them, and the cache file
/// with the one it last saw (`_abx_cid`). When nothing changed, this is a PATH lookup and three
/// stat calls. Otherwise it reads the cache's first line and:
///
/// - sources the cache when it was built for these files and is not the script this shell runs,
///   as after another shell or `abx init --output` rebuilt it;
/// - rebuilds it with that abx and sources it, when it was built for other files and the abx or the
///   config changed since this shell loaded its script. A failed rebuild is not retried, in this
///   shell (`_abx_tried`) or any other (the identity in `<cache>.failed`), until a file changes
///   again, so its error shows once;
/// - else keeps the script this shell runs: another shell rebuilt the cache for its own config.
///
/// - zsh/stat loads at the first prompt, not when the script is sourced; without it, nothing is
///   checked. `no_hash_dirs` keeps `=abx` from hashing every PATH directory.
/// - `=abx` is the file typing `abx` runs, a wrapper, a shim or a hashed path included. The hook
///   exports it as `_abx_exe`, which `abx init --output` records and `abx doctor` checks when this
///   shell started them, so all three compare the same file. Passing it in the environment rather
///   than as an option keeps the rebuild working with an older abx after a rollback.
/// - abx reads only exported variables, so only exported ones count. A relative `ABX_CONFIG`
///   names a file in the directory where the shell loaded abx (`_abx_pwd`). The hook makes it
///   absolute, so `abx add` and `abx doctor` read that file too after a `cd`.
/// - The identity takes every zstat field but the access time and the block counts, which change
///   on their own; [`file_id`] writes the same fields. For the cache, the inode is enough: every
///   write is a new file renamed over the old one. The first prompt takes the cache as the shell
///   loaded it.
///
/// Comments stay here, not in the script: zsh lexes them at every startup, about 1.3 µs a line.
const SYNC: &str = r##"
  _abx_sync() {
    emulate -L zsh -o no_hash_dirs -o no_nomatch
    (( ${+_abx_stat} )) || { zmodload -F zsh/stat b:zstat 2>/dev/null; typeset -gi _abx_stat=$(( ! $? )) }
    local exe==abx c=$HOME/.config/abx/config.toml id cid=- head failed
    (( _abx_stat )) && [[ $exe != '=abx' ]] || return 0
    [[ $exe == $_abx_exe ]] || typeset -gx _abx_exe=$exe
    if [[ ${(t)ABX_CONFIG} == *export* && -n $ABX_CONFIG ]]; then
      [[ $ABX_CONFIG == /* ]] || ABX_CONFIG=$_abx_pwd/$ABX_CONFIG
      c=$ABX_CONFIG
    elif [[ ${(t)XDG_CONFIG_HOME} == *export* && $XDG_CONFIG_HOME == /* ]]; then
      c=$XDG_CONFIG_HOME/abx/config.toml
    fi
    builtin zstat -A _abx_st -- $exe || return 0
    id="${(j: :)_abx_st[1,8]} ${(j: :)_abx_st[10,11]}"
    [[ -e $c ]] && builtin zstat -A _abx_st -- $c && id+=" ${(j: :)_abx_st[1,8]} ${(j: :)_abx_st[10,11]}" || id+=' -'
    [[ -e $_abx_cache ]] && builtin zstat -A _abx_st +inode -- $_abx_cache && cid=$_abx_st
    [[ $id == ($_abx_id|$_abx_tried) && $cid == ${_abx_cid:=$cid} ]] && return 0
    typeset -g _abx_cid=$cid
    { IFS= read -r head <$_abx_cache; } 2>/dev/null
    if [[ $head == "# abx $_abx_gen $id" ]]; then
      _abx_id=$id
      return 0
    elif [[ $head != "# abx "*" $id" ]]; then
      [[ $id == ($_abx_id|$_abx_tried) ]] && return 0
      typeset -g _abx_tried=$id
      { IFS= read -r failed <$_abx_cache.failed; } 2>/dev/null
      [[ $failed != $id ]] || return 0
      ABX_CONFIG=$c $exe init zsh --output $_abx_cache || { { print -r -- $id >| $_abx_cache.failed; } 2>/dev/null; return 0 }
      builtin zstat -A _abx_st +inode -- $_abx_cache && _abx_cid=$_abx_st
    fi
    source $_abx_cache
  }
  (( ${precmd_functions[(Ie)_abx_sync]} )) || precmd_functions+=(_abx_sync)
"##;

/// The whole script. The first line, `# abx <generation>`, changes whenever anything below it
/// changes but the paths and identity a cache records; the precmd hook and `abx doctor` compare
/// it. With a [`Sync`], the first line ends with the identity, and the script installs the precmd
/// hook.
pub fn script(abbrs: &AbbrSet, dirs: &Dirs, options: &Options, sync: Option<&Sync>) -> String {
    let mut body = String::with_capacity(4096 + abbrs.len() * 64);
    body.push_str("() {\n  emulate -L zsh\n  typeset -gA _abx_cmd _abx_cmd_r _abx_glo _abx_glo_r\n");
    if dirs.is_empty() {
        for scope in [Scope::Command, Scope::Global] {
            tables(&mut body, scope_name(scope), "", abbrs.scope(scope).iter(), abbrs.scope(scope).iter());
        }
        body.push_str(NO_DIRS);
    } else {
        dir_tables(&mut body, abbrs, dirs);
    }
    body.push_str(&widgets(options));
    if sync.is_some() {
        body.push_str(SYNC);
    }
    body.push_str("}\n");

    let generation = fnv1a(body.as_bytes());
    let mut out = format!("# abx {generation:016x}");
    if let Some(sync) = sync {
        let _ = write!(out, " {}", sync.identity);
    }
    let _ = write!(
        out,
        "\n# Generated by abx {}. Do not edit: abx regenerates this file.\ntypeset -gx _abx_gen={generation:016x} _abx_pid=$$\n",
        env!("CARGO_PKG_VERSION")
    );
    if let Some(sync) = sync {
        let _ = writeln!(
            out,
            "typeset -g _abx_cache={} _abx_id={} _abx_pwd=${{_abx_pwd:-$PWD}}",
            quote_path(sync.cache),
            quote(sync.identity)
        );
    }
    out.push_str(&body);
    out
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Command => "_abx_cmd",
        Scope::Global => "_abx_glo",
    }
}

/// Write `{name}{suffix}`, each key and the text left of its cursor marker from `left`, and
/// `{name}_r{suffix}`, each key with a marker and the text right of it from `right`.
fn tables<'a>(
    out: &mut String,
    name: &str,
    suffix: &str,
    left: impl Iterator<Item = (&'a Key, &'a Expansion)>,
    right: impl Iterator<Item = (&'a Key, &'a Expansion)>,
) {
    let _ = writeln!(out, "  {name}{suffix}=(");
    for (key, expansion) in left {
        let _ = writeln!(out, "    {} {}", quote(key.as_str()), quote(expansion.split().0));
    }
    let _ = writeln!(out, "  )\n  {name}_r{suffix}=(");
    for (key, expansion) in right.filter(|(_, e)| e.has_cursor()) {
        let _ = writeln!(out, "    {} {}", quote(key.as_str()), quote(expansion.split().1));
    }
    out.push_str("  )\n");
}

/// The tables for a config with `dir` entries. Table 0 holds the abbreviations without a dir;
/// table i, for the i-th directory in `_abx_dirs`, holds what applies inside it: its left side
/// only where that differs from table 0, which `_abx_chdir` adds to a copy of table 0, and its
/// right side in full, because a key without a marker there must drop the base's right side.
fn dir_tables(out: &mut String, base: &AbbrSet, dirs: &Dirs) {
    out.push_str("  typeset -ga _abx_dirs=(\n");
    for dir in dirs.keys() {
        // `/` is written empty, so that `$d/` is the prefix every path inside it starts with.
        let _ = writeln!(out, "    {}", quote(dir.path().trim_end_matches('/')));
    }
    out.push_str("  )\n");
    let mut names = Vec::new();
    for i in 0..=dirs.len() {
        for scope in [Scope::Command, Scope::Global] {
            names.push(format!("{0}_{i} {0}_r_{i}", scope_name(scope)));
        }
    }
    let _ = writeln!(out, "  typeset -gA {}", names.join(" "));
    for scope in [Scope::Command, Scope::Global] {
        let map = base.scope(scope);
        tables(out, scope_name(scope), "_0", map.iter(), map.iter());
    }
    for (i, dir) in dirs.keys().enumerate() {
        let merged = layered(base, dirs, dir.path());
        for scope in [Scope::Command, Scope::Global] {
            let (b, m) = (base.scope(scope), merged.scope(scope));
            let changed = m.iter().filter(|(k, e)| b.get(*k).is_none_or(|be| be.split().0 != e.split().0));
            tables(out, scope_name(scope), &format!("_{}", i + 1), changed, m.iter());
        }
    }
    out.push_str(CHDIR);
}

/// Picks the tables for `$PWD`: the innermost directory in `_abx_dirs` that holds it, or table 0.
/// Runs when the script is sourced, on every `cd`, and at each prompt for a `cd -q` or `pushd -q`,
/// which skip chpwd; it returns at once while `$PWD` is unchanged, and copies only when the choice
/// changes.
/// The keystroke path reads `_abx_cmd` and the other active tables as before.
const CHDIR: &str = r##"  _abx_chdir() {
    emulate -L zsh
    [[ $PWD == $_abx_dpwd ]] && return 0
    typeset -g _abx_dpwd=$PWD
    local d n
    integer i j
    for (( j = $#_abx_dirs; j; j-- )); do
      d=$_abx_dirs[j]
      [[ $PWD == "$d" || $PWD == "$d"/* ]] && { i=j; break }
    done
    (( i == _abx_dir )) && return 0
    _abx_dir=$i
    for n in _abx_cmd _abx_glo; do
      set -A $n "${(@kvP)${:-${n}_0}}" "${(@kvP)${:-${n}_$i}}"
      set -A ${n}_r "${(@kvP)${:-${n}_r_$i}}"
    done
  }
  typeset -gi _abx_dir=-1
  typeset -g _abx_dpwd=
  _abx_chdir
  (( ${chpwd_functions[(Ie)_abx_chdir]} )) || chpwd_functions+=(_abx_chdir)
  (( ${precmd_functions[(Ie)_abx_chdir]} )) || precmd_functions+=(_abx_chdir)
"##;

/// Without `dir` entries: remove the hook a reload left from a config that had them.
const NO_DIRS: &str = r##"  if (( ${+functions[_abx_chdir]} )); then
    chpwd_functions=(${chpwd_functions:#_abx_chdir})
    precmd_functions=(${precmd_functions:#_abx_chdir})
    unfunction _abx_chdir
  fi
"##;

/// The widget functions, with the line rules from `line.rs` filled in, and the highlight hook
/// when an option turns it on. Placeholders that start a line take whole lines or nothing.
fn widgets(options: &Options) -> String {
    let blank_separators: String = SEPARATORS.iter().filter(|c| !c.is_whitespace()).collect();
    // Right of the cursor, a `(` would join the word: `gs()` defines a function.
    let right_separators: String = blank_separators.chars().filter(|&c| c != '(').collect();
    let precommands: Vec<String> = PRECOMMANDS
        .iter()
        .map(|p| {
            if !p.runs_command {
                return format!("        ({}) s=n ;;", quote(p.name));
            }
            let class =
                |letters: &str| if letters.is_empty() { quote("") } else { quote(&format!("[{letters}]")) };
            let long = if p.stop_long_options.is_empty() {
                quote("")
            } else {
                quote(&format!("({})", p.stop_long_options.join("|")))
            };
            format!(
                "        ({}) s=o p={} q={} l={long} ;;",
                quote(p.name),
                class(p.options_with_argument),
                class(p.stop_options)
            )
        })
        .collect();
    let keywords: Vec<String> = KEYWORDS.iter().map(|k| quote(k)).collect();
    let styled = |template: &str, style: Option<&Style>| {
        style.map_or_else(String::new, |style| template.replace("@STYLE@", style.as_str()))
    };
    let pending = options.highlight_pending.as_ref();
    let expanded = options.highlight_expanded.as_ref();
    let mut out = WIDGETS
        .replace("@WORD_END@", &format!("[[:space:]{}]", quote(&blank_separators)))
        // A character right of the cursor that continues the word: not a blank, `;`, `|`, `&` or
        // the `)` that closes a group.
        .replace("@WORD_CHAR@", &format!("[^[:space:]{}]", quote(&format!("{right_separators})"))))
        .replace("@CONTROL_PATTERN@", &control_pattern(&[]))
        .replace("@STOP_PATTERN@", &stop_pattern())
        .replace("@CONTROL@", &CONTROL_OPERATORS.iter().map(|o| quote(o)).collect::<Vec<_>>().join("|"))
        .replace("@PRECOMMANDS@", &precommands.join("\n"))
        .replace("@KEYWORDS@", &keywords.join("|"))
        .replace("@PEEK@", if pending.is_some() { PEEK } else { "" })
        .replace("@MARK_EXPANDED@", &styled(MARK_EXPANDED, expanded));
    if pending.is_some() || expanded.is_some() {
        out.push_str(&REDRAW.replace("@PENDING@", &styled(PENDING, pending)));
    } else {
        out.push_str(UNHOOK);
    }
    out
}

/// [`CONTROL_OPERATORS`] other than `()`, and `extra`, as one quoted zsh pattern, for
/// `${lex[(I)$~c]}`. `()` is left out: after `name=` it is an empty array.
/// Words where a walk over arguments stops: control operators, `()`, `((`, `(` and a `name=(`
/// array opener.
fn stop_pattern() -> String {
    let control = control_pattern(&["()", "((", "("]);
    format!("{}|*=\\()'", control.strip_suffix(")'").expect("a quoted group"))
}

fn control_pattern(extra: &[&str]) -> String {
    let ops: Vec<String> = CONTROL_OPERATORS
        .iter()
        .filter(|o| **o != "()")
        .chain(extra)
        .map(|o| o.replace('|', "\\|").replace('(', "\\(").replace(')', "\\)"))
        .collect();
    quote(&format!("({})", ops.join("|")))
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
        let a = arrays(&script(&sample(), &Dirs::new(), &Options::default(), None));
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
    fn dir_tables_hold_base_and_per_directory_changes() {
        let mut shop = AbbrSet::default();
        shop.insert(Scope::Command, Key::parse("gs").unwrap(), Expansion::parse("git status").unwrap());
        shop.insert(Scope::Command, Key::parse("gcm").unwrap(), Expansion::parse("git commit").unwrap());
        shop.insert(Scope::Command, Key::parse("t").unwrap(), Expansion::parse("bin/rails test %").unwrap());
        let dirs = Dirs::from([(crate::abbr::Dir::parse("/src/shop/", None).unwrap(), shop)]);
        let s = script(&sample(), &dirs, &Options::default(), None);
        let a = arrays(&s);
        let keys = |name: &str| a[name].keys().cloned().collect::<Vec<_>>();
        assert_eq!(
            a["_abx_cmd_0"],
            arrays(&script(&sample(), &Dirs::new(), &Options::default(), None))["_abx_cmd"]
        );
        // Same left side as the base: gs is left out. gcm's left side changed, t is new.
        assert_eq!(keys("_abx_cmd_1"), ["gcm", "t"]);
        assert_eq!(a["_abx_cmd_1"]["t"], "bin/rails test ");
        // The right side is complete, without the base's gcm marker.
        assert_eq!(keys("_abx_cmd_r_1"), ["t"]);
        assert_eq!(keys("_abx_glo_1"), Vec::<String>::new());
        assert_eq!(keys("_abx_glo_r_1"), ["*"]);
        assert!(s.contains("  typeset -ga _abx_dirs=(\n    '/src/shop'\n  )\n"), "{s}");
        assert!(s.contains("chpwd_functions+=(_abx_chdir)"));
        // `cd -q` skips chpwd, so the prompt checks `$PWD` too.
        assert!(s.contains("precmd_functions+=(_abx_chdir)"));
        assert!(!script(&sample(), &Dirs::new(), &Options::default(), None).contains("chpwd_functions+="));
    }

    #[test]
    fn generation_line_tracks_content() {
        let a = script(&sample(), &Dirs::new(), &Options::default(), None);
        assert_eq!(
            a,
            script(&sample(), &Dirs::new(), &Options::default(), None),
            "output must be deterministic"
        );
        let mut changed = sample();
        changed.insert(Scope::Command, Key::parse("gd").unwrap(), Expansion::parse("git diff").unwrap());
        let b = script(&changed, &Dirs::new(), &Options::default(), None);
        let head = |s: &str| s.lines().next().unwrap().to_owned();
        assert!(head(&a).starts_with("# abx "));
        assert_ne!(head(&a), head(&b));
        let generation = head(&a)["# abx ".len()..].to_owned();
        assert_eq!(super::generation(&a), Some(generation.as_str()));
        assert!(
            a.contains(&format!("typeset -gx _abx_gen={generation} _abx_pid=$$\n")),
            "abx doctor reads it"
        );
    }

    #[test]
    fn sync_hook_only_with_a_cache() {
        let sync = Sync { cache: Path::new("/x/it's.zsh"), identity: "1 2 3 4 5 6 7 8 9 10 -" };
        let plain = script(&sample(), &Dirs::new(), &Options::default(), None);
        assert!(!plain.contains("_abx_sync"));
        assert_eq!(recorded_identity(&plain), None);
        let s = script(&sample(), &Dirs::new(), &Options::default(), Some(&sync));
        assert!(s.contains("precmd_functions+=(_abx_sync)"));
        assert!(s.contains(&format!(
            "typeset -g _abx_cache={} _abx_id='1 2 3 4 5 6 7 8 9 10 -' _abx_pwd=${{_abx_pwd:-$PWD}}\n",
            quote("/x/it's.zsh")
        )));
        assert_eq!(recorded_identity(&s), Some("1 2 3 4 5 6 7 8 9 10 -"));
        let moved =
            Sync { cache: Path::new("/y/init.zsh"), identity: "1 2 3 4 5 6 7 8 9 10 1 1 1 1 1 1 1 1 1 1" };
        let t = script(&sample(), &Dirs::new(), &Options::default(), Some(&moved));
        assert_eq!(generation(&s), generation(&t), "the generation covers the script, not what it records");
        assert_ne!(generation(&s), generation(&plain));
    }

    #[test]
    fn quote_path_keeps_every_byte() {
        use std::os::unix::ffi::OsStrExt as _;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/caf\xe9/it's \\ x"));
        assert_eq!(quote_path(path), r"$'/caf\xe9/it\x27s \x5c x'");
        assert_eq!(quote_path(Path::new("/a b/it's")), quote("/a b/it's"));
    }

    #[test]
    fn file_id_changes_with_the_file_at_a_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.toml");
        assert_eq!(file_id(&path), "-");
        std::fs::write(&path, "a").unwrap();
        let first = file_id(&path);
        assert_eq!(first.split(' ').count(), 10);
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert_eq!(file_id(&link), first, "symlinks are followed");
        let other = dir.path().join("other");
        std::fs::write(&other, "a").unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_ne!(file_id(&path), first, "another file at the same path");
    }

    fn options(src: &str) -> Options {
        crate::config::parse(Path::new("config.toml"), src).unwrap().options
    }

    #[test]
    fn highlighting_off_adds_no_hook_and_no_keystroke_work() {
        let s = script(&sample(), &Dirs::new(), &Options::default(), None);
        assert!(!s.contains("region_highlight"));
        assert!(!s.contains("add-zle-hook-widget line-pre-redraw"));
        assert!(
            s.contains("add-zle-hook-widget -d line-pre-redraw _abx_redraw"),
            "a reload must remove an old hook"
        );
    }

    #[test]
    fn each_highlight_option_adds_only_its_own_code() {
        let pending =
            script(&sample(), &Dirs::new(), &options("[options]\nhighlight_pending = \"fg=cyan\"\n"), None);
        assert!(pending.contains("add-zle-hook-widget line-pre-redraw _abx_redraw"));
        assert!(pending.contains("$CURSOR fg=cyan memo=abx\")"));
        assert!(pending.contains("if [[ $1 == peek ]]; then"));
        assert!(!pending.contains("if [[ $1 == key ]]; then"));

        let expanded =
            script(&sample(), &Dirs::new(), &options("[options]\nhighlight_expanded = true\n"), None);
        assert!(expanded.contains("add-zle-hook-widget line-pre-redraw _abx_redraw"));
        assert!(expanded.contains(")) bold memo=abx\"\n"));
        assert!(expanded.contains("if [[ $1 == key ]]; then"));
        assert!(!expanded.contains("_abx_expand peek"));
        assert_ne!(pending.lines().next(), expanded.lines().next(), "options change the generation");
    }

    #[test]
    fn tables_from_line_rs_are_emitted() {
        let s = script(&AbbrSet::default(), &Dirs::new(), &Options::default(), None);
        assert!(s.contains("local w=${LBUFFER##*[[:space:]';|&(']}\n"));
        assert!(s.contains(
            "        (';'|';;'|';&'|';|'|'&'|'&|'|'&!'|'|'|'|&'|'&&'|'||'|'()') s=c r=0; continue ;;\n"
        ));
        assert!(s.contains(
            "        ('sudo') s=o p='[CDRTUacgprtu]' q='[eKlv]' l='(--edit|--list|--validate|--remove-timestamp)' ;;\n"
        ));
        assert!(s.contains("        ('command') s=o p='' q='[vV]' l='' ;;\n"));
        assert!(s.contains("        ('builtin') s=n ;;\n"));
        assert!(s.contains("        ('noglob') s=o p='' q='' l='' ;;\n"));
        assert!(s.contains(
            "        ('if'|'then'|'else'|'elif'|'do'|'while'|'until'|'!'|'{'|'time'|'coproc'|'(') ;;\n"
        ));
    }
}
