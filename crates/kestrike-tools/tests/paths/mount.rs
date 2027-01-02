#![cfg(target_os = "linux")]
//! The checked scratch helper leaves a tree that holds a mount point. Each case binds an outside
//! directory with one file below a scratch of the helper and holds that the file's bytes stand,
//! and the scratch's tree with them: behind the value's drop, behind `removed`, behind a drop at
//! an unwinding, and behind the drop of a value whose directory encloses a row's directory that
//! holds the mount. A recursive removal that enters the mount unlinks the outside file before
//! its removal of the mount point fails, so the file's bytes are what each case reads first.
//!
//! A case that mounts needs a mount namespace of its own. Each case starts the test executable
//! again for itself alone through `unshare --user --map-root-user --mount`, with [`ROOM`] naming
//! a directory the first process made under the scratch root, and the started process runs the
//! body in that room ([`leg`]). The outside directory stands in the room too, so a helper that
//! removes through the mount unlinks a file of the case's own. The mounts end with the started
//! process, and the first process then removes the room. On a host where `unshare` makes no such
//! namespace a case says `not run` through `rust_lane::unrun`, which fails it where
//! `KESTRIKE_REQUIRE_BODY` is set; a body that ran prints `body ran` and the case's name. The
//! workspace lane's held suite takes the `not run` path. The library's cases of the helper's
//! `removed_under` hold the rule on every host, over a mount table handed in as bytes.

