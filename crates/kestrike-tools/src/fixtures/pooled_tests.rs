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
    assert_eq!(array(field(&data, "binaries")).len(), 8);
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
        let actual = generate(&pool, &scratch.0, &options, || Ok(traces), accept);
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
fn pooled_option_and_executable_refusals_match_the_recording() {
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
    for dir in ["one", "two", "two/directory"] {
        fs::create_dir(scratch.0.join(dir)).unwrap();
    }
    super::super::tests::script(&scratch.0.join("one/q"), "#!/bin/sh\nexit 0\n");
    std::os::unix::fs::symlink(scratch.0.join("one/q"), scratch.0.join("two/q")).unwrap();
    fs::write(scratch.0.join("two/denied"), "").unwrap();
    for row in array(field(&data, "binaries")).iter().map(object) {
        let given = word(row, "given");
        let named = if given.contains('/') {
            scratch.0.join(given).into_os_string()
        } else {
            given.into()
        };
        let search = word(row, "search");
        let search = if search.is_empty() {
            OsString::new()
        } else {
            std::env::join_paths(search.split(':').map(|part| scratch.0.join(part))).unwrap()
        };
        let got = executable(&named, Some(&search));
        match row.get("found") {
            Some(found) => assert_eq!(got.unwrap(), scratch.0.join(text(found))),
            None => assert_eq!(got.unwrap_err(), word(row, "refusal")),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_pool_lookup_passes_over_overlong_path_entries() {
    let scratch = Scratch::new("pooled-overlong");
    for directory in ["one", "two"] {
        fs::create_dir(scratch.0.join(directory)).unwrap();
        let program = scratch.0.join(directory).join("q");
        super::super::tests::script(&program, "#!/bin/sh\nexit 0\n");
    }
    let one = scratch.0.join("one").into_os_string();
    let two = scratch.0.join("two").into_os_string();
    let long = OsString::from("x".repeat(libc::PATH_MAX as usize));
    let other = scratch.0.join("missing").into_os_string();
    let looked = |entries: &[&OsString]| {
        let entries: Vec<&OsStr> = entries.iter().map(|entry| entry.as_os_str()).collect();
        executable(OsStr::new("q"), Some(&entries.join(OsStr::new(":"))))
    };
    let rows: [(&str, &[&OsString], &str); 5] = [
        ("behind", &[&one, &long, &other], "one/q"),
        ("ahead", &[&long, &one, &two], "one/q"),
        ("between", &[&two, &long, &one], "two/q"),
        ("both ends", &[&long, &other, &two, &long], "two/q"),
        ("last", &[&one, &other, &long], "one/q"),
    ];
    for (row, entries, found) in rows {
        assert_eq!(looked(entries), Ok(scratch.0.join(found)), "{row}");
    }
    for alone in [&[&long][..], &[&long, &long]] {
        let refused = looked(alone);
        let words = format!(
            "q: {}",
            std::io::Error::from_raw_os_error(libc::ENAMETOOLONG)
        );
        assert_eq!(refused, Err(words), "{} entries", alone.len());
    }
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
fn a_path_parent_component_uses_the_kernel_destination() {
    let scratch = Scratch::new("pool-which-parent");
    fs::create_dir_all(scratch.0.join("parent/child")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("parent/child"), scratch.0.join("link")).unwrap();
    super::super::tests::script(&scratch.0.join("q"), "#!/bin/sh\necho lexical\n");
    super::super::tests::script(&scratch.0.join("parent/q"), "#!/bin/sh\necho resolved\n");
    let path = scratch.0.join("link/..");
    let program = executable(OsStr::new("q"), Some(path.as_os_str())).unwrap();
    let ran = std::process::Command::new(program).output().unwrap();
    assert!(ran.status.success());
    assert_eq!(ran.stdout, b"resolved\n");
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
    let result =
        super::super::quint::run_with_limit(exe.as_os_str(), &[], &scratch.0, Stdio::null, None);
    assert!(
        matches!(result, Err(super::super::quint::Failure::Exit(status)) if status.code() == Some(9))
    );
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
    );
    assert!(result.unwrap_err().contains("publishing after 0 traces"));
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
    };
    let job = Job {
        pool: &pool,
        out: &out,
        quint: &quint,
        limit: Some(Duration::from_secs(300)),
        text: "module standbys {}\n",
        digest: String::new(),
        validate: accept,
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
        let raw = job.quint.with_file_name("raw.itf.json");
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
