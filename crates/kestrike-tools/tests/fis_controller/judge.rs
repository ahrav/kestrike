//! The tests run `registry_rows_recorded` and `judge` with a `PATH` that resolves `python3` to the
//! stand-in.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, judge};
use kestrike_tools::hardware_host::{Checked, REGISTRY, registry_rows_recorded};
use kestrike_tools::host_stop::{Interrupted, Record, Signal};
use kestrike_tools::json::{self, Text, Value};

use crate::fis_support::{Scratch, delivered, hardware_manifest, member, value};
use crate::process_support::Pinned;
use crate::restart::executable;

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
read -r mode < "$state/mode"
printf '%s\n' "$$" > "$state/pid"
printf '%s\n' "$0" > "$state/program"
printf '%s\n' "$$" >> "$state/starts"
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
pwd > "$state/directory"
/usr/bin/cat > "$state/input"
case "$mode" in
fail) /usr/bin/cat "$state/answer"; printf 'the lane broke\n' >&2; exit 3 ;;
said) printf 'the lane says\n' >&2 ;;
bytes) printf 'the lane says \377\n' >&2 ;;
esac
/usr/bin/cat "$state/answer"
"#;

const IDENTITY: &str = r#"{"profile": "fis-read", "role": "owner", "episode": "e1", "revision": "abc", "mappings": null}"#;

const PROFILES: &str = r#"{"fis-read": {"roles": {"owner": {"cases": [{"id": "c1"}]}}}}"#;

struct Bench {
    scratch: Scratch,
    environ: Environ,
    identity: Value,
    profiles: Value,
    manifest: PathBuf,
}

