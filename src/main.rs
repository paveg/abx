mod abbr;
mod config;
mod error;
mod import;
mod line;
mod setup;
mod suggest;
mod ui;
mod zsh;
mod zshrc;

use std::fmt::Write as _;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;

use crate::abbr::{Expansion, Key, Scope};
use crate::config::{Change, Config};
use crate::error::Error;
use crate::line::Outcome;
use crate::ui::{BOLD, KEY, Paint, Status};

#[derive(Parser)]
#[command(
    name = "abx",
    version,
    about = "Fish-style abbreviations for zsh, compiled to a fork-free zsh script"
)]
struct Cli {
    /// Print one JSON document on stdout, errors included
    #[arg(long, global = true)]
    json: bool,
    /// Color human output: auto (on a terminal, unless NO_COLOR is non-empty), always or never. Goes
    /// before the command
    #[arg(long, value_name = "WHEN", default_value = "auto")]
    color: ui::ColorChoice,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create the config if missing, show the .zshrc loader, and offer to import from zsh-abbr
    Setup {
        /// Add the loader to ${ZDOTDIR:-$HOME}/.zshrc, or update the block an earlier run added
        #[arg(long)]
        write: bool,
    },
    /// Check the config, the cache, .zshrc and this shell; exit 1 if a check fails
    Doctor,
    /// Print the zsh script, or write it to a cache file that reloads itself
    Init {
        shell: Shell,
        /// Write the script to FILE, which rebuilds itself when abx or the config changes
        #[arg(long, value_name = "FILE", conflicts_with = "print_loader")]
        output: Option<PathBuf>,
        /// Print the .zshrc snippet that sources the cached script
        #[arg(long)]
        print_loader: bool,
    },
    /// Add an abbreviation, or confirm an identical one exists
    Add {
        key: String,
        /// The expansion; the first lone % marks the cursor and %% is a literal %
        #[arg(allow_hyphen_values = true)]
        expansion: String,
        /// Expand anywhere on the line, not only in command position
        #[arg(long)]
        global: bool,
        /// Replace an existing abbreviation with a different expansion
        #[arg(long)]
        force: bool,
        /// Report what would change without writing the config
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove an abbreviation; removing a missing one succeeds
    Rm {
        key: String,
        /// Remove from the global scope instead of the command scope
        #[arg(long)]
        global: bool,
        /// Report what would change without writing the config
        #[arg(long)]
        dry_run: bool,
    },
    /// List abbreviations, command scope first, each sorted by key
    Ls,
    /// Show how the last word of LINE would expand, as if the cursor were at the end
    Expand {
        line: String,
        /// Expand as in DIR instead of the current directory, for abbreviations with a dir
        #[arg(long, value_name = "DIR")]
        dir: Option<String>,
    },
    /// Validate the config and warn about likely mistakes
    Check,
    /// Print the JSON Schema of the config file
    Schema,
    /// Suggest abbreviations from zsh history, ranked by the keystrokes they save
    Suggest {
        /// The history file; $HISTFILE when exported, else ${ZDOTDIR:-$HOME}/.zsh_history
        file: Option<PathBuf>,
        /// Show at most N suggestions
        #[arg(long, value_name = "N", default_value_t = 20,
            value_parser = clap::value_parser!(u64).range(1..))]
        limit: u64,
        /// Leave out commands used fewer than N times
        #[arg(long, value_name = "N", default_value_t = 3)]
        min_count: usize,
        /// Print `abx add` commands to copy instead of a table
        #[arg(long)]
        commands: bool,
    },
    /// Import abbreviations from another tool
    Import {
        #[command(subcommand)]
        from: ImportFrom,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Shell {
    Zsh,
}

#[derive(Subcommand)]
enum ImportFrom {
    /// Lines like `abbr "gs"="git status"` and `abbr -g "G"="| grep"`, from FILE or stdin
    #[command(name = "zsh-abbr")]
    ZshAbbr {
        /// The file to read; stdin when omitted or `-`
        file: Option<PathBuf>,
        #[command(flatten)]
        opts: ImportOpts,
    },
    /// `alias` or `alias -L` output on stdin, like `gs='git status'`
    Aliases {
        #[command(flatten)]
        opts: ImportOpts,
    },
}

#[derive(clap::Args)]
struct ImportOpts {
    /// Replace existing abbreviations that have a different expansion
    #[arg(long)]
    force: bool,
    /// Report what would change without writing the config
    #[arg(long)]
    dry_run: bool,
}

fn main() -> ExitCode {
    let json = std::env::args_os().skip(1).any(|a| a == "--json");
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => return usage_error(e, json),
    };
    let stdout = Paint::new(cli.color, io::stdout().is_terminal());
    let result = match cli.command {
        None if cli.json => {
            let e = Cli::command().error(clap::error::ErrorKind::MissingSubcommand, "a command is required");
            return usage_error(e, true);
        }
        None => {
            write_stdout(&ui::guide(stdout));
            Ok(ExitCode::SUCCESS)
        }
        Some(cmd) => run(cmd, cli.json, stdout),
    };
    result.unwrap_or_else(|e| {
        if cli.json {
            write_stdout(&to_json(&json!({"error": error_json(&e)})));
        } else {
            let stderr = Paint::new(cli.color, io::stderr().is_terminal());
            let _ = io::stderr().write_all(ui::error(&e, stderr).as_bytes());
        }
        ExitCode::from(1)
    })
}

