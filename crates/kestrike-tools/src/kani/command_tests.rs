//! Cases that run [`command`] with captured streams, a fixed clock and scratch directories, and one
//! that starts this test executable again to run the tool's root under a soft file size limit.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command as Started;
use std::time::Duration;

use super::{HELP, command, usage};
use crate::genmc::refusal::{lookup, read_json};
use crate::json::{self, Value};
use crate::kani::EXPECTED;
use crate::kani::declaration::band_sources;
use crate::kani::run::Clock;
use crate::paths::tests::{Scratch, names_in};
use crate::python::hexdigest;
use crate::restart::{Start, bounded, runs_its_own_rows, started_again};

const REVISION: &str = "0000000000000000000000000000000000000000";

/// `Fixed` returns `1.0` from both clocks and 32 `a` digits as the run's id.
struct Fixed;

impl Clock for Fixed {
    fn monotonic(&self) -> io::Result<f64> {
        Ok(1.0)
    }

    fn time(&self) -> io::Result<f64> {
        Ok(1.0)
    }

    fn invocation(&self) -> io::Result<String> {
        Ok("a".repeat(32))
    }
}

/// `Refusing` returns an error from every write.
struct Refusing;

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("the stream refuses"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout resolves")
}

fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

fn ran(top: &Path, args: &[OsString]) -> (u8, Vec<u8>, Vec<u8>) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = command(top, args, &Fixed, &mut out, &mut err);
    (code, out, err)
}

fn refused_usage(words: &str) -> String {
    format!("{}\njudge-kani: error: {words}\n", usage(HELP))
}

