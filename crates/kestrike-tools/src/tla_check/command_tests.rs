use std::sync::LazyLock;

use super::*;
use crate::paths::tests::Scratch;
use crate::tla_check::recorded_support::{member, object_of, rows, text_of};
use crate::tla_check::run::tests::{directory, java, printed_line};

const DOCUMENT: &str = include_str!("command_recorded.json");

fn fixed_now() -> SystemTime {
    UNIX_EPOCH + Duration::new(1_796_648_645, 120_000)
}

fn available() -> Vec<Case> {
    [("first", "pr"), ("later", "scheduled"), ("last", "pr")]
        .into_iter()
        .map(|(name, tier)| {
            let mut case = Case::new(name, "Small.cfg", "Small", "Small.tla", &[]);
            case.tier = tier.to_owned();
            case
        })
        .collect()
}

fn hex(text: &str) -> Vec<u8> {
    let (pairs, remainder) = text.as_bytes().as_chunks::<2>();
    assert!(remainder.is_empty());
    pairs
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

struct Invocation {
    args: Vec<OsString>,
    env: Environ,
    output: PathBuf,
}

fn placed(top: &Path, arguments: &[Value]) -> Invocation {
    let [
        Value::Array(values),
        script,
        files,
        jar,
        Value::Bool(occupied),
    ] = arguments
    else {
        panic!("a command row supplies five arguments");
    };
    let source = top.join("tla");
    directory(&source);
    for (name, value) in object_of(files).iter() {
        new_file(
            &source.join(name.to_str().unwrap()),
            text_of(value).as_bytes(),
        )
        .unwrap();
    }
    let env = java(top, text_of(script));
    let jar_path = top.join("tlc.jar");
    if let Value::String(bytes) = jar {
        new_file(&jar_path, &hex(bytes.to_str().unwrap())).unwrap();
    }
    let output = top.join("output");
    if *occupied {
        directory(&output);
    }
    let mut args = vec![
        "--jar".into(),
        jar_path.into_os_string(),
        "--output".into(),
        output.clone().into_os_string(),
    ];
    args.extend(values.iter().map(|value| OsString::from(text_of(value))));
    Invocation { args, env, output }
}

fn expected_exit_and_stderr(expected: &Object) -> (Value, String) {
    let status = member(expected, "exit").clone();
    let stderr = text_of(member(expected, "stderr"));
    let Some(kind) = expected.get("diagnostic").map(text_of) else {
        return (status, stderr.to_owned());
    };
    match kind {
        "empty-help" => (
            Value::Integer(2_u64.into()),
            format!(
                "{USAGE}\ntla-check: error: argument -h/--help: ignored explicit argument ''\n"
            ),
        ),
        "attached-dashes" => (
            Value::Integer(2_u64.into()),
            format!(
                "{USAGE}\ntla-check: error: provide --jar or TLA_TOOLS_JAR pointing to tla2tools.jar\n"
            ),
        ),
        "output" => (
            status,
            "tla-check: <top>/output: File exists (os error 17)\n".to_owned(),
        ),
        "jar" => (status, "tla-check: File is not a zip file\n".to_owned()),
        "java" => (
            status,
            "tla-check: java -version failed with exit 7\n".to_owned(),
        ),
        "case" => (status, stderr.replacen("RuntimeError:", "tla-check:", 1)),
        _ => panic!("unknown diagnostic {kind}"),
    }
}

#[test]
fn command_replays_each_recorded_result_file_and_exit() {
    static SECONDS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"(?m)^(\s*"seconds": )\d+\.\d+,$"#).unwrap());
    let recorded = rows("command_recorded.json", DOCUMENT);
    assert!(!recorded.is_empty());
    for row in recorded {
        assert_eq!(row.function, "command");
        let scratch = Scratch::new("tlc-command");
        let Invocation { args, env, output } = placed(&scratch.0, &row.arguments);
        let facts = Facts {
            available: &available(),
            environ: &env,
            now: fixed_now,
            jar_bound: JAR_BOUND,
            version_limit: VERSION_LIMIT,
            interrupt: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = command(&scratch.0, &args, &facts, &mut out, &mut err);
        let normalize = |text: &str| text.replace(scratch.0.to_str().unwrap(), "<top>");
        let expected = row.result.unwrap();
        let expected = object_of(&expected);
        let (status, stderr) = expected_exit_and_stderr(expected);
        assert_eq!(
            Value::Integer(u64::from(exit).into()),
            status,
            "{args:?}: {err:?}"
        );
        assert_eq!(
            normalize(std::str::from_utf8(&err).unwrap()),
            stderr,
            "{args:?}"
        );
        let printed = String::from_utf8(out).unwrap();
        let printed = printed.lines().map(printed_line).collect::<String>();
        assert_eq!(
            string(normalize(&printed)),
            *member(expected, "stdout"),
            "{args:?}"
        );
        let entries = if output.is_dir() {
            let mut files = fs::read_dir(&output)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect::<Vec<_>>();
            files.sort();
            strings(files)
        } else {
            Value::Null
        };
        assert_eq!(entries, *member(expected, "entries"), "{args:?}");
        let retained = match fs::read_to_string(output.join("results.json")) {
            Ok(result) => string(normalize(&SECONDS.replace_all(&result, "${1}0.0,"))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(error) => panic!("the result could not be read: {error}"),
        };
        assert_eq!(retained, *member(expected, "results"), "{args:?}");
    }
}

#[derive(Default)]
struct OneLine(Vec<u8>);

impl Write for OneLine {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.0.ends_with(b"\n") {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let size = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(buffer.len(), |at| at + 1);
        self.0.extend_from_slice(&buffer[..size]);
        Ok(size)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_broken_progress_stream_still_leaves_the_result_file() {
    let records = rows("command_recorded.json", DOCUMENT);
    let arguments = &records.first().unwrap().arguments;
    for broken in [true, false] {
        let scratch = Scratch::new("tlc-progress");
        let Invocation { args, env, output } = placed(&scratch.0, arguments);
        let facts = Facts {
            available: &available(),
            environ: &env,
            now: fixed_now,
            jar_bound: JAR_BOUND,
            version_limit: VERSION_LIMIT,
            interrupt: None,
        };
        let mut pipe = OneLine::default();
        let mut success = Vec::new();
        let out: &mut dyn Write = if broken { &mut pipe } else { &mut success };
        let mut err = Vec::new();
        assert_eq!(
            command(&scratch.0, &args, &facts, out, &mut err),
            if broken { 120 } else { 0 }
        );
        assert!(err.is_empty());
        let kept = fs::read_to_string(output.join("results.json")).unwrap();
        let parsed = json::parse_unique(&kept).unwrap();
        let Value::Array(results) = member(object_of(&parsed), "results") else {
            panic!("results is no array");
        };
        assert_eq!(results.len(), if broken { 0 } else { 3 });
    }
}

#[test]
fn timestamp_formats_whole_seconds_and_leading_fractional_zeroes() {
    assert_eq!(timestamp(UNIX_EPOCH).unwrap(), "1970-01-01T00:00:00+00:00");
    assert_eq!(
        timestamp(fixed_now()).unwrap(),
        "2026-12-07T13:04:05.000120+00:00"
    );
    assert_eq!(
        timestamp(UNIX_EPOCH + Duration::from_secs(951_782_400)).unwrap(),
        "2000-02-29T00:00:00+00:00"
    );
    assert!(timestamp(UNIX_EPOCH + Duration::from_secs(253_402_300_800)).is_err());
}

#[test]
fn jar_and_version_limits_stop_before_the_result_record() {
    let records = rows("command_recorded.json", DOCUMENT);
    for fault in ["jar", "version"] {
        let scratch = Scratch::new("tlc-start-limit");
        let mut arguments = records.first().unwrap().arguments.clone();
        if fault == "version" {
            arguments[1] = string("#!/bin/sh\nexec /usr/bin/sleep 5\n");
        }
        let Invocation { args, env, output } = placed(&scratch.0, &arguments);
        let facts = Facts {
            available: &available(),
            environ: &env,
            now: fixed_now,
            jar_bound: if fault == "jar" { 4 } else { JAR_BOUND },
            version_limit: if fault == "version" {
                Duration::from_millis(500)
            } else {
                VERSION_LIMIT
            },
            interrupt: None,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(command(&scratch.0, &args, &facts, &mut out, &mut err), 1);
        assert_eq!(
            out,
            format!("Evidence: {}\n", output.display()).into_bytes()
        );
        assert_eq!(
            err,
            if fault == "jar" {
                b"tla-check: the jar is larger than 4 bytes\n".as_slice()
            } else {
                b"tla-check: java -version did not end within 0.5 seconds\n"
            }
        );
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0);
    }
}

#[test]
fn a_case_failure_precedes_the_failure_to_write_its_results() {
    let scratch = Scratch::new("tlc-two-failures");
    let records = rows("command_recorded.json", DOCUMENT);
    let mut arguments = records.first().unwrap().arguments.clone();
    arguments[1] = string(
        "#!/bin/sh\ncase $1 in -version) printf '%s\\n' 'Java'; exit 0;; esac\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small';; tlc2.TLC) printf '%s' occupied > ../results.json; exit 4;; *) exit 98;; esac\n",
    );
    let Invocation { args, env, output } = placed(&scratch.0, &arguments);
    let facts = Facts {
        available: &available(),
        environ: &env,
        now: fixed_now,
        jar_bound: JAR_BOUND,
        version_limit: VERSION_LIMIT,
        interrupt: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(command(&scratch.0, &args, &facts, &mut out, &mut err), 1);
    let path = output.join("first/tlc.log");
    assert_eq!(err, format!("tla-check: first: unexpected TLC outcome or exit 4; see {}\ntla-check: {}: File exists (os error 17)\n", path.display(), output.join("results.json").display()).into_bytes());
    assert_eq!(fs::read(output.join("results.json")).unwrap(), b"occupied");
}

#[test]
fn an_interrupt_reaps_java_without_publishing_results() {
    use crate::process_support::{Pinned, Stat};
    use std::process::Stdio;
    use std::time::Instant;

    const ROLE: &str = "KESTRIKE_TLC_INTERRUPT_TEST_DIR";
    const TEST: &str =
        "tla_check::command::tests::an_interrupt_reaps_java_without_publishing_results";
    if let Some(path) = std::env::var_os(ROLE) {
        let root = PathBuf::from(path);
        let args = [
            "--jar".into(),
            root.join("tlc.jar").into_os_string(),
            "--output".into(),
            root.join("output").into_os_string(),
            "--case".into(),
            "put".into(),
        ];
        std::process::exit(i32::from(run(
            &super::super::recorded_support::top(),
            &args,
        )));
    }

    let records = rows("command_recorded.json", DOCUMENT);
    for stop in [false, true] {
        let scratch = Scratch::new("tlc-interrupt");
        let mut arguments = records.first().unwrap().arguments.clone();
        arguments[1] = string(
            "#!/bin/sh\ncase $1 in -version) printf '%s\\n' Java; exit 0;; esac\ncase $5 in tla2sany.SANY) printf 'Semantic processing of module %s\\n' \"${6%.tla}\";; tlc2.TLC) printf '%s\\n' \"$$\" > java.pid; exec /usr/bin/sleep 4;; *) exit 98;; esac\n",
        );
        let Invocation {
            mut env, output, ..
        } = placed(&scratch.0, &arguments);
        env.push((ROLE.into(), scratch.0.clone().into_os_string()));
        let exe = std::env::current_exe().unwrap();
        let mut role = process::spawned(exe.as_os_str(), &env, &mut |command| {
            command
                .args(["--exact", TEST])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            Ok(())
        })
        .unwrap();
        let pinned = Pinned::child(&role);
        let parent = libc::pid_t::try_from(role.id()).unwrap();
        let stamp = output.join("put/java.pid");
        let began = Instant::now();
        let java = loop {
            if let Ok(raw) = fs::read_to_string(&stamp)
                && let Ok(pid) = raw.trim().parse()
                && let Some(process) = Stat::read(pid).unwrap()
                && process.parent == parent
            {
                break process;
            }
            assert!(
                began.elapsed() < Duration::from_secs(3),
                "the role did not start TLC"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        if stop {
            assert!(pinned.signal(libc::SIGINT).unwrap());
        }
        let status = process::exited_within(&mut role, Duration::from_secs(10), None)
            .unwrap()
            .unwrap();
        assert_eq!(status.code(), Some(if stop { 130 } else { 1 }));
        pinned.released();
        assert!(
            Stat::read(java.pid)
                .unwrap()
                .is_none_or(|found| found.start != java.start)
        );
        match fs::read(output.join("results.json")) {
            Ok(bytes) => assert!(!stop && bytes.ends_with(b"\n")),
            Err(error) => assert!(stop && error.kind() == io::ErrorKind::NotFound, "{error}"),
        }
    }
}

#[test]
fn the_environment_supplies_the_jar_and_the_parent_of_the_evidence() {
    let records = rows("command_recorded.json", DOCUMENT);
    let scratch = Scratch::new("tlc-defaults");
    let Invocation { mut env, .. } = placed(&scratch.0, &records.first().unwrap().arguments);
    let parent = scratch.0.join("temp");
    directory(&parent);
    env.push((
        "TLA_TOOLS_JAR".into(),
        scratch.0.join("tlc.jar").into_os_string(),
    ));
    env.push(("TMPDIR".into(), parent.clone().into_os_string()));
    let facts = Facts {
        available: &available(),
        environ: &env,
        now: fixed_now,
        jar_bound: JAR_BOUND,
        version_limit: VERSION_LIMIT,
        interrupt: None,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(
        command(
            &scratch.0,
            &["--tier=scheduled".into()],
            &facts,
            &mut out,
            &mut err
        ),
        0
    );
    assert!(err.is_empty());
    let printed = String::from_utf8(out).unwrap();
    let evidence = Path::new(
        printed
            .lines()
            .next()
            .unwrap()
            .strip_prefix("Evidence: ")
            .unwrap(),
    );
    assert_eq!(evidence.parent(), Some(parent.as_path()));
    let name = evidence
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("kestrike-tlc-")
        .unwrap();
    assert_eq!(name.len(), 8);
    assert!(evidence.join("later/tlc.log").is_file());
    assert!(evidence.join("first/tlc.log").is_file());
    assert!(printed.ends_with("All 3 expected outcomes verified.\n"));
}
