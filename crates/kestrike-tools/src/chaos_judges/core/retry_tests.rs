//! RLIMIT_DATA bounds allocations in the isolated test process while leaving its executable text
//! outside the limit. The built tool's recorded case uses RLIMIT_AS at the recording's byte count,
//! which is the data limit of the cases that refuse [`Refused::Walk`]. The case that refuses
//! [`Refused::Copy`] runs under [`COPY_LIMIT`]. Each case compares the judgement with the one
//! recording: the script's result for a `MemoryError` in its decision.

#![cfg(target_os = "linux")]

use std::cell::Cell;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::super::evidence_support::{Run, object};
use super::super::receipt::stamp_now;
use super::super::values::{held, member, string};
use super::super::{Code, Evidence, Family, INVALID, Section, Start, Validity, Verdict};
use super::{Stage, Unhashed};
use crate::json::{self, Object, Text, Value};
use crate::tools::chaos_validate_contract::{arm_on, disarm};

const RUN: &str = "cluster-stale-read";
const ROW: &str = "ks-cluster-link-faults";
const TOOL: &str = "chaos-judge-validity";
const RECORDING: &str = include_str!("retry_recorded.json");
/// The items of the array `filler` that [`prepare`] writes into `sweep-status.json`.
const FILLER: usize = 10_000_001;
/// The data limit of the case that refuses [`Refused::Copy`], in bytes. Under it the system
/// grants the read, the parse and the walk of `sweep-status.json`, refuses the copy's array
/// before and after the allocator releases its reserve, and grants each read of the digest pass.
const COPY_LIMIT: u64 = 632_000_000;

/// The request of the validity decision that a case's data limit refuses twice. Both stand in
/// `Evidence::status`, which parses `sweep-status.json` and copies the parsed value without its
/// wall-clock members. The file holds [`FILLER`] items in one array.
#[derive(Clone, Copy, PartialEq)]
enum Refused {
    /// The stack of the nesting walk over the parsed status: a reference and a depth for each
    /// item. The parse runs the walk inside a `fallible` call of its own.
    Walk,
    /// The array of the status copy without wall-clock members: a [`Value`] for each item. The
    /// request returns its error to the decision only on a thread inside `fallible`; on any
    /// other thread the armed allocator ends the process at the second refusal.
    Copy,
}

fn field<'a>(map: &'a Object, key: &str) -> &'a str {
    string(held(map, key)).and_then(Text::to_str).expect(key)
}

fn prepare() -> (Run, PathBuf, PathBuf) {
    let run = Run::new(RUN);
    let top = run.beside("tree");
    let receipts = top.join("chaos/receipts").join(RUN);
    fs::create_dir_all(&receipts).unwrap();
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let corpus =
        fs::read_to_string(package.join("tests/chaos_recorded/judges_limit_command_recorded.json"))
            .unwrap();
    let corpus = object(&corpus);
    let ledger = member(held(&corpus, "texts"), "ledger");
    let path = "chaos/ledger.json";
    assert_eq!(string(member(ledger, "from")).unwrap(), &path);
    let recorded = held(&corpus, "recorded");
    let commit = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
    assert_eq!(string(member(recorded, "commit")).unwrap(), &commit);
    let blob = string(member(ledger, "blob")).unwrap();
    assert_eq!(Some(blob), string(member(member(recorded, "blobs"), path)));
    let output = Command::new("git")
        .args(["--no-replace-objects", "show", &format!("{commit}:{path}")])
        .current_dir(package)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.status);
    assert_eq!(
        blob.to_str(),
        Some(crate::red_green::tree::blob_id::<sha1::Sha1>(&output.stdout).as_str())
    );
    fs::write(top.join(path), output.stdout).unwrap();
    // `stored` returns a file of the run [`RUN`] as the recording commit holds it, read from the
    // checkout's history and held to the blob the recorded corpus names for its path.
    let stored = |name: &str| {
        let path = format!("chaos/runs/{RUN}/{name}");
        let output = Command::new("git")
            .args(["--no-replace-objects", "show", &format!("{commit}:{path}")])
            .current_dir(package)
            .output()
            .unwrap();
        assert!(output.status.success(), "{path}: {:?}", output.status);
        let blob = string(member(member(recorded, "blobs"), &path)).expect(&path);
        assert_eq!(
            blob.to_str(),
            Some(crate::red_green::tree::blob_id::<sha1::Sha1>(&output.stdout).as_str()),
            "{path}"
        );
        output.stdout
    };
    for name in ["findings.json", "history.jsonl", "suspects.jsonl"] {
        run.write(name, &stored(name));
    }
    let mut record = stored("run.json");
    let old = b"c85eaabd9ff2c2bf0b8353bf0b8ca88d5f2d85546202b23a16c6050d6b766ae7";
    let new = b"1db3563a6beab39d0e3edb0e9935b50122fb35dbdf96850790ebc4f0e1aa4a07";
    assert_eq!(&record[3855..3919], old);
    record[3855..3919].copy_from_slice(new);
    run.write("run.json", &record);
    let status = stored("sweep-status.json");
    let mut writer =
        BufWriter::new(File::create_new(run.directory().join("sweep-status.json")).unwrap());
    writer.write_all(b"{\"filler\":[1000").unwrap();
    let block = b",1000".repeat(100_000);
    for _ in 0..100 {
        writer.write_all(&block).unwrap();
    }
    writer.write_all(b"],").unwrap();
    writer
        .write_all(status.strip_prefix(b"{").unwrap())
        .unwrap();
    writer.flush().unwrap();
    run.write("unread.txt", b"digest pass\n");
    (run, top, receipts.join("fault.json"))
}

