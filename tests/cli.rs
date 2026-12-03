//! Drive the real binary the way a user or an agent does: arguments in, exit code, stdout and
//! files out.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        Env { dir: tempfile::tempdir().unwrap() }
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("cfg/abx/config.toml")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        self.cmd_of(Path::new(env!("CARGO_BIN_EXE_abx")), args)
    }

    /// `cmd`, run by another copy of abx.
    fn cmd_of(&self, bin: &Path, args: &[&str]) -> Command {
        let mut cmd = Command::new(bin);
        cmd.args(args).env("ABX_CONFIG", self.config()).env("HOME", self.dir.path());
        // Nothing from the shell running the tests: abx loaded there exports _abx_gen.
        for var in [
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
            "ZDOTDIR",
            "ABBR_USER_ABBREVIATIONS_FILE",
            "_abx_gen",
            "_abx_pid",
            "_abx_exe",
            "NO_COLOR",
            "HISTFILE",
        ] {
            cmd.env_remove(var);
        }
        cmd
    }

    /// Run without `--json`, assert the exit code, and return stdout and stderr.
    fn human(&self, args: &[&str], code: i32) -> (String, String) {
        let out = self.run(args);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        (String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn run_stdin(&self, args: &[&str], stdin: &str) -> Output {
        let mut child = self
            .cmd(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    /// Run with `--json`, assert the exit code, and parse stdout.
    fn json(&self, args: &[&str], code: i32) -> Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        let out = self.run(&all);
        assert_eq!(out.status.code(), Some(code), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}: {:?}", out.stdout))
    }

    fn write_config(&self, src: &str) {
        fs::create_dir_all(self.config().parent().unwrap()).unwrap();
        fs::write(self.config(), src).unwrap();
    }

    fn read_config(&self) -> String {
        fs::read_to_string(self.config()).unwrap()
    }
}

fn changes(report: &Value) -> Vec<(String, String)> {
    report["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["key"].as_str().unwrap().to_owned(), r["change"].as_str().unwrap().to_owned()))
        .collect()
}

#[test]
fn add_is_idempotent_and_refuses_to_overwrite_without_force() {
    let env = Env::new();
    let r = env.json(&["add", "gs", "git status"], 0);
    assert_eq!(
        r["results"],
        json!([{"key": "gs", "scope": "command", "change": "added", "expand": "git status"}])
    );
    let before = env.read_config();
    assert_eq!(changes(&env.json(&["add", "gs", "git status"], 0)), [("gs".into(), "unchanged".into())]);
    assert_eq!(env.read_config(), before);

    let err = env.json(&["add", "gs", "git switch"], 1);
    assert_eq!(err["error"]["code"], "conflict");
    assert_eq!(err["error"]["conflicts"][0]["existing"], "git status");
    assert_eq!(env.read_config(), before);

    assert_eq!(
        changes(&env.json(&["add", "gs", "git switch", "--force"], 0)),
        [("gs".into(), "updated".into())]
    );
    assert!(env.read_config().contains("git switch"));
}

#[test]
fn dry_run_reports_without_writing() {
    let env = Env::new();
    let r = env.json(&["add", "gs", "git status", "--dry-run"], 0);
    assert_eq!((r["dry_run"].clone(), changes(&r)), (json!(true), vec![("gs".into(), "added".into())]));
    assert!(!env.config().exists());
    env.json(&["add", "gs", "git status"], 0);
    let r = env.json(&["rm", "gs", "--dry-run"], 0);
    assert_eq!(changes(&r), [("gs".into(), "removed".into())]);
    assert!(env.read_config().contains("gs"));
}

#[test]
fn rm_targets_one_scope_and_succeeds_when_absent() {
    let env = Env::new();
    env.json(&["add", "x", "command-x"], 0);
    env.json(&["add", "x", "global-x", "--global"], 0);
    assert_eq!(changes(&env.json(&["rm", "x", "--global"], 0)), [("x".into(), "removed".into())]);
    assert_eq!(changes(&env.json(&["rm", "x", "--global"], 0)), [("x".into(), "absent".into())]);
    let ls = env.json(&["ls"], 0);
    assert_eq!(ls["abbreviations"], json!([{"key": "x", "scope": "command", "expand": "command-x"}]));
}

#[test]
fn edits_keep_comments_and_formatting() {
    let env = Env::new();
    let original = "# my abbreviations\n\n[[abbr]]\nkey = \"gs\"   # git\nexpand = \"git status\"\n";
    env.write_config(original);
    env.json(&["add", "gd", "git diff"], 0);
    let edited = env.read_config();
    assert!(edited.starts_with(original), "{edited}");
    env.json(&["rm", "gd"], 0);
    assert_eq!(env.read_config(), original);
}

#[test]
fn rm_keeps_the_comments_above_the_removed_abbreviation() {
    let env = Env::new();
    env.json(&["setup"], 0);
    let header = env.read_config();
    env.json(&["add", "gs", "git status"], 0);
    env.json(&["rm", "gs"], 0);
    assert_eq!(env.read_config(), header, "setup's commented examples must survive add then rm");

    env.json(&["add", "a", "x"], 0);
    env.json(&["add", "b", "y"], 0);
    env.json(&["rm", "a"], 0);
    let edited = env.read_config();
    assert!(edited.starts_with(&header), "{edited}");
    assert_eq!(
        env.json(&["ls"], 0)["abbreviations"],
        json!([{"key": "b", "scope": "command", "expand": "y"}])
    );

    let options = "[options]\nhighlight_pending = true\n# note at end\n";
    env.write_config(options);
    env.json(&["add", "a", "x"], 0);
    env.json(&["rm", "a"], 0);
    assert_eq!(env.read_config(), options);

    let sections = "# git\n[[abbr]]\nkey = \"gs\"\nexpand = \"git status\"\n\n[[abbr]]\nkey = \"gd\"\nexpand = \"git diff\"\n\n[options]\nhighlight_pending = true\n";
    env.write_config(sections);
    env.json(&["rm", "gs"], 0);
    env.json(&["rm", "gd"], 0);
    assert_eq!(env.read_config(), "# git\n\n[options]\nhighlight_pending = true\n");
}

#[test]
fn ls_orders_command_scope_first_then_by_key() {
    let env = Env::new();
    for (k, e, g) in
        [("zz", "z", false), ("G", "| grep", true), ("aa", "a", false), ("pct", "100%% %", false)]
    {
        let mut args = vec!["add", k, e];
        if g {
            args.push("--global");
        }
        env.json(&args, 0);
    }
    let keys: Vec<(String, String)> = env.json(&["ls"], 0)["abbreviations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["key"].as_str().unwrap().into(), a["expand"].as_str().unwrap().into()))
        .collect();
    assert_eq!(
        keys,
        [
            ("aa".into(), "a".into()),
            ("pct".into(), "100%% %".into()),
            ("zz".into(), "z".into()),
            ("G".into(), "| grep".into())
        ]
    );
}

#[test]
fn abbreviations_with_a_dir_list_expand_and_check_per_directory() {
    let env = Env::new();
    let shop = env.dir.path().join("shop");
    fs::create_dir_all(shop.join("app")).unwrap();
    env.write_config(
        "[[abbr]]\nkey = \"t\"\nexpand = \"make test\"\n\n\
         [[abbr]]\nkey = \"t\"\nexpand = \"bin/rails test\"\ndir = \"~/shop\"\n\n\
         [[abbr]]\nkey = \"t\"\nexpand = \"| tee\"\nglobal = true\ndir = \"~/shop\"\n",
    );
    let r = env.json(&["ls"], 0);
    assert_eq!(
        r["abbreviations"],
        json!([
            {"key": "t", "scope": "command", "expand": "make test"},
            {"key": "t", "scope": "command", "expand": "bin/rails test", "dir": "~/shop"},
            {"key": "t", "scope": "global", "expand": "| tee", "dir": "~/shop"}
        ])
    );
    let (out, _) = env.human(&["ls"], 0);
    assert_eq!(
        out,
        "command\n  t  make test\n\ncommand in ~/shop\n  t  bin/rails test\n\nglobal in ~/shop\n  t  | tee\n"
    );

    let in_dir = |dir: &Path| {
        let out = env.cmd(&["--json", "expand", "t"]).current_dir(dir).env("PWD", dir).output().unwrap();
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["line"].clone()
    };
    assert_eq!(in_dir(&shop.join("app")), "bin/rails test");
    assert_eq!(in_dir(env.dir.path()), "make test");
    let shop_arg = shop.to_str().unwrap();
    assert_eq!(env.json(&["expand", "t", "--dir", shop_arg], 0)["line"], "bin/rails test");
    assert_eq!(env.json(&["expand", "ls t", "--dir", shop_arg], 0)["line"], "ls | tee");
    assert_eq!(env.json(&["expand", "ls t", "--dir", "/"], 0)["reason"], "not_command_position");

    let r = env.json(&["check"], 0);
    assert_eq!(r["abbreviations"], 3);
    assert_eq!(
        r["warnings"],
        json!([{"code": "duplicate_across_scopes", "key": "t", "scope": "global", "dir": "~/shop",
            "message": "t is defined in both scopes in ~/shop; the command one wins in command position"}])
    );

    // `--dir` is read as zsh's `cd` would set `$PWD`: `..` off the text, relative to `$PWD`.
    let shopping = env.dir.path().join("shopping");
    fs::create_dir_all(&shopping).unwrap();
    let via = |d: &Path| format!("{}/../shop", d.display());
    assert_eq!(env.json(&["expand", "t", "--dir", &via(&shopping)], 0)["line"], "bin/rails test");
    assert_eq!(
        env.json(&["expand", "t", "--dir", &format!("{shop_arg}/../shopping")], 0)["line"],
        "make test"
    );
    let out =
        env.cmd(&["--json", "expand", "t", "--dir", "app"]).current_dir(&shop).env("PWD", &shop).output();
    assert_eq!(serde_json::from_slice::<Value>(&out.unwrap().stdout).unwrap()["line"], "bin/rails test");

    // Edits change the entry without a dir.
    env.json(&["rm", "t"], 0);
    assert_eq!(env.json(&["ls"], 0)["abbreviations"].as_array().unwrap().len(), 2);
}

#[test]
fn check_warns_when_a_dir_entry_meets_the_other_scope_outside_any_dir() {
    let env = Env::new();
    env.write_config(
        "[[abbr]]\nkey = \"t\"\nexpand = \"make test\"\n\n\
         [[abbr]]\nkey = \"t\"\nexpand = \"| tee\"\nglobal = true\ndir = \"/srv\"\n",
    );
    let r = env.json(&["check"], 0);
    assert_eq!(
        r["warnings"],
        json!([{"code": "duplicate_across_scopes", "key": "t", "scope": "global", "dir": "/srv",
            "message": "t is defined in both scopes in /srv; the command one wins in command position"}])
    );
}

#[test]
fn expand_reports_scope_line_cursor_and_reasons() {
    let env = Env::new();
    env.json(&["add", "gcm", "git commit -m \"%\""], 0);
    env.json(&["add", "G", "| grep", "--global"], 0);
    let r = env.json(&["expand", "sudo gcm"], 0);
    assert_eq!(
        r,
        json!({"input": "sudo gcm", "expanded": true, "key": "gcm", "scope": "command", "line": "sudo git commit -m \"\"", "cursor": 20})
    );
    assert_eq!(env.json(&["expand", "echo gcm"], 0)["reason"], "not_command_position");
    assert_eq!(env.json(&["expand", "echo \"x G"], 0)["reason"], "quoted");
    assert_eq!(env.json(&["expand", "ls G"], 0)["line"], "ls | grep");
    assert_eq!(env.json(&["expand", "nothing"], 0)["reason"], "no_match");
}

#[test]
fn config_errors_carry_path_and_line_and_exit_1() {
    let env = Env::new();
    env.write_config("[[abbr]]\nkey = \"gs\"\nexpand = \"a\"\n\n[[abbr]]\nkey = \"gs\"\nexpand = \"b\"\n");
    for cmd in [&["ls"][..], &["check"], &["add", "x", "y"], &["init", "zsh"]] {
        let err = env.json(cmd, 1);
        assert_eq!(err["error"]["code"], "config_invalid", "{cmd:?}");
        assert_eq!(err["error"]["line"], 6);
        assert_eq!(err["error"]["path"], json!(env.config()));
    }
    let out = env.run(&["ls"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains(&format!("{}:6:", env.config().display())), "{stderr}");
}

#[test]
fn invalid_input_is_exit_1_and_usage_errors_are_exit_2() {
    let env = Env::new();
    assert_eq!(env.json(&["add", "g s", "x"], 1)["error"]["code"], "invalid_key");
    assert_eq!(env.json(&["add", "d", "date +%Y-%m"], 1)["error"]["code"], "invalid_expansion");
    assert_eq!(env.json(&["frobnicate"], 2)["error"]["code"], "usage");
    assert_eq!(env.run(&["add"]).status.code(), Some(2));
    assert_eq!(env.run(&["--help"]).status.code(), Some(0));
}

#[test]
fn an_expansion_may_look_like_the_color_flag() {
    let env = Env::new();
    env.json(&["add", "--global", "C", "--color=always"], 0);
    env.json(&["add", "ll", "--color"], 0);
    assert_eq!(
        env.json(&["ls"], 0)["abbreviations"],
        json!([
            {"key": "ll", "scope": "command", "expand": "--color"},
            {"key": "C", "scope": "global", "expand": "--color=always"}
        ])
    );
    let (out, _) = env.human(&["--color", "always", "ls"], 0);
    assert!(out.contains('\x1b'), "--color still works before the command: {out:?}");
    let (_, err) = env.human(&["ls", "--color", "always"], 2);
    assert!(err.contains("tip: put --color before the command"), "{err}");
}

#[test]
fn check_warns_about_shadowed_commands_and_cross_scope_duplicates() {
    let env = Env::new();
    let bin = env.dir.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let exe = bin.join("mytool");
    fs::write(&exe, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    env.json(&["add", "mytool", "mytool --verbose"], 0);
    env.json(&["add", "x", "a"], 0);
    env.json(&["add", "x", "b", "--global"], 0);
    let out = env.cmd(&["--json", "check"]).env("PATH", &bin).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    let codes: Vec<(&str, &str)> = r["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["code"].as_str().unwrap(), w["key"].as_str().unwrap()))
        .collect();
    assert_eq!(codes, [("shadows_command", "mytool"), ("duplicate_across_scopes", "x")]);
    assert_eq!(r["warnings"][0]["path"], json!(exe));
}

#[test]
fn suggest_ranks_history_and_prints_add_commands() {
    let env = Env::new();
    // Extended and plain lines, a multi-line entry, and a metafied "日" (E6 97 A5).
    let mut history = Vec::new();
    for i in 0..5 {
        history.extend(format!(": 170000000{i}:0;git commit -m \"change {i}\"\n").bytes());
    }
    history.extend(b"docker compose up -d\n".repeat(3));
    history.extend(b"for f in a b\\\ndo echo $f\\\ndone\n");
    for _ in 0..3 {
        history.extend(b"git status\n");
        history.extend([b"echo \xe6".as_slice(), &[0x83, 0x97 ^ 32], b"\xa5 x\n"].concat());
    }
    fs::write(env.dir.path().join(".zsh_history"), &history).unwrap();
    env.json(&["add", "gs", "git status"], 0);

    // No program on PATH, so no proposed key is taken by one.
    let out = env.cmd(&["--json", "suggest"]).env("PATH", env.dir.path()).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["history"], json!(env.dir.path().join(".zsh_history")));
    assert_eq!(r["entries"], 15);
    let rows: Vec<(&str, &str, u64, u64)> = r["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let f = |k: &str| s[k].as_u64().unwrap();
            (s["key"].as_str().unwrap(), s["expand"].as_str().unwrap(), f("count"), f("saved"))
        })
        .collect();
    // `git status` is already in the config. Equal savings sort by expansion.
    assert_eq!(
        rows,
        [
            ("dcud", "docker compose up -d", 3, 45),
            ("gcm", "git commit -m", 5, 45),
            ("ex", "echo 日 x", 3, 15)
        ]
    );

    let (out, _) = env.human(&["suggest", "--commands", "--limit", "2"], 0);
    assert_eq!(out, "abx add dcud 'docker compose up -d'\nabx add gcm 'git commit -m'\n");
    let (out, _) = env.human(&["suggest", "--min-count", "4"], 0);
    assert!(out.starts_with("key   uses  saved  expansion\ngcm      5     45  git commit -m\n"), "{out}");

    let other = env.dir.path().join("other_history");
    fs::write(&other, "ls\n").unwrap();
    let (out, _) = env.human(&["suggest", other.to_str().unwrap()], 0);
    assert!(out.starts_with("no suggestions from 1 command in "), "{out}");
    let r = env.json(&["suggest", "missing"], 1);
    assert_eq!(r["error"]["code"], "io");
}

#[test]
fn schema_describes_the_config_file() {
    let env = Env::new();
    let out = env.run(&["schema"]);
    assert!(out.status.success());
    let schema: Value = serde_json::from_slice(&out.stdout).unwrap();
    let abbr = &schema["$defs"]["RawAbbr"];
    assert_eq!(abbr["required"], json!(["key", "expand"]));
    assert_eq!(abbr["properties"]["global"]["type"], "boolean");
    assert_eq!(abbr["additionalProperties"], false);
    let options = &schema["$defs"]["RawOptions"]["properties"];
    for name in ["highlight_pending", "highlight_expanded"] {
        assert!(options[name]["description"].is_string(), "{name}");
    }
    assert_eq!(schema["$defs"]["RawHighlight"]["anyOf"], json!([{"type": "boolean"}, {"type": "string"}]));
}

#[test]
fn options_change_the_generated_script() {
    let env = Env::new();
    env.json(&["add", "gs", "git status"], 0);
    let script = |env: &Env| String::from_utf8(env.run(&["init", "zsh"]).stdout).unwrap();
    assert!(!script(&env).contains("add-zle-hook-widget line-pre-redraw"));
    let abbrs = env.read_config();
    env.write_config(&format!("[options]\nhighlight_pending = true\n\n{abbrs}"));
    assert!(script(&env).contains("add-zle-hook-widget line-pre-redraw"));
    env.write_config(&format!("[options]\nhighlight_pending = \"fg=red bold\"\n\n{abbrs}"));
    let err = env.json(&["init", "zsh"], 1);
    assert_eq!(
        (err["error"]["code"].as_str(), err["error"]["line"].as_u64()),
        (Some("config_invalid"), Some(2))
    );
}

#[test]
fn import_zsh_abbr_file_merges_and_is_idempotent() {
    let env = Env::new();
    let file = env.dir.path().join("user-abbreviations");
    fs::write(&file, "abbr \"gs\"=\"git status\"\nabbr -g \"G\"=\"| grep\"\nabbr \"d\"=\"date +%F\"\n")
        .unwrap();
    let file = file.to_str().unwrap();
    let r = env.json(&["import", "zsh-abbr", file], 0);
    assert_eq!(
        changes(&r),
        [("gs".into(), "added".into()), ("G".into(), "added".into()), ("d".into(), "added".into())]
    );
    assert_eq!(env.json(&["expand", "d"], 0)["line"], "date +%F");
    let r = env.json(&["import", "zsh-abbr", file], 0);
    assert!(changes(&r).iter().all(|(_, c)| c == "unchanged"), "{r}");
}

#[test]
fn import_refuses_conflicts_as_a_whole_unless_forced() {
    let env = Env::new();
    env.json(&["add", "gs", "git switch"], 0);
    let before = env.read_config();
    let out = env.run_stdin(&["--json", "import", "aliases"], "gs='git status'\nll='ls -l'\n");
    assert_eq!(out.status.code(), Some(1));
    let err: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(err["error"]["code"], "conflict");
    assert_eq!(env.read_config(), before, "nothing may be written when any entry conflicts");
    let out = env.run_stdin(&["--json", "import", "aliases", "--force"], "gs='git status'\nll='ls -l'\n");
    assert_eq!(out.status.code(), Some(0));
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(changes(&r), [("gs".into(), "updated".into()), ("ll".into(), "added".into())]);
}

#[test]
fn import_errors_name_the_line() {
    let env = Env::new();
    let out = env.run_stdin(&["--json", "import", "zsh-abbr"], "abbr a=b\nabbr -x c=d\n");
    assert_eq!(out.status.code(), Some(1));
    let err: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (err["error"]["code"].as_str(), err["error"]["line"].as_u64()),
        (Some("import_syntax"), Some(2))
    );
}

fn first_line(path: &Path) -> String {
    fs::read_to_string(path).unwrap().lines().next().unwrap().to_owned()
}

#[test]
fn init_output_writes_a_cache_whose_generation_follows_the_config() {
    let env = Env::new();
    let cache = env.dir.path().join("cache/abx/init.zsh");
    let cache_s = cache.to_str().unwrap();
    env.json(&["add", "gs", "git status"], 0);
    let r = env.json(&["init", "zsh", "--output", cache_s], 0);
    assert_eq!(r["abbreviations"], 1);
    let gen1 = r["generation"].as_str().unwrap().to_owned();
    assert!(first_line(&cache).starts_with(&format!("# abx {gen1} ")), "{}", first_line(&cache));
    assert!(fs::read_to_string(&cache).unwrap().contains("_abx_sync"));

    let r = env.json(&["init", "zsh", "--output", cache_s], 0);
    assert_eq!(r["generation"], gen1, "same config, same generation");

    env.json(&["add", "gd", "git diff"], 0);
    let r = env.json(&["init", "zsh", "--output", cache_s], 0);
    assert_ne!(r["generation"], gen1);
}

#[test]
fn init_output_keeps_the_last_good_cache_on_a_bad_config() {
    let env = Env::new();
    let cache = env.dir.path().join("init.zsh");
    let cache_s = cache.to_str().unwrap();
    env.json(&["add", "gs", "git status"], 0);
    env.json(&["init", "zsh", "--output", cache_s], 0);
    let good = fs::read_to_string(&cache).unwrap();
    env.write_config("not toml [");
    assert_eq!(env.json(&["init", "zsh", "--output", cache_s], 1)["error"]["code"], "config_syntax");
    assert_eq!(fs::read_to_string(&cache).unwrap(), good);
}

#[test]
fn init_stdout_and_loader() {
    let env = Env::new();
    env.json(&["add", "gs", "git status"], 0);
    let out = env.run(&["init", "zsh"]);
    let script = String::from_utf8(out.stdout).unwrap();
    assert!(script.starts_with("# abx "));
    assert!(script.contains("'gs' 'git status'"));
    assert!(!script.contains("_abx_sync"));
    let loader = String::from_utf8(env.run(&["init", "zsh", "--print-loader"]).stdout).unwrap();
    assert!(loader.contains("abx init zsh --output"));
    assert_eq!(env.json(&["init", "zsh", "--print-loader"], 0)["loader"], loader);
}

#[test]
fn the_plugin_ends_with_the_loader() {
    let env = Env::new();
    let loader = String::from_utf8(env.run(&["init", "zsh", "--print-loader"]).stdout).unwrap();
    let plugin = include_str!("../abx.plugin.zsh");
    assert!(plugin.ends_with(&loader), "abx.plugin.zsh must end with this loader:\n{loader}");
}

#[test]
fn config_path_falls_back_to_xdg_then_home() {
    let env = Env::new();
    let xdg = env.dir.path().join("xdg");
    let out =
        env.cmd(&["--json", "ls"]).env_remove("ABX_CONFIG").env("XDG_CONFIG_HOME", &xdg).output().unwrap();
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["config"], json!(xdg.join("abx/config.toml")));
    let out = env.cmd(&["--json", "ls"]).env_remove("ABX_CONFIG").output().unwrap();
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["config"], json!(env.dir.path().join(".config/abx/config.toml")));
}

/// `text` in the SGR style `sgr`, as `--color always` prints it.
fn sgr(sgr: &str, text: &str) -> String {
    format!("\x1b[{sgr}m{text}\x1b[0m")
}

fn add_samples(env: &Env) {
    env.json(&["add", "gs", "git status"], 0);
    env.json(&["add", "gcm", "git commit -m \"%\""], 0);
    env.json(&["add", "G", "| grep", "--global"], 0);
}

#[test]
fn human_output_is_plain_when_stdout_is_not_a_terminal() {
    let env = Env::new();
    let (out, _) = env.human(&["ls"], 0);
    assert_eq!(
        out,
        format!("no abbreviations in {}\nadd one with abx add gs 'git status'\n", env.config().display())
    );
    let (out, _) = env.human(&["add", "gs", "git status"], 0);
    assert_eq!(out, "✓ added gs → git status (takes effect at the next prompt)\n");
    assert_eq!(env.human(&["add", "gs", "git status"], 0).0, "· unchanged gs → git status\n");
    env.json(&["add", "gcm", "git commit -m \"%\""], 0);
    env.json(&["add", "G", "| grep", "--global"], 0);
    let (out, _) = env.human(&["ls"], 0);
    assert_eq!(out, "command\n  gcm  git commit -m \"%\"\n  gs   git status\n\nglobal\n  G    | grep\n");
    let (out, _) = env.human(&["rm", "G", "--global", "--dry-run"], 0);
    assert_eq!(out, "✓ would remove global G\ndry run: config not written\n");
    assert_eq!(env.human(&["rm", "nope"], 0).0, "· nope is not defined\n");
    let (_, err) = env.human(&["add", "gs", "git switch"], 1);
    let path = env.config().display().to_string();
    assert_eq!(
        err,
        format!(
            "error: gs is already defined with a different expansion\n --> {path}:2:7\n  |\n2 | key = \"gs\"\n  |       ^^^^ has \"git status\", requested \"git switch\"\nhint: pass --force to replace it, or remove it first with `abx rm gs`\n"
        )
    );
    let (out, err) = env.cmd(&["ls"]).env("NO_COLOR", "1").output().map(|o| (o.stdout, o.stderr)).unwrap();
    assert!(!out.contains(&0x1b) && err.is_empty());
}

#[test]
fn color_always_paints_ls() {
    let env = Env::new();
    add_samples(&env);
    let (out, _) = env.human(&["--color", "always", "ls"], 0);
    let key = |k: &str| sgr("36", k);
    let want = format!(
        "{}\n  {}  git commit -m \"{}\"\n  {}   git status\n\n{}\n  {}    | grep\n",
        sgr("1", "command"),
        key("gcm"),
        sgr("1;35", "%"),
        key("gs"),
        sgr("1", "global"),
        key("G"),
    );
    assert_eq!(out, want);
    let (out, _) = env.human(&["--color", "never", "ls"], 0);
    assert!(!out.contains('\x1b'), "{out:?}");
}

#[test]
fn color_always_paints_errors_with_a_caret_and_a_hint() {
    let env = Env::new();
    env.write_config("[[abbr]]\nkey = \"gs\"\nexpand = \"a\"\n\n[[abbr]]\nkey = \"gs\"\nexpand = \"b\"\n");
    let (_, err) = env.human(&["--color", "always", "ls"], 1);
    let bar = sgr("1;34", "|");
    let want = format!(
        "{}: {}\n {} {}:6:7\n  {bar}\n{} {bar} key = \"gs\"\n  {bar}       {}\n{}: delete the [[abbr]] table on line 2 or the one on line 6\n",
        sgr("1;31", "error"),
        sgr("1", "duplicate command key \"gs\", first defined on line 2"),
        sgr("1;34", "-->"),
        env.config().display(),
        sgr("1;34", "6"),
        sgr("1;31", "^^^^"),
        sgr("1;36", "hint"),
    );
    assert_eq!(err, want);
    let (_, err) = env.human(&["add", "g s", "x"], 1);
    assert_eq!(err, "error: key contains whitespace: \"g s\"\nhint: try \"gs\" instead\n");
}

#[test]
fn json_output_ignores_color() {
    let env = Env::new();
    add_samples(&env);
    for args in [&["ls"][..], &["add", "gs", "git switch"], &["expand", "gs"], &["doctor"]] {
        let plain = env.run(&[&["--json"], args].concat());
        let colored = env.run(&[&["--json", "--color", "always"], args].concat());
        assert_eq!((plain.stdout, plain.stderr), (colored.stdout, colored.stderr), "{args:?}");
    }
}

#[test]
fn bare_abx_prints_a_guide() {
    let env = Env::new();
    let (out, _) = env.human(&[], 0);
    for cmd in ["abx setup", "abx add gs 'git status'", "abx ls", "abx doctor"] {
        assert!(out.contains(cmd), "{cmd}: {out}");
    }
    assert_eq!(env.json(&[], 2)["error"]["code"], "usage");
}

/// The marker block `abx setup --write` adds: the loader between two marker lines.
fn block(env: &Env) -> String {
    let loader = String::from_utf8(env.run(&["init", "zsh", "--print-loader"]).stdout).unwrap();
    format!("# >>> abx >>>\n{loader}# <<< abx <<<\n")
}

#[test]
fn setup_creates_a_commented_config_once() {
    let env = Env::new();
    let r = env.json(&["setup"], 0);
    assert_eq!(r["config"], json!({"path": env.config(), "change": "created"}));
    let created = env.read_config();
    assert!(created.contains("# [[abbr]]"), "{created}");
    assert_eq!(env.json(&["ls"], 0)["abbreviations"], json!([]));
    env.json(&["add", "gs", "git status"], 0);
    let edited = env.read_config();
    assert!(edited.starts_with(&created), "the first table goes after the examples: {edited}");
    assert_eq!(env.json(&["setup"], 0)["config"]["change"], "unchanged");
    assert_eq!(env.read_config(), edited);
}

#[test]
fn setup_prints_the_loader_and_writes_it_only_with_write() {
    let env = Env::new();
    let zdotdir = env.dir.path().join("zdot");
    let zshrc = zdotdir.join(".zshrc");
    let setup = |args: &[&str]| {
        let out = env.cmd(&[&["--json", "setup"], args].concat()).env("ZDOTDIR", &zdotdir).output().unwrap();
        assert_eq!(out.status.code(), Some(0));
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let r = setup(&[]);
    assert_eq!(r["zshrc"], json!({"path": zshrc, "loader": "missing"}));
    assert_eq!(r["block"], block(&env));
    assert!(!zshrc.exists(), "setup without --write must not touch .zshrc");

    fs::create_dir_all(&zdotdir).unwrap();
    fs::write(&zshrc, "bindkey -e").unwrap();
    assert_eq!(setup(&["--write"])["zshrc"]["loader"], "added");
    let written = fs::read_to_string(&zshrc).unwrap();
    assert_eq!(written, format!("bindkey -e\n\n{}", block(&env)));
    assert_eq!(setup(&["--write"])["zshrc"]["loader"], "present");
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), written, "a second run changes nothing");
    assert!(!env.dir.path().join(".zshrc").exists(), "ZDOTDIR wins over HOME");

    let old = "# >>> abx >>>\nsource old\n# <<< abx <<<\n";
    fs::write(&zshrc, format!("a\n{old}b\n")).unwrap();
    assert_eq!(setup(&[])["zshrc"]["loader"], "present", "an older block still loads abx");
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), format!("a\n{old}b\n"));
    assert_eq!(setup(&["--write"])["zshrc"]["loader"], "updated");
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), format!("a\n{}b\n", block(&env)));

    for line in ["eval \"$(abx init zsh)\"\n", "source <(abx init zsh)\n", ". =(abx init zsh)\n"] {
        fs::write(&zshrc, line).unwrap();
        assert_eq!(setup(&["--write"])["zshrc"]["loader"], "present", "{line}");
        assert_eq!(fs::read_to_string(&zshrc).unwrap(), line);
    }
}

