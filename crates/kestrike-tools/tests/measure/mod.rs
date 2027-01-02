#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

//! The `measure-tape tape` command must reproduce `tape.jsonl` byte for byte for `workload.json` at
//! seed 6.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::python::hexdigest;
use kestrike_tools::rust_text;
use kestrike_tools::rust_tokens::{self, Bracket, Kind};

use crate::paths::tests::Scratch;
use crate::pre_push_checks::file_size;
use above::Above;

mod above;
mod impls;
mod judge;
mod names;
mod road;
mod samples;
mod share;
mod storm;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const ROOTS: [&str; 2] = ["measure_judge.rs", "measure_tape.rs"];
const TAPE: &str = "crates/kestrike-tools/src/measure/tape.rs";
const MODULE: &str = "crates/kestrike-tools/src/measure/mod.rs";
const LIB: &str = "crates/kestrike-tools/src/lib.rs";
const MAIN: &str = "crates/kestrike-tools/src/main.rs";
const MANIFEST: &str = "crates/kestrike-tools/Cargo.toml";
const TOOLS: &str = "crates/kestrike-tools/src/tools/mod.rs";
const LIST: &str = "OUT_DIR/tools.rs";
const INCLUDED: &str = "(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"))";
const TOOL_LIST: &str = include_str!(concat!(env!("OUT_DIR"), "/tools.rs"));
const SEED: &str = "6";

fn package() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn golden(name: &str) -> PathBuf {
    package().join("tests/measure").join(name)
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn command<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(package().join("../.."))
        .arg("measure-tape")
        .args(args);
    command
}

fn tape_command(workload: &Path, seed: &str) -> Command {
    let args = [
        "tape".as_ref(),
        "--workload".as_ref(),
        workload.as_os_str(),
        "--seed".as_ref(),
        seed.as_ref(),
    ];
    command::<&std::ffi::OsStr>(&args)
}

fn tool(args: &[&str]) -> Output {
    command(args).output().expect("the binary starts")
}

fn manual() -> String {
    let run = tool(&["--help"]);
    assert_eq!(String::from_utf8_lossy(&run.stderr), "");
    assert_eq!(run.status.code(), Some(0));
    String::from_utf8(run.stdout).expect("UTF-8")
}

const USAGE_LINES: &str = "\
usage: measure-tape tape --workload FILE --seed N
       measure-tape fio-job --workload FILE
       measure-tape fio-shape-job --workload FILE --shape FILE --devices FILE
       measure-tape --help
";

fn tape_of(workload: &Path, seed: &str) -> Output {
    tape_command(workload, seed)
        .output()
        .expect("the binary starts")
}

/// A second copy of the SplitMix64 draw, so the golden tape is checked against code apart from the
/// module that wrote it.
fn draw(seed: u64, c: u64, i: u64) -> u64 {
    let splitmix = |state: u64| {
        let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    splitmix(splitmix((c << 40).wrapping_add(i)) ^ splitmix(seed))
}

fn scratch() -> Scratch {
    let parent = crate::scratch_support::judged(crate::scratch_support::scratch_root());
    Scratch::within(&parent, "measure")
}

fn planted(path: &Path, bytes: impl AsRef<[u8]>) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .expect("the file is made");
    std::io::Write::write_all(&mut file, bytes.as_ref()).expect("the file is written");
}

/// The scratch directory of one case of the measure suite, the judge's cases and the tape
/// command's alike, which the checked helper makes and whose path it gives up: the drop is its
/// one removal.
struct Bench(PathBuf);

impl Bench {
    fn new() -> Bench {
        Bench(scratch().released())
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn admitted(name: &str, length: u64) {
        let (soft, _) = limits("Max file size");
        if let Some(soft) = soft.filter(|soft| *soft < length) {
            panic!(
                "the soft file size limit of {soft} bytes is below the {length} bytes of {name}"
            );
        }
    }

    fn file(&self, name: &str, bytes: &[u8]) -> String {
        Bench::admitted(name, bytes.len() as u64);
        let path = self.path().join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, bytes))
            .expect("the scratch file is written");
        path.to_str().expect("UTF-8").to_owned()
    }

    fn sparse(&self, name: &str, length: u64) -> String {
        Bench::admitted(name, length);
        let path = self.path().join(name);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|file| file.set_len(length))
            .expect("the sparse scratch file is made");
        path.to_str().expect("UTF-8").to_owned()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.path());
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

#[test]
fn a_bench_dropped_by_a_failing_case_removes_the_directories_that_case_made() {
    let bench = Bench::new();
    let made = bench.path().to_path_buf();
    fs::create_dir(made.join("room")).expect("the directory is made");
    planted(&made.join("room/stage"), b"staged");
    let failed = std::thread::spawn(move || {
        let _held = bench;
        panic!("a failing assertion of the case");
    })
    .join();
    assert!(failed.is_err(), "the case fails");
    let left = fs::symlink_metadata(&made).err().map(|error| error.kind());
    let gone = Some(std::io::ErrorKind::NotFound);
    assert_eq!(left, gone, "{made:?} stands behind the failed case");
}

fn integer(value: &Value) -> u64 {
    match value {
        Value::Integer(value) => *value,
        other => panic!("{other:?} is no integer"),
    }
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    let Value::Object(members) = value else {
        panic!("{value:?} is no object");
    };
    let found = members.iter().find(|(name, _)| name == key);
    &found.unwrap_or_else(|| panic!("{value:?} has no {key}")).1
}

#[test]
fn two_runs_on_the_made_workload_print_the_golden_tape_byte_for_byte() {
    let first = tape_of(&golden("workload.json"), SEED);
    let second = tape_of(&golden("workload.json"), SEED);
    for run in [&first, &second] {
        assert_eq!(
            run.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(run.stderr.is_empty());
    }
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stdout, read(&golden("tape.jsonl")));
}

#[test]
fn the_golden_tape_follows_the_schedule_and_misses_exactly_where_the_draw_says() {
    let made = read(&golden("workload.json"));
    let workload = Workload::read(&made).expect("the made file reads");
    let tape = String::from_utf8(read(&golden("tape.jsonl"))).expect("UTF-8");
    let lines: Vec<Value> = tape
        .lines()
        .map(|line| parse(line.as_bytes()).expect("each line is JSON"))
        .collect();
    let digest = hexdigest(&made);
    assert_eq!(member(&lines[0], "workload_sha256"), &Value::Text(digest));
    assert_eq!(integer(member(&lines[0], "seed")), 6);
    let (population, rate) = (
        workload.population_objects(),
        workload.requests_per_second(),
    );
    let rows = rate * workload.steady_s().max(workload.restart_span_s());
    assert!(workload.restart_span_s() > workload.steady_s());
    assert_eq!(member(&lines[1], "section"), &Value::Text("load".into()));
    assert_eq!(integer(member(&lines[1], "rows")), population);
    let open_at = 2 + population as usize;
    assert_eq!(
        member(&lines[open_at], "section"),
        &Value::Text("open".into())
    );
    assert_eq!(integer(member(&lines[open_at], "rows")), rows);
    assert_eq!(integer(member(&lines[open_at], "rate")), rate);
    let open = &lines[open_at + 1..open_at + 1 + rows as usize];
    let share = workload.miss_share();
    assert_eq!((share.numerator(), share.denominator()), (25, 100));
    let mut miss_keys = Vec::new();
    let mut expected_misses = 0;
    for (i, row) in open.iter().enumerate() {
        let Value::Array(row) = row else {
            panic!("open row {i} is no array");
        };
        let i = i as u64;
        assert_eq!(integer(&row[0]), i * 1_000_000 / rate, "open row {i}");
        let key = integer(&row[2]);
        if draw(6, 1, i) % 100 < 25 {
            expected_misses += 1;
            miss_keys.push(key);
        } else {
            assert_eq!(key, draw(6, 2, i) % population, "open row {i}");
        }
    }
    let offset = |row: &Value| match row {
        Value::Array(row) => integer(&row[0]),
        other => panic!("{other:?} is no row"),
    };
    let last = rows as usize - 1;
    assert_eq!(
        [0, 1, last].map(|i| offset(&open[i])),
        [0, 333_333, 2_666_666]
    );
    assert!(
        expected_misses >= 2,
        "the golden seed draws two misses or more"
    );
    let fresh: Vec<u64> = (population..population + expected_misses).collect();
    assert_eq!(
        miss_keys, fresh,
        "each miss takes the next key at or above the population"
    );
    let saturation_at = open_at + 1 + rows as usize;
    assert_eq!(
        member(&lines[saturation_at], "section"),
        &Value::Text("saturation".into())
    );
    assert_eq!(integer(member(&lines[saturation_at], "rows")), population);
    assert_eq!(lines.len(), saturation_at + 1 + population as usize);
    for (i, row) in lines[saturation_at + 1..].iter().enumerate() {
        let Value::Array(row) = row else {
            panic!("saturation row {i} is no array");
        };
        assert_eq!(integer(&row[2]), draw(6, 3, i as u64) % population);
    }
    for line in &lines[1..] {
        if let Value::Array(row) = line {
            assert_eq!(row.len(), 5, "a row holds five columns: {row:?}");
            assert_eq!(integer(&row[3]), 1, "no row takes the class of weight 0");
        }
    }
}

#[test]
fn a_refused_workload_or_a_seed_outside_its_seeds_exits_1_with_no_output() {
    let workload = golden("workload.json");
    let cases = [
        (
            tape_of(&workload, "7"),
            "none of the workload file's seeds".to_owned(),
        ),
        (
            tape_of(&workload, "99999999999999999999"),
            "none of the workload file's seeds".to_owned(),
        ),
        (
            tape_of(&golden("tape.jsonl"), SEED),
            "bytes behind the value".to_owned(),
        ),
        (
            tape_of(&golden("absent.json"), SEED),
            "absent.json".to_owned(),
        ),
        (
            tape_of(Path::new("/dev/null"), SEED),
            "the path names no regular file".to_owned(),
        ),
        (
            tape_of(Path::new("/dev/zero"), SEED),
            "the path names no regular file".to_owned(),
        ),
    ];
    for (at, (run, reason)) in cases.iter().enumerate() {
        assert_eq!(run.status.code(), Some(1), "case {at}");
        assert!(run.stdout.is_empty(), "case {at} prints no tape");
        let text = String::from_utf8_lossy(&run.stderr);
        assert!(text.contains(reason.as_str()), "case {at}: {text}");
    }
}

#[test]
fn the_read_limit_admits_a_file_at_one_mebibyte_and_refuses_one_byte_more() {
    let scratch = scratch();
    let made = read(&golden("workload.json"));
    let mut runs = Vec::new();
    for (name, length, status) in [("edge.json", 1 << 20, 0), ("past.json", (1 << 20) + 1, 1)] {
        let path = scratch.0.join(name);
        let mut bytes = made.clone();
        bytes.resize(length, b' ');
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| std::io::Write::write_all(&mut file, &bytes))
            .expect("the padded file is written");
        let run = tape_of(&path, SEED);
        fs::remove_file(&path).expect("the padded file is removed");
        runs.push((name, status, run));
    }
    fs::remove_dir(scratch.released()).expect("the scratch directory is removed");
    for (name, status, run) in runs {
        assert_eq!(run.status.code(), Some(status), "{name}");
        let text = String::from_utf8_lossy(&run.stderr);
        let refused = text.contains("longer than 1048576 bytes");
        assert_eq!(refused, status == 1, "{name}: {text}");
        assert_eq!(run.stdout.is_empty(), status == 1, "{name}");
    }
}

#[test]
fn the_roots_open_flags_are_libcs_on_the_target_of_this_build() {
    let root = read(&package().join("src/measure/input.rs"));
    let root = String::from_utf8(root).expect("UTF-8");
    assert!(root.contains("const O_NONBLOCK: i32 = 0o4000;"));
    assert_eq!(libc::O_NONBLOCK, 0o4000);
    assert!(root.contains("const O_NOCTTY: i32 = 0o400;"));
    assert_eq!(libc::O_NOCTTY, 0o400);
    assert!(root.contains("let flags = O_NONBLOCK | O_NOCTTY;"));
}

fn tape_to(stdout: Stdio) -> Output {
    let mut command = tape_command(&golden("workload.json"), SEED);
    command.stdout(stdout).output().expect("the binary starts")
}

#[test]
fn the_second_listed_seed_prints_its_own_tape() {
    let run = tape_of(&golden("workload.json"), "5");
    assert_eq!(run.status.code(), Some(0));
    let workload = Workload::read(&read(&golden("workload.json"))).expect("the made file reads");
    let mut library = Vec::new();
    kestrike_tools::measure::tape::write(&workload, 5, &mut library).expect("the tape is written");
    assert_eq!(
        run.stdout, library,
        "the tool prints the library's tape of seed 5"
    );
    let text = String::from_utf8(run.stdout).expect("UTF-8");
    let golden = String::from_utf8(read(&golden("tape.jsonl"))).expect("UTF-8");
    let header = parse(text.lines().next().expect("a header").as_bytes()).expect("JSON");
    assert_eq!(integer(member(&header, "seed")), 5);
    let open = |tape: &str| {
        tape.lines()
            .skip_while(|line| !line.starts_with("{\"section\":\"open\""))
            .nth(1)
            .map(str::to_owned)
    };
    let first = open(&text).expect("an open row");
    let key = match parse(first.as_bytes()).expect("JSON") {
        Value::Array(row) => integer(&row[2]),
        other => panic!("{other:?}"),
    };
    let expected = match draw(5, 1, 0) % 100 < 25 {
        true => 8,
        false => draw(5, 2, 0) % 8,
    };
    assert_eq!(key, expected, "the first open row draws from seed 5");
    assert_ne!(
        Some(first),
        open(&golden),
        "seed 5 and seed 6 open on different rows"
    );
}

#[test]
fn a_link_to_a_regular_workload_file_reads_as_its_target() {
    let scratch = scratch();
    let link = scratch.0.join("workload.json");
    std::os::unix::fs::symlink(golden("workload.json"), &link).expect("the link is made");
    let run = tape_of(&link, SEED);
    fs::remove_file(&link).expect("the link is removed");
    fs::remove_dir(scratch.released()).expect("the scratch directory is removed");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, read(&golden("tape.jsonl")));
}

#[test]
fn a_refused_workload_path_prints_escaped_on_one_line() {
    let run = tape_of(&golden("absent\nname.json"), SEED);
    assert_eq!(run.status.code(), Some(1));
    assert!(run.stdout.is_empty());
    let text = String::from_utf8_lossy(&run.stderr);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.contains("absent\\nname.json"), "{text}");
}

pub(crate) fn unread_pipe() -> std::io::PipeWriter {
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};
    let (reader, writer) = std::io::pipe().expect("the pipe is made");
    drop(reader);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let mut state = libc::pollfd {
            fd: writer.as_raw_fd(),
            events: 0,
            revents: 0,
        };
        // SAFETY: `state` is one `pollfd` that outlives the call, and the count is 1.
        let polled = unsafe { libc::poll(&mut state, 1, 0) };
        assert!(polled >= 0, "{}", std::io::Error::last_os_error());
        if state.revents & libc::POLLERR != 0 {
            return writer;
        }
        assert!(Instant::now() < deadline, "a reader of the pipe stays open");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_write_to_a_pipe_with_no_reader_exits_3() {
    let run = tape_to(Stdio::from(unread_pipe()));
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("not written whole"));
}

#[test]
fn a_standard_output_open_for_reading_alone_exits_3_and_keeps_its_file() {
    let path = golden("workload.json");
    let before = read(&path);
    let run = tape_to(Stdio::from(fs::File::open(&path).expect("the file opens")));
    assert_eq!(run.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&run.stderr).contains("not written whole"));
    assert_eq!(read(&path), before);
}

/// `fifo` makes the entry `name` of the directory `scratch`, a FIFO, and returns its path. It asks
/// for a free name in a directory that stands, opens nothing, and panics where the entry is not
/// made.
pub(crate) fn fifo(scratch: &Path, name: &str) -> PathBuf {
    let fifo = scratch.join(name);
    let name = std::ffi::CString::new(fifo.to_str().expect("UTF-8")).expect("no NUL byte");
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    fifo
}

pub(crate) struct Opens(fs::File, u32);

/// `opens_in` counts the `IN_OPEN` records in `events`, the bytes of one read of an inotify
/// queue. It returns `Err` when a record's mask includes `IN_Q_OVERFLOW`: dropped events
/// invalidate the count. A record is a header of 16 bytes, with the mask at byte 4 and the name's
/// length at byte 12, followed by the name.
fn opens_in(events: &[u8]) -> Result<usize, String> {
    counted(events, libc::IN_OPEN)
}

fn counted(events: &[u8], wanted: u32) -> Result<usize, String> {
    let word = |at: usize| u32::from_ne_bytes(events[at..at + 4].try_into().expect("four bytes"));
    let (mut at, mut count) = (0, 0);
    while at + 16 <= events.len() {
        let mask = word(at + 4);
        if mask & libc::IN_Q_OVERFLOW != 0 {
            return Err("the inotify queue overflowed and dropped events".to_owned());
        }
        count += usize::from(mask & wanted != 0);
        at += 16 + word(at + 12) as usize;
    }
    Ok(count)
}

fn unavailable(error: &std::io::Error) -> bool {
    let codes = [
        libc::ENOSYS,
        libc::EMFILE,
        libc::ENFILE,
        libc::ENOMEM,
        libc::ENOSPC,
    ];
    error
        .raw_os_error()
        .is_some_and(|code| codes.contains(&code))
}

pub(crate) fn held(case: &str, watch: std::io::Result<Opens>) -> Option<Opens> {
    match watch {
        Ok(opens) => Some(opens),
        Err(error) if unavailable(&error) => {
            eprintln!("{case}: the opens are unobserved, the host gives no inotify watch: {error}");
            None
        }
        Err(error) => panic!("{case}: the watch is not made: {error}"),
    }
}

impl Opens {
    fn watch(path: &Path) -> std::io::Result<Opens> {
        Opens::of(path, libc::IN_OPEN)
    }

    pub(crate) fn of(path: &Path, mask: u32) -> std::io::Result<Opens> {
        use std::os::fd::{AsRawFd, FromRawFd};
        let name = std::ffi::CString::new(path.to_str().expect("UTF-8")).expect("no NUL byte");
        // SAFETY: the call takes flags alone and returns a new descriptor or -1.
        let queue = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if queue < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `queue` is an open descriptor that this function alone holds.
        let queue = unsafe { fs::File::from_raw_fd(queue) };
        // SAFETY: `queue` is open, and `name` is a NUL-terminated string that outlives the call.
        let watch = unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), mask) };
        match watch < 0 {
            true => Err(std::io::Error::last_os_error()),
            false => Ok(Opens(queue, mask)),
        }
    }

    /// `taken` drains the queue and returns the number of events whose masks share at least one
    /// bit with the watch mask.
    pub(crate) fn taken(&mut self) -> usize {
        use std::io::Read;
        let (mut events, mut opens) = ([0_u8; 4096], 0);
        loop {
            let length = match self.0.read(&mut events) {
                Ok(0) => return opens,
                Ok(length) => length,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return opens,
                Err(error) => panic!("the inotify queue is not read: {error}"),
            };
            let counted = counted(&events[..length], self.1);
            opens += counted.unwrap_or_else(|reason| panic!("{reason}"));
        }
    }

    fn control(&mut self, path: &Path) {
        use std::os::unix::fs::OpenOptionsExt;
        let mut reader = fs::OpenOptions::new();
        let reader = reader.read(true).custom_flags(libc::O_NONBLOCK).open(path);
        reader.expect("the control opens the path");
        assert_eq!(self.taken(), 1, "the watch counts the control's open");
    }
}

