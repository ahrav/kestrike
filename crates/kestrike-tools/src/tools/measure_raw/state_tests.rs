use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::*;
use crate::paths::tests::{Scratch, held_beneath};
use crate::process::{self, POLL};

const LOCKED: &str = "is locked: another run holds it until it ends";

/// The longest wait of `unlocked` for the last copy of a locking descriptor to close.
const PATIENT: Duration = Duration::from_secs(30);

fn directory(scratch: &Scratch, name: &str, mode: u32) -> PathBuf {
    let path = scratch.0.join(name);
    fs::create_dir(&path).expect("the directory is made");
    fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
    path
}

fn names(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry reads").file_name())
        .map(|name| name.into_string().expect("UTF-8"))
        .collect();
    names.sort();
    names
}

fn free() -> io::Result<()> {
    Ok(())
}

/// `kept_at` fails the unlink of `aside` with `EIO` and passes each other name to the kernel.
fn kept_at(aside: &str, held: &File, name: &str) -> io::Result<()> {
    match name == aside {
        true => Err(io::Error::from_raw_os_error(libc::EIO)),
        false => removed(held, name),
    }
}

impl State {
    pub(in super::super) fn admitted(path: &Path, go: Go<'_>) -> Result<State, String> {
        Locked::of(path)?.probed(go)
    }

    fn admitted_by(path: &Path, go: Go<'_>, rename: Rename<'_>) -> Result<State, String> {
        Locked::of(path)?.probed_by(go, rename)
    }

    /// `publish` is `published` with the kernel's sync of the directory.
    fn publish(&self, name: &str, bytes: &[u8], go: Go<'_>) -> Result<(), String> {
        self.published(name, bytes, &File::sync_all, go)
    }

    /// `keep_the_withdrawn_record` makes the unlink of `cell-record.withdrawn` fail with `EIO`
    /// from here on.
    pub(in super::super) fn keep_the_withdrawn_record(&mut self) {
        self.unlink = |held, name| kept_at("cell-record.withdrawn", held, name);
    }
}

fn refused(path: &Path) -> String {
    State::admitted(path, &free)
        .err()
        .expect("the path is refused")
}

/// `unlocked` calls `admit` until its answer is other than the refusal of a locked directory,
/// for `PATIENT` at most, and returns that answer, or the refusal at `PATIENT`.
///
/// The kernel holds a directory's lock until the last descriptor of the locking open closes.
/// A child process that another case of this test process starts holds a copy of every
/// descriptor of the process from its fork to its `execve` or its end, so the lock of a
/// dropped `State` stands until each such child has closed its copy.
fn unlocked<T>(mut admit: impl FnMut() -> Result<T, String>) -> Result<T, String> {
    let mut locked = None;
    let step = || match admit() {
        Err(reason) if reason.ends_with(LOCKED) => {
            locked = Some(reason);
            Ok(None)
        }
        answer => Ok(Some(answer)),
    };
    let answer = process::polled(PATIENT, POLL, &|| false, step).expect("the step gives no error");
    answer.unwrap_or_else(|| Err(locked.expect("the last answer read the directory as locked")))
}

#[test]
fn an_empty_private_directory_is_admitted_and_any_other_is_refused() {
    let scratch = Scratch::new("measure-raw-state-admission");
    let empty = directory(&scratch, "empty", 0o700);
    assert!(State::admitted(&empty, &free).is_ok());
    let held = directory(&scratch, "held", 0o700);
    fs::write(held.join(".hidden"), b"").expect("the entry is made");
    let reason = refused(&held);
    assert!(reason.contains("holds \".hidden\""), "{reason}");
    for mode in [0o720, 0o702, 0o777, 0o750, 0o705, 0o500, 0o1700] {
        let shared = directory(&scratch, &format!("shared-{mode:o}"), mode);
        let reason = refused(&shared);
        assert!(
            reason.contains(&format!(
                "with mode {mode:o}: it must be a directory of user"
            )),
            "{reason}"
        );
        assert!(reason.ends_with(" with mode 700"), "{reason}");
    }
    let absent = refused(&scratch.0.join("absent"));
    assert!(absent.contains("No such file or directory"), "{absent}");
    let file = scratch.0.join("file");
    fs::write(&file, b"").expect("the file is made");
    let reason = refused(&file);
    assert!(reason.contains("Not a directory"), "{reason}");
}

#[test]
fn a_link_at_the_state_path_s_last_name_is_refused_and_its_directory_gets_no_entry() {
    let scratch = Scratch::new("measure-raw-state-link");
    let real = directory(&scratch, "real", 0o700);
    let link = scratch.0.join("link");
    symlink(&real, &link).expect("the link is made");
    let reason = refused(&link);
    assert!(reason.starts_with("the state directory"), "{reason}");
    for tail in ["/", "/.", "//", "/./"] {
        let mut spelled = link.clone().into_os_string();
        spelled.push(tail);
        let reason = refused(Path::new(&spelled));
        assert!(
            reason.contains("ends in no name of its own"),
            "{tail}: {reason}"
        );
    }
    let parent = refused(&real.join(".."));
    assert!(parent.contains("ends in no name of its own"), "{parent}");
    assert!(names(&real).is_empty());
    assert!(
        State::admitted(&real, &free).is_ok(),
        "the directory itself is taken"
    );
}

#[test]
fn a_second_admission_of_one_directory_is_refused_while_the_first_stands() {
    let scratch = Scratch::new("measure-raw-state-lock");
    let path = directory(&scratch, "state", 0o700);
    let first = State::admitted(&path, &free).expect("the directory is admitted");
    let reason = refused(&path);
    assert!(reason.ends_with(LOCKED), "{reason}");
    assert!(names(&path).is_empty());
    assert_eq!(
        held_beneath(&path),
        1,
        "the state holds one descriptor of its directory"
    );
    drop(first);
    assert_eq!(held_beneath(&path), 0, "the dropped state holds none");
    assert_eq!(
        unlocked(|| State::admitted(&path, &free)).map(drop),
        Ok(()),
        "the lock ends with its holder"
    );
}

#[test]
fn a_locked_directory_refuses_a_second_lock_and_holds_no_entry_until_its_probe() {
    let scratch = Scratch::new("measure-raw-state-locked");
    let path = directory(&scratch, "state", 0o700);
    let locked = Locked::of(&path).expect("the directory is locked");
    assert!(names(&path).is_empty(), "{:?}", names(&path));
    let second = Locked::of(&path).err().expect("a second lock is refused");
    assert_eq!(
        second,
        format!("the state directory {path:?} {LOCKED}"),
        "the lock stands ahead of the probe"
    );
    assert_eq!(
        fs::canonicalize(locked.home()).expect("the held directory's name resolves"),
        fs::canonicalize(&path).expect("the path resolves"),
        "the name a child takes as its working directory is the held directory's"
    );
    assert_eq!(held_beneath(&path), 1);
    drop(locked);
    assert_eq!(held_beneath(&path), 0, "a dropped lock holds no descriptor");
    let again = unlocked(|| Locked::of(&path)).expect("a dropped lock frees the directory");
    let state = again
        .probed(&free)
        .expect("the locked directory takes its probe");
    assert!(names(&path).is_empty(), "{:?}", names(&path));
    let held = refused(&path);
    assert!(
        held.ends_with(LOCKED),
        "the probed state keeps the lock: {held}"
    );
    drop(state);
}

