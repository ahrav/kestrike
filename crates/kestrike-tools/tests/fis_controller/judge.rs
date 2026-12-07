//! The tests run `judge` with a `PATH` that resolves `python3` to the stand-in.

use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::fs::{FileExt, FileTypeExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, judge};
use kestrike_tools::host_stop::{Delivered, Interrupted, Record, Signal};
use kestrike_tools::json::{self, Text, Value};
use kestrike_tools::python::hexdigest;

use super::case_support::script;
use crate::fis_support::{Scratch, delivered, hardware_manifest, member, member_mut, value};

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
read -r mode < "$state/mode"
printf '%s\n' "$$" > "$state/pid"
for word in "$@"; do printf '%s\n' "$word"; done > "$state/words"
case "$mode" in
never) exec /usr/bin/sleep 30 ;;
signal) exec /usr/bin/flock --no-fork --timeout 600 "$state/watchdog" /usr/bin/true ;;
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

impl Bench {
    fn new(label: &str, mode: &str, answer: &str) -> Self {
        let scratch = Scratch::new(label);
        script(&scratch.path().join("python3"), STAND_IN);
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

    fn published_pid(&self) -> Option<String> {
        match fs::read_to_string(self.path("pid")) {
            Ok(pid) => pid.strip_suffix('\n').map(str::to_owned),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("the stand-in's pid: {error}"),
        }
    }

    fn pid(&self) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(pid) = self.published_pid() {
                return pid;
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
        self.until_command(Duration::from_secs(20), sleeps_30);
    }

    fn until_command(&self, limit: Duration, waiting: impl Fn(&[u8]) -> bool) {
        let cmdline = format!("/proc/{}/cmdline", self.pid());
        let deadline = Instant::now() + limit;
        while !fs::read(&cmdline).is_ok_and(|words| waiting(&words)) {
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

fn credited(bench: &mut Bench) -> (Value, Value) {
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
    (value(plain), receipt.clone())
}

#[test]
fn an_empty_list_credits_and_the_child_gets_the_words_the_environment_and_the_bytes() {
    let mut bench = Bench::new("judge-credit", "answer", "{}\n");
    let (manifest, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    let utf16: Vec<u8> = receipt.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for input in [utf16, [b"\xef\xbb\xbf", receipt.as_bytes()].concat()] {
        assert!(unjudged(bench.judge(&input)).starts_with("the receipt is no JSON document: "));
    }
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
    let mut variables: Vec<&str> = environment
        .lines()
        .filter(|line| {
            !line
                .split_once('=')
                .is_some_and(|(key, _)| matches!(key, "PWD" | "SHLVL" | "_" | "OLDPWD"))
        })
        .collect();
    variables.sort_unstable();
    assert_eq!(
        variables,
        [
            "JUDGE_CASE=judge-credit",
            &format!("PATH={}", bench.scratch.path().display())
        ],
        "{environment}"
    );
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
    script(&bench.path("python3"), "#!/nonexistent/interpreter\n");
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
        "[]\n",
        "[1]\n",
        "[\"reason\", null]\n",
        "not json\n",
        "{\"raised\": 1}\n",
        "{\"refused\": \"x\", \"more\": 1}\n",
        "",
        "null\n",
        "\"[]\"\n",
        "[] []\n",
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

/// Both rows require the deadline's error. A published PID with an open status handle also
/// exposes the reap. A missing status entry or a return before publication leaves only the error.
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
            let (done, returned) = std::sync::mpsc::channel::<()>();
            let bench = &bench;
            let monitor = scope.spawn(move || {
                let pid = loop {
                    if let Some(pid) = bench.published_pid() {
                        break Some(pid);
                    }
                    if returned.recv_timeout(Duration::from_millis(5))
                        != Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                    {
                        break bench.published_pid();
                    }
                }?;
                match File::open(format!("/proc/{pid}/stat")) {
                    Ok(stat) => Some(stat),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => panic!("the child's status: {error}"),
                }
            });
            let judged = judge(&mut record, &bench.judgment(b"{}", limit)).expect("no signal");
            drop(done);
            (judged, monitor.join().expect("the status observer ends"))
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
        if let Some(stat) = stat {
            assert!(reaped(&stat), "{label}");
        }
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
    let bench = Bench::new("judge-signal", "signal", "{}\n");
    let lock = File::create_new(bench.path("watchdog")).expect("a private watchdog lock");
    lock.lock().expect("the watchdog holds the lock");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, within_watchdog, stat) = thread::scope(|scope| {
        let (done, returned) = std::sync::mpsc::channel::<()>();
        let watchdog = scope.spawn(move || {
            let outcome = returned.recv_timeout(Duration::from_secs(120));
            drop(lock);
            outcome == Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        });
        let monitor = scope.spawn(|| {
            bench.until_command(Duration::from_secs(120), |words| {
                words.starts_with(b"/usr/bin/flock\0--no-fork\0--timeout\x00600\0")
            });
            let stat = bench.stat();
            store.deliver(Signal::Terminate);
            stat
        });
        let ended = judge(
            &mut record,
            &bench.judgment(b"{}", Duration::from_secs(300)),
        );
        drop(done);
        (
            ended,
            watchdog.join().expect("the watchdog ends"),
            monitor.join().expect("the child was running"),
        )
    });
    assert!(
        within_watchdog,
        "the signal did not end the child before the 120 second watchdog"
    );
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
    let expected = format!(
        r#"the registry's child replied "'é{}\nthe rest of the answer""#,
        "x".repeat(197)
    );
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
    let mut bench = Bench::new("judge-identity", "answer", "{}\n");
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
fn a_bare_carriage_return_terminates_the_controller_registry_reply() {
    let mut bench = Bench::new("judge-cr", "answer", "{}\n");
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    fs::write(bench.path("answer"), b"{}\r").expect("the reply ends with CR");
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
}

fn bound_to(receipt: &mut Value, bytes: &[u8]) {
    *member_mut(receipt, &["hardware", "manifest_sha256"]) =
        Value::String(Text::from(hexdigest(bytes)));
}

#[test]
fn receipt_nesting_at_the_json_limit_still_reaches_judgment() {
    let mut bench = Bench::new("judge-receipt-depth", "answer", "{}\n");
    let (_, receipt) = credited(&mut bench);
    let document = json::text(&receipt);
    let members = document.strip_prefix('{').expect("a receipt object");
    for depth in [1000, 1001] {
        let arrays = depth - 1;
        let document = format!(
            "{{\"notes\":{}null{},{}",
            "[".repeat(arrays),
            "]".repeat(arrays),
            members
        );
        let judged = bench.judge(document.as_bytes());
        if depth == 1000 {
            assert_eq!(judged, reasons(&[]));
        } else {
            let why = unjudged(judged);
            assert!(
                why.starts_with("the receipt is no JSON document: ")
                    && why.contains(json::DEPTH_REASON),
                "{why}"
            );
        }
    }
}

#[test]
fn wide_manifests_are_unjudged_even_when_the_receipt_names_their_bytes() {
    let mut bench = Bench::new("judge-wide-manifest", "answer", "{}\n");
    let (_, mut receipt) = credited(&mut bench);
    assert_eq!(bench.judge(json::text(&receipt).as_bytes()), reasons(&[]));
    fs::remove_file(bench.path("pid")).expect("the control started the registry");
    let plain = fs::read_to_string(&bench.manifest).expect("the manifest text");
    let utf16 = [0xfeff]
        .into_iter()
        .chain(plain.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    let utf32 = [0xfeff]
        .into_iter()
        .chain(plain.chars().map(u32::from))
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    for bytes in [utf16, utf32] {
        fs::write(&bench.manifest, &bytes).expect("the wide manifest is written");
        bound_to(&mut receipt, &bytes);
        assert_eq!(
            unjudged(bench.judge(json::text(&receipt).as_bytes())),
            "malformed hardware manifest: the bytes are not UTF-8 from byte 0"
        );
        assert!(bench.path("pid").try_exists().is_ok_and(|exists| !exists));
    }
}

#[test]
fn a_lone_surrogate_in_a_summary_note_withholds_credit() {
    let mut bench = Bench::new("judge-summary-note", "answer", "{}\n");
    let (_, mut receipt) = credited(&mut bench);
    let Value::Array(cases) = member_mut(&mut receipt, &["hardware", "cases"]) else {
        panic!("cases")
    };
    let Value::Array(summary) = member_mut(&mut cases[0], &["summary"]) else {
        panic!("summary")
    };
    let [Value::String(line)] = summary.as_mut_slice() else {
        panic!("one summary line")
    };
    let mut noted = Text::from("note: A\n");
    noted.push_text(line);
    *line = noted;
    let control = json::text(&receipt);
    assert_eq!(control.matches("note: A").count(), 1);
    assert_eq!(bench.judge(control.as_bytes()), reasons(&[]));
    let unusual = control.replace("note: A", r"note: \ud800");
    let Judged::Reasons(why) = bench.judge(unusual.as_bytes()) else {
        panic!("a rejected receipt")
    };
    assert_eq!(why.len(), 1);
    assert!(why[0].contains(&Text::from("exited 0 with")), "{why:?}");
}

#[test]
fn a_conjunction_field_with_an_explicit_string_conversion_is_unjudged() {
    let mut bench = Bench::new("judge-format-field", "answer", "{}\n");
    let (mut manifest, mut receipt) = credited(&mut bench);
    let mut event = json::Object::new();
    for name in ["role", "episode", "profile"] {
        event.insert(name, member(&bench.identity, &[name]).clone());
    }
    for (name, item) in [
        ("kind", "\"observed\""),
        ("ordinal", "1"),
        ("name", "\"idle\""),
        ("after", "{}"),
        ("detail", "\"1\""),
    ] {
        event.insert(name, value(item));
    }
    let Value::Array(cases) = member_mut(&mut receipt, &["hardware", "cases"]) else {
        panic!("cases")
    };
    let Value::Object(case) = &mut cases[0] else {
        panic!("a case")
    };
    case.insert("observed", Value::Array(vec![Value::Object(event)]));
    for (field, conversion) in [
        ("{KESTRIKE_IDLE_OBSERVATION_MS}", false),
        ("{KESTRIKE_IDLE_OBSERVATION_MS!s}", true),
    ] {
        let entry = format!("owner:idle {field}");
        let Value::Object(profile) = member_mut(&mut manifest, &["profiles", "spdk-volume-stop"])
        else {
            panic!("a profile")
        };
        profile.insert(
            "conjunction",
            Value::Array(vec![Value::Array(vec![Value::String(Text::from(
                entry.as_str(),
            ))])]),
        );
        let data = json::text(&manifest);
        fs::write(&bench.manifest, &data).expect("the checked manifest is written");
        bound_to(&mut receipt, data.as_bytes());
        let judged = bench.judge(json::text(&receipt).as_bytes());
        if conversion {
            assert_eq!(
                unjudged(judged),
                format!("the conjunction entry {entry} formats a field with a conversion")
            );
        } else {
            assert_eq!(judged, reasons(&[]));
        }
    }
}

#[test]
fn a_refused_or_missing_manifest_stops_before_the_registry() {
    let mut bench = Bench::new("judge-manifest", "answer", "{}\n");
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    fs::remove_file(bench.path("pid")).expect("the control recorded a registry start");
    fs::write(&bench.manifest, b"\xff").expect("the manifest is replaced");
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        "malformed hardware manifest: the bytes are not UTF-8 from byte 0"
    );
    assert!(bench.path("pid").try_exists().is_ok_and(|exists| !exists));
    fs::remove_file(&bench.manifest).expect("the manifest is removed");
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        std::io::Error::from_raw_os_error(libc::ENOENT).to_string()
    );
    assert!(bench.path("pid").try_exists().is_ok_and(|exists| !exists));
}

#[test]
fn a_fifo_manifest_is_unjudged_before_the_registry_starts() {
    use std::process::{Command, Stdio};
    const NAME: &str =
        "fis_controller::judge::a_fifo_manifest_is_unjudged_before_the_registry_starts";
    const ROLE: &str = "KESTRIKE_TEST_FIFO_JUDGMENT";
    if std::env::var_os(ROLE).as_deref() != Some(NAME.as_ref()) {
        let mut run = Command::new(std::env::current_exe().expect("the case executable"));
        run.args(["--exact", NAME])
            .env(ROLE, NAME)
            .stdin(Stdio::null());
        let result = kestrike_tools::host_stop::output(
            &mut unarmed(),
            run,
            &[NAME],
            Duration::from_secs(30),
        )
        .expect("the FIFO refusal returns");
        assert!(result.contains("1 passed; 0 failed"), "{result}");
        return;
    }
    let mut bench = Bench::new("judge-fifo", "answer", "{}\n");
    let (_, receipt) = credited(&mut bench);
    let receipt = json::text(&receipt);
    assert_eq!(bench.judge(receipt.as_bytes()), reasons(&[]));
    fs::remove_file(bench.path("pid")).expect("the admitted manifest started the registry");
    fs::remove_file(&bench.manifest).expect("the manifest name is freed");
    let made = Command::new("/usr/bin/mkfifo")
        .args(["-m", "600", "--"])
        .arg(&bench.manifest)
        .output()
        .expect("mkfifo runs");
    assert!(made.status.success(), "{made:?}");
    assert_eq!(
        unjudged(bench.judge(receipt.as_bytes())),
        format!(
            "the hardware manifest {} is no regular file",
            bench.manifest.display()
        )
    );
    assert!(bench.path("pid").try_exists().is_ok_and(|exists| !exists));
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
