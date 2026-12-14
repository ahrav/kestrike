use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};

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

#[test]
fn an_empty_private_directory_is_admitted_and_any_other_is_refused() {
    let scratch = Scratch::new("measure-raw-state-admission");
    let empty = directory(&scratch, "empty", 0o700);
    assert!(State::admitted(&empty).is_ok());
    let refused = |path: &Path| State::admitted(path).err().expect("the path is refused");
    let held = directory(&scratch, "held", 0o700);
    fs::write(held.join(".hidden"), b"").expect("the entry is made");
    let reason = refused(&held);
    assert!(reason.contains("holds \".hidden\""), "{reason}");
    for mode in [0o720, 0o702, 0o777] {
        let shared = directory(&scratch, &format!("shared-{mode:o}"), mode);
        let reason = refused(&shared);
        assert!(reason.contains(&format!("with mode {mode:o}")), "{reason}");
    }
    let absent = refused(&scratch.0.join("absent"));
    assert!(absent.contains("No such file or directory"), "{absent}");
    let file = scratch.0.join("file");
    fs::write(&file, b"").expect("the file is made");
    let reason = refused(&file);
    assert!(reason.contains("Not a directory"), "{reason}");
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
fn a_state_path_that_names_another_directory_behind_the_admission_is_refused() {
    let scratch = Scratch::new("measure-raw-state-replaced");
    let path = directory(&scratch, "state", 0o700);
    let state = State::admitted(&path).expect("the directory is admitted");
    fs::rename(&path, scratch.0.join("moved")).expect("the directory is moved");
    directory(&scratch, "state", 0o700);
    let reason = state
        .publish(RECORD, b"own\n")
        .expect_err("the replaced path is refused");
    assert!(
        reason.contains("names another directory than the one admitted"),
        "{reason}"
    );
    assert!(names(&path).is_empty());
    assert!(names(&scratch.0.join("moved")).is_empty());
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