fn inode(path: &Path) -> u64 {
    std::os::unix::fs::MetadataExt::ino(&fs::metadata(path).unwrap())
}

fn mode(path: &Path) -> u32 {
    std::os::unix::fs::PermissionsExt::mode(&fs::metadata(path).unwrap().permissions()) & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
}

#[test]
fn comments_and_aliases_do_not_count_as_the_loader() {
    let env = Env::new();
    let zshrc = env.dir.path().join(".zshrc");
    for text in [
        "alias r=\"abx init zsh\"\n",
        "x=1 # TODO: abx init zsh\n",
        "  # eval \"$(abx init zsh)\"\n",
        "# >>> abx >>>\n# eval \"$(abx init zsh)\"\n  # source x\n\n# <<< abx <<<\n",
    ] {
        fs::write(&zshrc, text).unwrap();
        assert_eq!(env.json(&["setup"], 0)["zshrc"]["loader"], "missing", "{text}");
        let r = doctor(&env, None, 1);
        assert_eq!(statuses(&r)[2], ("zshrc".to_owned(), "fail".to_owned()), "{text}");
    }
    assert_eq!(env.json(&["setup", "--write"], 0)["zshrc"]["loader"], "updated");
    assert_eq!(fs::read_to_string(&zshrc).unwrap(), block(&env), "--write revives a commented-out block");

    for text in [
        "[[ -o interactive ]] && eval \"$(abx init zsh)\" # load abx\n",
        "# >>> abx >>>\nsource old\n# <<< abx <<<\n",
    ] {
        fs::write(&zshrc, text).unwrap();
        assert_eq!(env.json(&["setup"], 0)["zshrc"]["loader"], "present", "{text}");
    }
}

