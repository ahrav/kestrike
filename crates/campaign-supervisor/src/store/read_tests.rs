//! Bounded reads, confined opens and bounded listings against real entries
//! on the Cargo target directory's filesystem.

use std::ffi::CStr;
use std::fs::{self, File};
use std::os::unix::fs::{MetadataExt, symlink};

use super::fixture::{Case, bind, name, observed, scripted, vanished};
use super::{Error, Name, Store, Unreadable};
use crate::exit::Supervisor;
use crate::step::{Outcome, Step};
use crate::sys;

/// A file within its bound reads back exactly; one byte past the bound is
/// refused after reading at most bound + 1 bytes; an absent name is `None`.
#[test]
fn a_read_takes_a_regular_file_up_to_its_bound() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    fs::write(case.state.join("exact"), b"0123").expect("the file is written");
    fs::write(case.state.join("over"), b"01234").expect("the file is written");
    let read = store
        .read(store.root(), &name("exact"), 4)
        .expect("the read succeeds");
    assert_eq!(read.expect("the file exists").bytes(), b"0123");
    assert!(matches!(
        store.read(store.root(), &name("over"), 4),
        Err(Unreadable::Oversize)
    ));
    // A terabyte-long sparse file refuses after bound + 1 bytes; a read
    // without that limit would try to buffer all of it.
    File::create(case.state.join("sparse"))
        .and_then(|file| file.set_len(1 << 40))
        .expect("the sparse file is made");
    assert!(matches!(
        store.read(store.root(), &name("sparse"), 4),
        Err(Unreadable::Oversize)
    ));
    assert!(matches!(
        store.read(store.root(), &name("absent"), 4),
        Ok(None)
    ));
}

/// A symlink, a FIFO, a socket and a directory at a record's name are
/// refused, and the FIFO's open returns at once with no writer present; a
/// socket fails its open with `ENXIO`.
#[test]
fn symlinks_fifos_and_directories_are_refused_without_blocking() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    fs::write(case.root.join("outside"), b"outside").expect("the target is written");
    symlink(case.root.join("outside"), case.state.join("link")).expect("the symlink is made");
    let state = File::open(&case.state).expect("the state directory opens");
    sys::mkfifo(&state, c"fifo").expect("the FIFO is made");
    fs::create_dir(case.state.join("directory")).expect("the directory is made");
    let _socket = bind(&case.state, "socket");
    assert!(matches!(
        store.read(store.root(), &name("socket"), 64),
        Err(Unreadable::Io(error)) if error.raw_os_error() == Some(libc::ENXIO)
    ));
    assert!(matches!(
        store.open_dir(store.root(), &name("fifo")),
        Err(Unreadable::Io(error)) if error.raw_os_error() == Some(libc::ENOTDIR)
    ));
    assert!(matches!(
        store.read(store.root(), &name("link"), 64),
        Err(Unreadable::Symlink)
    ));
    assert!(matches!(
        store.read(store.root(), &name("fifo"), 64),
        Err(Unreadable::NotRegular)
    ));
    assert!(matches!(
        store.read(store.root(), &name("directory"), 64),
        Err(Unreadable::NotRegular)
    ));
    assert!(matches!(
        store.open_dir(store.root(), &name("link")),
        Err(Unreadable::Symlink)
    ));
    fs::write(case.state.join("file"), b"").expect("the file is written");
    assert!(matches!(
        store.open_dir(store.root(), &name("file")),
        Err(Unreadable::Io(error)) if error.raw_os_error() == Some(libc::ENOTDIR)
    ));
    assert!(matches!(
        store.open_dir(store.root(), &name("absent")),
        Ok(None)
    ));
}

/// `open_file` opens a regular file of any size for streaming with the
/// identity it had, and refuses a symlink, a FIFO without blocking, and a
/// directory; an absent name is `None`.
#[test]
fn an_opened_file_streams_and_other_kinds_are_refused() {
    use std::io::Read as _;
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    fs::write(case.state.join("file"), b"bytes").expect("the file is written");
    let mut opened = store
        .open_file(store.root(), &name("file"))
        .expect("the open succeeds")
        .expect("the file exists");
    let mut bytes = Vec::new();
    opened.read_to_end(&mut bytes).expect("the file reads");
    assert_eq!(bytes, b"bytes");
    let status = fs::metadata(case.state.join("file")).expect("it exists");
    assert_eq!(opened.identity(), super::Identity::from(&status));
    symlink(case.state.join("file"), case.state.join("link")).expect("the symlink is made");
    let state = File::open(&case.state).expect("the state directory opens");
    sys::mkfifo(&state, c"fifo").expect("the FIFO is made");
    fs::create_dir(case.state.join("directory")).expect("the directory is made");
    let open = |entry| store.open_file(store.root(), &name(entry));
    assert!(matches!(open("link"), Err(Unreadable::Symlink)));
    assert!(matches!(open("fifo"), Err(Unreadable::NotRegular)));
    assert!(matches!(open("directory"), Err(Unreadable::NotRegular)));
    assert!(matches!(open("absent"), Ok(None)));
}