#[test]
fn each_usage_refusal_exits_2_with_its_sentence_before_any_read() {
    let scratch = Scratch::new("kani-command-usage");
    let top = scratch.0.join("top");
    fs::create_dir(&top).expect("the top is made");
    let gone = scratch.0.join("gone");
    let e = gone.to_str().expect("a UTF-8 path");
    let actions = "'begin', 'remaining', 'batch', 'timeout', 'complete'";
    let derive = "derive needs --evidence, --revision and --profile";
    let judge = "judge needs --profile, --kani-home and --cargo-kani";
    let record = "record needs one of the actions begin, remaining, batch, timeout, complete, \
                  and begin needs --profile NAME";
    let rows: Vec<(Vec<&str>, String)> = vec![
        (
            vec![],
            "the following arguments are required: command".to_owned(),
        ),
        (
            vec!["bogus"],
            "argument command: invalid choice: 'bogus' (choose from 'cases', 'batches', \
             'arguments', 'identity', 'inventory', 'judge', 'record', 'compare', 'bands', \
             'profiles', 'evidence-files', 'committed', 'derive')"
                .to_owned(),
        ),
        (
            vec!["cases", "bogus"],
            format!("argument action: invalid choice: 'bogus' (choose from {actions})"),
        ),
        (
            vec!["cases", "bogus", "extra"],
            format!("argument action: invalid choice: 'bogus' (choose from {actions})"),
        ),
        (
            vec!["cases", "bogus", "--foo"],
            format!("argument action: invalid choice: 'bogus' (choose from {actions})"),
        ),
        (
            vec!["cases", "--", "--bogus"],
            format!("argument action: invalid choice: '--bogus' (choose from {actions})"),
        ),
        (
            vec!["cases", "--bogus"],
            "unrecognized arguments: --bogus".to_owned(),
        ),
        (
            vec!["--foo", "record", "begin", "--evidence", e],
            "unrecognized arguments: --foo".to_owned(),
        ),
        (
            vec!["record", "--bogus", "begin", "--evidence", e],
            "unrecognized arguments: --bogus".to_owned(),
        ),
        (
            vec!["record", "begin", "--evidence", e, "x", "y"],
            "unrecognized arguments: x y".to_owned(),
        ),
        (
            vec!["cases", "begin"],
            "cases takes no action; begin is an action of record".to_owned(),
        ),
        (
            vec!["judge", "--", "begin"],
            "judge takes no action; begin is an action of record".to_owned(),
        ),
        (vec!["judge"], "judge needs --evidence".to_owned()),
        (
            vec!["judge", "--evidence", ""],
            "judge needs --evidence".to_owned(),
        ),
        (vec!["judge", "--evidence", e], judge.to_owned()),
        (
            vec![
                "judge",
                "--evidence",
                e,
                "--profile",
                "pr",
                "--kani-home",
                e,
            ],
            judge.to_owned(),
        ),
        (
            vec![
                "judge",
                "--evidence",
                e,
                "--profile",
                "pr",
                "--kani-home",
                e,
                "--cargo-kani",
                "",
            ],
            judge.to_owned(),
        ),
        (vec!["identity"], "identity needs --evidence".to_owned()),
        (
            vec!["identity", "--evidence", e, "--cargo-kani", e],
            "identity needs --kani-home and --cargo-kani".to_owned(),
        ),
        (vec!["compare"], "compare needs --evidence".to_owned()),
        (vec!["inventory"], "inventory needs --evidence".to_owned()),
        (
            vec!["record", "begin"],
            "record needs --evidence".to_owned(),
        ),
        (vec!["record", "--evidence", e], record.to_owned()),
        (vec!["record", "begin", "--evidence", e], record.to_owned()),
        (
            vec!["record", "begin", "--evidence", e, "--profile", ""],
            record.to_owned(),
        ),
        (
            vec!["record", "batch", "--evidence", e, "--index", "1"],
            "record batch needs --index and --start".to_owned(),
        ),
        (
            vec!["record", "batch", "--evidence", e, "--start", "1"],
            "record batch needs --index and --start".to_owned(),
        ),
        (
            vec!["record", "timeout", "--evidence", e],
            "record timeout needs --index".to_owned(),
        ),
        (vec!["derive"], derive.to_owned()),
        (
            vec!["derive", "--revision", REVISION, "--profile", "pr"],
            derive.to_owned(),
        ),
        (
            vec![
                "derive",
                "--evidence",
                "",
                "--revision",
                REVISION,
                "--profile",
                "pr",
            ],
            derive.to_owned(),
        ),
        (
            vec!["derive", "--evidence", e, "--profile", "pr"],
            derive.to_owned(),
        ),
        (
            vec![
                "derive",
                "--evidence",
                e,
                "--revision",
                "",
                "--profile",
                "pr",
            ],
            derive.to_owned(),
        ),
        (
            vec!["derive", "--evidence", e, "--revision", REVISION],
            derive.to_owned(),
        ),
        (
            vec![
                "derive",
                "--evidence",
                e,
                "--revision",
                REVISION,
                "--profile",
                "",
            ],
            derive.to_owned(),
        ),
    ];
    for (args, sentence) in rows {
        let (code, out, err) = ran(&top, &words(&args));
        assert_eq!(
            (code, out, String::from_utf8_lossy(&err).into_owned()),
            (2, Vec::new(), refused_usage(&sentence)),
            "{args:?}"
        );
    }
    assert!(names_in(&top).is_empty(), "the top gained an entry");
    assert_eq!(names_in(&scratch.0), ["top"], "the evidence path was made");
}

/// A refusing standard output turns the help into exit 120 with one line on standard error, and a
/// refusing standard error turns a usage refusal into exit 120.
#[test]
fn a_failed_write_of_either_stream_exits_120() {
    let top = checkout();
    let (code, out, err) = ran(&top, &words(&["-h"]));
    assert_eq!((code, out, err), (0, HELP.as_bytes().to_vec(), Vec::new()));
    let mut err = Vec::new();
    let code = command(&top, &words(&["-h"]), &Fixed, &mut Refusing, &mut err);
    assert_eq!(
        (code, String::from_utf8_lossy(&err).into_owned()),
        (
            120,
            "judge-kani: standard output: the stream refuses\n".to_owned()
        )
    );
    let mut out = Vec::new();
    let code = command(&top, &words(&["bogus"]), &Fixed, &mut out, &mut Refusing);
    assert_eq!((code, out), (120, Vec::new()));
}