#[test]
fn setup_write_changes_zshrc_in_place() {
    let env = Env::new();
    let zshrc = env.dir.path().join(".zshrc");
    let dotfile = env.dir.path().join("dotfiles-zshrc");
    fs::write(&dotfile, "bindkey -e\n").unwrap();
    fs::hard_link(&dotfile, &zshrc).unwrap();
    let ino = inode(&zshrc);
    assert_eq!(env.json(&["setup", "--write"], 0)["zshrc"]["loader"], "added");
    assert_eq!(fs::read_to_string(&dotfile).unwrap(), format!("bindkey -e\n\n{}", block(&env)));
    assert_eq!(inode(&zshrc), ino, "a hard link must keep sharing the file");

    let old = "# >>> abx >>>\nsource old\n# <<< abx <<<\n";
    fs::write(&dotfile, format!("a\n{old}b\n")).unwrap();
    assert_eq!(env.json(&["setup", "--write"], 0)["zshrc"]["loader"], "updated");
    assert_eq!(fs::read_to_string(&dotfile).unwrap(), format!("a\n{}b\n", block(&env)));
    assert_eq!(inode(&zshrc), ino);

    // A read-only .zshrc stays the same file with the same mode. Only a user who may write it,
    // such as root, gets the loader added.
    fs::write(&zshrc, "bindkey -e\n").unwrap();
    set_mode(&zshrc, 0o444);
    let writable = fs::OpenOptions::new().append(true).open(&zshrc).is_ok();
    let out = env.run(&["--json", "setup", "--write"]);
    assert_eq!((inode(&zshrc), mode(&zshrc)), (ino, 0o444));
    if writable {
        assert_eq!(out.status.code(), Some(0));
    } else {
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(fs::read_to_string(&zshrc).unwrap(), "bindkey -e\n");
    }

    // A writable .zshrc in a directory abx may not create files in.
    let zdotdir = env.dir.path().join("zdot");
    fs::create_dir(&zdotdir).unwrap();
    fs::write(zdotdir.join(".zshrc"), "bindkey -e\n").unwrap();
    set_mode(&zdotdir, 0o555);
    let out = env.cmd(&["--json", "setup", "--write"]).env("ZDOTDIR", &zdotdir).output().unwrap();
    set_mode(&zdotdir, 0o755);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stdout));
    assert!(fs::read_to_string(zdotdir.join(".zshrc")).unwrap().ends_with(&block(&env)));
}

