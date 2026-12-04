//! The cases replay the rows of `channel_recorded.json`, which hold the exchanges and the acks bytes
//! that `scripts/hardware-lane.py` gave over a pipe pair, on [`Bridge::run`] over a pipe pair, and
//! open and end channels over their FIFOs. A recorded answer and the `silent` mode run the test
//! executable under the controller role of `close_tests.rs`; another mode names a path to start.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::{Bridge, Channel, Files, checked, made};
use crate::environ::{self, Environ};
use crate::hardware_host::{Clocks, System};
use crate::hardware_lane::CHANNEL;
use crate::hardware_run::close::tests::{Asking, agrees, asking, until};
use crate::hardware_run::lane::tests::role;
use crate::hardware_run::{Case, Controller, Error, Role};
use crate::host_stop::{Interrupted, Record};
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const ENDPOINT: &str = "/srv/kestrike/mappings.json";
const REQUEST: &str = "contain /srv/kestrike/mappings.json\n";

fn owner() -> Role {
    role("owner", "{}")
}

fn case() -> Case {
    let Value::Object(case) = json::parse(r#"{"id": "the::case", "deadline": 60}"#).expect("JSON")
    else {
        panic!("a case is an object");
    };
    Case::new(&case).expect("the case is admitted")
}

fn proof(endpoint: &str, end: &str, left_out: &str) -> String {
    ["fenced", "device contained", "host contained", "contained"]
        .into_iter()
        .filter(|word| *word != left_out)
        .map(|word| format!("{word} {endpoint}{end}"))
        .collect()
}

/// `controller` gives the role's mode `answer` the bytes and the exit code of the recorded
/// stand-in `mode`, through the files `answer` and `code` of the role's directory.
fn controller(scratch: &Path, mode: &str, seconds: f64) -> (Controller, Option<Asking>) {
    let answer = match mode {
        "proves" => Some((proof(ENDPOINT, "\n", ""), 0)),
        "short" => Some((proof(ENDPOINT, "\n", "host contained"), 0)),
        "no-bare" => Some((proof(ENDPOINT, "\n", "contained"), 0)),
        "no-fenced" => Some((proof(ENDPOINT, "\n", "fenced"), 0)),
        "no-device" => Some((proof(ENDPOINT, "\n", "device contained"), 0)),
        "other-endpoint" => Some((proof("/srv/other.json", "\n", ""), 0)),
        "exit-3" => Some((proof(ENDPOINT, "\n", ""), 3)),
        "crlf" => Some((proof(ENDPOINT, "\r\n", ""), 0)),
        "silent" => None,
        path if path.starts_with('/') => {
            let controller = Controller::new(&Text::from(path), seconds).expect("the words");
            return (controller, None);
        }
        other => panic!("no controller stand-in {other}"),
    };
    let asked = asking(
        scratch,
        if answer.is_some() { "answer" } else { mode },
        seconds,
    );
    if let Some((answer, code)) = answer {
        fs::write(asked.directory.join("answer"), answer).expect("the answer is written");
        fs::write(asked.directory.join("code"), code.to_string()).expect("the code is written");
    }
    (asked.controller.clone(), Some(asked))
}

fn bytes_of(text: &Text) -> Vec<u8> {
    text.code_points()
        .map(|code| u8::try_from(code).expect("a recorded byte is a code point below 256"))
        .collect()
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.to_string()),
        _ => None,
    }
}

fn unread(file: &impl AsRawFd) -> usize {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes one `c_int` into `count`, which lives past the call; the descriptor
    // is borrowed from `file` for the call.
    let got = unsafe { libc::ioctl(file.as_raw_fd(), libc::FIONREAD, &raw mut count) };
    assert_eq!(got, 0, "FIONREAD: {}", io::Error::last_os_error());
    usize::try_from(count).expect("a count of 0 or more")
}

/// `keys` lists each exchange's member names in their order, which a receipt's bytes follow.
fn keys(exchanges: &Value) -> Vec<Vec<String>> {
    let Value::Array(exchanges) = exchanges else {
        panic!("the exchanges are a list: {exchanges:?}");
    };
    exchanges
        .iter()
        .map(|exchange| match exchange {
            Value::Object(exchange) => exchange.iter().map(|(key, _)| key.to_string()).collect(),
            other => panic!("an exchange is an object: {other:?}"),
        })
        .collect()
}