struct Decision<'a> {
    run: &'a Run,
    refused: Refused,
    refusals: (usize, [usize; 2]),
    /// The bytes of a [`Value`] for each item of the array the evidence keeps as the status's
    /// `filler`, which a case of [`Refused::Copy`] reads behind the decision.
    array: usize,
}

impl Family for Decision<'_> {
    fn section(&self) -> Section {
        Section::Scenarios
    }

    fn decide(
        &mut self,
        row: &Object,
        scenario: &Object,
        evidence: &mut Evidence,
    ) -> Result<(Code, Text), Verdict> {
        let read = evidence.read_digests();
        assert_eq!(read.len(), 1);
        assert!(read.get("run.json").is_some());
        fs::rename(
            self.run.directory().join("run.json"),
            self.run.beside("first-read.json"),
        )
        .unwrap();
        let (answer, refused) =
            crate::heap::with_real_retries(|| Validity.decide(row, scenario, evidence))
                .expect("the thread stands in no scope");
        self.refusals = refused;
        assert_eq!(answer.as_ref().unwrap_err().code(), INVALID);
        assert_eq!(
            *answer.as_ref().unwrap_err().detail(),
            "judge fault: MemoryError: "
        );
        let read = evidence.read_digests();
        assert!(read.get("sweep-status.json").is_some());
        assert!(read.get("unread.txt").is_none());
        if self.refused == Refused::Copy {
            // The evidence keeps a document once its parse and its walk have ended, and gives
            // a kept document without a request to the allocator. So a status that costs no
            // byte here shows that both refusals fell behind the walk.
            let reason = Text::new();
            let (kept, bytes) =
                crate::heap::asked(|| evidence.json("sweep-status.json", INVALID, &reason));
            assert_eq!(bytes, 0);
            let kept = kept.expect("the evidence keeps the parsed status");
            let Value::Array(filler) = held(&kept, "filler") else {
                panic!("the status holds the filler array")
            };
            self.array = filler.len() * size_of::<Value>();
        }
        answer
    }
}
fn check_receipt(recorded: &Object, path: &Path, since: &str) {
    let bytes = fs::read_to_string(path).expect("the judge filed the fault receipt");
    let gave = object(&bytes);
    let actual = string(member(held(&gave, "run"), "judged"))
        .unwrap()
        .to_str()
        .unwrap();
    assert!(since <= actual && actual <= stamp_now().as_str());
    let mut expected = object(field(recorded, "receipt"));
    let Some(Value::Object(key)) = expected.get_mut("key") else {
        panic!("recorded key")
    };
    let Some(Value::Array(command)) = key.get_mut("command") else {
        panic!("recorded command")
    };
    assert_eq!(command[0], Value::String(field(recorded, "script").into()));
    command[0] = Value::String(TOOL.into());
    let mut judge = Object::new();
    let digest = crate::judges::digest("chaos_judges").unwrap();
    judge.insert(TOOL, Value::String(digest.into()));
    key.insert("judge", Value::Object(judge));
    let Some(Value::Object(run)) = expected.get_mut("run") else {
        panic!("recorded run")
    };
    run.insert("judged", Value::String(actual.into()));
    run.insert(
        "interpreter",
        Value::String(format!("{TOOL} {}", env!("CARGO_PKG_VERSION")).into()),
    );
    assert_eq!(
        bytes,
        format!(
            "{}\n",
            json::indented_by_nonfinite(&Value::Object(expected), 2)
        )
    );
}

