use std::ffi::OsString;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::fis_controller::{
    self, Aws, Deadlines, Failure, Launch, Seam, check_operator, words,
};
use kestrike_tools::hardware_host::System;
use kestrike_tools::host_stop::{self, Delivered, Ended, Interrupted, Record, Signal, output};
use kestrike_tools::json::{Text, Value};

use crate::fis_support::calls::Reply;
use crate::fis_support::case::Case;
use crate::fis_support::clock::Clock;
use crate::fis_support::plane::Plane;
use crate::fis_support::stand_in::StandIn;
use crate::fis_support::{delivered, operator, value};

struct Real {
    aws: Aws,
    clocks: System,
}

impl Real {
    fn over(stand_in: &StandIn) -> Self {
        Self {
            aws: Aws::new(&stand_in.aws()).expect("the command splits"),
            clocks: System,
        }
    }
}

impl Seam for Real {
    type Clocks = System;
    type Case = Case;

    fn call(
        &mut self,
        record: &mut Record<'_>,
        words: &[OsString],
        limit: Duration,
    ) -> Result<Option<Value>, Interrupted> {
        self.aws.call(record, words, limit)
    }

    fn clocks(&mut self) -> &mut System {
        &mut self.clocks
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Case> {
        Err(io::Error::other("these cases start no lane"))
    }
}

fn call_words(call: &[&str]) -> Vec<OsString> {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let call: Vec<Text> = call.iter().map(|word| Text::from(*word)).collect();
    words(&call.iter().collect::<Vec<_>>(), &operator).expect("the words are arguments")
}

fn ok() -> Value {
    value(r#"{"ok": 1}"#)
}

fn gone(pid: &str) -> bool {
    let pid: i32 = pid.parse().expect("the stand-in wrote its process ID");
    // SAFETY: With signal 0, `kill` checks process existence and signaling permission; `ESRCH` means the process is absent.
    let sent = unsafe { libc::kill(pid, 0) };
    sent == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

#[test]
fn an_aws_call_never_outlives_the_run_deadline() {
    let describe = ["ec2", "describe-volume-status", "--volume-ids", "vol-1"];
    let request: Vec<OsString> = describe
        .iter()
        .chain(&["--region", "r-1", "--output", "json"])
        .map(OsString::from)
        .collect();
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let clock = Clock::at(100.0);
    let slow = || Reply::to(&describe, Some(ok()), Duration::from_secs(5));
    let mut plane = Plane::new(clock.clone(), vec![slow(), slow()]);
    let mut deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let reply = fis_controller::call(&mut plane, &deadlines, &mut record, &request, None);
    assert_eq!(
        reply,
        Ok(Some(ok())),
        "before the run starts, a call may take its time"
    );
    assert_eq!(plane.calls.log[0].limit, Duration::from_secs(10));
    deadlines.set_run(Some(105.5));
    let reply = fis_controller::call(&mut plane, &deadlines, &mut record, &request, None);
    assert_eq!(reply, Ok(None), "a call past the run deadline is cut off");
    assert_eq!(plane.calls.log[1].limit, Duration::from_millis(500));
    assert_eq!(
        clock.now(),
        105_500_000_000,
        "the call ends at the run's deadline"
    );

    let stand_in = StandIn::new("aws-deadline");
    let mut real = Real::over(&stand_in);
    let mut deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let slow = call_words(&["ec2", "slow", "0.6"]);
    let begun = Instant::now();
    let reply = fis_controller::call(&mut real, &deadlines, &mut record, &slow, None);
    assert_eq!(reply, Ok(Some(ok())));
    assert!(begun.elapsed() >= Duration::from_millis(600));
    let now = fis_controller::now(&System).expect("the clock reads");
    deadlines.set_run(Some(now + 2.0));
    let begun = Instant::now();
    let hang = call_words(&["ec2", "hang"]);
    let reply = fis_controller::call(&mut real, &deadlines, &mut record, &hang, None);
    assert_eq!(reply, Ok(None));
    assert!(
        begun.elapsed() < Duration::from_secs(8),
        "the call ends with the run"
    );
    assert!(
        gone(&stand_in.pid()),
        "the child was killed at its limit and reaped"
    );
}

#[test]
fn a_call_gives_the_stand_in_its_words_and_the_caller_s_environment() {
    let stand_in = StandIn::new("aws-words");
    let quoted = Text::from(format!(
        "{} 'a b' \"c\"",
        stand_in.aws().to_str().expect("UTF-8")
    ));
    let aws = Aws::new(&quoted).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let limit = Duration::from_secs(30);
    for call in [
        &["fis", "start-experiment", "--id", "EXT 1"][..],
        &["fis", "get-experiment"],
        &["ec2", "start-experiment"],
    ] {
        assert_eq!(
            aws.call(&mut record, &call_words(call), limit),
            Ok(Some(ok()))
        );
    }
    let request = |call: &[&str]| -> Vec<String> {
        let tail = ["--region", "us-east-1", "--output", "json", ""];
        call.iter()
            .chain(&tail)
            .map(|word| (*word).to_owned())
            .collect()
    };
    assert_eq!(
        stand_in.logged("requests.log"),
        [
            request(&["a b", "c", "fis", "start-experiment", "--id", "EXT 1"]),
            request(&["a b", "c", "fis", "get-experiment"]),
            request(&["a b", "c", "ec2", "start-experiment"]),
        ]
        .concat()
    );
    let inherited = std::env::var("AWS_MAX_ATTEMPTS").unwrap_or_else(|_| "-".to_owned());
    assert_ne!(
        inherited, "1",
        "the run's own AWS_MAX_ATTEMPTS=1 hides which call sets it"
    );
    let path = std::env::var("PATH").expect("the run has a PATH");
    assert_eq!(stand_in.logged("path.log"), vec![path; 3]);
    assert_eq!(
        stand_in.logged("attempts.log"),
        ["1".to_owned(), inherited.clone(), inherited]
    );
}

#[test]
fn a_reply_is_the_json_of_an_exit_0_and_every_other_end_is_none() {
    let stand_in = StandIn::new("aws-ends");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let limit = Duration::from_secs(30);
    for (verb, reply) in [
        ("describe-volumes", Some(ok())),
        ("null", Some(Value::Null)),
        ("fail", None),
        ("text", None),
        ("bytes", None),
    ] {
        let got = aws.call(&mut record, &call_words(&["ec2", verb]), limit);
        assert_eq!(got, Ok(reply), "{verb}");
    }
    assert_eq!(
        stand_in.logged("calls.log").len(),
        5,
        "each call started the stand-in"
    );
    let missing = Text::from(format!("{}/absent", stand_in.scratch.path().display()));
    let absent = Aws::new(&missing).expect("the command splits");
    assert_eq!(
        absent.call(&mut record, &call_words(&["ec2", "x"]), limit),
        Ok(None)
    );
    let mut real = Real::over(&stand_in);
    let deadlines = Deadlines::new(0.05, 10.0).expect("the seconds are admitted");
    let null = call_words(&["ec2", "null"]);
    assert_eq!(
        fis_controller::call(&mut real, &deadlines, &mut record, &null, None),
        Ok(None)
    );
}

#[test]
fn a_limit_kills_the_child_and_a_limit_of_zero_starts_none() {
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let hang = call_words(&["ec2", "hang"]);
    let stand_in = StandIn::new("aws-limit");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let begun = Instant::now();
    assert_eq!(
        aws.call(&mut record, &hang, Duration::from_secs(2)),
        Ok(None)
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(8),
        "the call ends at its limit: {took:?}"
    );
    assert!(gone(&stand_in.pid()), "the child was killed and reaped");

    for (seconds, deadline, started) in [
        (0.0, None, false),
        (10.0, Some(-1.0), false),
        (10.0, Some(60.0), true),
        (10.0, None, true),
    ] {
        let stand_in = StandIn::new("aws-zero");
        let mut real = Real::over(&stand_in);
        let deadlines = Deadlines::new(0.05, seconds).expect("the seconds are admitted");
        let now = fis_controller::now(&System).expect("the clock reads");
        let deadline = deadline.map(|left: f64| now + left);
        let describe = call_words(&["ec2", "describe-volumes"]);
        let reply = fis_controller::call(&mut real, &deadlines, &mut record, &describe, deadline);
        assert_eq!(reply, Ok(started.then(ok)), "{seconds} {deadline:?}");
        let logged: &[&str] = if started {
            &["ec2 describe-volumes"]
        } else {
            &[]
        };
        assert_eq!(
            stand_in.logged("calls.log"),
            logged,
            "{seconds} {deadline:?}"
        );
    }

    let stand_in = StandIn::new("aws-direct");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let begun = Instant::now();
    assert_eq!(aws.call(&mut record, &hang, Duration::ZERO), Ok(None));
    assert!(
        begun.elapsed() < Duration::from_secs(8),
        "a limit of zero ends the call at once, where the stand-in sleeps 30 s"
    );
}

#[test]
fn a_word_no_argument_can_carry_starts_no_child() {
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let describe = call_words(&["ec2", "describe-volumes"]);
    for (word, started) in [(0xd800, false), (u32::from(b'x'), true)] {
        let stand_in = StandIn::new("aws-surrogate");
        let mut command = stand_in.aws();
        command.push_str(" ");
        command.push_code_point(word).expect("a code point");
        let aws = Aws::new(&command).expect("the command splits");
        let reply = aws.call(&mut record, &describe, Duration::from_secs(30));
        assert_eq!(reply, Ok(started.then(ok)), "{word:#x}");
        assert_eq!(
            stand_in.logged("calls.log").len(),
            usize::from(started),
            "{word:#x}"
        );
    }
}

#[test]
fn an_unclosed_quotation_in_the_command_is_the_constructor_s_error() {
    for (aws, sentence) in [
        ("aws 'unclosed", "No closing quotation"),
        ("aws \"unclosed", "No closing quotation"),
        ("aws trailing\\", "No escaped character"),
    ] {
        assert_eq!(
            Aws::new(&Text::from(aws)),
            Err(Failure::Refused(Text::from(sentence))),
            "{aws}"
        );
    }
    assert!(Aws::new(&Text::from("aws --profile 'a b'")).is_ok());
}

#[test]
fn a_signal_ends_an_armed_call_and_a_stored_one_ends_it_before_the_stand_in_runs() {
    let stand_in = StandIn::new("aws-signal");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let hang = call_words(&["ec2", "hang"]);
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let ended = thread::scope(|scope| {
        scope.spawn(|| {
            stand_in.pid();
            store.deliver(Signal::Terminate);
        });
        let begun = Instant::now();
        let ended = aws.call(&mut record, &hang, Duration::from_secs(25));
        assert!(begun.elapsed() < Duration::from_secs(22));
        ended
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(gone(&stand_in.pid()), "the child was killed and reaped");

    for armed in [true, false] {
        let stand_in = StandIn::new("aws-stored");
        let aws = Aws::new(&stand_in.aws()).expect("the command splits");
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let describe = call_words(&["ec2", "describe-volumes"]);
        let ended = aws.call(&mut record, &describe, Duration::from_secs(20));
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Interrupt)));
            assert!(
                stand_in.logged("calls.log").is_empty(),
                "the stand-in ran no statement"
            );
        } else {
            assert_eq!(ended, Ok(Some(ok())));
            assert_eq!(stand_in.logged("calls.log"), ["ec2 describe-volumes"]);
        }
    }
}

fn writer(mut writer: io::PipeWriter) -> mpsc::Receiver<(Instant, io::Result<()>)> {
    let (done, written) = mpsc::channel();
    thread::spawn(move || {
        let ended = writer.write_all(&vec![0; 1 << 20]);
        let _ = done.send((Instant::now(), ended));
    });
    written
}

fn piped(program: &str, args: &[&str], stdin: io::PipeReader) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

#[test]
fn a_writer_to_a_child_that_never_reads_sees_its_pipe_broken_at_the_limit() {
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let (reader, sender) = io::pipe().expect("the pipe is made");
    let written = writer(sender);
    let command = piped("/usr/bin/sleep", &["30"], reader);
    let ended = output(
        &mut record,
        command,
        &["judge", "run"],
        Duration::from_millis(300),
    );
    let Err(Ended::Failed(failed)) = ended else {
        panic!("the child ended with {ended:?}");
    };
    assert_eq!(failed.what(), "judge run");
    let cut = matches!(
        failed.failure(),
        host_stop::Failure::NoAnswer(reason) if reason.starts_with("timed out after")
    );
    assert!(cut, "{failed}");
    let (_, ended) = written
        .recv_timeout(Duration::from_secs(20))
        .expect("the writer's end closes once the child is reaped");
    assert_eq!(
        ended.map_err(|error| error.kind()),
        Err(io::ErrorKind::BrokenPipe)
    );

    let (reader, sender) = io::pipe().expect("the pipe is made");
    let written = writer(sender);
    let closing = ["-c", "exec 0<&-; exec /usr/bin/sleep 2"];
    let command = piped("/bin/sh", &closing, reader);
    let ended = output(
        &mut record,
        command,
        &["judge", "run"],
        Duration::from_secs(30),
    );
    let returned = Instant::now();
    assert_eq!(ended, Ok(String::new()));
    let (broke, ended) = written
        .recv_timeout(Duration::from_secs(20))
        .expect("the writer's end closes");
    assert_eq!(
        ended.map_err(|error| error.kind()),
        Err(io::ErrorKind::BrokenPipe)
    );
    assert!(
        returned.duration_since(broke) > Duration::from_secs(1),
        "the pipe broke when the child closed its input, while the wait ran"
    );
}
