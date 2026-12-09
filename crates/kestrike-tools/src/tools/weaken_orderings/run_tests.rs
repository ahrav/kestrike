use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::super::execute::{Launch, execute, seconds};
use super::super::halt::Halt;
use super::super::runner::{Failure, Runner, Source, recorded, replaying};
use super::{
    JUDGING, Recorded, Report, Scoped, announce, checked_catalog, plant_of, publish_report,
    report_through, rows, selected_from, settled,
};
use crate::json::{self, Text, Value};
use crate::orderings::check::{CATALOG, Models};
use crate::paths::Outside;
use crate::paths::tests::{Scratch, names_in};
use crate::plants::{Creation, Staging, UNANNOUNCED, publish_staged};
use crate::process::Interrupt;
use crate::restart::{Start, started_again};

const RUN_FENCE: &str = "fill-run-fence";
const FIRST: &str = "storage::fill_model::two_owners_on_one_key_and_a_servicer_observing_the_run";
const SECOND: &str = "storage::fill_model::three_participants_over_two_keys_observing_the_run";

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

fn words(argv: &[&str]) -> Vec<OsString> {
    argv.iter().map(OsString::from).collect()
}

fn test_of(argv: &[OsString]) -> String {
    argv[7].to_string_lossy().into_owned()
}

fn passing(log: &Path, test: &str) -> String {
    format!(
        "echo '{test}' >> '{}'; echo '   Compiling kestrike v0.1.0 (copy)'; echo 'running 1 test'; \
         echo 'test {test} ... ok'; echo; \
         echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out'",
        log.display()
    )
}

thread_local! {
    /// `UNDER_PLANT` holds the scoped file's path and the byte snapshots recorded by `observe`.
    static UNDER_PLANT: std::cell::RefCell<(PathBuf, Vec<Vec<u8>>)> =
        const { std::cell::RefCell::new((PathBuf::new(), Vec::new())) };
}

/// `observe` appends the current bytes of the scoped file to [`UNDER_PLANT`].
fn observe() {
    UNDER_PLANT.with(|held| {
        let (path, seen) = &mut *held.borrow_mut();
        seen.push(fs::read(&*path).expect("the scoped file reads"));
    });
}

static BETWEEN: Interrupt = Interrupt::new();
static BETWEEN_LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Each loom test logs its name and passes; the first one's end records SIGTERM.
fn between(
    launch: &Launch<'_>,
    argv: &[OsString],
    cwd: &Path,
    _: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    assert_eq!(
        deadline,
        Duration::from_secs(3600),
        "a loom test runs under the loom deadline"
    );
    observe();
    let log = BETWEEN_LOG
        .lock()
        .expect("unpoisoned")
        .clone()
        .expect("a log");
    let script = passing(&log, &test_of(argv));
    let ran = execute(
        launch,
        &words(&["sh", "-c", &script]),
        cwd,
        None,
        deadline,
        output,
    )?;
    launch.interrupt.record(libc::SIGTERM);
    Ok(ran)
}

