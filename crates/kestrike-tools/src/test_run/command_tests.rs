use super::float;
use crate::text::Text;

/// Each row is a text and the value Python 3.9's `float` gave it, `None` where it raised `ValueError`.
#[test]
fn the_watchdog_reads_the_texts_python_s_float_reads() {
    let rows: [(&str, Option<f64>); 30] = [
        ("1500", Some(1500.0)),
        ("  2.5\t", Some(2.5)),
        (" 1_0.5 ", Some(10.5)),
        ("1__0", None),
        ("_1", None),
        ("1_", None),
        ("1e3", Some(1000.0)),
        ("1E-3", Some(0.001)),
        ("inf", Some(f64::INFINITY)),
        ("-Infinity", Some(f64::NEG_INFINITY)),
        ("\u{661}\u{662}", Some(12.0)),
        ("\u{a0}1\u{2003}", Some(1.0)),
        ("1.", Some(1.0)),
        (".5", Some(0.5)),
        (".", None),
        ("e5", None),
        ("1e", None),
        ("0x10", None),
        ("1\u{1c}", None),
        ("\u{1c}1", None),
        ("1_e3", None),
        ("1e_3", None),
        ("1e1_0", Some(1e10)),
        ("\u{660}.\u{665}", Some(0.5)),
        ("infinity", Some(f64::INFINITY)),
        ("infinit", None),
        ("1e500", Some(f64::INFINITY)),
        ("-0", Some(-0.0)),
        ("\u{1d7ce}", Some(0.0)),
        ("", None),
    ];
    for (text, wanted) in rows {
        let read = float(&Text::from(text));
        assert_eq!(read.map(f64::to_bits), wanted.map(f64::to_bits), "{text:?}");
    }
    for nan in ["nan", "+NaN"] {
        assert!(float(&Text::from(nan)).is_some_and(f64::is_nan), "{nan}");
    }
}

/// A signal recorded ahead of the ending turns a step's refusal into the interruption, and leaves a
/// fault, as a group that cannot be stopped, at code 2 with its own words.
#[test]
fn a_recorded_signal_keeps_a_fault_and_interrupts_a_refusal() {
    let environ = crate::environ::Environ::new();
    let interrupt = crate::process::Interrupt::new();
    interrupt.record(libc::SIGTERM);
    let quiet = || Ok(());
    let fallback = || Text::from("local-1-2");
    let host = || Err(Text::from("no host"));
    let process = super::Process {
        environ: &environ,
        interrupt: &interrupt,
        quiet: &quiet,
        fallback: &fallback,
        host: &host,
        below: &|| None,
    };
    let unstopped = super::Stop::Fault(Text::from(
        "supervise: the group of 7 cannot be stopped: EPERM",
    ));
    let unstarted = super::Stop::Fault(Text::from("metadata: cargo cannot start: No such file"));
    assert!(super::unstopped(&Err(unstopped)));
    assert!(!super::unstopped(&Err(unstarted)));
    let fault = Text::from("rejected input: supervise: the group of 7 cannot be stopped");
    for (fault_ending, exit, line) in [
        (true, 2, fault.to_string()),
        (
            false,
            5,
            "interruption: interrupted by signal 15".to_owned(),
        ),
    ] {
        let request = super::Request {
            test: Text::from("t"),
            package: Text::from("p"),
            cargo: "cargo".into(),
            artifacts: std::path::PathBuf::from("/nonexistent"),
            run_id: None,
            lane: "local".to_owned(),
        };
        let reproduction = super::Reproduction {
            target: Text::from("lib"),
            attempts: 1u64.into(),
            watchdog: 30.0,
            release: false,
        };
        let mut run = super::Run::reproducing(request, reproduction, &interrupt, &environ);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = super::ending(
            &mut run,
            &process,
            (super::REJECTED, fault_ending),
            &fault,
            &mut out,
            &mut err,
        );
        assert_eq!(
            (code, String::from_utf8_lossy(&out).into_owned()),
            (exit, format!("{line}\n")),
            "fault {fault_ending}"
        );
    }
}

/// A [`Write`](std::io::Write) whose `write` fails with `EPIPE`, or returns `Ok(0)` where `short`
/// holds; `write_all` turns `Ok(0)` into a `WriteZero` error.
struct Refusing {
    short: bool,
}

