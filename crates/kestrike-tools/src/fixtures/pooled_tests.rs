use super::*;
use crate::args::Parsed;
use crate::fixtures::Style;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("pooled_recorded.json");
const BASE: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const BLOBS: [(&str, &str); 6] = [
    (
        "quint/standbys_fixtures.py",
        "afe2dd30bec6d7e35e05b71e070a6e8145b364c5",
    ),
    (
        "quint/standbys_check.py",
        "d2058c622258a25b280daa90a234e10b947a906a",
    ),
    (
        "quint/tenure_fixtures.py",
        "62a9385853acef3664fb03952a1a6846fe038208",
    ),
    (
        "quint/tenure_check.py",
        "58142041de519358e8daf0b15e22077888bfc561",
    ),
    (
        "quint/loss_fixtures.py",
        "6090775aae059e5aebc25f1fd39c11fddb252a50",
    ),
    (
        "quint/loss_check.py",
        "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
    ),
];
const KINDS: [&str; 8] = [
    "writes",
    "missing",
    "malformed",
    "format",
    "states",
    "short",
    "equal",
    "child",
];
const FAMILIES: [&str; 3] = ["standbys", "tenure", "loss"];

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("expected object")
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(array) = value else {
        panic!("expected array")
    };
    array
}

fn text(value: &Value) -> &str {
    let Value::String(text) = value else {
        panic!("expected text")
    };
    text.to_str().unwrap()
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key).unwrap()
}
fn word<'a>(row: &'a Object, key: &str) -> &'a str {
    text(field(row, key))
}

fn corpus(document: &str) -> Object {
    let Value::Object(data) = json::parse_unique(document).unwrap() else {
        panic!("expected corpus object")
    };
    let provenance = object(field(&data, "recorded"));
    assert_eq!(word(provenance, "commit"), BASE);
    assert_eq!(word(provenance, "blob"), BLOBS[0].1);
    assert_eq!(word(provenance, "python"), "3.9.25");
    assert_eq!(
        word(provenance, "command"),
        "python3 -I -B - < pooled recorder"
    );
    let blobs = object(field(provenance, "blobs"));
    assert_eq!(blobs.len(), BLOBS.len());
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, blob) in BLOBS {
        assert_eq!(word(blobs, path), blob);
        match fs::read(top.join(path)) {
            Ok(bytes) => assert_eq!(
                crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
                blob,
                "{path}"
            ),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => panic!("{path}: {error}"),
        }
    }
    let series = array(field(&data, "series"));
    assert_eq!(
        series
            .iter()
            .map(|row| word(object(row), "family"))
            .collect::<Vec<_>>(),
        FAMILIES
    );
    let rows = array(field(&data, "rows"));
    let matrix = FAMILIES
        .into_iter()
        .flat_map(|family| KINDS.map(|kind| (family, kind)))
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter()
            .map(|row| (word(object(row), "family"), word(object(row), "kind")))
            .collect::<Vec<_>>(),
        matrix
    );
    let options = array(field(&data, "options"));
    assert_eq!(options.len(), 18);
    assert_eq!(array(field(&data, "binaries")).len(), 9);
    data
}

fn trace(job: &Value) -> Trace {
    let job = object(job);
    let meta = object(field(job, "meta"));
    let seed = u64::from_str_radix(word(meta, "seed").strip_prefix("0x").unwrap(), 16).unwrap();
    let recipe = array(field(meta, "recipe"))
        .iter()
        .map(|x| text(x).to_owned())
        .collect();
    let fields = ["root", "settings", "limits"]
        .into_iter()
        .filter_map(|key| meta.get(key).map(|v| (key, v.clone())))
        .collect();
    Trace::directed(
        word(job, "name").to_owned(),
        seed,
        recipe,
        word(job, "case").to_owned(),
        fields,
    )
}

#[test]
fn the_pool_stops_claiming_after_failure_and_reports_the_first_declared_failure() {
    use std::sync::mpsc;
    let traces: Vec<_> = ["first", "second", "unclaimed"]
        .map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), Vec::new()))
        .into();
    let (finished, ready) = mpsc::channel();
    let ready = Mutex::new(ready);
    let seen = Mutex::new(BTreeSet::new());
    let result: Result<Vec<()>, _> = scheduled(&traces, 2, |trace| {
        seen.lock().unwrap().insert(trace.name().to_owned());
        match trace.name() {
            "first" => {
                ready
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap();
                Err("first".into())
            }
            "second" => {
                finished.send(()).unwrap();
                Err("second".into())
            }
            other => panic!("unexpected job {other}"),
        }
    });
    assert_eq!(result.unwrap_err(), "first");
    assert_eq!(
        seen.into_inner().unwrap(),
        BTreeSet::from(["first".into(), "second".into()])
    );
}

#[test]
fn a_later_spawn_failure_joins_a_panicking_worker_and_reports_the_start_error() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    struct PanicOnDrop;
    impl Drop for PanicOnDrop {
        fn drop(&mut self) {
            panic!("injected panic payload destructor");
        }
    }

    let traces = ["first", "second", "third"]
        .map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), vec![]));
    let (entered, running) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    let panicked_with_payload = AtomicBool::new(false);
    let mut starts = 0;
    let result: Result<Vec<()>, _> = scheduled_with(
        &traces,
        3,
        |trace| {
            assert_eq!(trace.name(), "first");
            entered.send(()).unwrap();
            released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            panicked_with_payload.store(true, Ordering::Relaxed);
            std::panic::panic_any(PanicOnDrop);
        },
        || {
            starts += 1;
            if starts == 1 {
                return Ok(thread::Builder::new());
            }
            running.recv_timeout(Duration::from_secs(5)).unwrap();
            release.send(()).unwrap();
            Err(io::Error::other("injected worker start failure"))
        },
    );
    assert_eq!(starts, 2);
    assert!(panicked_with_payload.into_inner());
    assert_eq!(
        result.unwrap_err(),
        "a Quint worker did not start: injected worker start failure"
    );
}

const QUINT: &str = r#"#!/bin/sh
set -eu
for entry in ../*.itf.json; do
    [ ! -e "$entry" ] && [ ! -L "$entry" ] || { echo 'premature publication' >&2; exit 3; }
done
name=${PWD##*/}
replies=../../replies
printf '%s\0' "$@" | cmp -s - "$replies/$name.argv" || { echo 'stand-in: argv mismatch' >&2; exit 3; }
cmp -s case.qnt "$replies/$name.case" || { echo 'stand-in: frame mismatch' >&2; exit 3; }
printf '%s\n' "$name" >> "$replies/started"
printf 'discarded stdout\n'
[ ! -f "$replies/$name.exit" ] || exit 9
[ -f "$replies/$name.raw" ] && cp "$replies/$name.raw" quint.itf.json
exit 0
"#;

fn model(family: &'static str) -> Model {
    Model {
        tool: family,
        name: family,
        about: "recorded fixture pool",
        style: Style::Format,
        limit: Some(Duration::from_secs(300)),
    }
}
fn replay(document: &Object) -> Result<(), String> {
    for row in array(field(document, "rows")) {
        let row = object(row);
        let family = FAMILIES
            .into_iter()
            .find(|&f| f == word(row, "family"))
            .unwrap();
        let kind = word(row, "kind");
        let series = array(field(document, "series"))
            .iter()
            .map(object)
            .find(|row| word(row, "family") == family)
            .unwrap();
        let jobs = array(field(series, "jobs"));
        let traces: Vec<_> = jobs.iter().map(trace).collect();
        let raw = array(field(row, "raw"));
        assert_eq!((jobs.len(), raw.len()), (2, 2));
        let scratch = Scratch::new("fixture-pool");
        let out = scratch.0.join("out");
        let source = scratch.0.join("quint");
        let quint = scratch.0.join("runner");
        let replies = scratch.0.join("replies");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&replies).unwrap();
        fs::write(source.join(format!("{family}.qnt")), word(series, "model")).unwrap();
        super::super::tests::script(&quint, QUINT);
        for (job, raw) in jobs.iter().map(object).zip(raw) {
            let name = word(job, "name");
            let args = array(field(job, "argv"))
                .iter()
                .map(|arg| format!("{}\0", text(arg)))
                .collect::<String>();
            fs::write(replies.join(format!("{name}.argv")), args).unwrap();
            fs::write(replies.join(format!("{name}.case")), word(job, "case")).unwrap();
            if !matches!(raw, Value::Null) {
                fs::write(replies.join(format!("{name}.raw")), text(raw)).unwrap();
            } else if kind == "child" {
                fs::write(replies.join(format!("{name}.exit")), "9\n").unwrap();
            }
        }
        let style = if family == "tenure" {
            PoolStyle::Tenure
        } else {
            PoolStyle::Standard
        };
        let pool = Pooled {
            model: &model(family),
            output: OutputPolicy::Existing,
            style,
            sources: &[],
            invariant: None,
        };
        let options = PooledOptions {
            paths: super::super::args::Options {
                quint: quint.into_os_string(),
                output: out.clone().into_os_string(),
            },
            jobs: 1,
            limit: (kind != "child").then_some(Duration::from_secs(300)),
        };
        let actual = generate(&pool, &scratch.0, &options, |_| Ok(traces), accept)
            .map_err(|fault| fault.text);
        let code = Value::Integer(Integer::from(u64::from(actual.is_err())));
        if field(row, "exit") != &code {
            return Err(format!("{family}/{kind}: wrong exit, {actual:?}"));
        }
        if let Err(actual) = actual {
            let expected = word(row, "stderr");
            let name = word(object(&jobs[1]), "name");
            assert!(actual.starts_with(&format!("{name}: ")), "{actual}");
            let (matched, identity) = match kind {
                "missing" => (
                    actual.contains("Quint wrote no readable trace: No such file or directory"),
                    "ValueError",
                ),
                "malformed" => (
                    actual.contains("Quint wrote no readable trace:") && actual.contains("byte"),
                    "ValueError",
                ),
                "child" => (
                    actual.ends_with("Quint ended with exit status: 9") && expected == "exit 9",
                    "CalledProcessError",
                ),
                _ => (actual == expected, "ValueError"),
            };
            if !matched || word(row, "refusal") != identity {
                return Err(format!(
                    "{family}/{kind}: {actual:?}, expected {expected:?}"
                ));
            }
        }
        assert_eq!(word(row, "stdout"), "");
        let names = fs::read_to_string(replies.join("started")).unwrap();
        assert_eq!(
            names.lines().collect::<Vec<_>>(),
            jobs.iter()
                .map(|job| word(object(job), "name"))
                .collect::<Vec<_>>()
        );
        let workers: BTreeSet<_> = jobs.iter().map(|job| word(object(job), "name")).collect();
        let mut files = Vec::new();
        for entry in fs::read_dir(&out).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            let kind = entry.file_type().unwrap();
            if !workers.contains(name.as_str()) {
                assert!(kind.is_file(), "{family}/{name}: unexpected entry type");
                files.push(name);
            } else {
                assert!(kind.is_dir(), "{family}/{name}: worker is not a directory");
            }
        }
        files.sort_unstable();
        let recorded_files: Vec<_> = array(field(row, "files")).iter().map(text).collect();
        let expected_files = if kind == "writes" || family == "loss" {
            recorded_files
        } else {
            let mut legacy = vec![format!("{}.itf.json", word(object(&jobs[0]), "name"))];
            if kind == "equal" {
                legacy.push(format!("{}.itf.json", word(object(&jobs[1]), "name")));
            }
            legacy.sort_unstable();
            assert_eq!(recorded_files, legacy);
            Vec::new()
        };
        assert_eq!(files, expected_files, "{family}/{kind}");
        for file in &files {
            assert_eq!(
                fs::read_to_string(out.join(file)).unwrap(),
                word(object(field(series, "files")), file)
            );
        }
        for job in jobs {
            let name = word(object(job), "name");
            assert!(!out.join(name).join(format!("{name}.itf.json.new")).exists());
            assert_eq!(
                fs::read_to_string(out.join(name).join(format!("{family}.qnt"))).unwrap(),
                word(series, "model")
            );
        }
    }
    Ok(())
}

#[test]
fn pooled_option_refusals_and_resolved_quint_paths_match_the_recording() {
    let data = corpus(DOCUMENT);
    for row in array(field(&data, "options")).iter().map(object) {
        let tool = word(row, "family");
        let argv: Vec<_> = ["--quint", "/no-such-quint", "--output", "never-created"]
            .into_iter()
            .chain(array(field(row, "args")).iter().map(text))
            .map(OsString::from)
            .collect();
        let Parsed::Refused { code, text } =
            parse_pooled(tool, "", &argv, Duration::from_secs(300))
        else {
            panic!("{tool} accepted {argv:?}");
        };
        assert_eq!(
            Value::Integer(Integer::from(u64::from(code))),
            *field(row, "exit")
        );
        assert_eq!(
            text.lines().last().unwrap(),
            format!("{tool}: error: {}", word(row, "stderr"))
        );
        assert_eq!(word(row, "stdout"), "");
    }
    let scratch = Scratch::new("pooled-which");
    layout(&scratch.0);
    let mut resolved = 0;
    for row in array(field(&data, "binaries")).iter().map(object) {
        let given = word(row, "given");
        if !given.contains('/') {
            assert_eq!(program(OsStr::new(given)).unwrap(), given);
            continue;
        }
        resolved += 1;
        let named = scratch.0.join(given).into_os_string();
        assert_eq!(
            program(&named).unwrap(),
            scratch.0.join(word(row, "found")).into_os_string()
        );
    }
    assert_eq!(resolved, 2);
}

/// `layout` makes the files the `binaries` rows name under `root`. Each stand-in writes its
/// label, so a row names the file that runs apart from the path the kernel started it by:
/// `two/q` is a link to `one/q`, and `link/..` is `parent` for the kernel and `root` for a
/// lexical reading.
fn layout(root: &Path) {
    for directory in ["one", "two", "two/directory", "parent", "parent/child"] {
        fs::create_dir(root.join(directory)).unwrap();
    }
    standing(&root.join("one/q"), "one");
    standing(&root.join("parent/q"), "parent");
    standing(&root.join("q"), "lexical");
    std::os::unix::fs::symlink(root.join("one/q"), root.join("two/q")).unwrap();
    std::os::unix::fs::symlink(root.join("parent/child"), root.join("link")).unwrap();
    fs::write(root.join("two/denied"), "").unwrap();
}

/// A trace of one state, which a trace of 0 steps accepts.
const ONE_STATE: &str = r##"{"#meta":{"format":"ITF"},"states":[{}]}"##;

/// `standing` writes at `path` a stand-in Quint. It appends `label` and the path the kernel
/// started it by to `ran`, two directories above its working directory, and writes
/// [`ONE_STATE`] as its job's trace.
fn standing(path: &Path, label: &str) {
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"{label} $0\" >> ../../ran\nprintf '%s' '{ONE_STATE}' > quint.itf.json\n"
    );
    super::super::tests::script(path, &body);
}

#[cfg(target_os = "linux")]
const SEARCH_START: &str = "KESTRIKE_POOL_SEARCH_START";
/// The variables that carry a search case to its role: the `--quint` value, and either the line
/// the started stand-in writes or the error number both starts fail with.
#[cfg(target_os = "linux")]
const SEARCH_GIVEN: &str = "KESTRIKE_POOL_SEARCH_GIVEN";
#[cfg(target_os = "linux")]
const SEARCH_RAN: &str = "KESTRIKE_POOL_SEARCH_RAN";
#[cfg(target_os = "linux")]
const SEARCH_ERROR: &str = "KESTRIKE_POOL_SEARCH_ERROR";
/// The bare Quint name of the cases with two `PATH` entries.
#[cfg(target_os = "linux")]
const PROBE: &str = "quint-pool-probe";

/// What one `PATH` gives a bare Quint name: the line of the stand-in that starts, or the error
/// number the start fails with.
#[cfg(target_os = "linux")]
enum Found {
    Ran(String),
    Error(i32),
}

