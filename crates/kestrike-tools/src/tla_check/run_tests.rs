use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use super::*;
use crate::paths::tests::{Scratch, names_in, private_dir};
use crate::process::tests::{UNSTARTED, sole_waiter};
use crate::process_support::Pinned;
use crate::tla_check::recorded_support::{case_of, object_of, rows, text_of};

pub(in crate::tla_check) fn directory(path: &Path) {
    private_dir(path).unwrap();
}

pub(in crate::tla_check) fn java(path: &Path, script: &str) -> Environ {
    java_fixture(path, script).unwrap_or_else(|error| panic!("java fixture: {error}"))
}

fn marked_parent(path: &Path) -> File {
    let directory = File::open(path).unwrap();
    directory
        .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
        .unwrap();
    directory
}

const FIXTURE_ROLE: &str = "KESTRIKE_TLC_FIXTURE_ROLE";

fn java_fixture(path: &Path, script: &str) -> io::Result<Environ> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "java fixture directory must be absolute",
        ));
    }
    let path_value = std::env::join_paths([path]).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("java fixture directory must be one PATH entry: {error}"),
        )
    })?;
    crate::stand_in::install(&path.join("java"), script.as_bytes(), 0o700, |_| {})?;
    Ok(vec![("PATH".into(), path_value)])
}

#[test]
fn the_java_fixture_refuses_invalid_path_entries_before_writing() {
    const SCRIPT: &str = "#!/bin/sh\nexit 99\n";
    if crate::restart::started_again(FIXTURE_ROLE).is_some() {
        let cwd = std::env::current_dir().unwrap();
        for (label, path, expected) in [
            (
                "colon in leaf",
                cwd.join("prefix:suffix"),
                "java fixture directory must be one PATH entry:",
            ),
            (
                "colon in ancestor",
                cwd.join("prefix:suffix/bin"),
                "java fixture directory must be one PATH entry:",
            ),
            (
                "relative entry",
                Path::new("relative").into(),
                "java fixture directory must be absolute",
            ),
            (
                "empty entry",
                Path::new("").into(),
                "java fixture directory must be absolute",
            ),
        ] {
            let parent = cwd.join(&path);
            let before = names_in(&parent);
            let marked = marked_parent(&parent);
            let result = java_fixture(&path, SCRIPT);
            assert_eq!(
                marked.metadata().unwrap().modified().unwrap(),
                std::time::UNIX_EPOCH,
                "{label}: fixture wrote before validation"
            );
            assert_eq!(
                names_in(&parent),
                before,
                "{label}: fixture changed the directory"
            );
            let error = result.expect_err(label);
            assert_eq!(
                error.kind(),
                io::ErrorKind::InvalidInput,
                "{label}: {error}"
            );
            assert!(error.to_string().starts_with(expected), "{label}: {error}");
        }
        let bin = cwd.join("isolated");
        directory(&bin);
        java(&bin, SCRIPT);
        assert_eq!(fs::read(bin.join("java")).unwrap(), SCRIPT.as_bytes());
        return;
    }
    let scratch = Scratch::new("tlc-java-path");
    directory(&scratch.0.join("prefix:suffix"));
    directory(&scratch.0.join("prefix:suffix/bin"));
    directory(&scratch.0.join("relative"));
    let mut role = Command::new(std::env::current_exe().unwrap());
    role.env_clear().current_dir(&scratch.0);
    crate::restart::rerun(
        role,
        module_path!(),
        "the_java_fixture_refuses_invalid_path_entries_before_writing",
        FIXTURE_ROLE,
    );
}

#[test]
fn a_bare_java_fixture_role_runs_the_parent_checks() {
    crate::restart::runs_its_own_rows(
        module_path!(),
        "the_java_fixture_refuses_invalid_path_entries_before_writing",
        FIXTURE_ROLE,
        &[],
        1,
    );
}

#[test]
fn java_fixture_refuses_automatic_reaping_before_staging() {
    const ROLE: &str = "KESTRIKE_TLC_FIXTURE_REAP_ROLE";
    if crate::restart::started_again(ROLE).is_some() {
        let cwd = std::env::current_dir().unwrap();
        let marked = marked_parent(&cwd);
        let error = java_fixture(&cwd, "#!/bin/sh\nexit 99\n").unwrap_err();
        assert_eq!(
            marked.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH,
            "automatic reaping: fixture started setup"
        );
        assert_eq!(
            error.to_string(),
            "SIGCHLD is ignored, so the kernel reaps the child"
        );
        return;
    }
    let scratch = Scratch::new("tlc-java-reap");
    let mut role = Command::new("/usr/bin/env");
    role.env_clear()
        .current_dir(&scratch.0)
        .args(["--ignore-signal=CHLD", "--"])
        .arg(std::env::current_exe().unwrap());
    crate::restart::rerun(
        role,
        module_path!(),
        "java_fixture_refuses_automatic_reaping_before_staging",
        ROLE,
    );
}

#[test]
fn java_fixture_replaces_leaves_and_preserves_link_targets() {
    let root = Scratch::new("tlc-java-leaves");
    let first = Scratch::under(&root.0, "bin");
    let second = Scratch::under(&root.0, "bin");
    assert_ne!(first.0, second.0, "each fixture owns a separate child");
    new_file(&first.0.join("java"), b"first").unwrap();
    assert_eq!(
        private_dir(&first.0).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    let placeholder = root.0.join("original");
    fs::hard_link(first.0.join("java"), &placeholder).unwrap();
    fs::set_permissions(&placeholder, fs::Permissions::from_mode(0o600)).unwrap();
    let mode = fs::metadata(&placeholder).unwrap().permissions().mode();
    let symlink = second.0.join("java");
    std::os::unix::fs::symlink(&placeholder, &symlink).unwrap();
    let third = Scratch::under(&root.0, "bin");
    let dangling = third.0.join("java");
    let absent = third.0.join("absent");
    std::os::unix::fs::symlink(&absent, &dangling).unwrap();
    for (label, child) in [
        ("regular leaf", &first.0),
        ("symlink leaf", &second.0),
        ("dangling leaf", &third.0),
    ] {
        assert_eq!(
            fs::metadata(child).unwrap().permissions().mode() & 0o777,
            0o700,
            "{label}: private child"
        );
        let script = "#!/bin/sh\nexit 99\n";
        java_fixture(child, script).expect(label);
        let published = child.join("java");
        let metadata = fs::symlink_metadata(&published).unwrap();
        assert!(metadata.is_file(), "{label}");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::read(published).unwrap(), script.as_bytes());
        assert_eq!(fs::read(&placeholder).unwrap(), b"first");
        assert_eq!(
            fs::metadata(&placeholder).unwrap().permissions().mode(),
            mode,
            "{label}: occupied leaf mode"
        );
        assert_eq!(names_in(child), ["java"], "{label}: staging is cleaned");
    }
    assert_eq!(
        fs::symlink_metadata(absent).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

pub(in crate::tla_check) fn printed_line(line: &str) -> String {
    let Some((name, time)) = line
        .rsplit_once(" (")
        .filter(|(name, _)| name.starts_with("PASS "))
    else {
        return line.to_owned();
    };
    assert_ne!(
        time.trim_end_matches(['\r', '\n']),
        "<seconds>s)",
        "{name}: literal PASS duration placeholder"
    );
    if time
        .strip_suffix("s)\n")
        .and_then(|value| value.split_once('.'))
        .is_some_and(|(whole, fraction)| {
            !whole.is_empty()
                && (1..=2).contains(&fraction.len())
                && whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|byte| byte.is_ascii_digit())
        })
    {
        format!("{name} (<seconds>s)\n")
    } else {
        line.to_owned()
    }
}

pub(in crate::tla_check) fn java_pid(path: &Path) -> Option<libc::pid_t> {
    let bytes = crate::process_support::marker(path).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?.strip_suffix('\n')?;
    let pid = text.parse::<libc::pid_t>().ok()?;
    (pid > 0 && pid.to_string() == text).then_some(pid)
}

/// The supervisor shares the test clock with capture threads that adopt it. The clock returns
/// `origin` until a read observes an open gate or records expiry. Once `seen` is set, a reading is
/// `origin` plus `shift` of its event plus the real time since `seen`.
pub(in crate::tla_check) struct HeldClock {
    gate: Box<dyn Fn() -> bool + Send + Sync>,
    shift: Box<dyn Fn(Observed) -> Duration + Send + Sync>,
    budget: Instant,
    state: Mutex<ClockState>,
}

const GATE_BUDGET: Duration = Duration::from_secs(10);

#[derive(Default)]
struct ClockState {
    origin: Option<Instant>,
    seen: Option<Instant>,
    expired: Option<Instant>,
    readings: Vec<(Observed, Instant)>,
}

impl HeldClock {
    fn read(&self, observed: Observed) -> Instant {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut real = Instant::now();
        let origin = *state.origin.get_or_insert(real);
        if state.seen.is_none() && state.expired.is_none() {
            let open = real < self.budget && (self.gate)();
            real = Instant::now();
            if real >= self.budget {
                state.expired = Some(real);
            } else if open {
                state.seen = Some(real);
            }
        }
        let reading = match (state.seen, state.expired) {
            (Some(seen), _) => origin + (self.shift)(observed) + (real - seen),
            (None, Some(expired)) => origin + (real - expired),
            (None, None) => origin,
        };
        state.readings.push((observed, reading));
        reading
    }
}

fn unshifted(_: Observed) -> Duration {
    Duration::ZERO
}

#[test]
fn the_held_clock_takes_no_gate_behind_its_budget() {
    let clock = HeldClock {
        gate: Box::new(|| true),
        shift: Box::new(unshifted),
        budget: Instant::now(),
        state: Mutex::default(),
    };
    clock.read(Observed::Start);
    let state = clock.state.lock().unwrap();
    assert!(state.seen.is_none(), "the gate opened behind the budget");
    assert!(state.expired.is_some());
    let budget = Instant::now() + Duration::from_millis(50);
    let late = HeldClock {
        gate: Box::new(move || {
            let left = budget.saturating_duration_since(Instant::now());
            thread::sleep(left + Duration::from_millis(1));
            true
        }),
        shift: Box::new(unshifted),
        budget,
        state: Mutex::default(),
    };
    late.read(Observed::Start);
    let state = late.state.lock().unwrap();
    assert!(state.seen.is_none(), "a gate that answers past the budget");
    assert!(state.expired.is_some_and(|expired| expired >= budget));
}

thread_local! {
    static HELD: std::cell::RefCell<Option<Arc<HeldClock>>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn held_clock(observed: Observed) -> Option<Instant> {
    let held = shared_clock()?;
    Some(held.read(observed))
}

pub(super) fn shared_clock() -> Option<Arc<HeldClock>> {
    HELD.with(|slot| slot.borrow().clone())
}

pub(super) fn adopt_clock(clock: Option<Arc<HeldClock>>) {
    HELD.with(|slot| *slot.borrow_mut() = clock);
}

pub(in crate::tla_check) struct Hold(Arc<HeldClock>);

pub(in crate::tla_check) fn hold_clock(
    gate: impl Fn() -> bool + Send + Sync + 'static,
    shift: impl Fn(Observed) -> Duration + Send + Sync + 'static,
) -> Hold {
    hold_clock_for(GATE_BUDGET, gate, shift)
}

/// [`hold_clock`] with `budget` in the place of [`GATE_BUDGET`].
fn hold_clock_for(
    budget: Duration,
    gate: impl Fn() -> bool + Send + Sync + 'static,
    shift: impl Fn(Observed) -> Duration + Send + Sync + 'static,
) -> Hold {
    let clock = Arc::new(HeldClock {
        gate: Box::new(gate),
        shift: Box::new(shift),
        budget: Instant::now() + budget,
        state: Mutex::default(),
    });
    adopt_clock(Some(Arc::clone(&clock)));
    Hold(clock)
}

impl Hold {
    fn state(&self) -> std::sync::MutexGuard<'_, ClockState> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(in crate::tla_check) fn seen(&self) -> Option<Instant> {
        self.state().seen
    }

    /// Returns the offsets from `origin` for readings tagged with `observed`, in read order.
    pub(in crate::tla_check) fn readings(&self, observed: Observed) -> Vec<Duration> {
        let state = self.state();
        let origin = state.origin;
        state
            .readings
            .iter()
            .filter(|&&(of, _)| of == observed)
            .map(|&(_, reading)| reading - origin.expect("a reading sets the origin"))
            .collect()
    }

    pub(in crate::tla_check) fn ended_at(&self, limit: Duration) {
        assert!(self.seen().is_some(), "the supervisor reaped Java");
        let ends = self.readings(Observed::EndOfFile);
        assert!(ends.is_empty(), "no end of file is read: {ends:?}");
        let exit = self.readings(Observed::Exit);
        assert!(
            matches!(exit[..], [at] if limit / 2 <= at && at < limit),
            "one exit is read, short of the limit: {exit:?}"
        );
        let left = self.readings(Observed::Deadline);
        assert_eq!(
            left.iter().filter(|&&at| at >= limit).count(),
            1,
            "the first reading at the limit ends the run: {left:?}"
        );
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        adopt_clock(None);
    }
}

pub(in crate::tla_check) fn reaped(stamp: PathBuf) -> impl Fn() -> bool + Send + Sync + 'static {
    move || {
        java_pid(&stamp)
            .is_some_and(|pid| matches!(crate::process_support::Stat::read(pid), Ok(None)))
    }
}

pub(in crate::tla_check) fn holder_end(path: &Path) -> File {
    crate::red_green::evidence::tests::mkfifo(path);
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .unwrap()
}