fn compare(rehash_error: bool, refused: Refused) {
    let recorded = object(RECORDING);
    let thread = std::thread::current();
    let name = thread.name().unwrap();
    let limit = match refused {
        Refused::Walk => crate::json::line(held(&recorded, "limit_bytes")),
        Refused::Copy => COPY_LIMIT.to_string(),
    };
    if std::env::var_os("KESTRIKE_RETRY_CASE").as_deref() != Some(name.as_ref()) {
        let output = Command::new("timeout")
            .args(["--kill-after=5s", "120s", "prlimit"])
            .arg(format!("--data={limit}"))
            .arg("--")
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env("LC_ALL", "C")
            .env("KESTRIKE_RETRY_CASE", name)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return;
    }
    assert!(std::env::args_os().any(|arg| arg == "--exact"));
    let limits = fs::read_to_string("/proc/self/limits").unwrap();
    let data = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max data size"))
        .unwrap();
    assert_eq!(data.split_whitespace().next(), Some(limit.as_str()));
    let (run, top, path) = prepare();
    let mut family = Decision {
        run: &run,
        refused,
        refusals: (0, [0; 2]),
        array: 0,
    };
    let calls = Cell::new(0);
    let hashed = || {
        let at = calls.replace(calls.get() + 1);
        if rehash_error && at == 1 {
            Err(Unhashed {
                class: "MemoryError",
                words: Text::new(),
            })
        } else {
            Ok(crate::judges::digest("chaos_judges").unwrap().to_owned())
        }
    };
    let arming = |stage: Stage<'_>| {
        if let Stage::Fault {
            descriptor,
            line,
            exit,
            ..
        } = stage
        {
            arm_on(descriptor, Box::leak(line.into_boxed_str()), exit);
        }
    };
    let args: [OsString; 5] = [
        ROW.into(),
        "--evidence".into(),
        run.directory().into(),
        "--receipt".into(),
        path.clone().into(),
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let since = stamp_now();
    let exit = super::judged(
        &Start {
            top: &top,
            tool: TOOL,
        },
        &args,
        &mut family,
        &mut out,
        &mut err,
        &hashed,
        78,
        Some(&arming),
    );
    disarm();
    let (count, [first, retry]) = family.refusals;
    assert_eq!(
        count,
        2,
        "{first}, {retry}: exit {exit}, stdout {:?}, stderr {:?}",
        String::from_utf8_lossy(&out),
        String::from_utf8_lossy(&err)
    );
    assert_eq!(first, retry);
    assert!(first > 0);
    if refused == Refused::Copy {
        assert_eq!(first, FILLER * size_of::<Value>());
        assert_eq!(first, family.array);
    }
    eprintln!("{name}: System refused {first} bytes twice under RLIMIT_DATA={limit}");
    assert_eq!(calls.get(), 2);
    assert_eq!(
        held(&recorded, "exit"),
        &Value::Integer(u64::from(exit).into())
    );
    if rehash_error {
        assert!(out.is_empty());
        assert_eq!(
            err,
            format!("{ROW}: cannot report the verdict: MemoryError\n").as_bytes()
        );
        assert_eq!(
            fs::symlink_metadata(path).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );
    } else {
        assert_eq!(out, field(&recorded, "stdout").as_bytes());
        assert_eq!(err, field(&recorded, "stderr").as_bytes());
        check_receipt(&recorded, &path, &since);
    }
}

#[test]
fn a_data_limit_refuses_the_validity_retry_and_files_the_first_read_and_later_digest() {
    compare(false, Refused::Walk);
}

#[test]
fn a_rehash_error_after_the_data_limit_refuses_the_retry_leaves_no_receipt() {
    compare(true, Refused::Walk);
}

/// The status copy reserves its array outside every narrower `fallible` call of the decision, so
/// the retry's error reaches the judgement only through the `fallible` call around the whole
/// decision. The judgement then gives the script's result for a `MemoryError` in its decision:
/// the fault's line, exit 2, and a receipt that binds the files the decision read and the file
/// that the digest pass alone reads.
#[test]
fn a_data_limit_refuses_the_status_copy_twice_and_files_the_recorded_fault_receipt() {
    compare(false, Refused::Copy);
}