/// `searched` runs the case `name` again with `root` as its working directory and `path` as its
/// `PATH`. That role is [`search_role`], which holds a pooled writer and a serial start of
/// `given` to `found`.
#[cfg(target_os = "linux")]
fn searched(name: &str, root: &Path, path: &OsStr, given: &str, found: &Found) {
    let mut command =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    command
        .current_dir(root)
        .env("PATH", path)
        .env(SEARCH_GIVEN, given);
    match found {
        Found::Ran(line) => command.env(SEARCH_RAN, line).env_remove(SEARCH_ERROR),
        Found::Error(code) => command
            .env(SEARCH_ERROR, code.to_string())
            .env_remove(SEARCH_RAN),
    };
    crate::restart::rerun(command, module_path!(), name, SEARCH_START);
}

/// `search_role` runs a pooled writer of one trace, whose job starts in `directory/out/job`, and
/// then one serial start in `directory/serial/job`, both for the Quint name of [`SEARCH_GIVEN`]
/// under the role's `PATH`. For [`SEARCH_RAN`], both start the stand-in that writes that line and
/// the pooled writer publishes its trace. For [`SEARCH_ERROR`], both fail at the start with that
/// error number and no stand-in runs.
#[cfg(target_os = "linux")]
fn search_role(directory: &Path) {
    use super::super::quint::{Failure, run};

    let given = std::env::var_os(SEARCH_GIVEN).expect("the case gives the Quint name");
    let ran = std::env::var(SEARCH_RAN).ok();
    let error = std::env::var(SEARCH_ERROR)
        .ok()
        .map(|code| code.parse::<i32>().expect("the case gives an error number"));
    fs::create_dir(directory.join("quint")).unwrap();
    fs::write(directory.join("quint/standbys.qnt"), "module standbys {}\n").unwrap();
    let out = directory.join("out");
    let limit = Some(Duration::from_secs(120));
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let options = PooledOptions {
        paths: super::super::args::Options {
            quint: given.clone(),
            output: out.clone().into_os_string(),
        },
        jobs: 1,
        limit,
    };
    let traces = vec![Trace::new(
        "job".into(),
        0,
        None,
        0,
        |_, _| String::new(),
        Vec::new(),
    )];
    let pooled =
        generate(&pool, directory, &options, |_| Ok(traces), accept).map_err(|fault| fault.text);
    let beside = directory.join("serial/job");
    fs::create_dir_all(&beside).unwrap();
    let serial = run(&given, &[], &beside, Stdio::null, limit);
    let marker = directory.join("ran");
    match (ran, error) {
        (Some(line), None) => {
            assert_eq!(pooled, Ok(()), "the pooled writer starts Quint");
            serial.expect("the serial writer starts Quint");
            assert_eq!(
                fs::read_to_string(&marker).expect("a stand-in started"),
                format!("{line}\n{line}\n"),
                "the pooled job and the serial start run one file by one path"
            );
            assert!(out.join("job.itf.json").is_file());
        }
        (None, Some(code)) => {
            let refusal = io::Error::from_raw_os_error(code);
            assert_eq!(
                pooled,
                Err(format!("job: Quint did not start: {refusal}")),
                "the pooled job's start fails"
            );
            assert!(
                matches!(&serial, Err(Failure::Start(error)) if error.raw_os_error() == Some(code)),
                "the serial start fails with the same error: {serial:?}"
            );
            assert!(!marker.try_exists().unwrap(), "a stand-in started");
        }
        expectation => panic!("the case gives one expectation: {expectation:?}"),
    }
}

/// Each `binaries` row with a bare name gives a `PATH` under the files of [`layout`]. A pooled
/// writer's job and a serial start run the file the row names by the path the row names, or both
/// fail with the row's error. The role's working directory holds a `q`, which the row of the
/// empty `PATH` leaves unstarted: an empty entry names the trace directory.
#[cfg(target_os = "linux")]
#[test]
fn the_binaries_rows_hold_for_a_pooled_job_and_a_serial_start() {
    use crate::restart::started_again;

    if let Some(directory) = started_again(SEARCH_START) {
        return search_role(&directory);
    }
    let data = corpus(DOCUMENT);
    let scratch = Scratch::new("pooled-search");
    layout(&scratch.0);
    let mut searches = 0;
    for row in array(field(&data, "binaries")).iter().map(object) {
        let given = word(row, "given");
        if given.contains('/') {
            continue;
        }
        searches += 1;
        let search = word(row, "search");
        let path = if search.is_empty() {
            OsString::new()
        } else {
            std::env::join_paths(search.split(':').map(|part| scratch.0.join(part))).unwrap()
        };
        let found = match row.get("started") {
            Some(started) => Found::Ran(format!(
                "{} {}",
                word(row, "file"),
                scratch.0.join(text(started)).display()
            )),
            None => Found::Error(match word(row, "error") {
                "ENOENT" => libc::ENOENT,
                "EACCES" => libc::EACCES,
                other => panic!("a row names an error outside the table: {other}"),
            }),
        };
        searched(
            "the_binaries_rows_hold_for_a_pooled_job_and_a_serial_start",
            &scratch.0,
            &path,
            given,
            &found,
        );
    }
    assert_eq!(searches, 7);
}

/// `entries` makes the two `PATH` entries of a search case, `first` and `second`, and the
/// stand-in of `second`. It returns them with the line that stand-in writes.
#[cfg(target_os = "linux")]
fn entries(label: &str) -> (Scratch, PathBuf, PathBuf, Found) {
    let scratch = Scratch::new(label);
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    for entry in [&first, &second] {
        fs::create_dir(entry).unwrap();
    }
    standing(&second.join(PROBE), "second");
    let line = format!("second {}", second.join(PROBE).display());
    (scratch, first, second, Found::Ran(line))
}

/// `first` holds an executable script whose interpreter is missing, which `execve` refuses with
/// `ENOENT`. The search passes on, and both writers start the Quint of `second`.
#[cfg(target_os = "linux")]
#[test]
fn a_pooled_job_passes_over_a_quint_whose_interpreter_is_missing() {
    use crate::restart::started_again;

    if let Some(directory) = started_again(SEARCH_START) {
        return search_role(&directory);
    }
    let (scratch, first, second, found) = entries("pool-search-interpreter");
    super::super::tests::script(&first.join(PROBE), "#!/nonexistent/interpreter\n");
    let path = std::env::join_paths([&first, &second]).unwrap();
    searched(
        "a_pooled_job_passes_over_a_quint_whose_interpreter_is_missing",
        &scratch.0,
        &path,
        PROBE,
        &found,
    );
}

/// `first` holds a link to itself, which `execve` refuses with `ELOOP`. The search ends there:
/// both writers fail with `ELOOP` and the Quint of `second` stays unstarted.
#[cfg(target_os = "linux")]
#[test]
fn a_pooled_job_ends_its_search_at_a_quint_that_links_to_itself() {
    use crate::restart::started_again;

    if let Some(directory) = started_again(SEARCH_START) {
        return search_role(&directory);
    }
    let (scratch, first, second, _) = entries("pool-search-loop");
    std::os::unix::fs::symlink(PROBE, first.join(PROBE)).unwrap();
    let path = std::env::join_paths([&first, &second]).unwrap();
    searched(
        "a_pooled_job_ends_its_search_at_a_quint_that_links_to_itself",
        &scratch.0,
        &path,
        PROBE,
        &Found::Error(libc::ELOOP),
    );
}

/// The `PATH` opens with the relative entry `first`, and the writer's working directory holds a
/// Quint at `first`. A job's trace directory holds no `first`, so both writers pass on and start
/// the Quint of `second`.
#[cfg(target_os = "linux")]
#[test]
fn a_pooled_job_reads_a_relative_path_entry_from_its_trace_directory() {
    use crate::restart::started_again;

    if let Some(directory) = started_again(SEARCH_START) {
        return search_role(&directory);
    }
    let (scratch, first, second, found) = entries("pool-search-relative");
    standing(&first.join(PROBE), "first");
    let mut path = OsString::from("first:");
    path.push(&second);
    searched(
        "a_pooled_job_reads_a_relative_path_entry_from_its_trace_directory",
        &scratch.0,
        &path,
        PROBE,
        &found,
    );
}

#[test]
fn pooled_writers_replay_the_frozen_rows() {
    let document = corpus(DOCUMENT);
    replay(&document).unwrap();
    let wrong = DOCUMENT.replacen(r#""exit":0"#, r#""exit":1"#, 1);
    assert_ne!(wrong, DOCUMENT);
    assert!(
        replay(&corpus(&wrong))
            .unwrap_err()
            .contains("standbys/writes: wrong exit")
    );
}

#[test]
fn accepted_pool_options_keep_seconds_and_explicit_width() {
    let parse = |extra: &[&str]| {
        let args = ["--quint", "q", "--output", "out"]
            .into_iter()
            .chain(extra.iter().copied())
            .map(OsString::from)
            .collect::<Vec<_>>();
        parse_pooled("tenure_fixtures", "", &args, Duration::from_secs(73))
    };
    for (extra, limit, width) in [
        (&[][..], Some(73), None),
        (&["--jobs", "2", "--timeout", "9"][..], Some(9), Some(2)),
        (
            &["--jobs", "99999999999999999999999999", "--timeout", "0"][..],
            None,
            Some(usize::MAX),
        ),
    ] {
        let Parsed::Run(opts) = parse(extra) else {
            panic!("options refused: {extra:?}")
        };
        assert_eq!(opts.limit, limit.map(Duration::from_secs));
        assert_eq!(
            opts.jobs,
            width.unwrap_or_else(|| crate::cpuinfo::online().map_or(1, |count| count.get().min(8)))
        );
    }
    let Parsed::Refused { code: 2, text } = parse(&["--timeout", "18446744073709551616"]) else {
        panic!("an overflowing timeout passed");
    };
    assert!(text.ends_with(": error: --timeout exceeds the supported second count\n"));
}

#[test]
fn the_model_read_and_output_size_use_the_binding_limit() {
    let scratch = Scratch::new("pooled-size");
    let model = scratch.0.join("model.qnt");
    let file = fs::File::create_new(&model).unwrap();
    file.set_len(FIXTURE_LIMIT).unwrap();
    assert_eq!(bounded_file(&model).unwrap().0.len() as u64, FIXTURE_LIMIT);
    file.set_len(FIXTURE_LIMIT + 1).unwrap();
    assert_eq!(
        bounded_file(&model).unwrap_err(),
        format!("the file exceeds {FIXTURE_LIMIT} bytes")
    );
    let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
    let data = |len| {
        let mut object = Object::new();
        object.insert("p", Value::String("a".repeat(len).into()));
        Value::Object(object)
    };
    let overhead = json::dump(&data(0)).len();
    let most = data(limit - overhead);
    assert_eq!(admitted(&most), Ok(()));
    assert_eq!(json::dump(&most).len(), limit);
    let past = admitted(&data(limit - overhead + 1));
    assert_eq!(past, Err(format!("the file exceeds {FIXTURE_LIMIT} bytes")));
}

#[test]
fn an_unlimited_quint_exit_still_reports_the_child_status() {
    let scratch = Scratch::new("quint-unlimited");
    let exe = scratch.0.join("quint");
    super::super::tests::script(&exe, "#!/bin/sh\nexit 9\n");
    let result = super::started(exe.as_os_str(), &[], &scratch.0, Stdio::null, None);
    assert!(
        matches!(result, Err(super::super::quint::Failure::Exit(status)) if status.code() == Some(9))
    );
}

/// The variable that carries a case's token to the member its stand-in starts.
#[cfg(target_os = "linux")]
const MEMBER: &str = "KESTRIKE_POOL_MEMBER";

/// `grouped` is the text of a stand-in whose shell starts one member of its process group and
/// then runs `rest`. The member carries `token` in [`MEMBER`], ignores SIGTERM, takes the read
/// end of the gate [`GATE`] beside the stand-in's file by the words of
/// `crate::process_support::GATE_TAKEN`, which wait for no writer, writes its own
/// stat record to the marker `member` of the job's directory behind that, and then reads the
/// gate until its last writer closes. No clock ends the member: it lives for as long as the
/// writer that [`gated`] holds stays open, so a member that has ended while its case looks was
/// ended by a signal, and a member that takes its gate behind that writer's close ends at its
/// read. Its standard streams are the null device, so a member that outlives its case holds
/// none of the case's pipes. No case reads which signal ended its member: the member ignores
/// SIGTERM alone, so a stop that ends it by another signal than the group's SIGKILL passes each.
#[cfg(target_os = "linux")]
fn grouped(token: &str, rest: &str) -> String {
    use crate::process_support::GATE_TAKEN;

    format!(
        "#!/bin/sh\n{MEMBER}={token} /bin/sh -c 'trap \"\" TERM; gate=\"${{0%/*}}/{GATE}\"; \
         {GATE_TAKEN}; read -r s < /proc/$$/stat; \
         printf \"%s\\n\" \"$s\" > member.tmp && mv member.tmp member; \
         read -r s <&4' \"$0\" </dev/null >/dev/null 2>&1 &\n{rest}\n"
    )
}

/// The name of a stand-in's gate, a FIFO in the directory of the stand-in's file.
#[cfg(target_os = "linux")]
const GATE: &str = "gate";

/// `gated` makes the gate beside `quint`, opens it for reading and writing, which waits for no
/// other end of a FIFO, and writes the stand-in of [`grouped`] at `quint`. The returned file is
/// the gate's writer in the test process, and a case holds it until it has looked at its
/// member. The member's read of the gate ends once the gate has no writer left: the file is
/// dropped at the end of the case that holds it, a panic included, or closed at the end of the
/// case's process, and each child that the test process forked meanwhile closes its copy at its
/// `execve`.
#[cfg(target_os = "linux")]
fn gated(quint: &Path, token: &str, rest: &str) -> fs::File {
    let gate = quint.with_file_name(GATE);
    crate::control_text::roots_tests::fifo(&gate);
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&gate)
        .expect("the gate opens");
    super::super::tests::script(quint, &grouped(token, rest));
    held
}

/// The wait for the marker of a member. It spans the start of the member by the stand-in's shell
/// and, for a case that pins from a thread beside the job's start, the stand-in's own start; beside
/// other cases either can outlast a job's limit, so the wait runs far past any such start. A
/// marker that stands ends the wait at once. A role that `rerun` started waits [`setup`] in its
/// place, which ends inside the role's budget.
#[cfg(target_os = "linux")]
const STARTED: Duration = Duration::from_secs(240);

/// The bound of a case's own wait that rests on no deadline of the pool's: the wait of a held
/// start for its release, and the wait of a case that waits on the pool itself for a job whose
/// member it has pinned. Where the pool holds its limits, either ends within seconds.
#[cfg(target_os = "linux")]
const RESCUE: Duration = Duration::from_secs(60);

/// `rescued` is the signal record of a case that waits on the pool itself under the limit it
/// tests. The record holds no signal until [`RESCUE`] has passed behind this call and SIGTERM
/// from then on. A pool that lost the job's limit then stops the job for that signal and names
/// it as the cause, so the case fails on the cause and credits that stop to nothing, where a
/// record that never holds a signal would leave the case waiting with its member at the gate.
#[cfg(target_os = "linux")]
fn rescued() -> impl Fn() -> Option<i32> {
    let begun = std::time::Instant::now();
    move || (begun.elapsed() >= RESCUE).then_some(libc::SIGTERM)
}

/// `in_role` holds in the role of the case `name`, whose start the variable `start` names. In
/// every other process it starts that role through `rerun` and returns false behind it, and the
/// calling case returns. A case that waits on the pool itself runs its body in such a role:
/// `rerun` times the role's process from outside and ends it at its budget, so a wait that never
/// comes back to the case, as a read of the leader that blocks, fails the case that started the
/// role and leaves no test program waiting. [`rescued`] bounds a wait that keeps reading its
/// record; the role's budget bounds one that does not. The role's setup waits [`setup`].
#[cfg(target_os = "linux")]
fn in_role(name: &str, start: &str) -> bool {
    if crate::restart::started_again(start).is_some() {
        return true;
    }
    crate::restart::rerun(timed(), module_path!(), name, start);
    false
}

/// The variable in which a case hands its role a reading of the host's monotonic clock, in
/// nanoseconds, that the case took ahead of the role's start.
#[cfg(target_os = "linux")]
const BEGAN: &str = "KESTRIKE_POOL_ROLE_BEGAN";

