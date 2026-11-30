//! Onboarding. `abx setup` creates the config and adds the loader to `.zshrc`. `abx doctor`
//! checks that each piece is in place.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use serde_json::json;

use crate::config::{self, Config};
use crate::error::Error;
use crate::import;
use crate::ui::{self, BOLD, Paint, Status};
use crate::zsh;
use crate::zshrc::{self, block};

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

/// The file's bytes, or `None` when it does not exist.
fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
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

/// What importing the zsh-abbr user file would do, or `None` when there is no file. A file that
/// cannot be read or parsed is reported, not an error: the import is only an offer.
fn plan_zsh_abbr(config: &Config) -> Option<ZshAbbr> {
    let path = zsh_abbr_path()?;
    let parsed = match fs::read_to_string(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(source) => Err(Error::Io { path: path.clone(), source }),
        Ok(text) => import::parse(import::Format::ZshAbbr, &text),
    };
    let items = match parsed {
        Ok(items) => import::last_wins(items),
        Err(e) => return Some(ZshAbbr::Unreadable { path, error: crate::error_json(&e) }),
    };
    let existing = |it: &import::Imported| config.abbrs.get(it.scope, &it.key);
    Some(ZshAbbr::Plan {
        abbreviations: items.len(),
        new: items.iter().filter(|it| existing(it).is_none()).count(),
        conflicts: items.iter().filter(|it| existing(it).is_some_and(|e| *e != it.expansion)).count(),
        path,
    })
}

