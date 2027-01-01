//! Tests cover both `native/` generators: their recorded script results in
//! `src/generator_rows/`, layout-table rules, pattern matching, text reading, both tables of the
//! committed outputs, and both programs compiled as `regenerate.sh` compiles them.
//!
//! A row's `limit` file holds the read bound `row_problems` passes to `run_within` in place of
//! `LIMIT`, and a row's `env` file holds the environment of a compiled program's run.
//!
//! The module also holds `scratch`, the helper from which the `Tree` fixture of `select_tests`
//! and the cases that call it take their directory, `output`, which gives the build's output
//! directory to the cases that read or write under a name of their own there, the `judgment` of
//! the resolved `OUT_DIR` lineage ahead of both, and the cases on the three.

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

/// The system's number for a missing entry.
const ENOENT: i32 = 2;

fn crate_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// `output` returns the resolved output directory of the build, which [`judgment`] passed. The
/// process's first call, here or through [`scratch`], passes `OUT_DIR` to [`judgment`] and one
/// cell keeps the result, and every call panics with a refusal that result holds. A case that
/// reads or writes the output directory under a name of its own takes it from here, so it stands
/// under the judgment as a case that calls [`scratch`] does: this function holds the one read of
/// `OUT_DIR` under the crate's `src`. The output directory is judged once a process: a directory
/// whose owner or mode changes while the process runs is not judged again.
pub(crate) fn output() -> &'static Path {
    static JUDGED: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    resolved(&JUDGED, Path::new(env!("OUT_DIR")))
}

/// `utf8` returns `path` as text, for a compiler's argument or a package file, which hold no other
/// bytes. The resolved output directory need not be UTF-8 where Cargo's spelling of it is.
///
/// # Panics
///
/// `utf8` panics where `path` is not UTF-8, with its `Debug` form, which shows each other byte.
pub(crate) fn utf8(path: &Path) -> &str {
    path.to_str()
        .unwrap_or_else(|| panic!("{path:?} is not UTF-8, and its reader takes text alone"))
}

#[test]
#[should_panic(expected = r#""/scratch/a\xFFb" is not UTF-8"#)]
fn a_path_that_is_not_utf_8_is_refused_with_its_bytes() {
    utf8(Path::new(OsStr::from_bytes(b"/scratch/a\xffb")));
}

/// `scratch` requests mode 0700 for a new directory for `case` in the directory that [`output`]
/// gives and returns it, so no case takes a directory from this helper below a root that the rule
/// refuses. `case` is one fragment of a file's name: [`made`] refuses one that holds `/`.
///
/// A case of this crate that takes a tree or a scratch directory therefore runs only where the
/// kernel's overflow id reads and every directory from `/` to the resolved output directory
/// belongs to the run's user or to root and is writable by neither its group nor others, sticky
/// or not. Cargo makes the directories from the target directory down to the output directory
/// under the build's umask, and this helper changes no mode, so the build must run under a umask
/// that clears 022. A directory above the target directory is cleared by the host, by the hand
/// step that `docs/agents/ci.md` gives for the lanes' cache directories, and not by this helper.
pub(crate) fn scratch(case: &str) -> PathBuf {
    made(output(), case)
}

/// `scratch_under` is [`scratch`] on the cell `judged` and the root `root`. A case passes a cell
/// of its own with a stand-in lineage.
fn scratch_under(judged: &OnceLock<Result<PathBuf, String>>, root: &Path, case: &str) -> PathBuf {
    made(resolved(judged, root), case)
}

/// `resolved` returns the resolved root that the cell `judged` holds. The first call on a cell
/// passes `root` to [`judgment`] and the cell keeps the result, a refusal as well as a resolved
/// root, so a later call on the same cell reads no root again.
///
/// # Panics
///
/// `resolved` panics with the refusal that the cell holds.
fn resolved<'judged>(
    judged: &'judged OnceLock<Result<PathBuf, String>>,
    root: &Path,
) -> &'judged Path {
    match judged.get_or_init(|| judgment(root)) {
        Ok(root) => root,
        Err(refusal) => panic!("{refusal}"),
    }
}

