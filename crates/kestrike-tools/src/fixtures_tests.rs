use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::process::Stdio;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::fixtures::quint::{Failure, run};
use crate::fixtures::{
    Model, Style, Trace, arguments, case, generate, generate_closing, keep, read_trace, replace,
};
use crate::json::{Value, parse};
use crate::paths::tests::Scratch;
use crate::tools;

pub(crate) use crate::stand_in::executable as script;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn seeded(name: &str, steps: usize) -> Trace {
    Trace::new(name.to_owned(), 1, None, steps, case::gate, Vec::new())
}

const KEPT: Style = Style::Kept {
    key: "cores",
    main: "coreCase",
};

#[test]
fn the_limit_ends_a_sleeping_child_with_sigkill() {
    let scratch = Scratch::new("limit");
    let script =
        "trap 'echo term > terminated; exit 7' TERM; sleep 5 </dev/null >/dev/null 2>&1 & wait";
    let args: Vec<OsString> = ["-c", script].map(OsString::from).to_vec();
    let start = Instant::now();
    let outcome = run(
        OsStr::new("sh"),
        &args,
        &scratch.0,
        Stdio::null,
        Some(Duration::from_millis(300)),
    );
    let elapsed = start.elapsed();
    let Err(Failure::Limit {
        status: Some(status),
        ..
    }) = outcome
    else {
        panic!("the child passes the limit and is reaped: {outcome:?}");
    };
    assert_eq!(status.signal(), Some(9), "SIGKILL ends the child");
    assert!(
        elapsed >= Duration::from_millis(300) && elapsed < Duration::from_secs(5),
        "{elapsed:?}"
    );
    assert!(
        !scratch.0.join("terminated").exists(),
        "the child's TERM trap never runs"
    );
}

#[test]
fn each_writer_has_its_style_and_its_limit_for_one_quint_run() {
    let models = [
        (tools::escrow_fixtures::MODEL, Style::Format, Some(120)),
        (tools::gate_fixtures::MODEL, Style::Format, Some(120)),
        (tools::marklog_fixtures::MODEL, Style::Format, Some(120)),
        (tools::grace_fixtures::MODEL, Style::Record, Some(60)),
        (tools::lookup_fixtures::MODEL, Style::Record, Some(60)),
        (tools::reclaim_fixtures::MODEL, Style::Record, Some(60)),
        (tools::register_fixtures::MODEL, Style::Record, Some(60)),
        (tools::burst_fixtures::MODEL, Style::Record, Some(60)),
        (
            tools::settle_fixtures::MODEL,
            Style::FormatRecord,
            Some(120),
        ),
        (tools::watchdog_fixtures::MODEL, Style::Record, Some(60)),
        (tools::fill_fixtures::MODEL, Style::Record, Some(60)),
        (tools::put_fixtures::MODEL, Style::Record, Some(60)),
        (tools::read_fixtures::MODEL, Style::Record, Some(60)),
        (tools::binder_fixtures::MODEL, Style::Recipe, None),
        (
            tools::keyops_fixtures::MODEL,
            Style::RecipeWithTraceCount,
            Some(60),
        ),
        (
            tools::detect_route_fixtures::model("detect"),
            KEPT,
            Some(60),
        ),
        (tools::detect_witness_fixtures::MODEL, KEPT, Some(60)),
        (tools::extent_fixtures::MODEL, Style::Record, Some(60)),
        (tools::pool_fixtures::MODEL, Style::Record, Some(60)),
        (tools::starting_fixtures::MODEL, Style::Record, Some(60)),
        (tools::visit_fixtures::MODEL, Style::Record, Some(120)),
        (tools::creation_fixtures::MODEL, Style::Format, Some(120)),
        (tools::capture_fixtures::MODEL, Style::Record, Some(60)),
        (tools::suffix_fixtures::MODEL, Style::Record, Some(60)),
        (tools::coverage_fixtures::MODEL, Style::Record, Some(60)),
        (tools::prefix_fixtures::MODEL, Style::Record, Some(60)),
        (tools::saturation_fixtures::MODEL, Style::Record, Some(60)),
        (tools::preserve_fixtures::MODEL, Style::Record, Some(60)),
        (tools::siblings_fixtures::MODEL, Style::Record, Some(60)),
        (tools::displaced_fixtures::MODEL, Style::Record, Some(60)),
    ];
    for (model, style, seconds) in models {
        assert_eq!(model.style, style, "{}", model.tool);
        assert_eq!(
            model.limit,
            seconds.map(Duration::from_secs),
            "{}",
            model.tool
        );
    }
}

#[test]
fn a_child_exit_status_reaches_the_caller() {
    let args: Vec<OsString> = ["-c", "exit 3"].map(OsString::from).to_vec();
    let limit = Some(Duration::from_secs(120));
    let outcome = run(
        OsStr::new("sh"),
        &args,
        &std::env::temp_dir(),
        Stdio::null,
        limit,
    );
    assert!(
        matches!(outcome, Err(Failure::Exit(status)) if status.code() == Some(3)),
        "{outcome:?}"
    );
    let outcome = run(
        OsStr::new("/nonexistent/quint"),
        &[],
        &std::env::temp_dir(),
        Stdio::null,
        limit,
    );
    assert!(matches!(outcome, Err(Failure::Start(_))), "{outcome:?}");
    let args: Vec<OsString> = ["-c", "sleep 0.3; exit 3"].map(OsString::from).to_vec();
    let start = Instant::now();
    let outcome = run(
        OsStr::new("sh"),
        &args,
        &std::env::temp_dir(),
        Stdio::null,
        None,
    );
    assert!(
        matches!(outcome, Err(Failure::Exit(status)) if status.code() == Some(3)),
        "{outcome:?}"
    );
    assert!(start.elapsed() >= Duration::from_millis(300));
}