#[test]
fn an_entry_or_another_directory_met_at_the_probe_refuses_it_with_no_probe_file_made() {
    let scratch = Scratch::new("measure-raw-state-probe-late");
    let path = directory(&scratch, "state", 0o700);
    let renames = std::cell::Cell::new(0_u32);
    let counted = |held: &File, from: &str, to: &str| {
        renames.set(renames.get() + 1);
        renamed(held, from, to)
    };
    let locked = Locked::of(&path).expect("the directory is locked");
    fs::write(path.join("left"), b"a child's\n").expect("the entry is made");
    let reason = locked.probed_by(&free, &counted).err().expect("a refusal");
    assert_eq!(
        reason,
        format!(
            "the state directory {path:?} holds \"left\": a raw measure starts in an empty \
             state directory"
        )
    );
    assert_eq!(names(&path), ["left"], "the probe made a file");
    assert_eq!(
        fs::read(path.join("left")).expect("the entry reads"),
        b"a child's\n"
    );
    assert_eq!(held_beneath(&path), 0, "the refused probe holds the lock");
    fs::remove_file(path.join("left")).expect("the entry is removed");

    let locked = unlocked(|| Locked::of(&path)).expect("the directory is locked");
    let aside = scratch.0.join("aside");
    fs::rename(&path, &aside).expect("the held directory is moved");
    let other = directory(&scratch, "state", 0o700);
    let reason = locked.probed_by(&free, &counted).err().expect("a refusal");
    assert_eq!(
        reason,
        format!("the state directory {path:?} names another directory than the one admitted")
    );
    assert!(names(&aside).is_empty() && names(&other).is_empty());
    assert_eq!(renames.get(), 0, "a refused probe started its rename");
}

#[test]
fn a_mode_changed_behind_the_lock_refuses_the_probe_with_no_probe_file_made() {
    let scratch = Scratch::new("measure-raw-state-probe-mode");
    for mode in [0o750, 0o701, 0o777, 0o1700] {
        let path = directory(&scratch, &format!("state-{mode:o}"), 0o700);
        let user = fs::metadata(&path).expect("the status reads").uid();
        let renames = std::cell::Cell::new(0_u32);
        let counted = |held: &File, from: &str, to: &str| {
            renames.set(renames.get() + 1);
            renamed(held, from, to)
        };
        let locked = Locked::of(&path).expect("the directory is locked");
        fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
        let reason = locked.probed_by(&free, &counted).err().expect("a refusal");
        assert_eq!(
            reason,
            format!(
                "the state directory {path:?} is owned by user {user} with mode {mode:o}: it \
                 must be a directory of user {user} with mode 700"
            )
        );
        assert!(names(&path).is_empty(), "{:?}", names(&path));
        assert_eq!(renames.get(), 0, "a refused probe started its rename");
    }
}

#[test]
fn a_copy_is_a_new_file_of_mode_0400_whose_bytes_read_back_under_their_digest() {
    let scratch = Scratch::new("measure-raw-state-copy");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let digest = state
        .copy(WORKLOAD, b"admitted bytes\n", &free)
        .expect("the copy");
    assert_eq!(digest, sha256::hex(b"admitted bytes\n"));
    let meta = fs::symlink_metadata(path.join(WORKLOAD)).expect("the copy's status reads");
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o7777, 0o400);
    assert_eq!(
        state.read(WORKLOAD, 64, &free).expect("the copy reads"),
        b"admitted bytes\n"
    );
    let taken = state.copy(WORKLOAD, b"a second writer's\n", &free);
    assert!(taken.is_err_and(|reason| reason.contains("File exists")));
    assert_eq!(
        fs::read(path.join(WORKLOAD)).expect("the copy reads"),
        b"admitted bytes\n"
    );
    symlink(scratch.0.join("elsewhere"), path.join(TARGETS)).expect("the link is made");
    let linked = state.copy(TARGETS, b"targets\n", &free);
    assert!(linked.is_err_and(|reason| reason.contains("File exists")));
    assert!(!scratch.0.join("elsewhere").exists());
}

#[test]
fn a_read_opens_one_regular_file_at_the_name_within_its_limit() {
    let scratch = Scratch::new("measure-raw-state-read");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    fs::write(path.join(SAMPLES), b"0123456789").expect("the file is written");
    assert_eq!(state.read(SAMPLES, 10, &free), Ok(b"0123456789".to_vec()));
    assert_eq!(
        state.read(SAMPLES, 9, &free),
        Err("cell-samples holds more than 9 bytes".to_owned())
    );
    fs::write(scratch.0.join("outside"), b"outside").expect("the file is written");
    symlink(scratch.0.join("outside"), path.join(RECEIPT)).expect("the link is made");
    let linked = state
        .read(RECEIPT, 64, &free)
        .expect_err("a link is refused");
    assert_eq!(linked, "cell-receipt is no regular file");
    let fifo = CString::new(path.join(TARGETS).into_os_string().into_encoded_bytes())
        .expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let piped = state
        .read(TARGETS, 64, &free)
        .expect_err("a FIFO is refused");
    assert_eq!(piped, "cell-targets is no regular file");
    fs::create_dir(path.join(JOB)).expect("the directory is made");
    let other = state
        .read(JOB, 64, &free)
        .expect_err("a directory is refused");
    assert_eq!(other, "cell-job is no regular file");
    let absent = state
        .read(RECORD, 64, &free)
        .expect_err("an absent name is refused");
    assert!(absent.contains("No such file or directory"), "{absent}");
}

#[test]
fn a_read_holds_the_file_to_the_length_it_checked_ahead_of_its_open() {
    let scratch = Scratch::new("measure-raw-state-length");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let samples = path.join(SAMPLES);
    fs::write(&samples, b"0123456789").expect("the file is written");
    let calls = std::cell::Cell::new(0_u32);
    let counted = || {
        calls.set(calls.get() + 1);
        Ok(())
    };
    assert_eq!(
        state.read(SAMPLES, 9, &counted),
        Err("cell-samples holds more than 9 bytes".to_owned())
    );
    assert_eq!(
        calls.get(),
        2,
        "a file above its limit is refused ahead of the step that opens it for a read"
    );

    calls.set(0);
    let grown = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            3 => fs::write(&samples, b"0123456789ab"),
            _ => Ok(()),
        }
    };
    assert_eq!(
        state.read(SAMPLES, 64, &grown),
        Err("cell-samples yields more than the 10 bytes it reported".to_owned())
    );

    calls.set(0);
    let cut = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            3 => fs::write(&samples, b"0123"),
            _ => Ok(()),
        }
    };
    assert_eq!(
        state.read(SAMPLES, 64, &cut),
        Err("cell-samples yields 4 bytes where it reported 12".to_owned())
    );
}

