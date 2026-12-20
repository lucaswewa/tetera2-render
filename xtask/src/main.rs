//! tetera2-render's workspace tasks, run as `cargo xtask <command>` from anywhere in the
//! repository.

mod ci;
mod exec;
mod fetch;
mod gate;
mod goldens;
mod package;
mod page;
mod release;
mod steps;
mod sums;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "\
cargo xtask <command>

  gate [--e2e]            every check on the working tree, stopping at the first failure:
                          before each commit; --e2e adds Playwright's specs of the page
  ci [<commit>]           CI on this machine: every check and the page's specs, on a fresh
                          clone of the commit (HEAD by default) after `npm ci`, a log a step
                          and a summary for the pull request in target/ci/runs/
  package                 the package, into pkg/dist/: the wasm, wasm-bindgen's module for
                          it, the glue and their .d.ts. `npm run build` in pkg/ runs it
  page [--core]           the package, built, then the repository's page, served on a port of
                          its own and opened in the browser, until Ctrl+C; --core serves it
                          from the pinned core, which the page then follows
  e2e                     Playwright's specs of the page, in Edge, against the package's last
                          build and the pinned core
  fetch                   the pinned core's server (pins.toml), downloaded into target/xtask/
                          and checked, unless it already is
  goldens                 the golden images, drawn again on WARP and written over the
                          committed ones, for a change to the renderer's output on purpose
  release <tag>           a release on this machine: on a fresh clone of the tag, every
                          check, then the package's tarball and SHA256SUMS, into dist/<tag>/,
                          for the owner to publish
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = root();
    let result = match args.as_slice() {
        ["gate"] => gate::run(&root, false),
        ["gate", "--e2e"] => gate::run(&root, true),
        ["ci"] => ci::run(&root, None),
        // The commit's own xtask, run by `ci` in its clone.
        ["ci", "--in-clone", out] => ci::in_clone(&root, Path::new(out)),
        ["ci", commit] if !commit.starts_with('-') => ci::run(&root, Some(commit)),
        ["package"] => package::build(&root),
        ["page"] => page::open(&root),
        ["page", "--core"] => page::open_on_core(&root),
        ["e2e"] => page::e2e(&root),
        ["fetch"] => fetch::run(&root),
        ["goldens"] => goldens::write(&root),
        // The tag's own xtask, run by `release` in its clone.
        ["release", "--in-clone", out, tag] => release::in_clone(&root, Path::new(out), tag),
        ["release", tag] if !tag.starts_with('-') => release::run(&root, tag),
        [] | ["help"] | ["--help"] | ["-h"] => {
            print!("{USAGE}");
            Ok(())
        }
        _ => Err(format!("unknown command: {}\n\n{USAGE}", args.join(" "))),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("xtask: {why}");
            ExitCode::FAILURE
        }
    }
}

/// The repository's root: the folder above this crate's.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits in the repository's root")
        .to_owned()
}