static RESTORE: Interrupt = Interrupt::new();
static RESTORE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The first loom test passes. The second waits until SIGTERM is recorded while it runs, and its stop
/// ends by SIGHUP recorded as the run turns to the restore.
fn restore(
    launch: &Launch<'_>,
    argv: &[OsString],
    cwd: &Path,
    _: Option<&[(OsString, OsString)]>,
    deadline: Duration,
    output: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    let at = RESTORE_DIR
        .lock()
        .expect("unpoisoned")
        .clone()
        .expect("a directory");
    let (log, test) = (at.join("log"), test_of(argv));
    observe();
    if test == FIRST {
        let script = passing(&log, &test);
        return execute(
            launch,
            &words(&["sh", "-c", &script]),
            cwd,
            None,
            deadline,
            output,
        );
    }
    let sleeping = at.join("sleeping");
    let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let waiter = std::thread::spawn({
        let returned = returned.clone();
        move || {
            while !returned.load(std::sync::atomic::Ordering::SeqCst) {
                if sleeping.exists() {
                    RESTORE.record(libc::SIGTERM);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    });
    let script = format!(
        "echo '{test}' >> '{}'; trap 'touch {}; exit 143' TERM; touch {}; sleep 60 & wait",
        log.display(),
        at.join("stopped").display(),
        at.join("sleeping").display()
    );
    let ran = execute(
        launch,
        &words(&["sh", "-c", &script]),
        cwd,
        None,
        deadline,
        output,
    );
    returned.store(true, std::sync::atomic::Ordering::SeqCst);
    waiter.join().expect("the waiter ends");
    RESTORE.record(libc::SIGHUP);
    ran
}

/// `checked_parents` requires each parent component of `name` below `copy` to be a directory itself.
/// A link to a directory fails the case.
fn checked_parents(copy: &Path, name: &str) {
    let mut at = copy.to_owned();
    for part in Path::new(name)
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        at.push(part);
        let status = fs::symlink_metadata(&at).expect("a parent of the entry stands");
        assert!(status.is_dir(), "{} is no directory", at.display());
    }
}

/// `seed` gives `fill-run-fence` of the catalog in `copy` one disposition, an `unrun` entry that names
/// [`FIRST`] and then [`SECOND`], whatever the committed row holds, through a new file renamed over the
/// catalog. With `outside`, the row and the catalog's `files` name that path as the row's file.
///
/// # Panics
///
/// `seed` panics before reading the catalog if [`checked_parents`] cannot read a parent's metadata or
/// finds a non-directory parent.
fn seed(copy: &Path, outside: Option<&Path>) {
    checked_parents(copy, CATALOG);
    let path = copy.join(CATALOG);
    let leaf = fs::symlink_metadata(&path).expect("the catalog stands");
    assert!(leaf.is_file(), "{} is no regular file", path.display());
    let mut catalog = json::parse(&fs::read_to_string(&path).expect("reads")).expect("parses");
    let Value::Object(object) = &mut catalog else {
        panic!("the catalog is an object");
    };
    if let Some(outside) = outside {
        let Some(Value::Array(files)) = object.get_mut("files") else {
            panic!("the catalog lists files");
        };
        files.push(Value::String(Text::from(outside.to_str().expect("UTF-8"))));
    }
    let Some(Value::Array(rows)) = object.get_mut("rows") else {
        panic!("the catalog lists rows");
    };
    let row = rows
        .iter_mut()
        .find_map(|row| match row {
            Value::Object(row) if row.get("id") == Some(&Value::String(Text::from(RUN_FENCE))) => {
                Some(row)
            }
            _ => None,
        })
        .expect("the row stands");
    for kind in ["kill", "survives", "unrun", "revision"] {
        row.remove(kind);
    }
    row.insert(
        "unrun",
        json::parse(&format!(
            r#"{{"needs": [{{"lane": "loom", "tests": ["{FIRST}", "{SECOND}"], "failure": "a departed record whose owner had not ended"}}]}}"#
        ))
        .expect("parses"),
    );
    if let Some(outside) = outside {
        row.insert(
            "path",
            Value::String(Text::from(outside.to_str().expect("UTF-8"))),
        );
    }
    let seeded = json::indented_in_order(&catalog);
    let staging = Staging::new(Creation::Mode(0o644)).suffix(".seeded");
    publish_staged(&path, seeded.as_bytes(), staging)
        .unwrap_or_else(|error| panic!("the seeded catalog takes the catalog's place: {error}"));
}

/// `Planted` pairs the row-run result with observations of the scoped file.
struct Planted {
    ran: Result<Vec<Text>, Halt>,
    planted: PathBuf,
    unweakened: Vec<u8>,
    plant: Vec<u8>,
    starts: usize,
    seen: Vec<Vec<u8>>,
}

/// `planted_run` runs the plant of `fill-run-fence`, seeded as [`seed`] says, in a copy of this checkout's
/// `HEAD` under `work`. `fake` runs each loom test.
/// The check validates the seeded catalog before row selection.
///
/// # Panics
///
/// `planted_run` panics before the selection if the check refuses the seeded catalog.
fn planted_run(
    work: &Path,
    interrupt: &Interrupt,
    fake: super::super::runner::Execute,
    outside: Option<&Path>,
) -> Planted {
    fs::create_dir(work.join("copy")).expect("made");
    fs::create_dir(work.join("evidence")).expect("made");
    let starts = std::cell::Cell::new(0);
    let counted = |_: &std::process::Child| starts.set(starts.get() + 1);
    let launch = Launch {
        started: &counted,
        ..Launch::new(interrupt)
    };
    let mut runner = Runner::new(&top(), work, Vec::new(), &launch).expect("the copy is made");
    runner.execute = fake;
    seed(&runner.copy, outside);
    let checked = match checked_catalog(&|path| runner.source(path), &runner.copy) {
        Ok(checked) => checked,
        Err(Halt::Stop { reason, .. }) => panic!("{reason}"),
        Err(other) => panic!("{other:?}"),
    };
    let (selection, scoped) = selected_from(&mut runner, &checked, &[Text::from(RUN_FENCE)])
        .expect("the row is selected");
    let row = &selection.rows[0];
    let member = |key: &str| match row.get(key) {
        Some(Value::String(text)) => text.to_string(),
        _ => panic!("the row names its {key}"),
    };
    let planted = work.join("copy").join(member("path"));
    let unweakened = fs::read(&planted).expect("reads");
    let plant = plant_of(
        std::str::from_utf8(&unweakened).expect("UTF-8"),
        &member("find"),
        &member("replace"),
    )
    .expect("the find occurs once")
    .into_bytes();
    UNDER_PLANT.with(|held| *held.borrow_mut() = (planted.clone(), Vec::new()));
    let mut report = Report {
        revision: Text::from(runner.revision.as_str()),
        pins: json::Object::new(),
        baseline: Vec::new(),
        rows: Vec::new(),
        seconds: None,
        mismatched: None,
        no_verdict: None,
    };
    let ran = rows(
        &mut runner,
        &selection,
        &scoped,
        &mut report,
        work,
        Instant::now(),
    );
    let seen = UNDER_PLANT.with(|held| std::mem::take(&mut held.borrow_mut().1));
    Planted {
        ran,
        planted,
        unweakened,
        plant,
        starts: starts.get(),
        seen,
    }
}

fn staged(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .expect("lists")
        .map(|entry| entry.expect("lists").path())
        .filter(|path| path.to_string_lossy().ends_with(".weaken"))
        .collect()
}

fn logged(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// A signal recorded after a row's first test ends and before its second starts ends the row: the second
/// test never starts, the first result stands in the progress, and the plant is written back.
#[test]
fn a_signal_between_a_rows_tests_starts_no_further_test_and_restores_the_plant() {
    let scratch = Scratch::new("weaken-between");
    let log = scratch.0.join("log");
    *BETWEEN_LOG.lock().expect("unpoisoned") = Some(log.clone());
    let Planted {
        ran,
        planted,
        unweakened,
        plant,
        starts,
        seen,
    } = planted_run(&scratch.0, &BETWEEN, between, None);
    assert_eq!(starts, 1, "one test of the row started");
    assert!(
        matches!(ran, Err(Halt::Interrupted(libc::SIGTERM))),
        "{ran:?}"
    );
    assert_ne!(plant, unweakened);
    assert_eq!(
        seen.len(),
        2,
        "the stand-in was asked for each test of the row"
    );
    assert!(
        seen.iter().all(|bytes| *bytes == plant),
        "each test found the plant in the scoped file"
    );
    assert_eq!(logged(&log), [FIRST]);
    let progress =
        json::parse(&fs::read_to_string(scratch.0.join("progress.json")).expect("reads"))
            .expect("parses");
    let Value::Object(progress) = progress else {
        panic!("the progress is an object");
    };
    assert_eq!(
        progress.get("active"),
        Some(&Value::String(Text::from(RUN_FENCE)))
    );
    let Some(Value::Object(rows)) = progress.get("rows") else {
        panic!("the progress holds rows");
    };
    let Some(Value::Object(record)) = rows.get(RUN_FENCE) else {
        panic!("the row's record stands");
    };
    let Some(Value::Array(results)) = record.get("results") else {
        panic!("the record holds results");
    };
    assert_eq!(results.len(), 1);
    assert_eq!(fs::read(&planted).expect("reads"), unweakened);
    assert_eq!(
        staged(planted.parent().expect("a parent")),
        Vec::<PathBuf>::new()
    );
}

/// A second signal recorded as the run turns from a stopped test to the restore leaves the restore whole:
/// the test's group got SIGTERM, and the scoped file holds its unweakened bytes with no staging file left.
#[test]
fn a_second_signal_as_the_restore_begins_still_restores_the_plant() {
    let scratch = Scratch::new("weaken-restore");
    *RESTORE_DIR.lock().expect("unpoisoned") = Some(scratch.0.clone());
    let work = scratch.0.join("work");
    fs::create_dir(&work).expect("made");
    let Planted {
        ran,
        planted,
        unweakened,
        plant,
        starts,
        seen,
    } = planted_run(&work, &RESTORE, restore, None);
    assert_eq!(starts, 2);
    assert!(
        matches!(ran, Err(Halt::Interrupted(libc::SIGTERM))),
        "{ran:?}"
    );
    assert_ne!(plant, unweakened);
    assert_eq!(
        seen.len(),
        2,
        "the stand-in was asked for each test of the row"
    );
    assert!(
        seen.iter().all(|bytes| *bytes == plant),
        "each test found the plant in the scoped file"
    );
    assert_eq!(RESTORE.deliveries(), 2);
    assert!(
        scratch.0.join("stopped").exists(),
        "the sleeping test got SIGTERM"
    );
    assert_eq!(logged(&scratch.0.join("log")).len(), 2);
    assert_eq!(fs::read(&planted).expect("reads"), unweakened);
    assert_eq!(
        staged(planted.parent().expect("a parent")),
        Vec::<PathBuf>::new()
    );
}

/// A plant replaces the one production occurrence of its find, whatever a test-only element before it
/// holds: the blanked element's multibyte code points keep the offsets of the raw text, and the copy of
/// the find inside the element stays; a find with no or two production occurrences is refused with its
/// count.
#[test]
fn a_plant_maps_its_find_back_to_the_raw_text() {
    let text = "#[cfg(test)]\nmod tests {\n    // é ü\n    fn t() { x.load(Acquire); }\n}\nfn a() { x.load(Acquire); }\n";
    let planted = plant_of(text, "x.load(Acquire)", "x.load(Relaxed)").expect("one occurrence");
    assert_eq!(
        planted,
        "#[cfg(test)]\nmod tests {\n    // é ü\n    fn t() { x.load(Acquire); }\n}\nfn a() { x.load(Relaxed); }\n"
    );
    assert_eq!(plant_of(text, "x.store(", "y"), Err(0));
    let twice = format!("{text}fn b() {{ x.load(Acquire); }}\n");
    assert_eq!(plant_of(&twice, "x.load(Acquire)", "y"), Err(2));
}

/// A run's seconds are its elapsed time rounded to a tenth as Python's `round` rounds a float: to the
/// nearest tenth, with a tie that the float cannot hold exactly going the way its stored value lies.
#[test]
fn seconds_round_to_a_tenth_as_python_rounds() {
    assert_eq!(seconds(Duration::from_millis(1240)), 1.2);
    assert_eq!(seconds(Duration::from_millis(1260)), 1.3);
    assert_eq!(seconds(Duration::from_millis(250)), 0.2);
    assert_eq!(seconds(Duration::from_millis(350)), 0.3);
}

/// `scoped_copy` is a copy under `scratch` that holds `f.rs` with `text`, the one scoped file, and a row
/// whose plant replaces `find` with `replace` there.
fn scoped_copy(scratch: &Path, text: &str, find: &str, replace: &str) -> (Scoped, json::Object) {
    let copy = scratch.join("copy");
    fs::create_dir(&copy).expect("made");
    fs::write(copy.join("f.rs"), text).expect("written");
    let name = Text::from("f.rs");
    let scoped = Scoped {
        copy,
        files: vec![name.clone()],
        originals: [(name.clone(), text.to_owned())].into(),
        digests: [(name, crate::python::hexdigest(text.as_bytes()))].into(),
    };
    let row = json::parse(&format!(
        r#"{{"id": "r", "path": "f.rs", "find": "{find}", "replace": "{replace}"}}"#
    ))
    .expect("parses");
    let Value::Object(row) = row else {
        panic!("an object");
    };
    (scoped, row)
}

const SCOPED: &str = "fn a() { x.load(Acquire); }\n";

/// A body that panics under the plant leaves the scoped file with its unweakened bytes and no staging
/// file, and the body's own panic reaches the caller.
#[test]
fn a_panic_under_the_plant_restores_the_file_and_resumes() {
    let scratch = Scratch::new("weaken-panic");
    let (scoped, row) = scoped_copy(&scratch.0, SCOPED, "x.load(Acquire)", "x.load(Relaxed)");
    let path = scratch.0.join("copy/f.rs");
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scoped.planted(&row, || {
            assert_eq!(
                fs::read_to_string(&path).expect("reads"),
                "fn a() { x.load(Relaxed); }\n"
            );
            panic!("the body's own panic")
        })
    }));
    let payload = caught.expect_err("the panic resumes");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"the body's own panic")
    );
    assert_eq!(fs::read_to_string(&path).expect("reads"), SCOPED);
    assert_eq!(staged(&scratch.0.join("copy")), Vec::<PathBuf>::new());
}

