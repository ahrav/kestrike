//! The tests run `registry_rows_recorded` and `judge` with a `PATH` that resolves `python3` to the
//! stand-in.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{Judged, Judgment, judge, judge_at};
use kestrike_tools::hardware_host::{Checked, REGISTRY, registry_rows_recorded};
use kestrike_tools::hardware_lane::judge_launch;
use kestrike_tools::host_stop::{Interrupted, Record, Signal};
use kestrike_tools::json::{self, Object, Text, Value};
use kestrike_tools::python::hexdigest;

use crate::fis_support::{
    Scratch, delivered, hardware_manifest, image, member, member_mut, tree, value,
};
use crate::process_support::Pinned;
use crate::restart::{bounded, executable};

const STAND_IN: &str = r#"#!/bin/sh
state="${0%/*}"
read -r mode < "$state/mode"
printf '%s\n' "$PPID" > "$state/parent"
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
        let bench = Self::without_python(label);
        executable(&bench.path("python3"), STAND_IN);
        bench.scratch.file("mode", format!("{mode}\n").as_bytes());
        bench.scratch.file("answer", answer.as_bytes());
        bench
    }

    /// `without_python` gives a bench whose `PATH` is its empty scratch directory, so the search for
    /// `python3` fails, and whose `JUDGE_CASE` is that directory's path, unique to the bench.
    fn without_python(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let environ = vec![
            (OsString::from("PATH"), scratch.path().into()),
            (OsString::from("JUDGE_CASE"), scratch.path().into()),
        ];
        Self {
            scratch,
            environ,
            identity: value(IDENTITY),
            profiles: value(PROFILES),
            manifest: hardware_manifest(),
        }
    }

    /// `unstartable` gives a bench whose `python3` is an executable script whose interpreter does
    /// not exist, so the `PATH` search finds it and its spawn fails.
    fn unstartable(label: &str) -> Self {
        let bench = Self::without_python(label);
        executable(&bench.path("python3"), "#!/nonexistent/interpreter\n");
        bench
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
            image(),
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

    fn asleep(&self, pinned: &Pinned) {
        let cmdline = format!("/proc/{}/cmdline", self.pid());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !fs::read(&cmdline).is_ok_and(|words| sleeps_30(&words)) {
            assert!(
                Instant::now() < deadline,
                "the stand-in reached its last sleep"
            );
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!pinned.ended(), "{cmdline} was the pinned stand-in's");
    }

    /// `pinned` waits up to 20 s for the stand-in's pid file and returns a pidfd for that process,
    /// which carries this bench's `JUDGE_CASE`; dropping the returned `Pinned` sends SIGKILL.
    ///
    /// # Panics
    ///
    /// The process has exited, or carries no such `JUDGE_CASE` within the token's wait.
    fn pinned(&self) -> Pinned {
        let (_, token) = self
            .environ
            .iter()
            .find(|(name, _)| name == "JUDGE_CASE")
            .expect("the bench's environment holds JUDGE_CASE");
        let pid = self.pid().parse().expect("a process id");
        Pinned::carrying(pid, "JUDGE_CASE", token)
            .unwrap_or_else(|error| panic!("the stand-in {pid} is pinned: {error}"))
    }

    /// `judging` pins the stand-in's parent, the judge child that started it, which carries this
    /// bench's `JUDGE_CASE` in the environment `judge` gives it. The stand-in writes `parent`
    /// ahead of `pid`, so `parent` is whole once [`Bench::pid`] returns.
    ///
    /// # Panics
    ///
    /// [`Bench::pid`] panics, `parent` holds no process id, or that process fails the
    /// `JUDGE_CASE` check of [`Pinned::carrying`].
    fn judging(&self) -> Pinned {
        let (_, token) = self
            .environ
            .iter()
            .find(|(name, _)| name == "JUDGE_CASE")
            .expect("the bench's environment holds JUDGE_CASE");
        self.pid();
        let parent = String::from_utf8(self.read("parent")).expect("UTF-8");
        let pid = parent.trim().parse().expect("a process id");
        Pinned::carrying(pid, "JUDGE_CASE", token)
            .unwrap_or_else(|error| panic!("the judge child {pid} is pinned: {error}"))
    }

    /// `hold` pins the stand-in, opens a reader on the stand-in's profiles' pipe, and then writes the
    /// file `open` that ends the stand-in's wait; the pipe stays open while the caller keeps the
    /// returned file.
    fn hold(&self) -> (File, Pinned) {
        let pinned = self.pinned();
        let input = format!("/proc/{}/fd/0", self.pid());
        let held = File::open(&input).unwrap_or_else(|error| panic!("{input}: {error}"));
        assert!(!pinned.ended(), "{input} was the pinned stand-in's");
        let kind = held
            .metadata()
            .expect("the opened input is read")
            .file_type();
        assert!(kind.is_fifo(), "{input} is the profiles' pipe: {kind:?}");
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

    /// `watched` runs `call` while a watcher thread pins the stand-in, and returns the call's
    /// result, the pin and the instant the watcher took it.
    fn watched<T>(&self, call: impl FnOnce() -> T) -> (T, Pinned, Instant) {
        thread::scope(|scope| {
            let watcher = scope.spawn(|| {
                let pinned = self.pinned();
                (pinned, Instant::now())
            });
            let ended = call();
            let (pinned, at) = watcher.join().expect("the stand-in is pinned");
            (ended, pinned, at)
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
    let judged =
        judge(&mut unarmed(), image(), &judgment).expect("an unarmed record raises nothing");
    assert_eq!(unjudged(judged), why);
    assert_eq!(bench.starts(), 0);
    assert_eq!(bench.check(&bench.profiles), Ok(()));
    assert_eq!(bench.starts(), 1, "the control arm starts the child");
}

#[test]
fn an_environment_name_that_holds_an_equals_sign_is_a_fault_ahead_of_any_child() {
    let illegal = || (OsString::from("A=B"), OsString::from("c"));
    let sentence = "the registry's check gave no answer: illegal environment variable name";
    let mut bench = Bench::new("judge-environ", "answer", "{}\n");
    bench.environ.push(illegal());
    assert_eq!(fault(bench.check(&bench.profiles)), sentence);
    assert_eq!(unjudged(bench.judge(b"{}")), sentence);
    assert_eq!(bench.starts(), 0);

    let mut absent = Bench::without_python("judge-environ-absent");
    absent.environ.push(illegal());
    assert_eq!(fault(absent.check(&absent.profiles)), sentence);
    absent.environ.pop();
    assert_eq!(
        fault(absent.check(&absent.profiles)),
        "no directory of PATH holds an executable python3",
        "the control arm reaches the PATH search"
    );

    let store = delivered();
    store.deliver(Signal::Interrupt);
    let mut record = Record::new(store);
    record.arm();
    assert_eq!(
        bench.checked(&mut record, &bench.profiles, Duration::from_secs(25)),
        Err(Checked::Interrupted(Interrupted(Signal::Interrupt))),
        "the record's first read stands ahead of the environment's check"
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
    let bench = Bench::new("judge-raised", "answer", "{}\n");
    let refusal = format!("no manifest at {}", bench.root().display());
    let answer = json::text(&Value::String(Text::from(refusal.as_str())));
    fs::write(bench.path("answer"), format!("{{\"refused\": {answer}}}\n"))
        .expect("the answer is written");
    assert_eq!(unjudged(bench.judge(b"{}")), refusal);
    assert_eq!(bench.starts(), 1);
}

#[test]
fn a_child_that_cannot_start_gives_no_answer() {
    let bench = Bench::without_python("judge-absent");
    assert_eq!(
        fault(bench.check(&bench.profiles)),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::unstartable("judge-unstartable");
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
        let (checked, pinned, _) =
            bench.watched(|| bench.checked(&mut unarmed(), &profiles, limit));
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
            bench.asleep(&pinned);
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
            bench.asleep(&held.1);
            let sent = Instant::now();
            store.deliver(Signal::Terminate);
            (sent, held)
        });
        let limit = Duration::from_secs(25);
        let ended = bench.checked(&mut record, &profiles, limit);
        let returned = Instant::now();
        let (sent, held) = holder.join().expect("the stand-in's input opens");
        (ended, since(returned, sent), held)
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
            let sent = Instant::now();
            store.deliver(Signal::Terminate);
            (sent, pipe)
        });
        let limit = Duration::from_millis(1500);
        let ended = bench.checked(&mut record, &profiles, limit);
        let returned = Instant::now();
        let (sent, pipe) = holder.join().expect("the stand-in's input opens");
        (ended, since(returned, sent), pipe)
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

/// `gone` waits up to 5 s for the pinned process to exit, because the group stop can return
/// before the pinned process exits.
fn gone(pinned: &Pinned) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !pinned.ended() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// `since(later, earlier)` returns `later - earlier` and panics if `later` precedes `earlier`.
fn since(later: Instant, earlier: Instant) -> Duration {
    later
        .checked_duration_since(earlier)
        .expect("the later instant follows the earlier")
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

fn library(bench: &Bench, receipt: &[u8]) -> Vec<Text> {
    let receipt = value(std::str::from_utf8(receipt).expect("UTF-8"));
    judge_launch(&bench.manifest, &receipt, &bench.identity, |_| {
        Ok::<(), Checked>(())
    })
    .unwrap_or_else(|error| panic!("the library judges: {error}"))
}

#[test]
fn a_judgment_checks_the_registry_once_and_gives_the_library_s_reasons() {
    let mut bench = Bench::new("judge-judged", "answer", "{}\n");
    let expected = library(&bench, b"{}");
    assert!(expected.len() > 3, "{expected:?}");
    assert_eq!(
        expected.first().map(Text::to_string).as_deref(),
        Some("the receipt names profile None, not the launched 'fis-read'"),
        "{expected:?}"
    );
    assert_eq!(bench.judge(b"{}"), Judged::Reasons(expected));
    assert_eq!(bench.starts(), 1);
    assert_eq!(bench.read("input"), profiles_of(&bench.manifest));
    let directory = String::from_utf8(bench.read("directory")).expect("UTF-8");
    assert_eq!(directory, format!("{}\n", bench.root().display()));

    bench.identity = value(
        r#"{"profile": "fis-read", "role": "owner", "episode": "\u00e9pisode", "revision": "abc", "mappings": null}"#,
    );
    let expected = library(&bench, b"{}");
    assert!(
        expected
            .iter()
            .any(|reason| reason.to_string().contains('\u{e9}')),
        "{expected:?}"
    );
    assert_eq!(bench.judge(b"{}"), Judged::Reasons(expected));
    assert_eq!(bench.starts(), 2);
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
            None => assert_eq!(judged, Judged::Reasons(library(&bench, b"{}")), "{label}"),
            Some(expected) if mode == "bytes" => {
                let why = unjudged(judged);
                assert!(why.starts_with(expected), "{label}: {why}");
            }
            Some(expected) => assert_eq!(unjudged(judged), expected, "{label}"),
        }
    }
    let bench = Bench::without_python("judge-end-absent");
    assert_eq!(
        unjudged(bench.judge(b"{}")),
        "no directory of PATH holds an executable python3"
    );
    let bench = Bench::unstartable("judge-end-unstartable");
    let why = unjudged(bench.judge(b"{}"));
    assert!(
        why.starts_with("the registry's check gave no answer: "),
        "{why}"
    );
}

/// The rows of `judge_launch` that the lane script recorded over its own receipts, with the manifest
/// `plain`, which the recorded registry check admits.
const RECORDED: &str = include_str!("../../src/hardware_lane/judge_recorded.json");

/// `credited_launch` gives the recorded manifest `plain`, the receipt `stopped-owner` and the
/// identity of the row `the launched identity`, which the recorded rows credit.
fn credited_launch() -> (String, Value, Value) {
    let recorded = value(RECORDED);
    assert_eq!(member(&recorded, &["registry", "plain"]), &Value::Null);
    let Value::String(plain) = member(&recorded, &["manifests", "plain"]) else {
        panic!("the plain manifest is a string");
    };
    let receipt = member(&recorded, &["receipts", "stopped-owner"]).clone();
    let row = launch_row(&recorded, "the launched identity");
    let plain = plain.to_str().expect("UTF-8").to_owned();
    (plain, receipt, member(row, &["expected"]).clone())
}

fn launch_row<'a>(recorded: &'a Value, name: &str) -> &'a Value {
    let Value::Array(rows) = member(recorded, &["judge_launch"]) else {
        panic!("the launch rows are an array");
    };
    rows.iter()
        .find(|row| member(row, &["name"]) == &Value::String(Text::from(name)))
        .unwrap_or_else(|| panic!("no launch row {name}"))
}