/// `strays` lists the children of this process whose environment names `directory` as the
/// controller role's directory. It finds a live child before the child's first write by matching
/// the role in `/proc/<pid>/environ`.
fn strays(directory: &Path) -> Vec<String> {
    let own = std::process::id().to_string();
    let mut role = b"KESTRIKE_TOOLS_HARDWARE_CLOSE_ROLE=".to_vec();
    role.extend_from_slice(directory.as_os_str().as_encoded_bytes());
    role.push(0);
    let Ok(listed) = fs::read_dir("/proc") else {
        panic!("the process table lists");
    };
    listed
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|pid| pid.bytes().all(|byte| byte.is_ascii_digit()))
        .filter(|pid| {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let parent = stat
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.split(' ').nth(1));
            let environ = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
            parent == Some(own.as_str()) && environ.windows(role.len()).any(|window| window == role)
        })
        .collect()
}

fn only_exchange(entry: &Object) -> Object {
    match entry.get("channel") {
        Some(Value::Array(exchanges)) => match exchanges.as_slice() {
            [Value::Object(exchange)] => exchange.clone(),
            other => panic!("one exchange: {other:?}"),
        },
        other => panic!("the entry holds its channel: {other:?}"),
    }
}

fn rows() -> Vec<Object> {
    let document = json::parse(include_str!("channel_recorded.json")).expect("the rows are JSON");
    let Value::Object(document) = document else {
        panic!("the recorded file is an object");
    };
    let Some(Value::Array(rows)) = document.get("rows") else {
        panic!("the recorded file holds rows");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row is an object, not {other:?}"),
        })
        .collect()
}

/// `bridged` writes `frames` into a pipe, runs [`Bridge::run`] on a thread of its own over it, and
/// sets the flag once the thread has read every byte or has ended. `flag_first` sets the flag before
/// the thread starts. The pipe's write end stays open until the join, as the lane's own descriptor
/// keeps a FIFO's. It returns the exchanges, the thread's error and the bytes of the acks pipe.
fn bridged<K: Clocks + Send + 'static>(
    bridge: Bridge<K>,
    frames: &[u8],
    flag_first: bool,
) -> (Vec<Value>, Option<Error>, Vec<u8>) {
    let (reader, mut writer) = io::pipe().expect("the requests pipe");
    let (mut acks_reader, acks_writer) = io::pipe().expect("the acks pipe");
    writer.write_all(frames).expect("the frames are written");
    let requests = File::from(OwnedFd::from(reader));
    let acks = File::from(OwnedFd::from(acks_writer));
    let done = Arc::new(AtomicBool::new(flag_first));
    let flag = Arc::clone(&done);
    let thread = thread::spawn(move || bridge.run(&requests, &acks, &flag));
    until("the thread read every frame or ended", || {
        unread(&writer) == 0 || thread.is_finished()
    });
    done.store(true, Ordering::Release);
    until("the thread ended", || thread.is_finished());
    let bridged = thread.join().expect("the thread returns");
    drop(writer);
    let mut written = Vec::new();
    acks_reader
        .read_to_end(&mut written)
        .expect("the acks pipe reads");
    (bridged.exchanges, bridged.error, written)
}

