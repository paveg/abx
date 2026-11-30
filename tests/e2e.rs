//! Runs tests/e2e/run.zsh against the built binary. Without zsh on PATH this prints a skip
//! notice and passes, unless ABX_REQUIRE_ZSH=1 makes a missing zsh a failure (CI sets it).
//!
//! This target uses `harness = false` so the skip notice and the TAP output always show.

use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|dir| dir.join(name)).find(|p| p.is_file())
}

fn main() -> ExitCode {
    let required = std::env::var("ABX_REQUIRE_ZSH").is_ok_and(|v| v == "1");
    let Some(zsh) = find_on_path("zsh") else {
        if required {
            eprintln!("e2e: FAILED: ABX_REQUIRE_ZSH=1 but zsh is not on PATH");
            return ExitCode::FAILURE;
        }
        println!("e2e: SKIPPED: zsh is not on PATH (set ABX_REQUIRE_ZSH=1 to make this a failure)");
        return ExitCode::SUCCESS;
    };
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/e2e/run.zsh");
    let status = Command::new(zsh)
        .arg("-f")
        .arg(script)
        .env("ABX_BIN", env!("CARGO_BIN_EXE_abx"))
        .status()
        .expect("run zsh");
    if status.success() {
        ExitCode::SUCCESS
    } else {
        eprintln!("e2e: FAILED: {script} exited with {status}");
        ExitCode::FAILURE
    }
}