#[test]
fn writes_go_through_dangling_symlinks_and_never_replace_them() {
    let env = Env::new();
    let dotfiles = env.dir.path().join("dotfiles");
    fs::create_dir(&dotfiles).unwrap();
    let zshrc = env.dir.path().join(".zshrc");
    std::os::unix::fs::symlink("dotfiles/zshrc", &zshrc).unwrap();
    fs::create_dir_all(env.config().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(dotfiles.join("abx.toml"), env.config()).unwrap();

    env.json(&["setup", "--write"], 0);
    assert!(fs::symlink_metadata(&zshrc).unwrap().file_type().is_symlink());
    assert!(fs::symlink_metadata(env.config()).unwrap().file_type().is_symlink());
    assert_eq!(fs::read_to_string(dotfiles.join("zshrc")).unwrap(), block(&env));
    assert!(fs::read_to_string(dotfiles.join("abx.toml")).unwrap().contains("# [[abbr]]"));
    env.json(&["add", "gs", "git status"], 0);
    assert!(fs::symlink_metadata(env.config()).unwrap().file_type().is_symlink());
    assert!(fs::read_to_string(dotfiles.join("abx.toml")).unwrap().contains("git status"));

    // A link into a directory that does not exist is refused, and stays a link.
    let missing = env.dir.path().join("missing");
    let relink = |path: &Path, target: &Path| {
        fs::remove_file(path).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    };
    relink(&env.config(), &missing.join("abx.toml"));
    let err = env.json(&["add", "gd", "git diff"], 1);
    assert_eq!(err["error"]["code"], "io");
    assert!(err["error"]["message"].as_str().unwrap().contains("symlink"), "{err}");
    assert!(fs::symlink_metadata(env.config()).unwrap().file_type().is_symlink());
    relink(&env.config(), &dotfiles.join("abx.toml"));
    relink(&zshrc, &missing.join("zshrc"));
    let err = env.json(&["setup", "--write"], 1);
    assert!(err["error"]["message"].as_str().unwrap().contains("symlink"), "{err}");
    assert!(fs::symlink_metadata(&zshrc).unwrap().file_type().is_symlink());
    assert!(!missing.exists());
}

#[test]
fn setup_reads_zshrc_bytes_and_warns_about_an_unreadable_zsh_abbr_file() {
    let env = Env::new();
    let zshrc = env.dir.path().join(".zshrc");
    let old = "# >>> abx >>>\nsource old\n# <<< abx <<<\n";
    fs::write(&zshrc, [&b"caf\xe9=1\n"[..], old.as_bytes(), b"b\xe9\n"].concat()).unwrap();
    assert_eq!(env.json(&["setup", "--write"], 0)["zshrc"]["loader"], "updated");
    let want = [&b"caf\xe9=1\n"[..], block(&env).as_bytes(), b"b\xe9\n"].concat();
    assert_eq!(fs::read(&zshrc).unwrap(), want, "bytes that are not UTF-8 stay as they were");

    let file = env.dir.path().join(".config/zsh-abbr/user-abbreviations");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"abbr caf\xe9=x\n").unwrap();
    let r = env.json(&["setup"], 0);
    assert_eq!(r["zsh_abbr"]["error"]["code"], "io", "{r}");
    fs::remove_file(env.config()).unwrap();
    let (out, _) = env.human(&["setup"], 0);
    assert!(env.config().exists(), "setup still creates the config");
    assert!(out.lines().any(|l| l.starts_with("! ") && l.contains("cannot be read")), "{out}");

    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert_eq!(env.json(&["setup"], 0)["zsh_abbr"]["error"]["code"], "io");
}