#[test]
fn publish_leaves_one_private_file_of_the_bytes_and_no_staging_name() {
    let scratch = Scratch::new("measure-raw-state-publish");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    state
        .publish(RECORD, b"{\"exit\": 0}\n", &free)
        .expect("the record is published");
    assert_eq!(names(&path), [RECORD]);
    assert_eq!(
        fs::read(path.join(RECORD)).expect("the record reads"),
        b"{\"exit\": 0}\n"
    );
    let meta = fs::symlink_metadata(path.join(RECORD)).expect("the record's status reads");
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o7777, 0o600);
}

#[test]
fn publish_keeps_an_entry_that_stands_at_the_name_or_at_the_staging_name() {
    let scratch = Scratch::new("measure-raw-state-taken");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    fs::write(path.join(RECORD), b"another writer's\n").expect("the entry is made");
    let reason = state
        .publish(RECORD, b"own\n", &free)
        .expect_err("a taken name is refused");
    assert!(reason.contains("File exists"), "{reason}");
    assert_eq!(names(&path), [RECORD]);
    assert_eq!(
        fs::read(path.join(RECORD)).expect("the entry reads"),
        b"another writer's\n"
    );
    fs::remove_file(path.join(RECORD)).expect("the entry is removed");
    let staging = path.join(format!("{RECORD}.tmp"));
    symlink(scratch.0.join("elsewhere"), &staging).expect("the link is made");
    let reason = state
        .publish(RECORD, b"own\n", &free)
        .expect_err("a taken staging name is refused");
    assert!(reason.contains("File exists"), "{reason}");
    assert_eq!(names(&path), [format!("{RECORD}.tmp")]);
    assert!(!scratch.0.join("elsewhere").exists());
}

#[test]
fn the_state_s_entries_follow_the_held_directory_and_a_replaced_path_refuses_the_record() {
    let scratch = Scratch::new("measure-raw-state-replaced");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let moved = scratch.0.join("moved");
    fs::rename(&path, &moved).expect("the directory is moved");
    directory(&scratch, "state", 0o700);
    state
        .copy(WORKLOAD, b"bytes\n", &free)
        .expect("the copy is made");
    assert_eq!(state.read(WORKLOAD, 64, &free), Ok(b"bytes\n".to_vec()));
    assert_eq!(names(&moved), [WORKLOAD]);
    let reason = state
        .publish(RECORD, b"own\n", &free)
        .expect_err("the replaced path is refused");
    assert!(
        reason.contains("names another directory than the one admitted"),
        "{reason}"
    );
    assert!(names(&path).is_empty());
    assert_eq!(names(&moved), [WORKLOAD]);
    fs::remove_dir(&path).expect("the new directory is removed");
    symlink(&moved, &path).expect("the link is made");
    let reason = state
        .stands()
        .expect_err("a link to the held directory is refused");
    assert!(
        reason.contains("names another directory than the one admitted"),
        "{reason}"
    );
}

#[test]
fn the_samples_and_record_names_are_the_cell_s_declared_names() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/storage/device/spdk/hardware_tests/cell/record.rs");
    let text = fs::read_to_string(&source).expect("the cell's record module reads");
    for (constant, name) in [("SAMPLES", SAMPLES), ("RECORD", RECORD)] {
        let declared = format!("pub(crate) const {constant}: &str = \"{name}\";");
        let lines = text.lines().filter(|line| *line == declared).count();
        assert_eq!(lines, 1, "{} declares {declared} once", source.display());
    }
}

#[test]
fn the_record_is_moved_by_the_system_call_number_of_renameat2() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tools/measure_raw/state.rs");
    let text = fs::read_to_string(&source).expect("the module's source reads");
    let wrapper = ["libc::", "renameat2("].concat();
    assert_eq!(
        text.matches(&wrapper).count(),
        0,
        "{wrapper} is the C library's wrapper"
    );
    assert_eq!(text.matches("libc::SYS_renameat2,").count(), 1);
}

#[test]
fn an_input_file_is_one_regular_file_within_its_limit_with_no_link_at_its_last_name() {
    let scratch = Scratch::new("measure-raw-state-input");
    let path = scratch.0.join("workload.json");
    fs::write(&path, b"0123456789").expect("the file is written");
    assert_eq!(file(&path, 10), Ok(b"0123456789".to_vec()));
    assert_eq!(
        file(&path, 9),
        Err("the file holds more than 9 bytes".to_owned())
    );
    let other = Err("the file is no regular file".to_owned());
    let link = scratch.0.join("link");
    symlink(&path, &link).expect("the link is made");
    assert_eq!(file(&link, 10), other);
    assert_eq!(file(&scratch.0, 10), other);
    let absent = file(&scratch.0.join("absent"), 10).expect_err("an absent path is refused");
    assert!(absent.contains("No such file or directory"), "{absent}");
}