/// The kernel's symlink and mount-crossing errors become their refusals,
/// and every other errno stays an I/O failure.
#[test]
fn resolution_errors_map_to_their_refusals() {
    let unreadable = |errno| Unreadable::from(std::io::Error::from_raw_os_error(errno));
    assert!(matches!(unreadable(libc::ELOOP), Unreadable::Symlink));
    assert!(matches!(unreadable(libc::EXDEV), Unreadable::CrossMount));
    assert!(matches!(unreadable(libc::ENOENT), Unreadable::Io(_)));
}

#[test]
fn read_host_takes_the_open_s_enoent_alone_as_an_absent_file() {
    let case = Case::new();
    let path = case.root.join("file");
    fs::write(&path, b"bytes").expect("the file is written");
    let absent = super::read_host(&case.root.join("absent"), 64);
    assert!(matches!(absent, Ok(None)), "{absent:?}");
    let enoent = Outcome::Errno(libc::ENOENT);
    let (opened, reached) = scripted([(0, enoent)], || super::read_host(&path, 64));
    assert!(
        matches!(opened, Some(Ok(None))),
        "the open's ENOENT reads as an absent file: {opened:?}"
    );
    assert_eq!(reached, [Step::Open]);
    let (status, reached) = scripted([(1, enoent)], || super::read_host(&path, 64));
    assert!(
        matches!(&status, Some(Err(error)) if vanished(error)),
        "the status query's ENOENT is a host fault: {status:?}"
    );
    assert_eq!(reached, [Step::Open, Step::Stat]);
    let (read, _) = scripted([], || super::read_host(&path, 64));
    assert!(
        matches!(&read, Some(Ok(Some(bytes))) if bytes == b"bytes"),
        "{read:?}"
    );
}

/// For both the opened file and its pinned descriptor, `current_mode`
/// queries `Step::Stat` once and returns the mode masked with `0o7777`,
/// preserving the set-user-ID bit. If the query fails, `current_mode`
/// propagates its errno.
#[test]
fn the_current_mode_is_the_permission_bits_of_one_status_query() {
    use std::os::unix::fs::PermissionsExt;
    let case = Case::new();
    let path = case.root.join("file");
    fs::write(&path, b"bytes").expect("the file is written");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o4750)).expect("the mode is set");
    let status = fs::metadata(&path).expect("the file has a status").mode();
    assert_eq!(
        (status & 0o7777, status & libc::S_IFMT),
        (0o4750, libc::S_IFREG),
        "premise: the status holds the set-user-ID bit and the file type"
    );
    let read = |mode: &dyn Fn() -> std::io::Result<u32>, fault: Option<i32>| {
        let fault = fault.map(|errno| (0, Outcome::Errno(errno)));
        let (mode, reached) = scripted(fault, mode);
        let mode = mode.expect("the read returns");
        (mode.map_err(|error| error.raw_os_error()), reached)
    };
    let opened = super::open_host(&path).expect("the file opens");
    let mode = || opened.current_mode();
    assert_eq!(read(&mode, None), (Ok(0o4750), vec![Step::Stat]));
    assert_eq!(
        read(&mode, Some(libc::EIO)),
        (Err(Some(libc::EIO)), vec![Step::Stat])
    );
    let pinned = opened.pinned().expect("the file is pinned");
    let mode = || pinned.current_mode();
    assert_eq!(read(&mode, None), (Ok(0o4750), vec![Step::Stat]));
    assert_eq!(
        read(&mode, Some(libc::EIO)),
        (Err(Some(libc::EIO)), vec![Step::Stat])
    );
}

/// The confined open refuses a parent component, a mount crossing and a
/// procfs magic link, each beneath a real directory handle.
#[test]
fn a_confined_open_stays_beneath_its_handle_on_one_mount() {
    let case = Case::new();
    let flags = libc::O_RDONLY | libc::O_DIRECTORY;
    let errno = |dir: &File, name: &CStr, flags| {
        sys::open_beneath(dir, name, flags, 0)
            .map(drop)
            .map_err(|e| e.raw_os_error())
    };
    let state = File::open(&case.state).expect("the state directory opens");
    assert_eq!(errno(&state, c"..", flags), Err(Some(libc::EXDEV)));
    let parent = sys::open_parent(&state).expect("the parent opens");
    let (opened, expected) = (
        parent.metadata().expect("the parent stats"),
        fs::metadata(&case.root).expect("the root stats"),
    );
    assert_eq!(
        (opened.dev(), opened.ino()),
        (expected.dev(), expected.ino())
    );
    let root = File::open("/").expect("the root directory opens");
    assert_eq!(errno(&root, c"proc", flags), Err(Some(libc::EXDEV)));
    let process = File::open("/proc/self").expect("the process directory opens");
    assert_eq!(
        errno(&process, c"exe", libc::O_RDONLY),
        Err(Some(libc::ELOOP))
    );
}

/// A listing returns every name sorted and refuses one entry past its
/// bound with exit 4 instead of returning a truncated listing.
#[test]
fn a_listing_past_its_bound_is_refused() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    let dir = case.state.join("jobs");
    fs::create_dir(&dir).expect("the directory is made");
    for entry in ["c", "a", "b"] {
        fs::write(dir.join(entry), b"").expect("the entry is written");
    }
    let jobs = store
        .open_dir(store.root(), &name("jobs"))
        .expect("the directory opens")
        .expect("it exists");
    let listed = store.list(&jobs, 3).expect("three entries fit the bound");
    assert_eq!(listed, [name("a"), name("b"), name("c")]);
    let refused = store.list(&jobs, 2);
    assert!(matches!(refused, Err(Error::ScanBound)));
    assert_eq!(refused.unwrap_err().exit(), Supervisor::Held);
}