#[test]
fn doctor_reports_every_check_when_a_file_cannot_be_read() {
    let env = Env::new();
    env.json(&["setup", "--write"], 0);
    let zshrc = env.dir.path().join(".zshrc");
    let mut text = b"caf\xe9=1\n".to_vec();
    text.extend(fs::read(&zshrc).unwrap());
    fs::write(&zshrc, &text).unwrap();
    let r = doctor(&env, None, 1);
    assert_eq!(statuses(&r)[2], ("zshrc".to_owned(), "pass".to_owned()), "{r}");

    fs::remove_file(&zshrc).unwrap();
    fs::create_dir(&zshrc).unwrap();
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    fs::create_dir_all(&cache).unwrap();
    let r = doctor(&env, None, 1);
    assert_eq!(statuses(&r)[1..3], pairs(&[("cache", "fail"), ("zshrc", "fail")]), "{r}");
    assert!(r["checks"][1]["message"].as_str().unwrap().contains("cannot read"), "{r}");
    assert!(r["checks"][2]["message"].as_str().unwrap().contains("cannot read"), "{r}");
    let (out, err) = env.human(&["doctor"], 1);
    assert!(err.is_empty() && out.contains("✗ cannot read"), "{out}{err}");
}

#[test]
fn setup_counts_what_a_zsh_abbr_import_would_do() {
    let env = Env::new();
    env.json(&["add", "gs", "git status"], 0);
    env.json(&["add", "gd", "git diff"], 0);
    let before = env.read_config();
    let file = env.dir.path().join(".config/zsh-abbr/user-abbreviations");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "abbr gs='git status'\nabbr gd='git diff --stat'\nabbr ll='ls -l'\nabbr ll='ls -la'\n")
        .unwrap();
    let r = env.json(&["setup"], 0);
    assert_eq!(r["zsh_abbr"], json!({"path": file, "abbreviations": 3, "new": 1, "conflicts": 1}));
    assert_eq!(env.read_config(), before, "counting must not import");
    let (out, _) = env.human(&["setup"], 0);
    assert!(out.contains(&format!("abx import zsh-abbr {}", file.display())), "{out}");

    let other = env.dir.path().join("abbrs");
    fs::write(&other, "abbr -x a=b\n").unwrap();
    let out = env.cmd(&["--json", "setup"]).env("ABBR_USER_ABBREVIATIONS_FILE", &other).output().unwrap();
    let r: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(r["zsh_abbr"]["path"], json!(other));
    assert_eq!(r["zsh_abbr"]["error"]["code"], "import_syntax");
}

