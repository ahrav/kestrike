use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use crate::building::{assignments, refused};

/// Each case gets a fresh directory by exclusive create under the system's temporary directory.
/// `Scratch` attempts to remove the directory and its contents on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let base = std::env::temp_dir();
        for attempt in 0..100u32 {
            let path = base.join(format!("check-{case}-{}-{attempt}", std::process::id()));
            if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Self(path);
            }
        }
        panic!(
            "no scratch directory could be made under {}",
            base.display()
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn recipe_in(scratch: &Scratch, block: &str) -> &'static Path {
    let text = format!("{}\n\n```bash\n{block}\n```\n", crate::recipe::SECTION);
    fs::write(scratch.0.join("recipe.md"), text).expect("the recipe is written");
    Path::new("recipe.md")
}

#[test]
fn a_recipe_with_no_measure_line_or_two_is_refused_by_its_name() {
    let line = "TICK=shipped cargo test -p kestrike --lib --release --no-run";
    for (block, count) in [("cargo build", 0), (&*format!("{line}\n{line}"), 2)] {
        let scratch = Scratch::new("lines");
        let recipe = recipe_in(&scratch, block);
        let refusal = assignments(&scratch.0, recipe).expect_err("the recipe is refused");
        assert!(refusal.starts_with("recipe.md: "), "{refusal}");
        assert!(
            refusal.contains(&format!("holds {count} measure build lines")),
            "{refusal}"
        );
    }
}

#[test]
fn an_absent_recipe_is_refused_by_its_name() {
    let scratch = Scratch::new("absent");
    let refusal = assignments(&scratch.0, Path::new("absent.md")).expect_err("refused");
    assert!(
        refusal.starts_with("absent.md: cannot be read"),
        "{refusal}"
    );
}

#[test]
fn the_block_s_refused_names_are_refused_and_the_dev_profile_values_pass() {
    for name in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
        "CARGO_PROFILE_RELEASE_DEBUG",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
        "CARGO_INCREMENTAL",
        "CARGO_BUILD_INCREMENTAL",
        "CARGO_BUILD_TARGET",
    ] {
        assert!(refused(name), "{name}");
    }
    for name in [
        "CARGO_PROFILE_DEV_OPT_LEVEL",
        "CARGO_PROFILE_DEV_DEBUG",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "CARGO_TARGET_DIR",
    ] {
        assert!(!refused(name), "{name}");
    }
}
