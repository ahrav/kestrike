//! `kestrike-inspect` reads its image path as OS bytes and exits 0, 1 or 2
//! by its documented contract, leaving the image's bytes unchanged. These
//! tests spawn the built binary through `CARGO_BIN_EXE_kestrike-inspect`.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
#![allow(
    clippy::disallowed_methods,
    reason = "these integration tests launch the host image inspector"
)]

use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use kestrike::failover::rollout::Family;

/// The record fixture whose 3,000-byte body occupies one 4 KiB chunk.
const BODY: &[u8] = include_bytes!("../src/storage/record/fixtures/body.rec");
/// The record unit and the chunk length the fixture was written under.
const UNIT: usize = 4096;
const SCAN_USAGE: &str = "give --image <path> [--range <start>:<end>]
  the scan reads 4096-byte unit boundaries from the window's start rounded up to one; a candidate is a boundary that starts with the record magic
  a window that starts at 0 and holds the first 32768 bytes has its two root slots read
  exit 0: a record found, every record valid and, where the root slots are read, one whole
  exit 1: a record failed, no record found, or the root slots read and none whole
  exit 2: a usage, open, size, read or write error
";

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

#[path = "support/version.rs"]
#[allow(
    dead_code,
    reason = "this target expects the lines of its own binary's formats alone"
)]
mod version;

#[path = "support/build_word.rs"]
mod build_word;

#[path = "support/build_refusal.rs"]
mod build_refusal;

fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(
        &scratch::temp_base(owner),
        &format!("inspect-cli-{name}"),
        0o700,
    )
}

/// A one-record image: the fixture padded to a whole unit.
fn golden() -> Vec<u8> {
    let mut image = BODY.to_vec();
    image.resize(UNIT, 0);
    image
}

fn inspect(args: &[&OsStr]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(args)
        .output()
        .unwrap()
}

fn status(output: &Output) -> Option<i32> {
    output.status.code()
}

/// The premise of a case at the file size limit: under a limit of zero, a write to `file` ends a process that
/// keeps the signal's default disposition, as a shell does. A case whose own process ignored the signal would
/// hand that to its children, and a word that never took the signal as an error would pass there.
fn the_limit_s_signal_ends_a_write_to(file: fs::File) {
    use std::os::unix::process::ExitStatusExt;
    let premise = Command::new("/bin/sh")
        .env_clear()
        .args(["-c", "ulimit -f 0; echo report"])
        .stdout(file)
        .output()
        .unwrap();
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
}

/// The arguments that scan the whole of `image`.
fn scan(image: &Path) -> Output {
    inspect(&["--image".as_ref(), image.as_os_str()])
}

