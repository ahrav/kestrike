//! The fixture's own cases: which directory a [`Scratch`] takes, what its drop removes and leaves in place, and
//! what the guard of the test process's child starts holds off.
//!
//! The cases stand at the library's root, so they compile into the library's test target alone: the `service`
//! target includes `fixture`'s file by path, and with it every module that file declares.

use std::ffi::CString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, ErrorKind, PipeReader, PipeWriter, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::panic::{UnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use crate::fixture::{Scratch, held, started, started_noting, without_starts};
use crate::state::State;

/// The file each case writes into a directory the fixture must leave.
const MARKER: &str = "marker";

/// Set for the process that runs [`masked_child`] under a umask that masks the owner's write bit.
const MASKED: &str = "KESTRIKE_RECONCILER_FIXTURE_MASKED";

/// The counts the collision case covers. A fixture that names its directory by a count of the process's
/// fixtures from zero takes a planted path while the process takes at most this many fixtures.
const COUNTS: u32 = 256;

/// The directories a case made at paths of its choosing, each with its marker. The drop removes by name the
/// marker at each path and then the directory where it is empty, and no other entry.
struct Planted(Vec<PathBuf>);

impl Planted {
    /// Makes the directory `path`, mode 0700, and its marker, each by an exclusive create. A taken name at
    /// `path` fails the case and changes nothing. The directory enters the guard ahead of the marker's
    /// create, so it stands in the guard from its creation: where the marker's name is taken, the create
    /// fails the case, and the guard's drop removes the entry at that name.
    fn plant(&mut self, path: PathBuf) {
        DirBuilder::new().mode(0o700).create(&path).unwrap();
        let marker = path.join(MARKER);
        self.0.push(path);
        File::create_new(marker).unwrap();
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        for entry in &self.0 {
            let _ = fs::remove_file(entry.join(MARKER));
            let _ = fs::remove_dir(entry);
        }
    }
}

/// The text `call` panics with, and the empty text where it panics with none. A call that returns fails the
/// case.
fn panic_of(call: impl FnOnce() + UnwindSafe) -> String {
    let payload = catch_unwind(call).expect_err("the call panics");
    payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default()
}

/// The permission bits of the entry at `path`.
fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

/// Whether a descriptor of this process names the file of the device and inode numbers `numbers`. A read of
/// `/proc/self/fd/<descriptor>` gives the open file's two numbers, also where no path names the file any more.
fn open_in_this_process(numbers: (u64, u64)) -> bool {
    fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .any(|descriptor| {
            fs::metadata(descriptor.path()).is_ok_and(|open| (open.dev(), open.ino()) == numbers)
        })
}

/// A fixture takes none of the paths its name, the process id and a count form, and leaves an entry that stands
/// at one. The case makes a directory with a marker at every such path for the counts below [`COUNTS`], then
/// takes a fixture of that name: the fixture's directory is none of them and every marker stands. A fixture
/// that formed its path from those three and cleared the path ahead of the creation takes one of the
/// directories and removes its marker. The case shows the property for the entries at those paths; a name the
/// allocator itself draws and finds taken is the allocator's to pass over.
///
/// The fixture's directory stands beside the planted ones, in the temporary directory under the prefix they
/// share. A fixture that makes its directory in another place or under another prefix meets none of the
/// planted entries, whatever its allocation, and fails the case's last assertion.
///
/// The name ends in 64 random bits, so two processes of one process id that share the temporary directory make
/// their directories at different paths.
///
/// The planted directories are their owner's alone: the case reads mode 0700 on the first of them. A guard
/// that leaves the mode to the umask plants them with mode 0755 under a umask of 022.
#[test]
fn a_fixture_takes_no_path_an_entry_holds_and_leaves_each_such_entry() {
    let mut random = [0; 8];
    File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut random)
        .unwrap();
    let name = format!("taken-{:016x}", u64::from_ne_bytes(random));
    let prefix = format!("kestrike-reconciler-{name}-");
    let mut planted = Planted(Vec::new());
    for count in 0..COUNTS {
        planted.plant(std::env::temp_dir().join(format!("{prefix}{}-{count}", std::process::id())));
    }
    assert_eq!(
        mode(&planted.0[0]) & 0o777,
        0o700,
        "the mode of the planted directory {}",
        planted.0[0].display()
    );
    let scratch = Scratch::new(&name);
    let taken: Vec<&PathBuf> = planted
        .0
        .iter()
        .filter(|entry| entry.as_path() == scratch.path())
        .collect();
    let unmarked: Vec<&PathBuf> = planted
        .0
        .iter()
        .filter(|entry| !entry.join(MARKER).is_file())
        .collect();
    assert_eq!(
        (taken, unmarked),
        (Vec::new(), Vec::new()),
        "left: the planted directories that are the fixture's own, and those whose marker is gone"
    );
    assert!(
        scratch.path().parent() == Some(std::env::temp_dir().as_path())
            && scratch
                .path()
                .file_name()
                .is_some_and(|own| own.to_string_lossy().starts_with(&prefix)),
        "{} is no entry of the temporary directory under the prefix {prefix}, where the planted directories \
         stand",
        scratch.path().display()
    );
}