const FSIZE_ROLE: &str = "KESTRIKE_WEAKEN_PLANT_FSIZE_ROLE";
const FSIZE_STARTED: &str = "KESTRIKE_WEAKEN_PLANT_FSIZE_STARTED";

/// A plant whose staged write fails, here past the soft file size limit with SIGXFSZ ignored, reads as a
/// plant that changed: exit 4 with that sentence, the body never runs, and the file holds its unweakened
/// bytes, which fit the limit. The case runs in this test executable started again in that role, so the
/// limit binds no other case.
#[test]
fn a_plant_that_cannot_be_written_reads_as_a_changed_plant() {
    if started_again(FSIZE_STARTED).is_some() {
        let at = std::env::var_os(FSIZE_ROLE).expect("the role is given a directory");
        let (scoped, row) = scoped_copy(
            Path::new(&at),
            SCOPED,
            "x.load(Acquire)",
            "x.load(AcquireAndMore)",
        );
        let limit = libc::rlim_t::try_from(SCOPED.len()).expect("a length fits");
        // SAFETY: `signal` takes a signal number and a disposition constant and touches no memory of
        // the caller; `setrlimit` reads the limit record, which outlives the call.
        let set = unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let mut limits: libc::rlimit = std::mem::zeroed();
            libc::getrlimit(libc::RLIMIT_FSIZE, &mut limits);
            limits.rlim_cur = limit.min(limits.rlim_max);
            libc::setrlimit(libc::RLIMIT_FSIZE, &limits)
        };
        assert_eq!(set, 0, "the limit is set");
        let ran = std::cell::Cell::new(false);
        let ended = scoped.planted(&row, || {
            ran.set(true);
            Ok(())
        });
        let held = fs::read_to_string(scoped.copy.join("f.rs")).expect("reads");
        let ok = matches!(&ended, Err(Halt::Stop { code: 4, reason })
            if *reason == "the plant of f.rs changed while r's tests ran")
            && !ran.get()
            && held == SCOPED;
        eprintln!("{ended:?}, ran {}, held {held:?}", ran.get());
        std::process::exit(if ok { 0 } else { 3 });
    }
    let scratch = Scratch::new("weaken-fsize");
    let (status, start) = fsize_role(&scratch.0);
    assert_eq!(
        status.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    start.expect_taken();
}

fn fsize_role(at: &Path) -> (std::process::Output, Start) {
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_plant_that_cannot_be_written_reads_as_a_changed_plant";
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    command
        .args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(FSIZE_ROLE, at)
        .stdin(std::process::Stdio::null());
    let start = Start::of(&mut command, FSIZE_STARTED);
    let output = command.output().expect("the role runs");
    (output, start)
}

/// When the directory named by `FSIZE_ROLE` already contains `copy/`, the role exits with code 101
/// where `create_dir` reports that the entry exists. `copy/` keeps its one file with its bytes, and
/// `sentinel.txt` keeps its contents.
#[test]
fn the_plant_role_leaves_a_directory_it_did_not_make() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("weaken-fsize-kept");
    let sentinel = scratch.0.join("sentinel.txt");
    fs::write(&sentinel, "kept\n").expect("written");
    let copy = scratch.0.join("copy");
    fs::create_dir(&copy).expect("made");
    fs::write(copy.join("stood.txt"), "stood\n").expect("written");
    let held = fs::File::open(&copy).expect("the copy opens");
    let (role, start) = fsize_role(&scratch.0);
    let said = String::from_utf8_lossy(&role.stderr);
    assert_eq!(
        role.status.code(),
        Some(101),
        "the role fails at the taken copy: {said}"
    );
    assert!(
        said.contains("made: Os { code: 17, kind: AlreadyExists"),
        "the role fails at the taken copy: {said}"
    );
    start.expect_taken();
    assert_eq!(fs::read_to_string(&sentinel).expect("reads"), "kept\n");
    assert_eq!(names_in(&scratch.0), ["copy", "sentinel.txt"]);
    let (stood, found) = (
        held.metadata().expect("the held copy has a status"),
        fs::symlink_metadata(&copy).expect("the copy has a status"),
    );
    assert!(
        found.is_dir() && (found.dev(), found.ino()) == (stood.dev(), stood.ino()),
        "the directory that stood is the one at the copy's path"
    );
    assert_eq!(names_in(&copy), ["stood.txt"]);
    assert_eq!(
        fs::read_to_string(copy.join("stood.txt")).expect("reads"),
        "stood\n"
    );
}

#[test]
fn the_plant_role_runs_only_with_the_token_of_its_start() {
    for name in [
        "a_plant_that_cannot_be_written_reads_as_a_changed_plant",
        "the_plant_role_leaves_a_directory_it_did_not_make",
    ] {
        crate::restart::runs_its_own_rows(module_path!(), name, FSIZE_STARTED, &[FSIZE_ROLE], 1);
    }
}

/// A signal recorded before the report's last check leaves no `report.json` and no staging file and
/// ends as that signal's interruption; with none recorded the report is written whole.
#[test]
fn a_signal_recorded_before_the_report_s_rename_leaves_no_report() {
    let scratch = Scratch::new("weaken-report-gate");
    let path = scratch.0.join("report.json");
    let report = json::parse(r#"{"mismatched": [], "no verdict": []}"#).expect("parses");
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGHUP);
    let ended = publish_report(&path, &report, &interrupt);
    assert!(
        matches!(ended, Err(Halt::Interrupted(libc::SIGHUP))),
        "{ended:?}"
    );
    assert!(!path.exists());
    assert_eq!(staged(&scratch.0), Vec::<PathBuf>::new());
    let quiet = Interrupt::new();
    publish_report(&path, &report, &quiet).expect("the report is written");
    assert_eq!(
        fs::read_to_string(&path).expect("reads"),
        format!("{}\n", json::indented_in_order(&report))
    );
    assert_eq!(staged(&scratch.0), Vec::<PathBuf>::new());
}

/// A signal recorded once the handlers stand turns a refusal or a failed step into that signal's
/// interruption, an interruption keeps its own signal, and with no signal a halt stays as it is.
#[test]
fn a_recorded_signal_settles_any_halt_as_its_interruption() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGHUP);
    interrupt.record(libc::SIGTERM);
    assert!(matches!(
        settled(Halt::stop(2, "refused"), &interrupt),
        Halt::Interrupted(libc::SIGHUP)
    ));
    assert!(matches!(
        settled(Halt::failed("failed"), &interrupt),
        Halt::Interrupted(libc::SIGHUP)
    ));
    assert!(matches!(
        settled(Halt::Interrupted(libc::SIGINT), &interrupt),
        Halt::Interrupted(libc::SIGINT)
    ));
    let quiet = Interrupt::new();
    assert!(matches!(
        settled(Halt::stop(3, "red"), &quiet),
        Halt::Stop { code: 3, .. }
    ));
}

