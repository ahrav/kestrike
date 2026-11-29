//! The tests run `judge` with a `PATH` that resolves `python3` to the stand-in.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, LINES, judge};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Text, Value};

use crate::fis_support::stand_in::gone;
use crate::fis_support::{Scratch, delivered, value};

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
printf '%s\n' "$$" > "$state/pid"
for word in "$@"; do printf '%s\n' "$word"; done > "$state/words"
/usr/bin/env > "$state/environment"
mode="$(/usr/bin/cat "$state/mode")"
case "$mode" in
never) exec /usr/bin/sleep 30 ;;
early) printf '[]'; exit 0 ;;
held) exec 3<&0; /usr/bin/sleep 5 <&3 > /dev/null 2>&1 & printf '[]'; exit 0 ;;
held-fail) exec 3<&0; /usr/bin/sleep 5 <&3 > /dev/null 2>&1 & printf '[]'; exit 3 ;;
esac
/usr/bin/cat > "$state/input"
case "$mode" in
fail) /usr/bin/cat "$state/answer"; printf 'the lane broke\n' >&2; exit 3 ;;
esac
/usr/bin/cat "$state/answer"
"#;

const IDENTITY: &str = r#"{"profile": "fis-read", "role": "owner", "episode": "e1", "revision": "abc", "mappings": null}"#;

struct Bench {
    scratch: Scratch,
    environ: Environ,
    identity: Value,
}

fn executable(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"/bin/cat > "$1" && /bin/chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the writer starts");
    let mut input = writer.stdin.take().expect("the writer's input is piped");
    input
        .write_all(text.as_bytes())
        .expect("the text reaches the writer");
    drop(input);
    let status = writer.wait().expect("the writer ends");
    assert!(status.success(), "{} is written: {status}", path.display());
}

impl Bench {
    fn new(label: &str, mode: &str, answer: &str) -> Self {
        let scratch = Scratch::new(label);
        executable(&scratch.path().join("python3"), STAND_IN);
        scratch.file("mode", mode.as_bytes());
        scratch.file("answer", answer.as_bytes());
        let environ = vec![
            (OsString::from("PATH"), scratch.path().into()),
            (OsString::from("JUDGE_CASE"), OsString::from(label)),
        ];
        Self {
            scratch,
            environ,
            identity: value(IDENTITY),
        }
    }

    fn judgment<'a>(&'a self, receipt: &'a [u8], limit: Duration) -> Judgment<'a> {
        Judgment {
            top: Path::new("/checkout"),
            hardware_manifest: Path::new("/manifests/hardware.json"),
            identity: &self.identity,
            receipt,
            limit,
            environ: &self.environ,
        }
    }