/// An entry whose name breaks the name rules fails the listing with exit 4
/// and names the entry, in a subdirectory and in the root, so no caller
/// acts on a listing that omits it. The root's own `.state` and `.staging`
/// are left out of its listing and count toward its bound; in a
/// subdirectory a `.state` entry is foreign.
#[test]
fn a_foreign_name_fails_the_listing() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    assert_eq!(store.list(store.root(), 2).expect("the root lists"), []);
    assert!(matches!(store.list(store.root(), 1), Err(Error::ScanBound)));
    fs::create_dir(case.state.join("jobs")).expect("the directory is made");
    let jobs = store
        .open_dir(store.root(), &name("jobs"))
        .expect("the directory opens")
        .expect("it exists");
    let foreign = |dir, entry: &str| {
        let refused = store.list(dir, 8);
        assert!(
            matches!(&refused, Err(Error::Foreign(name)) if name == entry),
            "{entry}: {refused:?}"
        );
        assert_eq!(refused.unwrap_err().exit(), Supervisor::Held);
    };
    for entry in ["not a name", ".state"] {
        let path = case.state.join("jobs").join(entry);
        fs::write(&path, b"").expect("the entry is written");
        foreign(&jobs, entry);
        fs::remove_file(&path).expect("the entry is removed");
    }
    fs::write(case.state.join(".other"), b"").expect("the entry is written");
    foreign(store.root(), ".other");
}

/// A directory the listing cannot read fails the listing with exit 4; it
/// never reads as an empty directory. A scripted `EACCES` on the listing
/// call checks the propagation for every user, and a mode-000 directory
/// checks the kernel's refusal for a user other than root, which reads
/// through mode bits.
#[test]
fn an_unreadable_directory_is_a_failed_listing() {
    use std::os::unix::fs::PermissionsExt;
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    let dir = case.state.join("jobs");
    fs::create_dir(&dir).expect("the directory is made");
    fs::write(dir.join("a"), b"").expect("the entry is written");
    let jobs = store
        .open_dir(store.root(), &name("jobs"))
        .expect("the directory opens")
        .expect("it exists");
    let list = 1;
    let (listed, reached) = scripted(Some((list, Outcome::Errno(libc::EACCES))), || {
        store.list(&jobs, 8)
    });
    assert_eq!(reached.len(), list + 1, "{reached:?}");
    assert_eq!(reached[list], Step::List);
    let listed = listed.expect("the listing runs");
    assert!(
        matches!(&listed, Err(Error::Io(error)) if error.raw_os_error() == Some(libc::EACCES)),
        "{listed:?}"
    );
    if sys::euid() == 0 {
        return;
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).expect("the mode changes");
    let listed = store.list(&jobs, 8);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("the mode is restored");
    assert!(
        matches!(&listed, Err(Error::Io(error)) if error.raw_os_error() == Some(libc::EACCES)),
        "{listed:?}"
    );
    assert_eq!(listed.unwrap_err().exit(), Supervisor::Held);
}

/// A listing longer than one kernel batch of entries returns every name,
/// and its bound counts across batches.
#[test]
fn a_listing_spans_kernel_batches() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    let dir = case.state.join("jobs");
    fs::create_dir(&dir).expect("the directory is made");
    let names: Vec<String> = (0..1500).map(|index| format!("{index:040}")).collect();
    for entry in &names {
        fs::write(dir.join(entry), b"").expect("the entry is written");
    }
    let jobs = store
        .open_dir(store.root(), &name("jobs"))
        .expect("the directory opens")
        .expect("it exists");
    let (listed, reached) = scripted(None, || store.list(&jobs, names.len()));
    let listed = listed
        .expect("the listing runs")
        .expect("every entry fits the bound");
    let batches = reached.iter().filter(|&&at| at == Step::List).count();
    assert!(batches > 2, "{batches} listing calls: {reached:?}");
    assert_eq!(listed.iter().map(Name::as_str).collect::<Vec<_>>(), names);
    assert!(matches!(
        store.list(&jobs, names.len() - 1),
        Err(Error::ScanBound)
    ));
}

/// `remove_host` removes a file that is there, succeeds for one that is
/// not, and fails for a directory.
#[test]
fn remove_host_removes_a_present_file_and_accepts_an_absent_one() {
    let case = Case::new();
    let file = case.root.join("file");
    fs::write(&file, b"bytes").unwrap();
    super::remove_host(&file).unwrap();
    assert!(!file.exists());
    super::remove_host(&file).unwrap();
    assert!(super::remove_host(&case.state).is_err());
    assert!(case.state.is_dir());
}

/// A read of a root-level file holds no share of the lock: once its store
/// drops, the next controller opens while the read is still alive.
#[test]
fn a_live_read_holds_no_share_of_the_lock() {
    let case = Case::new();
    let store = Store::open(&case.state).expect("the store opens");
    fs::write(case.state.join("record"), b"record").expect("the record is written");
    let read = store
        .read(store.root(), &name("record"), 64)
        .expect("the read succeeds")
        .expect("the record exists");
    drop(store);
    Store::open(&case.state).expect("the lock is free while the read lives");
    assert_eq!(read.bytes(), b"record");
}