/// With the acks pipe's read end closed ahead of the start, the acknowledgement's write fails with
/// `BrokenPipe`: the relay ends with that error, and its exchange holds the controller's answer and
/// `acknowledged` false. The arm whose read end stays open is acknowledged.
#[test]
fn a_failed_acknowledgement_leaves_its_exchange_unacknowledged() {
    for reader_open in [false, true] {
        let scratch = Scratch::new("channel-ack");
        let (controller, _asked) = controller(&scratch.0, "proves", 30.0);
        let bridge = Bridge {
            role: owner(),
            case: Text::from("the::case"),
            endpoint: Some(Text::from(ENDPOINT)),
            controller,
            clocks: System,
            streams: ["case.stdout", "case.stderr"].map(|stream| scratch.0.join(stream)),
        };
        let (reader, mut writer) = io::pipe().expect("the requests pipe");
        let (acks_reader, acks_writer) = io::pipe().expect("the acks pipe");
        let kept = reader_open.then_some(acks_reader);
        writer
            .write_all(REQUEST.as_bytes())
            .expect("the request is written");
        let requests = File::from(OwnedFd::from(reader));
        let acks = File::from(OwnedFd::from(acks_writer));
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let thread = thread::spawn(move || bridge.run(&requests, &acks, &flag));
        until("the thread read the request", || unread(&writer) == 0);
        done.store(true, Ordering::Release);
        until("the thread ended", || thread.is_finished());
        let bridged = thread.join().expect("the thread returns");
        drop(kept);
        let [Value::Object(exchange)] = bridged.exchanges.as_slice() else {
            panic!("{reader_open}: one exchange: {:?}", bridged.exchanges);
        };
        let answer = exchange.get("answer").and_then(text_of).unwrap_or_default();
        assert!(answer.starts_with("exit 0: "), "{reader_open}: {answer}");
        let acknowledged = exchange.get("acknowledged");
        assert_eq!(
            acknowledged,
            Some(&Value::Bool(reader_open)),
            "{reader_open}"
        );
        match (reader_open, bridged.error) {
            (false, Some(Error::Channel(error))) => {
                assert_eq!(error.kind(), io::ErrorKind::BrokenPipe, "{error}");
            }
            (true, None) => {}
            (reader_open, error) => panic!("{reader_open}: {error:?}"),
        }
    }
}

/// Each row of `channel_recorded.json`: the frames, the endpoint, the controller stand-in and the
/// case's two output files the script was given, and the exchanges, the acks bytes and the request
/// the stand-in recorded. A failed start's sentence agrees with the script's by the part ahead of
/// Python's `[Errno`.
#[test]
fn every_recorded_row_gives_the_script_s_exchanges_and_acks_bytes() {
    for row in rows() {
        let member = |name: &str| row.get(name).cloned().unwrap_or(Value::Null);
        let name = text_of(&member("name")).expect("a row is named");
        let scratch = Scratch::new("channel-row");
        let streams = ["case.stdout", "case.stderr"].map(|stream| scratch.0.join(stream));
        if let Value::Array(texts) = member("streams") {
            for (path, text) in streams.iter().zip(&texts) {
                if let Some(text) = text_of(text) {
                    fs::write(path, text).expect("a stream is written");
                }
            }
        }
        let Value::Float(seconds) = member("seconds") else {
            panic!("{name}: a row holds its window");
        };
        let mode = text_of(&member("controller")).expect("a row names its controller");
        let (controller, asked) = controller(&scratch.0, &mode, seconds);
        let endpoint = text_of(&member("endpoint")).map(Text::from);
        let bridge = Bridge {
            role: owner(),
            case: Text::from("the::case"),
            endpoint,
            controller,
            clocks: System,
            streams,
        };
        let Value::String(frames) = member("frames") else {
            panic!("{name}: a row holds its frames");
        };
        let flag_first = member("flag_first") == Value::Bool(true);
        let (exchanges, error, acks) = bridged(bridge, &bytes_of(&frames), flag_first);
        assert!(error.is_none(), "{name}: {error:?}");
        let exchanges = Value::Array(exchanges);
        assert!(
            agrees(&exchanges, &member("exchanges")),
            "{name}: {exchanges:?}"
        );
        assert_eq!(keys(&exchanges), keys(&member("exchanges")), "{name}");
        let Value::String(recorded) = member("acks") else {
            panic!("{name}: a row holds its acks bytes");
        };
        assert_eq!(acks, bytes_of(&recorded), "{name}");
        let request = asked
            .as_ref()
            .and_then(|asked| fs::read_to_string(asked.directory.join("asked")).ok());
        assert_eq!(request, text_of(&member("asked")), "{name}");
    }
}

struct Open {
    scratch: Scratch,
    stdout: PathBuf,
    stderr: PathBuf,
    controller: Controller,
    asked: Option<Asking>,
    environ: Environ,
    entry: Object,
}