/// Two fixtures of one name that live at once are two directories: a file in the first stands through the
/// creation and the drop of the second. A fixture whose path two calls of one name share in one process fails
/// the case, whether it clears the path ahead of the creation, stops at the taken name, or removes the shared
/// directory at the second's drop.
#[test]
fn two_live_fixtures_of_one_name_are_two_directories() {
    let first = Scratch::new("twice");
    let file = first.path().join(MARKER);
    fs::write(&file, b"").unwrap();
    let second = Scratch::new("twice");
    let apart = second.path() != first.path();
    let through_creation = file.is_file();
    drop(second);
    assert_eq!(
        (apart, through_creation, file.is_file()),
        (true, true, true),
        "left: whether the two paths differ, and whether the first's file stands behind the second's creation \
         and behind its drop"
    );
}

/// A drop leaves a directory that took the fixture's path, and leaves the acquired directory where it was
/// moved. The case writes a marker into the acquired directory, moves it aside, makes another directory with
/// a marker at its path and drops the fixture: both markers stand. A drop that removes the tree at the path,
/// whichever directory stands there, removes the replacement's marker. The acquired directory stays alive
/// aside until the fixture has dropped, so the replacement cannot take its inode number.
#[test]
fn a_drop_leaves_a_directory_that_replaced_the_acquired_one() {
    let aside = Scratch::new("replaced-aside");
    let scratch = Scratch::new("replaced");
    let path = scratch.path().to_owned();
    fs::write(path.join(MARKER), b"").unwrap();
    let moved = aside.path().join("acquired");
    fs::rename(&path, &moved).unwrap();
    let mut replacement = Planted(Vec::new());
    replacement.plant(path.clone());
    let marker = path.join(MARKER);
    drop(scratch);
    assert_eq!(
        (marker.is_file(), moved.join(MARKER).is_file()),
        (true, true),
        "left: whether the marker stands in the directory at {}, which the fixture never acquired, and \
         whether the one in the acquired directory moved aside does",
        path.display()
    );
}