#[test]
fn newly_created_ancestors_have_parent_barriers() {
    let case = Case::new();
    let path = case.root.join("a/b/c");
    let (result, reached) = scripted([], || super::create_dirs(&path));
    result.expect("script").expect("directories");
    let syncs: Vec<_> = reached
        .iter()
        .enumerate()
        .filter_map(|(at, step)| (*step == Step::Sync).then_some(at))
        .collect();
    assert_eq!(syncs.len(), 3);
    for (index, at) in syncs.into_iter().enumerate() {
        let path = case.root.join(format!("failure-{index}/b/c"));
        let (result, _) = scripted([(at, Outcome::Errno(libc::EIO))], || {
            super::create_dirs(&path)
        });
        assert_eq!(
            result
                .expect("script")
                .expect_err("sync failed")
                .raw_os_error(),
            Some(libc::EIO)
        );
    }
}

/// A symlink that appears at a missing ancestor between the existence
/// scan and the creation is refused, and nothing is created through it:
/// the creation follows no symlink in a component it creates itself.
#[test]
fn a_symlink_planted_in_a_missing_ancestor_is_refused() {
    let case = Case::new();
    let elsewhere = case.root.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the target");
    let (planted, target) = (case.root.join("a"), elsewhere.clone());
    let mut once = false;
    let observe = move |at| {
        if at == Step::Mkdir && !once {
            once = true;
            symlink(&target, &planted).expect("the symlink is planted");
        }
    };
    let result = observed(observe, || super::create_dirs(&case.root.join("a/b/c")));
    assert_eq!(
        result
            .expect_err("the planted symlink is refused")
            .raw_os_error(),
        Some(libc::ELOOP)
    );
    assert!(!elsewhere.join("b").exists());
    assert!(
        case.root
            .join("a")
            .symlink_metadata()
            .expect("the symlink stays")
            .file_type()
            .is_symlink()
    );
}

/// A symlink already present at a component of the given path is refused
/// by the creation itself, and nothing is created through it: the
/// existing prefix is opened with no symlink followed in any component.
#[test]
fn a_symlink_in_the_existing_prefix_is_refused() {
    let case = Case::new();
    let elsewhere = case.root.join("elsewhere");
    fs::create_dir(&elsewhere).expect("the target");
    symlink(&elsewhere, case.root.join("a")).expect("the symlink");
    let result = super::create_dirs(&case.root.join("a/b/c"));
    assert_eq!(
        result
            .expect_err("the linked prefix is refused")
            .raw_os_error(),
        Some(libc::ELOOP)
    );
    assert!(!elsewhere.join("b").exists());
}

/// A replacement stages its bytes in a file it creates. A symlink at the
/// staging name is removed, its target keeps its bytes, and the path holds
/// the new bytes as a regular file.
#[test]
fn a_replacement_writes_through_no_symlink_at_its_staging_name() {
    let case = Case::new();
    let victim = case.root.join("victim");
    fs::write(&victim, b"kept").expect("the target");
    symlink(&victim, case.root.join("sweep.json.tmp")).expect("the symlink");
    let path = case.root.join("sweep.json");
    super::replace_host(&path, b"new").expect("the replacement");
    assert_eq!(fs::read(&victim).expect("the target reads"), b"kept");
    assert_eq!(fs::read(&path).expect("the path reads"), b"new");
    let status = path.symlink_metadata().expect("the path has a status");
    assert!(status.file_type().is_file());
    super::replace_host(&path, b"newer").expect("a second replacement");
    assert_eq!(fs::read(&path).expect("the path reads"), b"newer");
}

/// A replacement syncs the directory after its rename, so the new name
/// outlasts a power loss, and a replacement whose directory sync fails
/// reports the failure.
#[test]
fn a_replacement_syncs_its_directory_after_the_rename() {
    let case = Case::new();
    let path = case.root.join("sweep.json");
    let (replaced, reached) = scripted([], || super::replace_host(&path, b"new"));
    replaced
        .expect("the run completes")
        .expect("the replacement succeeds");
    let rename = reached.iter().rposition(|&at| at == Step::Rename);
    let sync = reached.iter().rposition(|&at| at == Step::Sync);
    assert!(rename.is_some() && sync > rename, "{reached:?}");
    let failed = [(sync.expect("a sync"), Outcome::Errno(libc::EIO))];
    let (replaced, _) = scripted(failed, || super::replace_host(&path, b"newer"));
    let error = replaced
        .expect("the run completes")
        .expect_err("the directory sync fails");
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
}

/// A replacement queries the status of its open directory behind the
/// directory's sync and reports a query that fails. XFS can answer that
/// sync with 0 after it has shut down, and fails the query then.
#[test]
fn a_replacement_reports_a_failed_look_behind_its_directory_s_sync() {
    let case = Case::new();
    let path = case.root.join("sweep.json");
    let (_, reached) = scripted([], || super::replace_host(&path, b"new"));
    let sync = reached.iter().rposition(|&at| at == Step::Sync);
    let sync = sync.expect("a directory sync");
    let failed = [(sync + 1, Outcome::Errno(libc::EIO))];
    let (replaced, reached) = scripted(failed, || super::replace_host(&path, b"newer"));
    let error = replaced
        .expect("the run completes")
        .expect_err("the look behind the directory's sync fails");
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
    assert_eq!(reached[sync..], [Step::Sync, Step::Stat]);
}

