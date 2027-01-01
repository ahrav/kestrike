//! The `tools` test executable's build of the checked scratch helper refuses a parent below a
//! directory that group or others can write with no sticky bit. The helper's text is one for both
//! builds, and the library's unit tests hold its rules, among them the refusal of the temporary
//! directory by `new`, which they read from a child process. The first case holds what this build
//! adds to the text: the `SHARED` that the includer supplies, by which the lineage check knows
//! such a directory, for each of its two bits. The second holds the helper's placement in this
//! build by the text of its files: the one module that includes the helper's text holds no case
//! and no other module, so the entry that checks no lineage ends there.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::paths::tests::{Scratch, private_dir};
use crate::scratch_support::scratch_root;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

/// A private directory inside a directory that group, others or both can write is refused as a
/// parent by the sentence that names both, ahead of any `mkdir`: the private directory stays empty
/// and keeps the modification time the row gave it, which an entry made and removed there would
/// move. Where the open directory is sticky, the lineage check passes the private directory
/// inside it on Linux, where the two read one mount id, and refuses it elsewhere, where the helper
/// reads none. The case makes its directories under the scratch root, whose lineage the check
/// passes, so the open directory is the first member from the root that it refuses. It makes them
/// by the helper's `private_dir`, which sets the mode behind the `mkdir`, so a umask that clears
/// an owner bit does not fail the making of the inner directory ahead of the refusal. The case
/// ends by handing its scratch to the helper's `removed`, which returns the removal's error: this
/// build's own case of the helper calls that entry on every host. The call stays for what the
/// build would lose without it: the start recorder's case, the entry's other caller here, is
/// compiled on Linux alone, so on another host the entry would be dead code in this build.
#[test]
fn a_parent_below_a_directory_that_group_or_others_can_write_is_refused_before_mkdir() {
    let scratch = Scratch::within(scratch_root(), "paths-refusal");
    let open = scratch.0.join("open");
    let inner = open.join("inner");
    for path in [&open, &inner] {
        private_dir(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
    let listing =
        fs::File::open(&inner).unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
    let sentence = format!(
        "the scratch parent {} lies in {}, which another account owns or which group or others \
         can write without the sticky bit; use a private directory, one that you own and only you \
         can write",
        inner.display(),
        open.display()
    );
    for mode in [0o777, 0o770, 0o702] {
        listing
            .set_modified(UNIX_EPOCH)
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
        set_mode(&open, mode);
        let refused = std::panic::catch_unwind(|| Scratch::within(&inner, "paths-refusal-inner"));
        set_mode(&open, 0o700);
        let panic = refused
            .err()
            .unwrap_or_else(|| panic!("{mode:o}: the making in {} went through", inner.display()));
        assert_eq!(panic.downcast_ref::<String>(), Some(&sentence), "{mode:o}");
        let entries = fs::read_dir(&inner)
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()))
            .count();
        assert_eq!(entries, 0, "{mode:o}: the refused parent holds an entry");
        let modified = listing
            .metadata()
            .and_then(|status| status.modified())
            .unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
        assert_eq!(
            modified, UNIX_EPOCH,
            "{mode:o}: an entry was made and removed"
        );
    }
    set_mode(&open, 0o1777);
    let passed = std::panic::catch_unwind(|| Scratch::within(&inner, "paths-refusal-inner"));
    set_mode(&open, 0o700);
    assert_eq!(
        passed.is_ok(),
        cfg!(target_os = "linux"),
        "1777: the lineage check passes {inner:?} where it reads one mount id for the two"
    );
    drop(passed);
    drop(listing);
    let root = scratch.0.clone();
    if let Err(error) = scratch.removed() {
        panic!("{} is not removed: {error}", root.display());
    }
}

/// The placement that keeps `Scratch::unchecked`, the entry that checks no lineage, from every
/// case of this executable, held by the text of three files. `helper.rs` is the one module that
/// includes `scratch.rs`, and it holds no case, no function and no other module; `mod.rs` names
/// `scratch.rs` in no line of code, so it includes the text by no `#[path]` of its own; and the
/// text declares `unchecked` once, as `pub(super)`, which so ends at `helper`. The case reads
/// text and compiles no call: what the placement buys is the compiler's privacy error for a case
/// that names the entry.
#[test]
fn the_unchecked_entry_ends_at_a_module_that_includes_the_text_and_holds_no_case() {
    let count = |text: &str, word: &str| {
        let code = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"));
        code.filter(|line| line.contains(word)).count()
    };
    let helper = include_str!("helper.rs");
    assert_eq!(count(helper, "#[path = \"scratch.rs\"]"), 1);
    assert_eq!(count(helper, "mod "), 1, "a second module");
    assert_eq!(count(helper, "#[test]") + count(helper, "fn "), 0);
    let module = include_str!("mod.rs");
    assert_eq!(count(module, "#[path") + count(module, "scratch.rs"), 0);
    let text = include_str!("scratch.rs");
    assert_eq!(count(text, "pub(super) fn unchecked("), 1);
    assert_eq!(count(text, "fn unchecked("), 1, "a second declaration");
}