#[test]
fn a_queue_overflow_record_fails_the_count_and_a_host_without_inotify_skips_by_name() {
    let record = |mask: u32, name: &[u8]| {
        let mut bytes = (-1_i32).to_ne_bytes().to_vec();
        bytes.extend(mask.to_ne_bytes());
        bytes.extend(0_u32.to_ne_bytes());
        bytes.extend((name.len() as u32).to_ne_bytes());
        bytes.extend(name);
        bytes
    };
    let open = record(libc::IN_OPEN, b"");
    let named = record(libc::IN_OPEN | libc::IN_ISDIR, b"name\0\0\0\0");
    let other = record(libc::IN_IGNORED, b"");
    let overflow = record(libc::IN_Q_OVERFLOW, b"");
    assert_eq!(
        opens_in(&[open.clone(), named, other, open.clone()].concat()),
        Ok(3)
    );
    let dropped = Err("the inotify queue overflowed and dropped events".to_owned());
    assert_eq!(
        opens_in(&[open.clone(), overflow.clone()].concat()),
        dropped
    );
    assert_eq!(opens_in(&[overflow, open].concat()), dropped);
    for code in [
        libc::ENOSYS,
        libc::EMFILE,
        libc::ENFILE,
        libc::ENOMEM,
        libc::ENOSPC,
    ] {
        let refused = Err(std::io::Error::from_raw_os_error(code));
        assert!(held("a case", refused).is_none(), "errno {code}");
    }
    let absent = std::io::Error::from_raw_os_error(libc::ENOENT);
    assert!(!unavailable(&absent));
    match Opens::watch(&package().join("no-such-file")) {
        Ok(_) => panic!("an absent path takes a watch"),
        Err(error) if unavailable(&error) => {
            eprintln!("the absent path is skipped: the host gives no inotify watch: {error}");
        }
        Err(error) => assert_eq!(error.raw_os_error(), Some(libc::ENOENT)),
    }
}

fn admits_first(root: &str) -> bool {
    let squeezed: String = root.chars().filter(|c| !c.is_whitespace()).collect();
    let opening = "pubfnrun(_top:&Path,args:&[OsString])->u8{letmuterr=io::stderr();let";
    let call = "matchinput::admit(std::env::consts::OS,std::env::consts::ARCH,args,arguments,){";
    let first = squeezed
        .split_once(opening)
        .and_then(|(_, body)| body.split_once('='));
    first.is_some_and(|(binding, value)| !binding.contains([';', '{']) && value.starts_with(call))
}

#[test]
fn the_root_refuses_a_target_other_than_linux_on_x86_64_and_aarch64_ahead_of_its_arguments() {
    use kestrike_tools::measure::input::{admit, supported};
    use kestrike_tools::tools::measure_tape::{Word, arguments};
    use std::ffi::OsString;
    for (os, arch, admitted) in [
        ("linux", "x86_64", true),
        ("linux", "aarch64", true),
        ("macos", "aarch64", false),
        ("linux", "mips64", false),
        ("linux", "riscv64", false),
        ("windows", "x86_64", false),
    ] {
        assert_eq!(supported(os, arch), admitted, "{os} on {arch}");
    }
    let target = Err("the tool runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned());
    let none: [OsString; 0] = [];
    assert_eq!(admit("macos", "aarch64", &none, arguments), target);
    assert_eq!(admit("linux", "riscv64", &none, arguments), target);
    let usage = Err("the word is missing".to_owned());
    assert_eq!(admit("linux", "aarch64", &none, arguments), usage);
    let args = ["tape", "--workload", "w.json", "--seed", "6"].map(OsString::from);
    let read = Ok((Word::Tape(Some(6)), PathBuf::from("w.json")));
    assert_eq!(admit("linux", "x86_64", &args, arguments), read);
    assert_eq!(admit("macos", "x86_64", &args, arguments), target);
    let handle = "let mut err = io::stderr();";
    let read = "let read = arguments(args);";
    for root in ROOTS {
        let text = fs::read_to_string(package().join("src/tools").join(root)).expect("UTF-8");
        assert!(admits_first(&text), "{root}");
        assert_eq!(text.matches(handle).count(), 1, "{root}");
        let ahead = text.replacen(handle, &format!("{read}\n    {handle}"), 1);
        assert!(!admits_first(&ahead), "{root}: a read ahead of the handle");
        let between = text.replacen(handle, &format!("{handle}\n    {read}"), 1);
        assert!(!admits_first(&between), "{root}: a read ahead of admit");
    }
}

const OPEN: &str = "KESTRIKE_MEASURE_OPEN";

/// The time that one call of `open_regular` on a FIFO with no writer has for its refusal. It must
/// not pass, and the child that makes the call reads it on its own monotonic clock.
const REFUSAL: std::time::Duration = std::time::Duration::from_secs(5);

/// The time that the started child has from its start to its end. It must not pass: it holds the
/// start of the test executable beside the open, and it stops a child whose open blocks on the
/// FIFO, which has no end.
const CHILD: std::time::Duration = std::time::Duration::from_secs(60);

/// The child reads the monotonic clock around its one call of `open_regular`, says in its line
/// what the call took and fails where the call took [`REFUSAL`] or more.
#[test]
fn a_started_child_opens_the_path_its_variable_names() {
    let Some(path) = std::env::var_os(OPEN) else {
        return;
    };
    let began = std::time::Instant::now();
    let opened = kestrike_tools::measure::input::open_regular(Path::new(&path));
    let took = began.elapsed();
    match opened {
        Ok(_) => println!("opened; the call took {took:?}"),
        Err(error) => println!("refused: {error}; the call took {took:?}"),
    }
    assert!(took < REFUSAL, "the open took {took:?}");
}

#[test]
fn the_open_of_a_fifo_with_no_writer_returns_a_refusal_within_five_seconds() {
    let scratch = scratch();
    let fifo = fifo(&scratch.0, "open.fifo");
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    let case = "measure::a_started_child_opens_the_path_its_variable_names";
    command
        .args(["--exact", case, "--nocapture", "--test-threads", "1"])
        .env(OPEN, &fifo);
    let started = std::panic::AssertUnwindSafe(|| crate::restart::bounded(command, CHILD));
    let ended = std::panic::catch_unwind(started);
    fs::remove_file(&fifo).expect("the fifo is removed");
    fs::remove_dir(scratch.released()).expect("the scratch directory is removed");
    let output = ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    let shown = String::from_utf8_lossy(&output.stdout);
    let failed = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{}: {shown}{failed}",
        output.status
    );
    assert!(
        shown.contains("refused: the opened file is no regular file"),
        "{shown}"
    );
}

fn refused_unopened(mut opens: Option<Opens>, fifo: &Path, command: Command) {
    let run = crate::restart::bounded(command, std::time::Duration::from_secs(30));
    let opened = opens.as_mut().map(|opens| {
        let opened = opens.taken();
        opens.control(fifo);
        opened
    });
    let text = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(1), "{text}");
    assert!(run.stdout.is_empty());
    assert!(text.contains("the path names no regular file"), "{text}");
    assert!(
        opened.is_none_or(|opened| opened == 0),
        "the run opened the fifo"
    );
}

#[test]
fn a_fifo_at_the_workload_path_is_refused_with_no_open_of_it() {
    let scratch = Bench::new();
    let fifo = fifo(scratch.path(), "waited.fifo");
    let case = "a_fifo_at_the_workload_path_is_refused_with_no_open_of_it";
    refused_unopened(None, &fifo, tape_command(&fifo, SEED));
    let opens = held(case, Opens::watch(&fifo));
    refused_unopened(opens, &fifo, tape_command(&fifo, SEED));
}

#[test]
fn a_usage_fault_exits_2_with_no_output() {
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    let cases: [&[&str]; 18] = [
        &[],
        &["fio", "--workload", workload],
        &["fio-job"],
        &["tape", "--workload", workload],
        &["tape", "--seed", SEED],
        &[
            "tape",
            "--workload",
            workload,
            "--workload",
            workload,
            "--seed",
            SEED,
        ],
        &[
            "tape",
            "--workload",
            workload,
            "--seed",
            SEED,
            "--seed",
            SEED,
        ],
        &[
            "tape",
            "--workload",
            workload,
            "--seed",
            SEED,
            "--rate",
            "3",
        ],
        &["tape", "--workload", workload, "--seed"],
        &["tape", "--workload", workload, "--seed", "x"],
        &["tape", "--workload", workload, "--seed", "-1"],
        &["tape", "--workload", workload, "--seed", "+6"],
        &["tape", "--workload", workload, "--seed", ""],
        &["tape", &format!("--workload={workload}"), "--seed", SEED],
        &["tape", "--seed", SEED, "--workload", "--seed"],
        &["tape", "extra", "--workload", workload, "--seed", SEED],
        &["tape", "--workload", workload, "--seed", SEED, "extra"],
        &["--workload", workload, "--seed", SEED],
    ];
    for args in cases {
        let run = tool(args);
        assert_eq!(run.status.code(), Some(2), "{args:?}");
        assert!(run.stdout.is_empty(), "{args:?} prints no tape");
        let text = String::from_utf8_lossy(&run.stderr);
        let lines = match args.first() {
            Some(&"tape") => "usage: measure-tape tape --workload FILE --seed N\n",
            Some(&"fio-job") => "usage: measure-tape fio-job --workload FILE\n",
            _ => USAGE_LINES,
        };
        let (cause, usage) = text.split_once('\n').unwrap_or_default();
        assert!(cause.starts_with("measure-tape: "), "{args:?}: {text}");
        assert_eq!(usage, lines, "{args:?}");
    }
    let run = tool(&["tape", "--seed", SEED, "--workload", "--seed"]);
    let text = String::from_utf8_lossy(&run.stderr);
    assert!(text.contains("\"--workload\" takes a value"), "{text}");
    let text = manual();
    assert!(text.starts_with(USAGE_LINES), "{text}");
    for sentence in [
        "Exit 0 once the tape is written whole.",
        "These statuses hold for the faults the tool detects.",
        "an allocation the allocator refuses ends the process by a signal",
        "standard output may hold part of the tape when a signal ends the run",
    ] {
        assert!(text.contains(sentence), "{sentence}: {text}");
    }
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let command = "fio --filename='DEVICE' --size=BYTES --output-format=json --output='OUTPUT' \
                   'JOBFILE'";
    let device = format!(
        "The job file writes the whole span of DEVICE, the prefill first; its data is lost. \
         fio truncates the file it is given under --output. \
         fio runs the job file on DEVICE as {command} where BYTES is sizes.volume_gib * \
         2^30 in decimal digits, OUTPUT is the file measure-judge fio reads and JOBFILE is \
         the path of the file that holds the fio-job text. That path stands with ./ ahead of \
         it, or as an absolute path, so that fio reads no option and no standard \
         input in it. OUTPUT stands with ./ ahead of it, or as an absolute path, as JOBFILE does: \
         measure-judge fio refuses a value of its own --output that begins with two dashes. \
         The quotes are the single quotes of a POSIX shell (sh, bash, dash, zsh), \
         in which fio receives each quoted word byte for byte, a backslash of DEVICE included. \
         In such a shell a single quote inside a word is written as '\\'' (the quote closed, \
         an escaped quote, the quote opened again). DEVICE is the word fio takes as its file name, \
         and it names one path: each colon of the path takes one added backslash right before \
         it, also where the path already holds a backslash there, and fio takes out the added \
         one alone. The word holds no colon without that backslash, no ';', '#' or \
         control byte, no white space at either end, and is not '-'. A '$' of DEVICE reaches \
         fio as written: fio replaces ${{NAME}} and the keywords $pagesize, $mb_memory and \
         $ncpus in the values of a job file, and DEVICE is a word of its command line. DEVICE is UTF-8: fio \
         writes each byte of the word into its JSON as it is, with one backslash added ahead \
         of a backslash and a double quote, and measure-judge fio refuses an output \
         that is not UTF-8. measure-judge fio refuses an output whose file name breaks these \
         rules of form. It checks that one \
         name alone and no identity of the device behind it. DEVICE is a block device or an \
         existing regular file: the job file makes no file at an absent path, and the prefill \
         extends a regular file that is shorter than the span. \
         measure-judge fio judges the output of fio 3.32 alone: its fio version reads \
         exactly fio-3.32. DEVICE and every \
         directory of its path exist before fio starts: fio makes the missing directories \
         of the path, with mode 0700 less the bits that the process's umask clears, before \
         it fails on an absent file, and no option of \
         the job file prevents that."
    );
    assert!(joined.contains(&device), "{text}");
    let receipt = "An output that fio writes under that command run by hand has no receipt, so \
                   measure-judge fio calls its lines diagnostic and refuses it with --targets; \
                   measure-judge fio-run writes the job file, starts fio with that command and \
                   writes the receipt that measure-judge fio --targets requires.";
    assert_eq!(joined.matches(receipt).count(), 1, "{text}");
    let blocked = "A run by hand starts that command with SIGUSR1 blocked, as behind env \
                   --block-signal=USR1, or sends fio no SIGUSR1 while it runs: the usage text of \
                   measure-judge states the rule, and measure-judge fio-run starts fio with \
                   SIGUSR1 blocked.";
    assert_eq!(joined.matches(blocked).count(), 1, "{text}");
    let whole = |line: &str| line.strip_prefix("  ") == Some(command);
    assert!(
        text.split('\n').any(whole),
        "one line holds {command}: {text}"
    );
    let run = tool(&["fio", "--workload", workload]);
    let text = String::from_utf8_lossy(&run.stderr);
    assert!(text.contains("unknown word \"fio\""), "{text}");
    let run = tool(&["fio-job"]);
    let text = String::from_utf8_lossy(&run.stderr);
    assert!(text.contains("--workload is missing"), "{text}");
}

/// `limits` returns `(soft, hard)` in the row's unit; `None` stands for `unlimited`.
fn limits(name: &str) -> (Option<u64>, Option<u64>) {
    let text = fs::read_to_string("/proc/self/limits").expect("the process limits read");
    let row = text.lines().find_map(|line| line.strip_prefix(name));
    let mut columns = row.expect("the limits hold the row").split_whitespace();
    let mut limit = || match columns.next().expect("the row holds two limits") {
        "unlimited" => None,
        bytes => Some(bytes.parse().expect("a limit is a number")),
    };
    (limit(), limit())
}

/// `SIGXFSZ` has a core-dumping default action. A zero `RLIMIT_CORE` suppresses the core file the
/// kernel writes directly for a child that ends by the signal; Linux ignores the limit when it
/// pipes the dump to a handler.
#[test]
fn a_child_under_the_file_size_limit_holds_a_core_limit_of_0() {
    let mut shell = Command::new("sh");
    shell.args(["-c", "ulimit -c"]);
    file_size::started(&mut shell, libc::SIG_DFL, Some(0));
    let run = shell.output().expect("the shell starts");
    let text = String::from_utf8_lossy(&run.stderr);
    assert_eq!(String::from_utf8_lossy(&run.stdout), "0\n", "{text}");
}

fn address_space_limited(command: &mut Command, bytes: u64) {
    use std::os::unix::process::CommandExt;
    let (soft, hard) = limits("Max address space");
    let bound = libc::rlimit {
        rlim_cur: soft.map_or(bytes, |soft| soft.min(bytes)),
        rlim_max: hard.unwrap_or(libc::RLIM_INFINITY),
    };
    // SAFETY: the closure runs in the child between fork and exec. It calls `setrlimit`, a
    // system call that takes no lock and allocates nothing, and reads `errno`.
    unsafe {
        command.pre_exec(move || match libc::setrlimit(libc::RLIMIT_AS, &bound) {
            0 => Ok(()),
            _ => Err(std::io::Error::last_os_error()),
        });
    }
}

fn ends_by_the_signal_and_exits_3_where_it_is_ignored(scratch: &Path, tool: &[&str], note: &str) {
    use std::os::unix::process::ExitStatusExt;
    let lines = scratch.join("lines.txt");
    let run = |disposition: libc::sighandler_t| {
        let mut out = fs::OpenOptions::new();
        let out = out.write(true).create_new(true).open(&lines);
        let mut limited = Command::new(BINARY);
        limited
            .arg(package().join("../.."))
            .args(tool)
            .stdout(out.expect("the output file is made"));
        file_size::started(&mut limited, disposition, Some(0));
        let run = limited.output().expect("the tool starts");
        let written = read(&lines);
        fs::remove_file(&lines).expect("the output file is removed");
        let text = String::from_utf8_lossy(&run.stderr).into_owned();
        (run.status, text, written)
    };
    let (status, text, written) = run(libc::SIG_DFL);
    assert_eq!(status.signal(), Some(libc::SIGXFSZ), "{text}");
    assert_eq!(status.code(), None);
    assert!(written.is_empty());
    let (status, text, written) = run(libc::SIG_IGN);
    assert_eq!(status.code(), Some(3), "{text}");
    assert!(text.contains(note), "{text}");
    assert!(written.is_empty());
}

#[test]
fn a_tape_written_past_a_file_size_limit_ends_by_the_signal_and_exits_3_where_it_is_ignored() {
    let scratch = Bench::new();
    let workload = golden("workload.json");
    let workload = workload.to_str().expect("UTF-8");
    let args = [
        "measure-tape",
        "tape",
        "--workload",
        workload,
        "--seed",
        SEED,
    ];
    let note = "the tape is not written whole";
    ends_by_the_signal_and_exits_3_where_it_is_ignored(scratch.path(), &args, note);
}

fn unlinked(path: &Path, directory: bool) -> Result<(), String> {
    let kind = fs::symlink_metadata(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .file_type();
    match (kind.is_symlink(), directory) {
        (true, _) => Err(format!("{} is a symbolic link", path.display())),
        (false, true) if kind.is_dir() => Ok(()),
        (false, false) if kind.is_file() => Ok(()),
        (false, true) => Err(format!("{} is no directory", path.display())),
        (false, false) => Err(format!("{} is no regular file", path.display())),
    }
}

fn walked(root: &Path) -> Result<Vec<PathBuf>, String> {
    unlinked(root, true)?;
    let (mut pending, mut files) = (vec![root.to_path_buf()], Vec::new());
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).map_err(|error| error.to_string())? {
            let path = entry.map_err(|error| error.to_string())?.path();
            let kind = fs::symlink_metadata(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?
                .file_type();
            if kind.is_dir() {
                pending.push(path);
            } else {
                unlinked(&path, false)?;
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn walked_name(package: &Path, path: &Path) -> Result<String, String> {
    let inside = path
        .strip_prefix(package)
        .map_err(|_| format!("{path:?} stands outside the package"))?;
    let inside = inside
        .to_str()
        .ok_or_else(|| format!("{path:?} is no UTF-8 path"))?;
    Ok(format!("crates/kestrike-tools/{inside}"))
}

/// `source_named` also accepts `.rſ` and `.Rſ` because `ſ` uppercases to `S`.
fn source_named(name: &str) -> bool {
    name.to_uppercase().ends_with(".RS")
}

fn sources(package: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut files = Vec::new();
    for path in walked(&package.join("src"))? {
        let name = walked_name(package, &path)?;
        if source_named(&name) {
            files.push((path, name));
        }
    }
    Ok(files)
}

fn sealed_text(top: &Path, path: &str) -> String {
    let full = top.join(path);
    unlinked(&full, false).unwrap_or_else(|reason| panic!("{reason}"));
    let real = fs::canonicalize(&full).expect("the path resolves");
    let expected = fs::canonicalize(top).expect("the top resolves").join(path);
    assert_eq!(real, expected, "{path} stands behind no link");
    String::from_utf8(read(&full)).expect("UTF-8")
}

fn sealed_in(dir: &Path) -> Result<Vec<String>, String> {
    unlinked(dir, true)?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|name| format!("{name:?}"))?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if !kind.is_file() {
            return Err(format!("{name} is no regular file"));
        }
        if name.starts_with('.') || !source_named(&name) {
            continue;
        }
        if !name.ends_with(".rs") {
            return Err(format!("{name} ends in .rs in another letter case"));
        }
        if !name.ends_with("_tests.rs") {
            paths.push(format!("crates/kestrike-tools/src/measure/{name}"));
        }
    }
    for root in ROOTS {
        paths.push(format!("crates/kestrike-tools/src/tools/{root}"));
    }
    paths.sort();
    Ok(paths)
}

fn sealed() -> Vec<String> {
    sealed_in(&package().join("src/measure")).expect("src/measure lists")
}

fn tool_root(path: &str) -> Option<&'static str> {
    let name = path.strip_prefix("crates/kestrike-tools/src/tools/")?;
    ROOTS.into_iter().find(|root| *root == name)
}

/// The build script writes this `path` attribute on the declaration of `root` in the generated
/// list.
fn listed_path(root: &str) -> String {
    let path = format!("{}/src/tools/{root}", env!("CARGO_MANIFEST_DIR"));
    format!("[path = {path:?}]")
}

#[derive(Clone, Copy, Default)]
struct Tree<'a> {
    lib: &'a str,
    main: &'a str,
    module: &'a str,
    tools: &'a str,
    list: &'a str,
}