/// A trim cuts the file after its last newline, so a record left without
/// one is gone: a whole file of one such record becomes empty, and a long
/// one after a complete line leaves that line. A file that ends in a
/// newline, an empty file and a path with no entry are left, and a
/// symlink is refused with its target unchanged.
#[test]
fn a_trim_cuts_an_unterminated_record_from_the_end() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    let long = "x".repeat(200_000);
    for (before, after) in [
        ("first\nsecond", "first\n"),
        ("first\nsecond\n", "first\nsecond\n"),
        ("only", ""),
        ("", ""),
        (&format!("first\n{long}"), "first\n"),
        (long.as_str(), ""),
    ] {
        fs::write(&path, before).expect("the file");
        super::trim_host(&path, 1 << 20).expect("the trim");
        assert_eq!(fs::read_to_string(&path).expect("the file reads"), after);
    }
    fs::remove_file(&path).expect("the file is removed");
    super::trim_host(&path, 1 << 20).expect("a trim of no entry");
    assert!(!path.exists());
    let victim = case.root.join("victim");
    fs::write(&victim, b"kept\nrest").expect("the target");
    symlink(&victim, &path).expect("the symlink");
    let refused = super::trim_host(&path, 1 << 20).expect_err("the symlink is refused");
    assert_eq!(refused.raw_os_error(), Some(libc::ELOOP));
    assert_eq!(fs::read(&victim).expect("the target reads"), b"kept\nrest");
}

/// An append to a path that is a symlink is refused, and the symlink's
/// target keeps its bytes.
#[test]
fn an_append_follows_no_symlink_at_its_path() {
    let case = Case::new();
    let victim = case.root.join("victim");
    fs::write(&victim, b"kept").expect("the target");
    let path = case.root.join("suspects.jsonl");
    symlink(&victim, &path).expect("the symlink");
    let appended = super::append_host(&path, b"line\n");
    assert_eq!(
        appended.expect_err("the symlink is refused").raw_os_error(),
        Some(libc::ELOOP)
    );
    assert_eq!(fs::read(&victim).expect("the target reads"), b"kept");
}

/// The trim and the append each refuse a FIFO at the list's path with
/// `InvalidData` within 10 seconds while the FIFO has no reader or writer,
/// and the FIFO stays. A reader opened after that bound releases a call
/// blocked opening the FIFO for writing. The saved timeout still fails the
/// test.
#[test]
fn a_trim_and_an_append_refuse_a_fifo_at_the_list_without_a_wait() {
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use std::path::Path;
    let case = Case::new();
    let root = File::open(&case.root).expect("the root opens");
    sys::mkfifo(&root, c"suspects.jsonl").expect("the FIFO is made");
    let path = case.root.join("suspects.jsonl");
    let trim: fn(&Path) -> std::io::Result<()> = |path| super::trim_host(path, 1 << 20);
    let append: fn(&Path) -> std::io::Result<()> = |path| super::append_host(path, b"line\n");
    for (name, call) in [("trim", trim), ("append", append)] {
        let (sent, ends) = std::sync::mpsc::channel();
        let called = path.clone();
        let thread = std::thread::spawn(move || sent.send(call(&called)).unwrap());
        let ended = ends.recv_timeout(std::time::Duration::from_secs(10));
        let reader = ended.is_err().then(|| {
            let mut open = fs::OpenOptions::new();
            open.read(true).custom_flags(libc::O_NONBLOCK).open(&path)
        });
        thread.join().expect("the call's thread ends");
        drop(reader);
        let ended = ended.unwrap_or_else(|_| panic!("the {name} waited on the FIFO"));
        let refused = ended.expect_err("the FIFO is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{name}");
    }
    let status = fs::symlink_metadata(&path).expect("the FIFO stays");
    assert!(status.file_type().is_fifo());
}

/// An append that creates its file syncs the directory after the file,
/// so the new name outlasts a power loss, and a later append to the file
/// syncs the file alone. A creating append whose directory sync fails
/// reports the failure and leaves the file empty.
#[test]
fn an_append_that_creates_its_file_syncs_the_directory() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    let syncs = |reached: &[Step]| reached.iter().filter(|&&at| at == Step::Sync).count();
    let (appended, reached) = scripted([], || super::append_host(&path, b"line\n"));
    appended
        .expect("the run completes")
        .expect("the append succeeds");
    assert_eq!(syncs(&reached), 2, "{reached:?}");
    let (appended, later) = scripted([], || super::append_host(&path, b"more\n"));
    appended
        .expect("the run completes")
        .expect("the append succeeds");
    assert_eq!(syncs(&later), 1, "{later:?}");
    fs::remove_file(&path).expect("the file is removed");
    let last = reached.iter().rposition(|&at| at == Step::Sync);
    let failed = [(last.expect("a sync"), Outcome::Errno(libc::EIO))];
    let (appended, _) = scripted(failed, || super::append_host(&path, b"line\n"));
    let error = appended
        .expect("the run completes")
        .expect_err("the directory sync fails");
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
    assert_eq!(fs::read(&path).expect("the file reads"), b"");
}

