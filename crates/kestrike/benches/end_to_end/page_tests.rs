//! The cases of the children and of an answer's form: the raw volume case's lines and each
//! edge of the form, each reason of an ask with no answer, when a command runs and with which
//! words, and the end of each child. A case's command is a script in its scratch directory
//! that a child wrote, and its clock steps a millisecond at each reading.

use std::cell::Cell;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::client::Bound;
use super::page::{Children, WAIT_US, formed};
use super::program_tests::scratch;

/// A reading that returned a page, as its three lines, and one that gave none, as its one:
/// the literals of the measuring driver's own cases on the volume's page.
pub(super) const OPEN: [&str; 3] = [
    r#"{"page":"open","asked_us":7000100,"returned_us":7000180,"sequence":3,"read":{"ops":100,"bytes":409600,"time_us":5000},"write":{"ops":10,"bytes":40960,"time_us":700},"exceeded":{"volume_iops_us":1,"volume_throughput_us":2,"instance_iops_us":3,"instance_throughput_us":4}}"#,
    r#"{"page_read_latency":[[0,100,7],[100,200,93]]}"#,
    r#"{"page_write_latency":[[0,100,10]]}"#,
];
pub(super) const CLOSE: [&str; 1] = [
    r#"{"page":"close","state":"failed","failed":"the page command completed with the status word 0x0002"}"#,
];

/// The cases' command: it appends its two words as one line to the file `command.ran` beside
/// it, and then runs the shell text of the file named for its edge.
const COMMAND: &str = "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"$2\" >> \"$0.ran\"\n. \"$0.$1\"\n";

/// What each waiting child runs, as the program's text states it.
const WAITS: &str = r#"read -r go && exec "$0" "$@""#;

/// Writes the cases' command into `dir` with the shell text it runs at the open and at the
/// close, and returns its path. A child writes the command: `/bin/sh` creates a new file
/// beside the path and writes it, and this process gives it mode 0755 and its name. A file
/// that this process wrote itself is refused at its start with `Text file busy` while a copy
/// of the process, which another case forked during the write, holds its descriptor. The
/// measurement cell's writer of this form is not taken in by its path: the catalog guard's
/// attempt rule refuses a `path` that leads from this directory back into `src`.
pub(super) fn command(dir: &Path, open: &str, close: &str) -> PathBuf {
    for (edge, does) in [("open", open), ("close", close)] {
        fs::write(dir.join(format!("command.{edge}")), does).expect("the text of an edge");
    }
    let (path, staged) = (dir.join("command"), dir.join("command.staged"));
    let write = r#"set -C; printf %s "$1" > "$2""#;
    let mut writer = Command::new("/bin/sh");
    let written = writer
        .args(["-c", write, "sh", COMMAND])
        .arg(&staged)
        .status();
    assert!(written.is_ok_and(|written| written.success()), "the writer");
    fs::set_permissions(&staged, Permissions::from_mode(0o755)).expect("the command's mode");
    fs::rename(&staged, &path).expect("the command's name");
    path
}

/// The shell text that writes `lines`, each with its line feed.
pub(super) fn answers(lines: &[&str]) -> String {
    let quoted: Vec<String> = lines.iter().map(|line| format!("'{line}'")).collect();
    format!("printf '%s\\n' {}", quoted.join(" "))
}

/// The lines the runs of `command` left: the two words of each run, in the runs' order.
pub(super) fn runs(command: &Path) -> String {
    fs::read_to_string(command.with_added_extension("ran")).unwrap_or_default()
}

/// The number and the words of each process whose command line holds `dir`.
pub(super) fn living(dir: &Path) -> Vec<(u32, Vec<String>)> {
    let dir = dir.to_str().expect("a scratch path is UTF-8");
    let listed = fs::read_dir("/proc").expect("premise: /proc lists");
    let numbered = listed.flatten().filter_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        // A process that ended behind the listing reads as no line.
        let line = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let line = String::from_utf8_lossy(&line).into_owned();
        let words = line.split_terminator('\0').map(str::to_owned).collect();
        line.contains(dir).then_some((pid, words))
    });
    numbered.collect()
}

