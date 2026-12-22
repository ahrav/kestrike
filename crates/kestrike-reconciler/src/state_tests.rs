use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use kestrike::storage::store::{Watermark, WatermarkLog};

use super::{State, StateError, WATERMARK};
use crate::fixture::Scratch;

#[test]
fn init_records_the_empty_watermark_once() {
    let scratch = Scratch::new("init");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o700);
    state.init().unwrap();
    let before = fs::read(path.join(WATERMARK)).unwrap();
    assert!(matches!(state.init(), Err(StateError::Initialized)));
    assert_eq!(fs::read(path.join(WATERMARK)).unwrap(), before);
    assert_eq!(state.log().unwrap().load().unwrap(), Watermark::default());
}

#[test]
fn a_second_open_is_refused_while_the_first_holds_the_lock() {
    let scratch = Scratch::new("lock");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    drop(first);
    State::open(&path).unwrap();
}

#[test]
fn the_watermark_log_holds_the_lock_until_it_drops() {
    let scratch = Scratch::new("log-lock");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let log = state.log().unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    drop(log);
    State::open(&path).unwrap();
}

/// After path rebinding, `init` and the log still target the locked directory, and the replacement keeps its
/// contents.
#[test]
fn state_operations_reach_the_locked_directory_after_its_path_is_rebound() {
    let scratch = Scratch::new("rebound");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let aside = scratch.path().join("aside");
    fs::rename(&path, &aside).unwrap();
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(path.join("planted"), b"planted").unwrap();
    assert!(matches!(state.init(), Err(StateError::Initialized)));
    let mut log = state.log().unwrap();
    assert_eq!(log.reload().unwrap(), Watermark::default());
    log.record(&Watermark::default()).unwrap();
    assert!(aside.join(WATERMARK).exists());
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("planted")).unwrap(), b"planted");
}

#[test]
fn a_directory_without_a_watermark_is_uninitialized() {
    let scratch = Scratch::new("uninitialized");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    assert!(matches!(state.log(), Err(StateError::Uninitialized)));
    let missing = scratch.path().join("missing");
    assert!(matches!(State::open(&missing), Err(StateError::Io(_))));
}

#[test]
fn a_busy_open_leaves_a_staged_watermark_as_it_stands() {
    let scratch = Scratch::new("busy-staged");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    fs::write(path.join("watermark.tmp"), b"").unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"");
    drop(first);
}

#[test]
fn init_refuses_a_used_directory_without_a_watermark() {
    let scratch = Scratch::new("used");
    let path = scratch.path().join("state");
    drop(State::create(&path).unwrap());
    fs::write(path.join("watermark.tmp"), b"partial").unwrap();
    let refused = State::open(&path).unwrap_err();
    assert!(matches!(refused, StateError::Staging(..)), "{refused}");
    assert!(
        refused.to_string().contains("\"watermark.tmp\""),
        "{refused}"
    );
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"partial");
    fs::remove_file(path.join("watermark.tmp")).unwrap();
    let state = State::open(&path).unwrap();
    state.init().unwrap();
    fs::remove_file(path.join(WATERMARK)).unwrap();
    fs::write(path.join("status.json"), b"{}").unwrap();
    assert!(matches!(state.init(), Err(StateError::Used)));
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("status.json")).unwrap(), b"{}");
}

#[test]
fn init_counts_a_staging_entry_made_after_the_open_as_used() {
    let scratch = Scratch::new("used-staged");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    fs::write(path.join("watermark.tmp"), b"partial").unwrap();
    assert!(matches!(state.init(), Err(StateError::Used)));
    assert!(!path.join(WATERMARK).exists());
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"partial");
}

/// An interrupted `init` can leave `watermark.tmp` in the state directory.
#[test]
fn the_open_removes_a_whole_or_empty_staged_watermark_and_init_then_records() {
    use std::os::unix::fs::OpenOptionsExt;
    for staged in [Watermark::default().encode().unwrap(), Vec::new()] {
        let scratch = Scratch::new("staged-watermark");
        let path = scratch.path().join("state");
        drop(State::create(&path).unwrap());
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join("watermark.tmp"))
            .and_then(|mut file| std::io::Write::write_all(&mut file, &staged))
            .unwrap();
        let state = State::open(&path).unwrap();
        assert!(
            !path.join("watermark.tmp").exists(),
            "{} bytes",
            staged.len()
        );
        state.init().unwrap();
        assert_eq!(state.log().unwrap().load().unwrap(), Watermark::default());
    }
}