#[test]
fn a_recipe_writer_refuses_a_seeded_trace_and_records_a_directed_one_s_recipe_and_digest() {
    let model = tools::binder_fixtures::MODEL;
    let scratch = Scratch::new("recipe-style");
    let quint = scratch.0.join("quint");
    script(&quint, &writer("", ""));
    for (at, recipe) in [None, Some::<&[&str]>(&[])].into_iter().enumerate() {
        let output = scratch.0.join(format!("refused-{at}"));
        let trace = Trace::new("first".to_owned(), 1, recipe, 0, case::gate, Vec::new());
        let outcome = generate(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[trace],
            keep,
        );
        assert_eq!(
            outcome,
            Err("first: a trace of this style follows a recipe".to_owned()),
            "{recipe:?}"
        );
        assert!(!output.join("first").exists(), "{recipe:?}");
    }
    let raw = r##"{"#meta":{"format":"ITF"},"states":[{},{}]}"##;
    let calls = scratch.0.join("calls");
    script(
        &quint,
        &format!(
            "#!/bin/sh\nfor arg; do out=$arg; done\nprintf '%s\\n' \"$out\" >> \"${{0%/*}}/calls\"\nprintf '%s' '{raw}' > \"$out\"\n"
        ),
    );
    let output = scratch.0.join("directed");
    let directed = |name: &str| {
        Trace::new(
            name.to_owned(),
            1,
            Some(&["act"]),
            0,
            case::gate,
            Vec::new(),
        )
    };
    let batch = [
        directed("one"),
        Trace::new("two".to_owned(), 1, None, 1, case::gate, Vec::new()),
        directed("three"),
    ];
    assert_eq!(
        generate(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &batch,
            keep
        ),
        Err("two: a trace of this style follows a recipe".to_owned())
    );
    assert_eq!(
        fs::read_to_string(&calls).expect("the stand-in logs its calls"),
        "../one.itf.json\n"
    );
    for name in ["two", "three"] {
        assert!(!output.join(name).exists(), "{name}");
        assert!(!output.join(format!("{name}.itf.json")).exists(), "{name}");
    }
    let model_bytes = fs::read(checkout().join("quint/binder.qnt")).expect("the model reads");
    let found = record(&output.join("one.itf.json"), "binder");
    let keys: Vec<&str> = found
        .iter()
        .map(|(key, _)| key.to_str().expect("a key holds no surrogate"))
        .collect();
    assert_eq!(keys, ["recipe", "model_sha256"]);
    assert_eq!(
        found.get("recipe"),
        Some(&Value::Array(vec![Value::String("act".into())]))
    );
    assert_eq!(
        found.get("model_sha256"),
        Some(&Value::String(sha256(&model_bytes).into()))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn quint_refuses_an_executable_text_file_without_a_shebang() {
    let scratch = Scratch::new("quint-format");
    let quint = scratch.0.join("quint");
    let marker = scratch.0.join("started");
    let body = "printf '%s\\n' started > started\n";
    script(&quint, body);
    let call = || {
        run(
            OsStr::new("./quint"),
            &[],
            &scratch.0,
            Stdio::null,
            Some(Duration::from_secs(120)),
        )
    };
    let outcome = call();
    assert!(
        !marker.try_exists().expect("the marker can be checked"),
        "the shell ran the text file: {outcome:?}"
    );
    assert!(
        matches!(&outcome, Err(Failure::Start(error)) if error.raw_os_error() == Some(libc::ENOEXEC)),
        "{outcome:?}"
    );
    script(&quint, &format!("#!/bin/sh\n{body}"));
    call().expect("the interpreter named by the shebang starts");
    assert_eq!(
        fs::read(marker).expect("the child marked its start"),
        b"started\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn quint_refuses_auto_reaping_sigchld_before_spawn() {
    use std::cell::Cell;

    use crate::restart::{rerun, started_again};

    extern "C" fn notified(_: libc::c_int) {}

    const START: &str = "KESTRIKE_QUINT_SIGCHLD_START";
    const MODE: &str = "KESTRIKE_QUINT_SIGCHLD_MODE";
    if let Some(directory) = started_again(START) {
        let mode = std::env::var(MODE).expect("the parent gives a SIGCHLD mode");
        let (handler, flags, reason) = match mode.as_str() {
            "default" => (libc::SIG_DFL, 0, None),
            "handler" => (notified as *const () as libc::sighandler_t, 0, None),
            "ignored" => (libc::SIG_IGN, 0, Some(crate::process::SIGCHLD_IGNORED)),
            "nocldwait" => (
                libc::SIG_DFL,
                libc::SA_NOCLDWAIT,
                Some(crate::process::SIGCHLD_NOCLDWAIT),
            ),
            _ => panic!("unknown SIGCHLD mode: {mode}"),
        };
        let quint = directory.join("quint");
        script(&quint, "#!/bin/sh\nprintf '%s\\n' started > started\n");
        // SAFETY: all-zero bytes are valid for every field of libc::sigaction, including its
        // nullable restorer where present.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = handler;
        action.sa_flags = flags;
        // SAFETY: this subprocess runs only this case. The action supplies an empty mask,
        // SIG_DFL, SIG_IGN or a no-op handler, and flags of zero or SA_NOCLDWAIT.
        let installed =
            unsafe { libc::sigaction(libc::SIGCHLD, &raw const action, std::ptr::null_mut()) };
        assert_eq!(installed, 0, "the child test sets its own SIGCHLD action");
        let configured = Cell::new(false);
        let outcome = run(
            quint.as_os_str(),
            &[],
            &directory,
            || {
                configured.set(true);
                Stdio::null()
            },
            Some(Duration::MAX),
        );
        assert_eq!(
            configured.get(),
            reason.is_none(),
            "launch setup under {mode}: {outcome:?}"
        );
        let marker = directory.join("started");
        let Some(reason) = reason else {
            outcome.expect("Quint starts and is reaped under a waitable action");
            assert_eq!(
                fs::read(marker).expect("the child marked its start"),
                b"started\n"
            );
            return;
        };
        assert!(
            !marker.try_exists().expect("the marker can be checked"),
            "Quint started under {mode}: {outcome:?}"
        );
        assert!(
            matches!(&outcome, Err(Failure::Start(error)) if error.to_string() == reason),
            "{mode}: {outcome:?}"
        );
        return;
    }
    for mode in ["default", "handler", "ignored", "nocldwait"] {
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.env(MODE, mode);
        rerun(
            command,
            module_path!(),
            "quint_refuses_auto_reaping_sigchld_before_spawn",
            START,
        );
    }
}

/// The rows of the launcher's `PATH` case: a row's name, the error number its start fails with
/// or `None` where Quint starts, and whether an overlong entry stands ahead of the last.
#[cfg(target_os = "linux")]
const PATH_ROWS: [(&str, Option<i32>, bool); 7] = [
    ("plain", None, false),
    ("ahead", None, true),
    ("behind", None, true),
    ("longer", None, true),
    ("short", Some(libc::ENAMETOOLONG), false),
    ("all", Some(libc::ENAMETOOLONG), true),
    ("text", Some(libc::ENOEXEC), true),
];

/// Each row runs the launcher and then a pooled job's start for a bare name in a subprocess whose
/// `PATH` the row gives, and both give the row's result. Quint
/// starts from the first entry below `PATH_MAX` bytes that holds it, with an entry of `PATH_MAX`
/// bytes behind it, ahead of it, or one a byte longer ahead of it and one at the end. An entry
/// of `PATH_MAX - 1` bytes is tried and the kernel's `ENAMETOOLONG` ends the search, a `PATH` of
/// overlong entries alone fails with `ENAMETOOLONG`, and an executable text file with no `#!`
/// line behind an overlong entry fails with `ENOEXEC` while neither its text nor the Quint of
/// the entry behind it runs. Under each `PATH` that holds an overlong entry ahead of its last,
/// `git::spawned` refuses the same name with the shared start's fixed words and starts nothing,
/// and under the plain `PATH` it starts the same program. The row `short` makes the launcher's and the pooled job's starts alone. Each start of a row runs in the
/// directory its own start token names, which no other row writes, so a marker a row reads is
/// one its own start wrote. The stand-in writes the `PATH` it received as its marker, and a row
/// compares those bytes with the `PATH` it was given, overlong entries included.
#[cfg(target_os = "linux")]
#[test]
fn a_bare_quint_name_passes_over_overlong_path_entries_that_another_start_refuses() {
    use crate::restart::{rerun, started_again};

    const START: &str = "KESTRIKE_QUINT_PATH_START";
    const ROW: &str = "KESTRIKE_QUINT_PATH_ROW";
    const NAME: &str = "quint-path-probe";
    if let Some(directory) = started_again(START) {
        use std::os::unix::ffi::OsStrExt;
        let named = std::env::var(ROW).expect("the parent names the PATH row");
        let path = std::env::var_os("PATH").expect("the parent gives the row's PATH");
        let (row, error, refused) = PATH_ROWS
            .into_iter()
            .find(|(row, _, _)| *row == named)
            .expect("the parent names a listed row");
        let marker = directory.join("started");
        let stands = |path: &Path| path.try_exists().expect("the marker can be checked");
        assert!(
            !stands(&marker) && !stands(&directory.join("ran")),
            "{row}: the row's directory holds a marker ahead of its starts"
        );
        let limit = Some(Duration::from_secs(120));
        let name = OsStr::new(NAME);
        let configured = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = || configured.load(std::sync::atomic::Ordering::Relaxed);
        let stdout = {
            let configured = std::sync::Arc::clone(&configured);
            move || {
                configured.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Stdio::null()
            }
        };
        let serial = || run(name, &[], &directory, stdout.clone(), limit);
        let pooled =
            || crate::fixtures::pooled::started(name, &[], &directory, stdout.clone(), limit);
        type Started<'a> = &'a dyn Fn() -> Result<(), Failure>;
        let starts: [(&str, Started<'_>); 2] = [
            ("the serial start", &serial),
            ("a pooled job's start", &pooled),
        ];
        for (start, started) in starts {
            let before = count();
            let outcome = started();
            match row {
                "all" => assert_eq!(
                    count(),
                    before,
                    "{row}, {start}: the start called `stdout_factory`"
                ),
                "plain" => assert!(
                    count() > before,
                    "{row}, {start}: the start configured no stdout"
                ),
                _ => {}
            }
            match error {
                None => {
                    outcome.unwrap_or_else(|failure| {
                        panic!("{row}, {start}: Quint starts: {failure}")
                    });
                    assert!(
                        fs::read(&marker).expect("the stand-in started") == path.as_bytes(),
                        "{row}, {start}: Quint received another PATH than the row's"
                    );
                    fs::remove_file(&marker).expect("the marker is removed");
                }
                Some(code) => {
                    let Err(Failure::Start(error)) = outcome else {
                        panic!("{row}, {start}: the start fails: {outcome:?}");
                    };
                    assert_eq!(error.raw_os_error(), Some(code), "{row}, {start}: {error}");
                    assert!(!stands(&marker), "{row}, {start}: Quint started");
                    assert!(
                        !stands(&directory.join("ran")),
                        "{row}, {start}: a shell ran the text"
                    );
                }
            }
        }
        if row != "plain" && !refused {
            return;
        }
        let environ: crate::environ::Environ = std::env::vars_os().collect();
        let other = crate::git::spawned(&environ, NAME, |command| {
            command.current_dir(&directory).stdout(Stdio::null());
            Ok(())
        });
        if refused {
            let error = match other {
                Err(error) => error,
                Ok(mut child) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{row}: a start under the default rule ran the program");
                }
            };
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{row}");
            assert_eq!(
                error.to_string(),
                "the child's PATH holds an entry of PATH_MAX bytes or more ahead of its last",
                "{row}"
            );
            assert!(!stands(&marker), "{row}: the refused start ran the program");
            assert!(
                !stands(&directory.join("ran")),
                "{row}: a shell ran the text under the refused start"
            );
        } else {
            let status = other
                .expect("the default rule starts the program of a plain PATH")
                .wait()
                .expect("the child is reaped");
            assert!(status.success(), "{row}: {status}");
            assert!(
                fs::read(&marker).expect("the program started") == path.as_bytes(),
                "{row}: the program received another PATH than the row's"
            );
        }
        return;
    }
    let scratch = Scratch::new("quint-path-boundary");
    let (home, text) = (scratch.0.join("home"), scratch.0.join("text"));
    for directory in [&home, &text] {
        fs::create_dir(directory).expect("the entry's directory is new");
    }
    script(
        &home.join(NAME),
        "#!/bin/sh\nprintf '%s' \"$PATH\" > started\n",
    );
    script(&text.join(NAME), "printf '%s\\n' ran > ran\n");
    let bound = libc::PATH_MAX as usize;
    let [short, long, longer] =
        [bound - 1, bound, bound + 1].map(|length| OsString::from("x".repeat(length)));
    let (home, text, bin) = (home.as_os_str(), text.as_os_str(), OsStr::new("/bin"));
    for (row, _, _) in PATH_ROWS {
        let entries: &[&OsStr] = match row {
            "plain" => &[home, bin],
            "ahead" => &[home, &long, bin],
            "behind" => &[&long, home, bin],
            "longer" => &[&longer, home, &long],
            "short" => &[&short, home],
            "all" => &[&long, &longer],
            "text" => &[&long, text, home],
            _ => unreachable!("each row of PATH_ROWS has its entries"),
        };
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .env("PATH", entries.join(OsStr::new(":")))
            .env(ROW, row);
        rerun(
            command,
            module_path!(),
            "a_bare_quint_name_passes_over_overlong_path_entries_that_another_start_refuses",
            START,
        );
    }
}

#[test]
fn a_writer_at_the_limit_exits_with_the_trace_named_and_writes_no_later_trace() {
    for model in models() {
        let model = Model {
            limit: Some(Duration::from_secs(2)),
            ..model
        };
        let style = model.style;
        let traces = [seeded("first", 0), seeded("second", 0)];
        // The stand-in sleeps past the limit where `slow` stands beside `<output>`; the control arm without
        // it writes both traces.
        for slow in [false, true] {
            let scratch = Scratch::new("writer-limit");
            let quint = scratch.0.join("quint");
            script(&quint, &writer("[ -e ../../slow ] && exec sleep 20", ""));
            if slow {
                fs::write(scratch.0.join("slow"), "").expect("the marker is written");
            }
            let output = scratch.0.join("out");
            let outcome = generate(
                &model,
                &checkout(),
                quint.as_os_str(),
                &output,
                &traces,
                keep,
            );
            assert!(output.join("first/case.qnt").exists());
            if slow {
                assert_eq!(
                    outcome,
                    Err("first: Quint ran past 2 seconds and was sent SIGKILL".to_owned()),
                    "{style:?}"
                );
                assert!(!output.join("second").exists());
            } else {
                assert_eq!(outcome, Ok(()), "{style:?}");
                assert!(output.join("second.itf.json").exists());
            }
        }
    }
}

/// A step count whose successor `usize` cannot hold fails the state-count check in every build profile,
/// and Quint's bytes stay at the trace path.
#[test]
fn a_step_count_of_usize_max_fails_the_state_count_check() {
    let scratch = Scratch::new("max-steps");
    let quint = scratch.0.join("quint");
    let raw = r##"{"#meta":{"format":"ITF"},"states":[]}"##;
    script(
        &quint,
        &format!("#!/bin/sh\nfor arg; do out=$arg; done\nprintf '%s' '{raw}' > \"$out\"\n"),
    );
    let output = scratch.0.join("out");
    let outcome = generate(
        &tools::gate_fixtures::MODEL,
        &checkout(),
        quint.as_os_str(),
        &output,
        &[seeded("huge", usize::MAX)],
        keep,
    );
    assert_eq!(
        outcome,
        Err("huge: the trace stopped before its final action".to_owned())
    );
    assert_eq!(
        fs::read_to_string(output.join("huge.itf.json")).expect("Quint's trace stays"),
        raw
    );
}

/// `gate` uses `Style::Format`, `grace` uses `Style::Record`, and `settle` uses `Style::FormatRecord`.
fn models() -> [Model; 3] {
    [
        tools::gate_fixtures::MODEL,
        tools::grace_fixtures::MODEL,
        tools::settle_fixtures::MODEL,
    ]
}

/// A trace of one state whose `#meta` holds Quint's `format`, which a seeded trace of 0 steps accepts.
const ONE_STATE: &str = r##"{"#meta":{"format":"ITF"},"states":[{}]}"##;

/// `writer` returns a stand-in Quint that runs `before`, writes [`ONE_STATE`] to its last argument and runs
/// `after`. The stand-in runs in `<output>/<name>/`, so `../..` is the directory that holds `<output>`.
fn writer(before: &str, after: &str) -> String {
    format!(
        "#!/bin/sh\nfor arg; do out=$arg; done\n{before}\nprintf '%s' '{ONE_STATE}' > \"$out\"\n{after}\n"
    )
}

/// `record` returns the writer's record under `#meta.<model>` of the trace at `file`.
fn record(file: &Path, model: &str) -> crate::json::Object {
    let written = fs::read_to_string(file).expect("the trace reads");
    let Ok(Value::Object(mut data)) = parse(&written) else {
        panic!("the trace is an object: {written}");
    };
    let Some(Value::Object(mut meta)) = data.remove("#meta") else {
        panic!("the trace has #meta: {written}");
    };
    let Some(Value::Object(record)) = meta.remove(model) else {
        panic!("#meta holds the writer's record: {written}");
    };
    record
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The writer of the style that keeps Quint's `format` and adds a record copies, for a seeded trace of 0
/// steps, the value Quint wrote ahead of its record.
#[test]
fn a_writer_that_keeps_the_format_copies_quints_value() {
    let model = tools::settle_fixtures::MODEL;
    let scratch = Scratch::new("format-value");
    let quint = scratch.0.join("quint");
    let raw = ONE_STATE.replace(r#""format":"ITF""#, r#""format":"ITF-x""#);
    script(
        &quint,
        &format!("#!/bin/sh\nfor arg; do out=$arg; done\nprintf '%s' '{raw}' > \"$out\"\n"),
    );
    let output = scratch.0.join("out");
    let outcome = generate(
        &model,
        &checkout(),
        quint.as_os_str(),
        &output,
        &[seeded("first", 0)],
        keep,
    );
    assert_eq!(outcome, Ok(()), "{}", model.name);
    let written = fs::read_to_string(output.join("first.itf.json")).expect("the trace reads");
    let Ok(Value::Object(data)) = parse(&written) else {
        panic!("the trace is an object: {written}");
    };
    let Some(Value::Object(meta)) = data.get("#meta") else {
        panic!("the trace has #meta: {written}");
    };
    let keys: Vec<&str> = meta
        .iter()
        .map(|(key, _)| key.to_str().expect("a key holds no surrogate"))
        .collect();
    assert_eq!(keys, ["format", model.name], "{written}");
    assert_eq!(meta.get("format"), Some(&Value::String("ITF-x".into())));
}

/// A trace name is one path component without a template: `Trace::new` panics on each name below and
/// accepts the names of the tools' traces.
#[test]
fn a_trace_name_that_is_not_one_plain_component_is_refused() {
    for name in [
        "", ".", "..", "../x", "/abs", "a/b", "a{seq}", "{test}", "a\0b",
    ] {
        let made = std::panic::catch_unwind(|| seeded(name, 0));
        assert!(made.is_err(), "{name:?} is refused");
    }
    for name in ["passes", "readerBeforePass", "step_6b0d", "step_c"] {
        seeded(name, 0);
    }
}

/// `declared` accepts bounds at or above the trace's step count and panics on smaller bounds; a directed
/// trace's count is its recipe's length whatever `steps` it was given.
#[test]
fn a_declared_bound_below_the_traces_steps_is_refused() {
    let directed = || Trace::new("d".into(), 1, Some(&["a", "b"]), 0, case::gate, Vec::new());
    for (made, bound, refused) in [
        (seeded("s", 5), 4, true),
        (seeded("s", 5), 5, false),
        (seeded("s", 5), 10, false),
        (seeded("s", 0), 0, false),
        (directed(), 1, true),
        (directed(), 2, false),
        (directed(), 3, false),
    ] {
        let result = std::panic::catch_unwind(|| made.declared(bound));
        assert_eq!(result.is_err(), refused, "a bound of {bound}");
    }
}

/// A model file that the first trace's Quint run replaces leaves both traces with a copy of the bytes read
/// before the first trace, `\r\n` and a lone `\r` included, and those bytes' digest in `model_sha256`.
#[test]
fn the_model_digest_and_every_copy_come_from_one_read() {
    for model in models() {
        let name = model.name;
        let scratch = Scratch::new("model-race");
        let top = scratch.0.join("top");
        fs::create_dir_all(top.join("quint")).expect("the private top is made");
        let source = top.join(format!("quint/{name}.qnt"));
        let first = format!("module {name} {{\r\n  val a = 1\r}}\n");
        fs::write(&source, &first).expect("the model is written");
        let quint = scratch.0.join("quint");
        let replaced =
            format!("printf 'module {name} {{ val b = 2 }}\\n' > ../../top/quint/{name}.qnt");
        script(&quint, &writer(&replaced, ""));
        let output = scratch.0.join("out");
        let outcome = generate(
            &model,
            &top,
            quint.as_os_str(),
            &output,
            &[seeded("first", 0), seeded("second", 0)],
            keep,
        );
        assert_eq!(outcome, Ok(()), "{name}");
        assert_ne!(
            fs::read_to_string(&source).expect("the model reads"),
            first,
            "{name}: the stand-in replaced the model"
        );
        for trace in ["first", "second"] {
            let copy =
                fs::read(output.join(format!("{trace}/{name}.qnt"))).expect("the copy reads");
            assert_eq!(copy, first.as_bytes(), "{name}: the copy beside {trace}");
            assert_eq!(
                record(&output.join(format!("{trace}.itf.json")), name).get("model_sha256"),
                Some(&Value::String(sha256(&copy).as_str().into())),
                "{name}: the digest of {trace}"
            );
        }
    }
}

/// `generate_closing` passes files to the close callback in order: the source model, the trace's model copy,
/// `case.qnt`, then Quint's raw trace. A failed close ends the run at that file's path: the model's before the
/// first trace directory and an input's before Quint starts. A raw-trace close failure stops
/// `generate_closing` before it stages the rewrite, preserving Quint's bytes. When all closes succeed,
/// `generate_closing` replaces the raw trace with the writer's record.
#[test]
fn a_failed_close_of_an_owned_file_ends_the_run_at_that_file() {
    const OLD: &str = r##"{"#meta":{"format":"ITF"},"states":[{"earlier":true}]}"##;
    let model = tools::put_fixtures::MODEL;
    for failing in [None, Some(0), Some(1), Some(2), Some(3)] {
        let scratch = Scratch::new("close");
        let quint = scratch.0.join("quint");
        script(&quint, &writer("touch ../../started", ""));
        let output = scratch.0.join("out");
        fs::create_dir_all(&output).expect("the output directory is made");
        fs::write(output.join("first.itf.json"), OLD).expect("the earlier trace is written");
        let mut closed = 0;
        let outcome = generate_closing(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[seeded("first", 0)],
            keep,
            |file| {
                crate::fixtures::close(file)?;
                closed += 1;
                if failing == Some(closed - 1) {
                    Err(std::io::Error::other("close failed"))
                } else {
                    Ok(())
                }
            },
        );
        let paths = [
            checkout().join("quint/put.qnt"),
            output.join("first/put.qnt"),
            output.join("first/case.qnt"),
            output.join("first.itf.json"),
        ];
        let started = scratch.0.join("started").exists();
        let trace = fs::read_to_string(output.join("first.itf.json")).ok();
        let Some(at) = failing else {
            assert_eq!(outcome, Ok(()));
            assert_eq!(closed, 4);
            assert!(started);
            record(&paths[3], model.name);
            continue;
        };
        assert_eq!(
            outcome,
            Err(format!("{}: close failed", paths[at].display())),
            "close {at}"
        );
        assert_eq!(closed, at + 1, "close {at}");
        assert_eq!(started, at == 3, "close {at}: Quint started");
        assert_eq!(output.join("first").exists(), at > 0, "close {at}");
        assert_eq!(
            trace.as_deref(),
            Some(if at == 3 { ONE_STATE } else { OLD }),
            "close {at}"
        );
        assert!(
            !output.join("first/first.itf.json.new").exists(),
            "close {at}"
        );
    }
    let scratch = Scratch::new("close-order");
    let top = scratch.0.join("top");
    fs::create_dir_all(top.join("quint/put.qnt")).expect("a directory stands at the model's path");
    let mut closed = 0;
    let outcome = generate_closing(
        &model,
        &top,
        OsStr::new("quint"),
        &scratch.0.join("out"),
        &[seeded("first", 0)],
        keep,
        |file| {
            crate::fixtures::close(file)?;
            closed += 1;
            Err(std::io::Error::other("close failed"))
        },
    );
    assert_eq!(closed, 1, "the model's close runs behind its failed read");
    assert_eq!(
        outcome,
        Err(format!(
            "{}: the entry is no regular file",
            top.join("quint/put.qnt").display()
        )),
        "the read's error comes ahead of the close's"
    );
}

/// A model that is not UTF-8 fails at the first trace with one line naming the model: the first trace
/// directory exists and is empty, Quint never starts, and no later trace directory exists.
#[test]
fn a_model_that_is_not_utf_8_fails_at_the_first_trace() {
    let scratch = Scratch::new("model-bytes");
    let top = scratch.0.join("top");
    fs::create_dir_all(top.join("quint")).expect("the private top is made");
    let source = top.join("quint/gate.qnt");
    fs::write(&source, b"module gate { val a = \xff }\n").expect("the model is written");
    let quint = scratch.0.join("quint");
    script(&quint, &writer("touch ../../started", ""));
    let output = scratch.0.join("out");
    let outcome = generate(
        &tools::gate_fixtures::MODEL,
        &top,
        quint.as_os_str(),
        &output,
        &[seeded("first", 0), seeded("second", 0)],
        keep,
    );
    assert_eq!(
        outcome,
        Err(format!(
            "{}: stream did not contain valid UTF-8",
            source.display()
        ))
    );
    let entries = fs::read_dir(output.join("first")).expect("the first trace directory lists");
    assert_eq!(entries.count(), 0);
    assert!(!scratch.0.join("started").exists(), "Quint never starts");
    assert!(!output.join("second").exists());
}

/// An entry at the trace path is removed before Quint starts: a regular file, a link to a file outside the
/// output and a dangling link. The stand-in finds no entry at its `--out-itf` path, exits 0 without writing,
/// and the run fails at the read of the trace; the link's target keeps its bytes.
#[test]
fn an_entry_left_at_the_trace_path_is_removed_and_a_quint_that_writes_none_fails_the_read() {
    for model in models() {
        for entry in ["file", "link", "dangling"] {
            let scratch = Scratch::new("leftover");
            let quint = scratch.0.join("quint");
            script(
                &quint,
                "#!/bin/sh\nfor arg; do out=$arg; done\n\
                 if [ -e \"$out\" ] || [ -L \"$out\" ]; then exit 5; fi\ntouch ../../started\n",
            );
            let output = scratch.0.join("out");
            fs::create_dir_all(&output).expect("the output directory is made");
            let file = output.join("first.itf.json");
            let target = scratch.0.join("target");
            let old = r##"{"#meta":{"format":"ITF","source":"old"},"states":[{"left":"over"}]}"##;
            match entry {
                "file" => fs::write(&file, old).expect("the leftover trace is written"),
                "link" => {
                    fs::write(&target, old).expect("the link's target is written");
                    std::os::unix::fs::symlink(&target, &file).expect("the link is made");
                }
                _ => std::os::unix::fs::symlink(&target, &file).expect("the link is made"),
            }
            let outcome = generate(
                &model,
                &checkout(),
                quint.as_os_str(),
                &output,
                &[seeded("first", 0)],
                keep,
            );
            let what = format!("{} {entry}", model.name);
            assert_eq!(
                outcome,
                Err(format!(
                    "{}: No such file or directory (os error 2)",
                    file.display()
                )),
                "{what}"
            );
            assert!(scratch.0.join("started").exists(), "{what}: Quint ran");
            assert!(
                fs::symlink_metadata(&file).is_err(),
                "{what}: the entry is gone"
            );
            match entry {
                "link" => assert_eq!(fs::read_to_string(&target).expect("the target reads"), old),
                _ => assert!(fs::symlink_metadata(&target).is_err(), "{what}"),
            }
        }
    }
}

/// A directory at the trace path ends the run with one line naming the path before Quint starts; the
/// directory stays and the trace directory holds the model copy and `case.qnt`.
#[test]
fn a_directory_at_the_trace_path_ends_the_run_before_quint_starts() {
    for model in models() {
        let scratch = Scratch::new("trace-directory");
        let quint = scratch.0.join("quint");
        script(&quint, &writer("touch ../../started", ""));
        let output = scratch.0.join("out");
        let file = output.join("first.itf.json");
        fs::create_dir_all(file.join("inner")).expect("the directory is made");
        let outcome = generate(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[seeded("first", 0)],
            keep,
        );
        assert_eq!(
            outcome,
            Err(format!("{}: Is a directory (os error 21)", file.display())),
            "{}",
            model.name
        );
        assert!(file.join("inner").is_dir(), "{}", model.name);
        assert!(
            !scratch.0.join("started").exists(),
            "{}: Quint never starts",
            model.name
        );
        assert!(output.join(format!("first/{}.qnt", model.name)).exists());
        assert!(output.join("first/case.qnt").exists());
    }
}

/// Quint receives `--out-itf ../<name>.itf.json` from the trace directory, so an output path holding `{seq}`,
/// which the stand-in expands to `0` as Quint 0.33.0 does, keeps every trace under the path as given, and
/// the directory `out0` beside it stays empty.
#[test]
fn an_output_path_with_a_sequence_template_holds_each_trace() {
    for model in models() {
        let scratch = Scratch::new("template");
        let quint = scratch.0.join("quint");
        let expand = "printf '%s\\n' \"$out\" >> ../../out-itf\nout=$(printf '%s' \"$out\" | sed 's/{seq}/0/g')";
        script(&quint, &writer(expand, ""));
        let expanded = scratch.0.join("out0");
        fs::create_dir(&expanded).expect("the expanded directory is made");
        let output = scratch.0.join("out{seq}");
        let outcome = generate(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[seeded("first", 0), seeded("second", 0)],
            keep,
        );
        assert_eq!(
            fs::read_dir(&expanded).expect("out0 lists").count(),
            0,
            "{}: nothing lands in out0",
            model.name
        );
        assert_eq!(outcome, Ok(()), "{}", model.name);
        assert_eq!(
            fs::read_to_string(scratch.0.join("out-itf")).expect("the log reads"),
            "../first.itf.json\n../second.itf.json\n",
            "{}",
            model.name
        );
        for trace in ["first", "second"] {
            let file = output.join(format!("{trace}.itf.json"));
            assert!(record(&file, model.name).get("model_sha256").is_some());
        }
    }
}

/// The rewritten trace takes the permission bits `0o777` of the file Quint wrote, without the sticky bit,
/// and is a new file: a hard link the stand-in made to the raw trace still holds Quint's bytes. The trace
/// directory then holds the model copy and `case.qnt` alone.
#[test]
fn the_rewritten_trace_keeps_the_raw_files_permission_bits() {
    for model in models() {
        for (raw, kept) in [(0o640, 0o640), (0o1640, 0o640)] {
            let what = format!("{} {raw:o}", model.name);
            let scratch = Scratch::new("mode");
            let quint = scratch.0.join("quint");
            let after = format!(
                "chmod {raw:o} \"$out\"\n[ {sticky} = 0 ] || [ -k \"$out\" ] || exit 5\nln \"$out\" ../../kept-raw",
                sticky = raw & 0o1000
            );
            script(&quint, &writer("", &after));
            let output = scratch.0.join("out");
            let outcome = generate(
                &model,
                &checkout(),
                quint.as_os_str(),
                &output,
                &[seeded("first", 0)],
                keep,
            );
            assert_eq!(outcome, Ok(()), "{what}");
            let file = output.join("first.itf.json");
            let mode = fs::metadata(&file)
                .expect("the trace's metadata reads")
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, kept, "{what}");
            assert!(record(&file, model.name).get("model_sha256").is_some());
            assert_eq!(
                fs::read_to_string(scratch.0.join("kept-raw")).expect("the raw trace's link reads"),
                ONE_STATE,
                "{what}"
            );
            let mut entries: Vec<String> = fs::read_dir(output.join("first"))
                .expect("the trace directory lists")
                .map(|entry| {
                    let name = entry.expect("an entry lists").file_name();
                    name.into_string().expect("a UTF-8 name")
                })
                .collect();
            entries.sort();
            let mut expected = ["case.qnt".to_owned(), format!("{}.qnt", model.name)];
            expected.sort();
            assert_eq!(entries, expected, "{what}");
        }
    }
}

/// An entry at the rewrite's new file `<output>/<name>/<name>.itf.json.new` ends the run with one line
/// naming it; the entry stays, and the trace path holds Quint's bytes.
#[test]
fn an_entry_at_the_rewrites_new_file_ends_the_run_and_keeps_quints_trace() {
    for model in models() {
        let scratch = Scratch::new("staged");
        let quint = scratch.0.join("quint");
        script(&quint, &writer("", "printf 'other' > first.itf.json.new"));
        let output = scratch.0.join("out");
        let outcome = generate(
            &model,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[seeded("first", 0), seeded("second", 0)],
            keep,
        );
        let staged = output.join("first/first.itf.json.new");
        assert_eq!(
            outcome,
            Err(format!("{}: File exists (os error 17)", staged.display())),
            "{}",
            model.name
        );
        assert_eq!(
            fs::read_to_string(&staged).expect("the entry stays"),
            "other"
        );
        assert_eq!(
            fs::read_to_string(output.join("first.itf.json")).expect("Quint's trace stays"),
            ONE_STATE,
            "{}",
            model.name
        );
        assert!(!output.join("second").exists(), "{}", model.name);
    }
}

/// A rename that fails once the new file is written and synced, here over a directory that holds a file,
/// returns one line naming the trace path; the new file is removed and the directory keeps its file.
#[test]
fn a_failed_rename_removes_the_new_file_and_names_the_trace() {
    let scratch = Scratch::new("rename");
    let file = scratch.0.join("first.itf.json");
    fs::create_dir_all(&file).expect("the directory at the trace path is made");
    fs::write(file.join("kept"), "kept").expect("the directory holds a file");
    let staged = scratch.0.join("first.itf.json.new");
    assert_eq!(
        replace(&file, &staged, 0o644, ONE_STATE),
        Err(format!("{}: Is a directory (os error 21)", file.display()))
    );
    assert!(
        fs::symlink_metadata(&staged).is_err(),
        "the new file is removed"
    );
    assert_eq!(
        fs::read_to_string(file.join("kept")).expect("the file stays"),
        "kept"
    );
}

#[test]
fn a_record_key_a_meta_key_and_a_repeated_key_are_refused_as_closing_fields() {
    let one = || Value::Integer(1u64.into());
    let own = |meta: &'static str| {
        let meta = vec![(meta, one())];
        Trace::new("t".to_owned(), 1, None, 0, case::gate, meta)
    };
    for key in ["model_sha256", "seed", "steps", "recipe"] {
        assert!(
            std::panic::catch_unwind(|| own(key)).is_err(),
            "{key} as meta"
        );
        let closed = std::panic::catch_unwind(|| seeded("t", 0).closing(vec![(key, one())]));
        assert!(closed.is_err(), "{key} as a closing field");
    }
    let twice = || seeded("t", 0).closing(vec![("commands", one()), ("commands", one())]);
    assert!(std::panic::catch_unwind(twice).is_err());
    let held = || own("volume").closing(vec![("volume", one())]);
    assert!(std::panic::catch_unwind(held).is_err());
    let again = || {
        let first = seeded("t", 0).closing(vec![("commands", one())]);
        first.closing(vec![("commands", one())])
    };
    assert!(
        std::panic::catch_unwind(again).is_err(),
        "a key of an earlier call"
    );
    own("volume").closing(vec![("commands", one()), ("ahead", one())]);
}

#[test]
fn the_record_closes_with_the_fields_of_every_closing_call_in_call_order() {
    let model = tools::grace_fixtures::MODEL;
    let scratch = Scratch::new("closing-calls");
    let quint = scratch.0.join("quint");
    script(&quint, &writer("", ""));
    let output = scratch.0.join("out");
    let trace = seeded("first", 0)
        .closing(vec![("commands", Value::Integer(3u64.into()))])
        .closing(vec![("ahead", Value::Integer(1u64.into()))]);
    let outcome = generate(
        &model,
        &checkout(),
        quint.as_os_str(),
        &output,
        &[trace],
        keep,
    );
    assert_eq!(outcome, Ok(()));
    let record = record(&output.join("first.itf.json"), model.name);
    let keys: Vec<&str> = record
        .iter()
        .map(|(key, _)| key.to_str().expect("a key holds no surrogate"))
        .collect();
    assert_eq!(
        keys,
        [
            "recipe",
            "seed",
            "steps",
            "model_sha256",
            "commands",
            "ahead"
        ]
    );
    assert_eq!(record.get("commands"), Some(&Value::Integer(3u64.into())));
    assert_eq!(record.get("ahead"), Some(&Value::Integer(1u64.into())));
}

#[test]
fn a_named_step_follows_step_for_a_seeded_trace_of_every_style() {
    for model in models() {
        let step = |trace: &Trace| {
            let args = arguments(&model, trace, Path::new("../t.itf.json"));
            let at = args.iter().position(|arg| arg == "--step");
            at.map(|at| args[at + 1].clone())
        };
        let default = match model.style {
            Style::Record | Style::Recipe | Style::RecipeWithTraceCount | Style::Kept { .. } => {
                Some(OsString::from("step"))
            }
            Style::Format | Style::FormatRecord => None,
        };
        assert_eq!(step(&seeded("t", 3)), default, "{}", model.tool);
        let walk = Some(OsString::from("walk"));
        assert_eq!(
            step(&seeded("t", 3).stepping("walk")),
            walk,
            "{}",
            model.tool
        );
        let recipe: &'static [&'static str] = &["a"];
        let directed = Trace::new("t".to_owned(), 1, Some(recipe), 3, case::gate, Vec::new());
        let recipe = Some(OsString::from("recipe"));
        assert_eq!(step(&directed.stepping("walk")), recipe, "{}", model.tool);
    }
}

#[test]
fn a_failed_close_of_the_raw_trace_is_reported_unless_its_read_fails() {
    let scratch = Scratch::new("trace-close");
    let file = scratch.0.join("t.itf.json");
    fs::write(&file, "{}").expect("the trace is written");
    let mut failing = |opened: fs::File| {
        drop(opened);
        Err(std::io::Error::other("close failed"))
    };
    let mut close = crate::fixtures::close;
    assert_eq!(
        read_trace(&file, &seeded("t", 0), Style::Record, &mut failing).unwrap_err(),
        format!("{}: close failed", file.display())
    );
    assert_eq!(
        read_trace(
            &file,
            &seeded("t", 0).unreadable(),
            Style::Record,
            &mut failing
        )
        .unwrap_err(),
        "t: the trace is unreadable: close failed"
    );
    fs::write(&file, [0xff]).expect("the trace is written");
    assert_eq!(
        read_trace(
            &file,
            &seeded("t", 0).unreadable(),
            Style::Record,
            &mut failing
        )
        .unwrap_err(),
        "t: the trace is unreadable: close failed"
    );
    let directory = scratch.0.join("d.itf.json");
    fs::create_dir(&directory).expect("the directory is made");
    let read = read_trace(
        &directory,
        &seeded("t", 0).unreadable(),
        Style::Record,
        &mut close,
    );
    assert_eq!(
        read,
        Err("t: the trace is unreadable: the entry is no regular file".to_owned()),
        "a directory opens and fails the regular-file check ahead of its read"
    );
    assert_eq!(
        read_trace(
            &directory,
            &seeded("t", 0).unreadable(),
            Style::Record,
            &mut failing
        ),
        read
    );
    fs::write(&file, "{}").expect("the trace is written");
    let (data, _) = read_trace(&file, &seeded("t", 0), Style::Record, &mut close)
        .unwrap_or_else(|error| panic!("{error}"));
    assert!(data.iter().next().is_none());
}

#[test]
fn a_sequential_rewrite_cannot_change_the_trace_length() {
    fn shorten(data: &mut crate::json::Object, _: &Trace) -> Result<(), String> {
        let Some(Value::Array(states)) = data.get_mut("states") else {
            panic!("expected states")
        };
        states.pop();
        Ok(())
    }
    let scratch = Scratch::new("quint-rewrite-length");
    let exe = scratch.0.join("quint");
    script(&exe, &writer("", ""));
    let output = scratch.0.join("out");
    let result = generate(
        &tools::gate_fixtures::MODEL,
        &checkout(),
        exe.as_os_str(),
        &output,
        &[seeded("first", 0)],
        shorten,
    );
    assert_eq!(
        result.unwrap_err(),
        "first: the trace stopped before its final action"
    );
    assert_eq!(
        fs::read_to_string(output.join("first.itf.json")).unwrap(),
        ONE_STATE
    );
}

fn recorded(file: &Path) -> Result<(crate::json::Object, u32), String> {
    read_trace(
        file,
        &seeded("t", 0),
        Style::Record,
        &mut crate::fixtures::close,
    )
}

/// Both readers open a regular file with `O_NONBLOCK` set, so the open of a FIFO with no writer returns at once.
/// Each read-write peer supplies a writer so the reader can reach the file-type check even if it opens the FIFO in blocking mode.
/// The rerun child opens each FIFO with no writer, so a blocking open runs into the `rerun` time limit and fails the case.
#[cfg(target_os = "linux")]
#[test]
fn a_fifo_at_a_trace_or_model_path_is_refused_with_no_block() {
    use crate::restart::{rerun, started_again};
    use rustix::fs::{CWD, Mode, OFlags, fcntl_getfl, mkfifoat};
    use std::cell::RefCell;

    const START: &str = "KESTRIKE_WRITER_FIFO_START";
    let scratch = Scratch::new("read-fifo");
    let (file, model) = (scratch.0.join("t.itf.json"), scratch.0.join("m.qnt"));
    for fifo in [&file, &model] {
        mkfifoat(CWD, fifo, Mode::from_raw_mode(0o600)).expect("the FIFO is made");
    }
    let refused = || {
        let refusal = format!("{}: the entry is no regular file", file.display());
        assert_eq!(recorded(&file), Err(refusal));
        let refusal = format!("{}: the entry is no regular file", model.display());
        assert_eq!(
            super::write::read_model(&model, crate::fixtures::close),
            Err(refusal)
        );
    };
    if started_again(START).is_some() {
        refused();
        return;
    }
    let regular = scratch.0.join("r.itf.json");
    fs::write(&regular, "{}").expect("the regular trace is written");
    let flags = RefCell::new(Vec::new());
    let mut flagged = |file: fs::File| {
        flags.borrow_mut().push(fcntl_getfl(&file)?);
        crate::fixtures::close(file)
    };
    let trace = read_trace(&regular, &seeded("t", 0), Style::Record, &mut flagged);
    assert!(trace.is_ok(), "the regular trace is read: {trace:?}");
    let whole = super::write::read_model(&regular, flagged);
    assert_eq!(whole, Ok(b"{}".to_vec()));
    let flags = flags.into_inner();
    assert_eq!(flags.len(), 2, "each reader closes its one descriptor");
    for flag in flags {
        assert!(
            flag.contains(OFlags::NONBLOCK),
            "the open sets O_NONBLOCK: {flag:?}"
        );
    }
    let peers = [&file, &model].map(|fifo| {
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(fifo)
            .expect("the case holds the FIFO open")
    });
    refused();
    drop(peers);
    let launcher = Command::new(std::env::current_exe().expect("the test executable"));
    rerun(
        launcher,
        module_path!(),
        "a_fifo_at_a_trace_or_model_path_is_refused_with_no_block",
        START,
    );
}

/// A reader can open `/dev/null` and immediately reach EOF, just as with an empty regular file.
#[cfg(target_os = "linux")]
#[test]
fn a_device_at_a_trace_or_model_path_is_refused() {
    use std::os::unix::fs::FileTypeExt;

    let null = Path::new("/dev/null");
    let kind = fs::metadata(null)
        .expect("the null device has a status")
        .file_type();
    assert!(kind.is_char_device(), "{kind:?}");
    let refusal = format!("{}: the entry is no regular file", null.display());
    assert_eq!(recorded(null), Err(refusal.clone()));
    assert_eq!(
        super::write::read_model(null, crate::fixtures::close),
        Err(refusal)
    );
}

/// When a session leader has no controlling terminal, opening an unclaimed PTY slave without `O_NOCTTY` makes the slave its controlling terminal.
/// Opening `/dev/tty` succeeds when the caller has a controlling terminal and fails with `ENXIO` when it has none.
#[cfg(target_os = "linux")]
#[test]
fn a_terminal_at_a_trace_or_model_path_does_not_become_the_controlling_terminal() {
    use crate::restart::{rerun, started_again};
    use rustix::process::{getpgid, getppid, setpgid, setsid};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    const START: &str = "KESTRIKE_WRITER_TERMINAL_START";
    if started_again(START).is_none() {
        let launcher = Command::new(std::env::current_exe().expect("the test executable"));
        rerun(
            launcher,
            module_path!(),
            "a_terminal_at_a_trace_or_model_path_does_not_become_the_controlling_terminal",
            START,
        );
        return;
    }
    // Joining the parent's process group satisfies the `setsid` precondition: `setsid` fails with `EPERM` for a process-group leader.
    let parent = getppid().expect("the rerun case has a parent");
    let group = getpgid(Some(parent)).expect("the parent's group reads");
    setpgid(None, Some(group)).expect("the case joins its parent's group");
    setsid().expect("the case leads a new session");
    let controlling = || {
        fs::File::open("/dev/tty")
            .map(drop)
            .map_err(|error| error.raw_os_error())
    };
    let none = Err(Some(libc::ENXIO));
    assert_eq!(controlling(), none, "the new session has a terminal");
    let (mut controller, mut terminal) = (-1, -1);
    // SAFETY: `controller` and `terminal` each provide writable storage for one descriptor. `openpty` accepts null pointers for the three optional arguments.
    let opened = unsafe {
        libc::openpty(
            &raw mut controller,
            &raw mut terminal,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(opened, 0, "{}", std::io::Error::last_os_error());
    // The process keeps `controller` open until exit to prevent a PTY hangup after the session acquires the slave as its controlling terminal.
    // SAFETY: `openpty` returned 0, so `terminal` is an open descriptor that this call alone owns.
    let terminal = unsafe { OwnedFd::from_raw_fd(terminal) };
    let file = fs::read_link(format!("/proc/self/fd/{}", terminal.as_raw_fd()))
        .expect("the terminal's path reads");
    let refusal = format!("{}: the entry is no regular file", file.display());
    assert_eq!(
        super::write::read_model(&file, crate::fixtures::close),
        Err(refusal.clone())
    );
    assert_eq!(controlling(), none, "the model's open took the terminal");
    assert_eq!(recorded(&file), Err(refusal));
    assert_eq!(controlling(), none, "the trace's open took the terminal");
    let shared = crate::verify_receipts::open_nowait(&file, crate::verify_receipts::Link::Followed);
    drop(shared.expect("the terminal opens"));
    assert_eq!(controlling(), none, "the shared open took the terminal");
    let _taken = fs::File::open(&file).expect("the terminal opens");
    assert_eq!(
        controlling(),
        Ok(()),
        "an open without O_NOCTTY gives this session the terminal"
    );
}

#[test]
fn a_trace_or_model_past_the_bound_is_refused() {
    use super::write::{LIMIT, fits, read_model};
    use std::cell::RefCell;
    use std::io::Seek;

    let largest = usize::try_from(LIMIT + 1).expect("the sparse length fits a usize");
    fits(largest).expect("the soft RLIMIT_FSIZE admits a sparse file one byte past the bound");
    let scratch = Scratch::new("read-bound");
    let file = scratch.0.join("t.itf.json");
    let sparse = fs::File::create(&file).expect("the trace is made");
    sparse.set_len(LIMIT).expect("the trace takes its length");
    let parsed = format!("{}: expected a value at byte 0", file.display());
    assert_eq!(recorded(&file), Err(parsed));
    assert_eq!(
        read_model(&file, crate::fixtures::close).map(|bytes| bytes.len() as u64),
        Ok(LIMIT)
    );
    sparse
        .set_len(LIMIT + 1)
        .expect("the trace grows past the bound");
    drop(sparse);
    let offsets = RefCell::new(Vec::new());
    let mut placed = |mut opened: fs::File| {
        offsets.borrow_mut().push(opened.stream_position()?);
        crate::fixtures::close(opened)
    };
    let refusal = format!("{}: the file holds more than {LIMIT} bytes", file.display());
    let trace = read_trace(&file, &seeded("t", 0), Style::Record, &mut placed);
    assert_eq!(trace, Err(refusal.clone()));
    assert_eq!(
        read_model(&file, placed).map(|bytes| bytes.len()),
        Err(refusal)
    );
    assert_eq!(
        offsets.into_inner(),
        [0, 0],
        "each reader refuses the file before its first read"
    );
}

#[test]
fn the_writers_bound_is_the_judges_bound() {
    assert_eq!(super::write::LIMIT, crate::quint_check::FIXTURE_LIMIT);
}

#[test]
fn a_rewrite_past_the_readers_bound_is_refused_and_one_at_the_bound_is_published() {
    use super::write::LIMIT;

    const OPEN: &str = r##"{"#meta":{"format":"ITF"},"states":[{}],"pad":""##;
    let limit = usize::try_from(LIMIT).expect("the bound fits a usize");
    super::write::fits(limit + 1).expect("the soft RLIMIT_FSIZE admits a file past the bound");
    let scratch = Scratch::new("rewrite-bound");
    let quint = scratch.0.join("quint");
    script(
        &quint,
        "#!/bin/sh\nfor arg; do out=$arg; done\ncp ../../raw \"$out\"\n",
    );
    let padded = |length: usize| {
        let pad = "a".repeat(length - OPEN.len() - 2);
        fs::write(scratch.0.join("raw"), format!("{OPEN}{pad}\"}}"))
            .expect("the raw trace is written");
    };
    let rewritten = |name: &str| {
        let output = scratch.0.join(name);
        let outcome = generate(
            &tools::gate_fixtures::MODEL,
            &checkout(),
            quint.as_os_str(),
            &output,
            &[seeded("first", 0)],
            keep,
        );
        (outcome, output.join("first.itf.json"))
    };
    let held = |file: &Path| fs::metadata(file).expect("the trace has a status").len();
    padded(100);
    let (outcome, file) = rewritten("short");
    assert_eq!(outcome, Ok(()));
    let growth = usize::try_from(held(&file)).expect("the length fits a usize") - 100;
    assert!(growth > 1, "the record lengthens the trace: {growth}");
    padded(limit - growth);
    let (outcome, file) = rewritten("at");
    assert_eq!(outcome, Ok(()));
    assert_eq!(held(&file), LIMIT);
    assert!(recorded(&file).is_ok(), "the reader takes the trace");
    padded(limit - growth + 1);
    let (outcome, file) = rewritten("past");
    assert_eq!(
        outcome,
        Err(format!(
            "{}: the rewritten trace holds more than {LIMIT} bytes",
            file.display()
        ))
    );
    assert_eq!(held(&file), LIMIT - growth as u64 + 1, "Quint's bytes stay");
    let staged = scratch.0.join("past/first/first.itf.json.new");
    assert!(
        fs::symlink_metadata(&staged).is_err(),
        "the refusal precedes the new file"
    );
}

#[test]
fn a_link_at_a_trace_or_model_path_fails_the_open() {
    use std::os::unix::fs::OpenOptionsExt;

    let scratch = Scratch::new("read-link");
    let target = scratch.0.join("target.itf.json");
    fs::write(&target, "{}").expect("the target is written");
    let file = scratch.0.join("t.itf.json");
    std::os::unix::fs::symlink(&target, &file).expect("the link is made");
    let probe = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&file)
        .expect_err("this platform refuses a link at the last component under O_NOFOLLOW");
    let refusal = format!("{}: {probe}", file.display());
    assert_eq!(recorded(&file), Err(refusal.clone()));
    assert_eq!(
        super::write::read_model(&file, crate::fixtures::close),
        Err(refusal)
    );
    let missing = scratch.0.join("missing.itf.json");
    let absent = format!(
        "{}: {}",
        missing.display(),
        std::io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(recorded(&missing), Err(absent.clone()));
    assert_eq!(
        super::write::read_model(&missing, crate::fixtures::close),
        Err(absent)
    );
}

/// For `ENOENT`, `read_trace` prefixes the error with the file path for readable traces in `Format`, `Record`, `FormatRecord`, and `Recipe`.
/// It uses the trace name for `KEPT`, `RecipeWithTraceCount`, and unreadable `Record` traces; `RecipeWithTraceCount` also includes the path.
#[test]
fn an_absent_trace_is_refused_in_the_words_of_its_style() {
    let scratch = Scratch::new("read-words");
    let file = scratch.0.join("t.itf.json");
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    let read = |trace: &Trace, style| read_trace(&file, trace, style, &mut crate::fixtures::close);
    let by_file = format!("{}: {absent}", file.display());
    for style in [
        Style::Format,
        Style::Record,
        Style::FormatRecord,
        Style::Recipe,
    ] {
        assert_eq!(
            read(&seeded("t", 0), style),
            Err(by_file.clone()),
            "{style:?}"
        );
    }
    assert_eq!(
        read(&seeded("t", 0).unreadable(), Style::Record),
        Err(format!("t: the trace is unreadable: {absent}"))
    );
    assert_eq!(
        read(&seeded("t", 0), KEPT),
        Err(format!("t: Quint wrote no readable trace: {absent}"))
    );
    assert_eq!(
        read(&seeded("t", 0), Style::RecipeWithTraceCount),
        Err(format!(
            "t: Quint wrote no readable trace: {}: {absent}",
            file.display()
        ))
    );
}

#[test]
fn a_trace_whose_values_find_no_room_is_refused_by_its_path() {
    let scratch = Scratch::new("read-room");
    let file = scratch.0.join("t.itf.json");
    let items = vec!["0"; 4096].join(",");
    fs::write(&file, format!(r#"{{"states":[{items}]}}"#)).expect("the trace is written");
    let held = fs::metadata(&file).expect("the trace has a status").len();
    let limit = usize::try_from(held).expect("the length fits a usize") + 1;
    let read = |trace: &Trace, style| read_trace(&file, trace, style, &mut crate::fixtures::close);
    let refusal = format!(
        "{}: the parsed trace does not fit in memory",
        file.display()
    );
    for (trace, style) in [
        (seeded("t", 0), Style::Record),
        (seeded("t", 0).declared(0), Style::Format),
        (seeded("t", 0).unreadable(), Style::Record),
        (seeded("t", 0), KEPT),
        (seeded("t", 0), Style::RecipeWithTraceCount),
    ] {
        let refused = crate::heap::limited(limit, || read(&trace, style));
        assert_eq!(
            refused.map(|(_, mode)| mode),
            Err(refusal.clone()),
            "{style:?}"
        );
        let taken = read(&trace, style);
        assert!(taken.is_ok(), "{style:?}: {:?}", taken.err());
    }
}

#[test]
fn a_read_past_or_short_of_the_given_size_is_refused() {
    use super::write::sized;

    assert_eq!(sized(&b"abc"[..], 3).expect("three bytes read"), b"abc");
    assert_eq!(sized(&b""[..], 0).expect("no byte read"), b"");
    let grew = sized(&b"abcd"[..], 3).expect_err("a fourth byte grew the file");
    assert_eq!(grew.kind(), std::io::ErrorKind::FileTooLarge);
    assert_eq!(grew.to_string(), "the file grew while it was read");
    let shrank = sized(&b"ab"[..], 3).expect_err("a third byte is missing");
    assert_eq!(shrank.kind(), std::io::ErrorKind::UnexpectedEof);
    assert_eq!(shrank.to_string(), "the file shrank while it was read");
    let mut stream = &b"abcdefgh"[..];
    sized(&mut stream, 3).expect_err("a fourth byte grew the file");
    assert_eq!(stream, b"efgh", "the read takes one byte past the size");
    let unreserved = sized(&b""[..], u64::MAX).expect_err("no room is reserved");
    assert_eq!(unreserved.kind(), std::io::ErrorKind::OutOfMemory);
    struct Failing;
    impl std::io::Read for Failing {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the device failed"))
        }
    }
    let failed = sized(Failing, 3).expect_err("the read fails");
    assert_eq!(failed.kind(), std::io::ErrorKind::Other);
    assert_eq!(failed.to_string(), "the device failed");
    struct Probed(&'static [u8]);
    impl std::io::Read for Probed {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(std::io::Error::other("the probe failed"));
            }
            self.0.read(buffer)
        }
    }
    let probed = sized(Probed(b"abc"), 3).expect_err("the read behind a whole prefix fails");
    assert_eq!(probed.kind(), std::io::ErrorKind::Other);
    assert_eq!(probed.to_string(), "the probe failed");
}

/// `/proc/self/stat` yields more bytes than its reported size of 0; `/sys/devices/system/cpu/online` yields fewer bytes than its reported size. These mismatches exercise the growth and shrinkage checks in `sized`.
#[cfg(target_os = "linux")]
#[test]
fn a_kernel_file_whose_read_differs_from_its_size_is_refused() {
    use super::write::read_model;

    let stat = Path::new("/proc/self/stat");
    let grew = format!("{}: the file grew while it was read", stat.display());
    assert_eq!(read_model(stat, crate::fixtures::close), Err(grew.clone()));
    assert_eq!(recorded(stat), Err(grew));
    let online = Path::new("/sys/devices/system/cpu/online");
    let reported = fs::metadata(online).map(|status| status.len());
    let held = fs::read(online).map(|bytes| bytes.len() as u64);
    assert!(
        matches!((&reported, &held), (Ok(reported), Ok(held)) if reported > held),
        "this host's sysfs reports {reported:?} bytes for {} and holds {held:?}",
        online.display()
    );
    assert_eq!(
        read_model(online, crate::fixtures::close),
        Err(format!(
            "{}: the file shrank while it was read",
            online.display()
        ))
    );
    let mem = Path::new("/proc/self/mem");
    assert_eq!(
        read_model(mem, crate::fixtures::close),
        Err(format!(
            "{}: {}",
            mem.display(),
            std::io::Error::from_raw_os_error(libc::EIO)
        ))
    );
}

/// `/proc/self/mem` fails its first read with `EIO`, and `/proc/self/stat` reports a size of 0 but yields bytes, triggering the growth check.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_read_is_reported_ahead_of_a_failed_close() {
    use super::write::read_model;
    use std::cell::Cell;

    let closes = Cell::new(0_usize);
    let mut failing = |file: fs::File| {
        closes.set(closes.get() + 1);
        crate::fixtures::close(file)?;
        Err(std::io::Error::other("the close failed"))
    };
    let mem = Path::new("/proc/self/mem");
    let eio = std::io::Error::from_raw_os_error(libc::EIO);
    let read = read_model(mem, failing);
    assert_eq!(read, Err(format!("{}: {eio}", mem.display())));
    let trace = read_trace(mem, &seeded("t", 0), Style::Record, &mut failing);
    assert_eq!(trace, Err(format!("{}: {eio}", mem.display())));
    let stat = Path::new("/proc/self/stat");
    let grew = format!("{}: the file grew while it was read", stat.display());
    assert_eq!(read_model(stat, failing), Err(grew));
    assert_eq!(closes.get(), 3, "each opened file is closed once");
    let scratch = Scratch::new("read-close");
    let opened = fs::File::open(&scratch.0).expect("the directory opens");
    let drained = crate::fixtures::drained(opened, failing);
    let eisdir = drained.expect_err("a directory fails its read");
    assert_eq!(eisdir.raw_os_error(), Some(libc::EISDIR), "{eisdir}");
    let regular = scratch.0.join("r");
    fs::write(&regular, "abc").expect("the file is written");
    let opened = fs::File::open(&regular).expect("the file opens");
    let closed = crate::fixtures::drained(opened, failing);
    let closed = closed.expect_err("the close fails after a whole read");
    assert_eq!(closed.to_string(), "the close failed");
    assert_eq!(closes.get(), 5, "`drained` closes each file once");
}
