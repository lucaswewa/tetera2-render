//! The gate: every check, in the order a failure is cheapest to find (ADR-0006). `cargo xtask
//! gate` runs it on the working tree; `cargo xtask ci` runs it on a fresh clone of a commit.

use std::path::Path;
use std::process::Command;

use crate::exec;
use crate::goldens;
use crate::package;
use crate::steps::{self, Step};

/// The step that builds the package, which its typecheck and the page's specs need.
const BUILD: &str = "pkg: build, the wasm and the glue";

/// The step that fetches the pinned core, which the page's specs follow.
const CORE: &str = "the pinned core: fetched and checked";

/// The gate's steps for the repository at `root`, with the page's specs if `e2e`. Each step of
/// the package's starts with `pkg:`.
pub fn checks(root: &Path, e2e: bool) -> Vec<Step> {
    let pkg = root.join("pkg");
    let cargo = |args: &[&str]| {
        let mut command = Command::new("cargo");
        command.current_dir(root).args(args);
        command
    };
    let npm = |script: &str| {
        let mut command = exec::npm();
        command.current_dir(&pkg).args(["run", script]);
        command
    };
    let (lock_root, bindgen_root) = (root.to_owned(), root.to_owned());
    // The golden images are compared here, never written: only `cargo xtask goldens` writes them.
    let mut tests = cargo(&["test", "--workspace", "--locked"]);
    tests.env_remove(goldens::WRITE);

    let mut steps = vec![
        Step::check("lockfiles: nothing from a local checkout", move || {
            check_lockfiles(&lock_root)
        }),
        Step::run("cargo fmt", cargo(&["fmt", "--all", "--check"])),
        Step::run(
            "cargo clippy",
            cargo(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--locked",
                "--",
                "-D",
                "warnings",
            ]),
        ),
        // The crates that build for the page: the renderer and its wasm entry.
        Step::run(
            "cargo clippy, wasm32",
            cargo(&[
                "clippy",
                "--package",
                "tetera2-render",
                "--package",
                "tetera2-render-web",
                "--target",
                "wasm32-unknown-unknown",
                "--locked",
                "--",
                "-D",
                "warnings",
            ]),
        ),
        Step::run("cargo test", tests),
        // Errors only: a duplicate version is a warning, not a failure, as in tetera2.
        Step::run(
            "cargo deny: licences, advisories, sources",
            cargo(&["deny", "--locked", "--log-level", "error", "check"]),
        ),
        Step::check("wasm-bindgen: the CLI is the crate's version", move || {
            package::check_wasm_bindgen(&bindgen_root)
        }),
        Step::run("pkg: lint", npm("lint")),
        Step::run(BUILD, exec::xtask(root, "package"))
            .needing("wasm-bindgen: the CLI is the crate's version"),
        // wasm-bindgen's `.d.ts` comes from the build.
        Step::run("pkg: typecheck", npm("typecheck")).needing(BUILD),
    ];
    if e2e {
        steps.push(Step::run(CORE, exec::xtask(root, "fetch")));
        steps.push(
            Step::run("pkg: the page's specs, in Edge", exec::xtask(root, "e2e"))
                .needing(BUILD)
                .needing(CORE),
        );
    }
    steps
}

/// Runs the gate on the working tree, stopping at the first failure.
pub fn run(root: &Path, e2e: bool) -> Result<(), String> {
    steps::on_terminal(checks(root, e2e))?;
    println!("==> the gate passed");
    Ok(())
}

/// Refuses lockfiles that point outside the repository: a `[patch]` or `file:` dependency left
/// from working on two repositories at once (ADR-0003).
fn check_lockfiles(root: &Path) -> Result<(), String> {
    let cargo =
        std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    let local = local_cargo_packages(&cargo, &members(root)?);
    if !local.is_empty() {
        return Err(format!(
            "Cargo.lock has packages from a local folder, through a [patch]: {}",
            local.join(", ")
        ));
    }
    let npm = std::fs::read_to_string(root.join("pkg").join("package-lock.json"))
        .map_err(|e| format!("pkg/package-lock.json: {e}"))?;
    if let Some(line) = local_npm_package(&npm) {
        return Err(format!(
            "pkg/package-lock.json has a package from a local folder: {line}"
        ));
    }
    Ok(())
}

