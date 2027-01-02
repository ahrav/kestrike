#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! The built tool `measure-raw-pair`: each exit status of a run with what the run writes.
//!
//! Three cases run `lines` on a made pair of samples files in a child with SIGXFSZ unblocked at its default
//! action, each once over the pair whose volume's file holds both readings of the statistics page at every
//! part and once over the pair whose volume's file holds no page line. In the first, standard error is a
//! file at a soft file size limit: the tool's entry
//! has caught SIGXFSZ, so each note's write returns `EFBIG` and is passed over, and the command exits 0 with
//! the seven lines of a run of the same words whose standard error takes its notes, twelve for the first
//! pair and thirteen for the second, each of whose seven lines carries the mark `no_page_lines`. In the
//! second the limit is fewer bytes than the record holds: the record's write returns
//! `EFBIG`, and the command exits 3 with no line and the record's first bytes up to the limit. In the third
//! both streams are one file: under a limit that
//! holds the notes ahead of the lines and the lines, the file holds the seven lines whole, and with one open
//! for each stream the notes, the lines and the observations stand in turn, also where the child may open
//! three descriptors more and no further one. A fourth case hands the lines that the built tool prints of
//! each pair to the built tool `measure-compare`, for a workload of the kind `io2` and for one of the kind
//! `io2-served`: the comparison judges the lines of the pair with its page lines, at exit 1, and turns
//! away the lines of the pair without them, by the mark.

use std::fs;
use std::io;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::measure::sha256;
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::tools::measure_raw_pair::USAGE;
use kestrike_tools::tools::measure_raw_pair::plan;
use kestrike_tools::tools::measure_raw_pair::schedule::Schedule;

use crate::hit_gate::{LIMIT as FULL, sized};
use crate::paths::tests::Scratch;
use crate::pre_push_checks::file_size::{soft_file_size_at_least, started};
use crate::pre_push_checks::push::top;
use crate::raw_page_support::page_lines;
use crate::restart::{bounded, bounded_started, waitable};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary on the made pair.
const WITHIN: Duration = Duration::from_secs(120);
/// `LIMIT` is the soft file size limit of the record's case, in bytes: fewer than the record holds.
const LIMIT: u64 = 64;

/// A reference in the file's form: a commit of 40 digits, one space, a patch set's digest of 64 and a
/// line feed. No case here reads a samples file as far as its comparison with the reference.
const REFERENCE: &str = "0123456789abcdef0123456789abcdef01234567 \
                         0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";

/// The made workload of the measure cases.
fn workload() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json")
}

fn tool(words: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("measure-raw-pair").args(words);
    command
}