/// `Texts` owns the texts of `LIB`, `MAIN`, `MODULE` and `TOOLS`. The caller supplies the
/// generated list to `Texts::tree`.
struct Texts {
    lib: String,
    main: String,
    module: String,
    tools: String,
}

impl Texts {
    fn read(top: &Path) -> Result<Texts, String> {
        rooted(&sealed_text(top, MANIFEST))?;
        discovered(&top.join("crates/kestrike-tools/src"))?;
        let [lib, main, module, tools] =
            [LIB, MAIN, MODULE, TOOLS].map(|path| sealed_text(top, path));
        Ok(Texts {
            lib,
            main,
            module,
            tools,
        })
    }

    fn tree<'a>(&'a self, list: &'a str) -> Tree<'a> {
        Tree {
            lib: &self.lib,
            main: &self.main,
            module: &self.module,
            tools: &self.tools,
            list,
        }
    }
}

/// `rooted` checks the crate-root paths declared in the manifest `text`.
fn rooted(text: &str) -> Result<(), String> {
    let refusal = |reason: String| format!("{MANIFEST}: {reason}");
    let document = toml::de::DeTable::parse(text).map_err(|error| refusal(error.to_string()))?;
    let document = document.get_ref();
    let package = document
        .get("package")
        .and_then(|package| package.get_ref().as_table())
        .ok_or_else(|| refusal("package is no table".to_owned()))?;
    let own = package.get("name").and_then(|name| name.get_ref().as_str());
    let own = own.ok_or_else(|| refusal("package.name is no string".to_owned()))?;
    let mut named = Vec::new();
    if let Some(lib) = document.get("lib") {
        let lib = lib.get_ref().as_table();
        let lib = lib.ok_or_else(|| refusal("lib is no table".to_owned()))?;
        named.extend(lib.get("path").map(|path| ("lib", path.get_ref())));
    }
    for kind in ["bin", "example", "test", "bench"] {
        let Some(targets) = document.get(kind) else {
            continue;
        };
        let unread = || refusal(format!("{kind} is no array of tables"));
        for target in targets.get_ref().as_array().ok_or_else(unread)?.iter() {
            let target = target.get_ref().as_table().ok_or_else(unread)?;
            if let Some(path) = target.get("path") {
                named.push((kind, path.get_ref()));
                continue;
            }
            let name = target.get("name").and_then(|name| name.get_ref().as_str());
            let inferred = match kind {
                "bin" => name != Some(own),
                "bench" => name == Some("bench"),
                _ => false,
            };
            if inferred {
                let name = name.map_or("no name".to_owned(), |name| format!("the name {name:?}"));
                return Err(refusal(format!("{kind} gives {name} and no path")));
            }
        }
    }
    let build = package.get("build");
    let build = build.map(|build| ("package.build", build.get_ref()));
    named.extend(build.filter(|(_, build)| !build.is_bool()));
    for (kind, path) in named {
        let path = path
            .as_str()
            .ok_or_else(|| refusal(format!("{kind} names a root by no string")))?;
        if kind == "lib" {
            if path != "src/lib.rs" {
                return Err(refusal(format!(
                    "lib names the root {path:?} in place of \"src/lib.rs\""
                )));
            }
            continue;
        }
        let parts: Vec<&str> = path.split('/').collect();
        if parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
            return Err(refusal(format!(
                "{kind} names the root {path:?}, which is no path of plain names"
            )));
        }
        if parts[0].to_uppercase() == "SRC" && (kind, path) != ("bin", "src/main.rs") {
            return Err(refusal(format!("{kind} names the root {path:?} under src")));
        }
    }
    Ok(())
}

/// By default, Cargo takes each `.rs` file of `src/bin`, and each `main.rs` one directory below
/// it, as the crate root of a binary.
fn discovered(src: &Path) -> Result<(), String> {
    let held = |reason: String| format!("crates/kestrike-tools/src: {reason}");
    for entry in fs::read_dir(src).map_err(|error| held(error.to_string()))? {
        let name = entry.map_err(|error| held(error.to_string()))?.file_name();
        let name = name
            .into_string()
            .map_err(|name| held(format!("{name:?} is no UTF-8 name")))?;
        if name.to_uppercase() == "BIN" {
            return Err(held(format!(
                "the entry {name:?} stands where Cargo finds the roots of binaries"
            )));
        }
    }
    Ok(())
}

/// `modules_above` returns the texts above the sealed file at `path`, `src/lib.rs` first.
///
/// For `src/measure/mod.rs` the list holds `src/lib.rs` with the edge `mod measure;`. For
/// `src/measure/<stem>.rs` with another stem the list also holds `src/measure/mod.rs` with the
/// edge `mod <stem>;`: rustc resolves a bare macro call in `<stem>.rs` through the
/// `macro_rules!` definitions ahead of that declaration. For a tool root the list holds
/// `src/lib.rs` with the edge `mod tools;`, `src/tools/mod.rs` with its `include!` of the
/// generated list, and the generated list with the root's declaration. The `path` attributes of
/// the generated list bind its module declarations to the files in `ROOTS`.
///
/// # Errors
///
/// `modules_above` returns an error unless `path` names a tool root or
/// `crates/kestrike-tools/src/measure/<stem>.rs` with a nonempty `<stem>` free of `/`.
fn modules_above<'a>(path: &str, tree: &Tree<'a>) -> Result<Vec<Above<'a>>, String> {
    above::loads(tree.main).map_err(|refusal| format!("{MAIN}: {refusal}"))?;
    let above = |path, text, edge: &[&str], whole| Above {
        path,
        text,
        edge: edge.iter().map(|token| (*token).to_owned()).collect(),
        whole,
    };
    let child = |name| ["mod", name, ";"];
    if let Some(root) = tool_root(path) {
        let (attribute, stem) = (listed_path(root), root.trim_end_matches(".rs"));
        let declared = ["#", attribute.as_str(), "pub", "mod", stem, ";"];
        let mut texts = vec![above(LIB, tree.lib, &child("tools"), false)];
        texts.push(above(TOOLS, tree.tools, &["include", "!", INCLUDED], true));
        texts.push(above(LIST, tree.list, &declared, true));
        return Ok(texts);
    }
    let stem = path
        .strip_prefix("crates/kestrike-tools/src/measure/")
        .and_then(|name| name.strip_suffix(".rs"))
        .filter(|stem| !stem.is_empty() && !stem.contains('/'))
        .ok_or_else(|| format!("{path} is no sealed file's path"))?;
    let mut texts = vec![above(LIB, tree.lib, &child("measure"), false)];
    if stem != "mod" {
        texts.push(above(MODULE, tree.module, &child(stem), false));
    }
    Ok(texts)
}

const KEYWORDS: [&str; 22] = [
    "as", "break", "const", "continue", "dyn", "else", "for", "if", "impl", "in", "let", "loop",
    "match", "move", "mut", "pub", "ref", "return", "static", "use", "where", "while",
];

/// `MACROS` lists the macro names `scan` permits in bare calls: `std` macros and `accessors`.
/// `scan` permits a bare `accessors` call only in the textual scope of the `src/measure/mod.rs`
/// definition or behind the file's own copy of `ACCESSORS`.
#[rustfmt::skip]
const MACROS: [&str; 21] = [
    "accessors", "assert", "assert_eq", "assert_ne", "debug_assert", "debug_assert_eq",
    "debug_assert_ne", "eprint", "eprintln", "format", "format_args", "matches", "panic", "print",
    "println", "todo", "unimplemented", "unreachable", "vec", "write", "writeln",
];

/// `scan` permits one exact copy of `ACCESSORS` in `src/measure/mod.rs`.
const ACCESSORS: &str = "macro_rules! accessors {
    (copied { $($name:ident: $type:ty),* $(,)? } borrowed { $($by:ident: $view:ty),* $(,)? }) => {
        $(pub fn $name(&self) -> $type { self.$name })*
        $(pub fn $by(&self) -> &$view { &self.$by })*
    };
}
";

fn defined(
    text: &str,
    entries: &[rust_tokens::Entry],
    tops: &[usize],
) -> Option<(std::ops::Range<usize>, usize)> {
    let start = text.find(ACCESSORS)?;
    let place = tops
        .iter()
        .position(|at| entries[*at].range().start == start)?;
    above::begins(text, entries, tops, place, "macro_rules ! accessors").ok()?;
    Some((start..start + ACCESSORS.len(), entries[tops[place]].line()))
}

/// The seal's cases read the tokens of the sealed files through `scan`, the impl headers of the
/// crate's other source files through `impls::outside`, and each Rust file under the package's
/// `src` through `above::macro_use`.
/// `scan` admits a path whose root is in `names::ROOTS` or is a name the file binds.
/// `scan` counts a type parameter as bound from its list to the end of its item, items nested in
/// that item included, although Rust resolves the parameter's name afresh inside a nested item.
/// A file of the module can share a tool root's file name, so `scan` classes the sealed file by
/// its checkout-relative `path`.
fn scan(text: &str, path: &str, modules: &[String], above: &[Above<'_>]) -> Result<(), String> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".rs").expect("a Rust file");
    let submodule = file != "mod.rs" && tool_root(path).is_none();
    let shadows = above::shadows(above)?;
    let tokens = above::lexed(text)?;
    let entries = tokens.entries();
    let tops = above::top_level(entries);
    if let Some(line) = above::conditional(text, entries, &tops) {
        return Err(format!("{file}: line {line} holds an inner cfg attribute"));
    }
    let admitted: Vec<&str> = MACROS.into_iter().chain(["cfg"]).collect();
    let (bound, uses, parameters) =
        names::bound(text, entries, &admitted).map_err(|fault| format!("{file}: {fault}"))?;
    if text.matches(ACCESSORS).count() > usize::from(file == "mod.rs") {
        return Err("the accessors macro stands once, in mod.rs".to_owned());
    }
    let copy = defined(text, entries, &tops).map(|(copy, _)| copy);
    let held = |index: usize| {
        let start = entries[index].range().start;
        copy.as_ref().is_some_and(|held| held.contains(&start))
    };
    let module = above.iter().find(|text_above| text_above.path == MODULE);
    let module_line = module.and_then(|module| {
        let tokens = above::lexed(module.text).ok()?;
        let entries = tokens.entries();
        defined(module.text, entries, &above::top_level(entries)).map(|(_, line)| line)
    });
    let own = |shadow: &above::Shadow<'_>| {
        shadow.name == "accessors" && shadow.path == MODULE && Some(shadow.line) == module_line
    };
    let declared_behind = shadows.iter().any(own);
    let places: HashMap<(Option<usize>, usize), usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| ((entry.group(), entry.place()), index))
        .collect();
    let step = |index: Option<usize>, by: isize| -> Option<usize> {
        let entry = &entries[index?];
        let place = entry.place().checked_add_signed(by)?;
        places.get(&(entry.group(), place)).copied()
    };
    let word = |index: Option<usize>| -> &str {
        let Some(entry) = index.map(|index| &entries[index]) else {
            return "";
        };
        match entry.kind() {
            Kind::Group { .. } => &text[entry.range()],
            _ => above::spelled(text, entry),
        }
    };
    let own_path = format!("[path = \"{stem}_tests.rs\"]");
    let gated_tests = |path: usize| {
        let at = Some(path);
        submodule
            && word(at) == own_path
            && word(step(at, -1)) == "#"
            && word(step(at, -2)) == "[cfg(test)]"
            && word(step(at, -3)) == "#"
            && [1, 2, 3].map(|by| word(step(at, by))) == ["mod", "tests", ";"]
    };
    let visibility = |index: usize| {
        let group = entries[index].group();
        group.is_some_and(|group| {
            let parenthesis = matches!(
                entries[group].kind(),
                Kind::Group {
                    bracket: Bracket::Parenthesis,
                    ..
                }
            );
            parenthesis
                && entries[index].place() == 0
                && step(Some(index), 1).is_none()
                && word(step(Some(group), -1)) == "pub"
        })
    };
    let behind_path = |index: usize| {
        let mut group = entries[index].group();
        while let Some(at) = group {
            if word(step(Some(at), -1)) == "::" {
                return true;
            }
            group = entries[at].group();
        }
        false
    };
    for (index, entry) in entries.iter().enumerate() {
        let line = entry.line();
        let at = Some(index);
        let (before, after) = (step(at, -1), step(at, 1));
        let keyword =
            matches!(entry.kind(), Kind::Ident { raw: false }) && KEYWORDS.contains(&word(at));
        let called = matches!(entry.kind(), Kind::Ident { .. })
            && !keyword
            && word(after) == "!"
            && step(after, 1)
                .is_some_and(|next| matches!(entries[next].kind(), Kind::Group { .. }));
        let bare = called && word(before) != "::";
        if bare
            && let Some(shadow) = shadows
                .iter()
                .find(|shadow| shadow.name == word(at) && !own(shadow))
        {
            let above::Shadow {
                name,
                path,
                line: defined,
            } = shadow;
            return Err(format!(
                "{file}: line {line} calls {name}, which line {defined} of {path} defines"
            ));
        }
        let start = entry.range().start;
        let defined_ahead = copy.as_ref().is_some_and(|copy| copy.end <= start);
        if bare && word(at) == "accessors" && !(declared_behind || defined_ahead) {
            return Err(format!(
                "{file}: line {line} calls accessors outside the scope of the module's definition"
            ));
        }
        let refused = match entry.kind() {
            Kind::Ident { .. } => match word(at) {
                "crate" if visibility(index) => false,
                "crate" if word(after) != "::" || word(step(after, 1)) != "measure" => {
                    let named = match word(after) {
                        "::" => format!("::{}", word(step(after, 1))),
                        _ => String::new(),
                    };
                    return Err(format!("line {line} names crate{named}"));
                }
                "super" => !submodule || word(before) == "::" || behind_path(index),
                "include" | "include_str" | "include_bytes" | "cfg_attr" | "cfg_select"
                | "target_os" | "target_family" | "target_vendor" | "target_env" => true,
                "env" => word(after) != "::" || word(step(after, 1)) != "consts",
                "time" | "Instant" | "SystemTime" | "UNIX_EPOCH" => true,
                "cfg" => {
                    let predicate = if word(after) == "!" {
                        step(after, 1)
                    } else {
                        after
                    };
                    word(predicate) != "(test)"
                }
                "macro_rules" => !held(index),
                "extern" => true,
                name if called => !MACROS.contains(&name),
                "mod" if word(step(after, 1)).starts_with('{') => {
                    return Err(format!("{file}: line {line} holds a module with a body"));
                }
                "mod" if word(step(after, 1)) == ";" => {
                    let name = word(after);
                    let listed = file == "mod.rs" && modules.iter().any(|module| module == name);
                    let tests = name == "tests" && before.is_some_and(gated_tests);
                    !(listed || tests)
                }
                name if word(after) == "::"
                    && !matches!(word(before), "::" | ".")
                    && !uses.iter().any(|tree| tree.contains(&index)) =>
                {
                    let own = parameters
                        .iter()
                        .any(|(parameter, item)| parameter == name && item.contains(&start));
                    let bound = own || bound.iter().any(|bound| bound == name);
                    if !names::ROOTS.contains(&name) && !bound {
                        return Err(format!("{file}: line {line} names {name}"));
                    }
                    false
                }
                _ => false,
            },
            Kind::Punct if word(at) == "::" => {
                let closes_parameters = |close: usize| {
                    let (mut at, mut depth) = (Some(close), 0);
                    while let Some(index) = at {
                        match word(at) {
                            ">" => depth += 1,
                            "<" if depth == 1 => {
                                return matches!(word(step(at, -1)), "impl" | "for");
                            }
                            "<" => depth -= 1,
                            _ => {}
                        }
                        at = step(Some(index), -1);
                    }
                    false
                };
                let root = before.is_none_or(|before| match entries[before].kind() {
                    Kind::Ident { raw } => !raw && KEYWORDS.contains(&word(Some(before))),
                    Kind::Punct => word(Some(before)) != ">" || closes_parameters(before),
                    _ => true,
                });
                if root {
                    return Err(format!(
                        "line {line} names a path from the root of the crates"
                    ));
                }
                false
            }
            Kind::Punct => word(at) == "$" && !held(index),
            Kind::Group {
                bracket: Bracket::Square,
                ..
            } => {
                let first = entries.get(index + 1).filter(|next| next.group() == at);
                let attribute =
                    word(before) == "#" || word(before) == "!" && word(step(before, -1)) == "#";
                attribute
                    && first
                        .is_some_and(|first| word(Some(index + 1)) == "path" && first.group() == at)
                    && !gated_tests(index)
            }
            _ => false,
        };
        if refused {
            let code = text.lines().nth(line - 1).unwrap_or_default().trim();
            return Err(format!("line {line}: {code}"));
        }
    }
    Ok(())
}

