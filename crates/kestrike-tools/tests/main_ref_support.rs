//! The ref names and the entries of the files ref store that the default-base cases of `red-green`
//! and `mutants-diff` put into a fixture repository. Both fixtures make their repository with the
//! files ref store, where a loose ref is the file `<git directory>/<ref name>`.
#![cfg(target_os = "linux")]

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// The remote-tracking ref whose commit the default base is the head's merge base with.
pub const MAIN: &str = "refs/remotes/origin/main";

/// Refs of a clone without [`MAIN`], in this order: two that answer the short name `origin/main`,
/// five that answer Git's revision lookup of the full name, and one below the full name.
pub const LOOKALIKES: [&str; 8] = [
    "refs/heads/origin/main",
    "refs/tags/origin/main",
    "refs/heads/refs/remotes/origin/main",
    "refs/tags/refs/remotes/origin/main",
    "refs/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main",
    "refs/remotes/refs/remotes/origin/main/HEAD",
    "refs/remotes/origin/main/child",
];

/// The branch and the tag that carry the full name of [`MAIN`].
pub const CARRIERS: [&str; 2] = [LOOKALIKES[2], LOOKALIKES[3]];

/// `other_width` returns a full object ID of the other Git hash width: 64 digits for an ID of 40, and
/// 40 digits otherwise. Git reads an ID of the other width as a name.
pub fn other_width(id: &str) -> String {
    "a".repeat(if id.len() == 40 { 64 } else { 40 })
}

/// `git for-each-ref` lists the refs under `refs/`, so `HEAD` is outside this listing. `%(symref)`
/// expands to the target ref name for a symbolic ref and to an empty string for a direct ref.
pub const REFS: [&str; 2] = [
    "for-each-ref",
    "--format=%(refname) %(objectname) %(symref)",
];

/// `link_main` stores [`MAIN`] in `git_dir` as a symbolic link whose target text is `target`, the form
/// in which Git stores a symbolic ref under `core.preferSymlinkRefs`. Git reads the link's text as the
/// name of the ref that [`MAIN`] points to.
pub fn link_main(git_dir: &Path, target: &str) {
    let link = git_dir.join(MAIN);
    fs::create_dir_all(link.parent().expect("a ref file has a directory"))
        .expect("the directory is made");
    std::os::unix::fs::symlink(target, &link).expect("the link is made");
    let stored = fs::symlink_metadata(&link).expect("the ref is stored");
    assert!(stored.file_type().is_symlink());
}

/// `tag_fifo` makes a FIFO at the loose path of the tag named `id` in `git_dir`. `git init` creates
/// `refs/tags` for the files ref store, and `tag_fifo` panics if that directory is missing. A
/// blocking read-only open of the FIFO waits for a writer.
pub fn tag_fifo(git_dir: &Path, id: &str) {
    let path = git_dir.join("refs/tags").join(id);
    let name = CString::new(path.as_os_str().as_bytes()).expect("no NUL in the path");
    // SAFETY: `mkfifo` reads the NUL-terminated `name`, which outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}
