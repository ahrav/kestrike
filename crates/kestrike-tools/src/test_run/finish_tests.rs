use std::cell::RefCell;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use super::{STREAM_FAILED, finish};
use crate::environ::Environ;
use crate::heap::limited;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::{Host, Request, Run};
use crate::text::Text;

const MESSAGE: &str = "crash: attempt 1 died from signal 11";

fn request(scratch: &Path, name: &str) -> Request {
    Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("cargo"),
        artifacts: scratch.join("artifacts"),
        run_id: Some(Text::from(name)),
        lane: "lane".to_owned(),
    }
}

/// `empty_path` names a directory with no program, so the probes of `open` cannot start.
fn empty_path(scratch: &Path) -> Environ {
    let empty = scratch.join("empty");
    fs::create_dir_all(&empty).expect("the directory is made");
    vec![(OsString::from("PATH"), empty.into_os_string())]
}

fn opened<'a>(
    scratch: &Path,
    name: &str,
    interrupt: &'a Interrupt,
    environ: &'a Environ,
) -> Run<'a> {
    let mut run = Run::new(request(scratch, name), interrupt, environ);
    let host = Host {
        kernel: Text::from("kernel"),
        architecture: Text::from("architecture"),
        processors: Some(2),
        cpu: Text::from("cpu"),
    };
    run.open(&Text::from("fallback"), host)
        .expect("the run opens");
    run
}

fn record(run: &Run<'_>) -> Vec<u8> {
    let mut text = json::indented_by_nonfinite(&Value::Object(run.record().clone()), 2);
    text.push('\n');
    text.into_bytes()
}

fn saved(run: &Run<'_>) -> Option<Vec<u8>> {
    fs::read(run.dir()?.join("artifact.json")).ok()
}

fn announced(run: &Run<'_>) -> Vec<u8> {
    let dir = run.dir().expect("the run has a directory");
    let mut line = b"artifact: ".to_vec();
    line.extend_from_slice(dir.join("artifact.json").as_os_str().as_encoded_bytes());
    line.push(b'\n');
    line
}

/// `Log` appends each write, with the name of its stream, to one shared list.
struct Log<'a> {
    name: &'static str,
    writes: &'a RefCell<Vec<(&'static str, Vec<u8>)>>,
}

impl Write for Log<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.writes.borrow_mut().push((self.name, bytes.to_vec()));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn finished(run: &mut Run<'_>, code: i32, message: &str) -> (i32, Vec<(&'static str, Vec<u8>)>) {
    let writes = RefCell::new(Vec::new());
    let mut out = Log {
        name: "out",
        writes: &writes,
    };
    let mut err = Log {
        name: "err",
        writes: &writes,
    };
    let exit = finish(run, code, &Text::from(message), &mut out, &mut err);
    (exit, writes.into_inner())
}

fn line(text: &str) -> Vec<u8> {
    format!("{text}\n").into_bytes()
}

#[test]
fn an_opened_run_saves_its_ending_then_names_the_record_on_err_and_the_message_on_out() {
    let scratch = Scratch::new("test-run-finish-opened");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "opened", &interrupt, &environ);
    let (exit, writes) = finished(&mut run, 4, MESSAGE);
    assert_eq!(exit, 4);
    assert_eq!(writes, [("err", announced(&run)), ("out", line(MESSAGE))]);
    assert_eq!(
        run.record().get("result"),
        Some(&Value::String(Text::from(MESSAGE)))
    );
    assert_eq!(run.record().get("exit"), Some(&Value::Integer(4u64.into())));
    assert_eq!(saved(&run), Some(record(&run)));
}