#[test]
fn the_sealed_files_name_nothing_outside_the_module_and_std() {
    let top = package().join("../..");
    let paths = sealed();
    let file = |path: &str| path.rsplit('/').next().expect("a file name").to_owned();
    let modules: Vec<String> = paths
        .iter()
        .filter(|path| path.contains("/src/measure/"))
        .map(|path| file(path).trim_end_matches(".rs").to_owned())
        .collect();
    let texts = Texts::read(&top).expect("the manifest names the two crate roots");
    let (own, tools) = (&texts.module, &texts.tools);
    let tree = texts.tree(TOOL_LIST);
    let scanned = |text: &str, path: &str| scan(text, path, &modules, &modules_above(path, &tree)?);
    assert!(
        own.contains("macro_rules! accessors {"),
        "mod.rs defines accessors"
    );
    for path in &paths {
        let text = sealed_text(&top, path);
        assert_eq!(scanned(&text, path), Ok(()), "{path}");
        let planted = format!("use crate::json;\n{text}");
        let refusal = Err("line 1 names crate::json".to_owned());
        assert_eq!(scanned(&planted, path), refusal, "{path}");
    }
    for planted in [
        "    use regex::Regex;",
        "pub use sha2::Sha256;",
        "let d = sha2::Sha256::digest(bytes);",
        "use {regex::Regex};",
        "let d = ::sha2::Sha256::new();",
        "use ::kestrike_tools::json;",
        "let m = ::core::mem::size_of::<u8>();",
        "use core::mem;",
        "use alloc::vec::Vec;",
        "fn f<T>() where ::core::mem::ManuallyDrop<T>: Sized {}",
        "impl<T> ::core::fmt::Debug for W<T> {}",
        "use super::super::json;",
        "use super::{reader, super::json};",
        "use super::{{super::json}};",
        "use super::{reader, super as root};",
        "use crate::measure::{super::json};",
        "let x = include_bytes!(\"a.bin\");",
        "#[cfg(target_family = \"wasm\")]",
        "#[cfg(target_vendor = \"apple\")]",
        "#[cfg(target_env = \"gnu\")]",
        "cfg_select! { test => {} }",
        "#[cfg(r#unix)]",
        "let w = cfg!(r#windows);",
        "pub(crate) use crate as k;",
        "use super::{super::json};",
        "#[path = \"../json.rs\"]",
        "#![path = \"../json/mod.rs\"]",
        "#[path = \"workload_tests.rs\"]",
        "include!(\"../json.rs\");",
        "#[cfg(target_os = \"linux\")]",
        "extern crate libc;",
        "let x = crate::args::Reader::new();",
        "mod json;",
        "mod helper; // note",
        "pub(crate) mod helper;",
        "use regex as re;",
        "use sha2 as digest;",
        "use {sha2 as digest, std::io};",
        "use {\n    std::io,\n    sha2 as digest,\n};",
        "use crate as k;",
        "use crate::{measure, args};",
        "    target_os = \"linux\",",
        "use libc;",
        "pub(crate) use sha2;",
        "include_str!(\"../../Cargo.toml\");",
        "#[cfg_attr(test, path = \"x.rs\")]\nmod x;",
        "#[cfg(unix)]",
        "let w = cfg!(windows);",
        "#[cfg(any(\n    test,\n    all(\n        unix\n    )\n))]",
        "#[cfg(debug_assertions)]",
        "#[cfg(not(test))]",
        "#[cfg(feature = \"x\")]",
        "#[cfg(target_pointer_width = \"64\")]",
        "#[cfg(any(test, target_arch = \"aarch64\"))]",
        "let big = cfg!(target_endian = \"big\");",
        "let checked = cfg!(overflow_checks);",
        "let span = std::env::var(\"SPAN\");",
        "let args = std::env::args();",
        "use std::env;",
        "use std::env::{self, consts};",
        "use std::env as environment;",
        "let began = std::time::Instant::now();",
        "use std::time as clock;",
        "let began = Instant::now();",
        "let now = SystemTime::now();",
        "let since = now.duration_since(UNIX_EPOCH);",
        "macro_rules! root { ($v:tt ($c:tt)) => { $c::json::Value } }\npub type Outside = root!(pub(crate));",
        "macro_rules! up { ($s:tt) => { $s::$s::json::Value } }\npub type Outside2 = up!(super);",
        "macro_rules! ahead { ($c:ident) => { $c::json::Value } }",
        "macro_rules! behind { ($c:ident) => { std::$c::Value } }",
        "macro_rules! tokens { ($t:tt) => { $t } }",
        "macro_rules! whole { ($p:path) => { $p } }",
        "use ::std::io::Write;",
        "let x = ::std::io::stdout();",
        "fn f<T>() where ::std::io::Stdout: Sized {}",
        "unsafe extern \"C\" {\n    safe fn getpid() -> i32;\n}",
        "extern \"C\" fn callback() {}",
        "let digest = outside_digest!(bytes);",
        "let v = r#match!(x);",
        "tools!(tape);",
        "let home = env!(\"HOME\");",
        "impl<T> ::sha2::Digest for W<T> {}",
        "impl<T: Into<u8>> ::sha2::Digest for W<T> {}",
        "fn f<F: for<'a> ::sha2::Digest>() {}",
        "let flag = libc::O_NONBLOCK;",
        "let value = json::Value::Null;",
        "use std::io::*;",
        "use std::io::{self as stream};\nlet out = io::stdout();",
        "fn f<T>() { let size = U::default(); let other = U::BITS; let third = V::new(); }",
        "macro_rules! load { ($attr:ident, $name:ident) => { #[$attr = \"../ownership.rs\"] mod $name; } }",
        "macro_rules! module { ($name:ident) => { mod $name; } }",
        "macro_rules! attribute { ($attr:ident) => { #[$attr = \"../ownership.rs\"] mod tape; } }",
        "macro_rules! gated { ($attr:ident (test)) => { #[$attr(unix)] const ONLY_ON_UNIX: bool = true; } }",
        "macro_rules! typed { ($value:expr, $kind:ty) => { $value as $kind } }",
        "macro_rules! empty { () => {}; }",
        ACCESSORS,
    ] {
        assert!(rust_tokens::read(planted).is_ok(), "{planted} lexes");
        assert!(scanned(planted, TAPE).is_err(), "{planted}");
    }
    let own_tests = |name: &str| {
        let stem = name.trim_end_matches(".rs");
        format!("#[cfg(test)]\n#[path = \"{stem}_tests.rs\"]\nmod tests;")
    };
    let roots = ROOTS.map(|root| format!("crates/kestrike-tools/src/tools/{root}"));
    for path in [MODULE, &roots[0], &roots[1]] {
        assert!(scanned("use super::args;", path).is_err(), "{path}");
        assert!(scanned("mod tests;", path).is_err(), "{path}");
        assert!(scanned("use crate as k;", path).is_err(), "{path}");
        assert!(scanned(&own_tests(&file(path)), path).is_err(), "{path}");
    }
    for root in ROOTS {
        let path = format!("crates/kestrike-tools/src/measure/{root}");
        let declared = format!("{own}pub mod {};\n", root.trim_end_matches(".rs"));
        let tree = Tree {
            module: &declared,
            ..tree
        };
        let scanned = |text: &str| scan(text, &path, &modules, &modules_above(&path, &tree)?);
        assert_eq!(scanned("use super::reader;"), Ok(()), "{path}");
        assert_eq!(scanned(&own_tests(root)), Ok(()), "{path}");
    }
    for path in [MODULE, TAPE, &roots[0], &roots[1]] {
        for (inner, line) in [
            ("#![cfg(test)]\nconst N: u8 = 0;", 1),
            ("//! The file.\n#![r#cfg(test)]\nconst N: u8 = 0;", 2),
        ] {
            assert!(rust_tokens::read(inner).is_ok(), "{inner} lexes");
            let name = file(path);
            let refusal = Err(format!("{name}: line {line} holds an inner cfg attribute"));
            assert_eq!(scanned(inner, path), refusal, "{path}: {inner}");
        }
    }
    let defined = tools
        .lines()
        .position(|line| line == "macro_rules! tools {");
    let defined = defined.expect("tools/mod.rs defines tools") + 1;
    for root in &roots {
        let name = file(root);
        let refusal = Err(format!(
            "{name}: line 1 calls tools, which line {defined} of {TOOLS} defines"
        ));
        assert_eq!(scanned("tools!(tape);", root), refusal, "{root}");
    }
    let refusal = Err("line 1: tools!(tape);".to_owned());
    assert_eq!(scanned("tools!(tape);", TAPE), refusal);
    assert!(scanned("pub mod json;", MODULE).is_err());
    assert!(scanned("pub mod foo; // note", MODULE).is_err());
    assert_eq!(scanned("pub mod tape;", MODULE), Ok(()));
    assert_eq!(scanned(ACCESSORS, MODULE), Ok(()));
    let twice = format!("{ACCESSORS}{ACCESSORS}");
    let other = ACCESSORS.replacen("$type:ty", "$type:tt", 1);
    let beside = format!("{ACCESSORS}macro_rules! empty {{ () => {{}}; }}");
    for changed in [&twice, &other, &beside] {
        assert!(rust_tokens::read(changed).is_ok(), "{changed} lexes");
        assert!(scanned(changed, MODULE).is_err(), "{changed}");
    }
    for redirected in ["#[cfg_attr(test, path = \"x.rs\")]", "#[r#path = \"x.rs\"]"] {
        let text = format!("{redirected}\npub mod tape;");
        assert!(rust_tokens::read(&text).is_ok(), "{redirected} lexes");
        assert!(scanned(&text, MODULE).is_err(), "{redirected}");
    }
    for visible in [
        "let tested = cfg!(test);",
        "let os = std::env::consts::OS;",
        "use std::env::consts::{ARCH, OS};",
        "accessors!(copied {} borrowed {});",
        "let rows = vec![format!(\"{}\", 1)];",
        "let rows = vec![std::format!(\"{}\", 1)];",
        "let text = r#format!(\"{}\", 1);",
        "if !(a && b) { return !(c); }",
        "let differs = a != (b);",
        "use std::io;\nlet out = io::stdout();",
        "use std::io as stream;\nlet out = stream::stdout();",
        "use std::io::{self, Write};\nlet out = io::stdout();",
        "use std::{collections::HashSet, fmt};\nlet set = HashSet::<u8>::new();\nlet none = fmt::Error;",
        "enum Kind { First }\nlet kind = Kind::First;",
        "enum E { V }\nuse E::V;\nlet v = V;",
        "use E::V;\nenum E { V }",
        "let name = AsRef::<str>::as_ref(&text);",
        "let all = IntoIterator::into_iter(rows);",
        "fn first<T: Default, const N: usize>() -> T { T::default() }",
        "impl<'v, V: Clone> Holder<V> { fn held() -> V { V::clone(&Self::one()) } }",
        "fn each<F: Fn(u8) -> u8, T: Default>(f: F) -> T { T::default() }",
        "let all = rows.iter().map(u64::from).collect::<Vec<u64>>();",
        "pub(crate) fn f() {}",
        "pub(crate) const N: u64 = 1;",
        "pub(in crate::measure) fn f() {}",
        "use {super::reader, std::io};",
        "use super::{reader, sha256};",
        "fn f() {\n    #![cfg(test)]\n}",
        "fn f() -> impl Sized + use<> {}\nconst W: u8 = write(0);",
        "fn r#use() {}\nlet out = r#use();\nconst W: u8 = write(0);",
        "type r#use = u8;\nconst MAX: u8 = r#use::MAX;",
        "enum r#match { V }\nlet v = r#match::V;",
        "use std::io as r#as;\nlet e = r#as::Error;",
        "enum r#as { V }\nuse r#as::V;\nlet v = V;",
        "fn first<r#const: Default>() -> r#const { r#const::default() }",
        "fn f() -> impl Sized + use<> {}\nuse std::io;\nlet out = io::stdout();",
    ] {
        assert_eq!(scanned(visible, TAPE), Ok(()), "{visible}");
    }
    let clean = concat!(
        "use super::reader;\nuse std::io;\nuse crate::measure::tape;\nlet n = u64::MAX;\n",
        "let w = v.windows(2);\nlet t = Vec::<u8>::new();\nenum Caf\u{e9} { Item }\nlet c = Caf\u{e9}::Item;\n",
        "/// The bound is \u{2264}u64::MAX.\n// Uses \u{201c}std::io::Write\u{201d}.\n",
        "let s = \"sha2::Sha256 and crate::json\";\n",
    );
    let gated = "#[cfg(test)]\n#[path = \"tape_tests.rs\"]\nmod tests;";
    assert_eq!(scanned(&format!("{clean}{gated}"), TAPE), Ok(()));
    for (planted, name) in [
        ("let d = sha2::Sha256::digest(bytes);", "sha2"),
        ("let flag = libc::O_NONBLOCK;", "libc"),
        ("let value = json::Value::Null;", "json"),
        ("use regex as re;", "regex"),
    ] {
        let refusal = Err(format!("tape.rs: line 1 names {name}"));
        assert_eq!(scanned(planted, TAPE), refusal, "{planted}");
    }
    let admitted: Vec<&str> = [
        ("fn sha2() {}\nlet d = sha2::Sha256::digest(bytes);", "line 2 names sha2"),
        ("const sha2: u8 = 0;\nlet d = sha2::Sha256::digest(bytes);", "line 2 names sha2"),
        ("static libc: u8 = 0;\nlet flag = libc::O_NONBLOCK;", "line 2 names libc"),
        ("fn f() { use std::io as toml; }\nlet t = toml::Value::Integer(1);", "line 2 names toml"),
        ("fn f<const N: usize>() {}\nlet bits = N::BITS;", "line 2 names N"),
        ("fn sha2() {}\ntype T = sha2::Sha256;", "line 2 names sha2"),
        ("fn f() { struct libc; }\nlet flag = libc::O_NONBLOCK;", "line 2 names libc"),
        ("fn f() { enum E { V } }\nuse E::V;", "line 2 names E"),
        ("fn f<sha2>() {}\nfn g() { let _ = sha2::Sha256::new(); }", "line 2 names sha2"),
        ("struct W<libc>(libc);\nlet flag = libc::O_NONBLOCK;", "line 2 names libc"),
        ("impl<regex> W<regex> { fn f() {} }\nfn g() { let r = regex::Regex::new(\"a\"); }", "line 2 names regex"),
        ("mod inner { use std::io as sha2; }\nlet d = sha2::Sha256::digest(bytes);", "line 1 holds a module with a body"),
        ("mod inner { pub struct sha2; }\nlet d = sha2::Sha256::digest(bytes);", "line 1 holds a module with a body"),
        ("mod sha2 { fn f() { let d = sha2::Sha256::digest(bytes); } }", "line 1 holds a module with a body"),
        ("use std::io as sha2;\nmod inner { fn f() { let _ = sha2::Sha256::new(); } }", "line 2 holds a module with a body"),
        ("pub use std::io as sha2;\nmod inner { fn f() { let d = sha2::Sha256::digest(bytes); } }", "line 2 holds a module with a body"),
        ("fn f() -> impl Sized + use<> {}\ntype Hasher = sha2::Sha256;", "line 2 names sha2"),
        ("fn f<'a, T>(x: &'a T) -> impl Sized + use<'a, T> { x }\nlet d = sha2::Sha256::new();", "line 2 names sha2"),
        ("fn r#use() {}\ntype Hasher = sha2::Sha256;", "line 2 names sha2"),
        ("fn f() -> impl Sized + use<> {}\nuse regex::Regex;", "line 2 names regex"),
        ("fn r#use() {}\nuse crate::measure as vec;", "line 2 binds vec as an alias"),
        ("let v = r#use::X;", "line 1 names use"),
        ("pub use r#as::Regex;", "line 1 names as"),
        ("pub const W: u16 = r#type as u16;\npub type T = r#as::Thing;", "line 2 names as"),
        ("pub const W: u16 = union as u16;\npub type T = r#as::Thing;", "line 2 names as"),
        ("const W: u16 = r#fn as <regex::Regex as T>::Out;", "line 1 names regex"),
        ("const W: u16 = union as <regex::Regex as T>::Out;", "line 1 names regex"),
        ("static P: *const Vec<regex::Regex> = std::ptr::null();", "line 1 names regex"),
        ("let pair = (r#impl < regex, regex::Regex::new(\"a\"));", "line 1 names regex"),
    ]
    .into_iter()
    .filter(|(planted, refusal)| {
        assert!(rust_tokens::read(planted).is_ok(), "{planted} lexes");
        scanned(planted, TAPE) != Err(format!("tape.rs: {refusal}"))
    })
    .map(|(planted, _)| planted)
    .collect();
    assert!(admitted.is_empty(), "the scan admits {admitted:?}");
    for ungated in [
        "#[path = \"tape_tests.rs\"]\nmod tests;",
        "#[cfg(test)]\nmod tests;",
        "mod tests;",
    ] {
        let text = format!("{clean}{ungated}");
        assert!(scanned(&text, TAPE).is_err(), "{ungated}");
    }
}

type Row = (String, Result<(), String>);

fn differing(rows: Vec<Row>) -> Vec<Row> {
    let scanned = |(text, wanted): Row| {
        assert!(rust_tokens::read(&text).is_ok(), "{text} lexes");
        let tree = Tree {
            lib: "pub mod measure;",
            module: "pub mod tape;",
            ..Tree::default()
        };
        let given = modules_above(TAPE, &tree).and_then(|above| scan(&text, TAPE, &[], &above));
        (given != wanted).then_some((text, given))
    };
    rows.into_iter().filter_map(scanned).collect()
}

#[test]
fn a_use_that_binds_a_called_macro_name_by_an_alias_or_from_outside_std_is_refused() {
    let alias =
        |line: usize, name: &str| Err(format!("tape.rs: line {line} binds {name} as an alias"));
    let outside = |line: usize, name: &str| {
        Err(format!(
            "tape.rs: line {line} imports {name} from outside std"
        ))
    };
    let mut rows: Vec<Row> = [
        (
            "const _: u8 = { use crate::measure as vec; vec!() };",
            alias(1, "vec"),
        ),
        (
            "use crate::measure as cfg;\nlet tested = cfg!(test);",
            alias(1, "cfg"),
        ),
        (
            "use crate::measure as r#vec;\nlet rows = r#vec!();",
            alias(1, "vec"),
        ),
        (
            "use {\n    std::io,\n    crate::measure as format,\n};",
            alias(3, "format"),
        ),
        ("use std::{io, format as vec};", alias(1, "vec")),
        ("use crate::measure::{self as write};", alias(1, "write")),
        (
            "fn f() {\n    if true {\n        use super::reader as matches;\n    }\n}",
            alias(3, "matches"),
        ),
        ("use crate::measure::format;", outside(1, "format")),
        ("use self::{reader, write};", outside(1, "write")),
        ("use crate::measure::vec::{self};", outside(1, "vec")),
        (
            "fn f() {\n    use super::{reader, tape::{quoted, panic}};\n}",
            outside(2, "panic"),
        ),
        ("use {std::io, ::kestrike_tools::vec};", outside(1, "vec")),
        ("use ::{std::vec};", outside(1, "vec")),
        ("use std::vec;\nlet rows = vec![1];", Ok(())),
        ("use std::{fmt::write, vec::{self, Vec}};", Ok(())),
        ("use super::format::Line;", Ok(())),
        (
            "fn f() { use std::io::{self as stream, Write as _}; }",
            Ok(()),
        ),
        ("use crate::measure as sealed;", Ok(())),
    ]
    .map(|(text, wanted)| (text.to_owned(), wanted))
    .into();
    for name in MACROS.into_iter().chain(["cfg"]) {
        let aliased = format!("fn f() {{ use crate::measure as {name}; }}");
        rows.push((aliased, alias(1, name)));
        rows.push((format!("use super::{name};"), outside(1, name)));
    }
    assert_eq!(differing(rows), []);
}

#[test]
fn a_top_level_item_under_a_cfg_attribute_binds_no_name_of_the_sealed_file() {
    let names = |line: usize, name: &str| Err(format!("tape.rs: line {line} names {name}"));
    let rows = [
        (
            "#[cfg(test)] enum regex { regex }\nuse regex::regex as vec;\nlet _ = vec!(\"a\");",
            names(2, "regex"),
        ),
        (
            "#[cfg(test)]\nenum regex { regex }\nuse regex::regex;",
            names(3, "regex"),
        ),
        (
            "#[cfg(test)]\nenum sha2 {}\nlet d = sha2::Sha256::digest(bytes);",
            names(3, "sha2"),
        ),
        (
            "#[cfg(test)]\n/// The stand-in.\n#[derive(Debug)]\npub(crate) struct sha2;\nlet d = sha2::Sha256::digest(bytes);",
            names(5, "sha2"),
        ),
        (
            "#[derive(Debug)]\n#[r#cfg(test)]\nunsafe trait libc {}\nlet flag = libc::O_NONBLOCK;",
            names(4, "libc"),
        ),
        (
            "#[cfg(test)]\ntype toml = u8;\nlet t = toml::Value::Integer(1);",
            names(3, "toml"),
        ),
        (
            "#[cfg_attr(test, cfg(test))]\nenum regex { regex }\nuse regex::regex;",
            names(3, "regex"),
        ),
        (
            "#[cfg(test)]\nuse std::io as sha2;\nlet d = sha2::Sha256::digest(bytes);",
            names(3, "sha2"),
        ),
        (
            "#[cfg(test)]\npub use std::{fmt, io as libc};\nlet flag = libc::O_NONBLOCK;",
            names(3, "libc"),
        ),
        (
            "#[cfg(test)]\nuse std::io as regex;\nlet rows = regex::vec!(\"a\");",
            names(3, "regex"),
        ),
        (
            "#[cfg(test)]\n#[path = \"tape_tests.rs\"]\nmod tests;\nlet t = tests::helper();",
            names(4, "tests"),
        ),
        (
            "enum E { V }\n#[cfg(test)]\nenum F { W }\nuse E::V;\nlet e = E::V;",
            Ok(()),
        ),
        (
            "#[cfg(test)]\nconst N: u8 = 0;\nenum E { V }\nuse E::V;\nlet e = E::V;",
            Ok(()),
        ),
        (
            "#[cfg(test)]\nfn f() {}\nuse std::io as stream;\nlet out = stream::stdout();",
            Ok(()),
        ),
        (
            "#[derive(Debug)]\n/// The kind.\npub(crate) enum E { V }\nlet e = E::V;",
            Ok(()),
        ),
        (
            "#[cfg(test)]\nenum E { V }\nenum F { W }\nlet f = F::W;",
            Ok(()),
        ),
    ]
    .map(|(text, wanted)| (text.to_owned(), wanted));
    assert_eq!(differing(rows.into()), []);
}