/// Run doctor with a PATH that hides no command. With a generation, doctor runs as if this test
/// were the shell that loaded abx.
fn doctor(env: &Env, generation: Option<&str>, code: i32) -> Value {
    let mut cmd = env.cmd(&["--json", "doctor"]);
    cmd.env("PATH", env.dir.path().join("no-bin"));
    if let Some(g) = generation {
        cmd.env("_abx_gen", g).env("_abx_pid", std::process::id().to_string());
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{}", String::from_utf8_lossy(&out.stdout));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn statuses(report: &Value) -> Vec<(String, String)> {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap().to_owned(), c["status"].as_str().unwrap().to_owned()))
        .collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
}

#[test]
fn doctor_fails_until_abx_is_set_up() {
    let env = Env::new();
    let r = doctor(&env, None, 1);
    assert_eq!(r["ok"], false);
    assert_eq!(
        statuses(&r),
        pairs(&[
            ("config", "warn"),
            ("cache", "fail"),
            ("zshrc", "fail"),
            ("shell", "fail"),
            ("commands", "pass"),
            ("scopes", "pass")
        ])
    );
    assert!(r["checks"][2]["hint"].as_str().unwrap().contains("abx setup --write"));
}

#[test]
fn doctor_passes_once_set_up_and_loaded() {
    let env = Env::new();
    env.json(&["setup", "--write"], 0);
    env.json(&["add", "gs", "git status"], 0);
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    let generation = env.json(&["init", "zsh", "--output", cache.to_str().unwrap()], 0)["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = doctor(&env, Some(&generation), 0);
    assert_eq!(r["ok"], true);
    assert!(statuses(&r).iter().all(|(_, s)| s == "pass"), "{r}");
    assert_eq!(statuses(&r).last().unwrap().0, "bindings");

    let (out, _) = env.human(&["doctor"], 1);
    assert!(
        out.contains("✗ abx is not loaded in this shell\n  hint: open a new zsh with `exec zsh`\n"),
        "{out}"
    );

    env.json(&["add", "gd", "git diff"], 0);
    let r = doctor(&env, Some(&generation), 1);
    assert_eq!(statuses(&r)[1], ("cache".to_owned(), "fail".to_owned()));
    assert!(r["checks"][1]["message"].as_str().unwrap().ends_with("is out of date"));
    env.json(&["init", "zsh", "--output", cache.to_str().unwrap()], 0);
    let r = doctor(&env, Some(&generation), 0);
    assert_eq!(statuses(&r)[1..4], pairs(&[("cache", "pass"), ("zshrc", "pass"), ("shell", "warn")]));
}

#[test]
fn doctor_reports_config_errors_and_late_key_bindings() {
    let env = Env::new();
    env.json(&["setup", "--write"], 0);
    let zshrc = env.dir.path().join(".zshrc");
    let mut text = fs::read_to_string(&zshrc).unwrap();
    text.push_str("bindkey ' ' magic-space\n");
    fs::write(&zshrc, &text).unwrap();
    let r = doctor(&env, Some("0"), 1);
    let bindings = r["checks"].as_array().unwrap().last().unwrap();
    assert_eq!((bindings["name"].as_str(), bindings["status"].as_str()), (Some("bindings"), Some("warn")));
    let line = text.lines().count();
    assert_eq!(bindings["hint"], format!("move the abx loader below line {line}"));

    env.write_config("[[abbr]]\nkey = \"g s\"\nexpand = \"x\"\n");
    let r = doctor(&env, Some("0"), 1);
    assert_eq!(statuses(&r)[..2], pairs(&[("config", "fail"), ("cache", "skip")]));
    assert_eq!(r["checks"][0]["hint"], "try \"gs\" instead");
    assert!(r["checks"][0]["message"].as_str().unwrap().contains(":2:7: key contains whitespace"));
}

#[test]
fn doctor_warns_only_about_bindkey_of_a_trigger_key() {
    let env = Env::new();
    env.json(&["setup", "--write"], 0);
    let zshrc = env.dir.path().join(".zshrc");
    let loaded = fs::read_to_string(&zshrc).unwrap();
    let bindings = |extra: &str| {
        fs::write(&zshrc, format!("{loaded}{extra}")).unwrap();
        let r = doctor(&env, None, 1);
        r["checks"].as_array().unwrap().last().unwrap().clone()
    };
    let quiet =
        "bindkey -s '^G' 'git status'\nbindkey \"^[[1;5C\" \"forward-word\"\nbindkey -M vicmd ' ' x\n";
    assert_eq!(bindings(quiet)["status"], "pass");
    let first = loaded.lines().count() + 1;
    let noisy = "[[ -o interactive ]] && bindkey \" \" magic-space\nif true; then builtin bindkey -M viins ';' x; fi\nbindkey -r '|'\n";
    let check = bindings(noisy);
    assert_eq!(check["status"], "warn");
    let lines = format!("line {}, {}, {} may rebind", first, first + 1, first + 2);
    assert!(check["message"].as_str().unwrap().contains(&lines), "{check}");
}

#[test]
fn doctor_checks_the_cache_the_loader_writes_however_its_path_is_spelled() {
    let env = Env::new();
    env.json(&["add", "gs", "git status"], 0);
    let home = env.dir.path();
    for xdg in [format!("{}/./xc", home.display()), format!("{}//xc", home.display()), "rc".to_owned()] {
        let run = |args: &[&str]| {
            let mut cmd = env.cmd(args);
            cmd.env("XDG_CACHE_HOME", &xdg).env("PATH", home.join("no-bin")).current_dir(home);
            cmd.output().unwrap()
        };
        // What the loader runs: ${XDG_CACHE_HOME:-$HOME/.cache}/abx/init.zsh, as written.
        assert!(run(&["init", "zsh", "--output", &format!("{xdg}/abx/init.zsh")]).status.success());
        let r: Value = serde_json::from_slice(&run(&["--json", "doctor"]).stdout).unwrap();
        assert_eq!(r["checks"][1]["status"], "pass", "{xdg}: {r}");
    }
}

/// Runs a binary this test just copied. While fs::copy holds the copy open for writing, another
/// test thread may fork; the child keeps that descriptor until it execs, and running the copy
/// meanwhile fails with ETXTBSY on Linux. The window closes within milliseconds.
fn output_of_fresh_copy(mut cmd: Command) -> Output {
    for _ in 0..100 {
        match cmd.output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            out => return out.unwrap(),
        }
    }
    panic!("the copied binary stayed busy for a second")
}

#[test]
fn doctor_judges_the_cache_by_the_abx_on_path_and_the_config() {
    let env = Env::new();
    env.json(&["add", "gs", "git status"], 0);
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    let bin_dir = env.dir.path().join("bin");
    let installed = bin_dir.join("abx");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_abx"), &installed).unwrap();
    let build = |bin: &Path| {
        let mut cmd = env.cmd_of(bin, &["init", "zsh", "--output", cache.to_str().unwrap()]);
        cmd.env("PATH", &bin_dir);
        let out = output_of_fresh_copy(cmd);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    // doctor run as `bin`, with `installed` the abx on PATH.
    let cache_check = |bin: &Path| {
        let mut cmd = env.cmd_of(bin, &["--json", "doctor"]);
        cmd.env("PATH", &bin_dir);
        let out = output_of_fresh_copy(cmd);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["checks"][1].clone()
    };
    build(&installed);
    let check = cache_check(&installed);
    assert_eq!(check["status"], "pass", "{check}");
    let test_bin = Path::new(env!("CARGO_BIN_EXE_abx"));
    assert_eq!(cache_check(test_bin)["status"], "pass", "another abx judges by the abx on PATH");
    let check = doctor(&env, None, 1)["checks"][1].clone();
    assert_eq!(check["status"], "fail", "with no abx on PATH, the running one counts: {check}");
    assert_eq!(check["hint"], format!("run `{} init zsh --output {}`", test_bin.display(), cache.display()));

    // A cache from an abx before the identity check, which an older .zshrc loader keeps.
    let script = fs::read_to_string(&cache).unwrap();
    fs::write(&cache, format!("# abx {}\n", &script[6..22])).unwrap();
    let check = cache_check(&installed);
    assert_eq!(check["message"], format!("{} was built by an older abx", cache.display()));
    assert_eq!(check["hint"], format!("run `abx init zsh --output {}`", cache.display()));
    build(&installed);
    assert_eq!(cache_check(&installed)["status"], "pass");

    // A config edited in place in the same second, at the same size, keeps its identity, so the
    // precmd hook cannot see it. Here the cache claims another generation for the same identity.
    let script = fs::read_to_string(&cache).unwrap();
    let generation = script[6..22].to_owned();
    fs::write(&cache, script.replacen(&generation, "0123456789abcdef", 1)).unwrap();
    let check = cache_check(&installed);
    assert_eq!(check["status"], "fail", "{check}");
    assert_eq!(check["hint"], format!("run `abx init zsh --output {}`", cache.display()));
    build(&installed);

    // A config edit, and an upgrade in place that keeps the old mtime, as unpacking an archive
    // does: the next prompt rebuilds the cache, and doctor says so whichever abx runs it.
    for change in ["config", "upgrade"] {
        if change == "config" {
            env.json(&["add", "gd", "git diff"], 0);
        } else {
            // As an installer does: a new file with the old mtime, renamed over the old one.
            let mtime = fs::metadata(&installed).unwrap().modified().unwrap();
            let new = bin_dir.join("abx.new");
            fs::copy(test_bin, &new).unwrap();
            fs::File::options().write(true).open(&new).unwrap().set_modified(mtime).unwrap();
            fs::rename(&new, &installed).unwrap();
        }
        let check = cache_check(&installed);
        assert_eq!(check["status"], "fail", "{change}: {check}");
        let hint = check["hint"].as_str().unwrap();
        assert_eq!(
            hint,
            format!(
                "run `abx init zsh --output {}`; a new shell also rebuilds it at its first prompt",
                cache.display()
            ),
            "{change}"
        );
        build(&installed);
        assert_eq!(cache_check(&installed)["status"], "pass", "{change}");
    }
}

/// `abx init --output` records the abx that typing `abx` runs, which the precmd hook and doctor
/// compare: the one the hook exported, when the shell that exported it started abx, else the first
/// one on PATH, even when that is a wrapper around another binary.
#[test]
fn init_records_the_abx_the_shell_runs() {
    use std::os::unix::fs::PermissionsExt as _;
    let env = Env::new();
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    let bin_dir = env.dir.path().join("bin");
    let wrapper = bin_dir.join("abx");
    fs::create_dir_all(&bin_dir).unwrap();
    fs::write(&wrapper, format!("#!/bin/sh\nexec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_abx"))).unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    let other = env.dir.path().join("other-abx");
    fs::copy(env!("CARGO_BIN_EXE_abx"), &other).unwrap();
    let me = std::process::id();
    // Each runs the wrapper with it first on PATH, as a child of a shell whose hook exported `exe`.
    let with = |args: &[&str], exe: Option<&Path>, pid: u32| {
        let mut cmd = env.cmd_of(&wrapper, args);
        cmd.env("PATH", &bin_dir).env("_abx_pid", pid.to_string());
        if let Some(exe) = exe {
            cmd.env("_abx_exe", exe);
        }
        output_of_fresh_copy(cmd)
    };
    let init = |exe, pid| {
        assert!(with(&["init", "zsh", "--output", cache.to_str().unwrap()], exe, pid).status.success());
    };
    let doctor = |exe| {
        let out = with(&["--json", "doctor"], exe, me);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["checks"][1]["status"].clone()
    };

    init(None, me);
    assert_eq!(doctor(None), "pass", "the wrapper on PATH, not the binary it runs");
    assert_eq!(doctor(Some(&other)), "fail");
    init(Some(&other), me);
    assert_eq!(doctor(Some(&other)), "pass", "the abx the parent shell's hook found");
    assert_eq!(doctor(None), "fail");
    init(Some(&other), me + 1);
    assert_eq!(doctor(None), "pass", "_abx_exe from a shell that is not the parent does not count");
}

#[test]
fn add_and_rm_refuse_a_config_in_the_nix_store() {
    let env = Env::new();
    let store = env.dir.path().join("store");
    let generated = store.join("abc-abx-config.toml");
    fs::create_dir_all(&store).unwrap();
    fs::write(&generated, "[[abbr]]\nkey = \"gs\"\nexpand = \"git status\"\n").unwrap();
    fs::create_dir_all(env.config().parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&generated, env.config()).unwrap();
    let run = |args: &[&str]| env.cmd(args).env("NIX_STORE_DIR", &store).output().unwrap();
    for args in [
        &["--json", "add", "gd", "git diff"][..],
        &["--json", "rm", "gs"],
        &["--json", "add", "gd", "git diff", "--dry-run"],
        &["--json", "rm", "gs", "--dry-run"],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let r: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["error"]["code"], "config_in_store", "{r}");
        assert_eq!(r["error"]["path"], json!(env.config()));
    }
    let mut import = env.cmd(&["--json", "import", "aliases", "--dry-run"]);
    let mut child =
        import.env("NIX_STORE_DIR", &store).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"gd='git diff'\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap()["error"]["code"], "config_in_store");
    let out = run(&["rm", "gs"]);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains("links into the Nix store")
            && err.contains("programs.abx.settings")
            && err.contains("mkOutOfStoreSymlink"),
        "{err}"
    );
    assert!(
        run(&["--json", "add", "gs", "git status"]).status.success(),
        "an identical abbreviation writes nothing"
    );
    assert_eq!(fs::read_to_string(&generated).unwrap(), "[[abbr]]\nkey = \"gs\"\nexpand = \"git status\"\n");
    assert!(fs::symlink_metadata(env.config()).unwrap().file_type().is_symlink());
}