/// Help and version print and exit 0. Anything else is a usage error, exit 2.
fn usage_error(mut e: clap::Error, json: bool) -> ExitCode {
    if !e.use_stderr() {
        let _ = e.print();
        return ExitCode::SUCCESS;
    }
    // --color is not global, so `abx add ll --color` adds an expansion. Placed after another
    // command, it gets a tip instead.
    use clap::error::{ContextKind, ContextValue};
    if let Some(ContextValue::String(arg)) = e.get(ContextKind::InvalidArg)
        && arg.starts_with("--color")
    {
        let tip = "put --color before the command, as in `abx --color always ls`";
        e.insert(ContextKind::Suggested, ContextValue::StyledStrs(vec![tip.into()]));
    }
    if json {
        let message = e.render().to_string();
        write_stdout(&to_json(&json!({"error": {"code": "usage", "message": message.trim_end()}})));
    } else {
        let _ = e.print();
    }
    ExitCode::from(2)
}

fn error_json(e: &Error) -> serde_json::Value {
    let mut v = json!({"code": e.code(), "message": e.message()});
    if let Some(path) = e.path() {
        v["path"] = json!(path);
    }
    if let Some(line) = e.line() {
        v["line"] = json!(line);
    }
    if !e.conflicts().is_empty() {
        let conflicts: Vec<_> = e
            .conflicts()
            .iter()
            .map(
                |c| json!({"key": c.key, "scope": c.scope, "existing": c.existing, "requested": c.requested}),
            )
            .collect();
        v["conflicts"] = json!(conflicts);
    }
    v
}

/// Write to stdout, ignoring a closed pipe (`abx ls | head`).
fn write_stdout(s: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(s.as_bytes()).and_then(|()| out.flush());
}

fn to_json(value: &impl Serialize) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("report types serialize");
    s.push('\n');
    s
}

/// Print `report` as JSON, or `human` otherwise.
fn emit(json: bool, report: &impl Serialize, human: impl FnOnce() -> String) {
    write_stdout(&if json { to_json(report) } else { human() });
}

#[derive(Serialize)]
struct AbbrJson<'a> {
    key: &'a str,
    scope: Scope,
    expand: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    dir: Option<&'a str>,
}

