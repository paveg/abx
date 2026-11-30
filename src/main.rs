mod abbr;
mod config;
mod error;
mod import;
mod line;
mod zsh;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use serde::Serialize;
use serde_json::json;

use crate::abbr::{Expansion, Key, Scope};
use crate::config::{Change, Config};
use crate::error::Error;
use crate::line::Outcome;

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
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the zsh script, or write it to a cache file that reloads itself
    Init {
        shell: Shell,
        /// Write the script to FILE and enable reloading when the config changes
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
    Expand { line: String },
    /// Validate the config and warn about likely mistakes
    Check,
    /// Print the JSON Schema of the config file
    Schema,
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
        Err(e) if !e.use_stderr() => {
            let _ = e.print();
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            if json {
                let message = e.render().to_string();
                write_stdout(&to_json(&json!({"error": {"code": "usage", "message": message.trim_end()}})));
            } else {
                let _ = e.print();
            }
            return ExitCode::from(2);
        }
    };
    match run(cli.command, cli.json) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if cli.json {
                write_stdout(&to_json(&json!({"error": error_json(&e)})));
            } else {
                let mut msg = format!("abx: {e}\n");
                for c in e.conflicts() {
                    let _ = writeln!(
                        msg,
                        "  {} ({}): has {:?}, requested {:?}",
                        c.key,
                        c.scope.as_str(),
                        c.existing,
                        c.requested
                    );
                }
                let _ = io::stderr().write_all(msg.as_bytes());
            }
            ExitCode::from(1)
        }
    }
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
}