type Held = (Result<(), Checked>, File, Pinned);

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
        executable(&scratch.path().join("python3"), STAND_IN);
        scratch.file("mode", format!("{mode}\n").as_bytes());
        scratch.file("answer", answer.as_bytes());
        let environ = vec![
            (OsString::from("PATH"), scratch.path().into()),
            (OsString::from("JUDGE_CASE"), OsString::from(label)),
        ];
        let manifest = hardware_manifest();
        Self {
            scratch,
            environ,
            identity: value(IDENTITY),
            profiles: value(PROFILES),
            manifest,
        }
    }

    fn root(&self) -> &Path {
        self.scratch.path()
    }

    fn checked(
        &self,
        record: &mut Record<'_>,
        profiles: &Value,
        limit: Duration,
    ) -> Result<(), Checked> {
        registry_rows_recorded(record, &self.environ, limit, self.root(), profiles)
    }

    fn check(&self, profiles: &Value) -> Result<(), Checked> {
        self.checked(&mut unarmed(), profiles, Duration::from_secs(30))
    }

    fn judgment<'a>(&'a self, receipt: &'a [u8], limit: Duration) -> Judgment<'a> {
        Judgment {
            top: self.root(),
            hardware_manifest: &self.manifest,
            identity: &self.identity,
            receipt,
            limit,
            environ: &self.environ,
        }
    }

    fn judge(&self, receipt: &[u8]) -> Judged {
        judge(
            &mut unarmed(),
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

    fn starts(&self) -> usize {
        match fs::read_to_string(self.path("starts")) {
            Ok(starts) => starts.lines().count(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => panic!("the stand-in's starts: {error}"),
        }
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

    /// `pinned` returns a pidfd for the stand-in carrying this bench's `JUDGE_CASE`, provided the
    /// stand-in is alive when called.
    fn pinned(&self) -> Pinned {
        let pid = self.pid().parse().expect("a process id");
        Pinned::carrying(pid, "JUDGE_CASE", &self.environ[1].1)
            .unwrap_or_else(|error| panic!("the stand-in {pid} is pinned: {error}"))
    }

    /// `hold` opens a reader on the profiles' pipe and pins the stand-in before releasing it; the
    /// pipe stays open while the caller keeps the returned file.
    fn hold(&self) -> (File, Pinned) {
        let input = format!("/proc/{}/fd/0", self.pid());
        let held = File::open(&input).unwrap_or_else(|error| panic!("{input}: {error}"));
        let kind = held
            .metadata()
            .expect("the opened input is read")
            .file_type();
        assert!(kind.is_fifo(), "{input} is the profiles' pipe: {kind:?}");
        let pinned = self.pinned();
        self.scratch.file("open", b"");
        (held, pinned)
    }

    fn held(&self, record: &mut Record<'_>, profiles: &Value, limit: Duration) -> Held {
        thread::scope(|scope| {
            let holder = scope.spawn(|| self.hold());
            let checked = self.checked(record, profiles, limit);
            let (pipe, pinned) = holder.join().expect("the stand-in's input opens");
            (checked, pipe, pinned)
        })
    }

    fn watched<T: Send>(&self, call: impl FnOnce() -> T) -> (T, Pinned) {
        thread::scope(|scope| {
            let watcher = scope.spawn(|| self.pinned());
            let ended = call();
            (ended, watcher.join().expect("the stand-in is pinned"))
        })
    }
}

fn unjudged(judged: Judged) -> String {
    match judged {
        Judged::Unjudged(why) => why.to_str().expect("UTF-8").to_owned(),
        Judged::Reasons(reasons) => panic!("the judge gave reasons: {reasons:?}"),
    }
}

fn fault(checked: Result<(), Checked>) -> String {
    match checked {
        Err(Checked::Fault(why)) => why.to_str().expect("UTF-8").to_owned(),
        other => panic!("a fault, not {other:?}"),
    }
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

/// Profiles whose JSON text passes the pipe's capacity by one byte.
fn past_the_pipe() -> Value {
    Value::String(Text::from("x".repeat(pipe_capacity() - 1)))
}

#[test]
fn an_empty_reply_admits_and_the_child_gets_the_words_the_environment_and_the_bytes() {
    let bench = Bench::new("judge-credit", "answer", "{}\n");
    assert_eq!(bench.check(&bench.profiles), Ok(()));
    assert_eq!(
        bench.read("input"),
        json::text(&bench.profiles).into_bytes()
    );
    let words = String::from_utf8(bench.read("words")).expect("UTF-8");
    let lane = bench.root().join("scripts/hardware-lane.py");
    let expected = format!("-I\n-B\n-c\n{REGISTRY}\n{}\n", lane.display());
    assert_eq!(words, expected);
    let directory = String::from_utf8(bench.read("directory")).expect("UTF-8");
    assert_eq!(directory, format!("{}\n", bench.root().display()));
    let environment = String::from_utf8(bench.read("environment")).expect("UTF-8");
    let mut names: Vec<&str> = environment
        .lines()
        .filter_map(|line| line.split('=').next())
        .filter(|name| !["PWD", "SHLVL", "_", "OLDPWD"].contains(name))
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["JUDGE_CASE", "PATH"], "{environment}");
}

/// `relative` spells the absolute `path` from the test process's working directory.
fn relative(path: &Path) -> PathBuf {
    let here = std::env::current_dir().expect("the working directory reads");
    let mut spelled: PathBuf = here.components().skip(1).map(|_| "..").collect();
    spelled.push(path.strip_prefix("/").expect("an absolute path"));
    spelled
}

#[test]
fn a_relative_root_and_path_entry_name_the_caller_s_directory_s_files() {
    let mut bench = Bench::new("judge-relative", "answer", "{}\n");
    let root = relative(bench.root());
    bench.environ[0].1 = root.clone().into_os_string();
    let checked = registry_rows_recorded(
        &mut unarmed(),
        &bench.environ,
        Duration::from_secs(30),
        &root,
        &bench.profiles,
    );
    assert_eq!(checked, Ok(()));
    let directory = String::from_utf8(bench.read("directory")).expect("UTF-8");
    assert_eq!(directory, format!("{}\n", bench.root().display()));
    let absolute = std::path::absolute(&root).expect("the root has an absolute form");
    let program = String::from_utf8(bench.read("program")).expect("UTF-8");
    assert_eq!(
        program,
        format!("{}\n", absolute.join("python3").display()),
        "the child starts by the program's absolute form"
    );
    let words = String::from_utf8(bench.read("words")).expect("UTF-8");
    let lane = absolute.join("scripts/hardware-lane.py");
    assert!(
        words.ends_with(&format!("\n{}\n", lane.display())),
        "{words}"
    );
}

#[test]
fn a_root_with_no_absolute_form_is_a_fault_ahead_of_any_child() {
    let bench = Bench::new("judge-empty-root", "answer", "{}\n");
    let checked = registry_rows_recorded(
        &mut unarmed(),
        &bench.environ,
        Duration::from_secs(30),
        Path::new(""),
        &bench.profiles,
    );
    let why = fault(checked);
    assert_eq!(
        why,
        "the root  has no absolute form: cannot make an empty path absolute"
    );
    assert_eq!(bench.starts(), 0);
    let judgment = Judgment {
        top: Path::new(""),
        ..bench.judgment(b"{}", Duration::from_secs(30))
    };
    let judged = judge(&mut unarmed(), &judgment).expect("an unarmed record raises nothing");
    assert_eq!(unjudged(judged), why);
    assert_eq!(bench.starts(), 0);
    assert_eq!(bench.check(&bench.profiles), Ok(()));
    assert_eq!(bench.starts(), 1, "the control arm starts the child");
}

#[test]
fn an_environment_name_that_holds_an_equals_sign_is_a_fault_ahead_of_any_child() {
    let mut bench = Bench::new("judge-environ", "answer", "{}\n");
    bench
        .environ
        .push((OsString::from("A=B"), OsString::from("c")));
    assert_eq!(
        fault(bench.check(&bench.profiles)),
        "the registry's check gave no answer: illegal environment variable name"
    );
    assert_eq!(bench.starts(), 0);
    bench.environ.pop();
    bench
        .environ
        .push((OsString::from("AB"), OsString::from("B=c")));
    assert_eq!(bench.check(&bench.profiles), Ok(()));
    assert_eq!(bench.starts(), 1, "the control arm starts the child");
    let environment = String::from_utf8(bench.read("environment")).expect("UTF-8");
    assert!(
        environment.lines().any(|line| line == "AB=B=c"),
        "{environment}"
    );
}

#[test]
fn the_lane_s_refusal_is_no_credit_and_carries_its_text() {
    let bench = Bench::new("judge-raised", "answer", "{\"refused\": \"no manifest\"}\n");
    assert_eq!(unjudged(bench.judge(b"{}")), "no manifest");
    assert_eq!(bench.starts(), 1);
}

#[test]
fn a_child_that_cannot_start_gives_no_answer() {
    let scratch = Scratch::new("judge-absent");
    let bench = Bench {
        environ: vec![(OsString::from("PATH"), scratch.path().into())],
        scratch,
        identity: value(IDENTITY),
        profiles: value(PROFILES),
        manifest: hardware_manifest(),
    };
    assert_eq!(
        fault(bench.check(&bench.profiles)),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::new("judge-unstartable", "answer", "{}\n");
    fs::remove_file(bench.path("python3")).expect("the stand-in is removed");
    executable(&bench.path("python3"), "#!/nonexistent/interpreter\n");
    let why = fault(bench.check(&bench.profiles));
    assert!(
        why.starts_with("the registry's check gave no answer: "),
        "{why}"
    );
}

#[test]
fn an_exit_other_than_0_gives_no_answer_whatever_the_child_wrote() {
    let bench = Bench::new("judge-exit", "fail", "{}\n");
    assert_eq!(
        fault(bench.check(&bench.profiles)),
        "the registry's check exited 3: the lane broke"
    );
}

#[test]
fn an_answer_of_another_shape_gives_no_answer() {
    for (at, answer) in [
        "{\"a\": 1}\n",
        "{\"raised\": \"x\"}\n",
        "[]\n",
        "{}",
        "{\"refused\": 1}\n",
        "{\"refused\": \"x\", \"more\": 1}\n",
        "{\"refused\": \"x\", \"refused\": \"y\"}\n",
        "not json\n",
        "",
        "null\n",
        "{}\n{}\n",
    ]
    .into_iter()
    .enumerate()
    {
        let bench = Bench::new(&format!("judge-shape-{at}"), "answer", answer);
        let why = fault(bench.check(&bench.profiles));
        let shown = Text::from(answer).repr();
        assert_eq!(
            why,
            format!("the registry's child replied {shown}"),
            "{answer}"
        );
    }
    let bench = Bench::new("judge-bytes", "answer", "");
    fs::write(bench.path("answer"), b"{\"refused\": \"\xff\"}\n").expect("the answer is written");
    let why = fault(bench.check(&bench.profiles));
    assert!(
        why.starts_with(
            "the registry's check gave no answer: invalid utf-8 sequence of 1 bytes from index "
        ),
        "{why}"
    );
    for (at, answer, expected) in [
        (
            0,
            "{\"refused\": \"no manifest\"}\n",
            Checked::Refused(Text::from("no manifest")),
        ),
        (
            1,
            "{\"fault\": \"ValueError: x\"}\n",
            Checked::Fault(Text::from("the registry's check raised ValueError: x")),
        ),
    ] {
        let bench = Bench::new(&format!("judge-answered-{at}"), "answer", answer);
        assert_eq!(bench.check(&bench.profiles), Err(expected), "{answer}");
    }
}

#[test]
fn the_limit_kills_and_reaps_a_child_that_never_reads_with_the_write_unended() {
    for (label, large, broken) in [("judge-limit", true, true), ("judge-fits", false, false)] {
        let bench = Bench::new(label, "never", "{}\n");
        let profiles = if large {
            past_the_pipe()
        } else {
            bench.profiles.clone()
        };
        let limit = Duration::from_millis(1500);
        let begun = Instant::now();
        let (checked, pinned) = bench.watched(|| bench.checked(&mut unarmed(), &profiles, limit));
        let took = begun.elapsed();
        assert!(took >= limit, "{label}: {took:?}");
        assert!(took < Duration::from_secs(20), "{label}: {took:?}");
        let why = fault(checked);
        assert!(
            why.starts_with("the registry's check gave no answer: timed out after 1.5s"),
            "{label}: {why}"
        );
        assert_eq!(
            why.ends_with("; the profiles' write ended with: Broken pipe (os error 32)"),
            broken,
            "{label}: {why}"
        );
        assert!(pinned.reaped(), "{label}");
    }
}

#[test]
fn an_answer_from_a_child_that_left_the_receipt_unread_is_no_credit() {
    let bench = Bench::new("judge-early", "early", "");
    let why = fault(bench.check(&past_the_pipe()));
    assert_eq!(
        why,
        "the profiles did not reach the registry's check whole: the write ended with: Broken pipe (os error 32)"
    );
}

#[test]
fn a_signal_while_the_child_runs_ends_the_judge_with_the_child_killed_and_reaped() {
    let bench = Bench::new("judge-signal", "never", "{}\n");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, pinned) = thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let pinned = bench.pinned();
            bench.asleep();
            store.deliver(Signal::Terminate);
            pinned
        });
        let ended = bench.checked(&mut record, &bench.profiles, Duration::from_secs(25));
        (ended, sender.join().expect("the stand-in is pinned"))
    });
    assert_eq!(
        ended,
        Err(Checked::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert!(pinned.reaped());

    for armed in [true, false] {
        let bench = Bench::new("judge-stored", "answer", "{}\n");
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let ended = bench.checked(&mut record, &bench.profiles, Duration::from_secs(25));
        if armed {
            assert_eq!(
                ended,
                Err(Checked::Interrupted(Interrupted(Signal::Interrupt)))
            );
            assert!(!bench.path("pid").exists());
        } else {
            assert_eq!(ended, Ok(()));
            assert!(bench.path("pid").exists());
        }
    }
}

#[test]
fn an_answer_behind_a_write_that_has_not_ended_is_no_credit() {
    let profiles = past_the_pipe();
    for (mode, expected) in [
        (
            "held",
            "the profiles did not reach the registry's check whole: the write did not end",
        ),
        (
            "held-fail",
            "the registry's check exited 3: ; the profiles' write did not end",
        ),
    ] {
        let bench = Bench::new(&format!("judge-{mode}"), mode, "");
        let (checked, pipe, _) = bench.held(&mut unarmed(), &profiles, Duration::from_secs(30));
        assert_eq!(fault(checked), expected, "{mode}");
        drop(pipe);
    }
    let bench = Bench::new("judge-held-fits", "held", "");
    let (checked, pipe, _) = bench.held(&mut unarmed(), &bench.profiles, Duration::from_secs(30));
    assert_eq!(checked, Ok(()), "a write that ended");
    drop(pipe);
}

#[test]
fn the_limit_and_a_signal_end_a_judge_whose_receipt_s_write_cannot_end() {
    let profiles = past_the_pipe();
    let bench = Bench::new("judge-held-limit", "held-never", "");
    let begun = Instant::now();
    let (checked, pipe, pinned) =
        bench.held(&mut unarmed(), &profiles, Duration::from_millis(1500));
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(3500),
        "one grace is spent: {took:?}"
    );
    assert!(
        took < Duration::from_millis(5400),
        "one grace and no more: {took:?}"
    );
    let why = fault(checked);
    assert!(
        why.starts_with("the registry's check gave no answer: timed out after 1.5s"),
        "{why}"
    );
    assert!(why.ends_with("; the profiles' write did not end"), "{why}");
    assert!(pinned.reaped());
    drop(pipe);

    let bench = Bench::new("judge-held-signal", "held-never", "");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, sent, (pipe, pinned)) = thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let held = bench.hold();
            bench.asleep();
            store.deliver(Signal::Terminate);
            (Instant::now(), held)
        });
        let limit = Duration::from_secs(25);
        let ended = bench.checked(&mut record, &profiles, limit);
        let returned = Instant::now();
        let (sent, held) = holder.join().expect("the stand-in's input opens");
        (ended, returned.saturating_duration_since(sent), held)
    });
    assert_eq!(
        ended,
        Err(Checked::Interrupted(Interrupted(Signal::Terminate)))
    );
    assert!(
        sent < Duration::from_secs(2),
        "the signal's return waits for no write: {sent:?}"
    );
    assert!(pinned.reaped());
    drop(pipe);
}

