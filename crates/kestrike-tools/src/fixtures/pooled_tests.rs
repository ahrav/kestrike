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
        };
        let options = PooledOptions {
            paths: super::super::args::Options {
                quint: quint.into_os_string(),
                output: out.clone().into_os_string(),
            },
            jobs: 1,
            limit: (kind != "child").then_some(Duration::from_secs(300)),
        };
        let actual = generate(&pool, &scratch.0, &options, || Ok(traces), accept)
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
        generate(&pool, directory, &options, || Ok(traces), accept).map_err(|fault| fault.text);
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
        object
    };
    let overhead = json::dump(&Value::Object(data(0))).len();
    assert_eq!(encoded(data(limit - overhead)).unwrap().len(), limit);
    assert!(
        encoded(data(limit - overhead + 1))
            .unwrap_err()
            .contains("exceeds")
    );
}

#[test]
fn an_unlimited_quint_exit_still_reports_the_child_status() {
    let scratch = Scratch::new("quint-unlimited");
    let exe = scratch.0.join("quint");
    super::super::tests::script(&exe, "#!/bin/sh\nexit 9\n");
    let result =
        super::super::quint::run_with_limit(exe.as_os_str(), &[], &scratch.0, Stdio::null, None);
    assert!(
        matches!(result, Err(super::super::quint::Failure::Exit(status)) if status.code() == Some(9))
    );
}

/// `ended` reads whether the process `pid` has ended: its `/proc` record is gone, or holds the
/// state `Z` or `X` of a process that waits for its reaper.
#[cfg(target_os = "linux")]
fn ended(pid: u32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with(['Z', 'X'])),
        Err(error) => {
            let gone = matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH));
            assert!(gone, "/proc/{pid}/stat: {error}");
            true
        }
    }
}

/// `outlived` polls [`ended`] for ten seconds and holds for a process that still runs then, which
/// it sends SIGKILL.
#[cfg(target_os = "linux")]
fn outlived(pid: u32) -> bool {
    let at = std::time::Instant::now();
    while !ended(pid) {
        if at.elapsed() >= Duration::from_secs(10) {
            let id = libc::pid_t::try_from(pid).expect("a process id fits pid_t");
            // SAFETY: `kill` takes two integers and touches no memory of the caller.
            unsafe { libc::kill(id, libc::SIGKILL) };
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

/// `recorded_pid` reads the process id a stand-in wrote to `file`.
#[cfg(target_os = "linux")]
fn recorded_pid(file: &Path) -> u32 {
    let text = fs::read_to_string(file).expect("the stand-in recorded its sleep");
    text.trim()
        .parse()
        .expect("the stand-in recorded a process id")
}

/// The stand-in starts `sleep 30` in the background, records its pid and waits, so at the limit
/// the job's process group holds the shell and the `sleep`. The stop of the group ends both
/// before the job's start returns.
#[cfg(target_os = "linux")]
#[test]
fn the_limit_stops_the_process_group_of_a_pooled_job() {
    let scratch = Scratch::new("pool-limit-group");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "#!/bin/sh\nsleep 30 &\necho $! > pid\nwait\n");
    let limit = Duration::from_millis(500);
    let at = std::time::Instant::now();
    let outcome = super::super::quint::run_with_limit(
        quint.as_os_str(),
        &[],
        &scratch.0,
        Stdio::null,
        Some(limit),
    );
    let elapsed = at.elapsed();
    let pid = recorded_pid(&scratch.0.join("pid"));
    assert!(
        !outlived(pid),
        "the sleep {pid} outlived the stop of its job's process group"
    );
    let failure = outcome.expect_err("the job ran past its limit");
    assert_eq!(
        failure.to_string(),
        "Quint ran past 0.5 seconds; its process group was stopped"
    );
    assert!(
        elapsed >= limit && elapsed < Duration::from_secs(20),
        "{elapsed:?}"
    );
}

/// The role is a writer of two traces whose jobs have a limit. Its stand-in starts `sleep 30`,
/// records the pid, sends the writer SIGTERM and waits. The writer records the signal, stops the
/// job's process group within the bound of the case, well ahead of the end of the `sleep`,
/// claims no second job, publishes no trace and returns 128 plus SIGTERM.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_to_a_writer_with_a_limit_stops_its_job_and_ends_the_writer_with_the_signal_code() {
    use crate::restart::{rerun, started_again};

    const START: &str = "KESTRIKE_POOL_SIGNAL_START";
    let Some(directory) = started_again(START) else {
        let command =
            std::process::Command::new(std::env::current_exe().expect("the test executable"));
        return rerun(
            command,
            module_path!(),
            "a_signal_to_a_writer_with_a_limit_stops_its_job_and_ends_the_writer_with_the_signal_code",
            START,
        );
    };
    fs::create_dir(directory.join("quint")).unwrap();
    fs::write(directory.join("quint/standbys.qnt"), "module standbys {}\n").unwrap();
    let quint = directory.join("stand-in");
    super::super::tests::script(
        &quint,
        "#!/bin/sh\nsleep 30 &\necho $! > ../../pid\nkill -TERM $PPID\nwait\n",
    );
    let out = directory.join("out");
    let pool = Pooled {
        model: &model("standbys"),
        output: OutputPolicy::Existing,
        style: PoolStyle::Standard,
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
    let traces = || {
        Ok(["first", "second"]
            .map(|name| Trace::new(name.into(), 0, None, 0, |_, _| String::new(), Vec::new()))
            .into())
    };
    let at = std::time::Instant::now();
    let code = write_pooled(&pool, &directory, &args, traces, accept);
    let elapsed = at.elapsed();
    let pid = recorded_pid(&directory.join("pid"));
    assert!(
        !outlived(pid),
        "the sleep {pid} outlived the stop of its job's process group"
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "the writer waited {elapsed:?}, as long as the job's own end takes"
    );
    assert_eq!(i32::from(code), 128 + libc::SIGTERM);
    assert!(out.join("first").is_dir(), "the first job started");
    assert!(
        !out.join("second").exists(),
        "the pool started a job behind the recorded signal"
    );
    assert!(!out.join("first.itf.json").exists());
}

/// `signalled_writer` runs a writer of the traces `names`, one job at a time under the model's
/// limit, in `directory`. The writer's check of each job's trace sends the writer SIGTERM, so the
/// signal is recorded behind the first job's end. It returns the writer's exit code.
#[cfg(target_os = "linux")]
fn signalled_writer(directory: &Path, names: &[&str]) -> u8 {
    fn signalled(_: &Object, _: &Trace) -> Result<(), String> {
        // SAFETY: `raise` takes one integer and touches no memory of the caller.
        let raised = unsafe { libc::raise(libc::SIGTERM) };
        assert_eq!(raised, 0, "the role signals itself");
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
    let traces = || {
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
    use super::super::quint::{Failure, run_with_limit};

    let scratch = Scratch::new("pooled-quint-format");
    let quint = scratch.0.join("quint");
    super::super::tests::script(&quint, "printf 'started\\n' > started\nexit 9\n");
    let result = run_with_limit(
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
    super::super::quint::run_with_limit(exe.as_os_str(), &[], &scratch.0, Stdio::null, None)
        .unwrap();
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
