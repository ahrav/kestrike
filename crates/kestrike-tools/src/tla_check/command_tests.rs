use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::paths::tests::{Scratch, names_in};
use crate::tla_check::recorded_support::{hex, member, object_of, rows, text_of};
use crate::tla_check::run::tests::{
    directory, end_holder, failing_close, hold_clock, java, java_pid, plant_sources, printed_line,
    reaped, unshifted,
};
use crate::tla_check::run::{Observed, new_file};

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
    plant_sources(&source, object_of(files));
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
    let seconds = regex::Regex::new(r#"(?m)^(\s*"seconds": )\d+\.\d{1,2},$"#).unwrap();
    let recorded = rows("command_recorded.json", DOCUMENT);
    assert!(!recorded.is_empty());
    for row in recorded {
        assert_eq!(row.function, "command");
        let scratch = Scratch::new("tlc-command");
        let Invocation { args, env, output } = placed(&scratch.0, &row.arguments);
        let cases = available();
        let facts = made_facts(&cases, &env);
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
        let printed = printed
            .split_inclusive('\n')
            .map(printed_line)
            .collect::<String>();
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
            Ok(result) => {
                json::parse_unique(&result).expect("the result parses before seconds are masked");
                string(normalize(&seconds.replace_all(&result, "${1}0.0,")))
            }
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
        let cases = available();
        let facts = made_facts(&cases, &env);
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
    assert_eq!(
        timestamp(UNIX_EPOCH - Duration::from_millis(500)).unwrap(),
        "1969-12-31T23:59:59.500000+00:00"
    );
    assert_eq!(
        timestamp(UNIX_EPOCH - Duration::from_nanos(1)).unwrap(),
        "1969-12-31T23:59:59.999999+00:00"
    );
    assert_eq!(
        timestamp(UNIX_EPOCH - Duration::from_secs(62_135_596_800)).unwrap(),
        "0001-01-01T00:00:00+00:00"
    );
    assert_eq!(
        timestamp(UNIX_EPOCH + Duration::from_secs(253_402_300_799)).unwrap(),
        "9999-12-31T23:59:59+00:00"
    );
    assert!(timestamp(UNIX_EPOCH + Duration::from_secs(253_402_300_800)).is_err());
    assert!(timestamp(UNIX_EPOCH - Duration::from_secs(62_135_596_801)).is_err());
}

#[test]
fn an_invalid_version_line_preserves_the_nonzero_java_exit() {
    for (exit, expected) in [
        (
            0,
            "java -version output is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0",
        ),
        (7, "java -version failed with exit 7"),
    ] {
        let scratch = Scratch::new("tlc-version-exit");
        let env = java(
            &scratch.0,
            &format!("#!/bin/sh\nprintf '\\377' >&2\nexit {exit}\n"),
        );
        let facts = made_facts(&[], &env);
        assert_eq!(runtime(&facts).unwrap_err().to_string(), expected);
    }
}

#[test]
fn jar_and_version_limits_stop_before_the_result_record() {
    let records = rows("command_recorded.json", DOCUMENT);
    for fault in ["jar", "version", "held version output"] {
        let scratch = Scratch::new("tlc-start-limit");
        let mut arguments = records.first().unwrap().arguments.clone();
        if fault == "version" {
            arguments[1] = string("#!/bin/sh\nexec /usr/bin/sleep 5\n");
        }
        let held = fault == "held version output";
        if held {
            arguments[1] = string(
                "#!/bin/sh\nset -C; printf '%s\\n' \"$$\" > \"$KESTRIKE_TLC_STAMPS/java.pid\"\n/usr/bin/sleep 10 &\nprintf '%s\\n' \"$!\" > \"$KESTRIKE_TLC_STAMPS/holder.pid\"\nexit 0\n",
            );
        }
        let Invocation {
            args,
            mut env,
            output,
        } = placed(&scratch.0, &arguments);
        if held {
            env.push((
                "KESTRIKE_TLC_STAMPS".into(),
                scratch.0.clone().into_os_string(),
            ));
        }
        let hold = held.then(|| hold_clock(reaped(scratch.0.join("java.pid")), unshifted));
        let cases = available();
        let facts = Facts {
            jar_bound: if fault == "jar" { 4 } else { JAR_BOUND },
            version_limit: if fault == "jar" {
                VERSION_LIMIT
            } else {
                Duration::from_millis(500)
            },
            ..made_facts(&cases, &env)
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let start = std::time::Instant::now();
        let code = command(&scratch.0, &args, &facts, &mut out, &mut err);
        let spent = start.elapsed();
        if let Some(hold) = hold {
            end_holder(&scratch.0.join("holder.pid"), &scratch.0);
            assert!(
                hold.seen().is_some(),
                "the supervisor reaped java ahead of the count"
            );
            assert!(
                hold.readings(Observed::EndOfFile).is_empty(),
                "no end of file is observed"
            );
            assert!(
                hold.readings(Observed::Deadline)
                    .last()
                    .is_some_and(|&at| at >= Duration::from_millis(500)),
                "the deadline passes"
            );
        }
        assert_eq!(code, 1);
        assert!(spent < Duration::from_secs(4));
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
    let cases = available();
    let facts = made_facts(&cases, &env);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(command(&scratch.0, &args, &facts, &mut out, &mut err), 1);
    let path = output.join("first/tlc.log");
    assert_eq!(err, format!("tla-check: first: unexpected TLC outcome or exit 4; see {}\ntla-check: {}: File exists (os error 17)\n", path.display(), output.join("results.json").display()).into_bytes());
    assert_eq!(fs::read(output.join("results.json")).unwrap(), b"occupied");
}

#[test]
fn a_signal_reaps_java_at_each_stage_without_publishing_results() {
    use crate::process_support::{Pinned, Stat};
    use std::process::Stdio;
    use std::time::Instant;

    const ROLE: &str = "KESTRIKE_TLC_SIGNAL_ROLE";
    const FIXTURE: &str = "KESTRIKE_TLC_INTERRUPT_TEST_DIR";
    const HOLD: &str = "KESTRIKE_TLC_HOLD";
    const STAMP: &str = "KESTRIKE_TLC_STAMP";
    const TEST: &str =
        "tla_check::command::tests::a_signal_reaps_java_at_each_stage_without_publishing_results";
    if crate::restart::started_alone(ROLE, TEST).is_some() {
        let root = PathBuf::from(std::env::var_os(FIXTURE).expect("the parent names the fixture"));
        let args = [
            "--jar".into(),
            root.join("tlc.jar").into_os_string(),
            "--output".into(),
            root.join("output").into_os_string(),
            "--case".into(),
            "first".into(),
        ];
        let code = run_at(
            &root,
            &args,
            &available(),
            io::stdout().as_fd(),
            io::stderr().as_fd(),
        );
        let pid = java_pid(Path::new(&std::env::var_os(STAMP).unwrap())).unwrap();
        let own = libc::pid_t::try_from(std::process::id()).unwrap();
        assert!(
            Stat::read(pid)
                .unwrap()
                .is_none_or(|record| record.parent != own)
        );
        std::process::exit(i32::from(code));
    }

    let records = rows("command_recorded.json", DOCUMENT);
    let script = format!(
        "#!/bin/sh\nstage=tlc\ncase $1 in -version) stage=version;; esac\ncase $5 in tla2sany.SANY) stage=sany;; esac\nif [ \"$stage\" = \"${HOLD}\" ]; then printf '%s\\n' \"$$\" > \"${STAMP}\"; n=0; while [ ! -f \"${STAMP}.release\" ] && [ \"$n\" -lt 300 ]; do /usr/bin/sleep .1; n=$((n+1)); done; fi\ncase $stage in version) printf '%s\\n' Java;; sany) printf 'Semantic processing of module %s\\n' \"${{6%.tla}}\";; tlc) printf '%s\\n' '{}';; esac\n",
        super::super::COMPLETED,
        HOLD = HOLD,
        STAMP = STAMP,
    );
    let stopped = ["version", "sany", "tlc"].into_iter().flat_map(|stage| {
        [libc::SIGINT, libc::SIGTERM, libc::SIGHUP].map(|signal| (stage, Some(signal)))
    });
    for (stage, signal) in std::iter::once(("tlc", None)).chain(stopped) {
        let label = format!("{stage} {signal:?}");
        let scratch = Scratch::new("tlc-interrupt");
        let mut arguments = records.first().unwrap().arguments.clone();
        arguments[1] = string(script.as_str());
        let Invocation {
            mut env, output, ..
        } = placed(&scratch.0, &arguments);
        let stamp = scratch.0.join("java.pid");
        let start = crate::restart::Start::new(ROLE);
        env.push((ROLE.into(), start.place().as_os_str().to_owned()));
        env.push((FIXTURE.into(), scratch.0.clone().into_os_string()));
        env.push(("RUST_TEST_NOCAPTURE".into(), "1".into()));
        env.push((HOLD.into(), stage.into()));
        env.push((STAMP.into(), stamp.clone().into_os_string()));
        let stderr = scratch.0.join("stderr");
        let errors = File::create_new(&stderr).unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut role = process::spawned(
            OsStr::new("/usr/bin/env"),
            &env,
            process::Overlong::Refused,
            &mut |command| {
                command
                    .args(["--default-signal=INT,TERM,HUP", "--"])
                    .arg(&exe)
                    .args(crate::restart::words(TEST))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(errors.try_clone()?);
                Ok(())
            },
        )
        .unwrap();
        drop(errors);
        let shown = || fs::read_to_string(&stderr).unwrap_or_default();
        let pinned = Pinned::child(&role);
        let parent = libc::pid_t::try_from(role.id()).unwrap();
        let began = Instant::now();
        let java = loop {
            if let Some(pid) = java_pid(&stamp)
                && let Some(process) = Stat::read(pid).unwrap()
                && process.parent == parent
            {
                break process;
            }
            assert!(
                !pinned.ended() && began.elapsed() < Duration::from_secs(10),
                "{label}: the role did not start the held stage:\n{}",
                shown()
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let release = stamp.with_extension("pid.release");
        match signal {
            Some(signal) => assert!(pinned.signal(signal).unwrap()),
            None => new_file(&release, b"").unwrap(),
        }
        let status = process::exited_within(&mut role, Duration::from_secs(6), None).unwrap();
        if status.is_none() {
            let _ = new_file(&release, b"");
        }
        let status = status.expect("the role finishes before its Java stand-in's fallback");
        pinned.released();
        start.expect_taken();
        let expected = signal.map_or(0, |signal| 128 + signal);
        assert_eq!(status.code(), Some(expected), "{label}:\n{}", shown());
        assert_eq!(
            shown(),
            "",
            "{label}: the entry's streams refuse writes behind a signal"
        );
        assert!(
            Stat::read(java.pid)
                .unwrap()
                .is_none_or(|found| found.start != java.start),
            "{label}: the held Java child is reaped"
        );
        match fs::read(output.join("results.json")) {
            Ok(bytes) => assert!(signal.is_none() && bytes.ends_with(b"\n"), "{label}"),
            Err(error) => assert!(
                signal.is_some() && error.kind() == io::ErrorKind::NotFound,
                "{label}: {error}"
            ),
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
    let cases = available();
    let facts = made_facts(&cases, &env);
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
    let evidence = evidence_of(&out);
    let printed = String::from_utf8(out).unwrap();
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

#[test]
fn native_path_bytes_reach_the_evidence_and_json_and_java_takes_the_resolved_jar() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("tlc-native-bytes");
    let docs = rows("command_recorded.json", DOCUMENT);
    let mut args = docs[0].arguments.clone();
    args[1] = string(
        text_of(&args[1])
            .replace(
                "tla2sany.SANY)",
                "tla2sany.SANY) printf '%s' \"$4\" > sany-classpath;",
            )
            .replace("tlc2.TLC)", "tlc2.TLC) printf '%s' \"$4\" > classpath;"),
    );
    let Invocation { mut env, .. } = placed(&scratch.0, &args);
    let parent = scratch.0.join(OsStr::from_bytes(b"output-\xff"));
    directory(&parent);
    env.push(("TMPDIR".into(), parent.into_os_string()));
    let jar = scratch.0.join("tlc.jar");
    let link = scratch.0.join(OsStr::from_bytes(b"jar-\xff"));
    symlink(&jar, &link).unwrap();
    env.push(("TLA_TOOLS_JAR".into(), link.into_os_string()));
    let supplemental = OsStr::from_bytes(b"\xff.tla");
    new_file(&scratch.0.join("tla").join(supplemental), b"made module\n").unwrap();
    let cases = available();
    let facts = made_facts(&cases, &env);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let args = ["--case".into(), "first".into()];
    assert_eq!(
        command(&scratch.0, &args, &facts, &mut out, &mut err),
        0,
        "{err:?}"
    );
    let line = out
        .split(|byte| *byte == b'\n')
        .next()
        .unwrap()
        .strip_prefix(b"Evidence: ")
        .unwrap();
    assert!(line.windows(9).any(|window| window == b"output-\xff/"));
    let evidence = Path::new(OsStr::from_bytes(line));
    for classpath in ["first/classpath", "first/sany-classpath"] {
        assert_eq!(
            fs::read(evidence.join(classpath)).unwrap(),
            jar.as_os_str().as_bytes()
        );
    }
    assert_eq!(
        fs::read(evidence.join("first").join(supplemental)).unwrap(),
        b"made module\n"
    );
    let summary = fs::read_to_string(evidence.join("results.json")).unwrap();
    assert!(!summary.contains(r"jar-\udcff"));
    assert!(summary.contains(&format!(
        r#""\udcff.tla": "{}""#,
        python::hexdigest(b"made module\n")
    )));
}

#[test]
fn reopening_the_pipe_keeps_the_inherited_writer_blocking() {
    let (_reader, original) = io::pipe().unwrap();
    let flags = |fd: BorrowedFd<'_>| {
        // SAFETY: F_GETFL takes the descriptor borrowed for the call.
        let status = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
        assert!(status >= 0);
        status
    };
    let before = flags(original.as_fd());
    assert_eq!(before & libc::O_NONBLOCK, 0);
    let reopened = open_pipe(original.as_fd()).unwrap().unwrap();
    assert_ne!(flags(reopened.as_fd()) & libc::O_NONBLOCK, 0);
    assert_eq!(flags(original.as_fd()), before);
}

thread_local! {
    static ENTRY_WAIT: std::cell::RefCell<Option<File>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn entry_waiting() {
    if let Some(mut marker) = ENTRY_WAIT.with(|slot| slot.take()) {
        marker.write_all(b"waiting\n").unwrap();
    }
}

#[test]
fn a_signal_ends_the_entry_waiting_to_write_a_full_pipe() {
    use crate::process_support::Pinned;
    use std::process::Stdio;
    use std::time::Instant;

    const ROLE: &str = "KESTRIKE_TLC_FULL_PIPE_ROLE";
    const TEST: &str =
        "tla_check::command::tests::a_signal_ends_the_entry_waiting_to_write_a_full_pipe";
    const FIXTURE: &str = "KESTRIKE_TLC_FULL_PIPE_FIXTURE";
    const INHERITED: &str = "KESTRIKE_TLC_FULL_PIPE_INHERITED";
    if let Ok(stream) = std::env::var(ROLE) {
        let pipe = PathBuf::from(std::env::var_os(FIXTURE).unwrap());
        let marker = File::create_new(pipe.with_file_name("waiting")).unwrap();
        ENTRY_WAIT.with(|slot| slot.replace(Some(marker)));
        let sink = OpenOptions::new().write(true).open(&pipe).unwrap();
        let null = OpenOptions::new().write(true).open("/dev/null").unwrap();
        let (arg, out, err) = if stream == "stdout" {
            ("--help", &sink, &null)
        } else {
            ("--invalid-option", &null, &sink)
        };
        if std::env::var_os(INHERITED).is_some() {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: getrlimit writes to the live limit struct.
            let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
            assert_eq!(read, 0);
            limit.rlim_cur = 3;
            // SAFETY: setrlimit reads the live limit struct.
            let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
            assert_eq!(set, 0);
            assert_eq!(
                open_pipe(sink.as_fd()).unwrap_err().raw_os_error(),
                Some(libc::EMFILE)
            );
        }
        std::process::exit(i32::from(run_at(
            Path::new("."),
            &[arg.into()],
            &[],
            out.as_fd(),
            err.as_fd(),
        )));
    }
    for (stream, inherited) in [
        ("stdout", false),
        ("stderr", false),
        ("stdout", true),
        ("stderr", true),
    ] {
        let scratch = Scratch::new("tlc-full-pipe");
        let pipe = scratch.0.join("pipe");
        crate::red_green::evidence::tests::mkfifo(&pipe);
        let reader = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&pipe)
            .unwrap();
        let mut fill = OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&pipe)
            .unwrap();
        loop {
            match fill.write(&[b'x'; 4096]) {
                Ok(4096) => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                outcome => panic!("unexpected fill result: {outcome:?}"),
            }
        }
        drop(fill);
        let exe = std::env::current_exe().unwrap();
        let mut env = vec![
            (ROLE.into(), stream.into()),
            (FIXTURE.into(), pipe.into_os_string()),
        ];
        if inherited {
            env.push((INHERITED.into(), "1".into()));
        }
        let mut role = process::spawned(
            OsStr::new("/usr/bin/env"),
            &env,
            process::Overlong::Refused,
            &mut |cmd| {
                cmd.args(["--default-signal=INT", "--"])
                    .arg(&exe)
                    .args(["--exact", TEST])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                Ok(())
            },
        )
        .unwrap();
        let pin = Pinned::child(&role);
        let identity =
            fs::read_link(format!("/proc/thread-self/fd/{}", reader.as_raw_fd())).unwrap();
        let descriptors = format!("/proc/{}/fd", role.id());
        let start = Instant::now();
        loop {
            let matches = fs::read_dir(&descriptors)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|fd| fs::read_link(fd.path()).is_ok_and(|target| target == identity))
                .count();
            let reached =
                fs::read(scratch.0.join("waiting")).is_ok_and(|bytes| bytes == b"waiting\n");
            let waiting = reached && matches == if inherited { 1 } else { 2 };
            if waiting {
                break;
            }
            assert!(
                !pin.ended(),
                "{stream} inherited={inherited}: child exited before waiting"
            );
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{stream} inherited={inherited}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(pin.signal(libc::SIGINT).unwrap());
        let status = process::exited_within(&mut role, Duration::from_secs(10), None)
            .unwrap()
            .unwrap();
        assert_eq!(status.code(), Some(130));
        pin.released();
        drop(reader);
    }
}

#[test]
fn file_size_limits_return_the_artifact_and_stream_exit_codes() {
    use crate::process_support::Pinned;
    use std::process::Stdio;

    const ROLE: &str = "KESTRIKE_TLC_FILE_LIMIT_ROLE";
    const ROOT: &str = "KESTRIKE_TLC_FILE_LIMIT_FIXTURE";
    const TEST: &str =
        "tla_check::command::tests::file_size_limits_return_the_artifact_and_stream_exit_codes";
    if let Ok(stream) = std::env::var(ROLE) {
        let top = PathBuf::from(std::env::var_os(ROOT).unwrap());
        let args = [
            "--jar".into(),
            top.join("tlc.jar").into_os_string(),
            "--output".into(),
            top.join("output").into_os_string(),
        ];
        let sink = if stream == "stdout" {
            OpenOptions::new()
                .append(true)
                .open(top.join("stdout"))
                .unwrap()
        } else {
            OpenOptions::new().write(true).open("/dev/null").unwrap()
        };
        std::process::exit(i32::from(run_at(
            &top,
            &args,
            &[],
            sink.as_fd(),
            io::stderr().as_fd(),
        )));
    }

    let docs = rows("command_recorded.json", DOCUMENT);
    for (stream, capped, expected) in [
        ("stdout", true, 120),
        ("results", true, 1),
        ("stdout", false, 0),
    ] {
        let scratch = Scratch::new("tlc-file-limit");
        let Invocation {
            mut env, output, ..
        } = placed(&scratch.0, &docs[0].arguments);
        fs::remove_dir_all(scratch.0.join("tla")).unwrap();
        env.push((ROLE.into(), stream.into()));
        env.push((ROOT.into(), scratch.0.clone().into_os_string()));
        new_file(&scratch.0.join("stdout"), &[b'x'; 64]).unwrap();
        let exe = std::env::current_exe().unwrap();
        let program = if capped {
            OsStr::new("/usr/bin/prlimit")
        } else {
            exe.as_os_str()
        };
        let mut role = process::spawned(program, &env, process::Overlong::Refused, &mut |cmd| {
            if capped {
                cmd.args([
                    "--fsize=64:64",
                    "--",
                    "/usr/bin/env",
                    "--default-signal=XFSZ",
                    "--",
                ])
                .arg(&exe);
            }
            cmd.args(["--exact", TEST])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            Ok(())
        })
        .unwrap();
        let pin = Pinned::child(&role);
        let status = process::exited_within(&mut role, Duration::from_secs(10), None)
            .unwrap()
            .unwrap();
        let stderr = String::from_utf8(role.wait_with_output().unwrap().stderr).unwrap();
        pin.released();
        assert_eq!(status.code(), Some(expected), "{stderr}");
        let results = output.join("results.json");
        match expected {
            120 => assert!(!results.exists()),
            1 => assert_eq!(
                stderr,
                format!(
                    "tla-check: {}: File too large (os error 27)\n",
                    results.display()
                )
            ),
            0 => assert!(results.is_file()),
            _ => unreachable!(),
        }
    }
}

#[test]
fn the_three_java_starts_merge_both_streams_in_write_order() {
    let scratch = Scratch::new("tlc-merged-streams");
    let docs = rows("command_recorded.json", DOCUMENT);
    let mut args = docs[0].arguments.clone();
    let complete = super::super::COMPLETED;
    args[1] = string(format!(
        "#!/bin/sh\nprintf '[one]\\n'\ncase $1 in -version) printf '[version]\\r\\n' >&2;; *) case $5 in tla2sany.SANY) printf '%s\\r\\n' 'Semantic processing of module Small' >&2;; tlc2.TLC) printf '%s\\r\\n' '{complete}' >&2;; esac;; esac\nprintf '[two]\\n'\n"
    ));
    let Invocation {
        mut args,
        env,
        output,
    } = placed(&scratch.0, &args);
    args.extend([OsString::from("--case"), OsString::from("first")]);
    let cases = available();
    let facts = made_facts(&cases, &env);
    let mut err = Vec::new();
    assert_eq!(
        command(&scratch.0, &args, &facts, &mut Vec::new(), &mut err),
        0,
        "{err:?}"
    );
    let sany = fs::read(output.join("first/sany.log")).unwrap();
    let tlc = fs::read(output.join("first/tlc.log")).unwrap();
    assert_eq!(sany, b"[one]\nSemantic processing of module Small\n[two]\n");
    assert_eq!(tlc, format!("[one]\n{complete}\r\n[two]\n").as_bytes());
    let kept =
        json::parse_unique(&fs::read_to_string(output.join("results.json")).unwrap()).unwrap();
    let kept = object_of(&kept);
    assert_eq!(
        member(kept, "runtime"),
        &string("[one]\n[version]\n[two]\n")
    );
    let Value::Array(results) = member(kept, "results") else {
        panic!("results is no array");
    };
    let logs = object_of(member(object_of(&results[0]), "logs"));
    assert_eq!(member(logs, "sany.log"), &string(python::hexdigest(&sany)));
    assert_eq!(member(logs, "tlc.log"), &string(python::hexdigest(&tlc)));
}

#[test]
fn a_failed_stream_keeps_exit_120_when_result_writing_also_fails() {
    let scratch = Scratch::new("tlc-failed-stream-and-write");
    let docs = rows("command_recorded.json", DOCUMENT);
    let mut args = docs[0].arguments.clone();
    args[1] = string(text_of(&args[1]).replace(
        "tla2sany.SANY)",
        "tla2sany.SANY) printf old > ../results.json;",
    ));
    let Invocation { args, env, output } = placed(&scratch.0, &args);
    let cases = available();
    let facts = made_facts(&cases, &env);
    let mut err = Vec::new();
    assert_eq!(
        command(&scratch.0, &args, &facts, &mut OneLine::default(), &mut err),
        120
    );
    let result = output.join("results.json");
    assert_eq!(
        err,
        format!(
            "tla-check: {}: File exists (os error 17)\n",
            result.display()
        )
        .into_bytes()
    );
    assert_eq!(fs::read(&result).unwrap(), b"old");
}

fn made_facts<'a>(available: &'a [Case], environ: &'a Environ) -> Facts<'a> {
    Facts {
        available,
        environ,
        now: fixed_now,
        jar_bound: JAR_BOUND,
        version_limit: VERSION_LIMIT,
        interrupt: None,
        close: crate::fixtures::close,
    }
}

#[test]
fn a_close_only_fault_of_the_result_file_reaches_the_command_exit() {
    let records = rows("command_recorded.json", DOCUMENT);
    for (label, failing_case, broken) in [
        ("alone", false, false),
        ("behind a case failure", true, false),
        ("behind a broken stream", false, true),
    ] {
        let scratch = Scratch::new("tlc-result-close");
        let mut arguments = records.first().unwrap().arguments.clone();
        if failing_case {
            arguments[1] = string(
                "#!/bin/sh\ncase $1 in -version) printf '%s\\n' 'Java'; exit 0;; esac\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small';; tlc2.TLC) exit 4;; *) exit 98;; esac\n",
            );
        }
        let Invocation { args, env, output } = placed(&scratch.0, &arguments);
        let available = available();
        let facts = Facts {
            close: failing_close,
            ..made_facts(&available, &env)
        };
        let (mut printed, mut pipe, mut err) = (Vec::new(), OneLine::default(), Vec::new());
        let out: &mut dyn Write = if broken { &mut pipe } else { &mut printed };
        let exit = command(&scratch.0, &args, &facts, out, &mut err);
        let result = output.join("results.json");
        let fault = format!(
            "tla-check: {}: Input/output error (os error 5)\n",
            result.display()
        );
        let expected = if failing_case {
            format!(
                "tla-check: first: unexpected TLC outcome or exit 4; see {}\n{fault}",
                output.join("first/tlc.log").display()
            )
        } else {
            fault
        };
        assert_eq!(exit, if broken { 120 } else { 1 }, "{label}");
        assert_eq!(String::from_utf8(err).unwrap(), expected, "{label}");
        if !broken {
            let printed = String::from_utf8(printed).unwrap();
            assert!(!printed.contains("expected outcomes verified"), "{label}");
        }
        let kept = json::parse_unique(&fs::read_to_string(&result).unwrap()).unwrap();
        let Value::Array(results) = member(object_of(&kept), "results") else {
            panic!("{label}: results is no array");
        };
        let reached = if failing_case || broken { 0 } else { 3 };
        assert_eq!(results.len(), reached, "{label}: the written bytes stay");
    }
}

struct Interrupting<'a> {
    written: Vec<u8>,
    at: Option<&'a str>,
    interrupt: &'a process::Interrupt,
}

impl Write for Interrupting<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.written.extend_from_slice(buffer);
        let text = String::from_utf8_lossy(&self.written);
        if let Some(at) = self.at
            && text.lines().any(|line| line.starts_with(at))
            && text.ends_with('\n')
        {
            self.interrupt.record(libc::SIGINT);
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_interrupt_behind_the_last_verdict_publishes_no_result_file() {
    let records = rows("command_recorded.json", DOCUMENT);
    for at in [None, Some("PASS last "), Some("encoding"), Some("encoded")] {
        let scratch = Scratch::new("tlc-publication-cutoff");
        let Invocation { args, env, output } = placed(&scratch.0, &records[0].arguments);
        let interrupt = std::sync::Arc::new(process::Interrupt::new());
        let available = available();
        let unwritten: fn(File) -> io::Result<()> = |_| panic!("an interrupted run wrote");
        let facts = Facts {
            interrupt: Some(&interrupt),
            close: if at.is_some() {
                unwritten
            } else {
                crate::fixtures::close
            },
            ..made_facts(&available, &env)
        };
        let hooked = matches!(at, Some("encoding" | "encoded"));
        let behind = at == Some("PASS last ");
        if hooked {
            let recorded = std::sync::Arc::clone(&interrupt);
            let hook = if at == Some("encoding") {
                &ENCODING
            } else {
                &ENCODED
            };
            hook.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || recorded.record(libc::SIGINT)));
            });
        }
        if behind {
            ENCODING.with(|slot| *slot.borrow_mut() = Some(Box::new(|| ())));
        }
        let mut out = Interrupting {
            written: Vec::new(),
            at: at.filter(|_| !hooked),
            interrupt: &interrupt,
        };
        let mut err = Vec::new();
        let exit = command(&scratch.0, &args, &facts, &mut out, &mut err);
        let pending = ENCODING.with(|slot| slot.borrow_mut().take()).is_some();
        assert_eq!(
            pending, behind,
            "{at:?}: an interrupt behind the last verdict stops the run ahead of the encode"
        );
        let unread = ENCODED.with(|slot| slot.borrow_mut().take()).is_some();
        assert!(
            !unread,
            "{at:?}: the run reads the record behind the encode"
        );
        for case in ["first", "later", "last"] {
            assert!(
                output.join(case).join("tlc.log").is_file(),
                "{at:?}: {case}"
            );
        }
        let printed = String::from_utf8(out.written).unwrap();
        let results = output.join("results.json");
        if at.is_some() {
            assert_eq!(exit, 130);
            assert_eq!(err, b"tla-check: interrupted by signal 2\n");
            assert!(!printed.contains("expected outcomes verified"));
            assert!(!results.exists());
        } else {
            assert_eq!(exit, 0, "{err:?}");
            assert!(printed.ends_with("All 3 expected outcomes verified.\n"));
            assert!(results.is_file());
        }
    }
}

const LATE_ROLE: &str = "KESTRIKE_TLC_LATE_SIGNAL_ROLE";
const LATE_ROOT: &str = "KESTRIKE_TLC_LATE_SIGNAL_FIXTURE";
const LATE_HOOK: &str = "KESTRIKE_TLC_LATE_SIGNAL_HOOK";

fn late_role() {
    let Some(root) = std::env::var_os(LATE_ROLE).and(std::env::var_os(LATE_ROOT)) else {
        return;
    };
    let top = PathBuf::from(root);
    let evidence = top.join("evidence");
    let marker = top.join("raised");
    let raise: Box<dyn FnOnce()> = Box::new(move || {
        // SAFETY: `raise` takes the signal's number by value.
        let raised = unsafe { libc::raise(libc::SIGINT) };
        assert_eq!(raised, 0);
        File::create_new(&marker).unwrap();
    });
    match std::env::var(LATE_HOOK).unwrap().as_str() {
        "checked" => CHECKED.with(|slot| *slot.borrow_mut() = Some(raise)),
        "settled" => SETTLED.with(|slot| *slot.borrow_mut() = Some(raise)),
        other => panic!("no hook is named {other}"),
    }
    let args: [OsString; 8] = [
        "--jar".into(),
        top.join("tlc.jar").into_os_string(),
        "--workers".into(),
        "8".into(),
        "--tier".into(),
        "pr".into(),
        "--output".into(),
        evidence.join("tlc").into_os_string(),
    ];
    let sink = OpenOptions::new()
        .append(true)
        .open(evidence.join("tlc.txt"))
        .unwrap();
    std::process::exit(i32::from(run_at(
        &top,
        &args,
        &available(),
        sink.as_fd(),
        io::stderr().as_fd(),
    )));
}

struct LateRun {
    scratch: Scratch,
    code: Option<i32>,
    stderr: String,
    printed: String,
}

impl LateRun {
    fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
    }

    fn result(&self) -> PathBuf {
        self.evidence().join("tlc").join("results.json")
    }

    fn raised(&self) -> bool {
        self.scratch.0.join("raised").is_file()
    }

    fn passed(&self) -> Vec<&str> {
        self.printed
            .lines()
            .filter_map(|line| line.strip_prefix("PASS "))
            .filter_map(|rest| rest.split(' ').next())
            .collect()
    }
}