#[test]
fn an_input_path_opens_with_o_path_at_the_entry_its_last_name_holds() {
    let scratch = Scratch::new("measure-raw-state-pinned");
    let path = scratch.0.join("workload.json");
    fs::write(&path, b"0123456789").expect("the file is written");
    let flags = |file: &File, command: libc::c_int| {
        // SAFETY: `file` keeps the descriptor valid throughout `fcntl`.
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), command) };
        let failed = io::Error::last_os_error();
        assert!(flags >= 0, "fcntl reads the flags: {failed}");
        flags
    };
    let opened = pinned(&path).expect("the path opens");
    let status = flags(&opened, libc::F_GETFL);
    assert_eq!(status & libc::O_PATH, libc::O_PATH, "{status:o}");
    let descriptor = flags(&opened, libc::F_GETFD);
    assert_eq!(descriptor & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
    let mut byte = [0_u8; 1];
    let unread = (&opened)
        .read(&mut byte)
        .expect_err("a descriptor opened with O_PATH reads no byte");
    assert_eq!(unread.raw_os_error(), Some(libc::EBADF));
    let link = scratch.0.join("link");
    symlink(&path, &link).expect("the link is made");
    let held = pinned(&link).expect("the link itself opens");
    let kind = held.metadata().expect("the status reads").file_type();
    assert!(kind.is_symlink(), "{kind:?}");
    let named = pinned(Path::new("work\0load.json")).expect_err("a NUL ends no path");
    assert_eq!(named.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_record_whose_directory_sync_fails_behind_the_rename_is_withdrawn_again() {
    let scratch = Scratch::new("measure-raw-state-withdrawn");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let calls = std::cell::Cell::new(0_u32);
    let first = |held: &File| {
        calls.set(calls.get() + 1);
        match calls.get() {
            1 => Err(io::Error::from_raw_os_error(libc::EIO)),
            _ => held.sync_all(),
        }
    };
    let reason = state
        .published(RECORD, b"own\n", &first, &free)
        .expect_err("the record is withdrawn");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(
        reason,
        format!("cell-record: {failed}; the installed entry is removed again")
    );
    assert_eq!(calls.get(), 2, "the removal is synced");
    assert!(names(&path).is_empty(), "{:?}", names(&path));

    let every = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let reason = state
        .published(RECORD, b"own\n", &every, &free)
        .expect_err("the record is withdrawn");
    assert_eq!(
        reason,
        format!(
            "cell-record: {failed}; the installed entry is not removed for certain: its removal \
             is not synced: {failed}, so cell-record may stand"
        )
    );
    assert!(names(&path).is_empty(), "{:?}", names(&path));

    let moved = scratch.0.join("moved");
    let swapped = |held: &File| {
        if !moved.exists() {
            fs::rename(&path, &moved).expect("the directory is moved");
            fs::create_dir(&path).expect("another directory takes the path");
            fs::write(path.join("kept"), b"another's\n").expect("its entry is written");
        }
        held.sync_all()
    };
    let reason = state
        .published(RECORD, b"own\n", &swapped, &free)
        .expect_err("the record is withdrawn");
    assert!(
        reason.ends_with("; the installed entry is removed again"),
        "{reason}"
    );
    assert!(names(&moved).is_empty(), "{:?}", names(&moved));
    assert_eq!(names(&path), ["kept"]);
}

fn replaced(record: &Path) -> (u64, i64, i64) {
    fs::remove_file(record).expect("the installed record is removed");
    fs::write(record, b"another writer's\n").expect("another entry takes the name");
    let meta = fs::symlink_metadata(record).expect("the entry's status reads");
    (meta.ino(), meta.ctime(), meta.ctime_nsec())
}

#[test]
fn an_install_that_reports_an_error_with_the_record_in_place_is_withdrawn_again() {
    let scratch = Scratch::new("measure-raw-state-renamed");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let (staging, record) = (path.join("cell-record.tmp"), path.join(RECORD));
    let calls = std::cell::Cell::new(0_u32);
    let installed = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            7 => fs::rename(&staging, &record),
            _ => Ok(()),
        }
    };
    let reason = state
        .publish(RECORD, b"own\n", &installed)
        .expect_err("the name is taken at the command's own install");
    let taken = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        reason,
        format!("cell-record: {taken}; the installed entry is removed again")
    );
    assert!(names(&path).is_empty(), "{:?}", names(&path));

    // The rest of the case needs a lookup that the directory's mode denies. A user that
    // searches a directory whatever its mode reads the absent record as absent.
    let moded = |mode: u32| {
        fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
    };
    moded(0o600);
    let lookup = fs::symlink_metadata(&record);
    moded(0o700);
    let lookup = lookup.expect_err("the withdrawal removed the record");
    match lookup.raw_os_error() {
        Some(libc::ENOENT) => return,
        Some(libc::EACCES) => {}
        other => panic!("a lookup in a directory of mode 0600 ended with {other:?}"),
    }

    calls.set(0);
    let closed = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            7 => fs::rename(&staging, &record)
                .and_then(|()| fs::set_permissions(&path, Permissions::from_mode(0o600))),
            _ => Ok(()),
        }
    };
    let published = state.publish(RECORD, b"own\n", &closed);
    fs::set_permissions(&path, Permissions::from_mode(0o700)).expect("the mode is set back");
    let reason = published.expect_err("the directory takes no lookup");
    let denied = io::Error::from_raw_os_error(libc::EACCES);
    assert_eq!(
        reason,
        format!(
            "cell-record: {denied}; cell-record.tmp is not removed: {denied}; the entry at \
             cell-record is not read: {denied}, so cell-record may stand"
        )
    );
    assert_eq!(
        names(&path),
        [RECORD],
        "the entry the diagnostic names stands"
    );
}

#[test]
fn a_link_that_reports_an_error_behind_its_effect_is_withdrawn_whatever_the_watch_then_reads() {
    let scratch = Scratch::new("measure-raw-state-link-left");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let (staging, record) = (path.join("cell-record.tmp"), path.join(RECORD));
    let calls = std::cell::Cell::new(0_u32);
    let left = "signal 15 arrived ahead of the call's next step";
    let go = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            7 => fs::rename(&staging, &record),
            8.. => Err(io::Error::other(left)),
            _ => Ok(()),
        }
    };
    let reason = state
        .publish(RECORD, b"own\n", &go)
        .expect_err("the link finds the record's name taken");
    assert!(
        names(&path).is_empty(),
        "the command's own record stands behind a refused reading: {:?}: {reason}",
        names(&path)
    );
    let taken = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        reason,
        format!(
            "cell-record: {taken}; the installed entry is not removed for certain: its removal \
             is not synced: {left}, so cell-record may stand"
        )
    );
    assert_eq!(
        calls.get(),
        8,
        "the reading behind the failed link takes no watch, and the eighth is the withdrawal's"
    );
    state
        .publish(RECORD, b"refused\n", &free)
        .expect("the record's name takes the record of the refusal");
    assert_eq!(names(&path), [RECORD]);
    assert_eq!(fs::read(&record).expect("the record reads"), b"refused\n");
}

#[test]
fn an_admission_moves_one_probe_with_the_rename_of_a_removal_and_leaves_no_entry() {
    let scratch = Scratch::new("measure-raw-state-probe");
    let path = directory(&scratch, "state", 0o700);
    let moves = std::cell::RefCell::new(Vec::new());
    let seen = |held: &File, from: &str, to: &str| {
        moves
            .borrow_mut()
            .push((from.to_owned(), to.to_owned(), names(&path)));
        renamed(held, from, to)
    };
    let state = State::admitted_by(&path, &free, &seen).expect("the directory is admitted");
    assert_eq!(
        *moves.borrow(),
        [(PROBE.to_owned(), PROBED.to_owned(), vec![PROBE.to_owned()])],
        "one rename, of the probe the admission made"
    );
    assert!(names(&path).is_empty(), "{:?}", names(&path));
    drop(state);

    let readings = std::cell::Cell::new(0_u32);
    for allowed in 0..2_u32 {
        readings.set(0);
        moves.borrow_mut().clear();
        let go = || {
            readings.set(readings.get() + 1);
            match readings.get() > allowed {
                true => Err(io::Error::other("left at its bound")),
                false => Ok(()),
            }
        };
        let reason = unlocked(|| State::admitted_by(&path, &go, &seen))
            .err()
            .expect("an admission left at its bound is refused");
        assert!(reason.ends_with("left at its bound"), "{allowed}: {reason}");
        assert!(moves.borrow().is_empty(), "{allowed}: a rename started");
        assert!(names(&path).is_empty(), "{allowed}: {:?}", names(&path));
        assert_eq!(
            held_beneath(&path),
            0,
            "{allowed}: a refused admission holds no descriptor of the directory"
        );
    }
    assert_eq!(
        unlocked(|| State::admitted(&path, &free)).map(drop),
        Ok(()),
        "a refused admission leaves the directory unlocked and empty"
    );
}

