//! The stored plants against the files they name: each `plant.patch` of the store applies to the
//! checkout's files, and a patch whose context a change rewrote is refused beside ones that apply.
//!
//! A plant run reruns a plant's proof only on a patch that applies and settles any other as
//! `does not apply`. A change that rewrites a line a stored patch names as context leaves that proof
//! unrun on its fault until the patch is made anew.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::environ::{Environ, remove};
use kestrike_tools::git::REPOSITORY_VARIABLES;
use kestrike_tools::plants::{STORE, git};

use super::repository::Repository;

/// `refused` returns the plants of the store under `top` whose patch Git refuses on the files there,
/// each with Git's first error line, and the count of patches read. The check is the plant run's Git
/// call with its fixed options, without `--index`, so the checkout's files are read and its index is
/// not. It runs in `env`, and a configured whitespace rule changes no verdict.
fn refused(top: &Path, env: &Environ) -> (BTreeMap<String, String>, usize) {
    let mut patches: Vec<PathBuf> = fs::read_dir(top.join(STORE))
        .expect("the store is a directory")
        .map(|entry| entry.expect("an entry of the store").path())
        .map(|plant| plant.join("plant.patch"))
        .filter(|patch| patch.is_file())
        .collect();
    patches.sort();
    let mut refused = BTreeMap::new();
    for patch in &patches {
        let args = [
            OsStr::new("apply"),
            OsStr::new("--check"),
            patch.as_os_str(),
        ];
        let checked = git::text(env, top, &args).expect("Git checks the patch");
        if checked.code != 0 {
            let plant = patch.parent().and_then(Path::file_name);
            let plant = plant.expect("a patch stands in its plant's directory");
            let reason = checked.stderr.trim().lines().next().map_or_else(
                || format!("`git apply --check` exited {}", checked.code),
                str::to_owned,
            );
            refused.insert(plant.to_string_lossy().into_owned(), reason);
        }
    }
    (refused, patches.len())
}

/// Every stored patch applies to the checkout's files. The environment is this process's without the
/// variables that point Git at another repository, which a plant run rejects.
#[test]
fn each_stored_plant_applies_to_the_checkout_s_files() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut env: Environ = std::env::vars_os().collect();
    for name in REPOSITORY_VARIABLES {
        remove(&mut env, name);
    }
    let (refused, read) = refused(&top, &env);
    assert!(
        read > 0,
        "{STORE} holds no plant.patch, so this case read no plant"
    );
    assert_eq!(
        refused,
        BTreeMap::new(),
        "a stored plant.patch does not apply to the checkout's files, so a plant run reruns no proof on \
         it; make the patch anew from the planted file as it stands (docs/agents/simulation.md, 'Score \
         the planted defects')"
    );
}

/// The fixture's two plants apply. A third applies to a file of four lines, and a fourth, which names
/// another first line of context for the same file, is refused by that line.
#[test]
fn a_patch_whose_context_a_change_rewrote_is_refused_beside_ones_that_apply() {
    let repository = Repository::new();
    repository.write("standby.rs", "successor\nwrite\nrecheck\nwitness\n");
    for (plant, context) in [("applies", "successor"), ("rewritten", "clone")] {
        repository.write(
            &format!("{STORE}/{plant}/plant.patch"),
            format!(
                "--- a/standby.rs\n+++ b/standby.rs\n@@ -1,4 +1,3 @@\n {context}\n write\n-recheck\n \
                 witness\n"
            ),
        );
    }
    let rewritten = "error: patch failed: standby.rs:1".to_owned();
    assert_eq!(
        refused(&repository.top, &repository.env()),
        (BTreeMap::from([("rewritten".to_owned(), rewritten)]), 4)
    );
}