#[test]
fn a_signal_in_the_wait_for_the_receipt_s_writer_ends_the_judge_at_once() {
    let profiles = past_the_pipe();
    let bench = Bench::new("judge-grace-signal", "held-never", "");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (ended, sent, pipe) = thread::scope(|scope| {
        let holder = scope.spawn(|| {
            let (pipe, pinned) = bench.hold();
            let deadline = Instant::now() + Duration::from_secs(20);
            while !pinned.reaped() {
                assert!(Instant::now() < deadline, "the limit ends the stand-in");
                thread::sleep(Duration::from_millis(5));
            }
            thread::sleep(Duration::from_millis(300));
            store.deliver(Signal::Terminate);
            (Instant::now(), pipe)
        });
        let limit = Duration::from_millis(1500);
        let ended = bench.checked(&mut record, &profiles, limit);
        let returned = Instant::now();
        let (sent, pipe) = holder.join().expect("the stand-in's input opens");
        (ended, returned.saturating_duration_since(sent), pipe)
    });
    assert_eq!(
        ended,
        Err(Checked::Interrupted(Interrupted(Signal::Terminate)))
    );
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

fn profiles_of(manifest: &Path) -> Vec<u8> {
    let document = value(&fs::read_to_string(manifest).expect("the manifest reads"));
    let Value::Object(top) = document else {
        panic!("the manifest is an object");
    };
    json::text(
        top.get("profiles")
            .expect("the manifest holds its profiles"),
    )
    .into_bytes()
}

#[test]
fn a_judgment_checks_the_registry_once_and_gives_the_library_s_reasons() {
    let bench = Bench::new("judge-judged", "answer", "{}\n");
    let Judged::Reasons(reasons) = bench.judge(b"{}") else {
        panic!("the judgment gives its reasons");
    };
    assert_eq!(
        reasons.first().map(Text::to_string).as_deref(),
        Some("the receipt names profile None, not the launched 'fis-read'"),
        "{reasons:?}"
    );
    assert_eq!(bench.starts(), 1);
    assert_eq!(bench.read("input"), profiles_of(&bench.manifest));
    let directory = String::from_utf8(bench.read("directory")).expect("UTF-8");
    assert_eq!(directory, format!("{}\n", bench.root().display()));
}

#[test]
fn each_end_of_the_registry_s_child_leaves_the_receipt_unjudged_with_its_sentence() {
    let rows: [(&str, &str, &str, Option<&str>); 5] = [
        (
            "judge-end-exit",
            "fail",
            "{}\n",
            Some("the registry's check exited 3: the lane broke"),
        ),
        (
            "judge-end-form",
            "answer",
            "[]\n",
            Some("the registry's child replied '[]\\n'"),
        ),
        (
            "judge-end-fault",
            "answer",
            "{\"fault\": \"ValueError: x\"}\n",
            Some("the registry's check raised ValueError: x"),
        ),
        ("judge-end-said", "said", "{}\n", None),
        (
            "judge-end-bytes",
            "bytes",
            "{}\n",
            Some(
                "the registry's check gave no answer: invalid utf-8 sequence of 1 bytes from index ",
            ),
        ),
    ];
    for (label, mode, answer, expected) in rows {
        let bench = Bench::new(label, mode, answer);
        let judged = bench.judge(b"{}");
        assert_eq!(bench.starts(), 1, "{label}");
        match expected {
            None => assert!(
                matches!(judged, Judged::Reasons(ref reasons) if !reasons.is_empty()),
                "{label}: {judged:?}"
            ),
            Some(expected) => {
                let why = unjudged(judged);
                assert!(why.starts_with(expected), "{label}: {why}");
                if mode != "bytes" {
                    assert_eq!(why, expected, "{label}");
                }
            }
        }
    }
    let scratch = Scratch::new("judge-end-absent");
    let bench = Bench {
        environ: vec![(OsString::from("PATH"), scratch.path().into())],
        scratch,
        identity: value(IDENTITY),
        profiles: value(PROFILES),
        manifest: hardware_manifest(),
    };
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::new("judge-end-unstartable", "answer", "{}\n");
    fs::remove_file(bench.path("python3")).expect("the stand-in is removed");
    executable(&bench.path("python3"), "#!/nonexistent/interpreter\n");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the registry's check gave no answer: "),
        "{why}"
    );
}

