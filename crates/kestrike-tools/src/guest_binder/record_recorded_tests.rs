//! Each row of `record_recorded.json` holds a run's inputs, with markers in place of the recorder's
//! scratch paths, and what the recorder read for them. The cases build the same inputs under a scratch
//! directory of their own, run the same steps and compare, with the same markers in place of their own
//! paths. When a recorded refusal's reason ends in interpreter text, the comparison with the recorded
//! text stops at `cut`. For rows in `TAILS`, the cases also require the Rust reason to end with
//! ` --version failed: <tail>`. The scratch directory's name holds an `é`, which the JSON writer
//! escapes, so raw text and `guest.json` each match their own spelling of the scratch path.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::check_tests::alive;
use super::{
    Accel, Args, Ended, Environment, OUTCOMES, Record, Run, RunFault, Stop, VERSION_LIMIT, check,
    guest_argv, remove_tree,
};
use crate::chaos_replay::effective_user;
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("record_recorded.json")).expect("the document is JSON") {
        Value::Object(document) => document,
        other => panic!("the document is an object, not {other:?}"),
    }
});

static PRIVATE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("guest-binder-[a-z0-9_]{8}").expect("the pattern compiles"));

const PID: u32 = 4242;
const WALL: i64 = 1_700_000_000;

fn wall() -> i64 {
    WALL
}

fn rows(member: &str) -> Vec<Object> {
    let Some(Value::Array(rows)) = RECORDED.get(member) else {
        panic!("the document holds the array {member}");
    };
    rows.iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("a row is an object, not {other:?}"),
        })
        .collect()
}

fn text_of(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the document's texts are UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {:?} holds {key}", row.get("name")))
}

fn name(row: &Object) -> &str {
    text_of(field(row, "name"))
}

fn whole(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .expect("a recorded integer fits"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(|item| text_of(item).to_owned()).collect(),
        other => panic!("a list of texts, not {other:?}"),
    }
}

fn ids() -> Vec<Text> {
    strings(
        &RECORDED
            .get("ids")
            .cloned()
            .expect("the document holds the ids"),
    )
    .into_iter()
    .map(Text::from)
    .collect()
}

const UNDER_ROOT: [&str; 4] = [
    "kernel unreadable",
    "initrd unreadable",
    "a private directory refused",
    "an unreadable qemu",
];

fn skipped(row: &Object) -> bool {
    effective_user() == 0 && UNDER_ROOT.contains(&name(row))
}

