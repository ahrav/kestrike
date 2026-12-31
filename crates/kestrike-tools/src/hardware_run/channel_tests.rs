//! Each case opens a channel on its own lane in its own scratch directory, writes the case's end
//! of the requests FIFO, and starts its controller as the test executable in the role of the
//! controller cases.

use std::ffi::OsString;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};

use super::*;
use crate::hardware_host::System;
use crate::hardware_run::controller::tests::{Standin, group_of, marker, until};
use crate::hardware_run::lane::tests::{Place, case, lane_in, role};
use crate::json;
use crate::process::Interrupt;

const NAMED: &str = "/dev/endpoint";
const WORDS: &[u8] = b"fenced /dev/endpoint\ndevice contained /dev/endpoint\n\
host contained /dev/endpoint\ncontained /dev/endpoint\n";

struct Opened {
    channel: Channel,
    inputs: Object,
    env: Environ,
    requests: File,
}

fn run_directory(place: &Place) -> PathBuf {
    let dir = place.scratch.0.join("run");
    fs::create_dir(&dir).unwrap();
    dir
}

fn named(inputs: &Object, name: &str) -> PathBuf {
    let Some(Value::String(path)) = inputs.get(name) else {
        panic!("{name} is no input");
    };
    PathBuf::from(path.to_os().unwrap())
}

fn opened(lane: &mut Lane<'_, System>, place: &Place, standin: &Standin, seconds: f64) -> Opened {
    let dir = run_directory(place);
    let mut inputs = Object::new();
    inputs.insert(ENDPOINT, Value::String(Text::from(NAMED)));
    let mut env: Environ = vec![(OsString::from("KEPT"), OsString::from("1"))];
    let streams = [place.stdout().to_owned(), place.stderr().to_owned()];
    let channel = Channel::open(
        lane,
        standin.command(),
        seconds,
        &case("5"),
        &dir,
        &Text::from("the-case"),
        &mut inputs,
        &mut env,
        streams,
    )
    .unwrap();
    let requests = OpenOptions::new()
        .write(true)
        .open(named(&inputs, CHANNEL[0]))
        .unwrap();
    Opened {
        channel,
        inputs,
        env,
        requests,
    }
}

impl Opened {
    /// `send` returns once the relay has read every byte of `frame`, so the relay sampled the
    /// case's end ahead of that read.
    fn send(&mut self, frame: &[u8]) {
        self.requests.write_all(frame).unwrap();
        until(|| {
            let mut unread: libc::c_int = 0;
            // SAFETY: FIONREAD writes one `c_int` through the pointer, which outlives the call.
            let asked =
                unsafe { libc::ioctl(self.requests.as_raw_fd(), libc::FIONREAD, &mut unread) };
            assert_eq!(asked, 0);
            unread == 0 || self.channel.relay.is_finished()
        });
    }
}

fn exchange(request: &str, census: &[&str], acknowledged: bool, answer: &str) -> Value {
    let mut exchange = Object::new();
    exchange.insert("request", Value::String(Text::from(request)));
    let census = census.iter().map(|row| Value::String(Text::from(*row)));
    exchange.insert("census", Value::Array(census.collect()));
    exchange.insert("acknowledged", Value::Bool(acknowledged));
    exchange.insert("answer", Value::String(Text::from(answer)));
    Value::Object(exchange)
}

fn lines(exchanges: &[Value]) -> Vec<String> {
    exchanges.iter().map(json::line).collect()
}

#[test]
fn a_channel_is_two_fifos_named_to_the_case_under_a_fresh_gate_and_its_close_removes_them() {
    let place = Place::new("channel-open");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let standin = Standin::new("answer", b"", 0);
    let before = Arc::clone(&lane.gate);
    let made = opened(&mut lane, &place, &standin, 5.0);
    assert!(!Arc::ptr_eq(&before, &lane.gate));
    let dir = place.scratch.0.join("run");
    let paths = [dir.join("the-case.requests"), dir.join("the-case.acks")];
    let mut inputs = Object::new();
    inputs.insert(ENDPOINT, Value::String(Text::from(NAMED)));
    let mut env: Environ = vec![(OsString::from("KEPT"), OsString::from("1"))];
    for (name, path) in CHANNEL.iter().zip(&paths) {
        inputs.insert(*name, Value::String(Text::from_os(path.as_os_str())));
        env.push((OsString::from(name), path.clone().into_os_string()));
        let status = fs::symlink_metadata(path).unwrap();
        assert!(status.file_type().is_fifo(), "{}", path.display());
        assert_eq!(status.permissions().mode() & 0o777, 0o600);
    }
    assert_eq!(made.inputs, inputs);
    assert_eq!(made.env, env);
    assert_eq!(made.channel.close(&mut lane), Vec::new());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    assert_eq!(lane.first_failure(), None);
    assert!(lane.held().is_empty());
    assert!(!standin.started());

    fs::write(&paths[1], "taken").unwrap();
    let gate = Arc::clone(&lane.gate);
    let (mut given, mut kept) = (Object::new(), Environ::new());
    let streams = [place.stdout().to_owned(), place.stderr().to_owned()];
    let refused = Channel::open(
        &mut lane,
        standin.command(),
        5.0,
        &case("5"),
        &dir,
        &Text::from("the-case"),
        &mut given,
        &mut kept,
        streams,
    );
    assert_eq!(
        refused.err().map(|error| error.kind()),
        Some(io::ErrorKind::AlreadyExists)
    );
    assert_eq!((given, kept), (Object::new(), Environ::new()));
    assert!(Arc::ptr_eq(&gate, &lane.gate));
    assert_eq!(fs::read(&paths[1]).unwrap(), b"taken");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
}