/// The rows of `judge_launch` that the lane script recorded over its own receipts, with the manifest
/// `plain`, which the recorded registry check admits.
const RECORDED: &str = include_str!("../../src/hardware_lane/judge_recorded.json");

#[test]
fn a_recorded_launch_is_credited_and_another_profile_gives_each_recorded_reason() {
    let recorded = value(RECORDED);
    assert_eq!(member(&recorded, &["registry", "plain"]), &Value::Null);
    let Value::String(plain) = member(&recorded, &["manifests", "plain"]) else {
        panic!("the plain manifest is a string");
    };
    let receipt = json::text(member(&recorded, &["receipts", "stopped-owner"])).into_bytes();
    let Value::Array(rows) = member(&recorded, &["judge_launch"]) else {
        panic!("the launch rows are an array");
    };
    for name in ["the launched identity", "another profile"] {
        let row = rows
            .iter()
            .find(|row| member(row, &["name"]) == &Value::String(Text::from(name)))
            .unwrap_or_else(|| panic!("no launch row {name}"));
        assert_eq!(
            member(row, &["receipt_of"]),
            &Value::String(Text::from("stopped-owner"))
        );
        let mut bench = Bench::new("judge-recorded", "answer", "{}\n");
        bench.manifest = bench
            .scratch
            .file("plain.json", plain.to_str().expect("UTF-8").as_bytes());
        bench.identity = member(row, &["expected"]).clone();
        let Value::Array(expected) = member(row, &["reasons"]) else {
            panic!("{name}: the reasons are an array");
        };
        let expected: Vec<Text> = expected
            .iter()
            .map(|reason| match reason {
                Value::String(reason) => reason.clone(),
                other => panic!("{name}: a reason that is no string: {other:?}"),
            })
            .collect();
        assert_eq!(bench.judge(&receipt), Judged::Reasons(expected), "{name}");
        assert_eq!(bench.starts(), 1, "{name}");
        assert_eq!(bench.read("input"), profiles_of(&bench.manifest), "{name}");
    }
}