/// For the read end of a FIFO opened without blocking, Linux sets `POLLHUP` only after a writer
/// has opened the FIFO and the last writer has closed it.
fn hung_up(end: &File) -> bool {
    let mut polled = libc::pollfd {
        fd: end.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    let found = unsafe { libc::poll(&mut polled, 1, 0) };
    found == 1 && polled.revents & libc::POLLHUP != 0
}

/// `end` is the read end that [`holder_end`] returned for the holder's FIFO.
///
/// # Panics
///
/// `end_holder` panics if the stamp holds no process id, or if the process cannot be pinned by
/// the case's token and `end` shows no hang-up. It also panics if, five seconds after the
/// SIGKILL, the pinned process has not ended or `end` shows no hang-up.
pub(in crate::tla_check) fn end_holder(stamp: &Path, token: &Path, end: &File) {
    let pid = java_pid(stamp).expect("the holder records its PID");
    let pinned = match Pinned::carrying(pid, "PATH", token.as_os_str()) {
        Ok(pinned) => pinned,
        Err(error) => {
            assert!(
                hung_up(end),
                "the holder's descriptor stands open and {pid} carries no token of the case: {error}"
            );
            return;
        }
    };
    assert!(
        pinned.signal(libc::SIGKILL).is_ok(),
        "the holder {pid} takes SIGKILL"
    );
    let until = Instant::now() + Duration::from_secs(5);
    while !(pinned.ended() && hung_up(end)) {
        assert!(
            Instant::now() < until,
            "the holder {pid} ends and closes its descriptor"
        );
        thread::sleep(Duration::from_millis(10));
    }
    pinned.released();
}

/// The foreign arm's `sleep` carries another `PATH`, and the unnamed arm's stamp names a reaped
/// child while its `sleep` runs. `end_holder` refuses both and leaves the `sleep` running. The
/// owned arm's `sleep` carries the case's token and stays unreaped until the case waits, so
/// `end_holder` returns once `Pinned::ended` reports the holder's exit and the FIFO's read end
/// reports `POLLHUP`.
#[test]
fn the_holder_fixture_ends_only_a_process_that_carries_the_case_token() {
    use std::os::unix::process::ExitStatusExt;

    let scratch = Scratch::new("tlc-holder-token");
    let token = scratch.0.join("token");
    for (arm, carried) in [
        ("foreign", scratch.0.join("other")),
        ("owned", token.clone()),
        ("unnamed", token.clone()),
    ] {
        sole_waiter();
        let fifo = scratch.0.join(format!("{arm}.end"));
        let end = holder_end(&fifo);
        let holder = Command::new("/usr/bin/env")
            .args(["--default-signal=TERM", "--", "/usr/bin/sleep", "30"])
            .env_clear()
            .env("PATH", &carried)
            .stdin(Stdio::null())
            .stdout(OpenOptions::new().write(true).open(&fifo).unwrap())
            .spawn()
            .unwrap();
        let mut holder = Started::of(holder);
        let id = holder.held().id();
        let named = if arm == "unnamed" {
            let mut gone = Command::new("/usr/bin/true").spawn().unwrap();
            assert!(gone.wait().unwrap().success());
            gone.id()
        } else {
            id
        };
        let stamp = scratch.0.join(format!("{arm}.pid"));
        new_file(&stamp, format!("{named}\n").as_bytes()).unwrap();
        let began = Instant::now();
        let ended = std::panic::catch_unwind(|| end_holder(&stamp, &token, &end));
        assert!(began.elapsed() < Duration::from_secs(4), "{arm}");
        assert_eq!(ended.is_ok(), arm == "owned", "{arm}");
        let taken = if arm == "owned" {
            libc::SIGKILL
        } else {
            let pin = Pinned::unreaped(id);
            let sent = pin.signal(libc::SIGTERM);
            pin.released();
            assert!(
                matches!(sent, Ok(true)),
                "the {arm} holder stands: {sent:?}"
            );
            libc::SIGTERM
        };
        let child = holder.child.as_mut().expect("the fixture holds its child");
        let status = process::exited_within(child, REAP, None).unwrap();
        let status = status.unwrap_or_else(|| panic!("{arm}: the holder outlives its signal"));
        drop(holder.kept());
        assert_eq!(status.signal(), Some(taken), "{arm}");
    }
}

pub(in crate::tla_check) fn plant_sources(root: &Path, files: &Object) {
    assert!(files.iter().all(|(name, _)| {
        name.to_str()
            .is_some_and(|name| crate::paths::single(OsStr::new(name)))
    }));
    for (file, data) in files.iter() {
        new_file(&root.join(file.to_str().unwrap()), text_of(data).as_bytes()).unwrap();
    }
}

fn failure(error: &RunFailure, output: &Path) -> Object {
    let sentence = error
        .to_string()
        .replace(output.to_str().unwrap(), "<output>");
    let sentence = match sentence.split_once("tlc.log is not UTF-8 (") {
        Some((before, behind)) => {
            let (_, rest) = behind.split_once("); see").unwrap();
            format!("{before}tlc.log is not UTF-8 (<decoder>); see{rest}")
        }
        None => sentence,
    };
    let mut result = Object::new();
    result.insert("class", string(error.class()));
    result.insert("sentence", string(sentence));
    result
}

#[test]
fn each_recorded_run_matches_its_result_progress_and_retained_files() {
    let recording = rows("run_recorded.json", include_str!("run_recorded.json"));
    assert_eq!(recording.len(), 8);
    for row in recording {
        assert_eq!(row.function, "run_case");
        let [Value::Null, fields, script, Value::Integer(workers), files] = &row.arguments[..]
        else {
            panic!("a case run holds a made case, stand-in, workers and source files");
        };
        let scratch = Scratch::new("tlc-run");
        let output = scratch.0.join("output");
        directory(&output);
        let source = scratch.0.join("source");
        directory(&source);
        plant_sources(&source, object_of(files));
        let case = case_of(object_of(fields));
        let mut out = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("recording.jar"),
            workers,
            &java(&scratch.0, text_of(script)),
            &mut out,
        );
        let result = match result {
            Ok(mut result) => {
                result.insert("seconds", Value::Null);
                result
            }
            Err(error) => failure(&error, &output),
        };
        let kept = fs::read_dir(output.join(&case.name))
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let file = entry.file_name().into_string().unwrap();
                let bytes = fs::read(entry.path()).unwrap();
                let text = if file.ends_with(".tla") {
                    python::hexdigest(&bytes)
                } else {
                    python::hex(&bytes)
                };
                (file, text)
            })
            .collect::<BTreeMap<_, _>>();
        let mut files = Object::new();
        for (file, text) in kept {
            files.insert(file, string(text));
        }
        let mut found = Object::new();
        found.insert("result", Value::Object(result));
        found.insert(
            "stdout",
            string(
                String::from_utf8(out)
                    .unwrap()
                    .split_inclusive('\n')
                    .map(printed_line)
                    .collect::<String>(),
            ),
        );
        found.insert("files", Value::Object(files));
        assert_eq!(
            Ok(Value::Object(found)),
            row.result,
            "{}: {script:?}",
            case.name
        );
    }
}

#[test]
fn named_violation_runs_match_the_recorded_progress_and_logs() {
    let trace = "Error: The behavior up to this point is:\nState 1: <Initial predicate>\n";
    let lose = "State 2: <Lose(2) line 1, col 1 to line 1, col 2 of module Device>";
    let decide = "State 3: <Decide(2) line 1, col 1 to line 1, col 2 of module Device>\n";
    const LIFECYCLE: &str = concat!(
        "---- MODULE Lifecycle ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\n",
        "OData == x' = 1\nNext == OData\nPublishedComplete == x \\in {0, 1}\n",
        "Spec == Init /\\ [][Next]_vars\n====\n"
    );
    const EDITED_LIFECYCLE: &str = concat!(
        "---- MODULE Lifecycle ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\n",
        "OData == x' = 2\nNext == OData\nPublishedComplete == x \\in {0, 1}\n",
        "Spec == Init /\\ [][Next]_vars\n====\n"
    );
    const LIFECYCLE_FILES: &[(&str, &str)] = &[
        ("Lifecycle.tla", LIFECYCLE),
        (
            "LifecycleMC.tla",
            "---- MODULE LifecycleMC ----\nEXTENDS Lifecycle\n====\n",
        ),
        ("Trace.cfg", "SPECIFICATION Spec\n"),
    ];
    #[derive(Clone, Copy)]
    struct ExpectedEdit {
        file: &'static str,
        bytes: &'static str,
        sha256: &'static str,
    }
    const EDIT: ExpectedEdit = ExpectedEdit {
        file: "Lifecycle.tla",
        bytes: EDITED_LIFECYCLE,
        sha256: "8e8d162340f4a67a4489294ee5b27b4e86ac51aadc97546e211aefb29129b804",
    };
    enum Ending<'a> {
        Pass(&'a str),
        WrongEnd(&'a str),
        MissingEdit,
    }
    const EDIT_MISMATCH: &str = "Java fixture read a model without the expected edit";
    struct Row<'a> {
        label: &'static str,
        case: Case,
        files: &'static [(&'static str, &'static str)],
        edit: Option<ExpectedEdit>,
        status: u64,
        steps: &'a str,
        progress: &'a str,
        result: Ending<'a>,
    }
    let mut lifecycle = Case::new(
        "duplicate-credit",
        "Trace.cfg",
        "LifecycleMC",
        "Lifecycle.tla",
        &["OData"],
    );
    lifecycle.expected = "Error: Invariant PublishedComplete is violated.".into();
    lifecycle.mutation = Some(("x' = 1".into(), "x' = 2".into()));
    let mut device = Case::new(
        "DevNoRaceLoss",
        "Trace.cfg",
        "DeviceMC",
        "DeviceMC.tla",
        &[],
    );
    device.expected = "Error: Action property DevNoRaceLoss is violated.".into();
    device.ends = vec!["Lose".into()];
    for Row {
        label,
        case,
        files,
        edit,
        status,
        steps,
        progress,
        result: expected,
    } in [
        Row {
            label: "mutated invariant",
            case: lifecycle.clone(),
            files: LIFECYCLE_FILES,
            edit: Some(EDIT),
            status: 12,
            steps: "State 2: <OData line 1, col 1 to line 1, col 2 of module Lifecycle>\n",
            progress: "RUN  duplicate-credit\nPASS duplicate-credit (<seconds>s)\n",
            result: Ending::Pass(
                "fc6ebdbe28f903945dc85e2060eb5652caad0b3f52fb165eb6f5c9f5278f89e0",
            ),
        },
        Row {
            label: "no edit at Java start",
            case: Case {
                mutation: None,
                ..lifecycle
            },
            files: LIFECYCLE_FILES,
            edit: Some(EDIT),
            status: 12,
            steps: "State 2: <OData line 1, col 1 to line 1, col 2 of module Lifecycle>\n",
            progress: "",
            result: Ending::MissingEdit,
        },
        Row {
            label: "finite action-property violation",
            case: device.clone(),
            files: &[
                (
                    "DeviceMC.tla",
                    "---- MODULE DeviceMC ----\nSpec == TRUE\n====\n",
                ),
                ("Trace.cfg", "SPECIFICATION Spec\n"),
            ],
            edit: None,
            status: 13,
            steps: &format!("{lose}\r\n"),
            progress: "RUN  DevNoRaceLoss\nPASS DevNoRaceLoss (<seconds>s)\n",
            result: Ending::Pass(
                "830bee7c92f42acc4c1a8d40e346dee9ee050c1f2b4e3146ee5996a7f91ba1e6",
            ),
        },
        Row {
            label: "action-property violation ending in the wrong step",
            case: device,
            files: &[
                (
                    "DeviceMC.tla",
                    "---- MODULE DeviceMC ----\nSpec == 1 = 1\n====\n",
                ),
                ("Trace.cfg", "SPECIFICATION Spec\n"),
            ],
            edit: None,
            status: 13,
            steps: &format!("{lose}\n{decide}"),
            progress: "RUN  DevNoRaceLoss\n",
            result: Ending::WrongEnd(
                "DevNoRaceLoss: the counterexample does not end with a step of ['Lose']",
            ),
        },
    ] {
        use std::os::unix::ffi::OsStrExt;

        let scratch = Scratch::new("tlc-run-named-trace");
        let fixture = scratch.0.join(OsStr::from_bytes(b"fixture-\xff"));
        directory(&fixture);
        let source = fixture.join("source");
        let output = fixture.join("output");
        directory(&source);
        directory(&output);
        let (name, root, property) = (&case.name, &case.module, &case.expected);
        for (file, data) in files {
            new_file(&source.join(file), data.as_bytes()).unwrap();
        }
        let log = format!("{property}\n{trace}{steps}");
        let compare = edit.map_or_else(String::new, |edit| {
            new_file(&fixture.join("expected-edit"), edit.bytes.as_bytes()).unwrap();
            format!("if ! /usr/bin/cmp -s '{}' ../../expected-edit; then printf '%s\\n' '{EDIT_MISMATCH}'; exit 97; fi\n", edit.file)
        });
        let program = format!(
            "#!/bin/sh\n{compare}case $5 in\n  tla2sany.SANY) printf 'SANY args: %s\\n' \"$*\"; printf 'Semantic processing of module {root}\\r\\n' ;;\n  tlc2.TLC) printf '%s' '{log}'; exit {status} ;;\n  *) exit 99 ;;\nesac\n"
        );
        let mut out = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("recording.jar"),
            &Integer::from(1_u64),
            &java(&fixture, &program),
            &mut out,
        );
        let retained = output.join(name);
        let tlc_path = retained.join("tlc.log");
        let missing_edit = matches!(expected, Ending::MissingEdit);
        match expected {
            Ending::Pass(tlc_log_sha256) => {
                let record = result.unwrap_or_else(|error| {
                    let sany = fs::read_to_string(retained.join("sany.log"));
                    panic!("{label}: unexpected refusal: {error}; SANY: {sany:?}")
                });
                assert_eq!(record.get("case"), Some(&string(name.as_str())));
                assert_eq!(record.get("expected"), Some(&string(property.as_str())));
                assert_eq!(
                    record.get("returncode"),
                    Some(&Value::Integer(Integer::from(status)))
                );
                let logs = object_of(record.get("logs").unwrap());
                assert_eq!(
                    logs.get("tlc.log"),
                    Some(&string(tlc_log_sha256)),
                    "{label}: recorded TLC digest"
                );
                if let Some(edit) = edit {
                    let inputs = object_of(record.get("inputs").unwrap());
                    assert_eq!(
                        inputs.get(edit.file),
                        Some(&string(edit.sha256)),
                        "{label}: recorded mutation digest"
                    );
                }
            }
            Ending::WrongEnd(reason) => {
                let Err(RunFailure::Runtime(sentence)) = result else {
                    panic!("{label}: expected a runtime refusal, got {result:?}");
                };
                let root = scratch
                    .0
                    .to_str()
                    .expect("the scratch directory's path is UTF-8");
                assert_eq!(
                    sentence,
                    format!(r"{reason}; see {root}/fixture-\udcff/output/{name}/tlc.log"),
                    "{label}: native byte escape in the retained log path"
                );
            }
            Ending::MissingEdit => {
                assert!(
                    matches!(result, Err(RunFailure::Runtime(ref text)) if text.starts_with("duplicate-credit: SANY failed; see ")),
                    "{label}: {result:?}"
                );
            }
        }
        for &(file, original) in files.iter().filter(|(file, _)| file.ends_with(".tla")) {
            let wanted = edit
                .filter(|edit| edit.file == file && !missing_edit)
                .map_or(original, |edit| edit.bytes);
            for (directory, bytes) in [(&source, original), (&retained, wanted)] {
                let found = fs::read_to_string(directory.join(file)).unwrap_or_else(|error| {
                    panic!("{label}: {file} in {}: {error}", directory.display())
                });
                assert_eq!(found, bytes, "{label}: {file} in {}", directory.display());
            }
        }
        let sany = if missing_edit {
            assert_eq!(
                fs::symlink_metadata(&tlc_path).unwrap_err().kind(),
                io::ErrorKind::NotFound,
                "{label}: TLC did not start"
            );
            format!("{EDIT_MISMATCH}\n")
        } else {
            assert_eq!(
                fs::read(&tlc_path).unwrap(),
                log.as_bytes(),
                "{label}: retained TLC log"
            );
            format!(
                "SANY args: -Xmx4g -XX:+UseParallelGC -cp recording.jar tla2sany.SANY {root}.tla\nSemantic processing of module {root}\n"
            )
        };
        assert_eq!(
            fs::read(retained.join("sany.log")).unwrap(),
            sany.as_bytes(),
            "{label}: retained SANY log"
        );
        let out: String = std::str::from_utf8(&out)
            .unwrap()
            .split_inclusive('\n')
            .map(printed_line)
            .collect();
        assert_eq!(out, progress, "{label}: progress");
    }
}