/// `record begin` names an absent `--workers` or `--total` as `None` and an empty one as `''`, and
/// writes no run record; an empty `--cap` reads as no cap, so the run goes on to the declaration,
/// which the empty top lacks.
#[test]
fn an_empty_count_of_record_begin_is_named_by_its_empty_text() {
    let scratch = Scratch::new("kani-command-counts");
    let top = scratch.0.join("top");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&top).expect("the top is made");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let e = evidence.to_str().expect("a UTF-8 path");
    let begin = ["record", "begin", "--profile", "pr", "--evidence", e];
    for (extra, sentence) in [
        (
            vec!["--total", "60"],
            "record needs --workers as a number: None",
        ),
        (
            vec!["--workers", "", "--total", "60"],
            "record needs --workers as a number: ''",
        ),
        (
            vec!["--workers", "2"],
            "record needs --total as a number: None",
        ),
        (
            vec!["--workers", "2", "--total", ""],
            "record needs --total as a number: ''",
        ),
    ] {
        let args: Vec<&str> = begin.iter().copied().chain(extra.iter().copied()).collect();
        let (code, out, err) = ran(&top, &words(&args));
        assert_eq!(
            (code, out, String::from_utf8_lossy(&err).into_owned()),
            (2, Vec::new(), format!("judge-kani: {sentence}\n")),
            "{args:?}"
        );
    }
    let args: Vec<&str> = begin
        .iter()
        .copied()
        .chain(["--workers", "2", "--total", "60", "--cap", ""])
        .collect();
    let (code, _, err) = ran(&top, &words(&args));
    let err = String::from_utf8_lossy(&err).into_owned();
    assert_eq!(code, 2);
    assert!(err.contains(EXPECTED), "{err}");
    assert!(names_in(&evidence).is_empty(), "a run record was written");
}

/// `declared_top` copies the checkout's declaration to `EXPECTED` under `scratch`'s directory
/// `name` and returns that top with the band paths and texts the declaration renders.
fn declared_top(scratch: &Scratch, name: &str) -> (PathBuf, Vec<(PathBuf, String)>) {
    let top = scratch.0.join(name);
    let declared = top.join(EXPECTED);
    fs::create_dir_all(declared.parent().expect("a parent")).expect("the directory is made");
    fs::copy(checkout().join(EXPECTED), &declared).expect("the declaration is copied");
    let rendered = band_sources(&read_json(&declared).expect("the declaration reads"))
        .expect("the bands render");
    assert!(
        rendered.len() >= 3,
        "the declaration names three band files"
    );
    (top, rendered)
}

/// `bands` writes the first band file through the link at its path, and each other one into the
/// regular file there, which keeps its inode and its mode 0640; a band file the declaration does
/// not render keeps its bytes, and each band file's directory keeps the names it listed before.
#[test]
fn bands_writes_through_a_link_and_into_each_file_in_place() {
    let scratch = Scratch::new("kani-command-bands");
    let (top, rendered) = declared_top(&scratch, "top");
    let target = scratch.0.join("target.rs");
    fs::write(&target, "held\n").expect("the target is written");
    let mut inodes = Vec::new();
    for (at, (path, _)) in rendered.iter().enumerate() {
        let path = top.join(path);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        if at == 0 {
            symlink(&target, &path).expect("the link is made");
        } else {
            fs::write(&path, "old\n").expect("the band file is written");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("the mode is set");
            inodes.push(fs::metadata(&path).expect("the file reads").ino());
        }
    }
    let stray = top.join("crates/kestrike/src/stray_kani_bands.rs");
    fs::write(&stray, "stray\n").expect("the stray file is written");
    let listed: Vec<Vec<String>> = rendered
        .iter()
        .map(|(path, _)| names_in(top.join(path).parent().expect("a parent")))
        .collect();
    let (code, out, err) = ran(&top, &words(&["bands"]));
    assert_eq!(
        (code, out, String::from_utf8_lossy(&err).into_owned()),
        (0, Vec::new(), String::new())
    );
    let (first, text) = &rendered[0];
    assert_eq!(
        fs::read_link(top.join(first)).expect("the link stands"),
        target
    );
    assert_eq!(
        fs::read_to_string(&target).expect("the target reads"),
        *text
    );
    for ((path, text), inode) in rendered[1..].iter().zip(inodes) {
        let status = fs::symlink_metadata(top.join(path)).expect("the band file reads");
        assert_eq!(
            (status.ino(), status.mode() & 0o7777),
            (inode, 0o640),
            "{}",
            path.display()
        );
        assert_eq!(
            fs::read_to_string(top.join(path)).expect("the band file reads"),
            *text
        );
    }
    assert_eq!(
        fs::read_to_string(&stray).expect("the stray file reads"),
        "stray\n"
    );
    for ((path, _), before) in rendered.iter().zip(listed) {
        assert_eq!(names_in(top.join(path).parent().expect("a parent")), before);
    }
}

