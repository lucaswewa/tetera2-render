//! `fetch`: the pinned releases of other repositories that the renderer is tested against
//! (`pins.toml`, tetera2's ADR-0003), downloaded and checked. So far, the core's server, which the
//! page's specs follow.
//!
//! - **A download is checked against the SHA-256 that `pins.toml` names,** not only the release's
//!   own `SHA256SUMS`: a pin is those bytes, even if the release's files were replaced.
//! - **It's kept in the target folder** and fetched again only when it's missing or its bytes have
//!   changed. CI's clones share their target folder, so they share it too.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::exec;
use crate::sums;

/// The only platform tetera2 builds for.
const TRIPLE: &str = "x86_64-pc-windows-msvc";

/// The server's program in the zip.
const SERVER: &str = "tetera2-server.exe";

/// The pinned release of the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// `owner/name` on GitHub.
    pub repository: String,
    /// `MAJOR.MINOR.PATCH`, its tag without the `v`.
    pub version: String,
    /// Its zip's SHA-256, in lower-case hex.
    pub sha256: String,
}

impl Pin {
    /// The zip that the core's release workflow names.
    fn zip(&self) -> String {
        format!("tetera2-server-{}-{TRIPLE}.zip", self.version)
    }

    /// Where its zip is downloaded from.
    fn url(&self) -> String {
        format!(
            "https://github.com/{}/releases/download/v{}/{}",
            self.repository,
            self.version,
            self.zip()
        )
    }
}

/// Reads `pins.toml`'s `[core]`, refusing anything else.
pub fn parse(text: &str) -> Result<Pin, String> {
    let table: toml::Table = text.parse().map_err(|e| format!("pins.toml: {e}"))?;
    if let Some(other) = table.keys().find(|name| *name != "core") {
        return Err(format!(
            "pins.toml: unknown pin `{other}`; the pin is `core`"
        ));
    }
    let core = table
        .get("core")
        .and_then(toml::Value::as_table)
        .ok_or("pins.toml has no `[core]`")?;
    if let Some(other) = core
        .keys()
        .find(|key| !["repository", "version", "sha256"].contains(&key.as_str()))
    {
        return Err(format!("pins.toml: `[core]` has an unknown `{other}`"));
    }
    let field = |name: &str| {
        core.get(name)
            .and_then(toml::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("pins.toml: `[core]` has no `{name}`"))
    };
    let pin = Pin {
        repository: field("repository")?,
        version: field("version")?,
        sha256: field("sha256")?,
    };
    let parts: Vec<&str> = pin.version.split('.').collect();
    if parts.len() != 3
        || !parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    {
        return Err(format!(
            "pins.toml: the core's version `{}` isn't MAJOR.MINOR.PATCH",
            pin.version
        ));
    }
    if pin.sha256.len() != 64
        || !pin
            .sha256
            .chars()
            .all(|c| matches!(c, '0'..='9' | 'a'..='f'))
    {
        return Err(format!(
            "pins.toml: the core's sha256 `{}` isn't 64 lower-case hex digits",
            pin.sha256
        ));
    }
    if pin.repository.split('/').filter(|p| !p.is_empty()).count() != 2 {
        return Err(format!(
            "pins.toml: the core's repository `{}` isn't owner/name",
            pin.repository
        ));
    }
    Ok(pin)
}

/// The pinned core's server: downloaded, checked and unpacked first, unless it already is.
/// Returns the program's path.
pub fn core(root: &Path) -> Result<PathBuf, String> {
    let text =
        std::fs::read_to_string(root.join("pins.toml")).map_err(|e| format!("pins.toml: {e}"))?;
    let pin = parse(&text)?;
    let folder = exec::target_dir(root)
        .join("xtask")
        .join(format!("core-{}", pin.version));
    let zip = folder.join(pin.zip());
    let server = folder.join(SERVER);
    if server.is_file() && check(&zip, &pin.sha256).is_ok() {
        return Ok(server);
    }
    std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let part = folder.join(format!("{}.part", pin.zip()));
    let url = pin.url();
    exec::run(
        Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--output",
            ])
            .arg(&part)
            .arg(&url),
        &format!("download {url}"),
    )?;
    let checked = check(&part, &pin.sha256);
    if checked.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    checked?;
    std::fs::rename(&part, &zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    let _ = std::fs::remove_file(&server);
    exec::run(
        exec::tar().arg("-xf").arg(&zip).arg("-C").arg(&folder),
        "unpack the core's server",
    )?;
    if !server.is_file() {
        return Err(format!("{} holds no {SERVER}", zip.display()));
    }
    println!("==> the core {}: fetched and checked", pin.version);
    Ok(server)
}

/// Fetches the pinned core, and says where it is.
pub fn run(root: &Path) -> Result<(), String> {
    let server = core(root)?;
    println!("==> the core's server: {}", server.display());
    Ok(())
}

/// Whether `file`'s bytes have the SHA-256 `expected`.
fn check(file: &Path, expected: &str) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let actual = sums::sha256(&bytes);
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{}'s SHA-256 is {actual}, not the pinned {expected}",
            file.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIN: &str = "\
[core]
repository = \"lucaswewa/tetera2-core\"
# A comment.
version = \"0.2.0\"
sha256 = \"09b7d13cabfdd43e612c196824c431e60763378b8a91d4e9a0ccb9797eae6a52\"
";

    #[test]
    fn the_pin_is_read_and_names_its_zip() {
        let pin = parse(PIN).unwrap();
        assert_eq!(
            pin.url(),
            "https://github.com/lucaswewa/tetera2-core/releases/download/v0.2.0/\
             tetera2-server-0.2.0-x86_64-pc-windows-msvc.zip"
        );
        let committed = include_str!("../../pins.toml");
        assert_eq!(parse(committed).unwrap(), pin, "the committed pin");
    }

    #[test]
    fn a_pin_that_isnt_a_release_or_its_bytes_is_refused() {
        let with = |old: &str, new: &str| parse(&PIN.replace(old, new)).unwrap_err();
        assert!(with("0.2.0", "v0.2").contains("MAJOR.MINOR.PATCH"));
        assert!(with("09b7d13c", "09B7D13C").contains("lower-case hex"));
        assert!(with("6a52\"", "6a5\"").contains("lower-case hex"));
        assert!(with("lucaswewa/tetera2-core", "tetera2-core").contains("owner/name"));
        assert!(with("# A comment.", "extra = 1").contains("unknown `extra`"));
        assert!(with("[core]", "[devices]").contains("unknown pin `devices`"));
        assert!(with("sha256 =", "sha =").contains("unknown `sha`"));
        assert!(parse("").unwrap_err().contains("no `[core]`"));
    }

    #[test]
    fn a_download_is_checked_against_its_pin() {
        let file = std::env::temp_dir().join(format!(
            "tetera2-render-xtask-fetch-{}.zip",
            std::process::id()
        ));
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(check(&file, &sums::sha256(b"abc")), Ok(()));
        let wrong = check(&file, &sums::sha256(b"abd")).unwrap_err();
        assert!(wrong.contains("not the pinned"), "{wrong}");
        std::fs::remove_file(&file).unwrap();
        assert!(
            check(&file, &sums::sha256(b"abc")).is_err(),
            "a missing file"
        );
    }
}