#[test]
fn a_directory_that_refuses_the_rename_of_a_removal_is_refused_with_no_entry_left() {
    let scratch = Scratch::new("measure-raw-state-probe-refused");
    let path = directory(&scratch, "state", 0o700);
    let invalid = || io::Error::from_raw_os_error(libc::EINVAL);
    let unflagged = |_: &File, _: &str, _: &str| Err(invalid());
    let reason = State::admitted_by(&path, &free, &unflagged)
        .err()
        .expect("a rename that takes no flag refuses the directory");
    let refused = format!(
        "the state directory {path:?} takes no rename that refuses a name which holds an entry \
         (renameat2 with RENAME_NOREPLACE), and each removal of a file the command makes \
         starts with one: {}",
        invalid()
    );
    assert_eq!(reason, refused);
    assert!(
        names(&path).is_empty(),
        "the probe is unlinked under its first name: {:?}",
        names(&path)
    );

    let behind =
        |held: &File, from: &str, to: &str| renamed(held, from, to).and_then(|()| Err(invalid()));
    let reason = unlocked(|| State::admitted_by(&path, &free, &behind))
        .err()
        .expect("a rename that reports an error refuses the directory");
    assert_eq!(reason, refused);
    assert!(
        names(&path).is_empty(),
        "the probe is unlinked under the name the rename gave it: {:?}",
        names(&path)
    );

    let taken = |held: &File, from: &str, to: &str| {
        fs::write(path.join(to), b"another writer's\n")?;
        renamed(held, from, to)
    };
    let reason = unlocked(|| State::admitted_by(&path, &free, &taken))
        .err()
        .expect("a probe name that holds an entry refuses the directory");
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    assert_eq!(
        reason,
        format!(
            "the state directory {path:?}: the rename of the probe finds cell-probe.moved \
             taken: {exists}; cell-probe.moved holds another file than the probe, and that \
             entry stays as it is"
        ),
        "a rename that the flag refuses at a taken name is no file system without the flag"
    );
    assert_eq!(names(&path), [PROBED]);
    assert_eq!(
        fs::read(path.join(PROBED)).expect("the entry reads"),
        b"another writer's\n"
    );
}

#[test]
fn the_record_s_names_read_as_vacant_where_neither_holds_an_entry() {
    let scratch = Scratch::new("measure-raw-state-vacant");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let vacant = || state.vacant(RECORD).expect("both names' status reads");
    assert!(vacant());
    let staging = path.join("cell-record.tmp");
    fs::write(&staging, b"another writer's\n").expect("the entry is made");
    assert!(!vacant(), "the staging name holds an entry");
    fs::remove_file(&staging).expect("the entry is removed");
    symlink(scratch.0.join("elsewhere"), path.join(RECORD)).expect("the link is made");
    assert!(!vacant(), "a link with no target is an entry");
    fs::remove_file(path.join(RECORD)).expect("the link is removed");
    let failed = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let reason = state
        .published(RECORD, b"own\n", &failed, &free)
        .expect_err("the record is withdrawn");
    assert!(reason.contains("its removal is not synced"), "{reason}");
    assert!(vacant(), "a withdrawal leaves neither name");
}

#[test]
fn a_file_whose_unlink_fails_behind_its_move_keeps_the_record_s_names_from_reading_vacant() {
    let scratch = Scratch::new("measure-raw-state-vacant-withdrawn");
    let path = directory(&scratch, "state", 0o700);
    let mut state = State::admitted(&path, &free).expect("the directory is admitted");
    let vacant = |state: &State| state.vacant(RECORD).expect("each name's status reads");
    let unsynced = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let exit_0 = b"{\"exit\": 0}\n";

    state.keep_the_withdrawn_record();
    let withdrawn = state.published(RECORD, exit_0, &unsynced, &free);
    assert!(withdrawn.is_err(), "the directory sync fails");
    assert_eq!(names(&path), ["cell-record.withdrawn"]);
    let aside = path.join("cell-record.withdrawn");
    let stands = fs::read(&aside).expect("the withdrawn record reads");
    assert_eq!(stands, exit_0);
    assert!(
        !vacant(&state),
        "the record of exit 0 stands at cell-record.withdrawn, so no second record takes its name"
    );
    fs::remove_file(&aside).expect("the entry is removed");
    assert!(vacant(&state), "none of the four names holds an entry");

    state.unlink = |held, name| kept_at("cell-record.tmp.withdrawn", held, name);
    let unstaged = state.publish(RECORD, exit_0, &free);
    assert!(unstaged.is_err(), "the staged file's unlink fails");
    assert_eq!(names(&path), ["cell-record.tmp.withdrawn"]);
    assert!(
        !vacant(&state),
        "the staged file stands at cell-record.tmp.withdrawn, where a second record's would go"
    );
    fs::remove_file(path.join("cell-record.tmp.withdrawn")).expect("the entry is removed");
    assert!(vacant(&state), "none of the four names holds an entry");
}

#[test]
fn a_removal_whose_unlink_fails_names_the_withdrawn_name_as_the_one_that_may_stand() {
    let scratch = Scratch::new("measure-raw-state-unlink-named");
    let path = directory(&scratch, "state", 0o700);
    let mut state = State::admitted(&path, &free).expect("the directory is admitted");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    let syncs = std::cell::Cell::new(0_u32);
    let first = |held: &File| {
        syncs.set(syncs.get() + 1);
        match syncs.get() {
            1 => Err(io::Error::from_raw_os_error(libc::EIO)),
            _ => held.sync_all(),
        }
    };

    state.keep_the_withdrawn_record();
    let reason = state
        .published(RECORD, b"own\n", &first, &free)
        .expect_err("the directory sync fails");
    assert_eq!(
        reason,
        format!(
            "cell-record: {failed}; the installed entry is not removed for certain: \
             cell-record.withdrawn is not unlinked: {failed}, so cell-record.withdrawn may stand"
        )
    );
    assert_eq!(names(&path), ["cell-record.withdrawn"]);
    fs::remove_file(path.join("cell-record.withdrawn")).expect("the entry is removed");

    state.unlink = |held, name| kept_at("cell-record.tmp.withdrawn", held, name);
    let reason = state
        .publish(RECORD, b"own\n", &free)
        .expect_err("the staged file's unlink fails");
    assert_eq!(
        reason,
        format!(
            "cell-record: cell-record.tmp.withdrawn is not unlinked: {failed}; the installed \
             entry is removed again"
        )
    );
    assert_eq!(names(&path), ["cell-record.tmp.withdrawn"]);
    fs::remove_file(path.join("cell-record.tmp.withdrawn")).expect("the entry is removed");

    state.unlink = |held, name| kept_at("cell-workload.withdrawn", held, name);
    let calls = std::cell::Cell::new(0_u32);
    let go = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            3.. => Err(io::Error::other("left at its bound")),
            _ => Ok(()),
        }
    };
    let reason = state
        .copy(WORKLOAD, b"bytes\n", &go)
        .expect_err("the copy is refused behind its creation");
    assert_eq!(
        reason,
        format!(
            "cell-workload: left at its bound; the copy is not removed: cell-workload.withdrawn \
             is not unlinked: {failed}"
        )
    );
    assert_eq!(names(&path), ["cell-workload.withdrawn"]);
}

