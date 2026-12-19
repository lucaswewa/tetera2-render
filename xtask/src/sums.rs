//! `SHA256SUMS`: the checksums each release carries beside its assets, as `sha256sum` writes them
//! (tetera2's ADR-0003).

use std::path::Path;

use sha2::{Digest, Sha256};

/// The checksums' file's name.
pub const SUMS: &str = "SHA256SUMS";

/// The SHA-256 of `bytes`, in lower-case hex.
pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Writes `SHA256SUMS` beside the deliverables in `dist`, as `sha256sum` writes it.
pub fn write(dist: &Path) -> Result<(), String> {
    let mut names: Vec<String> = std::fs::read_dir(dist)
        .map_err(|e| format!("{}: {e}", dist.display()))?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != SUMS)
        .collect();
    if names.is_empty() {
        return Err(format!("{} holds no deliverables", dist.display()));
    }
    names.sort();
    let mut sums = String::new();
    for name in &names {
        let bytes = std::fs::read(dist.join(name)).map_err(|e| format!("{name}: {e}"))?;
        sums += &format!("{}  {name}\n", sha256(&bytes));
    }
    std::fs::write(dist.join(SUMS), sums).map_err(|e| format!("{SUMS}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(test: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tetera2-render-xtask-sums-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn checksums_cover_every_deliverable() {
        let dist = folder("every");
        std::fs::write(dist.join("b.tgz"), b"abc").unwrap();
        std::fs::write(dist.join("a.tgz"), b"").unwrap();
        std::fs::create_dir(dist.join("not-a-file")).unwrap();
        write(&dist).unwrap();
        // Written twice, SHA256SUMS doesn't list itself.
        write(&dist).unwrap();
        let sums = std::fs::read_to_string(dist.join(SUMS)).unwrap();
        assert_eq!(
            sums,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  a.tgz\n\
             ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  b.tgz\n"
        );
        std::fs::remove_dir_all(&dist).unwrap();
    }

    #[test]
    fn an_empty_dist_is_refused() {
        let dist = folder("empty");
        assert!(write(&dist).is_err());
        std::fs::remove_dir_all(&dist).unwrap();
    }
}