/// The `unopened` and `control` runs receive the same exit code and message; only the opened
/// `control` announces its record on `err`.
#[test]
fn a_run_ended_ahead_of_open_saves_nothing_and_writes_the_message_alone() {
    let scratch = Scratch::new("test-run-finish-unopened");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let refused = "rejected input: --attempts must be positive and --watchdog a positive finite \
                   number of seconds";
    let mut unopened = Run::new(request(&scratch.0, "unopened"), &interrupt, &environ);
    let (exit, writes) = finished(&mut unopened, 4, refused);
    assert_eq!((exit, writes), (4, vec![("out", line(refused))]));
    assert_eq!(unopened.dir(), None);
    assert!(!scratch.0.join("artifacts").exists(), "nothing is saved");
    assert_eq!(ending(&unopened), (Value::Integer(4u64.into()), refused));
    let mut control = opened(&scratch.0, "control", &interrupt, &environ);
    let (exit, writes) = finished(&mut control, 4, refused);
    assert_eq!(exit, 4);
    assert_eq!(
        writes,
        [("err", announced(&control)), ("out", line(refused))]
    );
    assert_eq!(saved(&control), Some(record(&control)));
}

/// A directory at `artifact.json` makes the save's open fail with `EISDIR`; with it removed, the same
/// run saves and names its record.
#[test]
fn a_failed_save_rejects_the_run_with_the_fault_and_names_no_record() {
    let scratch = Scratch::new("test-run-finish-unsaved");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "unsaved", &interrupt, &environ);
    let path = run.dir().expect("opened").join("artifact.json");
    fs::remove_file(&path).expect("the record is removed");
    fs::create_dir(&path).expect("a directory takes its name");
    let ended = "not reproduced in 1 attempts";
    let (exit, writes) = finished(&mut run, 0, ended);
    let rejected = format!(
        "rejected input: artifact.json could not be written (save: {}: Is a directory (os error \
         21)); {ended}",
        path.display()
    );
    assert_eq!((exit, writes), (2, vec![("out", line(&rejected))]));
    assert_eq!(run.record().get("exit"), Some(&Value::Integer(0u64.into())));
    assert_eq!(
        run.record().get("result"),
        Some(&Value::String(Text::from(ended)))
    );
    fs::remove_dir(&path).expect("the directory is removed");
    let (exit, writes) = finished(&mut run, 0, ended);
    assert_eq!(exit, 0);
    assert_eq!(writes, [("err", announced(&run)), ("out", line(ended))]);
    assert_eq!(saved(&run), Some(record(&run)));
}

/// Each `é` in `revision` renders as a six-byte escape, so the record exceeds the 2 MiB limit and the
/// save refuses it before it opens `artifact.json`, whose earlier bytes stand.
#[test]
fn a_record_that_does_not_fit_in_memory_rejects_the_run_with_the_save_s_fault() {
    let scratch = Scratch::new("test-run-finish-unfit");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "unfit", &interrupt, &environ);
    let earlier = saved(&run);
    let wide = Text::from("\u{e9}".repeat(400_000));
    run.record_mut().insert("revision", Value::String(wide));
    let path = run.dir().expect("opened").join("artifact.json");
    let (exit, writes) = limited(2 << 20, || finished(&mut run, 1, MESSAGE));
    let rejected = format!(
        "rejected input: artifact.json could not be written (save: {}: the record does not fit in \
         memory); {MESSAGE}",
        path.display()
    );
    assert_eq!((exit, writes), (2, vec![("out", line(&rejected))]));
    assert_eq!(saved(&run), earlier);
}

/// `finish` writes U+D800 and U+DC80 as `\ud800` and `\udc80`, as `backslashreplace` writes a
/// surrogate.
#[test]
fn a_surrogate_of_the_message_is_written_as_its_escape() {
    let scratch = Scratch::new("test-run-finish-surrogate");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = Run::new(request(&scratch.0, "surrogate"), &interrupt, &environ);
    let message = Text::from_code_points([0x61, 0xd800, 0xdc80]).expect("code points");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = finish(&mut run, 2, &message, &mut out, &mut err);
    assert_eq!(
        (exit, out, err),
        (2, b"a\\ud800\\udc80\n".to_vec(), Vec::new())
    );
}