/// A drop leaves a link that took the fixture's path, also where the link names the acquired directory. The
/// case writes a marker into the acquired directory, moves it aside, puts a link to it at its path and drops
/// the fixture: the link stands as a link, and the marker stands in the directory it names. A drop that reads
/// the path through the link finds the acquired directory's two numbers and removes the marker.
#[test]
fn a_drop_leaves_a_link_at_its_path_to_the_acquired_directory() {
    let aside = Scratch::new("linked-aside");
    let scratch = Scratch::new("linked");
    let path = scratch.path().to_owned();
    File::create_new(path.join(MARKER)).unwrap();
    let moved = fs::canonicalize(aside.path()).unwrap().join("acquired");
    fs::rename(&path, &moved).unwrap();
    symlink(&moved, &path).unwrap();
    drop(scratch);
    let linked = fs::symlink_metadata(&path).is_ok_and(|found| found.is_symlink());
    let _ = fs::remove_file(&path);
    assert_eq!(
        (linked, moved.join(MARKER).is_file()),
        (true, true),
        "left: whether the link stands at {} as a link, and whether the marker stands in the directory it \
         names",
        path.display()
    );
}

/// A drop removes the acquired directory with the files, directories and links below it, and removes a link as
/// a link: the directory outside the fixture that the link names keeps its marker. A drop that removes nothing
/// leaves the fixture's directory, and a removal that follows the link removes the outside marker. The link
/// names the outside directory by its absolute path, and the case reads the marker through the link ahead of
/// the drop.
#[test]
fn a_drop_removes_the_acquired_tree_and_follows_no_link_out_of_it() {
    let outside = Scratch::new("dropped-outside");
    let marker = outside.path().join(MARKER);
    fs::write(&marker, b"").unwrap();
    let scratch = Scratch::new("dropped");
    let path = scratch.path().to_owned();
    fs::create_dir_all(path.join("nested/below")).unwrap();
    fs::write(path.join("nested/below/file"), b"").unwrap();
    let link = path.join("nested/link");
    symlink(fs::canonicalize(outside.path()).unwrap(), &link).unwrap();
    assert!(link.join(MARKER).is_file(), "the link reaches the marker");
    drop(scratch);
    assert_eq!(
        (
            fs::symlink_metadata(&path)
                .map(drop)
                .map_err(|error| error.kind()),
            marker.is_file()
        ),
        (Err(ErrorKind::NotFound), true),
        "left: what a read of {} gives behind the drop, and whether the marker outside it stands",
        path.display()
    );
}

/// A drop leaves a directory made again at the fixture's path. The case removes the fixture's directory, makes
/// a directory with a marker at its path and drops the fixture: the marker stands. The fixture holds the
/// removed directory open, so its inode stays taken and the new directory has another number. A fixture that
/// keeps a copy of the two numbers removes the new directory where the file system hands it the freed inode
/// number. A file system may hand a freed number on late or never, so the case reads the hold itself: behind
/// the removal a descriptor of the process names the removed directory, and a fixture that keeps a copy has
/// none.
#[test]
fn a_drop_leaves_a_directory_made_again_at_its_path() {
    let scratch = Scratch::new("again");
    let path = scratch.path().to_owned();
    let acquired = fs::symlink_metadata(&path).unwrap();
    fs::remove_dir(&path).unwrap();
    assert!(
        open_in_this_process((acquired.dev(), acquired.ino())),
        "no descriptor of the process names the directory removed at {}, so its inode number is free for the \
         next directory",
        path.display()
    );
    let mut again = Planted(Vec::new());
    again.plant(path.clone());
    drop(scratch);
    assert!(
        path.join(MARKER).is_file(),
        "the drop removed the marker of {}, a directory made behind the fixture's own",
        path.display()
    );
}

/// A drop returns where no entry stands at the fixture's path. The case removes a fixture's directory and drops
/// the fixture. The drop's read of the path fails there, and nothing is the fixture's to remove: a drop that
/// panics at the failed read fails the case.
#[test]
fn a_drop_returns_where_no_entry_stands_at_its_path() {
    let scratch = Scratch::new("gone");
    fs::remove_dir(scratch.path()).unwrap();
    assert!(
        catch_unwind(move || drop(scratch)).is_ok(),
        "the drop panicked at a path that holds no entry"
    );
}

