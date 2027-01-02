//! Tests cover both `native/` generators: their recorded script results in
//! `src/generator_rows/`, layout-table rules, pattern matching, text reading, both tables of the
//! committed outputs, and both programs compiled as `regenerate.sh` compiles them.
//!
//! A row's `limit` file holds the read bound `row_problems` passes to `run_within` in place of
//! `LIMIT`, and a row's `env` file holds the environment of a compiled program's run.
//!
//! The module also holds `scratch`, the helper from which the `Tree` fixture of `select_tests`
//! and the cases that call it take their directory, the `judgment` of the resolved `OUT_DIR`
//! lineage ahead of that directory, and the cases on both.

use std::boxed::Box;
use std::ffi::{OsStr, OsString, c_int};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::{String, ToString};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::vec::Vec;
use std::{format, fs, io, vec};

use crate::macro_closure::{LIMIT, Pattern, decoded, is_space, read_text, shown};
use crate::{layout_generator, macro_closure};

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// The line ahead of the refusal where [`judged_output`] refuses. [`scratch`] and [`fresh`] refuse
/// with the refusal alone, so the text of a failure tells which of them refused.
const LOOK_REFUSED: &str = "stage: `judged_output` refused";

/// `judged_output` is the resolved output directory of the build, from which a case reads what the
/// build made and below which it writes where it takes no directory of [`scratch`] or [`fresh`].
/// It is one call of [`looked`] with the process's cell and `OUT_DIR`.
pub(crate) fn judged_output() -> &'static Path {
    static FIRST: OnceLock<PathBuf> = OnceLock::new();
    looked(&FIRST, Path::new(env!("OUT_DIR")))
}

/// `looked` passes `root` to [`judgment`] at each call, so no caller rests on the answer of an
/// earlier one, and returns the resolved root. The first root that passes stays in `first`.
///
/// # Panics
///
/// `looked` panics with the line [`LOOK_REFUSED`] and the refusal where [`judgment`] refuses, and
/// with both paths where `root` resolves to another path than the one in `first`: a case would
/// then read the build's objects from another directory than the one that it looked at first.
fn looked<'f>(first: &'f OnceLock<PathBuf>, root: &Path) -> &'f Path {
    let now = judgment(root).unwrap_or_else(|refusal| panic!("{LOOK_REFUSED}\n{refusal}"));
    let first = first.get_or_init(|| now.clone());
    assert!(
        *first == now,
        "the output directory {} resolved to {} at the first look and resolves to {} now",
        root.display(),
        first.display(),
        now.display()
    );
    first
}

/// `fresh` is a new directory for `case` as [`scratch`] makes one, behind a judgment of this call
/// alone. The cases whose output had a fixed name below `OUT_DIR` take it: a call of [`scratch`]
/// there would settle that helper's one judgment ahead of the cases that are refused by it.
pub(crate) fn fresh(case: &str) -> PathBuf {
    scratch_under(&OnceLock::new(), Path::new(env!("OUT_DIR")), case)
}

/// `scratch` requests mode 0700 for a new directory for `case` in the resolved `OUT_DIR` and
/// returns it: it is one call of [`scratch_under`] with the process's cell and `OUT_DIR`. The
/// process's first call passes `OUT_DIR` to [`judgment`] and the cell keeps the result, and every
/// call panics with a refusal that result holds, so no case takes a directory from this helper
/// below a root that the rule refuses. A case that writes below `OUT_DIR` with no call of this
/// helper, of [`fresh`] or of [`judged_output`] stands under no judgment. This helper judges the
/// output directory once a process: a directory whose owner or mode changes while the process runs
/// is not judged again by it. `case` is one fragment of a file's name: [`made`] refuses one that
/// holds `/`.
///
/// A case of this crate that takes a tree or a scratch directory therefore runs only where every
/// directory from `/` to the resolved output directory belongs to the run's user or to root and
/// is writable by neither its group nor others, sticky or not. Cargo makes the directories from
/// the target directory down to the output directory under the build's umask, and this helper
/// changes no mode, so the build must run under a umask that clears 022. A directory above the
/// target directory is cleared by the host, by the hand step that `docs/agents/ci.md` gives for
/// the lanes' cache directories, and not by this helper.
pub(crate) fn scratch(case: &str) -> PathBuf {
    static JUDGED: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    scratch_under(&JUDGED, Path::new(env!("OUT_DIR")), case)
}

/// `scratch_under` is the helper on the cell `judged` and the root `root`. The first call on a
/// cell passes `root` to [`judgment`] and the cell keeps the result, a refusal as well as a
/// resolved root. Every call hands [`made`] what the cell holds, so a later call on the same cell
/// reads no root again. A case passes a cell of its own with a stand-in lineage.
fn scratch_under(judged: &OnceLock<Result<PathBuf, String>>, root: &Path, case: &str) -> PathBuf {
    made(judged.get_or_init(|| judgment(root)), case)
}

/// `made` requests mode 0700 for a new directory `generators-{case}-{pid}-{count}` in the root
/// that `judged` holds, and retries with a fresh count on `AlreadyExists`. `case` is one fragment
/// of a file's name.
///
/// # Panics
///
/// `made` panics, ahead of any directory, with the refusal that `judged` holds and then where
/// `case` holds `/`: the lookup of the directory would then pass through a directory below the
/// root that no judgment read, so the directory can lie elsewhere than in the root. It also
/// panics where the directory cannot be made.
fn made(judged: &Result<PathBuf, String>, case: &str) -> PathBuf {
    static MADE: AtomicU32 = AtomicU32::new(0);
    let root = match judged {
        Ok(root) => root,
        Err(refusal) => panic!("{refusal}"),
    };
    assert!(
        !case.contains('/'),
        "the scratch label {case:?} holds '/', so its directory would not lie in {} itself; pass \
         one fragment of a file's name",
        root.display()
    );
    loop {
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("generators-{case}-{}-{count}", std::process::id());
        let dir = root.join(name);
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return dir,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot make {}: {error}", dir.display()),
        }
    }
}

/// A label that holds `/` makes the lookup of its directory pass through a directory below the
/// root that no judgment read. With the directory `generators-over` standing in a private root,
/// the helper refuses the labels `over/under` and `over/`, each by the label's own text, and
/// makes nothing in that directory, so no missing parent explains the refusal: its modification
/// time, set in the past ahead of the calls, stands, which a directory made there and removed
/// again would move.
#[test]
fn a_scratch_label_that_holds_a_separator_is_refused_with_nothing_made() {
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let root = scratch("label");
    let over = root.join("generators-over");
    fs::create_dir(&over).unwrap();
    let opened = fs::File::open(&over).unwrap();
    opened.set_modified(past).unwrap();
    for label in ["over/under", "over/"] {
        let taken = std::panic::catch_unwind(|| scratch_under(&OnceLock::new(), &root, label));
        let Err(refusal) = taken else {
            panic!("the helper made a directory for the label {label}: {taken:?}");
        };
        assert_eq!(
            refusal.downcast_ref::<String>(),
            Some(&format!(
                "the scratch label {label:?} holds '/', so its directory would not lie in {} \
                 itself; pass one fragment of a file's name",
                root.display()
            ))
        );
        assert_eq!(
            fs::read_dir(&over).unwrap().count(),
            0,
            "the directory of the label {label} holds an entry"
        );
        assert_eq!(
            opened.metadata().unwrap().modified().unwrap(),
            past,
            "a directory was made for the label {label} and removed"
        );
    }
    fs::remove_dir_all(&root).unwrap();
}

/// `shared` holds for a directory of owner `owner` and mode `mode` that [`judgment`] refuses in a
/// process of real user `user`: one that neither `user` nor root owns, whose owner reads as
/// `overflow`, or whose mode gives its group or others write access. It reads no sticky bit.
/// `overflow` is the id as which the kernel reports an owner with no mapping, where one was read.
fn shared(owner: u32, mode: u32, user: u32, overflow: Option<u32>) -> bool {
    ![user, 0].contains(&owner) || overflow == Some(owner) || mode & 0o022 != 0
}

/// `overflow_id` reads the id as which the kernel reports an owner with no mapping in the
/// process's user namespace: one decimal number with no sign and no leading zero, at most the
/// largest id, and one line feed. It is `None` where `/proc/sys/kernel/overflowuid` cannot be read
/// or holds another text.
fn overflow_id() -> Option<u32> {
    let text = fs::read_to_string("/proc/sys/kernel/overflowuid").ok()?;
    let id: u32 = text.strip_suffix('\n')?.parse().ok()?;
    (id < u32::MAX && text == format!("{id}\n")).then_some(id)
}

/// `judgment` resolves `root` with every link followed and judges each directory of the resolved
/// path from `/` down to the root itself, each ahead of the one below it: it refuses the first
/// for which [`shared`] holds under the process's real user id. Behind the walk it resolves the
/// resolved root again and refuses a root that now resolves elsewhere. It returns the resolved
/// root.
///
/// The owner of a refused directory, and a writer of one whose sticky bit is clear, can rename a
/// case's directory and put a program of its own at the path of a stand-in, which a case then
/// runs ahead of the host's on `PATH`. In a sticky directory of this user or of root a writer
/// renames its own entries alone; the walk reads the write bits alone and refuses that directory
/// too.
///
/// `judgment` of `crates/kestrike-tools/tests/scratch_support.rs` holds the same rule for the
/// cases of the tools crate, which read each directory through that crate's library. This crate
/// has no dependency, so the rule stands here in the standard library's calls and one declared
/// `getuid`, with the same three limits:
///
/// - This user is the real user id, and the walk compares each owner with it and with 0. A
///   process makes its directories as its file system user id, which is its effective user id
///   unless the process set another, so the walk refuses a lineage of them where that id is
///   neither the real user id nor 0.
/// - An owner id is read as this process sees it. A mount with mapped ids, or one that another
///   host serves, can report this user's id or root's over a directory of another account, and
///   the id 0 is the root of the process's user namespace, which need not be the host's. An owner
///   with no mapping in that namespace reads as the kernel's overflow id, and the walk refuses
///   each owner that reads as it, the user's own and root's among them; where [`overflow_id`]
///   reads none, as on a host with no `/proc`, it refuses none for it.
/// - The mode bits are read, and no access control list. A POSIX access list on Linux shows its
///   mask in the group bits, which the walk reads. A list kept in another model passes where the
///   mode bits pass: an allow entry on macOS, and a list that an NFSv4 server keeps.
///
/// # Errors
///
/// The text of a refusal opens with `another user owns or can write`, holds the `Debug` form of a
/// list of the one refused directory and ends with what cures it for this crate, a target
/// directory of the reader's own and a build umask that clears 022: [`scratch`] changes no mode,
/// so a directory that Cargo makes under a umask of 002 is refused in any target directory. That
/// holds where the umask governs the directory's mode: a default access list of its parent sets
/// the group's bits in the umask's place, and a refusal behind a fresh build names the directory
/// whose mode and whose parent's list to read. The other texts name a root that does not
/// resolve, a directory whose status cannot be read, a resolved root that is gone behind the
/// walk, by its resolved path, and a resolved root that resolves to
/// another path behind the walk.
fn judgment(root: &Path) -> Result<PathBuf, String> {
    judgment_between(root, real_user(), &mut |_| {})
}

/// `real_user` is the process's real user id, as which [`judgment`] judges.
fn real_user() -> u32 {
    unsafe extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: `getuid` takes no argument, returns a `uid_t`, which is `u32` on Linux, touches no
    // memory of the caller and always succeeds.
    unsafe { getuid() }
}

/// `judgment_between` is [`judgment`] with `user` in the place of the process's real user id and
/// with `between` called behind each directory that passes, ahead of the read of the one below
/// it. A directory that is refused, or whose status cannot be read, ends the walk with no call.
fn judgment_between(
    root: &Path,
    user: u32,
    between: &mut dyn FnMut(&Path),
) -> Result<PathBuf, String> {
    let unresolved = |path: &Path, error: io::Error| -> String {
        format!("the scratch root {}: {error}", path.display())
    };
    let resolved = fs::canonicalize(root).map_err(|error| unresolved(root, error))?;
    let overflow = overflow_id();
    let members: Vec<&Path> = resolved.ancestors().collect();
    for member in members.into_iter().rev() {
        let status =
            fs::metadata(member).map_err(|error| format!("{}: {error}", member.display()))?;
        if shared(status.uid(), status.mode(), user, overflow) {
            return Err(format!(
                "another user owns or can write {:?}; build under a target directory of your own \
                 and a umask that clears 022",
                [member]
            ));
        }
        between(member);
    }
    let again = fs::canonicalize(&resolved).map_err(|error| unresolved(&resolved, error))?;
    if again != resolved {
        return Err(format!(
            "the scratch root {} resolves to {} behind its judgment",
            resolved.display(),
            again.display()
        ));
    }
    Ok(resolved)
}

/// The helper takes each root through a link beside the root's holder, so the link's spelling
/// names neither, and each row hands it a cell of its own. A holder that its group can write is
/// refused by its physical path, ahead of a root of the same mode below it and with no entry made
/// in the root. A sticky holder of mode 1777, which the install tool's scratch rule admits, is
/// refused the same way, and so is a root that its group can write below a holder of mode 0700.
/// Behind each first call the holder and the root still have the row's modes. A cell keeps its
/// refusal: with the holder and the root then narrowed to mode 0700, a second call on the row's
/// cell panics with the same text and makes nothing. Below a holder of mode 0700 a root of mode
/// 0700 is taken: the helper returns a directory in the resolved root, and the cell keeps that
/// root, so with the link taken away a second call makes a second directory in it. Each root
/// gets a modification time in the past ahead of the first call, which a directory made in a
/// refused root and removed again would move.
#[test]
fn a_scratch_root_below_a_directory_that_its_group_can_write_is_refused_ahead_of_any_directory() {
    let past = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let tree = scratch("judged-root");
    for (name, holder_mode, root_mode, refused) in [
        ("group", 0o775, 0o775, Some("group")),
        ("sticky", 0o1777, 0o700, Some("sticky")),
        ("own", 0o700, 0o775, Some("own/root")),
        ("private", 0o700, 0o700, None),
    ] {
        let holder = tree.join(name);
        let root = holder.join("root");
        fs::create_dir_all(&root).unwrap();
        for (directory, mode) in [(&root, root_mode), (&holder, holder_mode)] {
            fs::set_permissions(directory, fs::Permissions::from_mode(mode)).unwrap();
        }
        let link = tree.join(format!("{name}-link"));
        symlink(&root, &link).unwrap();
        let opened = fs::File::open(&root).unwrap();
        opened.set_modified(past).unwrap();
        let judged = OnceLock::new();
        let taken = std::panic::catch_unwind(|| scratch_under(&judged, &link, "judged"));
        let entries = fs::read_dir(&root).unwrap().count();
        let modes = [&root, &holder].map(|directory| {
            let status = fs::metadata(directory).unwrap();
            status.mode() & 0o7777
        });
        assert_eq!(
            modes,
            [root_mode, holder_mode],
            "the helper changed a mode in the row {name}"
        );
        if let Some(refused) = refused {
            let Err(refusal) = taken else {
                panic!("the helper made {taken:?} in the row {name}");
            };
            let text = format!(
                "another user owns or can write {:?}; build under a target directory of your own \
                 and a umask that clears 022",
                [tree.join(refused)]
            );
            assert_eq!(
                refusal.downcast_ref::<String>(),
                Some(&text),
                "the row {name}"
            );
            assert_eq!(entries, 0, "the refused root holds an entry");
            for directory in [&root, &holder] {
                fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
            }
            let again = std::panic::catch_unwind(|| scratch_under(&judged, &link, "judged"));
            let Err(kept) = again else {
                panic!("the helper made {again:?} behind the refusal of the row {name}");
            };
            assert_eq!(
                kept.downcast_ref::<String>(),
                Some(&text),
                "the row {name}, kept"
            );
            assert_eq!(
                fs::read_dir(&root).unwrap().count(),
                0,
                "the root of a kept refusal holds an entry"
            );
            assert_eq!(
                opened.metadata().unwrap().modified().unwrap(),
                past,
                "a directory was made in the refused root and removed"
            );
        } else {
            let directory = taken.expect("the private lineage is taken");
            assert_eq!(directory.parent(), Some(root.as_path()));
            let mode = fs::metadata(&directory).unwrap().mode();
            assert_eq!(mode & 0o077, 0, "the group or others reach {mode:o}");
            assert!(
                directory.is_dir() && entries == 1,
                "{}",
                directory.display()
            );
            fs::remove_file(&link).unwrap();
            let second = scratch_under(&judged, &link, "judged");
            assert!(
                second != directory && second.parent() == Some(root.as_path()),
                "the cell of the row {name} did not keep its root: {}",
                second.display()
            );
        }
    }
    fs::remove_dir_all(&tree).unwrap();
}