/// The index of the first `Write` step an append of `bytes` to `path`
/// reaches. The append it runs to find it is truncated away.
fn first_write(path: &std::path::Path, bytes: &[u8]) -> usize {
    let before = fs::read(path).unwrap_or_default();
    let (appended, reached) = scripted([], || super::append_host(path, bytes));
    appended
        .expect("the run completes")
        .expect("the append succeeds");
    fs::write(path, before).expect("the file is restored");
    reached
        .iter()
        .position(|&at| at == Step::Write)
        .expect("an append writes")
}

/// An append that fails after a short write, as one that meets a full
/// filesystem does, leaves the file with the bytes it had before the
/// call, so the next append starts its own line.
#[test]
fn a_failed_append_leaves_the_bytes_the_file_had() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    for before in [&b""[..], b"first\n"] {
        fs::write(&path, before).expect("the file");
        let write = first_write(&path, b"line\n");
        let script = [
            (write, Outcome::Short(2)),
            (write + 1, Outcome::Errno(libc::ENOSPC)),
        ];
        let (appended, _) = scripted(script, || super::append_host(&path, b"line\n"));
        let error = appended
            .expect("the run completes")
            .expect_err("the append fails");
        assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
        assert_eq!(fs::read(&path).expect("the file reads"), before);
        super::append_host(&path, b"line\n").expect("a later append");
        assert_eq!(
            fs::read(&path).expect("the file reads"),
            [before, b"line\n"].concat()
        );
    }
}

/// A failed append syncs the file after it truncates it, so the bytes the
/// append wrote do not come back with a power loss after the call has
/// returned its error.
#[test]
fn a_failed_append_syncs_its_truncation() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\n").expect("the file");
    let write = first_write(&path, b"line\n");
    let script = [
        (write, Outcome::Short(2)),
        (write + 1, Outcome::Errno(libc::ENOSPC)),
    ];
    let (appended, reached) = scripted(script, || super::append_host(&path, b"line\n"));
    let error = appended
        .expect("the run completes")
        .expect_err("the append fails");
    assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
    assert_eq!(reached.last(), Some(&Step::Sync), "{reached:?}");
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\n");
}

/// An append syncs the file after its last write, and an append whose
/// sync fails leaves the file with the bytes it had before the call.
#[test]
fn an_append_is_synced_or_undone() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\n").expect("the file");
    let (appended, reached) = scripted([], || super::append_host(&path, b"line\n"));
    appended
        .expect("the run completes")
        .expect("the append succeeds");
    let write = reached.iter().rposition(|&at| at == Step::Write);
    let sync = reached.iter().rposition(|&at| at == Step::Sync);
    assert!(write.is_some() && sync > write, "{reached:?}");
    let failed = [(sync.expect("a sync"), Outcome::Errno(libc::EIO))];
    let (appended, _) = scripted(failed, || super::append_host(&path, b"more\n"));
    let error = appended
        .expect("the run completes")
        .expect_err("the sync fails");
    assert_eq!(error.raw_os_error(), Some(libc::EIO));
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nline\n");
}

/// A private directory lies on a filesystem a state directory accepts.
/// One on tmpfs, here under `/dev/shm`, is refused for its filesystem.
#[test]
fn a_private_directory_on_tmpfs_is_refused() {
    let path = std::path::PathBuf::from(format!("/dev/shm/private-dir-{}", std::process::id()));
    let opened = super::private_dir(&path);
    let _ = fs::remove_dir(&path);
    assert!(
        matches!(
            &opened,
            Err(Error::Refused(super::Refusal::Filesystem(fstype))) if fstype == "tmpfs"
        ),
        "{opened:?}"
    );
}

/// If an ancestor becomes a symlink between the ancestor check and the
/// root's open, `private_dir` returns `ELOOP`.
#[test]
fn a_link_at_an_ancestor_behind_the_ancestor_check_fails_a_private_directory_s_open() {
    use std::os::unix::fs::PermissionsExt;
    let case = Case::new();
    let (real, other) = (case.root.join("real"), case.root.join("other"));
    let root = real.join("inner/root");
    for private in [&root, &other.join("root")] {
        fs::create_dir_all(private).expect("the directory is made");
        let owner_only = fs::Permissions::from_mode(0o700);
        fs::set_permissions(private, owner_only).expect("its mode is set");
    }
    let (opened, reached) = scripted([], || super::private_dir(&root).map(drop));
    let opened = opened.expect("the open returns");
    assert!(opened.is_ok(), "premise: the root opens: {opened:?}");
    let pair = [Step::Open, Step::Open];
    let own = reached.windows(2).position(|steps| steps == pair);
    let own = own.expect("the root's open follows the open that ends the creation") + 1;
    let (inner, aside, mut step) = (real.join("inner"), real.join("aside"), 0);
    let observe = move |_| {
        if step == own {
            fs::rename(&inner, &aside).expect("the ancestor moves aside");
            symlink(&other, &inner).expect("the link takes its name");
        }
        step += 1;
    };
    let recorded = || {
        let claim = super::private_dir(&root)?;
        claim.dir().replace(&name("fuzz.json"), b"{}")?;
        Ok::<_, Error>(())
    };
    let refused = observed(observe, recorded);
    assert!(
        matches!(&refused, Err(Error::Io(error)) if error.raw_os_error() == Some(libc::ELOOP)),
        "{refused:?}"
    );
    let linked = case.root.join("other/root");
    let written = fs::read_dir(&linked).expect("the link's target lists");
    assert_eq!(written.count(), 0, "the link's target holds no entry");
}