impl std::io::Write for Refusing {
    fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
        if self.short {
            Ok(0)
        } else {
            Err(std::io::Error::from_raw_os_error(libc::EPIPE))
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn words(args: &[&str]) -> Vec<std::ffi::OsString> {
    args.iter().map(std::ffi::OsString::from).collect()
}

/// A [`Write`](std::io::Write) that takes every byte and whose `flush` fails with `EPIPE`, and
/// counts its flushes in `flushes`.
struct Unflushed {
    flushes: usize,
}

impl std::io::Write for Unflushed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.flushes += 1;
        Err(std::io::Error::from_raw_os_error(libc::EPIPE))
    }
}

/// `queried` runs [`super::reproduce`] over `args` with the `uname` `Linux h`, the CPU `c` and the
/// `PATH` `/nonexistent`, writing standard output to `out`, and returns the exit and standard error.
fn queried(args: &[std::ffi::OsString], out: &mut dyn std::io::Write) -> (u8, Vec<u8>) {
    let environ: crate::environ::Environ = vec![("PATH".into(), "/nonexistent".into())];
    let interrupt = crate::process::Interrupt::new();
    let quiet = || Ok(());
    let fallback = || Text::from("local-1-2");
    let host = || {
        Ok(super::Host {
            uname: Text::from("Linux h"),
            cpu: Text::from("c"),
        })
    };
    let process = super::Process {
        environ: &environ,
        interrupt: &interrupt,
        quiet: &quiet,
        fallback: &fallback,
        host: &host,
        below: &|| None,
    };
    let mut err = Vec::new();
    let code = super::reproduce(args, &process, out, &mut err);
    (code, err)
}