/// The workspace's own packages, as `Cargo.toml`'s `members` names them: each crate in
/// `crates/`, and `xtask`.
fn members(root: &Path) -> Result<Vec<String>, String> {
    let crates = root.join("crates");
    let mut manifests = vec![root.join("xtask").join("Cargo.toml")];
    for entry in std::fs::read_dir(&crates).map_err(|e| format!("{}: {e}", crates.display()))? {
        let manifest = entry.map_err(|e| e.to_string())?.path().join("Cargo.toml");
        if manifest.is_file() {
            manifests.push(manifest);
        }
    }
    manifests.iter().map(|path| package_name(path)).collect()
}

/// The `package.name` of a crate's manifest.
fn package_name(manifest: &Path) -> Result<String, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", manifest.display());
    let text = std::fs::read_to_string(manifest).map_err(|e| at(&e))?;
    let table: toml::Table = toml::from_str(&text).map_err(|e| at(&e))?;
    table
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| at(&"no package.name"))
}

/// The packages of a `Cargo.lock` without a source that aren't the workspace's own.
fn local_cargo_packages(lock: &str, members: &[String]) -> Vec<String> {
    lock.split("[[package]]")
        .skip(1)
        .filter(|package| {
            !package
                .lines()
                .any(|l| l.trim_start().starts_with("source = "))
        })
        .filter_map(|package| {
            package
                .lines()
                .find_map(|l| l.trim_start().strip_prefix("name = "))
                .map(|name| name.trim_matches('"').to_owned())
        })
        .filter(|name| !members.contains(name))
        .collect()
}

/// The first line of a `package-lock.json` that installs from a local folder.
fn local_npm_package(lock: &str) -> Option<String> {
    lock.lines()
        .map(str::trim)
        .find(|l| l.starts_with("\"resolved\": \"file:") || l.starts_with("\"link\": true"))
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A variable left in the shell that ran the gate never makes it write the golden images.
    #[test]
    fn the_tests_compare_the_golden_images_and_never_write_them() {
        let steps = checks(Path::new("."), false);
        let tests = steps
            .iter()
            .find(|step| step.name == "cargo test")
            .expect("the gate runs the tests");
        let crate::steps::Action::Run(command) = &tests.action else {
            panic!("the tests are a command");
        };
        let cleared = command
            .get_envs()
            .any(|(name, value)| name == goldens::WRITE && value.is_none());
        assert!(cleared, "the tests run with {} cleared", goldens::WRITE);
    }

    #[test]
    fn packages_from_a_patch_are_found() {
        let lock = r#"
[[package]]
name = "wasm-bindgen"
version = "0.2.130"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "xtask"
version = "0.0.0"

[[package]]
name = "tetera2-protocol"
version = "0.1.0"
"#;
        let members = vec!["xtask".to_owned(), "tetera2-render".to_owned()];
        assert_eq!(
            local_cargo_packages(lock, &members),
            vec!["tetera2-protocol".to_owned()]
        );
    }

    #[test]
    fn npm_packages_from_a_folder_are_found() {
        let clean = r#"{ "node_modules/eslint": { "resolved": "https://registry.npmjs.org/eslint/-/eslint-10.16.0.tgz" } }"#;
        assert_eq!(local_npm_package(clean), None);
        let local = "{\n  \"node_modules/@tetera2/protocol\": {\n    \"resolved\": \"file:../../tetera2-protocol/pkg\"\n  }\n}";
        assert!(local_npm_package(local).is_some());
    }

    #[test]
    fn the_members_are_the_crates_and_xtask() {
        let root = std::env::temp_dir().join(format!(
            "tetera2-render-xtask-members-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let manifest = |dir: &Path, name: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let text = format!("[package]\nname = \"{name}\"\n");
            std::fs::write(dir.join("Cargo.toml"), text).unwrap();
        };
        manifest(&root.join("xtask"), "xtask");
        manifest(
            &root.join("crates").join("tetera2-render"),
            "tetera2-render",
        );
        // A folder in crates/ without a manifest isn't a member.
        std::fs::create_dir_all(root.join("crates").join("notes")).unwrap();
        let mut members = members(&root).unwrap();
        members.sort();
        assert_eq!(members, ["tetera2-render", "xtask"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