#[test]
fn a_manifest_that_cannot_be_opened_is_unjudged_with_the_system_s_text_ahead_of_any_child() {
    let mut bench = Bench::new("judge-no-manifest", "answer", "{}\n");
    assert!(matches!(bench.judge(b"{}"), Judged::Reasons(_)));
    assert_eq!(bench.starts(), 1, "the control arm starts the child");
    bench.manifest = bench.path("absent.json");
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "No such file or directory (os error 2)"
    );
    assert_eq!(bench.starts(), 1, "no further child");
}

#[test]
fn an_identity_of_null_or_of_another_shape_earns_no_credit_behind_the_registry_s_check() {
    let rows = [
        (
            "null",
            "the launched identity: null stands where an object is read by key",
        ),
        (
            "[]",
            "the launched identity: an array stands where an object is read by key",
        ),
        (
            r#"{"profile": "fis-read"}"#,
            "the launched identity holds no `role`",
        ),
    ];
    for (at, (identity, expected)) in rows.into_iter().enumerate() {
        let mut bench = Bench::new(&format!("judge-identity-{at}"), "answer", "{}\n");
        bench.identity = value(identity);
        assert_eq!(unjudged(bench.judge(b"{}")), expected, "{identity}");
        assert_eq!(bench.starts(), 1, "{identity}");
    }
}