use std::ffi::{CString, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::paths::tests::{Scratch, private_dir};
use crate::rust_lane::unrun;
use crate::scratch_support::scratch_root;

/// The variable that names, to a process started for one case's body, the room its first process
/// made for it. A process that holds it runs the body of the one case its words select.
const ROOM: &str = "KESTRIKE_PATHS_MOUNT_ROOM";

/// The words by which `unshare` gives a program a user namespace that maps this user to its
/// root, and a mount namespace of its own.
const UNSHARED: [&str; 3] = ["--user", "--map-root-user", "--mount"];

/// The bytes of the outside file.
const KEPT: &[u8] = b"kept behind the mount\n";

/// In a process that [`ROOM`] marks, `leg` returns the room, and the case `id` runs its body
/// there. In any other process it returns `None`, behind one of two ends. Where `unshare` makes
/// no user and mount namespace, it says so through [`unrun`] with the refusal's words. Where it
/// makes one, `leg` makes a room under the scratch root, starts the test executable for `id`
/// alone in such a namespace with [`ROOM`] naming the room, requires that the started process
/// passed and printed the line of a body that ran, and prints that line itself.
///
/// # Panics
///
/// `leg` panics where [`unrun`] does, where `unshare` or the room cannot be started or made, and
/// where the started process failed or printed no `body ran` line for `id`, with its status and
/// both of its streams.
fn leg(id: &str) -> Option<PathBuf> {
    if let Some(room) = std::env::var_os(ROOM) {
        return Some(PathBuf::from(room));
    }
    let probe = Command::new("unshare")
        .args(UNSHARED)
        .arg("true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output();
    if !probe.as_ref().is_ok_and(|probe| probe.status.success()) {
        let refusal = match &probe {
            Ok(probe) => String::from_utf8_lossy(&probe.stderr).trim().to_owned(),
            Err(error) => error.to_string(),
        };
        unrun(&format!(
            "`unshare {}` makes no namespace on this host: {refusal}",
            UNSHARED.join(" ")
        ));
        return None;
    }
    let room = Scratch::within(scratch_root(), "paths-mount");
    let output = Command::new("unshare")
        .args(UNSHARED)
        .arg(std::env::current_exe().expect("the test executable has a path"))
        .args(["--exact", id, "--nocapture", "--test-threads=1"])
        .env(ROOM, &room.0)
        .stdin(Stdio::null())
        .output()
        .expect("premise: `unshare` starts");
    let ran = format!("body ran {id}");
    assert!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains(&ran),
        "{output:?}"
    );
    println!("{ran}");
    None
}

/// `bound` bind-mounts the directory `source` over the directory `target`.
fn bound(source: &Path, target: &Path) {
    let name = |path: &Path| CString::new(path.as_os_str().as_bytes()).expect("a path");
    let (from, onto) = (name(source), name(target));
    // SAFETY: `mount` reads the two NUL-terminated paths, which outlive the call, and takes a
    // null type and null data for a bind mount.
    let mounted = unsafe {
        libc::mount(
            from.as_ptr(),
            onto.as_ptr(),
            std::ptr::null(),
            libc::MS_BIND,
            std::ptr::null(),
        )
    };
    assert_eq!(
        mounted,
        0,
        "premise: {} is mounted over {}: {}",
        source.display(),
        target.display(),
        io::Error::last_os_error()
    );
}

/// `bound_below` makes the outside directory `outside` in `room` with its one file, gives the
/// directory of `scratch` a file `own` and a directory `bound`, and binds the outside directory
/// over `bound`. It returns the outside file's path in `room`, which leads through no mount.
fn bound_below(room: &Path, scratch: &Scratch) -> PathBuf {
    let outside = room.join("outside");
    private_dir(&outside).expect("the outside directory is made");
    fs::write(outside.join("kept"), KEPT).expect("the outside file is written");
    fs::write(scratch.0.join("own"), b"").expect("the scratch's own file is written");
    let point = scratch.0.join("bound");
    private_dir(&point).expect("the mount point is made");
    bound(&outside, &point);
    outside.join("kept")
}

/// `left` holds what a refused removal leaves: the outside file `kept` with its bytes, read by
/// its own path, and the scratch's directory `tree` with its own file and the mount point.
fn left(kept: &Path, tree: &Path) {
    assert_eq!(
        fs::read(kept).ok().as_deref(),
        Some(KEPT),
        "the removal unlinked the outside file {}",
        kept.display()
    );
    let listing = fs::read_dir(tree).expect("the scratch's directory stands");
    let mut names: Vec<OsString> = listing
        .map(|entry| entry.expect("an entry reads").file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["bound", "own"], "{}", tree.display());
}

/// A value dropped while an outside directory is bound below its directory unlinks nothing: the
/// outside file keeps its bytes and the scratch's tree stands. A drop that removes the tree by
/// name enters the mount and unlinks the outside file.
#[test]
fn a_drop_leaves_a_tree_that_holds_a_bind_mount_and_the_outside_file_behind_it() {
    const ID: &str =
        "paths::mount::a_drop_leaves_a_tree_that_holds_a_bind_mount_and_the_outside_file_behind_it";
    let Some(room) = leg(ID) else {
        return;
    };
    let scratch = Scratch::within(&room, "drop");
    let kept = bound_below(&room, &scratch);
    let tree = scratch.0.clone();
    drop(scratch);
    left(&kept, &tree);
    println!("body ran {ID}");
}

/// `removed` refuses a tree below which an outside directory is bound: it unlinks nothing, so the
/// outside file keeps its bytes and the tree stands, and its error names the mount point. A
/// removal by name returns an error too, the one of the mount point's own removal, behind the
/// unlinking of the outside file, so the case reads the file ahead of the error.
#[test]
fn a_removal_refuses_a_tree_that_holds_a_bind_mount_and_names_the_mount_point() {
    const ID: &str =
        "paths::mount::a_removal_refuses_a_tree_that_holds_a_bind_mount_and_names_the_mount_point";
    let Some(room) = leg(ID) else {
        return;
    };
    let scratch = Scratch::within(&room, "removed");
    let kept = bound_below(&room, &scratch);
    let tree = scratch.0.clone();
    let refused = scratch.removed();
    left(&kept, &tree);
    let refused = refused.expect_err("a tree that holds a mount point is removed");
    let named = format!("the mount point {};", tree.join("bound").display());
    assert!(refused.to_string().contains(&named), "{refused}");
    println!("body ran {ID}");
}

/// A value that a panic unwinds past while an outside directory is bound below its directory
/// unlinks nothing: a case that fails ahead of its unmount keeps the outside file.
#[test]
fn a_drop_at_an_unwinding_leaves_a_tree_that_holds_a_bind_mount() {
    const ID: &str = "paths::mount::a_drop_at_an_unwinding_leaves_a_tree_that_holds_a_bind_mount";
    let Some(room) = leg(ID) else {
        return;
    };
    let scratch = Scratch::within(&room, "unwinding");
    let kept = bound_below(&room, &scratch);
    let tree = scratch.0.clone();
    let unwound = std::panic::catch_unwind(move || {
        let _held = scratch;
        panic!("the case fails with its mount in place");
    });
    assert!(unwound.is_err(), "the panic is caught");
    left(&kept, &tree);
    println!("body ran {ID}");
}

/// A suite's value whose directory holds a row's directory leaves its tree while a mount stands
/// below the row's: the row's value gave its path up through `disowned`, as a case does whose
/// unmount failed, and removes nothing, and the suite's drop then unlinks nothing either. A
/// suite's drop that removes its tree by name enters the row's mount and unlinks the outside
/// file.
#[test]
fn an_enclosing_value_s_drop_leaves_a_tree_whose_disowned_row_holds_a_bind_mount() {
    const ID: &str = "paths::mount::an_enclosing_value_s_drop_leaves_a_tree_whose_disowned_row_holds_a_bind_mount";
    let Some(room) = leg(ID) else {
        return;
    };
    let suite = Scratch::within(&room, "suite");
    let mut row = Scratch::within(&suite.0, "row");
    let kept = bound_below(&room, &row);
    let tree = row.disowned().expect("the row's value holds its path");
    drop(row);
    drop(suite);
    left(&kept, &tree);
    println!("body ran {ID}");
}