impl Open {
    fn new(mode: &str, seconds: f64) -> Self {
        let scratch = Scratch::new("channel-open");
        let (stdout, stderr) = (scratch.0.join("case.stdout"), scratch.0.join("case.stderr"));
        let (controller, asked) = controller(&scratch.0, mode, seconds);
        let environ = vec![("PATH".into(), "/usr/bin:/bin".into())];
        let inputs =
            format!(r#"{{"id": "the::case", "inputs": {{"KESTRIKE_MAPPINGS": "{ENDPOINT}"}}}}"#);
        let Value::Object(entry) = json::parse(&inputs).expect("JSON") else {
            panic!("an entry is an object");
        };
        Self {
            scratch,
            stdout,
            stderr,
            controller,
            asked,
            environ,
            entry,
        }
    }

    fn open<K: Clocks + Send + 'static>(&mut self, clocks: K) -> Result<Channel, Error> {
        let files = Files {
            directory: &self.scratch.0,
            stdout: &self.stdout,
            stderr: &self.stderr,
        };
        let controller = self.controller.clone();
        let (environ, entry) = (&mut self.environ, &mut self.entry);
        Channel::open(
            &owner(),
            &case(),
            &files,
            controller,
            clocks,
            environ,
            entry,
        )
    }

    fn fifo(&self, suffix: &str) -> PathBuf {
        self.scratch.0.join(format!("the-case.{suffix}"))
    }

    /// `sent` writes `bytes` into the requests FIFO as a case does and returns once the channel's
    /// thread has read them all.
    fn sent(&self, bytes: &[u8]) {
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .open(self.fifo("requests"))
            .expect("the requests FIFO opens");
        writer.write_all(bytes).expect("the request is written");
        until("the thread read the request", || unread(&writer) == 0);
    }

    fn controller_pid(&self) -> Option<String> {
        let asked = self.asked.as_ref()?;
        fs::read_to_string(asked.directory.join("pid")).ok()
    }

    /// `left` asserts that both FIFOs are gone, that no descriptor of this process names either, and,
    /// when `self.asked` is `Some(asked)`, that `strays(&asked.directory)` returns an empty vector. A
    /// recorded controller PID fails the check if it still names a child of this process, an
    /// unreaped child included.
    fn left(&self) {
        for suffix in ["requests", "acks"] {
            let path = self.fifo(suffix);
            let status = fs::symlink_metadata(&path);
            assert!(status.is_err(), "{} stands: {status:?}", path.display());
            assert_eq!(descriptors(&path), 0, "{}", path.display());
        }
        if let Some(asked) = &self.asked {
            assert_eq!(strays(&asked.directory), Vec::<String>::new());
        }
        if let Some(pid) = self.controller_pid() {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
            let parent = stat
                .rsplit_once(") ")
                .and_then(|(_, rest)| rest.split(' ').nth(1));
            let own = std::process::id().to_string();
            assert_ne!(parent, Some(own.as_str()), "the controller {pid} is held");
        }
    }
}

fn descriptors(path: &Path) -> usize {
    let deleted = format!("{} (deleted)", path.display());
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| fs::read_link(entry.ok()?.path()).ok())
        .filter(|link| link == path || link.as_os_str() == deleted.as_str())
        .count()
}

/// `flags_of` reads the `flags` line of `/proc/self/fdinfo` for each descriptor that names `path`.
fn flags_of(path: &Path) -> Vec<libc::c_int> {
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            (fs::read_link(entry.path()).ok()? == path).then_some(entry.file_name())
        })
        .filter_map(|fd| {
            let fd = fd.into_string().ok()?;
            let info = fs::read_to_string(format!("/proc/self/fdinfo/{fd}")).ok()?;
            let line = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
            libc::c_int::from_str_radix(line.trim(), 8).ok()
        })
        .collect()
}