/// `lineage` makes `top/mid/leaf` and `other/leaf` below a new tree of the case and requests
/// mode 0700 for each directory it makes. It returns the tree with `top`, `mid` and the first
/// leaf.
fn lineage(case: &str) -> [PathBuf; 4] {
    let tree = scratch(case);
    let mid = tree.join("top/mid");
    for leaf in [mid.join("leaf"), tree.join("other/leaf")] {
        let made = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(leaf);
        made.unwrap();
    }
    let top = tree.join("top");
    [tree, top, mid.clone(), mid.join("leaf")]
}

/// The walk reads a directory only behind the judgment of every directory above it. The lineage
/// as made passes. At the judgment of `top` the case then moves `mid` away and puts a directory
/// that its group can write at that name, with a leaf in it. The root is refused by that
/// directory, which holds only where `mid` is read behind the judgment of `top`, and the hook is
/// handed the directories from `/` down to `top`, each once and in that order.
#[test]
fn the_judgment_reads_each_directory_behind_the_judgment_of_the_one_above_it() {
    let [tree, top, mid, leaf] = lineage("walk-order");
    assert_eq!(judgment(&leaf).as_ref(), Ok(&leaf), "the lineage as made");
    let mut read = Vec::new();
    let walked = judgment_between(&leaf, real_user(), &mut |member| {
        read.push(member.to_path_buf());
        if member == top {
            fs::rename(&mid, tree.join("kept")).unwrap();
            fs::create_dir_all(&leaf).unwrap();
            fs::set_permissions(&mid, fs::Permissions::from_mode(0o775)).unwrap();
        }
    });
    let refusal = format!(
        "another user owns or can write {:?}; build under a target directory of your own and a \
         umask that clears 022",
        [&mid]
    );
    assert_eq!(walked, Err(refusal));
    let mut down: Vec<PathBuf> = top.ancestors().map(Path::to_path_buf).collect();
    down.reverse();
    assert_eq!(read, down, "the directories read ahead of the refused one");
    fs::remove_dir_all(&tree).unwrap();
}

/// The walk judges a link by its target, so its last step holds the root to the path it judged.
/// The case hands the judgment a link to the leaf, and the lineage as made passes. At the
/// judgment of `top` the case then takes that link away and puts a link to `other`, a private
/// directory, at the name of `mid`: each directory the walk then reads passes, the judged path
/// resolves to the leaf below `other`, and the judgment refuses a root that no longer resolves
/// to the path it judged. A second lookup of the root as the caller spelled it would fail on the
/// link that is gone, with another text.
#[test]
fn the_judgment_refuses_a_root_that_resolves_elsewhere_behind_the_walk() {
    let [tree, top, mid, leaf] = lineage("moved-root");
    let link = tree.join("link");
    symlink(&leaf, &link).unwrap();
    assert_eq!(judgment(&link).as_ref(), Ok(&leaf), "the lineage as made");
    let walked = judgment_between(&link, real_user(), &mut |member| {
        if member == top {
            fs::rename(&mid, tree.join("kept")).unwrap();
            symlink(tree.join("other"), &mid).unwrap();
            fs::remove_file(&link).unwrap();
        }
    });
    let moved = format!(
        "the scratch root {} resolves to {} behind its judgment",
        leaf.display(),
        tree.join("other/leaf").display()
    );
    assert_eq!(walked, Err(moved));
    fs::remove_dir_all(&tree).unwrap();
}

/// The second lookup of a root that left its judged path names that path. The case hands the
/// judgment a link to the leaf and moves the leaf away behind its judgment, the last of the
/// walk: the text of the failure holds the resolved path, at which nothing stands by then, and
/// not the link, which stands.
#[test]
fn a_root_that_is_gone_behind_the_walk_is_named_by_its_resolved_path() {
    let [tree, _, _, leaf] = lineage("gone-root");
    let link = tree.join("link");
    symlink(&leaf, &link).unwrap();
    let walked = judgment_between(&link, real_user(), &mut |member| {
        if member == leaf {
            fs::rename(&leaf, tree.join("kept")).unwrap();
        }
    });
    let missing = io::Error::from_raw_os_error(2);
    let gone = format!("the scratch root {}: {missing}", leaf.display());
    assert_eq!(walked, Err(gone));
    fs::remove_dir_all(&tree).unwrap();
}

/// A call of [`looked`] rests on no earlier answer. Over a link to a private leaf the first look
/// passes, the second refuses the leaf, which its group can write by then, and the third, over a
/// link that now leads to another private leaf, ends with both paths.
#[test]
fn each_look_judges_the_output_directory_and_refuses_another_place_than_the_first_one() {
    let [tree, _, _, leaf] = lineage("looks");
    let (link, other) = (tree.join("link"), tree.join("other/leaf"));
    symlink(&leaf, &link).unwrap();
    let first = OnceLock::new();
    let look = || {
        let looked = std::panic::catch_unwind(|| looked(&first, &link).to_path_buf());
        looked.map_err(|refusal| *refusal.downcast::<String>().unwrap())
    };
    assert_eq!(look(), Ok(leaf.clone()));
    fs::set_permissions(&leaf, fs::Permissions::from_mode(0o770)).unwrap();
    let refused = format!(
        "{LOOK_REFUSED}\nanother user owns or can write {:?}; build under a target directory of \
         your own and a umask that clears 022",
        [&leaf]
    );
    assert_eq!(look(), Err(refused));
    fs::set_permissions(&leaf, fs::Permissions::from_mode(0o700)).unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&other, &link).unwrap();
    let moved = format!(
        "the output directory {} resolved to {} at the first look and resolves to {} now",
        link.display(),
        leaf.display(),
        other.display()
    );
    assert_eq!(look(), Err(moved));
    fs::remove_dir_all(&tree).unwrap();
}

/// The walk hands each directory's owner to [`shared`]. Judged as another user id than the
/// process's, a private lineage is refused by the first directory, from `/` down, that neither
/// that id nor root owns. Where every directory of the lineage is root's or that id's, as in a
/// run by root, the rule passes each owner, and the case prints a line and judges nothing.
#[test]
fn the_judgment_refuses_a_private_lineage_under_another_user_id_by_its_first_directory() {
    let [tree, _, _, leaf] = lineage("other-user");
    let other = real_user() + 1;
    let down: Vec<&Path> = leaf.ancestors().collect();
    let first = down.into_iter().rev().find(|directory| {
        let its = fs::metadata(directory).unwrap().uid();
        ![other, 0].contains(&its)
    });
    if let Some(first) = first {
        let refusal = format!(
            "another user owns or can write {:?}; build under a target directory of your own and \
             a umask that clears 022",
            [first]
        );
        assert_eq!(judgment_between(&leaf, other, &mut |_| {}), Err(refusal));
    } else {
        std::eprintln!("skipped: root or the user id {other} owns every directory of the lineage");
    }
    fs::remove_dir_all(&tree).unwrap();
}

/// A lineage of the run's own directories shows no directory of another account, so these rows
/// hold the owner's clause on [`shared`] itself: this user's directories and root's pass, another
/// account's is shared whatever its mode, and a write bit for the group or for others makes a
/// directory shared for either owner, sticky or not. The sticky bit decides nothing: under it
/// each of the two write bits alone shares a directory, and a directory with neither write bit
/// is private. An owner that reads as the kernel's overflow id can be any account with no mapping
/// in the process's user namespace, so it shares a directory also where the user or root reads as
/// that id; another overflow id, and none read, leave the user's own directory private.
#[test]
fn a_directory_is_shared_by_another_owner_or_by_a_group_or_other_write_bit_sticky_or_not() {
    for (owner, mode, user, overflow, refused) in [
        (7, 0o40755, 7, Some(7), true),
        (0, 0o40755, 7, Some(0), true),
        (7, 0o40755, 7, Some(9), false),
        (7, 0o40755, 7, None, false),
        (0, 0o40755, 7, Some(9), false),
        (8, 0o40755, 7, Some(9), true),
        (7, 0o40755, 0, Some(9), true),
        (7, 0o40775, 7, Some(9), true),
        (7, 0o40757, 7, Some(9), true),
        (0, 0o40775, 7, Some(9), true),
        (7, 0o41777, 7, Some(9), true),
        (0, 0o41777, 7, Some(9), true),
        (7, 0o41775, 7, Some(9), true),
        (7, 0o41757, 7, Some(9), true),
        (7, 0o41755, 7, Some(9), false),
    ] {
        assert_eq!(
            shared(owner, mode, user, overflow),
            refused,
            "owner {owner}, mode {mode:o}, user {user}, overflow id {overflow:?}"
        );
    }
}

/// The variable under which [`a_scratch_child_takes_a_directory_and_prints_it`] runs its body,
/// with the kind of the body as its value.
const SCRATCH_CHILD: &str = "SPDK_SYS_SCRATCH_CHILD";

/// The variable that names the file by which such a body turns `/`, as [`ANSWERED`] reads it.
const SCRATCH_TURN: &str = "SPDK_SYS_SCRATCH_TURN";

/// The line that such a body writes where its first helper passed, ahead of the turn.
const PASSED: &str = "stage: the first helper passed";

/// The full name of [`a_scratch_child_takes_a_directory_and_prints_it`].
const CHILD_CASE: &str = "generators_tests::a_scratch_child_takes_a_directory_and_prints_it";