#[test]
fn a_violation_trace_must_take_the_mutated_action_and_end_as_declared() {
    for (mode, actions, status, trailer, bad_byte, refusal) in [
        ("both", &["Act"][..], 12_u64, "", false, None),
        (
            "both",
            &["Other"],
            12,
            "",
            false,
            Some("the counterexample takes no step of ['Act']"),
        ),
        (
            "both",
            &["Act", "Other"],
            12,
            "",
            false,
            Some("the counterexample does not end with a step of ['Act']"),
        ),
        (
            "both",
            &["Act"],
            1,
            "",
            false,
            Some("unexpected TLC outcome or exit 1"),
        ),
        (
            "both",
            &["Act"],
            12,
            "Error: a second outcome\n",
            false,
            Some("unexpected TLC outcome or exit 12"),
        ),
        ("both", &["Act"], 12, "", true, Some("tlc.log is not UTF-8")),
        (
            "mutation",
            &["Other", "Later", "Other"],
            12,
            "",
            false,
            None,
        ),
        (
            "wrong-property",
            &["Act"],
            12,
            "",
            false,
            Some("unexpected TLC outcome or exit 12"),
        ),
        (
            "mutation",
            &["Other"],
            12,
            "",
            false,
            Some("the counterexample takes no step of ['Act', 'Later']"),
        ),
        ("ends", &["Other", "Act"], 13, "", false, None),
        (
            "ends",
            &["Act", "Other"],
            13,
            "",
            false,
            Some("the counterexample does not end with a step of ['Act']"),
        ),
        (
            "temporal",
            &["Act"],
            13,
            "Back to state 1: <Act line 1, col 1 to line 1, col 2 of module Small>\n",
            false,
            None,
        ),
        (
            "temporal",
            &["Act"],
            13,
            "",
            false,
            Some("the temporal counterexample holds no back-to-state line"),
        ),
        (
            "temporal",
            &["Act"],
            13,
            "Back to state 3: <Act line 1, col 1 to line 1, col 2 of module Small>\n",
            false,
            Some("the temporal counterexample holds no back-to-state line"),
        ),
        ("other-model", &["Act"], 13, "", false, None),
    ] {
        let scratch = Scratch::new("tlc-run-trace");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(
            &source.join("Small.cfg"),
            b"SPECIFICATION Spec\nINVARIANT Safe\n",
        )
        .unwrap();
        let model = "---- MODULE Small ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\nAct == x' = 1\nNext == Act\nSpec == Init /\\ [][Next]_vars\nSafe == x <= 1\n====\n";
        let model = if mode == "mutation" {
            model.replace("Next == Act", "Later == Act\nNext == Act \\/ Later")
        } else {
            model.to_owned()
        };
        new_file(&source.join("Small.tla"), model.as_bytes()).unwrap();
        let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
        let temporal = matches!(mode, "temporal" | "other-model");
        case.expected = match mode {
            "ends" => "Error: Action property Safe is violated.".into(),
            _ if temporal => "Error: Temporal property Live was violated.".into(),
            _ => super::super::violation("Safe"),
        };
        if mode == "temporal" {
            case.target = "LossFence.tla".into();
        }
        if mode != "ends" && !temporal {
            case.mutation = Some(("x' = 1".into(), "x' = 2".into()));
        }
        if mode != "mutation" && !temporal {
            case.ends = vec!["Act".into()];
        }
        let terminal = if mode == "wrong-property" {
            "Error: Invariant Different is violated."
        } else {
            &case.expected
        };
        let mut log = format!(
            "{terminal}\nError: The behavior up to this point is:\nState 1: <Initial predicate>\n"
        );
        for (at, action) in actions.iter().enumerate() {
            use std::fmt::Write;
            writeln!(
                log,
                "State {}: <{action} line 1, col 1 to line 1, col 2 of module Small>",
                at + 2
            )
            .unwrap();
        }
        log.push_str(trailer);
        let extra = if bad_byte { "printf '\\377'" } else { ":" };
        let program = format!(
            "#!/bin/sh\ncase $5 in\n  tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small' ;;\n  tlc2.TLC) /usr/bin/cat <<'LOG'\n{log}LOG\n  {extra}; exit {status} ;;\nesac\n"
        );
        let mut progress = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &program),
            &mut progress,
        );
        let retained = output.join("made/tlc.log");
        let mut expected_bytes = log.into_bytes();
        let reason = refusal.map(|reason| {
            if bad_byte {
                let at = expected_bytes.len();
                expected_bytes.push(0xff);
                format!("{reason} (invalid utf-8 sequence of 1 bytes from index {at})")
            } else {
                reason.to_owned()
            }
        });
        assert_eq!(fs::read(&retained).unwrap(), expected_bytes);
        if let Some(reason) = reason {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("made: {reason}; see {}", retained.display())
            );
            assert_eq!(progress, b"RUN  made\n");
        } else {
            let record = result.unwrap();
            assert_eq!(
                record.get("returncode"),
                Some(&Value::Integer(Integer::from(status)))
            );
            assert_eq!(
                record.get("expected"),
                Some(&string(case.expected.as_str()))
            );
            if case.mutation.is_some() {
                let expected = model.replace("x' = 1", "x' = 2");
                assert_eq!(
                    fs::read(output.join("made/Small.tla")).unwrap(),
                    expected.as_bytes()
                );
                let inputs = object_of(record.get("inputs").unwrap());
                assert_eq!(
                    inputs.get("Small.tla"),
                    Some(&string(python::hexdigest(expected.as_bytes())))
                );
            }
            assert!(
                std::str::from_utf8(&progress)
                    .unwrap()
                    .starts_with("RUN  made\nPASS made")
            );
        }
    }
}

#[test]
fn an_invalid_kill_outcome_or_empty_action_set_stops_before_java() {
    let model = "---- MODULE Small ----\nVARIABLE x\nvars == <<x>>\nInit == x = 0\nAct == x' = 1\nIdle == x = x\nNext == Act\nSpec == Init /\\ [][Next]_vars\nSafe == x <= 1\n====\n";
    let bad = "Error: Invariant Safe is violated by the initial state:";
    for (expected, next, refusal) in [
        (
            bad.to_owned(),
            "Act",
            Some(format!(
                "made: the kill rules read no violated property in the outcome '{bad}'"
            )),
        ),
        (
            super::super::violation("Safe"),
            "Idle",
            Some("made: no action of Next reaches the definition the mutation edits".to_owned()),
        ),
        (super::super::violation("Safe"), "Act", None),
    ] {
        let scratch = Scratch::new("tlc-kill-input");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(
            &source.join("Small.cfg"),
            b"SPECIFICATION Spec\nINVARIANT Safe\n",
        )
        .unwrap();
        new_file(
            &source.join("Small.tla"),
            model
                .replace("Next == Act", &format!("Next == {next}"))
                .as_bytes(),
        )
        .unwrap();
        let mut case = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
        case.expected = expected;
        case.mutation = Some(("x' = 1".into(), "x' = 2".into()));
        let mut progress = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, "#!/bin/sh\n: > java-started\nexit 9\n"),
            &mut progress,
        );
        let made = output.join("made");
        if let Some(reason) = refusal {
            assert_eq!(result.unwrap_err().to_string(), reason);
            assert!(!made.join("model.cfg").exists());
            assert!(!made.join("java-started").exists());
        } else {
            assert!(result.unwrap_err().to_string().contains("SANY"));
            assert!(made.join("model.cfg").is_file());
            assert!(made.join("java-started").is_file());
        }
    }
}

/// The wait for a stalled stand-in's mark. The mark follows the stand-in's install, whose writer
/// starts through `fork`, and the steps ahead of the stalled one. Beside other cases such a start
/// can take minutes: the `fork` copies the page tables of a test process grown to many gigabytes,
/// and a child that another thread forked meanwhile can hold its return. The wait runs far past
/// both.
const STARTED: Duration = Duration::from_secs(600);

/// The held clock returns its first reading until a read observes the stalled stand-in's `java.pid`
/// or records expiry, [`STARTED`] behind the hold's making. If the read observes `java.pid` before
/// expiry, the stalled step's 500 ms timeout runs from that observation. The stand-in sleeps an
/// hour, so that no start beside other cases outlasts it, and the case requires the run to return
/// within four seconds of that observation: the stalled step's start stands ahead of the
/// observation, and the run starts nothing behind it. The four seconds hold that 500 ms timeout,
/// the stop and, for `tla2sany.SANY` alone, the end of the capture's thread.
/// `a_java_deadline_retains_what_it_reached` returns the longest time, over the stalled steps,
/// from the hold's making to the read that observed the stamp.
fn a_java_deadline_retains_what_it_reached() -> Duration {
    let mut longest = Duration::ZERO;
    for stalled in [None, Some("tla2sany.SANY"), Some("tlc2.TLC")] {
        let scratch = Scratch::new("tlc-deadline");
        let (source, output) = made_source(&scratch.0);
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let program = format!(
            "#!/bin/sh\nif [ \"$5\" = '{}' ]; then printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 3600; fi\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            stalled.unwrap_or("control"),
            super::super::COMPLETED
        );
        let short = Duration::from_millis(500);
        let limits = Limits {
            sany: if stalled == Some("tla2sany.SANY") {
                short
            } else {
                LIMITS.sany
            },
            tlc: if stalled == Some("tlc2.TLC") {
                short
            } else {
                LIMITS.tlc
            },
            ..LIMITS
        };
        let mut out = Vec::new();
        let case_dir = output.join("bounded");
        let stamp = case_dir.join("java.pid");
        let made = Instant::now();
        let hold =
            stalled.map(|_| hold_clock_for(STARTED, move || java_pid(&stamp).is_some(), unshifted));
        let result = run_with(
            &case,
            Paths {
                source: &source,
                output: &output,
                jar: Path::new("made.jar"),
            },
            &Integer::from(1_u64),
            &java(&scratch.0, &program),
            &mut out,
            limits,
            None,
        );
        let seen = hold.as_ref().and_then(Hold::seen);
        drop(hold);
        assert!(case_dir.join("model.cfg").is_file());
        match stalled {
            None => {
                result.unwrap();
                assert!(case_dir.join("tlc.log").is_file());
            }
            Some(name) => {
                let seen = seen.expect("the clock saw the stand-in's PID stamp");
                longest = longest.max(seen.duration_since(made));
                assert!(seen.elapsed() < Duration::from_secs(4));
                assert!(
                    matches!(result, Err(RunFailure::Expired(ref text)) if text.contains(name)),
                    "{result:?}"
                );
                let pid = java_pid(&case_dir.join("java.pid"))
                    .expect("the Java stand-in records its PID");
                assert!(
                    matches!(fs::metadata(format!("/proc/{pid}")), Err(error) if error.kind() == io::ErrorKind::NotFound)
                );
                let reached_tlc = name == "tlc2.TLC";
                let expected = format!(
                    "bounded: {name} did not end within 0.5 seconds{}",
                    if reached_tlc {
                        format!("; see {}", case_dir.join("tlc.log").display())
                    } else {
                        String::new()
                    }
                );
                assert_eq!(result.unwrap_err().to_string(), expected);
                assert_eq!(case_dir.join("sany.log").is_file(), reached_tlc);
                assert_eq!(case_dir.join("tlc.log").is_file(), reached_tlc);
                assert_eq!(
                    out,
                    if reached_tlc {
                        b"RUN  bounded\n".as_slice()
                    } else {
                        b""
                    }
                );
            }
        }
    }
    longest
}

#[test]
fn a_java_deadline_retains_only_the_files_reached_before_it() {
    a_java_deadline_retains_what_it_reached();
}

/// A read of the held clock observes a stalled stand-in's `java.pid` within [`GATE_BUDGET`] of the
/// hold's making, in a process that runs this case alone on one thread: no other thread forks
/// there, so the span is the run's own road to the stand-in's launch and the launches ahead of
/// it. The hold's own budget stays [`STARTED`] and every result is held as in the case above.
/// The act waits for nothing ahead of the stamp by its design, so the twin of
/// `alone_beside_a_twin` waits for nothing.
#[test]
fn a_stalled_stand_in_s_stamp_stands_within_the_gate_budget_in_a_process_of_its_own() {
    const NAME: &str =
        "a_stalled_stand_in_s_stamp_stands_within_the_gate_budget_in_a_process_of_its_own";
    let roles = ["KESTRIKE_TLC_STAMP_ACT", "KESTRIKE_TLC_STAMP_TWIN"];
    let twinned = crate::restart::alone_beside_a_twin(
        module_path!(),
        NAME,
        roles,
        Duration::ZERO,
        GATE_BUDGET,
    );
    if !twinned {
        return;
    }
    crate::restart::in_time(a_java_deadline_retains_what_it_reached(), GATE_BUDGET);
}

/// The bound on the run's return behind the record of a stalled step's signal. The record can stand
/// ahead of the return of that step's start, which beside other cases can take minutes where it
/// goes through `fork`, so the bound outlasts such a start; a run that waits the stand-in out
/// returns no sooner than the rest of its hour.
const RETURNED: Duration = Duration::from_secs(600);

/// A stalled step's signal is recorded once its stand-in's `java.pid` stands, or [`STARTED`] behind
/// the case's start; the case requires the mark ahead of the record, so the signal finds the
/// stand-in running. The stand-in sleeps an hour, and the case requires the run to return within
/// [`RETURNED`] of the record, counted from an instant ahead of the record to the run's return.
/// Each step's limit is that hour as well: a run that ends a stalled
/// step only at its limit returns an hour behind that step's start, past [`RETURNED`] of a record
/// that stands at most [`STARTED`] behind the case's start. Under the ordinary limit of
/// `tla2sany.SANY`, which equals [`RETURNED`], such a run could return inside the bound.
/// `a_recorded_signal_ends_a_run` returns two times, each the longest over the three rows: from a
/// row's start to the record of its signal, and from a row's start to the run's return.
fn a_recorded_signal_ends_a_run() -> [Duration; 2] {
    let hour = Duration::from_secs(3600);
    let limits = Limits {
        sany: hour,
        tlc: hour,
        ..LIMITS
    };
    let mut longest = [Duration::ZERO; 2];
    for stalled in [None, Some("tla2sany.SANY"), Some("tlc2.TLC")] {
        let scratch = Scratch::new("tlc-interrupt");
        let (source, output) = made_source(&scratch.0);
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let program = format!(
            "#!/bin/sh\nif [ \"$5\" = '{}' ]; then printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 3600; fi\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            stalled.unwrap_or("control"),
            super::super::COMPLETED
        );
        let case_dir = output.join("bounded");
        let marker = case_dir.join("java.pid");
        let interrupt = process::Interrupt::new();
        let signal = if stalled.is_some() {
            libc::SIGTERM
        } else {
            interrupt.record(libc::SIGINT);
            libc::SIGINT
        };
        let mut out = Vec::new();
        let began = Instant::now();
        let (result, returned, recorded) = thread::scope(|scope| {
            let recording = stalled.map(|_| {
                scope.spawn(|| {
                    let marked = loop {
                        if java_pid(&marker).is_some() {
                            break true;
                        }
                        if began.elapsed() >= STARTED {
                            break false;
                        }
                        thread::sleep(Duration::from_millis(5));
                    };
                    let recorded = Instant::now();
                    interrupt.record(signal);
                    (marked, recorded)
                })
            });
            let result = run_with(
                &case,
                Paths {
                    source: &source,
                    output: &output,
                    jar: Path::new("made.jar"),
                },
                &Integer::from(1_u64),
                &java(&scratch.0, &program),
                &mut out,
                limits,
                Some(&interrupt),
            );
            let returned = Instant::now();
            // With no stalled step the signal stands ahead of the run, and no mark is owed.
            let recorded = recording.map_or((true, began), |recording| recording.join().unwrap());
            (result, returned, recorded)
        });
        let (marked, recorded) = recorded;
        assert!(
            marked,
            "the signal was recorded ahead of the stand-in's mark"
        );
        // A return ahead of the record is no answer to the signal and fails the bound as well.
        let span = returned.checked_duration_since(recorded);
        assert!(
            span.is_some_and(|span| span < RETURNED),
            "the run returned {span:?} behind the record"
        );
        let spans = [recorded, returned].map(|at| at.duration_since(began));
        longest = [longest[0].max(spans[0]), longest[1].max(spans[1])];
        assert!(
            matches!(result, Err(RunFailure::Interrupted(found)) if found == signal),
            "{result:?}"
        );
        let reached_tlc = stalled == Some("tlc2.TLC");
        assert_eq!(case_dir.join("model.cfg").is_file(), stalled.is_some());
        assert_eq!(case_dir.join("sany.log").is_file(), reached_tlc);
        assert_eq!(case_dir.join("tlc.log").is_file(), reached_tlc);
        assert_eq!(
            out,
            if reached_tlc {
                b"RUN  bounded\n".as_slice()
            } else {
                b""
            }
        );
        if stalled.is_some() {
            let pid = java_pid(&marker).expect("the Java stand-in records its PID");
            assert!(
                matches!(fs::metadata(format!("/proc/{pid}")), Err(error) if error.kind() == io::ErrorKind::NotFound)
            );
        } else {
            assert!(!case_dir.exists());
        }
    }
    longest
}

#[test]
fn a_recorded_signal_ends_the_run_after_reaping_the_java_child() {
    a_recorded_signal_ends_a_run();
}