#[test]
fn a_request_through_the_fifo_is_acknowledged_and_the_end_leaves_nothing() {
    let mut open = Open::new("proves", 30.0);
    let channel = open.open(System).expect("the channel opens");
    fs::write(&open.stdout, "census ready\n").expect("the output is written");
    let [requests, acks] = ["requests", "acks"].map(|suffix| open.fifo(suffix));
    for path in [&requests, &acks] {
        let status = fs::symlink_metadata(path).expect("the FIFO stands");
        assert!(status.file_type().is_fifo(), "{}", path.display());
        let mode = status.permissions().mode() & 0o7777;
        assert_eq!(mode, 0o600, "{}", path.display());
        assert_eq!(descriptors(path), 1, "{}", path.display());
        let flags = flags_of(path);
        assert_eq!(flags.len(), 1, "{}", path.display());
        assert_eq!(
            flags[0] & libc::O_ACCMODE,
            libc::O_RDWR,
            "{}",
            path.display()
        );
        assert_eq!(flags[0] & libc::O_NONBLOCK, 0, "{}", path.display());
    }
    let named = |name: &str| environ::get(&open.environ, name).map(PathBuf::from);
    assert_eq!(
        named("KESTRIKE_CONTROLLER_REQUESTS"),
        Some(requests.clone())
    );
    assert_eq!(named("KESTRIKE_CONTROLLER_ACKS"), Some(acks.clone()));
    let Some(Value::Object(inputs)) = open.entry.get("inputs") else {
        panic!("the entry holds its inputs");
    };
    let names: Vec<String> = inputs.iter().map(|(name, _)| name.to_string()).collect();
    let order = [
        "KESTRIKE_MAPPINGS",
        "KESTRIKE_CONTROLLER_REQUESTS",
        "KESTRIKE_CONTROLLER_ACKS",
    ];
    assert_eq!(names, order);
    let path = |name: &str| inputs.get(name).and_then(text_of).map(PathBuf::from);
    assert_eq!(path("KESTRIKE_CONTROLLER_REQUESTS"), Some(requests.clone()));
    assert_eq!(path("KESTRIKE_CONTROLLER_ACKS"), Some(acks.clone()));
    assert_eq!(open.entry.get("channel"), Some(&Value::Array(Vec::new())));

    let mut reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&acks)
        .expect("the acks FIFO opens");
    open.sent(REQUEST.as_bytes());
    until("the acknowledgement", || unread(&reader) > 0);
    let mut acknowledged = vec![0; 128];
    let read = reader
        .read(&mut acknowledged)
        .expect("the acknowledgement reads");
    assert_eq!(
        acknowledged[..read],
        *format!("contained {ENDPOINT}\n").as_bytes()
    );
    drop(reader);

    let closed = channel.end(&mut open.entry);
    assert!(
        closed.relay.is_none() && closed.closing.is_none(),
        "{closed:?}"
    );
    let exchange = only_exchange(&open.entry);
    assert_eq!(
        exchange.get("request").and_then(text_of),
        Some(REQUEST.trim_end().to_owned())
    );
    let census = Value::Array(vec![Value::String(Text::from("census ready"))]);
    assert_eq!(exchange.get("census"), Some(&census));
    assert_eq!(exchange.get("acknowledged"), Some(&Value::Bool(true)));
    assert!(open.controller_pid().is_some(), "the controller ran");
    open.left();
}

/// `open` returns `EEXIST` and keeps the plant when either FIFO's path holds a regular file or a
/// link to a missing target, which stays missing. If the acks path is taken, `open` removes the
/// requests FIFO it created earlier.
#[test]
fn a_taken_name_of_either_fifo_ends_the_open_with_a_fault() {
    let plants = [
        Some(("requests", false)),
        Some(("acks", false)),
        Some(("requests", true)),
        Some(("acks", true)),
        None,
    ];
    for plant in plants {
        let mut open = Open::new("/nonexistent/controller", 30.0);
        let target = open.scratch.0.join("target");
        if let Some((suffix, link)) = plant {
            if link {
                std::os::unix::fs::symlink(&target, open.fifo(suffix)).expect("the link");
            } else {
                fs::write(open.fifo(suffix), "planted").expect("the name is planted");
            }
        }
        let (environ, entry) = (open.environ.clone(), open.entry.clone());
        match (plant, open.open(System)) {
            (Some((suffix, link)), Err(Error::Channel(error))) => {
                let kind = error.kind();
                assert_eq!(kind, io::ErrorKind::AlreadyExists, "{plant:?}: {error}");
                let planted = fs::symlink_metadata(open.fifo(suffix)).expect("the plant");
                assert_eq!(planted.file_type().is_symlink(), link, "{plant:?}");
                if !link {
                    let text = fs::read_to_string(open.fifo(suffix)).expect("the plant reads");
                    assert_eq!(text, "planted", "{plant:?}");
                }
                assert!(fs::symlink_metadata(&target).is_err(), "{plant:?}");
                let other = [("requests", "acks"), ("acks", "requests")]
                    .into_iter()
                    .find_map(|(taken, other)| (taken == suffix).then_some(other))
                    .expect("a suffix");
                assert!(fs::symlink_metadata(open.fifo(other)).is_err(), "{plant:?}");
                assert_eq!(descriptors(&open.fifo(other)), 0, "{plant:?}");
                assert_eq!(
                    (&open.environ, &open.entry),
                    (&environ, &entry),
                    "{plant:?}"
                );
            }
            (None, Ok(channel)) => {
                for suffix in ["requests", "acks"] {
                    let status = fs::symlink_metadata(open.fifo(suffix)).expect("a FIFO");
                    assert!(status.file_type().is_fifo(), "{suffix}");
                }
                let closed = channel.end(&mut open.entry);
                assert!(
                    closed.relay.is_none() && closed.closing.is_none(),
                    "{closed:?}"
                );
                open.left();
            }
            (plant, opened) => panic!("{plant:?}: {opened:?}"),
        }
    }
}

