//! `package`: the npm package's build, into `pkg/dist/`. First the wasm of `tetera2-render-web`,
//! in release; then wasm-bindgen's module for it; then the glue and the worker, which TypeScript
//! compiles with their `.d.ts`. `npm run build` in `pkg/` runs it too.
//!
//! It is xtask's rather than npm's scripts', because the wasm is wherever Cargo's target folder
//! is, and `ci` moves that.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::exec;

/// The crate whose wasm the package holds.
const CRATE: &str = "tetera2-render-web";

/// The page's target.
const WASM32: &str = "wasm32-unknown-unknown";

/// Builds the package into a fresh `pkg/dist/`.
pub fn build(root: &Path) -> Result<(), String> {
    check_wasm_bindgen(root)?;
    let pkg = root.join("pkg");
    let dist = pkg.join("dist");
    if dist.exists() {
        std::fs::remove_dir_all(&dist).map_err(|e| format!("{}: {e}", dist.display()))?;
    }
    let mut cargo = Command::new("cargo");
    cargo.current_dir(root).args([
        "build",
        "--package",
        CRATE,
        "--target",
        WASM32,
        "--release",
        "--locked",
    ]);
    exec::run(&mut cargo, "the wasm: cargo build, in release")?;
    let mut bindgen = Command::new("wasm-bindgen");
    bindgen
        .args(["--target", "web", "--out-dir"])
        .arg(dist.join("wasm"))
        .arg(wasm_file(&exec::target_dir(root)));
    exec::run(&mut bindgen, "wasm-bindgen: the wasm's module")?;
    let mut glue = exec::npm();
    glue.current_dir(&pkg).args(["run", "build:glue"]);
    exec::run(&mut glue, "tsc: the glue and the worker")?;
    println!("==> the package, in {}", dist.display());
    Ok(())
}

/// The wasm that Cargo builds for the package, in the target folder `target`.
fn wasm_file(target: &Path) -> PathBuf {
    target
        .join(WASM32)
        .join("release")
        .join(format!("{}.wasm", CRATE.replace('-', "_")))
}

/// wasm-bindgen's CLI must be the version of the crate in `Cargo.lock`: it refuses a wasm built
/// with any other.
pub fn check_wasm_bindgen(root: &Path) -> Result<(), String> {
    let lock =
        std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| format!("Cargo.lock: {e}"))?;
    let wanted = locked_version(&lock, "wasm-bindgen").ok_or("Cargo.lock has no wasm-bindgen")?;
    let install = format!("cargo install wasm-bindgen-cli --version {wanted} --locked");
    let found = exec::output(Command::new("wasm-bindgen").arg("--version"))
        .map_err(|e| format!("wasm-bindgen's CLI: {e}. Install it: {install}"))?;
    // It prints `wasm-bindgen 0.2.130`.
    if found == format!("wasm-bindgen {wanted}") {
        Ok(())
    } else {
        Err(format!(
            "wasm-bindgen's CLI is `{found}`, but Cargo.lock has the crate at {wanted}: {install}"
        ))
    }
}

/// The version of the package `name` in a `Cargo.lock`.
fn locked_version(lock: &str, name: &str) -> Option<String> {
    let named = format!("name = \"{name}\"");
    lock.split("[[package]]")
        .skip(1)
        .find(|package| package.lines().any(|l| l.trim() == named))?
        .lines()
        .find_map(|l| l.trim().strip_prefix("version = "))
        .map(|v| v.trim_matches('"').to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crates_version_is_read_from_the_lock() {
        let lock = r#"
[[package]]
name = "wasm-bindgen-macro"
version = "0.2.129"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "wasm-bindgen"
version = "0.2.130"
source = "registry+https://github.com/rust-lang/crates.io-index"
"#;
        assert_eq!(
            locked_version(lock, "wasm-bindgen").as_deref(),
            Some("0.2.130")
        );
        assert_eq!(locked_version(lock, "wasm-bindgen-shared"), None);
    }

    #[test]
    fn the_wasm_is_cargos_for_the_page() {
        assert_eq!(
            wasm_file(Path::new("t")),
            Path::new("t/wasm32-unknown-unknown/release/tetera2_render_web.wasm")
        );
    }
}