/// A stalled stand-in's `java.pid` stands within ten seconds of its row's start and the run
/// returns within twenty seconds of that start, in a process that runs this case alone on one
/// thread: no other thread forks there, so both spans are the run's own. The waits of the case
/// above keep their bounds as watchdogs, and every result is held as there. The act waits for
/// nothing by its design, so the twin of `alone_beside_a_twin` waits for nothing, under the
/// tighter of the two bounds.
#[test]
fn a_recorded_signal_returns_the_run_within_twenty_seconds_in_a_process_of_its_own() {
    const NAME: &str =
        "a_recorded_signal_returns_the_run_within_twenty_seconds_in_a_process_of_its_own";
    const MARKED: Duration = Duration::from_secs(10);
    let roles = ["KESTRIKE_TLC_SIGNAL_ACT", "KESTRIKE_TLC_SIGNAL_TWIN"];
    if !crate::restart::alone_beside_a_twin(module_path!(), NAME, roles, Duration::ZERO, MARKED) {
        return;
    }
    let [marked, returned] = a_recorded_signal_ends_a_run();
    crate::restart::in_time(marked, MARKED);
    crate::restart::in_time(returned, Duration::from_secs(20));
}

#[test]
fn case_module_and_mutation_names_must_be_single_components() {
    let scratch = Scratch::new("tlc-case-components");
    let output = scratch.0.join("output");
    directory(&output);
    for field in ["case", "module", "target"] {
        let mut case = Case::new("kept", "M.cfg", "M", "M.tla", &[]);
        let bad = "../other";
        match field {
            "case" => case.name = bad.into(),
            "module" => case.module = bad.into(),
            _ => {
                case.target = bad.into();
                case.mutation = Some(("TRUE".into(), "FALSE".into()));
            }
        }
        let error = run_case(
            &case,
            &scratch.0,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &Vec::new(),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(
            matches!(error, RunFailure::Invalid(ref reason) if reason == "\"../other\" is no file name"),
            "{field}: {error:?}"
        );
        assert!(fs::read_dir(&output).unwrap().next().is_none());
        assert!(!scratch.0.join("other").exists());
    }
}

#[test]
fn copying_refuses_a_link_and_an_over_bound_model_before_configuration() {
    for changed in [None, Some("link"), Some("length")] {
        let scratch = Scratch::new("tlc-model");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let model = source.join("M.tla");
        if changed == Some("link") {
            new_file(&scratch.0.join("target"), b"---- MODULE M ----\n====\n").unwrap();
            std::os::unix::fs::symlink(scratch.0.join("target"), model).unwrap();
        } else {
            new_file(&model, b"---- MODULE M ----\n====\n").unwrap();
        }
        let limit = if changed == Some("length") {
            4
        } else {
            LIMITS.model
        };
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let result = made_run(
            &case,
            (&source, &output),
            &java(
                &scratch.0,
                "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n",
            ),
            Limits {
                model: limit,
                ..LIMITS
            },
        );
        match changed {
            None => {
                result.unwrap();
            }
            Some("link") => assert!(
                matches!(result, Err(RunFailure::IoAt { ref path, ref error }) if path == &source.join("M.tla") && error.raw_os_error() == Some(libc::ELOOP))
            ),
            Some("length") => assert!(
                matches!(result, Err(RunFailure::Limit(ref text)) if text == "M.tla is larger than 4 bytes")
            ),
            _ => unreachable!(),
        }
        assert_eq!(
            output.join("bounded/model.cfg").is_file(),
            changed.is_none()
        );
    }
}

#[test]
fn a_log_over_its_bound_cannot_supply_a_case_result() {
    for (log, refusal, kept) in [
        (16, Some("SANY output"), false),
        (32, Some("tlc.log"), true),
        (64, Some("tlc.log"), true),
        (512, None, true),
    ] {
        let scratch = Scratch::new("tlc-log-bound");
        let (source, output) = made_source(&scratch.0);
        let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
        let script = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}' '{}';; *) exit 98;; esac\n",
            super::super::COMPLETED,
            "x".repeat(96)
        );
        let result = made_run(
            &case,
            (&source, &output),
            &java(&scratch.0, &script),
            Limits { log, ..LIMITS },
        );
        if let Some(name) = refusal {
            assert_eq!(
                result.unwrap_err().to_string(),
                format!("{name} is larger than {log} bytes")
            );
        } else {
            result.unwrap();
        }
        assert_eq!(output.join("bounded/sany.log").is_file(), kept);
        assert_eq!(output.join("bounded/tlc.log").is_file(), kept);
    }
}

#[test]
fn a_mutation_writes_only_the_inode_created_for_the_copy() {
    for replaced in [false, true] {
        let scratch = Scratch::new("tlc-copy-identity");
        let target = scratch.0.join("model.tla");
        let moved = scratch.0.join("original.tla");
        let mut copy = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&target)
            .unwrap();
        copy.write_all(b"initial contents").unwrap();
        let original = copy.metadata().unwrap().ino();
        if replaced {
            fs::rename(&target, &moved).unwrap();
            new_file(&target, b"second file").unwrap();
        }
        let result = rewrite_copy(&target, &copy, b"edited");
        if replaced {
            assert!(
                matches!(result, Err(RunFailure::Invalid(ref text)) if text.ends_with("is not the copied mutation target"))
            );
            assert_eq!(fs::read(&target).unwrap(), b"second file");
            assert_eq!(fs::read(&moved).unwrap(), b"initial contents");
            assert_eq!(fs::metadata(&moved).unwrap().ino(), original);
        } else {
            result.unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"edited");
            assert_eq!(fs::metadata(&target).unwrap().ino(), original);
        }
    }
}

#[test]
fn a_mutation_does_not_wait_for_a_fifo_at_the_target_name() {
    let scratch = Scratch::new("tlc-copy-fifo");
    let target = scratch.0.join("target.tla");
    let original = scratch.0.join("original.tla");
    let mut copy = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&original)
        .unwrap();
    copy.write_all(b"initial contents").unwrap();
    crate::red_green::evidence::tests::mkfifo(&target);
    let named = target.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || send.send(rewrite_copy(&named, &copy, b"edited")));
    let result = receive.recv_timeout(Duration::from_secs(5));
    if matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
        let _reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&target)
            .unwrap();
        let _ = receive.recv_timeout(Duration::from_secs(5));
    }
    assert!(
        matches!(result, Ok(Err(RunFailure::IoAt { path, error })) if path == target && error.raw_os_error() == Some(libc::ENXIO))
    );
    worker.join().unwrap().unwrap();
    assert_eq!(fs::read(original).unwrap(), b"initial contents");
}

#[test]
fn a_changed_case_is_validated_before_creating_evidence() {
    let scratch = Scratch::new("tlc-unchecked-case");
    let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[])
        .checked()
        .unwrap();
    for bad in [false, true] {
        let output = scratch.0.join(if bad { "bad" } else { "control" });
        directory(&output);
        let mut case = case.clone();
        case.liveness = true;
        if bad {
            case.ends.push("Done".to_owned());
        }
        let error = run_case(
            &case,
            &scratch.0,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &Vec::new(),
            &mut Vec::new(),
        )
        .unwrap_err();
        if bad {
            assert_eq!(error.class(), "ValueError");
            assert_eq!(
                error.to_string(),
                "bounded: ends names a last step, and a temporal counterexample is a lasso"
            );
        }
        assert_eq!(output.join("bounded").is_dir(), !bad);
    }
}

#[test]
fn the_retained_tlc_log_decides_the_verdict_and_digest() {
    use std::os::unix::fs::FileTypeExt;

    const ROLE: &str = "KESTRIKE_TLC_RETAINED_LOG_ROLE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "the_retained_tlc_log_decides_the_verdict_and_digest",
            ROLE,
        );
        return;
    }
    for replacement in [None, Some("copy"), Some("link"), Some("fifo")] {
        let scratch = Scratch::new("tlc-retained-log");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("kept", "M.cfg", "M", "M.tla", &[]);
        let content = super::super::COMPLETED;
        let replace = match replacement {
            Some("copy") => {
                " && /usr/bin/mv tlc.log original.log && /usr/bin/cp original.log tlc.log"
            }
            Some("link") => {
                " && /usr/bin/mv tlc.log original.log && /usr/bin/ln -s original.log tlc.log"
            }
            Some("fifo") => " && /usr/bin/mv tlc.log original.log && /usr/bin/mkfifo tlc.log",
            None => "",
            Some(other) => unreachable!("unexpected replacement {other}"),
        };
        let script = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{content}'{replace};; *) exit 98;; esac\n"
        );
        let mut written = Vec::new();
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &script),
            &mut written,
        );
        let path = output.join("kept/tlc.log");
        let kept = format!("{content}\n");
        let kind = fs::symlink_metadata(&path).unwrap().file_type();
        if let Some(replacement) = replacement {
            assert_eq!(
                fs::read(output.join("kept/original.log")).unwrap(),
                kept.as_bytes()
            );
            assert_eq!(kind.is_symlink(), replacement == "link");
            assert_eq!(kind.is_fifo(), replacement == "fifo");
            let expected = format!("{} is not the created TLC log", path.display());
            assert!(
                matches!(&result, Err(RunFailure::Invalid(reason)) if *reason == expected),
                "{result:?}"
            );
            assert_eq!(written, b"RUN  kept\n");
        } else {
            assert!(kind.is_file());
            assert_eq!(fs::read(&path).unwrap(), kept.as_bytes());
            let result = result.unwrap();
            let logs = object_of(result.get("logs").unwrap());
            assert_eq!(
                logs.get("tlc.log"),
                Some(&string(python::hexdigest(kept.as_bytes())))
            );
            assert!(String::from_utf8(written).unwrap().contains("PASS kept ("));
        }
    }
}

#[test]
fn java_launch_pins_the_child_and_supervision_reaps_its_exit_status() {
    let scratch = Scratch::new("tlc-pinned-java");
    let env = java(&scratch.0, "#!/bin/sh\nexit 7\n");
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(5),
        interrupt: None,
        expiry: "TLC deadline",
    };
    let mut witness = None;
    let mut launched = job
        .spawn_with(
            || Ok(Stdio::null()),
            |id| {
                let descriptor = process::pidfd(id)?;
                witness = Some(descriptor.try_clone()?);
                Ok(descriptor)
            },
        )
        .unwrap();
    assert_eq!(
        job.supervise(&mut launched, None).unwrap().0.code(),
        Some(7)
    );
    let descriptor = witness.expect("launch passed the child to the descriptor opener");
    assert!(matches!(
        process::answered(
            libc::P_PIDFD,
            descriptor.as_raw_fd() as libc::id_t,
            libc::WNOHANG
        ),
        Ok(process::Held::Gone)
    ));
    let ended = job.supervise(&mut launched, None);
    assert!(
        matches!(ended, Err(RunFailure::Step { step, error }) if step == "the wait for java" && error.raw_os_error() == Some(libc::ECHILD))
    );
}

#[test]
fn a_refused_process_descriptor_ends_and_reaps_the_launched_java() {
    let scratch = Scratch::new("tlc-unpinned-java");
    let env = java(&scratch.0, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(5),
        interrupt: None,
        expiry: "TLC deadline",
    };
    let mut launched = None;
    let refused = job.spawn_with(
        || Ok(Stdio::null()),
        |id| {
            launched = Some(Pinned::unreaped(id));
            Err(io::Error::from_raw_os_error(libc::EMFILE))
        },
    );
    assert!(matches!(
        refused,
        Err(RunFailure::IoAt { error, .. }) if error.raw_os_error() == Some(libc::EMFILE)
    ));
    let pin = launched.expect("launch passed the child to the descriptor opener");
    assert!(pin.reaped());
    pin.released();
}

#[test]
fn supervision_ends_java_where_its_descriptor_refuses_the_wait_and_the_signal() {
    let scratch = Scratch::new("tlc-unheld-java");
    let env = java(&scratch.0, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(5),
        interrupt: None,
        expiry: "TLC deadline",
    };
    let mut started = None;
    let mut launched = job
        .spawn_with(
            || Ok(Stdio::null()),
            |id| {
                started = Some(Pinned::unreaped(id));
                fs::File::open("/dev/null").map(OwnedFd::from)
            },
        )
        .unwrap();
    let ended = job.supervise(&mut launched, None);
    assert!(
        matches!(&ended, Err(RunFailure::Step { step, error }) if step == "the wait for java" && error.raw_os_error() == Some(libc::EBADF)),
        "{:?}",
        ended.map(|(status, _)| status.code())
    );
    let pin = started.expect("launch passed the child to the descriptor opener");
    assert!(pin.reaped());
    pin.released();
}

/// Linux 5.3 opens a process descriptor and sends a signal through it, and its `waitid` takes no
/// descriptor. Where the wait through the descriptor fails with `EINVAL` or `ENOSYS` behind an
/// accepted SIGKILL, `end` reaps the killed Java through its child handle and returns `Ok`.
#[test]
fn a_descriptor_wait_the_kernel_lacks_reaps_the_killed_java_through_its_child() {
    for code in [libc::EINVAL, libc::ENOSYS] {
        let (mut java, pin) = sleeping_java();
        let ended = java.end_by(REAP, |_| Err(io::Error::from_raw_os_error(code)));
        assert!(ended.is_ok(), "{code}: {ended:?}");
        assert!(pin.reaped(), "{code}");
        pin.released();
    }
}

fn eio() -> io::Error {
    io::Error::from_raw_os_error(libc::EIO)
}

/// A fixture starts its child through a `Spawn`: [`Command::spawn`] in the cases, and a
/// stand-in that counts its calls in
/// [`the_child_fixtures_refuse_an_ignored_sigchld_ahead_of_their_spawn`].
type Spawn = fn(&mut Command) -> io::Result<Child>;

/// `Started` guards the child from spawn until the fixture takes ownership with `kept`.
/// If setup unwinds before `kept`, the guard makes one [`process::answered`] call for the child's
/// id and calls `end` with [`REAP`] unless that call reports `Gone`.
/// On any probe error, including `EINTR`, the guard calls `end` with [`REAP`].
/// Cleanup by id relies on the fixture remaining the child's sole waiter until `kept`, as
/// [`sole_waiter`] states. If another child of this process reuses the id, [`process::answered`]
/// can report that child as held.
struct Started {
    child: Option<Child>,
    end: fn(&mut Child, Duration) -> io::Result<()>,
}

impl Started {
    fn of(child: Child) -> Self {
        Self {
            child: Some(child),
            end: ended_by_id,
        }
    }

    fn held(&self) -> &Child {
        self.child.as_ref().expect("the fixture holds its child")
    }

    fn kept(mut self) -> Child {
        self.child.take().expect("the fixture holds its child")
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let probed = process::answered(libc::P_PID, child.id(), libc::WNOHANG);
        if !matches!(probed, Ok(process::Held::Gone)) {
            let _ = (self.end)(&mut child, REAP);
        }
    }
}

fn sleeper(spawn: Spawn) -> Child {
    sole_waiter();
    let mut command = Command::new("/usr/bin/sleep");
    command
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    spawn(&mut command).expect("sleep starts")
}

