//! Onboarding. `abx setup` creates the config and adds the loader to `.zshrc`. `abx doctor`
//! checks that each piece is in place.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde_json::json;

use crate::config::{self, Config};
use crate::error::Error;
use crate::import;
use crate::ui::{self, BOLD, Paint, Status};
use crate::zsh;

const BEGIN: &str = "# >>> abx >>>";
const END: &str = "# <<< abx <<<";

/// The config `abx setup` creates: every example commented out, so it starts empty.
const EXAMPLE_CONFIG: &str = r#"# abx config: one [[abbr]] table per abbreviation.
# `abx add` and `abx rm` edit this file and keep your comments.
# Changes take effect at the next prompt. `abx schema` prints the full format.
#
# Expand gs to git status when it is the command:
# [[abbr]]
# key = "gs"
# expand = "git status"
#
# The first lone % marks where the cursor lands. Write %% for a literal %:
# [[abbr]]
# key = "gcm"
# expand = "git commit -m \"%\""
#
# A global abbreviation expands anywhere on the line, not only as the command:
# [[abbr]]
# key = "G"
# expand = "| grep"
# global = true
#
# Underline a word while Space would expand it. Needs zsh 5.9 or later:
# [options]
# highlight_pending = true
"#;

/// The loader as `abx setup --write` puts it in `.zshrc`, between markers that let a later run
/// find and update it.
fn block() -> String {
    format!("{BEGIN}\n{}{END}\n", zsh::LOADER)
}

/// `${ZDOTDIR:-$HOME}/.zshrc`.
fn zshrc_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    Some(var("ZDOTDIR").or_else(|| var("HOME"))?.join(".zshrc"))
}

/// `${ABBR_USER_ABBREVIATIONS_FILE:-${XDG_CONFIG_HOME:-$HOME/.config}/zsh-abbr/user-abbreviations}`.
fn zsh_abbr_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("ABBR_USER_ABBREVIATIONS_FILE").or_else(|| {
        let config = var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|h| h.join(".config")))?;
        Some(config.join("zsh-abbr/user-abbreviations"))
    })
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_owned(), source }
}

/// The file's text, or `None` when it does not exist.
fn read_optional(path: &Path) -> Result<Option<String>, Error> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path)(e)),
    }
}

/// Where `.zshrc` loads abx: a marker block from `abx setup`, or else the first uncommented line
/// that runs `abx init zsh`, such as the loader pasted from `abx init zsh --print-loader`.
struct Loader {
    managed: bool,
    span: Range<usize>,
}