/// The exit status, standard output and standard error of the tool started with `words`.
fn ran(words: &[&str]) -> (Option<i32>, String, String) {
    let output = tool(words).output().expect("the binary starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

/// `plan` exits 0 with the workload's eight figures on standard output and nothing on standard error.
#[test]
fn plan_prints_the_workload_s_eight_figures_and_exits_0() {
    let path = workload();
    let (status, out, err) = ran(&["plan", "--workload", path.to_str().unwrap()]);
    let plan = "object_bytes 4096 1048576
metadata_bytes 64 256
population_objects 8
volume_gib 1
concurrency 2
steady_s 2
saturation_s 1
raw_flush false
";
    assert_eq!((status, out.as_str(), err.as_str()), (Some(0), plan, ""));
}

/// The four values an order passes `lines` for the kind's value rules.
const GIVEN: [&str; 8] = [
    "--sustained-bits-per-s",
    "3750000000",
    "--peak-bits-per-s",
    "15000000000",
    "--share",
    "1/20",
    "--rule",
    "regime-by-counter-and-tenths",
];

/// A command line of another form exits 2 with the usage on standard error and standard output empty: among
/// them a call of `lines` that names its three files and the four values and lacks the reference, and one
/// that names the three files and the reference and lacks the four values.
#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    let path = workload();
    let path = path.to_str().unwrap();
    let files = [
        "lines",
        "--workload",
        path,
        "--volume",
        path,
        "--wire",
        path,
    ];
    let unreferenced = [&files[..], &GIVEN].concat();
    for words in [
        &[][..],
        &["plan"],
        &["tape", "--workload", path],
        &["lines", "--workload", path],
        &["lines", "--workload", path, "--volume", path],
        &["lines", "--volume", path, "--wire", path],
        &unreferenced,
        &[
            "lines",
            "--workload",
            path,
            "--volume",
            path,
            "--wire",
            path,
            "--reference",
            path,
        ],
        &["plan", "--workload", path, "--seed", "6"],
        &["plan", "--workload", path, "--workload", path],
    ] {
        let (status, out, err) = ran(words);
        assert_eq!((status, out.as_str()), (Some(2), ""), "{words:?}");
        assert!(
            err.starts_with("measure-raw-pair: ") && err.ends_with(&format!("{USAGE}\n")),
            "{words:?}: {err}"
        );
    }
}

/// A workload file that is absent or reads as no workload exits 1 with one sentence that names its path and
/// standard output empty.
#[test]
fn a_workload_file_unread_or_refused_exits_1_with_no_output() {
    let absent = top().join("crates/kestrike-tools/tests/measure/absent.json");
    let refused = top().join("crates/kestrike-tools/tests/measure/samples.jsonl");
    for path in [absent, refused] {
        let (status, out, err) = ran(&["plan", "--workload", path.to_str().unwrap()]);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{path:?}");
        let named = format!("measure-raw-pair: {path:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
    }
}

/// `lines` with a samples file that is absent, or that is no raw samples file of the workload, exits 1 with one
/// sentence that names the file, standard output empty and no record created, under a reference in the file's
/// form: the scratch directory holds the case's reference alone behind the two runs, and is removed as an
/// empty directory once the case has removed that file.
#[test]
fn a_samples_file_unread_or_refused_exits_1_with_no_output_and_no_record() {
    let path = workload();
    let path = path.to_str().unwrap();
    let scratch = crate::pre_push_checks::push::fresh(
        crate::scratch_support::scratch_root(),
        "measure-raw-pair-",
    );
    let record = scratch.join("record.json");
    let absent = scratch.join("absent.samples");
    let reference = scratch.join("reference");
    fs::write(&reference, REFERENCE).expect("the reference is written");
    for samples in [absent.to_str().unwrap(), path] {
        let files = [
            "lines",
            "--workload",
            path,
            "--volume",
            samples,
            "--wire",
            samples,
            "--reference",
            reference.to_str().unwrap(),
            "--record",
            record.to_str().unwrap(),
        ];
        let words = [&files[..], &GIVEN].concat();
        let (status, out, err) = ran(&words);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{samples}");
        let named = format!("measure-raw-pair: {samples:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
        assert!(!record.exists(), "no record for a refused input");
    }
    fs::remove_file(&reference).expect("the reference is removed");
    fs::remove_dir(&scratch).expect("the scratch directory holds no entry and is removed");
}

/// `lines` with a reference that is absent, or that is of another form than the file's, exits 1 with one
/// sentence that names the reference's path, standard output empty and no record created. The reference is
/// read ahead of the samples files, which here are no samples files: the sentence names neither. The scratch
/// directory holds the reference of another form alone behind the two runs.
#[test]
fn a_reference_unread_or_of_another_form_exits_1_with_no_output_and_no_record() {
    let path = workload();
    let path = path.to_str().unwrap();
    let scratch = crate::pre_push_checks::push::fresh(
        crate::scratch_support::scratch_root(),
        "measure-raw-pair-",
    );
    let record = scratch.join("record.json");
    let absent = scratch.join("absent.reference");
    // The form's line without its line feed.
    let other = scratch.join("reference");
    fs::write(&other, REFERENCE.trim_end()).expect("the reference is written");
    for reference in [&absent, &other] {
        let reference = reference.to_str().unwrap();
        let files = [
            "lines",
            "--workload",
            path,
            "--volume",
            path,
            "--wire",
            path,
            "--reference",
            reference,
            "--record",
            record.to_str().unwrap(),
        ];
        let words = [&files[..], &GIVEN].concat();
        let (status, out, err) = ran(&words);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{reference}");
        let named = format!("measure-raw-pair: {reference:?}: ");
        assert!(err.starts_with(&named) && err.lines().count() == 1, "{err}");
        assert!(!record.exists(), "no record for a refused reference");
    }
    fs::remove_file(&other).expect("the reference is removed");
    fs::remove_dir(&scratch).expect("the scratch directory holds no entry and is removed");
}

/// A standard output that takes no write exits 3 with a sentence, and the file it was opened on keeps its
/// bytes.
#[test]
fn a_standard_output_open_for_reading_alone_exits_3() {
    let path = workload();
    let before = fs::read(&path).expect("the workload file reads");
    let unwritable = fs::File::open(&path).expect("the workload file opens");
    let mut command = tool(&["plan", "--workload", path.to_str().unwrap()]);
    command.stdout(Stdio::from(unwritable));
    let output = command.output().expect("the binary starts");
    assert_eq!(output.status.code(), Some(3));
    let err = String::from_utf8(output.stderr).expect("the tool writes UTF-8");
    assert!(err.contains("the output is not written whole"), "{err}");
    assert_eq!(fs::read(&path).expect("the workload file reads"), before);
}

/// The workload of the made pair of samples files: four classes, 500 requests a second over the 6 seconds of
/// the open part, and rate parts at depth 4 over one second.
const PAIR_WORKLOAD: &str = r#"{"kind":"io2","inputs":[],"sizes":{"object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"volume_gib":1,"population_objects":64,"keys":"uniform"},"rates":{"concurrency":4,"requests_per_second":500,"miss_share":0.25,"raw_flush":false},"durations":{"steady_s":6,"saturation_s":1,"restart_span_s":2,"refill_cap_s":1},"seeds":[3,5]}"#;
/// The kind of [`PAIR_WORKLOAD`], as the workload's text opens with it.
const PAIR_KIND: &str = r#"{"kind":"io2","#;
/// The seed of the made pair's tape.
const SEED: u64 = 3;
/// The commit the made pair names and the digest of the patch set it states, which its reference holds.
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const PATCHES: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// A raw samples file of the workload `made`, [`PAIR_WORKLOAD`] or that text under another kind, and
/// [`SEED`] in the form the raw cases write, the volume's or,
/// for `wire`, the wire's: the header, which names the workload's kind, its digest and the digests of its
/// plan and of its tape; the open part, one row for each row of the tape's steady span, started
/// 2 microseconds behind its intended send and ended a span of its operation and class behind that send; and
/// the four rate parts, 10 microseconds apart, each with its rows over its one second. The wire's rows stand
/// at equal gaps, each in flight for half its gap. The volume's start in batches of the part's depth, as the
/// raw volume case starts them: a batch starts where its first row stands at equal gaps and is in flight for
/// half of its rows' gaps. For `paged` the volume's file holds both readings of the volume's statistics page
/// at every part, each one that returned a page, in the form and at the stamps of the fixture of the tool's
/// own cases: the open reading asked 6 microseconds and returned 5 ahead of the part's begin, the close
/// reading asked 1 microsecond and returned 2 behind its end, under the sequence numbers 1, 2 and on in the
/// file's order. Otherwise the volume's file holds no page line, as the wire's file holds none for either
/// word.
fn samples(made: &str, wire: bool, paged: bool) -> String {
    let workload = Workload::read(made.as_bytes()).expect("the workload reads");
    let schedule = Schedule::of(&workload, SEED).expect("the workload's tape is built");
    let paged = paged && !wire;
    let (half, names, ops) = match wire {
        false => (
            "volume",
            ["read-1", "read", "write-1", "write"],
            ["read", "write"],
        ),
        true => ("wire", ["hit-1", "hit", "fill-1", "fill"], ["hit", "fill"]),
    };
    let (facts, counters) = match wire {
        false => (
            r#""sector_bytes":512,"transfer_bytes":262144,"large_commands":1"#,
            "",
        ),
        true => (
            r#""data_datagrams":[2,2,30,1]"#,
            r#","counters":{"client":[0,0,0,0,0],"owner":[0,0,0,0,0]}"#,
        ),
    };
    let planned = sha256::hex(plan::text(&workload).as_bytes());
    let mut text = format!(
        "{{\"raw\":\"{half}\",\"kind\":\"{}\",\"seed\":{SEED},\"workload_sha256\":\"{}\",\"built_from\":\"{COMMIT}\",\"facts\":{{{facts},\"install_patches\":\"{PATCHES}\",\"commit_patches\":\"{PATCHES}\",\"plan_sha256\":\"{planned}\",\"tape_sha256\":\"{}\"}}}}\n",
        workload.kind(),
        schedule.workload_sha256(),
        schedule.tape_sha256()
    );
    // The readings of the volume's file, counted in the file's order.
    let mut sequence = 0;
    text.push_str(&reading(paged, "open", 1000 - 6, &mut sequence));
    text.push_str("{\"part\":\"open\",\"depth\":0,\"begin_us\":1000}\n");
    let (read_us, write_us, class_us) = match wire {
        false => (1000, 9000, 1000),
        true => (100, 5000, 2000),
    };
    for entry in schedule.open() {
        let intended = 1000 + entry.offset_us;
        let span = match entry.above {
            true => write_us,
            false => read_us + class_us * u64::from(entry.class),
        };
        text.push_str(&format!(
            "[{intended},{},{},\"{}\",{},\"ok\"]\n",
            intended + 2,
            intended + span,
            ops[usize::from(entry.above)],
            entry.class
        ));
    }
    let mut end_us = 6_021_000;
    text.push_str(&format!("{{\"part\":\"open\",\"end_us\":{end_us}}}\n"));
    text.push_str(&reading(paged, "close", end_us + 1, &mut sequence));
    let rows: [u64; 4] = match wire {
        false => [250, 1000, 250, 400],
        true => [250, 500, 250, 800],
    };
    for (index, name) in names.into_iter().enumerate() {
        let (depth, classes) = match index {
            0 => (1, schedule.saturation()),
            1 => (workload.concurrency(), schedule.saturation()),
            2 => (1, schedule.load()),
            _ => (workload.concurrency(), schedule.load()),
        };
        let (begin_us, gap) = (end_us + 10, 1_000_000 / rows[index]);
        // The rows that start together: the part's depth on the volume, which divides its rows, and one on
        // the wire.
        let batch = if wire { 1 } else { depth };
        text.push_str(&reading(paged, "open", begin_us - 6, &mut sequence));
        text.push_str(&format!(
            "{{\"part\":\"{name}\",\"depth\":{depth},\"begin_us\":{begin_us}{counters}}}\n"
        ));
        for k in 0..rows[index] {
            let start = begin_us + k / batch * batch * gap;
            let class = classes[usize::try_from(k).expect("a row's place") % classes.len()];
            text.push_str(&format!(
                "[{start},{start},{},\"{}\",{class},\"ok\"]\n",
                start + batch * gap / 2,
                ops[index / 2]
            ));
        }
        end_us = begin_us + 1_000_000;
        text.push_str(&format!(
            "{{\"part\":\"{name}\",\"end_us\":{end_us}{counters}}}\n"
        ));
        text.push_str(&reading(paged, "close", end_us + 1, &mut sequence));
    }
    text
}

/// The three lines of one reading of the volume's statistics page that returned a page, `at` a part's `open`
/// or `close`, as [`page_lines`] writes them for the tool's own cases as well: the request at `asked_us`,
/// the return a microsecond behind it and the sequence number that follows `sequence`, which the call
/// raises. A file that is not `paged` holds no page line: for it the reading is no line and raises no
/// number.
fn reading(paged: bool, at: &str, asked_us: u64, sequence: &mut u64) -> String {
    if !paged {
        return String::new();
    }
    *sequence += 1;
    page_lines(at, (asked_us, asked_us + 1, *sequence))
}

/// The two forms of the made pair's volume's file: whether it holds its page lines, and the count of the
/// sentences that a run of `lines` over the pair writes ahead of its lines. They are the two on the files'
/// rows and the reference and, for a file with no page line, the sentence that names the file, the missing
/// page lines and the mark.
const FORMS: [(bool, usize); 2] = [(true, 3), (false, 4)];

/// The end of a line that carries the mark of a volume's file with no page line: the one member of the
/// line's `members`, at the number 1, behind the line's `high`.
const MARK: &str = r#", "members": {"no_page_lines": 1}}"#;

/// A scratch directory with the made pair of the workload `made`, that workload and the reference the pair
/// meets, the volume's file with its page lines for `paged` and with none otherwise. It fails ahead of
/// its first file where the test process's soft file size limit is below the longer samples file.
fn planted(made: &str, paged: bool) -> Scratch {
    let pair = [samples(made, false, paged), samples(made, true, paged)];
    let longest = pair.iter().map(String::len).max().expect("two files");
    soft_file_size_at_least(u64::try_from(longest).expect("a length"));
    let scratch = Scratch::within(scratch_root(), "measure-raw-pair");
    let written = [
        ("workload.json", made),
        ("volume.samples", pair[0].as_str()),
        ("wire.samples", pair[1].as_str()),
        ("reference", &format!("{COMMIT} {PATCHES}\n")),
    ];
    for (name, text) in written {
        fs::write(scratch.0.join(name), text).expect("a file of the pair is written");
    }
    scratch
}

/// `lines` over the made pair of `scratch` under the four values `GIVEN`, with `--record` where `record`
/// names one.
fn lines(scratch: &Path, record: Option<&Path>) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(top())
        .args(["measure-raw-pair", "lines", "--workload"])
        .arg(scratch.join("workload.json"))
        .arg("--volume")
        .arg(scratch.join("volume.samples"))
        .arg("--wire")
        .arg(scratch.join("wire.samples"))
        .arg("--reference")
        .arg(scratch.join("reference"))
        .args(GIVEN);
    if let Some(record) = record {
        command.arg("--record").arg(record);
    }
    command
}

/// With standard error opened for append on a file of `FULL` bytes and that count as the child's soft file
/// size limit, no note finds room: the tool has caught SIGXFSZ, so each note's write returns `EFBIG` and is
/// passed over. The binary exits 0 and writes on standard output, a pipe, the seven `MEASURE` lines, byte
/// for byte the lines of the same words under the test process's own limit, whose standard error holds the
/// twelve notes, and thirteen for the pair whose volume's file holds no page line, each of whose seven
/// lines carries the mark where no line of the other pair does; the notes' file keeps its length. Both
/// children run with SIGXFSZ unblocked at its default
/// action, and the case fails and names the signal where one ends a run, as SIGXFSZ does at the first note
/// where the tool's entry leaves it at its default action. The case first holds the test process's own soft
/// file size limit to `FULL` bytes or more, the length it gives the notes' file itself.
#[test]
fn notes_past_the_file_size_limit_are_passed_over_and_the_seven_lines_are_written() {
    soft_file_size_at_least(FULL);
    for (paged, sentences) in FORMS {
        let scratch = planted(PAIR_WORKLOAD, paged);
        let mut control = lines(&scratch.0, None);
        started(&mut control, libc::SIG_DFL, None);
        let control = bounded(control, WITHIN);
        let (status, notes) = (control.status, String::from_utf8_lossy(&control.stderr));
        assert_eq!((status.signal(), status.code()), (None, Some(0)), "{notes}");
        let said = notes
            .lines()
            .filter(|line| line.starts_with("measure-raw-pair: "));
        let written = sentences + 9;
        assert_eq!(
            (said.count(), notes.lines().count()),
            (written, written),
            "{notes}"
        );
        let printed = String::from_utf8(control.stdout).expect("the lines are UTF-8");
        let measured = printed.lines().filter(|line| line.starts_with("MEASURE {"));
        assert_eq!(
            (measured.count(), printed.lines().count()),
            (7, 7),
            "{printed}"
        );
        let marked = printed.lines().filter(|line| line.ends_with(MARK));
        assert_eq!(marked.count(), if paged { 0 } else { 7 }, "{printed}");

        let full = scratch.0.join("notes");
        let mut limited = lines(&scratch.0, None);
        limited
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(sized(&full));
        started(&mut limited, libc::SIG_DFL, Some(FULL));
        waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
        let limited = bounded_started(limited.spawn().expect("the run starts"), WITHIN);
        let status = limited.status;
        assert_eq!(status.signal(), None, "a signal ended the run: {status}");
        assert_eq!(
            (status.code(), String::from_utf8_lossy(&limited.stdout)),
            (Some(0), printed.as_str().into())
        );
        let kept = fs::metadata(&full).expect("the notes' file's length reads");
        assert_eq!(kept.len(), FULL, "no note is written");
    }
}

/// Under a soft file size limit of `LIMIT` bytes in the child, fewer than the record holds, the record's
/// write stops at the limit: the tool has caught SIGXFSZ, so the write returns `EFBIG`, and the binary exits
/// 3 with standard output empty. The control is a run of the same words over the same pair under the test
/// process's own limit, which exits 0 with the whole record: standard error of the limited run is the
/// control's sentences ahead of the record, three or, for the pair whose volume's file holds no page line,
/// four, then the sentence that the record is not written whole with the system's text for `EFBIG`, then
/// the control's nine observations, each line by its text. The record stands in part: its bytes are the
/// first `LIMIT` bytes of the control's record, so a writer that leaves an empty file, or another text
/// than the record's beginning, fails the case.
/// The child runs with SIGXFSZ unblocked at its default action and both streams on pipes, and the case
/// fails and names the signal where one ends the run.
#[test]
fn a_record_past_the_file_size_limit_exits_3_with_no_line() {
    for (paged, sentences) in FORMS {
        let scratch = planted(PAIR_WORKLOAD, paged);
        let whole = scratch.0.join("whole.json");
        let mut control = lines(&scratch.0, Some(&whole));
        started(&mut control, libc::SIG_DFL, None);
        let control = bounded(control, WITHIN);
        assert_eq!(control.status.code(), Some(0), "{}", control.status);
        let whole = fs::read(&whole).expect("the control's record stands");
        let limit = usize::try_from(LIMIT).expect("a length");
        assert!(whole.len() > limit, "the record holds more than the limit");
        let said = String::from_utf8(control.stderr).expect("the sentences are UTF-8");
        assert_eq!(said.lines().count(), sentences + 9, "{said}");
        let record = scratch.0.join("record.json");
        let mut command = lines(&scratch.0, Some(&record));
        started(&mut command, libc::SIG_DFL, Some(LIMIT));
        let output = bounded(command, WITHIN);
        let status = output.status;
        assert_eq!(status.signal(), None, "a signal ended the run: {status}");
        let notes = String::from_utf8_lossy(&output.stderr);
        assert_eq!(
            (status.code(), output.stdout.as_slice()),
            (Some(3), &b""[..]),
            "{notes}"
        );
        let unwritten = format!(
            "measure-raw-pair: {record:?}: the record is not written whole: File too large (os error 27)"
        );
        let ahead = said.lines().take(sentences);
        let behind = said.lines().skip(sentences);
        let expected: Vec<&str> = ahead.chain([unwritten.as_str()]).chain(behind).collect();
        assert_eq!(notes.lines().collect::<Vec<_>>(), expected, "{notes}");
        let kept = fs::read(&record).expect("the record stands in part");
        assert_eq!(
            kept,
            whole[..limit],
            "the record's first bytes up to the limit"
        );
    }
}

/// With both streams on one file, one open file description for the two, and a soft file size limit of the
/// bytes of the notes ahead of the lines and of the seven lines, the binary exits 0 and the file holds those
/// notes and the seven lines whole: the observations, the arrival's form and the slot time, are written
/// behind the lines, find no room and are passed over. The notes and the lines are those of a run of the
/// same words with each stream on a pipe of its own, the notes being its sentences that are no observation.
/// A command that writes an observation ahead of the lines fills the file with it, and the lines' write
/// returns `EFBIG`: exit 3 with no line.
///
/// With one open of the file for each stream, each at an offset of its own, and no limit, the file holds the
/// notes, the seven lines and the observations in turn, each whole: the lines are written behind what
/// standard error holds there, and the observations behind the lines. A command that writes the lines at
/// standard output's own offset writes them over the notes, and one that writes an observation at standard
/// error's own offset writes it over the lines.
///
/// With one open for each stream and a soft limit of three open descriptors beyond the child's three
/// streams, the file holds the same three in turn: the tool compares the two streams once, behind its
/// reads, and writes the lines through that pair. A command that takes a duplicate of each stream at each
/// comparison and compares once more at the lines' write finds one descriptor free where it asks for two,
/// takes the streams for two files and writes the lines at standard output's own offset, over the notes,
/// at exit 0.
///
/// With a limit of two descriptors beyond the three streams, as many as the run's reads hold at once, and
/// `--record`, the file holds the same three in turn and the record stands, byte for byte the record of a
/// run of the same words with each stream on a pipe of its own and no such limit: the comparison reads the
/// two
/// streams through their own descriptors and takes none, so the record's open finds one free. A command
/// that holds a duplicate of each stream from the comparison on leaves none for the record, which is then
/// not created: exit 1.
#[test]
fn one_file_under_both_streams_holds_the_seven_lines_whole_and_the_observations_behind_them() {
    for (paged, sentences) in FORMS {
        let scratch = planted(PAIR_WORKLOAD, paged);
        let mut apart = lines(&scratch.0, None);
        started(&mut apart, libc::SIG_DFL, None);
        let apart = bounded(apart, WITHIN);
        assert_eq!(apart.status.code(), Some(0), "{}", apart.status);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
        let (out, err) = (text(apart.stdout), text(apart.stderr));
        let observed = |line: &&str| {
            let named = |word: &str| line.starts_with(&format!("measure-raw-pair: {word}: "));
            named("arrival") || named("slots")
        };
        let (reading, notes): (Vec<&str>, Vec<&str>) =
            err.split_inclusive('\n').partition(observed);
        let (notes, reading) = (notes.concat(), reading.concat());
        let counts = [&out, &notes, &reading].map(|text| text.lines().count());
        assert_eq!(counts, [7, sentences, 9], "{err}");
        type Limits = (Option<u64>, Option<libc::c_int>);
        type Both = [fs::File; 2];
        let run = |name: &str, [out, err]: Both, (bytes, free): Limits, record: Option<&Path>| {
            let mut command = lines(&scratch.0, record);
            command
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(err);
            started(&mut command, libc::SIG_DFL, bytes);
            if let Some(free) = free {
                free_descriptors(&mut command, free);
            }
            waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
            let output = bounded_started(command.spawn().expect("the run starts"), WITHIN);
            let status = output.status;
            assert_eq!(
                (status.signal(), status.code()),
                (None, Some(0)),
                "{name}: {status}"
            );
            fs::read_to_string(scratch.0.join(name)).expect("the file reads")
        };
        let on = |name: &str, both: Both, limits: Limits| run(name, both, limits, None);
        let bounded_log = fs::File::options()
            .append(true)
            .create_new(true)
            .open(scratch.0.join("bounded"))
            .expect("the file is made");
        let both = [
            bounded_log.try_clone().expect("the descriptor is copied"),
            bounded_log,
        ];
        let limit = u64::try_from(notes.len() + out.len()).expect("a length");
        assert_eq!(
            on("bounded", both, (Some(limit), None)),
            format!("{notes}{out}")
        );
        let opened = |name: &str| {
            [(); 2].map(|()| fs::File::create(scratch.0.join(name)).expect("the file opens"))
        };
        let turned = format!("{notes}{out}{reading}");
        assert_eq!(on("apart", opened("apart"), (None, None)), turned);
        assert_eq!(on("few", opened("few"), (None, Some(3))), turned);
        let record = scratch.0.join("record.json");
        let fewest = run("fewest", opened("fewest"), (None, Some(2)), Some(&*record));
        assert_eq!(fewest, turned);
        let control = scratch.0.join("control.json");
        let mut unlimited = lines(&scratch.0, Some(&*control));
        started(&mut unlimited, libc::SIG_DFL, None);
        let unlimited = bounded(unlimited, WITHIN);
        assert_eq!(unlimited.status.code(), Some(0), "{}", unlimited.status);
        let stands = fs::read_to_string(&record).expect("the record stands");
        let whole = fs::read_to_string(&control).expect("the control's record stands");
        let opening = "{\"kind\":\"io2\",\"volume\":";
        assert!(
            whole.starts_with(opening) && whole.ends_with("}\n"),
            "{whole}"
        );
        assert_eq!(stands, whole, "the record holds its text");
    }
}

/// The built tool `measure-compare rows` over the lines that the built tool `measure-raw-pair lines` prints
/// of a made pair, against the record and the targets file of the comparison's own cases, each under the
/// pair's kind. The case runs for the made workload, of the kind `io2`, and for the same workload under the
/// kind `io2-served`, where each header names that kind and the digests of that workload, of its plan and
/// of its tape.
///
/// The pair whose volume's file holds both readings of the statistics page at every part gives seven lines
/// of its kind, none with `members`. The comparison judges them: it prints a `COMPARE` line for each of the
/// record's two rows, `hit-latency-p50` and `hit-throughput`, with the value that the pair's line of that
/// target states and the word `worse`, since the made pair's figures stand further from the fixture
/// record's than its noise floors; its closing line counts two rows, both `worse`; it notes the five lines
/// whose target the record lacks, each by its target; and it exits 1. The pair whose volume's file holds
/// no page line gives the same seven lines, each with the
/// mark as its one member and no other byte changed, and the comparison turns their file away at its first
/// line, by the mark: status 1, standard output empty and one sentence that names the file.
///
/// The comparison turns an input away for the member on one line alone. The unmarked lines
/// with the mark on the second line alone, whose target the record lacks, are turned away at line 2, and
/// the same lines with a member of the mark's name at the number 0 on the first line at line 1.
///
/// It turns away lines that end inside a line as well. The tool writes the lines of the pair without
/// page lines once more, into a file, under a soft file size limit in the child that ends ten bytes into
/// the second line and under one that ends ten bytes into the first: it exits 3, and the file holds the
/// lines' first bytes up to the limit. The comparison turns the first file away at its whole first line,
/// by the mark, and the second at line 1 as no `MEASURE` line.
///
/// The case holds the tool's answer to its seven targets in their order and to the test process's soft
/// file size limit ahead of writing it into a file of its own. It rejects a tool that marks no line of
/// such a file, one that marks the lines of the kind `io2`
/// alone, a comparison whose refused marks are the pair program's two alone, a comparison that
/// passes over a line it cannot read, one that reads a mark on the lines of the record's targets alone,
/// one that reads a member at the number 0 as no member, and one that exits 0 behind a report whose rows
/// read `worse`.
#[test]
fn the_comparison_turns_away_the_lines_of_a_volume_s_file_with_no_page_line() {
    let served = PAIR_WORKLOAD.replacen(PAIR_KIND, r#"{"kind":"io2-served","#, 1);
    assert_ne!(served, PAIR_WORKLOAD, "the workload under its second kind");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/measure_compare");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
    // The kind's seven targets in the order of the lines, and the two among them that the comparison's
    // fixture record holds, each with its direction.
    let targets = [
        "hit-latency-p50",
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
        "hit-throughput",
        "fill-throughput",
    ];
    let recorded = [("hit-latency-p50", "below"), ("hit-throughput", "above")];
    let carried = |line: usize| format!("line {line}: carries the mark no_page_lines");
    for (kind, made) in [("io2", PAIR_WORKLOAD), ("io2-served", served.as_str())] {
        let mut unmarked = String::new();
        for paged in [true, false] {
            let scratch = planted(made, paged);
            let printed = bounded(lines(&scratch.0, None), WITHIN);
            assert_eq!(printed.status.code(), Some(0), "{kind}, {paged}");
            let printed = text(printed.stdout);
            let opening =
                |target: &str| format!("MEASURE {{\"target\": \"{kind}.{target}\", \"value\": ");
            assert!(
                printed.lines().count() == 7
                    && printed.ends_with('\n')
                    && printed
                        .lines()
                        .zip(targets)
                        .all(|(line, target)| line.starts_with(&opening(target))),
                "{printed}"
            );
            soft_file_size_at_least(u64::try_from(printed.len()).expect("a length"));
            let file = scratch.0.join("lines");
            fs::write(&file, &printed).expect("the lines are written");
            // The comparison's fixtures are of the kind `io2-served`, which stands in them as that text.
            for name in ["baseline.json", "targets.json"] {
                let held = fs::read_to_string(fixtures.join(name)).expect("the fixture reads");
                let held = held.replace("io2-served", kind);
                fs::write(scratch.0.join(name), held).expect("the fixture is written");
            }
            let compared = |file: &Path| {
                let mut compare = Command::new(BINARY);
                compare
                    .arg(top())
                    .args(["measure-compare", "rows", "--lines"]);
                compare.arg(file).arg("--baseline");
                compare
                    .arg(scratch.0.join("baseline.json"))
                    .arg("--targets");
                compare.arg(scratch.0.join("targets.json"));
                let compared = bounded(compare, WITHIN);
                (
                    compared.status.code(),
                    text(compared.stdout),
                    text(compared.stderr),
                )
            };
            let refused = |file: &Path, reason: &str| {
                let sentence = format!("measure-compare: {}: {reason}\n", file.display());
                (Some(1), String::new(), sentence)
            };
            let (status, out, err) = compared(&file);
            if paged {
                assert!(!printed.contains("members"), "{printed}");
                // The value that the printed line of `target` states, as its token.
                let value = |target: &str| {
                    let opening = opening(target);
                    let line = printed.lines().find(|line| line.starts_with(&opening));
                    let rest = &line.expect("the target's line")[opening.len()..];
                    let (value, _) = rest.split_once(',').expect("a value ahead of its low");
                    value.to_owned()
                };
                let rows: Vec<&str> = out.lines().collect();
                let [first, second, closing] = rows[..] else {
                    panic!(
                        "{kind}: the comparison prints two rows and its closing line: {out}{err}"
                    );
                };
                for (row, (target, direction)) in [first, second].into_iter().zip(recorded) {
                    let judged = format!(
                        "COMPARE {{\"target\": \"{kind}.{target}\", \"direction\": \"{direction}\", \
                         \"value\": {}, ",
                        value(target)
                    );
                    assert!(
                        row.starts_with(&judged) && row.ends_with(", \"word\": \"worse\"}"),
                        "{row}"
                    );
                }
                assert_eq!(
                    closing,
                    "COMPARED {\"rows\": 2, \"clear\": 0, \"worse\": 2, \"no_line\": 0, \
                     \"no_target\": 0, \"head_lead\": 0}"
                );
                let extra = targets
                    .iter()
                    .filter(|target| recorded.iter().all(|(held, _)| held != *target));
                let notes: String = extra
                    .map(|target| {
                        format!(
                            "measure-compare: note: the record holds no row for {kind}.{target}\n"
                        )
                    })
                    .collect();
                assert_eq!(notes.lines().count(), 5);
                assert_eq!(err, notes, "{kind}: the five targets that the record lacks");
                assert_eq!(
                    status,
                    Some(1),
                    "{kind}: both rows of the record read worse"
                );
                // The member on one line of these seven: at the number 1 on the second line alone, whose
                // target the record lacks, and at the number 0 on the first line.
                for (line, number) in [(2, 1), (1, 0)] {
                    let named = printed.lines().enumerate().map(|(at, text)| {
                        let body = text.strip_suffix('}').expect("a line ends its object");
                        match at + 1 == line {
                            true => {
                                format!("{body}, \"members\": {{\"no_page_lines\": {number}}}}}\n")
                            }
                            false => format!("{text}\n"),
                        }
                    });
                    let file = scratch.0.join(format!("named-{line}"));
                    fs::write(&file, named.collect::<String>()).expect("the lines are written");
                    assert_eq!(
                        compared(&file),
                        refused(&file, &carried(line)),
                        "{kind}, line {line}"
                    );
                }
                unmarked = printed;
            } else {
                let marked = |line: &str| {
                    let body = line.strip_suffix('}').expect("a line ends its object");
                    format!("{body}{MARK}\n")
                };
                let expected: String = unmarked.lines().map(marked).collect();
                assert_eq!(printed, expected, "{kind}: each line with the mark alone");
                let marked = carried(1);
                let marked = marked.as_str();
                assert_eq!((status, out, err), refused(&file, marked), "{kind}");
                let first = printed.lines().next().expect("a line").len() + 1;
                for (bytes, reason) in [(first + 10, marked), (10, "line 1: is no MEASURE line")] {
                    let cut = scratch.0.join(format!("cut-{bytes}"));
                    let mut command = lines(&scratch.0, None);
                    command
                        .process_group(0)
                        .stdin(Stdio::null())
                        .stdout(fs::File::create(&cut).expect("the file opens"))
                        .stderr(Stdio::piped());
                    let limit = u64::try_from(bytes).expect("a length");
                    started(&mut command, libc::SIG_DFL, Some(limit));
                    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
                    let ended = bounded_started(command.spawn().expect("the run starts"), WITHIN);
                    let status = ended.status;
                    assert_eq!(
                        (status.signal(), status.code()),
                        (None, Some(3)),
                        "{status}"
                    );
                    let held = fs::read_to_string(&cut).expect("the cut lines read");
                    assert_eq!(held, printed[..bytes], "{kind}: the lines up to the limit");
                    assert_eq!(compared(&cut), refused(&cut, reason), "{kind}, {bytes}");
                }
            }
        }
    }
}

/// The child starts with `free` descriptor numbers free below its soft limit on open descriptors, which the
/// hook sets to 3 and `free`: it asks `FD_CLOEXEC` for each number from 3 up to that limit, so a descriptor
/// the child inherits there is closed at `exec`, and the child holds its three streams and may open `free`
/// descriptors more.
fn free_descriptors(command: &mut Command, free: libc::c_int) {
    let soft = libc::rlim_t::try_from(3 + free).expect("a count of descriptors");
    // SAFETY: the hook runs in the forked child ahead of `exec`. It calls `getrlimit`, `fcntl` with integer
    // arguments and `setrlimit`, each a single system call that takes no lock and allocates nothing, on a
    // local `rlimit` and on the two numbers it captured, and `last_os_error` where a limit's call fails.
    unsafe {
        command.pre_exec(move || {
            let mut limit: libc::rlimit = std::mem::zeroed();
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            for descriptor in 3..3 + free {
                libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
            }
            limit.rlim_cur = soft;
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