fn under_root(names: [&'static str; 2]) -> Vec<&'static str> {
    if effective_user() == 0 {
        names.to_vec()
    } else {
        Vec::new()
    }
}

struct Bench {
    scratch: Scratch,
}

impl Bench {
    fn new() -> Self {
        let bench = Self {
            scratch: Scratch::new("guest-record-é"),
        };
        let path = |name: &str| bench.scratch.0.join(name);
        for directory in ["in", "in/kernel-dir", "tmp", "locked"] {
            fs::create_dir(path(directory)).expect("a fixture directory is made");
        }
        fs::set_permissions(path("tmp"), fs::Permissions::from_mode(0o700)).expect("chmod");
        fs::set_permissions(path("locked"), fs::Permissions::from_mode(0o500)).expect("chmod");
        fs::write(path("in/bzImage"), b"bzImage").expect("the kernel is written");
        fs::write(path("in/initrd.img"), b"initrd.img").expect("the initrd is written");
        fs::write(path("in/unreadable"), b"unreadable").expect("the file is written");
        fs::set_permissions(path("in/unreadable"), fs::Permissions::from_mode(0o000))
            .expect("chmod");
        std::os::unix::fs::symlink(path("in/bzImage"), path("in/kernel-link")).expect("ln");
        let Some(Value::Object(stand_ins)) = RECORDED.get("stand_ins") else {
            panic!("the document holds its stand-ins");
        };
        for (name, body) in stand_ins.iter() {
            let file = format!(
                "in/qemu-{}",
                name.to_str().expect("a UTF-8 name").replace(' ', "-")
            );
            script(&path(&file), &format!("#!/bin/sh\n{}", text_of(body)));
        }
        let ok = format!("#!/bin/sh\n{}", text_of(stand_ins.get("ok").expect("ok")));
        script(&path("in/not-executable"), &ok);
        fs::set_permissions(path("in/not-executable"), fs::Permissions::from_mode(0o644))
            .expect("chmod");
        let copied = r#"cp /usr/bin/true "$1" && chmod 111 "$1" && /usr/bin/mkfifo -m 600 "$2""#;
        let made = Command::new("/bin/sh")
            .args(["-c", copied, "sh"])
            .arg(path("in/qemu-unreadable"))
            .arg(path("in/fifo"))
            .output()
            .expect("the copy starts");
        assert!(made.status.success(), "{made:?}");
        bench
    }

    fn real(&self, marked: &str) -> String {
        marked.replace(
            "<scratch>",
            self.scratch.0.to_str().expect("a UTF-8 scratch path"),
        )
    }

    /// `marked` replaces the raw spelling of the scratch path, and `marked_json` the spelling the
    /// JSON writer gives it.
    fn marked(&self, text: &str) -> String {
        let raw = self.scratch.0.to_str().expect("UTF-8");
        self.markers(&text.replace(raw, "<scratch>"))
    }

    fn marked_json(&self, text: &str) -> String {
        let raw = self.scratch.0.to_str().expect("UTF-8");
        let quoted = json::line(&Value::String(Text::from(raw)));
        let escaped = &quoted[1..quoted.len() - 1];
        self.markers(&text.replace(escaped, "<scratch>"))
    }

    fn markers(&self, text: &str) -> String {
        let text = PRIVATE.replace_all(text, "guest-binder-<private>");
        text.replace(&format!("local-{WALL}-{PID}"), "local-<wall>-<pid>")
    }

    fn words(&self, argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|word| self.marked(word.to_str().expect("a UTF-8 word")))
            .collect()
    }

    fn args(&self, row: &Object) -> Args {
        let Value::Object(flags) = field(row, "flags") else {
            panic!("a row holds its flags");
        };
        let text = |flag: &str| self.real(text_of(flags.get(flag).expect("the flag is given")));
        let integer = |flag: &str| {
            let given = text(flag);
            let (negative, digits) = given
                .strip_prefix('-')
                .map_or((false, given.as_str()), |digits| (true, digits));
            Integer::from_digits(negative, digits).expect("a recorded bound is an integer")
        };
        Args {
            qemu: PathBuf::from(text("--qemu")),
            kernel: PathBuf::from(text("--kernel")),
            initrd: PathBuf::from(text("--initrd")),
            artifacts: PathBuf::from(text("--artifacts")),
            accel: if text("--accel") == "kvm" {
                Accel::Kvm
            } else {
                Accel::Tcg
            },
            memory_mib: integer("--memory-mib"),
            cpus: integer("--cpus"),
            backing_mib: integer("--backing-mib"),
            handshake_seconds: integer("--handshake-seconds"),
            deadline_seconds: integer("--deadline-seconds"),
        }
    }

    fn environment(&self, row: &Object) -> Environment {
        let Value::Object(values) = field(row, "environ") else {
            panic!("a row holds its environment");
        };
        let value = |key: &str| match values.get(key) {
            Some(Value::String(text)) => Some(text.to_str().expect("UTF-8").into()),
            _ => None,
        };
        Environment {
            run_id: value("GITHUB_RUN_ID"),
            run_attempt: value("GITHUB_RUN_ATTEMPT"),
            tmpdir: row
                .get("tmpdir")
                .map(|tmpdir| self.real(text_of(tmpdir)).into()),
            pid: PID,
            wall,
        }
    }

    fn refusal(&self, stop: &Stop, refused: &Value, row: &str) {
        let Value::Object(refused) = refused else {
            panic!("{row}: a refusal is an object");
        };
        assert_eq!(
            i64::from(stop.outcome().exit()),
            whole(field(refused, "exit")),
            "{row}"
        );
        let reason = self.marked(stop.reason().to_str().expect("a UTF-8 reason"));
        match refused.get("cut") {
            Some(cut) => assert!(
                reason.starts_with(text_of(cut)) && reason.len() > text_of(cut).len(),
                "{row}: {reason}"
            ),
            None => assert_eq!(reason, text_of(field(refused, "reason")), "{row}"),
        }
    }
}

#[test]
fn the_record_document_names_what_it_recorded_the_commit_the_interpreter_and_the_recorder() {
    let (first, _) = RECORDED.iter().next().expect("the document has a member");
    assert_eq!(*first, "recorded");
    let Some(Value::Object(recorded)) = RECORDED.get("recorded") else {
        panic!("the document's first member is an object");
    };
    let text = |key: &str| text_of(recorded.get(key).expect("the member stands"));
    assert!(text("of").starts_with("the inputs, the directory and the record of a run of "));
    assert_eq!(text("commit"), "46ab082061e17f4c2d36588d745190b0aae6109c");
    assert_eq!((text("python"), text("unicode")), ("3.9.25", "13.0.0"));
    assert_eq!(
        text("command"),
        "python3 -I -B recorder.py 46ab082061e17f4c2d36588d745190b0aae6109c record_recorded.json"
    );
    assert_eq!(
        text("recorder_sha256"),
        "3dafeb764e1095209c2f62eb8f7d336282b14e9cfc3727dcf9a29fc07bed79f1"
    );
    assert_eq!(ids().len(), 8);
    assert_eq!(
        (
            rows("checks").len(),
            rows("opens").len(),
            rows("runs").len()
        ),
        (59, 13, 29)
    );
}

/// `TAILS` pairs each version refusal row that has a `cut` with its expected Rust reason suffix.
const TAILS: [(&str, &str); 5] = [
    ("qemu broken", "it exited 1"),
    ("T:305 broken qemu", "it exited 1"),
    ("qemu exit 3 with output", "it exited 3"),
    ("qemu killed", "it exited -9"),
    ("qemu slow", "it ran past 10 seconds"),
];

fn stream_of(row: &str) -> &'static str {
    if row == "qemu bad stderr" {
        "standard error"
    } else {
        "standard output"
    }
}