/// `launched` gives a bench whose stand-in admits, over the manifest text `manifest` in its scratch
/// directory and the identity `identity`.
fn launched(label: &str, manifest: &str, identity: &Value) -> Bench {
    let mut bench = Bench::new(label, "answer", "{}\n");
    bench.manifest = bench.scratch.file("manifest.json", manifest.as_bytes());
    bench.identity = identity.clone();
    bench
}

fn reasons_of(row: &Value) -> Vec<Text> {
    let Value::Array(reasons) = member(row, &["reasons"]) else {
        panic!("the reasons are an array");
    };
    reasons
        .iter()
        .map(|reason| match reason {
            Value::String(reason) => reason.clone(),
            other => panic!("a reason that is no string: {other:?}"),
        })
        .collect()
}

#[test]
fn a_recorded_launch_is_credited_and_another_profile_gives_each_recorded_reason() {
    let recorded = value(RECORDED);
    let (plain, _, _) = credited_launch();
    for name in ["the launched identity", "another profile", "no witnesses"] {
        let row = launch_row(&recorded, name);
        let Value::Object(fields) = row else {
            panic!("{name}: the row is an object");
        };
        let receipt = match fields.get("receipt_of") {
            Some(Value::String(of)) => {
                member(&recorded, &["receipts", of.to_str().expect("UTF-8")])
            }
            _ => member(row, &["receipt"]),
        };
        let receipt = json::text(receipt).into_bytes();
        let bench = launched("judge-recorded", &plain, member(row, &["expected"]));
        let expected = reasons_of(row);
        assert_eq!(bench.judge(&receipt), Judged::Reasons(expected), "{name}");
        assert_eq!(bench.starts(), 1, "{name}");
        assert_eq!(bench.read("input"), profiles_of(&bench.manifest), "{name}");
        if name == "the launched identity" {
            let refusal = format!("refused at {}", bench.root().display());
            let answer = json::text(&Value::String(Text::from(refusal.as_str())));
            fs::write(bench.path("answer"), format!("{{\"refused\": {answer}}}\n"))
                .expect("the answer is written");
            assert_eq!(
                bench.judge(&receipt),
                Judged::Unjudged(Text::from(refusal.as_str())),
                "the same judgment checks the registry again"
            );
            assert_eq!(bench.starts(), 2);
        }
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

/// `fed` opens the named pipe at `path` for writing once a reader holds it, asks for the pipe's
/// smallest capacity, calls `opened`, and writes `bytes`, going on behind a partial write. It
/// retries a write that gives `WouldBlock` or `Interrupted` while its deadline of 20 s is ahead.
/// `fed` returns `false` at a write that gives `EPIPE`, which the kernel gives where no process
/// holds the pipe open for reading, and `true` behind the write of the last byte.
fn fed(path: &Path, opened: impl FnOnce(), bytes: &[u8]) -> bool {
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
    // SAFETY: `pipe` owns the descriptor, and `F_SETPIPE_SZ` takes an integer and no pointer.
    let _ = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    opened();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut rest = bytes;
    while !rest.is_empty() {
        match pipe.write(rest) {
            Ok(0) => panic!("the manifest's pipe takes no byte"),
            Ok(written) => rest = &rest[written..],
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                assert!(Instant::now() < deadline, "the judge reads the manifest");
                thread::sleep(Duration::from_millis(1));
            }
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return false,
            Err(error) => panic!("the manifest's bytes are written: {error}"),
        }
    }
    true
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
        let mut readings = 0;
        let clock = || {
            readings += 1;
            Instant::now()
        };
        let judgment = bench.judgment(b"{", Duration::from_secs(25));
        let ended = judge_at(&mut record, image(), &judgment, clock);
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Interrupt)));
            assert_eq!(readings, 0, "the signal is raised ahead of the clock");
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
            judge(&mut record, image(), &judgment)
        });
        if armed {
            assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
        } else {
            let why = unjudged(ended.expect("an unarmed record raises nothing"));
            assert_eq!(
                why,
                "malformed hardware manifest: the bytes are no JSON document: expected a key at byte 1"
            );
        }
        assert_eq!(bench.starts(), 0);
    }
}