#[test]
fn a_frame_outside_the_one_request_for_the_named_endpoint_is_recorded_and_not_relayed() {
    let long = "x".repeat(FRAME);
    let past = "not relayed: frame past 4096 bytes";
    let rows: [(&[u8], Vec<Value>); 9] = [
        (
            &[long.as_bytes(), b"contain /dev/endpoint\n"].concat(),
            vec![exchange(&long, &[], false, past)],
        ),
        (
            &[long.as_bytes(), b"y\n"].concat(),
            vec![exchange(&long, &[], false, past)],
        ),
        (
            &[&long.as_bytes()[1..], b"\n"].concat(),
            vec![exchange(&long[1..], &[], false, "not relayed")],
        ),
        (
            b"status\ncontain /dev/endpoint\n",
            vec![
                exchange("status", &[], false, "not relayed"),
                exchange(
                    "contain /dev/endpoint",
                    &[],
                    false,
                    "not relayed: a second exchange",
                ),
            ],
        ),
        (
            b"contain /dev/other\n",
            vec![exchange(
                "contain /dev/other",
                &[],
                false,
                "not relayed: endpoint is not KESTRIKE_MAPPINGS",
            )],
        ),
        (
            b"contain \n",
            vec![exchange("contain ", &[], false, "not relayed")],
        ),
        (
            b"\xff\n",
            vec![exchange("\u{fffd}", &[], false, "not relayed")],
        ),
        (b"\n", vec![exchange("", &[], false, "not relayed")]),
        (
            b"contain /dev/endpoint",
            vec![exchange(
                "contain /dev/endpoint",
                &[],
                false,
                "unterminated at the case's exit",
            )],
        ),
    ];
    for (frames, expected) in rows {
        let place = Place::new("channel-frames");
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let standin = Standin::new("answer", WORDS, 0);
        let mut made = opened(&mut lane, &place, &standin, 5.0);
        made.send(frames);
        let exchanges = made.channel.close(&mut lane);
        assert_eq!(lines(&exchanges), lines(&expected));
        assert!(!standin.started());
        assert_eq!(lane.first_failure(), None);
    }
}

/// The two streams of a case that has printed no census line, as a started case leaves them: the
/// relay asks its controller only where it read both.
fn quiet_streams(place: &Place) {
    fs::write(place.stdout(), "").unwrap();
    fs::write(place.stderr(), "").unwrap();
}

fn census_streams(place: &Place) {
    fs::write(place.stdout(), "running 1 test\ncensus device=3\n").unwrap();
    fs::write(place.stderr(), "census host=1\nnoise\n").unwrap();
}

const CENSUS: [&str; 2] = ["census device=3", "census host=1"];
const SAID: &str = "['fenced /dev/endpoint', 'device contained /dev/endpoint', \
                    'host contained /dev/endpoint', 'contained /dev/endpoint', '']";