/// Where the second band file's directory is absent, `bands` exits 2 with the path and the
/// system's error, keeps the first band file's rendered text, and leaves the second band file's
/// directory absent and the third band file unwritten.
#[test]
fn a_failed_band_write_exits_2_and_keeps_the_files_written_before_it() {
    let scratch = Scratch::new("kani-command-bands-failed");
    let (top, rendered) = declared_top(&scratch, "top");
    for (at, (path, _)) in rendered.iter().enumerate() {
        if at != 1 {
            fs::create_dir_all(top.join(path).parent().expect("a parent"))
                .expect("the directory is made");
        }
    }
    let missing = top.join(&rendered[1].0);
    let (code, out, err) = ran(&top, &words(&["bands"]));
    assert_eq!(
        (code, out, String::from_utf8_lossy(&err).into_owned()),
        (
            2,
            Vec::new(),
            format!(
                "judge-kani: {}: No such file or directory (os error 2)\n",
                missing.display()
            )
        )
    );
    assert_eq!(
        fs::read_to_string(top.join(&rendered[0].0)).expect("the first band file reads"),
        rendered[0].1
    );
    assert!(
        !missing.parent().expect("a parent").exists(),
        "a directory was made"
    );
    assert!(
        !top.join(&rendered[2].0).exists(),
        "a later band file was written"
    );
}

fn judge_args(evidence: &Path, scratch: &Scratch) -> Vec<OsString> {
    let mut args = words(&["judge", "--profile", "pr", "--revision", REVISION]);
    for (name, path) in [
        ("--evidence", evidence.to_owned()),
        ("--kani-home", scratch.0.join("home")),
        ("--cargo-kani", scratch.0.join("cargo-kani")),
    ] {
        args.push(name.into());
        args.push(path.into_os_string());
    }
    args
}

/// `judge` on an evidence directory without an identity writes `report.json` and `receipt.json`,
/// prints the report as one sorted line, exits with the report's code and writes its reason on
/// standard error; the receipt binds the SHA-256 of the written report's bytes.
#[test]
fn judge_writes_the_report_and_a_receipt_that_binds_its_bytes() {
    let scratch = Scratch::new("kani-command-judge");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let (code, out, err) = ran(&checkout(), &judge_args(&evidence, &scratch));
    let written = fs::read(evidence.join("report.json")).expect("the report is written");
    let report = read_json(&evidence.join("report.json")).expect("the report reads");
    let receipt = read_json(&evidence.join("receipt.json")).expect("the receipt reads");
    let Some(Value::Integer(judged)) = lookup(&report, "code").expect("an object") else {
        panic!("the report holds a code");
    };
    let Some(Value::String(reason)) = lookup(&report, "reason").expect("an object") else {
        panic!("the refused report holds a reason");
    };
    assert_eq!(judged.to_string(), code.to_string());
    assert_ne!(code, 0, "a judgment without an identity credits nothing");
    assert_eq!(
        out,
        format!("{}\n", json::line_sorted(&report)).into_bytes()
    );
    assert_eq!(
        String::from_utf8_lossy(&err),
        format!("judge-kani: {reason}\n")
    );
    let inputs = lookup(&receipt, "inputs")
        .expect("an object")
        .expect("the receipt's inputs");
    assert_eq!(
        lookup(inputs, "report.json").expect("an object"),
        Some(&Value::String(hexdigest(&written).as_str().into()))
    );
}

