//! The tests run `judge` with a `PATH` that resolves `python3` to the stand-in.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, LINES, judge};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{Text, Value};
use kestrike_tools::python::hexdigest;

use crate::fis_support::stand_in::gone;
use crate::fis_support::{Scratch, delivered, tree, value};

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
read -r mode < "$state/mode"
printf '%s\n' "$$" > "$state/pid"
for word in "$@"; do printf '%s\n' "$word"; done > "$state/words"
case "$mode" in
never) exec /usr/bin/sleep 30 ;;
early) printf '[]'; exit 0 ;;
held | held-fail | held-never)
  while [ ! -e "$state/open" ]; do /usr/bin/sleep 0.01; done
  case "$mode" in
  held) printf '[]'; exit 0 ;;
  held-fail) printf '[]'; exit 3 ;;
  esac
  exec /usr/bin/sleep 30 ;;
esac
/usr/bin/env > "$state/environment"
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

type Held = (Result<Judged, Interrupted>, File);

fn sleeps_30(cmdline: &[u8]) -> bool {
    let Some(words) = cmdline.strip_suffix(b"\0") else {
        return false;
    };
    let mut words = words.rsplit(|byte| *byte == 0);
    words.next() == Some(&b"30"[..]) && words.next().is_some_and(|word| word.ends_with(b"sleep"))
}

#[test]
fn the_last_sleep_is_told_by_its_last_two_words_whatever_names_the_program() {
    let stand_in = b"/bin/sh\0/scratch/python3\0-I\0-c\0lines\0/manifests/hardware.json\0{}\0";
    let rows: [(&[u8], bool); 9] = [
        (b"/usr/bin/sleep\x0030\0", true),
        (b"sleep\x0030\0", true),
        (b"/usr/bin/coreutils\0--coreutils-prog=sleep\x0030\0", true),
        (stand_in, false),
        (b"/usr/bin/sleep\x000.01\0", false),
        (b"/usr/bin/sleep\x00300\0", false),
        (b"/bin/sh\0-c\0/usr/bin/sleep 30\0", false),
        (b"/usr/bin/sleep\x0030", false),
        (b"30\0", false),
    ];
    for (cmdline, asleep) in rows {
        let shown = String::from_utf8_lossy(cmdline).replace('\0', " ");
        assert_eq!(sleeps_30(cmdline), asleep, "{shown}");
    }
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
        scratch.file("mode", format!("{mode}\n").as_bytes());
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

    fn asleep(&self) {
        let cmdline = format!("/proc/{}/cmdline", self.pid());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !fs::read(&cmdline).is_ok_and(|words| sleeps_30(&words)) {
            assert!(
                Instant::now() < deadline,
                "the stand-in reached its last sleep"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// `hold` opens a reader on the receipt pipe before releasing the stand-in; the pipe stays open
    /// while the caller keeps the returned file.
    fn hold(&self) -> File {
        let input = format!("/proc/{}/fd/0", self.pid());
        let held = File::open(&input).unwrap_or_else(|error| panic!("{input}: {error}"));
        let kind = held
            .metadata()
            .expect("the opened input is read")
            .file_type();
        assert!(kind.is_fifo(), "{input} is the receipt's pipe: {kind:?}");
        self.scratch.file("open", b"");
        held
    }

    fn held(&self, record: &mut Record<'_>, receipt: &[u8], limit: Duration) -> Held {
        thread::scope(|scope| {
            let holder = scope.spawn(|| self.hold());
            let judged = judge(record, &self.judgment(receipt, limit));
            let pipe = holder.join().expect("the stand-in's input opens");
            (judged, pipe)
        })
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
            bench.asleep();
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
        let (judged, pipe) = bench.held(&mut unarmed(), &receipt, Duration::from_secs(30));
        assert_eq!(unjudged(judged.expect("no signal")), expected, "{mode}");
        drop(pipe);
    }
    let bench = Bench::new("judge-held-fits", "held", "");
    let (judged, pipe) = bench.held(&mut unarmed(), b"{}", Duration::from_secs(30));
    assert_eq!(judged, Ok(reasons(&[])), "a write that ended");
    drop(pipe);
}

#[test]
fn the_limit_and_a_signal_end_a_judge_whose_receipt_s_write_cannot_end() {
    let receipt = vec![b' '; pipe_capacity() + 1];
    let bench = Bench::new("judge-held-limit", "held-never", "");
    let begun = Instant::now();
    let (judged, pipe) = bench.held(&mut unarmed(), &receipt, Duration::from_millis(1500));
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(3500),
        "one grace is spent: {took:?}"
    );
    assert!(
        took < Duration::from_millis(5400),
        "one grace and no more: {took:?}"
    );
    let why = unjudged(judged.expect("no signal"));
    assert!(
        why.starts_with("the hardware judge gave no answer: timed out after 1.5s"),
        "{why}"
    );
    assert!(why.ends_with("; the receipt's write did not end"), "{why}");
    assert!(gone(bench.pid().parse().expect("a process id")));
    drop(pipe);

    let bench = Bench::new("judge-held-signal", "held-never", "");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, sent, pipe) = thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let pipe = bench.hold();
            bench.asleep();
            store.deliver(Signal::Terminate);
            (Instant::now(), pipe)
        });
        let limit = Duration::from_secs(25);
        let ended = judge(&mut record, &bench.judgment(&receipt, limit));
        let returned = Instant::now();
        let (sent, pipe) = holder.join().expect("the stand-in's input opens");
        (ended, returned.saturating_duration_since(sent), pipe)
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(
        sent < Duration::from_secs(2),
        "the signal's return waits for no write: {sent:?}"
    );
    assert!(gone(bench.pid().parse().expect("a process id")));
    drop(pipe);
}