/// Under an ignored SIGCHLD and under `SA_NOCLDWAIT` the kernel reaps each untraced child as it
/// ends, and the child's id can then name another process.
#[test]
fn the_child_fixtures_refuse_an_ignored_sigchld_ahead_of_their_spawn() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NAME: &str = "the_child_fixtures_refuse_an_ignored_sigchld_ahead_of_their_spawn";
    const ROLE: &str = "KESTRIKE_TLC_CHILD_FIXTURE_REAP_ROLE";
    const FLAGGED: &str = "KESTRIKE_TLC_CHILD_FIXTURE_NOCLDWAIT_ROLE";
    const COUNTED: &str = "the case counts the spawn";
    static SPAWNS: AtomicUsize = AtomicUsize::new(0);
    fn counted(_: &mut Command) -> io::Result<Child> {
        SPAWNS.fetch_add(1, Ordering::Relaxed);
        Err(io::Error::other(COUNTED))
    }
    fn refusal(fixture: fn()) -> Option<String> {
        let panic = std::panic::catch_unwind(fixture).err();
        let text = panic.and_then(|panic| panic.downcast::<String>().ok());
        text.map(|text| *text)
    }
    let test = crate::restart::case_id(module_path!(), NAME);
    let flagged = crate::restart::started_alone(FLAGGED, &test).is_some();
    if flagged {
        let set = crate::restart::sigchld_set(libc::SIG_DFL, libc::SA_NOCLDWAIT);
        let set = set.map_err(|error| error.raw_os_error());
        assert_eq!(set, Ok((libc::SIG_DFL, true)), "the role sets SA_NOCLDWAIT");
    }
    let ignored = !flagged && crate::restart::started_again(ROLE).is_some();
    let fixtures: [(&str, fn()); 3] = [
        ("sleeper", || drop(sleeper(counted))),
        ("ended_witness", || drop(ended_witness(counted))),
        ("trapped", || drop(trapped(counted))),
    ];
    let names = fixtures.map(|(name, _)| name);
    let observed = fixtures.map(|(name, fixture)| {
        let text = refusal(fixture);
        (name, text, SPAWNS.swap(0, Ordering::Relaxed))
    });
    if flagged || ignored {
        let sentence = if flagged {
            process::SIGCHLD_NOCLDWAIT
        } else {
            process::SIGCHLD_IGNORED
        };
        let refused = format!("{UNSTARTED}: {sentence}");
        let left = process::answered(libc::P_ALL, 0, libc::WNOHANG);
        assert_eq!(
            (observed, left.map_err(|error| error.raw_os_error())),
            (
                names.map(|name| (name, Some(refused.clone()), 0)),
                Ok(process::Held::Gone)
            ),
            "each fixture's panic and spawn count, and the wait for any child, under {sentence}"
        );
        return;
    }
    let reached = observed.map(|(name, text, spawns)| {
        let counted = text.is_some_and(|text| text.contains(COUNTED));
        (name, counted, spawns)
    });
    assert_eq!(
        reached,
        names.map(|name| (name, true, 1)),
        "whether each fixture panicked on the counted spawn, and its count, under the waitable action"
    );
    let own = || std::env::current_exe().expect("the test executable");
    let mut role = Command::new("/usr/bin/env");
    role.args(["--ignore-signal=CHLD", "--"]).arg(own());
    crate::restart::rerun(role, module_path!(), NAME, ROLE);
    crate::restart::rerun(Command::new(own()), module_path!(), NAME, FLAGGED);
}

thread_local! {
    static STUBBORN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// `stubborn` serves as the fixture's `Spawn` for failed-setup tests. Its untraced sleeper
/// outlives [`REAP`], so the fixture's setup fails with the child still running.
fn stubborn(_: &mut Command) -> io::Result<Child> {
    let mut command = Command::new("/usr/bin/sleep");
    command
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn()?;
    STUBBORN.set(child.id());
    Ok(child)
}

fn assert_reaped_behind_a_failed_setup(fixture: fn()) {
    let failed = std::panic::catch_unwind(fixture);
    let id = STUBBORN.take();
    assert!(failed.is_err() && id != 0, "the setup fails behind a spawn");
    let left = process::answered(libc::P_PID, id, libc::WNOHANG);
    assert_eq!(
        left.map_err(|error| error.raw_os_error()),
        Ok(process::Held::Gone),
        "the child {id} of the failed setup"
    );
}

#[test]
fn a_witness_that_stays_running_is_killed_and_reaped_as_its_fixture_fails() {
    assert_reaped_behind_a_failed_setup(|| drop(ended_witness(stubborn)));
}

#[test]
fn a_stand_in_that_reaches_no_trap_is_killed_and_reaped_as_its_fixture_fails() {
    assert_reaped_behind_a_failed_setup(|| drop(trapped(stubborn)));
}

fn sleeping_java() -> (LaunchedJava, Pinned) {
    let child = Started::of(sleeper(Command::spawn));
    let pin = Pinned::child(child.held());
    let descriptor = process::pidfd(child.held().id()).expect("the child's descriptor opens");
    let java = LaunchedJava {
        child: child.kept(),
        descriptor,
        started: Instant::now(),
    };
    (java, pin)
}

fn collected(id: libc::pid_t) -> Option<libc::c_int> {
    let mut status = 0;
    // SAFETY: `waitpid` writes the status through a pointer to a live local.
    let found = unsafe { libc::waitpid(id, &raw mut status, libc::WNOHANG) };
    assert!(found == 0 || found == id, "{}", io::Error::last_os_error());
    (found == id && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status))).then_some(status)
}

fn killed(status: libc::c_int) -> bool {
    libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGKILL
}

/// A successful `pin.signal` identifies an unreaped child, so `pin.pid` still names the child
/// when collection begins. After the child's reap another process can hold that id.
fn ended_through(pin: &Pinned) -> Option<libc::c_int> {
    let taken = pin
        .signal(libc::SIGKILL)
        .expect("the pidfd takes the signal");
    if !taken {
        return None;
    }
    let collect = || Ok(collected(pin.pid));
    process::polled(REAP, process::POLL, &|| false, collect).expect("the collect returns no error")
}

/// The pidfd lets the case observe the third sleeper while `Started` alone kills and reaps it.
#[test]
fn a_guard_ends_a_child_that_runs_and_calls_no_cleanup_for_one_the_kernel_reports_gone() {
    thread_local! {
        static CLEANUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    fn counted(_: &mut Child, _: Duration) -> io::Result<()> {
        CLEANUPS.set(CLEANUPS.get() + 1);
        Ok(())
    }
    let gone = sleeper(Command::spawn);
    let pin = Pinned::child(&gone);
    assert!(ended_through(&pin).is_some_and(killed));
    assert!(pin.reaped());
    pin.released();
    let guard = Started {
        child: Some(gone),
        end: counted,
    };
    drop(guard);
    assert_eq!(CLEANUPS.take(), 0, "a child the case reaped by its id");

    let live = sleeper(Command::spawn);
    let pin = Pinned::child(&live);
    let guard = Started {
        child: Some(live),
        end: counted,
    };
    drop(guard);
    let cleanups = CLEANUPS.take();
    assert!(ended_through(&pin).is_some_and(killed));
    pin.released();
    assert_eq!(cleanups, 1, "a child that runs");

    let own = sleeper(Command::spawn);
    let watch = process::pidfd(own.id()).expect("the child's descriptor opens");
    let id = libc::id_t::try_from(watch.as_raw_fd()).expect("a descriptor fits");
    drop(Started::of(own));
    let left = process::answered(libc::P_PIDFD, id, libc::WNOHANG);
    assert_eq!(
        left.map_err(|error| error.raw_os_error()),
        Ok(process::Held::Gone),
        "the guard's own cleanup kills and reaps the sleeper"
    );
}

const INTERRUPTED_PROBE: &str = "KESTRIKE_TLC_GUARD_INTERRUPTED_PROBE";

/// The filter answers each `waitid` of the dropping thread with `EINTR`, so the guard's probe of
/// the child's id returns `EINTR`. The filter permits `waitpid` so cleanup can reap the child.
#[test]
fn a_guard_whose_probe_is_interrupted_on_every_call_takes_its_bounded_cleanup() {
    const NAME: &str = "a_guard_whose_probe_is_interrupted_on_every_call_takes_its_bounded_cleanup";
    const SLACK: Duration = Duration::from_secs(10);
    if crate::restart::started_again(INTERRUPTED_PROBE).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            NAME,
            INTERRUPTED_PROBE,
        );
        return;
    }
    let guard = Started::of(sleeper(Command::spawn));
    let pin = Pinned::child(guard.held());
    let (tell, told) = std::sync::mpsc::channel();
    let dropper = std::thread::spawn(move || {
        crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
        let probed = process::answered(libc::P_PID, guard.held().id(), libc::WNOHANG);
        drop(guard);
        let _ = tell.send(probed.map_err(|error| error.raw_os_error()));
    });
    let probed = told.recv_timeout(SLACK);
    assert_eq!(
        probed,
        Ok(Err(Some(libc::EINTR))),
        "the premise of an interrupted probe, and a drop that returns within {SLACK:?}"
    );
    dropper.join().expect("the dropping thread ends");
    assert!(
        pin.reaped(),
        "the guard's cleanup kills and reaps the sleeper"
    );
    pin.released();
}

#[test]
fn a_cleanup_after_the_childs_reap_makes_no_wait_by_its_id() {
    let mut child = sleeper(Command::spawn);
    let pin = Pinned::child(&child);
    ended_by_id(&mut child, REAP).expect("the child is killed and reaped");
    assert_eq!(ended_through(&pin), None);
    pin.released();
    let (_unreaped, pin) = sleeping_java();
    assert!(ended_through(&pin).is_some_and(killed));
    assert!(pin.reaped());
    pin.released();
}

const UNENDED: &str = "Java did not end after SIGKILL";

fn assert_timed_out(error: &io::Error) {
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    assert!(error.to_string().starts_with(UNENDED), "{error}");
}

fn assert_joined(error: &io::Error, later: &io::Error) {
    assert_eq!(error.kind(), later.kind(), "{error}");
    assert_eq!(error.raw_os_error(), None, "{error}");
    let text = error.to_string();
    assert!(text.starts_with(&later.to_string()), "{text}");
    assert!(text.ends_with(&eio().to_string()), "{text}");
}

fn ended_witness(spawn: Spawn) -> (Child, Pinned) {
    sole_waiter();
    let witness = spawn(Command::new("/usr/bin/true").stdin(Stdio::null())).expect("true starts");
    let witness = Started::of(witness);
    let pin = Pinned::child(witness.held());
    let exited = || Ok(pin.ended().then_some(()));
    let exited = process::polled(REAP, process::POLL, &|| false, exited);
    assert!(matches!(exited, Ok(Some(()))), "premise: the witness ends");
    (witness.kept(), pin)
}

/// The handle names a witness that has ended and stands unreaped, and the descriptor names Java.
/// The stand-in descriptor wait reaps the killed Java by its id and then returns `ESRCH` or
/// `ECHILD`. A wait by the handle's id would reap the witness. `Ok` and the unreaped witness show
/// that `end_by` treats `ESRCH` and `ECHILD` as success and leaves the witness available for
/// collection.
#[test]
fn a_descriptor_wait_that_finds_java_gone_ends_with_no_wait_through_the_child() {
    for code in [libc::ESRCH, libc::ECHILD] {
        let (_java, pin, descriptor) = sleeper_behind_another_descriptor();
        let (witness, witness_pin) = ended_witness(Command::spawn);
        let mut java = LaunchedJava {
            child: witness,
            descriptor,
            started: Instant::now(),
        };
        let injected = std::cell::Cell::new(0);
        let ended = java.end_by(REAP, |_| {
            let Some(status) = collected(pin.pid) else {
                return Ok(None);
            };
            assert!(killed(status), "{code}: {status}");
            injected.set(injected.get() + 1);
            Err(io::Error::from_raw_os_error(code))
        });
        let unwaited = !witness_pin.reaped();
        let cleaned = ended_through(&witness_pin);
        assert!(ended.is_ok(), "{code}: {ended:?}");
        assert_eq!(injected.get(), 1, "{code}");
        assert!(unwaited, "{code}: end_by waited by the handle's id");
        assert!(cleaned.is_some(), "{code}");
        assert!(pin.reaped(), "{code}");
        pin.released();
        witness_pin.released();
    }
}

#[test]
fn a_failed_descriptor_wait_returns_its_error_behind_a_reap_through_the_child() {
    let (mut java, pin) = sleeping_java();
    let id = java.child.id();
    let failures = std::cell::Cell::new(0);
    let ended = java.end_by(REAP, |_| match process::held(id)? {
        process::Held::Running => Ok(None),
        held => {
            assert_eq!(held, process::Held::Ended(-libc::SIGKILL));
            failures.set(failures.get() + 1);
            Err(eio())
        }
    });
    assert!(pin.reaped());
    assert_eq!(failures.get(), 1);
    assert_eq!(
        ended.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO))
    );
    pin.released();
}

fn sleeper_behind_another_descriptor() -> (Child, Pinned, OwnedFd) {
    let other = Started::of(sleeper(Command::spawn));
    let pin = Pinned::child(other.held());
    let descriptor = process::pidfd(other.held().id()).expect("the other child's descriptor opens");
    (other.kept(), pin, descriptor)
}

/// The descriptor wait and the child-handle poll share one `LIMIT`.
#[test]
fn a_java_alive_at_the_limit_behind_a_failed_descriptor_wait_times_out() {
    const LIMIT: Duration = REAP;
    const PENDING: Duration = Duration::from_millis(4500);
    let (mut other, other_pin, descriptor) = sleeper_behind_another_descriptor();
    let child = sleeper(Command::spawn);
    let pin = Pinned::child(&child);
    let mut java = LaunchedJava {
        child,
        descriptor,
        started: Instant::now(),
    };
    let failures = std::cell::Cell::new(0);
    let begun = Instant::now();
    let ended = java.end_by(LIMIT, |_| {
        if begun.elapsed() < PENDING {
            return Ok(None);
        }
        failures.set(failures.get() + 1);
        Err(eio())
    });
    let elapsed = begun.elapsed();
    let alive = !pin.ended();
    let collected = ended_through(&pin);
    let signalled = process::exited_within(&mut other, REAP, None);
    let error = ended.expect_err("the child handle's process outlives the limit");
    assert_timed_out(&error);
    assert_joined(&error, &unended());
    assert!(alive, "the child handle's process runs at the return");
    assert_eq!(failures.get(), 1);
    assert!(elapsed >= LIMIT, "{elapsed:?}");
    assert!(elapsed < PENDING + LIMIT, "{elapsed:?}");
    assert!(collected.is_some_and(killed), "{collected:?}");
    let signal = signalled.unwrap().and_then(|status| status.signal());
    assert_eq!(signal, Some(libc::SIGKILL));
    pin.released();
    other_pin.released();
}

/// `waitpid` reports the exec stop of a traced child as a status. `end_by` returns the joined
/// `TimedOut` while that child stays stopped. The other sleeper requests a sleep of 30 seconds,
/// and `end_by` must kill it before it ends by itself, so the traced child's start counts against
/// that time.
#[test]
fn a_stop_of_a_traced_java_behind_a_failed_descriptor_wait_is_no_reap() {
    const LIMIT: Duration = Duration::from_millis(300);
    let (mut other, other_pin, descriptor) = sleeper_behind_another_descriptor();
    let (child, pin) = trapped(Command::spawn);
    let mut java = LaunchedJava {
        child,
        descriptor,
        started: Instant::now(),
    };
    let ended = java.end_by(LIMIT, |_| Err(eio()));
    let alive = !pin.ended();
    let collected = ended_through(&pin);
    let signalled = process::exited_within(&mut other, REAP, None);
    let error = ended.expect_err("a stopped Java stands unreaped");
    assert_timed_out(&error);
    assert_joined(&error, &unended());
    assert!(alive, "the traced child stands stopped at the return");
    assert!(collected.is_some_and(killed), "{collected:?}");
    let signal = signalled.unwrap().and_then(|status| status.signal());
    assert_eq!(signal, Some(libc::SIGKILL));
    pin.released();
    other_pin.released();
}

const FAILED_REAP: &str = "KESTRIKE_TLC_FAILED_REAP";

/// The stand-in reaps Java and returns `EIO` before the child handle waits on Java's PID. The
/// reap releases Java's PID for reuse. Running the case alone in a child process prevents the
/// handle from waiting on an unrelated child assigned that PID.
#[test]
fn a_failed_reap_through_the_child_names_the_failed_descriptor_wait() {
    if crate::restart::started_again(FAILED_REAP).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_failed_reap_through_the_child_names_the_failed_descriptor_wait",
            FAILED_REAP,
        );
        return;
    }
    let (mut java, pin) = sleeping_java();
    let id = pin.pid;
    let ended = java.end_by(REAP, |_| {
        let Some(status) = collected(id) else {
            return Ok(None);
        };
        assert!(killed(status), "{status}");
        Err(eio())
    });
    assert_joined(
        &ended.expect_err("the wait by Java's id finds no child to reap"),
        &io::Error::from_raw_os_error(libc::ECHILD),
    );
    pin.released();
}

const REFUSED_WAITID: &str = "KESTRIKE_TLC_REFUSED_WAITID";