#[test]
fn a_receipt_that_is_no_utf_8_or_no_json_is_unjudged_ahead_of_any_child() {
    let bench = Bench::new("judge-receipt", "answer", "{}\n");
    let rows: [(&[u8], &str); 2] = [
        (b"{\"a\": \"\xff\"}", "the lane receipt is no UTF-8: "),
        (b"{", "the lane receipt is no JSON: "),
    ];
    for (receipt, expected) in rows {
        let why = unjudged(bench.judge(receipt));
        assert!(why.starts_with(expected), "{why}");
    }
    assert_eq!(bench.starts(), 0);
    assert!(matches!(bench.judge(b"{}"), Judged::Reasons(_)));
    assert_eq!(bench.starts(), 1, "the control arm starts the child");
    let lenient = b"{\"a\": NaN, \"a\": 1}";
    assert!(matches!(bench.judge(lenient), Judged::Reasons(_)));
    assert_eq!(bench.starts(), 2, "NaN and a repeated key read as JSON");
}

/// `fifo` makes a named pipe at `path` with mode 0600.
fn fifo(path: &Path) {
    let status = Command::new("/usr/bin/mkfifo")
        .args(["-m", "600"])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("mkfifo starts");
    assert!(status.success(), "{} is made: {status}", path.display());
}