#[test]
fn a_call_of_a_macro_that_a_module_above_defines_is_refused_by_name() {
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let format = "macro_rules! format { ($($t:tt)*) => { 7u8 } }";
    let under = |lib: &str, text: &str| {
        let tree = Tree {
            lib,
            module: "pub mod tape;",
            ..Tree::default()
        };
        scan(text, TAPE, &[], &modules_above(TAPE, &tree)?)
    };
    let defined = |file: &str, at: usize, name: &str, line: usize, path: &str| {
        Err(format!(
            "{file}: line {at} calls {name}, which line {line} of {path} defines"
        ))
    };
    let raw = format.replacen("format", "r#format", 1);
    let gated = "#[cfg(unix)]\npub mod measure;";
    for (lib, line) in [
        (format!("{format}\npub mod measure;"), 1),
        (format!("{raw}\npub mod measure;"), 1),
        (
            format!("pub mod json;\n#[cfg(unix)]\n{format}\npub(crate) mod measure;"),
            3,
        ),
        (
            format!("pub mod measure;\n{format}\npub mod json;\npub mod measure;"),
            2,
        ),
    ] {
        assert!(rust_tokens::read(&lib).is_ok(), "{lib} lexes");
        assert_eq!(
            under(&lib, call),
            defined("tape.rs", 1, "format", line, LIB),
            "{lib}"
        );
    }
    let ahead = format!("{format}\npub mod measure;");
    assert_eq!(under(&ahead, "let rows = vec![1];"), Ok(()));
    let clean = "pub mod json;\npub mod measure;\npub mod tools;";
    for (text, at) in [
        ("let text = format![\"{}\", 1];", 1),
        ("let text = format! {\"{}\", 1};", 1),
        ("let text = r#format!(\"{}\", 1);", 1),
        ("let rows = vec![\n    0,\n    format!(\"{}\", 1),\n];", 3),
    ] {
        assert_eq!(under(clean, text), Ok(()), "{text}");
        let refusal = defined("tape.rs", at, "format", 1, LIB);
        assert_eq!(under(&ahead, text), refusal, "{text}");
    }
    let qualified = "let rows = vec![std::format!(\"{}\", 1)];";
    assert_eq!(under(&ahead, qualified), Ok(()));
    let keyword = "macro_rules! r#if { ($($t:tt)*) => { 7u8 } }\npub mod measure;";
    assert!(rust_tokens::read(keyword).is_ok(), "{keyword} lexes");
    assert_eq!(under(keyword, "if !(a && b) { return !(c); }"), Ok(()));
    let raw_call = under(keyword, "let v = r#if!(a);");
    assert_eq!(raw_call, defined("tape.rs", 1, "if", 1, LIB));
    let unplaced = Err(format!("{LIB}: the top level holds no mod measure ;"));
    for lib in [
        format!("include!(\"modules.rs\");\n{format}"),
        format!(
            "mod wrap {{\n    {format}\n    #[path = \"../measure/mod.rs\"]\n    pub mod measure;\n}}"
        ),
        format!("pub mod measure {{\n    {format}\n    pub mod tape;\n}}"),
        "pub mod outer;".to_owned(),
    ] {
        assert!(rust_tokens::read(&lib).is_ok(), "{lib} lexes");
        assert_eq!(under(&lib, call), unplaced, "{lib}");
    }
    for (lib, line) in [
        ("#[path = \"sealed/mod.rs\"]\npub mod measure;", 1),
        (
            "#[cfg(unix)]\n#[cfg_attr(all(), path = \"sealed/mod.rs\")]\npub(crate) mod measure;",
            2,
        ),
        (
            "pub mod measure;\n#[r#path = \"sealed/mod.rs\"]\npub mod measure;",
            2,
        ),
        ("pub mod json;\n#[cfg(any())]\npub mod measure;", 2),
        (gated, 1),
        (
            "#[path = \"sealed/mod.rs\"]\n/// The module.\npub mod measure;",
            1,
        ),
        (
            "pub mod json;\n#[cfg(any())]\n/** The module. */\npub(crate) mod measure;",
            2,
        ),
    ] {
        assert!(rust_tokens::read(lib).is_ok(), "{lib} lexes");
        let refusal = Err(format!(
            "{LIB}: line {line} holds an attribute on mod measure ;"
        ));
        assert_eq!(under(lib, call), refusal, "{lib}");
    }
    for lib in [
        "#[cfg(any())]\nunsafe mod measure;",
        "pub mod json;\npub unsafe mod measure;",
    ] {
        assert!(rust_tokens::read(lib).is_ok(), "{lib} lexes");
        let refusal = Err(format!("{LIB}: line 2 holds unsafe ahead of mod measure ;"));
        assert_eq!(under(lib, call), refusal, "{lib}");
    }
    for (lib, line) in [
        ("#![cfg(any())]\npub mod measure;", 1),
        ("//! The crate.\n#![r#cfg(test)]\npub mod measure;", 2),
        ("#![cfg_attr(all(), cfg(any()))]\npub mod measure;", 1),
        (
            "#![forbid(unsafe_code)]\n#![cfg_attr(test, cfg_attr(all(), cfg(any())))]\npub mod measure;",
            2,
        ),
    ] {
        assert!(rust_tokens::read(lib).is_ok(), "{lib} lexes");
        let refusal = Err(format!("{LIB}: line {line} holds an inner cfg attribute"));
        assert_eq!(under(lib, call), refusal, "{lib}");
    }
    let quoted =
        "// macro_rules! format {}\nconst NOTE: &str = \"macro_rules! format {} #[macro_use]\";";
    let beside = "#[path = \"../tests/stand_in/mod.rs\"]\nmod stand_in;\npub mod measure;";
    for lib in [
        clean.to_owned(),
        beside.to_owned(),
        "#![forbid(unsafe_code)]\npub mod measure;".to_owned(),
        format!("pub mod measure;\n{format}"),
        "macro_rules! tools { () => {} }\npub mod measure;".to_owned(),
        format!("mod inner {{\n    {format}\n}}\npub mod measure;"),
        format!("fn f() {{\n    {format}\n}}\npub mod measure;"),
        format!("{quoted}\npub mod measure;"),
        "/// The module.\npub mod measure;".to_owned(),
        "#![forbid(unsafe_code)]\n//! The crate.\npub mod measure;".to_owned(),
        "#[cfg(unix)]\npub mod json;\n/// The module.\npub(in crate) mod measure;".to_owned(),
        "#[cfg(unix)]\nmod inner {}\n/** The module. */\npub mod measure;".to_owned(),
        "#![cfg_attr(test, forbid(unsafe_code))]\npub mod measure;".to_owned(),
        "mod inner {\n    #![cfg(any())]\n}\npub mod measure;".to_owned(),
        "macro_rules! include { ($($t:tt)*) => {} }\nuse inner::*;\npub mod measure;".to_owned(),
    ] {
        assert!(rust_tokens::read(&lib).is_ok(), "{lib} lexes");
        assert_eq!(under(&lib, call), Ok(()), "{lib}");
    }
    let cfg = "macro_rules! cfg { ($($t:tt)*) => { true } }\npub mod measure;";
    let tested = under(cfg, "let tested = cfg!(test);");
    assert_eq!(tested, defined("tape.rs", 1, "cfg", 1, LIB));
    assert_eq!(under(cfg, "#[cfg(test)]\nconst N: u8 = 0;"), Ok(()));
    let unread = under("pub mod measure; )", call).expect_err("the crate root lexes no further");
    assert!(unread.starts_with(&format!("{LIB}: line 1: ")), "{unread}");

    let root = |name: &str, lib: &str, tools: &str, list: &str| {
        let path = format!("crates/kestrike-tools/src/tools/{name}");
        let tree = Tree {
            lib,
            tools,
            list,
            ..Tree::default()
        };
        scan(call, &path, &[], &modules_above(&path, &tree)?)
    };
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));";
    let between = format!("pub mod measure;\n{format}\npub mod tools;");
    assert_eq!(under(&between, call), Ok(()));
    let behind = format!("{include}\n{format}");
    let lib = "pub mod tools;";
    for name in ROOTS {
        let stem = name.trim_end_matches(".rs");
        let attribute = listed_path(name);
        let listed = format!("#{attribute}\npub mod {stem};\ntools!({stem});");
        assert_eq!(root(name, lib, include, &listed), Ok(()), "{name}");
        let refusal = defined(name, 1, "format", 2, LIB);
        assert_eq!(root(name, &between, include, &listed), refusal, "{name}");
        let refusal = defined(name, 1, "format", 2, TOOLS);
        assert_eq!(root(name, lib, &behind, &listed), refusal, "{name}");
        let inactive = format!("#[cfg(any())]\nmod {stem};\n{format}\n{include}");
        let refusal = defined(name, 1, "format", 3, TOOLS);
        assert_eq!(root(name, lib, &inactive, &listed), refusal, "{name}");
        let generated = format!("{format}\n{listed}");
        let refusal = defined(name, 1, "format", 1, LIST);
        assert_eq!(root(name, lib, include, &generated), refusal, "{name}");
        let trailing = format!("{listed}\n{format}");
        let refusal = defined(name, 1, "format", 4, LIST);
        assert_eq!(root(name, lib, include, &trailing), refusal, "{name}");
        let inner = "#![cfg(any())]";
        let refusal = |path: &str| Err(format!("{path}: line 1 holds an inner cfg attribute"));
        let gated = format!("{inner}\n{lib}");
        assert_eq!(root(name, &gated, include, &listed), refusal(LIB), "{name}");
        let gated = format!("{inner}\n{include}");
        assert_eq!(root(name, lib, &gated, &listed), refusal(TOOLS), "{name}");
        let gated = format!("{inner}\n{listed}");
        assert_eq!(root(name, lib, include, &gated), refusal(LIST), "{name}");
        let line = format!("include ! {INCLUDED}");
        for called in ["include", "concat", "env"] {
            let nothing = format!("macro_rules! {called} {{ ($($t:tt)*) => {{}} }}");
            let named = |path: &str| {
                Err(format!(
                    "{TOOLS}: {line} calls {called}, which line 1 of {path} defines"
                ))
            };
            let ahead = format!("{nothing}\n{include}");
            assert_eq!(root(name, lib, &ahead, &listed), named(TOOLS), "{ahead}");
            let above = format!("{nothing}\npub mod tools;");
            assert_eq!(root(name, &above, include, &listed), named(LIB), "{above}");
            let raw = nothing.replacen(called, &format!("r#{called}"), 1);
            let ahead = format!("{raw}\n{include}");
            assert_eq!(root(name, lib, &ahead, &listed), named(TOOLS), "{ahead}");
            let behind = format!("{include}\n{nothing}");
            assert_eq!(root(name, lib, &behind, &listed), Ok(()), "{behind}");
            let below = format!("pub mod tools;\n{nothing}");
            assert_eq!(root(name, &below, include, &listed), Ok(()), "{below}");
            let nested = format!("mod inner {{\n    {nothing}\n}}\n{include}");
            assert_eq!(root(name, lib, &nested, &listed), Ok(()), "{nested}");
            for import in [
                format!("use crate::helpers::{called};"),
                format!("pub(crate) use crate::helpers::{{nothing, {called}}};"),
                format!("use crate::helpers::nothing as {called};"),
                format!("use crate::helpers::{{nothing as r#{called}}};"),
                format!("use std::{called};"),
            ] {
                for (tools, at) in [
                    (format!("{import}\n{include}"), 1),
                    (format!("{include}\n{import}"), 2),
                ] {
                    assert!(rust_tokens::read(&tools).is_ok(), "{tools} lexes");
                    let refusal = Err(format!("{TOOLS}: line {at} imports {called} beside {line}"));
                    assert_eq!(root(name, lib, &tools, &listed), refusal, "{tools}");
                }
                let above = format!("{import}\npub mod tools;");
                assert_eq!(root(name, &above, include, &listed), Ok(()), "{above}");
                let block = format!("fn f() {{\n    {import}\n}}\n{include}");
                assert_eq!(root(name, lib, &block, &listed), Ok(()), "{block}");
            }
        }
        let glob = format!("{include}\npub use crate::helpers::*;");
        let refusal = Err(format!("{TOOLS}: line 2 imports * beside {line}"));
        assert_eq!(root(name, lib, &glob, &listed), refusal, "{name}");
        let second = format!(
            "use std::ffi::OsString;\npub use crate::helpers::{{nothing, env}};\n{include}"
        );
        let refusal = Err(format!("{TOOLS}: line 2 imports env beside {line}"));
        assert_eq!(root(name, lib, &second, &listed), refusal, "{name}");
        for beside in [
            "use std::ffi::OsString;\nuse std::path::Path;",
            "fn home() -> impl Sized + use<> {\n    std::env::var(\"HOME\")\n}",
        ] {
            let tools = format!("{beside}\n{include}");
            assert!(rust_tokens::read(&tools).is_ok(), "{tools} lexes");
            assert_eq!(root(name, lib, &tools, &listed), Ok(()), "{tools}");
        }
        let unplaced = Err(format!("{LIB}: the top level holds no mod tools ;"));
        let moved = root(name, "pub mod outer;", include, &listed);
        assert_eq!(moved, unplaced, "{name}");
        for (gated, line) in [
            ("#[cfg(any())]\npub mod tools;", 1),
            ("#[cfg(any())]\n/// The tools.\npub mod tools;", 1),
            (
                "pub mod json;\n#[path = \"other/mod.rs\"]\n/** The tools. */\npub(crate) mod tools;",
                2,
            ),
        ] {
            assert!(rust_tokens::read(gated).is_ok(), "{gated} lexes");
            let refusal = Err(format!(
                "{LIB}: line {line} holds an attribute on mod tools ;"
            ));
            assert_eq!(root(name, gated, include, &listed), refusal, "{name}");
        }
        let module = format!("crates/kestrike-tools/src/measure/{name}");
        let shared = format!("pub mod tools;\n{format}\npub mod measure;");
        let declared = format!("pub mod {stem};");
        let tree = Tree {
            lib: &shared,
            module: &declared,
            tools: include,
            list: &listed,
            ..Tree::default()
        };
        let above = modules_above(&module, &tree).expect("a file of the module");
        let refusal = defined(name, 1, "format", 2, LIB);
        assert_eq!(scan(call, &module, &[], &above), refusal, "{module}");
        assert_eq!(root(name, &shared, include, &listed), Ok(()), "{name}");
        let spaced = "include!(concat!(env!(\"OUT_DIR\"),\n    // The list.\n    \"/tools.rs\"));";
        assert_eq!(root(name, lib, spaced, &listed), Ok(()), "{name}");
        let wrapped = format!("mod wrap {{\n    {format}\n    {include}\n}}");
        let annotated = "include!(concat!(env!(\"OUT_DIR\"), /** The list. */ \"/tools.rs\"));";
        let regrouped = "include!(concat!(env!(\"OUT_DIR\")), \"/tools.rs\");";
        for tools in [
            "mod group;",
            "include!(\"tools.rs\");",
            &wrapped,
            annotated,
            regrouped,
        ] {
            assert!(rust_tokens::read(tools).is_ok(), "{tools} lexes");
            let unplaced = Err(format!(
                "{TOOLS}: the top level holds no include ! {INCLUDED}"
            ));
            assert_eq!(root(name, lib, tools, &listed), unplaced, "{name}: {tools}");
        }
        let refusal = Err(format!(
            "{TOOLS}: line 1 holds an attribute on include ! {INCLUDED}"
        ));
        for decoy in [
            format!("#[cfg(any())]\n{include}\nmod alt;"),
            format!("#[cfg(any())]\n/// The list.\n{include}\nmod alt;"),
            format!("#[cfg(any())]\n/** The list. */\n{include}\nmod alt;"),
        ] {
            assert!(rust_tokens::read(&decoy).is_ok(), "{decoy} lexes");
            assert_eq!(root(name, lib, &decoy, &listed), refusal, "{name}: {decoy}");
        }
        for (decoy, line, token) in [
            (format!("#[cfg(any())]\nstd::{include}\nmod alt;"), 2, "::"),
            (format!("::core::{include}"), 1, "::"),
            (
                format!("#[cfg(any())]\nstatic DECOY: &[u8] = {include}\nmod alt;"),
                2,
                "=",
            ),
            (
                format!("#[cfg(any())]\nconst DECOY: u8 = {{ 0 }} + {include}\nmod alt;"),
                2,
                "+",
            ),
            (
                format!("#[cfg(any())]\ntype Unused = {include}\nmod alt;"),
                2,
                "=",
            ),
        ] {
            assert!(rust_tokens::read(&decoy).is_ok(), "{decoy} lexes");
            let refusal = Err(format!(
                "{TOOLS}: line {line} holds {token} ahead of include ! {INCLUDED}"
            ));
            assert_eq!(root(name, lib, &decoy, &listed), refusal, "{name}: {decoy}");
        }
        let documented = format!("/// The list.\n{include}");
        assert_eq!(root(name, lib, &documented, &listed), Ok(()), "{name}");
        let declared = format!("# {attribute} pub mod {stem} ;");
        let nested = format!("mod wrap {{\n    {format}\n    {listed}\n}}");
        let inactive = format!(
            "#[cfg(any())]\npub mod {stem};\nmod live {{\n    {format}\n    {listed}\n}}\npub use live::{stem};"
        );
        let elsewhere = format!("#[path = \"/elsewhere/{name}\"]\npub mod {stem};");
        let split = format!("#{attribute}\n#[cfg(any())]\npub mod {stem};");
        for list in [inactive.as_str(), &nested, "tools!();", &elsewhere, &split] {
            assert!(rust_tokens::read(list).is_ok(), "{list} lexes");
            let unplaced = Err(format!("{LIST}: the top level holds no {declared}"));
            assert_eq!(root(name, lib, include, list), unplaced, "{name}: {list}");
        }
        let conditional = format!("const _: () = assert!(true);\n#[cfg(any())]\n{listed}");
        let refusal = Err(format!("{LIST}: line 2 holds an attribute on {declared}"));
        assert_eq!(root(name, lib, include, &conditional), refusal, "{name}");
        let asserted = format!("const _: () = assert!(true);\n{listed}");
        assert_eq!(root(name, lib, include, &asserted), Ok(()), "{name}");
    }

    let outer = "crates/kestrike-tools/src/outer.rs";
    let nested = |text: &str| {
        let above = |path, text, child: &str| Above {
            path,
            text,
            edge: ["mod", child, ";"].map(str::to_owned).to_vec(),
            whole: false,
        };
        let above = [
            above(LIB, "pub mod outer;", "outer"),
            above(outer, text, "measure"),
        ];
        scan(call, TAPE, &[], &above)
    };
    assert_eq!(nested(&format!("pub mod measure;\n{format}")), Ok(()));
    assert_eq!(nested(&ahead), defined("tape.rs", 1, "format", 1, outer));
    let edged = |edge: &[&str]| {
        let edge = edge.iter().map(|token| (*token).to_owned()).collect();
        let above = [Above {
            path: LIB,
            text: "pub mod measure;",
            edge,
            whole: false,
        }];
        scan(call, TAPE, &[], &above)
    };
    let unplaced = Err(format!("{LIB}: the top level holds no "));
    assert_eq!(edged(&[]), unplaced, "an edge of no token");
    let unread = edged(&["mod", ")"]).expect_err("the edge lexes no further");
    assert!(
        unread.starts_with(&format!("{LIB}: mod ): line 1: ")),
        "{unread}"
    );
}

#[test]
fn an_attribute_on_a_child_s_line_of_the_module_s_mod_rs_is_refused_by_its_line() {
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let format = "macro_rules! format { ($($t:tt)*) => { 7u8 } }";
    let under = |module: &str| {
        let tree = Tree {
            lib: "pub mod measure;",
            module,
            ..Tree::default()
        };
        scan(call, TAPE, &[], &modules_above(TAPE, &tree)?)
    };
    for module in [
        "pub mod reader;\npub mod tape;",
        "/// The tape.\npub(crate) mod tape;",
        &format!("pub mod tape;\n{format}"),
        "#[cfg(test)]\npub mod reader;\npub mod tape;",
    ] {
        assert!(rust_tokens::read(module).is_ok(), "{module} lexes");
        assert_eq!(under(module), Ok(()), "{module}");
    }
    for (module, line) in [
        ("#[cfg(test)]\npub mod tape;", 1),
        ("pub mod reader;\n#[cfg(not(test))]\nmod tape;", 2),
        ("#[cfg(test)]\n/// The tape.\npub(crate) mod tape;", 1),
        ("#[cfg_attr(test, cfg(test))]\npub mod tape;", 1),
        ("#[r#cfg(test)]\npub mod tape;", 1),
        ("pub mod tape;\n#[cfg(test)]\npub mod tape;", 2),
        ("#[allow(dead_code)]\npub mod tape;", 1),
    ] {
        assert!(rust_tokens::read(module).is_ok(), "{module} lexes");
        let refusal = Err(format!(
            "{MODULE}: line {line} holds an attribute on mod tape ;"
        ));
        assert_eq!(under(module), refusal, "{module}");
    }
    let unplaced = Err(format!("{MODULE}: the top level holds no mod tape ;"));
    for module in ["pub mod reader;", "mod wrap {\n    pub mod tape;\n}"] {
        assert_eq!(under(module), unplaced, "{module}");
    }
    let ahead = format!("{format}\npub mod tape;");
    let refusal = format!("tape.rs: line 1 calls format, which line 1 of {MODULE} defines");
    assert_eq!(under(&ahead), Err(refusal));
}