    fn judge(&self, receipt: &[u8]) -> Judged {
        let store = Delivered::new();
        let mut record = Record::new(&store);
        judge(
            &mut record,
            &self.judgment(receipt, Duration::from_secs(30)),
        )
        .expect("an unarmed record raises nothing")
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn pid(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(pid) = fs::read_to_string(self.path("pid"))
                && pid.ends_with('\n')
            {
                return pid.trim().to_owned();
            }
            assert!(Instant::now() < deadline, "the stand-in wrote its id");
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn unjudged(judged: Judged) -> String {
    match judged {
        Judged::Unjudged(why) => why.to_str().expect("UTF-8").to_owned(),
        Judged::Reasons(reasons) => panic!("the judge gave reasons: {reasons:?}"),
    }
}

fn reasons(reasons: &[&str]) -> Judged {
    Judged::Reasons(reasons.iter().map(|reason| Text::from(*reason)).collect())
}

fn pipe_capacity() -> usize {
    let maps = fs::read_to_string("/proc/self/smaps").expect("the mappings read");
    let kilobytes: usize = maps
        .lines()
        .find_map(|line| line.strip_prefix("KernelPageSize:"))
        .and_then(|size| size.trim().strip_suffix("kB"))
        .and_then(|size| size.trim().parse().ok())
        .expect("the mappings name the page size");
    16 * kilobytes * 1024
}

#[test]
fn an_empty_list_credits_and_the_child_gets_the_words_the_environment_and_the_bytes() {
    let bench = Bench::new("judge-credit", "answer", "[]");
    let receipt = b"{\"hardware\": {\"credited\": true}}\n\xff".to_vec();
    assert_eq!(bench.judge(&receipt), reasons(&[]));
    assert_eq!(bench.read("input"), receipt);
    let words = String::from_utf8(bench.read("words")).expect("UTF-8");
    let expected = format!(
        "-I\n-c\n{LINES}\n/checkout/scripts/hardware-lane.py\n/manifests/hardware.json\n{}\n",
        r#"{"profile":"fis-read","role":"owner","episode":"e1","revision":"abc","mappings":null}"#
    );
    assert_eq!(words, expected);
    let environment = String::from_utf8(bench.read("environment")).expect("UTF-8");
    let mut names: Vec<&str> = environment
        .lines()
        .filter_map(|line| line.split('=').next())
        .filter(|name| !["PWD", "SHLVL", "_", "OLDPWD"].contains(name))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["JUDGE_CASE", "PATH"], "{environment}");
}

#[test]
fn a_list_of_texts_is_the_judge_s_reasons() {
    let bench = Bench::new("judge-reasons", "answer", r#"["first \u00e9", "second"]"#);
    assert_eq!(bench.judge(b"{}"), reasons(&["first \u{e9}", "second"]));
}

#[test]
fn the_lane_s_refusal_is_no_credit_and_carries_its_text() {
    let bench = Bench::new("judge-raised", "answer", r#"{"raised": "no manifest"}"#);
    assert_eq!(unjudged(bench.judge(b"{}")), "no manifest");
}

#[test]
fn a_child_that_cannot_start_gives_no_answer() {
    let scratch = Scratch::new("judge-absent");
    let bench = Bench {
        environ: vec![(OsString::from("PATH"), scratch.path().into())],
        scratch,
        identity: value(IDENTITY),
    };
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::new("judge-unstartable", "answer", "[]");
    fs::remove_file(bench.path("python3")).expect("the stand-in is removed");
    executable(&bench.path("python3"), "#!/nonexistent/interpreter\n");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the hardware judge gave no answer: "),
        "{why}"
    );
    assert!(!bench.path("pid").exists());
}

#[test]
fn an_exit_other_than_0_gives_no_answer_whatever_the_child_wrote() {
    let bench = Bench::new("judge-exit", "fail", "[]");
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the hardware judge exited 3: the lane broke"
    );
}

#[test]
fn an_answer_of_another_shape_gives_no_answer() {
    for (at, answer) in [
        r#"{"a": 1}"#,
        "[1]",
        r#"["reason", null]"#,
        "not json",
        r#"{"raised": 1}"#,
        r#"{"raised": "x", "more": 1}"#,
        "",
        "null",
        r#""[]""#,
        "[] []",
    ]
    .into_iter()
    .enumerate()
    {
        let bench = Bench::new(&format!("judge-shape-{at}"), "answer", answer);
        let why = unjudged(bench.judge(b"{}"));
        assert!(
            why.starts_with("the hardware judge answered neither its reasons nor its refusal: "),
            "{answer}: {why}"
        );
    }
    let bench = Bench::new("judge-bytes", "answer", "");
    fs::write(bench.path("answer"), b"[\"\xff\"]").expect("the answer is written");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the hardware judge gave no answer: "),
        "{why}"
    );
}

#[test]
fn the_limit_kills_and_reaps_a_child_that_never_reads_with_the_write_unended() {
    let pipe = pipe_capacity();
    for (label, size, broken) in [("judge-limit", pipe + 1, true), ("judge-fits", 16, false)] {
        let bench = Bench::new(label, "never", "[]");
        let receipt = vec![b' '; size];
        let store = Delivered::new();
        let mut record = Record::new(&store);
        let limit = Duration::from_millis(1500);
        let begun = Instant::now();
        let judged = judge(&mut record, &bench.judgment(&receipt, limit)).expect("no signal");
        let took = begun.elapsed();
        assert!(took >= limit, "{label}: {took:?}");
        assert!(took < Duration::from_secs(20), "{label}: {took:?}");
        let why = unjudged(judged);
        assert!(
            why.starts_with("the hardware judge gave no answer: timed out after 1.5s"),
            "{label}: {why}"
        );
        assert_eq!(
            why.ends_with("; the receipt's write ended with: Broken pipe (os error 32)"),
            broken,
            "{label}: {why}"
        );
        assert!(gone(bench.pid().parse().expect("a process id")), "{label}");
        assert!(!bench.path("input").exists(), "{label}");
    }
}

#[test]
fn an_answer_from_a_child_that_left_the_receipt_unread_is_no_credit() {
    let bench = Bench::new("judge-early", "early", "");
    let receipt = vec![b' '; pipe_capacity() + 1];
    let why = unjudged(bench.judge(&receipt));
    assert_eq!(
        why,
        "the receipt's bytes did not reach the judge whole: the write ended with: Broken pipe (os error 32)"
    );
}

#[test]
fn a_signal_while_the_child_runs_ends_the_judge_with_the_child_killed_and_reaped() {
    let bench = Bench::new("judge-signal", "never", "[]");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let ended = thread::scope(|scope| {
        scope.spawn(|| {
            bench.pid();
            store.deliver(Signal::Terminate);
        });
        judge(&mut record, &bench.judgment(b"{}", Duration::from_secs(25)))
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(gone(bench.pid().parse().expect("a process id")));

    for armed in [true, false] {
        let bench = Bench::new("judge-stored", "answer", "[]");
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let ended = judge(&mut record, &bench.judgment(b"{}", Duration::from_secs(25)));
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Interrupt)));
            assert!(!bench.path("pid").exists());
        } else {
            assert_eq!(ended, Ok(reasons(&[])));
            assert!(bench.path("pid").exists());
        }
    }
}

#[test]
fn an_answer_behind_a_write_that_has_not_ended_is_no_credit() {
    let receipt = vec![b' '; pipe_capacity() + 1];
    for (mode, expected) in [
        (
            "held",
            "the receipt's bytes did not reach the judge whole: the write did not end",
        ),
        (
            "held-fail",
            "the hardware judge exited 3: ; the receipt's write did not end",
        ),
    ] {
        let bench = Bench::new(&format!("judge-{mode}"), mode, "");
        assert_eq!(unjudged(bench.judge(&receipt)), expected, "{mode}");
    }
    let bench = Bench::new("judge-held-fits", "held", "");
    assert_eq!(bench.judge(b"{}"), reasons(&[]), "a write that ended");
}