fn late_run(test: &str, hook: &str, tlc: &str) -> LateRun {
    use crate::process_support::Pinned;
    use std::process::Stdio;

    let records = rows("command_recorded.json", DOCUMENT);
    let mut arguments = records[0].arguments.clone();
    let script = format!(
        "#!/bin/sh\ncase $1 in -version) printf '%s\\n' 'openjdk version \"21\"'; exit 0;; esac\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small';; tlc2.TLC) {tlc}printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n"
    );
    arguments[1] = string(script.as_str());
    let scratch = Scratch::new("tlc-late-signal");
    let top = scratch.0.clone();
    let Invocation { mut env, .. } = placed(&top, &arguments);
    let evidence = top.join("evidence");
    directory(&evidence);
    new_file(&evidence.join("tlc.txt"), b"").unwrap();
    env.push((LATE_ROLE.into(), "1".into()));
    env.push((LATE_ROOT.into(), top.into_os_string()));
    env.push((LATE_HOOK.into(), hook.into()));
    let exe = std::env::current_exe().unwrap();
    let mut role = process::spawned(
        OsStr::new("/usr/bin/env"),
        &env,
        process::Overlong::Refused,
        &mut |cmd| {
            cmd.args(["--default-signal=INT", "--"])
                .arg(&exe)
                .args(["--exact", test])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            Ok(())
        },
    )
    .unwrap();
    let pin = Pinned::child(&role);
    let status = process::exited_within(&mut role, Duration::from_secs(60), None)
        .unwrap()
        .unwrap();
    let stderr = String::from_utf8(role.wait_with_output().unwrap().stderr).unwrap();
    pin.released();
    let printed = fs::read_to_string(evidence.join("tlc.txt")).unwrap();
    LateRun {
        scratch,
        code: status.code(),
        stderr,
        printed,
    }
}