/// What a role's setup leaves of the role's budget: [`RESCUE`] and thirty seconds. Behind the
/// setup of a role that takes [`rescued`] stand eighty seconds where they are longest: the
/// sixty of [`RESCUE`], at which a wait that lost its limit gets its signal, the ten that the
/// stop then gives the leader to end, and the ten of the case's look at its member. The last
/// ten are the role's own end, with its report. The role's start stands ahead of the setup and
/// counts as spent there.
#[cfg(target_os = "linux")]
const KEPT: Duration = Duration::from_secs(RESCUE.as_secs() + 30);

/// The host's monotonic clock in nanoseconds, which the processes of a host read alike.
#[cfg(target_os = "linux")]
fn monotonic() -> u64 {
    use crate::hardware_host::Clocks as _;

    crate::hardware_host::System
        .monotonic_ns()
        .expect("the monotonic clock reads")
}

/// `timed` is the launcher of a role, with the clock's reading at this call in [`BEGAN`].
/// `rerun` counts the role's budget from a reading of its own, which it takes behind this one.
#[cfg(target_os = "linux")]
fn timed() -> std::process::Command {
    let mut launcher =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    launcher.env(BEGAN, monotonic().to_string());
    launcher
}

/// `setup` is the bound of a role's setup: what is left of the budget `rerun` gives the role,
/// less [`KEPT`]. The time spent counts from the reading in [`BEGAN`], which stands at or ahead
/// of the budget's start, so the bound ends inside what is left of the budget, and a setup that
/// fails at it leaves the role the time to report that itself. A spent budget gives zero.
///
/// # Panics
///
/// `setup` panics in a process whose [`BEGAN`] holds no reading, as one that [`timed`] did not
/// start.
#[cfg(target_os = "linux")]
fn setup() -> Duration {
    let began = std::env::var(BEGAN).ok().and_then(|text| text.parse().ok());
    let began: u64 = began.expect("the case hands its role the reading ahead of its start");
    let spent = Duration::from_nanos(monotonic().saturating_sub(began));
    crate::restart::RERUN
        .saturating_sub(spent)
        .saturating_sub(KEPT)
}

/// `member` is [`member_within`] with [`STARTED`] as the wait for the marker.
#[cfg(target_os = "linux")]
fn member(marker: &Path, token: &str) -> Result<crate::process_support::Pinned, String> {
    member_within(marker, token, STARTED)
}

/// `member_within` waits up to `wait` for `marker` and pins the one process it names through a
/// process descriptor. The pin holds where the process carries `token`, runs, and still has the
/// record it wrote, in the process group its parent leads. Every later read of the member, and
/// the SIGKILL of the pin's drop, goes through that descriptor.
///
/// # Errors
///
/// A sentence that opens with `setup:` for a marker that stays away and for a process that is
/// another than the case's running member. A refused process keeps running.
#[cfg(target_os = "linux")]
fn member_within(
    marker: &Path,
    token: &str,
    wait: Duration,
) -> Result<crate::process_support::Pinned, String> {
    use crate::process_support::{Pinned, records};

    let begun = std::time::Instant::now();
    while !marker.exists() {
        if begun.elapsed() >= wait {
            return Err(format!("setup: no member published {}", marker.display()));
        }
        thread::sleep(Duration::from_millis(1));
    }
    let named = records(marker).map_err(|error| format!("setup: {error}"))?;
    let [record] = named.as_slice() else {
        return Err(format!("setup: the marker names {} processes", named.len()));
    };
    let pinned = Pinned::carrying(record.pid, MEMBER, OsStr::new(token))
        .map_err(|error| format!("setup: the marker names no member of this case: {error}"))?;
    let refusal = match pinned.wrote(record) {
        Ok(own) if own && record.group == record.parent => return Ok(pinned),
        Ok(_) => {
            format!("setup: the member {record:?} left its record or the group its parent leads")
        }
        Err(error) => format!("setup: {error}"),
    };
    pinned.released();
    Err(refusal)
}