#[test]
fn doctor_trusts_the_exported_generation_only_from_the_shell_that_loaded_abx() {
    let env = Env::new();
    env.json(&["setup", "--write"], 0);
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    let generation = env.json(&["init", "zsh", "--output", cache.to_str().unwrap()], 0)["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    let shell = |pid: Option<&str>| {
        let mut cmd = env.cmd(&["--json", "doctor"]);
        cmd.env("PATH", env.dir.path().join("no-bin")).env("_abx_gen", &generation);
        if let Some(pid) = pid {
            cmd.env("_abx_pid", pid);
        }
        let r: Value = serde_json::from_slice(&cmd.output().unwrap().stdout).unwrap();
        r["checks"][3].clone()
    };
    // A child of the loaded shell, such as `bash -c` or vim's :!, inherits both variables.
    let child = shell(Some("1"));
    assert_eq!((child["name"].as_str(), child["status"].as_str()), (Some("shell"), Some("skip")), "{child}");
    assert_eq!(shell(None)["status"], "skip", "a cache from before _abx_pid proves nothing");
    assert_eq!(shell(Some(&std::process::id().to_string()))["status"], "pass");
}

#[test]
fn doctor_warns_when_the_loading_shell_found_abx_outside_zshrc() {
    let env = Env::new();
    let cache = env.dir.path().join(".cache/abx/init.zsh");
    let generation = env.json(&["init", "zsh", "--output", cache.to_str().unwrap()], 0)["generation"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(env.dir.path().join(".zshrc"), "for f in ~/.zsh/*.zsh; do source $f; done\n").unwrap();
    let r = doctor(&env, Some(&generation), 0);
    let zshrc = &r["checks"][2];
    assert_eq!((zshrc["name"].as_str(), zshrc["status"].as_str()), (Some("zshrc"), Some("warn")), "{r}");
    assert!(zshrc["hint"].is_null(), "a second loader is not the fix: {zshrc}");
    let r = doctor(&env, None, 1);
    assert_eq!(r["checks"][2]["status"], "fail");
    assert!(r["checks"][2]["hint"].as_str().unwrap().contains("--write"));
}

#[test]
fn hints_for_an_inline_abbr_array_are_fixes_that_work_for_it() {
    let env = Env::new();
    env.write_config("abbr = [{key=\"a\",expand=\"x\"},{key=\"a\",expand=\"y\"}]\n");
    let hint = |args: &[&str], code: &str| {
        let err = env.json(args, 1);
        assert_eq!(err["error"]["code"], code, "{args:?}: {err}");
        let out = env.run(args);
        let hint = String::from_utf8(out.stderr).unwrap();
        let hint = hint.lines().find_map(|l| l.strip_prefix("hint: ")).unwrap_or_default().to_owned();
        assert!(!hint.contains("[[abbr]] table on line") && !hint.contains("--force"), "{args:?}: {hint}");
        assert!(!hint.contains("abx rm"), "{args:?}: {hint}");
        hint
    };
    assert_eq!(hint(&["ls"], "config_invalid"), "delete one of the two entries with key \"a\" on line 1");
    env.write_config("abbr = [\n  {key=\"a\",expand=\"x\"},\n  {key=\"a\",expand=\"y\"},\n]\n");
    assert_eq!(hint(&["ls"], "config_invalid"), "delete the entry on line 2 or the one on line 3");

    env.write_config("abbr = [{key=\"gs\",expand=\"git switch\"}]\n");
    for args in [
        &["add", "gs", "git status"][..],
        &["add", "gs", "git status", "--force"],
        &["rm", "gs"],
        &["add", "x", "y"],
    ] {
        assert!(hint(args, "config_unsupported").contains("[[abbr]]"), "{args:?}");
    }
    let out = env.run_stdin(&["--json", "import", "aliases"], "gs='git status'\n");
    let err: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(err["error"]["code"], "config_unsupported", "{err}");
    assert_eq!(changes(&env.json(&["add", "gs", "git switch"], 0)), [("gs".into(), "unchanged".into())]);
}

#[test]
fn carets_line_up_under_wide_characters() {
    let env = Env::new();
    let caret = |config: &str| {
        env.write_config(config);
        let (_, err) = env.human(&["ls"], 1);
        err.lines().find(|l| l.contains('^')).unwrap_or_default().to_owned()
    };
    // Three CJK characters, two columns each, before the span.
    let before = "abbr = [{ expand = \"日本語\", key = ";
    assert_eq!(
        caret(&format!("{before}\"a b\" }}]\n")),
        format!("  | {}^^^^^", " ".repeat(before.chars().count() + 3))
    );
    // Two inside it, and an emoji.
    assert_eq!(caret("[options]\nhighlight_pending = \"日本\"\n"), format!("  | {}^^^^^^", " ".repeat(20)));
    assert_eq!(caret("[options]\nhighlight_pending = \"😀\"\n"), format!("  | {}^^^^", " ".repeat(20)));

    // abx ls lines up expansions the same way.
    env.write_config("");
    env.json(&["add", "日本", "a"], 0);
    env.json(&["add", "gs", "b"], 0);
    assert_eq!(env.human(&["ls"], 0).0, "command\n  gs    b\n  日本  a\n");
}

#[test]
fn help_says_an_empty_no_color_counts_as_unset() {
    let env = Env::new();
    let (help, _) = env.human(&["--help"], 0);
    assert!(help.contains("unless NO_COLOR is non-empty"), "{help}");
    let readme = include_str!("../README.md");
    assert!(readme.contains("unless `NO_COLOR` is non-empty"), "README.md says otherwise");
}

#[test]
fn setup_and_doctor_warn_when_zsh_syntax_highlighting_loads_first() {
    let env = Env::new();
    let zshrc = env.dir.path().join(".zshrc");
    let zsh_sy_h =
        "# zsh-syntax-highlighting\nsource /usr/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh\n";
    fs::write(&zshrc, zsh_sy_h).unwrap();
    let (out, _) = env.human(&["setup", "--write"], 0);
    let warning = out.lines().find(|l| l.contains("zsh-syntax-highlighting")).unwrap_or_default();
    assert!(warning.starts_with("! ") && warning.contains("line 2"), "{out}");
    let checks = doctor(&env, None, 1)["checks"].as_array().unwrap().clone();
    let check =
        checks.iter().find(|c| c["name"] == "syntax_highlighting").expect("a syntax_highlighting check");
    assert_eq!(check["status"], "warn");
    assert!(check["message"].as_str().unwrap().contains("line 2"), "{check}");

    // Loaded after abx, as the README says, it gets no warning.
    let text = fs::read_to_string(&zshrc).unwrap();
    let (comment, source) = zsh_sy_h.split_once('\n').unwrap();
    fs::write(&zshrc, format!("{comment}\n{}{source}", &text[zsh_sy_h.len()..])).unwrap();
    let (out, _) = env.human(&["setup"], 0);
    assert!(!out.contains("zsh-syntax-highlighting"), "{out}");
    let r = doctor(&env, None, 1);
    assert!(r["checks"].as_array().unwrap().iter().all(|c| c["name"] != "syntax_highlighting"), "{r}");
}