fn find_loader(zshrc: &str) -> Option<Loader> {
    let lines = || {
        zshrc.split_inclusive('\n').scan(0, |end, line| {
            let start = *end;
            *end += line.len();
            Some((start..*end, line.trim()))
        })
    };
    let mut begin = None;
    for (span, line) in lines() {
        if line == BEGIN {
            begin = Some(span.start);
        } else if let (END, Some(start)) = (line, begin) {
            return Some(Loader { managed: true, span: start..span.end });
        }
    }
    lines()
        .find(|(_, line)| !line.starts_with('#') && line.contains("abx init zsh"))
        .map(|(span, _)| Loader { managed: false, span })
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum LoaderState {
    /// `.zshrc` already loads abx.
    Present,
    /// `.zshrc` does not load abx, and `--write` was not given.
    Missing,
    Added,
    /// The marker block held an older loader and was replaced.
    Updated,
}

/// What importing the zsh-abbr user file would do, counted without writing.
#[derive(Serialize)]
#[serde(untagged)]
enum ZshAbbr {
    Plan { path: PathBuf, abbreviations: usize, new: usize, conflicts: usize },
    Unreadable { path: PathBuf, error: serde_json::Value },
}

fn plan_zsh_abbr(config: &Config) -> Result<Option<ZshAbbr>, Error> {
    let Some(path) = zsh_abbr_path() else { return Ok(None) };
    let Some(text) = read_optional(&path)? else { return Ok(None) };
    let items = match import::parse(import::Format::ZshAbbr, &text) {
        Ok(items) => import::last_wins(items),
        Err(e) => return Ok(Some(ZshAbbr::Unreadable { path, error: crate::error_json(&e) })),
    };
    let existing = |it: &import::Imported| config.abbrs.get(it.scope, &it.key);
    Ok(Some(ZshAbbr::Plan {
        abbreviations: items.len(),
        new: items.iter().filter(|it| existing(it).is_none()).count(),
        conflicts: items.iter().filter(|it| existing(it).is_some_and(|e| *e != it.expansion)).count(),
        path,
    }))
}

/// Create the config if it is missing, add the loader to `.zshrc` with `write`, and offer to
/// import a zsh-abbr user file. Reads and plans everything before it writes anything, and each
/// step converges, so a second run changes nothing.
pub fn setup(write: bool, json: bool, p: Paint) -> Result<(), Error> {
    let config = Config::load(config::default_path()?)?;
    let zshrc = zshrc_path().ok_or(Error::NoZshrcPath)?;
    let zshrc_text = read_optional(&zshrc)?;
    let zsh_abbr = plan_zsh_abbr(&config)?;

    let created = !config.path.try_exists().map_err(io_err(&config.path))?;
    if created {
        config::write_atomic(&config.path, EXAMPLE_CONFIG.as_bytes(), true).map_err(io_err(&config.path))?;
    }
    let block = block();
    let text = zshrc_text.unwrap_or_default();
    // The edit is the text that replaces .zshrc from a byte offset to its end.
    let (state, edit) = match find_loader(&text) {
        Some(l) if !write || !l.managed || text[l.span.clone()] == block => (LoaderState::Present, None),
        None if !write => (LoaderState::Missing, None),
        Some(l) => (LoaderState::Updated, Some((l.span.start, format!("{block}{}", &text[l.span.end..])))),
        None => {
            let sep = match text.as_str() {
                "" => "",
                t if t.ends_with('\n') => "\n",
                _ => "\n\n",
            };
            (LoaderState::Added, Some((text.len(), format!("{sep}{block}"))))
        }
    };
    if let Some((at, tail)) = edit {
        edit_in_place(&zshrc, at, tail.as_bytes()).map_err(io_err(&zshrc))?;
    }

    if json {
        let report = json!({
            "config": {"path": config.path, "change": if created { "created" } else { "unchanged" }},
            "zshrc": {"path": zshrc, "loader": state},
            "block": block,
            "zsh_abbr": zsh_abbr,
        });
        crate::write_stdout(&crate::to_json(&report));
        return Ok(());
    }
    let (zshrc, cfg) = (zshrc.display(), config.path.display());
    let mut out = if created {
        Status::Pass.line(p, &format!("created {cfg} with commented examples"), None)
    } else {
        let n = ui::count(config.abbrs.len(), "abbreviation");
        Status::Skip.line(p, &format!("{cfg} exists with {n}"), None)
    };
    out += &match state {
        LoaderState::Present => Status::Skip.line(p, &format!("{zshrc} already loads abx"), None),
        LoaderState::Added => Status::Pass.line(p, &format!("added the abx loader to {zshrc}"), None),
        LoaderState::Updated => Status::Pass.line(p, &format!("updated the abx loader in {zshrc}"), None),
        LoaderState::Missing => {
            let text =
                format!("{zshrc} does not load abx yet. Add these lines to it, or rerun with --write:");
            format!("{}\n{block}\n", Status::Warn.line(p, &text, None))
        }
    };
    match zsh_abbr {
        Some(ZshAbbr::Plan { path, abbreviations, new, conflicts }) if new + conflicts > 0 => {
            let found = ui::count(abbreviations, "zsh-abbr abbreviation");
            let mut text = format!("{} has {found}, {new} of them new to abx", path.display());
            if conflicts > 0 {
                let _ = write!(text, " and {conflicts} different from abx");
            }
            let cmd = format!("abx import zsh-abbr {}", zsh::word(&path.to_string_lossy()));
            let force = if conflicts > 0 { " (add --force to replace the ones that differ)" } else { "" };
            out += &Status::Skip.line(p, &text, None);
            let _ = writeln!(out, "  import them with {}{force}", p.paint(BOLD, cmd));
        }
        Some(ZshAbbr::Unreadable { path, error }) => {
            let text = format!(
                "found {}, but line {} cannot be imported: {}",
                path.display(),
                error["line"],
                error["message"].as_str().unwrap_or_default()
            );
            out += &Status::Warn.line(p, &text, None);
        }
        _ => {}
    }
    if matches!(state, LoaderState::Added | LoaderState::Updated) {
        let _ = writeln!(out, "next: run {} to load abx in this terminal", p.paint(BOLD, "exec zsh"));
    }
    crate::write_stdout(&out);
    Ok(())
}

/// Replace the bytes of `path` from offset `at` on with `tail`. The file is changed in place, not
/// replaced, so its mode, owner, hard links and symlinks stay as they are.
fn edit_in_place(path: &Path, at: usize, tail: &[u8]) -> io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut file =
        fs::OpenOptions::new().write(true).create(true).truncate(false).open(config::write_target(path)?)?;
    file.seek(SeekFrom::Start(at as u64))?;
    file.write_all(tail)?;
    file.set_len((at + tail.len()) as u64)?;
    file.sync_all()
}

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: Status,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
}

