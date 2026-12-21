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
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

/// The record fixture whose 3,000-byte body occupies one 4 KiB chunk.
const BODY: &[u8] = include_bytes!("../src/storage/record/fixtures/body.rec");
/// The record unit and the chunk length the fixture was written under.
const UNIT: usize = 4096;

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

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

/// The arguments that scan `image` with the fixture's chunk length.
fn scan(image: &Path) -> Output {
    inspect(&[
        "--image".as_ref(),
        image.as_os_str(),
        "--chunk-len".as_ref(),
        "4096".as_ref(),
    ])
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

/// Each documented exit class has its own case: a verified image and an empty
/// window exit 0, a corrupted candidate exits 1, and a missing path, a
/// directory, a character device, a range past the image's end and malformed
/// textual arguments, each with its own message, exit 2.
#[test]
fn every_exit_class_is_reached_by_a_deterministic_case() {
    let dir = scratch("exits");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    assert_eq!(status(&scan(&image)), Some(0));
    let empty = inspect(&[
        "--image".as_ref(),
        image.as_os_str(),
        "--chunk-len".as_ref(),
        "4096".as_ref(),
        "--range".as_ref(),
        "0:0".as_ref(),
    ]);
    assert_eq!(status(&empty), Some(0), "an empty window verifies");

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
        "--chunk-len".as_ref(),
        "4096".as_ref(),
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
        vec!["--image".as_ref(), image.as_os_str()],
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            non_utf8,
        ],
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            "4096".as_ref(),
            "--range".as_ref(),
            non_utf8,
        ],
        vec![
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            "four".as_ref(),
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
            "--chunk-len".as_ref(),
            "4096".as_ref(),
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
        .args([
            "--image".as_ref(),
            fifo.as_os_str(),
            "--chunk-len".as_ref(),
            "4096".as_ref(),
        ])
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

/// The image scan reads one image under one chunk length over one range. A second `--image`, `--chunk-len` or
/// `--range` ends 2 with a sentence that names the word, and no scan runs. In each command line here the last
/// value alone gives a scan that ends 0 and the first value alone gives a run that does not, so a program that
/// keeps either value fails the status, the sentence or the empty report.
#[test]
fn a_word_of_the_image_scan_given_twice_is_refused() {
    let dir = scratch("twice");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let missing = dir.join("missing.img");
    let (image, missing) = (image.as_os_str(), missing.as_os_str());
    let image_and = |words: &[&'static str]| {
        let mut args = vec![OsStr::new("--image"), image];
        args.extend(words.iter().map(|word| OsStr::new(*word)));
        args
    };
    for (args, word) in [
        (
            [
                &[OsStr::new("--image"), missing][..],
                &image_and(&["--chunk-len", "4096"]),
            ]
            .concat(),
            "--image",
        ),
        (
            image_and(&["--chunk-len", "8192", "--chunk-len", "4096"]),
            "--chunk-len",
        ),
        (
            image_and(&[
                "--chunk-len",
                "4096",
                "--range",
                "0:1024",
                "--range",
                "0:4096",
            ]),
            "--range",
        ),
    ] {
        let output = inspect(&args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(status(&output), Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.starts_with(&format!(
                "kestrike-inspect: {word} is given twice; give --image "
            )),
            "{args:?}: {stderr}"
        );
        assert_eq!(
            output.stdout, b"",
            "{args:?}: a refused command line scans nothing"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The byte offset of a header's chunk length, a little-endian `u32`, as the header's layout states it.
const HEADER_CHUNK_LEN: usize = 80;

/// The crc32c the fixture's header stores for its one chunk, the 3,000 body bytes, and the crc32c of those
/// bytes with the last one inverted, each worked outside the program with the Castagnoli polynomial.
const BODY_CRC: &str = "f1aaf908";
const INVERTED_TAIL_CRC: &str = "5cd7aa59";

/// A scan is given the chunk length the image's records were written under, and a candidate whose header
/// states another length fails at its chunk parameters whatever its bytes hold. Such a scan closes with a line
/// that counts those candidates among the failed ones and names `--chunk-len` beside the first length stated.
///
/// The image holds the fixture three times: as written under 4096, with 8192 in its header's chunk length,
/// and with its last body byte inverted. Under `--chunk-len 4096` the first verifies, the second fails at its
/// chunk parameters and the third at its chunk, with both crcs in the hexadecimal digits of the line's
/// `chunk-crcs`: the closing line counts one of the two failed candidates, so a count of every failed candidate
/// reads 2 here. Under `--chunk-len 8192` the two records whose headers state 4096 are the ones counted. The
/// fixture alone, scanned under its own length, prints no such line.
#[test]
fn a_scan_closes_on_the_chunk_length_its_failed_headers_state() {
    let dir = scratch("chunk-length");
    let mut other = golden();
    other[HEADER_CHUNK_LEN..HEADER_CHUNK_LEN + 4].copy_from_slice(&8192u32.to_le_bytes());
    let mut inverted = golden();
    inverted[BODY.len() - 1] ^= 0xff;
    let image = dir.join("three.img");
    fs::write(&image, [golden(), other, inverted].concat()).unwrap();
    let scanned = |image: &Path, chunk_len: &str| {
        let output = inspect(&[
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            chunk_len.as_ref(),
        ]);
        let stdout = String::from_utf8(output.stdout.clone()).unwrap();
        (status(&output), stdout)
    };
    let closing = |given: u32, counted: u32, failed: u32, stated: u32| {
        format!(
            "chunk length: {counted} of {failed} failed candidates state another chunk length than --chunk-len {given}, the first of them {stated}; a scan with the length the image was written under judges them"
        )
    };

    let (ended, stdout) = scanned(&image, "4096");
    assert_eq!(ended, Some(1), "{stdout}");
    let lines: Vec<&str> = stdout.lines().collect();
    assert!(
        lines[1].starts_with("record at 0 ") && lines[1].ends_with(" valid"),
        "{stdout}"
    );
    assert!(
        lines[2].starts_with("record at 4096 ")
            && lines[2]
                .ends_with(" failed Header(ChunkParameters { chunk_len: 8192, chunk_count: 1 })"),
        "{stdout}"
    );
    assert!(
        lines[3].starts_with("record at 8192 ")
            && lines[3].ends_with(&format!(
                " chunk-crcs [{BODY_CRC}] failed Chunk {{ index: 0, stored: {BODY_CRC}, computed: {INVERTED_TAIL_CRC} }}"
            )),
        "{stdout}"
    );
    assert_eq!(
        lines.last(),
        Some(&closing(4096, 1, 2, 8192).as_str()),
        "{stdout}"
    );
    assert_eq!(
        stdout.matches("chunk length: ").count(),
        1,
        "the line closes the report once: {stdout}"
    );

    let (ended, stdout) = scanned(&image, "8192");
    assert_eq!(ended, Some(1), "{stdout}");
    assert_eq!(
        stdout.lines().last(),
        Some(closing(8192, 2, 3, 4096).as_str()),
        "{stdout}"
    );

    let alone = dir.join("golden.img");
    fs::write(&alone, golden()).unwrap();
    let (ended, stdout) = scanned(&alone, "4096");
    assert_eq!(ended, Some(0), "{stdout}");
    assert!(!stdout.contains("chunk length: "), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// The scan writes the image's line out ahead of its first read and a candidate's line ahead of the read of the
/// next unit, so a scan that a signal ends has printed what it found. The image is a sparse file of 1 TiB whose
/// first unit holds the fixture: the scan of its 2^28 units outlasts the case's reads by orders of magnitude.
/// The case reads two lines from the scan's standard output, each inside ten seconds, holds the scan to be
/// running still, and kills it. A scan that keeps its lines to its end gives no line inside that time.
#[test]
fn a_scan_prints_the_image_and_a_finding_ahead_of_its_later_reads() {
    use std::io::BufRead;

    const LEN: u64 = 1 << 40;
    let dir = scratch("early-lines");
    let image = dir.join("sparse.img");
    fs::write(&image, golden()).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&image)
        .unwrap()
        .set_len(LEN)
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args([
            "--image".as_ref(),
            image.as_os_str(),
            "--chunk-len".as_ref(),
            "4096".as_ref(),
        ])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let (send, lines) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in stdout.lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let wait = Duration::from_secs(10);
    let read: Vec<Option<String>> = (0..2)
        .map(|_| lines.recv_timeout(wait).ok().and_then(Result::ok))
        .collect();
    let running = child.try_wait().unwrap().is_none();
    let _ = child.kill();
    let _ = child.wait();
    drop(lines);
    reader.join().unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        read[0],
        Some(format!("image {image:?} ({LEN} bytes)")),
        "the image's line ahead of the scan's reads"
    );
    let finding = read[1].as_deref().unwrap_or_default();
    assert!(
        finding.starts_with("record at 0 ") && finding.ends_with(" valid"),
        "the first unit's finding ahead of the later units' reads: {finding:?}"
    );
    assert!(
        running,
        "the scan was reading still when its two lines stood"
    );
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

    use super::{inspect, scratch, status};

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
    type Listing = (i64, i64, Vec<(OsString, Vec<u8>, u32, i64, i64)>);

    fn listing(dir: &Path) -> Listing {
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
        // A run that reports names each input that did not open, with the error the case's own open of it
        // gives, and writes no other diagnostic.
        let unopened = |named: &str, path: &Path| {
            fs::File::open(path).err().map_or_else(String::new, |error| {
                format!("kestrike-inspect: clock-probe: the {named} {path:?} did not open: {error}\n")
            })
        };
        assert_eq!(
            stderr,
            unopened("segment", paths.0) + &unopened("marker device", paths.1),
            "{stdout}"
        );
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

    /// The report of a run reads the same whatever kept an input from opening: `inputs=segment-unopened`,
    /// `read=1 unreadable` and the cause `Missing`. The run names the input on standard error with its path and
    /// the error of its open, so a path that names no file, a file the run's user may not read and a path under
    /// a file are told apart: each of the three ends 1 with the same three reads and with its own error's text.
    /// The errors are the ones the system gives for each path, written out here. A run as root opens a file of
    /// mode 000, so that path is left out there.
    #[test]
    fn an_input_that_did_not_open_is_named_with_the_error_of_its_open() {
        let fixture = Fixture::new("unopened");
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        // The file of mode 000 stands in a directory of its own: the run's directory is listed around the
        // run, bytes and all.
        let apart = Fixture::new("unopened-closed");
        let closed = apart.segment();
        fs::write(&closed, segment()).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let root = unsafe { libc::geteuid() } == 0;
        let paths = [
            (
                fixture.0.join("absent"),
                "No such file or directory (os error 2)",
            ),
            (closed.clone(), "Permission denied (os error 13)"),
            (
                fixture.marker().join("shm0"),
                "Not a directory (os error 20)",
            ),
        ];
        for (segment, error) in paths.iter().filter(|(path, _)| !root || *path != closed) {
            let marker = fixture.marker();
            let mut args: Vec<&OsStr> = vec![
                "clock-probe".as_ref(),
                "--segment".as_ref(),
                segment.as_os_str(),
                "--marker".as_ref(),
                marker.as_os_str(),
            ];
            args.extend(settings());
            let output = launched(&fixture, |command| {
                command.args(&args);
            });
            assert_eq!(status(&output), Some(1), "{segment:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!(
                    "kestrike-inspect: clock-probe: the segment {segment:?} did not open: {error}\n"
                ),
            );
            let stdout = String::from_utf8(output.stdout).unwrap();
            let lines: Vec<&str> = stdout.lines().collect();
            assert!(lines[0].ends_with(" inputs=segment-unopened"), "{stdout}");
            assert_eq!(
                lines[1..],
                [
                    "read=1 unreadable",
                    "read=2 unjudged",
                    "read=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged readings=1 waited-ms=0",
                ],
                "{stdout}"
            );
        }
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

    /// A run takes one reading and waits for none where an input did not open at the reader's construction,
    /// however long the wait it is given: with neither file, and with the marker device alone. On AArch64 the
    /// same holds over a whole segment and its marker, where the reader trusts no reading. A run that waited
    /// would take further readings, a pause apart, and print their count.
    #[test]
    fn a_run_whose_wait_does_not_apply_takes_one_reading_however_long_the_wait() {
        let fixture = Fixture::new("no-wait");
        let words = settings_but("--wait-ms", "60000");
        let third = |output: &Output| reads_waiting(&fixture, output, 1, "60000")[2].clone();
        assert_eq!(third(&probe(&fixture, &words)), untrusted("Missing"));
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        assert_eq!(third(&probe(&fixture, &words)), untrusted("Missing"));
        if cfg!(target_arch = "aarch64") {
            fs::write(fixture.segment(), segment()).unwrap();
            assert_eq!(third(&probe(&fixture, &words)), untrusted("NoWriterUpdate"));
        }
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
        let third = if cfg!(target_arch = "x86_64") {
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
    fn fifo(path: &Path) {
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
    fn ended(mut command: Command) -> std::io::Result<Output> {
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
                panic!("the probe waited at a pipe: {command:?}");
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
    /// argument it is the image scan's unknown argument and ends 2 with the scan's usage, whose last clause
    /// names the word and its place. So is a first argument that only starts with the word, one that differs
    /// from it by a character or by a letter's case, and the word behind an option's dashes.
    #[test]
    fn clock_probe_behind_another_argument_is_the_image_scan_s_unknown_argument() {
        let unknown = |args: &[&str], named: &str| {
            let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
            let output = inspect(&args);
            assert_eq!(status(&output), Some(2), "{args:?}");
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                format!(
                    "kestrike-inspect: unknown argument {named}; give --image <path> --chunk-len <bytes> [--range <start>:<end>] for the image scan, or clock-probe as the first argument for the clock probe\n"
                ),
                "{args:?}"
            );
            assert_eq!(output.stdout, b"", "{args:?}");
        };
        unknown(&["--chunk-len", "4096", "clock-probe"], "clock-probe");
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