#[test]
fn a_signal_or_the_limit_ends_the_judgment_with_the_registry_s_child_killed_and_reaped() {
    let bench = Bench::new("judge-record-stored", "answer", "{}\n");
    let store = delivered();
    store.deliver(Signal::Interrupt);
    let ended = judge(
        &mut Record::new(store),
        image(),
        &bench.judgment(b"{}", Duration::from_secs(25)),
    );
    assert!(matches!(ended, Ok(Judged::Reasons(_))), "{ended:?}");
    assert_eq!(
        bench.starts(),
        1,
        "an unarmed record raises its stored signal at no read"
    );

    let bench = Bench::new("judge-record-signal", "never", "{}\n");
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let judgment = bench.judgment(b"{}", Duration::from_secs(25));
    let (ended, took, (pinned, judging)) = thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let pinned = bench.pinned();
            let judging = bench.judging();
            bench.asleep(&pinned);
            let sent = Instant::now();
            store.deliver(Signal::Terminate);
            (sent, (pinned, judging))
        });
        let ended = judge(&mut record, image(), &judgment);
        let returned = Instant::now();
        let (sent, pinned) = sender.join().expect("the signal is sent");
        (ended, since(returned, sent), pinned)
    });
    assert_eq!(ended, Err(Interrupted(Signal::Terminate)));
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert!(judging.reaped(), "the judge child is reaped");
    assert!(gone(&pinned), "the registry's child has ended");

    let bench = Bench::new("judge-record-limit", "never", "{}\n");
    let limit = Duration::from_millis(1500);
    let judgment = bench.judgment(b"{}", limit);
    let begun = Instant::now();
    let (judged, (pinned, judging)) = thread::scope(|scope| {
        let watcher = scope.spawn(|| (bench.pinned(), bench.judging()));
        let judged = judge(&mut unarmed(), image(), &judgment);
        (judged, watcher.join().expect("the children are pinned"))
    });
    let took = since(Instant::now(), begun);
    assert_eq!(
        judged,
        Ok(Judged::Unjudged(Text::from(
            "the hardware judge gave no answer: timed out after 1.5s"
        )))
    );
    assert!(took >= limit, "{took:?}");
    assert!(took < limit + Duration::from_secs(2), "{took:?}");
    assert!(judging.reaped(), "the judge child is reaped");
    assert!(gone(&pinned), "the registry's child has ended");
}