#[test]
fn a_list_with_a_second_link_is_refused_by_the_trim_and_the_append() {
    let case = Case::new();
    let (path, link) = (case.root.join("suspects.jsonl"), case.root.join("link"));
    fs::write(&path, b"first\npart").expect("the file");
    fs::hard_link(&path, &link).expect("the second link");
    let trimmed = super::trim_host(&path, 64).expect_err("the trim refuses two links");
    assert_eq!(trimmed.kind(), std::io::ErrorKind::InvalidData);
    let appended = super::append_host(&path, b"line\n").expect_err("the append refuses two links");
    assert_eq!(appended.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&link).expect("the link reads"), b"first\npart");
    fs::remove_file(&link).expect("the second link goes");
    super::trim_host(&path, 64).expect("the trim of one link");
    super::append_host(&path, b"line\n").expect("the append to one link");
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nline\n");
}

#[test]
fn a_trim_started_during_an_append_is_refused_and_the_appended_line_stays_whole() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\n").expect("the file");
    let write = first_write(&path, b"line\n");
    let trimmed = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (seen, listed, mut writes) = (trimmed.clone(), path.clone(), 0);
    let script = crate::step::Script {
        at: vec![(write, Outcome::Short(2))],
        observe: Some(Box::new(move |step| {
            writes += usize::from(step == Step::Write);
            if step == Step::Write && writes == 2 {
                *seen.borrow_mut() = Some(super::trim_host(&listed, 64));
            }
        })),
        ..crate::step::Script::default()
    };
    let prior = crate::step::install(Some(script));
    let appended = super::append_host(&path, b"line\n");
    crate::step::install(prior);
    appended.expect("the append succeeds");
    let trimmed = trimmed.borrow_mut().take().expect("the trim ran");
    let refused = trimmed.expect_err("the trim beside the append is refused");
    assert_eq!(refused.kind(), std::io::ErrorKind::ResourceBusy);
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nline\n");
}

#[test]
fn an_append_refuses_a_list_that_ends_in_a_partial_record_until_a_trim_cuts_it() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\npart").expect("the file");
    let refused = super::append_host(&path, b"line\n").expect_err("the torn list is refused");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\npart");
    super::trim_host(&path, 64).expect("the trim");
    super::append_host(&path, b"line\n").expect("the append behind the trim");
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nline\n");
}

#[test]
fn a_trim_takes_the_open_s_enoent_alone_as_no_list() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\npart").expect("the file");
    let (trimmed, reached) = scripted([], || super::trim_host(&path, 64));
    trimmed.expect("the run completes").expect("the trim");
    assert_eq!(reached[..2], [Step::Open, Step::Stat], "{reached:?}");
    fs::write(&path, b"first\npart").expect("the file");
    let absent = [(0, Outcome::Errno(libc::ENOENT))];
    let (trimmed, _) = scripted(absent, || super::trim_host(&path, 64));
    trimmed
        .expect("the run completes")
        .expect("the open's ENOENT reads as no list");
    let vanished = [(1, Outcome::Errno(libc::ENOENT))];
    let (trimmed, _) = scripted(vanished, || super::trim_host(&path, 64));
    let fault = trimmed
        .expect("the run completes")
        .expect_err("the status query's ENOENT is a fault");
    assert_eq!(fault.kind(), std::io::ErrorKind::Other);
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\npart");
}

#[test]
fn a_trim_refuses_a_partial_record_past_its_bound_and_cuts_one_within_it() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    let tail = "x".repeat(70_000);
    for (before, bound, after) in [
        (format!("first\n{}", &tail[..8]), 8, Some("first\n")),
        (format!("first\n{}", &tail[..9]), 8, None),
        (tail[..8].to_owned(), 8, Some("")),
        (tail[..9].to_owned(), 8, None),
        (format!("first\n{tail}"), 70_000, Some("first\n")),
        (format!("first\n{tail}"), 69_999, None),
        ("first\nsecond\n".to_owned(), 0, Some("first\nsecond\n")),
        ("first\np".to_owned(), 0, None),
    ] {
        fs::write(&path, &before).expect("the file");
        let trimmed = super::trim_host(&path, bound);
        let read = fs::read_to_string(&path).expect("the file reads");
        match after {
            Some(after) => {
                trimmed.expect("a record within the bound is cut");
                assert_eq!(read, after, "{bound}");
            }
            None => {
                let refused = trimmed.expect_err("a record past the bound is refused");
                assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{bound}");
                assert_eq!(read, before, "{bound}");
            }
        }
    }
}

#[test]
fn a_list_s_lock_ends_with_its_handle_while_a_copy_of_its_descriptor_stays_open() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\n").expect("the file");
    let list = super::list_host(&path).expect("the list opens");
    let copy = list.duplicate().expect("a copy of the list's descriptor");
    drop(list);
    super::append_host(&path, b"line\n").expect("the append behind the dropped handle");
    drop(copy);
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nline\n");
}