/// `ends_within` polls the pin of a member until the member has ended or `limit` passes.
#[cfg(target_os = "linux")]
fn ends_within(member: &crate::process_support::Pinned, limit: Duration) -> bool {
    let begun = std::time::Instant::now();
    while !member.ended() {
        if begun.elapsed() >= limit {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

/// `leader` starts the stand-in `quint` in `directory` as the leader of a process group of its
/// own, as a timed job of the pool runs. It reads no action of SIGCHLD itself. Each caller
/// writes its stand-in through [`gated`] first, and the installer behind it refuses a test
/// process that ignores SIGCHLD or carries `SA_NOCLDWAIT`, so no caller reaches this spawn in
/// such a process. A caller that starts a stand-in it did not install that way meets no
/// refusal here.
#[cfg(target_os = "linux")]
fn leader(quint: &Path, directory: &Path) -> std::process::Child {
    use std::os::unix::process::CommandExt;

    std::process::Command::new(quint)
        .current_dir(directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the stand-in starts")
}

/// The marker names a running process of the case that carries no token. `member` refuses it
/// and sends it no signal: the process still runs half a second behind the refusal, a pause
/// inside which a SIGKILL sent ahead of the refusal would have ended it.
#[cfg(target_os = "linux")]
#[test]
fn a_member_pin_refuses_a_process_without_the_token_and_leaves_it_running() {
    let scratch = Scratch::new("pool-member-pin");
    let marker = scratch.0.join("member");
    let mut other = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "read -r s < /proc/$$/stat; printf '%s\\n' \"$s\" > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; \
             exec sleep 60",
            "sh",
        ])
        .arg(&marker)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .expect("the process starts");
    let refused = member(&marker, "absent-token");
    thread::sleep(Duration::from_millis(500));
    let running = other.try_wait();
    other.kill().expect("the case ends its own child");
    other.wait().expect("the case reaps its own child");
    let refused = refused.expect_err("a process without the token is no member");
    assert!(
        refused.starts_with("setup: the marker names no member"),
        "{refused}"
    );
    assert!(
        matches!(running, Ok(None)),
        "the refused process ended: {running:?}"
    );
}

/// The close of a gate's last writer releases a member that has not opened the gate yet and one
/// that waits at it, with no further writer and no signal.
///
/// The first row makes the gate and its stand-in, closes the gate's one writer and only then
/// starts the leader, so the member's shell comes to a gate that no process holds for writing.
/// The member takes its read end without a wait, publishes its marker and ends at its read, and
/// the leader, which waits for its member alone, exits 0 inside [`STARTED`], which spans both
/// starts beside other cases. The marker shows that the member ran to its read.
///
/// The second row holds the writer while the leader starts, pins the member behind its marker
/// and reads it as running: it stands at its read of the gate, or at the few words between its
/// marker and that read. The row then closes the writer, and the leader exits 0 inside
/// [`STARTED`] of that close. A gate that keeps a writer behind the case's own, as a copy that
/// the leader took over at its start, holds the member and fails the row there. The row does
/// not read that the member had come to its read at the close.
///
/// A member that opens such a gate for reading alone waits in that open for a writer that never
/// comes: its leader outlives the bound, and the guard of the case ends the group.
#[cfg(target_os = "linux")]
#[test]
fn the_close_of_a_gate_s_last_writer_releases_a_member_that_opens_the_gate_behind_it() {
    for row in ["closed", "waiting"] {
        let scratch = Scratch::new("pool-gate-closed");
        let quint = scratch.0.join("quint");
        let token = format!("{row}-{}", std::process::id());
        let gate = gated(&quint, &token, "wait");
        let gate = (row == "waiting").then_some(gate);
        let mut child = crate::process::tests::Held::new(leader(&quint, &scratch.0));
        let waiting = gate.is_some().then(|| {
            let pinned = member(&scratch.0.join("member"), &token);
            pinned.map(|pinned| (pinned.ended(), pinned))
        });
        drop(gate);
        let begun = std::time::Instant::now();
        let left = loop {
            match child.try_wait().expect("the leader's handle reads") {
                None if begun.elapsed() < STARTED => {
                    thread::sleep(Duration::from_millis(5));
                }
                left => break left,
            }
        };
        let published = crate::process_support::records(&scratch.0.join("member"));
        drop(child);
        if let Some(pinned) = waiting {
            let (ended, _pinned) = pinned.unwrap_or_else(|error| panic!("{row}: {error}"));
            assert!(!ended, "{row}: the member left a gate whose writer stood");
        }
        let status = left.unwrap_or_else(|| {
            panic!("{row}: the member ends at its read of a gate that has no writer")
        });
        assert!(
            status.success(),
            "{row}: the leader waited for its member: {status}"
        );
        let published = published.expect("the member published its marker behind its gate");
        assert_eq!(published.len(), 1, "{row}: {published:?}");
    }
}

/// The stand-in's shell and its member make up the job's process group at the limit. The member
/// ignores SIGTERM, so it ends by the group's SIGKILL. The case pins the member while the job
/// runs and reads its end through that pin. The member waits at its gate, which the case holds
/// until it has looked, so a stop that ends the leader alone leaves the member running at the
/// look and fails the case.
///
/// A job's limit counts from the return of its start, and the member publishes its marker behind
/// that return, through a start of its own, which beside other cases can outlast the limit. So
/// the case starts the leader as a job of the pool starts, pins the member within [`setup`] and
/// only then waits for the leader under the limit through `led`, as `limited_with` does behind a
/// start: the limit spans no start.
/// [`a_job_that_runs_past_its_limit_is_stopped_whatever_its_start_took`] holds, for a job whose
/// start was held, that the stop is decided no sooner than the limit behind the pool's last
/// reading of the cut's clock, which stands at or ahead of the start's return.
///
/// The wait's signal record is [`rescued`], so a wait that lost its limit ends at the case's
/// own bound with a signal as its cause, and the case fails on the stop's sentence. The case
/// runs in a role of its own, as [`in_role`] states, so a wait that reads no record ends with
/// the role.
#[cfg(target_os = "linux")]
#[test]
fn the_limit_stops_the_process_group_of_a_pooled_job() {
    use super::super::quint::led;

    const NAME: &str = "the_limit_stops_the_process_group_of_a_pooled_job";
    if !in_role(NAME, "KESTRIKE_POOL_LIMIT_GROUP") {
        return;
    }
    let scratch = Scratch::new("pool-limit-group");
    let quint = scratch.0.join("quint");
    let token = format!("limit-{}", std::process::id());
    let _gate = gated(&quint, &token, "wait");
    let limit = Duration::from_secs(2);
    let mut child = leader(&quint, &scratch.0);
    let pinned = member_within(&scratch.0.join("member"), &token, setup());
    let at = std::time::Instant::now();
    let outcome = if pinned.is_ok() {
        led(&mut child, limit, &rescued(), &mut crate::process::pidfd)
    } else {
        Ok(())
    };
    let elapsed = at.elapsed();
    let _ = child.kill();
    let _ = child.wait();
    let pinned = pinned.expect("the member is pinned ahead of the limit");
    assert!(
        ends_within(&pinned, Duration::from_secs(10)),
        "the member {} outlived the stop of its job's process group",
        pinned.pid
    );
    let failure = outcome.expect_err("the job ran past its limit");
    assert_eq!(
        failure.to_string(),
        "Quint ran past 2 seconds; its leader ended and its process group was sent the stop's signals"
    );
    assert!(
        elapsed >= limit && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
}

/// A job whose start the case holds until the host's clock stands past the job's limit is
/// stopped with that limit as the cause, and the stop is decided no sooner than the limit behind
/// the pool's last reading of the cut's clock, which the pool takes while the start is out: two
/// seconds, for a stand-in that sleeps an hour. On a timely host the case also tells that limit
/// from twice the limit.
///
/// The case holds the start on the start's own thread, ahead of the fork, until the host's clock
/// stands more than the limit behind the case's first reading, and then releases it. The cut's
/// clock, which the pool reads while the start is out, runs three hundred times slower than the
/// host's, so the held start stays inside the limit on it: the case holds the run to the limit
/// and the start to none.
///
/// The case reads the run's interval on the host's clock at the pool's own calls, apart from
/// the stop and the reap behind the decision. The pool reads the cut's clock while the start is
/// out alone, so its last reading stands at or ahead of the start's return. Behind that return
/// the pool reads the signal record at each look of the run's wait and a last time where it
/// decides the stop, ahead of the stop's first signal. The decision stands no sooner than the
/// limit behind the cut's last reading: a job that was stopped sooner had less than its limit,
/// as where the limit counts from the job's entry or the stop follows the start at once,
/// whatever cause the stop reports. The span counts from that reading and not from the start's
/// return, which the case does not read: a job that had less than its limit by no more than the
/// start took behind the reading is not told apart. And the decision stands sooner than twice
/// the limit, less a quarter of it, behind the record's first reading of the run's wait: a wait
/// that goes on for twice the limit decides no sooner than twice the limit behind its own
/// start, whatever limit it reports, and fails the case unless that first reading comes a
/// quarter of the limit or more behind the wait's start, which the case does not read either.
///
/// The case's own bounds rest on no limit of the pool's. The held start waits [`RESCUE`] for
/// its release and fails its thread there, so a pool that reads no clock while the start is out
/// gets no start, and the case fails on the sentence of the start that gave no answer. Once
/// [`STARTED`] has passed behind the case's first reading, which spans the held start, its
/// return beside other cases, the limit and the stop, the case's record returns a signal. A
/// pool that still reads the record then stops a job that a lost limit left running, and the
/// case fails on the stop's sentence. The case runs in no role, so a wait that reads the record
/// no more has no bound of the case's.
///
/// The case requires that the release was sent and that the start's setter took it, which the
/// setter answers with a word of its own: a pool that starts its job before the clock stands
/// past the limit got no release, and a pool that never runs the setter gives no answer to one.
/// The two words show no wait of the setter's: a release that was sent ahead of the setter's
/// entry lies ready for it, and such a start was held for no time.
#[cfg(target_os = "linux")]
#[test]
fn a_job_that_runs_past_its_limit_is_stopped_whatever_its_start_took() {
    use super::super::quint::{Cause, Failure};
    use std::cell::Cell;
    use std::sync::mpsc;
    use std::time::Instant;

    let scratch = Scratch::new("pool-limit-run");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\nexec sleep 3600\n");
    let directory = scratch.0.clone();
    let (release, held) = mpsc::channel::<()>();
    let (answer, answered) = mpsc::channel::<()>();
    let set = move |command: &mut std::process::Command| {
        let word = held.recv_timeout(RESCUE);
        word.expect("the pool reads the cut's clock while the start is out");
        answer
            .send(())
            .expect("the case waits for the setter's word");
        command.current_dir(&directory).stdout(Stdio::null());
    };
    let limit = Duration::from_secs(2);
    let origin = Instant::now();
    let released = Cell::new(None::<Instant>);
    // The host's clock at the cut's last reading, at the record's first reading behind it and
    // at the record's last reading.
    let (out, looked, decided) = (Cell::new(origin), Cell::new(None), Cell::new(origin));
    let clock = || {
        let now = Instant::now();
        if released.get().is_none() && now.duration_since(origin) > limit {
            released.set(Some(now));
            release.send(()).expect("the start's thread waits");
        }
        out.set(now);
        looked.set(None);
        origin + origin.elapsed() / 300
    };
    let recorded = || {
        let now = Instant::now();
        looked.set(looked.get().or(Some(now)));
        decided.set(now);
        (now.duration_since(origin) >= STARTED).then_some(libc::SIGTERM)
    };
    let outcome = super::limited_with(quint.as_os_str(), set, limit, &recorded, &clock);
    let failure = outcome.expect_err("the job ran past its limit");
    assert_eq!(
        failure.to_string(),
        "Quint ran past 2 seconds; its leader ended and its process group was sent the stop's signals"
    );
    let Failure::Group { cause, .. } = failure else {
        panic!("{failure:?}");
    };
    assert_eq!(cause, Cause::Limit(limit));
    assert!(
        released.get().is_some(),
        "the pool read the cut's clock past the limit while the start was out"
    );
    assert!(
        answered.try_recv().is_ok(),
        "the start's setter took the release: the start was held"
    );
    let (decided, looked) = (decided.get(), looked.get());
    let whole = decided.duration_since(out.get());
    assert!(
        whole >= limit,
        "the stop was decided {whole:?} behind the cut's last reading, inside the job's limit"
    );
    let looked = looked.expect("the pool reads the record behind the start's return");
    let waited = decided.duration_since(looked);
    assert!(
        waited < limit * 2 - limit / 4,
        "the stop was decided {waited:?} behind the first look of the run's wait, whose limit \
         is {limit:?}"
    );
}

/// The role is a writer of two traces whose jobs have a limit. Its first job's stand-in starts
/// a member that ignores SIGTERM and waits at its gate. A thread of the role pins that member
/// and then sends the role SIGTERM. The writer records the signal, stops the job's process
/// group, so the member ends by the group's SIGKILL, claims no second job, publishes no trace
/// and returns 128 plus SIGTERM.
///
/// The writer's answer is timed from the signal: the thread reads the clock ahead of the
/// signal, and the writer returns inside twenty seconds of that reading, however long the
/// member's marker took. A writer that returns ahead of the signal gave no answer to it. The
/// wait for the marker is the role's setup and has [`setup`] as its bound, so a marker that
/// stays away is the role's own report: behind a setup that failed the thread sends no signal
/// and records SIGTERM through the writer's own record, as the writer's handler does. A signal
/// sent there could come ahead of the writer's handlers, which the role's other thread
/// installs, and end the role with its report unsaid.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_to_a_writer_with_a_limit_stops_its_job_and_ends_the_writer_with_the_signal_code() {
    use crate::restart::{rerun, started_again};
    use std::time::Instant;

    let Some(directory) = started_again(SIGNAL_START) else {
        return rerun(timed(), module_path!(), SIGNALLED, SIGNAL_START);
    };
    fs::create_dir(directory.join("quint")).unwrap();
    fs::write(directory.join("quint/standbys.qnt"), "module standbys {}\n").unwrap();
    let quint = directory.join("stand-in");
    let token = format!("signal-{}", std::process::id());
    let _gate = gated(&quint, &token, "wait");
    let out = directory.join("out");
    let marker = out.join("first/member");
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let args = [
        OsStr::new("--quint"),
        quint.as_os_str(),
        OsStr::new("--output"),
        out.as_os_str(),
        OsStr::new("--jobs"),
        OsStr::new("1"),
    ]
    .map(OsString::from);
    let traces = |_: &str| {
        Ok(["first", "second"]
            .map(|name| Trace::new(name.into(), 0, None, 0, |_, _| String::new(), Vec::new()))
            .into())
    };
    let (code, answered, pinned) = thread::scope(|scope| {
        let pin = scope.spawn(|| {
            let pinned = member_within(&marker, &token, setup());
            let sent = Instant::now();
            if pinned.is_ok() {
                // SAFETY: `kill` takes two integers and touches no memory of the caller.
                let signalled = unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
                assert_eq!(signalled, 0, "the role signals itself");
            } else {
                crate::process::INTERRUPT.record(libc::SIGTERM);
            }
            (pinned, sent)
        });
        let code = write_pooled(&pool, &directory, &args, traces, accept);
        let returned = Instant::now();
        let (pinned, sent) = pin.join().expect("the pin's thread ends");
        (code, returned.checked_duration_since(sent), pinned)
    });
    let pinned = pinned.expect("the member is pinned ahead of the signal");
    assert!(
        ends_within(&pinned, Duration::from_secs(10)),
        "the member {} outlived the stop of its job's process group",
        pinned.pid
    );
    assert!(
        answered.is_some_and(|answered| answered < Duration::from_secs(20)),
        "the writer returned {answered:?} behind the signal, as long as the job's own end takes"
    );
    assert_eq!(i32::from(code), 128 + libc::SIGTERM);
    assert!(out.join("first").is_dir(), "the first job started");
    assert!(
        !out.join("second").exists(),
        "the pool started a job behind the recorded signal"
    );
    assert!(!out.join("first.itf.json").exists());
}

/// The name of the case whose role is a writer that a signal ends.
#[cfg(target_os = "linux")]
const SIGNALLED: &str =
    "a_signal_to_a_writer_with_a_limit_stops_its_job_and_ends_the_writer_with_the_signal_code";

/// The variable that names the start of that case's role.
#[cfg(target_os = "linux")]
const SIGNAL_START: &str = "KESTRIKE_POOL_SIGNAL_START";

/// A role of [`SIGNALLED`] whose setup is spent at its first look reports that itself. The case
/// hands the role a reading of zero in [`BEGAN`], the clock's earliest, once the clock stands a
/// whole budget of a role behind it, so the role's [`setup`] is zero and its wait for the
/// marker fails at once, ahead of the writer's handlers or behind them. The clock is the host's
/// monotonic one, which counts from the boot: on a host that booted less than a budget ago the
/// case sleeps until that budget has passed, 300 seconds at the longest. The role ends by
/// libtest's status and by no signal, which `rerun_failed` requires, and its report holds the
/// setup's sentence.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_role_whose_setup_is_spent_reports_that_itself() {
    while Duration::from_nanos(monotonic()) < crate::restart::RERUN {
        thread::sleep(Duration::from_millis(100));
    }
    let mut launcher =
        std::process::Command::new(std::env::current_exe().expect("the test executable"));
    launcher.env(BEGAN, "0");
    let (stdout, _, report) =
        crate::restart::rerun_failed(launcher, module_path!(), SIGNALLED, SIGNAL_START);
    assert!(stdout.contains("setup: no member published"), "{report}");
}

/// The leader ends on its own while its member runs, and the writer's signal is recorded
/// between two reads of the leader: the first read of the record returns `None`, and the leader
/// is waitable by the next read of it. `led` reads the leader and leaves it unreaped, finds the
/// signal and stops the group the leader left. The member ends by the group's SIGKILL, and the
/// failure names the signal and the leader's own status.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_recorded_as_the_leader_ends_stops_the_group_the_leader_left() {
    use super::super::quint::{Cause, Failure, led};
    use crate::process::{self, Held};

    let scratch = Scratch::new("pool-led-signal");
    let quint = scratch.0.join("quint");
    let token = format!("led-{}", std::process::id());
    let rest = "while [ ! -e go ]; do sleep 0.01; done\nexit 0";
    let _gate = gated(&quint, &token, rest);
    let mut child = crate::process::tests::Held::new(leader(&quint, &scratch.0));
    let pinned = member(&scratch.0.join("member"), &token);
    let (pid, go) = (child.id(), scratch.0.join("go"));
    let reads = std::cell::Cell::new(0_u32);
    let recorded = || {
        reads.set(reads.get() + 1);
        if reads.get() > 1 {
            return Some(libc::SIGTERM);
        }
        let state = process::held(pid).ok();
        assert_eq!(
            state,
            Some(Held::Running),
            "the leader runs at the first read"
        );
        fs::write(&go, "").expect("the case releases the leader");
        let begun = std::time::Instant::now();
        while process::held(pid).ok() == Some(Held::Running) {
            assert!(
                begun.elapsed() < Duration::from_secs(10),
                "the released leader ends"
            );
            thread::sleep(Duration::from_millis(1));
        }
        None
    };
    let outcome = if pinned.is_ok() {
        led(
            &mut child,
            Duration::from_secs(60),
            &recorded,
            &mut process::pidfd,
        )
    } else {
        Ok(())
    };
    let _ = child.kill();
    let _ = child.wait();
    let pinned = pinned.expect("the member is pinned while the leader runs");
    assert!(
        ends_within(&pinned, Duration::from_secs(10)),
        "the member {} outlived the stop of the group its leader left: {outcome:?}",
        pinned.pid
    );
    let Err(Failure::Group {
        cause,
        end: Ok(Some(status)),
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(cause, Cause::Signal(libc::SIGTERM));
    assert!(
        status.success(),
        "the reaped status is the leader's own: {status}"
    );
}

/// The kernel refuses the process descriptor of the stop with `EPERM`, so the stop sends no
/// signal. For a job at its limit and for one behind a recorded signal, `led` then holds the
/// leader unreaped, ends it and its group by its id, reaps it and keeps the stop's error. The
/// member ignores SIGTERM and ends by that SIGKILL. The row of the limit records no signal
/// until [`rescued`] holds one, so a wait that lost its limit fails that row on its cause. The
/// case runs in a role of its own, as [`in_role`] states.
#[cfg(target_os = "linux")]
#[test]
fn a_refused_stop_ends_the_leader_and_its_group_by_the_leaders_id() {
    use super::super::quint::{Cause, Failure, led};
    use std::os::unix::process::ExitStatusExt;

    const NAME: &str = "a_refused_stop_ends_the_leader_and_its_group_by_the_leaders_id";
    if !in_role(NAME, "KESTRIKE_POOL_REFUSED_STOP") {
        return;
    }
    let short = Duration::from_millis(300);
    let long = Duration::from_secs(60);
    for (row, limit, signal) in [("limit", short, None), ("signal", long, Some(libc::SIGHUP))] {
        let scratch = Scratch::new("pool-refused-stop");
        let quint = scratch.0.join("quint");
        let token = format!("refused-{row}-{}", std::process::id());
        let _gate = gated(&quint, &token, "wait");
        let mut child = leader(&quint, &scratch.0);
        let held = crate::process_support::Pinned::child(&child);
        let pinned = member_within(&scratch.0.join("member"), &token, setup());
        let mut opens = 0;
        let mut refuse = |_: u32| {
            opens += 1;
            Err(io::Error::from_raw_os_error(libc::EPERM))
        };
        let rescue = rescued();
        let outcome = led(&mut child, limit, &|| signal.or_else(&rescue), &mut refuse);
        let probed = held.signal(0);
        let left = child.try_wait();
        let ended = pinned
            .as_ref()
            .is_ok_and(|member| ends_within(member, Duration::from_secs(10)));
        let _ = child.kill();
        let _ = child.wait();
        let pinned = pinned.unwrap_or_else(|error| panic!("{row}: {error}"));
        assert!(
            ended,
            "{row}: the member {} outlived the refused stop: {outcome:?}",
            pinned.pid
        );
        assert!(
            matches!(probed, Ok(false)),
            "{row}: the refused stop left its leader unreaped: {probed:?}"
        );
        assert_eq!(opens, 1, "{row}: the stop opens its descriptor once");
        let Err(Failure::Group {
            cause,
            end: Err(error),
        }) = outcome
        else {
            panic!("{row}: {outcome:?}");
        };
        assert_eq!(cause, signal.map_or(Cause::Limit(limit), Cause::Signal));
        assert_eq!(
            error.kind(),
            io::ErrorKind::PermissionDenied,
            "{row}: {error}"
        );
        let status = left
            .expect("the handle reads")
            .unwrap_or_else(|| panic!("{row}: the refused stop left the leader running"));
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{row}: {status}");
    }
}

/// The leader has ended on its own and waits unreaped while its member runs, and the kernel
/// refuses the process descriptor of the stop. The refused stop made no wait, so `stopped` reads
/// the leader through a read that leaves it unreaped, ends the group by the leader's id and
/// reaps the leader with its own status.
#[cfg(target_os = "linux")]
#[test]
fn a_refused_stop_ends_the_group_of_a_leader_that_has_ended() {
    use super::super::quint::stopped;
    use crate::process::{self, Held};

    let scratch = Scratch::new("pool-refused-ended");
    let quint = scratch.0.join("quint");
    let token = format!("refused-ended-{}", std::process::id());
    let rest = "while [ ! -e go ]; do sleep 0.01; done\nexit 0";
    let _gate = gated(&quint, &token, rest);
    let mut child = crate::process::tests::Held::new(leader(&quint, &scratch.0));
    let held = crate::process_support::Pinned::child(&child);
    let pinned = member(&scratch.0.join("member"), &token);
    fs::write(scratch.0.join("go"), "").expect("the case releases the leader");
    let begun = std::time::Instant::now();
    while process::held(child.id()).ok() == Some(Held::Running)
        && begun.elapsed() < Duration::from_secs(10)
    {
        thread::sleep(Duration::from_millis(1));
    }
    let ended = process::held(child.id()).ok();
    let mut refuse = |_: u32| Err(io::Error::from_raw_os_error(libc::EPERM));
    let outcome = stopped(&mut child, &mut refuse);
    let probed = held.signal(0);
    let left = child.try_wait();
    let stopped = pinned
        .as_ref()
        .is_ok_and(|member| ends_within(member, Duration::from_secs(10)));
    let _ = child.kill();
    let _ = child.wait();
    let pinned = pinned.expect("the member is pinned while the leader runs");
    assert_eq!(
        ended,
        Some(Held::Ended(0)),
        "the leader ended ahead of the stop"
    );
    assert!(
        stopped,
        "the member {} outlived the refused stop: {outcome:?}",
        pinned.pid
    );
    assert!(
        matches!(probed, Ok(false)),
        "the refused stop left its leader unreaped: {probed:?}"
    );
    let error = outcome.expect_err("the refused stop is the result");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
    let status = left
        .expect("the handle reads")
        .expect("the refused stop left the leader unreaped");
    assert!(status.success(), "{status}");
}

/// A seccomp filter fails `waitid` with `EACCES` on the case's thread, so the case runs in a
/// process of its own. A listener counts the thread's `kill` calls.
#[cfg(target_os = "linux")]
#[test]
fn a_refused_stop_behind_a_failed_read_of_the_leader_sends_no_signal() {
    use super::super::quint::stopped;
    use crate::process_support::{Pinned, answering, call_answered, continued};
    use crate::restart::{case_id, rerun, started_alone};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const NAME: &str = "a_refused_stop_behind_a_failed_read_of_the_leader_sends_no_signal";
    const START: &str = "KESTRIKE_POOL_REFUSED_UNREAD";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        return rerun(timed(), module_path!(), NAME, START);
    }
    let scratch = Scratch::new("pool-refused-unread");
    let quint = scratch.0.join("quint");
    let token = format!("refused-unread-{}", std::process::id());
    let _gate = gated(&quint, &token, "wait");
    let mut child = leader(&quint, &scratch.0);
    let held = Pinned::child(&child);
    let pinned = member_within(&scratch.0.join("member"), &token, setup());
    let kills = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&kills);
    let _answers = answering(libc::SYS_kill, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        continued()
    });
    call_answered(libc::SYS_waitid, libc::EACCES);
    let unread = crate::process::held(child.id());
    let mut refuse = |_: u32| Err(io::Error::from_raw_os_error(libc::EPERM));
    let outcome = stopped(&mut child, &mut refuse);
    let sent = kills.load(Ordering::SeqCst);
    let left = child.try_wait();
    let member_runs = pinned.as_ref().map(|member| !member.ended());
    let own = child.kill();
    let counted = kills.load(Ordering::SeqCst);
    let _ = child.wait();
    drop(held);
    assert_eq!(
        unread.as_ref().err().and_then(io::Error::raw_os_error),
        Some(libc::EACCES),
        "premise: the read of the leader fails: {unread:?}"
    );
    assert_eq!(member_runs, Ok(true), "the member ran behind the stop");
    assert_eq!(sent, 0, "kill calls of the stop: {outcome:?}");
    assert!(
        matches!(left, Ok(None)),
        "the leader ran behind the stop: {left:?}"
    );
    own.expect("the case ends its leader");
    assert_eq!(counted, 1, "premise: the listener counts the case's kill");
    let error = outcome.expect_err("the refused stop is the result");
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied, "{error}");
}