fn run(cmd: Cmd, json: bool) -> Result<(), Error> {
    match cmd {
        Cmd::Init { shell: Shell::Zsh, output, print_loader } => init(output, print_loader, json),
        Cmd::Add { key, expansion, global, force, dry_run } => {
            let key = Key::parse(&key)?;
            let expansion = Expansion::parse(&expansion)?;
            let scope = Scope::from_global(global);
            let mut config = Config::load(config::default_path()?)?;
            let change = config.put(scope, key.clone(), expansion.clone(), force)?;
            let result = ResultJson { key: key.to_string(), scope, change, expand: Some(expansion.to_raw()) };
            finish_mutation(&config, dry_run, vec![result], json)
        }
        Cmd::Rm { key, global, dry_run } => {
            let key = Key::parse(&key)?;
            let scope = Scope::from_global(global);
            let mut config = Config::load(config::default_path()?)?;
            let change = config.remove(scope, &key)?;
            let result = ResultJson { key: key.to_string(), scope, change, expand: None };
            finish_mutation(&config, dry_run, vec![result], json)
        }
        Cmd::Ls => {
            let config = Config::load(config::default_path()?)?;
            let abbreviations: Vec<AbbrJson> = config
                .abbrs
                .iter()
                .map(|(scope, key, e)| AbbrJson { key: key.as_str(), scope, expand: e.to_raw() })
                .collect();
            emit(json, &json!({"config": config.path, "abbreviations": abbreviations}), || {
                let width = abbreviations.iter().map(|a| a.key.chars().count()).max().unwrap_or(0);
                let mut out = String::new();
                for a in &abbreviations {
                    let tag = if a.scope == Scope::Global { "  (global)" } else { "" };
                    let _ = writeln!(out, "{:<width$}  {}{tag}", a.key, a.expand.replace('\n', "\\n"));
                }
                out
            });
            Ok(())
        }
        Cmd::Expand { line } => {
            let config = Config::load(config::default_path()?)?;
            let (report, human) = match line::expand(&config.abbrs, &line) {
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
            let report =
                json!({"config": config.path, "abbreviations": config.abbrs.len(), "warnings": warnings});
            emit(json, &report, || {
                let mut out =
                    format!("ok: {} abbreviations in {}\n", config.abbrs.len(), config.path.display());
                for w in &warnings {
                    let _ = writeln!(out, "warning: {}", w.message);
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
            import(import::parse(format, &input)?, opts, json)
        }
    }
}

fn init(output: Option<PathBuf>, print_loader: bool, json: bool) -> Result<(), Error> {
    if print_loader {
        emit(json, &json!({"loader": zsh::LOADER}), || zsh::LOADER.to_owned());
        return Ok(());
    }
    let config_path = config::default_path()?;
    let Some(output) = output else {
        let script = zsh::script(&Config::load(config_path)?.abbrs, None);
        emit(json, &json!({"script": script}), || script.clone());
        return Ok(());
    };
    let output = std::path::absolute(&output).map_err(|source| Error::Io { path: output, source })?;
    // On a bad config, mark the old cache fresh so the precmd hook reports the error once and
    // keeps the last good abbreviations instead of rerunning abx before every prompt.
    let config = Config::load(config_path.clone()).inspect_err(|_| touch(&output))?;
    let bin =
        std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_else(|_| PathBuf::from("abx"));
    let sync = zsh::Sync { config: &config_path, cache: &output, bin: &bin };
    let script = zsh::script(&config.abbrs, Some(&sync));
    config::write_atomic(&output, script.as_bytes(), false)
        .map_err(|source| Error::Io { path: output.clone(), source })?;
    if json {
        let generation = script.lines().next().and_then(|l| l.strip_prefix("# abx ")).unwrap_or_default();
        let report = json!({"output": output, "config": config_path, "generation": generation, "abbreviations": config.abbrs.len()});
        write_stdout(&to_json(&report));
    }
    Ok(())
}

fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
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

fn import(items: Vec<import::Imported>, opts: ImportOpts, json: bool) -> Result<(), Error> {
    // A later definition of the same key and scope replaces an earlier one, as in the shell.
    let last: HashMap<(Scope, &Key), usize> =
        items.iter().enumerate().map(|(i, it)| ((it.scope, &it.key), i)).collect();
    let keep: Vec<bool> = (0..items.len()).map(|i| last[&(items[i].scope, &items[i].key)] == i).collect();
    let items: Vec<import::Imported> =
        items.into_iter().zip(keep).filter_map(|(it, k)| k.then_some(it)).collect();

    let mut config = Config::load(config::default_path()?)?;
    if !opts.force {
        let conflicts: Vec<error::Conflict> = items
            .iter()
            .filter_map(|it| {
                let existing = config.abbrs.get(it.scope, &it.key).filter(|e| **e != it.expansion)?;
                Some(error::Conflict {
                    scope: it.scope,
                    key: it.key.to_string(),
                    existing: existing.to_raw(),
                    requested: it.expansion.to_raw(),
                })
            })
            .collect();
        if !conflicts.is_empty() {
            return Err(Error::Conflict(conflicts));
        }
    }
    let mut results = Vec::with_capacity(items.len());
    for it in items {
        let expand = Some(it.expansion.to_raw());
        let change = config.put(it.scope, it.key.clone(), it.expansion, true)?;
        results.push(ResultJson { key: it.key.to_string(), scope: it.scope, change, expand });
    }
    finish_mutation(&config, opts.dry_run, results, json)
}

fn finish_mutation(
    config: &Config,
    dry_run: bool,
    results: Vec<ResultJson>,
    json: bool,
) -> Result<(), Error> {
    if !dry_run {
        config.save()?;
    }
    let report = MutationJson { config: &config.path, dry_run, results };
    emit(json, &report, || {
        let mut out = String::new();
        for r in &report.results {
            let change = serde_json::to_value(r.change)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            let _ = write!(out, "{change} {} ({})", r.key, r.scope.as_str());
            if let Some(e) = &r.expand {
                let _ = write!(out, ": {}", e.replace('\n', "\\n"));
            }
            out.push('\n');
        }
        if dry_run {
            out.push_str("dry run: config not written\n");
        }
        out
    });
    Ok(())
}

fn check(config: &Config) -> Vec<WarningJson> {
    let path_dirs: Vec<PathBuf> =
        std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let mut warnings = Vec::new();
    for key in config.abbrs.scope(Scope::Command).keys() {
        if let Some(path) = find_executable(&path_dirs, key.as_str()) {
            warnings.push(WarningJson {
                code: "shadows_command",
                key: key.to_string(),
                scope: Scope::Command,
                message: format!("{key} hides the command {} in command position", path.display()),
                path: Some(path),
            });
        }
        if config.abbrs.scope(Scope::Global).contains_key(key) {
            warnings.push(WarningJson {
                code: "duplicate_across_scopes",
                key: key.to_string(),
                scope: Scope::Global,
                message: format!("{key} is defined in both scopes; the command one wins in command position"),
                path: None,
            });
        }
    }
    warnings
}

fn find_executable(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    if name.contains('/') {
        return None;
    }
    dirs.iter()
        .map(|d| d.join(name))
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}