/// `made` requests mode 0700 for a new directory `generators-{case}-{pid}-{count}` in `root`, and
/// retries with a fresh count on `AlreadyExists`. `case` is one fragment of a file's name.
///
/// # Panics
///
/// `made` panics, ahead of any directory, where `case` holds `/`: the lookup of the directory
/// would then pass through a directory below the root that no judgment read, so the directory can
/// lie elsewhere than in the root. It also panics where the directory cannot be made.
fn made(root: &Path, case: &str) -> PathBuf {
    static MADE: AtomicU32 = AtomicU32::new(0);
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
/// process of real user `user` whose [`overflow_id`] is `overflow`: one that neither `user` nor
/// root owns, one whose owner reads as the overflow id, or one whose mode gives its group or
/// others write access. It reads no sticky bit.
fn shared(owner: u32, mode: u32, user: u32, overflow: u32) -> bool {
    ![user, 0].contains(&owner) || owner == overflow || mode & 0o022 != 0
}

/// `judgment` resolves `root` with every link followed and judges each directory of the resolved
/// path from `/` down to the root itself, each ahead of the one below it: it refuses the first
/// for which [`shared`] holds under the process's real user id. It refuses every root where
/// [`overflow_id`] gives no id, ahead of the first directory. Behind the walk it resolves the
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
/// has no dependency, so the rule stands here in the standard library's calls and two declared
/// ones, `getuid` and `fstatfs`, with the same three limits:
///
/// - This user is the real user id, and the walk compares each owner with it and with 0. A
///   process makes its directories as its file system user id, which is its effective user id
///   unless the process set another, so the walk refuses a lineage of them where that id is
///   neither the real user id nor 0.
/// - An owner id is read as this process sees it. A mount with mapped ids, or one that another
///   host serves, can report this user's id or root's over a directory of another account, and
///   the id 0 is the root of the process's user namespace, which need not be the host's. An owner
///   with no mapping in that namespace reads as the kernel's overflow id, and the walk refuses
///   each owner that reads so, also where this user or root does.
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
/// whose mode and whose parent's list to read. Neither cures the refusal of a directory of this
/// user or of root whose owner reads as the overflow id: that takes a run in which the owner
/// reads as another id, by a user namespace that maps it, by another value of
/// `kernel.overflowuid` where it is mapped, or, where this user alone reads so, by another
/// account. The other texts name the file that gives no overflow id with the cause, a root that
/// does not resolve, a directory whose status cannot be read, and a resolved root that resolves
/// to another path behind the walk.
fn judgment(root: &Path) -> Result<PathBuf, String> {
    judgment_between(root, real_user(), overflow_id(), &mut |_| {})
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

/// `overflow_id` is the id as which the kernel shows an owner that this process's user namespace
/// maps to none, as [`overflow_id_at`] reads it at `/proc/sys/kernel/overflowuid`.
///
/// # Errors
///
/// The error of [`overflow_id_at`].
fn overflow_id() -> Result<u32, String> {
    overflow_id_at(Path::new("/proc/sys/kernel/overflowuid"))
}

/// `overflow_id_at` is the id that [`overflow_text`] reads of the file at `path`. The open waits
/// at no FIFO. The check of procfs reads the file system and not which file of it was opened: a
/// mount that puts another procfs file at the path has that file's text read as the id.
///
/// # Errors
///
/// The text, with which [`judgment`] refuses, names `path` and the cause: the system's error where
/// the file does not open or read or its file system is not told, and else that it is no regular
/// file, stands on another file system than procfs or holds a text that states no id.
fn overflow_id_at(path: &Path) -> Result<u32, String> {
    use std::io::Read;
    // The largest id is one below `u32::MAX`, ten digits and a line feed.
    const LONGEST: u64 = 11;
    let unread = |cause: &dyn std::fmt::Display| {
        format!(
            "the kernel's overflow id is not read at {}: {cause}; an owner that the user \
             namespace maps to no id could pass as this user or root, so run where /proc shows \
             that file",
            path.display()
        )
    };
    let file = crate::select::regular(path).map_err(|error| unread(&error))?;
    let file = file.ok_or_else(|| unread(&"it is no regular file"))?;
    if !on_procfs(&file).map_err(|error| unread(&error))? {
        return Err(unread(&"it stands on another file system than procfs"));
    }
    let mut text = String::new();
    let read = file.take(LONGEST + 1).read_to_string(&mut text);
    read.map_err(|error| unread(&error))?;
    overflow_text(&text)
        .ok_or_else(|| unread(&format!("it opens with {text:?}, which states no id")))
}

/// `overflow_text` is the id that `text` states: one decimal number with no sign and no leading
/// zero, at most the largest id, and one line feed. `None` stands for another text.
fn overflow_text(text: &str) -> Option<u32> {
    let digits = text.strip_suffix('\n')?;
    let plain = digits == "0" || !digits.starts_with('0');
    let plain = plain && digits.bytes().all(|byte| byte.is_ascii_digit());
    let id = digits.parse().ok().filter(|_| plain)?;
    (id < u32::MAX).then_some(id)
}

/// `on_procfs` holds where the open `file` stands on a procfs, by the type that `fstatfs` gives
/// for its descriptor.
///
/// # Errors
///
/// The system's error of a failed `fstatfs`, which tells no file system.
fn on_procfs(file: &fs::File) -> io::Result<bool> {
    const PROC_SUPER_MAGIC: i64 = 0x9fa0;
    unsafe extern "C" {
        fn fstatfs(file: c_int, status: *mut [i64; 16]) -> c_int;
    }
    let mut status = [0; 16];
    // SAFETY: `file` keeps the descriptor open over the call. `fstatfs` writes one `struct
    // statfs`, and `status` is writable for 128 bytes. On 64-bit aarch64 and x86-64 Linux, the
    // targets outside which `native/macro_closure.rs` stops every test build of this crate, that
    // record is 120 bytes and its first word is the file system's type.
    let read = unsafe { fstatfs(file.as_raw_fd(), &mut status) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(status[0] == PROC_SUPER_MAGIC)
}

/// [`overflow_id`] takes no id from a file of another file system, so [`on_procfs`] tells one from
/// a file of procfs: a file of the process's own directory there stands on one, and the crate's
/// directory does not.
#[test]
fn a_file_of_procfs_stands_on_procfs_and_the_crate_s_directory_does_not() {
    let on = |path: &Path| on_procfs(&fs::File::open(path).unwrap()).unwrap();
    assert!(on(Path::new("/proc/self/maps")));
    assert!(!on(crate_dir()));
}

/// The text of the kernel's file is an id only in the form the kernel writes. The rows hold each
/// side of the largest id, 4294967294, and one text for each part of the form.
#[test]
fn an_overflow_id_is_one_plain_decimal_number_and_one_line_feed() {
    for (text, id) in [
        ("65534\n", Some(65_534)),
        ("0\n", Some(0)),
        ("4294967294\n", Some(4_294_967_294)),
        ("4294967295\n", None),
        ("+65534\n", None),
        ("065534\n", None),
        (" 65534\n", None),
        ("65534", None),
        ("65534\n\n", None),
        ("\n", None),
        ("", None),
    ] {
        assert_eq!(overflow_text(text), id, "{text:?}");
    }
}

/// A private lineage passes the judgment under the host's overflow id. It is refused by the
/// file's path and the cause where that file gives no id, ahead of the first directory, and so is
/// a root that is gone: a file that is absent, one behind a link that names itself, one below a
/// regular file, a directory, a regular file off procfs whose text states an id, a file of procfs
/// with another text, and a FIFO with no writer, at which an open that waits would not return. The
/// text of procfs is the name that the case gives the thread of the read.
#[test]
fn a_file_off_procfs_and_a_fifo_state_no_overflow_id() {
    const ENOTDIR: i32 = 20;
    const ELOOP: i32 = 40;
    let dir = scratch("overflow");
    assert_eq!(judgment(&dir).as_ref(), Ok(&dir), "under the host's id");
    let [absent, off, fifo] = ["absent", "overflowuid", "fifo"].map(|name| dir.join(name));
    fs::write(&off, "65534\n").unwrap();
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let looped = dir.join("looped");
    symlink(&looped, &looped).unwrap();
    let named = PathBuf::from("/proc/thread-self/comm");
    let [missing, no_directory, no_loop] =
        [ENOENT, ENOTDIR, ELOOP].map(|code| io::Error::from_raw_os_error(code).to_string());
    for (file, cause) in [
        (absent, missing.as_str()),
        (looped, &no_loop),
        (off.join("below"), &no_directory),
        (dir.clone(), "it is no regular file"),
        (off, "it stands on another file system than procfs"),
        (named, r#"it opens with "no id\n", which states no id"#),
        (fifo, "it is no regular file"),
    ] {
        let refusal = unread_refusal(&file, cause);
        let read = crate::select_tests::within(move || {
            let thread = std::thread::Builder::new().name("no id".into());
            let read = thread.spawn(move || overflow_id_at(&file));
            read.unwrap().join().unwrap()
        });
        for root in [&dir, &dir.join("gone")] {
            let mut judged = Vec::new();
            let walked = judgment_between(root, real_user(), read.clone(), &mut |member| {
                judged.push(member.to_path_buf());
            });
            assert_eq!(walked, Err(refusal.clone()), "{}", root.display());
            assert_eq!(judged, Vec::<PathBuf>::new(), "the directories judged");
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// The text with which [`judgment`] refuses where the file `file` gives no overflow id.
fn unread_refusal(file: &Path, cause: &str) -> String {
    format!(
        "the kernel's overflow id is not read at {}: {cause}; an owner that the user namespace \
         maps to no id could pass as this user or root, so run where /proc shows that file",
        file.display()
    )
}

/// `judgment_between` is [`judgment`] with `user` in the place of the process's real user id,
/// with `overflow` in the place of what [`overflow_id`] gives and with `between` called behind
/// each directory that passes, ahead of the read of the one below it. A directory that is refused,
/// or whose status cannot be read, ends the walk with no call, and an error in `overflow` ends the
/// judgment ahead of the root's first lookup.
fn judgment_between(
    root: &Path,
    user: u32,
    overflow: Result<u32, String>,
    between: &mut dyn FnMut(&Path),
) -> Result<PathBuf, String> {
    let resolve = |path: &Path| {
        fs::canonicalize(path)
            .map_err(|error| format!("the scratch root {}: {error}", path.display()))
    };
    let overflow = overflow?;
    let resolved = resolve(root)?;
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
    let again = resolve(&resolved)?;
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
/// root, so with the link taken away a second call makes a second directory in it. That
/// directory's mode gives its group and others nothing, which under a umask of 022 holds only
/// where the helper asks for it. Each root gets a modification time in the past ahead of the
/// first call, which a directory made in a refused root and removed again would move.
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
            assert_eq!(mode & 0o077, 0, "the made directory has the mode {mode:o}");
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
    let walked = judgment_between(&leaf, real_user(), overflow_id(), &mut |member| {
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
    let walked = judgment_between(&link, real_user(), overflow_id(), &mut |member| {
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
        let walked = judgment_between(&leaf, other, overflow_id(), &mut |_| {});
        assert_eq!(walked, Err(refusal));
    } else {
        std::eprintln!("skipped: root or the user id {other} owns every directory of the lineage");
    }
    fs::remove_dir_all(&tree).unwrap();
}

/// The walk judges the resolved path, so a root that is gone behind the walk is named by that
/// path. The case hands the judgment a link to the leaf and moves the leaf away behind the leaf's
/// own judgment: the refusal names the leaf and the error of a missing entry. The link's name
/// would send the reader to an entry that still stands.
#[test]
fn a_root_that_is_gone_behind_its_judgment_is_named_by_its_resolved_path() {
    let [tree, _, _, leaf] = lineage("gone-root");
    let link = tree.join("link");
    symlink(&leaf, &link).unwrap();
    let walked = judgment_between(&link, real_user(), overflow_id(), &mut |member| {
        if member == leaf {
            fs::rename(&leaf, tree.join("kept")).unwrap();
        }
    });
    let missing = io::Error::from_raw_os_error(ENOENT);
    let gone = format!("the scratch root {}: {missing}", leaf.display());
    assert_eq!(walked, Err(gone));
    fs::remove_dir_all(&tree).unwrap();
}

/// A lineage of the run's own directories shows no directory of another account, so these rows
/// hold the owner's clause on [`shared`] itself: this user's directories and root's pass, another
/// account's is shared whatever its mode, and a write bit for the group or for others makes a
/// directory shared for either owner, sticky or not. The sticky bit decides nothing: under it
/// each of the two write bits alone shares a directory, and a directory with neither write bit
/// is private.
///
/// The last rows hold the kernel's overflow id, as which an owner with no mapping reads: a
/// directory of that owner is shared where the id is root's, and where this user reads as it too.
/// This user's directory is private beside another overflow id, and so is root's where this user
/// alone reads as the overflow id.
#[test]
fn a_directory_is_shared_by_another_owner_or_by_a_group_or_other_write_bit_sticky_or_not() {
    for (owner, mode, user, overflow, refused) in [
        (7, 0o40755, 7, 9, false),
        (0, 0o40755, 7, 9, false),
        (8, 0o40755, 7, 9, true),
        (7, 0o40755, 0, 9, true),
        (7, 0o40775, 7, 9, true),
        (7, 0o40757, 7, 9, true),
        (0, 0o40775, 7, 9, true),
        (7, 0o41777, 7, 9, true),
        (0, 0o41777, 7, 9, true),
        (7, 0o41775, 7, 9, true),
        (7, 0o41757, 7, 9, true),
        (7, 0o41755, 7, 9, false),
        (0, 0o40755, 7, 7, false),
        (7, 0o40755, 7, 7, true),
        (0, 0o40755, 7, 0, true),
    ] {
        assert_eq!(
            shared(owner, mode, user, overflow),
            refused,
            "owner {owner}, mode {mode:o}, user {user}, overflow id {overflow}"
        );
    }
}

/// [`output`] holds the one read of `OUT_DIR` under the crate's `src`, so no case takes the output
/// directory from the variable, whose spelling no judgment read.
#[test]
fn the_output_directory_is_read_by_the_judged_helper_alone() {
    assert_eq!(readers(&crate_dir().join("src")), ["generators_tests.rs"]);
}

/// `readers` names each `.rs` file directly under `dir` once for each read of `OUT_DIR` it holds:
/// each place that hands the variable's name to `env!`, `option_env!`, `var` or `var_os`,
/// whatever white space stands between. A line that sets the variable for a child process or
/// removes it is no read. It passes over a name that opens with a dot, as an editor's lock has,
/// and an entry that is no regular file, and it sees no path that another variable carries.
fn readers(dir: &Path) -> Vec<OsString> {
    let mut readers = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let (file, name) = (entry.path(), entry.file_name());
        let source = file.extension() == Some(OsStr::new("rs"));
        let hidden = name.as_bytes().starts_with(b".");
        if !source || hidden || !entry.file_type().unwrap().is_file() {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        let text: String = text.split_whitespace().collect();
        for reader in ["env!", "var", "var_os"] {
            let reads = text.matches(&format!("{reader}(\"OUT_DIR\"")).count();
            readers.extend(std::iter::repeat_n(name.clone(), reads));
        }
    }
    readers.sort();
    readers
}

/// [`readers`] opens no entry but a regular file whose name opens with no dot. Beside a source of
/// two reads, of which one is broken over lines, stand a source that sets the variable for a
/// child, a file of the same text under a hidden name, an editor's lock, a link that names no
/// file, a link to the first source, a directory and a FIFO with no writer, each named as a
/// source is.
#[test]
fn the_read_of_the_output_directory_is_counted_in_regular_sources_alone() {
    let dir = scratch("readers");
    let twice = "env!(\"OUT_DIR\"); std::env::var_os(\n    \"OUT_DIR\",\n)";
    fs::write(dir.join("twice.rs"), twice).unwrap();
    fs::write(dir.join("sets.rs"), ".env(\"OUT_DIR\", out)").unwrap();
    fs::write(dir.join(".hidden.rs"), twice).unwrap();
    symlink("user@host.1", dir.join(".#twice.rs")).unwrap();
    symlink("absent", dir.join("dangling.rs")).unwrap();
    symlink("twice.rs", dir.join("linked.rs")).unwrap();
    fs::create_dir(dir.join("directory.rs")).unwrap();
    let fifo = dir.join("fifo.rs");
    let made = Command::new("mkfifo").arg(&fifo).status().unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let at = dir.clone();
    let counted = crate::select_tests::within(move || readers(&at));
    assert_eq!(counted, ["twice.rs", "twice.rs"]);
    fs::remove_dir_all(&dir).unwrap();
}

/// The variable that names the kind of [`a_scratch_child_does_what_its_kind_names`].
const SCRATCH_CHILD: &str = "SPDK_SYS_SCRATCH_CHILD";

/// A directory's name with a line feed, a space and a byte that is no UTF-8.
const RAW: &[u8] = b"line\nbyte \xff";

/// A library for `LD_PRELOAD` whose `getuid` answers the id in `SPDK_SYS_SCRATCH_USER` and whose
/// `statx` calls the C library's and, behind a read of `/`, changes the status as
/// `SPDK_SYS_SCRATCH_SLASH` names it: under `group` the group id of `/` is the answered user id
/// plus one, under `user` its owner is the answered user id, and under `root` its owner is 0 and
/// it has the sticky bit and a write bit for others, as a shared temporary directory has. Under
/// `absent` it finds no entry at the kernel's file of the overflow id, and under `unread` it finds
/// none there and changes `/` as under `root`. `fs::metadata` reads a status through the C
/// library's `statx`, so a walk in a process under this library reads `/` as changed. Ahead of
/// each call, `statx` and `realpath`, by which `fs::canonicalize` resolves a path, add their name
/// and the path to the records in `SPDK_SYS_SCRATCH_LOG`. The process needs a loader that takes
/// `LD_PRELOAD` and a C library with a `statx` of its own, as glibc has from 2.28: the library
/// calls the next `statx` and has no other read. `stx_uid` and `stx_gid` are the sixth and
/// seventh `u32` of the kernel's `struct statx`, and `stx_mode` is its fifteenth `u16`.
const ANSWERED: &str = r#"
use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
unsafe extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
fn looked_up(call: &str, path: &CStr) {
    let log = std::env::var_os("SPDK_SYS_SCRATCH_LOG").unwrap();
    let record = [call.as_bytes(), b" ", path.to_bytes(), b"\0"].concat();
    let mut log = std::fs::File::options().append(true).open(log).unwrap();
    std::io::Write::write_all(&mut log, &record).unwrap();
}
#[unsafe(no_mangle)]
pub extern "C" fn getuid() -> u32 {
    std::env::var("SPDK_SYS_SCRATCH_USER").unwrap().parse().unwrap()
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn realpath(path: *const c_char, resolved: *mut c_char) -> *mut c_char {
    let next = unsafe { dlsym(-1isize as *mut c_void, c"realpath".as_ptr()) };
    let next: unsafe extern "C" fn(*const c_char, *mut c_char) -> *mut c_char =
        unsafe { std::mem::transmute(next) };
    looked_up("realpath", unsafe { CStr::from_ptr(path) });
    unsafe { next(path, resolved) }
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
    assert!(!next.is_null(), "the C library has no statx for the child to read a status by");
    let next: unsafe extern "C" fn(c_int, *const c_char, c_int, c_uint, *mut u32) -> c_int =
        unsafe { std::mem::transmute(next) };
    let slash = std::env::var("SPDK_SYS_SCRATCH_SLASH");
    let slash = slash.as_deref().unwrap_or_default();
    let named = if path.is_null() { c"" } else { unsafe { CStr::from_ptr(path) } };
    let hidden = ["absent", "unread"].contains(&slash);
    let hidden = hidden && named == c"/proc/sys/kernel/overflowuid";
    let path = if hidden { c"/proc/sys/kernel/no-overflowuid".as_ptr() } else { path };
    looked_up("statx", named);
    let read = unsafe { next(dir, path, flags, mask, status) };
    if read == 0 && named == c"/" {
        match slash {
            "group" => unsafe { *status.add(6) = getuid() + 1 },
            "user" => unsafe { *status.add(5) = getuid() },
            "root" | "unread" => unsafe {
                *status.add(5) = 0;
                *status.cast::<u16>().add(14) |= 0o1002;
            },
            _ => {}
        }
    }
    read
}
"#;

/// Where `SCRATCH_CHILD` is set, in a child of the case below, this case does what the variable's
/// value names:
///
/// - `scratch` takes a directory from [`scratch`] under the label `child`, looks it up and removes
///   it, and `raw` takes one from [`scratch_under`] in [`RAW`] of its working directory.
/// - `standing` takes a directory from [`made`] in a directory of its own from [`scratch`], where
///   directories already stand at the two next names of the label, each with a file in it: the
///   directory it takes is empty and each standing one keeps its file. It looks the path up and
///   removes all of them. The maker's count is one of the process, and no other case runs in
///   this one, so the next names are known, and no earlier run left an entry at one.
/// - `build-script` compiles the build script, `probe` links and runs the registry probe, and
///   `tree` and `warm` make the two fixtures of `select_tests` under the label `child`.
#[test]
fn a_scratch_child_does_what_its_kind_names() {
    let Ok(kind) = std::env::var(SCRATCH_CHILD) else {
        return;
    };
    match kind.as_str() {
        "scratch" => {
            let dir = scratch("child");
            assert!(dir.is_dir());
            fs::remove_dir(&dir).unwrap();
        }
        "raw" => {
            let root = Path::new(OsStr::from_bytes(RAW));
            assert!(scratch_under(&OnceLock::new(), root, "child").is_dir());
        }
        "standing" => {
            let root = scratch("child");
            let first = made(&root, "standing");
            let name = first.file_name().unwrap().to_str().unwrap();
            let (stem, count) = name.rsplit_once('-').unwrap();
            let count: u32 = count.parse().unwrap();
            let standing = [1, 2].map(|next| root.join(format!("{stem}-{}", count + next)));
            for dir in &standing {
                fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
                fs::File::create_new(dir.join("kept")).unwrap();
            }
            let dir = made(&root, "standing");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 0, "{}", dir.display());
            for dir in &standing {
                assert!(dir.join("kept").is_file(), "{}", dir.display());
            }
            assert!(dir.is_dir());
            fs::remove_dir_all(&root).unwrap();
        }
        "build-script" => drop(crate::select_tests::compiled_build_script()),
        "probe" => drop(crate::registry_tests::probe(None)),
        "tree" => drop(crate::select_tests::Tree::new("child")),
        #[cfg(not(spdk_sys_asan))]
        "warm" => drop(crate::select_tests::Warm::new("child")),
        other => panic!("no kind {other}"),
    }
}

/// [`scratch`] judges the lineage of `OUT_DIR`, which passes for the run's user in every case of
/// this process. The case starts this test binary on the child case above, once a row, under the
/// preloaded library [`ANSWERED`], and `user` is the process's real user id.
///
/// - As `user`, the child takes a directory in the resolved output directory, also where
///   directories stand at the next names of its label.
/// - As `user`, with `/` read under another group id than its owner's, the child takes one too:
///   the walk compares the owner of a directory and not its group.
/// - As `user`, with `/` read as a sticky directory of root that others can write, the child is
///   refused by `/`: the walk reads the write bits of a directory of root as it reads any
///   other's, sticky or not. This row also shows that the walk reads `/` through the library.
///   The same holds for a child that compiles the build script, one that links and runs the
///   registry probe and one that makes either fixture of `select_tests`: each reaches the
///   judgment and fails with its refusal. The rows read no order of a child's own steps.
/// - As `user` plus one, the child is refused by the first directory, from `/` down to the
///   resolved output directory, that neither that id nor root owns. Where root owns every
///   directory of that lineage, as in a run by root, the rule refuses no id and the child takes
///   its directory.
/// - As the host's overflow id, with `/` read as owned by that id too, the child is refused by
///   `/`: the walk reads the id from the kernel. A walk that never read it would pass `/` as the
///   user's own.
/// - As `user`, with the kernel's file of the overflow id absent, the child is refused by that
///   file, with `/` read as in the third row and with every directory as it stands: [`judgment`]
///   itself passes over no error of the read, also where the lineage is private. In these two
///   rows the child looks up no directory of the lineage, the root among them, so the error comes
///   ahead of the root's first lookup; in every other row it looks the root up.
/// - As `user`, with a root of its own named [`RAW`], the child takes a directory in that root.
///
/// A refused child fails with the refusal's text on a line of its own, and the output directory
/// then holds no directory of the child's label and process id that did not stand ahead of the
/// child. The label is `probe` for the probe and `child` for every other kind.
#[test]
fn scratch_makes_no_directory_below_an_output_lineage_that_the_judgment_refuses() {
    use std::io::Read;
    use std::process::Stdio;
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
    let refused = |directory: &Path| {
        format!(
            "another user owns or can write {:?}; build under a target directory of your own and \
             a umask that clears 022",
            [directory]
        )
    };
    let by_slash = || Some(refused(Path::new("/")));
    let file = Path::new("/proc/sys/kernel/overflowuid");
    let missing = io::Error::from_raw_os_error(ENOENT);
    let by_file = Some(unread_refusal(file, &missing.to_string()));
    // The row parses the text by itself and rests on no answer of the reader that it holds. The
    // open waits at no FIFO, whatever stands at the path behind the judgment of `scratch` above.
    let host = crate::select::regular(file).unwrap();
    let host = host.expect("the host's file is a regular one");
    let mut overflow = String::new();
    host.take(64).read_to_string(&mut overflow).unwrap();
    let overflow = overflow.trim_end().parse().unwrap();
    let rows = [
        ("scratch", user, "", None),
        ("standing", user, "", None),
        ("scratch", user, "group", None),
        ("scratch", user, "root", by_slash()),
        ("build-script", user, "root", by_slash()),
        ("probe", user, "root", by_slash()),
        ("tree", user, "root", by_slash()),
        #[cfg(not(spdk_sys_asan))]
        ("warm", user, "root", by_slash()),
        ("scratch", other, "", first.map(refused)),
        ("scratch", overflow, "user", by_slash()),
        ("scratch", user, "unread", by_file.clone()),
        ("scratch", user, "absent", by_file),
        ("raw", user, "", None),
    ];
    let (log, raw) = (dir.join("looked-up"), dir.join(OsStr::from_bytes(RAW)));
    fs::DirBuilder::new().mode(0o700).create(&raw).unwrap();
    for (kind, id, slash, refusal) in rows {
        let out = if kind == "raw" { &raw } else { out };
        fs::write(&log, "").unwrap();
        let entries = || {
            let entries = fs::read_dir(out).unwrap();
            entries.map(|entry| entry.unwrap().file_name().into_encoded_bytes())
        };
        let ahead: Vec<Vec<u8>> = entries().collect();
        let child = Command::new(std::env::current_exe().unwrap())
            .current_dir(&dir)
            .args(["--exact", "--nocapture"])
            .arg("generators_tests::a_scratch_child_does_what_its_kind_names")
            .env(SCRATCH_CHILD, kind)
            .env("SPDK_SYS_SCRATCH_USER", id.to_string())
            .env("SPDK_SYS_SCRATCH_SLASH", slash)
            .env("SPDK_SYS_SCRATCH_LOG", &log)
            .env("LD_PRELOAD", "./libanswered.so")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let label = if kind == "probe" { kind } else { "child" };
        let name = format!("generators-{label}-{}-", child.id());
        let output = child.wait_with_output().unwrap();
        let said = [output.stdout, output.stderr].map(|text| String::from_utf8(text).unwrap());
        let said = said.join("\n");
        let row = format!("{kind} as the user id {id}, `/` read as {slash:?}:\n{said}");
        let records = crate::select_tests::records(&log);
        let mut looked_up = records.iter().flat_map(|(_, path)| fs::canonicalize(path));
        let unread = ["absent", "unread"].contains(&slash);
        assert_eq!(
            looked_up.any(|path| path == out || (unread && out.starts_with(path))),
            !unread,
            "a lookup of the output directory or its lineage, in {records:?}, by the child {row}"
        );
        let Some(refusal) = refusal else {
            let taken = out.join(&name).into_os_string().into_encoded_bytes();
            let mut paths = records.iter().map(|(_, path)| path.as_os_str().as_bytes());
            assert!(
                output.status.success() && paths.any(|path| path.starts_with(&taken)),
                "the child took no directory {row}"
            );
            continue;
        };
        assert!(
            !output.status.success() && said.lines().any(|line| line == refusal),
            "the child was not refused {row}"
        );
        let left =
            entries().filter(|entry| entry.starts_with(name.as_bytes()) && !ahead.contains(entry));
        assert_eq!(left.count(), 0, "the refused child left a directory {row}");
    }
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
pub(crate) fn built(dir: &Path, kind: &str, stem: &str, source: &str) -> PathBuf {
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