/// `judge` refuses a symbolic link at `report.json` before either write, and writes `report.json`
/// before refusing one at `receipt.json`; `judge` preserves each link and its target.
#[test]
fn a_link_at_the_report_or_the_receipt_is_refused_and_kept() {
    for (linked, other) in [
        ("report.json", "receipt.json"),
        ("receipt.json", "report.json"),
    ] {
        let scratch = Scratch::new("kani-command-linked");
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        let target = scratch.0.join("target");
        fs::write(&target, "held\n").expect("the target is written");
        symlink(&target, evidence.join(linked)).expect("the link is made");
        let (code, _, err) = ran(&checkout(), &judge_args(&evidence, &scratch));
        let err = String::from_utf8_lossy(&err).into_owned();
        assert_eq!(code, 2, "{linked}: {err}");
        assert!(
            err.starts_with("judge-kani: ") && err.ends_with('\n'),
            "{linked}: {err}"
        );
        assert_eq!(
            fs::read_link(evidence.join(linked)).expect("the link stands"),
            target
        );
        assert_eq!(
            fs::read_to_string(&target).expect("the target reads"),
            "held\n"
        );
        let written = fs::symlink_metadata(evidence.join(other)).map(|status| status.is_file());
        assert_eq!(
            written.ok(),
            (linked == "receipt.json").then_some(true),
            "{linked}"
        );
    }
}

/// `derive` prints one object of `report` and `receipt`, exits 0 for a refused judgment, and leaves
/// the evidence directory empty.
#[test]
fn derive_prints_the_pair_and_writes_no_file() {
    let scratch = Scratch::new("kani-command-derive");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let mut args = words(&[
        "derive",
        "--revision",
        REVISION,
        "--profile",
        "pr",
        "--evidence",
    ]);
    args.push(evidence.clone().into_os_string());
    let (code, out, err) = ran(&checkout(), &args);
    assert_eq!(
        (code, String::from_utf8_lossy(&err).into_owned()),
        (0, String::new())
    );
    let text = String::from_utf8(out).expect("the document is UTF-8");
    let document = json::parse(text.strip_suffix('\n').expect("one line")).expect("one object");
    let Value::Object(members) = &document else {
        panic!("the document is an object");
    };
    let keys: Vec<String> = members.iter().map(|(key, _)| key.to_string()).collect();
    assert_eq!(keys, ["receipt", "report"]);
    let report = lookup(&document, "report")
        .expect("an object")
        .expect("the report");
    assert_ne!(
        lookup(report, "code").expect("an object"),
        Some(&Value::Integer(0u64.into()))
    );
    assert!(
        names_in(&evidence).is_empty(),
        "derive wrote into the evidence directory"
    );
}

#[test]
fn a_refused_judgment_whose_pins_cannot_be_read_exits_2_with_no_document() {
    let scratch = Scratch::new("kani-command-pins");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    let pins = evidence.join("pins.txt");
    fs::write(&pins, "kani 0.68.0\n").expect("the pins are written");
    let mut args = words(&[
        "derive",
        "--revision",
        REVISION,
        "--profile",
        "pr",
        "--evidence",
    ]);
    args.push(evidence.clone().into_os_string());
    for mode in [0o644, 0o000] {
        fs::set_permissions(&pins, fs::Permissions::from_mode(mode)).expect("the mode is set");
        if mode == 0o000 && fs::read(&pins).is_ok() {
            return;
        }
        let (code, out, err) = ran(&checkout(), &args);
        let err = String::from_utf8_lossy(&err).into_owned();
        if mode == 0o644 {
            assert_eq!((code, err.as_str()), (0, ""));
            assert!(!out.is_empty());
            continue;
        }
        assert_eq!((code, out.is_empty()), (2, true), "{err}");
        assert!(
            err.starts_with("judge-kani: ") && err.contains("Permission denied"),
            "{err}"
        );
    }
}