/// The thread's filter returns `ENOSYS` for `waitid`.
#[test]
fn a_refused_waitid_leaves_the_reap_of_the_killed_java_to_its_process_id() {
    if crate::restart::started_again(REFUSED_WAITID).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_refused_waitid_leaves_the_reap_of_the_killed_java_to_its_process_id",
            REFUSED_WAITID,
        );
        return;
    }
    let (mut java, pin) = sleeping_java();
    let mut unpinned = sleeper(Command::spawn);
    let other = Pinned::child(&unpinned);
    crate::process_support::call_answered(libc::SYS_waitid, libc::ENOSYS);
    let refused = |answer: io::Result<process::Held>| answer.map_err(|error| error.raw_os_error());
    assert_eq!(
        refused(process::held(java.child.id())),
        Err(Some(libc::ENOSYS)),
        "premise"
    );
    let ended = java.end();
    let killed = ended_by_id(&mut unpinned, REAP);
    assert!(ended.is_ok(), "{ended:?}");
    assert!(pin.reaped());
    assert!(killed.is_ok(), "{killed:?}");
    assert!(other.reaped());
    pin.released();
    other.released();
}

const INTERRUPTED: &str = "KESTRIKE_TLC_INTERRUPTED_WAITS";

#[test]
fn a_wait_interrupted_on_every_call_holds_no_reap_past_its_limit() {
    const LIMIT: Duration = Duration::from_millis(300);
    const SLACK: Duration = Duration::from_secs(2);
    if crate::restart::started_again(INTERRUPTED).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_wait_interrupted_on_every_call_holds_no_reap_past_its_limit",
            INTERRUPTED,
        );
        return;
    }
    let (mut killed, killed_pin) = sleeping_java();
    let unsignalled = sleeper(Command::spawn);
    let unsignalled_pin = Pinned::child(&unsignalled);
    let mut unsignalled = LaunchedJava {
        child: unsignalled,
        descriptor: fs::File::open("/dev/null").map(OwnedFd::from).unwrap(),
        started: Instant::now(),
    };
    let (mut unwaited, unwaited_pin) = sleeping_java();
    crate::process_support::call_answered(libc::SYS_waitid, libc::EINTR);
    let interrupted = process::answered(libc::P_PID, killed.child.id(), libc::WNOHANG);
    assert_eq!(
        interrupted.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EINTR)),
        "premise"
    );
    let begun = Instant::now();
    let failed = killed.end_by(LIMIT, |_| Err(eio()));
    let refused = unsignalled.end_by(LIMIT, |_| Err(eio()));
    let elapsed = begun.elapsed();
    assert_eq!(
        failed.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EIO))
    );
    assert!(killed_pin.reaped());
    assert!(refused.is_ok(), "{refused:?}");
    assert!(unsignalled_pin.reaped());
    assert!(elapsed < SLACK, "{elapsed:?}");
    crate::process_support::call_answered(libc::SYS_wait4, libc::EINTR);
    let begun = Instant::now();
    let ended = unwaited.end_by(LIMIT, |_| Err(eio()));
    let elapsed = begun.elapsed();
    let error = ended.expect_err("each wait is interrupted");
    assert_timed_out(&error);
    assert_joined(&error, &unended());
    assert!(elapsed >= LIMIT, "{elapsed:?}");
    assert!(elapsed < LIMIT + SLACK, "{elapsed:?}");
    assert!(unwaited_pin.ended());
    assert!(!unwaited_pin.reaped());
    killed_pin.released();
    unsignalled_pin.released();
    unwaited_pin.released();
}

const RESUMED: &str = "KESTRIKE_TLC_RESUMED_WAIT";

#[test]
fn a_wait_by_id_interrupted_three_times_still_reaps_the_killed_java() {
    use crate::process_support::{answering, continued, failure};

    const INTERRUPTS: usize = 3;
    if crate::restart::started_again(RESUMED).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_wait_by_id_interrupted_three_times_still_reaps_the_killed_java",
            RESUMED,
        );
        return;
    }
    let mut child = sleeper(Command::spawn);
    let pin = Pinned::child(&child);
    let answers = answering(libc::SYS_wait4, |index| match index {
        index if index < INTERRUPTS => failure(libc::EINTR),
        _ => continued(),
    });
    let ended = ended_by_id(&mut child, REAP);
    assert!(ended.is_ok(), "{ended:?}");
    assert!(pin.reaped());
    let answered = (0..=INTERRUPTS)
        .filter(|_| answers.recv_timeout(Duration::from_secs(10)).is_ok())
        .count();
    assert_eq!(answered, INTERRUPTS + 1);
    pin.released();
}

const LATE_WAIT: &str = "KESTRIKE_TLC_LATE_WAIT";

/// A listener holds the first `wait4` until the limit has passed and answers it with `EINTR`, so
/// the poll first observes the expired deadline after the interrupted `wait4` returns. The
/// listener lets the second `wait4` reap the killed child.
#[test]
fn a_wait_that_ends_unreaped_past_the_limit_is_followed_by_one_more_wait() {
    use crate::process_support::{answering, continued, failure};

    const LIMIT: Duration = Duration::from_millis(300);
    if crate::restart::started_again(LATE_WAIT).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_wait_that_ends_unreaped_past_the_limit_is_followed_by_one_more_wait",
            LATE_WAIT,
        );
        return;
    }
    let mut child = sleeper(Command::spawn);
    let pin = Pinned::child(&child);
    let answers = answering(libc::SYS_wait4, |index| match index {
        0 => {
            std::thread::sleep(LIMIT * 2);
            failure(libc::EINTR)
        }
        _ => continued(),
    });
    let begun = Instant::now();
    let ended = ended_by_id(&mut child, LIMIT);
    let elapsed = begun.elapsed();
    let answered = (0..2)
        .filter(|_| answers.recv_timeout(Duration::from_secs(10)).is_ok())
        .count();
    assert!(elapsed >= LIMIT, "premise: {elapsed:?}");
    assert!(ended.is_ok(), "{ended:?}");
    assert!(pin.reaped());
    assert_eq!(answered, 2);
    pin.released();
}

const REFUSED_SIGNAL: &str = "KESTRIKE_TLC_REFUSED_SIGNAL_LIMIT";

#[test]
fn a_kill_by_id_behind_a_refused_signal_polls_for_the_limit_of_its_caller() {
    const LIMIT: Duration = Duration::from_millis(300);
    if crate::restart::started_again(REFUSED_SIGNAL).is_none() {
        crate::restart::rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_kill_by_id_behind_a_refused_signal_polls_for_the_limit_of_its_caller",
            REFUSED_SIGNAL,
        );
        return;
    }
    let child = sleeper(Command::spawn);
    let pin = Pinned::child(&child);
    let mut java = LaunchedJava {
        child,
        descriptor: fs::File::open("/dev/null").map(OwnedFd::from).unwrap(),
        started: Instant::now(),
    };
    crate::process_support::call_answered(libc::SYS_wait4, libc::EINTR);
    let begun = Instant::now();
    let ended = java.end_by(LIMIT, |_| Err(eio()));
    let elapsed = begun.elapsed();
    let error = ended.expect_err("each wait is interrupted");
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    assert_eq!(error.to_string(), UNENDED);
    assert!(elapsed >= LIMIT, "{elapsed:?}");
    assert!(elapsed < REAP, "{elapsed:?}");
    assert!(pin.ended());
    assert!(!pin.reaped());
    pin.released();
}

#[test]
fn a_java_unreaped_with_no_kept_error_times_out_at_the_shorter_of_its_limit_and_the_reap_bound() {
    const SHORT: Duration = Duration::from_millis(300);
    const GUARD: Duration = Duration::from_secs(5);
    let rows = [
        (SHORT, SHORT, None),
        (SHORT, SHORT, Some(libc::EINVAL)),
        (Duration::MAX, REAP, Some(libc::EINVAL)),
    ];
    for (limit, bound, code) in rows {
        let (mut other, other_pin, descriptor) = sleeper_behind_another_descriptor();
        let child = sleeper(Command::spawn);
        let pin = Pinned::child(&child);
        let mut java = LaunchedJava {
            child,
            descriptor,
            started: Instant::now(),
        };
        let begun = Instant::now();
        let ended = java.end_by(limit, |_| {
            if begun.elapsed() < bound + GUARD {
                code.map_or(Ok(None), |code| Err(io::Error::from_raw_os_error(code)))
            } else {
                Err(io::Error::from_raw_os_error(libc::ESRCH))
            }
        });
        let elapsed = begun.elapsed();
        let alive = !pin.ended();
        let collected = ended_through(&pin);
        let signalled = process::exited_within(&mut other, REAP, None);
        let error = ended.expect_err("the child handle's process outlives the bound");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{limit:?}: {error}");
        assert_eq!(error.to_string(), UNENDED, "{limit:?}");
        assert!(elapsed >= bound, "{limit:?}: {elapsed:?}");
        assert!(
            alive,
            "{limit:?}: the child handle's process runs at the return"
        );
        assert!(collected.is_some_and(killed), "{limit:?}: {collected:?}");
        let signal = signalled.unwrap().and_then(|status| status.signal());
        assert_eq!(signal, Some(libc::SIGKILL), "{limit:?}");
        pin.released();
        other_pin.released();
    }
}

fn trapped(spawn: Spawn) -> (Child, Pinned) {
    use std::os::unix::process::CommandExt;

    sole_waiter();
    let mut command = std::process::Command::new("/usr/bin/sleep");
    command.arg("30").env_clear();
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe.
    unsafe { command.pre_exec(crate::restart::try_trace_me) };
    let child = Started::of(spawn(&mut command).unwrap());
    let pin = Pinned::child(child.held());
    let id = child.held().id();
    process::polled(Duration::from_secs(5), process::POLL, &|| false, || {
        // SAFETY: info provides writable storage for the signal record throughout the waitid call.
        let (found, code) = unsafe {
            let mut info = std::mem::zeroed::<libc::siginfo_t>();
            let found = libc::waitid(
                libc::P_PID,
                id,
                &mut info,
                libc::WSTOPPED | libc::WNOWAIT | libc::WNOHANG,
            );
            (found, info.si_code)
        };
        if found == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok((code == libc::CLD_TRAPPED).then_some(()))
    })
    .unwrap()
    .expect("exec traps the stand-in before the Java wait");
    (child.kept(), pin)
}

#[test]
fn a_traced_tlc_stop_is_not_a_terminal_status() {
    let (child, pin) = trapped(Command::spawn);
    let id = child.id();
    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_millis(250),
        interrupt: None,
        expiry: "TLC deadline",
    };
    let result = job.supervise(
        &mut LaunchedJava {
            child,
            descriptor: process::pidfd(id).unwrap(),
            started: Instant::now(),
        },
        None,
    );
    let reaped = pin.reaped();
    ended_through(&pin);
    pin.released();
    assert!(
        matches!(&result, Err(RunFailure::Expired(reason)) if reason == "TLC deadline"),
        "{result:?}"
    );
    assert!(reaped, "the Java wait reaps the stopped child");
}

#[test]
fn exclusive_log_creation_keeps_a_regular_placeholder() {
    for occupied in [None, Some("sany.log"), Some("tlc.log")] {
        let scratch = Scratch::new("tlc-occupied-log");
        let source = scratch.0.join("source");
        let output = scratch.0.join("output");
        directory(&source);
        directory(&output);
        new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
        let case = Case::new("kept", "M.cfg", "M", "M.tla", &[]);
        let standin = format!(
            "#!/bin/sh\ncase $5 in tla2sany.SANY) {} printf '%s\\n' 'Semantic processing of module M';; tlc2.TLC) printf '%s\\n' '{}';; *) exit 98;; esac\n",
            occupied.map_or(String::new(), |file| format!("printf old > {file};")),
            super::super::COMPLETED
        );
        let result = run_case(
            &case,
            &source,
            &output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &java(&scratch.0, &standin),
            &mut Vec::new(),
        );
        if let Some(file) = occupied {
            let path = output.join("kept").join(file);
            assert!(
                matches!(result, Err(RunFailure::IoAt { path: failed, error }) if failed == path && error.kind() == io::ErrorKind::AlreadyExists)
            );
            assert_eq!(fs::read(path).unwrap(), b"old");
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn the_post_start_cutoff_accepts_only_timely_observations() {
    let start = Instant::now();
    let limit = Duration::from_secs(1);
    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit,
        interrupt: None,
        expiry: "deadline",
    };
    assert!(job.completed_by(start, start + limit).is_ok());
    assert!(
        matches!(job.completed_by(start, start + limit + Duration::from_nanos(1)), Err(RunFailure::Expired(text)) if text == "deadline")
    );
}

#[test]
fn replay_masks_only_a_valid_seconds_token_and_preserves_line_endings() {
    assert_eq!(
        printed_line("PASS case (0.01s)\n"),
        printed_line("PASS case (12.3s)\n")
    );
    for changed in [
        "PASS case (0.01s)",
        "PASS case (0.01s)\r\n",
        "PASS case (0.111s)\n",
    ] {
        assert_eq!(printed_line(changed), changed);
        assert_ne!(printed_line(changed), printed_line("PASS case (0.01s)\n"));
    }
}

#[test]
#[should_panic(expected = "PASS case: literal PASS duration placeholder")]
fn replay_refuses_a_literal_duration_placeholder() {
    printed_line("PASS case (<seconds>s)\n");
}

#[test]
fn a_non_leaf_recorded_name_refuses_the_entire_file_map() {
    let scratch = Scratch::new("tlc-plant-name");
    let source = scratch.0.join("source");
    directory(&source);
    for bad in [scratch.0.join("outside").to_str().unwrap(), "../outside"] {
        let mut files = Object::new();
        files.insert("valid.tla", string("would be written"));
        files.insert(bad, string("outside"));
        assert!(std::panic::catch_unwind(|| plant_sources(&source, &files)).is_err());
        assert!(!source.join("valid.tla").exists());
        assert!(!scratch.0.join("outside").exists());
    }
    let mut valid = Object::new();
    valid.insert("valid.tla", string("would be written"));
    plant_sources(&source, &valid);
    assert_eq!(
        fs::read(source.join("valid.tla")).unwrap(),
        b"would be written"
    );
}

pub(in crate::tla_check) fn failing_close(file: File) -> io::Result<()> {
    close(file)?;
    Err(io::Error::from_raw_os_error(libc::EIO))
}

#[test]
fn the_writer_reports_a_close_error_after_writing_the_bytes() {
    let scratch = Scratch::new("tlc-close");
    let path = scratch.0.join("witness");
    assert!(
        matches!(write_with_close(&path, b"kept", failing_close), Err(RunFailure::IoAt { path: failed, error }) if failed == path && error.raw_os_error() == Some(libc::EIO))
    );
    assert_eq!(fs::read(&path).unwrap(), b"kept");
}

#[test]
fn a_capture_deadline_closes_the_pipe_even_when_a_writer_inherits_it() {
    const ROLE: &str = "KESTRIKE_TLC_CAPTURE_CLOSE_ROLE";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_capture_deadline_closes_the_pipe_even_when_a_writer_inherits_it",
            ROLE,
        );
        return;
    }
    let scratch = Scratch::new("tlc-inherited-capture");
    let env = java(
        &scratch.0,
        concat!(
            "#!/bin/sh\n",
            "( set -C; : > writer-ready; n=0; ",
            "while [ ! -e release ] && [ \"$n\" -lt 400 ]; do /usr/bin/sleep .01; n=$((n+1)); done; ",
            "[ -e release ] || exit 98; ",
            "if ( printf probe 2>/dev/null ); then echo open > answer; else echo closed > answer; fi ) &\n",
            "exit 0\n",
        ),
    );
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_millis(500),
        interrupt: None,
        expiry: "capture deadline",
    };
    let error = job.captured(1024, "made output").unwrap_err();
    assert!(matches!(error, RunFailure::Expired(text) if text.starts_with("capture deadline")));
    assert!(scratch.0.join("writer-ready").is_file());
    new_file(&scratch.0.join("release"), b"").unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(answer) = fs::read_to_string(scratch.0.join("answer"))
            && answer.ends_with('\n')
        {
            assert_eq!(answer, "closed\n", "the timed-out capture leaves no reader");
            break;
        }
        assert!(
            Instant::now() < until,
            "the writer reports whether the pipe still has a reader"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stalled_capture_read_cannot_delay_timeout_and_reap() {
    struct HeldRead(io::PipeReader, mpsc::Receiver<()>, mpsc::SyncSender<()>);

    impl AsRawFd for HeldRead {
        fn as_raw_fd(&self) -> std::os::fd::RawFd {
            self.0.as_raw_fd()
        }
    }

    impl Read for HeldRead {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let count = self.0.read(buf)?;
            if count != 0 {
                self.2.send(()).unwrap();
                let _ = self.1.recv_timeout(Duration::from_secs(60));
            }
            Ok(count)
        }
    }

    let scratch = Scratch::new("tlc-stalled-capture");
    let env = java(
        &scratch.0,
        "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > java.pid; printf first; exec /usr/bin/sleep 120\n",
    );
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(1),
        interrupt: None,
        expiry: "capture deadline",
    };
    let (hold, gate) = mpsc::channel();
    let (entered, reading) = mpsc::sync_channel(1);
    let result = job.captured_with(
        1024,
        "made output",
        |pipe| HeldRead(pipe, gate, entered),
        drop,
    );
    assert_eq!(
        reading.try_recv(),
        Ok(()),
        "the writer reached the held read"
    );
    let pid = java_pid(&scratch.0.join("java.pid")).expect("the writer records its PID");
    assert!(matches!(process::held(pid as u32), Ok(process::Held::Gone)));
    hold.send(())
        .expect("the read remains held through the deadline and reap");
    assert!(matches!(result, Err(RunFailure::Expired(text)) if
        text == "capture deadline; Java capture reader did not stop after cancellation"));
}