/// `kept` fails every unlink with `EIO`, so each file a removal moves stays at its `.withdrawn`
/// name.
fn kept(_: &File, _: &str) -> io::Result<()> {
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn a_move_whose_unlink_fails_is_synced_once_and_names_the_record_where_that_sync_fails() {
    let scratch = Scratch::new("measure-raw-state-move-synced");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    let both = ["cell-record.tmp.withdrawn", "cell-record.withdrawn"];
    for reaches in [true, false] {
        let path = directory(&scratch, &format!("state-{reaches}"), 0o700);
        let mut state = State::admitted(&path, &free).expect("the directory is admitted");
        state.unlink = kept;
        // Each directory sync records the names that stand at its call.
        let seen = std::cell::RefCell::new(Vec::new());
        let counted = |held: &File| {
            seen.borrow_mut().push(names(&path));
            match reaches {
                true => held.sync_all(),
                false => Err(io::Error::from_raw_os_error(libc::EIO)),
            }
        };
        let reason = state
            .published(RECORD, b"own\n", &counted, &free)
            .expect_err("the staged file's unlink fails");
        assert_eq!(
            *seen.borrow(),
            [both],
            "{reaches}: the one directory sync stands behind the record's move"
        );
        let unlinked = format!(
            "cell-record: cell-record.tmp.withdrawn is not unlinked: {failed}; the installed \
             entry is not removed for certain: cell-record.withdrawn is not unlinked: {failed}"
        );
        let stands = match reaches {
            true => ", so cell-record.withdrawn may stand".to_owned(),
            false => format!(
                "; its move is not synced: {failed}, so cell-record.withdrawn may stand, and \
                 cell-record where the move did not reach the disk"
            ),
        };
        assert_eq!(reason, format!("{unlinked}{stands}"), "{reaches}");
        assert_eq!(names(&path), both, "{reaches}");
    }
}

#[test]
fn a_move_whose_unlink_fails_behind_a_refused_reading_starts_no_sync_and_names_the_record() {
    let scratch = Scratch::new("measure-raw-state-move-unsynced");
    let path = directory(&scratch, "state", 0o700);
    let mut state = State::admitted(&path, &free).expect("the directory is admitted");
    state.keep_the_withdrawn_record();
    let failed = io::Error::from_raw_os_error(libc::EIO);
    let readings = std::cell::Cell::new(0_u32);
    // The tenth reading is the first behind the publication's own directory sync.
    let go = || {
        readings.set(readings.get() + 1);
        match readings.get() >= 10 {
            true => Err(io::Error::other("left at its bound")),
            false => Ok(()),
        }
    };
    let seen = std::cell::RefCell::new(Vec::new());
    let counted = |held: &File| {
        seen.borrow_mut().push(names(&path));
        held.sync_all()
    };
    let reason = state
        .published(RECORD, b"own\n", &counted, &go)
        .expect_err("the publication is refused at a reading");
    assert_eq!(
        *seen.borrow(),
        [[RECORD]],
        "the one directory sync is the publication's own, ahead of the move"
    );
    assert_eq!(
        reason,
        format!(
            "cell-record: left at its bound; the installed entry is not removed for certain: \
             cell-record.withdrawn is not unlinked: {failed}; its move is not synced: left at \
             its bound, so cell-record.withdrawn may stand, and cell-record where the move did \
             not reach the disk"
        )
    );
    assert_eq!(
        readings.get(),
        11,
        "one reading stands ahead of the sync behind the move"
    );
    assert_eq!(names(&path), ["cell-record.withdrawn"]);
}

#[test]
fn an_entry_that_takes_the_staging_name_ahead_of_the_install_never_stands_at_the_record() {
    let scratch = Scratch::new("measure-raw-state-swapped");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let (staging, other) = (path.join("cell-record.tmp"), scratch.0.join("other"));
    let calls = std::cell::Cell::new(0_u32);
    let replaced = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            7 => {
                fs::write(&other, b"another writer's\n").and_then(|()| fs::rename(&other, &staging))
            }
            _ => Ok(()),
        }
    };
    let reason = state
        .publish(RECORD, b"own\n", &replaced)
        .expect_err("the staged file lost its name");
    let absent = io::Error::from_raw_os_error(libc::ENOENT);
    let kept = "cell-record.tmp holds another file than the one written, and that entry stays as \
                it is";
    assert_eq!(
        reason,
        format!("cell-record: {absent}; cell-record.tmp is not removed: {kept}")
    );
    assert_eq!(names(&path), ["cell-record.tmp"]);
    let stands = fs::read(&staging).expect("the entry reads");
    assert_eq!(stands, b"another writer's\n");
    fs::remove_file(&staging).expect("the entry is removed");

    calls.set(0);
    let aside = scratch.0.join("aside");
    let moved = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            7 => fs::rename(&staging, &aside)
                .and_then(|()| fs::write(&staging, b"another writer's\n")),
            _ => Ok(()),
        }
    };
    let reason = state
        .publish(RECORD, b"own\n", &moved)
        .expect_err("the staging name holds another file");
    assert_eq!(
        reason,
        format!("cell-record: {kept}; the installed entry is removed again")
    );
    assert_eq!(names(&path), ["cell-record.tmp"]);
    let stands = fs::read(&staging).expect("the entry reads");
    assert_eq!(stands, b"another writer's\n");
}