/// `Failing` fails its writes or its flush with `EPIPE`, as a pipe whose reader closed does.
struct Failing {
    write: bool,
    written: Vec<u8>,
}

impl Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.write {
            return Err(io::Error::from_raw_os_error(libc::EPIPE));
        }
        self.written.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(libc::EPIPE))
    }
}

#[test]
fn a_failed_write_or_flush_of_either_stream_exits_120() {
    assert_eq!(STREAM_FAILED, 120);
    let scratch = Scratch::new("test-run-finish-streams");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "streams", &interrupt, &environ);
    let message = Text::from(MESSAGE);
    for write in [true, false] {
        let mut failing = Failing {
            write,
            written: Vec::new(),
        };
        let mut out = Vec::new();
        let exit = finish(&mut run, 4, &message, &mut out, &mut failing);
        assert_eq!((exit, out), (STREAM_FAILED, Vec::new()), "err fails");
        let attempted = if write { Vec::new() } else { announced(&run) };
        assert_eq!(failing.written, attempted);
        let mut failing = Failing {
            write,
            written: Vec::new(),
        };
        let mut err = Vec::new();
        let exit = finish(&mut run, 4, &message, &mut failing, &mut err);
        assert_eq!((exit, err), (STREAM_FAILED, announced(&run)), "out fails");
        let attempted = if write { Vec::new() } else { line(MESSAGE) };
        assert_eq!(failing.written, attempted);
    }
    assert_eq!(saved(&run), Some(record(&run)));
    let mut unopened = Run::new(request(&scratch.0, "unopened"), &interrupt, &environ);
    let mut failing = Failing {
        write: true,
        written: Vec::new(),
    };
    let mut err = Vec::new();
    let exit = finish(&mut unopened, 4, &message, &mut failing, &mut err);
    assert_eq!((exit, err), (STREAM_FAILED, Vec::new()), "an unopened run");
    let path = run.dir().expect("opened").join("artifact.json");
    fs::remove_file(&path).expect("the record is removed");
    fs::create_dir(&path).expect("a directory takes its name");
    let mut failing = Failing {
        write: true,
        written: Vec::new(),
    };
    let mut err = Vec::new();
    let exit = finish(&mut run, 4, &message, &mut failing, &mut err);
    assert_eq!((exit, err), (STREAM_FAILED, Vec::new()), "a failed save");
}

/// `Recording` records SIGTERM in the run's interrupt at each write, while `finish` runs.
struct Recording<'a> {
    interrupt: &'a Interrupt,
    written: Vec<u8>,
}

impl Write for Recording<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.interrupt.record(libc::SIGTERM);
        self.written.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_signal_recorded_while_finish_runs_changes_neither_the_record_nor_the_lines_nor_the_exit() {
    let scratch = Scratch::new("test-run-finish-signal");
    let (quiet, interrupt) = (Interrupt::new(), Interrupt::new());
    let environ = empty_path(&scratch.0);
    let mut plain = opened(&scratch.0, "run", &quiet, &environ);
    let (exit, writes) = finished(&mut plain, 6, "watchdog expiry");
    let plain_saved = saved(&plain);
    fs::remove_dir_all(scratch.0.join("artifacts")).expect("the first run is removed");
    let mut run = opened(&scratch.0, "run", &interrupt, &environ);
    let mut err = Recording {
        interrupt: &interrupt,
        written: Vec::new(),
    };
    let mut out = Vec::new();
    let signalled = finish(
        &mut run,
        6,
        &Text::from("watchdog expiry"),
        &mut out,
        &mut err,
    );
    assert_eq!(interrupt.recorded(), Some(libc::SIGTERM));
    assert_eq!(signalled, exit);
    assert_eq!(
        vec![("err", err.written), ("out", out)],
        writes,
        "the same lines"
    );
    assert_eq!(run.dir(), plain.dir());
    assert_eq!(saved(&run), plain_saved);
    fs::remove_dir_all(scratch.0.join("artifacts")).expect("the second run is removed");
    let early = Interrupt::new();
    early.record(libc::SIGTERM);
    let mut before = opened(&scratch.0, "run", &early, &environ);
    let (exit_before, writes_before) = finished(&mut before, 6, "watchdog expiry");
    assert_eq!((exit_before, writes_before), (exit, writes));
    assert_eq!(saved(&before), plain_saved);
}