#[derive(Serialize)]
struct ResultJson {
    key: String,
    scope: Scope,
    change: Change,
    #[serde(skip_serializing_if = "Option::is_none")]
    expand: Option<String>,
}

#[derive(Serialize)]
struct MutationJson<'a> {
    config: &'a Path,
    dry_run: bool,
    results: Vec<ResultJson>,
}

#[derive(Serialize)]
struct WarningJson {
    code: &'static str,
    key: String,
    scope: Scope,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dir: Option<String>,
}

fn parse_key(input: String) -> Result<Key, Error> {
    Key::parse(&input).map_err(|error| Error::InvalidKey { input, error })
}

fn parse_expansion(input: String) -> Result<Expansion, Error> {
    Expansion::parse(&input).map_err(|error| Error::InvalidExpansion { input, error })
}

fn run(cmd: Cmd, json: bool, p: Paint) -> Result<ExitCode, Error> {
    let done = match cmd {
        Cmd::Init { shell: Shell::Zsh, output, print_loader } => init(output, print_loader, json),
        Cmd::Add { key, expansion, global, force, dry_run } => {
            let key = parse_key(key)?;
            let expansion = parse_expansion(expansion)?;
            let scope = Scope::from_global(global);
            let mut config = Config::load(config::default_path()?)?;
            let change = config.put(scope, key.clone(), expansion.clone(), force)?;
            let result = ResultJson { key: key.to_string(), scope, change, expand: Some(expansion.to_raw()) };
            finish_mutation(&config, dry_run, vec![result], json, p)
        }
        Cmd::Rm { key, global, dry_run } => {
            let key = parse_key(key)?;
            let scope = Scope::from_global(global);
            let mut config = Config::load(config::default_path()?)?;
            let change = config.remove(scope, &key)?;
            let result = ResultJson { key: key.to_string(), scope, change, expand: None };
            finish_mutation(&config, dry_run, vec![result], json, p)
        }
        Cmd::Ls => {
            let config = Config::load(config::default_path()?)?;
            let sets = std::iter::once((None, &config.abbrs))
                .chain(config.dirs.iter().map(|(d, set)| (Some(d.raw()), set)));
            let abbreviations: Vec<AbbrJson> = sets
                .flat_map(|(dir, set)| {
                    set.iter().map(move |(scope, key, e)| AbbrJson {
                        key: key.as_str(),
                        scope,
                        expand: e.to_raw(),
                        dir,
                    })
                })
                .collect();
            emit(json, &json!({"config": config.path, "abbreviations": abbreviations}), || {
                ls_human(&config.path, &abbreviations, p)
            });
            Ok(())
        }
        Cmd::Expand { line, dir } => {
            let config = Config::load(config::default_path()?)?;
            let abbrs = if config.dirs.is_empty() {
                config.abbrs.clone()
            } else {
                // As zsh's `cd DIR` would set `$PWD`: relative to the logical current directory,
                // `..` taken off the text, not through symlinks.
                let pwd = match dir {
                    Some(d) if d.starts_with('/') => d,
                    Some(d) => format!("{}/{d}", logical_pwd()?.to_string_lossy()),
                    None => logical_pwd()?.to_string_lossy().into_owned(),
                };
                abbr::layered(&config.abbrs, &config.dirs, &abbr::logical(&pwd))
            };
            let (report, human) = match line::expand(&abbrs, &line) {
                Outcome::Expanded { scope, key, line: expanded, cursor } => {
                    let at_end = cursor == expanded.chars().count();
                    let human = if at_end {
                        format!("{expanded}\n")
                    } else {
                        format!("{expanded}\n(cursor at {cursor})\n")
                    };
                    let report = json!({"input": line, "expanded": true, "key": key.as_str(), "scope": scope, "line": expanded, "cursor": cursor});
                    (report, human)
                }
                Outcome::Skipped(reason) => (
                    json!({"input": line, "expanded": false, "reason": reason}),
                    format!("not expanded: {}\n", reason.describe()),
                ),
            };
            emit(json, &report, || human);
            Ok(())
        }
        Cmd::Check => {
            let config = Config::load(config::default_path()?)?;
            let warnings = check(&config);
            let report = json!({"config": config.path, "abbreviations": config.len(), "warnings": warnings});
            emit(json, &report, || {
                let n = ui::count(config.len(), "abbreviation");
                let summary = format!("{n} in {}", config.path.display());
                let mut out = Status::Pass.line(p, &summary, None);
                for w in &warnings {
                    out += &Status::Warn.line(p, &w.message, None);
                }
                out
            });
            Ok(())
        }
        Cmd::Schema => {
            write_stdout(&to_json(&schemars::schema_for!(config::RawConfig)));
            Ok(())
        }
        Cmd::Import { from } => {
            let (format, file, opts) = match from {
                ImportFrom::ZshAbbr { file, opts } => (import::Format::ZshAbbr, file, opts),
                ImportFrom::Aliases { opts } => (import::Format::Aliases, None, opts),
            };
            let input = read_input(file.as_deref())?;
            import(import::parse(format, &input)?, opts, json, p)
        }
        Cmd::Suggest { file, limit, min_count, commands } => {
            suggest(file, limit, min_count, commands, json, p)
        }
        Cmd::Setup { write } => setup::setup(write, json, p),
        Cmd::Doctor => return Ok(setup::doctor(json, p)),
    };
    done.map(|()| ExitCode::SUCCESS)
}