/// When `copy/verification` links to a directory outside `copy`, `seed` panics and preserves the
/// external catalog's bytes and inode.
#[test]
fn seed_fails_at_a_linked_parent_and_the_catalog_it_reaches_stays() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("weaken-seed-link");
    let (copy, outside) = (scratch.0.join("copy"), scratch.0.join("outside"));
    fs::create_dir(&copy).expect("made");
    fs::create_dir_all(outside.join("orderings")).expect("made");
    let reached = outside.join("orderings/expected.json");
    let unreadable = b"\xff".to_vec();
    fs::write(&reached, &unreadable).expect("written");
    let inode = fs::metadata(&reached).expect("stats").ino();
    std::os::unix::fs::symlink(&outside, copy.join("verification")).expect("linked");
    let refused = std::panic::catch_unwind(|| seed(&copy, None)).expect_err("seed fails");
    assert_eq!(
        refused.downcast_ref::<String>(),
        Some(&format!(
            "{} is no directory",
            copy.join("verification").display()
        )),
        "seed fails at the linked parent, ahead of its read"
    );
    assert_eq!(fs::read(&reached).expect("reads"), unreadable);
    assert_eq!(fs::metadata(&reached).expect("stats").ino(), inode);
    assert_eq!(names_in(&outside.join("orderings")), ["expected.json"]);
    assert_eq!(names_in(&copy), ["verification"]);
}

thread_local! {
    static UNREACHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn unreached(
    _: &Launch<'_>,
    _: &[OsString],
    _: &Path,
    _: Option<&[(OsString, OsString)]>,
    _: Duration,
    _: &Path,
) -> Result<(Option<i32>, f64), Halt> {
    UNREACHED.with(|calls| calls.set(calls.get() + 1));
    Err(Halt::failed("a test started"))
}

fn head_blob(name: &str) -> Vec<u8> {
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(top())
            .args(args)
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        output.stdout
    };
    let listed = git(&["ls-tree", "HEAD", "--", name]);
    assert!(
        listed.starts_with(b"100644 blob ") || listed.starts_with(b"100755 blob "),
        "{name} is a regular file at HEAD"
    );
    git(&["show", &format!("HEAD:{name}")])
}

/// When the seeded catalog names a file outside the copy as the row's file, `planted_run` panics at the
/// check's refusal. The outside file keeps its bytes and its inode, and `unreached` counts zero calls.
#[test]
fn a_catalog_that_names_a_file_outside_the_copy_is_refused_before_the_plant() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new("weaken-outside");
    let committed = String::from_utf8(head_blob(CATALOG)).expect("UTF-8");
    let committed = json::parse(&committed).expect("parses");
    let Some(Value::Array(rows)) = super::json_path(&committed, &["rows"]) else {
        panic!("the catalog lists rows");
    };
    let row = rows
        .iter()
        .find_map(|row| match row {
            Value::Object(row) if row.get("id") == Some(&Value::String(Text::from(RUN_FENCE))) => {
                Some(row)
            }
            _ => None,
        })
        .expect("the row stands");
    let member = |key: &str| crate::python::str_of(row.get(key).expect("a member")).to_string();
    let held = head_blob(&member("path"));
    let plant = plant_of(
        std::str::from_utf8(&held).expect("UTF-8"),
        &member("find"),
        &member("replace"),
    )
    .expect("the row's plant changes the outside file");
    assert_ne!(plant.as_bytes(), held);
    let outside = scratch.0.join("outside.rs");
    fs::write(&outside, &held).expect("written");
    let inode = fs::metadata(&outside).expect("stats").ino();
    let work = scratch.0.join("work");
    fs::create_dir(&work).expect("made");
    let interrupt = Interrupt::new();
    UNREACHED.with(|calls| calls.set(0));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        planted_run(&work, &interrupt, unreached, Some(&outside)).ran
    }))
    .expect_err("the check refuses the catalog");
    let refused = refused.downcast_ref::<String>().expect("a message");
    assert!(
        refused.starts_with("check refuses the copy's catalog: "),
        "{refused}"
    );
    let named = format!(
        "{{'refusal': 'scope file', 'message': '{} is listed and the kernel package includes no \
         production file there'}}",
        outside.display()
    );
    assert!(refused.contains(&named), "{refused}");
    assert_eq!(UNREACHED.with(std::cell::Cell::get), 0);
    assert_eq!(fs::read(&outside).expect("reads"), held);
    assert_eq!(fs::metadata(&outside).expect("stats").ino(), inode);
    assert_eq!(names_in(&scratch.0), ["outside.rs", "work"]);
}

/// A panic payload whose drop panics: with a text payload, or where `nested` with a payload of its own
/// kind whose drop panics with a text payload.
struct Bomb {
    nested: bool,
}

impl Drop for Bomb {
    fn drop(&mut self) {
        if self.nested {
            std::panic::panic_any(Bomb { nested: false })
        }
        panic!("the payload's own drop panics");
    }
}

/// The payload of the body's panic under the plant.
#[derive(Clone, Copy, Debug)]
enum Payload {
    Text,
    Bomb,
    NestedBomb,
}

/// `refused_under_panic` runs `scoped.planted` with a body that checks the plant is in place, runs
/// `spoil`, and panics with `payload`. It returns the call's end once the body has reached its panic.
fn refused_under_panic(
    scoped: &Scoped,
    row: &json::Object,
    payload: Payload,
    spoil: impl FnOnce(),
) -> Result<(), Halt> {
    let path = scoped.copy.join("f.rs");
    let reached = std::cell::Cell::new(false);
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scoped.planted(row, || {
            let planted = fs::read_to_string(&path).expect("reads");
            if planted != "fn a() { x.load(Relaxed); }\n" {
                return Err(Halt::failed("the body ran with no plant in place"));
            }
            spoil();
            reached.set(true);
            match payload {
                Payload::Text => panic!("the body's own panic"),
                Payload::Bomb => std::panic::panic_any(Bomb { nested: false }),
                Payload::NestedBomb => std::panic::panic_any(Bomb { nested: true }),
            }
        })
    }))
    .expect("the restore's refusal outranks the panic");
    assert!(reached.get(), "the body reached its panic: {ended:?}");
    ended
}

/// A panic of the body under a plant that changed ends with the restore's refusal of exit 4 and the
/// unweakened file in place, for each payload: a text, one whose drop panics with a text, and one whose
/// drop panics with a payload whose drop panics in turn.
#[test]
fn a_panic_under_a_plant_that_changed_ends_with_the_restore_s_refusal() {
    for payload in [Payload::Text, Payload::Bomb, Payload::NestedBomb] {
        let scratch = Scratch::new("weaken-panic-moved");
        let (scoped, row) = scoped_copy(&scratch.0, SCOPED, "x.load(Acquire)", "x.load(Relaxed)");
        let path = scratch.0.join("copy/f.rs");
        let ended = refused_under_panic(&scoped, &row, payload, || {
            fs::write(&path, "fn a() {}\n").expect("written");
        });
        assert!(
            matches!(&ended, Err(Halt::Stop { code: 4, reason })
                if *reason == "the plant of f.rs changed while r's tests ran"),
            "{payload:?}: {ended:?}"
        );
        assert_eq!(fs::read_to_string(&path).expect("reads"), SCOPED);
        assert_eq!(staged(&scratch.0.join("copy")), Vec::<PathBuf>::new());
    }
}