#[test]
fn another_writer_s_entry_at_the_record_s_name_is_left_untouched_by_a_withdrawal() {
    let scratch = Scratch::new("measure-raw-state-foreign");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let record = path.join(RECORD);
    let stamp = std::cell::Cell::new(None);
    let failed = |_: &File| {
        stamp.set(Some(replaced(&record)));
        std::thread::sleep(Duration::from_millis(50));
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let reason = state
        .published(RECORD, b"own\n", &failed, &free)
        .expect_err("the sync fails");
    assert!(
        reason.contains(
            "cell-record holds another file than the one written, and that entry stays as it is"
        ),
        "{reason}"
    );
    assert_eq!(names(&path), [RECORD], "no .withdrawn entry stands");
    assert_eq!(
        fs::read(&record).expect("the entry reads"),
        b"another writer's\n"
    );
    let meta = fs::symlink_metadata(&record).expect("the entry's status reads");
    assert_eq!(
        Some((meta.ino(), meta.ctime(), meta.ctime_nsec())),
        stamp.get(),
        "a rename of the entry sets its status change time"
    );
}

#[test]
fn a_record_replaced_during_its_directory_sync_is_refused_and_the_replacement_stays() {
    let scratch = Scratch::new("measure-raw-state-replaced-in-sync");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let record = path.join(RECORD);
    let synced = |held: &File| {
        replaced(&record);
        held.sync_all()
    };
    let reason = state
        .published(RECORD, b"own\n", &synced, &free)
        .expect_err("the name holds another writer's entry behind the sync");
    assert_eq!(
        reason,
        "cell-record holds another file than the one written, and that entry stays as it is"
    );
    assert_eq!(names(&path), [RECORD]);
    assert_eq!(
        fs::read(&record).expect("the entry reads"),
        b"another writer's\n"
    );
}

#[test]
fn a_staging_name_that_holds_another_writer_s_entry_is_left_as_it_is() {
    let scratch = Scratch::new("measure-raw-state-staging");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let staging = path.join(format!("{RECORD}.tmp"));
    let calls = std::cell::Cell::new(0_u32);
    let go = || {
        calls.set(calls.get() + 1);
        if calls.get() == 3 {
            replaced(&staging);
        }
        Ok(())
    };
    let reason = state
        .publish(RECORD, b"own\n", &go)
        .expect_err("the staging name holds another writer's entry");
    assert_eq!(
        reason,
        "cell-record: cell-record.tmp holds another file than the one written, and that entry \
         stays as it is"
    );
    assert_eq!(names(&path), [format!("{RECORD}.tmp")]);
    assert_eq!(
        fs::read(&staging).expect("the entry reads"),
        b"another writer's\n"
    );
}

#[test]
fn a_publication_refused_ahead_of_a_step_starts_none_from_there_and_installs_no_record() {
    let scratch = Scratch::new("measure-raw-state-left");
    for allowed in 0..=11_u32 {
        let path = directory(&scratch, &format!("state-{allowed}"), 0o700);
        let state = State::admitted(&path, &free).expect("the directory is admitted");
        let calls = std::cell::Cell::new(0_u32);
        let go = || {
            calls.set(calls.get() + 1);
            match calls.get() > allowed {
                true => Err(io::Error::other("left at its bound")),
                false => Ok(()),
            }
        };
        let published = state.publish(RECORD, b"own\n", &go);
        if allowed == 11 {
            assert_eq!(published, Ok(()));
            assert_eq!(names(&path), [RECORD]);
            continue;
        }
        let reason = published.expect_err("the publication is refused at a step");
        assert!(reason.contains("left at its bound"), "{allowed}: {reason}");
        assert!(names(&path).is_empty(), "{allowed}: {:?}", names(&path));
    }
}

#[test]
fn a_withdrawal_behind_a_refused_reading_starts_no_directory_sync() {
    let scratch = Scratch::new("measure-raw-state-left-sync");
    for refused in 8..=11_u32 {
        let path = directory(&scratch, &format!("state-{refused}"), 0o700);
        let state = State::admitted(&path, &free).expect("the directory is admitted");
        let readings = std::cell::Cell::new(0_u32);
        let (syncs, late) = (std::cell::Cell::new(0_u32), std::cell::Cell::new(0_u32));
        let go = || {
            readings.set(readings.get() + 1);
            match readings.get() >= refused {
                true => Err(io::Error::other("left at its bound")),
                false => Ok(()),
            }
        };
        let counted = |held: &File| {
            syncs.set(syncs.get() + 1);
            if readings.get() >= refused {
                late.set(late.get() + 1);
            }
            held.sync_all()
        };
        let reason = state
            .published(RECORD, b"own\n", &counted, &go)
            .expect_err("the publication is refused at a reading");
        assert_eq!(
            late.get(),
            0,
            "{refused}: a directory sync started behind the refused reading"
        );
        assert_eq!(
            syncs.get(),
            u32::from(refused >= 10),
            "{refused}: the one sync is the publication's own, ahead of its tenth reading"
        );
        assert_eq!(
            reason,
            "cell-record: left at its bound; the installed entry is not removed for certain: \
             its removal is not synced: left at its bound, so cell-record may stand",
            "{refused}"
        );
        assert_eq!(
            readings.get(),
            refused + 1,
            "{refused}: one reading stands ahead of the withdrawal's sync"
        );
        assert!(names(&path).is_empty(), "{refused}: {:?}", names(&path));
    }
}

#[test]
fn a_withdrawal_removes_the_staged_file_whatever_the_record_s_removal_returns() {
    let scratch = Scratch::new("measure-raw-state-withdrawn-staging");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let (record, aside) = (path.join(RECORD), path.join("cell-record.tmp.withdrawn"));
    let calls = std::cell::Cell::new(0_u32);
    let taken = std::cell::Cell::new(true);
    let go = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            8 => {
                if taken.get() {
                    replaced(&record);
                }
                Err(io::Error::other("left at its bound"))
            }
            _ => Ok(()),
        }
    };
    let kept = "cell-record holds another file than the one written, and that entry stays as it is";
    let stated = |left: &str| {
        format!(
            "cell-record: left at its bound; the installed entry is not removed for certain: \
             {left}, so cell-record may stand"
        )
    };
    let reason = state
        .publish(RECORD, b"own\n", &go)
        .expect_err("the record's name holds another writer's entry");
    assert_eq!(reason, stated(kept));
    assert_eq!(
        names(&path),
        [RECORD],
        "the command's file stands at cell-record.tmp"
    );
    let stands = fs::read(&record).expect("the entry reads");
    assert_eq!(stands, b"another writer's\n");

    fs::remove_file(&record).expect("the entry is removed");
    fs::write(&aside, b"another writer's\n").expect("the aside name is taken");
    calls.set(0);
    let reason = state
        .publish(RECORD, b"own\n", &go)
        .expect_err("neither entry is removed");
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    let unstaged = format!("cell-record.tmp is not removed: {exists}");
    assert_eq!(reason, stated(&format!("{kept}; {unstaged}")));
    let both = [RECORD, "cell-record.tmp", "cell-record.tmp.withdrawn"];
    assert_eq!(names(&path), both);

    fs::remove_file(&record).expect("the entry is removed");
    fs::remove_file(path.join("cell-record.tmp")).expect("the staged file is removed");
    calls.set(0);
    taken.set(false);
    let reason = state
        .publish(RECORD, b"own\n", &go)
        .expect_err("the staged file is not removed");
    assert_eq!(
        reason,
        format!("cell-record: left at its bound; the installed entry is removed again; {unstaged}")
    );
    assert_eq!(names(&path), both[1..]);
}

