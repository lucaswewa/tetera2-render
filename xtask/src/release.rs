//! `release`: a tag's deliverables, built and checked on this machine (ADR-0006).
//!
//! On a fresh clone of the tag, the tag's own xtask checks that the tag names the workspace's
//! version, which the CHANGELOG dates, and runs every check as `ci` does. Only if all of that
//! passed does it pack the package's build into `tetera2-render-<version>.tgz`, check what the
//! tarball holds, and write the checksums. They are copied to `dist/<tag>/`. The crates need no asset: Cargo takes them
//! from the tag. Publishing is the owner's: pushing the tag and making the GitHub release.

use std::path::{Path, PathBuf};

use crate::ci::{self, Job, Source};
use crate::exec;
use crate::steps::Step;
use crate::sums;

const TAG: &str = "the tag names the workspace's version, which the CHANGELOG dates";
const PACK: &str = "package: the tarball, by npm pack";
const CONTENTS: &str = "package: the tarball holds the build, and nothing else";
const SUMS: &str = "checksums: SHA256SUMS";

/// What the tarball must hold, under the `package/` that `npm pack` puts it in: what tetera2
/// imports, the worker and the wasm.
const REQUIRED: [&str; 6] = [
    "package/package.json",
    "package/dist/index.js",
    "package/dist/index.d.ts",
    "package/dist/worker.js",
    "package/dist/wasm/tetera2_render_web.js",
    "package/dist/wasm/tetera2_render_web_bg.wasm",
];