#[test]
fn the_one_request_is_acknowledged_once_the_controller_reports_each_containment() {
    let unfenced = &WORDS[b"fenced /dev/endpoint\n".len()..];
    for (said, code, acknowledged) in [(WORDS, 0, true), (unfenced, 0, false), (WORDS, 7, false)] {
        let place = Place::new("channel-exchange");
        census_streams(&place);
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let standin = Standin::new("answer", said, code);
        let mut made = opened(&mut lane, &place, &standin, 30.0);
        let mut acks = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(named(&made.inputs, CHANNEL[1]))
            .unwrap();
        made.send(b"contain /dev/endpoint\n");
        let mut read = Vec::new();
        if acknowledged {
            until(|| {
                let mut some = [0; 64];
                match acks.read(&mut some) {
                    Ok(count) => read.extend_from_slice(&some[..count]),
                    Err(error) => assert_eq!(error.kind(), io::ErrorKind::WouldBlock),
                }
                read.ends_with(b"\n")
            });
        }
        let exchanges = made.channel.close(&mut lane);
        let listed = String::from_utf8_lossy(said).replace('\n', "', '");
        let answer = format!("exit {code}: ['{listed}']");
        assert_eq!(
            lines(&exchanges),
            lines(&[exchange(
                "contain /dev/endpoint",
                &CENSUS,
                acknowledged,
                &answer
            )])
        );
        assert_eq!(answer == format!("exit {code}: {SAID}"), said == WORDS);
        if acknowledged {
            assert_eq!(read, b"contained /dev/endpoint\n");
        }
        match acks.read(&mut [0; 64]) {
            Ok(count) => assert_eq!(count, 0),
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::WouldBlock),
        }
        assert_eq!(standin.said("verb"), "contain-endpoint");
        let request = concat!(
            r#"{"episode": "e1", "profile": "host-pair", "role": "owner", "#,
            r#""case": "the::case", "endpoint": "/dev/endpoint", "#,
            r#""census": ["census device=3", "census host=1"]}"#
        );
        assert_eq!(standin.said("request"), request);
        assert_eq!(lane.first_failure(), None);
        assert!(lane.held().is_empty());
        assert_eq!(place.markers(), Vec::<String>::new());
    }
}

#[test]
fn a_request_read_once_the_close_began_is_recorded_and_not_relayed() {
    for closing in [true, false] {
        let place = Place::new("channel-gate");
        quiet_streams(&place);
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let standin = Standin::new("answer", WORDS, 0);
        let mut made = opened(&mut lane, &place, &standin, 30.0);
        *lane.gate.closing.lock().unwrap() = closing;
        made.send(b"contain /dev/endpoint\n");
        let exchanges = made.channel.close(&mut lane);
        let expected = if closing {
            let unrelayed = "not relayed: the lane had begun to close the case";
            exchange("contain /dev/endpoint", &[], false, unrelayed)
        } else {
            let answer = format!("exit 0: {SAID}");
            exchange("contain /dev/endpoint", &[], true, &answer)
        };
        assert_eq!(lines(&exchanges), lines(&[expected]));
        assert_eq!(standin.started(), !closing);
    }
}

#[test]
fn a_silent_controller_of_the_relay_marks_the_host_and_a_marker_that_fails_fails_the_role() {
    for marked in [true, false] {
        let place = Place::new("channel-silent");
        quiet_streams(&place);
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let standin = Standin::new("silent", b"", 0);
        let mut made = opened(&mut lane, &place, &standin, 0.2);
        if !marked {
            fs::write(&place.boot, "no identity\n").unwrap();
        }
        made.send(b"contain /dev/endpoint\n");
        let exchanges = made.channel.close(&mut lane);
        let [Value::Object(only)] = exchanges.as_slice() else {
            panic!("{exchanges:?}");
        };
        let Some(Value::String(answer)) = only.get("answer") else {
            panic!("{only:?}");
        };
        let group = group_of(answer.to_str().unwrap());
        let left = format!(
            "within 10.0 s of the SIGKILL of its process group {group} the controller had ended \
             with status -9 and its pipes had closed: the lane read no process of it, and one \
             that left its session and released the pipes may still be at work"
        );
        let name = format!("controller-e1-{group}.json");
        let custody = format!("unknown: {left}; the host is left for an operator");
        let refused = format!(
            "the boot identity at {} is unreadable, so no custody marker can be written",
            place.boot.display()
        );
        let under = lane.directory.display().to_string();
        let offline = format!(
            "its marker could not be written under {under} ({refused}), so take this host offline"
        );
        let (said, held, failure) = if marked {
            let holds = format!("the marker {name} holds the host for an operator");
            (holds, custody.clone(), None)
        } else {
            let failure = format!(
                "the::case's controller marker could not be written under {under}: {refused}"
            );
            (
                offline.clone(),
                format!("{custody}; {offline}"),
                Some(Text::from(failure)),
            )
        };
        let answer = format!("no answer within 0.2 s; {left}; {said}");
        assert_eq!(
            lines(&exchanges),
            lines(&[exchange("contain /dev/endpoint", &[], false, &answer)])
        );
        assert_eq!(lane.held(), [(0, Text::from(held))]);
        assert_eq!(lane.first_failure(), failure.as_ref());
        if marked {
            assert_eq!(place.markers(), [name.as_str()]);
            let written = marker(&place, &name);
            assert_eq!(
                written.get("custody"),
                Some(&Value::String(Text::from(custody)))
            );
            assert_eq!(
                written.get("case"),
                Some(&Value::String(Text::from("the::case")))
            );
        } else {
            assert_eq!(place.markers(), Vec::<String>::new());
        }
    }
}

