//! The cases of the children and of an answer's form: the raw volume case's lines and each
//! edge of the form, each reason of an ask with no answer, when a command runs and with which
//! words, and the end of each child. A case's command is a script in its scratch directory
//! that a child wrote, and its clock stands still until that command has run and then steps
//! a millisecond at each reading, so no wait of a case passes ahead of its command however
//! late the system runs a child; a clock that finds no line of its command two minutes of real
//! time behind its first look ends its case. A case holds a child by its number and its
//! start time, which name one process, and reads its end as no entry of that pair, a
//! zombie's among them.

use std::cell::Cell;
use std::fs::{self, Permissions};
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::{Duration, Instant};

use super::client::Bound;
use super::page::{Children, WAIT_US, Waited, formed, waited};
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

/// A reading of the close that returned a page, as its three lines: the close page that the
/// pair program's own cases on the volume's page give that program's reader.
pub(super) const CLOSE_PAGE: [&str; 3] = [
    r#"{"page":"close","asked_us":8100000,"returned_us":8100090,"sequence":4,"read":{"ops":2600,"bytes":10649600,"time_us":131000},"write":{"ops":35,"bytes":143360,"time_us":2450},"exceeded":{"volume_iops_us":11,"volume_throughput_us":22,"instance_iops_us":33,"instance_throughput_us":44}}"#,
    r#"{"page_read_latency":[[0,100,57],[100,200,2443],[200,400,100]]}"#,
    r#"{"page_write_latency":[[0,100,31],[100,200,4]]}"#,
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

/// One process as the system shows it.
#[derive(Debug)]
pub(super) struct Shown {
    pub(super) pid: u32,
    /// Its start in the system's clock ticks since the boot, the 22nd value of
    /// `/proc/PID/stat`. The number and the start name one process: a later process of the
    /// same number started later.
    pub(super) started: u64,
    /// The words of its command line.
    pub(super) words: Vec<String>,
}

/// The state, the parent's number and the start time that `/proc/PID/stat` states for `pid`,
/// and `None` where the system holds no entry of that number. A process that ended and is
/// not reaped has an entry, of the state `Z`.
fn stat(pid: u32) -> Option<(char, u32, u64)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command's name stands in brackets and may hold one: the values behind the last
    // closing bracket are read, of which the state is the line's third value, the parent
    // its fourth and the start time its 22nd.
    let (_, values) = stat.rsplit_once(") ")?;
    let mut values = values.split(' ');
    let state = values.next()?.chars().next()?;
    let parent = values.next()?.parse().ok()?;
    Some((state, parent, values.nth(17)?.parse().ok()?))
}

/// What one read of the file at `path` gives, 8 KiB at the most, and nothing where the file
/// does not open or does not read. One read of a process's command line is one state of
/// that process; two reads of it can be of two.
fn read(path: &str) -> Vec<u8> {
    let mut bytes = [0; 8192];
    let read = fs::File::open(path).and_then(|mut file| file.read(&mut bytes));
    bytes[..read.unwrap_or(0)].to_vec()
}

/// The command line of `pid`, and an empty one for a process that has none: one that ended,
/// reaped or not, and a thread of the system. A start returns to its caller while the
/// system still makes the child: for an instant the child shows the command line of the
/// process that started it, `own`, and then none, between the switch to its new program's
/// memory and the write of that program's words. So a line of a child of this process that
/// has not ended is read again while it is `own` or empty, and a listing misses no child
/// that a start returned, however late the system runs it.
fn line(pid: u32, own: &[u8]) -> String {
    loop {
        let line = read(&format!("/proc/{pid}/cmdline"));
        let child = |(state, parent, _)| state != 'Z' && parent == std::process::id();
        let starting = line.is_empty() || line == own;
        if !starting || !stat(pid).is_some_and(child) {
            return String::from_utf8_lossy(&line).into_owned();
        }
        std::thread::yield_now();
    }
}

/// Each process whose command line holds `dir`. A process that ended has no command line,
/// reaped or not, so the list holds none.
pub(super) fn living(dir: &Path) -> Vec<Shown> {
    let dir = dir.to_str().expect("a scratch path is UTF-8");
    let own = read("/proc/self/cmdline");
    let listed = fs::read_dir("/proc").expect("premise: /proc lists");
    let numbered = listed.flatten().filter_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        // A process that ended behind the listing reads as no line.
        let line = line(pid, &own);
        let words = line.split_terminator('\0').map(str::to_owned).collect();
        let (.., started) = line.contains(dir).then(|| stat(pid)).flatten()?;
        Some(Shown {
            pid,
            started,
            words,
        })
    });
    numbered.collect()
}