#[test]
fn a_bare_call_of_accessors_is_refused_outside_the_scope_of_the_module_s_definition() {
    let call = "accessors!(copied {} borrowed {});";
    let outside = |file: &str| {
        Err(format!(
            "{file}: line 1 calls accessors outside the scope of the module's definition"
        ))
    };
    let defining = format!("{ACCESSORS}pub mod tape;\n");
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));";
    for name in ROOTS {
        let path = format!("crates/kestrike-tools/src/tools/{name}");
        let stem = name.trim_end_matches(".rs");
        let list = format!("#{}\npub mod {stem};\ntools!({stem});", listed_path(name));
        let tree = Tree {
            lib: "pub mod measure;\npub mod tools;",
            module: &defining,
            tools: include,
            list: &list,
            ..Tree::default()
        };
        let above = modules_above(&path, &tree).expect("a tool root");
        assert_eq!(scan(call, &path, &[], &above), outside(name), "{name}");
        assert_eq!(scan("let rows = vec![1];", &path, &[], &above), Ok(()));
    }
    let child = |lib: &str, module: &str| {
        let tree = Tree {
            lib,
            module,
            ..Tree::default()
        };
        scan(call, TAPE, &[], &modules_above(TAPE, &tree)?)
    };
    let lib = "pub mod measure;";
    assert_eq!(child(lib, &defining), Ok(()));
    let late = format!("pub mod tape;\n{ACCESSORS}");
    assert_eq!(child(lib, &late), outside("tape.rs"));
    assert_eq!(child(lib, "pub mod tape;"), outside("tape.rs"));
    let quoted = "// macro_rules! accessors {}\npub mod tape;";
    assert_eq!(child(lib, quoted), outside("tape.rs"));
    let shadowed = format!("{ACCESSORS}pub mod measure;");
    let refusal = format!("tape.rs: line 1 calls accessors, which line 1 of {LIB} defines");
    assert_eq!(child(&shadowed, &defining), Err(refusal));
    let own = |text: &str| {
        let tree = Tree {
            lib,
            ..Tree::default()
        };
        scan(text, MODULE, &[], &modules_above(MODULE, &tree)?)
    };
    assert_eq!(own(&format!("{ACCESSORS}{call}\n")), Ok(()));
    assert_eq!(own(&format!("{call}\n{ACCESSORS}")), outside("mod.rs"));
    assert_eq!(own(call), outside("mod.rs"));
    let beyond = |line: usize| {
        Err(format!(
            "mod.rs: line {line} calls accessors outside the scope of the module's definition"
        ))
    };
    let lines = ACCESSORS.lines().count();
    let commented = format!("/*\n{ACCESSORS}*/\n{call}\n");
    assert_eq!(own(&commented), beyond(lines + 3));
    let quoted = format!("const NOTE: &str = r\"{ACCESSORS}\";\n{call}\n");
    assert_eq!(own(&quoted), beyond(lines + 2));
    let nested = format!("fn f() {{\n{ACCESSORS}}}\n{call}\n");
    let gated = format!("#[cfg(test)]\n{ACCESSORS}{call}\n");
    for text in [&nested, &gated] {
        assert!(rust_tokens::read(text).is_ok(), "{text} lexes");
        let refusal = "line 2: macro_rules! accessors {".to_owned();
        assert_eq!(own(text), Err(refusal), "{text}");
    }
    let documented = format!("//! The module.\n/// The macro.\n{ACCESSORS}");
    assert_eq!(own(&format!("{documented}{call}\n")), Ok(()));
    assert_eq!(child(lib, &format!("{documented}pub mod tape;\n")), Ok(()));
    let gated_above = format!("#[cfg(test)]\n{ACCESSORS}pub mod tape;\n");
    let defines = |line: usize| {
        format!("tape.rs: line 1 calls accessors, which line {line} of {MODULE} defines")
    };
    assert_eq!(child(lib, &gated_above), Err(defines(2)));
    let second = "macro_rules! accessors { ($($t:tt)*) => {}; }\n";
    let behind = format!("{ACCESSORS}{second}pub mod tape;\n");
    let ahead = format!("{second}{ACCESSORS}pub mod tape;\n");
    for (module, line) in [(&behind, lines + 1), (&ahead, 1)] {
        assert!(rust_tokens::read(module).is_ok(), "{module} lexes");
        assert_eq!(child(lib, module), Err(defines(line)), "{module}");
    }
    let planted = planted_scan(&[("src/measure/mod.rs", &behind)], call);
    assert_eq!(planted, Err(defines(lines + 1)));
    let alone = format!("{ACCESSORS}pub mod tape;\n");
    assert_eq!(
        planted_scan(&[("src/measure/mod.rs", &alone)], call),
        Ok(())
    );
}

#[test]
fn a_path_that_names_no_sealed_file_gets_no_texts_above() {
    let tree = Tree::default();
    let texts = |path: &str| modules_above(path, &tree).map(|above| above.len());
    for path in [
        "crates/kestrike-tools/src/json.rs",
        "crates/kestrike-tools/src/tools/chaos_reach_probe.rs",
        "crates/kestrike-tools/src/tools/measure_tape/mod.rs",
        "crates/kestrike-tools/src/measure/inner/tape.rs",
        "crates/kestrike-tools/src/measure/notes.txt",
        "crates/kestrike-tools/src/measure/.rs",
        "crates/kestrike-tools/src/measure/tape.RS",
        "src/measure/tape.rs",
        "tape.rs",
    ] {
        let refusal = Err(format!("{path} is no sealed file's path"));
        assert_eq!(texts(path), refusal, "{path}");
    }
    assert_eq!(texts(MODULE), Ok(1));
    assert_eq!(texts(TAPE), Ok(2));
    for name in ROOTS {
        let path = format!("crates/kestrike-tools/src/tools/{name}");
        assert_eq!(texts(&path), Ok(3), "{path}");
        let path = format!("crates/kestrike-tools/src/measure/{name}");
        assert_eq!(texts(&path), Ok(2), "{path}");
    }
}

#[test]
fn the_manifest_names_no_crate_root_under_src_beside_lib_rs_and_main_rs() {
    let tree = sealed_text(&package().join("../.."), MANIFEST);
    assert_eq!(rooted(&tree), Ok(()), "{MANIFEST}");
    let named = "[package]\nname = \"kestrike-tools\"\n";
    for manifest in [
        named.to_owned(),
        format!("{named}build = \"build.rs\"\n"),
        format!("{named}build = false\n"),
        format!("{named}[lib]\nname = \"kestrike_tools\"\n"),
        format!("{named}[lib]\npath = \"src/lib.rs\"\n"),
        format!("{named}[[bin]]\nname = \"kestrike-tools\"\ntest = false\n"),
        format!("{named}[[bin]]\nname = \"kestrike-tools\"\npath = \"src/main.rs\"\n"),
        format!("{named}[[test]]\nname = \"tools\"\npath = \"tests/tools.rs\"\n"),
        format!("{named}[[example]]\nname = \"probe\"\npath = \"examples/src/probe.rs\"\n"),
        format!("{named}[[example]]\nname = \"probe\"\n"),
        format!("{named}[[test]]\nname = \"bench\"\n"),
        format!("{named}[[bench]]\nname = \"probe\"\n"),
    ] {
        assert_eq!(rooted(&manifest), Ok(()), "{manifest}");
    }
    let moved = "lib names the root \"src/alt.rs\" in place of \"src/lib.rs\"";
    for (manifest, reason) in [
        (format!("{named}[ lib ]\npath = \"src/alt.rs\"\n"), moved),
        (format!("lib = {{ path = \"src/alt.rs\" }}\n{named}"), moved),
        (format!("lib.path = \"src/alt.rs\"\n{named}"), moved),
        (
            format!("{named}[lib]\npath = \"./src/lib.rs\"\n"),
            "lib names the root \"./src/lib.rs\" in place of \"src/lib.rs\"",
        ),
        (
            format!("{named}[lib]\npath = \"lib/root.rs\"\n"),
            "lib names the root \"lib/root.rs\" in place of \"src/lib.rs\"",
        ),
        (
            format!("{named}[lib]\npath = 7\n"),
            "lib names a root by no string",
        ),
        (format!("lib = 7\n{named}"), "lib is no table"),
        (
            format!("{named}[[bin]]\nname = \"probe\"\npath = \"src/probe.rs\"\n"),
            "bin names the root \"src/probe.rs\" under src",
        ),
        (
            format!("{named}[[bin]]\nname = \"probe\"\npath = \"src/lib.rs\"\n"),
            "bin names the root \"src/lib.rs\" under src",
        ),
        (
            format!("{named}[[bin]]\nname = \"tape\"\npath = \"src/tools/probe.rs\"\n"),
            "bin names the root \"src/tools/probe.rs\" under src",
        ),
        (
            format!("{named}[[example]]\nname = \"probe\"\npath = \"src/main.rs\"\n"),
            "example names the root \"src/main.rs\" under src",
        ),
        (
            format!("{named}[[test]]\nname = \"probe\"\npath = \"SRC/alt.rs\"\n"),
            "test names the root \"SRC/alt.rs\" under src",
        ),
        (
            format!("{named}[[test]]\nname = \"probe\"\npath = \"\u{17f}rc/alt.rs\"\n"),
            "test names the root \"\u{17f}rc/alt.rs\" under src",
        ),
        (
            format!("{named}[[bench]]\nname = \"probe\"\npath = \"benches/../src/alt.rs\"\n"),
            "bench names the root \"benches/../src/alt.rs\", which is no path of plain names",
        ),
        (
            format!("{named}[[bin]]\nname = \"probe\"\npath = \"./src/main.rs\"\n"),
            "bin names the root \"./src/main.rs\", which is no path of plain names",
        ),
        (
            format!("{named}[[bin]]\nname = \"probe\"\npath = \"/package/src/alt.rs\"\n"),
            "bin names the root \"/package/src/alt.rs\", which is no path of plain names",
        ),
        (
            format!("{named}build = \"src/build.rs\"\n"),
            "package.build names the root \"src/build.rs\" under src",
        ),
        (
            format!("{named}build = [\"build.rs\"]\n"),
            "package.build names a root by no string",
        ),
        (format!("bin = 7\n{named}"), "bin is no array of tables"),
        (format!("bin = [7]\n{named}"), "bin is no array of tables"),
        (
            format!("{named}[[bin]]\nname = \"probe\"\n"),
            "bin gives the name \"probe\" and no path",
        ),
        (
            format!("{named}[[bin]]\nname = \"Kestrike-Tools\"\n"),
            "bin gives the name \"Kestrike-Tools\" and no path",
        ),
        (
            format!("{named}[[bin]]\nname = \"kestrike-tools\"\n[[bin]]\nname = \"probe\"\n"),
            "bin gives the name \"probe\" and no path",
        ),
        (
            "[package]\nname = \"probe\"\n[[bin]]\nname = \"kestrike-tools\"\n".to_owned(),
            "bin gives the name \"kestrike-tools\" and no path",
        ),
        (
            format!("{named}[[bin]]\ntest = false\n"),
            "bin gives no name and no path",
        ),
        (
            format!("{named}[[bin]]\nname = 7\n"),
            "bin gives no name and no path",
        ),
        (
            format!("{named}[[bench]]\nname = \"bench\"\n"),
            "bench gives the name \"bench\" and no path",
        ),
        (
            "[project]\nname = \"kestrike-tools\"\nbuild = \"src/build.rs\"\n".to_owned(),
            "package is no table",
        ),
        ("package = 7\n".to_owned(), "package is no table"),
        (
            "[package]\nversion = \"0.1.0\"\n".to_owned(),
            "package.name is no string",
        ),
        (
            "[package]\nname = 7\n".to_owned(),
            "package.name is no string",
        ),
    ] {
        let refusal = Err(format!("{MANIFEST}: {reason}"));
        assert_eq!(rooted(&manifest), refusal, "{manifest}");
    }
    let unread = rooted("[lib").expect_err("the text is no TOML document");
    assert!(unread.starts_with(&format!("{MANIFEST}: ")), "{unread}");

    let format = "macro_rules! format { ($($t:tt)*) => { 7u8 } }";
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let moved_manifest = format!("{named}[ lib ]\npath = \"src/alt.rs\"\n");
    let alt = format!("{format}\npub mod measure;\n");
    let moved_root = planted_scan(
        &[("Cargo.toml", &moved_manifest), ("src/alt.rs", &alt)],
        call,
    );
    assert_eq!(moved_root, Err(format!("{MANIFEST}: {moved}")));
    assert_eq!(planted_scan(&[("src/alt.rs", &alt)], call), Ok(()));
}

fn planted_scan(changed: &[(&str, &str)], call: &str) -> Result<(), String> {
    let mut files = HashMap::from([
        ("Cargo.toml", "[package]\nname = \"kestrike-tools\"\n"),
        ("src/lib.rs", "pub mod measure;\npub mod tools;\n"),
        ("src/main.rs", "fn main() {}\n"),
        ("src/measure/mod.rs", "pub mod tape;\n"),
        ("src/tools/mod.rs", ""),
    ]);
    files.extend(changed.iter().copied());
    let scratch = scratch();
    for (name, text) in files {
        let path = scratch.0.join("crates/kestrike-tools").join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        planted(&path, text);
    }
    let texts = Texts::read(&scratch.0);
    let verdict =
        texts.and_then(|texts| scan(call, TAPE, &[], &modules_above(TAPE, &texts.tree(""))?));
    scratch.removed().expect("the scratch tree is removed");
    verdict
}

#[test]
fn a_root_that_cargo_infers_under_src_is_refused_on_each_road() {
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let root = "fn main() {}\n";
    let named = "[package]\nname = \"kestrike-tools\"\n";
    let own =
        format!("{named}edition = \"2024\"\n[[bin]]\nname = \"kestrike-tools\"\ntest = false\n");
    let off = format!("{named}autobins = false\n");
    let other = format!("{off}[[bin]]\nname = \"probe\"\n");
    let bench = format!("{named}[[bench]]\nname = \"bench\"\n");
    let project = "[project]\nname = \"kestrike-tools\"\nbuild = \"src/build.rs\"\n";
    for (road, files) in [
        ("the package of five files", vec![]),
        (
            "the package's own entry",
            vec![("Cargo.toml", own.as_str())],
        ),
        ("a module named bin", vec![("src/bin.rs", "")]),
        ("a directory named bins", vec![("src/bins/probe.rs", root)]),
    ] {
        assert_eq!(planted_scan(&files, call), Ok(()), "{road}");
    }
    let found = |name: &str| {
        format!(
            "crates/kestrike-tools/src: the entry {name:?} stands where Cargo finds the roots of binaries"
        )
    };
    let pathless =
        |kind: &str, name: &str| format!("{MANIFEST}: {kind} gives the name {name:?} and no path");
    for (road, files, refusal) in [
        (
            "a file of src/bin",
            vec![("src/bin/probe.rs", root)],
            found("bin"),
        ),
        (
            "a directory of src/bin",
            vec![("src/bin/probe/main.rs", root)],
            found("bin"),
        ),
        (
            "a file of src/bin beside the package's own entry",
            vec![("Cargo.toml", own.as_str()), ("src/bin/probe.rs", root)],
            found("bin"),
        ),
        (
            "a file of src/bin under autobins = false",
            vec![("Cargo.toml", off.as_str()), ("src/bin/probe.rs", root)],
            found("bin"),
        ),
        (
            "an entry of another name at a file of src/bin",
            vec![("Cargo.toml", other.as_str()), ("src/bin/probe.rs", root)],
            pathless("bin", "probe"),
        ),
        (
            "an entry of another name at a directory of src/bin",
            vec![
                ("Cargo.toml", other.as_str()),
                ("src/bin/probe/main.rs", root),
            ],
            pathless("bin", "probe"),
        ),
        (
            "an entry of another name at src/main.rs",
            vec![("Cargo.toml", other.as_str())],
            pathless("bin", "probe"),
        ),
        (
            "a bench named bench at src/bench.rs",
            vec![("Cargo.toml", bench.as_str()), ("src/bench.rs", "")],
            pathless("bench", "bench"),
        ),
        (
            "a build script of a project table",
            vec![("Cargo.toml", project), ("src/build.rs", root)],
            format!("{MANIFEST}: package is no table"),
        ),
        ("a file named bin", vec![("src/bin", root)], found("bin")),
        ("src/BIN", vec![("src/BIN/probe.rs", root)], found("BIN")),
        (
            "src/Bin",
            vec![("src/Bin/probe/main.rs", root)],
            found("Bin"),
        ),
        (
            "src/b\u{131}n",
            vec![("src/b\u{131}n/probe.rs", root)],
            found("b\u{131}n"),
        ),
    ] {
        assert_eq!(planted_scan(&files, call), Err(refusal), "{road}");
    }
}

#[test]
fn a_binary_root_that_holds_mod_or_include_is_refused_by_its_line() {
    let format = "macro_rules! format { ($($t:tt)*) => { 7u8 } }";
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let under = |main: &str| {
        let tree = Tree {
            lib: "pub mod measure;",
            main,
            module: "pub mod tape;",
            ..Tree::default()
        };
        scan(call, TAPE, &[], &modules_above(TAPE, &tree)?)
    };
    let held = |line: usize, word: &str| Err(format!("{MAIN}: line {line} holds {word}"));
    let defining = format!("{format}\nfn main() {{}}\n");
    for main in [
        "use kestrike_tools::tools;\nfn main() {}",
        defining.as_str(),
        "fn module() {}\nfn main() {\n    module()\n}",
        "// mod measure;\nconst NOTE: &str = \"mod measure; include!\";\nfn main() {}",
        "const OWN: &str = include_str!(\"main.rs\");\nfn main() {}",
    ] {
        assert!(rust_tokens::read(main).is_ok(), "{main} lexes");
        assert_eq!(under(main), Ok(()), "{main}");
    }
    let loading = format!("{format}\n#[path = \"measure/mod.rs\"]\nmod alt;\nfn main() {{}}\n");
    let including = format!("{format}\nfn main() {{\n    include!(\"measure/tape.rs\");\n}}\n");
    for (main, line, word) in [
        (format!("{format}\nmod measure;\nfn main() {{}}"), 2, "mod"),
        (
            format!("{format}\n/// The module.\npub(crate) mod measure;"),
            3,
            "mod",
        ),
        ("mod measure;\nfn main() {}".to_owned(), 1, "mod"),
        (format!("mod measure;\n{format}"), 1, "mod"),
        (
            format!("{format}\nmod wrap {{\n    mod measure;\n}}"),
            2,
            "mod",
        ),
        ("#[cfg(any())]\nmod measure;".to_owned(), 2, "mod"),
        ("#![cfg(any())]\nmod measure;".to_owned(), 2, "mod"),
        (
            format!("{format}\nmod measure {{\n    pub mod tape;\n}}"),
            2,
            "mod",
        ),
        (
            format!(
                "fn main() {{}}\npub(crate) mod measure {{\n    {format}\n    pub mod tape;\n}}"
            ),
            2,
            "mod",
        ),
        (loading.clone(), 3, "mod"),
        (
            format!("{format}\n#[path = \"measure/tape.rs\"] mod alt;"),
            2,
            "mod",
        ),
        (
            format!("{format}\nfn main() {{\n    #[path = \"measure/tape.rs\"]\n    mod alt;\n}}"),
            4,
            "mod",
        ),
        (
            format!("{format}\nmacro_rules! load {{ ($k:ident) => {{ $k alt; }} }}\nload!(mod);"),
            3,
            "mod",
        ),
        (
            format!("{format}\ninclude!(\"measure/tape.rs\");"),
            2,
            "include",
        ),
        (including.clone(), 3, "include"),
        (
            format!("{format}\nuse std::include as load;\nload!(\"measure/tape.rs\");"),
            2,
            "include",
        ),
        (
            format!("{format}\nr#include!(\"measure/tape.rs\");"),
            2,
            "include",
        ),
    ] {
        assert!(rust_tokens::read(&main).is_ok(), "{main} lexes");
        assert_eq!(under(&main), held(line, word), "{main}");
    }
    let unread = under("mod measure; )").expect_err("the binary's root lexes no further");
    assert!(unread.starts_with(&format!("{MAIN}: line 1: ")), "{unread}");
    let include = "include!(concat!(env!(\"OUT_DIR\"), \"/tools.rs\"));";
    for name in ROOTS {
        let path = format!("crates/kestrike-tools/src/tools/{name}");
        let stem = name.trim_end_matches(".rs");
        let list = format!("#{}\npub mod {stem};\ntools!({stem});", listed_path(name));
        let root = |main: &str| {
            let tree = Tree {
                lib: "pub mod tools;",
                main,
                tools: include,
                list: &list,
                ..Tree::default()
            };
            scan(call, &path, &[], &modules_above(&path, &tree)?)
        };
        assert_eq!(root("fn main() {}"), Ok(()), "{name}");
        assert_eq!(root(&defining), Ok(()), "{name}");
        assert_eq!(root(&format!("mod tools;\n{format}")), held(1, "mod"));
        assert_eq!(root(&format!("{format}\nmod tools;")), held(2, "mod"));
        let env = "macro_rules! env { ($($t:tt)*) => {} }\nmod tools;";
        assert_eq!(root(env), held(2, "mod"), "{name}");
        let inline = format!("{format}\nmod tools {{\n    pub mod {stem};\n}}");
        assert_eq!(root(&inline), held(2, "mod"), "{name}");
    }
    for (main, refusal) in [
        (&defining, Ok(())),
        (&loading, held(3, "mod")),
        (&including, held(3, "include")),
    ] {
        assert_eq!(
            planted_scan(&[("src/main.rs", main)], call),
            refusal,
            "{main}"
        );
    }
}

