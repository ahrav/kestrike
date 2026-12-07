//! The tests run `judge` with a `PATH` that resolves `python3` to the stand-in.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{FileExt, FileTypeExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, judge};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::python::hexdigest;

use crate::fis_support::{Scratch, delivered, hardware_manifest, member, member_mut, value};

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
read -r mode < "$state/mode"
printf '%s\n' "$$" > "$state/pid"
for word in "$@"; do printf '%s\n' "$word"; done > "$state/words"
case "$mode" in
never) exec /usr/bin/sleep 30 ;;
early) printf '{}\n'; exit 0 ;;
held | held-fail | held-never)
  while [ ! -e "$state/open" ]; do /usr/bin/sleep 0.01; done
  case "$mode" in
  held) printf '{}\n'; exit 0 ;;
  held-fail) printf '{}\n'; exit 3 ;;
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
    manifest: PathBuf,
}

struct HeldPipe {
    _reader: File,
    stat: File,
}

type Held = (Result<Judged, Interrupted>, HeldPipe);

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
        let manifest = scratch.file(
            "manifest.json",
            br#"{"version":1,"profiles":{},"platforms":{}}"#,
        );
        Self {
            manifest,
            scratch,
            environ,
            identity: value(IDENTITY),
        }
    }

    fn judgment<'a>(&'a self, receipt: &'a [u8], limit: Duration) -> Judgment<'a> {
        Judgment {
            top: Path::new("/checkout"),
            hardware_manifest: &self.manifest,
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

    fn stat(&self) -> File {
        let file =
            File::open(format!("/proc/{}/stat", self.pid())).expect("the live child's stat opens");
        assert!(!reaped(&file));
        file
    }

    fn fill_pipe(&self) {
        let base = fs::read_to_string(hardware_manifest()).expect("the hardware manifest reads");
        let mut document = value(&base);
        let Value::Object(profile) = member_mut(&mut document, &["profiles", "fis-read"]) else {
            panic!("a profile object")
        };
        profile.insert(
            "evidence",
            Value::String(Text::from(format!(
                "KESTRIKE_{}",
                "A".repeat(pipe_capacity())
            ))),
        );
        fs::write(&self.manifest, json::text(&document)).expect("the large profiles are written");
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

    /// The extra reader keeps a blocked write pending after the stand-in exits.
    fn hold(&self) -> HeldPipe {
        let stat = self.stat();
        let input = format!("/proc/{}/fd/0", self.pid());
        let held = File::open(&input).unwrap_or_else(|error| panic!("{input}: {error}"));
        let kind = held
            .metadata()
            .expect("the opened input is read")
            .file_type();
        assert!(kind.is_fifo(), "{input} is the profiles' pipe: {kind:?}");
        self.scratch.file("open", b"");
        HeldPipe {
            _reader: held,
            stat,
        }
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

fn reaped(stat: &File) -> bool {
    match stat.read_at(&mut [0], 0) {
        Ok(1) => false,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => true,
        other => panic!("the pinned process record: {other:?}"),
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
    let mut bench = Bench::new("judge-credit", "answer", "{}\n");
    let recorded = value(include_str!("../../src/hardware_lane/judge_recorded.json"));
    let Value::String(plain) = member(&recorded, &["manifests", "plain"]) else {
        panic!("the recorded manifest text")
    };
    let plain = plain.to_str().expect("the manifest is UTF-8");
    fs::write(&bench.manifest, plain).expect("the manifest is written whole");
    let Value::Array(rows) = member(&recorded, &["judge_launch"]) else {
        panic!("the recorded launches")
    };
    let name = value(r#""the launched identity""#);
    let row = rows
        .iter()
        .find(|row| member(row, &["name"]) == &name)
        .expect("the credited launch");
    bench.identity = member(row, &["expected"]).clone();
    let Value::String(name) = member(row, &["receipt_of"]) else {
        panic!("the recorded receipt name")
    };
    let receipt = member(&recorded, &["receipts", name.to_str().expect("UTF-8")]);
    let receipt = json::text(receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    let utf16: Vec<u8> = receipt.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for input in [utf16, [b"\xef\xbb\xbf", receipt.as_bytes()].concat()] {
        assert!(unjudged(bench.judge(&input)).starts_with("the receipt is no JSON document: "));
    }
    let manifest = value(plain);
    assert_eq!(
        bench.read("input"),
        json::text(member(&manifest, &["profiles"])).as_bytes()
    );
    let words = String::from_utf8(bench.read("words")).expect("UTF-8");
    let program = words
        .strip_prefix("-I\n-B\n-c\n")
        .and_then(|rest| rest.strip_suffix("\n/checkout/scripts/hardware-lane.py\n"))
        .expect("the registry command");
    assert_eq!(
        hexdigest(program.as_bytes()),
        "414191203c1a14f8525247018850071b2d98a4b3059d78ebe5946adf1d0f82e1"
    );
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
    let bench = Bench::new("judge-reasons", "answer", "{}\n");
    assert_eq!(
        bench.judge(b"{}"),
        reasons(&[
            "the receipt names profile None, not the launched 'fis-read'",
            "the receipt names role None, not the launched 'owner'",
            "the receipt names episode None, not the launched 'e1'",
            "the receipt names revision None, not the launched 'abc'",
            "the receipt records mappings [], not the launched None",
            "the manifest declares no profile 'fis-read'",
        ])
    );
}

#[test]
fn the_lane_s_refusal_is_no_credit_and_carries_its_text() {
    let bench = Bench::new("judge-raised", "answer", "{\"refused\": \"no manifest\"}\n");
    assert_eq!(unjudged(bench.judge(b"{}")), "no manifest");
}

#[test]
fn a_child_that_cannot_start_gives_no_answer() {
    let bench = Bench::new("judge-absent", "answer", "{}\n");
    assert!(matches!(bench.judge(b"{}"), Judged::Reasons(_)));
    fs::remove_file(bench.path("python3")).expect("the executable is removed");
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::new("judge-unstartable", "answer", "{}\n");
    assert!(matches!(bench.judge(b"{}"), Judged::Reasons(_)));
    fs::remove_file(bench.path("pid")).expect("the control marker is removed");
    fs::remove_file(bench.path("python3")).expect("the stand-in is removed");
    executable(&bench.path("python3"), "#!/nonexistent/interpreter\n");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the registry's check gave no answer: "),
        "{why}"
    );
    assert!(!bench.path("pid").exists());
}

#[test]
fn an_exit_other_than_0_gives_no_answer_whatever_the_child_wrote() {
    let bench = Bench::new("judge-exit", "fail", "{}\n");
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the registry's check exited 3: the lane broke"
    );
}

#[test]
fn an_answer_of_another_shape_gives_no_answer() {
    for (at, answer) in [
        "{\"a\": 1}\n",
        "{\"refused\":0}\n",
        "{\"fault\":null}\n",
        "{\"refused\":\"x\",\"refused\":\"y\"}\n",
        "{}\n{}\n",
        "{}",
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
            why.starts_with("the registry's child replied "),
            "{answer}: {why}"
        );
    }
    let bench = Bench::new("judge-bytes", "answer", "");
    fs::write(bench.path("answer"), b"[\"\xff\"]").expect("the answer is written");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the registry's check gave no answer: "),
        "{why}"
    );
}

#[test]
fn the_limit_kills_and_reaps_a_child_that_never_reads_with_the_write_unended() {
    for (label, broken) in [("judge-limit", true), ("judge-fits", false)] {
        let bench = Bench::new(label, "never", "{}\n");
        if broken {
            bench.fill_pipe();
        }
        let store = Delivered::new();
        let mut record = Record::new(&store);
        let limit = Duration::from_millis(1500);
        let begun = Instant::now();
        let (judged, stat) = thread::scope(|scope| {
            let monitor = scope.spawn(|| bench.stat());
            let judged = judge(&mut record, &bench.judgment(b"{}", limit)).expect("no signal");
            (judged, monitor.join().expect("the child's record opened"))
        });
        let took = begun.elapsed();
        assert!(took >= limit, "{label}: {took:?}");
        assert!(took < Duration::from_secs(20), "{label}: {took:?}");
        let why = unjudged(judged);
        assert!(
            why.starts_with("the registry's check gave no answer: timed out after 1.5s"),
            "{label}: {why}"
        );
        assert_eq!(
            why.ends_with("; the profiles' write ended with: Broken pipe (os error 32)"),
            broken,
            "{label}: {why}"
        );
        assert!(reaped(&stat), "{label}");
    }
}

#[test]
fn an_answer_from_a_child_that_left_the_profiles_unread_is_no_credit() {
    let bench = Bench::new("judge-early", "early", "");
    bench.fill_pipe();
    let why = unjudged(bench.judge(b"{}"));
    assert_eq!(
        why,
        "the profiles did not reach the registry whole: the write ended with: Broken pipe (os error 32)"
    );
}

#[test]
fn a_signal_while_the_child_runs_ends_the_judge_with_the_child_killed_and_reaped() {
    let bench = Bench::new("judge-signal", "never", "[]");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, stat) = thread::scope(|scope| {
        let monitor = scope.spawn(|| {
            bench.asleep();
            let stat = bench.stat();
            store.deliver(Signal::Terminate);
            stat
        });
        let ended = judge(&mut record, &bench.judgment(b"{}", Duration::from_secs(25)));
        (ended, monitor.join().expect("the child was running"))
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(reaped(&stat));

    for armed in [true, false] {
        let bench = Bench::new("judge-stored", "answer", "{}\n");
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
            assert!(matches!(ended, Ok(Judged::Reasons(_))));
            assert!(bench.path("pid").exists());
        }
    }
}

#[test]
fn an_answer_behind_a_write_that_has_not_ended_is_no_credit() {
    let receipt = b"{}";
    for (mode, expected) in [
        (
            "held",
            "the profiles did not reach the registry whole: the write did not end",
        ),
        (
            "held-fail",
            "the registry's check exited 3: ; the profiles' write did not end",
        ),
    ] {
        let bench = Bench::new(&format!("judge-{mode}"), mode, "");
        bench.fill_pipe();
        let (judged, pipe) = bench.held(&mut unarmed(), receipt, Duration::from_secs(30));
        assert_eq!(unjudged(judged.expect("no signal")), expected, "{mode}");
        drop(pipe);
    }
    let bench = Bench::new("judge-held-fits", "held", "");
    let (judged, pipe) = bench.held(&mut unarmed(), b"{}", Duration::from_secs(30));
    assert!(
        matches!(judged, Ok(Judged::Reasons(_))),
        "a write that ended: {judged:?}"
    );
    drop(pipe);
}

#[test]
fn the_limit_and_a_signal_end_a_judge_whose_profiles_write_cannot_end() {
    let receipt = b"{}";
    let bench = Bench::new("judge-held-limit", "held-never", "");
    bench.fill_pipe();
    let begun = Instant::now();
    let (judged, pipe) = bench.held(&mut unarmed(), receipt, Duration::from_millis(1500));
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
        why.starts_with("the registry's check gave no answer: timed out after 1.5s"),
        "{why}"
    );
    assert!(why.ends_with("; the profiles' write did not end"), "{why}");
    assert!(reaped(&pipe.stat));
    drop(pipe);

    let bench = Bench::new("judge-held-signal", "held-never", "");
    bench.fill_pipe();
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
        let ended = judge(&mut record, &bench.judgment(receipt, limit));
        let returned = Instant::now();
        let (sent, pipe) = holder.join().expect("the stand-in's input opens");
        (ended, returned.saturating_duration_since(sent), pipe)
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(
        sent < Duration::from_secs(2),
        "the signal's return waits for no write: {sent:?}"
    );
    assert!(reaped(&pipe.stat));
    drop(pipe);
}

#[test]
fn an_answer_of_another_shape_is_quoted_whole() {
    let answer = format!("'\u{e9}{}\nthe rest of the answer", "x".repeat(197));
    let bench = Bench::new("judge-long-shape", "answer", &answer);
    let expected = format!("the registry's child replied {}", Text::from(answer).repr());
    assert_eq!(unjudged(bench.judge(b"{}")), expected);
}

#[test]
fn the_registry_fault_and_the_unreadable_launch_inputs_are_unjudged() {
    let bench = Bench::new(
        "judge-fault",
        "answer",
        "{\"fault\":\"TypeError: faulty\"}\n",
    );
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the registry's check raised TypeError: faulty"
    );
    let mut bench = Bench::new("judge-identity", "answer", "{}\r");
    bench.identity = Value::Null;
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "the launched identity: null stands where an object is read by key"
    );
    assert!(bench.path("pid").exists());
    fs::remove_file(bench.path("pid")).expect("the marker is cleared");
    assert!(unjudged(bench.judge(b"{")).starts_with("the receipt is no JSON document: "));
    assert!(!bench.path("pid").exists());
    assert_eq!(
        unjudged(bench.judge(b"\xff")),
        "the receipt is not UTF-8 from byte 0"
    );
}

#[test]
fn a_signal_in_the_wait_for_the_profiles_writer_ends_the_judge_at_once() {
    let receipt = b"{}";
    let bench = Bench::new("judge-grace-signal", "held-never", "");
    bench.fill_pipe();
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, sent, pipe) = thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let pipe = bench.hold();
            let stat = &pipe.stat;
            let deadline = Instant::now() + Duration::from_secs(20);
            while !reaped(stat) {
                assert!(Instant::now() < deadline, "the limit ends the stand-in");
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(300));
            store.deliver(Signal::Terminate);
            (Instant::now(), pipe)
        });
        let limit = Duration::from_millis(1500);
        let ended = judge(&mut record, &bench.judgment(receipt, limit));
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