/// `fed` opens the named pipe at `path` for writing once a reader holds it, calls `opened`, then
/// writes `bytes` and closes the pipe.
fn fed(path: &Path, opened: impl FnOnce(), bytes: &[u8]) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut pipe = loop {
        match fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
        {
            Ok(pipe) => break pipe,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) => {
                assert!(Instant::now() < deadline, "the judge opens the manifest");
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("{}: {error}", path.display()),
        }
    };
    opened();
    pipe.write_all(bytes)
        .expect("the manifest's bytes are written");
}

#[test]
fn the_judgment_reads_the_record_ahead_of_the_receipt_and_behind_the_judgment() {
    for armed in [true, false] {
        let bench = Bench::new("judge-record-first", "answer", "{}\n");
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let ended = judge(&mut record, &bench.judgment(b"{", Duration::from_secs(25)));
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Interrupt)));
        } else {
            let why = unjudged(ended.expect("an unarmed record raises nothing"));
            assert!(why.starts_with("the lane receipt is no JSON: "), "{why}");
        }
        assert_eq!(bench.starts(), 0);
    }
    for armed in [true, false] {
        let mut bench = Bench::new("judge-record-last", "answer", "{}\n");
        bench.manifest = bench.path("manifest.fifo");
        fifo(&bench.manifest);
        let store = delivered();
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let judgment = bench.judgment(b"{}", Duration::from_secs(25));
        let ended = thread::scope(|scope| {
            scope.spawn(|| fed(&bench.manifest, || store.deliver(Signal::Terminate), b"{"));
            judge(&mut record, &judgment)
        });
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
        } else {
            let why = unjudged(ended.expect("an unarmed record raises nothing"));
            assert!(why.starts_with("malformed hardware manifest: "), "{why}");
        }
        assert_eq!(bench.starts(), 0);
    }
}

