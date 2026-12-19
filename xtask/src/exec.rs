//! Running other programs: cargo, npm, wasm-bindgen's CLI and tar.

use std::path::{Path, PathBuf};
use std::process::Command;

/// npm as Windows names it: a `.cmd` script, which `Command` runs only by its full name.
pub fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

/// Windows' own tar, which reads zip files and gzipped tarballs. Git Bash's GNU tar, first on
/// its PATH, takes `C:` in a path for a remote host.
pub fn tar() -> Command {
    if cfg!(windows) {
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        Command::new(PathBuf::from(system).join("System32").join("tar.exe"))
    } else {
        Command::new("tar")
    }
}

/// This xtask, to run one of its own commands as a step: its output then goes to the step's log.
pub fn xtask(root: &Path, task: &str) -> Command {
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("xtask"));
    let mut command = Command::new(me);
    command.current_dir(root).arg(task);
    command
}

/// Cargo's target folder: `target/`, or another that `ci` and `release` name.
pub fn target_dir(root: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"))
}

/// Runs a program to its end, saying what it is first, and fails if it fails.
pub fn run(command: &mut Command, what: &str) -> Result<(), String> {
    println!("==> {what}");
    let status = command
        .status()
        .map_err(|e| format!("{what}: couldn't start {:?}: {e}", command.get_program()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what}: {status}"))
    }
}

/// Runs a program to its end, and returns what it printed, trimmed, or why it failed.
pub fn output(command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|e| format!("couldn't start {:?}: {e}", command.get_program()))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(format!(
            "{:?}: {}, {}",
            command.get_program(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}