#[test]
fn a_signal_recorded_behind_the_last_check_and_ahead_of_the_closing_line_leaves_no_result_file_beside_the_interrupt_exit()
 {
    const TEST: &str = "tla_check::command::tests::a_signal_recorded_behind_the_last_check_and_ahead_of_the_closing_line_leaves_no_result_file_beside_the_interrupt_exit";
    late_role();
    for (label, tlc, passed) in [
        ("a run whose cases pass", "", &["first", "last"][..]),
        (
            "a run whose last case fails",
            "case $PWD in */last) exit 12;; esac; ",
            &["first"][..],
        ),
    ] {
        let run = late_run(TEST, "checked", tlc);
        assert!(
            run.raised(),
            "{label}: the hook behind the check raises SIGINT"
        );
        assert_eq!(run.code, Some(130), "{label}: {}", run.stderr);
        assert_eq!(run.stderr, "", "{label}");
        assert_eq!(run.passed(), passed, "{label}: {}", run.printed);
        assert!(
            run.evidence().join("tlc/last/tlc.log").is_file(),
            "{label}: the last case ran"
        );
        assert!(
            !run.printed.contains("expected outcomes verified"),
            "{label}: {}",
            run.printed
        );
        assert!(
            !run.result().exists(),
            "{label}: a signal recorded ahead of the closing line leaves no result file"
        );
    }
}