#[test]
fn a_signal_or_the_limit_ends_the_judgment_with_the_registry_s_child_killed_and_reaped() {
    for armed in [true, false] {
        let bench = Bench::new("judge-record-stored", "answer", "{}\n");
        let store = delivered();
        store.deliver(Signal::Interrupt);
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let ended = judge(&mut record, &bench.judgment(b"{}", Duration::from_secs(25)));
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Interrupt)));
            assert_eq!(bench.starts(), 0);
        } else {
            assert!(matches!(ended, Ok(Judged::Reasons(_))), "{ended:?}");
            assert_eq!(bench.starts(), 1);
        }
    }

    let bench = Bench::new("judge-record-signal", "never", "{}\n");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let judgment = bench.judgment(b"{}", Duration::from_secs(25));
    let (ended, took, pinned) = thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let pinned = bench.pinned();
            bench.asleep();
            store.deliver(Signal::Terminate);
            (Instant::now(), pinned)
        });
        let ended = judge(&mut record, &judgment);
        let returned = Instant::now();
        let (sent, pinned) = sender.join().expect("the signal is sent");
        (ended, returned.saturating_duration_since(sent), pinned)
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert!(pinned.reaped());

    let bench = Bench::new("judge-record-limit", "never", "{}\n");
    let limit = Duration::from_millis(1500);
    let judgment = bench.judgment(b"{}", limit);
    let (judged, took, since_start, pinned) = thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let pinned = bench.pinned();
            (Instant::now(), pinned)
        });
        let begun = Instant::now();
        let judged = judge(&mut unarmed(), &judgment).expect("no signal");
        let returned = Instant::now();
        let (started, pinned) = watcher.join().expect("the stand-in starts");
        (
            judged,
            returned - begun,
            returned.saturating_duration_since(started),
            pinned,
        )
    });
    assert!(took >= limit, "{took:?}");
    assert!(
        since_start < limit + Duration::from_secs(2),
        "{since_start:?}"
    );
    let why = unjudged(judged);
    assert!(
        why.starts_with("the registry's check gave no answer: timed out after 1.5s"),
        "{why}"
    );
    assert!(pinned.reaped());
}