/// Whether the system holds no entry of any of `children`, a zombie's among them: no
/// `/proc/PID/stat` of a child's number states the child's start time. So each child ended
/// and was reaped, and a later process of a child's number is not taken for it.
pub(super) fn gone(children: &[Shown]) -> bool {
    let stands =
        |child: &Shown| stat(child.pid).is_some_and(|(.., started)| started == child.started);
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
        if stat(pid).is_some_and(|(state, ..)| state == 'Z') {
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

/// The real time a [`clock`] waits for its command's line from its first reading that finds
/// the line absent.
const LINE_WAIT: Duration = Duration::from_secs(120);

/// A clock for one ask of `command`: it reads 0 until the file of the command's runs holds
/// the line `mark`, and from then on steps a millisecond at each reading, the pause between
/// two looks. So the wait of an ask begins to pass only once its command has run that far,
/// and a wait of twenty looks does not end ahead of the command on a host that runs the
/// child late. An ask that writes no line reads no clock.
///
/// A command that never writes the line would hold its ask, and the case, for good. So the
/// clock notes the real time of its first reading that finds the line absent, and a reading
/// that still finds it absent [`LINE_WAIT`] behind that one ends the case with the line it
/// waited for. The real time decides that end alone: every reading the ask gets is 0 or a
/// step of this clock, and no wait of the ask ends sooner for it.
#[expect(
    clippy::disallowed_methods,
    reason = "the clock ends a case whose command never wrote its line by the host's time since its first reading, which a case of a measuring program on a host reads and no simulated code does"
)]
fn clock(command: &Path, mark: &str) -> impl Fn() -> u64 {
    let (now_us, command, mark) = (Cell::new(0), command.to_owned(), format!("{mark}\n"));
    let first = Cell::new(None);
    move || match now_us.get() > 0 || runs(&command).contains(&mark) {
        true => now_us.replace(now_us.get() + 1_000),
        false => {
            let first = first.get().unwrap_or_else(|| {
                let read = Instant::now();
                first.set(Some(read));
                read
            });
            assert!(
                first.elapsed() < LINE_WAIT,
                "the clock waited {}s for the line {mark:?} in the file of the command's runs: the \
                 command of the ask did not write it",
                LINE_WAIT.as_secs()
            );
            0
        }
    }
}

/// ONLY THE FORM: the driver's own literals are taken, each at its edge, and so is the pair
/// program's close page at the close; and so are the form's edges: 64 bins, no bin, the
/// largest number, the largest count and 16 KiB. Refused are the other edge's word, two
/// lines, four lines, a last line with no line feed, a space, a leading zero, a number above
/// `u64`, 65 bins, a count above `u32`, an unknown state, an empty reason, a reason with a
/// quote, one with a backslash, one with a control byte, a byte outside UTF-8 and one byte
/// above 16 KiB. A check that parsed the lines as JSON, or that held them to the reader's
/// looser form, takes the space, the zero or the other word; one that left out one of the
/// three bytes a reason may not hold takes that byte's row, which holds neither other.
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
    let paged = text(&CLOSE_PAGE);
    assert_eq!(
        formed(paged.as_bytes(), Bound::End),
        Some(lines(&CLOSE_PAGE))
    );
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
        (begin, paged),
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
        (end, reason("a\"b")),
        (end, reason("a\\b")),
        (end, reason("a\tb")),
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
/// reason, and so does one whose command wrote a whole group in the form and then ended with
/// status 3, or ran on to the wait's end: its bytes are no answer. The clock of a row steps
/// once the command has written its line, and in the last row once it has written the whole
/// group and a line behind it, so the wait passes over a command that stands in its loop.
/// As the ask returns the system holds no entry of the asked child, a zombie's among them,
/// while the other still waits. An ask of a child that has ended writes no line and leaves
/// no entry of that child as it returns, and a second ask of an edge writes none. The
/// command ran once, for the open. An ask that took a failed command's bytes or those of a
/// command that had not ended, waited without a bound, killed its child and left it
/// unreaped, or left the reap for a later ask or for the drop fails its row.
#[test]
fn an_ask_with_no_answer_gives_one_of_four_reasons_and_its_child_has_ended() {
    let status = "page_command ended with another status than 0";
    let passed = "page_command passed its wait";
    let (group, entered) = (answers(&OPEN), "open run-1");
    let wrote = format!("{group}; echo wrote >> \"$0.ran\"; while :; do :; done");
    for (does, wait_us, mark, reason) in [
        ("exit 3".to_owned(), WAIT_US, entered, status),
        ("kill -9 $$".to_owned(), WAIT_US, entered, status),
        ("while :; do :; done".to_owned(), 20_000, entered, passed),
        (
            "printf 'x\\n'".to_owned(),
            WAIT_US,
            entered,
            "page_command answered outside the form",
        ),
        (format!("{group}; exit 3"), WAIT_US, entered, status),
        (wrote, 20_000, "wrote", passed),
    ] {
        let dir = scratch("reasons");
        let command = command(&dir.0, &does, &does);
        let started = Children::start(&command, "run-1", wait_us);
        let mut children = started.expect("the children start");
        let born = living(&dir.0);
        assert_eq!(born.len(), 2, "{born:?}");
        let (open, close): (Vec<Shown>, Vec<Shown>) =
            born.into_iter().partition(|child| child.words[4] == "open");
        let asked = children.ask(Bound::Begin, clock(&command, mark));
        assert_eq!(asked, Err(reason), "{does}");
        assert!(gone(&open), "{does}: {open:?}");
        let left = living(&dir.0);
        let waits: Vec<&str> = left.iter().map(|child| &child.words[4][..]).collect();
        assert_eq!(waits, ["close"], "{does}: {left:?}");
        killed(close[0].pid);
        let unasked = Err("page_command took no ask");
        let closes = || clock(&command, "close run-1");
        assert_eq!(children.ask(Bound::End, closes()), unasked, "{does}");
        assert!(gone(&close), "{does}: {close:?}");
        assert_eq!(children.ask(Bound::End, closes()), unasked, "{does}");
        let ran = match mark == entered {
            true => "open run-1\n",
            false => "open run-1\nwrote\n",
        };
        assert_eq!(runs(&command), ran, "{does}");
    }
}