#[test]
fn a_signal_recorded_behind_the_last_read_leaves_exit_0_beside_the_whole_result_file() {
    use crate::genmc::refusal::{Code, Error};

    const TEST: &str = "tla_check::command::tests::a_signal_recorded_behind_the_last_read_leaves_exit_0_beside_the_whole_result_file";
    late_role();
    let run = late_run(TEST, "settled", "");
    assert!(run.raised(), "the hook behind the last read raises SIGINT");
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(run.stderr, "");
    assert!(
        run.printed.ends_with("All 2 expected outcomes verified.\n"),
        "{}",
        run.printed
    );
    let results = fs::read(run.result()).unwrap();
    let evidence = run.evidence();
    let output = evidence.join("tlc");
    let top = &run.scratch.0;

    let jar = top.join("tlc.jar");
    let object = |members: Vec<(&str, Value)>| {
        let mut made = Object::new();
        for (name, value) in members {
            made.insert(name, value);
        }
        Value::Object(made)
    };
    let registry = object(vec![
        ("workers", Value::Integer(8_u64.into())),
        ("java", object(vec![("version", string("21"))])),
        (
            "jar",
            object(vec![(
                "sha256",
                string(python::hexdigest(&fs::read(&jar).unwrap())),
            )]),
        ),
    ]);
    let record = object(vec![(
        "jar",
        object(vec![("path", string(jar.to_str().unwrap()))]),
    )]);
    let argv = [
        "bash",
        "scripts/tool.sh",
        "tla-check",
        "--jar",
        jar.to_str().unwrap(),
        "--workers",
        "8",
        "--tier",
        "pr",
        "--output",
        output.to_str().unwrap(),
    ];
    new_file(
        &evidence.join("tlc.argv"),
        format!("{}\n", argv.join("\n")).as_bytes(),
    )
    .unwrap();
    new_file(&evidence.join("results.json"), &results).unwrap();
    let cases: BTreeSet<String> = ["first", "last"].map(str::to_owned).into();
    let judged = |exit: Option<&str>| {
        let path = evidence.join("tlc.exit");
        match exit {
            Some(exit) => fs::write(&path, format!("{exit}\n")).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
        crate::judge_tlc::command_rules(&evidence, &registry, &record, "pr", &cases, false)
    };
    for (exit, code, reason) in [
        (
            Some("130"),
            Code::Incomplete,
            "the run was interrupted (exit 130)",
        ),
        (Some("137"), Code::Mismatch, "the runner exited 137: "),
        (
            None,
            Code::ToolFailure,
            "the lane recorded no runner command or exit: ",
        ),
    ] {
        let Err(Error::Refusal(refused)) = judged(exit) else {
            panic!("the judge takes the whole result file beside the exit {exit:?}");
        };
        assert_eq!(refused.code(), code, "{exit:?}");
        assert!(
            refused.reason().starts_with(reason),
            "{exit:?}: {}",
            refused.reason()
        );
    }
    let credited =
        judged(Some("0")).unwrap_or_else(|error| panic!("the result file is whole: {error}"));
    assert_eq!(
        credited
            .results
            .keys()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        ["first", "last"]
    );
}

thread_local! {
    static WITHDRAWN: process::Interrupt = const { process::Interrupt::new() };
}

fn locking_close(file: File) -> io::Result<()> {
    let path = fs::read_link(format!("/proc/thread-self/fd/{}", file.as_raw_fd()))?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("the result file has no parent"))?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o500))?;
    WITHDRAWN.with(|interrupt| interrupt.record(libc::SIGINT));
    crate::fixtures::close(file)
}