#[test]
fn a_panic_under_a_plant_ends_with_a_failed_write_back_or_a_drifted_file() {
    let scratch = Scratch::new("weaken-panic-blocked");
    let (scoped, row) = scoped_copy(&scratch.0, SCOPED, "x.load(Acquire)", "x.load(Relaxed)");
    let path = scratch.0.join("copy/f.rs");
    let ended = refused_under_panic(&scoped, &row, Payload::Text, || {
        fs::remove_file(&path).expect("removed");
        fs::create_dir(&path).expect("made");
    });
    let written_back = "the unweakened f.rs cannot be written back after r's tests: ";
    assert!(
        matches!(&ended, Err(Halt::Stop { code: 4, reason })
            if reason.to_string().starts_with(written_back)),
        "{ended:?}"
    );
    assert!(path.is_dir());
    assert_eq!(staged(&scratch.0.join("copy")), Vec::<PathBuf>::new());
    let scratch = Scratch::new("weaken-panic-drift");
    let (mut scoped, row) = scoped_copy(&scratch.0, SCOPED, "x.load(Acquire)", "x.load(Relaxed)");
    let other = scratch.0.join("copy/g.rs");
    fs::write(&other, "fn g() {}\n").expect("written");
    let name = Text::from("g.rs");
    scoped.files.push(name.clone());
    scoped
        .originals
        .insert(name.clone(), "fn g() {}\n".to_owned());
    scoped
        .digests
        .insert(name, crate::python::hexdigest(b"fn g() {}\n"));
    let ended = refused_under_panic(&scoped, &row, Payload::Text, || {
        fs::write(&other, "fn g() { drifted(); }\n").expect("written");
    });
    assert!(
        matches!(&ended, Err(Halt::Stop { code: 4, reason })
            if *reason == "the scoped files ['g.rs'] differ from the unweakened copy after a restore"),
        "{ended:?}"
    );
    assert_eq!(
        fs::read_to_string(scratch.0.join("copy/f.rs")).expect("reads"),
        SCOPED
    );
}

/// Where a `Signalled` writer records SIGTERM and where it fails.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Never,
    Write,
    Flush,
}

struct Signalled<'a> {
    interrupt: &'a Interrupt,
    records: At,
    refuses: At,
    taken: Vec<u8>,
}

impl Signalled<'_> {
    fn step(&self, at: At) -> std::io::Result<()> {
        if self.records == at {
            self.interrupt.record(libc::SIGTERM);
        }
        if self.refuses == at {
            return Err(std::io::Error::from_raw_os_error(libc::EPIPE));
        }
        Ok(())
    }
}

impl std::io::Write for Signalled<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.step(At::Write)?;
        self.taken.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.step(At::Flush)
    }
}

#[test]
fn a_signal_recorded_as_the_result_line_is_written_ends_as_its_interruption() {
    let report = json::parse(r#"{"mismatched": ["a"], "no verdict": []}"#).expect("parses");
    let path = Path::new("/work/report.json");
    let line = "{\"report\": \"/work/report.json\", \"mismatched\": [\"a\"], \"no verdict\": []}\n";
    #[rustfmt::skip]
    let rows: [(At, At, Result<u8, i32>, &str); 7] = [
        (At::Never, At::Never, Ok(1), line),
        (At::Never, At::Write, Ok(UNANNOUNCED), ""),
        (At::Never, At::Flush, Ok(UNANNOUNCED), line),
        (At::Write, At::Never, Err(libc::SIGTERM), line),
        (At::Write, At::Write, Err(libc::SIGTERM), ""),
        (At::Flush, At::Never, Err(libc::SIGTERM), line),
        (At::Flush, At::Flush, Err(libc::SIGTERM), line),
    ];
    for (at, (records, refuses, wanted, taken)) in rows.into_iter().enumerate() {
        let interrupt = Interrupt::new();
        let mut out = Signalled {
            interrupt: &interrupt,
            records,
            refuses,
            taken: Vec::new(),
        };
        let ended = match announce(path, &report, 1, &interrupt, &mut out) {
            Ok(code) => Ok(code),
            Err(Halt::Interrupted(signal)) => Err(signal),
            Err(other) => panic!("row {at}: {other:?}"),
        };
        assert_eq!(ended, wanted, "row {at}");
        assert_eq!(
            String::from_utf8(out.taken).expect("UTF-8"),
            taken,
            "row {at}"
        );
    }
}

#[test]
fn a_signal_recorded_after_the_report_is_staged_leaves_the_report_that_stood() {
    let scratch = Scratch::new("weaken-report-staged");
    let path = scratch.0.join("report.json");
    fs::write(&path, "before\n").expect("written");
    let report = json::parse(r#"{"mismatched": [], "no verdict": []}"#).expect("parses");
    let interrupt = Interrupt::new();
    let whole = std::cell::Cell::new(false);
    let ended = report_through(&path, &report, &interrupt, |path, data, gate| {
        super::save_through(path, data, &|rename| {
            whole.set(staged(&scratch.0).len() == 1);
            interrupt.record(libc::SIGHUP);
            gate(rename)
        })
    });
    assert!(whole.get(), "the gate ran with the staging file written");
    assert!(
        matches!(ended, Err(Halt::Interrupted(libc::SIGHUP))),
        "{ended:?}"
    );
    assert_eq!(fs::read_to_string(&path).expect("reads"), "before\n");
    assert_eq!(names_in(&scratch.0), ["report.json"]);
}

/// The check's reader makes one backing read of each path, a failed one included, and gives that
/// read's result on every later request of the path: the second request of a path whose first read
/// failed fails with the same kind and text, though the backing reader would now give a text.
#[test]
fn the_check_s_reader_keeps_the_first_result_of_each_path() {
    let calls = std::cell::RefCell::new(Vec::new());
    let read = |path: &str| {
        calls.borrow_mut().push(path.to_owned());
        match (path, calls.borrow().len()) {
            ("gone", 1) => Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "unreadable",
            )),
            (path, call) => Source::of(format!("{path} at read {call}").as_bytes()),
        }
    };
    let recorded = Recorded {
        read: &read,
        seen: std::cell::RefCell::new(super::Checked::new()),
    };
    let failed = |result: std::io::Result<String>| {
        let error = result.expect_err("the first read failed");
        (error.kind(), error.to_string())
    };
    let refused = (
        std::io::ErrorKind::PermissionDenied,
        "unreadable".to_owned(),
    );
    assert_eq!(failed(recorded.read("gone")), refused);
    for _ in 0..2 {
        assert_eq!(
            recorded.read(CATALOG).expect("reads"),
            format!("{CATALOG} at read 2")
        );
    }
    assert_eq!(failed(recorded.read("gone")), refused);
    assert_eq!(*calls.borrow(), ["gone", CATALOG]);
    let seen = recorded.seen.into_inner();
    let kept = Source::of(format!("{CATALOG} at read 2").as_bytes()).expect("UTF-8");
    assert_eq!(seen.get(CATALOG), Some(&Ok(kept)));
    let (kind, text) = refused;
    assert_eq!(seen.get("gone"), Some(&Err(Failure::Other(kind, text))));
    assert_eq!(seen.len(), 2);
}

/// A reader that gives a model file a second text, with each panic line moved down by one, reaches the
/// check and the run through one read of that file: the check accepts the seeded catalog, the file's
/// first text is the one text the reader handed out for it, and the model the run judges the entry's
/// test against is that text.
#[test]
fn a_model_file_that_changes_between_reads_is_judged_from_the_text_the_check_read() {
    let scratch = Scratch::new("weaken-model-twice");
    fs::create_dir(scratch.0.join("copy")).expect("made");
    fs::create_dir(scratch.0.join("evidence")).expect("made");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let runner = Runner::new(&top(), &scratch.0, Vec::new(), &launch).expect("the copy is made");
    seed(&runner.copy, None);
    let test = Text::from(FIRST);
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let (path, first) =
        crate::orderings::sources::module_file(&name, &runner.copy, &|path| runner.read(path))
            .expect("inside the copy")
            .expect("the model stands");
    let moved = format!("// a line that moves each panic\n{first}");
    let given = std::cell::RefCell::new(Vec::new());
    let read = |asked: &str| {
        let text = runner.read(asked)?;
        if asked != path {
            return Source::of(text.as_bytes());
        }
        let text = if given.borrow().is_empty() {
            text
        } else {
            moved.clone()
        };
        given.borrow_mut().push(text.clone());
        Source::of(text.as_bytes())
    };
    let (catalog, _, models) = match checked_catalog(&read, &runner.copy) {
        Ok(checked) => checked,
        Err(halt) => panic!("the check accepts the seeded catalog: {halt:?}"),
    };
    runner
        .remember_models(&catalog, &models)
        .expect("remembered");
    assert_eq!(
        *given.borrow(),
        std::slice::from_ref(&first),
        "one read of {path}"
    );
    assert_eq!(
        runner.model(&test).expect("inside the copy"),
        Some((path, first))
    );
}

