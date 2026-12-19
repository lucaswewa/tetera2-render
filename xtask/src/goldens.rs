//! The golden images, drawn again on purpose. The native crate's tests in `tests/goldens.rs` compare
//! the renderer's output with them; given this variable, they write it instead.

use std::path::Path;
use std::process::Command;

use crate::exec;

/// Set, the golden tests write their images instead of comparing them. Only `goldens` sets it,
/// and the gate's tests clear it, so that a variable left in a shell never passes a check.
pub const WRITE: &str = "TETERA2_RENDER_WRITE_GOLDENS";

/// Draws the golden images again on WARP, and writes them over the committed ones, for a change
/// to the renderer's output made on purpose.
pub fn write(root: &Path) -> Result<(), String> {
    let mut tests = Command::new("cargo");
    tests
        .current_dir(root)
        .args([
            "test",
            "--package",
            "tetera2-render-native",
            "--test",
            "goldens",
            "--locked",
        ])
        .env(WRITE, "1");
    exec::run(&mut tests, "the golden images, drawn on WARP and written")?;
    println!(
        "==> written into crates/tetera2-render-native/tests/goldens/: \
         look at them in git's diff before committing them"
    );
    Ok(())
}