/// The current directory as the shell spells it: `$PWD` when it names this directory, through
/// symlinks included, or when the directory was removed and has no path left; else the resolved
/// path.
fn logical_pwd() -> Result<PathBuf, Error> {
    let pwd = std::env::var_os("PWD").map(PathBuf::from).filter(|p| p.is_absolute());
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(source) => return pwd.ok_or(Error::Io { path: PathBuf::from("."), source }),
    };
    let same = |p: &PathBuf| std::fs::canonicalize(p).ok() == std::fs::canonicalize(&cwd).ok();
    Ok(pwd.filter(same).unwrap_or(cwd))
}

/// `abx ls` for people: a section per scope, keys in one column, the cursor marker colored.
fn ls_human(config: &Path, abbreviations: &[AbbrJson], p: Paint) -> String {
    if abbreviations.is_empty() {
        let add = p.paint(BOLD, "abx add gs 'git status'");
        return format!("no abbreviations in {}\nadd one with {add}\n", config.display());
    }
    let width = abbreviations.iter().map(|a| ui::width(a.key)).max().unwrap_or(0);
    let mut dirs: Vec<Option<&str>> = abbreviations.iter().map(|a| a.dir).collect();
    dirs.dedup();
    let mut out = String::new();
    for (dir, scope) in dirs.into_iter().flat_map(|d| [(d, Scope::Command), (d, Scope::Global)]) {
        let mut rows = abbreviations.iter().filter(|a| a.scope == scope && a.dir == dir).peekable();
        if rows.peek().is_none() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let heading = match dir {
            Some(d) => format!("{} in {d}", scope.as_str()),
            None => scope.as_str().to_owned(),
        };
        let _ = writeln!(out, "{}", p.paint(BOLD, heading));
        for a in rows {
            let pad = width - ui::width(a.key);
            let _ =
                writeln!(out, "  {}{:pad$}  {}", p.paint(KEY, a.key), "", ui::raw_expansion(&a.expand, p));
        }
    }
    out
}

/// The running binary.
fn current_bin() -> PathBuf {
    std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_else(|_| PathBuf::from("abx"))
}

/// Whether the zsh that sourced the cache started this process. The script exports `_abx_pid`,
/// that shell's PID, so every process it starts inherits it, but only its children match.
pub(crate) fn started_by_loader() -> bool {
    std::env::var("_abx_pid").ok().and_then(|pid| pid.parse().ok())
        == Some(std::os::unix::process::parent_id())
}