#[test]
fn the_last_read_removes_only_the_result_file_the_run_created_and_a_failed_removal_exits_1() {
    let records = rows("command_recorded.json", DOCUMENT);
    let available = available();
    WITHDRAWN.with(|interrupt| {
        let scratch = Scratch::new("tlc-withdrawal");
        let Invocation { args, env, output } = placed(&scratch.0, &records[0].arguments);
        let facts = Facts {
            interrupt: Some(interrupt),
            close: locking_close,
            ..made_facts(&available, &env)
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = command(&scratch.0, &args, &facts, &mut out, &mut err);
        fs::set_permissions(&output, fs::Permissions::from_mode(0o700)).unwrap();
        let result = output.join("results.json");
        assert_eq!(
            (exit, String::from_utf8(err).unwrap()),
            (
                1,
                format!(
                    "tla-check: {}: Permission denied (os error 13)\n",
                    result.display()
                )
            ),
            "a removal that fails behind a recorded signal exits 1"
        );
        assert!(
            String::from_utf8(out)
                .unwrap()
                .ends_with("All 3 expected outcomes verified.\n")
        );
        assert!(result.is_file(), "the file the removal failed on stays");
    });

    let scratch = Scratch::new("tlc-withdrawal-kept");
    let mut arguments = records[0].arguments.clone();
    arguments[1] = string(text_of(&arguments[1]).replace(
        "tla2sany.SANY)",
        "tla2sany.SANY) [ -e ../results.json ] || printf old > ../results.json;",
    ));
    let Invocation { args, env, output } = placed(&scratch.0, &arguments);
    let interrupt = std::sync::Arc::new(process::Interrupt::new());
    let recorded = std::sync::Arc::clone(&interrupt);
    CHECKED.with(|slot| {
        *slot.borrow_mut() = Some(Box::new(move || recorded.record(libc::SIGINT)));
    });
    let facts = Facts {
        interrupt: Some(&interrupt),
        ..made_facts(&available, &env)
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&scratch.0, &args, &facts, &mut out, &mut err);
    let result = output.join("results.json");
    assert_eq!(
        (exit, String::from_utf8(err).unwrap()),
        (
            130,
            format!(
                "tla-check: {}: File exists (os error 17)\n",
                result.display()
            )
        ),
        "a signal recorded behind the last check sets the exit of a run whose write failed"
    );
    assert_eq!(
        fs::read(&result).unwrap(),
        b"old",
        "the last read leaves a result file the run did not create"
    );
}

fn evidence_of(out: &[u8]) -> PathBuf {
    let printed = String::from_utf8(out.to_vec()).unwrap();
    let line = printed.lines().next().unwrap();
    PathBuf::from(line.strip_prefix("Evidence: ").unwrap())
}

#[test]
fn composed_refusals_name_the_first_fault_ahead_of_the_run() {
    use std::os::unix::fs::symlink;

    let records = rows("command_recorded.json", DOCUMENT);
    let scratch = Scratch::new("tlc-composed");
    let top = &scratch.0;
    let Invocation { mut env, .. } = placed(top, &records[0].arguments);
    let fallback = Scratch::new("tlc-composed-temporary");
    env.push(("TMPDIR".into(), fallback.0.clone().into_os_string()));
    let jar = top.join("tlc.jar");
    let locked = top.join("locked");
    directory(&locked);
    let long = top.join("x".repeat(300)).join("tlc.jar");
    let looped = top.join("loop");
    symlink(&looped, &looped).unwrap();
    let plain = top.join("plain");
    new_file(&plain, b"").unwrap();
    let dangling = top.join("dangling");
    symlink(top.join("gone"), &dangling).unwrap();
    struct Unlocked<'p>(&'p Path);
    impl Drop for Unlocked<'_> {
        fn drop(&mut self) {
            let _ = fs::set_permissions(self.0, fs::Permissions::from_mode(0o700));
        }
    }
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let _unlocked = Unlocked(&locked);
    let refused = fs::metadata(locked.join("tlc.jar"))
        .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied);
    let usage = |line: &str| (2, format!("{USAGE}\ntla-check: error: {line}\n"));
    let absent = usage("provide --jar or TLA_TOOLS_JAR pointing to tla2tools.jar");
    let os = |path: &Path, error: &str| (1, format!("tla-check: {}: {error}\n", path.display()));
    let given = |words: &[&OsStr]| words.iter().map(|word| word.to_os_string()).collect();
    let jar = jar.as_os_str();
    let mut cases: Vec<(&str, Vec<OsString>, (u8, String))> = vec![
        (
            "--jar operand",
            given(&["--jar".as_ref()]),
            usage("argument --jar: expected one argument"),
        ),
        (
            "--output operand",
            given(&["--jar".as_ref(), jar, "--output".as_ref()]),
            usage("argument --output: expected one argument"),
        ),
        (
            "--case operand",
            given(&["--jar".as_ref(), jar, "--case".as_ref()]),
            usage("argument --case: expected one argument"),
        ),
        (
            "--workers operand",
            given(&["--jar".as_ref(), jar, "--workers".as_ref()]),
            usage("argument --workers: expected one argument"),
        ),
        (
            "--tier operand",
            given(&["--jar".as_ref(), jar, "--tier".as_ref()]),
            usage("argument --tier: expected one argument"),
        ),
        (
            "an absent jar ahead of the workers",
            given(&[
                "--jar".as_ref(),
                top.join("missing.jar").as_os_str(),
                "--workers".as_ref(),
                "0".as_ref(),
            ]),
            absent.clone(),
        ),
        (
            "a looping jar link reads as absent",
            given(&[
                "--jar".as_ref(),
                looped.as_os_str(),
                "--workers".as_ref(),
                "0".as_ref(),
            ]),
            absent.clone(),
        ),
        (
            "a jar directory reads as absent",
            given(&["--jar".as_ref(), top.join("tla").as_os_str()]),
            absent.clone(),
        ),
        (
            "a jar under a regular file reads as absent",
            given(&["--jar".as_ref(), plain.join("tlc.jar").as_os_str()]),
            absent.clone(),
        ),
        (
            "a jar name that holds a NUL byte reads as absent",
            given(&[
                "--jar".as_ref(),
                OsStr::from_bytes(b"made\0.jar"),
                "--workers".as_ref(),
                "0".as_ref(),
            ]),
            absent.clone(),
        ),
        (
            "an overlong jar name",
            given(&[
                "--jar".as_ref(),
                long.as_os_str(),
                "--workers".as_ref(),
                "0".as_ref(),
                "--case".as_ref(),
                "unknown".as_ref(),
            ]),
            os(&long, "File name too long (os error 36)"),
        ),
        (
            "the workers ahead of the cases",
            given(&[
                "--jar".as_ref(),
                jar,
                "--workers".as_ref(),
                "0".as_ref(),
                "--case".as_ref(),
                "unknown".as_ref(),
            ]),
            usage("--workers must be positive"),
        ),
        (
            "an unknown case",
            given(&["--jar".as_ref(), jar, "--case".as_ref(), "unknown".as_ref()]),
            usage("unknown cases: ['unknown']"),
        ),
        (
            "an output under a regular file",
            given(&[
                "--jar".as_ref(),
                jar,
                "--output".as_ref(),
                plain.join("out").as_os_str(),
            ]),
            os(&plain.join("out"), "Not a directory (os error 20)"),
        ),
        (
            "an empty output names the working directory",
            given(&["--jar".as_ref(), jar, "--output".as_ref(), "".as_ref()]),
            os(Path::new("."), "File exists (os error 17)"),
        ),
        (
            "an output grandparent that a dangling link names",
            given(&[
                "--jar".as_ref(),
                jar,
                "--output".as_ref(),
                dangling.join("gap/out").as_os_str(),
            ]),
            os(&dangling, "File exists (os error 17)"),
        ),
        (
            "an output parent that a dangling link names",
            given(&[
                "--jar".as_ref(),
                jar,
                "--output".as_ref(),
                dangling.join("out").as_os_str(),
            ]),
            os(&dangling, "File exists (os error 17)"),
        ),
        (
            "an occupied output spelled with a dot",
            given(&[
                "--jar".as_ref(),
                jar,
                "--output".as_ref(),
                top.join("tla/.").as_os_str(),
            ]),
            os(&top.join("tla"), "File exists (os error 17)"),
        ),
    ];
    if refused {
        cases.push((
            "a refused jar lookup ahead of the workers and cases",
            given(&[
                "--jar".as_ref(),
                locked.join("tlc.jar").as_os_str(),
                "--workers".as_ref(),
                "0".as_ref(),
                "--case".as_ref(),
                "unknown".as_ref(),
            ]),
            os(&locked.join("tlc.jar"), "Permission denied (os error 13)"),
        ));
    }
    let mut nul = env.clone();
    nul.push((
        "TLA_TOOLS_JAR".into(),
        OsStr::from_bytes(b"made\0.jar").into(),
    ));
    let nul_case = (
        "a TLA_TOOLS_JAR that holds a NUL byte reads as absent",
        given(&["--workers".as_ref(), "0".as_ref()]),
        absent.clone(),
    );
    let available = available();
    let (top_names, tla_names) = (names_in(top), names_in(&top.join("tla")));
    let rows = cases.into_iter().map(|case| (case, &env));
    for ((label, args, (exit, stderr)), environ) in rows.chain([(nul_case, &nul)]) {
        let facts = made_facts(&available, environ);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(top, &args, &facts, &mut out, &mut err);
        assert_eq!(
            (code, String::from_utf8(err).unwrap()),
            (exit, stderr),
            "{label}"
        );
        assert!(out.is_empty(), "{label}");
        assert_eq!(names_in(top), top_names, "{label}");
        assert_eq!(names_in(&top.join("tla")), tla_names, "{label}");
        assert!(
            names_in(&fallback.0).is_empty(),
            "{label}: no evidence under TMPDIR"
        );
        assert_eq!(
            fs::read_link(&dangling).unwrap(),
            top.join("gone"),
            "{label}"
        );
    }
}