#[test]
fn a_second_finish_saves_the_record_and_writes_the_lines_again() {
    let scratch = Scratch::new("test-run-finish-twice");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "twice", &interrupt, &environ);
    let (first, _) = finished(&mut run, 1, "reproduced: reproduced on attempt 1");
    assert_eq!(
        ending(&run),
        (
            Value::Integer(1u64.into()),
            "reproduced: reproduced on attempt 1"
        )
    );
    let earlier = saved(&run);
    let (second, writes) = finished(&mut run, 5, "interruption: interrupted by signal 2");
    assert_eq!((first, second), (1, 5));
    assert_eq!(
        writes,
        [
            ("err", announced(&run)),
            ("out", line("interruption: interrupted by signal 2"))
        ]
    );
    assert_eq!(
        ending(&run),
        (
            Value::Integer(5u64.into()),
            "interruption: interrupted by signal 2"
        )
    );
    assert_ne!(saved(&run), earlier);
    assert_eq!(saved(&run), Some(record(&run)));
}

fn ending<'a>(run: &'a Run<'_>) -> (Value, &'a str) {
    let exit = run.record().get("exit").cloned().expect("the exit stands");
    let Some(Value::String(result)) = run.record().get("result") else {
        panic!("the result is a text");
    };
    (
        exit,
        result.to_str().expect("the result holds no surrogate"),
    )
}

struct Snapshot {
    path: std::path::PathBuf,
    seen: Option<Vec<u8>>,
}

impl Write for Snapshot {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.seen.is_none() {
            self.seen = Some(fs::read(&self.path).expect("the record reads"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_record_holds_the_ending_when_the_first_byte_of_the_announcement_is_written() {
    let scratch = Scratch::new("test-run-finish-snapshot");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut run = opened(&scratch.0, "snapshot", &interrupt, &environ);
    let opened = saved(&run);
    let mut err = Snapshot {
        path: run.dir().expect("opened").join("artifact.json"),
        seen: None,
    };
    let mut out = Vec::new();
    let exit = finish(&mut run, 4, &Text::from(MESSAGE), &mut out, &mut err);
    assert_eq!((exit, out), (4, line(MESSAGE)));
    assert_eq!(ending(&run), (Value::Integer(4u64.into()), MESSAGE));
    assert_eq!(err.seen, Some(record(&run)));
    assert_ne!(err.seen, opened);
}

#[test]
fn a_path_byte_outside_utf_8_is_escaped_on_err_and_a_control_character_stands_on_out() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("test-run-finish-bytes");
    let interrupt = Interrupt::new();
    let environ = empty_path(&scratch.0);
    let mut request = request(&scratch.0, "bytes");
    request.artifacts = scratch.0.join(std::ffi::OsStr::from_bytes(b"art\xff"));
    let mut run = Run::new(request, &interrupt, &environ);
    let host = Host {
        kernel: Text::from("kernel"),
        architecture: Text::from("architecture"),
        processors: Some(2),
        cpu: Text::from("cpu"),
    };
    run.open(&Text::from("fallback"), host)
        .expect("the run opens");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = finish(&mut run, 4, &Text::from("a\tb\u{1b}c"), &mut out, &mut err);
    let mut announced = b"artifact: ".to_vec();
    announced.extend_from_slice(scratch.0.as_os_str().as_bytes());
    announced.extend_from_slice(b"/art\\udcff/bytes-1-lane/artifact.json\n");
    assert_eq!((exit, out), (4, b"a\tb\x1bc\n".to_vec()));
    assert_eq!(err, announced);
}