fn tail_holds(row: &str, reason: &str) {
    if let Some((_, tail)) = TAILS.iter().find(|(name, _)| *name == row) {
        let ending = format!(" --version failed: {tail}");
        assert!(reason.ends_with(&ending), "{row}: {reason}");
    }
}

fn exists(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// The `qemu slow` child records its PID in `in/qemu-slow.pid`; after the loop the case verifies
/// that `/proc` has no entry for that PID. The control case is
/// `ended_kills_and_reaps_the_child_a_failed_capture_left`. The test compares the `kvm` row when the
/// real user lacks read and write access to `/dev/kvm` by `access(2)`, as `check` asks.
#[test]
fn every_recorded_check_gives_the_recorded_refusal_or_version_and_words() {
    let bench = Bench::new();
    let kvm = super::check::access(Path::new("/dev/kvm"), libc::R_OK | libc::W_OK);
    let (mut by_root, mut by_kvm) = (Vec::new(), Vec::new());
    for row in rows("checks") {
        if skipped(&row) {
            by_root.push(name(&row).to_owned());
            continue;
        }
        if name(&row) == "kvm" && kvm {
            by_kvm.push(name(&row).to_owned());
            continue;
        }
        let args = bench.args(&row);
        let started = Instant::now();
        match (check(&args), row.get("refused"), row.get("raised")) {
            (Err(Ended::Stopped(stop)), Some(refused), None) => {
                bench.refusal(&stop, refused, name(&row));
                tail_holds(name(&row), stop.reason().to_str().expect("a UTF-8 reason"));
                if name(&row) == "qemu slow" {
                    let waited = started.elapsed();
                    let bound = VERSION_LIMIT + Duration::from_secs(15);
                    assert!(waited >= VERSION_LIMIT && waited < bound, "{waited:?}");
                }
            }
            (Err(Ended::Fault(RunFault::VersionText(stream))), None, Some(raised)) => {
                assert_eq!(text_of(raised), "UnicodeDecodeError", "{}", name(&row));
                assert_eq!(stream, stream_of(name(&row)), "{}", name(&row));
            }
            (Ok(checked), None, None) => {
                assert_eq!(checked.version(), text_of(field(&row, "version")));
                let backing = bench.scratch.0.join("volume.raw");
                let words = bench.words(&guest_argv(&args, &backing));
                let recorded = strings(field(&row, "argv"));
                assert_eq!(words, recorded, "{}", name(&row));
                let kvm_args = Args {
                    accel: Accel::Kvm,
                    ..bench.args(&row)
                };
                let mut expected = recorded.clone();
                expected[2] = "q35,accel=kvm,kernel-irqchip=split".to_owned();
                let words = bench.words(&guest_argv(&kvm_args, &backing));
                assert_eq!(words, expected, "{} under kvm", name(&row));
                let Value::Object(value) = Record::new(&kvm_args).value() else {
                    panic!("a record is an object");
                };
                let Some(Value::Object(bounds)) = value.get("bounds") else {
                    panic!("the record holds its bounds");
                };
                assert_eq!(bounds.get("accel"), Some(&Value::String(Text::from("kvm"))));
            }
            (got, _, _) => panic!("{}: {got:?}", name(&row)),
        }
    }
    assert_eq!(
        by_root,
        under_root(["kernel unreadable", "initrd unreadable"])
    );
    let kvm_rows: &[&str] = if kvm { &["kvm"] } else { &[] };
    assert_eq!(by_kvm, kvm_rows);
    let pid = fs::read_to_string(bench.scratch.0.join("in/qemu-slow.pid")).expect("the pid");
    assert!(!alive(pid.trim().parse().expect("a pid")));
}

/// An open that succeeds makes the recorded directory, and each entry made before the open keeps its
/// kind and its bytes.
#[test]
fn every_recorded_open_names_the_recorded_directory_or_refuses() {
    let bench = Bench::new();
    for row in rows("opens") {
        let mut before = Vec::new();
        for entry in strings(field(&row, "before")) {
            let (kind, path) = entry.split_once(':').expect("an entry names its kind");
            let target = PathBuf::from(bench.real(path));
            fs::create_dir_all(target.parent().expect("a parent")).expect("the parent is made");
            if kind == "dir" {
                fs::create_dir(&target).expect("the taken directory is made");
            } else {
                fs::write(&target, "taken\n").expect("the taken file is written");
            }
            before.push((kind == "dir", target));
        }
        let mut run = Run::new(bench.args(&row));
        match (run.open(&bench.environment(&row)), row.get("refused")) {
            (Ok(()), None) => {
                let dir = run.dir().expect("the run has its directory");
                assert!(dir.is_dir(), "{}", name(&row));
                let shown = bench.marked(dir.to_str().expect("a UTF-8 directory"));
                assert_eq!(shown, text_of(field(&row, "dir")), "{}", name(&row));
                let (id, attempt) = run.record().run.clone().expect("the run is named");
                let named = [id, attempt].map(|text| bench.marked(text.to_str().expect("UTF-8")));
                assert_eq!(
                    named.to_vec(),
                    strings(field(&row, "run")),
                    "{}",
                    name(&row)
                );
            }
            (Err(stop), Some(refused)) => bench.refusal(&stop, refused, name(&row)),
            (got, _) => panic!("{}: {got:?}", name(&row)),
        }
        for (directory, path) in before {
            if directory {
                assert!(path.is_dir(), "{}: {}", name(&row), path.display());
            } else {
                assert_eq!(
                    fs::read(&path).expect("reads"),
                    b"taken\n",
                    "{}",
                    name(&row)
                );
            }
        }
    }
}

fn apply(record: &mut Record, members: &Object) {
    for (key, value) in members.iter() {
        let flag = matches!(value, Value::Bool(true));
        let number = || (*value != Value::Null).then(|| whole(value));
        let code = || number().map(|code| i32::try_from(code).expect("an exit fits an i32"));
        match key.to_str().expect("a UTF-8 key") {
            "reports" => record.reports = strings(value),
            "summary" => record.summary = strings(value),
            "ready" => record.ready = (*value != Value::Null).then(|| text_of(value).to_owned()),
            "guest_exit" => record.guest_exit = code(),
            "qemu_exit" => record.qemu_exit = code(),
            "exit_reports" => {
                record.exit_reports = u64::try_from(whole(value)).expect("a count fits a u64");
            }
            "qemu_pid" => {
                record.qemu_pid = number().map(|pid| u32::try_from(pid).expect("a pid fits a u32"));
            }
            "qemu_reaped" => record.qemu_reaped = Some(flag),
            "seconds" => match value {
                Value::Float(seconds) => record.seconds = Some(*seconds),
                other => panic!("seconds are a float, not {other:?}"),
            },
            "console_truncated" => record.console_truncated = flag,
            "console_error" => record.console_error = Some(text_of(value).to_owned()),
            "reports_overflow" => record.reports_overflow = flag,
            other => panic!("the supervision writes no member {other}"),
        }
    }
}

fn reason_text(line: &str) -> String {
    let (_, reason) = line
        .trim_end_matches('\n')
        .split_once(": ")
        .expect("a refusal's line holds its reason");
    json::line(&Value::String(Text::from(reason)))
}

fn raised_by_supervision(row: &Object) -> Option<(usize, String)> {
    match field(row, "raised_by_supervision") {
        Value::Array(items) => match items.as_slice() {
            [code, reason] => Some((
                usize::try_from(whole(code)).expect("an exit indexes OUTCOMES"),
                text_of(reason).to_owned(),
            )),
            other => panic!("a raised stop is a code and a reason, not {other:?}"),
        },
        _ => None,
    }
}

/// Each unskipped row follows the command's ending: the case passes an outcome or a refusal to
/// `finish`, and a fault ends the row. The supervision runs exactly where the record holds `argv`.
#[test]
fn every_recorded_run_ends_with_the_recorded_lines_and_guest_json() {
    let bench = Bench::new();
    let ids = ids();
    let mut by_root = Vec::new();
    for row in rows("runs") {
        if skipped(&row) {
            by_root.push(name(&row).to_owned());
            continue;
        }
        let label = name(&row).to_owned();
        let supervised = match field(&row, "supervised") {
            Value::Object(members) => members.clone(),
            _ => Object::new(),
        };
        let raised = raised_by_supervision(&row);
        let keep = matches!(field(&row, "keep"), Value::Bool(true));
        let called = Cell::new(false);
        let handed = RefCell::new(Vec::new());
        let kept = RefCell::new(Vec::new());
        let mut run = Run::new(bench.args(&row));
        let Value::Object(flags) = field(&row, "flags") else {
            panic!("{label}: a row holds its flags");
        };
        let artifacts = PathBuf::from(bench.real(text_of(field(flags, "--artifacts"))));
        let ended = run.guest(
            &bench.environment(&row),
            |run, argv| {
                called.set(true);
                *handed.borrow_mut() = bench.words(argv);
                apply(run.record_mut(), &supervised);
                match &raised {
                    Some((code, reason)) => Err(Stop::new(OUTCOMES[*code], reason.as_str()).into()),
                    None => Ok(run.record().judge(&ids)),
                }
            },
            |path| {
                if keep {
                    kept.borrow_mut().push(path.to_owned());
                } else {
                    remove_tree(path);
                }
            },
        );
        let finished = match ended {
            Ok(outcome) => run.finish(outcome, None),
            Err(Ended::Stopped(stop)) => run.finish(stop.outcome(), Some(stop.reason().clone())),
            Err(Ended::Fault(fault)) => {
                assert!(
                    matches!(fault, RunFault::VersionText("standard output")),
                    "{label}: {fault}"
                );
                assert_eq!(text_of(field(&row, "raised")), "UnicodeDecodeError");
                assert!(run.dir().is_none() && !called.get(), "{label}");
                let made = Value::Bool(exists(&artifacts));
                assert_eq!(made, *field(&row, "artifacts"), "{label}");
                continue;
            }
        }
        .unwrap_or_else(|fault| panic!("{label}: {fault}"));
        assert_eq!(
            i64::from(finished.exit),
            whole(field(&row, "exit")),
            "{label}"
        );
        let shown = |line: &Text| bench.marked(&format!("{}\n", line.to_str().expect("UTF-8")));
        let stderr = finished.record_line.as_ref().map_or(String::new(), shown);
        assert_eq!(stderr, text_of(field(&row, "stderr")), "{label}");
        let stdout = shown(&finished.line);
        let mut written = run
            .dir()
            .and_then(|dir| fs::read_to_string(dir.join("guest.json")).ok())
            .map(|text| bench.marked_json(&text));
        let recorded = text_of(field(&row, "stdout"));
        match row.get("cut") {
            Some(cut) => {
                assert!(stdout.starts_with(text_of(cut)), "{label}: {stdout}");
                tail_holds(&label, stdout.trim_end_matches('\n'));
                let (ours, theirs) = (reason_text(&stdout), reason_text(recorded));
                written = written.map(|text| text.replace(&ours, &theirs));
            }
            None => assert_eq!(stdout, recorded, "{label}"),
        }
        let expected = match field(&row, "guest.json") {
            Value::Null => None,
            value => Some(text_of(value).to_owned()),
        };
        assert_eq!(written, expected, "{label}");
        let made = Value::Bool(exists(&artifacts));
        assert_eq!(made, *field(&row, "artifacts"), "{label}");
        let left: Vec<String> = kept
            .borrow()
            .iter()
            .map(|path: &PathBuf| bench.marked(path.to_str().expect("UTF-8")))
            .collect();
        assert_eq!(left, strings(field(&row, "kept")), "{label}");
        kept.borrow().iter().for_each(|path| remove_tree(path));
        let argv = expected
            .as_ref()
            .is_some_and(|text| text.contains("\"argv\""));
        assert_eq!(called.get(), argv, "{label}");
        if argv {
            let text = expected.as_ref().expect("the record is written");
            let Ok(Value::Object(record)) = json::parse(text) else {
                panic!("{label}: the recorded guest.json is an object");
            };
            let words = strings(field(&record, "argv"));
            assert_eq!(*handed.borrow(), words, "{label}");
        }
    }
    assert_eq!(
        by_root,
        under_root(["a private directory refused", "an unreadable qemu"])
    );
}