#[test]
fn an_answer_of_another_shape_is_quoted_to_200_characters() {
    let answer = format!("'\u{e9}{}\nthe rest of the answer", "x".repeat(197));
    let bench = Bench::new("judge-long-shape", "answer", &answer);
    let expected = format!(
        "the hardware judge answered neither its reasons nor its refusal: \"'\u{e9}{}\\n\"",
        "x".repeat(197)
    );
    assert_eq!(unjudged(bench.judge(b"{}")), expected);
}

#[test]
fn the_child_s_lines_are_the_ten_lines_and_name_three_names_the_lane_defines() {
    assert_eq!(
        hexdigest(LINES.as_bytes()),
        "e1eb55d55e651ea47494020a90decf0b3422ed7709537c73968709e988b4a1cb"
    );
    let lane = fs::read_to_string(tree().join("scripts/hardware-lane.py")).expect("the lane reads");
    for defined in ["def judge_launch(", "FAULTS = (", "Stop = "] {
        assert!(
            lane.lines().any(|line| line.starts_with(defined)),
            "{defined}"
        );
        let name = defined
            .trim_start_matches("def ")
            .trim_end_matches([' ', '=', '(']);
        assert!(LINES.contains(&format!("lane.{name}")), "{name}");
    }
}

#[test]
fn a_signal_in_the_wait_for_the_receipt_s_writer_ends_the_judge_at_once() {
    let receipt = vec![b' '; pipe_capacity() + 1];
    let bench = Bench::new("judge-grace-signal", "held-never", "");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, sent, pipe) = thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let pipe = bench.hold();
            let pid = bench.pid().parse().expect("a process id");
            let deadline = Instant::now() + Duration::from_secs(20);
            while !gone(pid) {
                assert!(Instant::now() < deadline, "the limit ends the stand-in");
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(300));
            store.deliver(Signal::Terminate);
            (Instant::now(), pipe)
        });
        let limit = Duration::from_millis(1500);
        let ended = judge(&mut record, &bench.judgment(&receipt, limit));
        let returned = Instant::now();
        let (sent, pipe) = holder.join().expect("the stand-in's input opens");
        (ended, returned.saturating_duration_since(sent), pipe)
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(
        sent < Duration::from_millis(1000),
        "the signal ends the writer's wait: {sent:?}"
    );
    drop(pipe);
}