#[test]
fn a_descriptor_whose_status_names_another_kind_of_file_is_refused() {
    let scratch = Scratch::new("channel-status");
    let regular = scratch.0.join("regular");
    fs::write(&regular, "").expect("the file is written");
    let opened = |path: &Path| {
        let file = fs::OpenOptions::new().read(true).write(true).open(path);
        checked(file.expect("the file opens"))
    };
    let refused = opened(&regular).expect_err("a regular file is refused");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(refused.to_string(), "the opened file is no FIFO");
    let fifo = scratch.0.join("fifo");
    made(&fifo).expect("the FIFO is made");
    let file = opened(&fifo).expect("a FIFO is taken");
    assert!(file.metadata().expect("a status").file_type().is_fifo());
}

#[test]
fn an_entry_whose_inputs_is_no_object_is_refused_before_any_fifo() {
    let arms = [
        Some(Value::Array(Vec::new())),
        Some(Value::Object(Object::new())),
        None,
    ];
    for inputs in arms {
        let mut open = Open::new("/nonexistent/controller", 30.0);
        match &inputs {
            Some(inputs) => open.entry.insert("inputs", inputs.clone()),
            None => drop(open.entry.remove("inputs")),
        }
        let opened = open.open(System);
        let made =
            ["requests", "acks"].map(|suffix| fs::symlink_metadata(open.fifo(suffix)).is_ok());
        match (&inputs, opened) {
            (Some(Value::Array(_)), Err(Error::Channel(error))) => {
                assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
                assert_eq!(made, [false, false]);
            }
            (Some(Value::Object(_)) | None, Ok(channel)) => {
                assert_eq!(made, [true, true], "{inputs:?}");
                open.sent(REQUEST.as_bytes());
                let closed = channel.end(&mut open.entry);
                assert!(
                    closed.relay.is_none() && closed.closing.is_none(),
                    "{closed:?}"
                );
                let answer = only_exchange(&open.entry).get("answer").and_then(text_of);
                let other = "not relayed: endpoint is not KESTRIKE_MAPPINGS";
                assert_eq!(answer.as_deref(), Some(other), "{inputs:?}");
                let Some(Value::Object(given)) = open.entry.get("inputs") else {
                    panic!("{inputs:?}: the entry holds its inputs");
                };
                let names: Vec<String> = given.iter().map(|(name, _)| name.to_string()).collect();
                assert_eq!(names, CHANNEL, "{inputs:?}");
                open.left();
            }
            (inputs, opened) => panic!("{inputs:?}: {opened:?}"),
        }
    }
}

/// Every reading of `Broken`'s monotonic clock fails, so the controller's window cannot start.
struct Broken;

impl Clocks for Broken {
    fn monotonic_ns(&self) -> io::Result<u64> {
        Err(io::Error::other("the clock is broken"))
    }

    fn wall(&self) -> f64 {
        0.0
    }

    fn sleep(&mut self, _: &mut Record<'_>, _: Duration) -> Result<(), Interrupted> {
        Ok(())
    }
}