/// The leader exits with status 0 and remains unreaped while its group member runs. The stop's
/// open returns a descriptor for `/dev/null`, so the stop's first `waitid` on that descriptor
/// fails. The group member exits within 10 seconds, and `stopped` returns the stop's error.
#[cfg(target_os = "linux")]
#[test]
fn a_stop_whose_descriptor_cannot_be_read_ends_the_group_of_a_leader_that_has_ended() {
    use super::super::quint::stopped;
    use crate::process::{self, Held};

    let scratch = Scratch::new("pool-unread-ended");
    let quint = scratch.0.join("quint");
    let token = format!("unread-ended-{}", std::process::id());
    let rest = "while [ ! -e go ]; do sleep 0.01; done\nexit 0";
    let _gate = gated(&quint, &token, rest);
    let mut child = crate::process::tests::Held::new(leader(&quint, &scratch.0));
    let held = crate::process_support::Pinned::child(&child);
    let pinned = member(&scratch.0.join("member"), &token);
    fs::write(scratch.0.join("go"), "").expect("the case releases the leader");
    let begun = std::time::Instant::now();
    while process::held(child.id()).ok() == Some(Held::Running)
        && begun.elapsed() < Duration::from_secs(10)
    {
        thread::sleep(Duration::from_millis(1));
    }
    let ended = process::held(child.id()).ok();
    let mut opens = 0;
    let mut unreadable = |_: u32| {
        opens += 1;
        fs::File::open("/dev/null").map(std::os::fd::OwnedFd::from)
    };
    let outcome = stopped(&mut child, &mut unreadable);
    let probed = held.signal(0);
    let member_ended = pinned
        .as_ref()
        .is_ok_and(|pinned| ends_within(pinned, Duration::from_secs(10)));
    let left = child.try_wait();
    let _ = child.kill();
    let _ = child.wait();
    let pinned = pinned.expect("the member is pinned while the leader runs");
    assert_eq!(
        ended,
        Some(Held::Ended(0)),
        "the leader ended ahead of the stop"
    );
    assert_eq!(opens, 1, "the stop opens its descriptor once");
    assert!(
        member_ended,
        "the member {} outlived the stop whose descriptor cannot be read: {outcome:?}",
        pinned.pid
    );
    assert!(
        matches!(probed, Ok(false)),
        "the stop left its leader unreaped: {probed:?}"
    );
    let error = outcome.expect_err("the stop's refusal is the result");
    assert!(
        error
            .to_string()
            .contains("waitid on the leader's descriptor"),
        "{error}"
    );
    let status = left
        .expect("the handle reads")
        .expect("the stop left the leader unreaped");
    assert!(status.success(), "{status}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_failed_read_of_a_running_leader_stops_its_group() {
    use super::super::quint::{Failure, led_by};
    use std::os::unix::process::ExitStatusExt;

    let scratch = Scratch::new("pool-unread-leader");
    let quint = scratch.0.join("quint");
    let token = format!("unread-leader-{}", std::process::id());
    let _gate = gated(&quint, &token, "wait");
    let mut child = leader(&quint, &scratch.0);
    let held = crate::process_support::Pinned::child(&child);
    let pinned = member(&scratch.0.join("member"), &token);
    let mut reads = 0;
    let mut unread = |_: u32| {
        reads += 1;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let long = Duration::from_secs(60);
    let open = &mut crate::process::pidfd;
    let outcome = led_by(&mut child, long, &|| None, open, &mut unread);
    let probed = held.signal(0);
    let member_ended = pinned
        .as_ref()
        .is_ok_and(|pinned| ends_within(pinned, Duration::from_secs(10)));
    let left = child.try_wait();
    let _ = child.kill();
    let _ = child.wait();
    let pinned = pinned.expect("the member is pinned while the leader runs");
    assert_eq!(reads, 1, "the first failed read ends the wait");
    assert!(
        member_ended,
        "the member {} outlived the failed read: {outcome:?}",
        pinned.pid
    );
    assert!(
        matches!(probed, Ok(false)),
        "the stop left its leader unreaped: {probed:?}"
    );
    let Err(Failure::Wait(error)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(error.raw_os_error(), Some(libc::EIO), "{error}");
    let status = left
        .expect("the handle reads")
        .expect("the stop reaped the leader");
    assert!(status.signal().is_some(), "{status}");
}

/// `led_by` treats `EINTR` as `Held::Running`, so retries share the original job deadline. The
/// wait's signal record is [`rescued`], so a wait that lost that deadline fails the case on its
/// cause. The case runs in a role of its own, as [`in_role`] states, so a read that is taken
/// again with no look at the deadline or the record ends with the role.
#[cfg(target_os = "linux")]
#[test]
fn a_read_of_the_leader_that_a_signal_interrupts_is_taken_again_under_the_job_s_limit() {
    use super::super::quint::{Cause, Failure, led_by};
    use std::os::unix::process::ExitStatusExt;

    const NAME: &str =
        "a_read_of_the_leader_that_a_signal_interrupts_is_taken_again_under_the_job_s_limit";
    if !in_role(NAME, "KESTRIKE_POOL_INTERRUPTED_READ") {
        return;
    }
    let scratch = Scratch::new("pool-interrupted-read");
    let quint = scratch.0.join("quint");
    let token = format!("interrupted-read-{}", std::process::id());
    let _gate = gated(&quint, &token, "wait");
    let mut child = leader(&quint, &scratch.0);
    let pinned = member_within(&scratch.0.join("member"), &token, setup());
    let mut reads = 0;
    let mut interrupted = |_: u32| {
        reads += 1;
        Err(io::Error::from_raw_os_error(libc::EINTR))
    };
    let limit = Duration::from_millis(300);
    let open = &mut crate::process::pidfd;
    let at = std::time::Instant::now();
    let outcome = led_by(&mut child, limit, &rescued(), open, &mut interrupted);
    let elapsed = at.elapsed();
    let member_ended = pinned
        .as_ref()
        .is_ok_and(|pinned| ends_within(pinned, Duration::from_secs(10)));
    let left = child.try_wait();
    let _ = child.kill();
    let _ = child.wait();
    assert!(reads >= 2, "{reads} reads: the first one ended the wait");
    assert!(member_ended, "the member outlived the limit: {outcome:?}");
    let Err(Failure::Group { cause, end }) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(matches!(cause, Cause::Limit(passed) if passed == limit));
    assert!(
        elapsed >= limit,
        "the wait ended {elapsed:?} behind its start"
    );
    let status = end
        .expect("the stop succeeds")
        .expect("the stop reaped the leader");
    assert!(status.signal().is_some(), "{status}");
    assert!(matches!(left, Ok(Some(_))), "{left:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_leader_that_another_waiter_reaped_ends_the_wait_and_opens_no_stop() {
    use super::super::quint::{Failure, led_by};

    let mut child = std::process::Command::new("true")
        .spawn()
        .expect("true starts");
    let mut opens = 0;
    let mut open = |id: u32| {
        opens += 1;
        crate::process::pidfd(id)
    };
    let mut gone = |_: u32| Ok(crate::process::Held::Gone);
    let long = Duration::from_secs(60);
    let outcome = led_by(&mut child, long, &|| None, &mut open, &mut gone);
    let _ = child.wait();
    let Err(Failure::Wait(error)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
    assert_eq!(opens, 0, "a stop opened the id of a reaped leader");
}

#[cfg(target_os = "linux")]
#[test]
fn a_starter_thread_that_ends_with_no_answer_is_reported_with_what_holds_of_a_child() {
    use super::super::quint::{Failure, launched};

    let set = |_: &mut std::process::Command| panic!("the settings fail");
    let program = std::ffi::OsStr::new("true");
    let outcome = launched(program, set, Duration::from_secs(30), &|| None);
    let Err(Failure::Start(error)) = outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        error.to_string(),
        "the thread that starts Quint ended with no answer; no child reported itself"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_report_end_at_a_standard_stream_s_number_moves_above_the_three() {
    use super::super::quint::above_streams;
    use crate::restart::{case_id, rerun, started_alone};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    const NAME: &str = "a_report_end_at_a_standard_stream_s_number_moves_above_the_three";
    const START: &str = "KESTRIKE_POOL_ABOVE_STREAMS";
    if started_alone(START, &case_id(module_path!(), NAME)).is_none() {
        let command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        return rerun(command, module_path!(), NAME, START);
    }
    let mut ends = [-1; 2];
    // SAFETY: the role runs this case alone on one test thread, so no other thread uses the
    // numbers 0 and 1 while they are closed. `ends` outlives `pipe`.
    let (saved, piped) = unsafe {
        let saved = libc::dup(libc::STDOUT_FILENO);
        libc::close(libc::STDIN_FILENO);
        libc::close(libc::STDOUT_FILENO);
        (saved, libc::pipe(ends.as_mut_ptr()))
    };
    if (piped, ends) != (0, [0, 1]) {
        // SAFETY: `saved` is the copy of standard output that `dup` returned above.
        unsafe { libc::dup2(saved, libc::STDOUT_FILENO) };
        panic!("the pipe took {ends:?} with status {piped}");
    }
    // SAFETY: `pipe` returned 0, so `ends[1]` is an open descriptor that the case owns.
    let moved = above_streams(unsafe { OwnedFd::from_raw_fd(ends[1]) });
    let mut byte = [7_u8];
    // SAFETY: `byte` provides one readable byte for `write` and one writable byte for `read`.
    let (first, restored, carried, flags) = unsafe {
        let first = libc::fcntl(ends[1], libc::F_GETFD);
        let restored = libc::dup2(saved, libc::STDOUT_FILENO);
        let copy = moved.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let wrote = libc::write(copy, byte.as_ptr().cast(), 1);
        let carried = wrote + libc::read(ends[0], byte.as_mut_ptr().cast(), 1);
        (first, restored, carried, libc::fcntl(copy, libc::F_GETFD))
    };
    assert_eq!(restored, 1, "standard output is restored");
    let moved = moved.expect("the copy is made");
    assert!(moved.as_raw_fd() > libc::STDERR_FILENO, "{moved:?}");
    assert_eq!(first, -1, "the end kept its first number");
    assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC, "{flags}");
    assert_eq!(
        carried, 2,
        "the copy writes to the pipe that number 0 reads"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_started_leader_that_reaches_no_worker_is_stopped_with_its_group() {
    use super::super::quint::Handed;
    use crate::process::{self, Held};
    use std::os::fd::AsRawFd;
    use std::sync::mpsc;

    for row in ["queued", "refused"] {
        let scratch = Scratch::new("pool-handed");
        let quint = scratch.0.join("quint");
        let token = format!("handed-{row}-{}", std::process::id());
        let _gate = gated(&quint, &token, "wait");
        let child = leader(&quint, &scratch.0);
        let pinned = member(&scratch.0.join("member"), &token);
        let own = process::pidfd(child.id()).expect("the leader's descriptor opens");
        let (handed, taken) = mpsc::channel();
        if row == "queued" {
            handed
                .send(Handed::new(child))
                .expect("the receiver stands");
            drop(taken);
        } else {
            drop(taken);
            drop(handed.send(Handed::new(child)));
        }
        let pinned = pinned.unwrap_or_else(|error| panic!("{row}: {error}"));
        assert!(
            ends_within(&pinned, Duration::from_secs(10)),
            "{row}: the member {} outlived the drop",
            pinned.pid
        );
        let through = libc::id_t::try_from(own.as_raw_fd()).expect("an open descriptor");
        let reaped = process::answered(libc::P_PIDFD, through, libc::WNOHANG);
        assert_eq!(reaped.ok(), Some(Held::Gone), "{row}: the leader is reaped");
    }
}

/// `piped` is a pipe whose ends close at an `execve`: its read end and its write end.
#[cfg(target_os = "linux")]
fn piped() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
    use std::os::fd::{FromRawFd, OwnedFd};

    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(made, 0, "{}", io::Error::last_os_error());
    // SAFETY: `pipe2` returned two open descriptors that these two values alone own.
    unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) }
}

/// `readable` polls the read end `end` for up to `wait` and returns whether it holds a byte.
#[cfg(target_os = "linux")]
fn readable(end: &std::os::fd::OwnedFd, wait: Duration) -> bool {
    use std::os::fd::AsRawFd;

    let mut polled = libc::pollfd {
        fd: end.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let wait = libc::c_int::try_from(wait.as_millis()).expect("the wait fits an int");
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    let found = unsafe { libc::poll(&raw mut polled, 1, wait) };
    assert!(found >= 0, "the poll: {}", io::Error::last_os_error());
    found == 1 && polled.revents & libc::POLLIN != 0
}

/// `stalled` starts a job through `launched` whose child blocks in a hook, behind its report
/// and its own process group and ahead of its search, until the case writes to the hook's pipe.
/// With `signal`, the writer's record returns it once the child has written that it reached the
/// hook. The case writes to the pipe eight seconds in, so a start that waits for the child
/// returns then with a running job. `stalled` returns the outcome, the time `launched` took and
/// whether the stand-in ran.
#[cfg(target_os = "linux")]
fn stalled(
    limit: Duration,
    signal: Option<i32>,
) -> (Result<(), super::super::quint::Failure>, Duration, bool) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;

    let scratch = Scratch::new("pool-stalled-start");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 60\n");
    let (gate, opened) = piped();
    let (reached, arrived) = piped();
    let (blocks, arrives) = (gate.as_raw_fd(), arrived.as_raw_fd());
    let directory = scratch.0.clone();
    let set = move |command: &mut std::process::Command| {
        command.current_dir(&directory).stdout(Stdio::null());
        // SAFETY: the hook runs in the forked child ahead of `execve` and calls `write` and
        // `read` alone, both async-signal-safe, on descriptors the case holds open through the
        // fork. It allocates nothing.
        unsafe {
            command.pre_exec(move || {
                let mut byte = 0_u8;
                libc::write(arrives, (&raw const byte).cast(), 1);
                libc::read(blocks, (&raw mut byte).cast(), 1);
                Ok(())
            });
        }
    };
    let at_hook = std::cell::Cell::new(false);
    let asked = std::cell::Cell::new(false);
    let recorded = || {
        let wait = if asked.replace(true) { 0 } else { 30 };
        if !at_hook.get() && readable(&reached, Duration::from_secs(wait)) {
            at_hook.set(true);
        }
        signal.filter(|_| at_hook.get())
    };
    let (done, ended) = mpsc::channel::<()>();
    let opens = opened.as_raw_fd();
    let (outcome, elapsed) = thread::scope(|scope| {
        scope.spawn(move || {
            if ended.recv_timeout(Duration::from_secs(8)).is_err() {
                // SAFETY: `write` reads one byte of a live local through a descriptor the case
                // holds open.
                unsafe { libc::write(opens, [0_u8].as_ptr().cast(), 1) };
            }
        });
        let at = std::time::Instant::now();
        let outcome = super::limited(quint.as_os_str(), set, limit, &recorded);
        let elapsed = at.elapsed();
        drop(done);
        (outcome, elapsed)
    });
    let ran = scratch.0.join("ran").exists();
    (outcome, elapsed, ran)
}

/// `cut` holds the outcome of a stalled start to a cut by `cause`: the start's child was reaped
/// with SIGKILL as its end, inside five seconds and ahead of the case's release of the hook, and
/// the stand-in stayed unstarted.
#[cfg(target_os = "linux")]
fn cut(
    stalled: (Result<(), super::super::quint::Failure>, Duration, bool),
    cause: super::super::quint::Cause,
) {
    use super::super::quint::Failure;
    use std::os::unix::process::ExitStatusExt;

    let (outcome, elapsed, ran) = stalled;
    let failure = match outcome {
        Ok(()) => panic!("the stalled start returned a job {elapsed:?} in"),
        Err(failure) => failure,
    };
    let Failure::Group {
        cause: found,
        end: Ok(Some(status)),
    } = failure
    else {
        panic!("{failure:?}");
    };
    assert_eq!(found, cause);
    assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    assert!(!ran, "the cut start ran its program");
}

/// The child of a job's start blocks ahead of its search, and the writer records a signal
/// while it blocks. `launched` ends the child through its process descriptor, reaps it and
/// returns the signal as the cause, while the hook still blocks.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_recorded_while_a_start_blocks_ends_the_starts_child() {
    use super::super::quint::Cause;

    let stalled = stalled(Duration::from_secs(60), Some(libc::SIGTERM));
    cut(stalled, Cause::Signal(libc::SIGTERM));
}

/// The child of a job's start blocks ahead of its search past the job's limit. `launched` ends
/// the child at that bound, reaps it and returns the bound as the cause.
#[cfg(target_os = "linux")]
#[test]
fn a_start_that_blocks_past_the_limit_ends_the_starts_child() {
    use super::super::quint::Cause;

    let limit = Duration::from_millis(500);
    let stalled = stalled(limit, None);
    assert!(stalled.1 >= limit, "{:?}", stalled.1);
    cut(stalled, Cause::Start(limit));
}

/// The start blocks on its own thread ahead of its fork, so no child reports an id and the cut
/// has no process to signal. `launched` returns ten seconds behind the cut with an error that
/// says the start stayed out.
///
/// The body runs in the role that `signalled_role` starts: the case `name`, started again in a
/// process of its own under the variable `start`. The role requires of its own process the
/// arguments of one exact case on one test thread, written here apart from the words the rerun
/// gives. With `planted`, the stand-in's first line stands in the role's directory ahead of the
/// start, as a start that ran its program leaves it, so the role's last assertion fails.
#[cfg(target_os = "linux")]
fn a_start_that_stays_out(name: &str, start: &str, planted: bool) {
    use super::super::quint::{Cause, Failure};
    use std::sync::mpsc;

    let Some(directory) = signalled_role(name, start) else {
        return;
    };
    let role = format!("fixtures::pooled::tests::{name}");
    let given: Vec<String> = std::env::args().skip(1).collect();
    assert_eq!(
        given,
        ["--exact", "--test-threads=1", role.as_str()],
        "the role runs as one exact case on one test thread"
    );
    let quint = directory.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 60\n");
    let ran = directory.join("ran");
    if planted {
        fs::write(&ran, "ran\n").expect("the planted line is written");
    }
    let (release, held) = mpsc::channel::<()>();
    let (resumed, ended) = mpsc::channel::<()>();
    let set = move |command: &mut std::process::Command| {
        let _ = held.recv();
        command.current_dir(&directory).stdout(Stdio::null());
        let _ = resumed.send(());
    };
    let at = std::time::Instant::now();
    let outcome = super::limited(quint.as_os_str(), set, Duration::from_secs(60), &|| {
        Some(libc::SIGHUP)
    });
    let elapsed = at.elapsed();
    release.send(()).expect("the start's thread waits");
    let Err(Failure::Group {
        cause,
        end: Err(error),
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(cause, Cause::Signal(libc::SIGHUP));
    assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
    assert_eq!(
        error.to_string(),
        "the start stayed out behind its cut; its permit is taken, so it starts no Quint"
    );
    assert!(
        elapsed >= Duration::from_secs(10) && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(30)),
        Ok(()),
        "the released start stayed out"
    );
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(30)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the start's thread stayed out behind its release"
    );
    assert!(
        !ran.exists(),
        "the start ran its program behind its worker's return"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_that_stays_out_is_reported_and_starts_no_job_once_released() {
    a_start_that_stays_out(
        "a_start_that_stays_out_is_reported_and_starts_no_job_once_released",
        "KESTRIKE_POOL_LATE_START",
        false,
    );
}

/// The planted mutation: a role whose last assertion fails, on the stand-in's line that stands
/// ahead of the start. The role is a child of the case that started it, and that case fails on
/// the child's failed run: its message opens with the assertion that the child's case passes
/// and holds the child's own report, with the role's failed assertion and libtest's summary of
/// one failed case. A case that took the planted role's run as a pass would return here with
/// no failure.
#[cfg(target_os = "linux")]
#[test]
fn negative_control_a_role_whose_last_assertion_fails_fails_the_case_that_started_it() {
    const NAME: &str =
        "negative_control_a_role_whose_last_assertion_fails_fails_the_case_that_started_it";
    const START: &str = "KESTRIKE_POOL_LATE_START_PLANTED";
    if crate::restart::started_again(START).is_some() {
        a_start_that_stays_out(NAME, START, true);
        return;
    }
    let failed = std::panic::catch_unwind(|| a_start_that_stays_out(NAME, START, true))
        .expect_err("the planted role's run was taken as a pass");
    let message = failed
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| failed.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(
        message.starts_with("the child's case passes:"),
        "the case failed otherwise than on its child's run: {message}"
    );
    for line in [
        "the start ran its program behind its worker's return",
        "test result: FAILED. 0 passed; 1 failed;",
    ] {
        assert!(message.contains(line), "{line:?} in {message}");
    }
}

/// The case holds a child of another thread ahead of its program for the reap limit of the cut.
/// Such a child holds each start through `fork` of its process whose child's end of the socket
/// pair it inherited, so the case runs in a process of its own.
#[cfg(target_os = "linux")]
#[test]
fn a_start_that_stays_out_starts_no_job_beside_a_child_that_holds_the_writers_descriptors() {
    use super::super::quint::{Cause, Failure};
    use crate::restart::{Holder, case_id, rerun, started_alone};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;

    const NAME: &str =
        "a_start_that_stays_out_starts_no_job_beside_a_child_that_holds_the_writers_descriptors";
    const START: &str = "KESTRIKE_POOL_HELD_START";
    let Some(directory) = started_alone(START, &case_id(module_path!(), NAME)) else {
        let command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        return rerun(command, module_path!(), NAME, START);
    };
    let quint = directory.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 60\n");
    let ran = directory.join("ran");
    let (release, held) = mpsc::channel::<()>();
    let (resumed, ended) = mpsc::channel::<()>();
    let (searched, searches) = piped();
    let marks = searches.as_raw_fd();
    let set = move |command: &mut std::process::Command| {
        let _ = held.recv();
        command.current_dir(&directory).stdout(Stdio::null());
        // SAFETY: the hook runs in the forked child ahead of `execve` and calls `write` alone,
        // which is async-signal-safe, on a descriptor the case holds open through the fork. It
        // allocates nothing.
        unsafe {
            command.pre_exec(move || {
                let byte = 0_u8;
                libc::write(marks, (&raw const byte).cast(), 1);
                Ok(())
            });
        }
        let _ = resumed.send(());
    };
    let holder = std::cell::RefCell::new(None);
    let recorded = || {
        holder.borrow_mut().get_or_insert_with(Holder::forked);
        Some(libc::SIGHUP)
    };
    let outcome = super::limited(quint.as_os_str(), set, Duration::from_secs(60), &recorded);
    release.send(()).expect("the start's thread waits");
    let resumed = ended.recv_timeout(Duration::from_secs(30));
    let left = ended.recv_timeout(Duration::from_secs(30));
    let searched = readable(&searched, Duration::ZERO);
    let ran = ran.exists();
    let holder = holder.into_inner();
    holder.expect("the cut read the writer's record").released();
    let Err(Failure::Group {
        cause,
        end: Err(error),
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(cause, Cause::Signal(libc::SIGHUP));
    assert_eq!(resumed, Ok(()), "the released start stayed out");
    assert_eq!(
        left,
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the start's thread stayed out behind its release"
    );
    assert!(
        !searched,
        "the start's child passed its first hook behind its worker's return: {error}"
    );
    assert!(
        !ran,
        "the start ran its program behind its worker's return: {error}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_released_inside_the_wait_behind_its_cut_starts_no_quint() {
    use super::super::quint::{Cause, Failure};
    use std::os::fd::AsRawFd;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::sync::mpsc;

    let scratch = Scratch::new("pool-start-released-inside-the-cut");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 60\n");
    let (release, held) = mpsc::channel::<()>();
    let (resumed, ended) = mpsc::channel::<()>();
    let (passed, passes) = piped();
    let (directory, marks) = (scratch.0.clone(), passes.as_raw_fd());
    let set = move |command: &mut std::process::Command| {
        let _ = held.recv();
        command.current_dir(&directory).stdout(Stdio::null());
        // SAFETY: the hook runs in the forked child ahead of `execve` and calls `write` alone,
        // which is async-signal-safe, on a descriptor the case holds open through the fork. It
        // allocates nothing.
        unsafe {
            command.pre_exec(move || {
                let byte = 0_u8;
                libc::write(marks, (&raw const byte).cast(), 1);
                Ok(())
            });
        }
        let _ = resumed.send(());
    };
    let reads = std::cell::Cell::new(0_u32);
    let recorded = || {
        reads.set(reads.get() + 1);
        if reads.get() == 2 {
            release.send(()).expect("the start's thread waits");
        }
        Some(libc::SIGHUP)
    };
    let outcome = super::limited(quint.as_os_str(), set, Duration::from_secs(60), &recorded);
    let resumed = ended.recv_timeout(Duration::from_secs(30));
    let left = ended.recv_timeout(Duration::from_secs(30));
    let passed = readable(&passed, Duration::ZERO);
    let ran = scratch.0.join("ran").exists();
    assert_eq!(resumed, Ok(()), "the released start stayed out");
    assert_eq!(
        left,
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the start's thread stayed out behind its release"
    );
    assert!(
        !passed,
        "the start's child passed its permit behind the cut: {outcome:?}"
    );
    assert!(
        !ran,
        "the start ran its program behind the cut: {outcome:?}"
    );
    match outcome {
        Err(Failure::Group {
            cause,
            end: Err(error),
        }) => {
            assert_eq!(cause, Cause::Signal(libc::SIGHUP));
            assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
            assert_eq!(
                error.to_string(),
                "the start stayed out behind its cut; its permit is taken, so it starts no Quint"
            );
        }
        Err(Failure::Group {
            cause,
            end: Ok(Some(status)),
        }) => {
            assert_eq!(cause, Cause::Signal(libc::SIGHUP));
            assert_eq!(status.signal(), Some(libc::SIGKILL), "{status}");
        }
        outcome => panic!("{outcome:?}"),
    }
    drop(passes);
}

#[cfg(target_os = "linux")]
#[test]
fn a_start_through_started_that_stays_out_starts_no_job_once_released() {
    use std::sync::mpsc;

    let Some(directory) = signalled_role(
        "a_start_through_started_that_stays_out_starts_no_job_once_released",
        "KESTRIKE_POOL_LATE_STARTED",
    ) else {
        return;
    };
    let quint = directory.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 60\n");
    record_signals(Some(Duration::ZERO)).expect("the writer records its signals");
    raise(libc::SIGTERM);
    let (release, held) = mpsc::channel::<()>();
    let (resumed, ended) = mpsc::channel::<()>();
    let factory = move || {
        let _ = held.recv();
        let _ = resumed.send(());
        Stdio::null()
    };
    let limit = Some(Duration::from_secs(60));
    let outcome = started(quint.as_os_str(), &[], &directory, factory, limit);
    release.send(()).expect("the start's thread waits");
    let told = outcome.as_ref().map_err(told);
    assert_eq!(
        told,
        Err(format!(
            "the writer took signal {}; the start stayed out behind its cut; its permit is \
             taken, so it starts no Quint",
            libc::SIGTERM
        )),
        "{outcome:?}"
    );
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(30)),
        Ok(()),
        "the released start stayed out"
    );
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(30)),
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the start's thread stayed out behind its release"
    );
    assert!(
        !directory.join("ran").exists(),
        "the start ran its program behind its worker's return"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_running_job_holds_no_permit() {
    let permits = || {
        let held = fs::read_dir("/proc/self/fd").expect("the descriptors are listed");
        held.filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
            .filter(|link| link.to_string_lossy().contains("eventfd"))
            .count()
    };
    let Some(directory) =
        signalled_role("a_running_job_holds_no_permit", "KESTRIKE_POOL_PERMIT_HELD")
    else {
        return;
    };
    let quint = directory.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\nexec sleep 1\n");
    let (ran, before) = (directory.join("ran"), permits());
    let running = std::cell::RefCell::new(Vec::new());
    let recorded = || {
        if ran.exists() {
            running.borrow_mut().push(permits());
        }
        None
    };
    let set = move |command: &mut Command| {
        command.current_dir(&directory).stdout(Stdio::null());
    };
    let clock = || {
        running.borrow_mut().clear();
        std::time::Instant::now()
    };
    super::limited_with(
        quint.as_os_str(),
        set,
        Duration::from_secs(60),
        &recorded,
        &clock,
    )
    .expect("the job runs");
    let running = running.into_inner();
    assert!(
        !running.is_empty(),
        "premise: the record is read while the job runs"
    );
    assert_eq!(
        running.iter().max(),
        Some(&before),
        "a running job holds its start's spent permit: {running:?}"
    );
}

/// The limit is ten minutes, which a start beside other cases returns inside. Such a start is a
/// `fork` of the test process, which can take minutes once that process has grown to many
/// gigabytes, and it can wait for a child that another thread forked meanwhile to run its
/// program or end. Two channels order the start's setter and the cut's clock. The first clock
/// reading sends its word and then requires the setter's word inside the limit, so the pause
/// behind that reading ends where the start's setter runs. The setter requires the reading's word
/// before it goes on, so the start returns behind a reading of the cut. A cut that takes its first
/// reading inside `launched` has the start's thread beside its pause; a cut that takes it ahead of
/// that thread pauses the limit out with no setter, and the case fails at that reading.
#[cfg(target_os = "linux")]
#[test]
fn a_pause_behind_the_cuts_first_clock_reading_refuses_no_start_that_returns_inside_its_limit() {
    use std::sync::mpsc;

    let scratch = Scratch::new("pool-start-beside-a-paused-cut");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\n");
    let directory = scratch.0.clone();
    let limit = Duration::from_secs(600);
    let (entered, enters) = mpsc::channel::<()>();
    let (read, reads) = mpsc::channel::<()>();
    let set = move |command: &mut std::process::Command| {
        entered.send(()).expect("the cut's clock is held");
        let word = reads.recv_timeout(limit);
        word.expect("the cut reads its clock beside the start's setter");
        command.current_dir(&directory).stdout(Stdio::null());
    };
    let paused = std::cell::Cell::new(false);
    let clock = || {
        let at = std::time::Instant::now();
        if !paused.replace(true) {
            read.send(()).expect("the start's setter is held");
            let word = enters.recv_timeout(limit);
            word.expect("the start's setter runs beside the cut's first reading");
        }
        at
    };
    let at = std::time::Instant::now();
    let outcome = super::limited_with(quint.as_os_str(), set, limit, &|| None, &clock);
    let elapsed = at.elapsed();
    assert!(paused.get(), "the cut read no clock");
    assert!(
        outcome.is_ok(),
        "the start returned {outcome:?} {elapsed:?} in"
    );
    assert!(scratch.0.join("ran").exists(), "the start's program ran");
}

#[cfg(target_os = "linux")]
fn raise(signal: libc::c_int) {
    // SAFETY: `raise` takes one integer and touches no memory of the caller.
    let raised = unsafe { libc::raise(signal) };
    assert_eq!(raised, 0, "the role signals itself");
}

/// `signalled_writer` runs a writer of the traces `names`, one job at a time under the model's
/// limit, in `directory`. The writer's check of each job's trace sends the writer SIGTERM, so the
/// signal is recorded behind the first job's end. It returns the writer's exit code.
#[cfg(target_os = "linux")]
fn signalled_writer(directory: &Path, names: &[&str]) -> u8 {
    fn signalled(_: &Object, _: &Trace) -> Result<(), String> {
        raise(libc::SIGTERM);
        Ok(())
    }

    fs::create_dir(directory.join("quint")).unwrap();
    fs::write(directory.join("quint/standbys.qnt"), "module standbys {}\n").unwrap();
    let quint = directory.join("stand-in");
    standing(&quint, "stand-in");
    let out = directory.join("out");
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let args = [
        OsStr::new("--quint"),
        quint.as_os_str(),
        OsStr::new("--output"),
        out.as_os_str(),
        OsStr::new("--jobs"),
        OsStr::new("1"),
    ]
    .map(OsString::from);
    let traces = |_: &str| {
        Ok(names
            .iter()
            .map(|&name| Trace::new(name.into(), 0, None, 0, |_, _| String::new(), Vec::new()))
            .collect())
    };
    write_pooled(&pool, directory, &args, traces, signalled)
}

/// `signalled_role` starts the case `name` again, and gives that role its start directory.
#[cfg(target_os = "linux")]
fn signalled_role(name: &str, start: &str) -> Option<PathBuf> {
    use crate::restart::{rerun, started_again};

    let directory = started_again(start);
    if directory.is_none() {
        let command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        rerun(command, module_path!(), name, start);
    }
    directory
}

/// The role's writer has one trace, so the signal is recorded behind its last job and ahead of
/// publication. The writer publishes no trace, removes the staged one and returns 128 plus
/// SIGTERM.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_recorded_behind_the_last_job_leaves_its_trace_unpublished() {
    let Some(directory) = signalled_role(
        "a_signal_recorded_behind_the_last_job_leaves_its_trace_unpublished",
        "KESTRIKE_POOL_PUBLISH_START",
    ) else {
        return;
    };
    let code = signalled_writer(&directory, &["job"]);
    assert_eq!(i32::from(code), 128 + libc::SIGTERM);
    let out = directory.join("out");
    assert!(
        out.join("job/quint.itf.json").is_file(),
        "the job's Quint wrote its trace"
    );
    assert!(!out.join("job.itf.json").exists(), "the writer published");
    assert!(!out.join("job/job.itf.json.new").exists());
}

/// The role's writer has two traces, so the signal is recorded between its jobs. The writer
/// starts no Quint for the second trace, makes no directory for it and returns 128 plus SIGTERM.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_recorded_between_two_jobs_starts_no_second_job() {
    let Some(directory) = signalled_role(
        "a_signal_recorded_between_two_jobs_starts_no_second_job",
        "KESTRIKE_POOL_BETWEEN_START",
    ) else {
        return;
    };
    let code = signalled_writer(&directory, &["first", "second"]);
    assert_eq!(i32::from(code), 128 + libc::SIGTERM);
    let ran = fs::read_to_string(directory.join("ran")).expect("the first job's Quint ran");
    assert_eq!(ran.lines().count(), 1, "a second Quint started: {ran}");
    let out = directory.join("out");
    assert!(!out.join("second").exists(), "the second job began");
    assert!(!out.join("first.itf.json").exists(), "the writer published");
}

#[cfg(target_os = "linux")]
#[test]
fn pooled_quint_refuses_executable_text_without_a_shebang() {
    use super::super::quint::Failure;

    let scratch = Scratch::new("pooled-quint-format");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "printf 'started\\n' > started\nexit 9\n");
    let result = super::started(
        quint.as_os_str(),
        &[],
        &scratch.0,
        Stdio::null,
        Some(Duration::from_secs(5)),
    );
    assert!(
        !scratch.0.join("started").try_exists().unwrap(),
        "{result:?}"
    );
    assert!(
        matches!(&result, Err(Failure::Start(error)) if error.raw_os_error() == Some(libc::ENOEXEC)),
        "{result:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn pooled_children_close_inheritable_descriptors() {
    let scratch = Scratch::new("pool-close-fds");
    let exe = scratch.0.join("quint");
    let file = fs::File::create_new(scratch.0.join("held")).unwrap();
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: fcntl duplicates an open descriptor; this call owns the returned descriptor.
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 100) };
    assert!(fd >= 100);
    // SAFETY: the preceding successful fcntl handed this test sole ownership of fd.
    let held = unsafe { OwnedFd::from_raw_fd(fd) };
    let script = format!("#!/bin/sh\n[ ! -e /proc/self/fd/{fd} ]\n");
    super::super::tests::script(&exe, &script);
    assert!(!std::process::Command::new(&exe).status().unwrap().success());
    for limit in [None, Some(Duration::from_secs(60))] {
        let ran = super::started(exe.as_os_str(), &[], &scratch.0, Stdio::null, limit);
        assert!(ran.is_ok(), "under the limit {limit:?}: {ran:?}");
    }
    drop(held);
}

/// The signal is recorded while `publish` checks that the staged traces differ: the case's
/// record returns it at its first read, which `publish` makes behind that check. Under each
/// output policy the final paths stay as they were, the stages are removed, and the failure is
/// one the writer reports with the signal's code. Two stages with equal states fail the check
/// ahead of that read.
#[test]
fn a_signal_recorded_during_the_distinct_states_check_publishes_nothing() {
    let staged = |directory: &Path, traces: &[Trace], states: [&str; 2]| -> Vec<Staged> {
        let stage = |(trace, states): (&Trace, &str)| {
            let path = directory.join(format!("{}.new", leaf(trace)));
            fs::write(&path, b"new").unwrap();
            Staged {
                states: states.into(),
                path: Some(path),
            }
        };
        traces.iter().zip(states).map(stage).collect()
    };
    let declared =
        || ["a", "b"].map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), vec![]));
    let reads = std::cell::Cell::new(0_u32);
    let recorded = || {
        reads.set(reads.get() + 1);
        Some(libc::SIGTERM)
    };
    for policy in [
        OutputPolicy::Existing,
        OutputPolicy::Empty,
        OutputPolicy::EmptyResolved,
    ] {
        let scratch = Scratch::new("pool-publish-signal");
        let traces = declared();
        let finals = traces.each_ref().map(|trace| scratch.0.join(leaf(trace)));
        let replaces = matches!(policy, OutputPolicy::Existing);
        if replaces {
            fs::write(&finals[0], b"kept").unwrap();
        }
        let stages = staged(&scratch.0, &traces, ["[0]", "[1]"]);
        let paths: Vec<_> = stages
            .iter()
            .filter_map(|stage| stage.path.clone())
            .collect();
        reads.set(0);
        let fault = publish(policy, &scratch.0, &traces, stages, &recorded)
            .expect_err("a recorded signal stops the publication");
        assert_eq!(
            fault,
            Fault {
                committed: false,
                text: "the writer took signal 15 ahead of publication".into(),
            }
        );
        assert_eq!(reads.get(), 1, "the record is read once");
        if replaces {
            assert_eq!(fs::read(&finals[0]).unwrap(), b"kept");
        } else {
            assert!(!finals[0].exists(), "the writer published a trace");
        }
        assert!(!finals[1].exists(), "the writer published a trace");
        for path in paths {
            assert!(!path.exists(), "{} outlived the run", path.display());
        }
    }
    let scratch = Scratch::new("pool-publish-equal");
    let traces = declared();
    let stages = staged(&scratch.0, &traces, ["[0]", "[0]"]);
    reads.set(0);
    let fault = publish(
        OutputPolicy::Existing,
        &scratch.0,
        &traces,
        stages,
        &recorded,
    )
    .expect_err("equal states fail the check");
    assert_eq!(
        fault,
        Fault::from("b: its states equal those of a".to_owned())
    );
    assert_eq!(
        reads.get(),
        0,
        "the check stands ahead of the record's read"
    );
}