/// A library for `LD_PRELOAD` whose `getuid` answers the id in `SPDK_SYS_SCRATCH_USER` and whose
/// `statx` calls the C library's and, behind a read of `/`, changes the status as
/// `SPDK_SYS_SCRATCH_SLASH` names it: under `group` the group id of `/` is the answered user id
/// plus one, under `user` its owner is the answered user id, and under `root` its owner is 0 and
/// it has the sticky bit and a write bit for
/// others, as a shared temporary directory has. The text of the file that `SPDK_SYS_SCRATCH_TURN`
/// names, where that file stands, takes the place of that variable, so a process can turn `/` by a
/// write of the file. `fs::metadata` reads a status through the C
/// library's `statx`, so a walk in a process under this library reads `/` as changed. The
/// process needs a loader that takes `LD_PRELOAD` and a C library with a `statx` of its own, as
/// glibc has from 2.28: the library calls the next `statx` and has no other read. `stx_uid` and
/// `stx_gid` are the sixth and seventh `u32` of the kernel's `struct statx`, and `stx_mode` is
/// its fifteenth `u16`.
///
/// Its `posix_spawnp` and `execvp` append the program that they start as a line to the file that
/// `SPDK_SYS_SCRATCH_STARTS` names and then call the C library's. A start by another function of
/// the C library leaves no line; the case of a child that is refused behind a compile and a run
/// shows that the starts of `Command` leave one. A started program that keeps the environment and
/// the working directory loads the library too, so the file then holds its starts as well. Its
/// `getuid` makes the file that `SPDK_SYS_SCRATCH_LOADED` names, as the mark that a process runs
/// under the library.
const ANSWERED: &str = r#"
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::io::Write;
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
fn noted(program: *const c_char) {
    let log = std::env::var_os("SPDK_SYS_SCRATCH_STARTS").unwrap();
    let mut log = std::fs::OpenOptions::new().append(true).create(true).open(log).unwrap();
    let line = [unsafe { CStr::from_ptr(program) }.to_bytes(), b"\n"].concat();
    log.write_all(&line).unwrap();
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn posix_spawnp(
    pid: *mut c_int,
    program: *const c_char,
    actions: *const c_void,
    attributes: *const c_void,
    args: *const *mut c_char,
    env: *const *mut c_char,
) -> c_int {
    noted(program);
    let next = unsafe { dlsym(-1isize as *mut c_void, c"posix_spawnp".as_ptr()) };
    let next: unsafe extern "C" fn(
        *mut c_int,
        *const c_char,
        *const c_void,
        *const c_void,
        *const *mut c_char,
        *const *mut c_char,
    ) -> c_int = unsafe { std::mem::transmute(next) };
    unsafe { next(pid, program, actions, attributes, args, env) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn execvp(program: *const c_char, args: *const *const c_char) -> c_int {
    noted(program);
    let next = unsafe { dlsym(-1isize as *mut c_void, c"execvp".as_ptr()) };
    let next: unsafe extern "C" fn(*const c_char, *const *const c_char) -> c_int =
        unsafe { std::mem::transmute(next) };
    unsafe { next(program, args) }
}
#[unsafe(no_mangle)]
pub extern "C" fn getuid() -> u32 {
    std::fs::write(std::env::var_os("SPDK_SYS_SCRATCH_LOADED").unwrap(), "").unwrap();
    std::env::var("SPDK_SYS_SCRATCH_USER").unwrap().parse().unwrap()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn statx(
    dir: c_int,
    path: *const c_char,
    flags: c_int,
    mask: c_uint,
    status: *mut u32,
) -> c_int {
    let next = unsafe { dlsym(-1isize as *mut c_void, c"statx".as_ptr()) };
    let next: unsafe extern "C" fn(c_int, *const c_char, c_int, c_uint, *mut u32) -> c_int =
        unsafe { std::mem::transmute(next) };
    let read = unsafe { next(dir, path, flags, mask, status) };
    if read == 0 && !path.is_null() && unsafe { CStr::from_ptr(path) }.to_bytes() == b"/" {
        let turned = std::env::var_os("SPDK_SYS_SCRATCH_TURN").unwrap();
        let slash = std::env::var("SPDK_SYS_SCRATCH_SLASH");
        match std::fs::read_to_string(turned).or(slash).as_deref() {
            Ok("group") => unsafe { *status.add(6) = getuid() + 1 },
            Ok("user") => unsafe { *status.add(5) = getuid() },
            Ok("root") => unsafe {
                *status.add(5) = 0;
                *status.cast::<u16>().add(14) |= 0o1002;
            },
            _ => {}
        }
    }
    read
}
"#;

/// Where `SCRATCH_CHILD` is set, in a child of the cases below, this case runs the body of the
/// kind that the variable names. Under `scratch` it takes a directory from
/// [`scratch`] under the label `child`, writes its path to standard error and removes it. On
/// one test thread the harness writes the case's start line to standard output with no line
/// feed, so a path on standard output would stand behind it and start no line. Under
/// `build-script` it compiles the build script, as the first case of a process that starts the
/// script does. Under `tree` and `warm` it makes that fixture of the cases on the install. Under
/// `taken` directories with a file in each stand at the three names that [`made`] tries next, and
/// an empty one at the fourth: the directory it then takes is empty and neither that one nor the
/// first, and each of the three keeps its file.
///
/// The other bodies read `/` as it stands at first, and as the changed `/` of `root` once they
/// have turned it. `look-look` turns it between two calls of [`judged_output`], `look-scratch`
/// between such a call and its first of [`scratch`], and `fresh-scratch` between a directory of
/// [`fresh`] and its first of [`scratch`]; each writes the line [`PASSED`] ahead of the turn.
/// `late` compiles a program in a directory of [`scratch`], runs it, turns `/` and then calls
/// [`judged_output`].
#[test]
fn a_scratch_child_takes_a_directory_and_prints_it() {
    let Some(kind) = std::env::var_os(SCRATCH_CHILD) else {
        return;
    };
    let turn = || fs::write(std::env::var_os(SCRATCH_TURN).unwrap(), "root").unwrap();
    match kind.to_str() {
        Some("scratch") => {
            let dir = scratch("child");
            std::eprintln!("{}", dir.display());
            fs::remove_dir(&dir).unwrap();
        }
        Some("build-script") => drop(crate::select_tests::compiled_build_script()),
        Some("tree") => drop(crate::select_tests::Tree::new("child")),
        #[cfg(not(spdk_sys_asan))]
        Some("warm") => drop(crate::select_tests::Warm::new("child")),
        Some(kind @ ("look-look" | "look-scratch" | "fresh-scratch")) => {
            match kind {
                "fresh-scratch" => fs::remove_dir(fresh("child")).unwrap(),
                _ => drop(judged_output()),
            }
            std::eprintln!("{PASSED}");
            turn();
            match kind {
                "look-look" => drop(judged_output()),
                _ => fs::remove_dir(scratch("child")).unwrap(),
            }
        }
        Some("late") => {
            let dir = scratch("child");
            let late = built(&dir, "bin", "late", "fn main() {}");
            assert!(Command::new(late).status().unwrap().success());
            fs::remove_dir_all(&dir).unwrap();
            turn();
            judged_output();
        }
        Some("taken") => {
            let root = scratch("child");
            let (stem, count) = root.to_str().unwrap().rsplit_once('-').unwrap();
            let count: u32 = count.parse().unwrap();
            let standing = [1, 2, 3].map(|next| PathBuf::from(format!("{stem}-{}", count + next)));
            for directory in &standing {
                fs::create_dir(directory).unwrap();
                fs::write(directory.join("kept"), "kept").unwrap();
            }
            let empty = PathBuf::from(format!("{stem}-{}", count + 4));
            fs::create_dir(&empty).unwrap();
            let taken = scratch("child");
            let held = fs::read_dir(&taken).unwrap().count();
            let kept = standing.each_ref().map(|directory| {
                let kept = fs::read_to_string(directory.join("kept"));
                fs::remove_dir_all(directory).unwrap();
                kept.ok()
            });
            for directory in [&root, &empty, &taken] {
                let _ = fs::remove_dir(directory);
            }
            assert_ne!(taken, root, "the helper returned its first directory again");
            assert_ne!(taken, empty, "the helper returned an empty one that stood");
            assert_eq!(held, 0, "the helper returned a directory that stood");
            assert_eq!(kept, [(); 3].map(|()| Some("kept".to_string())));
        }
        _ => panic!("no body of the kind {kind:?}"),
    }
}

/// Starts this test binary on `case` alone, a case by its full name, under the preloaded library
/// [`ANSWERED`] that `dir` holds: the child reads `id` as its real user id and `/` as `slash`
/// names it, [`SCRATCH_CHILD`] is `kind`, and the library notes each start of a program in the file
/// `starts` of `dir`. Returns the child's process id, whether the run passed and what it wrote,
/// standard output ahead of standard error. It panics where no judgment ran in the child under the
/// library, as in a run of no case.
fn answered_child(dir: &Path, case: &str, kind: &str, id: u32, slash: &str) -> (u32, bool, String) {
    use std::process::Stdio;
    let child = Command::new(std::env::current_exe().unwrap())
        .current_dir(dir)
        .args(["--exact", "--nocapture"])
        .arg(case)
        .env(SCRATCH_CHILD, kind)
        .env("SPDK_SYS_SCRATCH_USER", id.to_string())
        .env("SPDK_SYS_SCRATCH_SLASH", slash)
        .env("SPDK_SYS_SCRATCH_STARTS", dir.join("starts"))
        .env("SPDK_SYS_SCRATCH_LOADED", dir.join("loaded"))
        .env(SCRATCH_TURN, dir.join("turn"))
        .env("LD_PRELOAD", "./libanswered.so")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let process = child.id();
    let output = child.wait_with_output().unwrap();
    let said = [output.stdout, output.stderr].map(|text| String::from_utf8(text).unwrap());
    let said = said.join("\n");
    let loaded = fs::remove_file(dir.join("loaded"));
    assert!(loaded.is_ok(), "no judgment under the library: {said}");
    let _ = fs::remove_file(dir.join("turn"));
    (process, output.status.success(), said)
}

/// [`scratch`] judges the lineage of `OUT_DIR`, which passes for the run's user in every case of
/// this process. The case starts this test binary on the child case above, once a row, under the
/// preloaded library [`ANSWERED`], and `user` is the process's real user id.
///
/// - As `user`, the child takes a directory in the resolved output directory.
/// - As `user`, with `/` read under another group id than its owner's, the child takes one too:
///   the walk compares the owner of a directory and not its group.
/// - As `user`, with `/` read as a sticky directory of root that others can write, the child is
///   refused by `/`: the walk reads the write bits of a directory of root as it reads any
///   other's, sticky or not. This row also shows that the walk reads `/` through the library.
/// - As `user` plus one, the child is refused by the first directory, from `/` down to the
///   resolved output directory, that neither that id nor root owns. Where root owns every
///   directory of that lineage, as in a run by root, the rule refuses no id and the child takes
///   its directory.
/// - As the host's own overflow id, with `/` read as that id's as well, the child is refused by
///   `/`: in a user namespace each of the two can be another account with no mapping. A walk that
///   never read the overflow id would pass `/` as the user's own. Where the host gives no such id
///   to read, the case says so on standard error in this row's place.
///
/// A refused child fails with the refusal's text on a line of its own, and the output directory
/// then holds no directory of the child's label and process id. No child starts a program.
#[test]
fn scratch_makes_no_directory_below_an_output_lineage_that_the_judgment_refuses() {
    let dir = scratch("entry");
    let out = dir.parent().unwrap();
    built(&dir, "cdylib", "answered", ANSWERED);
    let user = real_user();
    let other = user + 1;
    let down: Vec<&Path> = out.ancestors().collect();
    let first = down.into_iter().rev().find(|directory| {
        let its = fs::metadata(directory).unwrap().uid();
        ![other, 0].contains(&its)
    });
    let mut rows = vec![
        (user, "", None),
        (user, "group", None),
        (user, "root", Some(Path::new("/"))),
        (other, "", first),
    ];
    let overflow = fs::read_to_string("/proc/sys/kernel/overflowuid").ok();
    let overflow = overflow.and_then(|text| {
        let id: u32 = text.strip_suffix('\n')?.parse().ok()?;
        (id < u32::MAX && format!("{id}\n") == text).then_some(id)
    });
    match overflow {
        Some(id) => rows.push((id, "user", Some(Path::new("/")))),
        None => std::eprintln!("no row of the overflow id: this host gives none to read"),
    }
    for (id, slash, refused) in rows {
        let (process, passed, said) = answered_child(&dir, CHILD_CASE, "scratch", id, slash);
        let name = format!("generators-child-{process}-");
        let row = format!("as the user id {id}, `/` read as {slash:?}:\n{said}");
        let Some(refused) = refused else {
            let taken = out.join(&name).display().to_string();
            assert!(
                passed && said.lines().any(|line| line.starts_with(&taken)),
                "the child took no directory {row}"
            );
            continue;
        };
        let refusal = format!(
            "another user owns or can write {:?}; build under a target directory of your own and \
             a umask that clears 022",
            [refused]
        );
        assert!(
            !passed && said.lines().any(|line| line == refusal),
            "the child was not refused {row}"
        );
        let left = fs::read_dir(out).unwrap().filter(|entry| {
            let entry = entry.as_ref().unwrap().file_name();
            entry.to_string_lossy().starts_with(&name)
        });
        assert_eq!(left.count(), 0, "the refused child left a directory {row}");
    }
    assert_eq!(bytes_at(&dir.join("starts")), None, "a child's starts");
    fs::remove_dir_all(&dir).unwrap();
}

/// A child that `/` has to refuse: a case by its full name, the kind of its body, how it reads `/`
/// at its start, and the lines on its stages that it has to write, [`PASSED`] and [`LOOK_REFUSED`].
type Refused<'r> = (&'r str, &'r str, &'r str, &'r [&'r str]);

/// The children of `rows` that are not refused by `/`, that write other lines on their stages than
/// their row's, whose start of a program the library noted, or that leave an entry of their process
/// in the output directory, each with the programs that it started and with what it wrote.
fn unrefused(rows: &[Refused]) -> Vec<String> {
    let dir = scratch("unrefused");
    built(&dir, "cdylib", "answered", ANSWERED);
    let refusal = "another user owns or can write [\"/\"]; build under a target directory of your \
                   own and a umask that clears 022";
    let mut unrefused = Vec::new();
    for (case, kind, slash, stages) in rows {
        let (process, passed, said) = answered_child(&dir, case, kind, real_user(), slash);
        let starts = bytes_at(&dir.join("starts")).map(|starts| {
            fs::remove_file(dir.join("starts")).unwrap();
            String::from_utf8(starts).unwrap()
        });
        let own = format!("-{process}-");
        let left = fs::read_dir(judged_output()).unwrap().any(|entry| {
            let entry = entry.unwrap().file_name();
            entry.to_string_lossy().contains(&own)
        });
        let wrote = said.lines().filter(|line| line.starts_with("stage: "));
        let refused = !passed && said.lines().any(|line| line == refusal);
        if !refused || left || starts.is_some() || !wrote.eq(stages.iter().copied()) {
            let starts = starts.unwrap_or_default();
            unrefused.push(format!(
                "{case} {kind} started:\n{starts}and wrote:\n{said}"
            ));
        }
    }
    fs::remove_dir_all(&dir).unwrap();
    unrefused
}

/// What a case compiles and runs stands below the judged output directory: each child that
/// compiles a program there is refused by `/` at its look at the output directory, with no start of
/// a program noted. The children are the compile of the build script and, where the install's
/// driver holds their marks, the cases of the ENA driver's probe and start as they stand, which
/// also run what they compile. A place that read `OUT_DIR` itself would compile, or be refused at
/// its directory of [`fresh`] and not at the look.
#[test]
fn no_program_is_compiled_below_an_output_lineage_that_the_judgment_refuses() {
    let mut rows: Vec<Refused> = vec![(CHILD_CASE, "build-script", "root", &[LOOK_REFUSED])];
    if cfg!(spdk_sys_ena_probe_marked) {
        rows.push((
            "ena_probe_tests::a_failed_probe_frees_no_memory_whose_address_the_device_holds",
            "",
            "root",
            &[LOOK_REFUSED],
        ));
    }
    if cfg!(spdk_sys_ena_start_marked) {
        rows.push((
            "ena_start_tests::a_failed_start_keeps_what_the_device_may_hold_until_the_stop",
            "",
            "root",
            &[LOOK_REFUSED],
        ));
    }
    assert_eq!(unrefused(&rows), [] as [String; 0]);
}

/// The two fixtures of the cases on the install, `Tree` and the warm copy, take their directory
/// from [`scratch`]: a child that makes one is refused by `/` with no directory made. A
/// constructor that made its directory below the output directory itself would pass.
#[test]
fn no_fixture_of_the_install_s_cases_stands_below_an_output_lineage_that_the_judgment_refuses() {
    let mut rows: Vec<Refused> = vec![(CHILD_CASE, "tree", "root", &[])];
    if cfg!(not(spdk_sys_asan)) {
        rows.push((CHILD_CASE, "warm", "root", &[]));
    }
    assert_eq!(unrefused(&rows), [] as [String; 0]);
}

/// A refusal behind the work is none: a child that compiles a program, runs it and is then refused
/// by `/` as its row says is told apart by its two starts, as the library noted them.
#[test]
fn a_child_that_is_refused_behind_a_compile_and_a_run_is_told_by_its_starts() {
    let told = unrefused(&[(CHILD_CASE, "late", "", &[LOOK_REFUSED])]).join("");
    let (starts, said) = told.split_once("and wrote:\n").expect("the child is told");
    for program in [env!("SPDK_SYS_RUSTC"), "/late"] {
        assert!(starts.lines().any(|line| line.ends_with(program)), "{told}");
    }
    let refusal = format!("{LOOK_REFUSED}\nanother user owns or can write [\"/\"]; ");
    assert!(said.contains(&refusal), "{told}");
}

/// A helper that passed settles nothing for a later call. In each child the first helper passes
/// and `/` then turns to one that others can write. The second call of [`judged_output`] refuses,
/// and so does the first of [`scratch`], behind a look as well as behind a directory of [`fresh`],
/// with no directory made: a helper that took an earlier judgment would pass.
#[test]
fn a_directory_that_turns_shared_behind_a_helper_that_passed_is_refused_by_the_next_one() {
    let rows: [Refused; 3] = [
        (CHILD_CASE, "look-look", "", &[PASSED, LOOK_REFUSED]),
        (CHILD_CASE, "look-scratch", "", &[PASSED]),
        (CHILD_CASE, "fresh-scratch", "", &[PASSED]),
    ];
    assert_eq!(unrefused(&rows), [] as [String; 0]);
}

/// A name that stands is no new directory: [`made`] passes over each one, leaves what it holds
/// and returns an empty directory of its own. The child is alone in its process, so the names
/// that it fills are the ones the helper tries next.
#[test]
fn a_scratch_name_that_stands_is_passed_over_with_what_it_holds() {
    let dir = scratch("standing");
    built(&dir, "cdylib", "answered", ANSWERED);
    let (_, passed, said) = answered_child(&dir, CHILD_CASE, "taken", real_user(), "");
    assert!(passed, "{said}");
    fs::remove_dir_all(&dir).unwrap();
}

/// The places in the Rust files below `dir`, at any depth, whose text holds the output directory's
/// variable as a literal, each as its file's path below `dir` and the function whose `fn` stands
/// last ahead of it. It asks nothing of what stands around the literal, so a read behind a comment
/// or by a constant is a place as well, and so is a line that sets the variable for a child. A name
/// that is put together from parts is none.
fn output_names(dir: &Path) -> Vec<String> {
    let (mut names, mut pending) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let file = entry.unwrap().path();
            if file.is_dir() {
                pending.push(file);
                continue;
            }
            if file.extension() != Some(OsStr::new("rs")) {
                continue;
            }
            let text = fs::read_to_string(&file).unwrap();
            for (at, _) in text.match_indices("\"OUT_DIR\"") {
                let function = text[..at].rsplit_once("fn ").map_or("", |(_, name)| name);
                let function = function.split(['(', '<']).next().unwrap();
                let file = file.strip_prefix(dir).unwrap().display();
                names.push(format!("{file} {function}"));
            }
        }
    }
    names.sort();
    names
}

/// The three helpers of this file name `OUT_DIR` once each, and each hands it to the judgment. The
/// four other places set the variable for a start of the build script or take it away, and a new
/// place fails here until it is named.
#[test]
fn the_helper_s_file_alone_reads_the_output_directory() {
    assert_eq!(
        output_names(&crate_dir().join("src")),
        [
            "generators_tests.rs fresh",
            "generators_tests.rs judged_output",
            "generators_tests.rs scratch",
            "select_tests.rs bindings_only_run",
            "select_tests.rs build_refusal_under",
            "select_tests.rs the_build_script_reads_the_digest_scripts_answers_under_its_caller_s_environment",
            "select_tests.rs the_compile_reads_the_build_s_copy_of_an_output_the_sweep_removed_behind_the_script",
        ]
    );
}

/// A file of a nested module is read like one at the top, and the variable's name is found in each
/// form of a literal and whatever stands ahead of it.
#[test]
fn each_form_of_a_read_of_the_output_directory_is_found_in_a_nested_module() {
    let dir = scratch("reads");
    fs::create_dir(dir.join("nested")).unwrap();
    let name = "\"OUT_DIR\"";
    let forms = [
        ("a_plain", format!("env!({name})")),
        ("b_raw", format!("env!(r{name})")),
        ("c_hashed", format!("option_env!(r#{name}#)")),
        ("d_broken", format!("env![\n        {name}\n    ]")),
        ("e_commented", format!("env!(/* the output */ {name})")),
        ("f_at_run", format!("std::env::var_os(r{name})")),
        ("g_constant", format!("const NAME: &str = {name}")),
    ];
    let text = forms
        .each_ref()
        .map(|(function, line)| format!("fn {function}() {{\n    {line};\n}}\n"));
    fs::write(dir.join("nested/mod.rs"), text.concat()).unwrap();
    let found = forms.map(|(function, _)| format!("nested/mod.rs {function}"));
    assert_eq!(output_names(&dir), found);
    fs::remove_dir_all(&dir).unwrap();
}

/// Runs `program` in this process and returns its exit code and standard error.
fn started(program: &str, args: &[OsString], limit: u64) -> (u8, String) {
    let mut stderr = Vec::new();
    let code = match program {
        "macro_closure" => macro_closure::run_within(args, &mut stderr, limit),
        "layout_table" => layout_generator::run_within(args, &mut stderr, limit),
        other => panic!("no program {other}"),
    };
    (code, String::from_utf8(stderr).unwrap())
}

fn rows_dir() -> PathBuf {
    crate_dir().join("src/generator_rows")
}

/// The bytes of a row's file `name`, or `None` where the row holds no such file.
fn row_file(row: &Path, name: &str) -> Option<Vec<u8>> {
    match fs::read(row.join(name)) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("cannot read {}: {error}", row.join(name).display()),
    }
}

/// The program's expected result for `name`: the row's `program/<name>` where the row states a
/// difference there, and the script's recorded `<name>` otherwise.
fn expected(row: &Path, name: &str) -> Option<Vec<u8>> {
    row_file(row, &format!("program/{name}")).or_else(|| row_file(row, name))
}

