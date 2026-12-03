//! The config file: where it lives, how it parses into an [`AbbrSet`], and edits that keep the
//! user's comments and formatting.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_spanned::Spanned;
use toml_edit::{ArrayOfTables, DocumentMut, Item, RawString, Table, value};

use crate::abbr::{AbbrSet, Dir, Expansion, Key, Scope};
use crate::error::{Conflict, Error, Snippet};

/// The config file format. `abx schema` prints the JSON Schema of this type.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(title = "abx config")]
pub struct RawConfig {
    /// Settings for what abx shows while you type. Each one is off unless set.
    #[serde(default)]
    options: RawOptions,
    /// Abbreviations, one `[[abbr]]` table each.
    #[serde(default)]
    abbr: Vec<RawAbbr>,
}

#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RawOptions {
    /// Highlight the word left of the cursor while the next Space would expand it. true uses
    /// underline. A string is a zle highlight style such as "fg=cyan,underline". Needs zsh 5.9.
    #[schemars(with = "Option<RawHighlight>")]
    highlight_pending: Option<Spanned<RawHighlight>>,
    /// Highlight the text that Space, ;, | or & just inserted, until the next key. true uses bold.
    /// A string is a zle highlight style such as "fg=green". Needs zsh 5.9.
    #[schemars(with = "Option<RawHighlight>")]
    highlight_expanded: Option<Spanned<RawHighlight>>,
}

/// `true` for the default style, `false` for off, or a zle highlight style.
#[derive(JsonSchema)]
#[serde(untagged)]
enum RawHighlight {
    Enabled(bool),
    Style(String),
}