/// When `pins.txt` is a socket, the receipt records an empty `provenance` array, and `judge`
/// writes its two documents and exits with the report's code.
#[test]
fn a_refused_judgment_with_a_socket_at_the_pins_writes_both_documents() {
    let scratch = Scratch::new("kani-command-socket");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    crate::genmc::case::tests::socket_at(&evidence.join("pins.txt"));
    let (code, out, err) = ran(&checkout(), &judge_args(&evidence, &scratch));
    let err = String::from_utf8_lossy(&err).into_owned();
    assert_eq!(code, 2, "{err}");
    assert!(!out.is_empty(), "{err}");
    assert_eq!(
        names_in(&evidence),
        ["pins.txt", "receipt.json", "report.json"]
    );
    let receipt = read_json(&evidence.join("receipt.json")).expect("the receipt reads");
    let tool = lookup(&receipt, "tool")
        .expect("an object")
        .expect("the receipt's tool");
    assert_eq!(
        lookup(tool, "provenance").expect("an object"),
        Some(&Value::Array(Vec::new()))
    );
}

/// `judge` writes `receipt.json` and `report.json` under the `--evidence` path that ends in the
/// byte 0xff, and the sibling spelled with U+FFFD in that place keeps its one file.
#[test]
fn an_evidence_path_outside_utf8_names_its_own_directory() {
    let scratch = Scratch::new("kani-command-bytes");
    let evidence = scratch
        .0
        .join(OsString::from_vec(b"evidence-\xff".to_vec()));
    let spelled = scratch.0.join("evidence-\u{fffd}");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    fs::create_dir(&spelled).expect("the sibling is made");
    fs::write(spelled.join("kept"), "kept\n").expect("the sibling's file is written");
    assert_eq!(evidence.as_os_str().as_bytes().last(), Some(&0xff));
    ran(&checkout(), &judge_args(&evidence, &scratch));
    assert_eq!(names_in(&evidence), ["receipt.json", "report.json"]);
    assert_eq!(names_in(&spelled), ["kept"]);
}

const FILE_SIZE_STARTED: &str = "KESTRIKE_KANI_FILE_SIZE_STARTED";
const FILE_SIZE_OUT: &str = "KESTRIKE_KANI_FILE_SIZE_OUT";
const FILE_SIZE_ARM: &str = "KESTRIKE_KANI_FILE_SIZE_ARM";
const FILE_SIZE_CASE: &str = "the_root_exits_120_past_the_soft_file_size_limit_and_0_below_it";
/// `LENGTH` is the initial length of each arm's output file and the limited arm's soft file size
/// limit, in bytes.
const LENGTH: u16 = 4096;