/// Builds `tag`'s deliverables on a fresh clone of it, into `dist/<tag>/`.
pub fn run(root: &Path, tag: &str) -> Result<(), String> {
    let tag_ref = format!("refs/tags/{tag}");
    ci::git(root, &["rev-parse", "--verify", "--quiet", &tag_ref]).map_err(|_| {
        format!(
            "`{tag}` isn't a tag of this repository: tag the commit first, with the owner's word"
        )
    })?;
    let job = Job::Release(tag.to_owned());
    let finished = ci::on_clone(root, &tag_ref, &Source::Given(tag.to_owned()), &job)?;
    if finished.failed > 0 {
        return Err(format!(
            "release {tag} failed: {} of {} steps; nothing was copied to dist/",
            finished.failed, finished.steps
        ));
    }

    let from = finished.clone.join("dist");
    let to = root.join("dist").join(tag);
    if to.exists() {
        std::fs::remove_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&from).map_err(|e| format!("{}: {e}", from.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_file() {
            let name = path.file_name().ok_or("a file without a name")?;
            std::fs::copy(&path, to.join(name)).map_err(|e| format!("{}: {e}", path.display()))?;
            files.push(name.to_string_lossy().into_owned());
        }
    }
    files.sort();
    let summary = finished.out.join("summary.md");
    println!("==> {tag}'s deliverables, in {}:", to.display());
    for file in &files {
        println!("      {file}");
    }
    println!(
        "==> To publish them, with the owner's word:\n\
         \x20     git push origin {tag}\n\
         \x20     then make the GitHub release of {tag} with these files, and its summary,\n\
         \x20     {}, as its notes.\n\
         \x20     tetera2 pins the tarball by its URL; the crates are taken by the tag:\n\
         \x20     tetera2-render = {{ git = \"https://github.com/lucaswewa/tetera2-render\", tag = \"{tag}\" }}",
        summary.display()
    );
    Ok(())
}

/// Inside the clone: every step of the release, recorded in `out` for the xtask that cloned it.
pub fn in_clone(root: &Path, out: &Path, tag: &str) -> Result<(), String> {
    let (tag_root, tag_name) = (root.to_owned(), tag.to_owned());
    let mut steps = vec![Step::check(TAG, move || check_tag(&tag_root, &tag_name))];
    steps.extend(ci::install_and_checks(root));
    // A release is packed only from a commit that passed everything.
    let pack_root = root.to_owned();
    let mut packing = Step::check(PACK, move || pack(&pack_root));
    packing.needs = steps.iter().map(|step| step.name.clone()).collect();
    steps.push(packing);
    let contents_root = root.to_owned();
    steps.push(Step::check(CONTENTS, move || check_contents(&contents_root)).needing(PACK));
    let dist = root.join("dist");
    steps.push(Step::check(SUMS, move || sums::write(&dist)).needing(CONTENTS));
    ci::record(steps, out)
}

/// The tag must be `v` and the workspace's version: the tarball is named for the version. The
/// CHANGELOG must date it.
fn check_tag(root: &Path, tag: &str) -> Result<(), String> {
    let version = workspace_version(root)?;
    if tag != format!("v{version}") {
        return Err(format!(
            "the tag {tag} isn't v{version}, the workspace's version (Cargo.toml)"
        ));
    }
    let changelog = std::fs::read_to_string(root.join("CHANGELOG.md"))
        .map_err(|e| format!("CHANGELOG.md: {e}"))?;
    changelog_dates(&changelog, &version)
}

/// The CHANGELOG must have the version's section, dated, as Keep a Changelog heads it:
/// `## [0.1.0] - 2026-12-20`.
fn changelog_dates(changelog: &str, version: &str) -> Result<(), String> {
    let heading = format!("## [{version}] - ");
    let dated = changelog
        .lines()
        .filter_map(|line| line.strip_prefix(&heading))
        .any(is_date);
    if dated {
        Ok(())
    } else {
        Err(format!(
            "CHANGELOG.md has no section for {version}: `{heading}` then its date, YYYY-MM-DD"
        ))
    }
}

/// A date as `YYYY-MM-DD`: digits, with a dash after the year and the month.
fn is_date(text: &str) -> bool {
    text.len() == 10
        && text.bytes().enumerate().all(|(at, byte)| match at {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The workspace's version, which every crate and the package take.
fn workspace_version(root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let manifest: toml::Table = toml::from_str(&text).map_err(|e| format!("Cargo.toml: {e}"))?;
    manifest
        .get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(|v| v.as_str())
        .map(ToOwned::to_owned)
        .ok_or_else(|| "Cargo.toml has no workspace.package.version".into())
}

/// The package's release asset: npm's name for `@tetera2/render`'s tarball.
fn tarball_name(version: &str) -> String {
    format!("tetera2-render-{version}.tgz")
}

/// The tarball, in `dist/`, for the workspace's version.
fn tarball(root: &Path) -> Result<PathBuf, String> {
    Ok(root
        .join("dist")
        .join(tarball_name(&workspace_version(root)?)))
}

/// Packs the package's build into a fresh `dist/`.
fn pack(root: &Path) -> Result<(), String> {
    let dist = root.join("dist");
    if dist.exists() {
        std::fs::remove_dir_all(&dist).map_err(|e| format!("{}: {e}", dist.display()))?;
    }
    std::fs::create_dir_all(&dist).map_err(|e| format!("{}: {e}", dist.display()))?;
    exec::output(
        exec::npm()
            .current_dir(root.join("pkg"))
            .args(["pack", "--pack-destination"])
            .arg(&dist),
    )?;
    let tarball = tarball(root)?;
    if tarball.is_file() {
        Ok(())
    } else {
        Err(format!(
            "npm pack wrote no {}: is pkg/package.json's version the workspace's?",
            tarball.display()
        ))
    }
}

/// The tarball must hold what tetera2 loads, and nothing but the build, `package.json` and the
/// README: no sources, and nothing of the machine's.
fn check_contents(root: &Path) -> Result<(), String> {
    let tarball = tarball(root)?;
    let listing = exec::output(exec::tar().arg("-tf").arg(&tarball))?;
    let entries: Vec<&str> = listing
        .lines()
        .map(str::trim)
        .filter(|e| !e.is_empty() && !e.ends_with('/'))
        .collect();
    let missing: Vec<&str> = REQUIRED
        .into_iter()
        .filter(|file| !entries.contains(file))
        .collect();
    if !missing.is_empty() {
        return Err(format!("the tarball lacks {}", missing.join(", ")));
    }
    let extra: Vec<&str> = entries
        .into_iter()
        .filter(|e| {
            !e.starts_with("package/dist/")
                && *e != "package/package.json"
                && *e != "package/README.md"
        })
        .collect();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the tarball holds more than the build: {}",
            extra.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tetera2-render-xtask-release-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn workspace(root: &Path, version: &str) {
        let text = format!("[workspace]\n[workspace.package]\nversion = \"{version}\"\n");
        std::fs::write(root.join("Cargo.toml"), text).unwrap();
    }

    /// Packs `files`, each under `package/`, into `dist/`'s tarball, with Windows' tar, as npm
    /// lays a tarball out.
    fn tarball_of(root: &Path, files: &[&str]) {
        let staging = root.join("staging");
        for file in files {
            let path = staging.join("package").join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, file).unwrap();
        }
        std::fs::create_dir_all(root.join("dist")).unwrap();
        let output = exec::tar()
            .arg("-czf")
            .arg(tarball(root).unwrap())
            .arg("-C")
            .arg(&staging)
            .arg("package")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    /// The tarball's files, without `package/`.
    const BUILD: [&str; 7] = [
        "package.json",
        "README.md",
        "dist/index.js",
        "dist/index.d.ts",
        "dist/worker.js",
        "dist/wasm/tetera2_render_web.js",
        "dist/wasm/tetera2_render_web_bg.wasm",
    ];

    #[test]
    fn the_tag_must_name_the_version() {
        let root = folder("tag");
        workspace(&root, "0.3.1");
        let changelog = root.join("CHANGELOG.md");
        std::fs::write(&changelog, "# Changelog\n\n## [0.3.1] - 2026-12-20\n").unwrap();
        assert_eq!(check_tag(&root, "v0.3.1"), Ok(()));
        assert!(
            check_tag(&root, "v0.3.2")
                .unwrap_err()
                .contains("isn't v0.3.1")
        );
        assert!(check_tag(&root, "0.3.1").is_err());

        // The CHANGELOG must date it too.
        std::fs::write(&changelog, "# Changelog\n\n## [Unreleased]\n").unwrap();
        assert!(
            check_tag(&root, "v0.3.1")
                .unwrap_err()
                .contains("no section for 0.3.1")
        );
        std::fs::remove_file(&changelog).unwrap();
        assert!(
            check_tag(&root, "v0.3.1")
                .unwrap_err()
                .contains("CHANGELOG.md")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_changelog_must_date_the_version() {
        let changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.3.1] - 2026-12-19\n\n### Added\n";
        assert_eq!(changelog_dates(changelog, "0.3.1"), Ok(()));
        for (changelog, version) in [
            (changelog, "0.3.0"),
            ("## [Unreleased]\n", "0.3.1"),
            ("## [0.3.1]\n", "0.3.1"),
            ("## [0.3.1] - soon\n", "0.3.1"),
            ("## [0.3.1] - 2026-12-1\n", "0.3.1"),
            ("## [0.3.1] - 2026/12/19\n", "0.3.1"),
            ("### [0.3.1] - 2026-12-19\n", "0.3.1"),
            ("## [0.3.10] - 2026-12-19\n", "0.3.1"),
        ] {
            assert!(
                changelog_dates(changelog, version)
                    .unwrap_err()
                    .contains("no section for"),
                "{changelog:?}"
            );
        }
    }

    #[test]
    fn the_tarball_is_named_as_npm_names_it() {
        assert_eq!(tarball_name("0.1.0"), "tetera2-render-0.1.0.tgz");
    }

    #[test]
    fn a_tarball_of_the_build_passes() {
        let root = folder("complete");
        workspace(&root, "0.3.1");
        tarball_of(&root, &BUILD);
        assert_eq!(check_contents(&root), Ok(()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_tarball_without_the_wasm_is_refused() {
        let root = folder("missing");
        workspace(&root, "0.3.1");
        let without: Vec<&str> = BUILD
            .into_iter()
            .filter(|f| !f.ends_with(".wasm"))
            .collect();
        tarball_of(&root, &without);
        let why = check_contents(&root).unwrap_err();
        assert!(
            why.contains("lacks package/dist/wasm/tetera2_render_web_bg.wasm"),
            "{why}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_tarball_with_the_sources_is_refused() {
        let root = folder("extra");
        workspace(&root, "0.3.1");
        let mut with = BUILD.to_vec();
        with.push("src/index.ts");
        tarball_of(&root, &with);
        let why = check_contents(&root).unwrap_err();
        assert!(why.contains("package/src/index.ts"), "{why}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
