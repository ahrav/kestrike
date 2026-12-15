use std::os::unix::fs::symlink;

use super::*;
use crate::paths::tests::Scratch;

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

fn refused(path: &Path) -> String {
    State::admitted(path).err().expect("the path is refused")
}

#[test]
fn an_empty_private_directory_is_admitted_and_any_other_is_refused() {
    let scratch = Scratch::new("measure-raw-state-admission");
    let empty = directory(&scratch, "empty", 0o700);
    assert!(State::admitted(&empty).is_ok());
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
        State::admitted(&real).is_ok(),
        "the directory itself is taken"
    );
}

#[test]
fn a_second_admission_of_one_directory_is_refused_while_the_first_stands() {
    let scratch = Scratch::new("measure-raw-state-lock");
    let path = directory(&scratch, "state", 0o700);
    let first = State::admitted(&path).expect("the directory is admitted");
    let reason = refused(&path);
    assert!(
        reason.ends_with("is locked: another run holds it until it ends"),
        "{reason}"
    );
    assert!(names(&path).is_empty());
    drop(first);
    assert!(
        State::admitted(&path).is_ok(),
        "the lock ends with its holder"
    );
}

#[test]
fn a_copy_is_a_new_file_of_mode_0400_whose_bytes_read_back_under_their_digest() {
    let scratch = Scratch::new("measure-raw-state-copy");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    let digest = state.copy(WORKLOAD, b"admitted bytes\n").expect("the copy");
    assert_eq!(digest, sha256::hex(b"admitted bytes\n"));
    let meta = fs::symlink_metadata(path.join(WORKLOAD)).expect("the copy's status reads");
    assert!(meta.is_file());
    assert_eq!(meta.mode() & 0o7777, 0o400);
    assert_eq!(
        state.read(WORKLOAD, 64).expect("the copy reads"),
        b"admitted bytes\n"
    );
    let taken = state.copy(WORKLOAD, b"a second writer's\n");
    assert!(taken.is_err_and(|reason| reason.contains("File exists")));
    assert_eq!(
        fs::read(path.join(WORKLOAD)).expect("the copy reads"),
        b"admitted bytes\n"
    );
    symlink(scratch.0.join("elsewhere"), path.join(TARGETS)).expect("the link is made");
    let linked = state.copy(TARGETS, b"targets\n");
    assert!(linked.is_err_and(|reason| reason.contains("File exists")));
    assert!(!scratch.0.join("elsewhere").exists());
}

#[test]
fn a_read_opens_one_regular_file_at_the_name_within_its_limit() {
    let scratch = Scratch::new("measure-raw-state-read");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    fs::write(path.join(SAMPLES), b"0123456789").expect("the file is written");
    assert_eq!(state.read(SAMPLES, 10), Ok(b"0123456789".to_vec()));
    assert_eq!(
        state.read(SAMPLES, 9),
        Err("cell-samples holds more than 9 bytes".to_owned())
    );
    fs::write(scratch.0.join("outside"), b"outside").expect("the file is written");
    symlink(scratch.0.join("outside"), path.join(RECEIPT)).expect("the link is made");
    let linked = state.read(RECEIPT, 64).expect_err("a link is refused");
    assert_eq!(linked, "cell-receipt is no regular file");
    let fifo = CString::new(path.join(TARGETS).into_os_string().into_encoded_bytes())
        .expect("the path holds no NUL");
    // SAFETY: `fifo` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let piped = state.read(TARGETS, 64).expect_err("a FIFO is refused");
    assert_eq!(piped, "cell-targets is no regular file");
    fs::create_dir(path.join(JOB)).expect("the directory is made");
    let other = state.read(JOB, 64).expect_err("a directory is refused");
    assert_eq!(other, "cell-job is no regular file");
    let absent = state
        .read(RECORD, 64)
        .expect_err("an absent name is refused");
    assert!(absent.contains("No such file or directory"), "{absent}");
}

#[test]
fn publish_leaves_one_private_file_of_the_bytes_and_no_staging_name() {
    let scratch = Scratch::new("measure-raw-state-publish");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    state
        .publish(RECORD, b"{\"exit\": 0}\n")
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
    let state = State::admitted(&path).expect("the directory is admitted");
    fs::write(path.join(RECORD), b"another writer's\n").expect("the entry is made");
    let reason = state
        .publish(RECORD, b"own\n")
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
        .publish(RECORD, b"own\n")
        .expect_err("a taken staging name is refused");
    assert!(reason.contains("File exists"), "{reason}");
    assert_eq!(names(&path), [format!("{RECORD}.tmp")]);
    assert!(!scratch.0.join("elsewhere").exists());
}

#[test]
fn the_state_s_entries_follow_the_held_directory_and_a_replaced_path_refuses_the_record() {
    let scratch = Scratch::new("measure-raw-state-replaced");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    let moved = scratch.0.join("moved");
    fs::rename(&path, &moved).expect("the directory is moved");
    directory(&scratch, "state", 0o700);
    state.copy(WORKLOAD, b"bytes\n").expect("the copy is made");
    assert_eq!(state.read(WORKLOAD, 64), Ok(b"bytes\n".to_vec()));
    assert_eq!(names(&moved), [WORKLOAD]);
    let reason = state
        .publish(RECORD, b"own\n")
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
        Err("the file is longer than 9 bytes".to_owned())
    );
    let link = scratch.0.join("link");
    symlink(&path, &link).expect("the link is made");
    let looped = io::Error::from_raw_os_error(libc::ELOOP).to_string();
    assert_eq!(file(&link, 10), Err(looped));
    assert_eq!(
        file(&scratch.0, 10),
        Err("the path names no regular file".to_owned())
    );
    let absent = file(&scratch.0.join("absent"), 10).expect_err("an absent path is refused");
    assert!(absent.contains("No such file or directory"), "{absent}");
}

#[test]
fn a_record_whose_directory_sync_fails_behind_the_rename_is_withdrawn_again() {
    let scratch = Scratch::new("measure-raw-state-withdrawn");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    let calls = std::cell::Cell::new(0_u32);
    let first = |held: &File| {
        calls.set(calls.get() + 1);
        match calls.get() {
            1 => Err(io::Error::from_raw_os_error(libc::EIO)),
            _ => held.sync_all(),
        }
    };
    let reason = state
        .published(RECORD, b"own\n", &first)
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
        .published(RECORD, b"own\n", &every)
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
        .published(RECORD, b"own\n", &swapped)
        .expect_err("the record is withdrawn");
    assert!(
        reason.ends_with("; the installed entry is removed again"),
        "{reason}"
    );
    assert!(names(&moved).is_empty(), "{:?}", names(&moved));
    assert_eq!(names(&path), ["kept"]);
}