/// `file_size_role` puts the file that [`FILE_SIZE_OUT`] names, opened for append, on standard
/// output, sets SIGXFSZ to its default action and unblocks it on this thread, and in the arm
/// `limited` lowers the soft file size limit to [`LENGTH`]. It then runs the tool table's
/// `judge-kani -h` and ends the process via `_exit` with the tool's status, skipping the flush of
/// buffered output.
fn file_size_role() -> ! {
    let out = std::env::var_os(FILE_SIZE_OUT).expect("the role names its output file");
    let limited = std::env::var_os(FILE_SIZE_ARM).is_some_and(|arm| arm == "limited");
    let file = File::options()
        .append(true)
        .open(&out)
        .expect("the output file opens");
    let fd = std::os::fd::AsRawFd::as_raw_fd(&file);
    // SAFETY: `fd` is open for the life of `file`; `dup2` makes descriptor 1 a copy of it.
    assert_eq!(
        unsafe { libc::dup2(fd, libc::STDOUT_FILENO) },
        libc::STDOUT_FILENO
    );
    // SAFETY: `SIG_DFL` selects the default signal action, `set` is a local set that
    // `sigemptyset` initializes before `sigaddset` and `pthread_sigmask` read it, and `setrlimit`
    // reads the local `core`.
    unsafe {
        let core = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        assert_eq!(libc::setrlimit(libc::RLIMIT_CORE, &core), 0);
        assert_ne!(libc::signal(libc::SIGXFSZ, libc::SIG_DFL), libc::SIG_ERR);
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGXFSZ);
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut()),
            0
        );
    }
    if limited {
        let mut limits = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit` writes the local `limits`, and `setrlimit` reads it to set the
        // process's `RLIMIT_FSIZE`.
        unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &mut limits), 0);
            limits.rlim_cur = libc::rlim_t::from(LENGTH);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limits), 0);
        }
    }
    let entry = crate::tools::entry(crate::tools::judge_kani::NAME).expect("the tool is listed");
    let code = entry(&checkout(), &words(&["-h"]));
    // SAFETY: `_exit` ends the process with `code` as its status and skips the flush of buffered
    // output.
    unsafe { libc::_exit(i32::from(code)) }
}

/// Each arm restarts this executable as [`file_size_role`] over a file of [`LENGTH`] zero bytes.
/// Under a soft file size limit of `LENGTH` the root exits 120, the file keeps its length, and
/// standard error names `standard output` with the system's text for `EFBIG`. Under the test
/// process's own limit the root exits 0 with an empty standard error, and the help follows the
/// file's zero bytes. An arm that a signal ends fails the case and names the signal.
#[test]
fn the_root_exits_120_past_the_soft_file_size_limit_and_0_below_it() {
    if started_again(FILE_SIZE_STARTED).is_some() {
        file_size_role();
    }
    let mut bounds = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the process's file size limits into the local `bounds`.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut bounds) },
        0
    );
    assert!(
        bounds.rlim_cur == libc::RLIM_INFINITY
            || bounds.rlim_cur >= libc::rlim_t::from(LENGTH) + (1 << 16),
        "the soft file size limit of {} bytes leaves the control arm no room",
        bounds.rlim_cur
    );
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::"
        + FILE_SIZE_CASE;
    let scratch = Scratch::new("kani-command-file-size");
    for arm in ["limited", "control"] {
        let out = scratch.0.join(arm);
        File::create_new(&out)
            .and_then(|file| file.set_len(u64::from(LENGTH)))
            .expect("the output file is made");
        let mut started = Started::new(std::env::current_exe().expect("the test executable"));
        started
            .args([name.as_str(), "--exact", "--test-threads=1"])
            .current_dir(&scratch.0)
            .env(FILE_SIZE_OUT, &out)
            .env(FILE_SIZE_ARM, arm);
        let start = Start::of(&mut started, FILE_SIZE_STARTED);
        let output = bounded(started, Duration::from_secs(120));
        start.expect_taken();
        let err = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.signal(), None, "{arm}: {}", output.status);
        let written = fs::read(&out).expect("the output file reads");
        let at = usize::from(LENGTH);
        if arm == "limited" {
            assert_eq!(output.status.code(), Some(120), "{err}");
            assert!(
                err.ends_with("judge-kani: standard output: File too large (os error 27)\n"),
                "{err}"
            );
            assert_eq!(written.len(), at);
        } else {
            assert_eq!(output.status.code(), Some(0), "{err}");
            assert_eq!(&written[at..], HELP.as_bytes());
        }
        assert!(written[..at].iter().all(|&byte| byte == 0));
    }
}

#[test]
fn the_file_size_role_runs_only_with_the_token_of_its_start() {
    runs_its_own_rows(
        module_path!(),
        FILE_SIZE_CASE,
        FILE_SIZE_STARTED,
        &[FILE_SIZE_OUT, FILE_SIZE_ARM],
        2,
    );
}