#[test]
fn an_output_measures_the_file_it_holds_and_gives_no_length_once_no_name_links_to_it() {
    use std::io::Write;
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let output = held.create(&name("w0.stderr")).expect("the output file");
    let (path, aside) = (case.root.join("w0.stderr"), case.root.join("aside"));
    let mut writer = fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("the output file opens");
    writer.write_all(b"four").expect("the write");
    assert_eq!(output.written().expect("the status query"), Some(4));
    fs::rename(&path, &aside).expect("the output file moves aside");
    fs::write(&path, b"another file").expect("another file at the name");
    let copy = output.duplicate().expect("a second handle");
    assert_eq!(copy.written().expect("the status query"), Some(4));
    assert_eq!(output.reopened().expect("the held file reopens").len(), 4);
    let failed = [(0, Outcome::Errno(libc::EIO))];
    let (unread, reached) = scripted(failed, || output.written());
    assert_eq!(reached, [Step::Stat]);
    assert!(unread.expect("the run completes").is_err());
    fs::remove_file(&aside).expect("the held file's last name goes");
    assert_eq!(output.written().expect("the status query"), None);
    assert_eq!(fs::read(&path).expect("the name reads"), b"another file");
}

#[test]
fn a_reopened_output_reads_as_a_stream_from_its_start_whatever_its_writer_s_offset() {
    use std::io::Read;
    let _processes = super::fixture::processes();
    let case = Case::new();
    let held = super::HeldDir::open(&case.root).expect("the directory opens");
    let output = held.create(&name("w0.stderr")).expect("the output file");
    let mut writer = std::process::Command::new("sh");
    writer.args(["-c", "printf four"]);
    writer.stdout(output.stream().expect("the writer's stream"));
    assert!(writer.status().expect("the writer runs").success());
    let mut reopened = output.reopened().expect("the held file reopens");
    let mut read = String::new();
    reopened
        .read_to_string(&mut read)
        .expect("the stream reads");
    assert_eq!(read, "four");
}

#[test]
fn a_list_that_grows_behind_its_measured_length_is_refused_and_one_past_the_bound_is_oversize() {
    use std::io::Write;
    let case = Case::new();
    let path = case.root.join("findings.jsonl");
    fs::write(&path, b"first\n").expect("the file");
    let list = super::list_host(&path).expect("the list opens");
    assert_eq!(list.read(6).expect("the list reads"), b"first\n");
    assert!(matches!(list.read(5), Err(super::Unreadable::Oversize)));
    let (grown, mut grow) = (path.clone(), true);
    let observe = move |step| {
        if step == Step::Read && std::mem::take(&mut grow) {
            let mut writer = fs::OpenOptions::new().append(true).open(&grown);
            let writer = writer.as_mut().expect("a writer that takes no lock");
            writer.write_all(b"second\n").expect("the write");
        }
    };
    let read = observed(observe, || list.read(1 << 20));
    let refused = matches!(&read, Err(super::Unreadable::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData);
    assert!(refused, "{read:?}");
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\nsecond\n");
}

#[test]
fn a_trim_whose_name_check_reports_no_entry_fails_with_the_list_as_it_was() {
    let case = Case::new();
    let path = case.root.join("suspects.jsonl");
    fs::write(&path, b"first\npartial").expect("the file");
    let failed = [(2, Outcome::Errno(libc::ENOENT))];
    let (trimmed, reached) = scripted(failed, || super::trim_host(&path, 1 << 20));
    assert_eq!(reached, [Step::Open, Step::Stat, Step::Check]);
    let refused = trimmed.expect("the run completes");
    let refused = refused.expect_err("the name check's ENOENT is no absent list");
    assert_eq!(refused.kind(), std::io::ErrorKind::Other);
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\npartial");
    super::trim_host(&path, 1 << 20).expect("the trim");
    assert_eq!(fs::read(&path).expect("the file reads"), b"first\n");
}

#[test]
fn an_append_that_waited_for_the_lock_refuses_a_list_whose_name_gives_another_file() {
    let case = Case::new();
    let (path, aside) = (case.root.join("suspects.jsonl"), case.root.join("aside"));
    fs::write(&path, b"first\n").expect("the file");
    let held = super::list_host(&path).expect("the list opens");
    let (opened, opens) = std::sync::mpsc::channel();
    let appended = std::thread::scope(|scope| {
        let waiting = scope.spawn(|| {
            let mut sent = false;
            let observe = move |step| {
                if step == Step::Stat && !std::mem::replace(&mut sent, true) {
                    opened.send(()).expect("the case waits for the open");
                }
            };
            observed(observe, || super::append_host(&path, b"line\n"))
        });
        opens.recv().expect("the append opened the list");
        fs::rename(&path, &aside).expect("the list moves aside");
        fs::write(&path, b"other\n").expect("another file at the name");
        drop(held);
        waiting.join().expect("the append returns")
    });
    let refused = appended.expect_err("the append refuses the list that left its name");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&aside).expect("the moved list reads"), b"first\n");
    assert_eq!(fs::read(&path).expect("the name reads"), b"other\n");
}