#[test]
fn a_withdrawal_that_unlinks_the_record_is_synced_where_the_staged_file_s_removal_fails() {
    let scratch = Scratch::new("measure-raw-state-unlink-synced");
    let failed = io::Error::from_raw_os_error(libc::EIO);
    let exists = io::Error::from_raw_os_error(libc::EEXIST);
    let left = ["cell-record.tmp", "cell-record.tmp.withdrawn"];
    let refused = "left at its bound";
    for (case, unsynced) in [
        ("synced", None),
        ("unsynced", Some(failed.to_string())),
        ("refused", Some(refused.to_owned())),
    ] {
        let path = directory(&scratch, &format!("state-{case}"), 0o700);
        let state = State::admitted(&path, &free).expect("the directory is admitted");
        fs::write(path.join(left[1]), b"another writer's\n").expect("the aside name is taken");
        let record = path.join(RECORD);
        let installed = std::cell::Cell::new(false);
        let go = || {
            let stands = record.exists();
            installed.set(installed.get() || stands);
            match case == "refused" && installed.get() && !stands {
                true => Err(io::Error::other(refused)),
                false => Ok(()),
            }
        };
        let seen = std::cell::RefCell::new(Vec::new());
        let counted = |held: &File| {
            assert!(
                std::ptr::eq(held, &state.held),
                "{case}: the sync takes the admitted directory's descriptor"
            );
            seen.borrow_mut().push(names(&path));
            match case == "unsynced" {
                true => Err(io::Error::from_raw_os_error(libc::EIO)),
                false => held.sync_all(),
            }
        };
        let reason = state
            .published(RECORD, b"{\"exit\": 0}\n", &counted, &go)
            .expect_err("the staged file's removal fails");
        let syncs: &[[&str; 2]] = match case == "refused" {
            true => &[],
            false => &[left],
        };
        assert_eq!(
            *seen.borrow(),
            syncs,
            "{case}: the one directory sync stands behind the record's unlink"
        );
        let unstaged = format!("cell-record.tmp is not removed: {exists}");
        let stated = match unsynced {
            None => format!("the installed entry is removed again; {unstaged}"),
            Some(cause) => format!(
                "the installed entry is not removed for certain: {unstaged}; its removal is not \
                 synced: {cause}, so cell-record may stand"
            ),
        };
        assert_eq!(reason, format!("cell-record: {exists}; {stated}"), "{case}");
        assert_eq!(names(&path), left, "{case}");
    }
}

#[test]
fn a_copy_or_a_read_refused_ahead_of_its_first_step_touches_no_entry() {
    let scratch = Scratch::new("measure-raw-state-left-read");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let left = || Err(io::Error::other("left at its bound"));
    let copied = state.copy(WORKLOAD, b"bytes\n", &left);
    assert_eq!(copied, Err("cell-workload: left at its bound".to_owned()));
    assert!(names(&path).is_empty(), "{:?}", names(&path));
    fs::write(path.join(SAMPLES), b"0123456789").expect("the file is written");
    let read = state.read(SAMPLES, 10, &left);
    assert_eq!(read, Err("cell-samples: left at its bound".to_owned()));
}

#[test]
fn a_read_or_a_copy_refused_ahead_of_any_of_its_steps_starts_none_from_there() {
    let scratch = Scratch::new("measure-raw-state-left-step");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    let calls = std::cell::Cell::new(0_u32);
    let allowed = std::cell::Cell::new(0_u32);
    let go = || {
        calls.set(calls.get() + 1);
        match calls.get() > allowed.get() {
            true => Err(io::Error::other("left at its bound")),
            false => Ok(()),
        }
    };
    fs::write(path.join(SAMPLES), b"0123456789").expect("the file is written");
    for steps in 0..=7_u32 {
        calls.set(0);
        allowed.set(steps);
        let read = state.read(SAMPLES, 10, &go);
        if steps == 7 {
            assert_eq!(read, Ok(b"0123456789".to_vec()));
            assert_eq!(
                calls.get(),
                7,
                "one reading of the watch ahead of each step"
            );
            continue;
        }
        let reason = read.expect_err("the read is refused at a step");
        assert!(reason.contains("left at its bound"), "{steps}: {reason}");
        assert_eq!(
            calls.get(),
            steps + 1,
            "{steps}: a step ran behind the refusal"
        );
    }
    fs::remove_file(path.join(SAMPLES)).expect("the samples go");
    for steps in 0..=12_u32 {
        calls.set(0);
        allowed.set(steps);
        let copied = state.copy(WORKLOAD, b"bytes\n", &go);
        if steps == 12 {
            assert_eq!(copied, Ok(sha256::hex(b"bytes\n")));
            assert_eq!(names(&path), [WORKLOAD]);
            continue;
        }
        let reason = copied.expect_err("the copy is refused at a step");
        assert!(reason.contains("left at its bound"), "{steps}: {reason}");
        assert!(names(&path).is_empty(), "{steps}: {:?}", names(&path));
    }
}

#[test]
fn a_read_whose_file_sync_fails_is_refused() {
    let scratch = Scratch::new("measure-raw-state-read-sync");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path, &free).expect("the directory is admitted");
    fs::write(path.join(SAMPLES), b"0123456789").expect("the file is written");
    let failed = |_: &File| Err(io::Error::from_raw_os_error(libc::EIO));
    let reason = state
        .synced_read(SAMPLES, 10, &free, &failed)
        .expect_err("the sync fails");
    let error = io::Error::from_raw_os_error(libc::EIO);
    assert_eq!(reason, format!("cell-samples is not synced: {error}"));
}

#[test]
fn an_input_path_that_names_a_fifo_is_refused_with_no_open_that_meets_its_writer() {
    let scratch = Scratch::new("measure-raw-state-fifo");
    let path = scratch.0.join("workload.json");
    let fifo = CString::new(path.clone().into_os_string().into_encoded_bytes())
        .expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let met = Arc::new(AtomicBool::new(false));
    let (seen, named) = (Arc::clone(&met), path.clone());
    let writer = std::thread::spawn(move || {
        let opened = fs::OpenOptions::new().write(true).open(&named);
        seen.store(true, Ordering::Release);
        opened.map(drop)
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        file(&path, 10),
        Err("the file is no regular file".to_owned())
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !met.load(Ordering::Acquire),
        "an open of the FIFO for a read met its writer"
    );
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .expect("the case's own reader opens the FIFO");
    let opened = writer.join().expect("the writer's thread ends");
    opened.expect("the writer's open returns behind the case's reader");
    drop(reader);
}