#[test]
fn a_jar_whose_resolved_path_holds_a_colon_or_a_byte_outside_ascii_is_refused_ahead_of_its_digest_and_of_each_java_start()
 {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    let records = rows("command_recorded.json", DOCUMENT);
    let mut arguments = records[0].arguments.clone();
    arguments[1] = string(
        "#!/bin/sh\n: > \"$STARTED\"\ncase $1 in -version) printf '%s\\n' 'Java'; exit 0;; esac\ncase $5 in tla2sany.SANY) printf '%s\\n' 'Semantic processing of module Small';; tlc2.TLC) printf '%s\\n' 'Model checking completed. No error has been found.';; *) exit 98;; esac\n",
    );
    let scratch = Scratch::new("tlc-colon-jar");
    let top = &scratch.0;
    let Invocation {
        mut env, output, ..
    } = placed(top, &arguments);
    let fallback = Scratch::new("tlc-colon-jar-temporary");
    let started = top.join("started");
    env.push(("STARTED".into(), started.clone().into_os_string()));
    env.push(("TMPDIR".into(), fallback.0.clone().into_os_string()));
    let plain = top.join("tlc.jar");
    let bytes = fs::read(&plain).unwrap();
    let parted = top.join("held:apart");
    directory(&parted);
    let colon = parted.join("tlc.jar");
    new_file(&colon, &bytes).unwrap();
    let inward = top.join("inward.jar");
    symlink(&colon, &inward).unwrap();
    let outward = top.join("out:ward.jar");
    symlink(&plain, &outward).unwrap();
    let mut named = env.clone();
    named.push(("TLA_TOOLS_JAR".into(), colon.clone().into_os_string()));
    let refusal = |jar: &Path, reason: &str| {
        format!(
            "{USAGE}\ntla-check: error: the jar path {} holds {reason}\n",
            crate::text::Text::from_os(jar.as_os_str())
        )
    };
    let split = "a colon, which splits a Java class path";
    let changed = "a byte outside ASCII, which Java's decode of a class path can change";
    let accented = top.join("café");
    directory(&accented);
    let outside = accented.join("tlc.jar");
    new_file(&outside, &bytes).unwrap();
    let decoded = top.join("caf??");
    directory(&decoded);
    new_file(
        &decoded.join("tlc.jar"),
        b"the jar Java opens under the POSIX locale",
    )
    .unwrap();
    let unencoded = top.join(OsStr::from_bytes(b"jar-\xff"));
    new_file(&unencoded, &bytes).unwrap();
    let toward = top.join("toward.jar");
    symlink(&unencoded, &toward).unwrap();
    let available = available();
    let names = names_in(top);
    for (label, jar, environ, workers, refused) in [
        (
            "a jar under a directory whose name holds a colon",
            Some(&colon),
            &env,
            "8",
            refusal(&colon, split),
        ),
        (
            "such a jar ahead of the workers",
            Some(&colon),
            &env,
            "0",
            refusal(&colon, split),
        ),
        (
            "a link whose target stands under such a directory",
            Some(&inward),
            &env,
            "8",
            refusal(&colon, split),
        ),
        (
            "a jar that TLA_TOOLS_JAR names under such a directory",
            None,
            &named,
            "8",
            refusal(&colon, split),
        ),
        (
            "a jar under café beside the caf?? that the POSIX locale opens",
            Some(&outside),
            &env,
            "8",
            refusal(&outside, changed),
        ),
        (
            "a link that resolves to a name that holds a byte that is no UTF-8",
            Some(&toward),
            &env,
            "8",
            refusal(&unencoded, changed),
        ),
    ] {
        let mut args: Vec<OsString> = vec![
            "--output".into(),
            output.clone().into_os_string(),
            "--workers".into(),
            workers.into(),
        ];
        if let Some(jar) = jar {
            args.extend(["--jar".into(), jar.clone().into_os_string()]);
        }
        let facts = made_facts(&available, environ);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(top, &args, &facts, &mut out, &mut err);
        assert_eq!(
            (code, String::from_utf8(err).unwrap()),
            (2, refused),
            "{label}"
        );
        assert!(out.is_empty(), "{label}: no evidence line");
        assert_eq!(
            names_in(top),
            names,
            "{label}: no evidence directory, no result file and no Java start"
        );
        assert!(
            names_in(&fallback.0).is_empty(),
            "{label}: no evidence under TMPDIR"
        );
    }
    let args = [
        "--jar".into(),
        outward.into_os_string(),
        "--output".into(),
        output.clone().into_os_string(),
    ];
    let facts = made_facts(&available, &env);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(top, &args, &facts, &mut out, &mut err);
    assert_eq!((code, String::from_utf8(err).unwrap()), (0, String::new()));
    assert!(started.is_file(), "the stand-in marks a Java start");
    let kept =
        json::parse_unique(&fs::read_to_string(output.join("results.json")).unwrap()).unwrap();
    let kept = object_of(&kept);
    assert_eq!(
        member(kept, "jar_sha256"),
        &string(python::hexdigest(&bytes))
    );
    let Value::Array(results) = member(kept, "results") else {
        panic!("results is no array");
    };
    assert_eq!(results.len(), 3);
    for result in results {
        let Value::Array(command) = member(object_of(result), "command") else {
            panic!("command is no array");
        };
        assert_eq!(
            command[3..5],
            [string("-cp"), string(plain.to_str().unwrap())],
            "a link whose name holds a colon reaches Java by its resolved path"
        );
    }
}