fn want_stderr(row: &Path, program: &str) -> String {
    if let Some(line) = row_file(row, "program/stderr") {
        return String::from_utf8(line).unwrap();
    }
    let script = String::from_utf8(row_file(row, "stderr").unwrap()).unwrap();
    match script.strip_prefix(&format!("{program}.py: ")) {
        Some(rest) => format!("{program}: {rest}"),
        None => script,
    }
}

/// Runs the row's program on copies of the row's inputs in a new directory, with each relative
/// file argument under it, and returns each way its result differs from the row's. The first
/// line of `args` selects the program, and each remaining line is one argument's bytes.
/// `binary` names a compiled program to start in the directory; `None` runs the program in this
/// process. For each file the run leaves, `row_problems` expects the contents of the row's
/// `program/out/<name>`, else its `out/<name>`, else its `in/<name>`.
fn row_problems(row: &Path, binary: Option<&Path>) -> Vec<String> {
    let args = fs::read(row.join("args")).unwrap();
    let mut args = args
        .strip_suffix(b"\n")
        .unwrap_or(&args)
        .split(|&byte| byte == b'\n')
        .map(OsStr::from_bytes);
    let program = args.next().unwrap().to_str().unwrap();
    let dir = scratch("row");
    let inputs = row.join("in");
    if inputs.is_dir() {
        for entry in fs::read_dir(&inputs).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
        }
    }
    let limit = row_file(row, "limit").map(|limit| String::from_utf8(limit).unwrap());
    let (code, stdout, stderr) = match binary {
        None => {
            let paths = if program == "macro_closure" { 2 } else { 3 };
            let args: Vec<OsString> = args
                .enumerate()
                .map(
                    |(at, arg)| match at < paths && !arg.as_bytes().starts_with(b"/") {
                        true => dir.join(arg).into_os_string(),
                        false => arg.into(),
                    },
                )
                .collect();
            let limit = limit.map_or(LIMIT, |limit| limit.trim().parse().unwrap());
            let (code, stderr) = started(program, &args, limit);
            let stderr = stderr.replace(&format!("{}/", dir.display()), "");
            (Some(i32::from(code)), Vec::new(), stderr)
        }
        Some(binary) => {
            assert!(
                limit.is_none(),
                "{}: a binary takes no bound",
                row.display()
            );
            let env =
                row_file(row, "env").map_or(String::new(), |env| String::from_utf8(env).unwrap());
            let ran = Command::new(binary)
                .current_dir(&dir)
                .args(args)
                .envs(env.lines().map(|line| line.split_once('=').unwrap()))
                .output()
                .unwrap();
            (
                ran.status.code(),
                ran.stdout,
                String::from_utf8(ran.stderr).unwrap(),
            )
        }
    };
    let mut problems = Vec::new();
    if !stdout.is_empty() {
        problems.push(format!(
            "standard output {:?}",
            String::from_utf8_lossy(&stdout)
        ));
    }
    let exit = String::from_utf8(expected(row, "exit").unwrap()).unwrap();
    if code.map(|code| format!("{code}\n")).as_deref() != Some(exit.as_str()) {
        problems.push(format!(
            "exit {code:?}, where the row records {}",
            exit.trim()
        ));
    }
    let want = want_stderr(row, program);
    if stderr != want {
        problems.push(format!(
            "standard error {stderr:?}, where the row records {want:?}"
        ));
    }
    let mut left: Vec<OsString> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    let listed: String = left
        .iter()
        .map(|name| format!("{}\n", name.to_str().unwrap()))
        .collect();
    let want_left = String::from_utf8(expected(row, "left").unwrap()).unwrap();
    if listed != want_left {
        problems.push(format!(
            "left {listed:?}, where the row records {want_left:?}"
        ));
    }
    for name in &left {
        let recorded = [
            row.join("program/out").join(name),
            row.join("out").join(name),
            inputs.join(name),
        ];
        let recorded = recorded.into_iter().find(|path| path.try_exists().unwrap());
        let want = recorded.map(fs::read);
        match (fs::read(dir.join(name)), want) {
            (Ok(bytes), Some(Ok(want))) if bytes == want => {}
            _ => problems.push(format!("{name:?} holds other bytes than the row records")),
        }
    }
    fs::remove_dir_all(&dir).unwrap();
    problems
}

/// Each row records the script's run on its inputs; a row's `program/` files hold the program's
/// result when it differs from the script's, and `program/difference` names the difference.
#[test]
fn every_recorded_row_of_both_scripts_holds_for_its_program() {
    let mut rows: Vec<PathBuf> = fs::read_dir(rows_dir())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();
    rows.sort();
    assert_eq!(rows.len(), 125);
    let mut problems = Vec::new();
    for row in &rows {
        if row.join("program").exists() && !row.join("program/difference").is_file() {
            problems.push(format!("{}: program/ names no difference", row.display()));
        }
        // A row whose program does not return within 60 s is a problem of its own; its thread
        // and the row's child go on until the child's own end.
        let (send, results) = std::sync::mpsc::channel();
        let owned = row.clone();
        std::thread::spawn(move || send.send(row_problems(&owned, None)));
        match results.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(found) => {
                for problem in found {
                    problems.push(format!("{}: {problem}", row.display()));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                problems.push(format!("{}: the row's thread panicked", row.display()));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                problems.push(format!("{}: no result within 60 s", row.display()));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn the_pattern_answers_each_full_match_as_python_s_fullmatch_answers_it() {
    for (pattern, name, matched) in [
        ("^(WANT_SUM)$", "WANT_SUM", true),
        ("^(WANT_SUM)$", "WANT_SUMS", false),
        ("^(WANT_SUM)$", "XWANT_SUM", false),
        ("WANT_.*", "WANT_", true),
        ("WANT_.*", "WANT_A\nB", false),
        ("W.NT", "WANT", true),
        ("W.NT", "W\nNT", false),
        ("W.NT", "WNT", false),
        ("(A|B)C", "BC", true),
        ("A|BC", "A", true),
        ("A|BC", "AC", false),
        ("(A|)B", "B", true),
        ("()", "", true),
        ("^$", "", true),
        ("^", "", true),
        ("$", "", true),
        ("", "", true),
        ("", "A", false),
        ("^(RTE_(RX|TX)_.*|X)$", "RTE_TX_OK", true),
        ("é.", "éa", true),
        ("a.c", "aéc", true),
        (".*$", "abc\n", false),
        ("A.*B", "AxxB", true),
        ("A.*B", "AxxBx", false),
        ("(a|ab)(c|bcd)", "abcd", true),
        ("A.*.*", "A", true),
    ] {
        let compiled = Pattern::compile(pattern).unwrap();
        assert_eq!(compiled.full_match(name), matched, "{pattern} on {name:?}");
    }
}

#[test]
fn the_pattern_refuses_each_construct_outside_its_subset_at_its_character() {
    for (pattern, reason) in [
        ("A+", "'+' at character 1"),
        ("A?", "'?' at character 1"),
        ("[A]", "'[' at character 0"),
        ("A]", "']' at character 1"),
        ("\\w", "'\\' at character 0"),
        ("A{1}", "'{' at character 1"),
        ("A}", "'}' at character 1"),
        (
            "A*",
            "a '*' behind another construct than '.' at character 1",
        ),
        (
            "*",
            "a '*' behind another construct than '.' at character 0",
        ),
        (
            ".**",
            "a '*' behind another construct than '.' at character 2",
        ),
        (
            "(.)*",
            "a '*' behind another construct than '.' at character 3",
        ),
        ("A^", "'^' at character 1"),
        ("$A", "'$' at character 0"),
        ("(A$)", "'$' at character 2"),
        ("(?:A)", "'?' at character 1"),
        ("(A", "a group that is not closed at character 2"),
        ("(A$", "a group that is not closed at character 2"),
        ("A)", "a ')' that closes no group at character 1"),
    ] {
        let refused = Pattern::compile(pattern).err();
        let line = format!("cannot read the pattern {pattern}: {reason}");
        assert_eq!(refused.as_deref(), Some(line.as_str()), "{pattern}");
    }
}

#[test]
fn the_reader_takes_utf8_up_to_its_bound_and_reads_each_carriage_return_as_a_line_feed() {
    let read = |bytes: &[u8], limit| read_text(bytes, limit);
    assert_eq!(
        read(b"a\r\nb\rc\r\r\nd\n", 100).as_deref(),
        Ok("a\nb\nc\n\nd\n")
    );
    assert_eq!(read(b"abc", 3).as_deref(), Ok("abc"));
    assert_eq!(
        read(b"abcd", 3).as_deref().map_err(String::as_str),
        Err("it holds more than 3 bytes")
    );
    assert_eq!(
        read(b"a\xffb", 10).as_deref().map_err(String::as_str),
        Err("its bytes from offset 1 on are not UTF-8")
    );
    assert_eq!(read(b"\xef\xbb\xbfa", 10).as_deref(), Ok("\u{feff}a"));
}

#[test]
fn a_pattern_argument_that_is_not_utf8_is_one_line_and_exit_1_in_both_programs() {
    let pattern = OsStr::from_bytes(b"^(WANT|\xff)$").to_os_string();
    let dir = scratch("pattern-bytes");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let file = |name: &str| dir.join(name).into_os_string();
    let closure = [file("all.h"), file("kept.h"), pattern.clone(), "cc".into()];
    let layout = [file("all.h"), file("c"), file("rust"), pattern];
    assert_eq!(
        started("macro_closure", &closure, LIMIT),
        (
            1,
            "macro_closure: the allowlist pattern is not UTF-8\n".to_string()
        )
    );
    assert_eq!(
        started("layout_table", &layout, LIMIT),
        (
            1,
            "layout_table: the enum pattern is not UTF-8\n".to_string()
        )
    );
    let left: Vec<OsString> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, ["all.h"]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_name_against_deeply_nested_groups_is_answered_by_the_pattern_states() {
    let nested = |inner: &str| format!("{}{inner}{}", "(".repeat(128), ")".repeat(128));
    let name = "x".repeat(4 << 20);
    assert!(!Pattern::compile(&nested("WANT")).unwrap().full_match(&name));
    assert!(Pattern::compile(&nested("x.*")).unwrap().full_match(&name));
    assert!(!Pattern::compile(&nested("x.*y")).unwrap().full_match(&name));
    let runs = format!("{}x", ".*|".repeat(4));
    assert!(Pattern::compile(&nested(&runs)).unwrap().full_match(&name));
}

#[test]
fn white_space_is_the_29_characters_python_s_str_isspace_takes() {
    let spaces: Vec<u32> = (0..=0x10ffff)
        .filter_map(char::from_u32)
        .filter(|&c| is_space(c))
        .map(u32::from)
        .collect();
    let mut python = vec![
        0x9, 0xa, 0xb, 0xc, 0xd, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x85, 0xa0,
    ];
    python.extend([0x1680].into_iter().chain(0x2000..=0x200a));
    python.extend([0x2028, 0x2029, 0x202f, 0x205f, 0x3000]);
    assert_eq!(spaces, python);
}

#[test]
fn an_argument_s_bytes_outside_utf8_show_as_python_s_escapes() {
    let arg = OsStr::from_bytes(b"a\xffb\xc3");
    assert_eq!(shown(arg), "a\\udcffb\\udcc3");
    assert_eq!(shown(OsStr::new("é.h")), "é.h");
}

/// Runs the layout program on `bindings` in a fresh directory and returns its exit code, its
/// standard error, and the contents of the tables `c` and `rust`, each `None` where the run left
/// no such file.
fn layout_at(
    bindings: &str,
    enums: &str,
    c: &str,
    rust: &str,
) -> (u8, String, Option<String>, Option<String>) {
    let dir = scratch("layout");
    fs::write(dir.join("bindings.rs"), bindings).unwrap();
    let files = ["bindings.rs", c, rust].map(|name| dir.join(name).into_os_string());
    let args: Vec<OsString> = files.into_iter().chain([enums.into()]).collect();
    let mut stderr = Vec::new();
    let code = layout_generator::run(&args, &mut stderr);
    let read = |name: &str| match fs::read_to_string(dir.join(name)) {
        Ok(table) => Some(table),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("cannot read {name}: {error}"),
    };
    let result = (
        code,
        String::from_utf8(stderr).unwrap(),
        read(c),
        read(rust),
    );
    fs::remove_dir_all(&dir).unwrap();
    result
}

/// Asserts exit code 0 and an empty standard error, then returns the trimmed C rows and the
/// trimmed Rust rows.
fn layout(bindings: &str, enums: &str) -> (Vec<String>, Vec<String>) {
    let (code, stderr, c, rust) = layout_at(bindings, enums, "layout.inc", "layout_table.rs");
    assert_eq!((code, stderr.as_str()), (0, ""), "{bindings}");
    let rows = |table: String, opening: &str, closing: &str| -> Vec<String> {
        let (_, rows) = table.split_once(opening).unwrap();
        let (rows, _) = rows.rsplit_once(closing).unwrap();
        rows.lines().map(|row| row.trim().to_string()).collect()
    };
    (
        rows(c.unwrap(), "[] = {\n", "};\n"),
        rows(rust.unwrap(), "= &[\n", "];\n"),
    )
}

const NO_ENUM: &str = "^()$";

#[test]
fn a_struct_and_a_union_carry_their_keyword_and_a_t_name_stands_alone_in_c() {
    let bindings = "pub struct s {\n    pub a: u8,\n}\npub union u {\n    pub b: u8,\n}\n\
                    pub struct s_t {\n    pub c: u8,\n}\npub union u_t {\n    pub d: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"s\", NULL, sizeof(struct s), _Alignof(struct s), 0},",
            "{\"s\", \"a\", 0, 0, offsetof(struct s, a)},",
            "{\"u\", NULL, sizeof(union u), _Alignof(union u), 0},",
            "{\"u\", \"b\", 0, 0, offsetof(union u, b)},",
            "{\"s_t\", NULL, sizeof(s_t), _Alignof(s_t), 0},",
            "{\"s_t\", \"c\", 0, 0, offsetof(s_t, c)},",
            "{\"u_t\", NULL, sizeof(u_t), _Alignof(u_t), 0},",
            "{\"u_t\", \"d\", 0, 0, offsetof(u_t, d)},",
        ]
    );
    assert_eq!(
        rust[..2],
        [
            "(\"s\", None, size_of::<s>(), align_of::<s>(), 0),",
            "(\"s\", Some(\"a\"), 0, 0, offset_of!(s, a)),",
        ]
    );
}

#[test]
fn a_generic_parameter_list_is_passed_over_and_a_body_ends_at_its_first_closing_line() {
    let bindings = "pub struct g<T, U> {\n    pub v: T,\n}\n    pub after: u8,\n}\n\
                    pub struct bare;\npub struct x {\n    pub y:\n        u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"g\", NULL, sizeof(struct g), _Alignof(struct g), 0},",
            "{\"g\", \"v\", 0, 0, offsetof(struct g, v)},",
            "{\"x\", NULL, sizeof(struct x), _Alignof(struct x), 0},",
            "{\"x\", \"y\", 0, 0, offsetof(struct x, y)},",
        ]
    );
}

#[test]
fn anonymous_members_are_read_through_when_nested_and_behind_a_path() {
    let bindings = "pub struct o {\n    pub __bindgen_anon_1: o__bindgen_ty_1,\n    \
                    pub __bindgen_anon_2: crate::m::o__bindgen_ty_2,\n    \
                    pub __bindgen_anon_3: absent,\n}\n\
                    pub struct o__bindgen_ty_1 {\n    pub a: u8,\n    \
                    pub __bindgen_anon_1: o__bindgen_ty_1__bindgen_ty_1,\n}\n\
                    pub union o__bindgen_ty_1__bindgen_ty_1 {\n    pub deep: u8,\n}\n\
                    pub struct o__bindgen_ty_2 {\n    pub pathed: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        [
            "{\"o\", \"__bindgen_anon_1.a\", 0, 0, offsetof(struct o, a)},",
            "{\"o\", \"__bindgen_anon_1.__bindgen_anon_1.deep\", 0, 0, offsetof(struct o, deep)},",
            "{\"o\", \"__bindgen_anon_2.pathed\", 0, 0, offsetof(struct o, pathed)},",
        ]
    );
    assert_eq!(
        rust[2],
        "(\"o\", Some(\"__bindgen_anon_1.__bindgen_anon_1.deep\"), 0, 0, \
         offset_of!(o, __bindgen_anon_1.__bindgen_anon_1.deep)),"
    );
}