fn checked(
    files: &[(PathBuf, String)],
    skipped: &[String],
    mut check: impl FnMut(&Path, &str) -> Result<(), String>,
) -> Result<usize, String> {
    let mut read = 0;
    for (path, name) in files {
        if skipped.contains(name) {
            continue;
        }
        text_of(path)
            .and_then(|text| check(path, &text))
            .map_err(|refusal| format!("{name}: {refusal}"))?;
        read += 1;
    }
    Ok(read)
}

fn text_of(path: &Path) -> Result<String, String> {
    rust_text::utf8_text(path).map_err(|refusal| refusal.to_string())
}

/// `impls_outside` scans only `package/src`.
fn impls_outside(package: &Path, sealed: &[String], types: &[String]) -> Result<usize, String> {
    checked(&sources(package)?, sealed, |_, text| {
        match types.iter().any(|name| text.contains(name.as_str())) {
            true => impls::outside(text, types),
            false => Ok(()),
        }
    })
}

/// `loaded` resolves `target` against the directory of `from` and returns the file's path and its
/// checkout-relative name.
///
/// # Errors
///
/// `loaded` returns an error for a `target` that resolves outside `package` or holds `..` behind a
/// name. `loaded` propagates errors from `unlinked` for each intermediate directory below `package`
/// and for the target file, and from `walked_name`.
fn loaded(package: &Path, from: &Path, target: &str) -> Result<(PathBuf, String), String> {
    let outside = || format!("the path {target:?} leaves the package");
    let mut path = from.parent().ok_or_else(outside)?.to_path_buf();
    let mut named = false;
    for part in Path::new(target).components() {
        match part {
            Component::Normal(name) => {
                path.push(name);
                named = true;
            }
            Component::CurDir => {}
            Component::ParentDir if named => {
                return Err(format!("the path {target:?} holds .. behind a name"));
            }
            Component::ParentDir if path != package && path.pop() => {}
            _ => return Err(outside()),
        }
    }
    let inside = path.strip_prefix(package).map_err(|_| outside())?;
    let mut directory = package.to_path_buf();
    for part in inside.parent().into_iter().flat_map(Path::components) {
        directory.push(part);
        unlinked(&directory, true)?;
    }
    unlinked(&path, false)?;
    let name = walked_name(package, &path)?;
    Ok((path, name))
}

/// `files` is the listing the caller reads, so `loaded_beside` returns only the files that a
/// top-level `path` attribute of `text` loads and the listing lacks. `from` is the path of `text`.
fn loaded_beside(
    package: &Path,
    files: &[(PathBuf, String)],
    from: &Path,
    text: &str,
) -> Result<Vec<(PathBuf, String)>, String> {
    let mut found = Vec::new();
    for target in above::paths(text)? {
        let (path, name) = loaded(package, from, &target)?;
        if !files.iter().any(|(walked, _)| *walked == path) {
            found.push((path, name));
        }
    }
    Ok(found)
}

fn macro_use_in(package: &Path) -> Result<usize, String> {
    let held = |text: &str| match above::IMPORTS.iter().any(|word| text.contains(word)) {
        true => above::macro_use(text),
        false => Ok(()),
    };
    let parent = |path: &Path| {
        let named = |name: String| {
            [LIB, MAIN, TOOLS]
                .iter()
                .any(|parent| parent.to_uppercase() == name.to_uppercase())
        };
        walked_name(package, path).is_ok_and(named)
    };
    let files = sources(package)?;
    let mut extra = HashSet::new();
    let walked = checked(&files, &[], |path, text| {
        held(text)?;
        if !parent(path) {
            return Ok(());
        }
        for (path, name) in loaded_beside(package, &files, path, text)? {
            if extra.contains(&path) {
                continue;
            }
            text_of(&path)
                .and_then(|text| held(&text))
                .map_err(|refusal| format!("{name}: {refusal}"))?;
            extra.insert(path);
        }
        Ok(())
    })?;
    Ok(walked + extra.len())
}

/// `list_loads` counts the modules that the generated list declares and requires each `path` to
/// name a file of `files`. The `macro_use` check reads each file of `files`, so it reads each file
/// that an accepted list loads.
fn list_loads(files: &[(PathBuf, String)], list: &str) -> Result<usize, String> {
    let walked: HashSet<&Path> = files.iter().map(|(path, _)| path.as_path()).collect();
    let targets = above::listed(list).map_err(|refusal| format!("{LIST}: {refusal}"))?;
    let unread = |target: &&String| !walked.contains(Path::new(target.as_str()));
    match targets.iter().find(unread) {
        Some(target) => Err(format!(
            "{LIST}: the path {target:?} names no source file under src"
        )),
        None => Ok(targets.len()),
    }
}

#[test]
fn macro_use_is_refused_in_each_spelling_at_any_place_and_depth_of_a_text() {
    for (text, line, word) in [
        (
            "#![macro_use]\nmacro_rules! format { () => {} }",
            1,
            "macro_use",
        ),
        (
            "#[macro_use]\nmod helpers;\npub mod measure;",
            1,
            "macro_use",
        ),
        (
            "pub mod measure;\n#[macro_use]\nextern crate regex;",
            2,
            "macro_use",
        ),
        (
            "pub mod measure;\n#[macro_use(format)]\nextern crate regex;",
            2,
            "macro_use",
        ),
        (
            "#[cfg_attr(all(), macro_use)]\nmod helpers;\npub mod measure;",
            1,
            "macro_use",
        ),
        (
            "#[r#macro_use]\nmod helpers;\npub mod measure;",
            1,
            "macro_use",
        ),
        (
            "mod helpers {\n    #![macro_use]\n}\npub mod measure;",
            2,
            "macro_use",
        ),
        (
            "fn f() {\n    mod inner {\n        #[macro_use]\n        mod rows;\n    }\n}",
            3,
            "macro_use",
        ),
        (
            "pub mod json;\n#[macro_escape]\nmod helpers;\npub mod measure;",
            2,
            "macro_escape",
        ),
        (
            "#![macro_escape]\nmacro_rules! format { () => {} }",
            1,
            "macro_escape",
        ),
        (
            "#[cfg_attr(all(), macro_escape)]\nmod helpers;\npub mod measure;",
            1,
            "macro_escape",
        ),
    ] {
        assert!(rust_tokens::read(text).is_ok(), "{text} lexes");
        let refusal = Err(format!("line {line} holds {word}"));
        assert_eq!(above::macro_use(text), refusal, "{text}");
    }
    let quoted = "// #[macro_use]\n/// #![macro_use]\nconst NOTE: &str = \"#[macro_use]\";";
    let escaped = quoted.replace("macro_use", "macro_escape");
    for text in [quoted, &escaped, "mod helpers;\npub mod measure;"] {
        assert_eq!(above::macro_use(text), Ok(()), "{text}");
    }
    let unread = above::macro_use("#[macro_use] )").expect_err("the text lexes no further");
    assert!(unread.starts_with("line 1: "), "{unread}");
}

/// `scan` accepts `mod helpers;`, but `#![macro_use]` in `helpers.rs` brings its `format!` macro
/// into scope at the sealed call site.
#[test]
fn no_source_file_under_the_package_s_src_holds_macro_use() {
    let files = macro_use_in(&package());
    let walked = sources(&package()).expect("src lists").len();
    assert!(walked > sealed().len(), "{walked}");
    assert_eq!(
        files,
        Ok(walked + 2),
        "src and the two modules lib.rs loads from tests/"
    );
    assert_eq!(above::macro_use(TOOL_LIST), Ok(()), "{LIST}");
    let call = "let rows = vec![format!(\"{}\", 1)];";
    let lib = "mod helpers;\npub mod measure;\n";
    let inner = "#![macro_use]\nmacro_rules! format { ($($t:tt)*) => { 7u8 } }\n";
    let tree = Tree {
        lib,
        module: "pub mod tape;",
        ..Tree::default()
    };
    let above = modules_above(TAPE, &tree).expect("a file of the module");
    assert_eq!(scan(call, TAPE, &[], &above), Ok(()));
    let scratch = scratch();
    let dir = scratch.0.clone();
    let made = |inside: &str, name: &str, text: &str| {
        fs::create_dir_all(dir.join(inside)).expect("the directory is made");
        planted(&dir.join(inside).join(name), text);
    };
    made("src", "lib.rs", lib);
    made("src", "quoted.rs", "const NOTE: &str = \"#[macro_use]\";\n");
    made("src", "helpers.inc", inner);
    made("tests", "helpers.rs", inner);
    made("", "build.rs", inner);
    let outside = macro_use_in(&dir);
    made("src", "helpers.rs", inner);
    let beside = macro_use_in(&dir);
    fs::remove_file(dir.join("src/helpers.rs")).expect("the file is removed");
    made(
        "src",
        "escaped.rs",
        &inner.replace("macro_use", "macro_escape"),
    );
    let escaped = macro_use_in(&dir);
    fs::remove_file(dir.join("src/escaped.rs")).expect("the file is removed");
    let folded = [
        "folded.RS",
        "folded.Rs",
        "folded.rS",
        "folded.r\u{17f}",
        "folded.R\u{17f}",
    ]
    .map(|name| {
        made("src", name, inner);
        let walked = macro_use_in(&dir);
        fs::remove_file(dir.join("src").join(name)).expect("the file is removed");
        (name, walked)
    });
    planted(&dir.join("src/bytes.rs"), [0xff]);
    let bytes = macro_use_in(&dir);
    fs::remove_file(dir.join("src/bytes.rs")).expect("the file is removed");
    let absent = text_of(&dir.join("src/absent.rs"));
    made(
        "src/tools/probe",
        "mod.rs",
        "pub fn run() {}\n#[macro_use]\nmod rows;\n",
    );
    let below = macro_use_in(&dir);
    fs::remove_file(dir.join("src/tools/probe/mod.rs")).expect("the file is removed");
    made("tests", "clean.rs", "pub fn run() {}\n");
    planted(&dir.join("tests/bytes.rs"), [0xff]);
    made("src", "h\r\n.inc", "pub fn run() {}\n");
    made("src", "h\n.inc", inner);
    let rooted = |text: &str| {
        fs::remove_file(dir.join("src/lib.rs")).expect("the file is removed");
        made("src", "lib.rs", text);
        macro_use_in(&dir)
    };
    let loads = |attribute: &str| rooted(&format!("{attribute}\n{lib}"));
    let undecoded = |path: &str| {
        let invalid = String::from_utf8(vec![0xff]).expect_err("0xff is no UTF-8 text");
        let invalid = invalid.utf8_error();
        format!(
            "crates/kestrike-tools/{path}: {} is not UTF-8: {invalid}",
            dir.join(path).display()
        )
    };
    let held = |file: &str| {
        Err(format!(
            "{LIB}: crates/kestrike-tools/{file}: line 1 holds macro_use"
        ))
    };
    let left = |target: &str| Err(format!("{LIB}: the path {target:?} leaves the package"));
    let unplain = || {
        Err(format!(
            "{LIB}: line 1 holds a path attribute with no plain string"
        ))
    };
    let no_entry = std::io::Error::from_raw_os_error(libc::ENOENT);
    let missing = format!(
        "{LIB}: {}: {no_entry}",
        dir.join("src/missing.rs").display()
    );
    let back = format!("{LIB}: the path \"tools/../helpers.inc\" holds .. behind a name");
    let doubled = "#[path = \"h\r\r\n.inc\"]";
    let unlexed = above::lexed(&format!("{doubled}\n{lib}")).err();
    let unlexed = unlexed.expect("a carriage return with no line feed behind it ends the lex");
    let rows = [
        ("#[path = \"helpers.inc\"]", held("src/helpers.inc")),
        (
            "#[cfg(test)]\n#[path = \"../tests/helpers.rs\"]",
            held("tests/helpers.rs"),
        ),
        (
            "#[cfg_attr(test, path = \"../build.rs\")]",
            held("build.rs"),
        ),
        ("#[path = \"../tests/clean.rs\"]", Ok(3)),
        ("#[path = \"quoted.rs\"]", Ok(2)),
        ("#[path = \"../../outside.rs\"]", left("../../outside.rs")),
        ("#[path = \"/outside.rs\"]", left("/outside.rs")),
        ("#[path = r\"helpers.inc\"]", unplain()),
        ("#[path = \"missing.rs\"]", Err(missing)),
        ("#[path = \"tools/../helpers.inc\"]", Err(back)),
        ("#[path = \"helpers\\x2einc\"]", unplain()),
        ("#[path = \"h\r\n.inc\"]", held("src/h\n.inc")),
        (doubled, Err(format!("{LIB}: {unlexed}"))),
        (
            "#[path = \"../tests/bytes.rs\"]",
            Err(format!("{LIB}: {}", undecoded("tests/bytes.rs"))),
        ),
    ];
    let loaded = rows.each_ref().map(|(attribute, _)| loads(attribute));
    let twice =
        loads("#[cfg_attr(any(), path = \"../tests/clean.rs\")]\n#[path = \"../tests/clean.rs\"]");
    let moved = [
        "#![path = \"../tests/clean.rs\"]",
        "//! The crate.\n#![cfg_attr(all(), path = \"../tests/clean.rs\")]",
    ]
    .map(loads);
    let reset = rooted(lib);
    // `unlisted` models a case-insensitive directory that reports `quoted.rs` with different
    // capitalization than `#[path]` uses.
    let listing = sources(&dir).expect("the planted src lists");
    let unlisted: Vec<_> = listing
        .iter()
        .filter(|(_, name)| !name.ends_with("/quoted.rs"))
        .cloned()
        .collect();
    let quoted = "#[path = \"quoted.rs\"]\nmod quoted;\n";
    let skipped = loaded_beside(&dir, &listing, &dir.join("src/lib.rs"), quoted);
    let read = loaded_beside(&dir, &unlisted, &dir.join("src/lib.rs"), quoted);
    let parent = "#[path = \"../helpers.inc\"]\nmod helpers;\n";
    made("src/tools", "mod.rs", parent);
    let through_tools = macro_use_in(&dir);
    fs::remove_file(dir.join("src/tools/mod.rs")).expect("the file is removed");
    let folded_parents = [
        ("src/tools", "mod.RS", parent),
        ("src/Tools", "Mod.rs", parent),
        ("src/tools", "mod.r\u{17f}", parent),
        ("src", "LIB.rs", "#[path = \"helpers.inc\"]\nmod helpers;\n"),
        (
            "src",
            "main.rs",
            "#[path = \"helpers.inc\"]\nmod helpers;\n",
        ),
    ]
    .map(|(inside, name, text)| {
        made(inside, name, text);
        let walked = macro_use_in(&dir);
        fs::remove_file(dir.join(inside).join(name)).expect("the file is removed");
        walked
    });
    fs::remove_dir(dir.join("src/Tools")).expect("the directory is removed");
    let children_beside_src = "#![path = \"../quoted.rs\"]\nmod build;\n";
    made("src/tools", "mod.rs", children_beside_src);
    let moved_tools = macro_use_in(&dir);
    fs::remove_file(dir.join("src/tools/mod.rs")).expect("the file is removed");
    let clean = "#[path = \"../../tests/clean.rs\"]\nmod clean;\n";
    made("src/tools", "mod.rs", clean);
    let shared = loads("#[path = \"../tests/clean.rs\"]");
    fs::remove_file(dir.join("src/tools/mod.rs")).expect("the file is removed");
    let restored = rooted(lib);
    made(
        "src",
        "other.rs",
        "#[path = \"helpers.inc\"]\nmod helpers;\n",
    );
    let other = macro_use_in(&dir);
    fs::remove_file(dir.join("src/other.rs")).expect("the file is removed");
    made("src", "unread.rs", "#[macro_use] )\n");
    let unread = macro_use_in(&dir);
    for path in [
        "src/lib.rs",
        "src/quoted.rs",
        "src/helpers.inc",
        "src/h\r\n.inc",
        "src/h\n.inc",
        "src/unread.rs",
        "tests/helpers.rs",
        "tests/clean.rs",
        "tests/bytes.rs",
        "build.rs",
    ] {
        fs::remove_file(dir.join(path)).expect("the file is removed");
    }
    for path in ["src/tools/probe", "src/tools", "src", "tests"] {
        fs::remove_dir(dir.join(path)).expect("the directory is removed");
    }
    fs::remove_dir(scratch.released()).expect("the directory is removed");
    assert_eq!(
        outside,
        Ok(2),
        "the word in a string, another suffix, tests/ and build.rs"
    );
    let refusal = "crates/kestrike-tools/src/helpers.rs: line 1 holds macro_use";
    assert_eq!(beside, Err(refusal.to_owned()));
    let refusal = "crates/kestrike-tools/src/escaped.rs: line 1 holds macro_escape";
    assert_eq!(escaped, Err(refusal.to_owned()));
    for (name, walked) in folded {
        let refusal = format!("crates/kestrike-tools/src/{name}: line 1 holds macro_use");
        assert_eq!(walked, Err(refusal), "{name}");
    }
    assert_eq!(bytes, Err(undecoded("src/bytes.rs")));
    let unopened = format!("{}: ", dir.join("src/absent.rs").display());
    assert!(
        absent
            .as_ref()
            .is_err_and(|refusal| refusal.starts_with(&unopened) && refusal.contains("os error 2")),
        "{absent:?}"
    );
    let refusal = "crates/kestrike-tools/src/tools/probe/mod.rs: line 2 holds macro_use";
    assert_eq!(below, Err(refusal.to_owned()));
    for ((attribute, wanted), given) in rows.iter().zip(loaded) {
        assert_eq!(given, *wanted, "{attribute}");
    }
    assert_eq!(skipped, Ok(Vec::new()), "a file the listing holds");
    let quoted = "crates/kestrike-tools/src/quoted.rs".to_owned();
    assert_eq!(read, Ok(vec![(dir.join("src/quoted.rs"), quoted)]));
    let refusal = format!("{TOOLS}: crates/kestrike-tools/src/helpers.inc: line 1 holds macro_use");
    assert_eq!(through_tools, Err(refusal));
    let through = |parent: &str| {
        Err(format!(
            "crates/kestrike-tools/{parent}: crates/kestrike-tools/src/helpers.inc: line 1 holds macro_use"
        ))
    };
    let through_parents = [
        "src/tools/mod.RS",
        "src/Tools/Mod.rs",
        "src/tools/mod.r\u{17f}",
        "src/LIB.rs",
        "src/main.rs",
    ]
    .map(through);
    assert_eq!(folded_parents, through_parents);
    assert_eq!(twice, Ok(3), "a file that two attributes load counts once");
    assert_eq!(shared, Ok(4), "a file that both parents load counts once");
    assert_eq!(restored, Ok(2));
    let moved_at =
        |path: &str, line: usize| Err(format!("{path}: line {line} holds an inner path attribute"));
    assert_eq!(moved_tools, moved_at(TOOLS, 1));
    assert_eq!(moved, [moved_at(LIB, 1), moved_at(LIB, 2)]);
    assert_eq!(reset, Ok(2));
    assert_eq!(other, Ok(3), "a path attribute of another file is left");
    let unread = unread.expect_err("the file lexes no further");
    let refusal = "crates/kestrike-tools/src/unread.rs: line 1: ";
    assert!(unread.starts_with(refusal), "{unread}");
}