#[test]
fn output_and_temporary_paths_read_in_their_lexical_form() {
    use std::os::unix::fs::symlink;

    let records = rows("command_recorded.json", DOCUMENT);
    let scratch = Scratch::new("tlc-spellings");
    let top = &scratch.0;
    let Invocation { env, .. } = placed(top, &records[0].arguments);
    directory(&top.join("real"));
    symlink(top.join("real"), top.join("link")).unwrap();
    let temporary = top.join("temporary");
    directory(&temporary);
    let jar = top.join("tlc.jar").into_os_string();
    let spelled = |text: &str| top.join(text).into_os_string();
    let dotted = top
        .join("/.".repeat(2100).trim_start_matches('/'))
        .join("temporary");
    assert!(
        dotted.as_os_str().len() > 4096,
        "the raw spelling passes PATH_MAX"
    );
    let tmpdir = |value: OsString| vec![("TMPDIR", value)];
    for (label, output, variables, made) in [
        (
            "absent parents",
            Some(spelled("a/b/out")),
            vec![],
            top.join("a/b/out"),
        ),
        (
            "a trailing slash",
            Some(spelled("slashed/")),
            vec![],
            top.join("slashed"),
        ),
        (
            "dot parts",
            Some(spelled("./dotted/.")),
            vec![],
            top.join("dotted"),
        ),
        (
            "a linked parent",
            Some(spelled("link/out")),
            vec![],
            top.join("real/out"),
        ),
        (
            "a temporary parent with dot parts",
            None,
            tmpdir(spelled("./temporary/./")),
            temporary.clone(),
        ),
        (
            "a temporary parent behind an absent name and `..`",
            None,
            vec![
                ("TMPDIR", spelled("absent/../temporary")),
                ("TEMP", spelled("real")),
            ],
            temporary.clone(),
        ),
        (
            "a temporary parent past PATH_MAX in its raw spelling",
            None,
            tmpdir(dotted.clone().into_os_string()),
            temporary.clone(),
        ),
        (
            "TEMP alone",
            None,
            vec![("TEMP", spelled("temporary/."))],
            temporary.clone(),
        ),
        (
            "TEMP alone past PATH_MAX in its raw spelling",
            None,
            vec![("TEMP", dotted.clone().into_os_string())],
            temporary.clone(),
        ),
        (
            "TMP alone",
            None,
            vec![("TMP", spelled("temporary//"))],
            temporary.clone(),
        ),
        (
            "TMP alone past PATH_MAX in its raw spelling",
            None,
            vec![("TMP", dotted.into_os_string())],
            temporary.clone(),
        ),
    ] {
        let mut env = env.clone();
        env.extend(
            variables
                .into_iter()
                .map(|(name, value)| (name.into(), value)),
        );
        let mut args = vec!["--jar".into(), jar.clone(), "--case".into(), "first".into()];
        let given = output.is_some();
        if let Some(output) = output {
            args.extend(["--output".into(), output]);
        }
        let available = available();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(
            top,
            &args,
            &made_facts(&available, &env),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "{label}: {}", String::from_utf8_lossy(&err));
        let evidence = evidence_of(&out);
        if given {
            assert_eq!(evidence, made, "{label}");
        } else {
            assert_eq!(evidence.parent(), Some(made.as_path()), "{label}");
        }
        let mode = fs::metadata(&evidence).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{label}");
        assert!(evidence.join("results.json").is_file(), "{label}");
    }
    let dotted_jar = top
        .join("/.".repeat(2100).trim_start_matches('/'))
        .join("tlc.jar");
    for (index, (label, given, variables)) in [
        (
            "a --jar with dot parts",
            Some(spelled("./tlc.jar/.")),
            vec![],
        ),
        (
            "a TLA_TOOLS_JAR with a trailing slash",
            None,
            vec![("TLA_TOOLS_JAR", spelled("tlc.jar/"))],
        ),
        (
            "a TLA_TOOLS_JAR past PATH_MAX in its raw spelling",
            None,
            vec![("TLA_TOOLS_JAR", dotted_jar.clone().into_os_string())],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut env = env.clone();
        env.extend(
            variables
                .into_iter()
                .map(|(name, value): (&str, OsString)| (name.into(), value)),
        );
        let output = top.join(format!("jar-{index}"));
        let mut args = vec!["--case".into(), "first".into(), "--output".into()];
        args.push(output.clone().into_os_string());
        if let Some(jar) = given {
            args.extend(["--jar".into(), jar]);
        }
        let available = available();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(
            top,
            &args,
            &made_facts(&available, &env),
            &mut out,
            &mut err,
        );
        assert_eq!(code, 0, "{label}: {}", String::from_utf8_lossy(&err));
        assert_eq!(evidence_of(&out), output, "{label}");
        assert!(output.join("results.json").is_file(), "{label}");
    }
}

/// A umask is process-wide, so the case runs again in a child started after `umask 0`, where each
/// directory mode check can detect excess permissions that the parent's umask could hide.
#[test]
fn one_umask_fixture_holds_module_entries_and_directory_modes() {
    const ROLE: &str = "KESTRIKE_TLC_UMASK_ROLE";
    const TEST: &str = "one_umask_fixture_holds_module_entries_and_directory_modes";
    if crate::restart::started_again(ROLE).is_none() {
        let mut launcher = std::process::Command::new("/bin/sh");
        launcher
            .arg("-c")
            .arg("umask 0 && exec \"$0\" \"$@\"")
            .arg(std::env::current_exe().unwrap());
        crate::restart::rerun(launcher, module_path!(), TEST, ROLE);
        return;
    }
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let fresh = |label: &str| {
        let scratch = Scratch::new(label);
        crate::paths::tests::clear_default_list(&scratch.0);
        let control = scratch.0.join("control");
        DirBuilder::new().mode(0o777).create(&control).unwrap();
        assert_eq!(
            mode(&control),
            0o777,
            "{label}: a control directory keeps 0777"
        );
        scratch
    };
    let records = rows("command_recorded.json", DOCUMENT);
    let available = available();
    for entry in [None, Some("directory"), Some("fifo")] {
        let scratch = fresh("tlc-umask");
        let Invocation { args, env, output } = placed(&scratch.0, &records[0].arguments);
        let extra = scratch.0.join("tla/Extra.tla");
        match entry {
            Some("directory") => directory(&extra),
            Some(_) => crate::red_green::evidence::tests::mkfifo(&extra),
            None => {}
        }
        let mut args = args;
        args.extend(["--case".into(), "first".into()]);
        fs::set_permissions(
            scratch.0.join("tla/Small.tla"),
            fs::Permissions::from_mode(0o604),
        )
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(
            &scratch.0,
            &args,
            &made_facts(&available, &env),
            &mut out,
            &mut err,
        );
        assert_eq!(mode(&output), 0o700, "{entry:?}: the evidence directory");
        assert_eq!(
            mode(&output.join("first")),
            0o700,
            "{entry:?}: the case directory"
        );
        let err = String::from_utf8(err).unwrap();
        if entry.is_some() {
            assert_eq!(
                (code, err.as_str()),
                (1, "tla-check: Extra.tla is no regular file\n")
            );
            assert!(!output.join("first/model.cfg").exists(), "{entry:?}");
        } else {
            assert_eq!(code, 0, "{err}");
            assert_eq!(mode(&output.join("first/Small.tla")), 0o604);
        }
    }
    let scratch = fresh("tlc-umask-temporary");
    let Invocation { mut env, .. } = placed(&scratch.0, &records[0].arguments);
    let temporary = scratch.0.join("temporary");
    directory(&temporary);
    env.push(("TMPDIR".into(), temporary.clone().into_os_string()));
    let args = [
        "--jar".into(),
        scratch.0.join("tlc.jar").into_os_string(),
        "--case".into(),
        "first".into(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(
        &scratch.0,
        &args,
        &made_facts(&available, &env),
        &mut out,
        &mut err,
    );
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
    let evidence = evidence_of(&out);
    assert_eq!(evidence.parent(), Some(temporary.as_path()));
    assert_eq!(mode(&evidence), 0o700, "the temporary evidence directory");
}

#[test]
fn a_manifest_that_is_not_utf8_names_the_manifest() {
    let records = rows("command_recorded.json", DOCUMENT);
    let scratch = Scratch::new("tlc-manifest");
    let Invocation { env, .. } = placed(&scratch.0, &records[0].arguments);
    let jar = scratch.0.join("tlc.jar");
    let mut bytes = fs::read(&jar).unwrap();
    let field = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
    let size = u32::from_le_bytes(bytes[18..22].try_into().unwrap());
    let start = 30 + field(26) + field(28);
    let data = start..start + usize::try_from(size).unwrap();
    let at = bytes[data.clone()]
        .windows(2)
        .position(|pair| pair == [0xc3, 0xa9])
        .expect("the recorded manifest holds a two-byte character");
    bytes[start + at..start + at + 2].copy_from_slice(&[0xff, 0xfe]);
    let crc = super::super::archive::crc32(&bytes[data]).to_le_bytes();
    bytes[14..18].copy_from_slice(&crc);
    let central = bytes
        .windows(4)
        .position(|word| word == b"PK\x01\x02")
        .expect("the jar has a central directory");
    bytes[central + 16..central + 20].copy_from_slice(&crc);
    fs::remove_file(&jar).unwrap();
    new_file(&jar, &bytes).unwrap();
    let cases = available();
    let error = record(&jar, &made_facts(&cases, &env)).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "the jar's manifest is not UTF-8: invalid utf-8 sequence of 1 bytes from index {at}"
        )
    );
    assert_eq!(error.class(), "UnicodeDecodeError");
}

#[test]
fn a_scratch_parent_is_kept_as_written_only_where_its_text_is_one_dot() {
    let here = std::env::current_dir().unwrap().into_os_string();
    let parents = |variables: &[(&str, &str)]| -> Vec<OsString> {
        let environ: Environ = variables
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect();
        scratch_parents(&environ)
            .into_iter()
            .map(PathBuf::into_os_string)
            .collect()
    };
    let fixed = ["/tmp", "/var/tmp", "/usr/tmp"].map(OsString::from);
    let behind = |named: &[&OsStr]| -> Vec<OsString> {
        named
            .iter()
            .map(|parent| parent.to_os_string())
            .chain(fixed.clone())
            .chain([here.clone()])
            .collect()
    };
    assert_eq!(
        parents(&[("TMPDIR", "."), ("TEMP", "/made/../kept/."), ("TMP", "")]),
        behind(&[".".as_ref(), "/kept".as_ref()])
    );
    let long = "./".repeat(2100);
    for spelled in ["./", "./.", ".//", long.as_str()] {
        assert_eq!(
            parents(&[("TMPDIR", spelled)]),
            behind(&[&here]),
            "{} bytes that start {:?}",
            spelled.len(),
            &spelled[..2]
        );
    }
}

#[test]
fn a_failed_draw_and_a_parent_of_taken_names_end_the_search_and_a_refused_parent_passes_to_the_next()
 {
    let parents = || ["/first", "/second", "/third"].map(PathBuf::from);
    let refused = |parent: &Path| {
        let error = io::Error::from_raw_os_error(libc::EACCES);
        temp_dir::TempDirError::Create(crate::ownership::PathError::new(parent, error))
    };
    let mut asked = Vec::new();
    let made = first_made(parents(), |parent| {
        asked.push(parent.to_owned());
        match asked.len() {
            1 => Err(refused(parent)),
            _ => Ok(parent.join("made")),
        }
    });
    assert_eq!(made.unwrap(), Path::new("/second/made"));
    assert_eq!(
        asked,
        parents()[..2],
        "the search ends at its first directory"
    );
    asked.clear();
    let drawn = first_made(parents(), |parent| {
        asked.push(parent.to_owned());
        let refused = io::Error::from_raw_os_error(libc::EIO);
        Err(temp_dir::TempDirError::Random(refused))
    })
    .map_err(unmade)
    .unwrap_err();
    assert_eq!(asked, [Path::new("/first")]);
    assert_eq!(
        (drawn.class(), drawn.to_string().as_str()),
        (
            "OSError",
            "the draw of a temporary name: Input/output error (os error 5)"
        )
    );
    asked.clear();
    let taken = first_made(parents(), |parent| {
        asked.push(parent.to_owned());
        Err(temp_dir::TempDirError::Exhausted)
    })
    .map_err(unmade)
    .unwrap_err();
    assert_eq!(asked, [Path::new("/first")]);
    assert_eq!(
        (taken.class(), taken.to_string().as_str()),
        (
            "OSError",
            "/first: no usable temporary directory name found"
        )
    );
    let none = first_made(parents(), |parent| Err(refused(parent))).unwrap_err();
    assert!(
        matches!(&none, Untaken::Refused(tried) if tried == &parents()),
        "{none:?}"
    );
    let none = unmade(none);
    assert!(matches!(none, RunFailure::Io(_)), "{none:?}");
    assert_eq!(
        (none.class(), none.to_string().as_str()),
        (
            "OSError",
            "No usable temporary directory found in ['/first', '/second', '/third']"
        )
    );
}

#[test]
fn a_failed_read_of_the_jar_names_the_resolved_jar() {
    let records = rows("command_recorded.json", DOCUMENT);
    let scratch = Scratch::new("tlc-jar-read");
    let Invocation { env, output, .. } = placed(&scratch.0, &records[0].arguments);
    let unread = "/proc/self/mem";
    let jar = fs::canonicalize(unread).unwrap();
    let args = ["--jar", unread, "--case", "first", "--output"].map(OsString::from);
    let args = [args.as_slice(), &[output.into_os_string()]].concat();
    let available = available();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(
        &scratch.0,
        &args,
        &made_facts(&available, &env),
        &mut out,
        &mut err,
    );
    let refused = format!(
        "tla-check: {}: Input/output error (os error 5)\n",
        jar.display()
    );
    assert_eq!((code, String::from_utf8(err).unwrap()), (1, refused));
}

fn deep(root: &Path, levels: usize) -> PathBuf {
    (0..levels).fold(root.to_path_buf(), |path, _| path.join("d"))
}

#[test]
fn an_output_behind_nineteen_hundred_absent_ancestors_is_made_on_a_small_stack() {
    let scratch = Scratch::new("tlc-deep");
    let held = File::open(&scratch.0).unwrap();
    let root = PathBuf::from(format!("/proc/self/fd/{}", held.as_raw_fd()));
    let output = deep(&root, 1900);
    assert!(output.as_os_str().len() < 4096);
    let asked = output.clone();
    let made = std::thread::Builder::new()
        .stack_size(128 << 10)
        .spawn(move || created(&asked, 0o700))
        .unwrap()
        .join();
    let stands = output.is_dir();
    let (mut emptied, mut cleaned) = (output.as_path(), true);
    while emptied != root {
        let removed = fs::remove_dir(emptied);
        cleaned &= !removed.is_err_and(|error| error.kind() != io::ErrorKind::NotFound);
        emptied = emptied.parent().unwrap();
    }
    assert!(matches!(made, Ok(Ok(()))), "{made:?}");
    assert!(stands && cleaned, "made {stands}, removed {cleaned}");
}

#[test]
fn an_output_that_steps_back_out_of_a_missing_name_is_refused_and_makes_nothing() {
    let scratch = Scratch::new("tlc-stepped");
    for (spelled, refused_at) in [
        ("b/../b", "b/.."),
        ("a/../b", "a/.."),
        ("a/b/../../c", "a/b/../.."),
        ("a/../b/c", "a/.."),
        ("b/..", "b/.."),
        ("a/b/..", "a/b/.."),
    ] {
        for mode in [0o700, 0o777] {
            let refused = created(&scratch.0.join(spelled), mode).unwrap_err();
            assert_eq!(refused.path(), scratch.0.join(refused_at), "{spelled}");
            assert_eq!(refused.error().kind(), io::ErrorKind::NotFound, "{spelled}");
            assert!(names_in(&scratch.0).is_empty(), "{spelled}");
        }
    }
    directory(&scratch.0.join("a"));
    created(&scratch.0.join("a/../b/c"), 0o700).unwrap();
    assert!(scratch.0.join("b/c").is_dir());
    let taken = created(&scratch.0.join("a/.."), 0o700).unwrap_err();
    assert_eq!(taken.path(), scratch.0.join("a/.."));
    assert_eq!(taken.error().kind(), io::ErrorKind::AlreadyExists);
}

#[test]
fn an_occupied_output_is_refused_at_each_mode() {
    let scratch = Scratch::new("tlc-occupied");
    let file = scratch.0.join("file");
    new_file(&file, b"").unwrap();
    for mode in [0o700, 0o777] {
        for taken in [scratch.0.as_path(), file.as_path()] {
            let refused = created(taken, mode).unwrap_err();
            assert_eq!(refused.path(), taken, "{mode:o}");
            assert_eq!(refused.error().kind(), io::ErrorKind::AlreadyExists);
        }
    }
}

#[test]
fn an_ancestor_that_stands_as_a_directory_is_accepted_and_a_failed_status_read_is_reported() {
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new("tlc-standing");
    let top = &scratch.0;
    let (file, dangling, looped) = (top.join("file"), top.join("dangling"), top.join("loop"));
    new_file(&file, b"").unwrap();
    symlink(top.join("gone"), &dangling).unwrap();
    symlink(&looped, &looped).unwrap();
    let exists = || Err(io::Error::from(io::ErrorKind::AlreadyExists));
    let code = |parent: &Path, made| {
        let refused: PathError = standing(parent, made).unwrap_err();
        assert_eq!(refused.path(), parent);
        refused.error().raw_os_error()
    };
    assert!(standing(top, exists()).is_ok());
    assert!(standing(&file, Ok(())).is_ok());
    assert_eq!(code(&file, exists()), None);
    assert_eq!(code(&dangling, exists()), None);
    assert_eq!(code(&looped, exists()), Some(libc::ELOOP));
    let denied = Err(io::Error::from_raw_os_error(libc::EACCES));
    assert_eq!(code(top, denied), Some(libc::EACCES));
}

thread_local! {
    static ENCODED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn encoded() {
    if let Some(hook) = ENCODED.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

thread_local! {
    static ENCODING: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn encoding() {
    if let Some(hook) = ENCODING.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

thread_local! {
    static CHECKED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn checked() {
    if let Some(hook) = CHECKED.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}

thread_local! {
    static SETTLED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

pub(super) fn settled() {
    if let Some(hook) = SETTLED.with(|slot| slot.borrow_mut().take()) {
        hook();
    }
}