/// Create the config if it is missing, add the loader to `.zshrc` with `write`, and offer to
/// import a zsh-abbr user file. Reads and plans everything before it writes anything, and each
/// step converges, so a second run changes nothing.
pub fn setup(write: bool, json: bool, p: Paint) -> Result<(), Error> {
    let config = Config::load(config::default_path()?)?;
    let zshrc = zshrc_path().ok_or(Error::NoZshrcPath)?;
    let zshrc_text = read_optional(&zshrc).map_err(io_err(&zshrc))?;
    let zsh_abbr = plan_zsh_abbr(&config);

    let created = !config.path.try_exists().map_err(io_err(&config.path))?;
    if created {
        config::write_atomic(&config.path, EXAMPLE_CONFIG.as_bytes(), true).map_err(io_err(&config.path))?;
    }
    let block = block();
    let text = zshrc_text.unwrap_or_default();
    // The edit is the text that replaces .zshrc from a byte offset to its end.
    let loader = zshrc::find_loader(&text);
    let (state, edit) = match &loader {
        Some(l) if l.live && (!write || !l.managed || text[l.span.clone()] == *block.as_bytes()) => {
            (LoaderState::Present, None)
        }
        Some(l) if write && l.managed => {
            (LoaderState::Updated, Some((l.span.start, [block.as_bytes(), &text[l.span.end..]].concat())))
        }
        _ if !write => (LoaderState::Missing, None),
        _ => {
            let sep: &[u8] = match text.as_slice() {
                [] => b"",
                [.., b'\n'] => b"\n",
                _ => b"\n\n",
            };
            (LoaderState::Added, Some((text.len(), [sep, block.as_bytes()].concat())))
        }
    };
    // Where the loader is, or goes: the end of the file when setup adds it, or would.
    let loader_at = match (&loader, state) {
        (Some(l), LoaderState::Present | LoaderState::Updated) => l.span.start,
        _ => text.len(),
    };
    let highlighters = zshrc::syntax_highlighting_before(&text, loader_at);
    if let Some((at, tail)) = edit {
        edit_in_place(&zshrc, at, &tail).map_err(io_err(&zshrc))?;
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
    if let Some((message, hint)) = syntax_highlighting_warning(&zshrc, &highlighters) {
        out += &Status::Warn.line(p, &message, Some(&hint));
    }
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
            let message = error["message"].as_str().unwrap_or_default();
            let text = match error["line"].as_u64() {
                Some(line) => {
                    format!("found {}, but line {line} cannot be imported: {message}", path.display())
                }
                None => format!("found {}, but it cannot be read: {message}", path.display()),
            };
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

/// The warning and its fix when `.zshrc` loads zsh-syntax-highlighting on `lines`, before abx.
fn syntax_highlighting_warning(zshrc: &impl std::fmt::Display, lines: &[usize]) -> Option<(String, String)> {
    let list: Vec<String> = lines.iter().map(usize::to_string).collect();
    let (lines, them) = match list.as_slice() {
        [] => return None,
        [one] => (format!("line {one}"), "it"),
        _ => (format!("lines {}", list.join(", ")), "them"),
    };
    let message = format!("{zshrc} {lines} loads zsh-syntax-highlighting before abx");
    let hint =
        format!("move {them} below the abx loader: zsh-syntax-highlighting must load after abx's widgets");
    Some((message, hint))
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

/// The cache check, and the generation of the cache when it could be read. The cache is judged
/// against the abx binary it records, which its precmd hook runs, not the abx running doctor.
fn check_cache(config: &Config, cache: &Path) -> (Check, Option<String>) {
    let rebuild = format!("abx init zsh --output {}", zsh::word(&cache.to_string_lossy()));
    let script = match read_optional(cache) {
        Ok(Some(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        Ok(None) => {
            let hint = format!("start a new zsh that loads abx, or run `{rebuild}`");
            return (
                Check::new("cache", Status::Fail, format!("no cache at {}", cache.display()), Some(hint)),
                None,
            );
        }
        Err(e) => {
            let message = format!("cannot read {}: {e}", cache.display());
            return (Check::new("cache", Status::Fail, message, None), None);
        }
    };
    let have = zsh::generation(&script).unwrap_or_default().to_owned();
    let bin = zsh::recorded_bin(&script).unwrap_or_else(crate::current_bin);
    let this = env!("CARGO_PKG_VERSION");
    let check = match zsh::built_by(&script) {
        // Another version writes another script, so only it can tell whether the cache is current.
        Some(version) if version != this && bin.exists() => {
            let message = format!("{} was built by abx {version}, and this is abx {this}", cache.display());
            let hint = format!("run `{} doctor` to check it", zsh::word(&bin.to_string_lossy()));
            Check::new("cache", Status::Skip, message, Some(hint))
        }
        _ => {
            let sync = zsh::Sync { config: &config.path, cache, bin: &bin };
            let want = zsh::script(&config.abbrs, &config.options, Some(&sync));
            if zsh::generation(&want) == Some(have.as_str()) {
                Check::new("cache", Status::Pass, format!("{} matches the config", cache.display()), None)
            } else {
                let hint = if hook_rebuilds(&config.path, cache, &bin) {
                    format!(
                        "a shell that loads abx rebuilds it at the next prompt; to rebuild it now, run `{rebuild}`"
                    )
                } else {
                    format!("run `{rebuild}`")
                };
                Check::new("cache", Status::Fail, format!("{} is out of date", cache.display()), Some(hint))
            }
        }
    };
    (check, Some(have))
}

/// Whether the precmd hook rebuilds the cache at the next prompt: the config is newer than the
/// cache, or the binary is not older or is gone. The same test as `_abx_sync` in `zsh.rs`.
fn hook_rebuilds(config: &Path, cache: &Path, bin: &Path) -> bool {
    let mtime = |path: &Path| fs::metadata(path).and_then(|m| m.modified()).ok();
    let Some(cache) = mtime(cache) else { return true };
    mtime(config).is_some_and(|c| c > cache) || mtime(bin).is_none_or(|b| b >= cache)
}

/// Run every check and print one line each. Exit status 1 when any check fails. A file that
/// cannot be read fails its check; the other checks still run.
pub fn doctor(json: bool, p: Paint) -> ExitCode {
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
            let (check, generation) = check_cache(c, &cache);
            checks.push(check);
            generation
        }
    };

    // The generated script exports _abx_gen and _abx_pid, the loading shell's PID. Every process
    // that shell starts inherits them, so they count only when that shell started doctor.
    let shell = std::env::var("_abx_gen").ok();
    let started_by_loader = std::env::var("_abx_pid").ok().and_then(|pid| pid.parse().ok())
        == Some(std::os::unix::process::parent_id());
    let loaded_here = shell.is_some() && started_by_loader;

    let zshrc = zshrc_path();
    let (zshrc_text, zshrc_error) = match zshrc.as_deref().map(read_optional) {
        Some(Ok(text)) => (text, None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, None),
    };
    let loader = zshrc_text.as_deref().and_then(zshrc::find_loader).filter(|l| l.live);
    let setup_hint = Some("run `abx setup --write` to add the loader".to_owned());
    checks.push(match (&zshrc, &loader) {
        (None, _) => Check::new("zshrc", Status::Fail, Error::NoZshrcPath.message(), None),
        (Some(path), None) if let Some(e) = &zshrc_error => {
            Check::new("zshrc", Status::Fail, format!("cannot read {}: {e}", path.display()), None)
        }
        (Some(path), Some(_)) => {
            Check::new("zshrc", Status::Pass, format!("{} loads abx", path.display()), None)
        }
        (Some(path), None) if loaded_here => {
            let message = format!(
                "this shell loaded abx, but no loader is in {}; a file it sources may hold it",
                path.display()
            );
            Check::new("zshrc", Status::Warn, message, None)
        }
        (Some(path), None) if zshrc_text.is_none() => {
            Check::new("zshrc", Status::Fail, format!("{} does not exist", path.display()), setup_hint)
        }
        (Some(path), None) => {
            Check::new("zshrc", Status::Fail, format!("{} does not load abx", path.display()), setup_hint)
        }
    });

    checks.push(match (shell, cache_generation) {
        (None, _) => Check::new(
            "shell",
            Status::Fail,
            "abx is not loaded in this shell",
            Some("open a new zsh with `exec zsh`".to_owned()),
        ),
        (Some(_), _) if !started_by_loader => Check::new(
            "shell",
            Status::Skip,
            "cannot tell whether this shell loaded abx: abx doctor was not started by the zsh that loaded it",
            Some("run abx doctor at a zsh prompt".to_owned()),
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
        let lines: Vec<usize> = zshrc::lines(text)
            .filter(|line| line.span.start >= loader.span.end && zshrc::rebinds_trigger(&line.text))
            .map(|line| line.number)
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

    if let (Some(path), Some(text), Some(loader)) = (&zshrc, &zshrc_text, &loader) {
        let lines = zshrc::syntax_highlighting_before(text, loader.span.start);
        if let Some((message, hint)) = syntax_highlighting_warning(&path.display(), &lines) {
            checks.push(Check::new("syntax_highlighting", Status::Warn, message, Some(hint)));
        }
    }

    let ok = checks.iter().all(|c| c.status != Status::Fail);
    crate::emit(json, &json!({"ok": ok, "checks": checks}), || {
        checks.iter().map(|c| c.status.line(p, &c.message, c.hint.as_deref())).collect()
    });
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abbr::{Key, Scope};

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