/// The abx that typing `abx` runs in the shell that started this process, as far as abx can tell:
/// the one that shell's precmd hook found and exported as `_abx_exe`, when that shell is the
/// parent, else the first abx on PATH. A wrapper or a shim counts as itself, not as the binary
/// it runs, and so does an abx the shell has hashed. The hook compares the same file, so `abx init
/// --output` records it and `abx doctor` checks it.
pub(crate) fn shell_abx() -> Option<PathBuf> {
    let hooked = std::env::var_os("_abx_exe").filter(|_| started_by_loader()).map(PathBuf::from);
    hooked.filter(|p| p.is_absolute() && p.is_file()).or_else(|| {
        let path: Vec<PathBuf> =
            std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        find_executable(&path, "abx")
    })
}

fn init(output: Option<PathBuf>, print_loader: bool, json: bool) -> Result<(), Error> {
    if print_loader {
        emit(json, &json!({"loader": zsh::LOADER}), || zsh::LOADER.to_owned());
        return Ok(());
    }
    let config_path = config::default_path()?;
    let Some(output) = output else {
        let config = Config::load(config_path)?;
        let script = zsh::script(&config.abbrs, &config.dirs, &config.options, None);
        emit(json, &json!({"script": script}), || script.clone());
        return Ok(());
    };
    let output = std::path::absolute(&output).map_err(|source| Error::Io { path: output, source })?;
    // Taken before the config is read: a change in between makes the next prompt rebuild again,
    // rather than leaving a new identity on old abbreviations. On a bad config the cache stays as
    // it was, and the precmd hook does not retry until a file changes again.
    let bin = shell_abx().unwrap_or_else(current_bin);
    let identity = zsh::identity(&bin, &config_path);
    let config = Config::load(config_path.clone())?;
    let sync = zsh::Sync { cache: &output, identity: &identity };
    let script = zsh::script(&config.abbrs, &config.dirs, &config.options, Some(&sync));
    config::write_atomic(&output, script.as_bytes(), false)
        .map_err(|source| Error::Io { path: output.clone(), source })?;
    if json {
        let generation = zsh::generation(&script).unwrap_or_default();
        let report = json!({"output": output, "config": config_path, "generation": generation, "abbreviations": config.len()});
        write_stdout(&to_json(&report));
    }
    Ok(())
}

/// `$HISTFILE` when the shell exports it, else `${ZDOTDIR:-$HOME}/.zsh_history`.
fn history_path() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("HISTFILE").or_else(|| Some(var("ZDOTDIR").or_else(|| var("HOME"))?.join(".zsh_history")))
}

#[derive(Serialize)]
struct SuggestionJson {
    key: String,
    expand: String,
    count: usize,
    saved: usize,
}

fn suggest(
    file: Option<PathBuf>,
    limit: u64,
    min_count: usize,
    commands: bool,
    json: bool,
    p: Paint,
) -> Result<(), Error> {
    let history = file.or_else(history_path).ok_or(Error::NoHistoryPath)?;
    let bytes = std::fs::read(&history).map_err(|source| Error::Io { path: history.clone(), source })?;
    let entries = suggest::parse_history(&bytes);
    let config = Config::load(config::default_path()?)?;
    let path_dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let mut found =
        suggest::suggest(&entries, &config.abbrs, min_count, |k| find_executable(&path_dirs, k).is_some());
    found.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let rows: Vec<SuggestionJson> = found
        .iter()
        .map(|s| SuggestionJson {
            key: s.key.to_string(),
            expand: s.expansion.to_raw(),
            count: s.count,
            saved: s.saved,
        })
        .collect();
    let report = json!({"history": history, "entries": entries.len(), "suggestions": rows});
    emit(json, &report, || {
        if commands {
            rows.iter().map(|r| format!("abx add {} {}\n", zsh::word(&r.key), zsh::word(&r.expand))).collect()
        } else {
            suggest_human(&history, entries.len(), &rows, p)
        }
    });
    Ok(())
}