#[test]
fn the_supervisor_returns_while_capture_writer_close_is_held() {
    for launches in [true, false] {
        let scratch = Scratch::new("tlc-held-writer-close");
        let env = if launches {
            java(
                &scratch.0,
                "#!/bin/sh\nexec >/dev/null 2>&1\nset -C; printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 120\n",
            )
        } else {
            vec![("PATH".into(), scratch.0.as_os_str().to_owned())]
        };
        let job = Java {
            args: &[],
            directory: Some(&scratch.0),
            environ: &env,
            limit: Duration::from_secs(1),
            interrupt: None,
            expiry: "capture deadline",
        };
        let (release, gate) = mpsc::channel();
        let (entered, closing) = mpsc::sync_channel(1);
        let pid_path = scratch.0.join("java.pid");
        let ready = pid_path.clone();
        let result =
            job.captured_with(1024, "made output", std::convert::identity, move |writer| {
                if launches {
                    let until = Instant::now() + Duration::from_millis(800);
                    while java_pid(&ready).is_none() && Instant::now() < until {
                        thread::sleep(Duration::from_millis(5));
                    }
                    assert!(java_pid(&ready).is_some());
                }
                entered.send(()).unwrap();
                let _ = gate.recv_timeout(Duration::from_secs(60));
                drop(writer);
            });
        assert_eq!(closing.try_recv(), Ok(()));
        if launches {
            let pid = java_pid(&pid_path).expect("the direct child closed its output aliases");
            assert!(matches!(process::held(pid as u32), Ok(process::Held::Gone)));
        }
        release
            .send(())
            .expect("the close is held when the supervisor returns");
        if launches {
            assert!(
                matches!(result, Err(RunFailure::Expired(text)) if text.starts_with("capture deadline"))
            );
        } else {
            assert!(
                matches!(result, Err(RunFailure::IoAt { error, .. }) if error.kind() == io::ErrorKind::NotFound)
            );
        }
    }
}

#[test]
fn the_last_capture_wait_is_clipped_to_the_original_cutoff() {
    use std::cell::Cell;
    use std::os::unix::process::ExitStatusExt;

    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_secs(1),
        interrupt: None,
        expiry: "capture deadline",
    };
    let started = Instant::now();
    let cutoff = started + job.limit;
    let tick = Duration::from_nanos(1);
    let exit = ExitStatus::from_raw(3 << 8);
    for (finished, timely) in [
        (cutoff - tick, true),
        (cutoff, true),
        (cutoff + tick, false),
    ] {
        let capture: CaptureResult = Arc::default();
        let publisher = Arc::clone(&capture);
        let mut status = Some((exit, started));
        let clock = Cell::new(cutoff - tick - tick);
        let outcome = job.observe(
            started,
            &mut status,
            || panic!("the child has already been reaped"),
            Some(&capture),
            (
                |_| clock.get(),
                |pending, span| {
                    assert!(pending);
                    assert_eq!(span, tick + tick);
                    *publisher.lock().unwrap() = Some((finished, Ok(b"captured".to_vec())));
                    clock.set(cutoff + tick);
                },
            ),
        );
        if timely {
            assert_eq!(outcome.unwrap(), (exit, Some(b"captured".to_vec())));
        } else {
            assert!(
                matches!(outcome, Err(RunFailure::Expired(text)) if text == "capture deadline")
            );
        }
    }
}

#[test]
fn the_cutoff_rechecks_capture_published_after_the_last_probe() {
    use std::os::unix::process::ExitStatusExt;

    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_secs(1),
        interrupt: None,
        expiry: "capture deadline",
    };
    let started = Instant::now();
    let cutoff = started + job.limit;
    let tick = Duration::from_nanos(1);
    let exit = ExitStatus::from_raw(3 << 8);
    for (stamp, timely) in [
        (Some(cutoff - tick), true),
        (Some(cutoff), true),
        (Some(cutoff + tick), false),
        (None, false),
    ] {
        let capture: CaptureResult = Arc::default();
        let publisher = Arc::clone(&capture);
        let mut status = Some((exit, started));
        let mut remaining = stamp;
        let outcome = job.observe(
            started,
            &mut status,
            || panic!("the child has already been reaped"),
            Some(&capture),
            (
                |_| {
                    if let Some(finished) = remaining.take() {
                        *publisher.lock().unwrap() = Some((finished, Ok(b"captured".to_vec())));
                    }
                    cutoff + tick
                },
                |_, _| panic!("the cutoff has passed"),
            ),
        );
        if timely {
            assert_eq!(outcome.unwrap(), (exit, Some(b"captured".to_vec())));
        } else {
            assert!(
                matches!(outcome, Err(RunFailure::Expired(text)) if text == "capture deadline")
            );
        }
    }
}

#[test]
fn a_capture_at_the_cutoff_requires_a_timely_exit_and_no_interrupt() {
    for (child_exits, interrupted) in [(false, false), (true, false), (true, true)] {
        let signal = process::Interrupt::new();
        let job = Java {
            args: &[],
            directory: None,
            environ: &Vec::new(),
            limit: Duration::from_secs(1),
            interrupt: Some(&signal),
            expiry: "capture deadline",
        };
        let started = Instant::now();
        let cutoff = started + job.limit;
        let after = cutoff + Duration::from_nanos(1);
        let capture: CaptureResult = Arc::default();
        let publisher = Arc::clone(&capture);
        let mut status = interrupted.then_some((ExitStatus::from_raw(0), started));
        let outcome = job.observe(
            started,
            &mut status,
            || Ok(child_exits.then_some(ExitStatus::from_raw(0))),
            Some(&capture),
            (
                |_| {
                    *publisher.lock().unwrap() = Some((cutoff, Ok(b"kept".to_vec())));
                    if interrupted {
                        signal.record(libc::SIGINT);
                    }
                    after
                },
                |_, _| panic!("the cutoff has passed"),
            ),
        );
        if interrupted {
            assert!(matches!(
                outcome,
                Err(RunFailure::Interrupted(libc::SIGINT))
            ));
        } else {
            assert!(
                matches!(outcome, Err(RunFailure::Expired(text)) if text == "capture deadline")
            );
            assert_eq!(status.map(|(_, stamp)| stamp), child_exits.then_some(after));
        }
    }
}

#[test]
fn ready_capture_waits_for_java_at_the_original_cutoff() {
    use std::cell::Cell;
    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_secs(1),
        interrupt: None,
        expiry: "capture deadline",
    };
    let started = Instant::now();
    let cutoff = started + job.limit;
    let tick = Duration::from_nanos(1);
    let exit = ExitStatus::from_raw(7 << 8);
    for late in [false, true] {
        let now = Cell::new(cutoff - tick);
        let result = Arc::new(Mutex::new(Some((now.get(), Ok(b"ready".to_vec())))));
        let mut status = None;
        let outcome = job.observe(
            started,
            &mut status,
            || Ok((now.get() >= cutoff).then_some(exit)),
            Some(&result),
            (
                |_| now.get(),
                |pending, span| {
                    assert!(!pending);
                    assert_eq!(span, tick);
                    assert!(result.try_lock().unwrap().is_none());
                    now.set(if late { cutoff + tick } else { cutoff });
                },
            ),
        );
        if late {
            assert!(
                matches!(outcome, Err(RunFailure::Expired(text)) if text == "capture deadline")
            );
        } else {
            assert_eq!(outcome.unwrap(), (exit, Some(b"ready".to_vec())));
        }
    }
}

#[test]
fn a_reserved_capture_slot_cannot_hold_the_cutoff() {
    const ROLE: &str = "KESTRIKE_TLC_BUSY_CAPTURE_SLOT";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "a_reserved_capture_slot_cannot_hold_the_cutoff",
            ROLE,
        );
        return;
    }
    let job = Java {
        args: &[],
        directory: None,
        environ: &Vec::new(),
        limit: Duration::from_secs(1),
        interrupt: None,
        expiry: "capture deadline",
    };
    let started = Instant::now();
    let capture: CaptureResult = Arc::default();
    let _held = capture.lock().unwrap();
    let mut status = Some((ExitStatus::from_raw(0), started));
    let result = job.observe(
        started,
        &mut status,
        || panic!("Java is reaped"),
        Some(&capture),
        (
            |_| started + job.limit,
            |_, _| panic!("the cutoff has passed"),
        ),
    );
    assert!(matches!(result, Err(RunFailure::Expired(text)) if text == "capture deadline"));
}

#[test]
fn the_capture_probe_distinguishes_a_live_publisher_from_an_abandoned_slot() {
    let result = CaptureResult::default();
    let publisher = Arc::clone(&result);
    assert!(capture_end(&result).is_none());
    drop(publisher);
    assert!(
        matches!(capture_end(&result), Some((_, Err(RunFailure::Io(error))))
        if error.to_string() == "the Java capture reader exited without a result")
    );
}

#[test]
fn capture_handoff_uses_one_writer_under_a_descriptor_limit() {
    const ROLE: &str = "KESTRIKE_TLC_CAPTURE_DESCRIPTOR_BUDGET";
    if crate::restart::started_again(ROLE).is_none() {
        crate::restart::rerun(
            std::process::Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "capture_handoff_uses_one_writer_under_a_descriptor_limit",
            ROLE,
        );
        return;
    }
    let scratch = Scratch::new("tlc-capture-fd-budget");
    let env = java(&scratch.0, "#!/bin/sh\nprintf captured\n");
    let job = Java {
        args: &[],
        directory: None,
        environ: &env,
        limit: Duration::from_secs(10),
        interrupt: None,
        expiry: "capture deadline",
    };
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is writable for the getter and initialized for the setter.
    unsafe {
        assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit), 0);
        limit.rlim_cur = limit.rlim_max.min(64);
        assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit), 0);
    }
    let mut held = Vec::new();
    loop {
        match File::open("/dev/null") {
            Ok(file) => held.push(file),
            Err(error) => {
                assert_eq!(error.raw_os_error(), Some(libc::EMFILE));
                break;
            }
        }
    }
    assert!(held.len() >= 8);
    held.truncate(held.len() - 2);
    let (exit, bytes) = job
        .captured_with(
            16,
            "stand-in output",
            |reader| {
                assert_eq!(
                    File::open("/dev/null").unwrap_err().raw_os_error(),
                    Some(libc::EMFILE)
                );
                drop(held);
                reader
            },
            drop,
        )
        .unwrap();
    assert_eq!(exit.code(), Some(0));
    assert_eq!(bytes, b"captured");
}

#[test]
fn a_writer_that_finishes_after_its_parent_was_reaped_contributes_its_bytes() {
    let scratch = Scratch::new("tlc-late-capture");
    let env = java(
        &scratch.0,
        concat!(
            "#!/bin/sh\nprintf head; parent=$$\n",
            "( n=0; while kill -0 \"$parent\" 2>/dev/null; do ",
            "[ \"$n\" -lt 200 ] || exit 98; /usr/bin/sleep .01; n=$((n+1)); done; printf tail ) &\n",
            "exit 3\n",
        ),
    );
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(10),
        interrupt: None,
        expiry: "capture deadline",
    };
    let (exit, bytes) = job.captured(1024, "made output").unwrap();
    assert_eq!(exit.code(), Some(3));
    assert_eq!(bytes, b"headtail");
}

#[test]
fn capture_poll_timeout_preserves_seconds_and_nanoseconds() {
    let time = poll_timeout(Duration::new(2, 999_999_999)).unwrap();
    assert_eq!(time.tv_sec, 2);
    assert_eq!(time.tv_nsec, 999_999_999);
}

#[test]
fn an_overflowing_capture_does_not_wait_for_java_to_exit() {
    let scratch = Scratch::new("tlc-pipe-overrun");
    let env = java(
        &scratch.0,
        "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > java.pid; /usr/bin/head -c 8193 /dev/zero; exec /usr/bin/sleep 5\n",
    );
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(10),
        interrupt: None,
        expiry: "deadline",
    };
    let began = Instant::now();
    let error = job.captured(8192, "made output").unwrap_err();
    assert_eq!(error.to_string(), "made output is larger than 8192 bytes");
    assert!(began.elapsed() < Duration::from_secs(4));
    let pid = java_pid(&scratch.0.join("java.pid")).expect("Java records its PID before writing");
    assert!(matches!(process::held(pid as u32), Ok(process::Held::Gone)));
}

fn made_source(root: &Path) -> (PathBuf, PathBuf) {
    let source = root.join("source");
    let output = root.join("output");
    directory(&source);
    directory(&output);
    new_file(&source.join("M.tla"), b"---- MODULE M ----\n====\n").unwrap();
    new_file(&source.join("M.cfg"), b"SPECIFICATION Spec\n").unwrap();
    (source, output)
}

fn made_run(
    case: &Case,
    (source, output): (&Path, &Path),
    environ: &Environ,
    limits: Limits,
) -> Result<Object, RunFailure> {
    run_with(
        case,
        Paths {
            source,
            output,
            jar: Path::new("made.jar"),
        },
        &Integer::from(1_u64),
        environ,
        &mut Vec::new(),
        limits,
        None,
    )
}