/// By hand, so a wrong type gets a message that names what is accepted.
impl<'de> Deserialize<'de> for RawHighlight {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = RawHighlight;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("true, false, or a zle highlight style such as \"underline\"")
            }
            fn visit_bool<E>(self, v: bool) -> Result<RawHighlight, E> {
                Ok(RawHighlight::Enabled(v))
            }
            fn visit_str<E>(self, v: &str) -> Result<RawHighlight, E> {
                Ok(RawHighlight::Style(v.to_owned()))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

/// A zle highlight style such as `underline` or `fg=#ff8800,bold`: attributes joined by commas,
/// in the form `region_highlight` takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style(String);

impl Style {
    fn parse(s: &str) -> Option<Style> {
        let valid = !s.is_empty()
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '=' | ',' | '#' | '-' | '_'));
        valid.then(|| Style(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The `[options]` table. `None` turns a highlight off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    /// The style of the word left of the cursor while it would expand.
    pub highlight_pending: Option<Style>,
    /// The style of the text a trigger key just inserted, until the next key.
    pub highlight_expanded: Option<Style>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RawAbbr {
    /// The word to type. Must be non-empty and contain no whitespace, no control characters, and
    /// none of ; | & ( ) < > ' " ` \
    #[schemars(with = "String", length(min = 1))]
    key: Spanned<String>,
    /// The text that replaces the key. The first lone % marks where the cursor lands; %% is a
    /// literal %.
    #[schemars(with = "String")]
    expand: Spanned<String>,
    /// Expand anywhere on the line instead of only in command position.
    #[serde(default)]
    global: bool,
    /// Expand only in this directory and the directories inside it: an absolute path, or one
    /// that starts with ~/ for your home directory. In a directory that several entries for the
    /// same key match, the innermost one wins, then the entry without dir.
    #[schemars(with = "Option<String>")]
    dir: Option<Spanned<String>>,
}

/// `$ABX_CONFIG`, else `$XDG_CONFIG_HOME/abx/config.toml`, else `~/.config/abx/config.toml`.
pub fn default_path() -> Result<PathBuf, Error> {
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let path = if let Some(p) = var("ABX_CONFIG") {
        p
    } else if let Some(dir) = var("XDG_CONFIG_HOME").filter(|d| d.is_absolute()) {
        dir.join("abx/config.toml")
    } else {
        var("HOME").ok_or(Error::NoConfigPath)?.join(".config/abx/config.toml")
    };
    std::path::absolute(&path).map_err(|source| Error::Io { path, source })
}

/// Where the config file defines each key: the byte range of its `key` value.
pub type Spans = HashMap<(Scope, Key), Range<usize>>;

/// Abbreviations limited to a directory, by directory.
pub type Dirs = BTreeMap<Dir, AbbrSet>;

/// What a config file holds.
#[derive(Debug)]
pub struct Parsed {
    pub abbrs: AbbrSet,
    pub dirs: Dirs,
    pub options: Options,
    pub spans: Spans,
}

/// Parse config text. `path` only labels errors. A `dir` that starts with `~` takes `$HOME`.
pub fn parse(path: &Path, src: &str) -> Result<Parsed, Error> {
    let home = std::env::var("HOME").ok();
    parse_with_home(path, src, home.as_deref())
}

fn parse_with_home(path: &Path, src: &str, home: Option<&str>) -> Result<Parsed, Error> {
    let raw: RawConfig = toml_edit::de::from_str(src).map_err(|e| Error::ConfigSyntax {
        path: path.to_owned(),
        at: e.span().map(|span| Snippet::new(src, span)),
        message: e.message().to_owned(),
    })?;
    let invalid = |span, message, hint| Error::ConfigInvalid {
        path: path.to_owned(),
        at: Snippet::new(src, span),
        message,
        hint,
    };
    let line_of = |span: &Range<usize>| src[..span.start].matches('\n').count() + 1;
    let mut abbrs = AbbrSet::default();
    let mut dirs = Dirs::new();
    let mut spans = Spans::new();
    let mut dir_spans: HashMap<(Dir, Scope, Key), Range<usize>> = HashMap::new();
    for a in raw.abbr {
        let (raw_key, raw_expand) = (a.key.get_ref(), a.expand.get_ref());
        let key = Key::parse(raw_key)
            .map_err(|e| invalid(a.key.span(), format!("{e}: {raw_key:?}"), e.hint(raw_key)))?;
        let expansion = Expansion::parse(raw_expand)
            .map_err(|e| invalid(a.expand.span(), format!("{key}: {e}"), e.hint(raw_expand)))?;
        let scope = Scope::from_global(a.global);
        let dir = match &a.dir {
            Some(d) => Some(
                Dir::parse(d.get_ref(), home)
                    .map_err(|e| invalid(d.span(), format!("{key}: {e}: {:?}", d.get_ref()), None))?,
            ),
            None => None,
        };
        let first = match &dir {
            Some(d) => dir_spans.insert((d.clone(), scope, key.clone()), a.key.span()),
            None => spans.insert((scope, key.clone()), a.key.span()),
        };
        if let Some(first) = first {
            let (first, line) = (line_of(&first), line_of(&a.key.span()));
            let within = dir.as_ref().map(|d| format!(" in dir {:?}", d.path())).unwrap_or_default();
            let msg = format!(
                "duplicate {} key {:?}{within}, first defined on line {first}",
                scope.as_str(),
                key.as_str()
            );
            let hint = if !inline_abbrs(src) {
                format!("delete the [[abbr]] table on line {first} or the one on line {line}")
            } else if first == line {
                format!("delete one of the two entries with key {:?} on line {line}", key.as_str())
            } else {
                format!("delete the entry on line {first} or the one on line {line}")
            };
            return Err(invalid(a.key.span(), msg, Some(hint)));
        }
        match dir {
            Some(d) => dirs.entry(d).or_default().insert(scope, key, expansion),
            None => abbrs.insert(scope, key, expansion),
        };
    }
    let highlight = |raw: Option<Spanned<RawHighlight>>, name: &str, default: &str| {
        let Some(raw) = raw else { return Ok(None) };
        let span = raw.span();
        match raw.into_inner() {
            RawHighlight::Enabled(false) => Ok(None),
            RawHighlight::Enabled(true) => Ok(Some(Style(default.to_owned()))),
            RawHighlight::Style(s) => Style::parse(&s).map(Some).ok_or_else(|| {
                let msg = format!(
                    "{name}: {s:?} is not a zle highlight style; write attributes such as underline or fg=cyan,bold, joined by commas"
                );
                invalid(span, msg, None)
            }),
        }
    };
    let options = Options {
        highlight_pending: highlight(raw.options.highlight_pending, "highlight_pending", "underline")?,
        highlight_expanded: highlight(raw.options.highlight_expanded, "highlight_expanded", "bold")?,
    };
    Ok(Parsed { abbrs, dirs, options, spans })
}

/// Whether the file writes its abbreviations as an `abbr = [...]` array instead of `[[abbr]]`
/// tables. Only for an error that has already parsed `src`.
fn inline_abbrs(src: &str) -> bool {
    src.parse::<DocumentMut>().is_ok_and(|doc| doc.get("abbr").is_some_and(|abbr| !abbr.is_array_of_tables()))
}

/// What an edit did to one abbreviation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Added,
    Updated,
    Unchanged,
    Removed,
    Absent,
}

/// A loaded config. Edits change both `abbrs` and the TOML document; `save` writes the document.
pub struct Config {
    pub path: PathBuf,
    /// Abbreviations without a `dir`. Edits change only these.
    pub abbrs: AbbrSet,
    pub dirs: Dirs,
    pub options: Options,
    spans: Spans,
    src: String,
    doc: Option<DocumentMut>,
}

impl Config {
    /// Load and validate. A missing file is an empty config.
    pub fn load(path: PathBuf) -> Result<Config, Error> {
        let src = match fs::read_to_string(&path) {
            Ok(src) => src,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(source) => return Err(Error::Io { path, source }),
        };
        let Parsed { abbrs, dirs, options, spans } = parse(&path, &src)?;
        Ok(Config { path, abbrs, dirs, options, spans, src, doc: None })
    }

    /// Every abbreviation, those limited to a directory included.
    pub fn len(&self) -> usize {
        self.abbrs.len() + self.dirs.values().map(AbbrSet::len).sum::<usize>()
    }

    /// The conflict that putting `requested` at `key` would cause, if `key` exists with a
    /// different expansion.
    pub fn conflict(&self, scope: Scope, key: &Key, requested: &Expansion) -> Option<Conflict> {
        let existing = self.abbrs.get(scope, key).filter(|e| *e != requested)?;
        Some(Conflict {
            scope,
            key: key.to_string(),
            existing: existing.to_raw(),
            requested: requested.to_raw(),
            at: self.spans.get(&(scope, key.clone())).map(|span| Snippet::new(&self.src, span.clone())),
        })
    }

    /// Make `key` expand to `expansion` in `scope`. A different existing expansion is a conflict
    /// unless `force` is set.
    pub fn put(
        &mut self,
        scope: Scope,
        key: Key,
        expansion: Expansion,
        force: bool,
    ) -> Result<Change, Error> {
        if self.abbrs.get(scope, &key) == Some(&expansion) {
            return Ok(Change::Unchanged);
        }
        // Before the conflict check: neither its hint, --force, nor `abx rm` works on a file abx
        // cannot edit.
        self.check_editable()?;
        let change = match self.abbrs.get(scope, &key) {
            Some(_) if !force => {
                let conflicts = self.conflict(scope, &key, &expansion).into_iter().collect();
                return Err(Error::Conflict { config: self.path.clone(), conflicts });
            }
            Some(_) => Change::Updated,
            None => Change::Added,
        };
        let blank_file = self.src.trim().is_empty();
        // toml_edit keeps comments after the last item as the document's trailing text and renders
        // new tables before it. Before the first table, that text is the file's header, such as the
        // commented examples `abx setup` writes, so it moves in front of the new table.
        let doc = self.document()?;
        let mut header = String::new();
        if doc.get("abbr").is_none() && doc.trailing().as_str().is_some_and(|t| !t.trim().is_empty()) {
            header = doc.trailing().as_str().unwrap_or_default().to_owned();
            doc.set_trailing("");
            if !header.ends_with('\n') {
                header.push('\n');
            }
        }
        let tables = self.tables()?;
        let raw = expansion.to_raw();
        match position(tables, scope, &key) {
            Some(i) => {
                let item = &mut tables.get_mut(i).expect("position is in bounds")["expand"];
                let decor = item.as_value().map(|v| v.decor().clone()).unwrap_or_default();
                *item = value(raw);
                if let Some(v) = item.as_value_mut() {
                    *v.decor_mut() = decor;
                }
            }
            None => {
                let mut t = Table::new();
                t["key"] = value(key.as_str());
                t["expand"] = value(raw);
                if scope == Scope::Global {
                    t["global"] = value(true);
                }
                if !header.is_empty() {
                    t.decor_mut().set_prefix(header + "\n");
                } else if !(tables.is_empty() && blank_file) {
                    t.decor_mut().set_prefix("\n");
                }
                tables.push(t);
            }
        }
        self.abbrs.insert(scope, key, expansion);
        Ok(change)
    }

    pub fn remove(&mut self, scope: Scope, key: &Key) -> Result<Change, Error> {
        if self.abbrs.get(scope, key).is_none() {
            return Ok(Change::Absent);
        }
        let tables = self.tables()?;
        let i = position(tables, scope, key).expect("parsed config and document agree");
        let removed = tables.remove(i);
        // toml_edit keeps the comments above a table in the table's decor. They can be the file's
        // header or a section heading, so they stay, above whatever followed the table.
        let comments = removed.decor().prefix().and_then(RawString::as_str).filter(|c| !c.trim().is_empty());
        if let (Some(comments), Some(at)) = (comments, removed.position()) {
            keep_comments(self.document()?, at, comments);
        }
        self.abbrs.remove(scope, key);
        Ok(Change::Removed)
    }

    /// Write the edited document. Does nothing when no edit changed anything.
    pub fn save(&self) -> Result<(), Error> {
        let Some(doc) = &self.doc else { return Ok(()) };
        write_atomic(&self.path, doc.to_string().as_bytes(), true)
            .map_err(|source| Error::Io { path: self.path.clone(), source })
    }

    /// The editable document, parsed on first use.
    fn document(&mut self) -> Result<&mut DocumentMut, Error> {
        let Config { path, src, doc, .. } = self;
        match doc {
            Some(doc) => Ok(doc),
            None => Ok(doc.insert(src.parse().map_err(|e: toml_edit::TomlError| Error::ConfigSyntax {
                path: path.clone(),
                at: e.span().map(|span| Snippet::new(src, span)),
                message: e.message().to_owned(),
            })?)),
        }
    }

    /// An error unless abx may write the file and abbreviations are written as `[[abbr]]` tables,
    /// or not written yet. Every edit runs it first, so a dry run refuses what the real run would.
    pub fn check_editable(&mut self) -> Result<(), Error> {
        check_writable(&self.path)?;
        match self.document()?.get("abbr") {
            Some(abbr) if !abbr.is_array_of_tables() => Err(Error::ConfigUnsupported {
                path: self.path.clone(),
                message: "abx can only edit abbreviations written as [[abbr]] tables".to_owned(),
            }),
            _ => Ok(()),
        }
    }

    fn tables(&mut self) -> Result<&mut ArrayOfTables, Error> {
        self.check_editable()?;
        let tables = self.document()?.entry("abbr").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
        Ok(tables.as_array_of_tables_mut().expect("check_editable passed"))
    }
}

/// Put `comments`, the text above a removed table at position `at`, in front of the table that
/// followed it, or at the end of the file when none did.
fn keep_comments(doc: &mut DocumentMut, at: isize, comments: &str) {
    let comments = comments.trim_end();
    match next_table(doc, at) {
        Some(next) => {
            // The comments, a blank line, then the next table's own comments and header.
            let rest = next.decor().prefix().and_then(RawString::as_str).unwrap_or_default();
            let prefix = format!("{comments}\n\n{}", skip_blank_lines(rest));
            next.decor_mut().set_prefix(prefix);
        }
        None => {
            let trailing = match skip_blank_lines(doc.trailing().as_str().unwrap_or_default()) {
                "" => format!("{comments}\n"),
                rest => format!("{comments}\n\n{rest}"),
            };
            doc.set_trailing(trailing);
        }
    }
}

/// The first table toml_edit renders after position `at`. A table added since parsing has no
/// position and renders after the one before it, as `DocumentMut`'s `Display` orders them.
fn next_table(doc: &mut DocumentMut, at: isize) -> Option<&mut Table> {
    let mut last = 0;
    let mut next: Option<(isize, &mut Table)> = None;
    for (_, item) in doc.as_table_mut().iter_mut() {
        let tables: Vec<&mut Table> = match item {
            Item::Table(t) => vec![t],
            Item::ArrayOfTables(a) => a.iter_mut().collect(),
            _ => Vec::new(),
        };
        for t in tables.into_iter().filter(|t| !t.is_dotted() && !t.is_implicit()) {
            let pos = t.position().unwrap_or(last);
            last = pos;
            if pos > at && next.as_ref().is_none_or(|(best, _)| pos < *best) {
                next = Some((pos, t));
            }
        }
    }
    next.map(|(_, t)| t)
}

fn skip_blank_lines(mut s: &str) -> &str {
    while let Some((line, rest)) = s.split_once('\n')
        && line.trim().is_empty()
    {
        s = rest;
    }
    if s.trim().is_empty() { "" } else { s }
}

/// The table without a `dir` that defines `key` in `scope`.
fn position(tables: &ArrayOfTables, scope: Scope, key: &Key) -> Option<usize> {
    tables.iter().position(|t| {
        !t.contains_key("dir")
            && t.get("key").and_then(Item::as_str) == Some(key.as_str())
            && Scope::from_global(t.get("global").and_then(Item::as_bool).unwrap_or(false)) == scope
    })
}

/// The end of `path`'s chain of symlinks, which need not exist.
fn link_target(path: &Path) -> io::Result<PathBuf> {
    let mut target = path.to_owned();
    // Linux gives up on a chain of 40 links (ELOOP).
    for _ in 0..40 {
        match fs::read_link(&target) {
            Ok(next) => target = target.parent().map_or_else(|| next.clone(), |dir| dir.join(&next)),
            Err(e) if matches!(e.kind(), io::ErrorKind::InvalidInput | io::ErrorKind::NotFound) => {
                return Ok(target);
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(format!("{}: too many levels of symbolic links", path.display())))
}

/// The file that writing `path` changes: the end of its chain of symlinks, which need not exist
/// yet. Creates the directory of a path that is not a link. A link into a missing directory is an
/// error, so a write never replaces the link itself.
pub fn write_target(path: &Path) -> io::Result<PathBuf> {
    let target = link_target(path)?;
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if target == path {
        fs::create_dir_all(dir)?;
    } else if !dir.is_dir() {
        let message = format!(
            "{} is a symlink to {}, but {} does not exist",
            path.display(),
            target.display(),
            dir.display()
        );
        return Err(io::Error::new(io::ErrorKind::NotFound, message));
    }
    Ok(target)
}

/// The Nix store: `$NIX_STORE_DIR`, else `/nix/store`.
fn nix_store() -> PathBuf {
    std::env::var_os("NIX_STORE_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| "/nix/store".into(), PathBuf::from)
}

/// An error when writing the config at `path` would write into the Nix store, as when
/// home-manager's `programs.abx.settings` links it there. Files in the store must never change,
/// even where its permissions let root or a single-user install write.
pub fn check_writable(path: &Path) -> Result<(), Error> {
    check_writable_in(path, &nix_store())
}

fn check_writable_in(path: &Path, store: &Path) -> Result<(), Error> {
    let stores = [store.to_owned(), fs::canonicalize(store).unwrap_or_else(|_| store.to_owned())];
    let in_store = |p: &Path| stores.iter().any(|s| p.starts_with(s));
    let refuse = |target: PathBuf| Err(Error::ConfigInStore { path: path.to_owned(), target });
    if in_store(path) {
        return refuse(path.to_owned());
    }
    let target = link_target(path).map_err(|source| Error::Io { path: path.to_owned(), source })?;
    let resolved = resolve_dirs(&target);
    if in_store(&target) || in_store(&resolved) { refuse(resolved) } else { Ok(()) }
}

/// `path` with the links in its directories resolved: the deepest directory that exists,
/// canonicalized, joined with the names below it that do not exist yet. Any directory on the way
/// may be a link, as when home-manager links all of `~/.config` into the store and `abx` is not
/// in it yet; `write_target` would create the rest inside the link's target.
fn resolve_dirs(path: &Path) -> PathBuf {
    let mut missing = Vec::new();
    let mut dir = path;
    while let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) {
        missing.push(name);
        dir = parent;
        if let Ok(real) = fs::canonicalize(dir) {
            return missing.iter().rev().fold(real, |p, name| p.join(name));
        }
    }
    path.to_owned()
}

/// Replace `path` with `contents` in one rename, so readers never see a partial file. Writes
/// through a symlink to its target, so dotfile managers keep their links, and keeps the target's
/// permissions. `durable` adds an fsync before the rename; files abx can regenerate skip it.
pub fn write_atomic(path: &Path, contents: &[u8], durable: bool) -> io::Result<()> {
    let target = write_target(path)?;
    let name = target.file_name().ok_or_else(|| io::Error::other("path has no file name"))?;
    let dir = target.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.{}.tmp", name.to_string_lossy(), std::process::id()));
    let write = || {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(contents)?;
        if let Ok(meta) = fs::metadata(&target) {
            file.set_permissions(meta.permissions())?;
        }
        if durable {
            file.sync_all()?;
        }
        fs::rename(&tmp, &target)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_str(src: &str) -> Result<AbbrSet, Error> {
        parse(Path::new("config.toml"), src).map(|p| p.abbrs)
    }

    fn parse_options(src: &str) -> Result<Options, Error> {
        parse(Path::new("config.toml"), src).map(|p| p.options)
    }

    fn key(s: &str) -> Key {
        Key::parse(s).unwrap()
    }

    #[test]
    fn parses_scopes_and_cursor_markers() {
        let set = parse_str(
            r#"
[[abbr]]
key = "gs"
expand = "git status"

[[abbr]]
key = "gcm"
expand = "git commit -m \"%\""

[[abbr]]
key = "G"
expand = "| grep"
global = true
"#,
        )
        .unwrap();
        assert_eq!(set.get(Scope::Command, &key("gs")).unwrap().text(), "git status");
        assert_eq!(set.get(Scope::Command, &key("gcm")).unwrap().split(), ("git commit -m \"", "\""));
        assert_eq!(set.get(Scope::Global, &key("G")).unwrap().text(), "| grep");
        assert!(set.get(Scope::Command, &key("G")).is_none());
    }

    #[test]
    fn empty_and_comment_only_files_are_empty_configs() {
        assert_eq!(parse_str("").unwrap().len(), 0);
        assert_eq!(parse_str("# nothing yet\n").unwrap().len(), 0);
    }

    #[test]
    fn duplicate_key_in_one_scope_names_both_lines() {
        let src = "[[abbr]]\nkey = \"gs\"\nexpand = \"a\"\n\n[[abbr]]\nkey = \"gs\"\nexpand = \"b\"\n";
        let err = parse_str(src).unwrap_err();
        assert_eq!(err.code(), "config_invalid");
        assert_eq!(err.line(), Some(6));
        assert_eq!(err.message(), "duplicate command key \"gs\", first defined on line 2");
        assert_eq!(err.hint().as_deref(), Some("delete the [[abbr]] table on line 2 or the one on line 6"));
    }

    #[test]
    fn same_key_in_both_scopes_is_allowed() {
        let src =
            "[[abbr]]\nkey = \"x\"\nexpand = \"a\"\n[[abbr]]\nkey = \"x\"\nexpand = \"b\"\nglobal = true\n";
        assert_eq!(parse_str(src).unwrap().len(), 2);
    }

    #[test]
    fn invalid_key_and_expansion_report_their_line() {
        let err = parse_str("[[abbr]]\nkey = \"g s\"\nexpand = \"x\"\n").unwrap_err();
        assert_eq!((err.code(), err.line()), ("config_invalid", Some(2)));
        let err = parse_str("[[abbr]]\nkey = \"d\"\nexpand = \"date +%Y-%m\"\n").unwrap_err();
        assert_eq!((err.code(), err.line()), ("config_invalid", Some(3)));
    }

    #[test]
    fn unknown_fields_and_bad_toml_are_syntax_errors_with_lines() {
        let err = parse_str("[[abbr]]\nkey = \"gs\"\nexpnd = \"x\"\n").unwrap_err();
        assert_eq!(err.code(), "config_syntax");
        assert!(err.line().is_some(), "{err}");
        let err = parse_str("[[abbr]]\nkey = \n").unwrap_err();
        assert_eq!((err.code(), err.line()), ("config_syntax", Some(2)));
    }

    #[test]
    fn options_are_off_unless_set() {
        assert_eq!(parse_options("").unwrap(), Options::default());
        let off = "[options]\nhighlight_pending = false\nhighlight_expanded = false\n";
        assert_eq!(parse_options(off).unwrap(), Options::default());
    }

    #[test]
    fn highlight_takes_true_for_the_default_style_or_a_style() {
        let src = "[options]\nhighlight_pending = true\nhighlight_expanded = \"fg=#ff8800,bold\"\n";
        let o = parse_options(src).unwrap();
        assert_eq!(o.highlight_pending.as_ref().map(Style::as_str), Some("underline"));
        assert_eq!(o.highlight_expanded.as_ref().map(Style::as_str), Some("fg=#ff8800,bold"));
        let o = parse_options("[options]\nhighlight_expanded = true\n").unwrap();
        assert_eq!(o.highlight_expanded.as_ref().map(Style::as_str), Some("bold"));
    }

    #[test]
    fn bad_options_report_their_line() {
        for (src, code, line) in [
            ("[options]\nhighlight_pending = \"fg=red bold\"\n", "config_invalid", Some(2)),
            ("\n[options]\nhighlight_expanded = \"\"\n", "config_invalid", Some(3)),
            ("[options]\nhighlight_pending = \"$(id)\"\n", "config_invalid", Some(2)),
            ("[options]\nhighlight_pending = 3\n", "config_syntax", Some(2)),
            ("[options]\nhighlight = true\n", "config_syntax", Some(2)),
        ] {
            let err = parse_options(src).unwrap_err();
            assert_eq!((err.code(), err.line()), (code, line), "{src:?}: {err}");
        }
    }

    fn config(src: &str) -> Config {
        let path = PathBuf::from("config.toml");
        let Parsed { abbrs, dirs, options, spans } = parse(&path, src).unwrap();
        Config { abbrs, dirs, options, spans, path, src: src.to_owned(), doc: None }
    }

    #[test]
    fn edits_keep_the_options_table() {
        let src = "[options]\nhighlight_pending = true # on\n";
        let mut c = config(src);
        c.put(Scope::Command, key("gs"), Expansion::parse("git status").unwrap(), false).unwrap();
        let out = rendered(&c);
        assert!(out.starts_with(src), "{out}");
        assert_eq!(parse_options(&out).unwrap(), c.options);
    }

    fn rendered(c: &Config) -> String {
        c.doc.as_ref().map(|d| d.to_string()).unwrap_or_else(|| c.src.clone())
    }

    #[test]
    fn put_appends_a_table_and_keeps_comments() {
        let mut c = config("# my abbreviations\n[[abbr]]\nkey = \"gs\" # status\nexpand = \"git status\"\n");
        let change = c.put(Scope::Global, key("G"), Expansion::parse("| grep").unwrap(), false).unwrap();
        assert_eq!(change, Change::Added);
        let out = rendered(&c);
        assert!(out.starts_with("# my abbreviations\n[[abbr]]\nkey = \"gs\" # status\n"), "{out}");
        assert_eq!(parse_str(&out).unwrap(), c.abbrs);
        assert!(c.abbrs.get(Scope::Global, &key("G")).is_some());
    }

    #[test]
    fn first_table_goes_after_a_comment_only_header() {
        let header = "# examples\n# [[abbr]]\n# key = \"gs\"\n";
        let mut c = config(header);
        c.put(Scope::Command, key("gd"), Expansion::parse("git diff").unwrap(), false).unwrap();
        c.put(Scope::Command, key("gp"), Expansion::parse("git push").unwrap(), false).unwrap();
        let tables = "[[abbr]]\nkey = \"gd\"\nexpand = \"git diff\"\n\n[[abbr]]\nkey = \"gp\"\nexpand = \"git push\"\n";
        assert_eq!(rendered(&c), format!("{header}\n{tables}"));
    }

    #[test]
    fn conflict_points_at_the_existing_key() {
        let mut c = config("# mine\n[[abbr]]\nkey = \"gs\"\nexpand = \"git status\"\n");
        let err =
            c.put(Scope::Command, key("gs"), Expansion::parse("git switch").unwrap(), false).unwrap_err();
        let at = err.conflicts()[0].at.as_ref().unwrap();
        assert_eq!((at.line, at.column, at.width, at.text.as_str()), (3, 7, 4, "key = \"gs\""));
    }

    #[test]
    fn put_is_idempotent_and_conflicts_without_force() {
        let mut c = config("[[abbr]]\nkey = \"gs\"\nexpand = \"git status\"\n");
        let same = Expansion::parse("git status").unwrap();
        assert_eq!(c.put(Scope::Command, key("gs"), same, false).unwrap(), Change::Unchanged);
        assert!(c.doc.is_none(), "an unchanged put must not touch the document");
        let other = Expansion::parse("git switch").unwrap();
        let err = c.put(Scope::Command, key("gs"), other.clone(), false).unwrap_err();
        assert_eq!(err.code(), "conflict");
        assert_eq!(c.put(Scope::Command, key("gs"), other, true).unwrap(), Change::Updated);
        assert_eq!(rendered(&c), "[[abbr]]\nkey = \"gs\"\nexpand = \"git switch\"\n");
    }

    #[test]
    fn force_update_keeps_trailing_comment() {
        let mut c = config("[[abbr]]\nkey = \"gs\"\nexpand = \"git status\" # keep me\n");
        c.put(Scope::Command, key("gs"), Expansion::parse("git switch").unwrap(), true).unwrap();
        assert_eq!(rendered(&c), "[[abbr]]\nkey = \"gs\"\nexpand = \"git switch\" # keep me\n");
    }

    #[test]
    fn remove_deletes_only_the_matching_scope() {
        let src =
            "[[abbr]]\nkey = \"x\"\nexpand = \"a\"\n\n[[abbr]]\nkey = \"x\"\nexpand = \"b\"\nglobal = true\n";
        let mut c = config(src);
        assert_eq!(c.remove(Scope::Global, &key("x")).unwrap(), Change::Removed);
        assert_eq!(c.remove(Scope::Global, &key("x")).unwrap(), Change::Absent);
        let out = rendered(&c);
        let set = parse_str(&out).unwrap();
        assert_eq!(set.len(), 1);
        assert_eq!(set.get(Scope::Command, &key("x")).unwrap().text(), "a");
    }

    fn parse_home(src: &str) -> Result<Parsed, Error> {
        parse_with_home(Path::new("config.toml"), src, Some("/home/me"))
    }

    #[test]
    fn dir_entries_go_to_their_directory() {
        let src = "[[abbr]]\nkey = \"t\"\nexpand = \"make test\"\n\n\
            [[abbr]]\nkey = \"t\"\nexpand = \"bin/rails test\"\ndir = \"~/src/shop\"\n\n\
            [[abbr]]\nkey = \"t\"\nexpand = \"cargo nextest run\"\ndir = \"/home/me/src/rs/\"\n\n\
            [[abbr]]\nkey = \"t\"\nexpand = \"| tee\"\nglobal = true\ndir = \"~/src/shop\"\n";
        let p = parse_home(src).unwrap();
        assert_eq!(p.abbrs.len(), 1);
        let dirs: Vec<(&str, &str, usize)> =
            p.dirs.iter().map(|(d, s)| (d.path(), d.raw(), s.len())).collect();
        assert_eq!(
            dirs,
            [("/home/me/src/rs", "/home/me/src/rs/", 1), ("/home/me/src/shop", "~/src/shop", 2)]
        );
        let shop = &p.dirs[&Dir::parse("~/src/shop", Some("/home/me")).unwrap()];
        assert_eq!(shop.get(Scope::Command, &key("t")).unwrap().text(), "bin/rails test");
    }

    #[test]
    fn a_key_appears_once_per_directory_and_scope() {
        // The same directory spelled two ways.
        let src = "[[abbr]]\nkey = \"t\"\nexpand = \"a\"\ndir = \"~/shop\"\n\n\
            [[abbr]]\nkey = \"t\"\nexpand = \"b\"\ndir = \"/home/me/shop/\"\n";
        let err = parse_home(src).unwrap_err();
        assert_eq!(err.code(), "config_invalid");
        assert_eq!(
            err.message(),
            "duplicate command key \"t\" in dir \"/home/me/shop\", first defined on line 2"
        );
        assert_eq!(err.line(), Some(7));
    }

    #[test]
    fn a_bad_dir_points_at_its_value() {
        for (dir, msg) in [
            ("src/shop", "dir must be an absolute path or start with ~/"),
            ("~bob/x", "dir may use ~ for your home directory, not ~user"),
            ("/a/../b", "dir must not contain .."),
        ] {
            let src = format!("[[abbr]]\nkey = \"t\"\nexpand = \"x\"\ndir = \"{dir}\"\n");
            let err = parse_home(&src).unwrap_err();
            assert_eq!(err.message(), format!("t: {msg}: {dir:?}"));
            assert_eq!((err.line(), err.snippet().unwrap().column), (Some(4), 7));
        }
        let err = parse_with_home(
            Path::new("c.toml"),
            "[[abbr]]\nkey = \"t\"\nexpand = \"x\"\ndir = \"~/a\"\n",
            None,
        )
        .unwrap_err();
        assert!(err.message().contains("HOME is not set"), "{}", err.message());
    }

    #[test]
    fn edits_leave_entries_with_a_dir_alone() {
        let src = "[[abbr]]\nkey = \"t\"\nexpand = \"in shop\"\ndir = \"/shop\"\n\n\
            [[abbr]]\nkey = \"t\"\nexpand = \"make test\"\n";
        let mut c = config(src);
        assert_eq!(
            c.put(Scope::Command, key("t"), Expansion::parse("just test").unwrap(), true).unwrap(),
            Change::Updated
        );
        assert_eq!(c.remove(Scope::Command, &key("t")).unwrap(), Change::Removed);
        assert_eq!(c.remove(Scope::Command, &key("t")).unwrap(), Change::Absent);
        assert_eq!(rendered(&c), "[[abbr]]\nkey = \"t\"\nexpand = \"in shop\"\ndir = \"/shop\"\n");
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn special_characters_round_trip_through_the_file() {
        let mut c = config("");
        let raw = "echo '$HOME' \"`x`\" \\ \n 100%% done %";
        c.put(Scope::Command, key("e"), Expansion::parse(raw).unwrap(), false).unwrap();
        let set = parse_str(&rendered(&c)).unwrap();
        assert_eq!(set.get(Scope::Command, &key("e")).unwrap().to_raw(), raw);
    }

    #[test]
    fn inline_abbr_array_is_readable_but_not_editable() {
        let mut c = config("abbr = [{ key = \"gs\", expand = \"git status\" }]\n");
        assert_eq!(c.abbrs.len(), 1);
        let err = c.put(Scope::Command, key("x"), Expansion::parse("y").unwrap(), false).unwrap_err();
        assert_eq!(err.code(), "config_unsupported");
    }

    #[test]
    fn write_atomic_writes_through_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.toml");
        let link = dir.path().join("link.toml");
        fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_atomic(&link, b"new", true).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
    }

    /// A stand-in for /nix/store: a directory under a temporary one, never the real store.
    #[test]
    fn writes_into_the_nix_store_are_refused() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        // Resolved, as the guard resolves links: macOS temp dirs sit under the /var -> /private/var link.
        let root = fs::canonicalize(dir.path()).unwrap();
        let store = root.join("nix/store");
        let generated = store.join("abc-abx-config.toml");
        fs::create_dir_all(&store).unwrap();
        fs::write(&generated, "").unwrap();
        let refused = |path: &Path| match check_writable_in(path, &store) {
            Err(Error::ConfigInStore { target, .. }) => target,
            other => panic!("{}: {other:?}", path.display()),
        };

        assert_eq!(refused(&generated), generated, "ABX_CONFIG names a store file");
        assert_eq!(refused(&store.join("gone-abx-config.toml")), store.join("gone-abx-config.toml"));

        // home-manager: ~/.config/abx/config.toml -> store/...-home-manager-files/... -> store file
        let files = store.join("xyz-home-manager-files");
        fs::create_dir_all(&files).unwrap();
        symlink(&generated, files.join("config.toml")).unwrap();
        let home = root.join("home/.config/abx");
        fs::create_dir_all(&home).unwrap();
        symlink(files.join("config.toml"), home.join("config.toml")).unwrap();
        assert_eq!(refused(&home.join("config.toml")), generated);

        // A whole directory linked into the store.
        symlink(&files, root.join("linked")).unwrap();
        assert_eq!(refused(&root.join("linked/new.toml")), files.join("new.toml"));
        // ... and the directories below it that write_target would create there.
        assert_eq!(refused(&root.join("linked/abx/config.toml")), files.join("abx/config.toml"));
        assert!(!files.join("abx").exists());

        let own = root.join("own/config.toml");
        assert!(check_writable_in(&own, &store).is_ok());
        fs::create_dir_all(own.parent().unwrap()).unwrap();
        fs::write(&own, "").unwrap();
        symlink(&own, root.join("own-link.toml")).unwrap();
        assert!(check_writable_in(&root.join("own-link.toml"), &store).is_ok());
        assert!(!store.join("gone-abx-config.toml").exists(), "the check writes nothing");
    }
}