#[test]
fn version_answers_with_the_build_s_revision_and_the_formats_of_its_commands_ahead_of_each_command()
{
    let formats = [
        version::reads(Family::RecordHeader),
        version::reads(Family::Mappings),
    ];
    for asked in ["--version", "-V"] {
        for words in [
            &[asked][..],
            &["--image", asked],
            &["--chunk-len", "x", asked],
            &["--bogus", asked],
            &[asked, "--bogus"],
            &["clock-probe", asked],
            &["clock-probe", "--scale", asked],
            &["bind-record", "--state-dir", asked],
            &["bind-starts", asked],
            &["build", asked],
            &["version", asked],
        ] {
            let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            version::assert_answer("kestrike-inspect", &formats, &inspect(&args), &args);
        }
    }
    for word in ["version", "--Version", "-v"] {
        let refused = inspect(&[word.as_ref()]);
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert_eq!(status(&refused), Some(2), "{word}: {stderr}");
        assert!(refused.stdout.is_empty(), "{word}");
        assert!(
            stderr.starts_with(&format!(
                "kestrike-inspect: unknown argument {word}; give --image"
            )),
            "{word}: {stderr}"
        );
    }
    let probe = inspect(&["clock-probe".as_ref(), "version".as_ref()]);
    assert_eq!(status(&probe), Some(2));
    assert!(probe.stdout.is_empty());
    let dir = scratch("version-record");
    let read = kestrike::failover::rollout::FormatSet::current().versions(Family::Mappings);
    let other = read.reads.1.checked_add(1).unwrap();
    fs::write(dir.join("mappings"), format!("format={other}\n")).unwrap();
    let record = inspect(&[
        "bind-record".as_ref(),
        "--state-dir".as_ref(),
        dir.as_os_str(),
        "--volume".as_ref(),
        "vol-0123456789abcdef0".as_ref(),
        "--address".as_ref(),
        "0000:00:1f.0".as_ref(),
    ]);
    assert_eq!(
        String::from_utf8_lossy(&record.stdout),
        "record: unread: Version\n",
        "the word reads the mappings record and refuses one of format {other}: {}",
        String::from_utf8_lossy(&record.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A verified image at a path whose bytes are not UTF-8 is read through
/// those bytes, exits 0 and keeps its contents.
#[test]
fn a_non_utf8_image_path_is_read_unchanged_and_verifies() {
    let dir = scratch("non-utf8");
    let image = dir.join(OsString::from_vec(b"image-\xff\xfe.img".to_vec()));
    fs::write(&image, golden()).unwrap();
    let output = scan(&image);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(0), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.starts_with("image \"") && stdout.contains("\\xFF\\xFE"),
        "the header names the path's bytes exactly: {stdout}"
    );
    assert_eq!(
        fs::read(&image).unwrap(),
        golden(),
        "the image keeps its bytes"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_exit_class_is_reached_by_a_deterministic_case() {
    let dir = scratch("exits");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    assert_eq!(status(&scan(&image)), Some(0));
    let empty = inspect(&[
        "--image".as_ref(),
        image.as_os_str(),
        "--range".as_ref(),
        "0:0".as_ref(),
    ]);
    assert_eq!(status(&empty), Some(1), "an empty window holds no record");

    let corrupted = dir.join("corrupted.img");
    let mut bytes = golden();
    bytes[BODY.len() - 1] ^= 0xff;
    fs::write(&corrupted, &bytes).unwrap();
    assert_eq!(status(&scan(&corrupted)), Some(1), "a candidate fails");
    assert_eq!(fs::read(&corrupted).unwrap(), bytes);

    let stderr = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();
    let missing = scan(&dir.join("missing.img"));
    assert_eq!(status(&missing), Some(2), "open error");
    assert!(
        stderr(&missing).contains(": opening "),
        "{}",
        stderr(&missing)
    );
    for path in [dir.as_path(), Path::new("/dev/null")] {
        let output = scan(path);
        assert_eq!(status(&output), Some(2), "{path:?}: {}", stderr(&output));
        assert!(
            stderr(&output).contains(": not a regular file or block device"),
            "{path:?}: {}",
            stderr(&output)
        );
    }
    let past = inspect(&[
        "--image".as_ref(),
        image.as_os_str(),
        "--range".as_ref(),
        "0:8192".as_ref(),
    ]);
    assert_eq!(status(&past), Some(2), "a range past the image");
    assert!(
        stderr(&past).contains("the range needs"),
        "{}",
        stderr(&past)
    );
    let non_utf8 = OsStr::from_bytes(b"\xff");
    for args in [
        vec![],
        vec!["--range".as_ref(), "0:0".as_ref()],
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--range".as_ref(),
            non_utf8,
        ],
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            "4096".as_ref(),
        ],
        vec![non_utf8, image.as_os_str()],
        vec!["--image".as_ref()],
        vec!["--bogus".as_ref()],
        vec!["--bogus".as_ref(), "x".as_ref()],
    ]
    .into_iter()
    .chain(["0-10", "a:b", "8:4"].map(|range| {
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--range".as_ref(),
            range.as_ref(),
        ]
    })) {
        let output = inspect(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(status(&output), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains("give --image"), "{args:?}: {stderr}");
    }
    assert_eq!(
        fs::read(&image).unwrap(),
        golden(),
        "no case changed the image"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `open(2)` on a FIFO with no writer waits for one unless the open is
/// non-blocking, so this wait is bounded: a scan still running after ten
/// seconds is killed and the test fails instead of hanging the suite.
#[test]
fn a_writerless_fifo_is_refused_without_blocking() {
    let dir = scratch("fifo");
    let fifo = dir.join("image.fifo");
    let c_path = CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_path` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), fifo.as_os_str()])
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the open of a writerless FIFO blocked");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{stderr}");
    assert!(
        stderr.contains(": not a regular file or block device"),
        "{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_report_that_standard_output_refuses_exits_2_and_names_the_write() {
    let dir = scratch("full-output");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let full = fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("premise: /dev/full opens for writing");
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), image.as_os_str()])
        .stdout(full)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{stderr}");
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_report_or_a_diagnostic_that_cannot_be_written_exits_2() {
    let dir = scratch("unwritable-output");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    assert_eq!(
        status(&scan(&image)),
        Some(0),
        "premise: the image scans to exit 0"
    );
    let report = dir.join("report");
    fs::write(&report, b"").unwrap();
    let read_only = fs::File::open(&report).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), image.as_os_str()])
        .stdout(read_only)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        status(&output),
        Some(2),
        "a standard output open for reading alone: {stderr}"
    );
    assert!(stderr.contains(": writing the report of "), "{stderr}");

    let full = || {
        fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .expect("premise: /dev/full opens for writing")
    };
    let absent = dir.join("absent.img");
    let refusals: [(&str, Vec<&OsStr>); 3] = [
        ("a usage error", vec!["--bogus".as_ref()]),
        (
            "an open error",
            vec!["--image".as_ref(), absent.as_os_str()],
        ),
        ("a sizing error", vec!["--image".as_ref(), dir.as_os_str()]),
    ];
    for (name, args) in refusals {
        let refused = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .args(args)
            .stderr(full())
            .output()
            .unwrap();
        assert_eq!(
            status(&refused),
            Some(2),
            "{name} whose diagnostic /dev/full refuses: {refused:?}"
        );
        assert_eq!(refused.stdout, b"", "{name}");
    }
    let both = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), image.as_os_str()])
        .stdout(full())
        .stderr(full())
        .output()
        .unwrap();
    assert_eq!(
        status(&both),
        Some(2),
        "a report and its diagnostic that /dev/full refuses: {both:?}"
    );

    let many = dir.join("many.img");
    fs::write(&many, golden().repeat(64)).unwrap();
    let whole = scan(&many);
    let lines = String::from_utf8_lossy(&whole.stdout);
    let ahead = lines.find("\nscanned ").expect("a summary line");
    assert!(
        ahead > 8192,
        "premise: the record lines of 64 records pass the writer's 8,192-byte buffer: {ahead}"
    );
    let sink = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), many.as_os_str()])
        .stdout(full())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&sink.stderr);
    assert_eq!(
        status(&sink),
        Some(2),
        "a record line that /dev/full refuses: {stderr}"
    );
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_report_at_the_file_size_limit_exits_2_and_not_by_the_limit_s_signal() {
    use std::os::unix::process::ExitStatusExt;
    let dir = scratch("output-limit");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let report = dir.join("report");
    let limited = |script: &str, words: &[&OsStr], out: fs::File| {
        Command::new("/bin/sh")
            .env_clear()
            .current_dir(&dir)
            .args(["-c", script, "sh"])
            .args(words)
            .stdout(out)
            .output()
            .unwrap()
    };
    let created = fs::File::create(&report).unwrap();
    let premise = limited("ulimit -f 0; echo report", &[], created);
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
    let words: [&OsStr; 3] = [
        OsStr::new(env!("CARGO_BIN_EXE_kestrike-inspect")),
        "--image".as_ref(),
        image.as_os_str(),
    ];
    let opened = fs::OpenOptions::new().write(true).open(&report).unwrap();
    let output = limited("ulimit -f 0; exec \"$@\"", &words, opened);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{output:?}");
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    assert_eq!(fs::read(&report).unwrap(), b"");
    let unused = fs::File::open(&report).unwrap();
    let refused = limited("ulimit -f 0; exec \"$@\" 2>>report", &words[..1], unused);
    assert_eq!(status(&refused), Some(2), "{refused:?}");
    assert_eq!(fs::read(&report).unwrap(), b"");
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

/// Image V represents the start of a volume: root blocks at 0 and 4,096, zeros to 32,768, then three
/// checkpoint units, two delta blocks and three objects, each padded to whole units. The first object
/// states a chunk length of 8,192 bytes and every other record 4,096.
mod volume {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::PathBuf;

    use kestrike::storage::Crc32c;

    use super::{BODY, SCAN_USAGE, UNIT, golden, inspect, scan, scratch, status};

    const ROOT_A: &[u8] = include_bytes!("../src/sim/fixtures/root-empty-range-v8004.block");
    const ROOT_B: &[u8] = include_bytes!("../src/sim/fixtures/root-one-block-range-v8004.block");
    const CHECKPOINT: &[u8] = include_bytes!("../src/storage/recovery/fixtures/checkpoint-1.slot");
    const DELTA: &[u8] = include_bytes!("../src/storage/recovery/fixtures/delta-1.blocks");
    const MIXED: &[u8] = include_bytes!("../src/storage/record/fixtures/mixed.rec");
    const BOUNDARY: &[u8] = include_bytes!("../src/storage/record/fixtures/boundary.rec");

    /// `ROOTS` measures the root area's length in bytes.
    const ROOTS: usize = 32_768;
    /// Each tuple lists the record offset, chunk length, and record kind, in that order.
    const RECORDS: [(usize, u32, &str); 8] = [
        (ROOTS, 4096, "checkpoint-unit"),
        (ROOTS + UNIT, 4096, "checkpoint-unit"),
        (ROOTS + 2 * UNIT, 4096, "checkpoint-unit"),
        (ROOTS + 3 * UNIT, 4096, "delta-block"),
        (ROOTS + 4 * UNIT, 4096, "delta-block"),
        (ROOTS + 5 * UNIT, 8192, "object"),
        (ROOTS + 6 * UNIT, 4096, "object"),
        (ROOTS + 8 * UNIT, 4096, "object"),
    ];

    fn body_at_8192() -> Vec<u8> {
        let mut record = BODY.to_vec();
        record[80..84].copy_from_slice(&8192u32.to_le_bytes());
        record[12..16].fill(0);
        let crc = Crc32c::detect().checksum(&record[..116]);
        record[12..16].copy_from_slice(&crc.to_le_bytes());
        record
    }

    fn image_v() -> Vec<u8> {
        let mut image = [ROOT_A, ROOT_B].concat();
        image.resize(ROOTS, 0);
        for part in [CHECKPOINT, DELTA, &body_at_8192(), MIXED, BOUNDARY] {
            image.extend_from_slice(part);
            image.resize(image.len().next_multiple_of(UNIT), 0);
        }
        assert_eq!(
            image.len(),
            ROOTS + 10 * UNIT,
            "premise: the fixtures fill ten units"
        );
        image
    }

    fn written(name: &str, bytes: &[u8]) -> (PathBuf, PathBuf) {
        let dir = scratch(&format!("volume-{name}"));
        let image = dir.join("volume.img");
        fs::write(&image, bytes).unwrap();
        (dir, image)
    }

    fn word<'a>(line: &'a str, label: &str) -> &'a str {
        let (_, rest) = line
            .split_once(&format!(" {label} "))
            .unwrap_or_else(|| panic!("no {label} in {line}"));
        rest.split(' ').next().unwrap()
    }

    fn records(stdout: &str) -> Vec<&str> {
        stdout
            .lines()
            .filter(|line| line.starts_with("record at "))
            .collect()
    }

    const MIXED_AT: usize = ROOTS + 6 * UNIT;
    const WHOLE_ROOTS: &str = "roots: slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3; \
         slot B at 4096 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 sequence 3";
    const NO_ROOTS: &str = "roots: slot A at 0 not whole (invalid); \
         no slot B: no block from 4096 to 16384 records its offset as its unit";
    const UNREAD_ROOTS: &str = "roots: not read: the window leaves out bytes of [0, 32768)";

    fn scanned(name: &str, bytes: &[u8], range: Option<&str>) -> (Option<i32>, String) {
        let (dir, image) = written(name, bytes);
        let mut args: Vec<&OsStr> = vec!["--image".as_ref(), image.as_os_str()];
        if let Some(range) = range {
            args.extend::<[&OsStr; 2]>(["--range".as_ref(), range.as_ref()]);
        }
        let output = inspect(&args);
        assert_eq!(
            fs::read(&image).unwrap(),
            bytes,
            "the image keeps its bytes"
        );
        let _ = fs::remove_dir_all(&dir);
        (status(&output), String::from_utf8(output.stdout).unwrap())
    }

    fn closing(stdout: &str) -> Vec<&str> {
        stdout
            .lines()
            .skip(1)
            .skip_while(|line| line.starts_with("record at "))
            .collect()
    }

    fn assert_closing(stdout: &str, summary: &str, roots: &str) {
        assert_closing_labels(
            stdout,
            summary,
            roots,
            &["unseen:", "authority:", "mapper:"],
        );
    }

    fn assert_closing_labels(stdout: &str, summary: &str, roots: &str, labels: &[&str]) {
        let closing = closing(stdout);
        assert_eq!(closing[..2], [summary, roots], "{stdout}");
        let seen: Vec<&str> = closing[2..]
            .iter()
            .map(|line| line.split(' ').next().unwrap())
            .collect();
        assert_eq!(seen, labels, "{stdout}");
    }

    #[test]
    fn a_usage_error_prints_what_the_scan_reads_and_what_each_exit_shows() {
        let refused = inspect(&[]);
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("kestrike-inspect: --image is required; {SCAN_USAGE}")
        );
        assert_eq!(refused.stdout, b"");
        assert_eq!(status(&refused), Some(2));
    }

    #[test]
    fn each_exit_the_usage_states_is_the_status_of_a_scan_it_describes() {
        let refused = inspect(&[]);
        let usage = String::from_utf8_lossy(&refused.stderr);
        let stated: Vec<&str> = usage
            .lines()
            .filter(|line| line.starts_with("  exit "))
            .collect();
        assert_eq!(
            stated,
            [
                "  exit 0: a record found, every record valid and, where the root slots are read, one whole",
                "  exit 1: a record failed, no record found, or the root slots read and none whole",
                "  exit 2: a usage, open, size, read or write error",
            ]
        );

        let whole = image_v();
        let mut failed = image_v();
        failed[ROOTS + 9 * UNIT] ^= 0xff;
        let mut rootless = image_v();
        rootless[..ROOTS].fill(0);
        let cases: [(&str, &[u8], Option<i32>); 5] = [
            (
                "a record found, every record valid, one root slot whole",
                &whole,
                Some(0),
            ),
            (
                "a record found and valid, the root slots not read",
                &golden(),
                Some(0),
            ),
            ("a record failed", &failed, Some(1)),
            ("no record found", &vec![0; ROOTS + UNIT], Some(1)),
            ("the root slots read and none whole", &rootless, Some(1)),
        ];
        for (name, image, expected) in cases {
            let (status, stdout) = scanned("stated-exit", image, None);
            assert_eq!(status, expected, "{name}: {stdout}");
        }

        assert_eq!(status(&refused), Some(2), "a usage error");
        let dir = scratch("volume-stated-exit-2");
        for path in [dir.join("absent.img"), dir.clone()] {
            assert_eq!(
                status(&scan(&path)),
                Some(2),
                "an open or size error: {path:?}"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_image_of_zeros_exits_1_with_no_record_and_no_whole_root() {
        let (status, stdout) = scanned("zeros", &vec![0; ROOTS + 10 * UNIT], None);
        assert_closing(
            &stdout,
            "scanned [0, 73728) read-only: 18 units, 0 records found, 0 valid, 0 failed",
            NO_ROOTS,
        );
        assert_eq!(status, Some(1), "zeros hold no record: {stdout}");
    }

    #[test]
    fn whole_roots_over_no_record_exit_1() {
        let mut image = image_v();
        image[ROOTS..].fill(0);
        let (status, stdout) = scanned("roots-alone", &image, None);
        assert_closing(
            &stdout,
            "scanned [0, 73728) read-only: 18 units, 0 records found, 0 valid, 0 failed",
            WHOLE_ROOTS,
        );
        assert_eq!(
            status,
            Some(1),
            "whole roots stand over no record: {stdout}"
        );
    }

    #[test]
    fn valid_records_behind_a_zeroed_root_area_exit_1() {
        let mut image = image_v();
        image[..ROOTS].fill(0);
        let (status, stdout) = scanned("records-alone", &image, None);
        assert_closing(
            &stdout,
            "scanned [0, 73728) read-only: 16 units, 8 records found, 8 valid, 0 failed",
            NO_ROOTS,
        );
        assert_eq!(status, Some(1), "no root slot is whole: {stdout}");
    }

    fn lost_record_exits_0(name: &str, damage: impl Fn(&mut [u8])) {
        let (_, whole) = scanned(&format!("{name}-whole"), &image_v(), None);
        let mut image = image_v();
        damage(&mut image[MIXED_AT..MIXED_AT + 2 * UNIT]);
        let (status, stdout) = scanned(name, &image, None);
        let lost = format!("record at {MIXED_AT} ");
        let expected: Vec<&str> = whole
            .lines()
            .skip(1)
            .filter(|line| !line.starts_with(&lost))
            .map(|line| match line.starts_with("scanned ") {
                true => {
                    "scanned [0, 73728) read-only: 17 units, 7 records found, 7 valid, 0 failed"
                }
                false => line,
            })
            .collect();
        assert_eq!(
            whole.lines().count(),
            expected.len() + 2,
            "premise: image V's report holds the record's line: {whole}"
        );
        assert_eq!(
            stdout.lines().skip(1).collect::<Vec<_>>(),
            expected,
            "the report loses the record's line and counts 7: {stdout}"
        );
        assert_closing(
            &stdout,
            "scanned [0, 73728) read-only: 17 units, 7 records found, 7 valid, 0 failed",
            WHOLE_ROOTS,
        );
        assert_eq!(status, Some(0), "{stdout}");
    }

    #[test]
    fn a_record_with_its_first_byte_flipped_is_not_found_and_the_scan_exits_0() {
        lost_record_exits_0("first-byte", |record| record[0] ^= 0xff);
    }

    #[test]
    fn a_record_with_its_first_unit_zeroed_is_not_found_and_the_scan_exits_0() {
        lost_record_exits_0("first-unit", |record| record[..UNIT].fill(0));
    }

    #[test]
    fn a_zeroed_record_is_not_found_and_the_scan_exits_0() {
        lost_record_exits_0("zeroed", |record| record.fill(0));
    }

    #[test]
    fn an_empty_window_and_a_window_with_no_unit_exit_1() {
        for (range, summary) in [
            (
                "0:0",
                "scanned [0, 0) read-only: 0 units, 0 records found, 0 valid, 0 failed",
            ),
            (
                "1:4096",
                "scanned [1, 4096) read-only: 0 units, 0 records found, 0 valid, 0 failed",
            ),
        ] {
            let (status, stdout) = scanned("empty-window", &image_v(), Some(range));
            assert_closing(&stdout, summary, UNREAD_ROOTS);
            let unseen = closing(&stdout)[2];
            assert!(
                !unseen.contains("root"),
                "the roots line alone speaks of the root slots: {unseen}"
            );
            assert_eq!(
                status,
                Some(1),
                "the window {range} holds no record: {stdout}"
            );
        }
    }

    #[test]
    fn a_record_half_written_over_fails_at_its_chunk_and_the_report_adds_the_failed_line() {
        const BOUNDARY_AT: usize = ROOTS + 8 * UNIT;
        let mut image = image_v();
        image[BOUNDARY_AT + UNIT..].copy_from_slice(&MIXED[120..120 + UNIT]);
        let (status, stdout) = scanned("half-written", &image, None);
        let half = records(&stdout)[7];
        assert!(
            half.starts_with(&format!("record at {BOUNDARY_AT} "))
                && half.ends_with(
                    " chunk-crcs [c97ed40e e2060004] \
                     failed chunk 1 bytes [69632, 73728) stored-crc e2060004 computed-crc 4078a52a"
                ),
            "the record fails at its second chunk, in labeled words: {half}"
        );
        assert_closing_labels(
            &stdout,
            "scanned [0, 73728) read-only: 17 units, 8 records found, 7 valid, 1 failed",
            WHOLE_ROOTS,
            &["unseen:", "failed:", "authority:", "mapper:"],
        );
        let closing = closing(&stdout);
        assert!(
            closing[3].contains("a record the cache freed keeps its bytes")
                && closing[3].contains("cannot tell it from a damaged record in service"),
            "{}",
            closing[3]
        );
        assert_eq!(status, Some(1), "{stdout}");
    }

    #[test]
    fn a_whole_older_record_at_a_record_s_place_reads_valid_and_the_scan_exits_0() {
        let mut image = image_v();
        image[MIXED_AT..MIXED_AT + 2 * UNIT].copy_from_slice(BOUNDARY);
        let (status, stdout) = scanned("older-record", &image, None);
        assert_closing(
            &stdout,
            "scanned [0, 73728) read-only: 16 units, 8 records found, 8 valid, 0 failed",
            WHOLE_ROOTS,
        );
        let replaced = records(&stdout)[6];
        assert!(
            replaced.starts_with(&format!("record at {MIXED_AT} metadata 10 body 8062 "))
                && replaced.ends_with(" valid"),
            "the place holds the other record's lengths and reads valid: {replaced}"
        );
        assert!(!stdout.contains("verified"), "{stdout}");
        let unseen = closing(&stdout)[2];
        for words in [
            "no index",
            "lost its header",
            "a whole older record that reads valid",
            "replaced or freed",
            "a valid record was checked under the chunk length its line prints",
            "a volume read holds an object to the volume's own length",
            "an earlier one of the volume at rest",
        ] {
            assert!(unseen.contains(words), "unseen: lacks {words:?}: {unseen}");
        }
        assert_eq!(status, Some(0), "{stdout}");
    }

    #[test]
    fn image_v_exits_0_and_each_line_prints_its_own_chunk_length() {
        let (dir, image) = written("v", &image_v());
        let output = scan(&image);
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert_eq!(
            status(&output),
            Some(0),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let seen: Vec<(usize, u32, &str, bool)> = records(&stdout)
            .iter()
            .map(|line| {
                (
                    word(line, "at").parse().unwrap(),
                    word(line, "chunk-len").parse().unwrap(),
                    word(line, "kind"),
                    line.ends_with(" valid"),
                )
            })
            .collect();
        assert_eq!(
            seen,
            RECORDS.map(|(at, chunk_len, kind)| (at, chunk_len, kind, true)),
            "{stdout}"
        );

        let refused = inspect(&[
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            "4096".as_ref(),
        ]);
        assert_eq!(status(&refused), Some(2));
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("kestrike-inspect: unknown argument --chunk-len; {SCAN_USAGE}")
        );
        assert_eq!(refused.stdout, b"");
        assert_eq!(
            fs::read(&image).unwrap(),
            image_v(),
            "the image keeps its bytes"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn clock_writer_prints_no_record_for_a_refused_command_line_or_a_process_that_ended() {
    let run = |words: &[&str]| {
        let mut args: Vec<&OsStr> = vec![OsStr::new("clock-writer")];
        args.extend(words.iter().map(OsStr::new));
        let output = inspect(&args);
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.stdout, b"", "{words:?}: {said}");
        (status(&output), said)
    };
    for (words, sentence) in [
        (&[][..], "--pid is required"),
        (&["--pid"][..], "--pid needs a value"),
        (&["--pid", "0"][..], "--pid needs a process id above zero"),
        (&["--pid", "+7"][..], "--pid needs a process id above zero"),
        (&["--pid", "07"][..], "--pid needs a process id above zero"),
        (
            &["--pid", "4294967295"][..],
            "--pid needs a process id above zero",
        ),
        (&["--pid", "7", "--pid", "7"][..], "--pid is given twice"),
        (
            &["--pid", "7", "--record", "x"][..],
            "unknown argument --record",
        ),
    ] {
        let (ended, said) = run(words);
        assert_eq!(ended, Some(2), "{words:?}: {said}");
        assert_eq!(
            said,
            format!(
                "kestrike-inspect: clock-writer: {sentence}; give clock-writer --pid <n> [--segment <path>]\n"
            ),
            "{words:?}"
        );
    }
    let mut child = Command::new("true").spawn().expect("the child starts");
    let ended = child.id().to_string();
    child.wait().unwrap();
    let dir = scratch("clock-writer");
    let segment = dir.join("shm0");
    fs::write(&segment, [0; 80]).unwrap();
    let (status, said) = run(&["--pid", &ended, "--segment", segment.to_str().unwrap()]);
    assert_eq!(status, Some(1), "{said}");
    assert!(
        said.starts_with(&format!(
            "kestrike-inspect: clock-writer: process {ended} is not opened: "
        )),
        "{said}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn clock_writer_prints_the_record_of_a_process_that_maps_and_locks_its_segment() {
    use std::os::fd::AsRawFd;

    use sha2::{Digest, Sha256};

    let dir = scratch("clock-writer-record");
    let segment = dir.join("shm0");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&segment)
        .unwrap();
    file.set_len(80).unwrap();
    let fd = file.as_raw_fd();
    // SAFETY: `file` owns `fd` for the call's duration.
    assert_eq!(unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) }, 0);
    let access = libc::PROT_READ | libc::PROT_WRITE;
    // SAFETY: the call maps the 80 bytes of `file` at an address the kernel chooses, and no reference is made
    // into the mapping.
    let mapped = unsafe { libc::mmap(std::ptr::null_mut(), 80, access, libc::MAP_SHARED, fd, 0) };
    assert_ne!(mapped, libc::MAP_FAILED);
    let pid = std::process::id().to_string();
    let words = ["clock-writer", "--pid", &pid, "--segment"].map(OsStr::new);
    let output = inspect(&[&words[..], &[segment.as_os_str()]].concat());
    // SAFETY: `mapped` is the 80-byte mapping made above, which nothing else holds.
    assert_eq!(unsafe { libc::munmap(mapped, 80) }, 0);
    let said = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(0), "{said}");
    assert_eq!(said, "");

    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let (_, fields) = stat.rsplit_once(')').unwrap();
    let start = fields.split(' ').nth(20).unwrap();
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let euid = unsafe { libc::geteuid() };
    let meta = file.metadata().unwrap();
    let digest: String = Sha256::digest(fs::read(std::env::current_exe().unwrap()).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!(
            "clock-writer boot={} pid={pid} euid={euid} start={start} dev={} ino={} sha256={digest}\n",
            boot.trim_end(),
            meta.dev(),
            meta.ino()
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bind_starts_prints_its_four_lines_and_refuses_an_argument_outside_its_form() {
    let run = |words: &[&str]| {
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        inspect(&args)
    };
    let ran = run(&["bind-starts", "--ran", "30", "--span", "1"]);
    assert_eq!(status(&ran), Some(0));
    assert_eq!(String::from_utf8_lossy(&ran.stderr), "");
    let stdout = String::from_utf8(ran.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 4, "{stdout}");
    assert!(
        lines[0].starts_with("series: ") && lines[0].contains(" readings over "),
        "{stdout}"
    );
    assert!(
        lines[1].starts_with("longest span with no start: "),
        "{stdout}"
    );
    assert_eq!(
        lines[2],
        "window: 100 ms, the 30000 ms the command ran over 300"
    );
    assert!(lines[3].starts_with("span: "), "{stdout}");
    let usage = "give bind-starts --ran <seconds> [--span <seconds>]";
    for (words, said) in [
        (
            &["bind-starts"][..],
            "--ran needs seconds from 30 with at most three decimals, as 44.1",
        ),
        (
            &["bind-starts", "--ran", "29.999"],
            "--ran needs seconds from 30 with at most three decimals, as 44.1",
        ),
        (
            &["bind-starts", "--ran", "44.1", "--span", "0"],
            "--span needs whole seconds from 1 to 9999",
        ),
        (
            &["bind-starts", "--ran", "44.1", "--ran", "3"],
            "--ran is given twice",
        ),
        (&["bind-starts", "44.1"], "unknown argument 44.1"),
    ] {
        let refused = run(words);
        assert_eq!(status(&refused), Some(2), "{words:?}");
        assert_eq!(refused.stdout, b"", "{words:?}");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("kestrike-inspect: bind-starts: {said}; {usage}\n")
        );
    }
}

#[test]
fn bind_record_reads_a_directory_with_no_record_and_refuses_an_argument_outside_its_form() {
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-inspect-cli-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    kestrike::bind::prepare_state_dir(&base, owner).unwrap();
    let dir = scratch::own_dir(&fs::canonicalize(&base).unwrap(), "bind-record", 0o700);
    let volume = "vol-0123456789abcdef0";
    let run = |words: &[&OsStr]| inspect(&[&[OsStr::new("bind-record")], words].concat());
    let ran = run(&[
        "--state-dir".as_ref(),
        dir.as_os_str(),
        "--volume".as_ref(),
        volume.as_ref(),
        "--address".as_ref(),
        "0000:00:1f.0".as_ref(),
    ]);
    assert_eq!(status(&ran), Some(0));
    assert_eq!(String::from_utf8_lossy(&ran.stderr), "");
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap(),
        format!("record: none: {dir:?} holds no mappings record\n")
    );
    let usage = "give bind-record --state-dir <dir> --volume <id> --address <pci> [--eni <id>]";
    for (words, said) in [
        (
            &["--state-dir", "/run/kestrike", "--volume", volume][..],
            "--state-dir, --volume and --address are required",
        ),
        (
            &[
                "--state-dir",
                "/run/kestrike",
                "--volume",
                volume,
                "--address",
                "0000:00:1F.0",
            ],
            "--address is no PCI address, as 0000:00:1f.0",
        ),
        (
            &[
                "--state-dir",
                "/run/kestrike",
                "--volume",
                "vol-",
                "--address",
                "0000:00:1f.0",
            ],
            "--volume is no volume ID, as vol-0123456789abcdef0",
        ),
        (&["/run/kestrike"], "unknown argument /run/kestrike"),
    ] {
        let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let refused = run(&args);
        assert_eq!(status(&refused), Some(2), "{words:?}");
        assert_eq!(refused.stdout, b"", "{words:?}");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("kestrike-inspect: bind-record: {said}; {usage}\n")
        );
    }
    fs::remove_dir(&dir).unwrap();
}

/// `kestrike-inspect clock-probe` over a segment and a marker device that each case writes in a scratch
/// directory before it starts the program. No case is ordered by a clock: the files stand whole before the run,
/// the segment's instants are the first and the last the reader decodes, so every host's monotonic clock lies
/// between them, a run takes one reading, and the bracket limit is wider than any pause of the host. Each run
/// that [`probe`] or [`launched`] starts has the scratch directory as its working directory and is held to
/// writing nothing: the directory's listing and each entry's bytes, mode and modification time are equal
/// before and after it.
///
/// The reader trusts a snapshot only where the writer's update falls between the reader's construction and its
/// reading, which no file written before the program's start can show. So no case here reads `trusted` or
/// `UnorderedWriter`: the library's cases over the reader and the cases of the program's unit target hold those
/// results, one of them over a segment it writes behind the reader's construction in its own thread.
mod clock_probe {
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    use super::{SCAN_USAGE, inspect, scratch, status};

    const MARKER: u64 = 0xD15C;

    /// The five words that have no default: one reading, no wait, and a bracket limit of an hour.
    const SETTINGS: [&str; 10] = [
        "--scale",
        "utc-smeared",
        "--read-attempts",
        "3",
        "--bracket-limit-ns",
        "3600000000000",
        "--max-uncertainty-ns",
        "10000000",
        "--wait-ms",
        "0",
    ];

    /// The 80 bytes of a protocol v2 segment as the daemon leaves them behind an update: generation 4, `as_of`
    /// at the monotonic clock's origin, void at the last second the reader decodes, a bound of 500 µs, the
    /// marker `MARKER`, a drift rate of 50,000 ppb, the status synchronized and disruption support on. Every
    /// reader reads the snapshot as written before its construction and not yet void, whatever the host's
    /// uptime.
    fn segment() -> Vec<u8> {
        let mut bytes = vec![0; 80];
        bytes[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
        bytes[8..12].copy_from_slice(&80u32.to_le_bytes());
        bytes[12..14].copy_from_slice(&2u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&4u16.to_le_bytes());
        for (at, seconds) in [(16, 0i64), (32, 18_446_744_073)] {
            bytes[at..at + 8].copy_from_slice(&seconds.to_le_bytes());
        }
        bytes[48..56].copy_from_slice(&500_000i64.to_le_bytes());
        bytes[56..64].copy_from_slice(&MARKER.to_le_bytes());
        bytes[64..68].copy_from_slice(&50_000u32.to_le_bytes());
        bytes[68..72].copy_from_slice(&1i32.to_le_bytes());
        bytes[72] = 1;
        bytes
    }

    /// The 24 bytes of a marker device that holds `marker`.
    fn device(marker: u64) -> Vec<u8> {
        let mut bytes = vec![0; 24];
        bytes[..4].copy_from_slice(&0x4B4C_4356u32.to_le_bytes());
        bytes[16..].copy_from_slice(&marker.to_le_bytes());
        bytes
    }

    /// A scratch directory with the two paths a case gives the word.
    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            Self(scratch(&format!("clock-probe-{name}")))
        }

        fn segment(&self) -> PathBuf {
            self.0.join("shm0")
        }

        fn marker(&self) -> PathBuf {
            self.0.join("vmclock0")
        }
    }

    impl Drop for Fixture {
        /// A case that failed while its directory took no entry leaves it so; removing the entries needs the
        /// owner's write access to the directory.
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What a run may not change: the directory's own modification time, and each entry's name, bytes, mode
    /// and modification time, in name order.
    pub(super) type Listing = (i64, i64, Vec<(OsString, Vec<u8>, u32, i64, i64)>);

    pub(super) fn listing(dir: &Path) -> Listing {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let meta = fs::symlink_metadata(&path).unwrap();
                (
                    path.file_name().unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                    meta.mode(),
                    meta.mtime(),
                    meta.mtime_nsec(),
                )
            })
            .collect();
        entries.sort();
        let meta = fs::metadata(dir).unwrap();
        (meta.mtime(), meta.mtime_nsec(), entries)
    }

    /// Starts the program in the fixture's directory, as `configure` completes its command, and holds the run
    /// to leaving the directory as it stood: a file the run made under a relative name stands in the listing.
    fn launched(fixture: &Fixture, configure: impl FnOnce(&mut Command)) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command.env_clear().current_dir(&fixture.0);
        configure(&mut command);
        let before = listing(&fixture.0);
        let output = command.output().unwrap();
        assert_eq!(
            listing(&fixture.0),
            before,
            "the run changed the directory: {command:?}"
        );
        output
    }

    /// Runs `clock-probe` on the fixture's two paths with `words` behind them, and holds the run to leaving the
    /// directory as it stood.
    fn probe(fixture: &Fixture, words: &[&OsStr]) -> Output {
        let (segment, marker) = (fixture.segment(), fixture.marker());
        let mut args: Vec<&OsStr> = vec![
            "clock-probe".as_ref(),
            "--segment".as_ref(),
            segment.as_os_str(),
            "--marker".as_ref(),
            marker.as_os_str(),
        ];
        args.extend(words);
        launched(fixture, |command| {
            command.args(&args);
        })
    }

    fn settings() -> Vec<&'static OsStr> {
        SETTINGS.iter().map(OsStr::new).collect()
    }

    /// [`SETTINGS`] with `more` behind them.
    fn settings_with(more: &[&'static str]) -> Vec<&'static OsStr> {
        SETTINGS
            .iter()
            .chain(more)
            .map(|word| OsStr::new(*word))
            .collect()
    }

    /// [`SETTINGS`] with `value` in the place of the value of the word `name`.
    fn settings_but(name: &str, value: &'static str) -> Vec<&'static OsStr> {
        let mut words = settings();
        let at = words.iter().position(|word| *word == name).unwrap();
        words[at + 1] = OsStr::new(value);
        words
    }

    /// The report of a run with [`SETTINGS`] that ended at `status`: its first line is the one the fixture's
    /// paths and the settings give, and the three lines behind it are returned, the third without the
    /// milliseconds it waited, which are digits.
    fn reads(fixture: &Fixture, output: &Output, ended: i32) -> [String; 3] {
        reads_waiting(fixture, output, ended, "0")
    }

    /// [`reads`] for a run whose `--wait-ms` was `wait_ms` in the place of the settings' zero.
    fn reads_waiting(fixture: &Fixture, output: &Output, ended: i32, wait_ms: &str) -> [String; 3] {
        let paths = (fixture.segment(), fixture.marker());
        let mode = format!("wait-ms={wait_ms}");
        reads_at((&paths.0, &paths.1), output, ended, &mode)
    }

    /// [`reads_waiting`] for a run that was given the segment and the marker device at `paths` and whose first
    /// line names its mode as `mode`: `wait-ms=<n>`, or `no-wait-bound`. The first line's word `inputs` is held
    /// to the inputs the case itself can open for reading behind the run.
    fn reads_at(paths: (&Path, &Path), output: &Output, ended: i32, mode: &str) -> [String; 3] {
        let stdout = String::from_utf8(output.stdout.clone()).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(status(output), Some(ended), "{stdout}{stderr}");
        assert_eq!(stderr, "", "a run that reports writes no diagnostic");
        let lines: Vec<&str> = stdout.lines().collect();
        let [first, read_1, read_2, read_3] = lines[..] else {
            panic!("the report holds four lines: {stdout}");
        };
        let opens = |path: &Path| fs::File::open(path).is_ok();
        let opened = match (opens(paths.0), opens(paths.1)) {
            (true, true) => "both-opened",
            (false, true) => "segment-unopened",
            (true, false) => "marker-unopened",
            (false, false) => "both-unopened",
        };
        let (first, inputs) = first.rsplit_once(" inputs=").expect("the inputs' word");
        assert_eq!(inputs, opened, "{stdout}");
        // The word ahead of it names the run's time namespace; one case holds its value.
        let (first, time_ns) = first
            .rsplit_once(" time-ns=")
            .expect("the time namespace's word");
        assert!(!time_ns.is_empty() && !time_ns.contains(' '), "{stdout}");
        assert_eq!(
            first,
            format!(
                "clock-probe segment={:?} marker={:?} scale=utc-smeared read-attempts=3 bracket-limit-ns=3600000000000 max-uncertainty-ns=10000000 {mode} arch={}",
                paths.0,
                paths.1,
                std::env::consts::ARCH,
            )
        );
        let (read_3, waited) = read_3.rsplit_once(" waited-ms=").expect("the time waited");
        let (waited, writer) = match waited.split_once(" writer=") {
            Some((waited, writer)) => (waited, Some(writer)),
            None => (waited, None),
        };
        assert_eq!(writer.is_some(), cfg!(target_arch = "aarch64"), "{stdout}");
        assert!(
            writer.is_none_or(|word| !word.is_empty() && !word.contains(' ')),
            "{stdout}"
        );
        assert!(
            !waited.is_empty() && waited.bytes().all(|byte| byte.is_ascii_digit()),
            "{stdout}"
        );
        [read_1.to_owned(), read_2.to_owned(), read_3.to_owned()]
    }

    /// The third line of an untrusted reading taken once, without the time waited.
    fn untrusted(cause: &str) -> String {
        format!(
            "read=3 trust=untrusted cause={cause} earliest=0 latest=0 width=unjudged readings=1"
        )
    }

    #[test]
    fn a_segment_no_wait_changes_ends_a_wait_at_its_first_reading_and_reads_unblocked() {
        let fixture = Fixture::new("settled");
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let waiting = settings_but("--wait-ms", "60000");
        let mut unbounded = settings();
        let at = unbounded
            .iter()
            .position(|word| *word == "--wait-ms")
            .unwrap();
        unbounded.splice(at..at + 2, [OsStr::new("--no-wait-bound")]);
        for (at, byte, read_1, read_2, cause) in [
            (72, 0, "readable", "equal", "DisruptionSupportOff"),
            (12, 3, "unreadable", "unjudged", "Unsupported"),
        ] {
            let mut changed = segment();
            changed[at] = byte;
            fs::write(fixture.segment(), changed).unwrap();
            let expected = [
                format!("read=1 {read_1}"),
                format!("read=2 {read_2}"),
                untrusted(cause),
            ];
            let output = probe(&fixture, &waiting);
            assert_eq!(reads_waiting(&fixture, &output, 1, "60000"), expected);
            let paths = (fixture.segment(), fixture.marker());
            let output = probe(&fixture, &unbounded);
            assert_eq!(
                reads_at((&paths.0, &paths.1), &output, 1, "no-wait-bound"),
                expected
            );
        }
    }

    /// With neither file the reader's two inputs are absent for its life: read 1 and read 2 read unreadable, read
    /// 3 reads `Missing`, and the run ends 1. With the marker device alone, its marker has no snapshot to be
    /// compared with and reads unjudged.
    #[test]
    fn absent_files_end_1_with_read_1_unreadable_and_the_cause_missing() {
        let fixture = Fixture::new("absent");
        let output = probe(&fixture, &settings());
        assert_eq!(
            reads(&fixture, &output, 1),
            [
                "read=1 unreadable".to_owned(),
                "read=2 unreadable".to_owned(),
                untrusted("Missing"),
            ]
        );
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let output = probe(&fixture, &settings());
        assert_eq!(
            reads(&fixture, &output, 1),
            [
                "read=1 unreadable".to_owned(),
                "read=2 unjudged".to_owned(),
                untrusted("Missing"),
            ]
        );
    }

    /// A whole segment with an equal marker, written before the program starts, passes reads 1 and 2 and every
    /// check of read 3 that stands ahead of the reader's floor. The snapshot was written before the reader's
    /// construction, so the one reading reads `NoWriterUpdate` and the run ends 1, on either architecture.
    /// The two paths are taken as the OS names them: the same two files under names whose bytes are not UTF-8
    /// read the same, and the first line names each path with those bytes escaped.
    #[test]
    fn a_whole_segment_with_an_equal_marker_written_before_the_start_ends_1_at_the_reader_s_floor()
    {
        let fixture = Fixture::new("whole");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let output = probe(&fixture, &settings());
        let floor = [
            "read=1 readable".to_owned(),
            "read=2 equal".to_owned(),
            untrusted("NoWriterUpdate"),
        ];
        assert_eq!(reads(&fixture, &output, 1), floor);
        let named = |name: &[u8]| fixture.0.join(OsStr::from_bytes(name));
        let (segment_path, marker_path) = (named(b"shm\xff0"), named(b"vmclock\xfe0"));
        fs::rename(fixture.segment(), &segment_path).unwrap();
        fs::rename(fixture.marker(), &marker_path).unwrap();
        let output = launched(&fixture, |command| {
            command
                .arg("clock-probe")
                .arg("--segment")
                .arg(&segment_path)
                .arg("--marker")
                .arg(&marker_path)
                .args(SETTINGS);
        });
        assert_eq!(
            reads_at((&segment_path, &marker_path), &output, 1, "wait-ms=0"),
            floor
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("/shm\\xFF0\" marker=") && stdout.contains("/vmclock\\xFE0\" scale="),
            "the first line names each path's bytes exactly: {stdout}"
        );
    }

    /// A marker device that holds another marker than the snapshot's prints read 2 `mismatch` and read 3
    /// `MarkerMismatch`; a segment with no marker device prints read 2 `unreadable` and read 3
    /// `MarkerUnavailable`. Both end 1.
    #[test]
    fn a_marker_that_differs_prints_read_2_mismatch() {
        let fixture = Fixture::new("marker");
        fs::write(fixture.segment(), segment()).unwrap();
        let output = probe(&fixture, &settings());
        assert_eq!(
            reads(&fixture, &output, 1),
            [
                "read=1 readable".to_owned(),
                "read=2 unreadable".to_owned(),
                untrusted("MarkerUnavailable"),
            ]
        );
        fs::write(fixture.marker(), device(MARKER + 1)).unwrap();
        let output = probe(&fixture, &settings());
        assert_eq!(
            reads(&fixture, &output, 1),
            [
                "read=1 readable".to_owned(),
                "read=2 mismatch".to_owned(),
                untrusted("MarkerMismatch"),
            ]
        );
    }

    /// One changed byte of the segment's body ends 1 with the reader's cause for the changed field: the status,
    /// the support flag, a support flag outside its domain, which the reader refuses whole and so leaves no
    /// snapshot, and the marker. The unchanged segment reads another cause, so each cause is the changed byte's.
    #[test]
    fn one_changed_byte_of_the_segment_s_body_ends_1_with_the_reader_s_cause() {
        let fixture = Fixture::new("changed-byte");
        let whole = segment();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        for (at, byte, read_1, read_2, cause) in [
            (68, 3, "readable", "equal", "Disrupted"),
            (72, 0, "readable", "equal", "DisruptionSupportOff"),
            (72, 2, "unreadable", "unjudged", "Malformed"),
            (56, 0x5D, "readable", "mismatch", "MarkerMismatch"),
        ] {
            let mut changed = whole.clone();
            assert_ne!(changed[at], byte, "premise: offset {at} changes");
            changed[at] = byte;
            fs::write(fixture.segment(), changed).unwrap();
            let output = probe(&fixture, &settings());
            assert_eq!(
                reads(&fixture, &output, 1),
                [
                    format!("read=1 {read_1}"),
                    format!("read=2 {read_2}"),
                    untrusted(cause),
                ],
                "offset {at}"
            );
        }
        fs::write(fixture.segment(), whole).unwrap();
        let output = probe(&fixture, &settings());
        assert_eq!(reads(&fixture, &output, 1)[2], untrusted("NoWriterUpdate"));
    }

    /// A refused command line ends 2 with one sentence and the word's usage on standard error and nothing on
    /// standard output: each word that has no default left out, the bound among them, which either of two words
    /// gives, `--no-wait-bound` beside `--wait-ms`, an unknown argument, a word with no value, each
    /// of the seven words that take a value given twice, a count that is no decimal, is empty or lies one past the range of its
    /// word, another scale, a width of zero and a word that is not UTF-8. The usage is the whole of the line
    /// behind the sentence and names the eight words as the command line takes them.
    #[test]
    fn a_missing_word_ends_2_with_the_word_s_usage_and_no_report() {
        let fixture = Fixture::new("words");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let refused = |words: &[&OsStr], sentence: &str| {
            let output = probe(&fixture, words);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(status(&output), Some(2), "{words:?}: {stderr}");
            assert!(
                stderr.starts_with(&format!("kestrike-inspect: clock-probe: {sentence}")),
                "{words:?}: {stderr}"
            );
            assert_eq!(
                output.stdout, b"",
                "{words:?}: a refused run reports nothing"
            );
        };
        let usage = "; give clock-probe [--segment <path>] [--marker <path>] --scale <utc-smeared|utc-stepped> --read-attempts <n> --bracket-limit-ns <n> --max-uncertainty-ns <n> <--wait-ms <n>|--no-wait-bound>\n";
        for word in 0..SETTINGS.len() / 2 {
            let mut words = settings();
            let name = words.remove(2 * word);
            words.remove(2 * word);
            // A run is given its bound or the word that it has none: either word serves in the last one's place.
            let needed = match name.to_str() {
                Some("--wait-ms") => "--wait-ms or --no-wait-bound",
                Some(name) => name,
                None => unreachable!("the settings are UTF-8"),
            };
            let sentence = format!("{needed} is required{usage}");
            refused(&words, &sentence);
        }
        for (more, sentence) in [
            (&["--bogus", "1"][..], "unknown argument --bogus"),
            (&["--segment"][..], "--segment needs a value"),
            (
                &["--no-wait-bound"][..],
                "--wait-ms and --no-wait-bound are given together",
            ),
        ] {
            refused(&settings_with(more), &format!("{sentence}{usage}"));
        }
        let paths = [("--segment", "shm0"), ("--marker", "vmclock0")];
        let settings_in_pairs = SETTINGS.chunks(2).map(|pair| (pair[0], pair[1]));
        for (name, value) in settings_in_pairs.chain(paths) {
            refused(
                &settings_with(&[name, value]),
                &format!("{name} is given twice{usage}"),
            );
        }
        for (name, value, sentence) in [
            (
                "--read-attempts",
                "three",
                "--read-attempts needs a decimal count",
            ),
            ("--wait-ms", "-1", "--wait-ms needs a decimal count"),
            ("--wait-ms", "", "--wait-ms needs a decimal count"),
            (
                "--read-attempts",
                "4294967296",
                "--read-attempts needs a decimal count",
            ),
            (
                "--wait-ms",
                "18446744073709551616",
                "--wait-ms needs a decimal count",
            ),
            ("--scale", "tai", "--scale needs utc-smeared or utc-stepped"),
            (
                "--max-uncertainty-ns",
                "0",
                "--max-uncertainty-ns needs a width above zero",
            ),
        ] {
            refused(&settings_but(name, value), &format!("{sentence}{usage}"));
        }
        let mut words = settings();
        words.push(OsStr::from_bytes(b"\xff"));
        refused(&words, "unknown argument ");
    }

    /// A reader that refuses its construction, for no read attempt or no bracket limit, ends 2 with the reader's
    /// error under its variant name and no report.
    #[test]
    fn a_reader_that_refuses_its_construction_ends_2() {
        let fixture = Fixture::new("refused-reader");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        for (name, error) in [
            ("--read-attempts", "ZeroReadAttempts"),
            ("--bracket-limit-ns", "ZeroBracketLimit"),
        ] {
            let output = probe(&fixture, &settings_but(name, "0"));
            assert_eq!(status(&output), Some(2), "{name}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!(
                    "kestrike-inspect: clock-probe: the reader refuses its construction: {error}\n"
                )
            );
            assert_eq!(output.stdout, b"", "{name}");
        }
    }

    /// If either input fails to open at reader construction, the run takes one reading and returns immediately,
    /// regardless of `--wait-ms`.
    #[test]
    fn a_run_whose_wait_does_not_apply_takes_one_reading_however_long_the_wait() {
        let fixture = Fixture::new("no-wait");
        let words = settings_but("--wait-ms", "60000");
        let third = |output: &Output| reads_waiting(&fixture, output, 1, "60000")[2].clone();
        assert_eq!(third(&probe(&fixture, &words)), untrusted("Missing"));
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        assert_eq!(third(&probe(&fixture, &words)), untrusted("Missing"));
    }

    /// A report that cannot be written ends 2 and says so on standard error, so the run does not end 1 as an
    /// untrusted reading does: on a full device, and on a standard output opened for reading alone, whose
    /// failed write the process's own handle would report as done. A diagnostic that cannot be written
    /// changes no exit status: a refused command line ends 2 with standard error on a full device as well.
    /// Each run stands over a whole segment and its marker and leaves the directory as it stood.
    #[test]
    fn a_report_that_cannot_be_written_ends_2() {
        let fixture = Fixture::new("full");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let full = || {
            fs::OpenOptions::new()
                .write(true)
                .open("/dev/full")
                .unwrap()
        };
        for unwritable in [full(), fs::File::open(fixture.segment()).unwrap()] {
            let output = launched(&fixture, |command| {
                command
                    .arg("clock-probe")
                    .arg("--segment")
                    .arg(fixture.segment())
                    .arg("--marker")
                    .arg(fixture.marker())
                    .args(SETTINGS)
                    .stdout(unwritable);
            });
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(status(&output), Some(2), "{stderr}");
            assert!(
                stderr.starts_with("kestrike-inspect: clock-probe: writing the report: "),
                "{stderr}"
            );
        }
        let refused = launched(&fixture, |command| {
            command.arg("clock-probe").stderr(full());
        });
        assert_eq!(status(&refused), Some(2));
        assert_eq!(refused.stdout, b"");
    }

    /// A report directed to a regular file at the process's file size limit ends 2, as every report that
    /// cannot be written does, and not by the limit's signal: the word takes that signal as the write's error.
    /// So does a refused command line whose diagnostic goes to a regular file at the limit. A shell sets the
    /// limit to zero and becomes the program. The premise shows that under the same limit a write ends a
    /// process that keeps the signal's default disposition, as the shell itself does.
    #[test]
    fn a_report_at_the_file_size_limit_ends_2_and_not_by_the_limit_s_signal() {
        let fixture = Fixture::new("limit");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let report = fixture.0.join("report");
        let limited = |script: &str, words: &[&OsStr], out: fs::File| {
            Command::new("/bin/sh")
                .env_clear()
                .current_dir(&fixture.0)
                .args(["-c", script, "sh"])
                .args(words)
                .stdout(out)
                .output()
                .unwrap()
        };
        let created = fs::File::create(&report).unwrap();
        let premise = limited("ulimit -f 0; echo report", &[], created);
        assert_eq!(
            premise.status.signal(),
            Some(libc::SIGXFSZ),
            "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
        );
        let (segment, marker) = (fixture.segment(), fixture.marker());
        let mut words: Vec<&OsStr> = vec![
            OsStr::new(env!("CARGO_BIN_EXE_kestrike-inspect")),
            "clock-probe".as_ref(),
            "--segment".as_ref(),
            segment.as_os_str(),
            "--marker".as_ref(),
            marker.as_os_str(),
        ];
        words.extend(settings());
        let opened = fs::OpenOptions::new().write(true).open(&report).unwrap();
        let before = listing(&fixture.0);
        let output = limited("ulimit -f 0; exec \"$@\"", &words, opened);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(status(&output), Some(2), "{output:?}");
        assert!(
            stderr.starts_with("kestrike-inspect: clock-probe: writing the report: "),
            "{stderr}"
        );
        assert_eq!(listing(&fixture.0), before, "the run wrote nothing");
        assert_eq!(fs::read(&report).unwrap(), b"");
        let unused = fs::File::open(&report).unwrap();
        let refused = limited("ulimit -f 0; exec \"$@\" 2>>report", &words[..2], unused);
        assert_eq!(status(&refused), Some(2), "{refused:?}");
        assert_eq!(listing(&fixture.0), before, "the refused run wrote nothing");
    }

    /// Read access to the two files is all a run needs: over a segment and a marker device that their owner
    /// can only read, in a directory that takes no new entry, the run reads both and reports as it does over
    /// writable ones. The premise shows that the user of the case cannot open the marker device for writing,
    /// which a user that passes every permission check can; the case holds nothing for such a user, and it
    /// fails for one where `KESTRIKE_REQUIRE_BODY` is set, as a case whose body cannot run does.
    #[test]
    fn a_run_needs_read_access_to_its_two_files_alone() {
        let fixture = Fixture::new("read-only");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let mode = |path: &Path, mode: u32| {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(&fixture.segment(), 0o400);
        mode(&fixture.marker(), 0o400);
        mode(&fixture.0, 0o500);
        let writable = fs::OpenOptions::new()
            .write(true)
            .open(fixture.marker())
            .is_ok();
        let reads = (!writable).then(|| reads(&fixture, &probe(&fixture, &settings()), 1));
        mode(&fixture.0, 0o700);
        match reads {
            Some(reads) => assert_eq!(
                reads,
                [
                    "read=1 readable".to_owned(),
                    "read=2 equal".to_owned(),
                    untrusted("NoWriterUpdate"),
                ]
            ),
            None => {
                let reason = "the case's user opens a read-only file for writing";
                assert!(
                    std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                    "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
                );
                eprintln!("not run: {reason}");
            }
        }
    }

    /// The first line's word `time-ns` is the link `ns/time` of the probe's own process, the one that reads the
    /// clocks, as `readlink` gives it under that process's directory. The case holds the child at its first
    /// write: its standard output is a pipe the case filled, so the child lives while the case reads its link
    /// and ends once the case has read the pipe empty. On a kernel that keeps no time namespace the word is
    /// `absent`. A child that has not ended ten seconds behind that is killed, and the case fails.
    #[test]
    fn the_probe_prints_the_time_namespace_link_its_own_process_holds() {
        use std::io::{ErrorKind, Read, Write};
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::time::{Duration, Instant};

        let fixture = Fixture::new("time-ns");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let mut ends = [0; 2];
        // SAFETY: `ends` holds the two descriptors the call writes.
        let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
        assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
        // SAFETY: the two descriptors are open and nothing else owns them.
        let (mut reader, mut writer) = unsafe {
            (
                fs::File::from_raw_fd(ends[0]),
                fs::File::from_raw_fd(ends[1]),
            )
        };
        let mut filled = 0;
        loop {
            match writer.write(&[0; 4096]) {
                Ok(written) => filled += written,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                Err(error) => panic!("filling the pipe: {error}"),
            }
        }
        for end in [&reader, &writer] {
            // SAFETY: `end` is an open descriptor, and the call sets its status flags alone.
            assert_eq!(unsafe { libc::fcntl(end.as_raw_fd(), libc::F_SETFL, 0) }, 0);
        }
        let mut child = {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&fixture.0)
                .arg("clock-probe")
                .arg("--segment")
                .arg(fixture.segment())
                .arg("--marker")
                .arg(fixture.marker())
                .args(SETTINGS)
                .stdout(writer);
            command.spawn().unwrap()
        };
        let link = fs::read_link(format!("/proc/{}/ns/time", child.id()));
        let mut filler = vec![0; filled];
        reader.read_exact(&mut filler).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the probe did not end behind its report");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut report = String::new();
        reader.read_to_string(&mut report).unwrap();
        let expected = match link {
            Ok(text) => format!("{:?}", text.as_os_str()),
            Err(error) if error.kind() == ErrorKind::NotFound => "absent".to_owned(),
            Err(error) => panic!("premise: the child's link is read: {error}"),
        };
        let first = report.lines().next().expect("the first line");
        assert!(
            first.ends_with(&format!(
                " arch={} time-ns={expected} inputs=both-opened",
                std::env::consts::ARCH
            )),
            "{report}"
        );
        assert_eq!(report.lines().count(), 4, "{report}");
    }

    /// The run for a change that supplied no bound is given `--no-wait-bound` in the place of `--wait-ms`, and its
    /// first line names that mode. It takes one reading and prints reads 1 and 2 as that reading observed them.
    /// Over a whole segment and its marker, written before the start, both inputs open: on x86-64, where a wait
    /// applies, the third line opens with the word `blocked` ahead of the sample's members, and on AArch64 it is
    /// the reading with its cause. With neither file no wait applies on either target, and the third line is the
    /// reading with its cause, `Missing`. Each run ends 1. The same whole segment under `--wait-ms 0`, the numeric
    /// one-shot, prints no such word on either target.
    #[test]
    fn a_run_with_no_wait_bound_names_its_mode_and_reads_read_3_blocked_where_a_wait_applies() {
        let fixture = Fixture::new("no-bound");
        let words = {
            let mut words = settings();
            let at = words.iter().position(|word| *word == "--wait-ms").unwrap();
            words.splice(at..at + 2, [OsStr::new("--no-wait-bound")]);
            words
        };
        let no_bound = |output: &Output| {
            let paths = (fixture.segment(), fixture.marker());
            reads_at((&paths.0, &paths.1), output, 1, "no-wait-bound")
        };
        assert_eq!(
            no_bound(&probe(&fixture, &words)),
            [
                "read=1 unreadable".to_owned(),
                "read=2 unreadable".to_owned(),
                untrusted("Missing"),
            ]
        );
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let floor = untrusted("NoWriterUpdate");
        let waits = cfg!(target_arch = "x86_64")
            || !kestrike::storage::portable::AUDITED_WRITERS.is_empty();
        let third = if waits {
            floor.replacen("read=3 ", "read=3 blocked ", 1)
        } else {
            floor.clone()
        };
        assert_eq!(
            no_bound(&probe(&fixture, &words)),
            [
                "read=1 readable".to_owned(),
                "read=2 equal".to_owned(),
                third,
            ]
        );
        let numeric = probe(&fixture, &settings());
        assert_eq!(reads(&fixture, &numeric, 1)[2], floor);
    }

    /// Makes a FIFO at `path`, which no process opens for writing.
    pub(super) fn fifo(path: &Path) {
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `c_path` is a NUL-terminated string that outlives the call.
        let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
    }

    /// The probe's command on the fixture's two paths with [`SETTINGS`], in the fixture's directory.
    fn on_the_fixture(fixture: &Fixture) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command
            .env_clear()
            .current_dir(&fixture.0)
            .arg("clock-probe")
            .arg("--segment")
            .arg(fixture.segment())
            .arg("--marker")
            .arg(fixture.marker())
            .args(SETTINGS);
        command
    }

    /// Starts `command` and waits for its end under a limit of ten seconds: a child that still runs then is
    /// killed and the case fails, so an open that waits for a pipe's writer fails its case and does not hold the
    /// suite. The run is not held to the directory's listing, which reads each entry's bytes and would wait at a
    /// pipe itself. The error is that of a child that did not start.
    pub(super) fn ended(mut command: Command) -> std::io::Result<Output> {
        use std::process::Stdio;
        use std::time::{Duration, Instant};

        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the run waited at a pipe: {command:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.wait_with_output()
    }

    /// The refusal of a pipe at `path`, the input the word names as `named`: status 2, one sentence on standard
    /// error that names the input, and nothing on standard output.
    fn refused_as_a_pipe(output: &Output, named: &str, path: &Path) {
        assert_eq!(status(output), Some(2), "{output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!(
                "kestrike-inspect: clock-probe: the {named} {path:?} opens as a pipe, which the probe does not read\n"
            )
        );
        assert_eq!(output.stdout, b"", "a refused run reports nothing");
    }

    /// A pipe at an input's path is refused at once, by status 2 and a sentence that names the input, ahead of
    /// the first line: at the segment's path beside a marker device that stands, at both paths, where the
    /// segment's is the one named, and at the marker device's path beside a whole segment. No pipe has a writer,
    /// so an open that waited for one would hold the child to the time limit. A marker device that is a device
    /// is no pipe and is read as before: over `/dev/null`, which opens and gives no marker, the run reports
    /// read 2 unreadable beside a readable segment.
    #[test]
    fn a_pipe_at_the_segment_s_path_or_the_marker_s_is_refused_at_once() {
        let fixture = Fixture::new("pipe");
        let (segment_path, marker_path) = (fixture.segment(), fixture.marker());
        let run = || ended(on_the_fixture(&fixture)).unwrap();
        fifo(&segment_path);
        fs::write(&marker_path, device(MARKER)).unwrap();
        refused_as_a_pipe(&run(), "segment", &segment_path);
        fs::remove_file(&marker_path).unwrap();
        fifo(&marker_path);
        refused_as_a_pipe(&run(), "segment", &segment_path);
        fs::remove_file(&segment_path).unwrap();
        fs::write(&segment_path, segment()).unwrap();
        refused_as_a_pipe(&run(), "marker device", &marker_path);
        let null = Path::new("/dev/null");
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command
            .env_clear()
            .current_dir(&fixture.0)
            .arg("clock-probe")
            .arg("--segment")
            .arg(&segment_path)
            .arg("--marker")
            .arg(null)
            .args(SETTINGS);
        assert_eq!(
            reads_at(
                (&segment_path, null),
                &ended(command).unwrap(),
                1,
                "wait-ms=0"
            ),
            [
                "read=1 readable".to_owned(),
                "read=2 unreadable".to_owned(),
                untrusted("MarkerUnavailable"),
            ]
        );
    }

    /// Installs, for the calling process and the program it becomes, a seccomp filter that fails each `openat`
    /// whose flags hold `O_NOATIME` with EPERM, as the kernel fails that open for a caller that neither owns the
    /// file nor holds `CAP_FOWNER`, and admits every other call. It then holds the premise that an open of
    /// `owned`, a file of the caller's own, with `O_NOATIME` fails so. The function allocates nothing and calls
    /// `prctl`, `open` and `close` alone, so a child may call it between `fork` and `exec`.
    fn without_noatime(owned: &std::ffi::CStr) -> std::io::Result<()> {
        let insn = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
            code: code as u16,
            jt,
            jf,
            k,
        };
        // The filter's data holds the call's number at offset 0 and its arguments from offset 16, eight bytes
        // each: the flags of `openat` are its third argument, whose low word stands at offset 32.
        let mut filter = [
            insn(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
            insn(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                0,
                3,
                libc::SYS_openat as u32,
            ),
            insn(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 32),
            insn(
                libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K,
                0,
                1,
                libc::O_NOATIME as u32,
            ),
            insn(
                libc::BPF_RET | libc::BPF_K,
                0,
                0,
                libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
            ),
            insn(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
        ];
        let program = libc::sock_fprog {
            len: filter.len() as u16,
            filter: filter.as_mut_ptr(),
        };
        let unheld = || std::io::Error::from_raw_os_error(libc::ENOTSUP);
        // SAFETY: `program` points at `filter`, which outlives both calls of `prctl`; `owned` is a NUL-terminated
        // string; and a descriptor the open returns is closed at once and owned by nothing else.
        unsafe {
            let filtered = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
                && libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                ) == 0;
            if !filtered {
                return Err(std::io::Error::last_os_error());
            }
            let fd = libc::open(
                owned.as_ptr(),
                libc::O_RDONLY | libc::O_NOATIME | libc::O_CLOEXEC,
            );
            if fd >= 0 {
                libc::close(fd);
                return Err(unheld());
            }
        }
        match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::EPERM) => Ok(()),
            _ => Err(unheld()),
        }
    }

    /// The segment's second open, the one without `O_NOATIME` that serves a caller that does not own the file,
    /// is held to the same refusal. The child runs under a seccomp filter that fails every open with `O_NOATIME`,
    /// so each segment it opens is opened by the second open: over a whole segment and its marker the run
    /// reports as it does without the filter, and a pipe at the segment's path is refused at once. A second open
    /// that waited for a writer would hold the child at the pipe to the time limit. Where the filter cannot be
    /// installed, or an open of the case's own file with `O_NOATIME` does not fail under it, the case holds
    /// nothing, and it fails where `KESTRIKE_REQUIRE_BODY` is set, as a case whose body cannot run does.
    #[test]
    fn a_pipe_at_the_segment_s_fallback_open_is_refused_at_once() {
        use std::os::unix::process::CommandExt;

        let fixture = Fixture::new("pipe-fallback");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let owned = std::ffi::CString::new(fixture.marker().as_os_str().as_bytes()).unwrap();
        let filtered = || {
            let mut command = on_the_fixture(&fixture);
            let owned = owned.clone();
            // SAFETY: the closure runs in the child between `fork` and `exec`, where `without_noatime`
            // allocates nothing and calls `prctl`, `open` and `close` alone.
            unsafe {
                command.pre_exec(move || without_noatime(&owned));
            }
            ended(command)
        };
        let whole = match filtered() {
            Ok(whole) => whole,
            Err(error) => {
                let reason = format!(
                    "the child's filter is not installed, or does not fail an open with O_NOATIME: {error}"
                );
                assert!(
                    std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                    "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
                );
                eprintln!("not run: {reason}");
                return;
            }
        };
        assert_eq!(
            reads(&fixture, &whole, 1),
            [
                "read=1 readable".to_owned(),
                "read=2 equal".to_owned(),
                untrusted("NoWriterUpdate"),
            ]
        );
        fs::remove_file(fixture.segment()).unwrap();
        fifo(&fixture.segment());
        refused_as_a_pipe(&filtered().unwrap(), "segment", &fixture.segment());
    }

    /// `clock-probe` is a command word as the first argument alone, and by its whole text alone. Behind another
    /// argument it is the image scan's unknown argument and ends 2 with the scan's usage. So is a first argument
    /// that only starts with the word, one that differs from it by a character or by a letter's case, and the
    /// word behind an option's dashes.
    #[test]
    fn clock_probe_behind_another_argument_is_the_image_scan_s_unknown_argument() {
        let unknown = |args: &[&str], named: &str| {
            let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            let output = inspect(&args);
            assert_eq!(status(&output), Some(2), "{args:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!("kestrike-inspect: unknown argument {named}; {SCAN_USAGE}"),
                "{args:?}"
            );
            assert_eq!(output.stdout, b"", "{args:?}");
        };
        unknown(&["--range", "0:0", "clock-probe"], "clock-probe");
        for first in [
            "clock-probes",
            "clock-probe=",
            "clock-prob",
            "clock_probe",
            "Clock-probe",
            "--clock-probe",
        ] {
            unknown(&[first, "--wait-ms", "0"], first);
        }
    }

    /// The directory's listing and each file's bytes are equal before and after a run that reports, a run that
    /// refuses its command line and a run over a changed byte; [`probe`] compares them around every run of
    /// this module. The comparison sees one byte: the same listing differs once the case itself changes one
    /// byte of the segment in place.
    #[test]
    fn no_run_changes_the_directory_s_listing_or_a_file_s_bytes() {
        let fixture = Fixture::new("no-write");
        let whole = segment();
        fs::write(fixture.segment(), &whole).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let before = listing(&fixture.0);
        assert_eq!(status(&probe(&fixture, &settings())), Some(1));
        assert_eq!(status(&probe(&fixture, &[])), Some(2));
        assert_eq!(listing(&fixture.0), before, "two runs left the directory");
        let held: Vec<(&OsStr, &[u8])> = before
            .2
            .iter()
            .map(|(name, bytes, ..)| (name.as_os_str(), bytes.as_slice()))
            .collect();
        assert_eq!(
            held,
            [
                (OsStr::new("shm0"), whole.as_slice()),
                (OsStr::new("vmclock0"), device(MARKER).as_slice()),
            ],
            "premise: the listing holds the two files with their bytes"
        );
        let mut changed = whole;
        changed[68] = 3;
        fs::write(fixture.segment(), changed).unwrap();
        assert_ne!(
            listing(&fixture.0).2[0].1,
            before.2[0].1,
            "premise: the listing's bytes show one changed byte"
        );
        assert_eq!(status(&probe(&fixture, &settings())), Some(1));
    }
}

/// The word `build` of the inspector.
mod build {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use sha2::{Digest, Sha256};

    use super::{
        build_refusal, build_word, inspect, scratch, status, the_limit_s_signal_ends_a_write_to,
    };

    const PROGRAM: &str = env!("CARGO_BIN_EXE_kestrike-inspect");

    /// `kestrike-inspect build` exits 0 with nothing on standard error and prints its build line ahead of the
    /// 21 rows of the set this build declares; the digest of the build line is the SHA-256 of the bytes of the
    /// program's file, computed here. A word that printed another file's digest, or the digest of the
    /// process that started it, fails the comparison.
    #[test]
    fn build_prints_the_sha_256_of_the_program_s_file_and_the_declared_set() {
        let digest = build_word::printed_digest(Path::new(PROGRAM));
        let hashed: String = Sha256::digest(fs::read(PROGRAM).unwrap())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(digest, hashed);
    }

    /// `build` is the word alone: a word behind it other than `--version` and `-V`, which answer the version,
    /// is refused with status 2, one line on standard error and no print, and `build` behind an option of the
    /// image scan is that scan's unknown argument. The refusal ends 2 where its line cannot be written as well,
    /// on a device that takes no byte and at the process's file size limit, where no signal ends the run.
    #[test]
    fn a_word_behind_build_is_refused_with_status_2_and_no_print() {
        build_refusal::ends_2_where_standard_error_takes_no_byte(Path::new(PROGRAM));
        for words in [["build", "build"], ["build", "--image"]] {
            let output = inspect(&words.map(OsStr::new));
            assert_eq!(status(&output), Some(2), "{words:?}");
            assert_eq!(output.stdout, b"", "{words:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                "kestrike-inspect: build takes no argument\n",
                "{words:?}"
            );
        }
        let behind = inspect(&["--range".as_ref(), "0:0".as_ref(), "build".as_ref()]);
        assert_eq!(status(&behind), Some(2));
        assert_eq!(behind.stdout, b"");
        assert!(
            String::from_utf8_lossy(&behind.stderr).contains("unknown argument build"),
            "{behind:?}"
        );
    }

    /// A print that cannot be written ends 1 and not 0: on a device that takes no byte; on a descriptor
    /// opened for reading alone, where the process's own handle reports the write as done; and on a regular
    /// file at the process's file size limit, where the word takes the limit's signal as the write's error. A
    /// shell sets that limit to zero and becomes the program, so a word that kept the signal's default
    /// disposition would end by the signal, with no status, as the premise's shell does.
    #[test]
    fn a_print_that_cannot_be_written_ends_1() {
        let ends_1 = |command: &mut Command, unwritable: fs::File| {
            let output = command
                .env_clear()
                .stdin(Stdio::null())
                .stdout(unwritable)
                .output()
                .unwrap();
            assert_eq!(status(&output), Some(1), "{output:?}");
        };
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        for unwritable in [full, fs::File::open(PROGRAM).unwrap()] {
            ends_1(Command::new(PROGRAM).arg("build"), unwritable);
        }
        let dir = scratch("build-limit");
        let print = dir.join("print");
        the_limit_s_signal_ends_a_write_to(fs::File::create(&print).unwrap());
        let limited = fs::OpenOptions::new().write(true).open(&print).unwrap();
        let shell = ["-c", "ulimit -f 0; exec \"$@\"", "sh", PROGRAM, "build"];
        ends_1(Command::new("/bin/sh").args(shell), limited);
        assert_eq!(fs::read(&print).unwrap(), b"");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A program that cannot read its own file prints `build=unread` ahead of the rows of the set its build
    /// declares and ends 1: a copy of the program that its owner may execute and not read. A child writes
    /// the copy: a descriptor that this process held open for writing could pass to a child of another case,
    /// and the kernel starts no file that is open for writing. Where the case's user opens such a file all
    /// the same, as the superuser does, or the scratch directory starts no program, the case judges nothing,
    /// and it fails where `KESTRIKE_REQUIRE_BODY` is set, as a case whose body cannot run does.
    #[test]
    fn a_program_that_cannot_read_its_file_prints_unread_and_ends_1() {
        let dir = scratch("build-unread");
        let copy = dir.join("kestrike-inspect");
        let copied = Command::new("/bin/cp").arg(PROGRAM).arg(&copy).status();
        assert!(copied.unwrap().success(), "the copy of the program");
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o111)).unwrap();
        let ran = if fs::File::open(&copy).is_ok() {
            Err("the case's user opens a file it may only execute")
        } else {
            match Command::new(&copy).env_clear().arg("build").output() {
                Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                    Err("the scratch directory starts no program")
                }
                ran => Ok(ran.unwrap()),
            }
        };
        fs::remove_dir_all(&dir).unwrap();
        let output = match ran {
            Ok(output) => output,
            Err(reason) => {
                assert!(
                    std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                    "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
                );
                eprintln!("not run: {reason}");
                return;
            }
        };
        assert_eq!(status(&output), Some(1), "{output:?}");
        let unread = format!("build=unread\n{}", build_word::declared_rows());
        assert_eq!(String::from_utf8_lossy(&output.stdout), unread);
    }
}

/// The three words of `kestrike-inspect formats`, over fixture files of prints that each case writes into a
/// directory of its own. Every run is held to leaving that directory as it stood.
mod formats {
    use std::ffi::OsStr;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process::{Command, Output, Stdio};

    use super::clock_probe::{ended, fifo, listing};
    use super::{scratch, status, the_limit_s_signal_ends_a_write_to};

    /// The most bytes of a file the words read, written out: 4,097 prints of 2 KiB each, one for each of the
    /// 4,096 hosts a directory lists and one for a release's target, the most format sets a release lists.
    const BOUND: usize = 4097 * 2048;

    /// The build lines of the fixtures' two builds.
    const BUILD_A: &str = "build=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BUILD_B: &str = "build=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// The 21 rows of a whole set, written out: a fixture, which no case takes from the build under test.
    const ROWS: &str = "\
family=ShardRecord reads=2-4 writes=2-4
family=VolumeRecord reads=2-4 writes=2-4
family=CoveragePage reads=1-1 writes=1-1
family=Census reads=1-1 writes=1-1
family=Receipt reads=1-1 writes=1-1
family=HostRecord reads=2-2 writes=2-2
family=Activation reads=1-1 writes=1-1
family=RecordHeader reads=3-3 writes=3-3
family=RecoveryBlock reads=32772-32773 writes=32772-32772
family=CheckpointUnit reads=0-1 writes=0-0
family=Watermark reads=2-3 writes=2-2
family=Assignment reads=3-3 writes=3-3
family=Frame reads=3-3 writes=3-3
family=ClockContract reads=2-2 writes=2-2
family=Mappings reads=4-4 writes=4-4
family=Link reads=2-2 writes=2-2
family=Report reads=3-3 writes=3-3
family=Request reads=1-1 writes=1-1
family=Heartbeat reads=3-3 writes=3-3
family=Probe reads=1-1 writes=1-1
family=AttachmentEra reads=2-4294967295 writes=2-2
";

    /// The print of `build` with `rows`.
    fn print(build: &str, rows: &str) -> String {
        format!("{build}\n{rows}")
    }

    /// [`ROWS`] with the one row `from` replaced by `to`; an empty `to` takes the row out.
    fn rows_with(from: &str, to: &str) -> String {
        let from = format!("{from}\n");
        assert_eq!(
            ROWS.matches(&from).count(),
            1,
            "premise: {from:?} is one row"
        );
        let to = if to.is_empty() {
            String::new()
        } else {
            format!("{to}\n")
        };
        ROWS.replace(&from, &to)
    }

    /// A scratch directory of one case with the files the case wrote, removed when the guard drops.
    struct Files(PathBuf);

    impl Files {
        fn new(name: &str) -> Self {
            Self(scratch(&format!("formats-{name}")))
        }

        /// Writes `text` as the file `name` and returns the name, which a run takes as a relative path.
        fn write<'a>(&self, name: &'a str, text: &str) -> &'a OsStr {
            fs::write(self.0.join(name), text).unwrap();
            OsStr::new(name)
        }

        /// Runs `kestrike-inspect formats` with `words` in the directory, with an empty environment, and
        /// holds the run to leaving the directory as it stood: every file's bytes, mode and times, and no
        /// new entry.
        fn run(&self, words: &[&OsStr]) -> Output {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&self.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            let before = listing(&self.0);
            let output = command.output().unwrap();
            assert_eq!(
                listing(&self.0),
                before,
                "the run changed the directory: {words:?}"
            );
            output
        }

        /// The run of `words` as its exit status, its standard output and its standard error.
        fn said(&self, words: &[&OsStr]) -> (Option<i32>, String, String) {
            let output = self.run(words);
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            (status(&output), text(&output.stdout), text(&output.stderr))
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            // A case that failed while it held its directory to read access leaves it removable.
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What one run printed: its exit status, its standard output and its standard error.
    type Said = (Option<i32>, String, String);

    /// A run that ended with `status` and printed `report` alone.
    fn reported(status: i32, report: &str) -> Said {
        (Some(status), report.to_owned(), String::new())
    }

    /// A `compare` that ended 1 with the one verdict that [`BUILD_A`] differs in `family`, held by the side
    /// `held`, with `rows` under it, each row behind its side's name and ended by a line feed.
    fn differs(family: &str, held: &str, rows: &str) -> Said {
        let verdict = format!("{BUILD_A} differs family={family} held={held}\n{rows}");
        reported(1, &verdict)
    }

    /// A run the word refused: status 2, nothing on standard output, and the one sentence on standard error.
    fn refused(sentence: &str) -> Said {
        let line = format!("kestrike-inspect: formats: {sentence}\n");
        (Some(2), String::new(), line)
    }

    /// `compare` over a listed file and a printed file with these texts.
    fn compare(files: &Files, listed: &str, printed: &str) -> Said {
        let (listed, printed) = (
            files.write("listed", listed),
            files.write("printed", printed),
        );
        files.said(&["compare".as_ref(), listed, printed])
    }

    const CENSUS: &str = "family=Census reads=1-1 writes=1-1";
    const STATUS: &str = "family=Status reads=1-1 writes=1-1";

    /// `listed` prints each entry of a file of prints as a print, in the file's order, and ends 0: a whole
    /// print, an entry that names a family beyond the 21, an entry that lacks one of them, and an entry of an
    /// unread build whose last line has no line feed. A file that holds no line holds no entry: `listed` prints
    /// nothing for it and ends 0 as well, and a `listed` that took such a file for a failure would end 1.
    #[test]
    fn listed_prints_each_entry_of_a_file_of_prints() {
        let files = Files::new("listed");
        let text = format!(
            "{}{}{}build=unread\n{CENSUS}",
            print(BUILD_A, ROWS),
            print(BUILD_B, &format!("{ROWS}{STATUS}\n")),
            print(BUILD_A, &rows_with(CENSUS, "")),
        );
        let file = files.write("sets", &text);
        assert_eq!(
            files.said(&["listed".as_ref(), file]),
            reported(0, &format!("{text}\n"))
        );
        let empty = files.write("empty", "");
        assert_eq!(files.said(&["listed".as_ref(), empty]), reported(0, ""));
    }

    /// `compare` ends 0 with `equal` where the listed entry of the printed build's digest holds the build's
    /// rows, whatever other entries the listed file holds and in whatever order the entry's rows stand.
    #[test]
    fn compare_ends_0_with_equal_for_a_listed_entry_that_holds_the_build_s_rows() {
        let files = Files::new("equal");
        let other = rows_with(
            "family=Frame reads=3-3 writes=3-3",
            "family=Frame reads=3-4 writes=4-4",
        );
        let listed = format!("{}{}", print(BUILD_B, &other), print(BUILD_A, ROWS));
        let equal = reported(0, &format!("{BUILD_A} equal\n"));
        assert_eq!(compare(&files, &listed, &print(BUILD_A, ROWS)), equal);
        let census_last = format!("{}{CENSUS}\n", rows_with(CENSUS, ""));
        assert_eq!(
            compare(&files, &print(BUILD_A, &census_last), &print(BUILD_A, ROWS)),
            equal
        );
    }

    /// `compare` ends 1 with the first family in which the two sets differ, in the read range or in the write
    /// range, at a range's low bound or at its high one, and prints the row of each side: the first of two
    /// changed families is the one that stands first in the set's order. The comparison holds each of the 21
    /// families: with the one row of a family changed in its write range's high bound alone, which the case
    /// writes with the digit 1 ahead of the fixture's digits, the verdict names that family with both rows,
    /// whichever of the 21 it is. A `compare` that passed over one family, or found a family's row by a part
    /// of its name, would print `equal` for that family's row.
    #[test]
    fn compare_ends_1_with_the_first_family_whose_ranges_differ() {
        let files = Files::new("changed");
        let listed = print(BUILD_A, ROWS);
        let watermark = "family=Watermark reads=2-3 writes=2-2";
        for changed in [
            "family=Watermark reads=2-3 writes=3-3",
            "family=Watermark reads=2-4 writes=2-2",
            "family=Watermark reads=1-3 writes=2-2",
            "family=Watermark reads=2-3 writes=1-2",
        ] {
            let rows = rows_with(watermark, changed)
                .replace("family=Probe reads=1-1", "family=Probe reads=1-2");
            let both = format!("listed {watermark}\nprinted {changed}\n");
            assert_eq!(
                compare(&files, &listed, &print(BUILD_A, &rows)),
                differs("Watermark", "both", &both),
                "{changed}"
            );
        }
        assert_eq!(ROWS.lines().count(), 21, "premise: the fixture's 21 rows");
        for row in ROWS.lines() {
            let (name, _) = row["family=".len()..].split_once(' ').unwrap();
            let (head, high) = row.rsplit_once('-').unwrap();
            let wider = format!("{head}-1{high}");
            assert_eq!(
                compare(&files, &listed, &print(BUILD_A, &rows_with(row, &wider))),
                differs(name, "both", &format!("listed {row}\nprinted {wider}\n")),
                "{row}"
            );
        }
    }

    /// `compare` ends 1 with `absent` where the listed file holds no entry of the printed build's digest,
    /// and for a printed build whose build line states no digest, also where the listed file holds an entry
    /// of an unread build with the same rows. A listed file that holds no line holds no entry of any digest:
    /// it is read, and the build is `absent` there with status 1, where a `compare` that refused such a file
    /// would end 2.
    #[test]
    fn compare_ends_1_with_absent_for_a_digest_the_listed_file_does_not_hold() {
        let files = Files::new("absent");
        let listed = format!("{}{}", print(BUILD_B, ROWS), print("build=unread", ROWS));
        assert_eq!(
            compare(&files, &listed, &print(BUILD_A, ROWS)),
            reported(1, &format!("{BUILD_A} absent\n"))
        );
        assert_eq!(
            compare(&files, &listed, &print("build=unread", ROWS)),
            reported(1, "build=unread absent\n")
        );
        assert_eq!(
            compare(&files, "", &print(BUILD_A, ROWS)),
            reported(1, &format!("{BUILD_A} absent\n"))
        );
    }

    /// `compare` ends 1 over one changed byte of a printed file: a digit of a range reads as that family's
    /// difference, and a digit of the digest as an absent digest. The premise holds each changed file to
    /// one byte's difference from the file that compares equal.
    #[test]
    fn compare_ends_1_over_one_changed_byte_of_the_printed_file() {
        let files = Files::new("byte");
        let whole = print(BUILD_A, ROWS);
        let one_byte = |changed: &str| {
            let differing = whole.bytes().zip(changed.bytes()).filter(|(a, b)| a != b);
            assert_eq!(
                (changed.len(), differing.count()),
                (whole.len(), 1),
                "premise: one changed byte of a printed file"
            );
        };
        let frame = "family=Frame reads=3-3 writes=3-3";
        let wider = "family=Frame reads=3-3 writes=3-4";
        let range = print(BUILD_A, &rows_with(frame, wider));
        one_byte(&range);
        assert_eq!(
            compare(&files, &whole, &range),
            differs(
                "Frame",
                "both",
                &format!("listed {frame}\nprinted {wider}\n")
            )
        );
        let other = format!("{}c", &BUILD_A[..BUILD_A.len() - 1]);
        let digest = print(&other, ROWS);
        one_byte(&digest);
        assert_eq!(
            compare(&files, &whole, &digest),
            reported(1, &format!("{other} absent\n"))
        );
    }

    /// A family beyond the 21 that one side alone names is no refused file: `compare` ends 1 and names that
    /// family and the side that holds it as the first difference, with that side's row. Where both sides name
    /// the family with other ranges, it is held by both and both rows stand under the verdict, for a read
    /// range that differs and for a write range that alone differs. A name in another case is another family:
    /// an entry that names `census` beside `Census` is read, and the side that alone holds `census` is named.
    #[test]
    fn compare_ends_1_with_a_family_beyond_the_set_and_the_side_that_holds_it() {
        let files = Files::new("beyond");
        let whole = print(BUILD_A, ROWS);
        let beyond = print(BUILD_A, &format!("{ROWS}{STATUS}\n"));
        for wider in [
            "family=Status reads=1-2 writes=1-1",
            "family=Status reads=1-1 writes=0-1",
        ] {
            assert_eq!(
                compare(
                    &files,
                    &beyond,
                    &print(BUILD_A, &format!("{ROWS}{wider}\n"))
                ),
                differs(
                    "Status",
                    "both",
                    &format!("listed {STATUS}\nprinted {wider}\n")
                ),
                "{wider}"
            );
        }
        assert_eq!(
            compare(&files, &beyond, &whole),
            differs("Status", "listed", &format!("listed {STATUS}\n"))
        );
        assert_eq!(
            compare(&files, &whole, &beyond),
            differs("Status", "printed", &format!("printed {STATUS}\n"))
        );
        let lower = "family=census reads=1-1 writes=1-1";
        assert_eq!(
            compare(&files, &print(BUILD_A, &format!("{ROWS}{lower}\n")), &whole),
            differs("census", "listed", &format!("listed {lower}\n"))
        );
    }

    /// One of the 21 families that one side lacks is no refused file: `compare` ends 1 and names that family
    /// and the side that holds it as the first difference. A family of the set that one side lacks stands
    /// ahead of a family beyond the set that the same file names.
    #[test]
    fn compare_ends_1_with_a_family_of_the_set_that_one_side_lacks() {
        let files = Files::new("lacking");
        let whole = print(BUILD_A, ROWS);
        let lacking = print(BUILD_A, &format!("{STATUS}\n{}", rows_with(CENSUS, "")));
        assert_eq!(
            compare(&files, &whole, &lacking),
            differs("Census", "listed", &format!("listed {CENSUS}\n"))
        );
        assert_eq!(
            compare(&files, &lacking, &whole),
            differs("Census", "printed", &format!("printed {CENSUS}\n"))
        );
    }

    /// One of the 21 families that neither side holds is a difference as well: `compare` ends 1 and names
    /// that family with the side `neither` and no row under it, for two entries that lack the same family
    /// and for two bare build lines, which hold no row and differ in the set's first family. A `compare` that
    /// took two absent rows for equal rows would end 0 with `equal` over a family it compared no range of.
    /// The family that neither side holds is named in its place of the set's order: ahead of a later family
    /// whose ranges differ, which a `compare` that looked for differing ranges first would name, and behind
    /// an earlier one.
    #[test]
    fn compare_ends_1_with_a_family_of_the_set_that_neither_side_holds() {
        let files = Files::new("neither");
        let lacking = print(BUILD_A, &rows_with(CENSUS, ""));
        assert_eq!(
            compare(&files, &lacking, &lacking),
            differs("Census", "neither", "")
        );
        let bare = format!("{BUILD_A}\n");
        assert_eq!(
            compare(&files, &bare, &bare),
            differs("ShardRecord", "neither", "")
        );
        let watermark = "family=Watermark reads=2-3 writes=2-2";
        let later = lacking.replace(watermark, "family=Watermark reads=2-4 writes=2-2");
        assert_ne!(later, lacking, "premise: the Watermark row is changed");
        assert_eq!(
            compare(&files, &lacking, &later),
            differs("Census", "neither", "")
        );
        let coverage = "family=CoveragePage reads=1-1 writes=1-1";
        let wider = "family=CoveragePage reads=1-2 writes=1-1";
        let earlier = lacking.replace(coverage, wider);
        assert_ne!(earlier, lacking, "premise: the CoveragePage row is changed");
        assert_eq!(
            compare(&files, &lacking, &earlier),
            differs(
                "CoveragePage",
                "both",
                &format!("listed {coverage}\nprinted {wider}\n")
            )
        );
    }

    /// Of the files it reads as text, `compare` ends 2, with no verdict, only for one its reader refuses, the
    /// listed file or the printed one: a line that is no family row, a family named a second time in its
    /// entry, and a range that runs high to low. The sentence names the file and the refused line.
    #[test]
    fn compare_ends_2_for_a_file_its_reader_refuses() {
        let files = Files::new("refused");
        let whole = print(BUILD_A, ROWS);
        let other = print(BUILD_A, &rows_with(CENSUS, "release=1"));
        let twice = print(BUILD_A, &format!("{ROWS}{CENSUS}\n"));
        let downward = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=2-1 writes=1-1"),
        );
        for (file, refusal) in [
            (&other, "Line(5)"),
            (&twice, "Repeated(23)"),
            (&downward, "Range(5)"),
        ] {
            assert_eq!(
                compare(&files, file, &whole),
                refused(&format!("\"listed\": {refusal}")),
                "{refusal}"
            );
            assert_eq!(
                compare(&files, &whole, file),
                refused(&format!("\"printed\": {refusal}")),
                "{refusal}"
            );
        }
    }

    /// `compare` gives each build of the printed file its own verdict, in the file's order, and ends 0 only
    /// where each is `equal`; a printed file that holds no build ends 1 with the one line that says so. A
    /// build is held to every listed entry of its digest: where another entry of that digest holds other
    /// rows, ahead of the equal entry or behind it, the verdict is that entry's first difference.
    #[test]
    fn compare_judges_each_printed_build_against_every_listed_entry_of_its_digest() {
        let files = Files::new("several");
        let listed = format!("{}{}", print(BUILD_A, ROWS), print(BUILD_B, ROWS));
        let both = format!("{}{}", print(BUILD_B, ROWS), print(BUILD_A, ROWS));
        assert_eq!(
            compare(&files, &listed, &both),
            reported(0, &format!("{BUILD_B} equal\n{BUILD_A} equal\n"))
        );
        assert_eq!(
            compare(&files, &print(BUILD_A, ROWS), &both),
            reported(1, &format!("{BUILD_B} absent\n{BUILD_A} equal\n"))
        );
        assert_eq!(
            compare(&files, &listed, ""),
            reported(1, "absent: the printed file states no build\n")
        );
        let lacking = print(BUILD_A, &rows_with(CENSUS, ""));
        for several in [format!("{listed}{lacking}"), format!("{lacking}{listed}")] {
            assert_eq!(
                compare(&files, &several, &print(BUILD_A, ROWS)),
                differs("Census", "printed", &format!("printed {CENSUS}\n")),
                "{several}"
            );
        }
    }

    /// `listed` and `compare` read a valid file of prints above a mebibyte: 1,164 whole prints of 901 bytes
    /// each, 1,048,764 bytes, every one of another digest. `listed` prints the file back and ends 0, and
    /// `compare` ends 0 with `equal` for the file's last build as the one printed build, and with `equal`
    /// for each of the 1,164 builds where the file is the printed one as well. A word that refused a file
    /// above a mebibyte would end 2 with no entry and no verdict.
    #[test]
    fn listed_and_compare_read_a_valid_file_of_prints_above_a_mebibyte() {
        let files = Files::new("mebibyte");
        let build = |number: usize| format!("build={number:064x}");
        let prints: Vec<String> = (1..=1164)
            .map(|number| print(&build(number), ROWS))
            .collect();
        let many = prints.concat();
        assert_eq!(
            (prints[0].len(), many.len()),
            (901, 1_048_764),
            "premise: 1,164 prints of 901 bytes stand above a mebibyte"
        );
        let file = files.write("many", &many);
        assert!(
            files.said(&["listed".as_ref(), file]) == reported(0, &many),
            "listed prints the file back and ends 0"
        );
        assert_eq!(
            compare(&files, &many, &prints[1163]),
            reported(0, &format!("{} equal\n", build(1164)))
        );
        let equal: String = (1..=1164)
            .map(|number| format!("{} equal\n", build(number)))
            .collect();
        assert!(
            compare(&files, &many, &many) == reported(0, &equal),
            "each build of the long printed file is equal"
        );
    }

    /// `compare` writes each verdict as it decides it and holds no report: over two files within the bound
    /// whose verdicts together exceed the memory the process may hold, it ends 1 with every verdict
    /// written. The listed entry names a family beyond the 21 by 262,144 letters, and each of the printed
    /// file's 1,000 builds of that digest differs in it, so each verdict repeats the name twice and the
    /// report holds more than 500 MiB; a shell sets the address space limit of the run to 256 MiB and becomes
    /// the program. A `compare` that gathered its report ahead of the first write would end there by a failed
    /// allocation, with no status. The probe shows that the program runs under that limit, apart from what
    /// the words make of the two files: its word `build`, which reads neither, prints there and ends 0. Where
    /// it does not, the case judges nothing, and it fails where `KESTRIKE_REQUIRE_BODY` is set, as a case
    /// whose body cannot run does. Behind the probe every other end of `compare` fails the case, a refusal of
    /// the long name among them.
    #[test]
    fn compare_writes_each_verdict_as_it_decides_it_and_holds_no_report() {
        const PROGRAM: &str = env!("CARGO_BIN_EXE_kestrike-inspect");
        let files = Files::new("streamed");
        let long = format!("family={} reads=1-1 writes=1-1", "x".repeat(1 << 18));
        let whole = print(BUILD_A, ROWS);
        files.write("listed", &format!("{whole}{long}\n"));
        files.write("printed", &whole.repeat(1000));
        let before = listing(&files.0);
        let limited = |words: &[&str]| {
            Command::new("/bin/sh")
                .env_clear()
                .current_dir(&files.0)
                .args(["-c", "ulimit -v 262144 && exec \"$@\"", "sh", PROGRAM])
                .args(words)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        let probe = limited(&["build"]).wait_with_output().unwrap();
        if status(&probe) != Some(0) || !probe.stdout.starts_with(b"build=") {
            let reason = "the program does not run under an address space limit of 256 MiB";
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
            );
            eprintln!("not run: {reason}");
            return;
        }
        let mut run = limited(&["formats", "compare", "listed", "printed"]);
        let mut report = BufReader::new(run.stdout.take().unwrap());
        let name = long.split(' ').next().unwrap();
        let verdict = [
            format!("{BUILD_A} differs {name} held=listed\n"),
            format!("listed {long}\n"),
        ];
        let (mut line, mut lines) = (String::new(), 0);
        while report.read_line(&mut line).unwrap() > 0 {
            assert!(line == verdict[lines % 2], "line {lines} of the report");
            lines += 1;
            line.clear();
        }
        assert_eq!(status(&run.wait_with_output().unwrap()), Some(1));
        assert_eq!(
            lines, 2000,
            "one verdict of two lines for each printed build"
        );
        assert_eq!(listing(&files.0), before, "a run changed the directory");
    }

    /// `compatible` over two files with these texts.
    fn compatible(files: &Files, first: &str, second: &str) -> Said {
        let (first, second) = (files.write("first", first), files.write("second", second));
        files.said(&["compatible".as_ref(), first, second])
    }

    /// `compatible` prints the two builds and the gate's rule in each direction. A pair the gate's own cases
    /// hold compatible, a build that reads shard formats 2 to 4 and writes format 4 alone beside one that
    /// reads and writes 2 to 4, ends 0 with `compatible` twice, though the two sets are not equal. A build one
    /// version ahead in one family ends 1 and names the refusal of each direction with that family: the
    /// present build does not read what the target writes, and then the target does not read what the
    /// present build writes. Two builds of which neither reads the other's version of one family end 1 with
    /// the same refusal in each direction, since in each the present build does not read what the target
    /// writes: a word that judged one direction and named the other side for the second line would differ.
    #[test]
    fn compatible_prints_the_gate_s_rule_in_both_directions_with_each_refusal_s_family() {
        let files = Files::new("compatible");
        let whole = print(BUILD_A, ROWS);
        let shard = "family=ShardRecord reads=2-4 writes=2-4";
        let writer = rows_with(shard, "family=ShardRecord reads=2-4 writes=4-4");
        let builds = format!("first {BUILD_A}\nsecond {BUILD_B}\n");
        assert_eq!(
            compatible(&files, &whole, &print(BUILD_B, &writer)),
            reported(
                0,
                &format!(
                    "{builds}present=first target=second compatible\npresent=second target=first compatible\n"
                )
            )
        );
        let frame = "family=Frame reads=3-3 writes=3-3";
        let ahead = rows_with(frame, "family=Frame reads=3-4 writes=4-4");
        assert_eq!(
            compatible(&files, &whole, &print(BUILD_B, &ahead)),
            reported(
                1,
                &format!(
                    "{builds}present=first target=second refused PresentReads(Frame)\npresent=second target=first refused TargetReads(Frame)\n"
                )
            )
        );
        let apart = rows_with(frame, "family=Frame reads=4-4 writes=4-4");
        assert_eq!(
            compatible(&files, &whole, &print(BUILD_B, &apart)),
            reported(
                1,
                &format!(
                    "{builds}present=first target=second refused PresentReads(Frame)\npresent=second target=first refused PresentReads(Frame)\n"
                )
            )
        );
    }

    /// `compatible` ends 2, with no verdict, for a file that is no build's whole set of the 21 families,
    /// whichever of the two it is: a print that lacks a family, one that names a family beyond the 21, a
    /// file of two prints, and a row whose writes hold a version outside its reads, each of which `compare`
    /// reads: held to itself, the print that lacks a family ends 1 there and each of the others 0.
    #[test]
    fn compatible_ends_2_for_a_file_that_is_no_whole_set() {
        let files = Files::new("partial");
        let whole = print(BUILD_A, ROWS);
        let lacking = print(BUILD_A, &rows_with(CENSUS, ""));
        let beyond = print(BUILD_A, &format!("{ROWS}{STATUS}\n"));
        let two = format!("{whole}{whole}");
        let outside = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=1-1 writes=1-2"),
        );
        for (file, refusal, compared) in [
            (&lacking, "Missing(Census)", 1),
            (&beyond, "Line(23)", 0),
            (&two, "Line(23)", 0),
            (&outside, "Set(Range(Census))", 0),
        ] {
            assert_eq!(
                compatible(&files, file, &whole),
                refused(&format!("\"first\" is no build's whole set: {refusal}")),
                "{refusal}"
            );
            assert_eq!(
                compatible(&files, &whole, file),
                refused(&format!("\"second\" is no build's whole set: {refusal}")),
                "{refusal}"
            );
            let (status, ..) = compare(&files, file, file);
            assert_eq!(
                status,
                Some(compared),
                "premise: compare reads the file: {refusal}"
            );
        }
    }

    /// A command line that names no word of the three, or gives a word another count of files, ends 2 with
    /// the usage and no verdict, and so does a file that cannot be read as text within the word's bound: an
    /// absent file, a directory, which is no regular file, bytes that are no UTF-8 and a file one byte above
    /// the bound. A file that its user may read and not write, in a directory that user may not write, is no
    /// such file: each word reads it and gives its report, where a word that opened its file for writing as
    /// well would end 2. Where the case's user opens such a file for writing all the same, as the superuser
    /// does, that last part judges nothing of the access, and the case fails where `KESTRIKE_REQUIRE_BODY` is
    /// set, as a case whose body cannot run does.
    #[test]
    fn a_refused_command_line_and_an_unreadable_file_end_2() {
        let files = Files::new("usage");
        files.write("whole", &print(BUILD_A, ROWS));
        let usage = refused(
            "give formats listed <file>, formats compare <listed file> <printed file> or formats compatible <printed file> <printed file>",
        );
        let lines: [&[&str]; 7] = [
            &[],
            &["listed"],
            &["listed", "whole", "whole"],
            &["compare", "whole"],
            &["compatible", "whole"],
            &["compatible", "whole", "whole", "whole"],
            &["equal", "whole", "whole"],
        ];
        for line in lines {
            let words: Vec<&OsStr> = line.iter().map(OsStr::new).collect();
            assert_eq!(files.said(&words), usage, "{line:?}");
        }
        fs::write(files.0.join("binary"), [0x62, 0x75, 0xff, 0x0a]).unwrap();
        fs::write(files.0.join("long"), vec![b'\n'; BOUND + 1]).unwrap();
        fs::write(files.0.join("bound"), vec![b'\n'; BOUND]).unwrap();
        for (name, cause) in [
            ("absent", "No such file or directory (os error 2)"),
            (".", "not a regular file"),
            ("binary", "stream did not contain valid UTF-8"),
            ("long", "the file holds more than 8390656 bytes"),
        ] {
            let lines: [&[&str]; 3] = [
                &["listed", name],
                &["compare", name, "whole"],
                &["compatible", "whole", name],
            ];
            for words in lines {
                let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
                assert_eq!(
                    files.said(&words),
                    refused(&format!("reading {name:?}: {cause}")),
                    "{words:?}"
                );
            }
        }
        assert_eq!(
            files.said(&["listed".as_ref(), "bound".as_ref()]),
            refused("\"bound\": Line(1)"),
            "a file at the bound is read, and refused by its first line"
        );
        let mode = |name: &str, mode: u32| {
            fs::set_permissions(files.0.join(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("whole", 0o400);
        mode(".", 0o500);
        let whole = files.0.join("whole");
        let writable = fs::OpenOptions::new().write(true).open(whole).is_ok();
        let said = ["listed", "compare", "compatible"].map(|word| {
            let files_given = if word == "listed" { 1 } else { 2 };
            let mut words = vec![OsStr::new(word)];
            words.resize(1 + files_given, OsStr::new("whole"));
            files.said(&words)
        });
        mode(".", 0o700);
        let both_ways =
            "present=first target=second compatible\npresent=second target=first compatible\n";
        assert_eq!(
            said,
            [
                reported(0, &print(BUILD_A, ROWS)),
                reported(0, &format!("{BUILD_A} equal\n")),
                reported(
                    0,
                    &format!("first {BUILD_A}\nsecond {BUILD_A}\n{both_ways}")
                ),
            ],
            "each word reads a file its user may only read"
        );
        if writable {
            let reason = "the case's user opens a read-only file for writing";
            assert!(
                std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
            );
            eprintln!("not run: {reason}");
        }
    }

    /// A pipe with no writer as a word's file is refused at once: each word, with the pipe in each place of a
    /// file, ends 2 with the reader's line for a file that is no regular file and no report, inside the ten
    /// seconds of [`ended`]. A word that opened its file as a regular file is opened would wait there for
    /// the pipe's writer, be killed at that limit and fail the case. The runs are not held to the directory's
    /// listing, which reads each entry's bytes and would wait at the pipe itself.
    #[test]
    fn a_pipe_with_no_writer_as_a_file_ends_2_and_waits_for_no_writer() {
        let files = Files::new("pipe");
        files.write("whole", &print(BUILD_A, ROWS));
        fifo(&files.0.join("pipe"));
        let lines: [&[&str]; 5] = [
            &["listed", "pipe"],
            &["compare", "pipe", "whole"],
            &["compare", "whole", "pipe"],
            &["compatible", "pipe", "whole"],
            &["compatible", "whole", "pipe"],
        ];
        for words in lines {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&files.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            let output = ended(command).unwrap();
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            assert_eq!(
                (status(&output), text(&output.stdout), text(&output.stderr)),
                refused("reading \"pipe\": not a regular file"),
                "{words:?}"
            );
        }
    }

    /// A report that cannot be written ends 2 and not by its verdict: on a device that takes no byte, on a
    /// descriptor opened for reading alone, and on a regular file at the process's file size limit, where the
    /// word takes the limit's signal as the write's error. A shell sets that limit to zero and becomes the
    /// program, so a word that kept the signal's default disposition would end by the signal, with no status,
    /// as the premise's shell does.
    #[test]
    fn a_report_that_cannot_be_written_ends_2() {
        const PROGRAM: &str = env!("CARGO_BIN_EXE_kestrike-inspect");
        let files = Files::new("unwritten");
        let whole = files.write("whole", &print(BUILD_A, ROWS));
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let unwritable = fs::File::open(files.0.join("whole")).unwrap();
        let report = files.0.join("report");
        the_limit_s_signal_ends_a_write_to(fs::File::create(&report).unwrap());
        let limited = fs::OpenOptions::new().write(true).open(&report).unwrap();
        let shell = ["-c", "ulimit -f 0; exec \"$@\"", "sh", PROGRAM];
        for (program, ahead, out) in [
            (PROGRAM, &shell[..0], full),
            (PROGRAM, &shell[..0], unwritable),
            ("/bin/sh", &shell[..], limited),
        ] {
            let before = listing(&files.0);
            let output = Command::new(program)
                .env_clear()
                .current_dir(&files.0)
                .args(ahead)
                .args(["formats".as_ref(), "compare".as_ref(), whole, whole])
                .stdin(Stdio::null())
                .stdout(out)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(status(&output), Some(2), "{stderr}");
            assert!(
                stderr.starts_with("kestrike-inspect: formats: writing the report: "),
                "{stderr}"
            );
            assert_eq!(listing(&files.0), before, "a run changed the directory");
        }
    }
}