#[test]
fn a_fifo_that_the_close_cannot_remove_fails_the_role() {
    let place = Place::new("channel-unlink");
    let interrupt = Interrupt::new();
    let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
    let standin = Standin::new("answer", b"", 0);
    let made = opened(&mut lane, &place, &standin, 5.0);
    let requests = named(&made.inputs, CHANNEL[0]);
    fs::remove_file(&requests).unwrap();
    assert_eq!(made.channel.close(&mut lane), Vec::new());
    let failure = format!(
        "the containment channel's FIFO {} could not be removed: {}",
        requests.display(),
        io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(lane.first_failure(), Some(&Text::from(failure)));
    assert_eq!(
        fs::read_dir(place.scratch.0.join("run")).unwrap().count(),
        0
    );
}

fn relay(place: &Place, standin: &Standin, requests: File, acks: File) -> Relay {
    Relay {
        controller: standin.command(),
        seconds: 30.0,
        marks: crate::hardware_run::controller::tests::marks(place),
        gate: Arc::default(),
        case: Text::from("the::case"),
        endpoint: Some(Text::from(NAMED)),
        requests,
        acks,
        streams: [place.stdout().to_owned(), place.stderr().to_owned()],
        done: Arc::default(),
    }
}

fn null(write: bool) -> File {
    OpenOptions::new()
        .read(!write)
        .write(write)
        .open("/dev/null")
        .unwrap()
}

#[test]
fn a_request_read_once_the_case_ended_is_recorded_and_not_relayed() {
    for stopping in [true, false] {
        let place = Place::new("channel-stopping");
        quiet_streams(&place);
        let standin = Standin::new("answer", WORDS, 0);
        let mut relay = relay(&place, &standin, null(false), null(true));
        let mut relayed = Relayed::default();
        assert!(!relay.frame(b"contain /dev/endpoint", stopping, &mut relayed));
        let expected = if stopping {
            exchange("contain /dev/endpoint", &[], false, "not relayed")
        } else {
            let answer = format!("exit 0: {SAID}");
            exchange("contain /dev/endpoint", &[], true, &answer)
        };
        assert_eq!(lines(&relayed.exchanges), lines(&[expected]));
        assert_eq!(standin.started(), !stopping);
    }
}

#[test]
fn a_failed_read_or_acknowledgement_ends_the_relay_with_the_failure_recorded() {
    let refused = io::Error::from_raw_os_error(libc::EBADF);
    let place = Place::new("channel-faults");
    quiet_streams(&place);
    let standin = Standin::new("answer", WORDS, 0);
    let mut unwritable = relay(&place, &standin, null(false), null(false));
    let mut relayed = Relayed::default();
    assert!(unwritable.frame(b"contain /dev/endpoint", false, &mut relayed));
    let answer = format!("exit 0: {SAID}; the acknowledgement could not be written: {refused}");
    assert_eq!(
        lines(&relayed.exchanges),
        lines(&[exchange("contain /dev/endpoint", &[], false, &answer)])
    );
    assert!(standin.started());

    let unstarted = Standin::new("answer", WORDS, 0);
    let unreadable = relay(&place, &unstarted, null(true), null(true));
    let relayed = unreadable.run();
    let answer = format!("not relayed: the channel cannot be read: {refused}");
    assert_eq!(
        lines(&relayed.exchanges),
        lines(&[exchange("", &[], false, &answer)])
    );
    assert!(!unstarted.started());
}

/// One of the case's streams is a FIFO and the other holds a census line. The one request for the
/// named endpoint is recorded with no census line and no acknowledgement, its answer names the
/// stream the relay could not read, and no controller is started. A relay that takes the unread
/// stream as an empty one asks the controller with the other stream's line alone, and
/// acknowledges on its answer.
#[test]
fn a_request_beside_a_stream_the_relay_cannot_read_is_not_relayed_and_names_the_stream() {
    for unread in [0, 1] {
        let place = Place::new("channel-unread");
        let streams = [place.stdout(), place.stderr()];
        crate::hardware_run::kill::tests::fifo(streams[unread]);
        fs::write(streams[1 - unread], "census device=3\n").unwrap();
        let interrupt = Interrupt::new();
        let mut lane = lane_in(&place, role("owner", "{}"), &interrupt, System);
        let standin = Standin::new("answer", WORDS, 0);
        let mut made = opened(&mut lane, &place, &standin, 5.0);
        made.send(b"contain /dev/endpoint\n");
        let exchanges = made.channel.close(&mut lane);
        let answer = format!(
            "not relayed: the case's output at '{}' cannot be read",
            streams[unread].display()
        );
        let expected = exchange("contain /dev/endpoint", &[], false, &answer);
        assert_eq!(lines(&exchanges), lines(&[expected]), "{unread}");
        assert!(!standin.started(), "{unread}");
    }
}