/// The writer's signal is recorded while a job prepares its directory: the case's record
/// returns `None` at the job's first read and the signal at its second, which the job makes
/// ahead of its start. The job fails with the signal behind its prepared directory, and the
/// stand-in leaves no line in `ran`.
#[test]
fn a_signal_recorded_while_a_job_prepares_starts_no_quint() {
    use std::sync::atomic::{AtomicU32, Ordering};

    let scratch = Scratch::new("pool-prepare-signal");
    let out = scratch.0.join("out");
    fs::create_dir(&out).unwrap();
    let quint = scratch.0.join("stand-in");
    standing(&quint, "stand-in");
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let reads = AtomicU32::new(0);
    let recorded = || (reads.fetch_add(1, Ordering::SeqCst) > 0).then_some(libc::SIGTERM);
    let job = Job {
        pool: &pool,
        out: &out,
        quint: quint.as_os_str(),
        limit: Some(Duration::from_secs(60)),
        text: "module standbys {}\n",
        digest: String::new(),
        sources: Vec::new(),
        validate: accept,
        recorded: &recorded,
    };
    let trace = Trace::new("first".into(), 0, None, 0, |_, _| String::new(), Vec::new());
    let failed = job
        .one(&trace)
        .map(|_| ())
        .expect_err("the signal stops the job");
    assert_eq!(failed, "first: the writer took signal 15");
    assert_eq!(
        reads.load(Ordering::SeqCst),
        2,
        "one read stands ahead of the start"
    );
    assert!(
        out.join("first/case.qnt").is_file(),
        "the job prepared its directory ahead of the second read"
    );
    assert!(
        !scratch.0.join("ran").exists(),
        "the job started Quint behind the recorded signal"
    );
}