#[test]
fn the_supervisor_fails_a_late_exit_and_a_late_end_of_file_each_alone() {
    let limit = Duration::from_secs(5);
    let late_by = limit + Duration::from_secs(1);
    for (late, event) in [
        ("exit", Some(Observed::Exit)),
        ("end of file", Some(Observed::EndOfFile)),
        ("neither", None),
    ] {
        let scratch = Scratch::new("tlc-late-observation");
        let stamp = scratch.0.join("java.pid");
        let script = match late {
            "exit" => {
                "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > java.pid\nprintf timely\nexec >&- 2>&-\n/usr/bin/sleep 0.5\n"
            }
            "end of file" => concat!(
                "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > java.pid\nprintf held\nexec 3>holder.end\n/usr/bin/sleep 0.2\n",
                "( n=0; while kill -0 \"$$\" 2>/dev/null; do ",
                "[ \"$n\" -lt 500 ] || exit 98; /usr/bin/sleep .01; n=$((n+1)); done ) &\n",
                "printf '%s\\n' \"$!\" > holder.pid\nexit 0\n",
            ),
            _ => "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > java.pid\nprintf timely\n",
        };
        let env = java(&scratch.0, script);
        let job = Java {
            args: &[],
            directory: Some(&scratch.0),
            environ: &env,
            limit,
            interrupt: None,
            expiry: "capture deadline",
        };
        let hold = hold_clock(reaped(stamp.clone()), move |observed| {
            if Some(observed) == event {
                late_by
            } else {
                Duration::ZERO
            }
        });
        let end = holder_end(&scratch.0.join("holder.end"));
        let began = Instant::now();
        let result = job.captured(1024, "made output");
        let spent = began.elapsed();
        if late == "end of file" {
            end_holder(&scratch.0.join("holder.pid"), &scratch.0, &end);
        }
        assert!(spent < Duration::from_secs(8), "{late}");
        assert!(hold.seen().is_some(), "{late}: the clock's gate opened");
        let pid = java_pid(&stamp).expect("the stand-in records its PID");
        assert!(
            matches!(process::held(pid as u32), Ok(process::Held::Gone)),
            "{late}: the direct child is reaped"
        );
        for observed in [Observed::Exit, Observed::EndOfFile] {
            let past: Vec<_> = hold
                .readings(observed)
                .iter()
                .map(|&at| at > limit)
                .collect();
            assert_eq!(
                past,
                [Some(observed) == event],
                "{late}: one reading of {observed:?}, past the cutoff in its own arm alone"
            );
        }
        for observed in [Observed::Cancelled, Observed::Failed, Observed::Lost] {
            let read = hold.readings(observed);
            assert!(read.is_empty(), "{late}: {observed:?} at {read:?}");
        }
        match late {
            "neither" => {
                let (exit, bytes) = result.unwrap();
                assert_eq!(
                    (exit.code(), bytes.as_slice()),
                    (Some(0), b"timely".as_slice())
                );
            }
            _ => assert!(
                matches!(result, Err(RunFailure::Expired(ref text)) if text == "capture deadline"),
                "{late}: {result:?}"
            ),
        }
    }
}

#[test]
fn a_held_sany_output_ends_the_case_at_the_sany_deadline() {
    let scratch = Scratch::new("tlc-held-sany");
    let (source, output) = made_source(&scratch.0);
    let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
    let env = java(
        &scratch.0,
        "#!/bin/sh\ncase $5 in tla2sany.SANY) set -C; printf '%s\\n' \"$$\" > java.pid; printf '%s\\n' 'Semantic processing of module M'; exec 3>../../holder.end; /usr/bin/sleep 10 & printf '%s\\n' \"$!\" > holder.pid; exit 0;; tlc2.TLC) exit 97;; *) exit 98;; esac\n",
    );
    let limit = Duration::from_millis(500);
    let limits = Limits {
        sany: limit,
        ..LIMITS
    };
    let case_dir = output.join("bounded");
    let hold = hold_clock(reaped(case_dir.join("java.pid")), move |_| limit / 2);
    let end = holder_end(&scratch.0.join("holder.end"));
    let began = Instant::now();
    let result = made_run(&case, (&source, &output), &env, limits);
    let spent = began.elapsed();
    end_holder(&case_dir.join("holder.pid"), &scratch.0, &end);
    let error = result.unwrap_err();
    assert!(spent < Duration::from_secs(5));
    assert_eq!(
        error.to_string(),
        "bounded: tla2sany.SANY did not end within 0.5 seconds"
    );
    hold.ended_at(limit);
    drop(hold);
    assert!(case_dir.join("model.cfg").is_file());
    assert!(!case_dir.join("sany.log").exists());
    assert!(!case_dir.join("tlc.log").exists());
}

#[test]
fn run_case_refuses_an_occupied_case_directory_and_a_missing_output_parent() {
    let scratch = Scratch::new("tlc-case-directory");
    let (source, output) = made_source(&scratch.0);
    let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
    let run = |output: &Path| {
        run_case(
            &case,
            &source,
            output,
            Path::new("made.jar"),
            &Integer::from(1_u64),
            &Vec::new(),
            &mut Vec::new(),
        )
    };
    let occupied = output.join("bounded");
    directory(&occupied);
    new_file(&occupied.join("kept"), b"earlier").unwrap();
    let error = run(&output).unwrap_err();
    assert!(
        matches!(error, RunFailure::IoAt { ref path, ref error } if *path == occupied && error.kind() == io::ErrorKind::AlreadyExists),
        "{error:?}"
    );
    assert_eq!(names_in(&occupied), ["kept"]);
    assert_eq!(fs::read(occupied.join("kept")).unwrap(), b"earlier");

    let missing = scratch.0.join("absent");
    let error = run(&missing).unwrap_err();
    assert!(
        matches!(error, RunFailure::IoAt { ref path, ref error } if *path == missing.join("bounded") && error.kind() == io::ErrorKind::NotFound),
        "{error:?}"
    );
    assert!(!missing.exists());
}

#[test]
fn run_case_refuses_a_jar_path_that_holds_a_colon_or_a_byte_outside_ascii_ahead_of_the_case_directory_and_of_java()
 {
    let scratch = Scratch::new("tlc-colon-jar-case");
    let source = scratch.0.join("source");
    let output = scratch.0.join("output");
    directory(&source);
    directory(&output);
    new_file(
        &source.join("Small.tla"),
        b"---- MODULE Small ----\nSpec == TRUE\nTypeOK == TRUE\n====\n",
    )
    .unwrap();
    new_file(
        &source.join("Small.cfg"),
        b"SPECIFICATION Spec\nINVARIANT TypeOK\n",
    )
    .unwrap();
    let case = Case::new("bounded", "Small.cfg", "Small", "Small.tla", &[]);
    let mut env = java(
        &scratch.0,
        "#!/bin/sh\n: > \"$STARTED\"\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small';; tlc2.TLC) printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n",
    );
    let started = scratch.0.join("started");
    env.push(("STARTED".into(), started.clone().into_os_string()));
    let run = |jar: &str, out: &mut Vec<u8>| {
        run_case(
            &case,
            &source,
            &output,
            Path::new(jar),
            &Integer::from(1_u64),
            &env,
            out,
        )
    };
    let mut printed = Vec::new();
    for (jar, refusal) in [
        (
            "held:apart/made.jar",
            "the jar path held:apart/made.jar holds a colon, which splits a Java class path",
        ),
        (
            "café/made.jar",
            "the jar path café/made.jar holds a byte outside ASCII, which Java's decode of a class path can change",
        ),
    ] {
        let error = run(jar, &mut printed).unwrap_err();
        assert_eq!(
            (error.class(), error.to_string().as_str()),
            ("ValueError", refusal)
        );
        assert!(printed.is_empty(), "{jar}: no progress line");
        assert!(names_in(&output).is_empty(), "{jar}: no case directory");
        assert!(!started.exists(), "{jar}: no Java start");
    }

    let result = run("made.jar", &mut printed).unwrap();
    assert!(started.is_file(), "the stand-in marks a Java start");
    let Value::Array(command) = result.get("command").unwrap() else {
        panic!("command is no array");
    };
    assert_eq!(command[3..5], [string("-cp"), string("made.jar")]);
}

#[test]
fn an_anchor_that_stands_twice_stops_a_non_killing_mutation_before_java() {
    let scratch = Scratch::new("tlc-twice-anchor");
    let (source, output) = made_source(&scratch.0);
    let model = b"---- MODULE M ----\nA == TRUE\nB == TRUE\n====\n";
    fs::write(source.join("M.tla"), model).unwrap();
    let mut case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
    case.mutation = Some(("TRUE".into(), "FALSE".into()));
    assert_eq!(killing(&case).unwrap(), None, "the case kills no property");
    let env = java(&scratch.0, "#!/bin/sh\n: > ../../started\nexit 98\n");
    let error = made_run(&case, (&source, &output), &env, LIMITS).unwrap_err();
    assert!(
        matches!(error, RunFailure::Invalid(ref text) if text == "bounded: mutation target is not unique"),
        "{error:?}"
    );
    let case_dir = output.join("bounded");
    assert_eq!(fs::read(case_dir.join("M.tla")).unwrap(), model);
    assert_eq!(names_in(&case_dir), ["M.tla"]);
    assert!(!scratch.0.join("started").exists());
}

#[test]
fn undecodable_sany_output_and_a_mutated_model_name_their_source() {
    let scratch = Scratch::new("tlc-undecodable");
    let (source, output) = made_source(&scratch.0);
    let case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
    let env = java(
        &scratch.0,
        "#!/bin/sh\ncase $5 in tla2sany.SANY) printf 'Semantic \\377\\n';; *) exit 98;; esac\n",
    );
    let error = made_run(&case, (&source, &output), &env, LIMITS).unwrap_err();
    assert_eq!(
        (error.class(), error.to_string()),
        (
            "UnicodeDecodeError",
            "SANY output is not UTF-8: invalid utf-8 sequence of 1 bytes from index 9".to_owned()
        )
    );
    assert!(!output.join("bounded/sany.log").exists());

    let scratch = Scratch::new("tlc-undecodable-model");
    let (source, output) = made_source(&scratch.0);
    fs::write(
        source.join("M.tla"),
        b"---- MODULE M ----\nA == TRUE \\* \xff\n====\n",
    )
    .unwrap();
    let mut case = Case::new("bounded", "M.cfg", "M", "M.tla", &[]);
    case.mutation = Some(("TRUE".into(), "FALSE".into()));
    let error = made_run(&case, (&source, &output), &env, LIMITS).unwrap_err();
    assert_eq!(
        error.to_string(),
        "M.tla is not UTF-8: invalid utf-8 sequence of 1 bytes from index 32"
    );
    assert!(!output.join("bounded/model.cfg").exists());
}

struct Served {
    served: u64,
    fails: Option<u64>,
}

impl Read for Served {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.fails == Some(self.served) {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        buffer[0] = b'x';
        self.served += 1;
        Ok(1)
    }
}

#[test]
fn a_failed_bounded_read_names_what_it_read() {
    let jar = Path::new("/made/tlc.jar");
    for fails in [0, 3] {
        let mut source = Served {
            served: 0,
            fails: Some(fails),
        };
        let error = read_limited(&mut source, 8, &"the jar", jar).unwrap_err();
        assert!(
            matches!(error, RunFailure::IoAt { ref path, ref error } if path == jar && error.raw_os_error() == Some(libc::EIO)),
            "{error:?}"
        );
        assert_eq!(
            (error.class(), error.to_string()),
            (
                "OSError",
                "/made/tlc.jar: Input/output error (os error 5)".to_owned()
            )
        );
        assert_eq!(source.served, fails);
    }
    let mut tenth = Served {
        served: 0,
        fails: Some(9),
    };
    let over = read_limited(&mut tenth, 8, &"the jar", jar).unwrap_err();
    assert_eq!(over.to_string(), "the jar is larger than 8 bytes");
    assert_eq!(tenth.served, 9);
}

#[test]
fn a_bounded_read_takes_a_reader_of_exactly_the_limit() {
    let jar = Path::new("/made/tlc.jar");
    let whole = read_limited(&b"01234567"[..], 8, &"the jar", jar).unwrap();
    assert_eq!(whole, b"01234567");
    let empty = read_limited(&b""[..], 0, &"the jar", jar).unwrap();
    assert_eq!(empty, b"");
    let over = read_limited(&b"0"[..], 0, &"the jar", jar).unwrap_err();
    assert_eq!(
        (over.class(), over.to_string().as_str()),
        ("Limit", "the jar is larger than 0 bytes")
    );
}

#[derive(Debug)]
struct Outer(io::Error);

impl fmt::Display for Outer {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("outer")
    }
}

impl std::error::Error for Outer {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

#[test]
fn each_wrapped_error_is_written_once_in_its_report() {
    let report = |error: &RunFailure| {
        let mut text = error.to_string();
        let mut next = std::error::Error::source(error);
        while let Some(inner) = next {
            text.push_str(&format!("\n{inner}"));
            next = inner.source();
        }
        text
    };
    let caused = || io::Error::other(Outer(io::Error::from_raw_os_error(libc::EIO)));
    let made = Path::new("/made");
    let step = RunFailure::Step {
        step: "the wait for java".to_owned(),
        error: caused(),
    };
    let case = RunFailure::Case(Error::Os {
        path: made.to_owned(),
        error: caused(),
    });
    for (error, shown) in [
        (RunFailure::Io(caused()), "outer"),
        (at(made)(caused()), "/made: outer"),
        (step, "the wait for java: outer"),
        (RunFailure::Stream(caused()), "outer"),
        (case, "/made: outer"),
    ] {
        let chained = format!("{shown}\nInput/output error (os error 5)");
        assert_eq!(report(&error), chained, "{error:?}");
    }
    let decode = RunFailure::Decode {
        name: "SANY output".to_owned(),
        error: String::from_utf8(vec![0xff]).unwrap_err().utf8_error(),
    };
    assert_eq!(report(&decode), decode.to_string());
}

#[test]
fn a_failed_read_of_captured_output_names_its_output() {
    struct Failing(io::PipeReader);
    impl AsRawFd for Failing {
        fn as_raw_fd(&self) -> std::os::fd::RawFd {
            self.0.as_raw_fd()
        }
    }
    impl Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(libc::EIO))
        }
    }
    let scratch = Scratch::new("tlc-failed-capture-read");
    let env = java(&scratch.0, "#!/bin/sh\nprintf made\n");
    let job = Java {
        args: &[],
        directory: Some(&scratch.0),
        environ: &env,
        limit: Duration::from_secs(10),
        interrupt: None,
        expiry: "capture deadline",
    };
    let error = job
        .captured_with(1024, "made output", Failing, drop)
        .unwrap_err();
    assert!(
        matches!(error, RunFailure::Step { ref step, ref error } if step == "the read of made output" && error.raw_os_error() == Some(libc::EIO)),
        "{error:?}"
    );
    assert_eq!(
        (error.class(), error.to_string()),
        (
            "OSError",
            "the read of made output: Input/output error (os error 5)".to_owned()
        )
    );
}

#[test]
fn a_recorded_signal_takes_the_place_of_a_failed_end_of_java() {
    const ROLE: &str = "KESTRIKE_TLC_FAILED_END_ROLE";
    const TEST: &str = "a_recorded_signal_takes_the_place_of_a_failed_end_of_java";
    if crate::restart::started_again(ROLE).is_none() {
        let launcher = Command::new(std::env::current_exe().unwrap());
        crate::restart::rerun(launcher, module_path!(), TEST, ROLE);
        return;
    }
    for signal in [None, Some(libc::SIGTERM)] {
        let scratch = Scratch::new("tlc-failed-end");
        let env = java(&scratch.0, "#!/bin/sh\nexit 0\n");
        let interrupt = process::Interrupt::new();
        let job = Java {
            args: &[],
            directory: Some(&scratch.0),
            environ: &env,
            limit: Duration::from_secs(5),
            interrupt: Some(&interrupt),
            expiry: "TLC deadline",
        };
        let mut witness = None;
        let mut launched = job
            .spawn_with(
                || Ok(Stdio::null()),
                |id| {
                    witness = Some(process::pidfd(id)?);
                    fs::File::open("/dev/null").map(OwnedFd::from)
                },
            )
            .unwrap();
        let witness = witness.expect("launch passed the child to the descriptor opener");
        let until = Instant::now() + Duration::from_secs(10);
        while reap_java(&witness).unwrap().is_none() {
            assert!(Instant::now() < until, "the stand-in exits");
            thread::sleep(Duration::from_millis(5));
        }
        let mut failed = None;
        let ended = match signal {
            None => job.supervise(&mut launched, None),
            Some(signal) => job.supervise_with(&mut launched, None, |java| {
                let ended = java.end();
                failed = ended.as_ref().err().and_then(io::Error::raw_os_error);
                interrupt.record(signal);
                ended
            }),
        };
        match signal {
            None => assert!(
                matches!(&ended, Err(RunFailure::Step { step, error }) if step == "the end of java" && error.raw_os_error() == Some(libc::EBADF)),
                "{:?}",
                ended.map(|(status, _)| status.code())
            ),
            Some(signal) => {
                assert_eq!(failed, Some(libc::EBADF), "the end of Java fails");
                assert!(
                    matches!(&ended, Err(RunFailure::Interrupted(recorded)) if *recorded == signal),
                    "{:?}",
                    ended.map(|(status, _)| status.code())
                );
            }
        }
    }
}
