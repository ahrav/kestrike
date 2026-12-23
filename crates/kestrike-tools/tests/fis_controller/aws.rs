//! The real call over a stand-in `aws`: its words and environment, each end that gives no reply,
//! the limit, and a signal.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::fis_controller::{
    self, Aws, Deadlines, Failure, Judged, Judgment, Launch, Seam, check_operator, words,
};
use kestrike_tools::hardware_host::System;
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Text, Value};

use crate::fis_support::calls::Reply;
use crate::fis_support::case::Case;
use crate::fis_support::clock::Clock;
use crate::fis_support::plane::Plane;
use crate::fis_support::stand_in::{StandIn, gone};
use crate::fis_support::window::{
    PATH, child_ended, children, ignores, nocldwait, passed, role, watch_children, window,
    window_with_input,
};
use crate::fis_support::{delivered, operator, value};

struct Real {
    aws: Aws,
    clocks: System,
    calls: usize,
    starts: usize,
}

impl Real {
    fn over(stand_in: &StandIn) -> Self {
        Self::of(&stand_in.aws())
    }

    fn of(aws: &Text) -> Self {
        Self {
            aws: Aws::new(aws).expect("the command splits"),
            clocks: System,
            calls: 0,
            starts: 0,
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
        self.calls += 1;
        self.aws.call(record, words, limit)
    }

    fn starts(&mut self, record: &mut Record<'_>, words: &[OsString]) -> Result<bool, Interrupted> {
        self.starts += 1;
        self.aws.starts(record, words)
    }

    fn clocks(&mut self) -> &mut System {
        &mut self.clocks
    }

    fn start(&mut self, _: &Launch<'_>) -> io::Result<Case> {
        Err(io::Error::other("these cases start no lane"))
    }

    fn judge(&mut self, _: &mut Record<'_>, _: &Judgment<'_>) -> Result<Judged, Interrupted> {
        Ok(Judged::Unjudged(Text::from("these cases judge nothing")))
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
    let mut deadlines = Deadlines::new(0.05, 25.0).expect("the seconds are admitted");
    let slow = call_words(&["ec2", "slow", "0.6"]);
    let begun = Instant::now();
    let reply = fis_controller::call(&mut real, &deadlines, &mut record, &slow, None);
    assert_eq!(reply, Ok(Some(ok())));
    assert!(begun.elapsed() >= Duration::from_millis(600));
    let now = fis_controller::now(&System).expect("the clock reads");
    deadlines.set_run(Some(now + 5.0));
    let begun = Instant::now();
    let hang = call_words(&["ec2", "hang"]);
    let reply = fis_controller::call(&mut real, &deadlines, &mut record, &hang, None);
    assert_eq!(reply, Ok(None));
    assert!(
        begun.elapsed() < Duration::from_secs(20),
        "the call ends with the run"
    );
    assert!(
        gone(stand_in.pid()),
        "the child was killed at its limit and reaped"
    );
}

#[test]
fn a_call_gives_the_stand_in_its_words_and_the_caller_s_environment() {
    if role().as_deref() != Some("words") {
        let name =
            "fis_controller::aws::a_call_gives_the_stand_in_its_words_and_the_caller_s_environment";
        passed(
            "words",
            &window(name, "words", &[], &[("AWS_MAX_ATTEMPTS", "7")]),
        );
        return;
    }
    let stand_in = StandIn::new("aws-words");
    let mut quoted = stand_in.aws();
    quoted.push_str(" 'a b' \"c\"");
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
    assert_eq!(stand_in.logged("path.log"), [PATH; 3]);
    assert_eq!(stand_in.logged("attempts.log"), ["1", "7", "7"]);
}

#[test]
fn an_ignored_sigchld_gives_no_reply_before_the_stand_in_runs() {
    let name = "fis_controller::aws::an_ignored_sigchld_gives_no_reply_before_the_stand_in_runs";
    let Some(role) = role() else {
        for (role, option) in [
            ("ignored", "--ignore-signal=CHLD"),
            ("default", "--default-signal=CHLD"),
        ] {
            passed(role, &window(name, role, &[option], &[]));
        }
        return;
    };
    let ignored = role == "ignored";
    assert_eq!(
        ignores(libc::SIGCHLD),
        ignored,
        "the window starts with SIGCHLD as its role names"
    );
    let stand_in = StandIn::new("aws-chld");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let describe = call_words(&["ec2", "describe-volumes"]);
    let reply = aws.call(&mut record, &describe, Duration::from_secs(30));
    assert_eq!(reply, Ok((!ignored).then(ok)), "{role}");
    assert_eq!(
        stand_in.logged("calls.log").len(),
        usize::from(!ignored),
        "{role}"
    );
    if ignored {
        let hang = call_words(&["ec2", "hang"]);
        assert_eq!(
            aws.call(&mut record, &hang, Duration::from_secs(30)),
            Ok(None)
        );
        thread::sleep(Duration::from_secs(1));
        assert!(
            stand_in.logged("pid").is_empty() && stand_in.logged("calls.log").is_empty(),
            "no stand-in wrote its process ID within 1 s of the refusal"
        );
    }
}

/// In a process whose SIGCHLD has its default action with `SA_NOCLDWAIT`, a call gives no reply
/// before the stand-in runs: its call log stays empty and a hanging verb writes no process ID. In a
/// window without the flag the same call starts the stand-in and returns its reply.
#[test]
fn a_sigchld_action_with_sa_nocldwait_gives_no_reply_before_the_stand_in_runs() {
    let name = "fis_controller::aws::a_sigchld_action_with_sa_nocldwait_gives_no_reply_before_the_stand_in_runs";
    let Some(role) = role() else {
        for role in ["nocldwait", "waitable"] {
            passed(role, &window(name, role, &["--default-signal=CHLD"], &[]));
        }
        return;
    };
    let flagged = role == "nocldwait";
    let stand_in = StandIn::new("aws-nocldwait");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let describe = call_words(&["ec2", "describe-volumes"]);
    let start = call_words(&["fis", "start-experiment"]);
    let hang = call_words(&["ec2", "hang"]);
    if flagged {
        nocldwait();
    }
    for words in [&describe, &start] {
        let reply = aws.call(&mut record, words, Duration::from_secs(30));
        assert_eq!(reply, Ok((!flagged).then(ok)), "{role}");
    }
    assert_eq!(
        stand_in.logged("calls.log").len(),
        if flagged { 0 } else { 2 },
        "{role}"
    );
    if flagged {
        assert_eq!(
            aws.call(&mut record, &hang, Duration::from_secs(30)),
            Ok(None)
        );
        thread::sleep(Duration::from_secs(1));
        assert!(
            stand_in.logged("pid").is_empty() && stand_in.logged("calls.log").is_empty(),
            "no stand-in wrote its process ID within 1 s of the refusal"
        );
    }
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
    let absent = Aws::new(&stand_in.absent()).expect("the command splits");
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
        aws.call(&mut record, &hang, Duration::from_secs(5)),
        Ok(None)
    );
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_secs(5) && took < Duration::from_secs(20),
        "the call ends at its limit: {took:?}"
    );
    assert!(gone(stand_in.pid()), "the child was killed and reaped");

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
        assert_eq!(
            real.calls,
            usize::from(started),
            "{seconds} {deadline:?}: the seam is asked once for a live limit and not at all for a spent one"
        );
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

/// Whether this process has a child that no wait has reaped, running or ended.
fn has_child() -> bool {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone, and
    // `WNOWAIT` leaves every child waitable for its own waiter.
    let found = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | libc::WNOHANG;
        libc::waitid(libc::P_ALL, 0, &mut info, options)
    };
    if found == 0 {
        return true;
    }
    let error = io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "{error}");
    false
}