#[test]
fn empty_output_publication_preserves_a_file_created_after_preflight() {
    let scratch = Scratch::new("pool-collision");
    let trace = Trace::new("a".into(), 0, None, 1, |_, _| String::new(), vec![]);
    let staged = scratch.0.join("stage");
    let final_path = scratch.0.join(leaf(&trace));
    fs::write(&staged, b"new").unwrap();
    fs::write(&final_path, b"sentinel").unwrap();
    let result = publish(
        OutputPolicy::Empty,
        &scratch.0,
        &[trace],
        vec![Staged {
            states: "[]".into(),
            path: Some(staged.clone()),
        }],
        &|| None,
    );
    let fault = result.unwrap_err();
    assert!(
        fault.text.contains("publishing after 0 traces"),
        "{fault:?}"
    );
    assert!(fault.committed, "a failed install is the run's own failure");
    assert_eq!(fs::read(final_path).unwrap(), b"sentinel");
    assert!(!staged.exists());
}

#[test]
fn a_refused_kill_reports_the_still_running_child() {
    let mut child = std::process::Command::new("sleep")
        .arg("2")
        .spawn()
        .unwrap();
    let failure = super::super::quint::expired(&mut child, Duration::from_secs(1), |_| {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    });
    let still_running = child.try_wait().unwrap().is_none();
    if still_running {
        child.kill().unwrap();
        child.wait().unwrap();
    }
    let super::super::quint::Failure::Signal {
        error,
        status: Ok(None),
        ..
    } = failure
    else {
        panic!("expected a signal failure while the child was running");
    };
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    assert!(still_running);
}

#[test]
fn a_successful_worker_cannot_claim_after_a_sibling_error() {
    let traces = ["first", "second", "third"]
        .map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), vec![]));
    let mut work = Queue {
        pending: traces.iter().enumerate(),
        done: Vec::new(),
        stopped: false,
    };
    let (first, _) = work.claim().unwrap();
    let (second, _) = work.claim().unwrap();
    work.complete(first, Err("first".into()));
    work.complete(second, Ok(()));
    assert!(work.claim().is_none());
    assert_eq!(
        work.pending.next().map(|(_, trace)| trace.name()),
        Some("third")
    );
}

#[test]
fn successful_pool_results_keep_declaration_order_after_out_of_order_completion() {
    use std::sync::mpsc;
    let traces = ["first", "second", "third"]
        .map(|name| Trace::new(name.into(), 0, None, 1, |_, _| String::new(), vec![]));
    let (claimed, ready) = mpsc::channel();
    let ready = Mutex::new(ready);
    let output = scheduled(&traces, 2, |trace| {
        match trace.name() {
            "first" => ready
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10))
                .unwrap(),
            "third" => claimed.send(()).unwrap(),
            _ => (),
        }
        Ok(trace.name().to_owned())
    })
    .unwrap();
    assert_eq!(output, ["first", "second", "third"]);
}

/// A text of U+007F under the input cap: each code point takes one byte in a trace and the six
/// bytes of `\u007f` in the writer's text, which passes `FIXTURE_LIMIT`.
fn escaping() -> String {
    let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
    let text = "\u{7f}".repeat(limit / 6 + 1);
    assert!(text.len() < limit && 6 * text.len() > limit);
    text
}

#[test]
fn an_encoding_past_the_output_limit_is_the_size_refusal_and_asks_for_no_text() {
    let mut data = Object::new();
    data.insert("p", Value::String(escaping().into()));
    let data = Value::Object(data);
    let (text, asked) = crate::heap::asked(|| admitted(&data));
    assert_eq!(text, Err(format!("the file exceeds {FIXTURE_LIMIT} bytes")));
    assert!(asked < 1 << 10, "the refusal asked for {asked} bytes");
}