#[test]
fn the_registry_s_program_reads_two_names_the_checked_in_lane_file_binds_at_the_start_of_a_line() {
    let path = tree().join("scripts/hardware-lane.py");
    let lane = fs::read_to_string(&path).expect("the lane file reads");
    for (name, bound) in [("registry_rows", "def registry_rows("), ("Stop", "Stop = ")] {
        assert!(REGISTRY.contains(&format!("lane.{name}")), "{name}");
        assert!(
            lane.lines().any(|line| line.starts_with(bound)),
            "{name} in {}",
            path.display()
        );
    }
}

fn with_digest(mut receipt: Value, manifest: &str) -> Value {
    *member_mut(&mut receipt, &["hardware", "manifest_sha256"]) =
        Value::String(Text::from(hexdigest(manifest.as_bytes())));
    receipt
}

fn first_case(receipt: &mut Value) -> &mut Object {
    let Value::Array(cases) = member_mut(receipt, &["hardware", "cases"]) else {
        panic!("the receipt's cases are an array");
    };
    let Some(Value::Object(case)) = cases.first_mut() else {
        panic!("the receipt's first case is an object");
    };
    case
}

fn nested(text: &str, arrays: usize) -> String {
    let rest = text.strip_prefix('{').expect("an object's text");
    let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
    format!("{{\"nested\": {open}{close}, {rest}")
}