/// The check's reader keeps a refusal of a path outside the checkout as that refusal, and so does the
/// reader of the check's recorded reads. The backing reader refuses the first candidate file of a
/// module of [`FIRST`]'s path while the second stands readable in the copy: the model lookup through
/// the check's reader ends with the refusal at the first request and at a second, the backing reader
/// is asked once for each path and never for the second candidate, and the lookup through the reader
/// of the recorded reads ends with the same refusal. In the control the backing reader refuses nothing,
/// and each lookup asks for the second candidate and finds the model. The reader of the recorded reads
/// fails on a path the check did not read, so it reads no file of the copy.
#[test]
fn the_check_s_reader_keeps_a_refusal_of_a_path_outside_the_checkout() {
    const REFUSED: &str = "crates/kestrike/src/storage.rs";
    const LATER: &str = "crates/kestrike/src/storage/mod.rs";
    const MODEL: &str = "crates/kestrike/src/storage/fill_model.rs";
    let scratch = Scratch::new("weaken-recorded-outside");
    fs::create_dir(scratch.0.join("copy")).expect("made");
    fs::create_dir(scratch.0.join("evidence")).expect("made");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let runner = Runner::new(&top(), &scratch.0, Vec::new(), &launch).expect("the copy is made");
    let test = Text::from(FIRST);
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let refusal = Outside::textless(REFUSED.to_owned());
    let named = |read: &dyn Fn(&str) -> std::io::Result<String>| {
        crate::orderings::sources::module_file(&name, &runner.copy, read)
            .map(|found| found.map(|(name, _)| name))
    };
    for refuses in [true, false] {
        let calls = std::cell::RefCell::new(Vec::new());
        let read = |path: &str| {
            calls.borrow_mut().push(path.to_owned());
            if refuses && path == REFUSED {
                return Err(refusal.clone().into_error());
            }
            runner.source(path)
        };
        let recorded = Recorded {
            read: &read,
            seen: std::cell::RefCell::new(super::Checked::new()),
        };
        let wanted = if refuses {
            Err(crate::orderings::sources::Unread::Outside(refusal.clone()))
        } else {
            Ok(Some(MODEL.to_owned()))
        };
        for request in 0..2 {
            let found = named(&|path| recorded.read(path));
            assert_eq!(found, wanted, "request {request}");
        }
        if refuses {
            let error = recorded.read(REFUSED).expect_err("the refusal is kept");
            assert_eq!(Outside::of(&error), Some(&refusal));
        }
        let mut asked = calls.borrow().clone();
        assert_eq!(
            asked.iter().any(|path| path == LATER),
            !refuses,
            "refuses {refuses}: {asked:?}"
        );
        let requests = asked.len();
        asked.sort();
        asked.dedup();
        assert_eq!(asked.len(), requests, "one backing call a path: {asked:?}");
        let seen = recorded.seen.into_inner();
        let replay = replaying(&seen);
        assert_eq!(named(&replay), wanted, "refuses {refuses}");
        if refuses {
            let error = replay(REFUSED).expect_err("the refusal is replayed");
            assert_eq!(Outside::of(&error), Some(&refusal));
        }
        assert_eq!(calls.borrow().len(), requests, "the replay reads no file");
        let unread =
            replay("crates/kestrike/src/instrument.rs").expect_err("the check did not read it");
        assert_eq!(
            (unread.kind(), unread.to_string()),
            (
                std::io::ErrorKind::Other,
                "the copy's check did not read crates/kestrike/src/instrument.rs".to_owned()
            )
        );
    }
}

/// The models the run remembers are the texts the check read. The model file of [`FIRST`] is written
/// over in the copy, with each panic line moved down by one, between the copy's check and the lookup of
/// the models: the model the run judges the entry's test against is the text the check read.
#[test]
fn a_model_file_written_over_behind_the_check_is_judged_from_the_text_the_check_read() {
    let scratch = Scratch::new("weaken-model-written-over");
    fs::create_dir(scratch.0.join("copy")).expect("made");
    fs::create_dir(scratch.0.join("evidence")).expect("made");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let runner = Runner::new(&top(), &scratch.0, Vec::new(), &launch).expect("the copy is made");
    seed(&runner.copy, None);
    let test = Text::from(FIRST);
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let (path, first) =
        crate::orderings::sources::module_file(&name, &runner.copy, &|path| runner.read(path))
            .expect("inside the copy")
            .expect("the model stands");
    let (catalog, _, models) = match checked_catalog(&|path| runner.source(path), &runner.copy) {
        Ok(checked) => checked,
        Err(halt) => panic!("the check accepts the seeded catalog: {halt:?}"),
    };
    let moved = format!("// a line that moves each panic\n{first}");
    fs::write(runner.copy.join(&path), &moved).expect("written over");
    assert_eq!(runner.read(&path).expect("reads"), moved);
    runner
        .remember_models(&catalog, &models)
        .expect("remembered");
    assert_eq!(
        runner.model(&test).expect("inside the copy"),
        Some((path, first))
    );
}

/// `accepted` makes a copy of this checkout's `HEAD` under `scratch`, seeds its catalog as [`seed`]
/// says and returns the copy's runner.
fn accepted<'l>(scratch: &Scratch, launch: &'l Launch<'l>) -> Runner<'l> {
    fs::create_dir(scratch.0.join("copy")).expect("made");
    fs::create_dir(scratch.0.join("evidence")).expect("made");
    let runner = Runner::new(&top(), &scratch.0, Vec::new(), launch).expect("the copy is made");
    seed(&runner.copy, None);
    runner
}

/// The catalog, the recorded reads and the model sources of the check of `runner`'s copy, which the
/// check accepts.
fn checked_copy(runner: &Runner<'_>) -> (Value, super::Checked, Models) {
    match checked_catalog(&|path| runner.source(path), &runner.copy) {
        Ok(checked) => checked,
        Err(halt) => panic!("the check accepts the seeded catalog: {halt:?}"),
    }
}

/// The model a `kill` or an `unrun` test is judged against is the one the check held the test to,
/// whatever its module path leads to by the time the run remembers it. Between the copy's check and
/// the remembering, the directory `storage` on [`FIRST`]'s module path gives way to a link to another
/// directory of the copy, whose `mod.rs` declares `fill_model` and whose `fill_model.rs` holds each
/// panic one line lower: a lookup that walks the module path then finds that other text under the
/// same file name, and the model the run remembers is the name and the text the check read.
#[test]
fn a_directory_link_that_turns_behind_the_check_leaves_the_model_the_check_read() {
    let scratch = Scratch::new("weaken-model-turned");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let runner = accepted(&scratch, &launch);
    let test = Text::from(FIRST);
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let walked = || {
        crate::orderings::sources::module_file(&name, &runner.copy, &|path| runner.read(path))
            .expect("inside the copy")
            .expect("the model stands")
    };
    let (path, first) = walked();
    let (catalog, _, models) = checked_copy(&runner);
    let moved = format!("// a line that moves each panic\n{first}");
    let source = runner.copy.join("crates/kestrike/src");
    fs::create_dir(source.join("storage-turned")).expect("made");
    fs::write(source.join("storage-turned/mod.rs"), "mod fill_model;\n").expect("written");
    fs::write(source.join("storage-turned/fill_model.rs"), &moved).expect("written");
    fs::rename(source.join("storage"), source.join("storage-held")).expect("moved aside");
    std::os::unix::fs::symlink("storage-turned", source.join("storage")).expect("linked");
    assert_eq!(
        walked(),
        (path.clone(), moved),
        "the module path now leads to the other text"
    );
    runner
        .remember_models(&catalog, &models)
        .expect("remembered");
    assert_eq!(
        runner.model(&test).expect("inside the copy"),
        Some((path, first))
    );
}

/// What a [`Fifo`]'s writer has seen: whether a reader opened the FIFO after its first reader had
/// closed it, and the error that ended the writer, if one did.
#[derive(Default)]
struct Served {
    again: bool,
    failed: Option<String>,
    stop: bool,
}