impl Check {
    fn new(name: &'static str, status: Status, message: impl Into<String>, hint: Option<String>) -> Check {
        Check { name, status, message: message.into(), hint }
    }
}

/// Whether a `.zshrc` line can change what Space, `;`, `|` or `&` run: a `bindkey` of one of
/// them, or loading oh-my-zsh, whose key bindings set Space to magic-space.
fn rebinds_trigger(line: &str) -> bool {
    const KEYS: &[&str] = &["' '", "\" \"", "';'", "\";\"", "'|'", "\"|\"", "'&'", "\"&\""];
    let line = line.trim_start();
    !line.starts_with('#')
        && ((line.starts_with("bindkey") && KEYS.iter().any(|k| line.contains(k)))
            || line.contains("oh-my-zsh.sh"))
}

/// Run every check and print one line each. Exit status 1 when any check fails.
pub fn doctor(json: bool, p: Paint) -> Result<ExitCode, Error> {
    let mut checks = Vec::new();

    let config = match config::default_path().and_then(Config::load) {
        Ok(c) if !c.path.exists() => {
            let hint = Some("run `abx setup` to create one with examples".to_owned());
            checks.push(Check::new(
                "config",
                Status::Warn,
                format!("no config at {}", c.path.display()),
                hint,
            ));
            Some(c)
        }
        Ok(c) => {
            let message =
                format!("{} parses: {}", c.path.display(), ui::count(c.abbrs.len(), "abbreviation"));
            checks.push(Check::new("config", Status::Pass, message, None));
            Some(c)
        }
        Err(e) => {
            checks.push(Check::new("config", Status::Fail, e.to_string(), e.hint()));
            None
        }
    };

    let cache_generation = match (&config, zsh::cache_path()) {
        (None, _) => {
            checks.push(Check::new(
                "cache",
                Status::Skip,
                "cache not checked: the config does not parse",
                None,
            ));
            None
        }
        (_, None) => {
            let message = "cannot locate the cache: set XDG_CACHE_HOME or HOME";
            checks.push(Check::new("cache", Status::Fail, message, None));
            None
        }
        (Some(c), Some(cache)) => {
            let bin = crate::current_bin();
            let sync = zsh::Sync { config: &c.path, cache: &cache, bin: &bin };
            let want = zsh::script(&c.abbrs, &c.options, Some(&sync));
            let want = zsh::generation(&want).unwrap_or_default().to_owned();
            let rebuild = format!("abx init zsh --output {}", zsh::word(&cache.to_string_lossy()));
            let have = read_optional(&cache)?;
            let have = have.as_deref().map(|s| zsh::generation(s).unwrap_or_default().to_owned());
            let (status, message, hint) = match &have {
                None => (
                    Status::Fail,
                    format!("no cache at {}", cache.display()),
                    Some(format!("start a new zsh that loads abx, or run `{rebuild}`")),
                ),
                Some(have) if *have == want => {
                    (Status::Pass, format!("{} matches the config", cache.display()), None)
                }
                Some(_) => (
                    Status::Fail,
                    format!("{} is out of date", cache.display()),
                    Some(format!(
                        "a shell that loads abx rebuilds it at the next prompt; to rebuild it now, run `{rebuild}`"
                    )),
                ),
            };
            checks.push(Check::new("cache", status, message, hint));
            have
        }
    };

    let zshrc = zshrc_path();
    let zshrc_text = match &zshrc {
        None => None,
        Some(path) => read_optional(path)?,
    };
    let loader = zshrc_text.as_deref().and_then(find_loader);
    let setup_hint = Some("run `abx setup --write` to add the loader".to_owned());
    checks.push(match (&zshrc, &loader) {
        (None, _) => Check::new("zshrc", Status::Fail, Error::NoZshrcPath.message(), None),
        (Some(path), Some(_)) => {
            Check::new("zshrc", Status::Pass, format!("{} loads abx", path.display()), None)
        }
        (Some(path), None) if zshrc_text.is_none() => {
            Check::new("zshrc", Status::Fail, format!("{} does not exist", path.display()), setup_hint)
        }
        (Some(path), None) => {
            Check::new("zshrc", Status::Fail, format!("{} does not load abx", path.display()), setup_hint)
        }
    });

    // The generated script exports _abx_gen, so a command run from a shell that loaded abx sees it.
    let shell = std::env::var("_abx_gen").ok();
    checks.push(match (shell, cache_generation) {
        (None, _) => Check::new(
            "shell",
            Status::Fail,
            "abx is not loaded in this shell",
            Some("open a new zsh with `exec zsh`".to_owned()),
        ),
        (Some(shell), Some(cache)) if shell != cache => Check::new(
            "shell",
            Status::Warn,
            "this shell runs an older version of the cache",
            Some("it reloads at the next prompt".to_owned()),
        ),
        (Some(_), _) => Check::new("shell", Status::Pass, "abx is loaded in this shell", None),
    });

    let warnings = config.as_ref().map(crate::check).unwrap_or_default();
    for (name, code, clean) in [
        ("commands", "shadows_command", "no command abbreviation hides a program on PATH"),
        ("scopes", "duplicate_across_scopes", "no key is defined in both scopes"),
    ] {
        let found: Vec<_> = warnings.iter().filter(|w| w.code == code).collect();
        if config.is_some() && found.is_empty() {
            checks.push(Check::new(name, Status::Pass, clean, None));
        }
        checks.extend(found.into_iter().map(|w| Check::new(name, Status::Warn, w.message.clone(), None)));
    }

    if let (Some(path), Some(text), Some(loader)) = (&zshrc, &zshrc_text, &loader) {
        let first = text[..loader.span.end].matches('\n').count() + 1;
        let lines: Vec<usize> = text[loader.span.end..]
            .lines()
            .zip(first..)
            .filter_map(|(line, n)| rebinds_trigger(line).then_some(n))
            .collect();
        checks.push(match lines.last() {
            None => Check::new(
                "bindings",
                Status::Pass,
                format!("nothing in {} rebinds Space, ;, | or & after abx loads", path.display()),
                None,
            ),
            Some(last) => {
                let list: Vec<String> = lines.iter().map(usize::to_string).collect();
                Check::new(
                    "bindings",
                    Status::Warn,
                    format!(
                        "{} line {} may rebind Space, ;, | or & after abx loads",
                        path.display(),
                        list.join(", ")
                    ),
                    Some(format!("move the abx loader below line {last}")),
                )
            }
        });
    }

    let ok = checks.iter().all(|c| c.status != Status::Fail);
    crate::emit(json, &json!({"ok": ok, "checks": checks}), || {
        checks.iter().map(|c| c.status.line(p, &c.message, c.hint.as_deref())).collect()
    });
    Ok(if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abbr::{Key, Scope};

    #[test]
    fn finds_the_marker_block_before_an_unmanaged_loader() {
        let text = format!("abx init zsh --output x\n{}", block());
        let l = find_loader(&text).unwrap();
        assert!(l.managed);
        assert_eq!(&text[l.span], block());
        let text = "# abx init zsh\neval \"$(abx init zsh)\"\nfoo\n";
        let l = find_loader(text).unwrap();
        assert!(!l.managed);
        assert_eq!(&text[l.span], "eval \"$(abx init zsh)\"\n");
        assert!(find_loader("# abx init zsh\n").is_none());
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

    #[test]
    fn example_config_parses_to_nothing() {
        let (abbrs, options, _) = config::parse(Path::new("c.toml"), EXAMPLE_CONFIG).unwrap();
        assert_eq!((abbrs.len(), options), (0, config::Options::default()));
        let uncommented: String = EXAMPLE_CONFIG
            .lines()
            .filter_map(|l| l.strip_prefix("# "))
            .filter(|l| l.starts_with('[') || l.contains(" = "))
            .map(|l| format!("{l}\n"))
            .collect();
        let (abbrs, options, _) = config::parse(Path::new("c.toml"), &uncommented).unwrap();
        assert_eq!(abbrs.len(), 3);
        assert!(abbrs.get(Scope::Global, &Key::parse("G").unwrap()).is_some());
        assert!(options.highlight_pending.is_some());
    }
}