#[test]
fn a_conjunction_field_that_holds_a_conversion_leaves_unjudged_a_receipt_its_plain_field_credits() {
    let (plain, receipt, identity) = credited_launch();
    let profile = r#""spdk-volume-stop": {"#;
    assert_eq!(plain.matches(profile).count(), 1);
    let episode = json::text(member(&receipt, &["hardware", "episode"]));
    let event = value(&format!(
        r#"[{{"ordinal": 1, "kind": "observed", "name": "idle", "detail": "observed 1 ms", "role": "owner", "profile": "spdk-volume-stop", "episode": {episode}, "after": {{}}}}]"#
    ));
    let rows = [
        ("{KESTRIKE_IDLE_OBSERVATION_MS}", None),
        (
            "{KESTRIKE_IDLE_OBSERVATION_MS!s}",
            Some(
                "the conjunction entry owner:idle {KESTRIKE_IDLE_OBSERVATION_MS!s} formats a field with a conversion",
            ),
        ),
    ];
    for (field, expected) in rows {
        let chain = format!(r#"{profile}"conjunction": [["owner:idle {field}"]], "#);
        let manifest = plain.replacen(profile, &chain, 1);
        let mut receipt = with_digest(receipt.clone(), &manifest);
        first_case(&mut receipt).insert("observed", event.clone());
        let bench = launched("judge-conjunction", &manifest, &identity);
        let judged = bench.judge(json::text(&receipt).as_bytes());
        match expected {
            None => assert_eq!(judged, Judged::Reasons(Vec::new()), "{field}"),
            Some(why) => assert_eq!(unjudged(judged), why, "{field}"),
        }
        assert_eq!(bench.starts(), 1, "{field}");
    }
}

const SURROGATE: &str = r"role owner uncredited by its evidence: storage::device::spdk::hardware_tests::the_spdk_driver_meets_the_disk_contract exited 0 with ['test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.00s\nnote \udc80']";

#[test]
fn a_summary_that_holds_a_lone_surrogate_withholds_the_credit_a_summary_holding_u_00e9_earns() {
    let (plain, receipt, identity) = credited_launch();
    let text = json::text(&receipt);
    let passed = r#"finished in 0.00s""#;
    for (note, expected) in [
        (r"\u00e9", Vec::new()),
        (r"\udc80", vec![Text::from(SURROGATE)]),
    ] {
        let changed = text.replacen(passed, &format!(r#"finished in 0.00s\nnote {note}""#), 1);
        assert_ne!(changed, text, "{note}");
        let bench = launched("judge-surrogate", &plain, &identity);
        assert_eq!(
            bench.judge(changed.as_bytes()),
            Judged::Reasons(expected),
            "{note}"
        );
        assert_eq!(bench.starts(), 1, "{note}");
    }
}

#[test]
fn a_receipt_nested_to_the_reader_s_depth_is_judged_and_one_level_more_is_unjudged_ahead_of_any_child()
 {
    let (plain, receipt, identity) = credited_launch();
    let text = json::text(&receipt);
    let deepest = json::MAX_DEPTH - 1;
    let past = nested(&text, deepest + 1);
    let refused = json::parse(&past).expect_err("one level past the reader's depth");
    assert_eq!(refused.reason(), json::DEPTH_REASON);
    for arrays in [1, deepest] {
        let deep = nested(&text, arrays);
        assert!(json::parse(&deep).is_ok(), "{arrays}");
        let bench = launched("judge-depth", &plain, &identity);
        assert_eq!(
            bench.judge(deep.as_bytes()),
            Judged::Reasons(Vec::new()),
            "{arrays}"
        );
        assert_eq!(bench.starts(), 1, "{arrays}");
    }
    let bench = launched("judge-depth-past", &plain, &identity);
    assert_eq!(
        unjudged(bench.judge(past.as_bytes())),
        format!("the lane receipt is no JSON: {refused}"),
        "judge refuses the receipt in its parse"
    );
    assert_eq!(bench.starts(), 0);
}

#[test]
fn a_registry_refusal_or_an_evidence_refusal_withholds_credit_at_the_reader_s_depth() {
    let (plain, receipt, identity) = credited_launch();
    let deepest = json::MAX_DEPTH - 1;
    let bench = launched("judge-depth-refused", &plain, &identity);
    let refusal = format!("refused at {}", bench.root().display());
    let answer = json::text(&Value::String(Text::from(refusal.as_str())));
    fs::write(bench.path("answer"), format!("{{\"refused\": {answer}}}\n"))
        .expect("the answer is written");
    let deep = nested(&json::text(&receipt), deepest);
    assert_eq!(
        bench.judge(deep.as_bytes()),
        Judged::Unjudged(Text::from(refusal.as_str()))
    );
    assert_eq!(bench.starts(), 1);

    let mut failed = receipt;
    first_case(&mut failed).insert("exit", Value::Integer(101u64.into()));
    let shallow = json::text(&failed);
    let bench = launched("judge-depth-evidence", &plain, &identity);
    let Judged::Reasons(expected) = bench.judge(shallow.as_bytes()) else {
        panic!("a failed exit gives reasons");
    };
    assert!(!expected.is_empty());
    assert_eq!(
        bench.judge(nested(&shallow, deepest).as_bytes()),
        Judged::Reasons(expected)
    );
    assert_eq!(bench.starts(), 2);
}

#[test]
fn a_manifest_nested_to_the_reader_s_depth_outside_its_profiles_is_judged_behind_its_registry_check()
 {
    let (plain, receipt, identity) = credited_launch();
    let legs = r#""legs": null"#;
    assert_eq!(plain.matches(legs).count(), 1);
    let deep = |arrays: usize| {
        let (open, close) = ("[".repeat(arrays), "]".repeat(arrays));
        plain.replacen(legs, &format!(r#""legs": {open}{close}"#), 1)
    };
    let arrays = json::MAX_DEPTH - 3;
    assert!(json::parse(&deep(arrays)).is_ok());
    let past = json::parse(&deep(arrays + 1)).expect_err("one level past the reader's depth");
    assert_eq!(past.reason(), json::DEPTH_REASON);
    let manifest = deep(arrays);
    let bench = launched("judge-manifest-depth", &manifest, &identity);
    let receipt = with_digest(receipt, &manifest);
    assert_eq!(
        bench.judge(json::text(&receipt).as_bytes()),
        Judged::Reasons(Vec::new())
    );
    assert_eq!(bench.starts(), 1);
    assert_eq!(bench.read("input"), profiles_of(&bench.manifest));

    let manifest = deep(arrays + 1);
    let bench = launched("judge-manifest-depth-past", &manifest, &identity);
    let past_receipt = with_digest(receipt.clone(), &manifest);
    assert_eq!(
        unjudged(bench.judge(json::text(&past_receipt).as_bytes())),
        format!("malformed hardware manifest: the bytes are no JSON document: {past}")
    );
    assert_eq!(bench.starts(), 0);

    let restoration = r#""restoration": "none: the case only reads the bounded-clock segment and the hypervisor clock device""#;
    assert_eq!(plain.matches(restoration).count(), 1);
    let (open, close) = ("[".repeat(989), "]".repeat(989));
    let nested = format!(r#""restoration": {open}{close}"#);
    let manifest = plain.replacen(restoration, &nested, 1);
    let bench = launched("judge-profiles-depth", &manifest, &identity);
    let receipt = with_digest(receipt, &manifest);
    assert_eq!(
        bench.judge(json::text(&receipt).as_bytes()),
        Judged::Reasons(Vec::new())
    );
    assert_eq!(bench.starts(), 1);
    assert_eq!(bench.read("input"), profiles_of(&bench.manifest));
}

const TIMEOUT: &str = "the hardware judge gave no answer: timed out after 30s";

const LIMIT: Duration = Duration::from_secs(30);

/// The longest time a held case waits for its call before the feeder gives the manifest up.
const WATCH: Duration = Duration::from_secs(20);

fn held_open<T>(
    manifest: &Path,
    opened: impl FnOnce() + Send,
    call: impl FnOnce() -> T,
) -> (T, bool) {
    let (release, released) = mpsc::channel::<()>();
    let (ended, (expired, whole)) = thread::scope(|scope| {
        let feeder = scope.spawn(move || {
            let mut expired = false;
            let held = || {
                opened();
                expired = released.recv_timeout(WATCH) == Err(mpsc::RecvTimeoutError::Timeout);
            };
            let whole = fed(manifest, held, b"{");
            (expired, whole)
        });
        let ended = call();
        drop(release);
        (ended, feeder.join().expect("the feeder ends"))
    });
    assert!(
        !expired,
        "the call had not returned {WATCH:?} after its manifest was held"
    );
    (ended, whole)
}

#[test]
fn a_judgment_held_on_its_manifest_is_cut_at_its_limit_and_credited_inside_it() {
    let (plain, receipt, identity) = credited_launch();
    let receipt = json::text(&receipt).into_bytes();
    let begun = Instant::now();

    let mut bench = launched("judge-held-cut", &plain, &identity);
    bench.manifest = bench.path("manifest.fifo");
    fifo(&bench.manifest);
    let judgment = bench.judgment(&receipt, LIMIT);
    let (opened, open) = mpsc::channel();
    let mut held = false;
    let judged = held_open(
        &bench.manifest,
        move || opened.send(()).expect("the case waits for the open"),
        || {
            let clock = || {
                match open.try_recv() {
                    Ok(()) => held = true,
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => {
                        assert!(held, "the feeder ended before it held the manifest");
                    }
                }
                if held { begun + LIMIT } else { begun }
            };
            judge_at(&mut unarmed(), image(), &judgment, clock)
        },
    );
    assert_eq!(judged, (Ok(Judged::Unjudged(Text::from(TIMEOUT))), false));
    assert!(held, "the limit passed once the judgment held the manifest");
    assert_eq!(bench.starts(), 0);

    let mut bench = launched("judge-held-inside", &plain, &identity);
    bench.manifest = bench.path("manifest.fifo");
    fifo(&bench.manifest);
    let judgment = bench.judgment(&receipt, LIMIT);
    let inside = begun + LIMIT - Duration::from_nanos(1);
    let (feeds, fed_whole) = mpsc::channel();
    let mut whole = false;
    let clock = || {
        match fed_whole.try_recv() {
            Ok(()) => whole = true,
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                assert!(whole, "the feeder ended before it wrote the manifest");
            }
        }
        if bench.starts() == 0 { begun } else { inside }
    };
    let judged = thread::scope(|scope| {
        let feeder = scope.spawn(|| {
            let whole = fed(&bench.manifest, || {}, plain.as_bytes());
            feeds.send(()).expect("the case waits for the manifest");
            whole
        });
        let judged = judge_at(&mut unarmed(), image(), &judgment, clock);
        (judged, feeder.join().expect("the feeder ends"))
    });
    assert_eq!(judged, (Ok(Judged::Reasons(Vec::new())), true));
    assert_eq!(bench.starts(), 1);
}

#[test]
fn a_signal_ends_a_judgment_held_on_its_manifest() {
    let (plain, receipt, identity) = credited_launch();
    let receipt = json::text(&receipt).into_bytes();
    let mut bench = launched("judge-held-signal", &plain, &identity);
    bench.manifest = bench.path("manifest.fifo");
    fifo(&bench.manifest);
    let judgment = bench.judgment(&receipt, LIMIT);
    let store = delivered();
    let mut record = Record::new(store);
    record.arm();
    let (sends, sent) = mpsc::channel();
    let ((judged, returned), whole) = held_open(
        &bench.manifest,
        move || {
            let at = Instant::now();
            store.deliver(Signal::Terminate);
            sends.send(at).expect("the case waits for the signal");
        },
        || {
            let judged = judge(&mut record, image(), &judgment);
            (judged, Instant::now())
        },
    );
    assert_eq!(judged, Err(Interrupted(Signal::Terminate)));
    assert!(!whole, "no reader holds the manifest behind the signal");
    let took = since(returned, sent.recv().expect("the signal was sent"));
    assert!(took < Duration::from_secs(5), "{took:?}");
    assert_eq!(bench.starts(), 0);
}

#[test]
fn a_signal_stored_in_the_turn_that_passes_the_limit_is_the_call_s_answer() {
    let (plain, receipt, identity) = credited_launch();
    let receipt = json::text(&receipt).into_bytes();
    let bench = launched("judge-limit-signal", &plain, &identity);
    let judgment = bench.judgment(&receipt, LIMIT);
    let begun = Instant::now();
    for armed in [true, false] {
        let store = delivered();
        let mut record = Record::new(store);
        if armed {
            record.arm();
        }
        let mut read = false;
        let clock = || {
            if !read {
                read = true;
                return begun;
            }
            store.deliver(Signal::Terminate);
            begun + LIMIT
        };
        let judged = judge_at(&mut record, image(), &judgment, clock);
        if armed {
            assert_eq!(judged, Err(Interrupted(Signal::Terminate)));
        } else {
            assert_eq!(judged, Ok(Judged::Unjudged(Text::from(TIMEOUT))));
        }
    }
}

#[test]
fn reasons_behind_the_limit_are_unjudged_and_the_registry_s_refusal_and_fault_keep_their_words() {
    let (plain, receipt, identity) = credited_launch();
    let credited = json::text(&receipt).into_bytes();
    let mut failed = receipt;
    first_case(&mut failed).insert("exit", Value::Integer(101u64.into()));
    let failed = json::text(&failed).into_bytes();
    let begun = Instant::now();
    let inside = begun + LIMIT - Duration::from_nanos(1);
    let late = begun + LIMIT;
    let bench = launched("judge-limit-reasons", &plain, &identity);
    let Judged::Reasons(reasons) = bench.judge(&failed) else {
        panic!("a failed exit gives reasons");
    };
    assert!(!reasons.is_empty());

    let rows = [
        (&credited, inside, Judged::Reasons(Vec::new())),
        (&failed, inside, Judged::Reasons(reasons)),
        (&credited, late, Judged::Unjudged(Text::from(TIMEOUT))),
        (&failed, late, Judged::Unjudged(Text::from(TIMEOUT))),
    ];
    for (at, (receipt, behind, expected)) in rows.into_iter().enumerate() {
        let bench = launched("judge-limit-behind", &plain, &identity);
        let judgment = bench.judgment(receipt, LIMIT);
        let clock = || if bench.starts() == 0 { begun } else { behind };
        let judged = judge_at(&mut unarmed(), image(), &judgment, clock);
        assert_eq!(judged, Ok(expected), "row {at}");
        assert_eq!(bench.starts(), 1, "row {at}");
    }

    for (at, word) in ["refused", "fault"].into_iter().enumerate() {
        let bench = launched("judge-limit-registry", &plain, &identity);
        let said = format!("ValueError: at {}", bench.root().display());
        let answer = json::text(&Value::String(Text::from(said.as_str())));
        fs::write(bench.path("answer"), format!("{{\"{word}\": {answer}}}\n"))
            .expect("the answer is written");
        let expected = [said.clone(), format!("the registry's check raised {said}")];
        let judgment = bench.judgment(&credited, LIMIT);
        let clock = || if bench.starts() == 0 { begun } else { inside };
        let judged = judge_at(&mut unarmed(), image(), &judgment, clock);
        assert_eq!(
            judged,
            Ok(Judged::Unjudged(Text::from(expected[at].as_str()))),
            "{word}"
        );
        assert_eq!(bench.starts(), 1, "{word}");
    }
}

#[test]
fn a_limit_of_zero_gives_the_timeout_s_sentence_and_starts_no_judgment() {
    let (plain, receipt, identity) = credited_launch();
    let receipt = json::text(&receipt).into_bytes();
    let mut bench = launched("judge-limit-zero", &plain, &identity);
    let manifest = bench.path("manifest.fifo");
    fifo(&manifest);
    let read = std::mem::replace(&mut bench.manifest, manifest);
    let judged = judge(
        &mut unarmed(),
        image(),
        &bench.judgment(&receipt, Duration::ZERO),
    );
    assert_eq!(
        unjudged(judged.expect("an unarmed record raises nothing")),
        "the hardware judge gave no answer: timed out after 0ns"
    );
    for probe in 0..5 {
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&bench.manifest);
        assert_eq!(
            writer.map(drop).map_err(|error| error.raw_os_error()),
            Err(Some(libc::ENXIO)),
            "probe {probe}: a reader holds the manifest"
        );
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(bench.starts(), 0);
    bench.manifest = read;
    assert_eq!(bench.judge(&receipt), Judged::Reasons(Vec::new()));
    assert_eq!(bench.starts(), 1);
}

#[test]
fn the_registry_s_check_runs_under_the_time_left_of_the_limit() {
    let (plain, receipt, identity) = credited_launch();
    let receipt = json::text(&receipt).into_bytes();
    let mut bench = Bench::new("judge-limit-left", "never", "{}\n");
    bench.manifest = bench.scratch.file("manifest.json", plain.as_bytes());
    bench.identity = identity.clone();
    let limit = Duration::from_millis(1500);
    let judgment = bench.judgment(&receipt, limit);
    let begun = Instant::now();
    let (judged, (pinned, judging)) = thread::scope(|scope| {
        let watcher = scope.spawn(|| (bench.pinned(), bench.judging()));
        let judged = judge_at(&mut unarmed(), image(), &judgment, || begun);
        (judged, watcher.join().expect("the children are pinned"))
    });
    let took = since(Instant::now(), begun);
    let why = unjudged(judged.expect("an unarmed record raises nothing"));
    let words = "the registry's check gave no answer: timed out after ";
    let left = why.strip_prefix(words).unwrap_or_else(|| panic!("{why}"));
    assert!(left.starts_with("1.") && !left.starts_with("1.5s"), "{why}");
    assert!(took < limit + Duration::from_secs(2), "{took:?}");
    assert!(judging.reaped(), "the judge child is reaped");
    assert!(gone(&pinned), "the registry's child has ended");

    let bench = launched("judge-limit-none-left", &plain, &identity);
    let judgment = bench.judgment(&receipt, LIMIT);
    let mut read = false;
    let clock = || {
        let at = if read { begun + LIMIT } else { begun };
        read = true;
        at
    };
    let judged = judge_at(&mut unarmed(), image(), &judgment, clock);
    assert_eq!(judged, Ok(Judged::Unjudged(Text::from(TIMEOUT))));
}

#[test]
fn a_receipt_s_parse_is_held_to_the_limit_and_gives_its_sentence_inside_it() {
    let bench = Bench::new("judge-parse-limit", "answer", "{}\n");
    let judgment = bench.judgment(b"{", LIMIT);
    let begun = Instant::now();
    for (behind, expected) in [
        (begun + LIMIT - Duration::from_nanos(1), None),
        (begun + LIMIT, Some(TIMEOUT)),
    ] {
        let mut read = false;
        let clock = || {
            let at = if read { behind } else { begun };
            read = true;
            at
        };
        let why = unjudged(
            judge_at(&mut unarmed(), image(), &judgment, clock)
                .expect("an unarmed record raises nothing"),
        );
        match expected {
            Some(sentence) => assert_eq!(why, sentence),
            None => assert!(why.starts_with("the lane receipt is no JSON: "), "{why}"),
        }
        assert_eq!(bench.starts(), 0);
    }
}

const WORD: &str = "--judge-child-of-the-controller";

const HANDED: &[u8] = b"kestrike hardware judge input\n";

/// `memory` gives a memory file named as the controller names the judge child's input, holding
/// `bytes` and read from its start.
fn memory(bytes: &[u8]) -> File {
    // SAFETY: `memfd_create` reads the NUL-terminated literal name, which outlives the call.
    let fd = unsafe { libc::memfd_create(c"kestrike-judge".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(
        fd >= 0,
        "the memory file is made: {}",
        io::Error::last_os_error()
    );
    // SAFETY: `fd` is the open descriptor that `memfd_create` returned, and `file` owns it alone.
    let mut file = unsafe { File::from_raw_fd(fd) };
    file.write_all(bytes).expect("the memory file is written");
    io::Seek::rewind(&mut file).expect("the memory file is rewound");
    file
}

/// `worded` starts the tool's binary with the private word, `words` behind it and `input` as its
/// standard input, and returns its exit code, its standard output and its standard error. A binary
/// still running at 60 s takes SIGKILL through its pin when the case panics.
fn worded(words: &[&str], input: Stdio) -> (Option<i32>, String, String) {
    let child = Command::new(image())
        .arg(tree())
        .args(["fis-controller", WORD])
        .args(words)
        .env_clear()
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary starts");
    let pinned = Pinned::child(&child);
    let (sends, waited) = mpsc::channel();
    thread::spawn(move || sends.send(child.wait_with_output()));
    let output = waited
        .recv_timeout(Duration::from_secs(60))
        .expect("the binary ends within 60 s")
        .expect("the binary's output reads");
    pinned.released();
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn the_private_word_is_refused_on_each_start_that_lacks_the_controller_s_input() {
    let scratch = Scratch::new("judge-word");
    let manifest = hardware_manifest();
    let manifest = manifest.to_str().expect("UTF-8");
    let words = [manifest, "{}", "30.000000000"];
    let handed = [HANDED, b"{"].concat();
    let file = scratch.file("input", &handed);
    let (reader, mut writer) = io::pipe().expect("the pipe is made");
    writer.write_all(&handed).expect("the pipe takes the input");
    drop(writer);
    let refused = format!("fis-controller: {WORD} takes the controller's input alone\n");
    let rows: [(&str, &[&str], Stdio); 5] = [
        ("no words", &[], Stdio::from(memory(&handed))),
        ("no input", &words, Stdio::null()),
        (
            "a file",
            &words,
            Stdio::from(File::open(&file).expect("the input opens")),
        ),
        ("a pipe", &words, Stdio::from(reader)),
        ("no mark", &words, Stdio::from(memory(b"{"))),
    ];
    for (row, words, input) in rows {
        let ended = worded(words, input);
        assert_eq!(ended, (Some(2), String::new(), refused.clone()), "{row}");
    }
    let (code, out, err) = worded(&words, Stdio::from(memory(&handed)));
    assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
    let answer = value(&out);
    let Value::String(why) = &answer else {
        panic!("the answer is a sentence: {out}");
    };
    assert!(
        why.to_str()
            .is_some_and(|why| why.starts_with("the lane receipt is no JSON: ")),
        "{out}"
    );

    let mut command = Command::new(image());
    command
        .arg(tree())
        .args(["fis-controller", "--help"])
        .env_clear()
        .stdin(Stdio::null());
    let help = bounded(command, Duration::from_secs(60));
    let shown = String::from_utf8(help.stdout).expect("UTF-8");
    assert!(shown.contains("usage: fis-controller"), "{shown}");
    assert!(!shown.contains("judge-child"), "{shown}");
}