/// `abx suggest` for people: one row per suggestion, then how to add one.
fn suggest_human(history: &Path, entries: usize, rows: &[SuggestionJson], p: Paint) -> String {
    let n = ui::count(entries, "command");
    if rows.is_empty() {
        return format!("no suggestions from {n} in {}\n", history.display());
    }
    let key_w = rows.iter().map(|r| ui::width(&r.key)).max().unwrap_or(0).max(3);
    let count_w = rows.iter().map(|r| r.count.to_string().len()).max().unwrap_or(0).max(5);
    let saved_w = rows.iter().map(|r| r.saved.to_string().len()).max().unwrap_or(0).max(5);
    let mut out = String::new();
    let header = format!("{:key_w$}  {:>count_w$}  {:>saved_w$}  expansion", "key", "uses", "saved");
    let _ = writeln!(out, "{}", p.paint(BOLD, header));
    for r in rows {
        let pad = key_w - ui::width(&r.key);
        let _ = writeln!(
            out,
            "{}{:pad$}  {:>count_w$}  {:>saved_w$}  {}",
            p.paint(KEY, &r.key),
            "",
            r.count,
            r.saved,
            ui::raw_expansion(&r.expand, p)
        );
    }
    let first = &rows[0];
    let add = format!("abx add {} {}", zsh::word(&first.key), zsh::word(&first.expand));
    let _ = writeln!(
        out,
        "\n{}",
        p.paint(ui::DIM, format!("from {n} in {}; saved counts characters", history.display()))
    );
    let _ = writeln!(
        out,
        "{} {}, or list them with --commands",
        p.paint(ui::DIM, "add one with"),
        p.paint(BOLD, add)
    );
    out
}

fn read_input(file: Option<&Path>) -> Result<String, Error> {
    let mut input = String::new();
    let (path, result) = match file.filter(|f| *f != Path::new("-")) {
        Some(f) => (f.to_owned(), std::fs::read_to_string(f).map(|s| input = s)),
        None => (PathBuf::from("<stdin>"), io::stdin().read_to_string(&mut input).map(drop)),
    };
    result.map_err(|source| Error::Io { path, source })?;
    Ok(input)
}

fn import(items: Vec<import::Imported>, opts: ImportOpts, json: bool, p: Paint) -> Result<(), Error> {
    let items = import::last_wins(items);
    let mut config = Config::load(config::default_path()?)?;
    if items.iter().any(|it| config.abbrs.get(it.scope, &it.key) != Some(&it.expansion)) {
        config.check_editable()?;
    }
    if !opts.force {
        let conflicts: Vec<error::Conflict> =
            items.iter().filter_map(|it| config.conflict(it.scope, &it.key, &it.expansion)).collect();
        if !conflicts.is_empty() {
            return Err(Error::Conflict { config: config.path, conflicts });
        }
    }
    let mut results = Vec::with_capacity(items.len());
    for it in items {
        let expand = Some(it.expansion.to_raw());
        let change = config.put(it.scope, it.key.clone(), it.expansion, true)?;
        results.push(ResultJson { key: it.key.to_string(), scope: it.scope, change, expand });
    }
    finish_mutation(&config, opts.dry_run, results, json, p)
}

fn finish_mutation(
    config: &Config,
    dry_run: bool,
    results: Vec<ResultJson>,
    json: bool,
    p: Paint,
) -> Result<(), Error> {
    if !dry_run {
        config.save()?;
    }
    let report = MutationJson { config: &config.path, dry_run, results };
    emit(json, &report, || mutation_human(&report, p));
    Ok(())
}