/// The fixture's open refuses what is not the directory the allocator made: a link to a directory, and a
/// directory that holds an entry. Either stands at a fixture's path only where a party replaced the directory
/// between its creation and the open, and an open that takes one hands the fixture a directory its call never
/// made. The open of an empty directory returns it with mode 0700. A directory the open refuses stays as it
/// was: the case sets the mode of the directory that holds an entry to 0750 ahead of the refusal, and reads
/// that mode and the entry behind it. An open that sets the mode ahead of its reading of the entries leaves
/// mode 0700 on a directory it then refuses.
#[test]
fn the_open_refuses_a_link_and_a_directory_that_holds_an_entry() {
    let scratch = Scratch::new("opened");
    let (empty, link, full) = (
        scratch.path().join("empty"),
        scratch.path().join("link"),
        scratch.path().join("full"),
    );
    DirBuilder::new().mode(0o750).create(&empty).unwrap();
    symlink("empty", &link).unwrap();
    fs::create_dir(&full).unwrap();
    fs::set_permissions(&full, fs::Permissions::from_mode(0o750)).unwrap();
    File::create_new(full.join(MARKER)).unwrap();
    drop(held(&empty));
    assert_eq!(mode(&empty), 0o700);
    let refused = |path: &Path| panic_of(|| drop(held(path)));
    assert_eq!(
        (refused(&link), refused(&full)),
        (
            format!(
                "{} is no directory of the opened one's device and inode numbers",
                link.display()
            ),
            format!("{} holds an entry", full.display())
        )
    );
    assert_eq!(
        (mode(&full), full.join(MARKER).is_file()),
        (0o750, true),
        "left: the mode of {} behind its refusal, and whether its marker stands",
        full.display()
    );
}