/// Only the thread's clock differs between the arms. With `Broken`, [`ask`] fails after the
/// controller starts; the relay returns the clock error and leaves the exchange unanswered. With
/// `System`, the exchange records an answer and an acknowledgement for the same request.
///
/// [`ask`]: crate::hardware_run::ask
#[test]
fn an_error_on_the_thread_ends_the_relay_with_its_exchange_unanswered() {
    fn ended<K: Clocks + Send + 'static>(clocks: K) -> (Open, Option<Error>) {
        let mut open = Open::new("proves", 30.0);
        let channel = open.open(clocks).expect("the channel opens");
        open.sent(REQUEST.as_bytes());
        let closed = channel.end(&mut open.entry);
        assert!(closed.closing.is_none(), "{closed:?}");
        open.left();
        (open, closed.relay)
    }
    let (broken, error) = ended(Broken);
    assert!(matches!(error, Some(Error::Clock(_))), "{error:?}");
    let unanswered = only_exchange(&broken.entry);
    assert_eq!(unanswered.get("answer"), None, "{unanswered:?}");
    assert_eq!(unanswered.get("acknowledged"), Some(&Value::Bool(false)));
    let (system, error) = ended(System);
    assert!(error.is_none(), "{error:?}");
    let answered = only_exchange(&system.entry);
    assert!(answered.get("answer").is_some(), "{answered:?}");
    assert_eq!(answered.get("acknowledged"), Some(&Value::Bool(true)));
}

/// When the block returns early or unwinds with a call to a silent controller in flight, the
/// channel joins its thread before the drop returns. Before the drop, the controller process exists
/// and each FIFO has one open descriptor.
#[test]
fn an_early_return_and_an_unwinding_close_the_channel_with_a_call_in_flight() {
    for unwinding in [false, true] {
        let mut open = Open::new("silent", 0.5);
        let block = |open: &mut Open| -> Result<(), Error> {
            let _channel = open.open(System)?;
            open.sent(REQUEST.as_bytes());
            until("the controller started", || open.controller_pid().is_some());
            let asked = open.asked.as_ref().expect("the controller's role");
            assert_eq!(strays(&asked.directory).len(), 1, "the controller runs");
            for suffix in ["requests", "acks"] {
                assert_eq!(descriptors(&open.fifo(suffix)), 1, "{suffix}");
            }
            if unwinding {
                panic!("the block unwinds");
            }
            Err(Error::Entry)
        };
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| block(&mut open)));
        match (unwinding, ended) {
            (false, Ok(Err(Error::Entry))) | (true, Err(_)) => open.left(),
            (unwinding, ended) => panic!("{unwinding}: {ended:?}"),
        }
    }
}

/// When the controller stays silent, `end` returns no error and records `no answer within 1.0 s`
/// in the exchange; it finishes in less than 12 s with a 1 s window.
#[test]
fn the_end_waits_out_a_call_in_flight_within_the_window() {
    let mut open = Open::new("silent", 1.0);
    let channel = open.open(System).expect("the channel opens");
    open.sent(REQUEST.as_bytes());
    until("the controller started", || open.controller_pid().is_some());
    let begun = Instant::now();
    let mut entry = open.entry.clone();
    let ending = thread::spawn(move || {
        let closed = channel.end(&mut entry);
        (closed, entry)
    });
    until("the end returned", || ending.is_finished());
    let waited = begun.elapsed();
    let (closed, entry) = ending.join().expect("the end returns");
    open.entry = entry;
    assert!(
        closed.relay.is_none() && closed.closing.is_none(),
        "{closed:?}"
    );
    assert!(waited < Duration::from_secs(12), "{waited:?}");
    let answer = only_exchange(&open.entry).get("answer").and_then(text_of);
    assert_eq!(answer.as_deref(), Some("no answer within 1.0 s"));
    open.left();
}

#[test]
fn a_failed_removal_is_reported_behind_every_close_and_the_record() {
    for removed in [true, false] {
        let mut open = Open::new("proves", 30.0);
        let channel = open.open(System).expect("the channel opens");
        open.sent(REQUEST.as_bytes());
        if removed {
            for suffix in ["requests", "acks"] {
                fs::remove_file(open.fifo(suffix)).expect("the FIFO is removed");
            }
        }
        let closed = channel.end(&mut open.entry);
        assert!(closed.relay.is_none(), "{closed:?}");
        match (removed, closed.closing) {
            (true, Some(Error::Channel(error))) => {
                assert_eq!(error.kind(), io::ErrorKind::NotFound, "{error}");
                let acks = open.fifo("acks").display().to_string();
                assert!(error.to_string().starts_with(&acks), "{error}");
            }
            (false, None) => {}
            (removed, closing) => panic!("{removed}: {closing:?}"),
        }
        let acknowledged = only_exchange(&open.entry).get("acknowledged").cloned();
        assert_eq!(acknowledged, Some(Value::Bool(true)));
        open.left();
    }
}