/// A BOUNDED ASK, by the wait's answer alone: a child that the system no longer holds, which
/// is the wait's answer in a program started with `SIGCHLD` ignored, ends the ask at once
/// with the reason of another status than 0 and counts as reaped, so it is sent no signal.
/// A command that ended is reaped as well: with status 0 its bytes are read, and with status
/// 3 or by a signal the reason stands. A child that runs is none of these, and neither is a
/// status that is not read for another cause. The case hands the function the system's own
/// answers and sets no signal's disposition, which is the whole process's. A mapping that
/// read the child that is gone as a command that has not ended, as it reads another error,
/// waits the whole wait out, reports a timely end as a passed wait and leaves the drop a
/// number to kill that may name another process.
#[test]
fn a_wait_that_finds_no_child_ends_the_ask_at_once_with_no_number_left_to_kill() {
    let status = Some(Err("page_command ended with another status than 0"));
    // The system's numbers of a wait with no child, ECHILD, and of an interrupted call,
    // EINTR. A wait status holds an exit status in its second byte and a signal in its low
    // seven bits.
    let failed = |number| Err(io::Error::from_raw_os_error(number));
    let ended = |raw| Ok(Some(ExitStatus::from_raw(raw)));
    let rows = [
        (failed(10), true, status),
        (failed(4), false, None),
        (Ok(None), false, None),
        (ended(0), true, Some(Ok(()))),
        (ended(3 << 8), true, status),
        (ended(9), true, status),
    ];
    for (row, (answer, reaped, ended)) in rows.into_iter().enumerate() {
        assert_eq!(waited(answer), Waited { reaped, ended }, "row {row}");
    }
}

/// NO PROCESS BEHIND THE START: each child waits as the shell of the program's text, with the
/// command's path, its edge and the run as its words, and the command has not run. The
/// command runs for an edge behind that edge's ask alone, once, with the edge and the run:
/// behind the close's ask the open's child still waits, and behind both asks no child is
/// left. As an ask returns its answer the system holds no entry of that edge's child.
/// Children that ran their command at their start, or an ask that woke both, fail.
#[test]
fn a_command_runs_for_an_edge_behind_that_edge_s_ask_alone_once_with_its_words() {
    let dir = scratch("asked");
    let command = command(&dir.0, &answers(&OPEN), &answers(&CLOSE));
    let path = command.to_str().expect("a scratch path is UTF-8");
    let waits = |edge| lines(&["/bin/sh", "-c", WAITS, path, edge, "run-1"]);
    let started = Children::start(&command, "run-1", WAIT_US);
    let mut children = started.expect("the children start");
    let born = living(&dir.0);
    let mut waiting: Vec<&Vec<String>> = born.iter().map(|child| &child.words).collect();
    waiting.sort();
    assert_eq!(waiting, [&waits("close"), &waits("open")]);
    assert_eq!(runs(&command), "");
    let (open, close): (Vec<Shown>, Vec<Shown>) =
        born.into_iter().partition(|child| child.words[4] == "open");
    let closed = children.ask(Bound::End, clock(&command, "close run-1"));
    assert_eq!(closed, Ok(lines(&CLOSE)));
    assert!(gone(&close), "{close:?}");
    assert_eq!(runs(&command), "close run-1\n");
    let left: Vec<Vec<String>> = (living(&dir.0).into_iter())
        .map(|child| child.words)
        .collect();
    assert_eq!(left, [waits("open")]);
    let opened = children.ask(Bound::Begin, clock(&command, "open run-1"));
    assert_eq!(opened, Ok(lines(&OPEN)));
    assert!(gone(&open), "{open:?}");
    assert_eq!(runs(&command), "close run-1\nopen run-1\n");
    assert!(living(&dir.0).is_empty());
}