/// Runs the case `case` of this test binary alone in the process that `command` starts, and fails the calling
/// case with the child's output unless that one case passes there. `command` ends in the binary's path. The
/// process starts through [`started`], with no standard input and its output captured, and the wait for it
/// holds no side of the guard.
fn run_alone(command: &mut Command, case: &str) {
    let output = started(
        command
            .args([case, "--exact", "--nocapture", "--test-threads", "1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .and_then(Child::wait_with_output)
    .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && printed.contains("test result: ok. 1 passed"),
        "{printed}{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A fixture's directory has mode 0700 and takes a file under a umask that masks the owner's write bit. A umask
/// is the process's, and the cases of one process share it, so the case runs [`masked_child`] in a process of
/// this test binary that a shell starts behind `umask 0200`. A fixture that leaves its directory's mode to the
/// umask makes a directory its owner cannot write: the child can make no entry there, and the mode it would
/// read is not 0700.
#[test]
fn a_fixture_is_mode_0700_under_a_umask_that_masks_the_owner_s_write_bit() {
    run_alone(
        Command::new("sh")
            .args(["-c", "umask 0200 && exec \"$0\" \"$@\""])
            .arg(std::env::current_exe().unwrap())
            .env(MASKED, "1"),
        "fixture_tests::masked_child",
    );
}

/// The child of the case above. Under [`MASKED`] it takes a fixture, reads that a directory it makes inside
/// lacks the owner's write bit, so the umask is the one the parent asked for, reads the fixture's mode and
/// writes a file into the fixture. With no [`MASKED`] it does nothing.
#[test]
fn masked_child() {
    if std::env::var_os(MASKED).is_none() {
        return;
    }
    let scratch = Scratch::new("masked");
    let plain = scratch.path().join("plain");
    fs::create_dir(&plain).unwrap();
    assert_eq!(
        (mode(&plain) & 0o200, mode(scratch.path())),
        (0, 0o700),
        "left: the owner's write bit of a directory made under the umask, and the fixture's mode"
    );
    scratch.write("input", "text");
}

/// A label and a file name are one ordinary path component each, and the fixture refuses any other ahead of a
/// path being built: an empty text, `.`, `..`, and a text with a separator. A label with a separator names a
/// directory below another entry of the temporary directory, and a name that starts with `./` puts the staged
/// file beside the fixture's directory. The case reads each refusal's text, and that the refused names left
/// the fixture's directory as it stood: its one file stands at the path a write of `/input` stages at, so a
/// write that removes its staged path ahead of the refusal removes it.
#[test]
fn a_label_and_a_name_of_more_than_one_path_component_are_refused() {
    for label in ["", ".", "..", "a/b", "/a", "a/"] {
        assert_eq!(
            panic_of(|| drop(Scratch::new(label))),
            format!("the label {label:?} is not one path component")
        );
    }
    let scratch = Scratch::new("named");
    File::create_new(scratch.path().join("input.staged")).unwrap();
    for name in ["", ".", "..", "a/b", "./input", "/input", "input/"] {
        assert_eq!(
            panic_of(|| drop(scratch.write(name, ""))),
            format!("the name {name:?} is not one path component")
        );
    }
    let left: Vec<_> = fs::read_dir(scratch.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        left,
        ["input.staged"],
        "left: the entries of {} behind the refused names",
        scratch.path().display()
    );
}

/// The removal reaches the held directory's entries and leaves those of a directory that took the path. The
/// case writes a file into a fixture's directory, moves the directory aside, makes a directory with a marker
/// at its path and calls the removal, as a drop does whose read of the path came ahead of the move: the marker
/// stands, and the moved directory's file is gone. A removal that names its entries by the fixture's path
/// removes the marker and leaves the file.
#[test]
fn the_removal_goes_through_the_held_directory() {
    let aside = Scratch::new("cleared-aside");
    let scratch = Scratch::new("cleared");
    let path = scratch.path().to_owned();
    File::create_new(path.join("inside")).unwrap();
    let moved = aside.path().join("held");
    fs::rename(&path, &moved).unwrap();
    let mut taken = Planted(Vec::new());
    taken.plant(path.clone());
    scratch.clear();
    assert_eq!(
        (path.join(MARKER).is_file(), moved.join("inside").exists()),
        (true, false),
        "left: whether the marker stands in the directory that took {}, and whether the held directory's \
         file stands",
        path.display()
    );
}

/// `path` as a mount table writes it: a space, a tab, a line feed and a backslash each as a backslash and the
/// byte's three octal digits.
fn escaped(path: &Path) -> String {
    path.to_str()
        .unwrap()
        .chars()
        .map(|character| match character {
            ' ' | '\t' | '\n' | '\\' => format!("\\{:03o}", u32::from(character)),
            other => other.to_string(),
        })
        .collect()
}

/// Whether the marker in a fixture of the label `label` stands behind [`Scratch::cleanup`] under `table`. The
/// table is written to a file with `@ROOT@` replaced by the fixture's canonical path as a mount table writes
/// it and `@DEVICE@` by the device number of the fixture's directory; with no table the cleanup is handed a
/// path that names no file. The fixture's drop, under the process's own table, removes what the cleanup left.
fn stands_under(label: &str, table: Option<&str>) -> bool {
    let tables = Scratch::new("mount-table");
    let scratch = Scratch::new(label);
    let marker = scratch.path().join(MARKER);
    File::create_new(&marker).unwrap();
    let root = fs::canonicalize(scratch.path()).unwrap();
    let device = fs::metadata(&root).unwrap().dev();
    let device = format!("{}:{}", libc::major(device), libc::minor(device));
    let file = tables.path().join("table");
    if let Some(text) = table {
        let text = text
            .replace("@ROOT@", &escaped(&root))
            .replace("@DEVICE@", &device);
        fs::write(&file, text).unwrap();
    }
    scratch.cleanup(&file);
    marker.is_file()
}

/// The cleanup leaves a tree that the mount table gives a mount point, at its root or below it, and a tree
/// whose table it cannot read whole. Each row takes a fixture with a marker and hands the cleanup a table. In
/// the first four the table holds two mounts of the device the fixture stands on, the file system at `/` and a
/// bind of it at the row's mount point: below the root, at the root, below a root whose name holds a space,
/// which the table writes as `\040`, and at a sibling whose name starts with the root's name. The marker
/// stands in the first three, and the sibling leaves the cleanup free. In the last five the table cannot be
/// read whole, and the marker stands: a table of no line, a line cut short ahead of its mount point, a mount
/// point with a broken escape, a table in the form of `/proc/mounts`, and no table.
///
/// A cleanup with no read of the table removes each of the eight trees that must stand. One that compares
/// device numbers finds no other device and removes the first three, one that compares a mount point's text
/// as the table writes it, with `\040` in place, removes the third, and one that compares a text prefix
/// leaves the fourth. One that takes a table of no line for a table of no mount removes the fifth, and one
/// that passes over a line it cannot parse removes the sixth, seventh and eighth.
#[test]
fn a_cleanup_leaves_a_tree_that_holds_a_mount_point_or_whose_table_it_cannot_read() {
    let bound = |point: &str| {
        format!(
            "21 1 @DEVICE@ / / rw,relatime - xfs /dev/root rw\n\
             22 21 @DEVICE@ /bound {point} rw,relatime - xfs /dev/root rw\n"
        )
    };
    assert_eq!(
        [
            stands_under("mount-below", Some(&bound("@ROOT@/below"))),
            stands_under("mount-at", Some(&bound("@ROOT@"))),
            stands_under("mount point", Some(&bound("@ROOT@/below"))),
            stands_under("mount-beside", Some(&bound("@ROOT@-beside"))),
            stands_under("mount-none", Some("")),
            stands_under("mount-cut-short", Some("22 21 @DEVICE@ /bound\n")),
            stands_under("mount-escape", Some(&bound("/elsewhere\\04"))),
            stands_under("mount-other-form", Some("/dev/root / xfs rw 0 0\n")),
            stands_under("mount-unread", None),
        ],
        [true, true, true, false, true, true, true, true, true],
        "left: whether the marker stands behind a cleanup whose table names a mount point below the root, at \
         the root, below a root whose name holds a space, and beside the root; whose table holds no line, a \
         line cut short, a mount point with a broken escape, and a line of another form; and whose table \
         cannot be read"
    );
}

/// The cleanup holds the mount table against the root's canonical path. The case runs the mount table's case
/// once more, in a process of this test binary whose temporary directory is named through `/proc/self/root`,
/// a link to the root directory. A fixture's path as given then runs through that link. The tables name each
/// mount point by the root's canonical path, as the kernel's table does, and by its components such a mount
/// point lies below no path that runs through the link. A cleanup that compares the path as given finds no
/// mount point at its root or below it, and removes the first three trees, which must stand.
#[test]
fn a_cleanup_holds_the_mount_table_against_the_root_s_canonical_path() {
    let canonical = fs::canonicalize(std::env::temp_dir()).unwrap();
    let through = Path::new("/proc/self/root").join(canonical.strip_prefix("/").unwrap());
    run_alone(
        Command::new(std::env::current_exe().unwrap()).env("TMPDIR", through),
        "fixture_tests::a_cleanup_leaves_a_tree_that_holds_a_mount_point_or_whose_table_it_cannot_read",
    );
}

/// The cleanup leaves a tree that was moved aside, with another directory made at its path, while the mount
/// table was read. Such a table names the moved tree's mount point under the tree's new name, which lies
/// below no path the cleanup took ahead of the read, and the handle still reaches the moved tree. The case
/// hands the cleanup a FIFO for its table. A second thread opens the FIFO for writing, which returns once
/// the cleanup, behind its first match of the root, has opened it for the read. The thread moves the
/// fixture's directory into another fixture's, plants a directory with a marker at its path, and writes a
/// table that names a mount point at `below` in the moved tree. The moved tree's two files stand, and the
/// marker stands. A cleanup that judges the table by the root it matched ahead of the read finds no mount
/// point below that root and removes the moved tree's entries through the handle.
///
/// A cleanup that returns with no read of the table leaves the second thread at its open. The reader that
/// the case opens behind the cleanup lets the thread go on, and the case fails at its first reading: the
/// thread did not act while the read waited.
#[test]
fn a_cleanup_leaves_a_tree_that_was_moved_aside_while_the_mount_table_was_read() {
    let aside = Scratch::new("moved-aside");
    let scratch = Scratch::new("moved");
    let path = scratch.path().to_owned();
    fs::create_dir(path.join("below")).unwrap();
    File::create_new(path.join("below/inside")).unwrap();
    File::create_new(path.join("inside")).unwrap();
    let table = aside.path().join("table");
    let name = CString::new(table.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let moved = fs::canonicalize(aside.path()).unwrap().join("moved");
    let mut replacement = Planted(Vec::new());
    let returned = AtomicBool::new(false);
    let while_read = thread::scope(|scope| {
        let mover = scope.spawn(|| {
            let mut writer = File::options().write(true).open(&table).unwrap();
            let while_read = !returned.load(Ordering::SeqCst);
            fs::rename(&path, &moved).unwrap();
            replacement.plant(path.clone());
            let text = format!(
                "21 1 8:1 / / rw,relatime - xfs /dev/root rw\n\
                 22 21 8:1 /bound {} rw,relatime - xfs /dev/root rw\n",
                escaped(&moved.join("below"))
            );
            writer.write_all(text.as_bytes()).unwrap();
            while_read
        });
        scratch.cleanup(&table);
        returned.store(true, Ordering::SeqCst);
        let _reader = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&table);
        mover.join().unwrap()
    });
    assert_eq!(
        (
            while_read,
            moved.join("inside").is_file(),
            moved.join("below/inside").is_file(),
            path.join(MARKER).is_file()
        ),
        (true, true, true, true),
        "left: whether the tree was moved while the cleanup read its table; whether the moved tree's file \
         stands, and the file below its mount point; and whether the marker stands in the directory made at \
         {}",
        path.display()
    );
}

/// The byte on the gate that lets a child at its hook go on to its exec. Any other byte ends the child there.
const GO: u8 = b'g';

/// The next byte of the notes pipe, and the pipe's end where each writer has closed it with no byte left.
fn noted(notes: &mut PipeReader) -> Result<char, ErrorKind> {
    let mut note = [0];
    notes.read_exact(&mut note).map_err(|error| error.kind())?;
    Ok(char::from(note[0]))
}

/// The gate of the case below and the thread that starts its child. The child stands at its hook until it
/// reads a byte of the gate. [`Gated::ended`] writes that byte, joins the thread and reaps the child, and the
/// drop calls it with a byte other than [`GO`] where the case has not: the drop runs on the unwind of a failed
/// assertion too, so the case leaves no child behind on a pass or on a failure. The gate's write end stays
/// open until this value drops, behind the thread's end.
struct Gated {
    go: PipeWriter,
    starter: Option<JoinHandle<io::Result<Child>>>,
}

impl Gated {
    /// Writes `word` on the gate, joins the starting thread and returns the exit status of the child it
    /// started. Returns a text where no status stands: the start's error, as it is for a child the gate ended
    /// at its hook, a panic of the thread, or no thread. A write that finds no reader changes nothing: the
    /// child is past its hook then. The caller holds no sharing side, since the thread's start can wait for
    /// that side's release.
    fn ended(&mut self, word: u8) -> Result<ExitStatus, String> {
        let Some(starter) = self.starter.take() else {
            return Err("no thread started a child".to_owned());
        };
        let _ = self.go.write_all(&[word]);
        match starter.join() {
            Ok(started) => started
                .and_then(|mut child| child.wait())
                .map_err(|error| error.to_string()),
            Err(_) => Err("the starting thread panicked".to_owned()),
        }
    }
}

impl Drop for Gated {
    fn drop(&mut self) {
        let _ = self.ended(!GO);
    }
}

/// A child started beside a hold of a state directory's lock is forked behind the hold and holds no copy of
/// the lock. The case holds the sharing side of the guard as a case does that takes one lock twice, takes a
/// state directory's lock, and starts a thread that starts `true` through [`started_noting`]. The start
/// writes `w` on the notes pipe where it finds the guard taken. The child's hook, which runs behind its fork
/// and ahead of its exec, writes `c` and stands at a read of the gate. The case reads one note under the
/// lock, releases the lock, takes it again, and only then releases the sharing side.
///
/// The expected values come from the rule. The second take of a released lock succeeds, and the note under
/// the lock is `w`: the start waits for the hold's end. A starting path that takes no side forks at once.
/// The note under the lock is then `c`, the child stands at its hook with a copy of the lock's descriptor,
/// and the second take is refused as busy. No wait of the case is a pause: each is a read of a pipe that ends
/// at a note or at the pipe's end.
///
/// Behind the hold the start goes on, so the next note is `c`, and the child let go runs `true` to its end. A
/// starting path that writes `w` and forks no child fails there.
#[test]
fn a_child_started_beside_a_hold_of_a_state_lock_is_forked_behind_it_and_holds_no_copy_of_it() {
    let scratch = Scratch::new("beside-a-start");
    let path = scratch.path().join("state");
    let (mut notes, note) = io::pipe().unwrap();
    let (gate, go) = io::pipe().unwrap();
    let (note_fd, gate_fd, go_fd) = (note.as_raw_fd(), gate.as_raw_fd(), go.as_raw_fd());
    let mut command = Command::new("true");
    // SAFETY: the hook runs in the forked child ahead of its `execve`. `close`, `write` and `read` are
    // async-signal-safe. The hook writes from the static byte string `b"c"` and reads into a stack buffer, on
    // descriptors the child inherited; its error carries a raw number and allocates nothing. The starting
    // thread holds `note` and `gate` open until `started_noting` returns, and `gated` holds `go` open until it
    // drops, behind that thread's end, so each number names an open pipe end at the fork. The hook closes its
    // copy of the gate's write end first, so its read ends when this process exits with the gate unwritten.
    unsafe {
        command.pre_exec(move || {
            let mut word = [0_u8];
            let let_go = libc::close(go_fd) == 0
                && libc::write(note_fd, b"c".as_ptr().cast(), 1) == 1
                && libc::read(gate_fd, word.as_mut_ptr().cast(), 1) == 1
                && word[0] == GO;
            if let_go {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::ECANCELED))
            }
        });
    }
    // `gated` stands ahead of the sharing side, so an unwind releases that side before the drop joins the
    // starting thread, whose start waits for it.
    let mut gated = Gated { go, starter: None };
    let no_start = without_starts();
    let first = State::create(&path).unwrap();
    gated.starter = Some(thread::spawn(move || {
        let child = started_noting(&mut command, || (&note).write_all(b"w").unwrap());
        drop((note, gate));
        child
    }));
    let under_the_lock = noted(&mut notes);
    drop(first);
    let again = State::open(&path)
        .map(drop)
        .map_err(|error| format!("{error:?}"));
    drop(no_start);
    assert_eq!(
        (under_the_lock, again),
        (Ok('w'), Ok(())),
        "left: the note read under the lock, where `w` is a start that waits for the hold's end and `c` a \
         child forked under the lock, and the second take of the lock behind its release"
    );
    let behind = noted(&mut notes);
    let ran = gated.ended(GO).map(|status| status.success());
    assert_eq!(
        (behind, ran),
        (Ok('c'), Ok(true)),
        "left: the note behind the hold, where `c` is the child at its hook, and whether the child ran `true` \
         to its end once the gate let it go"
    );
}