#[test]
fn an_opaque_member_is_passed_over_and_an_opaque_entry_keeps_its_type_row_alone() {
    let bindings = "pub struct o {\n    pub a: u8,\n    pub __bindgen_anon_1: o__bindgen_ty_1,\n}\n\
                    pub struct o__bindgen_ty_1 {\n    pub _bindgen_opaque_blob: [u8; 4],\n    pub hidden: u8,\n}\n\
                    pub struct entry {\n    pub _bindgen_opaque_blob: [u64; 2],\n    pub b: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"o\", NULL, sizeof(struct o), _Alignof(struct o), 0},",
            "{\"o\", \"a\", 0, 0, offsetof(struct o, a)},",
            "{\"entry\", NULL, sizeof(struct entry), _Alignof(struct entry), 0},",
        ]
    );
}

#[test]
fn a_double_underscore_a_leading_underscore_an_unused_marker_or_an_address_alone_has_no_row() {
    let bindings = "pub struct a__b {\n    pub x: u8,\n}\npub struct _lead {\n    pub x: u8,\n}\n\
                    pub struct unused {\n    pub _unused: [u8; 0],\n}\n\
                    pub struct address {\n    pub _address: u8,\n}\n\
                    pub struct address_and {\n    pub _address: u8,\n    pub y: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c,
        [
            "{\"address_and\", NULL, sizeof(struct address_and), _Alignof(struct address_and), 0},",
            "{\"address_and\", \"y\", 0, 0, offsetof(struct address_and, y)},",
        ]
    );
}

#[test]
fn a_field_that_opens_with_an_underscore_or_names_bindgen_has_no_row() {
    let bindings = "pub struct f {\n    pub _private: u8,\n    pub _bitfield_1: u8,\n    \
                    pub x_bindgen_y: u8,\n    pub kept: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        ["{\"f\", \"kept\", 0, 0, offsetof(struct f, kept)},"]
    );
}

#[test]
fn a_keyword_field_drops_its_trailing_underscore_in_c_alone() {
    let bindings = "pub struct k {\n    pub type_: u8,\n    pub gen_: u8,\n    pub plain_: u8,\n    \
                    pub fn__: u8,\n}\n";
    let (c, rust) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[1..],
        [
            "{\"k\", \"type_\", 0, 0, offsetof(struct k, type)},",
            "{\"k\", \"gen_\", 0, 0, offsetof(struct k, gen)},",
            "{\"k\", \"plain_\", 0, 0, offsetof(struct k, plain_)},",
            "{\"k\", \"fn__\", 0, 0, offsetof(struct k, fn__)},",
        ]
    );
    assert_eq!(
        rust[1],
        "(\"k\", Some(\"type_\"), 0, 0, offset_of!(k, type_)),"
    );
    let keywords = [
        "type", "match", "ref", "mod", "fn", "use", "impl", "loop", "move", "box", "where", "priv",
        "crate", "gen",
    ];
    let fields: String = keywords
        .iter()
        .map(|word| format!("    pub {word}_: u8,\n"))
        .collect();
    let (c, _) = layout(&format!("pub struct k {{\n{fields}}}\n"), NO_ENUM);
    let rows = keywords
        .iter()
        .map(|word| format!("{{\"k\", \"{word}_\", 0, 0, offsetof(struct k, {word})}},"));
    assert!(c[1..].iter().cloned().eq(rows), "{c:#?}");
}

#[test]
fn a_repeated_name_keeps_its_first_place_and_its_last_body() {
    let bindings = "pub struct r {\n    pub first: u8,\n}\npub struct s {\n    pub x: u8,\n}\n\
                    pub union r {\n    pub second: u8,\n}\n";
    let (c, _) = layout(bindings, NO_ENUM);
    assert_eq!(
        c[..2],
        [
            "{\"r\", NULL, sizeof(union r), _Alignof(union r), 0},",
            "{\"r\", \"second\", 0, 0, offsetof(union r, second)},",
        ]
    );
    assert_eq!(c.len(), 4);
}

#[test]
fn an_enum_row_follows_every_structure_row_where_the_pattern_matches_the_whole_alias() {
    let bindings = "pub type shade_dark = u32;\npub type shade_light = u32;\npub type hue = u32;\n\
                    pub type shade_empty = ;\npub struct s {\n    pub x: u8,\n}\n";
    let (c, rust) = layout(bindings, "^(shade_.*|h)$");
    assert_eq!(
        c[2..],
        [
            "{\"shade_dark\", NULL, sizeof(enum shade_dark), _Alignof(enum shade_dark), 0},",
            "{\"shade_light\", NULL, sizeof(enum shade_light), _Alignof(enum shade_light), 0},",
        ]
    );
    assert_eq!(
        rust[2],
        "(\"shade_dark\", None, size_of::<shade_dark>(), align_of::<shade_dark>(), 0),"
    );
}

#[test]
fn a_member_that_leads_back_to_a_type_on_its_path_is_one_line_and_exit_1() {
    let bindings = "pub struct a {\n    pub __bindgen_anon_1: b,\n}\npub struct b {\n    pub x: u8,\n    \
                    pub __bindgen_anon_1: a,\n}\n";
    let (code, stderr, c, rust) = layout_at(bindings, NO_ENUM, "layout.inc", "layout_table.rs");
    assert_eq!(
        (code, stderr.as_str()),
        (
            1,
            "layout_table: the member __bindgen_anon_1.__bindgen_anon_1 of a leads back to a\n"
        )
    );
    assert_eq!((c, rust), (None, None));
    let twice = "pub struct a {\n    pub __bindgen_anon_1: b,\n    pub __bindgen_anon_2: b,\n}\n\
                 pub struct b {\n    pub x: u8,\n}\n";
    let (c, _) = layout(twice, NO_ENUM);
    assert_eq!(
        c[1..3],
        [
            "{\"a\", \"__bindgen_anon_1.x\", 0, 0, offsetof(struct a, x)},",
            "{\"a\", \"__bindgen_anon_2.x\", 0, 0, offsetof(struct a, x)},",
        ]
    );
    let acyclic = bindings.replace("__bindgen_anon_1: a,", "__bindgen_anon_1: c,");
    let (c, _) = layout(&acyclic, NO_ENUM);
    assert_eq!(
        c[1],
        "{\"a\", \"__bindgen_anon_1.x\", 0, 0, offsetof(struct a, x)},"
    );
}

#[test]
fn the_c_table_stays_where_the_rust_table_cannot_be_written() {
    let bindings = "pub struct s {\n    pub x: u8,\n}\n";
    let (code, stderr, c, rust) = layout_at(bindings, NO_ENUM, "layout.inc", "absent/table.rs");
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("layout_table: cannot write the layout tables: "),
        "{stderr}"
    );
    assert!(c.unwrap().contains("offsetof(struct s, x)"));
    assert_eq!(rust, None);
    let (code, _, c, rust) = layout_at(bindings, NO_ENUM, "absent/layout.inc", "layout_table.rs");
    assert_eq!((code, c, rust), (1, None, None));
}

fn regenerate_pattern(variable: &str, wrapped: &str) -> String {
    let script = fs::read_to_string(crate_dir().join("regenerate.sh")).unwrap();
    assert!(script.contains(wrapped), "regenerate.sh holds no {wrapped}");
    let (first, more) = (format!("{variable}='"), format!("{variable}+='"));
    let assigns = |line: &&str| {
        line.strip_prefix(variable)
            .is_some_and(|rest| rest.starts_with('=') || rest.starts_with("+="))
    };
    let lines: Vec<&str> = script
        .lines()
        .map(str::trim_start)
        .filter(assigns)
        .collect();
    let again = lines.iter().skip(1).find(|line| !line.starts_with(&more));
    assert!(
        again.is_none(),
        "regenerate.sh assigns {variable} again: {again:?}"
    );
    let parts: String = lines
        .iter()
        .map(|line| {
            let part = line.strip_prefix(&first).or(line.strip_prefix(&more));
            let part = part.and_then(|part| part.strip_suffix('\''));
            part.unwrap_or_else(|| panic!("the case reads no line of the form {line}"))
        })
        .collect();
    assert!(!parts.is_empty(), "regenerate.sh composes no {variable}");
    format!("^({parts})$")
}

#[test]
fn both_patterns_regenerate_sh_composes_compile_and_match_a_name_of_their_lists() {
    let enums = "\"$out/layout_table.rs\" \"^($enums)$\"\n";
    let vars = "\nvars_re=\"^($vars)$\"\n";
    let script = fs::read_to_string(crate_dir().join("regenerate.sh")).unwrap();
    let launch = "\n\"$work/macro_closure\" \"$pp/all.h\" \"$pp/bindings.h\" \"$vars_re\" \\\n";
    assert!(
        script.contains(launch),
        "regenerate.sh starts macro_closure otherwise"
    );
    for (variable, wrapped, name, other) in [
        (
            "vars",
            vars,
            "RTE_ETH_RX_OFFLOAD_CHECKSUM",
            "RTE_ETH_RX_OFFLOAD",
        ),
        (
            "enums",
            enums,
            "spdk_nvme_reservation_type",
            "spdk_nvme_reservation_types",
        ),
    ] {
        let pattern = Pattern::compile(&regenerate_pattern(variable, wrapped)).unwrap();
        assert!(pattern.full_match(name), "{variable} on {name}");
        assert!(!pattern.full_match(other), "{variable} on {other}");
    }
}

#[test]
fn every_committed_output_s_tables_are_the_program_s_tables_of_its_bindings() {
    let outputs = crate_dir().join("src/generated/outputs");
    let mut checked = 0;
    for output in fs::read_dir(outputs).unwrap() {
        let output = output.unwrap().path();
        let bindings = fs::read_to_string(output.join("bindings.rs")).unwrap();
        let enums = regenerate_pattern("enums", "\"^($enums)$\"\n");
        let (code, stderr, c, rust) = layout_at(&bindings, &enums, "layout.inc", "table");
        assert_eq!((code, stderr.as_str()), (0, ""), "{}", output.display());
        let committed = fs::read_to_string(output.join("layout.inc")).unwrap();
        assert!(
            c.as_deref() == Some(committed.as_str()),
            "{}",
            output.display()
        );
        let unformatted = |table: String| {
            let tokens: String = table.split(is_space).collect();
            tokens.replace(",)", ")")
        };
        let committed = fs::read_to_string(output.join("layout_table.rs")).unwrap();
        assert!(
            unformatted(rust.unwrap()) == unformatted(committed),
            "{}",
            output.display()
        );
        checked += 1;
    }
    assert!(checked > 0, "src/generated/outputs holds no output");
}

/// Compiles `native/<stem>.rs` into `dir` with the line `regenerate.sh` compiles it with, and
/// asserts a build with no warning.
fn compiled(dir: &Path, stem: &str) -> PathBuf {
    let binary = dir.join(stem);
    let script = fs::read_to_string(crate_dir().join("regenerate.sh")).unwrap();
    let line = format!("\nrustc --edition 2024 -o \"$work/{stem}\" native/{stem}.rs\n");
    assert!(
        script.contains(&line),
        "regenerate.sh compiles {stem} otherwise"
    );
    let built = Command::new(env!("SPDK_SYS_RUSTC"))
        .current_dir(crate_dir())
        .args(["--edition", "2024", "-o"])
        .arg(&binary)
        .arg(format!("native/{stem}.rs"))
        .output()
        .unwrap();
    let warnings = String::from_utf8_lossy(&built.stderr);
    assert!(
        built.status.success() && built.stderr.is_empty(),
        "{stem}: {warnings}"
    );
    binary
}