#[test]
fn the_registry_key_query_prints_the_key_and_the_reported_exits_and_makes_no_directory() {
    let scratch = crate::paths::tests::Scratch::new("test-run-registry-key");
    let artifacts = scratch.0.join("artifacts");
    let artifacts = artifacts.to_str().expect("the scratch path is UTF-8");
    let reported = r#""reported":{"0":"not reproduced","1":"reproduced","6":"watchdog expiry"}"#;
    let rows = [
        (
            words(&[
                "--registry-key",
                "--package",
                "kestrike-tools-core",
                "--target",
                "lib",
                "--test",
                "src/a.rs - b (line 3)",
                "--attempts",
                "0",
                "--watchdog",
                "nan",
                "--artifacts",
                artifacts,
            ]),
            format!(
                r#"{{"target":"kestrike_tools_core","id":"src/a.rs - b (line 3)",{reported}}}"#
            ),
        ),
        (
            words(&[
                "--package",
                "kestrike",
                "--target",
                "store_history",
                "--test",
                "a::b",
                "--attempts",
                "1",
                "--registry-key",
                "--artifacts",
                artifacts,
                "--run-id",
                "q",
                "--cargo",
                "/nonexistent/cargo",
            ]),
            format!(r#"{{"target":"store_history","id":"a::b",{reported}}}"#),
        ),
        (
            words(&[
                "--registry-key",
                "--package",
                "kestrike",
                "--bin",
                "kestrike-bind",
                "--test",
                "a::b",
                "--attempts",
                "1",
                "--artifacts",
                artifacts,
            ]),
            format!(r#"{{"target":"kestrike_bind","id":"a::b",{reported}}}"#),
        ),
    ];
    for (args, wanted) in &rows {
        let mut out = Vec::new();
        let (code, err) = queried(args, &mut out);
        assert_eq!(
            (code, String::from_utf8_lossy(&out).into_owned(), err),
            (0, format!("{wanted}\n"), Vec::new()),
            "{args:?}"
        );
        assert!(!std::path::Path::new(artifacts).exists(), "{args:?}");
    }
    let mut control = rows[1].0.clone();
    control.retain(|word| word != "--registry-key");
    let mut out = Vec::new();
    let (code, _) = queried(&control, &mut out);
    assert_eq!(code, 2, "{}", String::from_utf8_lossy(&out));
    assert!(
        std::path::Path::new(artifacts).join("q-1-local").is_dir(),
        "the run makes its directory"
    );
}

/// Under `--registry-key` the reader refuses a missing option, an unknown argument and a value that
/// `int` or `float` refuses, each with the usage and `reproduce-test: error: ` on standard error
/// and exit 2, and reads a prefix of both `--release` and `--registry-key` as ambiguous.
#[test]
fn the_registry_key_query_refuses_what_the_run_s_reader_refuses() {
    let base = [
        "--registry-key",
        "--package",
        "p",
        "--target",
        "lib",
        "--test",
        "t",
    ];
    let rows: [(&[&str], &str); 7] = [
        (&[], "the following arguments are required: --attempts"),
        (
            &["--attempts", "1", "--bin", "b"],
            "argument --bin: not allowed with argument --target",
        ),
        (&["--attempts", "1", "x"], "unrecognized arguments: x"),
        (
            &["--attempts", "x"],
            "argument --attempts: invalid int value: 'x'",
        ),
        (
            &["--attempts", "1", "--watchdog", "1_"],
            "argument --watchdog: invalid float value: '1_'",
        ),
        (
            &["--attempts", "1", "--re"],
            "ambiguous option: --re could match --release, --registry-key",
        ),
        (
            &["--attempts", "1", "--w", "2"],
            "ambiguous option: --w could match --watchdog, --workspace",
        ),
    ];
    for (extra, message) in rows {
        let args = words(&[&base[..], extra].concat());
        let mut out = Vec::new();
        let (code, err) = queried(&args, &mut out);
        let err = String::from_utf8_lossy(&err).into_owned();
        assert_eq!((code, out), (2, Vec::new()), "{extra:?}");
        assert!(err.starts_with("usage: reproduce-test [-h] "), "{err}");
        assert!(err.contains("[--release] [--registry-key]\n"), "{err}");
        assert!(
            err.ends_with(&format!("\nreproduce-test: error: {message}\n")),
            "{err}"
        );
    }
    let neither = [base[0], "--package", "p", "--test", "t", "--attempts", "1"];
    let mut out = Vec::new();
    let (code, err) = queried(&words(&neither), &mut out);
    let err = String::from_utf8_lossy(&err).into_owned();
    assert_eq!((code, out), (2, Vec::new()), "{err}");
    let message = "one of the arguments --target --bin is required";
    assert!(
        err.ends_with(&format!("\nreproduce-test: error: {message}\n")),
        "{err}"
    );
}

#[test]
fn the_registry_key_query_takes_the_forms_the_run_s_reader_takes() {
    let reported = r#""reported":{"0":"not reproduced","1":"reproduced","6":"watchdog expiry"}"#;
    let rows: [&[&str]; 3] = [
        &[
            "--regi", "--pack", "a-b", "--targ", "lib", "--te", "t", "--att", "1",
        ],
        &[
            "--registry-key",
            "--package",
            "x",
            "--package",
            "a-b",
            "--target",
            "lib",
            "--test",
            "t",
            "--attempts",
            "1",
        ],
        &[
            "--registry-key",
            "--package=a-b",
            "--target=lib",
            "--test=t",
            "--attempts=1",
        ],
    ];
    for args in rows {
        let mut out = Vec::new();
        let (code, err) = queried(&words(args), &mut out);
        let wanted = format!("{{\"target\":\"a_b\",\"id\":\"t\",{reported}}}\n");
        assert_eq!(
            (code, String::from_utf8_lossy(&out).into_owned(), err),
            (0, wanted, Vec::new()),
            "{args:?}"
        );
    }
    let mut out = Vec::new();
    let (code, err) = queried(
        &words(&["--registry-key", "--package", "p", "-h"]),
        &mut out,
    );
    let help = String::from_utf8_lossy(&out).into_owned();
    assert_eq!((code, err), (0, Vec::new()));
    assert!(help.starts_with("usage: reproduce-test [-h] "), "{help}");
    assert!(help.contains("[--release] [--registry-key]\n"), "{help}");
    assert!(
        help.contains("\n  --registry-key        print the test registry's key"),
        "{help}"
    );
    assert!(help.contains(include_str!("help.md")), "{help}");
}

#[test]
fn a_registry_key_that_cannot_be_written_exits_120() {
    let args = words(&[
        "--registry-key",
        "--package",
        "p",
        "--target",
        "lib",
        "--test",
        "t",
        "--attempts",
        "1",
    ]);
    for short in [false, true] {
        let (code, err) = queried(&args, &mut Refusing { short });
        assert_eq!(
            (code, err),
            (super::STREAM_FAILED as u8, Vec::new()),
            "short {short}"
        );
    }
    let mut unflushed = Unflushed { flushes: 0 };
    let (code, err) = queried(&args, &mut unflushed);
    assert_eq!(
        (code, err, unflushed.flushes),
        (super::STREAM_FAILED as u8, Vec::new(), 1),
        "a failed flush"
    );
}