/// One line per result. A change that was written ends with when it takes effect: on the line
/// itself for one result, on a line of its own after several.
fn mutation_human(report: &MutationJson, p: Paint) -> String {
    const EFFECT: &str = "takes effect at the next prompt";
    let wrote = !report.dry_run
        && report
            .results
            .iter()
            .any(|r| matches!(r.change, Change::Added | Change::Updated | Change::Removed));
    let single = report.results.len() == 1;
    let mut out = String::new();
    for r in &report.results {
        let (status, before, after) = match (r.change, report.dry_run) {
            (Change::Added, false) => (Status::Pass, "added ", ""),
            (Change::Added, true) => (Status::Pass, "would add ", ""),
            (Change::Updated, false) => (Status::Pass, "updated ", ""),
            (Change::Updated, true) => (Status::Pass, "would update ", ""),
            (Change::Removed, false) => (Status::Pass, "removed ", ""),
            (Change::Removed, true) => (Status::Pass, "would remove ", ""),
            (Change::Unchanged, _) => (Status::Skip, "unchanged ", ""),
            (Change::Absent, _) => (Status::Skip, "", " is not defined"),
        };
        let scope = if r.scope == Scope::Global { "global " } else { "" };
        let mut text = format!("{before}{scope}{}{after}", p.paint(KEY, &r.key));
        if let Some(e) = &r.expand {
            let _ = write!(text, " → {}", ui::raw_expansion(e, p));
        }
        if wrote && single {
            let _ = write!(text, " {}", p.paint(ui::DIM, format!("({EFFECT})")));
        }
        out += &status.line(p, &text, None);
    }
    if report.results.is_empty() {
        out.push_str("nothing to import\n");
    }
    if wrote && !single {
        let _ = writeln!(out, "{}", p.paint(ui::DIM, EFFECT));
    }
    if report.dry_run {
        let _ = writeln!(out, "{}", p.paint(ui::DIM, "dry run: config not written"));
    }
    out
}

fn check(config: &Config) -> Vec<WarningJson> {
    let path_dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let mut warnings = Vec::new();
    let sets =
        std::iter::once((None, &config.abbrs)).chain(config.dirs.iter().map(|(d, set)| (Some(d.raw()), set)));
    for (dir, set) in sets {
        let within = dir.map(|d| format!(" in {d}")).unwrap_or_default();
        for key in set.scope(Scope::Command).keys() {
            if let Some(path) = find_executable(&path_dirs, key.as_str()) {
                warnings.push(WarningJson {
                    code: "shadows_command",
                    key: key.to_string(),
                    scope: Scope::Command,
                    message: format!(
                        "{key} hides the command {} in command position{within}",
                        path.display()
                    ),
                    path: Some(path),
                    dir: dir.map(str::to_owned),
                });
            }
            // In a directory, the global keys from outside any dir apply too.
            let base_global = dir.is_some() && config.abbrs.scope(Scope::Global).contains_key(key);
            if set.scope(Scope::Global).contains_key(key) || base_global {
                warnings.push(WarningJson {
                    code: "duplicate_across_scopes",
                    key: key.to_string(),
                    scope: Scope::Global,
                    message: format!(
                        "{key} is defined in both scopes{within}; the command one wins in command position"
                    ),
                    path: None,
                    dir: dir.map(str::to_owned),
                });
            }
        }
        // A global key in a directory meets the command key of the same name from outside any dir.
        let base = config.abbrs.scope(Scope::Command);
        for key in set.scope(Scope::Global).keys() {
            if dir.is_some() && base.contains_key(key) && !set.scope(Scope::Command).contains_key(key) {
                warnings.push(WarningJson {
                    code: "duplicate_across_scopes",
                    key: key.to_string(),
                    scope: Scope::Global,
                    message: format!(
                        "{key} is defined in both scopes{within}; the command one wins in command position"
                    ),
                    path: None,
                    dir: dir.map(str::to_owned),
                });
            }
        }
    }
    warnings
}

pub(crate) fn find_executable(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if name.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|d| d.join(name))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}
