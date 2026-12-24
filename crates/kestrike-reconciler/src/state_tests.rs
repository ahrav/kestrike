use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use kestrike::storage::store::{Watermark, WatermarkLog};

use super::{State, StateError, WATERMARK};
use crate::fixture::Scratch as Fixture;

static SPAWNING: Mutex<()> = Mutex::new(());
static HELD: AtomicUsize = AtomicUsize::new(0);

struct Counted(Fixture);

impl Counted {
    fn new(name: &str) -> Self {
        let _spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
        let fixture = Fixture::new(name);
        HELD.fetch_add(1, Ordering::SeqCst);
        Self(fixture)
    }

    fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        HELD.fetch_sub(1, Ordering::SeqCst);
    }
}

/// A spawn copies the descriptor table, and the copy holds each open state directory's `flock` until the child's exec.
fn spawned(command: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    use std::time::{Duration, Instant};
    let spawning = SPAWNING.lock().unwrap_or_else(PoisonError::into_inner);
    let until = Instant::now() + Duration::from_secs(60);
    while HELD.load(Ordering::SeqCst) > 0 {
        assert!(
            Instant::now() < until,
            "premise: every case of this process drops its scratch directory within 60 s"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let piped = std::process::Stdio::piped;
    let child = command.stdout(piped()).stderr(piped()).spawn();
    drop(spawning);
    child?.wait_with_output()
}

/// `State` must name its directory through the calling thread's descriptor table.
#[test]
fn a_thread_with_its_own_descriptor_table_creates_and_initializes_a_state_directory() {
    let scratch = Counted::new("own-table");
    let path = scratch.path().join("state");
    let named = path.clone();
    let opener = std::thread::spawn(move || {
        let unshare = libc::CLOSE_RANGE_UNSHARE as libc::c_int;
        // SAFETY: On success, `CLOSE_RANGE_UNSHARE` gives the calling thread a private descriptor table. The
        // private table retains only the descriptors that were open below 3.
        let own = unsafe { libc::close_range(3, libc::c_uint::MAX, unshare) };
        assert_eq!(own, 0, "{}", std::io::Error::last_os_error());
        State::create(&named).and_then(|state| state.init())
    });
    opener.join().unwrap().unwrap();
    assert!(path.join(WATERMARK).is_file());
}

#[test]
fn init_records_the_empty_watermark_once() {
    let scratch = Counted::new("init");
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
    let scratch = Counted::new("lock");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    drop(first);
    State::open(&path).unwrap();
}

#[test]
fn the_watermark_log_holds_the_lock_until_it_drops() {
    let scratch = Counted::new("log-lock");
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
    let scratch = Counted::new("rebound");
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
    let scratch = Counted::new("uninitialized");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    assert!(matches!(state.log(), Err(StateError::Uninitialized)));
    let missing = scratch.path().join("missing");
    assert!(matches!(State::open(&missing), Err(StateError::Io(_))));
}

#[test]
fn a_busy_open_leaves_a_staged_watermark_as_it_stands() {
    let scratch = Counted::new("busy-staged");
    let path = scratch.path().join("state");
    let first = State::create(&path).unwrap();
    fs::write(path.join("watermark.tmp"), b"").unwrap();
    assert!(matches!(State::open(&path), Err(StateError::Busy)));
    assert_eq!(fs::read(path.join("watermark.tmp")).unwrap(), b"");
    drop(first);
}

#[test]
fn init_refuses_a_used_directory_without_a_watermark() {
    let scratch = Counted::new("used");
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
    let scratch = Counted::new("used-staged");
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
        let scratch = Counted::new("staged-watermark");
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

/// A watermark that its load or its reload refuses names the file and the condition the read met: bytes that do
/// not decode, a mode other than 0600, a file longer than the longest log file and an entry that is no regular
/// file. Each condition is made by hand on the file under its one name.
#[test]
fn the_exit_text_of_a_watermark_with_a_second_hard_link_names_the_link() {
    let scratch = Counted::new("linked");
    let path = scratch.path().join("state");
    let state = State::create(&path).unwrap();
    state.init().unwrap();
    let mut log = state.log().unwrap();
    let text = |error| crate::run::Exit::State(StateError::log(error)).to_string();
    let file = |met: &str| format!("the file `watermark` {met}");
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "the watermark file has more than one hard link"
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
        file("does not decode as a watermark"),
        "control: a watermark under one name that does not decode"
    );
    // `sha256sum` prints this digest for the 32 header bytes of an empty watermark under version 4.
    let digest = "23e922103897cf5e4d46eebadbbbb7305370013ddb553a9828dc9d6c4c8c15d6";
    let mut later = Watermark::default().encode().unwrap();
    later[5] = 4;
    for (byte, pair) in later[32..64].iter_mut().zip(digest.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    fs::write(path.join(WATERMARK), &later).unwrap();
    assert_eq!(
        text(log.reload().unwrap_err()),
        "the file `watermark`: format version 4, this build reads versions 2 and 3; run the binary that wrote \
         it; the file stands as it was written",
        "the reload of a watermark under a header of version 4"
    );
    assert!(
        fs::read(path.join(WATERMARK)).unwrap() == later,
        "the refused reload leaves the watermark's bytes"
    );
    fs::write(path.join(WATERMARK), b"no watermark\n").unwrap();
    assert_eq!(
        text(log.load().unwrap_err()),
        file("does not decode as a watermark")
    );
    fs::write(path.join(WATERMARK), Watermark::default().encode().unwrap()).unwrap();
    fs::set_permissions(path.join(WATERMARK), fs::Permissions::from_mode(0o640)).unwrap();
    let shared = "the watermark file is not a regular file of this user with mode 0600";
    assert_eq!(text(log.load().unwrap_err()), shared);
    assert_eq!(text(log.reload().unwrap_err()), shared);
    fs::set_permissions(path.join(WATERMARK), fs::Permissions::from_mode(0o600)).unwrap();
    // One byte more than the longest watermark file, 128 MiB, as a hole.
    let longer = fs::File::create(path.join(WATERMARK)).unwrap();
    longer.set_len((128 << 20) + 1).unwrap();
    let long =
        file("is longer than a watermark file can be, or its read ended short of its length");
    assert_eq!(text(log.load().unwrap_err()), long);
    fs::remove_file(path.join(WATERMARK)).unwrap();
    fs::create_dir(path.join(WATERMARK)).unwrap();
    assert_eq!(text(log.load().unwrap_err()), file("is no regular file"));
}

#[test]
fn unshared_refuses_a_watermark_with_a_second_hard_link_and_passes_it_under_one_name() {
    let scratch = Counted::new("linked-log");
    let path = scratch.path().join("state");
    State::create(&path).unwrap().init().unwrap();
    let second = scratch.path().join("second");
    fs::hard_link(path.join(WATERMARK), &second).unwrap();
    let log = State::open(&path).unwrap().log().unwrap();
    assert_eq!(
        (log.unshared().err()).map(|error| crate::run::Exit::State(error).to_string()),
        Some("the watermark file has more than one hard link".to_owned())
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
    let scratch = Counted::new("lost-found");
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
    let scratch = Counted::new("link-endings");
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
    let scratch = Counted::new("shared");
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

fn not_run(reason: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
    );
    println!("not run: {reason}");
}

/// The namespace child returns `true` to run case `id`. If the probe exits with status 1, the parent returns
/// `false`; if the probe succeeds, the parent starts the child under `unshare --user --map-root-user --mount`,
/// requires its one case to pass and returns `false`.
fn in_a_mount_namespace(id: &str) -> bool {
    use std::process::{Command, Stdio};
    const MARK: &str = "KESTRIKE_RECONCILER_MOUNT_CASE";
    if std::env::var(MARK).ok().as_deref() == Some(id) {
        return true;
    }
    let bounded = |seconds: &str| {
        let mut command = Command::new("timeout");
        command.args(["--kill-after=5s", seconds, "unshare"]);
        command.args(["--user", "--map-root-user", "--mount"]);
        command.stdin(Stdio::null());
        command
    };
    let probe = spawned(bounded("20s").arg("true"));
    match probe.as_ref().map(|probe| probe.status.code()) {
        Ok(Some(0)) => {}
        Ok(Some(1)) => {
            not_run(&format!(
                "`unshare --user --map-root-user --mount` makes no namespace on this host: {probe:?}"
            ));
            return false;
        }
        _ => panic!("the namespace probe broke: {probe:?}"),
    }
    let exe = std::env::current_exe().expect("the test executable has a path");
    let mut child = bounded("60s");
    child
        .arg(exe)
        .args(["--exact", id, "--nocapture", "--test-threads=1"])
        .env(MARK, id);
    let output = spawned(&mut child).expect("premise: the test executable starts in the namespace");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "{output:?}"
    );
    let ran = format!("body ran {id}");
    match stdout.contains(&ran) {
        true => println!("{ran}"),
        false => {
            let at = stdout.find("not run: ").unwrap_or(stdout.len());
            let said = stdout[at..].lines().next().unwrap_or_default();
            not_run(&format!("the case's child took a `not run` path: {said}"));
        }
    }
    false
}

fn bound(source: &Path, over: &Path) -> bool {
    match bind(source, over) {
        Ok(()) => true,
        Err(refused) if refused.kind() == std::io::ErrorKind::PermissionDenied => {
            not_run(&format!(
                "this host refuses a mount in a user and mount namespace: {refused}"
            ));
            false
        }
        Err(failed) => panic!("premise: the source binds at the name: {failed}"),
    }
}

fn bind(source: &Path, over: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let [source, over] =
        [source, over].map(|path| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap());
    // SAFETY: the three strings are NUL-terminated and outlive the call, and the data pointer is null.
    let bound = unsafe {
        libc::mount(
            source.as_ptr(),
            over.as_ptr(),
            c"".as_ptr(),
            libc::MS_BIND,
            std::ptr::null(),
        )
    };
    match bound {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Another state directory's watermark decodes and passes the log's owner, mode and link checks, so the mount ID
/// alone distinguishes the bind-mounted file from the watermark it covers.
#[test]
fn a_watermark_under_a_mount_is_refused_at_the_load_and_at_the_reload_and_keeps_its_bytes() {
    const ID: &str = "state::tests::a_watermark_under_a_mount_is_refused_at_the_load_and_at_the_reload_and_keeps_its_bytes";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let text = |error| crate::run::Exit::State(StateError::Io(error)).to_string();
    let opened = |path: &Path| State::open(path).unwrap().log().unwrap();
    let source = other.join(WATERMARK);
    let before = fs::read(&source).unwrap();
    let plain = opened(&state).reload();
    if !bound(&source, &state.join(WATERMARK)) {
        return;
    }
    let mut log = opened(&state);
    let seen = [log.load().map_err(text), log.reload().map_err(text)];
    drop(log);
    let after = fs::read(&source).unwrap();
    let refusal = "the file watermark stands on another mount than its directory";
    assert_eq!(
        seen,
        [Err(refusal.to_owned()), Err(refusal.to_owned())],
        "(the load, the reload) of a watermark name that a bind mount of another watermark covers"
    );
    assert!(before == after, "the mounted watermark keeps its bytes");
    assert_eq!(
        plain.map_err(text),
        Ok(Watermark::default()),
        "control: the watermark reloads ahead of the mount"
    );
    println!("body ran {ID}");
}

#[test]
fn the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement() {
    const ID: &str =
        "state::tests::the_link_check_under_a_mount_of_a_file_with_two_names_answers_the_placement";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted-linked");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let source = other.join(WATERMARK);
    fs::hard_link(&source, other.join("second")).unwrap();
    let log = State::open(&state).unwrap().log().unwrap();
    let plain = log.unshared().map_err(|error| error.to_string());
    if !bound(&source, &state.join(WATERMARK)) {
        return;
    }
    let covered = log.unshared().map_err(|error| error.to_string());
    let refusal = "the file watermark stands on another mount than its directory";
    assert_eq!(
        (plain, covered),
        (Ok(()), Err(refusal.to_owned())),
        "(the link check ahead of the mount, the link check under a mount of a file with two names)"
    );
    println!("body ran {ID}");
}

#[test]
fn a_marked_stage_beside_a_watermark_under_a_mount_is_kept_for_the_placement_with_no_step() {
    const ID: &str = "state::tests::a_marked_stage_beside_a_watermark_under_a_mount_is_kept_for_the_placement_with_no_step";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Counted::new("mounted-staged");
    let [state, other] = ["state", "other"].map(|name| scratch.path().join(name));
    for path in [&state, &other] {
        State::create(path).unwrap().init().unwrap();
    }
    let marked = include_bytes!("../../kestrike/src/storage/store/fixtures/watermark-v2.marks");
    fs::write(state.join("watermark.tmp"), marked).unwrap();
    if !bound(&other.join(WATERMARK), &state.join(WATERMARK)) {
        return;
    }
    let refused = State::open(&state)
        .map(drop)
        .map_err(|error| error.to_string());
    let kept = format!(
        "kept the staging entry \"watermark.tmp\" in {}: its read failed: the file watermark stands on \
         another mount than its directory",
        state.display()
    );
    assert_eq!(
        refused,
        Err(kept),
        "the open of a state directory whose marked stage stands beside a covered watermark"
    );
    println!("body ran {ID}");
}