/// An entry at `watermark.displaced` is read and removed by no open, and a conversion refuses over it by
/// name. Beside a watermark that loads, an open takes the directory and its log reloads, and a file of the
/// service's user at the displaced name stands byte for byte under its inode. Beside a watermark of the third
/// format, which the open's reload converts, the reload refuses with an exit text that names the entry, and
/// both files stand as they stood.
#[test]
fn an_open_reads_no_entry_at_watermark_displaced_and_a_conversion_refuses_over_it_by_name() {
    use std::os::unix::fs::OpenOptionsExt;
    const THIRD: &[u8] =
        include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v3.marks");
    let scratch = Scratch::new("displaced");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let put = |name: &str| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join(name))
            .and_then(|mut file| std::io::Write::write_all(&mut file, THIRD))
            .unwrap();
    };
    put("watermark.displaced");
    let displaced = path.join("watermark.displaced");
    let stood = fs::metadata(&displaced).unwrap().ino();
    let opened = State::open(&path);
    let refusal = opened
        .as_ref()
        .map(drop)
        .map_err(|error| format!("{error:?}"));
    assert_eq!(
        refusal,
        Ok(()),
        "the open beside the entry at the displaced name"
    );
    let mut log = opened.unwrap().log().unwrap();
    assert_eq!(log.reload().unwrap(), Watermark::default());
    let left = (
        fs::read(&displaced).ok().map(|held| held == THIRD),
        fs::metadata(&displaced)
            .ok()
            .map(|meta| meta.ino() == stood),
    );
    assert_eq!(
        left,
        (Some(true), Some(true)),
        "the displaced name's file behind the open: its bytes and its inode"
    );
    drop(log);

    fs::remove_file(path.join(WATERMARK)).unwrap();
    put(WATERMARK);
    let mut log = State::open(&path).unwrap().log().unwrap();
    let refused = log.reload().unwrap_err();
    let text = crate::run::Exit::State(StateError::Io(refused)).to_string();
    let named = "state directory: the displaced name \"watermark.displaced\" holds an entry, and this write \
                 changed nothing";
    assert!(text.starts_with(named), "{text}");
    for name in [WATERMARK, "watermark.displaced"] {
        assert!(fs::read(path.join(name)).unwrap() == THIRD, "{name}");
    }
    assert!(!path.join("watermark.tmp").exists());
}

#[test]
fn the_exit_text_of_a_watermark_with_a_second_hard_link_names_the_link() {
    let scratch = Scratch::new("linked");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let mut log = state.log().unwrap();
    let text = |error| crate::run::Exit::State(StateError::Io(error)).to_string();
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "state directory: the watermark file has more than one hard link"
    );
    fs::remove_file(&second).unwrap();
    assert_eq!(
        log.reload().unwrap(),
        Watermark::default(),
        "control: the watermark under one name reloads"
    );
    fs::write(path.join(WATERMARK), b"no watermark\n").unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "state directory: invalid data",
        "control: a watermark under one name that does not decode"
    );
}

#[test]
fn unshared_refuses_a_watermark_with_a_second_hard_link_and_passes_it_under_one_name() {
    let scratch = Scratch::new("linked-log");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    let log = State::open(&path).unwrap().log().unwrap();
    assert_eq!(
        (log.unshared().err()).map(|error| crate::run::Exit::State(error).to_string()),
        Some("state directory: the watermark file has more than one hard link".to_owned())
    );
    fs::remove_file(&second).unwrap();
    assert!(
        log.unshared().is_ok(),
        "control: the watermark under one name"
    );
}

/// `mkfs.ext4` creates `lost+found` in the file system's root, so a fresh ext4 mount point fails `init`'s
/// empty-directory check.
#[test]
fn init_refuses_a_first_directory_that_holds_another_entry_and_names_both_remedies() {
    let scratch = Scratch::new("lost-found");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    fs::create_dir(path.join("lost+found")).unwrap();
    let error = state.init().unwrap_err();
    assert!(matches!(error, StateError::Used), "{error:?}");
    let message = error.to_string();
    assert!(message.contains("restore the watermark"), "{message}");
    assert!(message.contains("empty directory"), "{message}");
    assert!(!path.join(WATERMARK).exists());
}

/// `O_NOFOLLOW` applies only to the final path component. On Linux, a trailing `/` or `/.` makes path resolution
/// follow the preceding symlink.
#[test]
fn a_symlink_at_the_state_path_is_refused_however_its_name_ends() {
    let scratch = Scratch::new("link-endings");
    let target = scratch.path().join("target");
    drop(State::create(&target).unwrap());
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let ended = |path: &Path, ending: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(ending);
        PathBuf::from(name)
    };
    for ending in ["", "/", "//", "/.", "/./"] {
        let path = ended(&link, ending);
        assert!(
            matches!(State::open(&path), Err(StateError::Io(_))),
            "open {ending:?}"
        );
        let created = State::create(&path).and_then(|state| state.init());
        assert!(
            matches!(created, Err(StateError::Io(_))),
            "create {ending:?}: {created:?}"
        );
        assert!(!target.join(WATERMARK).exists(), "{ending:?}");
        State::open(&ended(&target, ending)).unwrap();
    }
}

#[test]
fn a_directory_open_to_its_group_is_refused() {
    let scratch = Scratch::new("shared");
    let path = scratch.path().join("state");
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();
    assert!(matches!(State::create(&path), Err(StateError::Shared)));
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(matches!(State::open(&link), Err(StateError::Io(_))));
}

/// Under `ProtectSystem=strict`, the shipped unit's `ReadWritePaths=` permits writes to the state directory while
/// preserving the owner and mode that [`State::open`] checks.
#[test]
fn the_unit_leaves_the_state_directory_owner_and_mode_to_the_open_check() {
    let settings: Vec<(&str, &str)> = include_str!("../kestrike-reconciler.service")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .collect();
    let repaired: Vec<_> = settings
        .iter()
        .filter(|(name, _)| matches!(*name, "StateDirectory" | "StateDirectoryMode"))
        .collect();
    assert!(repaired.is_empty(), "{repaired:?}");
    assert!(settings.contains(&("ProtectSystem", "strict")));
    assert!(
        settings.contains(&("ReadWritePaths", "-/var/lib/kestrike-reconciler")),
        "{settings:?}"
    );
}