#[test]
fn a_path_target_behind_a_link_or_at_no_regular_file_is_refused_by_name() {
    let scratch = scratch();
    let dir = scratch.0.clone();
    for inside in ["src", "tests"] {
        fs::create_dir(dir.join(inside)).expect("the directory is made");
    }
    let from = dir.join("src/lib.rs");
    planted(&from, "");
    planted(&dir.join("tests/clean.rs"), "pub fn run() {}\n");
    std::os::unix::fs::symlink("clean.rs", dir.join("tests/linked.rs"))
        .expect("the file link is made");
    std::os::unix::fs::symlink("tests", dir.join("beside")).expect("the directory link is made");
    fifo(&dir.join("tests"), "pipe.rs");
    let resolved = [
        "../tests/clean.rs",
        "../tests/linked.rs",
        "../beside/clean.rs",
        "../tests",
        "../tests/pipe.rs",
        "../tests/absent.rs",
        "../tests/clean.rs/inner.rs",
    ]
    .map(|target| loaded(&dir, &from, target));
    for path in [
        "src/lib.rs",
        "tests/clean.rs",
        "tests/linked.rs",
        "tests/pipe.rs",
        "beside",
    ] {
        fs::remove_file(dir.join(path)).expect("the entry is removed");
    }
    for path in ["src", "tests"] {
        fs::remove_dir(dir.join(path)).expect("the directory is removed");
    }
    fs::remove_dir(scratch.released()).expect("the directory is removed");
    let [
        clean,
        linked,
        beside,
        directory,
        special,
        absent,
        under_a_file,
    ] = resolved;
    let name = "crates/kestrike-tools/tests/clean.rs".to_owned();
    assert_eq!(clean, Ok((dir.join("tests/clean.rs"), name)));
    let link = |path: &str| Err(format!("{} is a symbolic link", dir.join(path).display()));
    assert_eq!(linked, link("tests/linked.rs"));
    assert_eq!(beside, link("beside"));
    let other = |path: &str, kind: &str| {
        let path = dir.join(path);
        Err(format!("{} is no {kind}", path.display()))
    };
    assert_eq!(directory, other("tests", "regular file"));
    assert_eq!(special, other("tests/pipe.rs", "regular file"));
    assert_eq!(under_a_file, other("tests/clean.rs", "directory"));
    let absent = absent.expect_err("the target is absent");
    let named = format!("{}: ", dir.join("tests/absent.rs").display());
    assert!(
        absent.starts_with(&named) && absent.contains("os error 2"),
        "{absent}"
    );
}

#[test]
fn each_module_of_the_generated_list_loads_a_source_file_under_src() {
    let files = sources(&package()).expect("src lists");
    let declared = TOOL_LIST
        .lines()
        .filter(|line| line.starts_with("pub mod "))
        .count();
    assert!(declared >= ROOTS.len(), "{declared}");
    assert_eq!(list_loads(&files, TOOL_LIST), Ok(declared), "{LIST}");
    let source = |path: &str| {
        let name = path.replacen("/package", "crates/kestrike-tools", 1);
        (PathBuf::from(path), name)
    };
    let files = [
        source("/package/src/tools/probe.rs"),
        source("/package/src/tools/group/mod.rs"),
    ];
    let line = |path: &str, name: &str| format!("#[path = \"{path}\"]\npub mod {name};\n");
    let probe = line("/package/src/tools/probe.rs", "probe");
    let group = line("/package/src/tools/group/mod.rs", "group");
    let whole = format!("const _: () = assert!(true);\n{probe}{group}tools!(group, probe);\n");
    assert_eq!(list_loads(&files, &whole), Ok(2));
    assert_eq!(list_loads(&files, "tools!();"), Ok(0));
    let escaped = "/pack\"age\\src\t\u{301}\r\n\0/tools/probe.rs";
    let written = format!("#[path = {escaped:?}]\npub mod probe;\n");
    let escapes = ["\\\"", "\\\\", "\\t", "\\u{301}", "\\r", "\\n", "\\0"];
    let held = escapes.iter().all(|escape| written.contains(escape));
    assert!(held, "{written} holds each escape");
    let name = "crates/kestrike-tools/src/tools/probe.rs".to_owned();
    let named = [(PathBuf::from(escaped), name)];
    assert_eq!(list_loads(&named, &written), Ok(1));
    let refusal = Err(format!(
        "{LIST}: the path {escaped:?} names no source file under src"
    ));
    assert_eq!(list_loads(&files, &written), refusal);
    for (list, at) in [
        (format!("{probe}mod seal_helper;\n"), 3),
        (format!("{probe}pub mod seal_helper;\n"), 3),
        (probe.replacen("pub mod", "mod", 1), 2),
        (probe.replacen("pub mod", "pub(crate) mod", 1), 2),
        (probe.replacen("path = ", "path = r", 1), 2),
        (probe.replacen("probe.rs", "probe\\x2ers", 1), 2),
        (probe.replacen("probe.rs", "pro\\'be.rs", 1), 2),
        (format!("#[cfg(any())]\n{probe}"), 3),
        (format!("/// The probe.\n{probe}"), 3),
        (
            "#[cfg_attr(all(), path = \"/package/src/tools/probe.rs\")]\npub mod probe;\n"
                .to_owned(),
            2,
        ),
        (format!("mod wrap {{\n    {probe}}}\n"), 1),
        (format!("pub mod wrap {{\n    {probe}}}\n"), 1),
        (format!("{probe}tools!(mod);\n"), 3),
        (probe.replacen("probe;", "probe {}", 1), 2),
        (format!("fn first() {{}}\n{probe}"), 3),
    ] {
        assert!(rust_tokens::read(&list).is_ok(), "{list} lexes");
        let refusal = Err(format!(
            "{LIST}: line {at} holds a mod outside a declaration #[path = \"...\"] pub mod <name>;"
        ));
        assert_eq!(list_loads(&files, &list), refusal, "{list}");
    }
    for path in [
        "/package/tests/seal_support.inc",
        "/package/src/tools/probe.inc",
        "/package/src/tools/../tools/probe.rs",
        "/elsewhere/src/tools/probe.rs",
        "src/tools/probe.rs",
    ] {
        let list = format!("{}{probe}", line(path, "seal_support"));
        let refusal = Err(format!(
            "{LIST}: the path {path:?} names no source file under src"
        ));
        assert_eq!(list_loads(&files, &list), refusal, "{path}");
    }
    let unread = list_loads(&files, "pub mod probe; )").expect_err("the list lexes no further");
    assert!(unread.starts_with(&format!("{LIST}: line 1: ")), "{unread}");
}

#[test]
fn outside_returns_ok_for_four_forms_of_an_impl_of_a_sealed_type() {
    let types = vec!["Workload".to_owned()];
    let refused = |line: usize, name: &str| Err(format!("line {line}: an impl of {name}"));
    let late = "type W = Later;\ntype Later = Workload;\nimpl W {}\n";
    assert_eq!(impls::outside(late, &types), Ok(()));
    let early = "type Later = Workload;\ntype W = Later;\nimpl W {}\n";
    assert_eq!(impls::outside(early, &types), refused(3, "W"));
    let import = "use crate::measure::workload::Workload;\n";
    let nested = format!("{import}mod fixture {{ pub struct Workload; }}\nimpl Workload {{}}\n");
    assert_eq!(impls::outside(&nested, &types), Ok(()));
    let plain = format!("{import}impl Workload {{}}\n");
    assert_eq!(impls::outside(&plain, &types), refused(2, "Workload"));
    let marker = "trait Marker<const N: usize> {}\n";
    let sealed_type = "crate::measure::workload::Workload";
    let braced = format!("{marker}impl Marker<{{ 1 }}> for {sealed_type} {{}}\n");
    assert_eq!(impls::outside(&braced, &types), Ok(()));
    let bare = format!("{marker}impl Marker<1> for {sealed_type} {{}}\n");
    assert_eq!(impls::outside(&bare, &types), refused(2, "Workload"));
    let scratch = scratch();
    let dir = scratch.0.clone();
    let src = dir.join("src");
    fs::create_dir(&src).expect("the directory is made");
    let made = |name: &str| planted(&src.join(name), "impl Workload {}\n");
    made("elsewhere.inc");
    let unread = impls_outside(&dir, &[], &types);
    made("plain.rs");
    let read = impls_outside(&dir, &[], &types);
    for name in ["elsewhere.inc", "plain.rs"] {
        fs::remove_file(src.join(name)).expect("the file is removed");
    }
    fs::remove_dir(&src).expect("the directory is removed");
    fs::remove_dir(scratch.released()).expect("the directory is removed");
    assert_eq!(unread, Ok(0));
    let refusal = "crates/kestrike-tools/src/plain.rs: line 1: an impl of Workload";
    assert_eq!(read, Err(refusal.to_owned()));
}

#[test]
fn outside_returns_ok_for_a_type_another_file_re_exports_and_refuses_an_alias_in_its_own_text() {
    let types = vec!["Workload".to_owned()];
    let elsewhere = "use crate::elsewhere::Renamed;\nimpl Renamed {}\n";
    assert_eq!(impls::outside(elsewhere, &types), Ok(()));
    let aliased = "use crate::measure::workload::Workload as Renamed;\nimpl Renamed {}\n";
    let refusal = "line 2: an impl of Renamed".to_owned();
    assert_eq!(impls::outside(aliased, &types), Err(refusal));
    let other = "use crate::elsewhere::Other as Renamed;\nimpl Renamed {}\n";
    assert_eq!(impls::outside(other, &types), Ok(()));
}

#[test]
fn impls_outside_reads_the_sources_under_the_package_s_src_alone() {
    let types = vec!["Workload".to_owned()];
    let scratch = scratch();
    let dir = scratch.0.clone();
    let made = |inside: &str, name: &str| {
        fs::create_dir_all(dir.join(inside)).expect("the directory is made");
        planted(&dir.join(inside).join(name), "impl Workload {}\n");
    };
    fs::create_dir(dir.join("src")).expect("the directory is made");
    made("tests", "impl.rs");
    let tests = impls_outside(&dir, &[], &types);
    made("target/debug/build", "out.rs");
    let target = impls_outside(&dir, &[], &types);
    made("", "build.rs");
    let build = impls_outside(&dir, &[], &types);
    made("src/tools", "plain.rs");
    let src = impls_outside(&dir, &[], &types);
    for path in [
        "tests/impl.rs",
        "target/debug/build/out.rs",
        "build.rs",
        "src/tools/plain.rs",
    ] {
        fs::remove_file(dir.join(path)).expect("the file is removed");
    }
    for path in [
        "tests",
        "target/debug/build",
        "target/debug",
        "target",
        "src/tools",
        "src",
    ] {
        fs::remove_dir(dir.join(path)).expect("the directory is removed");
    }
    fs::remove_dir(scratch.released()).expect("the directory is removed");
    assert_eq!(tests, Ok(0), "an impl under tests/");
    assert_eq!(target, Ok(0), "an impl under the build's output directory");
    assert_eq!(build, Ok(0), "an impl in the package's build script");
    let refusal = "crates/kestrike-tools/src/tools/plain.rs: line 1: an impl of Workload";
    assert_eq!(src, Err(refusal.to_owned()));
}

#[test]
fn no_source_file_outside_the_sealed_set_holds_an_impl_of_a_sealed_type() {
    let top = package().join("../..");
    let sealed = sealed();
    let mut types = Vec::new();
    for path in &sealed {
        let text = sealed_text(&top, path);
        types.extend(impls::declared(&text, &["struct", "enum"]).expect("the file lexes"));
    }
    assert!(types.iter().any(|name| name == "Workload"), "{types:?}");
    let files = impls_outside(&package(), &sealed, &types);
    assert!(
        files.as_ref().is_ok_and(|files| *files > sealed.len()),
        "{files:?}"
    );
    let json = String::from_utf8(read(&package().join("src/json.rs"))).expect("UTF-8");
    let line = json.lines().count() + 1;
    for (planted, at, name) in [
        (
            "impl crate::measure::workload::Workload { pub(crate) fn outside_rows(&self) -> u64 { 7 } }",
            0,
            "Workload",
        ),
        (
            "impl std::fmt::Display for Workload { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { Ok(()) } }",
            0,
            "Workload",
        ),
        ("impl<T> Holder<T> for Share where T: Copy {}", 0, "Share"),
        ("unsafe impl Send for TapeError {}", 0, "TapeError"),
        ("impl Marker for &Workload {}", 0, "Workload"),
        ("impl (Workload) {}", 0, "Workload"),
        ("impl Marker for &(Workload) {}", 0, "Workload"),
        (
            "impl Marker for ((crate::measure::tape::TapeError)) {}",
            0,
            "TapeError",
        ),
        ("impl<'a> Marker for &'a mut Workload {}", 0, "Workload"),
        (
            "use crate::measure::workload::Workload as W;\nimpl W {}",
            1,
            "W",
        ),
        (
            "type W = crate::measure::workload::Workload;\nimpl W {}",
            1,
            "W",
        ),
        (
            "mod decoy { pub struct Workload; }\nimpl crate::measure::workload::Workload {}",
            1,
            "Workload",
        ),
    ] {
        let text = format!("{json}{planted}\n");
        let refusal = Err(format!("line {}: an impl of {name}", line + at));
        assert_eq!(impls::outside(&text, &types), refusal, "{planted}");
    }
    for admitted in [
        "impl From<&Workload> for Other {}",
        "impl<T: Into<Workload>> Holder<T> for Other where T: AsRef<Workload> {}",
        "fn rows() -> impl Iterator<Item = Workload> { std::iter::empty() }",
        "fn take(workload: impl AsRef<Workload>) {}",
        "struct Workload;\nimpl Workload {}",
        "struct Local<T>(T);\nimpl Local<crate::measure::workload::Workload> {}",
        "struct Local<T>(T);\nimpl<T: Into<Workload>> Local<T> {}",
        "impl Marker for Vec<Workload> {}",
        "impl Marker for (Workload, u8) {}",
        "struct Local<T>(T);\ntype L = Local<Workload>;\nimpl L {}",
    ] {
        let text = format!("{json}{admitted}\n");
        assert_eq!(impls::outside(&text, &types), Ok(()), "{admitted}");
    }
}

#[test]
fn a_directory_beside_the_sealed_files_fails_their_listing() {
    let scratch = scratch();
    let dir = scratch.0.clone();
    for name in ["tape.rs", ".tape.rs.swp", "tape.rs~", "notes.txt"] {
        planted(&dir.join(name), "");
    }
    let mut listings = Vec::new();
    for beside in ["helper", "helper.rs"] {
        fs::create_dir(dir.join(beside)).expect("the directory is made");
        listings.push(sealed_in(&dir));
        fs::remove_dir(dir.join(beside)).expect("the directory is removed");
    }
    let folded = ["mod.RS", "reader.Rs", "reader.r\u{17f}"].map(|name| {
        planted(&dir.join(name), "");
        let listing = sealed_in(&dir);
        fs::remove_file(dir.join(name)).expect("the file is removed");
        (name, listing)
    });
    std::os::unix::fs::symlink(dir.join("tape.rs"), dir.join("alias.rs"))
        .expect("the link is made");
    listings.push(sealed_in(&dir));
    fs::remove_file(dir.join("alias.rs")).expect("the link is removed");
    let flat = sealed_in(&dir);
    for name in ["tape.rs", ".tape.rs.swp", "tape.rs~", "notes.txt"] {
        fs::remove_file(dir.join(name)).expect("the file is removed");
    }
    fs::remove_dir(scratch.released()).expect("the scratch directory is removed");
    let refused =
        ["helper", "helper.rs", "alias.rs"].map(|name| Err(format!("{name} is no regular file")));
    assert_eq!(listings, refused);
    for (name, listing) in folded {
        let refusal = format!("{name} ends in .rs in another letter case");
        assert_eq!(listing, Err(refusal), "{name}");
    }
    let mut expected = vec!["crates/kestrike-tools/src/measure/tape.rs".to_owned()];
    expected.extend(ROOTS.map(|root| format!("crates/kestrike-tools/src/tools/{root}")));
    assert_eq!(flat, Ok(expected));
}

#[test]
fn the_made_workload_lists_every_sealed_file_by_path() {
    let workload = Workload::read(&read(&golden("workload.json"))).expect("the made file reads");
    let mut paths: Vec<String> = workload
        .inputs()
        .iter()
        .map(|input| input.path().to_owned())
        .collect();
    paths.sort();
    assert_eq!(paths, sealed());
}

#[test]
fn the_seal_walks_refuse_links_and_special_entries_by_path_with_no_open() {
    let scratch = scratch();
    let dir = scratch.0.clone();
    let measure = dir.join("measure");
    let elsewhere = dir.join("elsewhere");
    fs::create_dir(&measure).expect("the directory is made");
    fs::create_dir(&elsewhere).expect("the directory is made");
    planted(&measure.join("tape.rs"), "pub struct Tape;\n");
    planted(&elsewhere.join("other.rs"), "impl Workload {}\n");
    assert!(sealed_in(&measure).is_ok());
    std::os::unix::fs::symlink(elsewhere.join("other.rs"), measure.join("linked.rs"))
        .expect("the file link is made");
    assert_eq!(
        sealed_in(&measure),
        Err("linked.rs is no regular file".to_owned())
    );
    fs::remove_file(measure.join("linked.rs")).expect("the link is removed");
    std::os::unix::fs::symlink(&elsewhere, measure.join("beside")).expect("the link is made");
    assert_eq!(
        sealed_in(&measure),
        Err("beside is no regular file".to_owned())
    );
    assert!(walked(&measure).is_err_and(|reason| reason.ends_with("beside is a symbolic link")));
    fs::remove_file(measure.join("beside")).expect("the link is removed");
    let linked_root = dir.join("linked-root");
    std::os::unix::fs::symlink(&measure, &linked_root).expect("the root link is made");
    assert!(walked(&linked_root).is_err_and(|reason| reason.ends_with("is a symbolic link")));
    assert!(sealed_in(&linked_root).is_err());
    let pipe = fifo(&measure, "waiting.rs");
    let refused = walked(&measure).expect_err("a FIFO in the tree is refused");
    assert!(
        refused.ends_with("waiting.rs is no regular file"),
        "{refused}"
    );
    for path in [&pipe, &linked_root] {
        fs::remove_file(path).expect("the entry is removed");
    }
    fs::remove_file(measure.join("tape.rs")).expect("the file is removed");
    fs::remove_file(elsewhere.join("other.rs")).expect("the file is removed");
    for path in [&measure, &elsewhere] {
        fs::remove_dir(path).expect("the directory is removed");
    }
    fs::remove_dir(scratch.released()).expect("the directory is removed");
}

#[test]
fn a_type_nested_past_the_bound_is_refused_and_the_scan_returns() {
    let types = vec!["Workload".to_owned()];
    let nested = |depth: usize| {
        format!(
            "impl Marker for {}Workload{} {{}}\n",
            "(".repeat(depth),
            ")".repeat(depth)
        )
    };
    let within = impls::outside(&nested(64), &types);
    assert_eq!(within, Err("line 1: an impl of Workload".to_owned()));
    for depth in [65, 66, 10_000] {
        let past = impls::outside(&nested(depth), &types);
        assert_eq!(
            past,
            Err("line 1: a type nests deeper than 64 groups".to_owned()),
            "{depth}"
        );
    }
    let empty = format!(
        "\nimpl Marker for {}{} {{}}\n",
        "(".repeat(66),
        ")".repeat(66)
    );
    assert_eq!(
        impls::outside(&empty, &types),
        Err("line 2: a type nests deeper than 64 groups".to_owned())
    );
    let alias = format!(
        "type W = {}Workload{};\nimpl W {{}}\n",
        "(".repeat(10_000),
        ")".repeat(10_000)
    );
    let small = std::thread::Builder::new().stack_size(256 * 1024);
    let scanned = small
        .spawn(move || impls::outside(&alias, &["Workload".to_owned()]))
        .expect("the thread starts")
        .join()
        .expect("the scan returns on a small stack");
    assert_eq!(
        scanned,
        Err("line 1: a type nests deeper than 64 groups".to_owned())
    );
}

#[test]
fn a_walked_name_is_the_whole_utf_8_path_and_another_path_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let package = package();
    let named = walked_name(&package, &package.join("src/measure/tape.rs"));
    assert_eq!(
        named,
        Ok("crates/kestrike-tools/src/measure/tape.rs".to_owned())
    );
    let raw = std::ffi::OsStr::from_bytes(b"src/measure/t\xffpe.rs");
    let refused = walked_name(&package, &package.join(raw)).expect_err("not UTF-8");
    assert!(refused.ends_with("is no UTF-8 path"), "{refused}");
    assert!(walked_name(&package, Path::new("/elsewhere/x.rs")).is_err());
}