#[test]
fn a_judgment_s_debug_text_counts_the_environment_and_the_receipt() {
    let bench = Bench::new("judge-debug", "answer", "[]");
    let mut environ = bench.environ.clone();
    environ.push((
        OsString::from("AWS_SECRET_ACCESS_KEY"),
        OsString::from("sentinel-secret"),
    ));
    let receipt = b"sentinel-receipt-bytes";
    let judgment = Judgment {
        environ: &environ,
        ..bench.judgment(receipt, Duration::from_secs(1))
    };
    let shown = format!("{judgment:?}");
    assert!(!shown.contains("sentinel"), "{shown}");
    assert!(!shown.contains("115, 101, 110"), "{shown}");
    assert!(shown.contains("environ_variables: 3"), "{shown}");
    assert!(shown.contains("receipt_bytes: 22"), "{shown}");
}

fn unarmed() -> Record<'static> {
    Record::new(delivered())
}

const SHARED_STREAM: &str = r#"import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
receipt, expected = json.loads(sys.stdin.buffer.read()), json.loads(sys.argv[3])
try:
    answer = lane.judge_launch(sys.argv[2], receipt, expected)
except (*lane.FAULTS, RecursionError, lane.Stop) as error:
    answer = {"raised": str(error)}
json.dump(answer, sys.stdout)
"#;

const LANE_FILE: &str = r#"SAID
FAULTS = (OSError, ValueError, KeyError, TypeError, AttributeError)
Stop = type("Stop", (Exception,), {})


def judge_launch(manifest, receipt, expected):
    SAID
    credited = receipt == {"hardware": {"credited": True}} and expected["episode"] == "e1"
    return [] if credited else [f"another launch of {manifest}"]
"#;

#[test]
fn a_lane_file_that_prints_at_its_load_is_judged_as_one_that_prints_nothing() {
    let python = super::judged::host_program("python3");
    let directory = python.parent().expect("python3 stands in a directory");
    let environ: Environ = vec![(OsString::from("PATH"), directory.into())];
    let receipt = br#"{"hardware": {"credited": true}}"#;
    let manifest = Path::new("/manifests/hardware.json");
    let identity = value(IDENTITY);
    for prints in [false, true] {
        let scratch = Scratch::new("judge-lane-prints");
        let said = if prints {
            "print('the lane says')"
        } else {
            "pass"
        };
        fs::create_dir(scratch.path().join("scripts")).expect("the scripts directory is made");
        let lane = scratch.file(
            "scripts/hardware-lane.py",
            LANE_FILE.replace("SAID", said).as_bytes(),
        );
        let judgment = Judgment {
            top: scratch.path(),
            hardware_manifest: manifest,
            identity: &identity,
            receipt,
            limit: Duration::from_secs(60),
            environ: &environ,
        };
        let judged = judge(&mut unarmed(), &judgment).expect("an unarmed record raises nothing");
        assert_eq!(judged, reasons(&[]), "prints: {prints}");
        let other = Judgment {
            receipt: b"{}",
            ..judgment
        };
        let judged = judge(&mut unarmed(), &other).expect("an unarmed record raises nothing");
        let refused = reasons(&["another launch of /manifests/hardware.json"]);
        assert_eq!(judged, refused, "prints: {prints}");

        let mut shared = Command::new(&python)
            .args(["-I", "-c", SHARED_STREAM])
            .arg(&lane)
            .arg(manifest)
            .arg(IDENTITY)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the control's child starts");
        let mut input = shared.stdin.take().expect("the control's input is piped");
        input.write_all(receipt).expect("the receipt is written");
        drop(input);
        let output = shared.wait_with_output().expect("the control's child ends");
        assert!(output.status.success(), "{output:?}");
        let answer = String::from_utf8(output.stdout).expect("UTF-8");
        let expected = if prints {
            "the lane says\nthe lane says\n[]"
        } else {
            "[]"
        };
        assert_eq!(
            answer, expected,
            "an answer on the lane's stream holds its text"
        );
    }
}