/// Under calls of 3,000,000 s, past the range of a call's timeout, the real seam starts the child
/// first. A stand-in that starts is killed and reaped, and the call then returns the limit's
/// overflow; a command that names no program reads as no reply. The window resets SIGCHLD to its
/// default action at its start and installs a handler that records each child's end, so the case
/// reads that the start's child ended by SIGKILL. Its control arms are a child the window itself
/// kills and a child that exits on its own.
#[test]
fn a_limit_past_the_call_s_range_starts_the_child_and_reaps_it_ahead_of_the_overflow() {
    let name = "fis_controller::aws::a_limit_past_the_call_s_range_starts_the_child_and_reaps_it_ahead_of_the_overflow";
    if role().is_none() {
        passed(
            "range",
            &window(name, "range", &["--default-signal=CHLD"], &[]),
        );
        return;
    }
    watch_children();
    let killed = (libc::CLD_KILLED, libc::SIGKILL);
    assert!(!has_child(), "the window starts with no child");
    let seen = children();
    let mut held = std::process::Command::new("/usr/bin/sleep")
        .arg("30")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("the held child starts");
    assert!(has_child(), "the look sees a child that is held unreaped");
    held.kill().expect("the held child is killed");
    assert!(has_child(), "a killed child stands until it is reaped");
    held.wait().expect("the held child is reaped");
    assert!(!has_child());
    assert_eq!(child_ended(seen), killed, "a child the window killed");
    let seen = children();
    let exited = std::process::Command::new("/usr/bin/true")
        .stdin(std::process::Stdio::null())
        .status()
        .expect("the child runs");
    assert!(exited.success());
    assert_eq!(
        child_ended(seen),
        (libc::CLD_EXITED, 0),
        "a child that exits on its own"
    );

    let store = Delivered::new();
    let mut record = Record::new(&store);
    let wide = Deadlines::new(0.05, 3_000_000.0).expect("the seconds are admitted");
    let hang = call_words(&["ec2", "hang"]);
    let stand_in = StandIn::new("aws-range");
    let mut real = Real::over(&stand_in);
    let seen = children();
    let reply = fis_controller::call(&mut real, &wide, &mut record, &hang, None);
    assert_eq!(
        reply,
        Err(Failure::Overflow(Text::from(
            "a call of 3000000 s passes the range of the call's timeout"
        )))
    );
    assert!(!has_child(), "the call returns with its child reaped");
    assert_eq!(
        child_ended(seen),
        killed,
        "the start's child ended by SIGKILL, where the stand-in sleeps 30 s and exits 0"
    );
    assert_eq!((real.starts, real.calls), (1, 0));

    let narrow = Deadlines::new(0.05, 30.0).expect("the seconds are admitted");
    let describe = call_words(&["ec2", "describe-volumes"]);
    let seen = children();
    let reply = fis_controller::call(&mut real, &narrow, &mut record, &describe, None);
    assert_eq!(reply, Ok(Some(ok())), "a limit within the range is a call");
    assert_eq!((real.starts, real.calls), (1, 1));
    assert_eq!(
        child_ended(seen),
        (libc::CLD_EXITED, 0),
        "a call's child that replied"
    );

    let mut absent = Real::of(&stand_in.absent());
    let reply = fis_controller::call(&mut absent, &wide, &mut record, &hang, None);
    assert_eq!(reply, Ok(None), "a start that fails is no reply");
    assert_eq!((absent.starts, absent.calls), (1, 0));
    assert!(!has_child());

    store.deliver(Signal::Terminate);
    record.arm();
    let mut real = Real::over(&StandIn::new("aws-range-signal"));
    let reply = fis_controller::call(&mut real, &wide, &mut record, &hang, None);
    assert_eq!(
        reply,
        Err(Failure::Interrupted(Interrupted(Signal::Terminate))),
        "a stored signal ends the call before the start"
    );
    assert_eq!((real.starts, real.calls), (0, 0));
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
    assert!(gone(stand_in.pid()), "the child was killed and reaped");

    let mut unstartable = stand_in.aws();
    unstartable.push_str(" ");
    unstartable.push_code_point(0xd800).expect("a code point");
    let aws = Aws::new(&unstartable).expect("the command splits");
    for (armed, ended) in [
        (true, Err(Interrupted(Signal::Interrupt))),
        (false, Ok(None)),
    ] {
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        assert_eq!(
            aws.call(&mut record, &hang, Duration::from_secs(20)),
            ended,
            "a stored signal is read ahead of a command that starts no child: armed {armed}"
        );
    }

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

/// `late_direct` asks the stand-in for a reply whose child ends `seconds` after its start, under a
/// direct `limit`.
fn late_direct(label: &str, seconds: &str, limit: Duration) -> Result<Option<Value>, Interrupted> {
    let stand_in = StandIn::new(label);
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    aws.call(&mut record, &call_words(&["ec2", "late", seconds]), limit)
}

/// `late_run` asks for the same reply through [`fis_controller::call`] under a run deadline `left`
/// seconds away.
fn late_run(label: &str, seconds: &str, left: f64) -> Result<Option<Value>, Failure> {
    let stand_in = StandIn::new(label);
    let mut real = Real::over(&stand_in);
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let mut deadlines = Deadlines::new(0.05, 60.0).expect("the seconds are admitted");
    deadlines.set_run(Some(
        fis_controller::now(&System).expect("the clock reads") + left,
    ));
    let late = call_words(&["ec2", "late", seconds]);
    fis_controller::call(&mut real, &deadlines, &mut record, &late, None)
}

#[test]
fn a_reply_that_ends_past_a_direct_limit_is_none() {
    assert_eq!(
        late_direct("aws-late-direct", "3", Duration::from_secs(2)),
        Ok(None)
    );
}

#[test]
fn a_reply_that_ends_within_a_direct_limit_is_read() {
    assert_eq!(
        late_direct("aws-late-direct-control", "3", Duration::from_secs(30)),
        Ok(Some(ok()))
    );
}

#[test]
fn a_reply_that_ends_past_the_run_deadline_is_none() {
    assert_eq!(late_run("aws-late-run", "3", 2.0), Ok(None));
}

#[test]
fn a_reply_that_ends_within_the_run_deadline_is_read() {
    assert_eq!(late_run("aws-late-run-control", "3", 30.0), Ok(Some(ok())));
}

/// A child that ends 0.6 s after its start gives no reply under a direct limit of 200 ms and a run
/// deadline 250 ms away; a limit raised to 1 s, or by 500 ms, would read it.
#[test]
fn a_sub_second_limit_reaches_the_child_as_it_is_given() {
    assert_eq!(
        late_direct("aws-sub-second", "0.6", Duration::from_millis(200)),
        Ok(None)
    );
    assert_eq!(late_run("aws-sub-second-run", "0.6", 0.25), Ok(None));
    let read = |call: &dyn Fn(&str) -> bool| {
        (1..=5).any(|attempt| call(&format!("aws-sub-second-read-{attempt}")))
    };
    assert!(
        read(&|label| late_direct(label, "0", Duration::from_millis(900)) == Ok(Some(ok()))),
        "one of five calls reads a reply under a limit below one second"
    );
    assert!(
        read(&|label| late_run(label, "0", 0.9) == Ok(Some(ok()))),
        "one of five calls reads a reply under a run deadline below one second away"
    );
    let stand_in = StandIn::new("aws-sub-second-hang");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let begun = Instant::now();
    let hung = aws.call(
        &mut Record::new(&store),
        &call_words(&["ec2", "hang"]),
        Duration::from_millis(900),
    );
    assert_eq!(hung, Ok(None));
    assert!(
        begun.elapsed() >= Duration::from_millis(900),
        "a hanging child is held for the whole of a limit below one second: {:?}",
        begun.elapsed()
    );
    assert_eq!(
        late_direct("aws-sub-second-control", "0.6", Duration::from_secs(30)),
        Ok(Some(ok()))
    );
}

#[test]
fn a_nul_in_the_command_or_a_word_starts_no_child() {
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let describe = call_words(&["ec2", "describe-volumes"]);
    let stand_in = StandIn::new("aws-nul-command");
    let mut command = stand_in.aws();
    command.push_str(" ");
    command.push_code_point(0).expect("a code point");
    let aws = Aws::new(&command).expect("the command splits");
    assert_eq!(
        aws.call(&mut record, &describe, Duration::from_secs(30)),
        Ok(None)
    );
    assert!(stand_in.logged("calls.log").is_empty());

    for (id, started) in [(&b"EXP\0"[..], false), (&b"EXP1"[..], true)] {
        let stand_in = StandIn::new("aws-nul-word");
        let aws = Aws::new(&stand_in.aws()).expect("the command splits");
        let mut get = call_words(&["fis", "get-experiment", "--id", "EXP1"]);
        get[3] = OsString::from_vec(id.to_vec());
        let reply = aws.call(&mut record, &get, Duration::from_secs(30));
        assert_eq!(reply, Ok(started.then(ok)), "{id:?}");
        assert_eq!(
            stand_in.logged("calls.log").len(),
            usize::from(started),
            "{id:?}"
        );
    }
}

#[test]
fn the_aws_child_reads_the_caller_s_standard_input() {
    let name = "fis_controller::aws::the_aws_child_reads_the_caller_s_standard_input";
    if role().as_deref() != Some("stdin") {
        let scratch = crate::fis_support::Folder::new("aws-stdin");
        let input = scratch.file("input", b"{\"stdin\": 1}\n");
        let output = window_with_input(
            name,
            "stdin",
            &[],
            &[],
            std::fs::File::open(&input).expect("the input opens").into(),
        );
        passed("stdin", &output);
        return;
    }
    let stand_in = StandIn::new("aws-stdin-child");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let reply = aws.call(
        &mut record,
        &call_words(&["ec2", "stdin"]),
        Duration::from_secs(30),
    );
    assert_eq!(reply, Ok(Some(value(r#"{"stdin": 1}"#))));
}

/// The child starts with SIGXFSZ ignored where the calling process ignores it, and with its default
/// action where the calling process keeps that.
#[test]
fn the_aws_child_starts_with_the_caller_s_disposition_of_sigxfsz() {
    let name = "fis_controller::aws::the_aws_child_starts_with_the_caller_s_disposition_of_sigxfsz";
    let Some(role) = role() else {
        for (role, option) in [
            ("ignored", "--ignore-signal=XFSZ"),
            ("default", "--default-signal=XFSZ"),
        ] {
            passed(role, &window(name, role, &[option], &[]));
        }
        return;
    };
    let ignored = role == "ignored";
    assert_eq!(ignores(libc::SIGXFSZ), ignored, "{role}");
    let stand_in = StandIn::new("aws-xfsz");
    let aws = Aws::new(&stand_in.aws()).expect("the command splits");
    let store = Delivered::new();
    let mut record = Record::new(&store);
    let reply = aws.call(
        &mut record,
        &call_words(&["ec2", "ignored"]),
        Duration::from_secs(30),
    );
    let Ok(Some(Value::Object(reply))) = reply else {
        panic!("the stand-in replies with its mask: {reply:?}");
    };
    let Some(Value::String(mask)) = reply.get("ignored") else {
        panic!("the reply holds the mask: {reply:?}");
    };
    let mask = u64::from_str_radix(mask.to_str().expect("hexadecimal"), 16).expect("hexadecimal");
    assert_eq!(mask & (1 << (libc::SIGXFSZ - 1)) != 0, ignored, "{role}");
    assert!(ignores(libc::SIGPIPE), "the test process ignores SIGPIPE");
    assert_eq!(
        mask & (1 << (libc::SIGPIPE - 1)),
        0,
        "{role}: the child starts with SIGPIPE at its default"
    );
}

/// The stand-in's command and the mappings refusal hold under a temporary directory whose name holds
/// an apostrophe, a space, a backslash and a double quotation mark.
#[test]
fn the_stand_in_and_the_mappings_sentence_hold_under_a_temporary_directory_of_any_name() {
    let scratch = crate::fis_support::Folder::new("aws-quoted");
    let quoted = scratch.path().join("it's a \\ \"dir");
    crate::paths::tests::private_dir(&quoted).expect("the directory is made");
    let tmpdir = quoted.to_str().expect("the scratch path is UTF-8");
    for name in [
        "fis_controller::aws::a_reply_is_the_json_of_an_exit_0_and_every_other_end_is_none",
        "fis_controller::aws::a_call_gives_the_stand_in_its_words_and_the_caller_s_environment",
        "fis_controller::targets::the_mappings_file_is_a_regular_file_within_the_binder_s_byte_bound",
    ] {
        passed(name, &window(name, "quoted", &[], &[("TMPDIR", tmpdir)]));
    }
    std::fs::remove_dir(&quoted).expect("the directory is empty");
    let apostrophe = scratch.path().join("it's");
    crate::paths::tests::private_dir(&apostrophe).expect("the directory is made");
    let name = "fis_controller::targets::the_mappings_file_is_a_regular_file_within_the_binder_s_byte_bound";
    let tmpdir = apostrophe.to_str().expect("the scratch path is UTF-8");
    passed(
        name,
        &window(name, "apostrophe", &[], &[("TMPDIR", tmpdir)]),
    );
    std::fs::remove_dir(&apostrophe).expect("the directory is empty");
}

#[ignore = "a process case of the FIS controller: it starts the controller and its stand-ins as processes under time limits a loaded gate runner can exceed, so the job fis-controller runs it on the schedule and on dispatch, with --ignored"]
#[test]
fn a_start_makes_one_cli_attempt_whatever_the_parent_allows() {
    use crate::fis_support::process::{Fixture, Run, volume};
    use crate::fis_support::role_aws::{object, string};

    let mut fixture = Fixture::new("one-attempt");
    fixture.plan(
        Some(object(vec![
            ("volumes", Value::Array(vec![volume(&[])])),
            ("start_lost", Value::Integer(1u64.into())),
            ("delete_lost", Value::Bool(true)),
        ])),
        Some(object(vec![
            (
                "observe",
                Value::Array(vec![string("timeout"), string("stop")]),
            ),
            ("seconds", Value::Float(1.0)),
        ])),
    );
    let manifest = fixture.manifest(&[("duration_seconds", Value::Integer(10u64.into()))]);
    let ran = fixture.run_episode(Run {
        profile: Some("fis-family-stop"),
        manifest: Some(manifest),
        environ: vec![("AWS_MAX_ATTEMPTS", Some(OsString::from("5")))],
        ..Run::default()
    });
    assert_eq!(
        (ran.code, ran.text("verdict")),
        (Some(0), "HELD".to_owned()),
        "{}",
        ran.out()
    );
    let attempts: Vec<(String, String)> = fixture
        .logged("attempts.log")
        .iter()
        .map(|line| {
            let (verb, value) = line.split_once('=').expect("a verb and its attempts");
            (verb.to_owned(), value.to_owned())
        })
        .collect();
    let starts: Vec<&str> = attempts
        .iter()
        .filter(|(verb, _)| verb == "start-experiment")
        .map(|(_, value)| value.as_str())
        .collect();
    assert_eq!(
        starts,
        ["1", "1"],
        "the lost start is sent again at one attempt"
    );
    let others: std::collections::BTreeSet<&str> = attempts
        .iter()
        .filter(|(verb, _)| verb != "start-experiment")
        .map(|(verb, _)| verb.as_str())
        .collect();
    for verb in [
        "describe-volumes",
        "create-experiment-template",
        "get-experiment",
        "stop-experiment",
        "delete-experiment-template",
        "list-experiment-templates",
        "list-experiments",
        "describe-volume-status",
    ] {
        assert!(others.contains(verb), "{verb} is called: {attempts:?}");
    }
    let values: std::collections::BTreeSet<&str> = attempts
        .iter()
        .filter(|(verb, _)| verb != "start-experiment")
        .map(|(_, value)| value.as_str())
        .collect();
    assert_eq!(
        values,
        ["5"].into(),
        "every other verb keeps the parent's value"
    );
}