/// Whether the system holds no entry of any of `children`: each ended and was reaped.
pub(super) fn gone(children: &[(u32, Vec<String>)]) -> bool {
    let stands = |(pid, _): &(u32, Vec<String>)| Path::new(&format!("/proc/{pid}")).exists();
    !children.iter().any(stands)
}

/// Ends the process `pid` by a signal and returns once it has ended and is not reaped: its
/// state reads `Z`, which the system sets behind the close of the process's descriptors.
pub(super) fn killed(pid: u32) {
    let kill = Command::new("/bin/sh")
        .args(["-c", "kill -9 \"$1\"", "sh", &pid.to_string()])
        .status();
    assert!(kill.is_ok_and(|kill| kill.success()), "premise: the signal");
    for _ in 0..10_000 {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat
            .rsplit_once(") ")
            .is_some_and(|(_, state)| state.starts_with('Z'))
        {
            return;
        }
        std::thread::park_timeout(Duration::from_millis(1));
    }
    panic!("premise: the process {pid} ends at its signal");
}

/// `lines` as an ask hands them over.
pub(super) fn lines(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

/// A clock that steps a millisecond at each reading, the pause between two looks.
fn clock() -> impl Fn() -> u64 {
    let now_us = Cell::new(0);
    move || now_us.replace(now_us.get() + 1_000)
}

/// ONLY THE FORM: the driver's own literals are taken, each at its edge, and so are the
/// form's edges: 64 bins, no bin, the largest number, the largest count and 16 KiB. Refused
/// are the other edge's word, two lines, four lines, a last line with no line feed, a space,
/// a leading zero, a number above `u64`, 65 bins, a count above `u32`, an unknown state, an
/// empty reason, a reason with a quote, a byte outside UTF-8 and one byte above 16 KiB. A
/// check that parsed the lines as JSON, or that held them to the reader's looser form,
/// takes the space, the zero or the other word.
#[test]
fn an_answer_is_taken_in_the_raw_volume_case_s_spelling_at_its_own_edge_alone() {
    let text = |lines: &[&str]| {
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>()
    };
    let (open, close) = (text(&OPEN), text(&CLOSE));
    assert_eq!(formed(open.as_bytes(), Bound::Begin), Some(lines(&OPEN)));
    assert_eq!(formed(close.as_bytes(), Bound::End), Some(lines(&CLOSE)));
    let bins = |bins| {
        format!(
            "{{\"page_read_latency\":[{}]}}",
            vec!["[0,1,2]"; bins].join(",")
        )
    };
    let binned = |bins: String| text(&[OPEN[0], &bins[..], OPEN[2]]);
    let with = |from: &str, to: &str| {
        let (opens, closes) = (open.replacen(from, to, 1), close.replacen(from, to, 1));
        assert!(
            (opens != open) != (closes != close),
            "{from} stands in one reading"
        );
        if opens == open { closes } else { opens }
    };
    let sequence = |number: &str| with("\"sequence\":3", &format!("\"sequence\":{number}"));
    let reason = |reason: &str| {
        with(
            "the page command completed with the status word 0x0002",
            reason,
        )
    };
    let frame = reason("").len();
    let (begin, end) = (Bound::Begin, Bound::End);
    for (bound, taken) in [
        (begin, binned(bins(64))),
        (begin, binned(bins(0))),
        (begin, sequence("18446744073709551615")),
        (begin, with("[0,100,7]", "[0,100,4294967295]")),
        (end, reason(&"x".repeat(16_384 - frame))),
    ] {
        assert!(formed(taken.as_bytes(), bound).is_some(), "{taken}");
    }
    for (bound, refused) in [
        (end, open.clone()),
        (begin, close.clone()),
        (begin, text(&OPEN[..2])),
        (begin, format!("{open}{}\n", OPEN[2])),
        (begin, open[..open.len() - 1].to_owned()),
        (end, close[..close.len() - 1].to_owned()),
        (begin, sequence(" 3")),
        (begin, sequence("03")),
        (begin, sequence("18446744073709551616")),
        (begin, binned(bins(65))),
        (begin, with("[0,100,7]", "[0,100,4294967296]")),
        (end, with("\"state\":\"failed\"", "\"state\":\"stalled\"")),
        (end, reason("")),
        (end, reason("a\\\"b")),
        (end, reason(&"x".repeat(16_385 - frame))),
    ] {
        assert_eq!(formed(refused.as_bytes(), bound), None, "{refused}");
    }
    // A byte that no UTF-8 text holds, in the reason's place.
    let mut unreadable = reason("~").into_bytes();
    let at = unreadable.iter().position(|&byte| byte == b'~');
    unreadable[at.expect("the reason's byte")] = 0xff;
    assert_eq!(formed(&unreadable, end), None);
}

/// A BOUNDED ASK and NO CHILD OUTLIVES ITS RUN: an ask whose command ends with another
/// status, ends by a signal, has not ended at the wait or answers outside the form gives its
/// reason, and as it returns the asked child is reaped while the other still waits. An ask of
/// a child that has ended, and a second ask of an edge, write no line. The command ran once,
/// for the open. An ask that took a failed command's bytes, waited without a bound, or left
/// its child for the drop fails its row.
#[test]
fn an_ask_with_no_answer_gives_one_of_four_reasons_and_its_child_has_ended() {
    let status = "page_command ended with another status than 0";
    for (does, wait_us, reason) in [
        ("exit 3", WAIT_US, status),
        ("kill -9 $$", WAIT_US, status),
        (
            "while :; do :; done",
            20_000,
            "page_command passed its wait",
        ),
        (
            "printf 'x\\n'",
            WAIT_US,
            "page_command answered outside the form",
        ),
    ] {
        let dir = scratch("reasons");
        let command = command(&dir.0, does, does);
        let started = Children::start(&command, "run-1", wait_us);
        let mut children = started.expect("the children start");
        let born = living(&dir.0);
        assert_eq!(born.len(), 2, "{born:?}");
        assert_eq!(children.ask(Bound::Begin, clock()), Err(reason), "{does}");
        let left = living(&dir.0);
        let waits: Vec<&str> = left.iter().map(|(_, words)| &words[4][..]).collect();
        assert_eq!(waits, ["close"], "{does}: {left:?}");
        killed(left[0].0);
        for _ in 0..2 {
            let unasked = Err("page_command took no ask");
            assert_eq!(children.ask(Bound::End, clock()), unasked, "{does}");
        }
        assert!(gone(&born), "{does}");
        assert_eq!(runs(&command), "open run-1\n", "{does}");
    }
}

/// NO PROCESS BEHIND THE START: each child waits as the shell of the program's text, with the
/// command's path, its edge and the run as its words, and the command has not run. The
/// command runs for an edge behind that edge's ask alone, once, with the edge and the run:
/// behind the close's ask the open's child still waits, and behind both asks no child is
/// left. Children that ran their command at their start, or an ask that woke both, fail.
#[test]
fn a_command_runs_for_an_edge_behind_that_edge_s_ask_alone_once_with_its_words() {
    let dir = scratch("asked");
    let command = command(&dir.0, &answers(&OPEN), &answers(&CLOSE));
    let path = command.to_str().expect("a scratch path is UTF-8");
    let waits = |edge| lines(&["/bin/sh", "-c", WAITS, path, edge, "run-1"]);
    let started = Children::start(&command, "run-1", WAIT_US);
    let mut children = started.expect("the children start");
    let born = living(&dir.0);
    let mut waiting: Vec<&Vec<String>> = born.iter().map(|(_, words)| words).collect();
    waiting.sort();
    assert_eq!(waiting, [&waits("close"), &waits("open")]);
    assert_eq!(runs(&command), "");
    assert_eq!(children.ask(Bound::End, clock()), Ok(lines(&CLOSE)));
    assert_eq!(runs(&command), "close run-1\n");
    let left: Vec<Vec<String>> = living(&dir.0).into_iter().map(|(_, words)| words).collect();
    assert_eq!(left, [waits("open")]);
    assert_eq!(children.ask(Bound::Begin, clock()), Ok(lines(&OPEN)));
    assert_eq!(runs(&command), "close run-1\nopen run-1\n");
    assert!(living(&dir.0).is_empty() && gone(&born));
}