#[test]
fn both_programs_compile_as_regenerate_sh_compiles_them_and_hold_a_recorded_row_of_each_exit() {
    let dir = scratch("compiled");
    for (stem, rows) in [
        ("macro_closure", &["case-empty-allowlist", "case-kept"][..]),
        ("layout_table", &["layout-cycle", "layout-rules"][..]),
    ] {
        let binary = compiled(&dir, stem);
        for row in rows {
            let row = rows_dir().join(row);
            let problems = row_problems(&row, Some(&binary));
            assert!(problems.is_empty(), "{}: {problems:#?}", row.display());
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_latin_1_row_runs_the_compiled_closure_under_the_locale_its_env_file_names() {
    let row = rows_dir().join("locale-latin-1");
    let env = String::from_utf8(row_file(&row, "env").unwrap()).unwrap();
    let (key, locale) = env.trim().split_once('=').unwrap();
    let charmap = Command::new("locale")
        .arg("charmap")
        .env(key, locale)
        .output()
        .unwrap();
    let charmap = String::from_utf8_lossy(&charmap.stdout);
    assert!(
        charmap.trim() == "ISO-8859-1",
        "this host lacks the locale {locale}, which the row locale-latin-1 runs under"
    );
    let dir = scratch("latin-1");
    let problems = row_problems(&row, Some(&compiled(&dir, "macro_closure")));
    assert!(problems.is_empty(), "{problems:#?}");
    fs::remove_dir_all(&dir).unwrap();
}

fn bytes_at(path: &Path) -> Option<Vec<u8>> {
    match fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("cannot read {}: {error}", path.display()),
    }
}

/// Starts `launcher` with `program` and `args` behind it in `dir`, with an empty signal mask and
/// `SHELLOPTS` removed from its environment, and returns the exit code (a signal as its
/// negative number) and standard error.
fn launched(dir: &Path, launcher: &[&str], program: &Path, args: &[&str]) -> (Option<i32>, String) {
    unsafe extern "C" {
        fn sigprocmask(how: c_int, set: *const [u64; 16], old: *mut [u64; 16]) -> c_int;
    }
    const SIG_SETMASK: c_int = 2;
    let mut command = Command::new(launcher[0]);
    command
        .current_dir(dir)
        .args(&launcher[1..])
        .arg(program)
        .args(args)
        .env_remove("SHELLOPTS");
    let unblocked = || {
        // SAFETY: the 128 zero bytes of `[0; 16]` are an empty Linux `sigset_t`, and
        // `sigprocmask` takes a null `old`.
        match unsafe { sigprocmask(SIG_SETMASK, &[0; 16], std::ptr::null_mut()) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    // SAFETY: `unblocked` runs in the forked child ahead of `exec` and calls `sigprocmask`
    // with a stack-allocated signal set. `sigprocmask` is async-signal-safe; on failure,
    // `unblocked` returns `io::Error::last_os_error()`, which allocates nothing.
    let ran = unsafe { command.pre_exec(unblocked) }.output().unwrap();
    assert!(
        ran.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&ran.stdout)
    );
    let code = ran
        .status
        .code()
        .or(ran.status.signal().map(|signal| -signal));
    (code, String::from_utf8(ran.stderr).unwrap())
}

fn is_prefix(part: Option<&[u8]>, whole: &[u8]) -> bool {
    part.is_some_and(|part| !part.is_empty() && part.len() < whole.len() && whole.starts_with(part))
}

#[test]
fn a_file_size_limit_leaves_a_prefix_of_each_table_and_a_cannot_write_line() {
    let dir = scratch("file-size");
    let layout = compiled(&dir, "layout_table");
    let rules = rows_dir().join("layout-rules");
    let full_c = fs::read(rules.join("out/layout.inc")).unwrap();
    let full_rust = fs::read(rules.join("out/layout_table")).unwrap();
    assert!(full_c.len() < 2560 && 2560 < full_rust.len());
    let run = |launcher: &[&str], c: &str, rust: &str| {
        let run = scratch("file-size-run");
        fs::copy(rules.join("in/bindings"), run.join("bindings")).unwrap();
        let pattern = "^(color|shade_.*)$";
        let (code, stderr) = launched(&run, launcher, &layout, &["bindings", c, rust, pattern]);
        let (c, rust) = (bytes_at(&run.join("c")), bytes_at(&run.join("rust")));
        fs::remove_dir_all(&run).unwrap();
        (code, stderr, c, rust)
    };
    let ignored = |bytes: &'static str| ["env", "--ignore-signal=XFSZ", "prlimit", bytes, "--"];
    let too_large = "layout_table: cannot write the layout tables: File too large (os error 27)\n";
    let (code, stderr, c, rust) = run(&ignored("--fsize=512"), "c", "rust");
    assert_eq!((code, stderr.as_str(), &rust), (Some(1), too_large, &None));
    assert!(is_prefix(c.as_deref(), &full_c), "{c:?}");
    let (code, stderr, _, rust) = run(&ignored("--fsize=512"), "/dev/null", "rust");
    assert_eq!((code, stderr.as_str()), (Some(1), too_large));
    assert!(is_prefix(rust.as_deref(), &full_rust), "{rust:?}");
    let (code, stderr, c, rust) = run(&ignored("--fsize=2560"), "c", "rust");
    assert_eq!(
        (code, stderr.as_str(), &c),
        (Some(1), too_large, &Some(full_c.clone()))
    );
    assert!(is_prefix(rust.as_deref(), &full_rust), "{rust:?}");
    let default = [
        "env",
        "--default-signal=XFSZ",
        "prlimit",
        "--fsize=512",
        "--",
    ];
    let (code, stderr, c, rust) = run(&default, "c", "rust");
    assert_eq!((code, stderr.as_str(), &rust), (Some(-25), "", &None));
    assert!(is_prefix(c.as_deref(), &full_c), "{c:?}");
    let (code, stderr, c, rust) = run(&["env"], "c", "rust");
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!((c, rust), (Some(full_c), Some(full_rust)));
    let closure = compiled(&dir, "macro_closure");
    let header: String = std::iter::once("#define WANT 1\n".to_string())
        .chain((0..100).map(|at| format!("int padding_{at};\n")))
        .collect();
    fs::write(dir.join("all.h"), &header).unwrap();
    let args = [
        "all.h", "kept.h", "^(WANT)$", "cc", "-E", "-P", "-w", "-x", "c", "-",
    ];
    let (code, stderr) = launched(&dir, &ignored("--fsize=512"), &closure, &args);
    let line = "macro_closure: cannot write kept.h: File too large (os error 27)\n";
    assert_eq!((code, stderr.as_str()), (Some(1), line));
    let kept = bytes_at(&dir.join("kept.h"));
    assert!(is_prefix(kept.as_deref(), header.as_bytes()), "{kept:?}");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_status_lost_to_an_ignored_sigchld_is_one_line_and_exit_1() {
    let dir = scratch("lost-status");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let args = [
        "all.h", "kept.h", "^(WANT)$", "cc", "-E", "-P", "-w", "-x", "c", "-",
    ];
    let run = |launcher: &[&str]| {
        let (code, stderr) = launched(&dir, launcher, &closure, &args);
        let kept = bytes_at(&dir.join("kept.h"));
        let _ = fs::remove_file(dir.join("kept.h"));
        (code, stderr, kept)
    };
    let lost =
        "macro_closure: cannot wait for the preprocessor: No child processes (os error 10)\n";
    let ignored = run(&["env", "--ignore-signal=CHLD"]);
    assert_eq!(ignored, (Some(1), lost.to_string(), None));
    let default = run(&["env", "--default-signal=CHLD"]);
    let header = Some(b"#define WANT 1\n".to_vec());
    assert_eq!(default, (Some(0), String::new(), header));
    fs::remove_dir_all(&dir).unwrap();
}

/// Each run's address space holds the input, the parsed entries, the compiled pattern and one
/// row at a time: under 128 MiB, a 4 MiB alias against 128 nested groups and a table of 100,000
/// rows of 2 KB each.
#[test]
fn the_layout_program_runs_within_an_address_space_below_its_tables_and_its_name_buffers() {
    let dir = scratch("address-space");
    let layout = compiled(&dir, "layout_table");
    let limit = ["prlimit", "--as=134217728", "--"];
    let alias = "x".repeat(4 << 20);
    fs::write(dir.join("alias.rs"), format!("pub type {alias} = u32;\n")).unwrap();
    let nested = format!("{}x.*{}", "(".repeat(128), ")".repeat(128));
    let args = ["alias.rs", "alias.inc", "/dev/null", &nested];
    assert_eq!(
        launched(&dir, &limit, &layout, &args),
        (Some(0), String::new())
    );
    let c = fs::read_to_string(dir.join("alias.inc")).unwrap();
    assert!(c.contains(&format!("\t{{\"{alias}\", NULL, sizeof(enum {alias}),")));
    let name = "n".repeat(1000);
    let fields: String = (0..100_000)
        .map(|at| format!("    pub f{at}: u8,\n"))
        .collect();
    let wide = format!("pub struct {name} {{\n{fields}}}\n");
    fs::write(dir.join("wide.rs"), wide).unwrap();
    let args = ["wide.rs", "/dev/null", "/dev/null", "^()$"];
    assert_eq!(
        launched(&dir, &limit, &layout, &args),
        (Some(0), String::new())
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_name_that_continues_outside_ascii_is_refused_at_its_item_member_or_alias_line() {
    let refused = |bindings: &str, enums: &str, line: usize| {
        let (code, stderr, c, rust) = layout_at(bindings, enums, "layout.inc", "layout_table.rs");
        let tail = format!(": line {line}: a name or a number continues outside ASCII\n");
        assert!(code == 1 && stderr.ends_with(&tail), "{bindings}: {stderr}");
        assert_eq!((c, rust), (None, None), "{bindings}");
    };
    let plain = "pub struct s {\n    pub a: u8,\n}\n";
    refused(
        "pub struct s {\n    pub a: u8,\n    pub naïve: u8,\n}\n",
        NO_ENUM,
        3,
    );
    refused(
        &format!("{plain}pub union café {{\n    pub b: u8,\n}}\n"),
        NO_ENUM,
        4,
    );
    refused(&format!("{plain}pub type café = u32;\n"), "^(caf.*)$", 4);
    let tables = layout(plain, "^(caf.*)$");
    for prose in [
        format!("{plain}// pub union café of the guide\n// pub type café is one word\n"),
        "pub struct s {\n    /// pub struct café {\n    pub a: u8,\n}\n".to_string(),
        format!("{plain}// pub struct café {{\n"),
        format!("{plain}    pub naïve: u8,\n"),
        format!("{plain}pub struct __hidden {{\n    pub naïve: u8,\n}}\n"),
        format!("{plain}pub type café = ;\n"),
        format!("{plain}pub type café = u32\n"),
    ] {
        assert_eq!(layout(&prose, "^(caf.*)$"), tables, "{prose}");
    }
    refused(
        &format!("{plain}pub type café = \n    u32;\n"),
        "^(caf.*)$",
        4,
    );
}

#[test]
fn cycle_depth_and_group_bounds_count_the_open_path_alone() {
    let cycle = "pub struct a {\n    pub __bindgen_anon_1: b,\n}\npub struct b {\n    pub x: u8,\n    \
                 pub __bindgen_anon_1: c,\n}\npub struct c {\n    pub __bindgen_anon_1: b,\n}\n";
    let (code, stderr, c, rust) = layout_at(cycle, NO_ENUM, "layout.inc", "layout_table.rs");
    let line = "layout_table: the member __bindgen_anon_1.__bindgen_anon_1.__bindgen_anon_1 of a \
                leads back to b\n";
    assert_eq!((code, stderr.as_str(), c, rust), (1, line, None, None));
    let siblings: String = (0..1000)
        .map(|at| format!("    pub __bindgen_anon_{at}: b,\n"))
        .collect();
    let wide = format!("pub struct a {{\n{siblings}}}\npub struct b {{\n    pub x: u8,\n}}\n");
    let (c, _) = layout(&wide, NO_ENUM);
    assert_eq!(c.len(), 1 + 1000 + 2);
    assert_eq!(
        c[1000],
        "{\"a\", \"__bindgen_anon_999.x\", 0, 0, offsetof(struct a, x)},"
    );
    let groups = "(A)".repeat(200);
    let pattern = Pattern::compile(&groups).unwrap();
    assert!(pattern.full_match(&"A".repeat(200)));
    assert!(!pattern.full_match(&"A".repeat(199)));
}

/// Copies the row `layout-rules` into a scratch row, lets `change` alter the copy, and returns
/// the problems `row_problems` reports for it.
fn changed_row_problems(change: impl FnOnce(&Path)) -> Vec<String> {
    let row = scratch("changed-row");
    let rules = rows_dir().join("layout-rules");
    for part in ["in", "out"] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(row.join(part))
            .unwrap();
        for entry in fs::read_dir(rules.join(part)).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), row.join(part).join(entry.file_name())).unwrap();
        }
    }
    for name in ["args", "exit", "stderr", "left"] {
        fs::copy(rules.join(name), row.join(name)).unwrap();
    }
    change(&row);
    let problems = row_problems(&row, None);
    fs::remove_dir_all(&row).unwrap();
    problems
}

#[test]
fn the_row_comparison_reports_a_changed_byte_a_changed_listing_and_a_changed_exit() {
    assert_eq!(changed_row_problems(|_| {}), Vec::<String>::new());
    let byte = changed_row_problems(|row| {
        let table = row.join("out/layout.inc");
        let mut bytes = fs::read(&table).unwrap();
        bytes[0] ^= 1;
        fs::write(table, bytes).unwrap();
    });
    assert_eq!(
        byte,
        ["\"layout.inc\" holds other bytes than the row records"]
    );
    let listing = changed_row_problems(|row| {
        fs::write(row.join("left"), "bindings\nlayout.inc\n").unwrap();
    });
    assert!(
        listing.iter().any(|problem| problem.starts_with("left ")),
        "{listing:?}"
    );
    let exit = changed_row_problems(|row| fs::write(row.join("exit"), "1\n").unwrap());
    assert!(
        exit.iter().any(|problem| problem.starts_with("exit ")),
        "{exit:?}"
    );
    let kept = changed_row_problems(|row| {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(row.join("program"))
            .unwrap();
        fs::write(
            row.join("program/left"),
            fs::read(row.join("left")).unwrap(),
        )
        .unwrap();
    });
    assert_eq!(kept, Vec::<String>::new());
}

/// Answers each write with the next of `answers`, last first, and writes to `pipe` once they are
/// used up.
struct Scripted {
    pipe: io::PipeWriter,
    answers: Vec<io::Result<usize>>,
}

impl io::Write for Scripted {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.answers.pop() {
            Some(answer) => answer,
            None => self.pipe.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl AsRawFd for Scripted {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.pipe.as_raw_fd()
    }
}

/// Runs `exchanged` on `input` with `answers` for its first writes and both streams at their
/// ends, and returns the result of the write with the bytes the input's pipe received.
fn fed(answers: Vec<io::Result<usize>>, input: &[u8]) -> (Result<(), String>, Vec<u8>) {
    let (mut unread, pipe) = io::pipe().unwrap();
    let reader = std::thread::spawn(move || {
        let mut received = Vec::new();
        io::Read::read_to_end(&mut unread, &mut received).unwrap();
        received
    });
    let ended = [io::pipe().unwrap().0, io::pipe().unwrap().0];
    let stdin = Scripted { pipe, answers };
    let exchange = macro_closure::exchanged(stdin, input, ended, 100);
    let whole = [Ok(String::new()), Ok(String::new())];
    assert_eq!((exchange.read, exchange.cut), (whole, false));
    (exchange.fed, reader.join().unwrap())
}

#[test]
fn a_write_to_the_preprocessor_fails_on_every_error_but_a_broken_pipe() {
    let input = b"#define WANT 1\n";
    let kind = |kind: io::ErrorKind| vec![Err(kind.into())];
    assert_eq!(
        fed(kind(io::ErrorKind::BrokenPipe), input),
        (Ok(()), Vec::new())
    );
    let (failed, received) = fed(kind(io::ErrorKind::InvalidInput), input);
    let failed = failed.unwrap_err();
    assert!(
        failed.starts_with("cannot write to the preprocessor: "),
        "{failed}"
    );
    assert_eq!(received, b"");
    let zero = "cannot write to the preprocessor: failed to write whole buffer".to_string();
    assert_eq!(fed(vec![Ok(0)], input), (Err(zero), Vec::new()));
    assert_eq!(
        fed(kind(io::ErrorKind::Interrupted), input),
        (Ok(()), input.to_vec())
    );
}

/// The input spans 25 writes of 4,096 bytes and a last one of 1,000, and its bytes repeat with
/// a period of 251, which divides no write's length.
#[test]
fn an_input_of_many_writes_reaches_the_preprocessor_whole_and_in_order() {
    let input: Vec<u8> = (0..103_400u32).map(|at| (at % 251) as u8).collect();
    assert_eq!(fed(Vec::new(), &input), (Ok(()), input));
}

#[test]
fn a_text_with_no_carriage_return_keeps_the_buffer_it_was_decoded_from() {
    let bytes = b"#define WANT 1\n".to_vec();
    let at = bytes.as_ptr();
    let text = decoded(bytes).unwrap();
    assert_eq!((text.as_str(), text.as_ptr()), ("#define WANT 1\n", at));
    assert_eq!(decoded(b"a\r\nb\rc".to_vec()).as_deref(), Ok("a\nb\nc"));
    assert_eq!(
        decoded(b"a\xff".to_vec()),
        Err("its bytes from offset 1 on are not UTF-8".to_string())
    );
}

#[test]
fn a_refusal_that_shows_an_argument_with_a_line_break_stays_one_line() {
    let dir = scratch("one-line");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    fs::write(
        dir.join("a\nb.rs"),
        "pub struct café {\n    pub x: u8,\n}\n",
    )
    .unwrap();
    let file = |name: &str| dir.join(name).into_os_string();
    let pattern = OsString::from("^(WA\nNT$");
    let closure = [file("all.h"), file("kept.h"), pattern.clone(), "cc".into()];
    let layout = [file("all.h"), file("c"), file("rust"), pattern];
    let continued = [file("a\nb.rs"), file("c"), file("rust"), NO_ENUM.into()];
    for (program, args, opening) in [
        (
            "macro_closure",
            &closure,
            "macro_closure: cannot read the pattern ^(WA\\nNT$: ",
        ),
        (
            "layout_table",
            &layout,
            "layout_table: cannot read the pattern ^(WA\\nNT$: ",
        ),
        ("layout_table", &continued, "layout_table: "),
    ] {
        let (code, stderr) = started(program, args, LIMIT);
        assert!(code == 1 && stderr.starts_with(opening), "{stderr:?}");
        assert_eq!(stderr.matches('\n').count(), 1, "{stderr:?}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

fn closure_on(header: &str) -> (u8, String) {
    let dir = scratch("closure");
    fs::write(dir.join("all.h"), header).unwrap();
    let file = |name: &str| dir.join(name).into_os_string();
    let mut args = vec![file("all.h"), file("kept.h"), "^(WANT)$".into()];
    args.extend(["cc", "-E", "-P", "-w", "-x", "c", "-"].map(OsString::from));
    let (code, stderr) = started("macro_closure", &args, LIMIT);
    let stderr = stderr.replace(&format!("{}/", dir.display()), "");
    fs::remove_dir_all(&dir).unwrap();
    (code, stderr)
}

#[test]
fn the_closure_refuses_a_name_or_number_outside_ascii_where_it_reads_one() {
    let refused = |line: usize| {
        let tail = "a name or a number continues outside ASCII";
        (1, format!("macro_closure: all.h: line {line}: {tail}\n"))
    };
    for (header, line) in [
        ("#define WANT 1\n# ٣ \"x.h\"\n", 2),
        ("#define WANT 1\n# 1٣ \"x.h\"\n", 2),
        ("#define WANT 1\n#define WANTé 2\n", 2),
        ("#define WANT 1\n#undef WANTé\n", 2),
        ("#define WANT 1\n#pragmaé pack\n", 2),
        ("#define FOO 1\n#define WANT FOOé\n", 2),
        ("#define FOO 1\n#define WANT XéFOO\n", 2),
        ("#define FOO 1\n#define WANT _1é2FOO\n", 2),
        ("#define WANT __COUNTER__é\n", 1),
        ("#define WANT 1\n#define PACK 2\n#pragma pack(PACKé)\n", 3),
    ] {
        assert_eq!(closure_on(header), refused(line), "{header}");
    }
    for header in [
        "#define WANT 1\n# ©\n",
        "#define WANT 1\n# © \"x.h\n",
        "#define WANT \"A©B\"\n",
        "#define WANT \"AéB\"\n",
        "#define FOO 1\n#define WANT éFOO\n",
        "#define FOO 1\n#define UNUSED FOOé\n#define WANT 2\n",
        "#define WANT 1\n#pragma pack(UNDEFé)\n",
        "#define é 1\n#define WANT 2\n",
    ] {
        assert_eq!(closure_on(header), (0, String::new()), "{header}");
    }
}

struct Pipe {
    reader: io::PipeReader,
    fails: bool,
}

impl io::Read for Pipe {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.fails {
            true => Err(io::ErrorKind::Other.into()),
            false => self.reader.read(buffer),
        }
    }
}

impl AsRawFd for Pipe {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.reader.as_raw_fd()
    }
}

type Writer = Box<dyn FnOnce(io::PipeWriter) -> io::Result<()> + Send>;

/// Runs `exchanged` with no input on two pipes with a bound of 100, the first failing its reads
/// where `fails`, while each writer runs on its own thread. After `exchanged` returns, `piped`
/// sends `()` through `parked` before joining the writers. `piped` returns the two texts,
/// whether `exchanged` cut the exchange, and the kind of each writer's error.
fn piped(
    writers: [Writer; 2],
    fails: bool,
    parked: std::sync::mpsc::Sender<()>,
) -> (
    [Result<String, String>; 2],
    bool,
    Vec<Option<io::ErrorKind>>,
) {
    let mut readers = Vec::new();
    let mut threads = Vec::new();
    for (at, write) in writers.into_iter().enumerate() {
        let (reader, writer) = io::pipe().unwrap();
        readers.push(Pipe {
            reader,
            fails: fails && at == 0,
        });
        threads.push(std::thread::spawn(move || write(writer)));
    }
    let pipes: [Pipe; 2] = readers.try_into().ok().unwrap();
    let (_unread, stdin) = io::pipe().unwrap();
    let (sent, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(macro_closure::exchanged(stdin, b"", pipes, 100)));
    let read = read.recv_timeout(std::time::Duration::from_secs(60));
    let exchange = read.expect("exchanged returns within 60 s");
    assert_eq!(exchange.fed, Ok(()));
    let _ = parked.send(());
    let ends = threads
        .into_iter()
        .map(|thread| thread.join().unwrap().err().map(|error| error.kind()))
        .collect();
    (exchange.read, exchange.cut, ends)
}

#[test]
fn both_pipes_are_read_to_their_ends_and_close_together_past_the_drain_bound() {
    let past = || Err("it holds more than 100 bytes".to_string());
    let row = "\"WANT\" 1\n";
    let payload = |mut pipe: io::PipeWriter| io::Write::write_all(&mut pipe, &[b' '; 3_000_000]);
    let rows = move |mut pipe: io::PipeWriter| io::Write::write_all(&mut pipe, row.as_bytes());
    let endless = |mut pipe: io::PipeWriter| -> io::Result<()> {
        loop {
            io::Write::write_all(&mut pipe, &[b' '; 1 << 16])?;
        }
    };
    let (sender, _) = std::sync::mpsc::channel();
    let whole = vec![None, None];
    let read = piped([Box::new(payload), Box::new(rows)], false, sender.clone());
    assert_eq!(read, ([past(), Ok(row.to_string())], false, whole.clone()));
    let read = piped([Box::new(rows), Box::new(payload)], false, sender.clone());
    assert_eq!(read, ([Ok(row.to_string()), past()], false, whole.clone()));
    let sized = |size: usize| -> Writer {
        Box::new(move |mut pipe: io::PipeWriter| io::Write::write_all(&mut pipe, &vec![b'w'; size]))
    };
    let read = piped([sized(100), sized(101)], false, sender.clone());
    assert_eq!(read, ([Ok("w".repeat(100)), past()], false, whole.clone()));
    let read = piped([sized(101), sized(100)], false, sender);
    assert_eq!(read, ([past(), Ok("w".repeat(100))], false, whole));
    for (first, fails, want) in [
        (Box::new(endless) as Writer, false, past()),
        (
            Box::new(payload) as Writer,
            true,
            Err("other error".to_string()),
        ),
    ] {
        let (parked, heard) = std::sync::mpsc::channel();
        let park = move |mut pipe: io::PipeWriter| {
            heard.recv().unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                io::Write::write_all(&mut pipe, b"x")?;
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Ok(())
        };
        let read = piped([first, Box::new(park)], fails, parked);
        let closed = vec![Some(io::ErrorKind::BrokenPipe); 2];
        assert_eq!(read, ([want, Ok(String::new())], true, closed));
    }
}

#[test]
fn a_preprocessor_that_writes_without_end_is_stopped_at_the_drain_bound() {
    let dir = scratch("endless");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let child = "cat >/dev/null; exec yes";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", child];
    let past = format!(
        "macro_closure: cannot read the preprocessor's standard output: it holds more than {LIMIT} \
         bytes\n"
    );
    let ran = launched(&dir, &["timeout", "30"], &closure, &args);
    assert_eq!(ran, (Some(1), past));
    assert!(!dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_preprocessor_gets_sigxfsz_at_its_default_where_the_starter_ignores_it() {
    let dir = scratch("xfsz");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let child = "kill -XFSZ $$; cat >/dev/null; printf '\"WANT\" 1\\n'";
    let ignored = ["env", "--ignore-signal=XFSZ", "prlimit", "--core=0", "--"];
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", child];
    let failed = "macro_closure: the preprocessor failed: \n".to_string();
    assert_eq!(launched(&dir, &ignored, &closure, &args), (Some(1), failed));
    assert!(!dir.join("kept.h").exists());
    let kept = Command::new("env")
        .args(["--ignore-signal=XFSZ", "sh", "-c", child])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        (kept.status.code(), kept.stdout),
        (Some(0), b"\"WANT\" 1\n".to_vec())
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// A library for `LD_PRELOAD` whose `close` closes the descriptor through the C library and then
/// returns -1 with `EIO` where the descriptor names the path in `FAIL_CLOSE`.
const FAILING_CLOSE: &str = r#"
use std::ffi::{c_char, c_int, c_void};
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn __errno_location() -> *mut c_int;
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn close(fd: c_int) -> c_int {
    let link = std::fs::read_link(format!("/proc/self/fd/{fd}"));
    let failing = std::env::var_os("FAIL_CLOSE")
        .is_some_and(|path| link.is_ok_and(|link| link.into_os_string() == path));
    let next = unsafe { dlsym(-1isize as *mut c_void, c"close".as_ptr()) };
    let next: unsafe extern "C" fn(c_int) -> c_int = unsafe { std::mem::transmute(next) };
    let closed = unsafe { next(fd) };
    if failing {
        unsafe { *__errno_location() = 5 };
        return -1;
    }
    closed
}
"#;

/// Writes `source` as `<stem>.rs` in `dir`, compiles it with `--crate-type <kind>` into
/// `lib<stem>.so` for a `cdylib` and into `<stem>` for any other kind, and returns that path.
fn built(dir: &Path, kind: &str, stem: &str, source: &str) -> PathBuf {
    let file = format!("{stem}.rs");
    let output = match kind {
        "cdylib" => format!("lib{stem}.so"),
        _ => stem.to_string(),
    };
    fs::write(dir.join(&file), source).unwrap();
    let built = Command::new(env!("SPDK_SYS_RUSTC"))
        .current_dir(dir)
        .args(["--edition", "2024", "--crate-type", kind, "-o"])
        .args([&output, &file])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    dir.join(output)
}

#[test]
fn a_failed_close_of_an_input_is_a_cannot_read_line_and_exit_1_in_both_programs() {
    // The case's directories stand in a root whose name holds a space and a colon, at which the
    // loader splits `LD_PRELOAD` as a list. The library loads by a path that holds neither: the
    // path from a run's directory, which stands beside the library's in that root, with names
    // that are a fixed label, the process's id, a count and the library's own.
    let tree = scratch("failed-close");
    let (judged, root) = (OnceLock::new(), tree.join("a b:c"));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let dir = scratch_under(&judged, &root, "library");
    let preload = built(&dir, "cdylib", "failing_close", FAILING_CLOSE);
    let preload = Path::new("..").join(preload.strip_prefix(&root).unwrap());
    let stand_in = ": >started; cat >/dev/null; printf '\"WANT\" 1\\n'";
    let mut runs = Vec::new();
    for (stem, input, args) in [
        (
            "macro_closure",
            "all.h",
            vec!["all.h", "kept.h", "^(WANT)$", "sh", "-c", stand_in],
        ),
        (
            "layout_table",
            "bindings.rs",
            vec!["bindings.rs", "c", "rust", "^()$"],
        ),
    ] {
        let program = compiled(&dir, stem);
        for failing in [input, "absent"] {
            let run = scratch_under(&judged, &root, "run");
            fs::write(run.join("all.h"), "#define WANT 1\n").unwrap();
            fs::write(
                run.join("bindings.rs"),
                "pub struct s {\n    pub a: u8,\n}\n",
            )
            .unwrap();
            let path = fs::canonicalize(&run).unwrap().join(failing);
            let ran = Command::new(&program)
                .current_dir(&run)
                .args(&args)
                .env("LD_PRELOAD", &preload)
                .env("FAIL_CLOSE", path)
                .output()
                .unwrap();
            let mut left: Vec<String> = fs::read_dir(&run)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            left.sort();
            let stderr = String::from_utf8(ran.stderr).unwrap();
            runs.push((ran.status.code(), stderr, left.join(" ")));
            fs::remove_dir_all(&run).unwrap();
        }
    }
    let line = |stem: &str, input: &str| {
        format!("{stem}: cannot read {input}: Input/output error (os error 5)\n")
    };
    assert_eq!(
        runs,
        [
            (
                Some(1),
                line("macro_closure", "all.h"),
                "all.h bindings.rs".into()
            ),
            (
                Some(0),
                String::new(),
                "all.h bindings.rs kept.h started".into()
            ),
            (
                Some(1),
                line("layout_table", "bindings.rs"),
                "all.h bindings.rs".into()
            ),
            (Some(0), String::new(), "all.h bindings.rs c rust".into()),
        ]
    );
    fs::remove_dir_all(&tree).unwrap();
}

#[test]
fn a_finite_stream_past_the_bound_is_drained_so_the_preprocessor_completes_its_write() {
    let dir = scratch("drained");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    for (name, redirect) in [("standard output", ""), ("standard error", " >&2")] {
        let child = format!(
            "cat >/dev/null; head -c 300000000 /dev/zero | tr '\\000' w{redirect} && : >drained; \
             printf '\\n\"WANT\" 1\\n'"
        );
        let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", &child];
        let past = format!(
            "macro_closure: cannot read the preprocessor's {name}: it holds more than {LIMIT} \
             bytes\n"
        );
        let ran = launched(&dir, &["timeout", "120"], &closure, &args);
        assert_eq!(ran, (Some(1), past));
        assert!(dir.join("drained").exists(), "{name}");
        assert!(!dir.join("kept.h").exists(), "{name}");
        fs::remove_file(dir.join("drained")).unwrap();
    }
    let within = "cat >/dev/null; head -c 10 /dev/zero | tr '\\000' w >&2; printf '\"WANT\" 1\\n'";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", within];
    let ran = launched(&dir, &["timeout", "120"], &closure, &args);
    assert_eq!(ran, (Some(0), String::new()));
    assert!(dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn past_the_drain_bound_both_pipes_close_with_no_signal_where_the_starter_ignores_sigchld() {
    let dir = scratch("left-writer");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let past = format!(
        "macro_closure: cannot read the preprocessor's standard output: it holds more than {LIMIT} \
         bytes\n"
    );
    let left = "cat >/dev/null; ( yes; echo $? >ending; mv ending ended ) & exit 0";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", left];
    let ignored = ["timeout", "30", "env", "--ignore-signal=CHLD"];
    assert_eq!(
        launched(&dir, &ignored, &closure, &args),
        (Some(1), past.clone())
    );
    assert!(appears(&dir.join("ended")));
    let ended = fs::read_to_string(dir.join("ended")).unwrap_or_default();
    assert_eq!(
        ended, "141\n",
        "the writer behind the preprocessor ends by SIGPIPE"
    );
    let holder = format!(
        "cat >/dev/null; ( {UNTIL_STOP}; : >stopping; mv stopping stopped ) >/dev/null & exec yes"
    );
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", &holder];
    let ran = launched(&dir, &["timeout", "30"], &closure, &args);
    assert_eq!(ran, (Some(1), past));
    assert!(
        !dir.join("stopped").exists(),
        "the holder of standard error outlives the refusal"
    );
    fs::write(dir.join("stop"), "").unwrap();
    assert!(appears(&dir.join("stopped")));
    assert!(!dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}

/// The stand-in keeps its pipes open across its case's 30 s `timeout` by requesting 1,200
/// sleeps of 0.05 s each, unless the loop finds the file `stop` in its working directory.
const UNTIL_STOP: &str =
    "n=0; while [ ! -e stop ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done";

fn appears(path: &Path) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !path.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    path.exists()
}

/// The header exceeds 1 MiB, enough to fill a default 16-page pipe even with 64 KiB pages, and
/// the preprocessor reads none of it, so the write of the input stays blocked. The
/// preprocessor ignores SIGPIPE, so it survives the close of its standard output at the drain
/// bound and goes on into `UNTIL_STOP`.
#[test]
fn a_preprocessor_that_runs_on_behind_its_closed_pipes_does_not_hold_the_refusal() {
    let dir = scratch("runs-on");
    let closure = compiled(&dir, "macro_closure");
    let header: String = (0..50_000)
        .map(|at| format!("#define WANT_{at} {at}\n"))
        .collect();
    assert!(header.len() > 1 << 20);
    fs::write(dir.join("all.h"), header).unwrap();
    let child = format!("trap '' PIPE; yes; {UNTIL_STOP}; : >ending; mv ending ended");
    let args = ["all.h", "kept.h", "^(WANT_.*)$", "sh", "-c", &child];
    let past = format!(
        "macro_closure: cannot read the preprocessor's standard output: it holds more than {LIMIT} \
         bytes\n"
    );
    let ran = launched(&dir, &["timeout", "30"], &closure, &args);
    assert_eq!(ran, (Some(1), past));
    assert!(
        !dir.join("ended").exists(),
        "the preprocessor outlives the refusal"
    );
    fs::write(dir.join("stop"), "").unwrap();
    assert!(appears(&dir.join("ended")));
    assert!(!dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}

/// The kernel writes a `Pid:` line into the `fdinfo` entry of a pidfd. A `Pid:` value equal to
/// the preprocessor's process number identifies the program's pidfd for that child.
#[test]
fn the_program_holds_a_descriptor_that_names_the_preprocessor_while_it_runs() {
    let dir = scratch("descriptor");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let child = "cat >/dev/null && grep -lx \"Pid:[[:space:]]*$$\" /proc/$PPID/fdinfo/* >named && \
                 printf '\"WANT\" 1\\n'";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", child];
    assert_eq!(
        launched(&dir, &["env"], &closure, &args),
        (Some(0), String::new())
    );
    let named = fs::read_to_string(dir.join("named")).unwrap();
    assert_eq!(named.lines().count(), 1, "{named:?}");
    fs::remove_dir_all(&dir).unwrap();
}

/// A preprocessor that writes the `SigBlk` line of its own `/proc/self/status` into the file
/// `mask`, reads its input to the end and prints the row of `WANT`. It runs no shell, so the
/// mask it reads is the one it started with, and it holds one descriptor above 2 at a time.
const READING_MASK: &str = r#"
use std::io::{Read, Write};
fn main() {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let blocked = status.lines().find(|line| line.starts_with("SigBlk:")).unwrap();
    std::fs::write("mask", format!("{blocked}\n")).unwrap();
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
    std::io::stdout().write_all(b"\"WANT\" 1\n").unwrap();
}
"#;

/// `SIGUSR1` is signal 10, bit 9 of the mask that `SigBlk` of `/proc/<pid>/status` shows.
#[test]
fn the_preprocessor_inherits_the_signal_mask_of_the_program_s_starter() {
    let dir = scratch("mask");
    let closure = compiled(&dir, "macro_closure");
    built(&dir, "bin", "reading_mask", READING_MASK);
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let args = ["all.h", "kept.h", "^(WANT)$", "./reading_mask"];
    for (launcher, mask) in [
        (&["env", "--block-signal=USR1"][..], "0000000000000200"),
        (&["env"][..], "0000000000000000"),
    ] {
        assert_eq!(
            launched(&dir, launcher, &closure, &args),
            (Some(0), String::new())
        );
        let blocked = fs::read_to_string(dir.join("mask")).unwrap();
        assert_eq!(blocked, format!("SigBlk:\t{mask}\n"));
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// A library for `LD_PRELOAD` that appends a line to the file `CALL_LOG` names for each call of
/// `signal` or `sigaction` that sets a disposition of SIGPIPE or SIGXFSZ, with the signal and
/// the new handler (0 is `SIG_DFL`, 1 is `SIG_IGN`), and for each call of `waitid` (with its
/// kind; 3 is `P_PIDFD`), `waitpid` and `wait4`. Each line opens with the caller's process
/// number, and each call goes on to the C library's function.
const NOTING_CALLS: &str = r#"
use std::ffi::{c_char, c_int, c_void};
use std::io::Write;
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
fn noted(call: &str) {
    if let Some(log) = std::env::var_os("CALL_LOG") {
        let mut log = std::fs::OpenOptions::new().append(true).create(true).open(log).unwrap();
        writeln!(log, "{} {call}", std::process::id()).unwrap();
    }
}
fn next(name: &std::ffi::CStr) -> *mut c_void {
    unsafe { dlsym(-1isize as *mut c_void, name.as_ptr()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn signal(signal: c_int, handler: usize) -> usize {
    if signal == 13 || signal == 25 {
        noted(&format!("signal {signal} {handler}"));
    }
    let next: unsafe extern "C" fn(c_int, usize) -> usize =
        unsafe { std::mem::transmute(next(c"signal")) };
    unsafe { next(signal, handler) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sigaction(signal: c_int, new: *const usize, old: *mut c_void) -> c_int {
    if (signal == 13 || signal == 25) && !new.is_null() {
        noted(&format!("sigaction {signal} {}", unsafe { *new }));
    }
    let next: unsafe extern "C" fn(c_int, *const usize, *mut c_void) -> c_int =
        unsafe { std::mem::transmute(next(c"sigaction")) };
    unsafe { next(signal, new, old) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn waitid(kind: c_int, id: u32, info: *mut c_void, options: c_int) -> c_int {
    noted(&format!("waitid {kind}"));
    let next: unsafe extern "C" fn(c_int, u32, *mut c_void, c_int) -> c_int =
        unsafe { std::mem::transmute(next(c"waitid")) };
    unsafe { next(kind, id, info, options) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int {
    noted("waitpid");
    let next: unsafe extern "C" fn(c_int, *mut c_int, c_int) -> c_int =
        unsafe { std::mem::transmute(next(c"waitpid")) };
    unsafe { next(pid, status, options) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wait4(
    pid: c_int,
    status: *mut c_int,
    options: c_int,
    usage: *mut c_void,
) -> c_int {
    noted("wait4");
    let next: unsafe extern "C" fn(c_int, *mut c_int, c_int, *mut c_void) -> c_int =
        unsafe { std::mem::transmute(next(c"wait4")) };
    unsafe { next(pid, status, options, usage) }
}
"#;

/// `MAKING_CALLS` is the positive control for `NOTING_CALLS`: it sets both signals to their
/// defaults and calls `waitpid(-1, ...)`.
const MAKING_CALLS: &str = r#"
use std::ffi::c_int;
unsafe extern "C" {
    fn signal(signal: c_int, handler: usize) -> usize;
    fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
}
fn main() {
    unsafe { signal(25, 0) };
    unsafe { signal(13, 0) };
    unsafe { waitpid(-1, std::ptr::null_mut(), 0) };
}
"#;

/// The preprocessor and its children load the library too, so the case reads the lines of the
/// started program's own process number. The standard library's start ignores SIGPIPE once,
/// which the case reads as `signal 13 1` whether `signal` or `sigaction` made the call; each
/// of the two preprocessor runs accounts for one `waitid 3`. The positive control
/// distinguishes the absence of any other line from a library that fails to log one of the
/// control's two `signal` calls or its `waitpid` call.
#[test]
fn the_program_sets_neither_signal_of_its_own_and_waits_by_descriptor_alone() {
    let dir = scratch("own-calls");
    let closure = compiled(&dir, "macro_closure");
    built(&dir, "cdylib", "noting_calls", NOTING_CALLS);
    let making = built(&dir, "bin", "making_calls", MAKING_CALLS);
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let noted = |program: &Path, args: &[&str]| {
        let _ = fs::remove_file(dir.join("log"));
        let child = Command::new(program)
            .current_dir(&dir)
            .args(args)
            .env("LD_PRELOAD", "./libnoting_calls.so")
            .env("CALL_LOG", "log")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let own = format!("{} ", child.id());
        let ran = child.wait_with_output().unwrap();
        let log = String::from_utf8(bytes_at(&dir.join("log")).unwrap_or_default()).unwrap();
        let calls: Vec<String> = log
            .lines()
            .filter_map(|line| line.strip_prefix(&own))
            .map(|call| call.replace("sigaction", "signal"))
            .collect();
        (
            ran.status.code(),
            String::from_utf8(ran.stderr).unwrap(),
            calls,
        )
    };
    let stand_in = "cat >/dev/null; printf '\"WANT\" 1\\n'";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", stand_in];
    let waits = ["signal 13 1", "waitid 3", "waitid 3"].map(String::from);
    assert_eq!(
        noted(&closure, &args),
        (Some(0), String::new(), waits.to_vec())
    );
    assert!(dir.join("kept.h").exists());
    let made = ["signal 13 1", "signal 25 0", "signal 13 0", "waitpid"].map(String::from);
    assert_eq!(noted(&making, &[]), (Some(0), String::new(), made.to_vec()));
    fs::remove_dir_all(&dir).unwrap();
}

/// `FAULT` selects the behavior of the `LD_PRELOAD` library: `enosys`, `esrch` and `zero` answer
/// the system call 434, `pidfd_open`, with that error or with 0, and `poll` answers a `poll` of
/// three descriptors with no timeout with `EIO`. Every other call goes on to the C library's
/// function.
const FAULTING: &str = r#"
use std::ffi::{c_char, c_int, c_long, c_void, CStr};
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn getenv(name: *const c_char) -> *const c_char;
    fn __errno_location() -> *mut c_int;
}
fn fault(name: &CStr) -> bool {
    let set = unsafe { getenv(c"FAULT".as_ptr()) };
    !set.is_null() && unsafe { CStr::from_ptr(set) } == name
}
fn failed(errno: c_int) -> c_long {
    unsafe { *__errno_location() = errno };
    -1
}
type Syscall = unsafe extern "C" fn(c_long, c_long, c_long, c_long, c_long, c_long, c_long) -> c_long;
#[unsafe(no_mangle)]
pub unsafe extern "C" fn syscall(
    number: c_long,
    a: c_long,
    b: c_long,
    c: c_long,
    d: c_long,
    e: c_long,
    f: c_long,
) -> c_long {
    if number == 434 && fault(c"enosys") {
        return failed(38);
    }
    if number == 434 && fault(c"esrch") {
        return failed(3);
    }
    if number == 434 && fault(c"zero") {
        return 0;
    }
    let next = unsafe { dlsym(-1isize as *mut c_void, c"syscall".as_ptr()) };
    let next: Syscall = unsafe { std::mem::transmute(next) };
    unsafe { next(number, a, b, c, d, e, f) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn poll(fds: *mut c_void, count: u64, timeout: c_int) -> c_int {
    if count == 3 && timeout == -1 && fault(c"poll") {
        return failed(5) as c_int;
    }
    let next = unsafe { dlsym(-1isize as *mut c_void, c"poll".as_ptr()) };
    let next: unsafe extern "C" fn(*mut c_void, u64, c_int) -> c_int =
        unsafe { std::mem::transmute(next) };
    unsafe { next(fds, count, timeout) }
}
"#;

/// The preprocessor starts through `env -u LD_PRELOAD`, so the library faults calls of the
/// program alone. The first run holds no fault and writes the header, which shows that the
/// library loads and passes each call on.
#[test]
fn a_failed_open_of_the_process_descriptor_or_a_failed_poll_is_one_line_and_exit_1() {
    let dir = scratch("faults");
    let closure = compiled(&dir, "macro_closure");
    built(&dir, "cdylib", "faulting", FAULTING);
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let ran = |fault: &str, child: &str| {
        let launcher = ["timeout", "30", "env", "LD_PRELOAD=./libfaulting.so", fault];
        let unloaded = ["env", "-u", "LD_PRELOAD", "sh", "-c", child];
        let args = [&["all.h", "kept.h", "^(WANT)$"][..], &unloaded].concat();
        let (code, stderr) = launched(&dir, &launcher, &closure, &args);
        let kept = bytes_at(&dir.join("kept.h")).is_some();
        let _ = fs::remove_file(dir.join("kept.h"));
        (code, stderr, kept)
    };
    let row = "cat >/dev/null; printf '\"WANT\" 1\\n'";
    let refused = |line: &str| (Some(1), format!("macro_closure: {line}\n"), false);
    let wait = |error: &str| refused(&format!("cannot wait for the preprocessor: {error}"));
    assert_eq!(ran("FAULT=", row), (Some(0), String::new(), true));
    assert_eq!(
        ran("FAULT=enosys", row),
        wait("Function not implemented (os error 38)")
    );
    assert_eq!(
        ran("FAULT=esrch", row),
        wait("No child processes (os error 10)")
    );
    assert_eq!(
        ran("FAULT=zero", row),
        wait("pidfd_open returned descriptor 0")
    );
    let undecoded = "cat >/dev/null; printf '\\377'";
    let stream = "cannot read the preprocessor's standard output: ";
    assert_eq!(
        ran("FAULT=enosys", undecoded),
        refused(&format!("{stream}its bytes from offset 0 on are not UTF-8"))
    );
    let running = format!("{UNTIL_STOP}; : >ending; mv ending ended");
    assert_eq!(
        ran("FAULT=poll", &running),
        refused(&format!("{stream}Input/output error (os error 5)"))
    );
    assert!(
        !dir.join("ended").exists(),
        "the preprocessor outlives the refusal"
    );
    fs::write(dir.join("stop"), "").unwrap();
    assert!(appears(&dir.join("ended")));
    fs::remove_dir_all(&dir).unwrap();
}

/// The launcher sets the limit of open descriptors one past the sixth free descriptor number
/// above 2, so the six ends of the three pipes fit and a seventh descriptor has no number until
/// one of them closes.
#[test]
fn a_descriptor_limit_that_fits_the_six_pipe_ends_holds_a_whole_run() {
    let dir = scratch("descriptors");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let limited = "n=2; free=0; while [ $free -lt 6 ]; do n=$((n+1)); \
                   [ -e /proc/$$/fd/$n ] || free=$((free+1)); done; ulimit -n $((n+1)); \
                   exec \"$@\"";
    built(&dir, "bin", "reading_mask", READING_MASK);
    let args = ["all.h", "kept.h", "^(WANT)$", "./reading_mask"];
    assert_eq!(
        launched(&dir, &["sh", "-c", limited, "sh"], &closure, &args),
        (Some(0), String::new())
    );
    let kept = bytes_at(&dir.join("kept.h"));
    assert_eq!(kept.as_deref(), Some(&b"#define WANT 1\n"[..]));
    fs::remove_dir_all(&dir).unwrap();
}

/// A launcher that replaces itself with its arguments' program under an environment of four
/// entries, one of them with no `=`.
const STARTING_WITH_ENTRIES: &str = r#"
use std::ffi::{c_char, c_int, CString};
use std::os::unix::ffi::OsStrExt;
unsafe extern "C" {
    fn execve(path: *const c_char, argv: *const *const c_char, envp: *const *const c_char) -> c_int;
}
fn main() {
    let args: Vec<CString> = std::env::args_os()
        .skip(1)
        .map(|arg| CString::new(arg.as_bytes()).unwrap())
        .collect();
    let mut argv: Vec<*const c_char> = args.iter().map(|arg| arg.as_ptr()).collect();
    argv.push(std::ptr::null());
    let entries = [c"PATH=/usr/bin:/bin", c"RAW_MARK", c"MARK=a b=c", c"EMPTY="];
    let mut envp: Vec<*const c_char> = entries.iter().map(|entry| entry.as_ptr()).collect();
    envp.push(std::ptr::null());
    unsafe { execve(argv[0], argv.as_ptr(), envp.as_ptr()) };
    std::process::exit(127);
}
"#;

/// `/proc/<pid>/environ` holds the process's initial environment. Each entry ends with a NUL
/// byte.
#[test]
fn the_preprocessor_starts_with_the_program_s_environment_entry_for_entry() {
    let dir = scratch("environment");
    let closure = compiled(&dir, "macro_closure");
    let starting = built(&dir, "bin", "starting_with_entries", STARTING_WITH_ENTRIES);
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    let child = "cat /proc/$$/environ >entries && cat >/dev/null && printf '\"WANT\" 1\\n'";
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", child];
    let starting = starting.to_str().unwrap();
    assert_eq!(
        launched(&dir, &[starting], &closure, &args),
        (Some(0), String::new())
    );
    let entries = bytes_at(&dir.join("entries"));
    let started: &[u8] = b"PATH=/usr/bin:/bin\0RAW_MARK\0MARK=a b=c\0EMPTY=\0";
    assert_eq!(entries.as_deref(), Some(started));
    fs::remove_dir_all(&dir).unwrap();
}

fn bounded(megabytes: u64) -> [String; 6] {
    let space = format!("--as={}", megabytes << 20);
    ["timeout", "120", "prlimit", &space, "--core=0", "--"].map(String::from)
}

/// The preprocessor's first run writes `LIMIT` bytes of standard error that end in a carriage
/// return, and one row at exit 0. An address space of 1,000 MiB holds the program with those
/// bytes three times: the text and the results of its two line-ending conversions. A fourth
/// buffer of `LIMIT` bytes exceeds it. The stand-in leaves the file `filled` once the whole
/// stream is written, and exits 1 where a write fails.
#[test]
fn a_stream_of_the_bound_s_length_is_decoded_within_an_address_space_of_1000_mib() {
    let dir = scratch("at-bound");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    const { assert!(3 * LIMIT < 1000 << 20 && 1000 << 20 < 4 * LIMIT) };
    let child = format!(
        "cat >/dev/null; [ -e filled ] || {{ head -c {} /dev/zero >&2 && printf '\\r' >&2 && \
         : >filled; }} || exit 1; printf '\"WANT\" 1\\n'",
        LIMIT - 1
    );
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", &child];
    let limit = bounded(1000);
    let limit: Vec<&str> = limit.iter().map(String::as_str).collect();
    assert_eq!(
        launched(&dir, &limit, &closure, &args),
        (Some(0), String::new())
    );
    assert!(dir.join("filled").exists());
    let kept = bytes_at(&dir.join("kept.h"));
    assert_eq!(kept.as_deref(), Some(&b"#define WANT 1\n"[..]));
    fs::remove_dir_all(&dir).unwrap();
}

/// The preprocessor writes `LIMIT + 1` bytes of standard output and then `LIMIT` bytes of
/// standard error that end in a carriage return. With standard output's buffer released,
/// 900 MiB fits the standard error text and both line-ending conversions; with that buffer
/// held while standard error is decoded, the fourth buffer exceeds it. A buffer released at
/// the stream's end, ahead of the decoding, fits as well. Both streams share the
/// buffer-release branch.
#[test]
fn a_stream_past_the_bound_holds_no_buffer_while_the_other_stream_is_decoded() {
    let dir = scratch("released");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    const { assert!(3 * LIMIT < 900 << 20 && 900 << 20 < 4 * LIMIT) };
    let child = format!(
        "cat >/dev/null; head -c {} /dev/zero && head -c {} /dev/zero >&2 && \
         printf '\\r' >&2 && : >filled",
        LIMIT + 1,
        LIMIT - 1
    );
    let args = ["all.h", "kept.h", "^(WANT)$", "sh", "-c", &child];
    let limit = bounded(900);
    let limit: Vec<&str> = limit.iter().map(String::as_str).collect();
    let past = format!(
        "macro_closure: cannot read the preprocessor's standard output: it holds more than {LIMIT} \
         bytes\n"
    );
    assert_eq!(launched(&dir, &limit, &closure, &args), (Some(1), past));
    assert!(dir.join("filled").exists());
    assert!(!dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_preprocessor_that_is_a_text_file_with_no_interpreter_line_cannot_start() {
    let dir = scratch("no-interpreter");
    let closure = compiled(&dir, "macro_closure");
    fs::write(dir.join("all.h"), "#define WANT 1\n").unwrap();
    fs::write(dir.join("cpp"), "cat >/dev/null; printf '\"WANT\" 1\\n'\n").unwrap();
    fs::set_permissions(
        dir.join("cpp"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let args = ["all.h", "kept.h", "^(WANT)$", "./cpp"];
    let refused =
        "macro_closure: cannot start the preprocessor ./cpp: Exec format error (os error 8)\n";
    assert_eq!(
        launched(&dir, &["env"], &closure, &args),
        (Some(1), refused.to_string())
    );
    assert!(!dir.join("kept.h").exists());
    let shown = "#!/bin/sh\ncat >/dev/null; printf '\"WANT\" 1\\n'\n";
    fs::write(dir.join("cpp"), shown).unwrap();
    assert_eq!(
        launched(&dir, &["env"], &closure, &args),
        (Some(0), String::new())
    );
    assert!(dir.join("kept.h").exists());
    fs::remove_dir_all(&dir).unwrap();
}