/// A FIFO whose one writer gives `first` to the first reader that opens it and `second` to each reader
/// that opens it once the first has closed it. A reader that opens it sooner than the writer has seen
/// the first one gone reads an empty text, so every reader returns. The drop stops the writer, opening
/// the FIFO for reading without blocking to release a writer that still waits for its first reader.
struct Fifo {
    path: PathBuf,
    served: std::sync::Arc<Mutex<Served>>,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl Fifo {
    fn new(path: &Path, first: Vec<u8>, second: Vec<u8>) -> Self {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        crate::red_green::evidence::tests::mkfifo(path);
        let served = std::sync::Arc::new(Mutex::new(Served::default()));
        let writer = std::thread::spawn({
            let (path, served) = (path.to_owned(), served.clone());
            move || {
                let state = || served.lock().expect("unpoisoned");
                let given = fs::OpenOptions::new()
                    .write(true)
                    .open(&path)
                    .and_then(|mut end| end.write_all(&first));
                if let Err(error) = given {
                    state().failed = Some(format!("the first reader: {error}"));
                    return;
                }
                let mut alone = false;
                while !state().stop {
                    let probe = fs::OpenOptions::new()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(&path);
                    match probe {
                        Err(error) if error.raw_os_error() == Some(libc::ENXIO) => alone = true,
                        Err(error) => {
                            state().failed = Some(format!("a later reader: {error}"));
                            return;
                        }
                        Ok(mut end) if alone => {
                            state().again = true;
                            let _ = end.write_all(&second);
                        }
                        Ok(_) => {}
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        });
        Self {
            path: path.to_owned(),
            served,
            writer: Some(writer),
        }
    }

    /// `(again, failed)` of [`Served`] at this moment.
    fn seen(&self) -> (bool, Option<String>) {
        let served = self.served.lock().expect("unpoisoned");
        (served.again, served.failed.clone())
    }
}

impl Drop for Fifo {
    fn drop(&mut self) {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        if let Ok(mut served) = self.served.lock() {
            served.stop = true;
        }
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.path);
        if let (Ok(mut reader), Some(writer)) = (reader, self.writer.take()) {
            let mut taken = [0; 4096];
            while !writer.is_finished() {
                let _ = reader.read(&mut taken);
                std::thread::yield_now();
            }
            let _ = writer.join();
        }
    }
}

/// The GenMC declaration a run keeps is the text its check read, with no second read of the file: the
/// copy's declaration is a FIFO that gives the committed declaration to its first reader, the check,
/// and an empty object to a reader after it. The run's steps behind the check, with the reader the
/// run gives them, succeed for every row, the FIFO has had no second reader by the end of the check or
/// of those steps, and the text recorded for the declaration is the committed one.
#[test]
fn a_declaration_that_can_be_read_once_is_prepared_from_the_text_the_check_read() {
    use crate::orderings::check::GENMC;
    let scratch = Scratch::new("weaken-declaration-once");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = accepted(&scratch, &launch);
    let path = runner.copy.join(GENMC);
    let committed = fs::read(&path).expect("reads");
    fs::remove_file(&path).expect("removed");
    let declaration = Fifo::new(&path, committed.clone(), b"{}".to_vec());
    let checked = checked_copy(&runner);
    assert_eq!(declaration.seen(), (false, None), "behind the check");
    let selected = selected_from(&mut runner, &checked, &[]);
    assert_eq!(declaration.seen(), (false, None), "behind the selection");
    if let Err(halt) = selected {
        panic!("the declaration the check read is prepared: {halt:?}");
    }
    let kept = recorded(&checked.1, GENMC).expect("recorded");
    assert_eq!(kept.text.as_bytes(), committed);
}

/// `refusal` is the reason of the refusal of exit 2 that the run's steps behind the check `checked`
/// end with for `RUN_FENCE`.
fn refusal(
    runner: &mut Runner<'_>,
    checked: &(Value, super::Checked, Models),
    what: &str,
) -> String {
    match selected_from(runner, checked, &[Text::from(RUN_FENCE)]) {
        Err(Halt::Stop { code: 2, reason }) => reason.to_string(),
        Err(other) => panic!("{what}: a refusal of exit 2, not {other:?}"),
        Ok(_) => panic!("{what}: the selection is refused"),
    }
}

/// The scoped files of a run are the files the check read. A scoped file's text, its digest and its
/// fitness for a text restore are those of the check's one read, and at the selection the bytes the
/// copy holds are compared with that digest. The copy as the check read it is selected, a scoped file
/// with CR LF line endings that no selected row plants included: its text has line feeds, its digest
/// is that of its bytes, and no file has drifted. A scoped file written over behind the check ends the
/// selection with the refusal of exit 2 that names it: the file the selected row plants or another,
/// with another text, with its own text under other line endings, or with bytes that are no UTF-8. Two
/// such files are named in code point order, which their catalog order reverses. A planted file the
/// check read with CR LF line endings ends the selection with the refusal of a text restore.
#[test]
fn a_scoped_file_written_over_behind_the_check_is_refused_by_name() {
    const WORD: &str = "crates/kestrike/src/storage/word.rs";
    const SEQUENCE: &str = "crates/kestrike/src/index/sequence.rs";
    const CREDIT: &str = "crates/kestrike/src/storage/credit.rs";
    let scratch = Scratch::new("weaken-scoped-written-over");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = accepted(&scratch, &launch);
    let copy = runner.copy.clone();
    let lines = fs::read_to_string(copy.join(CREDIT)).expect("reads");
    let returns = lines.replace('\n', "\r\n");
    fs::write(copy.join(CREDIT), &returns).expect("written");
    let checked = checked_copy(&runner);
    let (selection, scoped) = match selected_from(&mut runner, &checked, &[Text::from(RUN_FENCE)]) {
        Ok(selected) => selected,
        Err(halt) => panic!("the copy the check read is selected: {halt:?}"),
    };
    let planted = match selection.rows[0].get("path") {
        Some(Value::String(path)) => path.to_string(),
        other => panic!("the row names its path: {other:?}"),
    };
    let listed: Vec<String> = scoped.files.iter().map(ToString::to_string).collect();
    let at = |name: &str| listed.iter().position(|listed| listed == name);
    assert!(at(WORD) < at(SEQUENCE), "the catalog lists {WORD} first");
    assert!(![WORD, SEQUENCE, CREDIT].contains(&planted.as_str()));
    for name in &scoped.files {
        let bytes = fs::read(copy.join(name.to_string())).expect("reads");
        let text = String::from_utf8(bytes.clone()).expect("UTF-8");
        assert_eq!(
            scoped.originals.get(name),
            Some(&text.replace("\r\n", "\n")),
            "{name}"
        );
        assert_eq!(
            scoped.digests.get(name),
            Some(&crate::python::hexdigest(&bytes)),
            "{name}"
        );
    }
    assert_eq!(scoped.originals.get(&Text::from(CREDIT)), Some(&lines));
    assert_eq!(scoped.drifted().expect("digests read"), Vec::<Text>::new());
    let differ = |names: &str| {
        format!("the scoped files [{names}] differ from the bytes the copy's check read")
    };
    for name in [planted.as_str(), WORD] {
        let path = copy.join(name);
        let held = fs::read(&path).expect("reads");
        let text = String::from_utf8(held.clone()).expect("UTF-8");
        let rows: [(&str, Vec<u8>); 3] = [
            (
                "another text",
                format!("// written behind the check\n{text}").into_bytes(),
            ),
            (
                "other line endings",
                text.replace('\n', "\r\n").into_bytes(),
            ),
            ("no UTF-8", b"\xff".to_vec()),
        ];
        for (what, bytes) in rows {
            fs::write(&path, bytes).expect("written over");
            let what = format!("{name} with {what}");
            assert_eq!(
                refusal(&mut runner, &checked, &what),
                differ(&format!("'{name}'")),
                "{what}"
            );
        }
        fs::write(&path, held).expect("written back");
    }
    let held = [WORD, SEQUENCE].map(|name| fs::read(copy.join(name)).expect("reads"));
    for name in [WORD, SEQUENCE] {
        fs::write(copy.join(name), "// written behind the check\n").expect("written over");
    }
    assert_eq!(
        refusal(&mut runner, &checked, "two files"),
        differ(&format!("'{SEQUENCE}', '{WORD}'"))
    );
    for (name, held) in [WORD, SEQUENCE].into_iter().zip(held) {
        fs::write(copy.join(name), held).expect("written back");
    }
    let text = fs::read_to_string(copy.join(&planted)).expect("reads");
    fs::write(copy.join(&planted), text.replace('\n', "\r\n")).expect("written");
    let read_so = checked_copy(&runner);
    assert_eq!(
        refusal(&mut runner, &read_so, "a planted file read with CR LF"),
        format!(
            "the scoped files ['{planted}'] hold line endings a text restore cannot reproduce byte \
             for byte"
        )
    );
}

/// The Rust sources under `directory`, each relative to `top`, links aside.
fn rust_sources(top: &Path, directory: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("lists") {
        let entry = entry.expect("lists");
        let kind = entry.file_type().expect("a type");
        let path = entry.path();
        if kind.is_dir() {
            rust_sources(top, &path, found);
        } else if kind.is_file() && path.extension().is_some_and(|suffix| suffix == "rs") {
            let relative = path.strip_prefix(top).expect("under the top");
            found.push(relative.to_str().expect("UTF-8").to_owned());
        }
    }
}

/// The check of a run's copy asks its reader once for each path, and the run's steps behind the check
/// read no checked text from the copy. The reader the check is given counts each request: the walk of
/// the crate's sources asks it for every Rust source under `crates/kestrike/src`, a source that holds
/// no path attribute included, the catalog, the GenMC declaration and each scoped file are among the
/// paths asked, and no path is asked twice, though the classification reads each path holder after
/// the walk. The catalog, the declaration and the model file of [`FIRST`] are then removed from the
/// copy, and the run's steps behind the check succeed for every row and remember the model the check
/// read. The count is of the reader's requests: the comparison of each scoped file's bytes with its
/// recorded digest, and the listing of the kernel package, read the copy apart from it.
#[test]
fn the_check_asks_its_reader_once_for_each_path_and_the_run_reads_no_checked_text_again() {
    use crate::orderings::check::GENMC;
    let scratch = Scratch::new("weaken-one-read");
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let mut runner = accepted(&scratch, &launch);
    let copy = runner.copy.clone();
    let test = Text::from(FIRST);
    let name = crate::orderings::check::lookup_name(&test).expect("a lookup name");
    let model = crate::orderings::sources::module_file(&name, &copy, &|path| runner.read(path))
        .expect("inside the copy")
        .expect("the model stands");
    let asked = std::cell::RefCell::new(std::collections::BTreeMap::<String, usize>::new());
    let read = |path: &str| {
        *asked.borrow_mut().entry(path.to_owned()).or_default() += 1;
        runner.source(path)
    };
    let checked = match checked_catalog(&read, &copy) {
        Ok(checked) => checked,
        Err(halt) => panic!("the check accepts the seeded catalog: {halt:?}"),
    };
    let asked = asked.into_inner();
    let again: Vec<_> = asked.iter().filter(|(_, count)| **count != 1).collect();
    assert_eq!(again, [], "a path with a second backing read");
    let mut sources = Vec::new();
    rust_sources(&copy, &copy.join("crates/kestrike/src"), &mut sources);
    assert!(
        sources.len() > 100,
        "the crate's sources: {}",
        sources.len()
    );
    let unasked: Vec<_> = sources
        .iter()
        .filter(|path| !asked.contains_key(*path))
        .collect();
    assert_eq!(
        unasked,
        Vec::<&String>::new(),
        "sources read past the reader"
    );
    for path in [CATALOG, GENMC, model.0.as_str()] {
        fs::remove_file(copy.join(path)).expect("removed");
    }
    let (_, scoped) = match selected_from(&mut runner, &checked, &[]) {
        Ok(selected) => selected,
        Err(halt) => panic!("every row is selected: {halt:?}"),
    };
    assert_eq!(runner.model(&test).expect("remembered"), Some(model));
    assert!(!scoped.files.is_empty(), "the catalog scopes files");
    let named = scoped.files.iter().map(ToString::to_string);
    for path in [CATALOG.to_owned(), GENMC.to_owned()]
        .into_iter()
        .chain(named)
    {
        assert_eq!(asked.get(&path), Some(&1), "{path}");
    }
}

#[test]
fn a_catalog_and_a_declaration_with_carriage_returns_are_selected_as_with_line_feeds() {
    const DECLARATION: &str = "verification/genmc/expected.json";
    let interrupt = Interrupt::new();
    let launch = Launch::new(&interrupt);
    let selected = |catalog: &str, declaration: &str| {
        let scratch = Scratch::new("weaken-record-line-ends");
        let mut runner = accepted(&scratch, &launch);
        for (path, end) in [(CATALOG, catalog), (DECLARATION, declaration)] {
            let lines = fs::read_to_string(runner.copy.join(path)).expect("reads");
            assert!(lines.matches('\n').count() > 1, "{path}");
            fs::write(runner.copy.join(path), lines.replace('\n', end)).expect("written");
        }
        let checked = checked_copy(&runner);
        let (selection, scoped) =
            match selected_from(&mut runner, &checked, &[Text::from(RUN_FENCE)]) {
                Ok(selected) => selected,
                Err(halt) => panic!("{catalog:?} {declaration:?}: {halt:?}"),
            };
        let files: Vec<String> = scoped.files.iter().map(ToString::to_string).collect();
        (checked.0, selection.rows, selection.baseline, files)
    };
    let fed = selected("\n", "\n");
    assert!(!fed.1.is_empty() && !fed.2.is_empty() && !fed.3.is_empty());
    for (catalog, declaration) in [("\r\n", "\r\n"), ("\r", "\r")] {
        assert_eq!(selected(catalog, declaration), fed, "{catalog:?}");
    }
}

fn bound_by_the_quint_identity(top: &Path) -> Option<Vec<String>> {
    let read = |path: &str| match fs::read_to_string(top.join(path)) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{path}: {error}"),
    };
    let quint = read("scripts/judge-quint.py")?;
    let listed = |text: &str, opening: &str| -> Vec<String> {
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with(opening))
            .collect();
        assert_eq!(lines.len(), 1, "{opening}");
        let names = lines[0].split('"').skip(1).step_by(2);
        names.map(str::to_owned).collect()
    };
    assert_eq!(
        quint
            .matches("*(str(root) for root in WRITER)], capture_output=True")
            .count(),
        1
    );
    let manifests = quint
        .lines()
        .filter(|line| line.starts_with("    return [*sorted([*MODELS.glob("))
        .filter_map(|line| line.split_once("*(ROOT / name for name in ("))
        .map(|(_, rest)| rest.split_once(')').map_or(rest, |(names, _)| names))
        .collect::<Vec<&str>>();
    assert_eq!(
        manifests.len(),
        1,
        "the Quint judge lists the three manifests"
    );
    let mut bound = listed(&quint, "WRITER = tuple(ROOT / name for name in (");
    bound.extend(
        manifests[0]
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned),
    );
    Some(bound)
}

#[test]
fn the_quint_identity_binds_each_file_the_launcher_builds_the_tool_from() {
    let Some(bound) = bound_by_the_quint_identity(&top()) else {
        return;
    };
    for path in JUDGING {
        assert!(bound.iter().any(|name| name == path), "{path}: {bound:?}");
    }
}

#[test]
#[should_panic(expected = "the Quint judge lists the three manifests")]
fn a_quint_judge_whose_listing_names_no_manifests_fails_the_parity_case() {
    let scratch = Scratch::new("parity");
    fs::create_dir(scratch.0.join("scripts")).expect("the directory is made");
    let quint =
        fs::read_to_string(top().join("scripts/judge-quint.py")).expect("the Quint judge is read");
    let listing = "*(ROOT / name for name in (\"Cargo.toml\", \"crates/kestrike/Cargo.toml\", \"crates/spdk-sys/Cargo.toml\")), ";
    assert_eq!(quint.matches(listing).count(), 1);
    fs::write(
        scratch.0.join("scripts/judge-quint.py"),
        quint.replace(listing, ""),
    )
    .expect("the Quint judge is written");
    bound_by_the_quint_identity(&scratch.0);
}