/// The stand-in Quint emits `raw`; `work` receives the job, the trace, and the trace's staging path.
fn with_job<R>(raw: &str, work: impl FnOnce(&Job<'_>, &Trace, &Path) -> R) -> R {
    let scratch = Scratch::new("pooled-escaped");
    assert!((raw.len() as u64) < FIXTURE_LIMIT, "the input cap");
    fs::write(scratch.0.join("raw.itf.json"), raw).unwrap();
    let quint = scratch.0.join("quint");
    // The stand-in runs in the trace's work directory, where the writer reads `quint.itf.json`.
    let copy = "#!/bin/sh\ncp \"${0%/*}/raw.itf.json\" quint.itf.json\n";
    super::super::tests::script(&quint, copy);
    let out = scratch.0.join("out");
    fs::create_dir(&out).unwrap();
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let job = Job {
        pool: &pool,
        out: &out,
        quint: quint.as_os_str(),
        limit: Some(Duration::from_secs(300)),
        text: "module standbys {}\n",
        digest: String::new(),
        sources: Vec::new(),
        validate: accept,
        recorded: &|| None,
    };
    let trace = Trace::new("escaped".into(), 0, None, 0, |_, _| String::new(), vec![]);
    work(&job, &trace, &out.join("escaped/escaped.itf.json.new"))
}

fn refused(stage: &Path, reason: &str) -> Result<(), String> {
    Err(format!("{}: {reason}", stage.display()))
}

#[test]
fn a_trace_under_the_input_cap_whose_escaped_text_passes_the_output_limit_gets_the_size_refusal() {
    let raw = format!(
        r##"{{"#meta":{{"format":"ITF"}},"states":[{{"p":"{}"}}]}}"##,
        escaping()
    );
    with_job(&raw, |job, trace, stage| {
        // The thread's heap limit refuses each request of more than `FIXTURE_LIMIT` bytes.
        let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
        let staged = crate::heap::limited(limit, || job.one(trace).map(drop));
        let size = format!("the file exceeds {FIXTURE_LIMIT} bytes");
        assert_eq!(staged, refused(stage, &size));
        assert!(!stage.exists(), "the writer stages no trace");
    });
}

/// The escaped contents of `extra` occupy `6 * (limit / 6)` bytes; those of `p` occupy `6 * states` bytes.
fn outside(states: usize, held: &str) -> String {
    let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
    let (extra, p) = ("\u{7f}".repeat(limit / 6), "\u{7f}".repeat(states));
    format!(r##"{{"#meta":{{"format":"ITF"}},"extra":"{extra}","states":[{{"p":"{p}"{held}}}]}}"##)
}

#[test]
fn a_trace_past_the_output_limit_outside_its_states_is_refused_ahead_of_its_states_key() {
    let states = 1 << 20;
    with_job(&outside(states, ""), |job, trace, stage| {
        let raw = Path::new(job.quint).with_file_name("raw.itf.json");
        let (read, read_asked) = crate::heap::asked(|| read_trace(&raw).map(drop));
        assert_eq!(read, Ok(()));
        let (staged, asked) = crate::heap::asked(|| job.one(trace).map(drop));
        let size = format!("the file exceeds {FIXTURE_LIMIT} bytes");
        assert_eq!(staged, refused(stage, &size));
        assert!(!stage.exists(), "the writer stages no trace");
        // The escaped contents of `p` occupy `6 * states` bytes.
        let past_read = asked.saturating_sub(read_asked);
        assert!(
            past_read < 6 * states,
            "the job asked for {past_read} bytes past its read"
        );
    });
}

#[test]
fn a_trace_past_the_output_limit_that_holds_a_non_finite_number_gets_the_non_finite_refusal() {
    let limit = usize::try_from(FIXTURE_LIMIT).unwrap();
    let inside = format!(
        r##"{{"#meta":{{"format":"ITF"}},"states":[{{"p":"{}","q":NaN}}]}}"##,
        escaping()
    );
    for raw in [outside(1, r#","q":NaN"#), inside] {
        with_job(&raw, |job, trace, stage| {
            let staged = crate::heap::limited(limit, || job.one(trace).map(drop));
            let non_finite = "the trace contains a non-finite number";
            assert_eq!(staged, refused(stage, non_finite));
            assert!(!stage.exists(), "the writer stages no trace");
        });
    }
}

#[test]
fn the_admission_walks_a_value_of_the_deepest_nesting_on_a_worker_s_stack() {
    use crate::json::tests::{SHAPES, nested};
    const WORKER_STACK: usize = 2 << 20;
    for shape in SHAPES {
        let text = nested(shape, json::MAX_DEPTH, "1");
        let value = json::parse(&text).unwrap();
        let walked = std::thread::scope(|scope| {
            let worker = std::thread::Builder::new().stack_size(WORKER_STACK);
            let walk = || (admitted(&value), text_bytes(&value));
            worker.spawn_scoped(scope, walk).unwrap().join()
        });
        let (admitted, bytes) = walked.expect("the walks return on a worker's stack");
        assert_eq!(admitted, Ok(()), "{shape:?}");
        assert_eq!(bytes, text.len(), "{shape:?}");
    }
}

#[test]
fn the_measure_of_a_value_is_the_length_of_its_compact_text() {
    let measured = |value: &Value| {
        let (bytes, asked) = crate::heap::asked(|| text_bytes(value));
        assert_eq!(asked, 0, "the measure asks the allocator for nothing");
        assert_eq!(bytes, json::text(value).len());
        assert_eq!(bytes, json::text_sorted(value).len());
    };
    let values = [
        r#"{"b":[1,-2.5,[],{}],"a":{"k\t":null,"\u00e9":"\u007f\ud83d\ude00\\\""},"c":"x y"}"#,
        r#"[[[1e+16,-0.0001,5e-324],[true,false]],{"z":{"y":{"x":[NaN,Infinity,-Infinity]}}}]"#,
        r#"[-1.7976931348623157e+308,123456789012345.67,100.0,0.0,-0.0,-12345678901234567890123]"#,
        "[]",
        "{}",
        r#""""#,
        "null",
        "0",
    ];
    for text in values {
        measured(&json::parse(text).unwrap());
    }
    // One string of every code point holds each width of the writers' ASCII form.
    let every = Text::from_code_points(0..=0x10_ffff).unwrap();
    measured(&Value::String(every));
    for code in [0x8, 0x9, 0xa, 0xc, 0xd, 0x1f, 0x20, 0x22, 0x5c, 0x7e, 0x7f] {
        let one = Text::from_code_points([code]).unwrap();
        measured(&Value::String(one));
    }
    for code in [0x80, 0xd7ff, 0xd800, 0xdfff, 0xffff, 0x1_0000, 0x10_ffff] {
        let one = Text::from_code_points([code]).unwrap();
        measured(&Value::String(one));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn one_read_takes_a_starts_permit_and_every_other_read_takes_none() {
    use std::os::fd::{AsFd, AsRawFd};

    let permit = permit().expect("the permit is made");
    // SAFETY: `F_GETFL` uses only its descriptor and command arguments.
    let status = unsafe { libc::fcntl(permit.as_raw_fd(), libc::F_GETFL) };
    assert!(
        status != -1 && status & libc::O_NONBLOCK != 0,
        "an empty permit blocks its read: {status}"
    );
    let copy = permit.try_clone().expect("the permit is copied");
    assert!(took(copy.as_fd()), "the first read takes the permit");
    assert!(!took(permit.as_fd()), "a second read took the permit");
    assert!(!took(copy.as_fd()), "a third read took the permit");
    let (_, unread) = piped();
    assert!(!took(unread.as_fd()), "a failed read took a permit");
}

#[cfg(target_os = "linux")]
#[test]
fn the_pool_takes_a_starts_permit_at_a_read_behind_a_signal_or_the_limit_alone() {
    use super::super::quint::{Cause, Failure};
    use std::os::fd::AsFd;

    const REFUSED: &str =
        "the start stayed out behind its cut; its permit is taken, so it starts no Quint";
    const HELD: &str = "its child could not be held, so Quint may start";
    let cancelled = || Failure::Start(io::Error::from_raw_os_error(libc::ECANCELED));
    let stayed = || Failure::Group {
        cause: Cause::Signal(libc::SIGTERM),
        end: Err(io::Error::new(io::ErrorKind::TimedOut, HELD)),
    };
    let absent = || Failure::Start(io::Error::from_raw_os_error(libc::ENOENT));
    let shown = |failure: Failure| match failure {
        Failure::Group {
            cause,
            end: Err(error),
        } => (Some(cause), error.kind(), error.to_string()),
        Failure::Start(error) => (None, error.kind(), format!("{:?}", error.raw_os_error())),
        failure => panic!("{failure:?}"),
    };
    let passed = |cut: &Cut<'_>, cause: Cause, row: &str| {
        assert_eq!(told(&stayed()), stayed().to_string(), "{row}");
        let code = |code: i32| format!("{:?}", Some(code));
        let stood = (Some(cause), io::ErrorKind::TimedOut, HELD.to_owned());
        assert_eq!(shown(cut.reported(stayed())), stood, "{row}");
        let (cause, _, raw) = shown(cut.reported(cancelled()));
        assert_eq!((cause, raw), (None, code(libc::ECANCELED)), "{row}");
    };
    let limit = Duration::from_secs(1);
    let step = Duration::from_nanos(1);
    let base = std::time::Instant::now();
    let rows = [
        ("a step ahead of the limit", limit - step, None, None),
        ("at the limit", limit, None, Some(Cause::Start(limit))),
        (
            "behind a signal",
            Duration::ZERO,
            Some(libc::SIGINT),
            Some(Cause::Signal(libc::SIGINT)),
        ),
    ];
    for (row, elapsed, signal, cause) in rows {
        let permit = permit().expect("the permit is made");
        let at = std::cell::Cell::new(base);
        let later = std::cell::Cell::new(None);
        let (recorded, clock) = (|| signal.or(later.get()), || at.get());
        let cut = Cut::new(permit.as_fd(), limit, &recorded, &clock);
        at.set(base + limit);
        assert_eq!(cut.read(), signal, "{row}: the first read");
        at.set(base + limit + elapsed);
        let number = cause.map(|_| signal.unwrap_or(Cut::AT_LIMIT));
        assert_eq!((cut.read(), cut.read()), (number, number), "{row}");
        assert_eq!(took(permit.as_fd()), cause.is_none(), "{row}: the permit");
        let Some(cause) = cause else {
            passed(&cut, Cause::Signal(libc::SIGTERM), row);
            continue;
        };
        let refusal = |cause| (Some(cause), io::ErrorKind::TimedOut, REFUSED.to_owned());
        assert_eq!(shown(cut.reported(cancelled())), refusal(cause), "{row}");
        assert_eq!(shown(cut.reported(stayed())), refusal(cause), "{row}");
        let words = match cause {
            Cause::Signal(signal) => format!("the writer took signal {signal}; {REFUSED}"),
            Cause::Start(limit) | Cause::Limit(limit) => format!(
                "Quint did not start within {} seconds; {REFUSED}",
                limit.as_secs_f64()
            ),
        };
        assert_eq!(told(&cut.reported(cancelled())), words, "{row}");
        let (found, _, raw) = shown(cut.reported(absent()));
        assert_eq!(
            (found, raw),
            (None, format!("{:?}", Some(libc::ENOENT))),
            "{row}"
        );
        let reaped = Failure::Group {
            cause: Cause::Signal(Cut::AT_LIMIT),
            end: Ok(None),
        };
        let reaped = cut.reported(reaped);
        assert!(
            matches!(&reaped, Failure::Group { cause: found, end: Ok(None) } if *found == cause),
            "{row}: {reaped:?}"
        );
        later.set(Some(libc::SIGHUP));
        let signal = signal.unwrap_or(libc::SIGHUP);
        assert_eq!(cut.read(), Some(signal), "{row}: a read behind the cut");
        let refused = refusal(Cause::Signal(signal));
        assert_eq!(shown(cut.reported(stayed())), refused, "{row}");
    }
    let permit = permit().expect("the permit is made");
    assert!(took(permit.as_fd()), "the child's read takes the permit");
    let (recorded, clock) = (|| Some(libc::SIGINT), || base);
    let cut = Cut::new(permit.as_fd(), Duration::ZERO, &recorded, &clock);
    assert_eq!(cut.read(), Some(libc::SIGINT));
    passed(&cut, Cause::Signal(libc::SIGINT), "behind the child's read");
}

/// A start with a limit runs its program from a writer whose descriptor 1 is closed. The
/// start's `eventfd` takes the number 1 there, and the child's `stdout(Stdio::null())` replaces
/// that number ahead of its hooks, so `permit` hands the child a nonblocking close-on-exec copy
/// above 2 and closes the number 1.
#[cfg(target_os = "linux")]
#[test]
fn a_start_with_a_limit_runs_its_program_from_a_writer_whose_descriptor_1_is_closed() {
    use crate::restart::{case_id, rerun, started_alone};
    use std::io::Write;
    use std::os::fd::{AsFd, AsRawFd};

    const NAME: &str =
        "a_start_with_a_limit_runs_its_program_from_a_writer_whose_descriptor_1_is_closed";
    const START: &str = "KESTRIKE_POOL_CLOSED_STDOUT_START";
    let Some(directory) = started_alone(START, &case_id(module_path!(), NAME)) else {
        let command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        return rerun(command, module_path!(), NAME, START);
    };
    let quint = directory.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\necho ran > ran\n");
    // SAFETY: each `fcntl` query uses only its integer arguments.
    let flags = |descriptor, query| unsafe { libc::fcntl(descriptor, query) };
    let streams = [0, 1, 2].map(|stream| flags(stream, libc::F_GETFD) != -1);
    let kept = io::stdout().as_fd().try_clone_to_owned();
    let kept = kept.expect("the role keeps a copy of its descriptor 1");
    // SAFETY: `close` uses only its integer argument. The role runs this case alone, and `kept`
    // holds the stream that `dup2` puts back at 1.
    let closed = unsafe { libc::close(1) };
    let made = permit().map(|permit| {
        let number = permit.as_raw_fd();
        let set = |query, flag| {
            let found = flags(number, query);
            found != -1 && found & flag != 0
        };
        let nonblocking = set(libc::F_GETFL, libc::O_NONBLOCK);
        let close_on_exec = set(libc::F_GETFD, libc::FD_CLOEXEC);
        (number, nonblocking, close_on_exec)
    });
    let free = flags(1, libc::F_GETFD) == -1;
    let limit = Some(Duration::from_secs(60));
    let outcome = started(quint.as_os_str(), &[], &directory, Stdio::null, limit);
    // SAFETY: `dup2` uses only its two integer arguments.
    let restored = unsafe { libc::dup2(kept.as_raw_fd(), 1) };
    let _ = writeln!(io::stderr(), "the start returned {outcome:?}");
    assert_eq!(streams, [true; 3], "the role starts with its streams open");
    assert_eq!((closed, restored), (0, 1), "the role frees descriptor 1");
    outcome.expect("the start runs its job");
    assert!(directory.join("ran").exists(), "the start's program ran");
    let (number, nonblocking, close_on_exec) = made.expect("the permit is made");
    assert!(number > 2, "the permit took the number {number}");
    assert!(nonblocking, "the permit blocks an empty read");
    assert!(close_on_exec, "the permit stays open across `execve`");
    assert!(free, "the permit left a descriptor at 1");
}

#[cfg(target_os = "linux")]
#[test]
fn the_pools_read_refuses_a_kernel_file_whose_read_differs_from_its_size() {
    let stat = Path::new("/proc/self/stat");
    assert_eq!(
        bounded_file(stat),
        Err("the file grew while it was read".to_owned())
    );
    let online = Path::new("/sys/devices/system/cpu/online");
    let reported = fs::metadata(online).map(|status| status.len());
    let held = fs::read(online).map(|bytes| bytes.len() as u64);
    assert!(
        matches!((&reported, &held), (Ok(reported), Ok(held)) if reported > held),
        "this host's sysfs reports {reported:?} bytes for {} and holds {held:?}",
        online.display()
    );
    assert_eq!(
        bounded_file(online),
        Err("the file shrank while it was read".to_owned())
    );
}

#[test]
fn a_stage_count_other_than_the_declared_count_publishes_nothing() {
    let declared = |names: &[&str]| -> Vec<Trace> {
        let trace =
            |name: &&str| Trace::new((*name).into(), 0, None, 1, |_, _| String::new(), vec![]);
        names.iter().map(trace).collect()
    };
    for (names, states) in [(&["a", "b"][..], &["[0]"][..]), (&["a"], &["[0]", "[1]"])] {
        let scratch = Scratch::new("pool-publish-count");
        let traces = declared(names);
        let paths: Vec<PathBuf> = (0..states.len())
            .map(|at| scratch.0.join(format!("stage-{at}")))
            .collect();
        let stages: Vec<Staged> = paths
            .iter()
            .zip(states)
            .map(|(path, states)| {
                fs::write(path, b"new").unwrap();
                Staged {
                    states: (*states).into(),
                    path: Some(path.clone()),
                }
            })
            .collect();
        let reads = std::cell::Cell::new(0_u32);
        let recorded = || {
            reads.set(reads.get() + 1);
            None
        };
        let fault = publish(
            OutputPolicy::Existing,
            &scratch.0,
            &traces,
            stages,
            &recorded,
        );
        assert_eq!(
            fault,
            Err(Fault::from(format!(
                "the writer holds {} staged traces for {} declared",
                states.len(),
                names.len()
            )))
        );
        assert_eq!(
            reads.get(),
            0,
            "the count stands ahead of the record's read"
        );
        for trace in &traces {
            let installed = scratch.0.join(leaf(trace));
            assert!(!installed.exists(), "the writer published {}", trace.name());
        }
        for path in paths {
            assert!(!path.exists(), "{} outlived the run", path.display());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_member_pin_refuses_a_token_carrier_outside_its_parents_group_and_leaves_it_running() {
    use std::os::unix::process::CommandExt;

    let scratch = Scratch::new("pool-member-group");
    let marker = scratch.0.join("member");
    let token = format!("group-{}", std::process::id());
    let mut other = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "read -r s < /proc/$$/stat; printf '%s\\n' \"$s\" > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; \
             exec sleep 60",
            "sh",
        ])
        .arg(&marker)
        .env(MEMBER, &token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0)
        .spawn()
        .expect("the process starts");
    let refused = member(&marker, &token);
    thread::sleep(Duration::from_millis(500));
    let running = other.try_wait();
    other.kill().expect("the case ends its own child");
    other.wait().expect("the case reaps its own child");
    let refused = refused.expect_err("a process outside its parent's group is no member");
    assert!(
        refused.ends_with("left its record or the group its parent leads"),
        "{refused}"
    );
    assert!(
        matches!(running, Ok(None)),
        "the refused process ended: {running:?}"
    );
}

/// The writer returns 1 when the install's `linkat` fails with `EIO` after the listener raises
/// SIGTERM on its own thread.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_install_behind_a_recorded_signal_ends_the_writer_with_exit_1() {
    use crate::process_support::{answering, failure};

    let Some(directory) = signalled_role(
        "a_failed_install_behind_a_recorded_signal_ends_the_writer_with_exit_1",
        "KESTRIKE_POOL_INSTALL_START",
    ) else {
        return;
    };
    fs::create_dir(directory.join("quint")).unwrap();
    fs::write(directory.join("quint/standbys.qnt"), "module standbys {}\n").unwrap();
    let quint = directory.join("stand-in");
    standing(&quint, "stand-in");
    let out = directory.join("out");
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Empty,
        style: PoolStyle::Standard,
        sources: &[],
        invariant: None,
    };
    let args = [
        OsStr::new("--quint"),
        quint.as_os_str(),
        OsStr::new("--output"),
        out.as_os_str(),
        OsStr::new("--jobs"),
        OsStr::new("1"),
    ]
    .map(OsString::from);
    let traces = |_: &str| {
        let case = |_, _: Option<&[&str]>| String::new();
        Ok(vec![Trace::new("job".into(), 0, None, 0, case, Vec::new())])
    };
    let handled = crate::process::handled_set();
    crate::process::mask(libc::SIG_BLOCK, &handled).expect("the case's thread blocks the signals");
    let answers = answering(libc::SYS_linkat, move |_| {
        let unblocked = crate::process::mask(libc::SIG_UNBLOCK, &handled);
        if unblocked.is_ok() {
            // SAFETY: `raise` takes one integer and touches no memory of the caller.
            unsafe { libc::raise(libc::SIGTERM) };
        }
        failure(libc::EIO)
    });
    let code = write_pooled(&pool, &directory, &args, traces, accept);
    let answered = answers.recv_timeout(Duration::from_secs(10));
    let again = answers.try_recv();
    assert!(
        answered.is_ok(),
        "premise: the listener answered the install's link"
    );
    assert!(again.is_err(), "premise: the run made one link");
    assert_eq!(
        super::super::quint::recorded(),
        Some(libc::SIGTERM),
        "premise: the signal is recorded"
    );
    assert_eq!(code, 1);
    assert!(
        out.join("job/quint.itf.json").is_file(),
        "the job's Quint wrote its trace"
    );
    assert!(!out.join("job.itf.json").exists(), "the writer published");
    assert!(!out.join("job/job.itf.json.new").exists());
}
