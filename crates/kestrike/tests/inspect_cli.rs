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
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike::failover::rollout::Family;

/// The record fixture whose 3,000-byte body occupies one 4 KiB chunk.
const BODY: &[u8] = include_bytes!("../src/storage/record/fixtures/body.rec");
/// The record unit and the chunk length the fixture was written under.
const UNIT: usize = 4096;
const SCAN_USAGE: &str = "give --image <path> [--range <start>:<end>] [--serial <serial> | --sha256 <digest>]
  a first argument of clock-probe, clock-writer, bind-record, bind-starts, format-set, format-compare, owners, plan or formats runs that command in place of the scan
  the scan reads 4096-byte unit boundaries from the window's start rounded up to one; a candidate is a boundary that starts with the record magic, and the scan steps over the units of a record that reads valid
  a window that starts at 0 and holds the first 32768 bytes has its two root slots read
  --serial states the serial of the controller of a whole namespace and --sha256 the SHA-256 of a whole file, which takes no --range; the scan holds the opened image to the stated value ahead of its first line
  a file must stay unwritten while a scan with --sha256 runs: the scan holds its length and its modification and change times at its end, which is no snapshot of its bytes
  exit 0: a record found, every record valid and, where the root slots are read, one whole
  exit 1: a record failed, no record found, or the root slots read and none whole
  exit 2: a usage, open, size, read or write error, an image that is not the stated one, or a standard stream that takes no line: the image, a block device, or a file beside an image that could not be compared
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

#[path = "support/file_size_limit.rs"]
mod file_size_limit;

#[path = "support/format_set_word.rs"]
#[allow(
    dead_code,
    reason = "this target gives the helper the inspector for the unread executable alone; the inspector's set has cases of its own"
)]
mod format_set_word;

#[path = "support/build_record/programs.rs"]
mod programs;

fn scratch(name: &str) -> PathBuf {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    scratch::own_dir(
        &scratch::temp_base(owner),
        &format!("inspect-cli-{name}"),
        0o700,
    )
}

fn state_dir(name: &str) -> PathBuf {
    let base = std::env::var_os("HOME")
        .map_or_else(|| std::env::current_dir().unwrap(), PathBuf::from)
        .join(".tmp/kestrike-inspect-cli-tests");
    let owner = fs::metadata("/proc/self").unwrap().uid();
    kestrike::bind::prepare_state_dir(&base, owner).unwrap();
    scratch::own_dir(&fs::canonicalize(&base).unwrap(), name, 0o700)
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

/// The arguments that scan the whole of `image`.
fn scan(image: &Path) -> Output {
    inspect(&["--image".as_ref(), image.as_os_str()])
}

/// Makes a FIFO at `path` and leaves both its ends closed.
fn fifo(path: &Path) {
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_path` is a NUL-terminated string that outlives the call.
    let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(made, 0, "{}", std::io::Error::last_os_error());
}

/// If `try_wait` reports a running child at the ten-second deadline, `ended` attempts to kill the child, waits
/// for it, and panics. The deadline bounds an open that waits for a pipe's writer.
fn ended(mut command: Command) -> std::io::Result<Output> {
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the command waited at a pipe: {command:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output()
}

fn limited(command: &mut Command, limit: u64) -> Output {
    file_size_limit::capped(command.env_clear(), limit)
        .output()
        .unwrap()
}

/// The zero-byte limit identifies which signal, if any, ends the shell when it writes to the regular file `taken`.
fn limit_s_signal(taken: fs::File) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "echo line"]).stdout(taken);
    limited(&mut shell, 0).status.signal()
}

/// The user and the group that a case changes a child to where its own user passes every permission check:
/// the kernel's default ID for an owner outside its ID mappings, by convention that of an account that
/// holds no privilege and owns no file.
const OTHER: u32 = 65534;

/// Has `command` change to the user and the group `user` ahead of its `execve`; `None` leaves it the case's
/// own user.
fn run_as(command: &mut Command, user: Option<u32>) {
    use std::os::unix::process::CommandExt;
    if let Some(id) = user {
        command.uid(id).gid(id);
    }
}

/// The user that a case starts the program as in `dir`, a directory of mode 0500 whose file `file` has mode
/// 0400, to show that the program only reads: a user that cannot open `file` for writing. `None` is the
/// case's own user, where its open of `file` for writing is refused. Where that open is given, as it is to
/// the superuser, a run as the case's user would show nothing of the access: `reader` then gives the
/// directory and each of its entries to [`OTHER`] and returns that user, of which it holds the premise: a
/// shell that starts in `dir` as the program does, behind [`run_as`], is refused the open of `file` for
/// appending, with the kernel's word for a missing permission.
///
/// # Panics
///
/// Where the case's user is given the open and cannot give an entry to [`OTHER`] or start the shell as that
/// user in `dir`, and where the shell is not refused: the case has then no user to show the access by, and
/// fails.
fn reader(dir: &Path, file: &Path) -> Option<u32> {
    if fs::OpenOptions::new().write(true).open(file).is_err() {
        return None;
    }
    let stays = "the case's user opens a file of mode 0400 for writing, and the case runs no child as another \
                 user";
    let entries = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path());
    for path in entries.chain([dir.to_owned()]) {
        std::os::unix::fs::chown(&path, Some(OTHER), Some(OTHER)).unwrap_or_else(|error| {
            panic!("{stays}: giving {path:?} to the user {OTHER}: {error}")
        });
    }
    let mut shell = Command::new("/bin/sh");
    shell
        .env_clear()
        .current_dir(dir)
        .args(["-c", ": >>\"$1\"", "sh"])
        .arg(file)
        .stdin(Stdio::null());
    run_as(&mut shell, Some(OTHER));
    let refused = shell.output().unwrap_or_else(|error| {
        panic!("{stays}: starting a child as the user {OTHER} in {dir:?}: {error}")
    });
    assert!(
        !refused.status.success()
            && String::from_utf8_lossy(&refused.stderr).contains("Permission denied"),
        "premise: the user {OTHER}, which the program runs as, cannot open {file:?} for writing: {refused:?}"
    );
    Some(OTHER)
}

#[test]
fn version_answers_with_the_build_s_revision_and_the_formats_of_its_commands_ahead_of_each_command()
{
    let formats = [
        version::reads(Family::RecordHeader),
        version::reads(Family::RecoveryBlock),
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
            &["format-set", asked],
            &["format-compare", "--present", asked],
            &["plan", "--keys-max", asked],
            &["formats", asked],
            // Behind a word of `formats` and a path at which nothing stands: a check for the version word
            // directly behind `formats` alone would read the path and refuse it.
            &["formats", "compare", "absent.set", asked],
            // Ahead of a path: a check of a command line's last word alone would take the word for a file.
            &["formats", "compare", asked, "other.set"],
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
    let dir = state_dir("version-record");
    let read = kestrike::failover::rollout::FormatSet::current().versions(Family::Mappings);
    let above = read.reads.1.checked_add(1).unwrap();
    let below = read.reads.0.checked_sub(1).unwrap();
    assert!(below >= 1, "premise: a format below this build's stands");
    for other in [below, above] {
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
            format!(
                "record: unread: OtherVersion {{ record: {other}, build: {} }}\n",
                read.writes.1
            ),
            "the word reads the mappings record and refuses one of format {other}: {}",
            String::from_utf8_lossy(&record.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bind_record_reads_a_record_of_format_5_as_the_same_record_of_format_4_and_refuses_one_with_no_mark()
 {
    use kestrike::bind::{DeviceKind, Mappings, Marks, NvmeBinding, WcManifest};
    let dir = state_dir("format-5-record");
    let path = dir.join("mappings");
    let record = Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: "6f2a9a1c-0000-4000-8000-000000000001".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".repeat(32),
            patch: "wc-1".into(),
            modules: Vec::new(),
        },
        nvme: Some(NvmeBinding {
            volume: "vol-0123456789abcdef0".into(),
            bdf: "0000:00:1f.0".into(),
            nsid: 1,
            sector_size: 512,
            capacity: 64 << 30,
            original_driver: "nvme".into(),
            original_override: None,
            kind: DeviceKind::Ebs,
            serial: "vol0123456789abcdef0".into(),
            pci: (0x1d0f, 0x8061),
        }),
        eni: None,
        marks: Marks::default(),
    };
    record.write(&path).unwrap();
    let printed = || {
        let read = inspect(&[
            "bind-record".as_ref(),
            "--state-dir".as_ref(),
            dir.as_os_str(),
            "--volume".as_ref(),
            "vol-0123456789abcdef0".as_ref(),
            "--address".as_ref(),
            "0000:00:1f.0".as_ref(),
        ]);
        String::from_utf8(read.stdout).unwrap()
    };
    let four = printed();
    let named = "record: instance=i-0123456789abcdef0 boot=6f2a9a1c-0000-4000-8000-000000000001 \
                 nvme.volume=vol-0123456789abcdef0 nvme.bdf=0000:00:1f.0 eni.id=none eni.bdf=none\n";
    assert!(four.starts_with(named), "{four}");
    let text = fs::read_to_string(&path).unwrap();
    let rest = text
        .strip_prefix("format=4\n")
        .expect("the writer's format line");
    fs::write(&path, format!("format=5\n{rest}nvme.mark=4711\n")).unwrap();
    assert_eq!(printed(), four, "the same record in format 5");
    fs::write(&path, format!("format=5\n{rest}")).unwrap();
    assert_eq!(printed(), "record: unread: Format(\"nvme.mark\")\n");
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

#[test]
fn a_word_given_twice_is_refused_ahead_of_the_open_and_a_range_takes_one_spelling_of_a_number() {
    let dir = scratch("one-form");
    let (image, other, missing) = (
        dir.join("golden.img"),
        dir.join("other.img"),
        dir.join("missing.img"),
    );
    fs::write(&image, golden()).unwrap();
    fs::write(&other, golden()).unwrap();
    let seen = |words: &[(&str, &OsStr)]| {
        let args: Vec<&OsStr> = words
            .iter()
            .flat_map(|(name, value)| [OsStr::new(name), value])
            .collect();
        let output = inspect(&args);
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        (status(&output), stderr, output.stdout.is_empty())
    };
    let refused = |sentence: &str| {
        let line = format!("kestrike-inspect: {sentence}; {SCAN_USAGE}");
        (Some(2), line, true)
    };
    let (first, second, absent) = (image.as_os_str(), other.as_os_str(), missing.as_os_str());
    let range = |bounds: &'static str| ("--range", OsStr::new(bounds));
    let twice: [&[(&str, &OsStr)]; 5] = [
        &[("--image", first), ("--image", first)],
        &[("--image", first), ("--image", second)],
        &[("--image", second), ("--image", first)],
        &[("--image", absent), ("--image", first)],
        &[("--image", first), ("--image", absent)],
    ];
    for words in twice {
        assert_eq!(seen(words), refused("--image is given twice"), "{words:?}");
    }
    let twice: [&[(&str, &OsStr)]; 4] = [
        &[("--image", first), range("0:4096"), range("0:4096")],
        &[("--image", first), range("0:8192"), range("0:4096")],
        &[("--image", first), range("0:4096"), range("0:8192")],
        &[range("0:4096"), ("--image", first), range("0:0")],
    ];
    for words in twice {
        assert_eq!(seen(words), refused("--range is given twice"), "{words:?}");
    }
    for bounds in [
        "+0:4096",
        "0:+4096",
        "00:4096",
        "0:04096",
        "003:4096",
        "18446744073709551616:0",
        "0:18446744073709551616",
    ] {
        assert_eq!(
            seen(&[("--image", first), range(bounds)]),
            refused("--range needs <start>:<end> byte offsets"),
            "{bounds}"
        );
    }
    let taken = |bounds: &'static str| {
        let (status, stderr, _) = seen(&[("--image", first), range(bounds)]);
        (status, stderr.contains("--range needs"))
    };
    assert_eq!(
        [
            taken("0:4096"),
            taken("0:0"),
            taken("0:18446744073709551615")
        ],
        [(Some(0), false), (Some(1), false), (Some(2), false)],
        "the whole image, an empty window at 0, and an end at the greatest offset, which the window's check \
         refuses and the number's reader takes"
    );
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

/// `open(2)` on a FIFO with no writer waits for one unless the open is
/// non-blocking, so this wait is bounded: a scan still running after ten
/// seconds is killed and the test fails instead of hanging the suite.
#[test]
fn a_writerless_fifo_is_refused_without_blocking() {
    let dir = scratch("fifo");
    let pipe = dir.join("image.fifo");
    fifo(&pipe);
    let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
    command
        .env_clear()
        .args(["--image".as_ref(), pipe.as_os_str()]);
    let output = ended(command).unwrap();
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

/// The image scan reads one image over one range. A second `--image` or `--range` whose value the scan reads
/// ends 2 with the sentence the clock probe has for a word given twice, and no scan runs. In each of the first
/// two command lines the last value alone gives a scan that exits 0 and the first alone a run that does not,
/// so a program that keeps either value fails the status, the sentence or the empty report. In the last two
/// the word is given twice with one value, which alone gives a scan that exits 0: a program that takes a
/// second value equal to the first fails them.
#[test]
fn a_word_of_the_image_scan_given_twice_is_refused() {
    let dir = scratch("twice");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let missing = dir.join("missing.img");
    let (image, missing) = (image.as_os_str(), missing.as_os_str());
    let ranged = |range: &'static str| {
        inspect(&[
            "--image".as_ref(),
            image,
            "--range".as_ref(),
            range.as_ref(),
        ])
    };
    assert_eq!(
        [status(&ranged("0:1024")), status(&ranged("0:4096"))],
        [Some(1), Some(0)],
        "premise: the first range alone exits 1 and the last alone 0"
    );
    let lines: [(&str, Vec<&OsStr>); 4] = [
        (
            "--image",
            vec!["--image".as_ref(), missing, "--image".as_ref(), image],
        ),
        (
            "--range",
            vec![
                "--image".as_ref(),
                image,
                "--range".as_ref(),
                "0:1024".as_ref(),
                "--range".as_ref(),
                "0:4096".as_ref(),
            ],
        ),
        (
            "--image",
            vec!["--image".as_ref(), image, "--image".as_ref(), image],
        ),
        (
            "--range",
            vec![
                "--image".as_ref(),
                image,
                "--range".as_ref(),
                "0:4096".as_ref(),
                "--range".as_ref(),
                "0:4096".as_ref(),
            ],
        ),
    ];
    for (word, args) in lines {
        let output = inspect(&args);
        assert_eq!(status(&output), Some(2), "{args:?}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("kestrike-inspect: {word} is given twice; {SCAN_USAGE}"),
            "{args:?}"
        );
        assert_eq!(
            output.stdout, b"",
            "{args:?}: a refused command line scans nothing"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A scan that is stopped has written the lines it had. The image is one record and a hole of a tebibyte
/// behind it, which the scan reads for longer than the case waits. The case stops the scan by a signal once
/// the record's line stands in the file that is its standard output, and at sixty seconds where it does not.
/// The program writes that line at its first reading of its clock one second or more behind its start, so a
/// run waits about a second: the sixty seconds are for a host that gives the scan no turn, and hold nothing
/// of the hold's length. The file then holds the image's line and the record's line and no closing line. A
/// scan that keeps its lines to its end leaves the file empty.
#[test]
fn a_stopped_scan_has_written_the_lines_it_found() {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::ExitStatusExt;
    let dir = scratch("stopped");
    let image = dir.join("sparse.img");
    fs::write(&image, golden()).unwrap();
    let len: u64 = 1 << 40;
    // The case lengthens its image in its own process. Under a file size limit below that length the kernel
    // answers with the limit's signal, which would end every case of the target with this one.
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid place for the limit the call reads.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) };
    assert!(
        read == 0 && limit.rlim_cur >= len,
        "premise: the file size limit of the test's process admits a file of a tebibyte: {}",
        limit.rlim_cur
    );
    let hole = fs::OpenOptions::new().write(true).open(&image).unwrap();
    hole.set_len(len)
        .expect("premise: the scratch file system holds a sparse file of a tebibyte");
    let report = dir.join("report");
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
        .env_clear()
        .args(["--image".as_ref(), image.as_os_str()])
        .stdout(fs::File::create(&report).unwrap())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    // From the scan's start to its stop no look panics, so no failed look leaves the scan reading the hole
    // behind the case: a look that cannot read the file finds no line, and the read behind the stop reports
    // it.
    let found = || fs::read_to_string(&report).is_ok_and(|held| held.contains("\nrecord at 0 "));
    while !found() && matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        // The scan's reads of the hole fill the page cache with zeroed pages, gibibytes a second on a file
        // system that keeps them; each look asks the kernel to drop them.
        // SAFETY: `hole` is an open descriptor for the call's duration, and the advice takes no pointer.
        unsafe { libc::posix_fadvise(hole.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED) };
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let ended = child.wait().unwrap();
    let held = fs::read_to_string(&report).unwrap();
    let first = opened::named(&image, "nothing compared");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        ended.signal(),
        Some(libc::SIGKILL),
        "premise: the scan was reading the hole when the signal stopped it: {held}"
    );
    let lines: Vec<&str> = held.lines().collect();
    assert_eq!(lines.len(), 2, "{held}");
    assert_eq!(lines[0], first);
    assert!(
        lines[1].starts_with("record at 0 ") && lines[1].ends_with(" valid"),
        "{held}"
    );
    assert!(held.ends_with('\n'), "{held}");
}

/// The bytes of a record header's fixed fields, which the scan reads at a unit's start.
const FIXED: usize = 108;

/// A read that fails ends the scan with a line that names that read, its length and its offset, ahead of the
/// image and the error. The image is a file of the kernel's device tree, which states a length of a unit or
/// more and gives fewer bytes than a header's fixed fields, so the scan's first read fails at offset 0. The
/// file's text is the highest processor number the kernel was built for, one number on every host, so its
/// length follows no host's processors.
#[test]
fn a_read_that_fails_ends_the_scan_with_a_line_that_names_its_length_and_offset() {
    let image = Path::new("/sys/devices/system/cpu/kernel_max");
    let stated = fs::metadata(image).map(|meta| meta.len()).ok();
    let given = fs::read(image).map(|bytes| bytes.len()).ok();
    assert!(
        stated.is_some_and(|stated| stated >= UNIT as u64)
            && given.is_some_and(|given| given < FIXED),
        "premise: {image:?} states a unit or more and gives fewer bytes than a header's fixed fields: {stated:?}, {given:?}"
    );
    let output = scan(image);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{stderr}");
    let named = format!("kestrike-inspect: reading {FIXED} bytes at 0 of {image:?}: ");
    assert!(
        stderr
            .strip_prefix(&named)
            .is_some_and(|error| !error.trim().is_empty()),
        "the read's length, offset and image, and the error behind them: {stderr}"
    );
}

/// Command lines that only near the clock probe's word, which `main` sends to the image scan: the scan refuses
/// each as an unknown argument. The cases of a diagnostic that cannot be written run each on their descriptors.
const NEAR_MISSES: [(&str, &[&str]); 3] = [
    (
        "the probe's word behind another argument",
        &["--range", "0:0", "clock-probe"],
    ),
    (
        "the probe's word misspelled",
        &["clock_probe", "--wait-ms", "0"],
    ),
    (
        "the probe's word behind dashes",
        &["--clock-probe", "--wait-ms", "0"],
    ),
];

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
    let mut refusals: Vec<(&str, Vec<&OsStr>)> = vec![
        ("a usage error", vec!["--bogus".as_ref()]),
        (
            "an open error",
            vec!["--image".as_ref(), absent.as_os_str()],
        ),
        ("a sizing error", vec!["--image".as_ref(), dir.as_os_str()]),
    ];
    refusals
        .extend(NEAR_MISSES.map(|(name, words)| (name, words.iter().map(OsStr::new).collect())));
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
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

/// `closed_pipe` returns the write end of a pipe whose read end is closed, after a probe write fails with
/// `EPIPE`. A child that another case forks while both ends are open holds a copy of the read end until its
/// `execve`.
fn closed_pipe() -> fs::File {
    use std::io::Write;
    let (reader, writer) = std::io::pipe().expect("premise: a pipe");
    drop(reader);
    let mut writer = fs::File::from(std::os::fd::OwnedFd::from(writer));
    let deadline = Instant::now() + Duration::from_secs(10);
    let refusal = loop {
        match writer.write(b"x") {
            Err(refusal) => break refusal,
            Ok(_) => assert!(
                Instant::now() < deadline,
                "premise: the pipe's read end stayed open for ten seconds"
            ),
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(
        refusal.raw_os_error(),
        Some(libc::EPIPE),
        "premise: a pipe whose reader has gone"
    );
    writer
}

#[test]
fn a_closed_pipe_exits_2_and_a_stream_closed_at_the_start_leaves_each_status() {
    use std::os::unix::process::CommandExt;
    let dir = scratch("closed-streams");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let scan: [&OsStr; 2] = ["--image".as_ref(), image.as_os_str()];
    let bogus: [&OsStr; 1] = ["--bogus".as_ref()];
    let command = |args: &[&OsStr]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command.env_clear().args(args);
        command
    };
    let report = command(&scan).stdout(closed_pipe()).output().unwrap();
    let stderr = String::from_utf8_lossy(&report.stderr);
    assert_eq!(
        status(&report),
        Some(2),
        "a report on a closed pipe: {stderr}"
    );
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    let usage = command(&bogus).stderr(closed_pipe()).output().unwrap();
    assert_eq!(
        (status(&usage), usage.stdout.as_slice()),
        (Some(2), &[][..]),
        "a usage error whose diagnostic a closed pipe refuses"
    );
    let whole = scan_stdout(&image);
    for (args, descriptor, expected) in [(&scan[..], 1, 0), (&scan[..], 2, 0), (&bogus[..], 2, 2)] {
        let mut command = command(args);
        // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
        unsafe {
            command.pre_exec(move || match libc::close(descriptor) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let run = command.output().unwrap();
        assert_eq!(
            status(&run),
            Some(expected),
            "{args:?} with descriptor {descriptor} closed at the start: {run:?}"
        );
        if descriptor == 2 && expected == 0 {
            assert_eq!(run.stdout, whole, "the report with standard error closed");
        }
    }
    assert_eq!(fs::read(&image).unwrap(), golden());
    let _ = fs::remove_dir_all(&dir);
}

fn scan_stdout(image: &Path) -> Vec<u8> {
    let whole = scan(image);
    assert_eq!(
        status(&whole),
        Some(0),
        "premise: the image scans to exit 0"
    );
    whole.stdout
}

#[test]
fn a_report_at_the_file_size_limit_exits_2_and_not_by_the_limit_s_signal() {
    let dir = scratch("output-limit");
    let image = dir.join("golden.img");
    fs::write(&image, golden()).unwrap();
    let report = dir.join("report");
    let created = || fs::File::create(&report).unwrap();
    assert_eq!(
        limit_s_signal(created()),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal"
    );
    let command = |words: &[&OsStr]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command.args(words);
        command
    };
    let words: [&OsStr; 2] = ["--image".as_ref(), image.as_os_str()];
    let output = limited(command(&words).stdout(created()), 0);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{output:?}");
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    assert_eq!(fs::read(&report).unwrap(), b"");
    let refused = limited(command(&[]).stderr(created()), 0);
    assert_eq!(status(&refused), Some(2), "{refused:?}");
    assert_eq!(fs::read(&report).unwrap(), b"");
    for (name, near) in NEAR_MISSES {
        let words: Vec<&OsStr> = near.iter().map(OsStr::new).collect();
        let refused = limited(command(&words).stderr(created()), 0);
        assert_eq!(status(&refused), Some(2), "{name}: {refused:?}");
        assert_eq!(fs::read(&report).unwrap(), b"", "{name}");
    }

    // The 8,192-byte limit places the write failure after the image line, partway through the 64-record output.
    let many = dir.join("many.img");
    fs::write(&many, golden().repeat(64)).unwrap();
    let whole = scan(&many);
    assert_eq!(
        status(&whole),
        Some(1),
        "premise: with no limit the scan of the 64 records writes its report and ends 1, its root slots read and none whole: {whole:?}"
    );
    let whole = whole.stdout;
    let ahead = String::from_utf8_lossy(&whole)
        .find("\nscanned ")
        .expect("a summary line");
    assert!(
        ahead > 8192,
        "premise: the record lines of 64 records pass 8,192 bytes, the limit: {ahead}"
    );
    let words: [&OsStr; 2] = ["--image".as_ref(), many.as_os_str()];
    let output = limited(command(&words).stdout(created()), 8192);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(status(&output), Some(2), "{output:?}");
    assert!(stderr.contains(": writing the report of "), "{stderr}");
    let held = fs::read(&report).unwrap();
    let first = opened::named(&many, "nothing compared") + "\n";
    assert!(
        held.starts_with(first.as_bytes())
            && held.len() > first.len()
            && held.len() < whole.len()
            && whole.starts_with(&held),
        "the image's line and a part of the record lines stand, as the whole report begins: {} of {} bytes",
        held.len(),
        whole.len()
    );
    assert_eq!(fs::read(&many).unwrap(), golden().repeat(64));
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
                "  exit 2: a usage, open, size, read or write error, an image that is not the stated one, or a standard stream that takes no line: the image, a block device, or a file beside an image that could not be compared",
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
            "steps over the units of a record that reads valid",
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
    fn the_root_read_takes_whole_the_recovery_block_versions_the_version_answer_declares() {
        use kestrike::failover::rollout::{Family, FormatSet};
        const PREVIOUS: &[u8] = include_bytes!("../src/sim/fixtures/root-empty-range.block");
        const SEALED: &[u8] =
            include_bytes!("../src/storage/recovery/fixtures/root-sealed-1.block");
        let (low, high) = FormatSet::current().versions(Family::RecoveryBlock).reads;
        assert_eq!(
            (low, high),
            (0x8004, 0x8005),
            "premise: the two encodings this build reads"
        );
        let mut inside = 0;
        for (name, root) in [
            ("atomic", ROOT_A),
            ("sealed", SEALED),
            ("previous", PREVIOUS),
        ] {
            let version = u32::from(u16::from_le_bytes([root[8], root[9]]));
            let mut image = root.to_vec();
            image.resize(ROOTS, 0);
            image.extend_from_slice(&golden());
            let (status, stdout) = scanned(&format!("declared-{name}"), &image, None);
            let roots = closing(&stdout)[1];
            let declared = (low..=high).contains(&version);
            inside += u32::from(declared);
            assert_eq!(
                roots.starts_with("roots: slot A at 0 whole block format "),
                declared,
                "{name}, version {version:#06x}: {roots}"
            );
            assert_eq!(
                roots.starts_with(&format!(
                    "roots: slot A at 0 version {version:#06x} of another encoding"
                )),
                !declared,
                "{name}, version {version:#06x}: {roots}"
            );
            assert_eq!(
                status,
                Some(if declared { 0 } else { 1 }),
                "{name}: {stdout}"
            );
        }
        assert_eq!(
            inside, 2,
            "the atomic and the sealed fixture lie in the declared range"
        );
    }

    /// The header records the 20,480-byte unit, the trailer occupies the final eight bytes, and the checksum field
    /// holds the crc32c of the whole block with that field read as zero.
    fn root_a_of_20480_bytes() -> Vec<u8> {
        const LEN: usize = 20_480;
        let mut block = ROOT_A.to_vec();
        block.resize(LEN, 0);
        block.copy_within(UNIT - 8..UNIT, LEN - 8);
        block[UNIT - 8..UNIT].fill(0);
        block[12..16].copy_from_slice(&20_480u32.to_le_bytes());
        block[64..68].fill(0);
        let crc = Crc32c::detect().checksum(&block);
        block[64..68].copy_from_slice(&crc.to_le_bytes());
        block
    }

    #[test]
    fn a_whole_slot_a_of_20480_bytes_exits_0_with_its_unit_and_one_changed_byte_exits_1_with_its_length()
     {
        const NO_SLOT_B: &str =
            "no slot B: no block from 4096 to 16384 records its offset as its unit";
        let summary = "scanned [0, 36864) read-only: 9 units, 1 records found, 1 valid, 0 failed";
        let mut image = root_a_of_20480_bytes();
        image.resize(ROOTS, 0);
        image.extend_from_slice(&golden());
        let (status, stdout) = scanned("longer-root", &image, None);
        assert_closing(
            &stdout,
            summary,
            &format!(
                "roots: slot A at 0 whole block format 1112131415161718191a1b1c1d1e1f20 generation 7 \
                 sequence 3 unit 20480; {NO_SLOT_B}"
            ),
        );
        assert_eq!(status, Some(0), "{stdout}");

        image[20_479] ^= 1;
        let (status, stdout) = scanned("longer-root-changed", &image, None);
        assert_closing(
            &stdout,
            summary,
            &format!("roots: slot A at 0 not whole (invalid) over 20480 bytes; {NO_SLOT_B}"),
        );
        assert_eq!(status, Some(1), "{stdout}");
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

/// When the stdout pipe holds `room` bytes, the scan can write more report bytes only after the case reads
/// from `report`.
struct Held {
    child: std::process::Child,
    report: std::io::PipeReader,
    room: usize,
}

impl Held {
    fn start(args: &[&OsStr]) -> Self {
        use std::os::fd::AsRawFd;
        let (report, write) = std::io::pipe().unwrap();
        // SAFETY: `write` is an open pipe end this function owns, and the request takes one integer.
        let room = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
        assert!(room >= 4096, "premise: the pipe's size can be set: {room}");
        let child = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .args(args)
            .stdout(write)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            child,
            report,
            room: room as usize,
        }
    }

    fn begun(&mut self) {
        use std::os::fd::AsRawFd;
        let mut ready = libc::pollfd {
            fd: self.report.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `ready` is one live `pollfd` that names an open pipe end, and the count is 1.
        let polled = unsafe { libc::poll(&mut ready, 1, 60_000) };
        if polled != 1 || ready.revents & libc::POLLIN == 0 {
            let _ = self.child.kill();
            let _ = self.child.wait();
            panic!("the scan wrote no line of its report in 60 seconds: {polled}");
        }
    }

    fn holds(&self, report: &str, line: &str) {
        let at = report
            .find(line)
            .expect("the report at rest holds the line");
        assert!(
            at > self.room + 2 * 8192,
            "premise: the scan stands ahead of {line:?} until the case reads its pipe: the line starts at \
             byte {at} of the report, behind the pipe's {} bytes and two fills of the writer's buffer",
            self.room
        );
    }

    fn drained(self) -> (Option<i32>, String, String) {
        use std::io::Read;
        let Self {
            child, mut report, ..
        } = self;
        let mut stdout = String::new();
        report.read_to_string(&mut stdout).unwrap();
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        (output.status.code(), stdout, stderr)
    }

    fn closed(self) -> (Option<i32>, String) {
        let Self { child, report, .. } = self;
        drop(report);
        let output = child.wait_with_output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }
}

fn many() -> Vec<u8> {
    golden().repeat(512)
}

/// Installs, for the calling process and the program it becomes, a seccomp filter that fails with `errno` each
/// call numbered `call` whose argument word at offset `word` of the filter's data stands in `test`, a jump's
/// comparison, to `value`, and admits every other call. The filter's data holds the call's number at offset 0
/// and its arguments from offset 16, eight bytes each, the low word first. The function allocates nothing and
/// calls `prctl` alone, so a child may call it between `fork` and `exec`.
fn failing(
    call: libc::c_long,
    word: u32,
    test: u32,
    value: u32,
    errno: libc::c_int,
) -> std::io::Result<()> {
    let insn = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    };
    let mut filter = [
        insn(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        insn(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            0,
            3,
            call as u32,
        ),
        insn(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, word),
        insn(libc::BPF_JMP | test | libc::BPF_K, 0, 1, value),
        insn(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | errno as u32,
        ),
        insn(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: `program` points at `filter`, which outlives both calls of `prctl`.
    let filtered = unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &raw const program,
            ) == 0
    };
    match filtered {
        true => Ok(()),
        false => Err(std::io::Error::last_os_error()),
    }
}

#[test]
fn a_write_refused_at_a_record_s_line_ends_the_scan_there_ahead_of_the_records_behind_it() {
    let dir = scratch("refused-line");
    let image = dir.join("many.img");
    fs::write(&image, many()).unwrap();
    let whole = scan(&image);
    let whole = String::from_utf8_lossy(&whole.stdout);
    let mut held = Held::start(&["--image".as_ref(), image.as_os_str()]);
    held.holds(&whole, &format!("\nrecord at {} ", 400 * UNIT));
    held.begun();
    let cut = fs::OpenOptions::new().write(true).open(&image).unwrap();
    cut.set_len((400 * UNIT + 108) as u64).unwrap();
    let (ended, stderr) = held.closed();
    assert_eq!(
        stderr,
        format!("kestrike-inspect: writing the report of {image:?}: Broken pipe (os error 32)\n"),
        "the scan ends at the line its output refused: a scan that drops that error reads on into the cut \
         record and ends with that read's error"
    );
    assert_eq!(ended, Some(2));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_read_of_a_record_s_chunk_table_exits_2_behind_the_lines_of_the_records_before_it() {
    let dir = scratch("table-read");
    let image = dir.join("many.img");
    fs::write(&image, many()).unwrap();
    let whole = scan(&image);
    let whole = String::from_utf8_lossy(&whole.stdout);
    assert_eq!(
        whole
            .lines()
            .filter(|line| line.starts_with("record at "))
            .count(),
        512,
        "premise: the image at rest holds 512 records"
    );
    let mut held = Held::start(&["--image".as_ref(), image.as_os_str()]);
    held.holds(&whole, &format!("\nrecord at {} ", 400 * UNIT));
    held.begun();
    let cut = fs::OpenOptions::new().write(true).open(&image).unwrap();
    cut.set_len((400 * UNIT + 108) as u64).unwrap();
    let (ended, stdout, stderr) = held.drained();
    assert_eq!(
        stderr,
        format!(
            "kestrike-inspect: reading 8 bytes at {} of {image:?}: failed to fill whole buffer\n",
            400 * UNIT + 108
        ),
        "the record at unit 400 keeps its 108 fixed bytes and loses its chunk table"
    );
    assert_eq!(ended, Some(2));
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        whole.lines().take(401).collect::<Vec<_>>(),
        "the image line and the 400 records ahead of the cut one, and no line for it or behind it"
    );
    let _ = fs::remove_dir_all(&dir);
}

mod opened {
    use std::ffi::OsStr;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;
    use std::process::{Command, Output};

    use sha2::{Digest, Sha256};

    use super::{FIXED, Held, UNIT, failing, golden, inspect, many, scan, scratch, status};

    const GOLDEN_SHA256: &str = "5e9b3084c604ac1a3c5d660306225733b2cea51db785ea72e85b42aa0bc047ac";

    fn digits(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    pub(super) fn named(image: &Path, compared: &str) -> String {
        let meta = fs::metadata(image).unwrap();
        let device = meta.dev();
        format!(
            "image {image:?}: regular file, device {}:{} inode {}, {} bytes; {compared}",
            libc::major(device),
            libc::minor(device),
            meta.ino(),
            meta.len()
        )
    }

    fn stated(image: &Path, digest: &str) -> (Option<i32>, String, String) {
        let output = inspect(&[
            "--image".as_ref(),
            image.as_os_str(),
            "--sha256".as_ref(),
            digest.as_ref(),
        ]);
        (
            status(&output),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    #[test]
    fn the_image_line_names_the_opened_file_and_says_whether_a_stated_digest_was_compared() {
        let dir = scratch("opened-digest");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        assert_eq!(
            digits(&golden()),
            GOLDEN_SHA256,
            "premise: the digest `sha256sum` printed for the fixture padded to one unit"
        );
        let plain = scan(&image);
        let stdout = String::from_utf8_lossy(&plain.stdout).into_owned();
        assert_eq!(status(&plain), Some(0), "{stdout}");
        assert_eq!(
            stdout.lines().next(),
            Some(named(&image, "nothing compared").as_str()),
            "with no stated value the line names the opened file and compares nothing"
        );
        let (ended, compared, stderr) = stated(&image, GOLDEN_SHA256);
        assert_eq!(ended, Some(0), "{stderr}");
        assert_eq!(
            compared.lines().next(),
            Some(named(&image, &format!("sha256 {GOLDEN_SHA256} as stated")).as_str())
        );
        assert_eq!(
            compared.lines().skip(1).collect::<Vec<_>>(),
            stdout.lines().skip(1).collect::<Vec<_>>(),
            "the stated digest changes the image line alone"
        );
        assert_eq!(fs::read(&image).unwrap(), golden());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_of_another_digest_ends_2_with_both_digests_ahead_of_every_line() {
        let dir = scratch("opened-other");
        let image = dir.join("other.img");
        let mut bytes = golden();
        bytes[UNIT - 1] ^= 1;
        fs::write(&image, &bytes).unwrap();
        assert_eq!(
            status(&scan(&image)),
            Some(0),
            "premise: the changed padding byte leaves the record valid"
        );
        let (ended, stdout, stderr) = stated(&image, GOLDEN_SHA256);
        assert_eq!(
            stderr,
            format!(
                "kestrike-inspect: {image:?}: the image reads sha256 {} and --sha256 states {GOLDEN_SHA256}\n",
                digits(&bytes)
            )
        );
        assert_eq!(stdout, "", "no line stands ahead of the comparison");
        assert_eq!(ended, Some(2));
        assert_eq!(fs::read(&image).unwrap(), bytes);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_cut_short_ends_2_under_the_whole_image_s_digest() {
        let dir = scratch("opened-cut");
        let whole = golden().repeat(8);
        let cut = &whole[..5 * UNIT];
        let image = dir.join("cut.img");
        fs::write(&image, cut).unwrap();
        let plain = scan(&image);
        let report = String::from_utf8_lossy(&plain.stdout).into_owned();
        assert!(
            status(&plain) == Some(0)
                && report
                    .contains("scanned [0, 20480) read-only: 5 units, 5 records found, 5 valid"),
            "premise: with no stated digest the cut copy gives a complete report at exit 0: {report}"
        );
        let (ended, stdout, stderr) = stated(&image, &digits(&whole));
        assert_eq!(
            stderr,
            format!(
                "kestrike-inspect: {image:?}: the image reads sha256 {} and --sha256 states {}\n",
                digits(cut),
                digits(&whole)
            )
        );
        assert_eq!((ended, stdout.as_str()), (Some(2), ""));
        let _ = fs::remove_dir_all(&dir);
    }

    /// The bytes the digest of a stated `--sha256` asks of its image in one read.
    const DIGEST_READ: usize = 1 << 20;

    /// The scan of `image` under the words `more`, in a child whose reads at the offset `from` or behind it fail
    /// with EIO, as a file system fails the read of a block of a file that it cannot give: the child runs
    /// under a seccomp filter that fails each `pread64` whose offset stands there, and admits its other
    /// calls. The error is that of a child that did not start, a filter that cannot be installed among its
    /// causes.
    fn unread_from(image: &Path, more: &[&str], from: u32) -> std::io::Result<Output> {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command.env_clear().arg("--image").arg(image).args(more);
        // The offset of `pread64` is its fourth argument, whose low word stands at offset 40 of the filter's
        // data.
        // SAFETY: the closure runs in the child between `fork` and `exec`, where `failing` allocates nothing
        // and calls `prctl` alone.
        unsafe {
            command
                .pre_exec(move || failing(libc::SYS_pread64, 40, libc::BPF_JGE, from, libc::EIO));
        }
        command.output()
    }

    /// A read of a stated digest that fails ends the scan as a failed read of a unit does: with status 2 and a
    /// line that names the read's length and offset ahead of the image and the error, and with no line on
    /// standard output. The image is 513 one-unit records, which the digest reads as a mebibyte at 0, a
    /// mebibyte behind it and the last unit; the child's reads at that unit's offset or behind it fail with
    /// EIO. The length and the offset are the third read's, counted from the image's length and the digest's
    /// read size: a line that names the image and the error alone fails the case, and so does one that names
    /// the image's length or a whole read's for the read's own, or the offset behind the failed read for its
    /// own. Under the same filter a scan with no stated digest fails at that offset by a read of its own, of a
    /// header's fixed fields, behind the lines of the 512 records ahead of it: the premise that the filter
    /// fails the reads at that offset and admits each read below it. With no read failing, a stated digest
    /// changes the image's line of the scan and no other byte of its output. Where the child does not start
    /// under its filter the case holds the scan with no failed read alone, and it fails where
    /// `KESTRIKE_REQUIRE_BODY` is set, as a case whose body cannot run does.
    #[test]
    fn a_failed_read_of_a_stated_digest_ends_2_with_a_line_that_names_its_length_and_offset() {
        let dir = scratch("opened-digest-read");
        let image = dir.join("many.img");
        let bytes = [many(), golden()].concat();
        fs::write(&image, &bytes).unwrap();
        let digest = digits(&bytes);

        let plain = scan(&image);
        let report = String::from_utf8_lossy(&plain.stdout).into_owned();
        let (first, rest) = report.split_once('\n').expect("the image's line");
        assert_eq!(
            (first, status(&plain)),
            (named(&image, "nothing compared").as_str(), Some(1)),
            "premise: with no stated digest the scan gives its report at exit 1, the image holding no root \
             block: {report}"
        );
        let (ended, stdout, stderr) = stated(&image, &digest);
        assert_eq!(
            (ended, stdout, stderr.as_str()),
            (
                Some(1),
                format!(
                    "{}\n{rest}",
                    named(&image, &format!("sha256 {digest} as stated"))
                ),
                ""
            ),
            "with no read failing, the stated digest changes the image's line alone"
        );

        let at = bytes.len() / DIGEST_READ * DIGEST_READ;
        let len = bytes.len() - at;
        assert_eq!(
            (at, len),
            (2 * DIGEST_READ, UNIT),
            "premise: the digest's third read is of the image's last unit, behind two whole reads"
        );
        let error = std::io::Error::from_raw_os_error(libc::EIO);
        let unread = |more: &[&str]| unread_from(&image, more, at as u32);
        let by_scan = match unread(&[]) {
            Ok(by_scan) => by_scan,
            Err(error) => {
                let reason = format!("the child did not start under its filter: {error}");
                assert!(
                    std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
                    "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {reason}"
                );
                eprintln!("not run: {reason}");
                let _ = fs::remove_dir_all(&dir);
                return;
            }
        };
        assert_eq!(
            (
                status(&by_scan),
                String::from_utf8_lossy(&by_scan.stderr).into_owned(),
                String::from_utf8_lossy(&by_scan.stdout).lines().count(),
            ),
            (
                Some(2),
                format!("kestrike-inspect: reading {FIXED} bytes at {at} of {image:?}: {error}\n"),
                1 + at / UNIT,
            ),
            "premise: under the filter the scan's own read at the last unit fails with EIO, behind the \
             image's line and the lines of the 512 records ahead of it"
        );
        let by_digest = unread(&["--sha256", &digest])
            .expect("the child started under its filter in the run ahead");
        assert_eq!(
            (
                status(&by_digest),
                String::from_utf8_lossy(&by_digest.stderr).into_owned(),
                by_digest.stdout.as_slice(),
            ),
            (
                Some(2),
                format!("kestrike-inspect: reading {len} bytes at {at} of {image:?}: {error}\n"),
                &b""[..],
            ),
            "the digest's failed read is named by its own length and offset, ahead of every line of the scan"
        );
        assert_eq!(
            fs::read(&image).unwrap(),
            bytes,
            "the image keeps its bytes"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_link_pointed_at_another_image_behind_its_digest_ends_2_and_its_line_names_that_image() {
        let dir = scratch("opened-link");
        let (proven, other) = (dir.join("proven.img"), dir.join("other.img"));
        fs::write(&proven, golden()).unwrap();
        fs::write(&other, golden().repeat(2)).unwrap();
        let link = dir.join("image");
        std::os::unix::fs::symlink("proven.img", &link).unwrap();
        let (ended, stdout, stderr) = stated(&link, GOLDEN_SHA256);
        assert_eq!(
            ended,
            Some(0),
            "premise: the link names the proven image: {stderr}"
        );
        let proven_line = named(&proven, &format!("sha256 {GOLDEN_SHA256} as stated"))
            .replace(&format!("{proven:?}"), &format!("{link:?}"));
        assert_eq!(stdout.lines().next(), Some(proven_line.as_str()));

        fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink("other.img", &link).unwrap();
        let (ended, stdout, stderr) = stated(&link, GOLDEN_SHA256);
        assert_eq!(
            stderr,
            format!(
                "kestrike-inspect: {link:?}: the image reads sha256 {} and --sha256 states {GOLDEN_SHA256}\n",
                digits(&golden().repeat(2))
            ),
            "the digest is of the file the scan opened, whatever the name was proven to be"
        );
        assert_eq!((ended, stdout.as_str()), (Some(2), ""));
        let plain = scan(&link);
        let report = String::from_utf8(plain.stdout).unwrap();
        let other_line =
            named(&other, "nothing compared").replace(&format!("{other:?}"), &format!("{link:?}"));
        assert_eq!(
            report.lines().next(),
            Some(other_line.as_str()),
            "the image line holds the device and inode of the file the link opens"
        );
        assert_ne!(
            fs::metadata(&proven).unwrap().ino(),
            fs::metadata(&other).unwrap().ino()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_grows_behind_its_digest_ends_2_with_both_lengths_and_no_closing_line() {
        let dir = scratch("opened-grows");
        let image = dir.join("many.img");
        let bytes = many();
        fs::write(&image, &bytes).unwrap();
        let digest = digits(&bytes);
        let (ended, whole, stderr) = stated(&image, &digest);
        assert!(
            ended == Some(1) && whole.ends_with("\n") && whole.contains("\nmapper: "),
            "premise: the image at rest gives a complete report, at exit 1 since records fill its root area: {stderr}"
        );
        let args: [&OsStr; 4] = [
            "--image".as_ref(),
            image.as_os_str(),
            "--sha256".as_ref(),
            digest.as_ref(),
        ];
        let mut held = Held::start(&args);
        held.holds(&whole, "\nscanned ");
        held.begun();
        fs::OpenOptions::new()
            .append(true)
            .open(&image)
            .and_then(|mut image| image.write_all(&golden()))
            .unwrap();
        let (ended, stdout, stderr) = held.drained();
        assert_eq!(
            stderr,
            format!(
                "kestrike-inspect: {image:?}: the image's length moved from {} to {} bytes behind its digest\n",
                bytes.len(),
                bytes.len() + UNIT
            )
        );
        assert_eq!(ended, Some(2));
        assert!(
            whole.starts_with(&stdout) && !stdout.contains("\nscanned "),
            "the lines written are the report's first lines, and no closing line follows them"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_rewritten_in_place_behind_its_digest_ends_2_with_no_closing_line() {
        let dir = scratch("opened-rewritten");
        let image = dir.join("many.img");
        let bytes = many();
        fs::write(&image, &bytes).unwrap();
        let digest = digits(&bytes);
        let (ended, whole, stderr) = stated(&image, &digest);
        assert!(
            ended == Some(1) && whole.contains("\nmapper: "),
            "premise: the image at rest gives a complete report: {stderr}"
        );
        let at_open = fs::metadata(&image).unwrap();
        let args: [&OsStr; 4] = [
            "--image".as_ref(),
            image.as_os_str(),
            "--sha256".as_ref(),
            digest.as_ref(),
        ];
        let mut held = Held::start(&args);
        held.holds(&whole, "\nscanned ");
        held.begun();
        let last = (bytes.len() - 1) as u64;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let writer = fs::OpenOptions::new().write(true).open(&image).unwrap();
            std::os::unix::fs::FileExt::write_all_at(&writer, &[1], last).unwrap();
            let now = fs::metadata(&image).unwrap();
            if (now.mtime(), now.mtime_nsec()) != (at_open.mtime(), at_open.mtime_nsec()) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "premise: a rewrite moves the file's modification time"
            );
        }
        assert_eq!(fs::metadata(&image).unwrap().len(), at_open.len());
        let (ended, stdout, stderr) = held.drained();
        assert_eq!(
            stderr,
            format!(
                "kestrike-inspect: {image:?}: the image's modification or change time moved behind its digest\n"
            ),
            "the rewritten byte is padding behind the last record, so every record still reads valid: a \
             scan that holds the length alone reports the stated digest over other bytes"
        );
        assert_eq!(ended, Some(2));
        assert!(
            whole.starts_with(&stdout) && !stdout.contains("\nscanned "),
            "{stdout}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stated_serial_over_a_file_ends_2_with_that_cause() {
        let dir = scratch("opened-serial");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        let output = inspect(&[
            "--image".as_ref(),
            image.as_os_str(),
            "--serial".as_ref(),
            "vol0123456789abcdef0".as_ref(),
        ]);
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!(
                "kestrike-inspect: {image:?}: --serial states a device's serial and the image is a regular file\n"
            )
        );
        assert_eq!(
            (status(&output), output.stdout.as_slice()),
            (Some(2), &b""[..])
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stated_value_outside_its_form_or_given_twice_or_beside_the_other_is_a_usage_error() {
        let dir = scratch("opened-usage");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        let upper = GOLDEN_SHA256.to_uppercase();
        let long = "a".repeat(21);
        let cases: [(&[&str], &str); 12] = [
            (
                &["--sha256", &GOLDEN_SHA256[1..]],
                "--sha256 needs 64 hexadecimal digits in lowercase",
            ),
            (
                &["--sha256", &upper],
                "--sha256 needs 64 hexadecimal digits in lowercase",
            ),
            (&["--sha256"], "--sha256 needs a value"),
            (
                &["--sha256", GOLDEN_SHA256, "--sha256", GOLDEN_SHA256],
                "--sha256 is given twice",
            ),
            (
                &["--serial", ""],
                "--serial needs 1 to 20 printable characters, no space or =",
            ),
            (
                &["--serial", &long],
                "--serial needs 1 to 20 printable characters, no space or =",
            ),
            (
                &["--serial", "vol 0"],
                "--serial needs 1 to 20 printable characters, no space or =",
            ),
            (
                &["--serial", "vol=0"],
                "--serial needs 1 to 20 printable characters, no space or =",
            ),
            (
                &["--serial", "vol0", "--serial", "vol0"],
                "--serial is given twice",
            ),
            (
                &["--serial", "vol0", "--sha256", GOLDEN_SHA256],
                "--serial and --sha256 are given together",
            ),
            (
                &["--sha256", GOLDEN_SHA256, "--range", "0:4096"],
                "--sha256 and --range are given together",
            ),
            (
                &["--range", "0:4096", "--range", "0:4096"],
                "--range is given twice",
            ),
        ];
        for (words, refusal) in cases {
            let mut args: Vec<&OsStr> = vec!["--image".as_ref(), image.as_os_str()];
            args.extend(words.iter().map(OsStr::new));
            let output = inspect(&args);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.starts_with(&format!(
                    "kestrike-inspect: {refusal}; give --image <path> "
                )),
                "{words:?}: {stderr}"
            );
            assert_eq!(
                (status(&output), output.stdout.as_slice()),
                (Some(2), &b""[..]),
                "{words:?}"
            );
        }
        let twice = inspect(&[
            "--image".as_ref(),
            image.as_os_str(),
            "--image".as_ref(),
            image.as_os_str(),
        ]);
        assert!(
            String::from_utf8_lossy(&twice.stderr)
                .starts_with("kestrike-inspect: --image is given twice; give --image <path> "),
            "{twice:?}"
        );
        assert_eq!(status(&twice), Some(2));
        let _ = fs::remove_dir_all(&dir);
    }
}

mod streams {
    use std::ffi::OsStr;
    use std::fs::{self, File, OpenOptions};
    use std::path::Path;
    use std::process::{Command, Output, Stdio};

    use super::{golden, scratch, status};

    fn appending(path: &Path) -> File {
        OpenOptions::new().append(true).open(path).unwrap()
    }

    fn launched(image: &Path, more: &[&str], out: Stdio, err: Stdio) -> Output {
        Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .args(["--image".as_ref(), image.as_os_str()])
            .args(more.iter().map(OsStr::new))
            .stdout(out)
            .stderr(err)
            .output()
            .unwrap()
    }

    fn refusal(stream: &str, image: &Path) -> String {
        format!(
            "kestrike-inspect: {stream} is the image {image:?}: the scan writes no line to its image\n"
        )
    }

    #[test]
    fn a_standard_output_that_is_the_image_ends_2_ahead_of_every_write() {
        let dir = scratch("streams-output");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        fs::hard_link(&image, dir.join("second-name.img")).unwrap();
        let both_ways = || {
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&image)
                .unwrap()
        };
        let cases: [(&str, File); 3] = [
            (
                "opened for reading and writing, as `1<>` opens it",
                both_ways(),
            ),
            ("opened for appending, as `>>` opens it", appending(&image)),
            (
                "opened by another name of the same inode",
                appending(&dir.join("second-name.img")),
            ),
        ];
        for (name, out) in cases {
            let output = launched(&image, &[], out.into(), Stdio::piped());
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                refusal("standard output", &image),
                "{name}"
            );
            assert_eq!(status(&output), Some(2), "{name}");
            assert_eq!(
                fs::read(&image).unwrap(),
                golden(),
                "{name}: the image keeps its bytes and its length"
            );
        }
        let report = dir.join("report");
        let beside = launched(
            &image,
            &[],
            File::create(&report).unwrap().into(),
            Stdio::piped(),
        );
        assert_eq!(
            status(&beside),
            Some(0),
            "a report sent to a file beside the image is written: {beside:?}"
        );
        assert!(fs::read_to_string(&report).unwrap().starts_with("image "));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_standard_error_that_is_the_image_ends_2_with_its_line_on_standard_output() {
        let dir = scratch("streams-error");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        for words in [&[][..], &["--bogus"][..], &["--range", "0:1:2"][..]] {
            let output = launched(&image, words, Stdio::piped(), appending(&image).into());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                refusal("standard error", &image),
                "{words:?}: the line goes to the stream that is not the image"
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
            assert_eq!(
                fs::read(&image).unwrap(),
                golden(),
                "{words:?}: no line reached the image, a refused word's among them"
            );
        }
        let other = dir.join("other.img");
        fs::write(&other, golden()).unwrap();
        let ahead: [&[&OsStr]; 2] = [
            &["--bogus".as_ref(), "--image".as_ref(), image.as_os_str()],
            &[
                "--image".as_ref(),
                other.as_os_str(),
                "--image".as_ref(),
                image.as_os_str(),
            ],
        ];
        for words in ahead {
            let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
                .env_clear()
                .args(words)
                .stdout(Stdio::piped())
                .stderr(appending(&image))
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                refusal("standard error", &image),
                "{words:?}: a word behind `--image` in any place of a refused command line is held"
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
            assert_eq!(fs::read(&image).unwrap(), golden(), "{words:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_scanned_image_is_the_word_behind_an_image_word_in_a_name_s_place() {
        let dir = scratch("streams-place");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .current_dir(&dir)
            .args(["--serial", "--image", "--image", "golden.img"])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "kestrike-inspect: \"golden.img\": --serial states a device's serial and the image is a regular file\n",
            "the first `--image` is the value of `--serial`: a scan that takes the word behind it opens a \
             file named `--image`"
        );
        assert_eq!(status(&output), Some(2));
        let held = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .args([
                "--serial".as_ref(),
                "--image".as_ref(),
                "--image".as_ref(),
                image.as_os_str(),
            ])
            .stdout(Stdio::piped())
            .stderr(appending(&image))
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&held.stdout),
            refusal("standard error", &image)
        );
        assert_eq!(status(&held), Some(2));
        let misplaced = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
            .env_clear()
            .args([
                "--range".as_ref(),
                "--image".as_ref(),
                image.as_os_str(),
                "0:4096".as_ref(),
            ])
            .output()
            .unwrap();
        assert!(
            String::from_utf8_lossy(&misplaced.stderr).contains("; give --image <path> "),
            "{misplaced:?}"
        );
        assert_eq!(
            (status(&misplaced), misplaced.stdout.as_slice()),
            (Some(2), &b""[..]),
            "`--image` in the place of the range's value is no image word: a scan that takes the word \
             behind it reports the file under the range `0:4096`"
        );
        assert_eq!(fs::read(&image).unwrap(), golden());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_named_images_on_the_two_streams_take_no_line_either_way() {
        let dir = scratch("streams-two-images");
        let (first, second) = (dir.join("first.img"), dir.join("second.img"));
        fs::write(&first, golden()).unwrap();
        fs::write(&second, golden()).unwrap();
        for (out, err) in [(&first, &second), (&second, &first)] {
            let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
                .env_clear()
                .args([
                    "--image".as_ref(),
                    first.as_os_str(),
                    "--image".as_ref(),
                    second.as_os_str(),
                ])
                .stdout(appending(out))
                .stderr(appending(err))
                .output()
                .unwrap();
            assert_eq!(status(&output), Some(2));
            assert_eq!(
                (fs::read(&first).unwrap(), fs::read(&second).unwrap()),
                (golden(), golden()),
                "each stream is one of the two named images, so the refusal has no stream: a guard that \
                 compares one image at a time writes the line for the first into the second"
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stream_that_is_an_image_the_scan_cannot_open_takes_no_line() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("streams-unopened");
        let image = dir.join("write-only.img");
        fs::write(&image, golden()).unwrap();
        fs::set_permissions(&image, fs::Permissions::from_mode(0o200)).unwrap();
        // SAFETY: `geteuid` has no caller-side safety preconditions.
        let privileged = unsafe { libc::geteuid() } == 0;
        assert!(
            fs::File::open(&image).is_err() || privileged,
            "premise: a user without the capability to pass file modes cannot open the image for reading"
        );
        for words in [&[][..], &["--bogus"][..]] {
            let output = launched(&image, words, Stdio::piped(), appending(&image).into());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                refusal("standard error", &image),
                "{words:?}: an image the caller may write and not read is held by its name's device \
                 and inode"
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
        }
        fs::set_permissions(&image, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            fs::read(&image).unwrap(),
            golden(),
            "neither the refusal of the open nor a usage line reached the image"
        );

        let locked = dir.join("locked");
        fs::create_dir(&locked).unwrap();
        let inside = locked.join("inside.img");
        fs::write(&inside, golden()).unwrap();
        let err = appending(&inside);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let unread = fs::metadata(&inside).is_err();
        let output = launched(&inside, &[], Stdio::piped(), err.into());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let expected = match unread {
            true => format!(
                "kestrike-inspect: standard error is a file that could not be compared with the image \
                 {inside:?}: the scan writes no line to it\n"
            ),
            false => refusal("standard error", &inside),
        };
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "a name whose lookup is refused names an image the scan cannot tell from a file stream"
        );
        assert_eq!(status(&output), Some(2));
        assert_eq!(fs::read(&inside).unwrap(), golden());

        let absent = dir.join("absent.img");
        let report = dir.join("errors");
        let output = launched(
            &absent,
            &[],
            Stdio::piped(),
            fs::File::create(&report).unwrap().into(),
        );
        assert_eq!(status(&output), Some(2));
        assert!(
            fs::read_to_string(&report)
                .unwrap()
                .starts_with(&format!("kestrike-inspect: opening {absent:?}: ")),
            "a name that names no file is no stream: the refusal of its open is written"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_answer_is_held_from_a_stream_that_is_the_image() {
        let dir = scratch("streams-version");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        let premise = launched(&image, &["--serial", "-V"], Stdio::piped(), Stdio::piped());
        assert!(
            String::from_utf8_lossy(&premise.stdout).starts_with("kestrike-inspect "),
            "premise: `-V` in a value's place answers the version: {premise:?}"
        );
        for words in [&["--serial", "-V"][..], &["--version"][..]] {
            let output = launched(&image, words, appending(&image).into(), Stdio::piped());
            assert_eq!(
                String::from_utf8_lossy(&output.stderr),
                refusal("standard output", &image),
                "{words:?}"
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
            let output = launched(&image, words, Stdio::piped(), appending(&image).into());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                refusal("standard error", &image),
                "{words:?}: the answer's complaint of an unrecorded revision stays out of the image"
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
            assert_eq!(fs::read(&image).unwrap(), golden(), "{words:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_standard_streams_that_are_the_image_end_2_with_no_line() {
        let dir = scratch("streams-both");
        let image = dir.join("golden.img");
        fs::write(&image, golden()).unwrap();
        for words in [&[][..], &["--bogus"][..]] {
            let output = launched(
                &image,
                words,
                appending(&image).into(),
                appending(&image).into(),
            );
            assert_eq!(status(&output), Some(2), "{words:?}");
            assert_eq!(
                fs::read(&image).unwrap(),
                golden(),
                "{words:?}: neither stream took a line"
            );
        }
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
    let dir = state_dir("bind-record");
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
    let usage = "give bind-record --state-dir <dir> --address <pci> with --volume <id> [--eni <id>], or with --eni <id> alone";
    for (words, said) in [
        (
            &["--state-dir", "/run/kestrike", "--volume", volume][..],
            "--state-dir and --address are required",
        ),
        (
            &["--state-dir", "/run/kestrike", "--address", "0000:00:1f.0"],
            "--volume or --eni is required",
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

mod format_words {
    use std::ffi::OsStr;
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Stdio};

    use kestrike::failover::rollout::{Family, FormatSet};
    use kestrike::version::{Declared, SET_BYTES};
    use sha2::Digest;

    use super::{ended, fifo, inspect, limit_s_signal, limited, scratch, status, version};

    const CENSUS: &str = "family=Census reads=1-1 writes=1-1\n";
    const PROBE: &str = "family=Probe reads=1-1 writes=1-1\n";
    const SET: &str = "give format-set
  prints format-set=<form>, then executable-sha256= with the SHA-256 of the regular file at /proc/self/exe, which on the kernel's own /proc is the file the kernel started, the kestrike-inspect executable where the program is started by its path, then one line for each format family of this build: family=<name> reads=<low>-<high> writes=<low>-<high>
  the digest is of that file alone: a release lists a set under the digest of the executable that seals a host's report
  exit 0: the set is printed
  exit 2: an argument, an executable that cannot be read or a set that cannot be written";
    const COMPARE: &str = "give format-compare --present <file> --target <file> [--command start|rollback]
  each file holds one set as format-set prints it, and each row is read by its family's name
  --command names the direction the answer is for, start where it is not given, and for a command that names a gate's installed release it is the word of the command that installed that release: in the Link family a start needs the target to read every version the present build writes, and a rollback needs the present build to read every version the target writes
  exit 0: compatible: in every other family each of the two builds reads every version the other writes, and the Link family reads as the command needs; the word compares neither TakeoverFence nor WaveGrade, which a gate compares with its own build
  exit 1: incompatible, with the first family that fails: PresentReads where the present build does not read a version the target writes, TargetReads where the target does not read a version the present build writes
  exit 2: an argument, a file that cannot be read, a file that is no set of this build's form with each family of this build once, or an answer that cannot be written";

    fn plain() -> String {
        let mut text = format!("format-set=1\nexecutable-sha256={}\n", "ab".repeat(32));
        for family in Family::ALL {
            text.push_str(&format!("family={family:?} reads=1-1 writes=1-1\n"));
        }
        text
    }

    fn words<'a>(present: &'a Path, target: &'a Path) -> [&'a OsStr; 5] {
        [
            "format-compare".as_ref(),
            "--present".as_ref(),
            present.as_os_str(),
            "--target".as_ref(),
            target.as_os_str(),
        ]
    }

    fn plan_words(keys: &str) -> [&OsStr; 7] {
        [
            "plan".as_ref(),
            "--volume-bytes".as_ref(),
            "1073741824".as_ref(),
            "--keys-max".as_ref(),
            keys.as_ref(),
            "--object-bytes".as_ref(),
            "4096".as_ref(),
        ]
    }

    fn compared(dir: &Path, present: &str, target: &str) -> (Option<i32>, String, String) {
        commanded(dir, present, target, None)
    }

    fn commanded(
        dir: &Path,
        present: &str,
        target: &str,
        command: Option<&str>,
    ) -> (Option<i32>, String, String) {
        let (old, new) = (dir.join("present.set"), dir.join("target.set"));
        fs::write(&old, present).unwrap();
        fs::write(&new, target).unwrap();
        let mut args = words(&old, &new).to_vec();
        if let Some(command) = command {
            args.extend(["--command".as_ref(), OsStr::new(command)]);
        }
        let output = inspect(&args);
        (
            status(&output),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn refusal(name: &str, path: &Path, said: &str) -> String {
        format!("kestrike-inspect: format-compare: {name} {path:?}: {said}\n")
    }

    #[test]
    fn format_set_prints_the_digest_of_the_inspector_s_file_and_a_row_for_each_family_of_this_build()
     {
        let printed = inspect(&["format-set".as_ref()]);
        assert_eq!(String::from_utf8_lossy(&printed.stderr), "");
        assert_eq!(status(&printed), Some(0));
        let file = fs::read(env!("CARGO_BIN_EXE_kestrike-inspect")).unwrap();
        let digest: [u8; 32] = sha2::Sha256::digest(&file).into();
        let digits: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut expected = format!("format-set=1\nexecutable-sha256={digits}\n");
        for family in Family::ALL {
            expected.push_str(&version::both(family));
            expected.push('\n');
        }
        let text = String::from_utf8(printed.stdout).unwrap();
        assert_eq!(text, expected);
        let set = FormatSet::current();
        assert_eq!(Declared::read(&text), Ok(Declared { digest, set }));
        let refused = inspect(&["format-set".as_ref(), "--digest".as_ref()]);
        assert_eq!(status(&refused), Some(2));
        assert_eq!(refused.stdout, b"");
        assert_eq!(
            String::from_utf8_lossy(&refused.stderr),
            format!("kestrike-inspect: format-set: unknown argument --digest; {SET}\n")
        );
    }

    #[test]
    fn format_compare_ends_0_for_two_sets_that_each_read_every_version_the_other_writes() {
        let dir = scratch("format-compatible");
        let wide = plain().replace(CENSUS, "family=Census reads=1-2 writes=1-1\n");
        let ahead = (plain().replace(CENSUS, "family=Census reads=1-2 writes=2-2\n"))
            .replace(&"ab".repeat(32), &"cd".repeat(32));
        assert_ne!(wide.lines().nth(1), ahead.lines().nth(1));
        let own = String::from_utf8(inspect(&["format-set".as_ref()]).stdout).unwrap();
        for (present, target) in [(&wide, &ahead), (&ahead, &wide), (&own, &own)] {
            assert_eq!(
                compared(&dir, present, target),
                (Some(0), "compatible\n".to_owned(), String::new())
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_passes_a_link_row_read_one_way_for_the_command_whose_agent_reads_it() {
        const LINK: &str = "family=Link reads=1-1 writes=1-1\n";
        let dir = scratch("format-link");
        let (old, new) = (dir.join("old.set"), dir.join("new.set"));
        fs::write(&old, plain()).unwrap();
        let ahead = plain().replace(LINK, "family=Link reads=1-2 writes=2-2\n");
        assert_ne!(ahead, plain());
        fs::write(&new, ahead).unwrap();
        let ok = (Some(0), "compatible\n".to_owned());
        let no = |side: &str| (Some(1), format!("incompatible refusal={side}(Link)\n"));
        for (present, target, command, expected) in [
            (&old, &new, None, ok.clone()),
            (&old, &new, Some("start"), ok.clone()),
            (&new, &old, Some("rollback"), ok),
            (&new, &old, None, no("TargetReads")),
            (&new, &old, Some("start"), no("TargetReads")),
            (&old, &new, Some("rollback"), no("PresentReads")),
        ] {
            let mut args = words(present, target).to_vec();
            if let Some(command) = command {
                args.extend(["--command".as_ref(), OsStr::new(command)]);
            }
            let output = inspect(&args);
            assert_eq!(String::from_utf8_lossy(&output.stderr), "", "{args:?}");
            let ended = status(&output);
            let said = String::from_utf8(output.stdout).unwrap();
            assert_eq!((ended, said), expected, "{args:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_ends_1_with_the_first_family_in_the_build_s_order_and_the_side_that_cannot_read()
     {
        let dir = scratch("format-refused");
        let old = plain();
        let new = old.replace(CENSUS, "family=Census reads=1-2 writes=2-2\n");
        let said = |refusal: &str| {
            let answer = format!("incompatible refusal={refusal}(Census)\n");
            (Some(1), answer, String::new())
        };
        assert_eq!(compared(&dir, &old, &new), said("PresentReads"));
        assert_eq!(compared(&dir, &new, &old), said("TargetReads"));
        let both = (new.replace(PROBE, "family=Probe reads=2-2 writes=2-2\n"))
            .replace(&"ab".repeat(32), &"cd".repeat(32));
        assert_ne!(old.lines().nth(1), both.lines().nth(1));
        let mut lines: Vec<&str> = both.lines().collect();
        lines[2..].reverse();
        assert_eq!(lines[2], "family=SuffixBound reads=1-1 writes=1-1");
        assert_eq!(lines[3], "family=SuffixRun reads=1-1 writes=1-1");
        assert_eq!(lines[8], "family=Probe reads=2-2 writes=2-2");
        let reversed = format!("{}\n", lines.join("\n"));
        assert_eq!(compared(&dir, &old, &reversed), said("PresentReads"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_refuses_a_set_with_no_generation_wait_row_and_one_whose_window_this_build_s_wait_does_not_cover()
     {
        let family = Family::GenerationWait;
        let wait = format!("{}\n", version::both(family));
        let (low, high) = FormatSet::current().versions(family).reads;
        let above = high + 1;
        let dir = scratch("format-wait");
        let own = String::from_utf8(inspect(&["format-set".as_ref()]).stdout).unwrap();
        assert_eq!(own.matches(&wait).count(), 1, "this build's own row");
        let rowless = own.replace(&wait, "");
        let later = format!("family=GenerationWait reads={low}-{above} writes={above}-{above}\n");
        let ahead = own.replace(&wait, &later);
        let written = FormatSet::current().versions(family).writes;
        let wider = own.replace(
            &wait,
            &format!(
                "family=GenerationWait reads={low}-{above} writes={}-{}\n",
                written.0, written.1
            ),
        );
        for (present, target) in [(&wider, &ahead), (&ahead, &wider)] {
            assert_eq!(
                compared(&dir, present, target),
                (Some(0), "compatible\n".to_owned(), String::new())
            );
        }
        let (old, new) = (dir.join("present.set"), dir.join("target.set"));
        let missing = "the family GenerationWait is missing";
        let unread = |side: &str| {
            let answer = format!("incompatible refusal={side}(GenerationWait)\n");
            (Some(1), answer, String::new())
        };
        let unset =
            |name: &str, path: &Path| (Some(2), String::new(), refusal(name, path, missing));
        for command in [None, Some("start"), Some("rollback")] {
            for (present, target, expected) in [
                (&own, &rowless, unset("--target", &new)),
                (&rowless, &own, unset("--present", &old)),
                (&own, &ahead, unread("PresentReads")),
                (&ahead, &own, unread("TargetReads")),
            ] {
                let read = commanded(&dir, present, target, command);
                assert_eq!(read, expected, "{command:?}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_refuses_a_set_with_no_suffix_bound_row_and_a_build_that_reads_bound_1_beside_a_writer_of_2()
     {
        const OLDER: &str = "family=SuffixBound reads=1-1 writes=1-1\n";
        const READER: &str = "family=SuffixBound reads=1-2 writes=1-1\n";
        const WRITER: &str = "family=SuffixBound reads=1-2 writes=2-2\n";
        let dir = scratch("format-bound");
        let own = String::from_utf8(inspect(&["format-set".as_ref()]).stdout).unwrap();
        assert_eq!(own.matches(WRITER).count(), 1, "this build's own row");
        let older = plain();
        assert_eq!(older.matches(OLDER).count(), 1);
        let (reader, writer) = (older.replace(OLDER, READER), older.replace(OLDER, WRITER));
        let rowless = older.replace(OLDER, "");
        let passed = (Some(0), "compatible\n".to_owned(), String::new());
        let unread = |side: &str| {
            let answer = format!("incompatible refusal={side}(SuffixBound)\n");
            (Some(1), answer, String::new())
        };
        let (old, new) = (dir.join("present.set"), dir.join("target.set"));
        let missing = "the family SuffixBound is missing";
        let unset =
            |name: &str, path: &Path| (Some(2), String::new(), refusal(name, path, missing));
        for command in [None, Some("start"), Some("rollback")] {
            for (present, target, expected) in [
                (&older, &reader, passed.clone()),
                (&reader, &older, passed.clone()),
                (&reader, &writer, passed.clone()),
                (&writer, &reader, passed.clone()),
                (&older, &writer, unread("PresentReads")),
                (&writer, &older, unread("TargetReads")),
                (&reader, &rowless, unset("--target", &new)),
                (&rowless, &reader, unset("--present", &old)),
            ] {
                let read = commanded(&dir, present, target, command);
                assert_eq!(read, expected, "{command:?}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_ends_2_and_names_the_family_or_the_line_of_a_file_that_is_no_set_of_this_build()
     {
        let dir = scratch("format-malformed");
        let whole = plain();
        let census = |row: &str| whole.replace(CENSUS, row);
        // A row of another family than the rows of `Census` below, with reads that run high to low: a
        // sentence that named one family whatever the refused row would name the wrong one here.
        let receipt = whole.replace(
            "family=Receipt reads=1-1 writes=1-1\n",
            "family=Receipt reads=2-1 writes=1-1\n",
        );
        assert_ne!(receipt, whole, "premise: the Receipt row is changed");
        for (text, said) in [
            (
                census("family=Status reads=1-1 writes=1-1\n"),
                "the family \"Status\" is none of this build's",
            ),
            (format!("{whole}{CENSUS}"), "the family Census stands twice"),
            (census(""), "the family Census is missing"),
            (
                whole.replacen("format-set=1", "format-set=2", 1),
                "the first line is \"format-set=2\", where a set of form 1 opens with format-set=1",
            ),
            (
                whole.strip_suffix('\n').unwrap().to_owned(),
                "the text does not end in a line feed",
            ),
            (
                whole.replacen("=ab", "=AB", 1),
                "the second line is no executable-sha256= with 64 lowercase hexadecimal digits",
            ),
            (
                census("family=Census reads=1-1 writes=01-1\n"),
                "line 6 is no family=<name> reads=<low>-<high> writes=<low>-<high>",
            ),
            (
                census("family=Census reads=1-1 writes=1-2\n"),
                "the family Census is no row of a set: a row's ranges run low to high, and its reads hold every \
                 version it writes",
            ),
            (
                receipt,
                "the family Receipt is no row of a set: a row's ranges run low to high, and its reads hold every \
                 version it writes",
            ),
        ] {
            let (present, target) = (dir.join("present.set"), dir.join("target.set"));
            assert_eq!(
                compared(&dir, &text, &whole),
                (Some(2), String::new(), refusal("--present", &present, said))
            );
            assert_eq!(
                compared(&dir, &whole, &text),
                (Some(2), String::new(), refusal("--target", &target, said))
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_ends_2_for_a_path_that_gives_no_set_s_text_and_waits_for_no_writer_of_a_fifo()
    {
        let dir = scratch("format-unread");
        let whole = dir.join("whole.set");
        fs::write(&whole, plain()).unwrap();
        let absent = dir.join("absent.set");
        let long = dir.join("long.set");
        fs::write(&long, vec![b'a'; usize::try_from(SET_BYTES).unwrap() + 1]).unwrap();
        let outside = dir.join("outside.set");
        fs::write(&outside, b"format-set=1\n\xff\n").unwrap();
        let pipe = dir.join("fifo.set");
        fifo(&pipe);
        for (path, said) in [
            (&absent, "No such file or directory (os error 2)"),
            (&dir, "not a regular file"),
            (&pipe, "not a regular file"),
            (&long, "longer than 65536 bytes"),
            (&outside, "invalid utf-8 sequence of 1 bytes from index 13"),
        ] {
            for (name, present, target) in [("--present", path, &whole), ("--target", &whole, path)]
            {
                let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
                command
                    .env_clear()
                    .args(words(present, target))
                    .stdin(Stdio::null());
                let output = ended(command).unwrap();
                assert_eq!(
                    String::from_utf8_lossy(&output.stderr),
                    refusal(name, path, said)
                );
                assert_eq!(status(&output), Some(2), "{name} {path:?}");
                assert_eq!(output.stdout, b"", "{name} {path:?}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_compare_refuses_a_command_line_outside_its_form_with_its_usage() {
        for (words, said) in [
            (
                &["format-compare"][..],
                "--present and --target are required",
            ),
            (
                &["format-compare", "--target", "a"],
                "--present and --target are required",
            ),
            (
                &["format-compare", "--present", "a"],
                "--present and --target are required",
            ),
            (
                &["format-compare", "--present", "a", "--present", "b"],
                "--present is given twice",
            ),
            (
                &["format-compare", "--present", "a", "--target"],
                "--target needs a value",
            ),
            (&["format-compare", "a", "b"], "unknown argument a"),
            (
                &[
                    "format-compare",
                    "--present",
                    "a",
                    "--target",
                    "b",
                    "--command",
                    "resume",
                ],
                "--command takes start or rollback",
            ),
        ] {
            let args: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            let refused = inspect(&args);
            assert_eq!(status(&refused), Some(2), "{words:?}");
            assert_eq!(refused.stdout, b"", "{words:?}");
            assert_eq!(
                String::from_utf8_lossy(&refused.stderr),
                format!("kestrike-inspect: format-compare: {said}; {COMPARE}\n")
            );
        }
    }

    #[test]
    fn an_answer_that_standard_output_refuses_ends_2_and_names_the_write() {
        let dir = scratch("format-full");
        let whole = dir.join("whole.set");
        fs::write(&whole, plain()).unwrap();
        let ahead = dir.join("ahead.set");
        fs::write(
            &ahead,
            plain().replace(CENSUS, "family=Census reads=2-2 writes=2-2\n"),
        )
        .unwrap();
        let refused = inspect(&words(&whole, &ahead));
        assert_eq!(status(&refused), Some(1), "premise: the pair is refused");
        let (compare, refuse) = (words(&whole, &whole), words(&whole, &ahead));
        let (planned, unplanned) = (plan_words("1024"), plan_words("4294967296"));
        let premises = [&planned, &unplanned].map(|words| status(&inspect(words)));
        assert_eq!(
            premises,
            [Some(0), Some(1)],
            "premise: a plan and a refusal"
        );
        let full = || fs::OpenOptions::new().write(true).open("/dev/full");
        let read_only = || fs::File::open("/dev/null");
        let streams: [(&dyn Fn() -> std::io::Result<fs::File>, &str); 2] = [
            (&full, "No space left on device (os error 28)"),
            (&read_only, "Bad file descriptor (os error 9)"),
        ];
        for (word, args) in [
            ("format-set", &["format-set".as_ref()][..]),
            ("format-compare", &compare[..]),
            ("format-compare", &refuse[..]),
            ("plan", &planned[..]),
            ("plan", &unplanned[..]),
        ] {
            for (stream, cause) in streams {
                let out = stream().expect("premise: the stream opens");
                let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
                    .env_clear()
                    .args(args)
                    .stdout(out)
                    .output()
                    .unwrap();
                assert_eq!(
                    String::from_utf8_lossy(&output.stderr),
                    format!("kestrike-inspect: {word}: writing the answer: {cause}\n"),
                    "{args:?}"
                );
                assert_eq!(status(&output), Some(2), "{args:?}: {cause}");
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_at_the_file_size_limit_ends_2_and_not_by_the_limit_s_signal() {
        let dir = scratch("format-limit");
        let whole = dir.join("whole.set");
        fs::write(&whole, plain()).unwrap();
        let ahead = dir.join("ahead.set");
        fs::write(
            &ahead,
            plain().replace(CENSUS, "family=Census reads=2-2 writes=2-2\n"),
        )
        .unwrap();
        let taken = dir.join("taken");
        let created = || fs::File::create(&taken).unwrap();
        assert_eq!(
            limit_s_signal(created()),
            Some(libc::SIGXFSZ),
            "premise: a write at the limit ends a process by the limit's signal"
        );
        let command = |args: &[&OsStr]| {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command.args(args).stdin(Stdio::null());
            command
        };
        let (compare, refuse) = (words(&whole, &whole), words(&whole, &ahead));
        let (planned, unplanned) = (plan_words("1024"), plan_words("4294967296"));
        for (word, args, ends) in [
            ("format-set", &["format-set".as_ref()][..], 0),
            ("format-compare", &compare[..], 0),
            ("format-compare", &refuse[..], 1),
            ("plan", &planned[..], 0),
            ("plan", &unplanned[..], 1),
        ] {
            let free = inspect(args);
            assert_eq!(status(&free), Some(ends), "premise: {args:?}");
            let answer = free.stdout;
            for limit in [0, answer.len() - 1] {
                let output = limited(command(args).stdout(created()), limit as u64);
                assert_eq!(
                    String::from_utf8_lossy(&output.stderr),
                    format!(
                        "kestrike-inspect: {word}: writing the answer: File too large (os error 27)\n"
                    ),
                    "{args:?} at {limit}"
                );
                assert_eq!(status(&output), Some(2), "{args:?} at {limit}");
                assert_eq!(
                    fs::read(&taken).unwrap(),
                    answer[..limit],
                    "{args:?} at {limit}"
                );
            }
        }
        for refused in [
            &["format-set", "--digest"][..],
            &["format-compare"],
            &["plan"],
        ] {
            let args: Vec<&OsStr> = refused.iter().map(OsStr::new).collect();
            let free = inspect(&args);
            assert_eq!(status(&free), Some(2), "premise: {refused:?}");
            assert!(!free.stderr.is_empty(), "premise: {refused:?}");
            let output = limited(command(&args).stderr(created()), 0);
            assert_eq!(status(&output), Some(2), "{refused:?}: {output:?}");
            assert_eq!(output.stdout, b"", "{refused:?}");
            assert_eq!(fs::read(&taken).unwrap(), b"", "{refused:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }
}

mod plan_word {
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use kestrike::bind::{DeviceKind, Mappings, Marks, NvmeBinding, WcManifest};
    use kestrike::host::plan::sizing::Sizing;

    use super::{inspect, scratch, status};

    const PLAN: &str = "give plan --config <file> [--layout <words> | --owner <k>], or plan --volume-bytes <n> --keys-max <n> --object-bytes <n> [--engine-bytes <n>] [--kind <ebs|nvme|hdd>] [--volume-iops <n> --volume-bytes-per-sec <n>] [--layout <words>]
  each value is a decimal count with no sign and no leading zero, as an owner's configuration holds it under volume_bytes, keys_max, object_bytes, engine_bytes, volume_iops and volume_bytes_per_sec; without --engine-bytes the plan takes 268435456, the value of a configuration that omits the key, and on nvme and hdd the bytes of the tables of shared tail pages beside it; the two rates are given together or not at all, and without them the plan is of a configuration that omits both keys
  --kind is the kind that the mappings of the owner's host record of its device; without it the plan is of kind ebs; with nvme or hdd it is the plan of an owner's start on that kind, which takes neither rate, so a rate beside it is refused by both keys, as at a start
  --layout is the layout of a volume that stands, in the words of the line layout: that kestrike-record prints of its volume record, as one quoted argument, units <n> slots <n> slot_units <n> entries <n>; the plan is then the one that a start with these values makes over that volume, by its record, and values under which no start lays that volume out are refused as the start refuses them; the start also holds the volume's name and the shard's reach to its device, which the option does not see; without it the plan is of a start over a new volume and says nothing of one that stands
  builds the start plan of the values with no device, store or port, and prints a first line, sizing, with the values and the kind where it is given
  every other key of an owner's configuration is held at the values of an owner of one client, with a registrant_max of 8 and a report_deadline_us of 100000, either of which can move the arena's pages, and a plan of kind ebs with no --layout is of a volume with no mapped device: exit 0 judges these values for the planned kind alone
  for a sizing the plan admits, six lines follow: layout, with units, slots, slot_units and entries of the volume record's layout and its delta_blocks; engine, with charge_bytes, the engine bytes of the storage and its index ahead of the places that keep records' last bytes, budget_bytes, their limit, which is engine_bytes, kept_places, the object slots of an ebs or nvme owner that such a place backs, and tails_lack_bytes, the bytes by which engine_bytes falls short of the tables of shared tail pages, 0 where no figure is known, and - where the plan has the tables or its kind asks for none: a volume with an object on such a page refuses a start whose plan lacks them; budgets, with start_bytes, the most a start charges, headroom_bytes, the most a capture pass charges, and sum_bytes, the two with engine_bytes, which an owner's start holds its host's available memory to; rest, with objects, the most objects that rest while maintenance can evict, placed_bytes, the bytes of each with its metadata, which is the largest object the storage places, and fills_a_second, the fills a second whose removals the free slots of a full table hold for 132 ms, three calls of a store of 44 ms; journal, with the journal blocks a second that a volume of each kind and these keys carries over a full table, by its passes' unit commands alone, one pass behind another, and beside --layout with the count of the recorded volume alone; arena, with pages, the huge pages that the owner's arena maps, page_bytes, the bytes of each, and bytes, those of all of them; with kind hdd a seventh line, queue, follows, with open_writes, the most writes that the owner holds open at its device, and open_writes_at_64_entries, that count on a host whose EBS controller gives a queue pair 64 entries, where a large read leaves in parts and each write as one command
  the owner's process takes more of its host's pool than the arena's pages: the native libraries take a share of their own, which is read at a start and is no figure of the plan; step 9 of docs/runbooks/failover/RB-activation.md names the line in which a start prints how far the free pages fell over the arena and that share together
  for a sizing the plan refuses, one line follows: the plan's refusal, which names the keys
  --config stands with one of --layout and --owner or by itself and takes an owner's configuration file; its plan is of the device that the mappings file of the configuration's state directory records, at the configuration's rates, and holds each key of the file, its clients among them; a file that names several owners is refused without --owner, and that refusal is no verdict on their starts; one line is printed: shape=, one JSON object of the bounds that the plan asks of its volume, under the names an owner's own line shape= has, then kind=, body_check_threads=, the checking threads that the plan asks, and tails_lack_bytes=, as on the line engine; an owner whose driver keeps fewer commands runs lower bounds than these; for a device of kind hdd open_writes_at_64_entries= ends the line, the open writes of a start whose controller gives a queue pair 64 entries
  --owner is the number of one owner of a configuration that states several, from 0, the number in the name of its state directory, owner.<k>; the plan is then of a start of that owner over a new range of the device, and range=, base_bytes= and length_bytes= end the line, the range's name, by which the owner's start names what it serves, and its bytes of the device; a configuration of one owner is refused with it
  exit 0 with --config and no --layout is the word of a plan over a new volume or a new range; with --layout the plan is held to the layout that the option states and to no other record of the volume; it asks neither the build's gate nor the host for its processors, its pages and its table of budgets, and it reads no key file, so a client or a PUT grant whose principal has no key or is no client is not seen; each of them can refuse the start
  exit 0: the plan's figures are printed
  exit 1: the plan refuses the values
  exit 2: an argument, a configuration that cannot be read, a mappings file that cannot be read or names no volume, or an answer that cannot be written; standard error names the cause where it can be written";

    fn run(words: &[&OsStr]) -> (Option<i32>, String, String) {
        let output = inspect(&[&[OsStr::new("plan")], words].concat());
        (
            status(&output),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn plan(volume: &str, keys: &str, object: &str) -> (Option<i32>, String, String) {
        let words = [
            "--volume-bytes",
            volume,
            "--keys-max",
            keys,
            "--object-bytes",
            object,
        ];
        run(&words.map(OsStr::new))
    }

    fn keyed(sizing: [&str; 3], engine: &str) -> (Option<i32>, String, String) {
        let words = [
            "--engine-bytes",
            engine,
            "--volume-bytes",
            sizing[0],
            "--keys-max",
            sizing[1],
            "--object-bytes",
            sizing[2],
        ];
        run(&words.map(OsStr::new))
    }

    fn rated(sizing: [&str; 3], rates: [&str; 2]) -> (Option<i32>, String, String) {
        let words = [
            "--volume-bytes",
            sizing[0],
            "--keys-max",
            sizing[1],
            "--object-bytes",
            sizing[2],
            "--volume-iops",
            rates[0],
            "--volume-bytes-per-sec",
            rates[1],
        ];
        run(&words.map(OsStr::new))
    }

    fn charge(volume: u64, keys: u64, object: u64) -> usize {
        let sizing = Sizing::of(volume, keys, object, 1 << 28, None);
        sizing.expect("the sizing plans").engine_charge
    }

    #[test]
    fn plan_prints_the_layout_the_engine_charge_and_the_objects_at_rest_of_an_admitted_sizing() {
        let one_extent = format!(
            "sizing volume_bytes=1073741824 keys_max=1024 object_bytes=253888 engine_bytes=268435456\n\
             layout units=4228 slots=4 slot_units=30 entries=1156 delta_blocks=4099\n\
             engine charge_bytes={} budget_bytes=268435456 kept_places=1156 tails_lack_bytes=-\n\
             budgets start_bytes=1073741824 headroom_bytes=1073741824 sum_bytes=2415919104\n\
             rest objects=1024 placed_bytes=253952 fills_a_second=1000\n\
             journal ebs_blocks_a_second={} nvme_blocks_a_second={} hdd_blocks_a_second={}\n\
             arena pages=21 page_bytes=2097152 bytes=44040192\n",
            charge(1 << 30, 1024, 253_888),
            559_232 + 1_118_465,
            3_334_960,
            559_510
        );
        assert_eq!(
            plan("1073741824", "1024", "253888"),
            (Some(0), one_extent, String::new())
        );
        let units_bind = plan("1073741824", "8192", "253888").1;
        assert_eq!(
            units_bind.lines().nth(4),
            Some("rest objects=3826 placed_bytes=253952 fills_a_second=4393")
        );
        let (ended, bodiless, _) = plan("1073741824", "1024", "0");
        let lines: Vec<&str> = bodiless.lines().collect();
        assert_eq!(
            (ended, lines[1], lines[4]),
            (
                Some(0),
                "layout units=4228 slots=4 slot_units=30 entries=1156 delta_blocks=4099",
                "rest objects=1024 placed_bytes=64 fills_a_second=1000"
            )
        );
    }

    /// The expected arena sizes come from `docs/sizing.md`.
    #[test]
    fn plan_prints_the_arena_s_pages_of_the_sizing_page_with_no_rate_and_under_the_two_rates() {
        let rates = ["64000", "4194304000"];
        for (keys, rates, arena) in [
            ("581568", None, "pages=24 page_bytes=2097152 bytes=50331648"),
            (
                "1024",
                Some(rates),
                "pages=60 page_bytes=2097152 bytes=125829120",
            ),
            (
                "98240",
                Some(rates),
                "pages=64 page_bytes=2097152 bytes=134217728",
            ),
        ] {
            let sizing = ["8589934592", keys, "20000"];
            let (ended, printed, said) = match rates {
                None => plan(sizing[0], sizing[1], sizing[2]),
                Some(rates) => rated(sizing, rates),
            };
            assert_eq!((ended, said.as_str()), (Some(0), ""), "{keys} keys");
            let lines: Vec<&str> = printed.lines().collect();
            let stated = rates.map_or(String::new(), |[iops, bytes]| {
                format!(" volume_iops={iops} volume_bytes_per_sec={bytes}")
            });
            assert_eq!(
                lines[0],
                format!(
                    "sizing volume_bytes=8589934592 keys_max={keys} object_bytes=20000 engine_bytes=268435456{stated}"
                )
            );
            assert_eq!(lines[6..], [format!("arena {arena}")], "{keys} keys");
        }
    }

    #[test]
    fn plan_ends_1_with_the_plan_s_own_refusal_of_a_sizing() {
        let (ended, printed, said) = plan("21474836480", "1830691", "20000");
        assert_eq!((ended, said.as_str()), (Some(1), ""));
        let lines: Vec<&str> = printed.lines().collect();
        let [asked, refusal] = lines[..] else {
            panic!("two lines: {printed}");
        };
        assert_eq!(
            asked,
            "sizing volume_bytes=21474836480 keys_max=1830691 object_bytes=20000 engine_bytes=268435456"
        );
        let opens = "the values of volume_bytes, keys_max, object_bytes, engine_bytes are refused: storage: \
            EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";
        assert!(refusal.starts_with(opens), "{refusal}");
        assert!(
            refusal.contains("needs more than one owner or a larger `engine_bytes`"),
            "{refusal}"
        );
        let typed = "sizing volume_bytes=1073741824 keys_max=1024 object_bytes=18446744073709551615 engine_bytes=268435456\n\
            the values of object_bytes are refused: the largest object of 18446744073709551615 bytes passes its \
            limit of 253888 bytes: an owner caches objects of one extent, whose payload of 253952 bytes holds an \
            object with the 64 bytes of its metadata; set object_bytes to the limit, and over a volume that a \
            larger value laid out set keys_max to the count the start then names for the volume's record\n";
        assert_eq!(
            plan("1073741824", "1024", "18446744073709551615"),
            (Some(1), typed.to_owned(), String::new())
        );
        let unheld = "sizing volume_bytes=0 keys_max=1024 object_bytes=4096 engine_bytes=268435456\n\
            the values of volume_bytes, keys_max, object_bytes are refused: layout: TooWide { units: 4220, max: 0 }\n";
        assert_eq!(
            plan("0", "1024", "4096"),
            (Some(1), unheld.to_owned(), String::new())
        );
        let (ended, slow, said) = rated(["1073741824", "1024", "4096"], ["355", "93323264"]);
        assert_eq!((ended, said.as_str()), (Some(1), ""));
        let bound = "the values of volume_iops, volume_bytes_per_sec, report_deadline_us are refused: the rate stated \
            of the volume ends 15 commands in half the Report deadline of 100000 microseconds";
        let refusal = slow.lines().nth(1).expect("the refusal's line");
        assert!(refusal.starts_with(bound), "{refusal}");
        let (ended, widest, said) = plan("18446744073709547520", "1024", "4096");
        assert_eq!((ended, said.as_str()), (Some(1), ""));
        let placed = "the values of volume_bytes, keys_max, object_bytes are refused: storage config: \
            VolumeTooLarge { units: 4503599627370495 }";
        assert_eq!(widest.lines().nth(1), Some(placed));
    }

    /// On a 2 GiB volume with 1,024-byte objects, 1,835,008 keys exceed the default 256 MiB engine budget but fit
    /// within 512 MiB.
    fn engine_of(kind: &str, sizing: [&str; 3], engine: &str) -> (u64, String) {
        let words = [
            "--kind",
            kind,
            "--engine-bytes",
            engine,
            "--volume-bytes",
            sizing[0],
            "--keys-max",
            sizing[1],
            "--object-bytes",
            sizing[2],
        ];
        let (ended, printed, said) = run(&words.map(OsStr::new));
        assert_eq!((ended, said.as_str()), (Some(0), ""), "{printed}");
        let line = printed.lines().nth(2).expect("the engine line");
        let (charge, rest) = line.split_once(" budget_bytes=").expect("the budget");
        let charge = charge.strip_prefix("engine charge_bytes=");
        let (_, lack) = rest.split_once(" tails_lack_bytes=").expect("the lack");
        (charge.unwrap().parse().unwrap(), lack.to_owned())
    }

    #[test]
    fn plan_prints_the_bytes_that_the_engine_budget_lacks_for_the_tables_of_shared_pages() {
        let sizing = ["17179869184", "1000000", "4096"];
        for kind in ["nvme", "hdd"] {
            let (charge, lack) = engine_of(kind, sizing, "1073741824");
            assert_eq!(lack, "-", "{kind} at an ample budget");
            let at = |engine: u64| engine_of(kind, sizing, &engine.to_string());
            assert_eq!(at(charge), (charge, "-".to_owned()), "{kind} at the charge");
            let (without, lack) = at(charge - 4_097);
            assert_eq!(lack, "4097", "{kind} below it");
            assert!(without <= charge - 4_097, "{kind}: {without} of {charge}");
        }
        let (_, lack) = engine_of("ebs", sizing, "1073741824");
        assert_eq!(lack, "-", "an owner on ebs asks for no tables");
    }

    #[test]
    fn plan_judges_the_engine_charge_against_the_engine_bytes_it_is_given() {
        let sizing = ["2147483648", "1835008", "1024"];
        let over = "the values of volume_bytes, keys_max, object_bytes, engine_bytes are refused: storage: \
            EngineBudgetExceeded { limit: 268435456, used: 0, requested: ";
        for (ended, printed, said) in [
            plan(sizing[0], sizing[1], sizing[2]),
            keyed(sizing, "268435456"),
        ] {
            assert_eq!((ended, said.as_str()), (Some(1), ""));
            let refusal = printed.lines().nth(1).expect("the refusal's line");
            assert!(refusal.starts_with(over), "{refusal}");
        }
        let (ended, printed, said) = keyed(sizing, "536870912");
        assert_eq!((ended, said.as_str()), (Some(0), ""));
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(
            lines[0],
            "sizing volume_bytes=2147483648 keys_max=1835008 object_bytes=1024 engine_bytes=536870912"
        );
        assert!(lines[1].ends_with(" delta_blocks=16387"), "{}", lines[1]);
        let engine = lines[2].split_once(" budget_bytes=");
        let (charge, budget) = engine.expect("the engine line's budget");
        assert_eq!(budget, "536870912 kept_places=1260770 tails_lack_bytes=-");
        let charge = charge.strip_prefix("engine charge_bytes=");
        let charge: u64 = charge.expect("the engine line's charge").parse().unwrap();
        assert!((268_435_456..536_870_912).contains(&charge), "{charge}");
        // The start's allowance counts the routing block of a checkpoint's warm load, which holds a key hasher.
        // On x86-64 that hasher records which of its two mechanisms it runs, in a byte that its alignment
        // rounds to one word; on aarch64 it has one mechanism and no such byte.
        let lane = if cfg!(target_arch = "x86_64") { 8 } else { 0 };
        assert_eq!(
            lines[3],
            format!(
                "budgets start_bytes={} headroom_bytes=1073741824 sum_bytes={}",
                1_193_856_158_u64 + lane,
                2_804_468_894_u64 + lane
            )
        );
        let large = ["137438953472", "20000000", "1024"];
        let (ended, printed, said) = keyed(large, "4294967296");
        assert_eq!((ended, said.as_str()), (Some(0), ""));
        let budgets = printed.lines().nth(3).expect("the budgets' line");
        let fields: Vec<&str> = budgets.split(' ').collect();
        let ["budgets", start, headroom, sum] = fields[..] else {
            panic!("the budgets' line: {budgets}");
        };
        let bytes = |field: &str, name: &str| -> u64 {
            let value = field.strip_prefix(name).expect("the field's name");
            value.parse().expect("the field's bytes")
        };
        let (start, headroom) = (
            bytes(start, "start_bytes="),
            bytes(headroom, "headroom_bytes="),
        );
        assert!(start > 7 << 30 && headroom > 3 << 30, "{budgets}");
        assert_eq!(bytes(sum, "sum_bytes="), 4_294_967_296 + start + headroom);
    }

    /// Writes under `dir` an owner's configuration, with `keys` behind the keys that each case shares, and the mappings
    /// that record the device `volume` of `kind`.
    fn laid(dir: &Path, (kind, volume): (DeviceKind, &str), (bytes, keys): (u64, &str)) {
        let (state, file) = (dir.join("state"), &dir.join("owner.conf"));
        if !state.exists() {
            fs::create_dir(&state).unwrap();
            fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let (serial, device) = match kind {
            DeviceKind::Nvme => ("AWS1F2E3D4C5B6A7980", 0xcd01),
            DeviceKind::Ebs | DeviceKind::Hdd => ("vol0123456789abcdef0", 0x8061),
        };
        let record = Mappings {
            instance: "i-0123456789abcdef0".into(),
            boot: "6f2a9a1c-0000-4000-8000-000000000001".into(),
            wc: WcManifest {
                kernel: "6.1.0-wc".into(),
                config_sha256: "aa".repeat(32),
                patch: "wc-1".into(),
                modules: Vec::new(),
            },
            nvme: Some(NvmeBinding {
                volume: volume.into(),
                bdf: "0000:00:1f.0".into(),
                nsid: 1,
                sector_size: 512,
                capacity: 64 << 30,
                original_driver: "nvme".into(),
                original_override: None,
                kind,
                serial: serial.into(),
                pci: (0x1d0f, device),
            }),
            eni: None,
            marks: Marks::default(),
        };
        record.write(&state.join("mappings")).unwrap();
        let text = format!(
            "format=1\nstate={}\nkeys={}\nendpoint=7\nport=4000\nclient.0=11@10.0.0.11:4100\nput=11\n\
             hugepages=/dev/hugepages\nno_iommu=0\nregistrant_max=8\nretry_max=3\nwindow_us=10000000\n\
             report_deadline_us=100000\nreport_period_us=90000\nclock_error_us=1000\n\
             preempt_deadline_us=200000\nview_us=50000\nlisting_us=1000000\nstore_deadline_us=5000\n\
             listing_deadline_us=6000\nvolume_bytes={bytes}\nkeys_max=1024\nobject_bytes=253888\n\
             attachment=i-0123456789abcdef0\n{keys}",
            state.display(),
            dir.join("principals").display()
        );
        fs::write(file, text).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }

    /// The bounds of one configuration over each kind, from the tables of `docs/sizing.md` and of the cell's case. A
    /// line that planned every kind as `ebs`, or left the two rates out, fails here.
    #[test]
    fn plan_prints_the_bounds_that_a_configuration_s_start_asks_of_the_device_its_mappings_record()
    {
        let dir = scratch("plan-config");
        let (state, file) = (dir.join("state"), dir.join("owner.conf"));
        let words = ["--config".as_ref(), file.as_os_str()];
        let asked = |kind: DeviceKind, rates: &str| {
            laid(&dir, (kind, "vol-0123456789abcdef0"), (1 << 30, rates));
            run(&words)
        };
        let line = |kind: DeviceKind, rates: &str| {
            let (ended, printed, said) = asked(kind, rates);
            assert_eq!((ended, said.as_str()), (Some(0), ""), "{kind}: {printed}");
            let (shape, rest) = printed.split_once(" kind=").expect("the kind");
            let shape = shape.strip_prefix("shape=").expect("the bounds");
            let bounds: serde_json::Value = serde_json::from_str(shape).expect("one JSON object");
            assert_eq!(bounds.as_object().map(serde_json::Map::len), Some(17));
            let read = ["queue_pairs", "table_depth", "read_ops"].map(|name| bounds[name].as_u64());
            (read, rest.to_owned())
        };
        let ebs = line(DeviceKind::Ebs, "");
        assert_eq!(
            ebs,
            (
                [Some(1), Some(16), Some(8)],
                "ebs body_check_threads=0 tails_lack_bytes=-\n".to_owned()
            )
        );
        let over = |units: u32, entries: u32| {
            let layout = format!("units {units} slots 4 slot_units 30 entries {entries}");
            run(&[words[0], words[1], "--layout".as_ref(), layout.as_ref()])
        };
        assert_eq!(
            over(4228, 1156),
            run(&words),
            "the layout that a new volume takes"
        );
        // One entry more, then one unit more under the same entries: a start holds each count of the record.
        for (units, entries) in [(4228, 1157), (4229, 1156)] {
            let (ended, printed, said) = over(units, entries);
            assert_eq!((ended, said.as_str()), (Some(1), ""), "{printed}");
            let refused = format!(
                "the values of keys_max, object_bytes are refused: the volume record holds another layout than \
                 the plan's: Layout {{ units: {units}, slots: 4, slot_units: 30, entries: {entries} }} against "
            );
            assert!(printed.starts_with(&refused), "{printed}");
        }
        let nvme = line(DeviceKind::Nvme, "");
        assert_eq!(
            nvme,
            (
                [Some(2), Some(192), Some(168)],
                "nvme body_check_threads=3 tails_lack_bytes=-\n".to_owned()
            )
        );
        let text = fs::read_to_string(&file).unwrap();
        let (small, large) = (
            "volume_bytes=1073741824\nkeys_max=1024\nobject_bytes=253888\n",
            "volume_bytes=68719476736\nkeys_max=600000\nobject_bytes=1024\n",
        );
        assert!(text.contains(small), "premise");
        fs::write(&file, text.replacen(small, large, 1)).unwrap();
        for units in ["75628", "321388"] {
            let layout = format!("units {units} slots 4 slot_units 14808 entries 607080");
            let given = [words[0], words[1], "--layout".as_ref(), layout.as_ref()];
            let (ended, printed, said) = run(&given);
            assert_eq!((ended, said.as_str()), (Some(0), ""), "{units}: {printed}");
        }
        let (hdd, rest) = line(DeviceKind::Hdd, "");
        assert_eq!(hdd, [Some(1), Some(48), Some(8)]);
        assert_eq!(
            rest,
            "hdd body_check_threads=0 tails_lack_bytes=- open_writes_at_64_entries=16\n"
        );
        let sizing = ["1073741824", "1024", "253888"];
        let (charge, _) = engine_of("nvme", sizing, "268435456");
        let short = format!("engine_bytes={}\n", charge - 4_097);
        let (_, rest) = line(DeviceKind::Nvme, &short);
        assert_eq!(rest, "nvme body_check_threads=3 tails_lack_bytes=4097\n");
        let rates = "volume_iops=256000\nvolume_bytes_per_sec=4194304000\n";
        let (rated, rest) = line(DeviceKind::Ebs, rates);
        assert_eq!((rated[1], rated[2]), (Some(192), Some(128)));
        assert_eq!(rest, "ebs body_check_threads=1 tails_lack_bytes=-\n");
        let (ended, printed, said) = asked(DeviceKind::Hdd, rates);
        assert_eq!(
            (ended, said.as_str()),
            (Some(1), ""),
            "a start refuses a rate of an hdd volume"
        );
        assert!(
            printed.contains("a volume of kind hdd takes no stated rate"),
            "{printed}"
        );
        fs::remove_file(state.join("mappings")).unwrap();
        let (ended, printed, said) = run(&words);
        assert_eq!(
            (ended, printed.as_str()),
            (Some(2), ""),
            "no mappings name no device"
        );
        assert!(
            said.starts_with("kestrike-inspect: plan: the mappings of "),
            "{said}"
        );
    }

    /// The plan of one owner of several on a drive is read by the number in the name of its state directory. A word that
    /// planned the whole drive, or took a number past the count for another owner's, fails here.
    #[test]
    fn plan_takes_one_owner_of_a_configuration_of_several_by_its_number_and_refuses_the_others_by_name()
     {
        let dir = scratch("plan-owner");
        let file = dir.join("owner.conf");
        let on = |drive: &str, owners: &str, owner: &[&str]| {
            laid(&dir, (DeviceKind::Nvme, drive), (1 << 30, owners));
            let mut words = vec!["--config".as_ref(), file.as_os_str()];
            words.extend(owner.iter().map(OsStr::new));
            run(&words)
        };
        let asked = |owners: &str, owner: &[&str]| on("vol-0123456789abcd", owners, owner);
        let printed = |line: &str| (Some(0), line.to_owned(), String::new());
        let refused = |why: &str| {
            let line = format!("the values of owners are refused: {why}\n");
            (Some(1), line, String::new())
        };
        let (two, one) = ("owners=2\n", "");
        let whole = asked(one, &[]);
        assert_eq!((whole.0, whole.2.as_str()), (Some(0), ""), "{}", whole.1);
        let alone = "the configuration states one owner, whose plan takes no --owner\n";
        for owner in ["0", "1"] {
            let refused = (Some(1), alone.to_owned(), String::new());
            assert_eq!(asked(one, &["--owner", owner]), refused, "{owner}");
        }
        for (owner, base) in [("0", 0), ("1", 32u64 << 30)] {
            let range = format!(
                " range=vol-0123456789abcd2{owner} base_bytes={base} length_bytes={}\n",
                32u64 << 30
            );
            let line = format!("{}{range}", whole.1.trim_end());
            assert_eq!(
                asked(two, &["--owner", owner]),
                printed(&line),
                "each range has a table of its own: {owner}"
            );
        }
        let third = asked("owners=3\n", &["--owner", "2"]);
        let range = format!(
            " range=vol-0123456789abcd32 base_bytes={} length_bytes={}\n",
            42u64 << 30,
            21u64 << 30
        );
        assert_eq!(
            third,
            printed(&format!("{}{range}", whole.1.trim_end())),
            "a third of 64 GiB is rounded down to 21 GiB"
        );
        let held: Vec<_> = (fs::read_dir(dir.join("state")).unwrap())
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(held, ["mappings"], "the plans left no file beside it");
        let shared = "2 owners share the device, each over a range of its own, and this plan is one owner's over the \
                      whole device; --owner <k> gives the plan of one owner, 0 to 1";
        assert_eq!(asked(two, &[]), refused(shared));
        let whole_drive = on("vol-0123456789abcdef0", two, &["--owner", "1"]);
        let unsplit = "the mapped entry names no drive that splits into 2 ranges: a drive of several owners is named `vol-` \
                       and 14 digits, and its count is 2 to 8";
        assert_eq!(
            whole_drive,
            refused(unsplit),
            "the plan is of a range, and this name has none"
        );
        let none = |owner: u8, owners: u8| {
            refused(&format!(
                "owner {owner} is none of the {owners} owners, or its endpoint number passes 32 bits"
            ))
        };
        let of_40_gib = |kind: DeviceKind, owners: &str, owner: &[&str]| {
            laid(&dir, (kind, "vol-0123456789abcd"), (40 << 30, owners));
            let mut words = vec!["--config".as_ref(), file.as_os_str()];
            words.extend(owner.iter().map(OsStr::new));
            run(&words)
        };
        assert_eq!(
            of_40_gib(DeviceKind::Nvme, one, &[]).0,
            Some(0),
            "the whole drive holds it"
        );
        let past = "the values of volume_bytes are refused: the volume of 42949672960 bytes passes its range of 34359738368 \
                    bytes: range 1 of 2 of a drive of 68719476736 bytes\n";
        let second = of_40_gib(DeviceKind::Nvme, two, &["--owner", "1"]);
        assert_eq!(second, (Some(1), past.to_owned(), String::new()));
        let (ended, printed, _) = of_40_gib(DeviceKind::Ebs, two, &[]);
        assert_eq!(ended, Some(1), "{printed}");
        assert!(
            !printed.contains("--owner"),
            "no owner of an ebs volume of two plans: {printed}"
        );
        let (ended, printed, said) = of_40_gib(DeviceKind::Ebs, two, &["--owner", "0"]);
        assert_eq!((ended, said.as_str()), (Some(1), ""), "{printed}");
        assert!(
            printed.starts_with("the values of owners are refused: "),
            "{printed}"
        );
        assert_eq!(asked(two, &["--owner", "2"]), none(2, 2));
        let lost = |owners: &str| {
            laid(
                &dir,
                (DeviceKind::Nvme, "vol-0123456789abcd"),
                (1 << 30, owners),
            );
            fs::remove_dir_all(dir.join("state")).unwrap();
            let mut words = vec!["--config".as_ref(), file.as_os_str()];
            words.extend(["--owner", "0"].map(OsStr::new));
            run(&words)
        };
        let refused_alone = (Some(1), alone.to_owned(), String::new());
        assert_eq!(
            lost(one),
            refused_alone,
            "the file alone refuses the option"
        );
        let (ended, printed, said) = lost(two);
        assert_eq!((ended, printed.as_str()), (Some(2), ""), "{said}");
        assert!(
            said.starts_with("kestrike-inspect: plan: the mappings of "),
            "a plan needs the host's mappings: {said}"
        );
        let usage = |sentence: &str| {
            let said = format!("kestrike-inspect: plan: {sentence}; {PLAN}\n");
            (Some(2), String::new(), said)
        };
        let both = [
            "--owner",
            "1",
            "--layout",
            "units 1 slots 1 slot_units 1 entries 1",
        ];
        assert_eq!(asked(two, &both), usage("give one of --layout and --owner"));
        for (owner, sentence) in [
            ("255", "--owner needs an owner's number, 0 to 254"),
            (
                "01",
                "--owner needs a decimal count from 0 to 18446744073709551615",
            ),
        ] {
            assert_eq!(asked(two, &["--owner", owner]), usage(sentence), "{owner}");
        }
    }

    fn stated(sizing: [&str; 3], rates: &[&str]) -> (Option<i32>, String, String) {
        let [volume, keys, object] = sizing;
        let words = ["--volume-bytes", volume, "--keys-max", keys];
        let words = [&words[..], &["--object-bytes", object], rates].concat();
        let words: Vec<&OsStr> = words.into_iter().map(OsStr::new).collect();
        run(&words)
    }

    #[test]
    fn plan_gives_a_new_volume_the_region_that_its_two_stated_rates_ask() {
        let sizing = ["68719476736", "600000", "1024"];
        let rates = [
            "--volume-iops",
            "256000",
            "--volume-bytes-per-sec",
            "4000000000",
        ];
        let printed = [&[][..], &rates].map(|rates| {
            let (ended, printed, said) = stated(sizing, rates);
            assert_eq!(
                (ended, said.as_str()),
                (Some(0), ""),
                "{rates:?}: {printed}"
            );
            printed
        });
        let [bare, rated] = printed
            .each_ref()
            .map(|text| text.lines().collect::<Vec<_>>());
        let asked = "sizing volume_bytes=68719476736 keys_max=600000 object_bytes=1024 engine_bytes=268435456";
        assert_eq!(bare[0], asked);
        assert_eq!(
            rated[0],
            format!("{asked} volume_iops=256000 volume_bytes_per_sec=4000000000")
        );
        assert_eq!(
            (bare[1], rated[1]),
            (
                "layout units=75628 slots=4 slot_units=14808 entries=607080 delta_blocks=16387",
                "layout units=321388 slots=4 slot_units=14808 entries=607080 delta_blocks=262147"
            )
        );
    }

    /// A start over a volume that stands plans by its record: the figures are those of the recorded layout, whichever
    /// region a new volume takes under the same values, and one key more has no such layout. A command that planned a
    /// new volume beside `--layout` prints the other region in the first row and exits 0 in the last two.
    #[test]
    fn plan_over_a_recorded_layout_is_the_plan_of_a_start_over_that_volume() {
        let rates = [
            "--volume-iops",
            "256000",
            "--volume-bytes-per-sec",
            "4000000000",
        ];
        let of = |keys: &str, rates: &[&str], units: &str| {
            let layout = format!("units {units} slots 4 slot_units 14808 entries 607080");
            let words = [rates, &["--layout", &layout]].concat();
            stated(["68719476736", keys, "1024"], &words)
        };
        let fields = |text: &str, line: usize| -> Vec<u64> {
            let line = text.lines().nth(line).expect("the line");
            let values = line.split(' ').filter_map(|field| field.split_once('='));
            values
                .map(|(_, value)| value.parse().expect("a count"))
                .collect()
        };
        let (narrow, wide) = (of("600000", &rates, "75628"), of("600000", &[], "321388"));
        assert_eq!(
            (narrow.0, wide.0),
            (Some(0), Some(0)),
            "{narrow:?} {wide:?}"
        );
        assert_eq!(fields(&narrow.1, 1), [75_628, 4, 14_808, 607_080, 16_387]);
        assert_eq!(fields(&wide.1, 1), [321_388, 4, 14_808, 607_080, 262_147]);
        let sizing = ["68719476736", "600000", "1024"];
        // By hand from the record: a pass writes 14,808 units, one each 8,192 bytes of the kind's pressed rate, over the
        // half of the 16,387 blocks that a pass leaves the log. On ebs the first half of that half goes at half the rate.
        let journal = |text: &str| text.lines().nth(5).map(str::to_owned);
        assert_eq!(
            journal(&narrow.1).as_deref(),
            Some("journal ebs_blocks_a_second=25323")
        );
        let record = "units 75628 slots 4 slot_units 14808 entries 607080";
        for (kind, blocks) in [("nvme", 27_015), ("hdd", 4_532)] {
            let words = ["--kind", kind, "--layout", record];
            let (ended, printed, said) = stated(sizing, &words);
            assert_eq!((ended, said.as_str()), (Some(0), ""), "{kind}: {printed}");
            assert_eq!(fields(&printed, 1), fields(&narrow.1, 1), "{kind}");
            let carries = format!("journal {kind}_blocks_a_second={blocks}");
            assert_eq!(journal(&printed), Some(carries), "{kind}");
            let new = stated(sizing, &words[..2]).1;
            assert_ne!(fields(&new, 1), fields(&narrow.1, 1), "{kind}: premise");
        }
        let new = stated(sizing, &[]);
        assert_eq!(fields(&new.1, 1), fields(&narrow.1, 1), "premise");
        assert!(
            fields(&wide.1, 3)[0] > fields(&new.1, 3)[0],
            "a start over the longer region charges more: {} {}",
            wide.1,
            new.1
        );
        for (keys, units) in [("600001", "75628"), ("599999", "321388")] {
            let (ended, printed, said) = of(keys, &[], units);
            assert_eq!((ended, said.as_str()), (Some(1), ""), "{printed}");
            assert_eq!(printed.lines().count(), 2, "{printed}");
            assert!(
                printed.contains("; a `keys_max` of 600000 plans the recorded layout"),
                "{printed}"
            );
        }
    }

    fn of_kind(words: &[&str]) -> (Option<i32>, String, String) {
        let engine = ["--engine-bytes", "1073741824"];
        stated(
            ["68719476736", "4000000", "1024"],
            &[&engine, words].concat(),
        )
    }

    #[test]
    fn plan_gives_each_kind_the_region_and_the_memory_of_a_start_on_that_kind() {
        let asked = "sizing volume_bytes=68719476736 keys_max=4000000 object_bytes=1024 engine_bytes=1073741824";
        let printed = [
            &[][..],
            &["--kind", "ebs"],
            &["--kind", "nvme"],
            &["--kind", "hdd"],
        ]
        .map(|words| {
            let (ended, printed, said) = of_kind(words);
            assert_eq!(
                (ended, said.as_str()),
                (Some(0), ""),
                "{words:?}: {printed}"
            );
            printed
        });
        let [bare, ebs, nvme, hdd] = &printed;
        let figures = bare.strip_prefix(&format!("{asked}\n"));
        let figures = figures.expect("the first line names no kind where none is given");
        assert_eq!(*ebs, format!("{asked} kind=ebs\n{figures}"));
        for (kind, text, blocks, megabytes) in [
            ("ebs", ebs, 65_539, 4_793_u64),
            ("nvme", nvme, 262_147, 7_252),
            ("hdd", hdd, 65_539, 5_039),
        ] {
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines[0], format!("{asked} kind={kind}"));
            assert!(
                lines[1].ends_with(&format!(" delta_blocks={blocks}")),
                "{kind}: {}",
                lines[1]
            );
            let sum = lines[3].split_once(" sum_bytes=");
            let sum: u64 = sum.expect("the budgets' sum").1.parse().unwrap();
            assert_eq!(sum / 1_000_000, megabytes, "{kind}: {}", lines[3]);
            let queue =
                (kind == "hdd").then_some("queue open_writes=29 open_writes_at_64_entries=16");
            assert_eq!(lines.get(7).copied(), queue, "{kind}");
        }
    }

    #[test]
    fn plan_refuses_the_two_rates_beside_a_kind_that_takes_none_by_both_keys() {
        let rates = [
            "--volume-iops",
            "64000",
            "--volume-bytes-per-sec",
            "4000000000",
        ];
        for kind in ["nvme", "hdd"] {
            let (ended, printed, said) = of_kind(&[&["--kind", kind], &rates[..]].concat());
            let refused = format!(
                "sizing volume_bytes=68719476736 keys_max=4000000 object_bytes=1024 engine_bytes=1073741824 \
                 volume_iops=64000 volume_bytes_per_sec=4000000000 kind={kind}\n\
                 the values of volume_iops, volume_bytes_per_sec are refused: a volume of kind {kind} takes no \
                 stated rate: "
            );
            assert_eq!((ended, said.as_str()), (Some(1), ""), "{printed}");
            assert!(printed.starts_with(&refused), "{printed}");
            assert_eq!(printed.lines().count(), 2, "{printed}");
        }
        let bare = of_kind(&rates);
        let named = of_kind(&[&["--kind", "ebs"], &rates[..]].concat());
        assert_eq!((bare.0, named.0), (Some(0), Some(0)), "{bare:?} {named:?}");
        assert_eq!(named.1.replacen(" kind=ebs\n", "\n", 1), bare.1);
    }

    #[test]
    fn plan_ends_2_for_a_command_line_outside_its_form_and_prints_no_line() {
        let refused = |sentence: &str| {
            let said = format!("kestrike-inspect: plan: {sentence}; {PLAN}\n");
            (Some(2), String::new(), said)
        };
        let required = "--volume-bytes, --keys-max and --object-bytes are required with no --owner, or --config without them";
        assert_eq!(run(&[]), refused(required));
        let two = ["--volume-bytes", "1073741824", "--keys-max", "1024"];
        assert_eq!(run(&two.map(OsStr::new)), refused(required));
        assert_eq!(run(&["--owner", "0"].map(OsStr::new)), refused(required));
        let sized = [&two[..], &["--object-bytes", "4096", "--owner", "0"]].concat();
        let sized: Vec<_> = sized.into_iter().map(OsStr::new).collect();
        assert_eq!(run(&sized), refused(required));
        let paired = "--volume-iops and --volume-bytes-per-sec are given together or not at all";
        for (name, rate) in [
            ("--volume-iops", "64000"),
            ("--volume-bytes-per-sec", "4194304000"),
        ] {
            let words = [
                "--volume-bytes",
                "1073741824",
                "--keys-max",
                "1024",
                "--object-bytes",
                "4096",
                name,
                rate,
            ];
            assert_eq!(run(&words.map(OsStr::new)), refused(paired), "{name}");
        }
        let valueless = ["--volume-bytes", "1073741824", "--keys-max"];
        assert_eq!(
            run(&valueless.map(OsStr::new)),
            refused("--keys-max needs a value")
        );
        let twice = ["--keys-max", "1024", "--keys-max", "1024"];
        assert_eq!(
            run(&twice.map(OsStr::new)),
            refused("--keys-max is given twice")
        );
        let unknown = ["--queue-depth", "256"];
        assert_eq!(
            run(&unknown.map(OsStr::new)),
            refused("unknown argument --queue-depth")
        );
        let both = ["--config", "/nowhere/owner.conf", "--keys-max", "1024"];
        assert_eq!(run(&both.map(OsStr::new)), refused(required));

        for word in ["ssd", "EBS", "nvme ", ""] {
            assert_eq!(
                of_kind(&["--kind", word]),
                refused(&format!("--kind needs ebs, nvme or hdd, not {word:?}"))
            );
        }
        assert_eq!(
            of_kind(&["--kind", "nvme", "--kind", "hdd"]),
            refused("--kind is given twice")
        );
        let count = "needs a decimal count from 0 to 18446744073709551615";
        for outside in [
            "",
            "+1024",
            "-1",
            "01024",
            "1024 ",
            "0x400",
            "1e3",
            "18446744073709551616",
        ] {
            for (name, at) in [
                ("--volume-bytes", 0),
                ("--keys-max", 1),
                ("--object-bytes", 2),
            ] {
                let mut values = ["1073741824", "1024", "4096"];
                values[at] = outside;
                assert_eq!(
                    plan(values[0], values[1], values[2]),
                    refused(&format!("{name} {count}")),
                    "{name} {outside:?}"
                );
            }
            assert_eq!(
                keyed(["1073741824", "1024", "4096"], outside),
                refused(&format!("--engine-bytes {count}")),
                "--engine-bytes {outside:?}"
            );
            for (name, rates) in [
                ("--volume-iops", [outside, "4194304000"]),
                ("--volume-bytes-per-sec", ["64000", outside]),
            ] {
                assert_eq!(
                    rated(["1073741824", "1024", "4096"], rates),
                    refused(&format!("{name} {}", count.replace("from 0", "from 1"))),
                    "{name} {outside:?}"
                );
            }
        }
        for outside in ["0", "", "+1", "01"] {
            let rates = [
                "--volume-iops",
                "3000",
                "--volume-bytes-per-sec",
                "125000000",
            ];
            for (at, name) in [(1, rates[0]), (3, rates[2])] {
                let mut rates = rates;
                rates[at] = outside;
                assert_eq!(
                    stated(["1073741824", "1024", "4096"], &rates),
                    refused(&format!(
                        "{name} needs a decimal count from 1 to 18446744073709551615"
                    )),
                    "{name} {outside:?}"
                );
            }
        }
        for outside in [
            "",
            "units 4228 slots 4 slot_units 30",
            "units 4228 slots 4 slot_units 30 entries 1156 ",
            "units=4228 slots=4 slot_units=30 entries=1156",
            "units 04228 slots 4 slot_units 30 entries 1156",
            "slots 4 units 4228 slot_units 30 entries 1156",
            "units 4228 slots 4 slot_units 30 entries 4294967296",
        ] {
            let words = "--layout needs the words of a record's line, units <n> slots <n> slot_units <n> entries <n>";
            let given = ["--layout", outside];
            assert_eq!(
                stated(["1073741824", "1024", "4096"], &given),
                refused(words),
                "{outside:?}"
            );
            let given = ["--config", "/nowhere/owner.conf", "--layout", outside];
            assert_eq!(run(&given.map(OsStr::new)), refused(words), "{outside:?}");
        }
        let bytes = OsString::from_vec(vec![b'1', 0xff]);
        let unreadable = [
            OsStr::new("--volume-bytes"),
            &bytes,
            OsStr::new("--keys-max"),
            OsStr::new("1024"),
            OsStr::new("--object-bytes"),
            OsStr::new("4096"),
        ];
        assert_eq!(run(&unreadable), refused("--volume-bytes needs UTF-8"));
    }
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
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    use super::{
        SCAN_USAGE, ended, failing, fifo, inspect, limit_s_signal, limited, reader, run_as,
        scratch, status,
    };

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
    /// and modification time, in name order. The bytes are read of a regular file alone, and an entry of
    /// another kind, which its mode tells, stands with none: a pipe left in the directory is listed and not
    /// opened, so the listing waits at no writer.
    pub(super) type Listing = (i64, i64, Vec<(OsString, Vec<u8>, u32, i64, i64)>);

    pub(super) fn listing(dir: &Path) -> Listing {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let meta = fs::symlink_metadata(&path).unwrap();
                let bytes = match meta.is_file() {
                    true => fs::read(&path).unwrap(),
                    false => Vec::new(),
                };
                (
                    path.file_name().unwrap().to_owned(),
                    bytes,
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
        probe_as(fixture, words, None)
    }

    /// [`probe`] in a child that [`run_as`] changes to `user`.
    fn probe_as(fixture: &Fixture, words: &[&OsStr], user: Option<u32>) -> Output {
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
            run_as(command.args(&args), user);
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

    /// Reader construction fails when `--read-attempts` is zero or exceeds its maximum, or when `--bracket-limit-ns`
    /// is zero. The run ends 2 with the reader's error under its variant name and an empty standard output.
    #[test]
    fn a_reader_that_refuses_its_construction_ends_2() {
        let fixture = Fixture::new("refused-reader");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        for (name, value, error) in [
            ("--read-attempts", "0", "ZeroReadAttempts"),
            ("--read-attempts", "17", "ReadAttemptsAboveMax"),
            ("--bracket-limit-ns", "0", "ZeroBracketLimit"),
        ] {
            let output = probe(&fixture, &settings_but(name, value));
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
    #[test]
    fn a_report_at_the_file_size_limit_ends_2_and_not_by_the_limit_s_signal() {
        let fixture = Fixture::new("limit");
        fs::write(fixture.segment(), segment()).unwrap();
        fs::write(fixture.marker(), device(MARKER)).unwrap();
        let report = fixture.0.join("report");
        assert_eq!(
            limit_s_signal(fs::File::create(&report).unwrap()),
            Some(libc::SIGXFSZ),
            "premise: a write at the limit ends a process by the limit's signal"
        );
        let opened = || fs::OpenOptions::new().write(true).open(&report).unwrap();
        let before = listing(&fixture.0);
        let output = limited(on_the_fixture(&fixture).stdout(opened()), 0);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(status(&output), Some(2), "{output:?}");
        assert!(
            stderr.starts_with("kestrike-inspect: clock-probe: writing the report: "),
            "{stderr}"
        );
        assert_eq!(listing(&fixture.0), before, "the run wrote nothing");
        assert_eq!(fs::read(&report).unwrap(), b"");
        let mut refused = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        refused
            .current_dir(&fixture.0)
            .arg("clock-probe")
            .stderr(opened());
        let refused = limited(&mut refused, 0);
        assert_eq!(status(&refused), Some(2), "{refused:?}");
        assert_eq!(listing(&fixture.0), before, "the refused run wrote nothing");
    }

    /// Read access to the two files is all a run needs: over a segment and a marker device that their owner
    /// can only read, in a directory that takes no new entry, the run reads both and reports as it does over
    /// writable ones. The run is made as the user that [`reader`] gives, one that cannot open the marker
    /// device for writing: the case's own user, or, where that user passes every permission check, another
    /// that owns the two files and the directory and that the child changes to. A user that passes every
    /// check and cannot change to another fails the case.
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
        let user = reader(&fixture.0, &fixture.marker());
        let reads = reads(&fixture, &probe_as(&fixture, &settings(), user), 1);
        mode(&fixture.0, 0o700);
        assert_eq!(
            reads,
            [
                "read=1 readable".to_owned(),
                "read=2 equal".to_owned(),
                untrusted("NoWriterUpdate"),
            ]
        );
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
        let third = floor.replacen("read=3 ", "read=3 blocked ", 1);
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
        // The flags of `openat` are its third argument, whose low word stands at offset 32 of the filter's data.
        failing(
            libc::SYS_openat,
            32,
            libc::BPF_JSET,
            libc::O_NOATIME as u32,
            libc::EPERM,
        )?;
        let unheld = || std::io::Error::from_raw_os_error(libc::ENOTSUP);
        // SAFETY: `owned` is a NUL-terminated string, and a descriptor the open returns is closed at once and
        // owned by nothing else.
        unsafe {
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

#[test]
fn bind_record_and_bind_starts_exit_2_where_standard_output_takes_no_report() {
    use std::os::unix::process::CommandExt;
    const LIMIT: u64 = 1 << 20;
    let dir = scratch("refused-reports");
    let rows: [&[&str]; 2] = [
        &[
            "bind-record",
            "--state-dir",
            "relative",
            "--volume",
            "vol-0123456789abcdef0",
            "--address",
            "0000:00:1f.0",
        ],
        &["bind-starts", "--ran", "30", "--span", "1"],
    ];
    for words in rows {
        let command = || {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command.env_clear().args(words);
            command
        };
        let open = command().output().unwrap();
        assert_eq!(
            (status(&open), open.stdout.is_empty()),
            (Some(0), false),
            "premise: {words:?} prints a report over open streams: {open:?}"
        );
        let reader = fs::File::open("/dev/null").unwrap();
        let at_limit = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join(words[0]))
            .unwrap();
        at_limit.set_len(LIMIT).unwrap();
        let mut capped = command();
        // SAFETY: Between fork and exec, the hook uses stack storage, async-signal-safe signal calls, and
        // `getrlimit` and `setrlimit`, which glibc documents as AS-Safe. `SIG_DFL` selects the default signal
        // action. `signal` is a zeroed set that `sigemptyset` and `sigaddset` fill before `sigprocmask` reads
        // it, and a null old mask is valid. `held` is writable storage for one `rlimit`, which each
        // `getrlimit` fills before `setrlimit` reads the changed copy.
        unsafe {
            capped.pre_exec(|| {
                let done = |done: bool| match done {
                    true => Ok(()),
                    false => Err(std::io::Error::last_os_error()),
                };
                let mut signal: libc::sigset_t = std::mem::zeroed();
                done(libc::sigemptyset(&mut signal) == 0)?;
                done(libc::sigaddset(&mut signal, libc::SIGXFSZ) == 0)?;
                done(libc::signal(libc::SIGXFSZ, libc::SIG_DFL) != libc::SIG_ERR)?;
                done(libc::sigprocmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) == 0)?;
                let mut held: libc::rlimit = std::mem::zeroed();
                done(libc::getrlimit(libc::RLIMIT_FSIZE, &mut held) == 0)?;
                held.rlim_cur = LIMIT;
                done(libc::setrlimit(libc::RLIMIT_FSIZE, &held) == 0)?;
                done(libc::getrlimit(libc::RLIMIT_CORE, &mut held) == 0)?;
                held.rlim_cur = 0;
                done(libc::setrlimit(libc::RLIMIT_CORE, &held) == 0)
            });
        }
        let runs = [
            (
                "a descriptor opened for reading alone",
                command().stdout(reader).output().unwrap(),
            ),
            (
                "a regular file at the file size limit",
                capped.stdout(at_limit).output().unwrap(),
            ),
        ];
        for (what, run) in runs {
            let printed = String::from_utf8_lossy(&run.stderr);
            assert_eq!(
                status(&run),
                Some(2),
                "{words:?} with standard output on {what}: {run:?}"
            );
            assert!(
                printed.starts_with(&format!(
                    "kestrike-inspect: {}: writing the report: ",
                    words[0]
                )) && printed.lines().count() == 1,
                "{words:?} with standard output on {what}: one line that names the report: {printed}"
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn owners_prints_each_running_owner_of_the_host_s_table_with_its_bytes_and_its_processor() {
    use std::os::unix::fs::DirBuilderExt;
    let dir = scratch("owners");
    let locks = dir.join("locks");
    let owners = |extra: &[&OsStr]| {
        let mut args: Vec<&OsStr> = vec!["owners".as_ref(), "--locks".as_ref(), locks.as_os_str()];
        args.extend(extra);
        let output = inspect(&args);
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (status(&output), text(&output.stdout), text(&output.stderr))
    };
    let absent = (
        Some(0),
        "owners count=0 sum_bytes=0 ended=0 ended_bytes=0\n".to_owned(),
        String::new(),
    );
    assert_eq!(owners(&[]), absent);
    assert!(!locks.exists(), "a reading makes no directory");
    fs::DirBuilder::new().mode(0o700).create(&locks).unwrap();
    let held = |name: &str, line: &str| {
        let path = locks.join(name);
        fs::write(&path, line).unwrap();
        let entry = fs::File::options().write(true).open(path).unwrap();
        entry.lock().unwrap();
        entry
    };
    let a = held("budgets.0", "5000 \"7\" /etc/kestrike-owner/a.conf\n");
    let b = held("budgets.1", "7 /etc/kestrike-owner/b c.conf\n");
    fs::write(
        locks.join("budgets.2"),
        "9 \"3\" /etc/kestrike-owner/d.conf\n",
    )
    .unwrap();
    let stands = dir.join("held");
    fs::create_dir(&stands).unwrap();
    fs::write(stands.join("arena"), "").unwrap();
    let ended = "11 \"5\" /etc/kestrike-owner/e.conf\n";
    fs::write(locks.join("budgets.3"), ended).unwrap();
    fs::write(
        locks.join("budgets.3.held"),
        format!("{}\n", stands.display()),
    )
    .unwrap();
    let listed = format!(
        "owner bytes=5000 processor=7 name=/etc/kestrike-owner/a.conf\n\
         owner bytes=7 processor=unknown name=/etc/kestrike-owner/b c.conf\n\
         ended bytes=11 processor=5 name=/etc/kestrike-owner/e.conf (ended, its files stand under {})\n\
         owners count=2 sum_bytes=5007 ended=1 ended_bytes=11\n",
        stands.display()
    );
    assert_eq!(
        owners(&[]),
        (Some(0), listed, String::new()),
        "a reading that lists an ended owner with no file standing counts it, and one that passes over an \
         ended owner whose files stand leaves out bytes a start counts"
    );
    assert!(!locks.join("budgets.2").exists());
    assert!(locks.join("budgets.3.held").exists());
    fs::write(locks.join("budgets.1"), "7\n").unwrap();
    let (code, out, err) = owners(&[]);
    let unread = format!(
        "kestrike-inspect: owners: the host's table of owner budgets in {}, entry budgets.1: ",
        locks.display()
    );
    assert!(
        code == Some(1) && out.is_empty() && err.starts_with(&unread),
        "{code:?}: {out}{err}"
    );
    drop((a, b));
    let (code, out, err) = owners(&["--bogus".as_ref()]);
    let usage = "kestrike-inspect: owners: unknown argument --bogus; give owners [--locks <dir>]\n";
    assert!(
        code == Some(2) && out.is_empty() && err.starts_with(usage),
        "{code:?}: {out}{err}"
    );
    fs::remove_dir_all(dir).unwrap();
}

/// The inspector reads `build` as the image scan's unknown argument, with status 2, the scan's usage and no
/// set: an inspector that answered the word with its set would print one.
#[test]
fn build_is_the_image_scan_s_unknown_argument() {
    let output = inspect(&["build".as_ref()]);
    assert_eq!(status(&output), Some(2));
    assert_eq!(output.stdout, b"");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        format!("kestrike-inspect: unknown argument build; {SCAN_USAGE}")
    );
}

/// The inspector's own word `format-set` prints no set where it cannot read its file: a copy of the inspector
/// that its owner may execute and not read ends 2 with nothing on standard output and the line
/// `kestrike-inspect: format-set: reading /proc/self/exe failed: no set`. The inspector holds that end in an
/// arm of its own, which no case of the programs that print through the other writer runs: an arm that
/// returned another status, or printed a set, fails here.
#[test]
fn format_set_of_an_inspector_that_cannot_read_its_file_prints_no_set_and_ends_2() {
    format_set_word::an_unread_executable_prints_no_set(
        env!("CARGO_BIN_EXE_kestrike-inspect").as_ref(),
        "kestrike-inspect",
    );
}

/// The three words of `kestrike-inspect formats`, over fixture files of sets that each case writes into a
/// directory of its own, and for the word `built` over the fixture of a build record. Every run is held to
/// leaving that directory as it stood, the runs of the case that gives a pipe as a word's file among them:
/// the listing reads the bytes of regular files alone and does not open the pipe.
mod formats {
    use std::ffi::OsStr;
    use std::fs;
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};
    use std::time::{Duration, Instant};

    use super::clock_probe::listing;
    use super::{ended, fifo, limit_s_signal, limited, programs, reader, run_as, scratch, status};

    /// The most bytes of a file the words read, written out: 4,097 sets of 2 KiB each, one for each of the
    /// 4,096 hosts a directory lists and one for a release's target, the most format sets a release lists.
    const BOUND: usize = 4097 * 2048;

    /// The digest lines of the fixtures' two builds.
    const BUILD_A: &str =
        "executable-sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BUILD_B: &str =
        "executable-sha256=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// What the program answers a command line of `formats` that it refuses, written out: the three forms,
    /// what each word reads and prints and what each exit status says, with the status at which `built`
    /// parts from the two other words. A usage of the first line alone leaves the verdict words, the set a
    /// verdict is given for and the statuses to the program's source.
    const USAGE: &str = "give formats listed <file>, formats compare <listed file> <printed file> or formats built --record <file> [--laid <file>]... [--printed <file>]...
  each file of listed and compare and each --printed file of built holds sets as format-set prints them, none, one or several
  listed prints each entry of its file
  compare prints one verdict for each set of the printed file, behind that set's digest line: absent where no listed entry has the set's digest; equal only where each listed entry of that digest and the set hold every family of this inspector's build with the same row, and each further family that either names stands in both with the same row; and otherwise differs with the first unequal listed entry of that digest, its first differing family, taken over the families of this inspector's build in the build's order, then each further name in the listed rows and then in the printed rows, the side that holds it, listed, printed, both or neither, and the row on each side that holds it; a printed file of no set gets the one line absent: the printed file states no build; a listed entry whose digest no printed set states gets no line
  compare says nothing of whether two builds' sets are compatible, which format-compare answers
  built reads a build record, the file that the tool build-record writes of one build, and computes the SHA-256 of each --laid file; each --laid path has a last name, and no two --laid paths share one
  built prints the record's SHA-256 and revision; each output's line of the record with one verdict, by the --laid file whose last name is the output's: equal where the SHA-256 of that file is the line's executable-sha256, differs with the digest computed, unread where the file cannot be opened as a regular file or is not read whole, each with the file's path, and missing where no --laid file has that name; unrecorded for each --laid file of no output's name; for each --printed file the lines that compare prints for it, with the record's sets as the listed entries; and the counts laid=, the outputs that read equal of all outputs, and printed=, the record's sets that an equal set of a --printed file states of all its sets
  built says nothing of the record's source: a record carries no signature
  with formats as the first argument, --version or -V at any later place, a file's place among them, is answered as a version request: no input of formats is opened, and the three statuses below are not its own
  exit 0: listed printed its file, or compare printed equal for each set of a printed file that holds one or more; built printed equal for each output, unrecorded for no --laid file, and equal for each set of every --printed file, each of which holds one or more
  exit 1: compare printed another verdict, or its printed file holds no set; built printed another verdict, the unread of a --laid file that it cannot read among them, which is no refusal at exit 2, or a --printed file holds no set
  exit 2: an argument, a file of sets or a build record that cannot be read as text or that its reader refuses, or a report that cannot be written";

    /// The 26 rows of a whole set, written out: a fixture, which no case takes from the build under test.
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
family=TakeoverFence reads=2-4294967295 writes=2-2
family=WaveGrade reads=1-4294967295 writes=1-1
family=GenerationWait reads=1-1 writes=1-1
family=SuffixRun reads=0-1 writes=0-0
family=SuffixBound reads=1-2 writes=2-2
";

    /// One entry as `format-set` prints a set: the form line, the digest line `build` and `rows`.
    fn print(build: &str, rows: &str) -> String {
        format!("format-set=1\n{build}\n{rows}")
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

        /// Runs `kestrike-inspect formats` with `words` in the directory, with an empty environment, in a
        /// child that [`run_as`] changes to `user`, and holds the run to leaving the directory as it stood:
        /// every file's bytes, mode and times, and no new entry.
        fn run(&self, words: &[&OsStr], user: Option<u32>) -> Output {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&self.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            run_as(&mut command, user);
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
            self.said_as(words, None)
        }

        /// [`Files::said`] of a run as `user`.
        fn said_as(&self, words: &[&OsStr], user: Option<u32>) -> (Option<i32>, String, String) {
            let output = self.run(words, user);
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

    /// `listed` prints each entry of a file of sets as the word `format-set` prints a set, in the file's
    /// order, and ends 0: a whole set, an entry that names a family beyond the 25, an entry that lacks one of
    /// them, and an entry of one row whose last line has no line feed. A file that holds no line holds no
    /// entry: `listed` prints nothing for it and ends 0 as well, and a `listed` that took such a file for a
    /// failure would end 1.
    #[test]
    fn listed_prints_each_entry_of_a_file_of_prints() {
        let files = Files::new("listed");
        let text = format!(
            "{}{}{}{}",
            print(BUILD_A, ROWS),
            print(BUILD_B, &format!("{ROWS}{STATUS}\n")),
            print(BUILD_A, &rows_with(CENSUS, "")),
            print(BUILD_B, CENSUS),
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
    /// changed families is the one that stands first in the set's order. The comparison holds each of the 26
    /// families: with the one row of a family changed in its write range's high bound alone, which the case
    /// writes with the digit 1 ahead of the fixture's digits, the verdict names that family with both rows,
    /// whichever of the 26 it is. A `compare` that passed over one family, or found a family's row by a part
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
        assert_eq!(ROWS.lines().count(), 26, "premise: the fixture's 26 rows");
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

    /// `compare` ends 1 with `absent` where the listed file holds no entry of the printed build's digest.
    /// A listed file that holds no line holds no entry of any digest:
    /// it is read, and the build is `absent` there with status 1, where a `compare` that refused such a file
    /// would end 2. A printed digest that differs from the listed one in its first digit alone is another
    /// digest and reads `absent`: a `compare` that held two digests to each other by their last bytes would
    /// read it `equal`.
    #[test]
    fn compare_ends_1_with_absent_for_a_digest_the_listed_file_does_not_hold() {
        let files = Files::new("absent");
        let listed = print(BUILD_B, ROWS);
        assert_eq!(
            compare(&files, &listed, &print(BUILD_A, ROWS)),
            reported(1, &format!("{BUILD_A} absent\n"))
        );
        assert_eq!(
            compare(&files, "", &print(BUILD_A, ROWS)),
            reported(1, &format!("{BUILD_A} absent\n"))
        );
        let first = BUILD_B.replacen("=b", "=a", 1);
        assert_eq!(
            first,
            format!("executable-sha256=a{}", "b".repeat(63)),
            "premise: the digest differs from the listed one in its first digit alone"
        );
        assert_eq!(
            compare(&files, &listed, &print(&first, ROWS)),
            reported(1, &format!("{first} absent\n"))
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

    /// A family beyond the 26 that one side alone names is no refused file: `compare` ends 1 and names that
    /// family and the side that holds it as the first difference, with that side's row. Where both sides name
    /// the family with other ranges, it is held by both and both rows stand under the verdict, for a read
    /// range that differs and for a write range that alone differs. A name in another case is another family:
    /// an entry that names `census` beside `Census` is read, and the side that alone holds `census` is named.
    /// `compare` matches rows by exact family name regardless of row order.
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
        let longer = "family=StatusV2 reads=2-2 writes=2-2";
        for (first, second, changed, family) in [
            (
                longer,
                STATUS,
                "family=Status reads=1-2 writes=1-1",
                "Status",
            ),
            (
                STATUS,
                longer,
                "family=StatusV2 reads=2-3 writes=2-2",
                "StatusV2",
            ),
        ] {
            let both = print(BUILD_A, &format!("{ROWS}{first}\n{second}\n"));
            assert_eq!(
                compare(&files, &both, &both),
                reported(0, &format!("{BUILD_A} equal\n")),
                "the control: {first} ahead of {second} in both files"
            );
            assert_eq!(
                compare(
                    &files,
                    &both,
                    &print(BUILD_A, &format!("{ROWS}{first}\n{changed}\n"))
                ),
                differs(
                    family,
                    "both",
                    &format!("listed {second}\nprinted {changed}\n")
                ),
                "{changed} alone is changed, behind {first}: a lookup by `starts_with` prints `equal`"
            );
        }
    }

    /// One of the 25 families that one side lacks is no refused file: `compare` ends 1 and names that family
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

    /// One of the 25 families that neither side holds is a difference as well: `compare` ends 1 and names
    /// that family with the side `neither` and no row under it, for two entries that lack the same family
    /// and for two entries of no row, which differ in the set's first family. A `compare` that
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
        let bare = print(BUILD_A, "");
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
    /// entry, and a range that runs high to low. The sentence names the file, states the refusal with the
    /// number of the refused line and quotes that line with its bytes escaped, so a carriage return that
    /// no terminal shows stands in it; where the text ends ahead of the refused line it says so. A line of
    /// more than 128 bytes is quoted up to the last character that ends within them, behind its length: a
    /// reader that printed the refusal's name and number alone would leave the line and its rule to a second
    /// read of the file. A line of exactly 128 bytes with a backslash in it is quoted whole with the
    /// backslash doubled, and the same line one byte longer is quoted by its first 128: a word that quoted
    /// 127 bytes or 129 whole, or that escaped a carriage return alone, would print another sentence. A row
    /// of the form the sentence shows with a bound written `01` is refused by the same sentence, which states
    /// how a bound is written: a reader that took `01` for 1 would read the file and print a verdict. So is
    /// a row with a bound written `1.0`, which a reader that took the digits ahead of the point would read. A
    /// line of 129 bytes in 128 characters is quoted by its start: a word that counted characters would quote
    /// it whole. A line of 129 bytes whose byte 128 ends a character of two bytes is quoted through that
    /// character: a word that dropped a character of two bytes from the end of what it quotes would quote
    /// one character less. `listed` owes each of these files the same end: status 2, the refusal that names
    /// the file and nothing on standard output. One of them holds a whole entry ahead of a form line that
    /// ends the text, so a `listed` that printed each entry as it read it, and refused the tail behind the
    /// first entry's lines, would leave that entry on standard output.
    #[test]
    fn compare_ends_2_for_a_file_its_reader_refuses() {
        /// What the sentence says of a line that is no line of an entry in its place, behind the line's number.
        const PLACE: &str = "is no line of an entry in its place: an entry is the line format-set=1, then \
                             executable-sha256= with 64 lowercase hexadecimal digits, then its rows \
                             family=<name> reads=<low>-<high> writes=<low>-<high>, with a name of one or \
                             more ASCII letters and digits and each bound written in ASCII decimal digits, \
                             at most 4294967295, with no leading zero but for 0";
        let files = Files::new("refused");
        let whole = print(BUILD_A, ROWS);
        let other = print(BUILD_A, &rows_with(CENSUS, "release=1"));
        let twice = print(BUILD_A, &format!("{ROWS}{CENSUS}\n"));
        let downward = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=2-1 writes=1-1"),
        );
        let orphan = format!("{BUILD_A}\n{ROWS}");
        let undigested = format!("format-set=1\n{ROWS}");
        let ended = format!("{whole}format-set=1\n");
        let early = format!("{CENSUS}\n{whole}");
        let second_form = whole.replace("format-set=1", "format-set=2");
        assert_ne!(second_form, whole, "premise: the form line is changed");
        let returned = whole.replace('\n', "\r\n");
        let zeroed = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=01-1 writes=1-1"),
        );
        let pointed = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=1.0-2 writes=1-1"),
        );
        // 100 bytes, a backslash and 27 bytes more: 128 in all, the most that is quoted whole.
        let bound = format!("{}\\{}", "x".repeat(100), "y".repeat(27));
        let at_bound = format!("{bound}\n{whole}");
        let above = format!("{bound}z\n{whole}");
        // 127 bytes and a character of two bytes: 129 bytes in 128 characters.
        let counted = format!("{}\u{e9}\n{whole}", "x".repeat(127));
        // 126 bytes, a character of two bytes that ends at byte 128, and one byte more: 129 in all.
        let clipped = format!("{}\u{e9}z\n{whole}", "x".repeat(126));
        // 127 bytes, then a character of two bytes that ends at byte 129, then ten bytes more: 139 in all.
        let long = format!("{}\u{e9}{}\n{whole}", "x".repeat(127), "y".repeat(10));
        for (file, refusal) in [
            (
                &other,
                format!("line 6 {PLACE}; the line reads \"release=1\""),
            ),
            (
                &twice,
                "line 29 names a family that an earlier row of its entry names; the line reads \
                 \"family=Census reads=1-1 writes=1-1\""
                    .to_owned(),
            ),
            (
                &downward,
                "line 6 states a range that runs high to low; the line reads \
                 \"family=Census reads=2-1 writes=1-1\""
                    .to_owned(),
            ),
            (
                &orphan,
                format!("line 1 {PLACE}; the line reads \"{BUILD_A}\""),
            ),
            (
                &undigested,
                format!(
                    "line 2 {PLACE}; the line reads \"family=ShardRecord reads=2-4 writes=2-4\""
                ),
            ),
            (
                &ended,
                format!("line 30 {PLACE}; the text ends ahead of that line"),
            ),
            (
                &early,
                format!("line 1 {PLACE}; the line reads \"family=Census reads=1-1 writes=1-1\""),
            ),
            (
                &second_form,
                format!("line 1 {PLACE}; the line reads \"format-set=2\""),
            ),
            (
                &returned,
                format!("line 1 {PLACE}; the line reads \"format-set=1\\r\""),
            ),
            (
                &zeroed,
                format!("line 6 {PLACE}; the line reads \"family=Census reads=01-1 writes=1-1\""),
            ),
            (
                &pointed,
                format!("line 6 {PLACE}; the line reads \"family=Census reads=1.0-2 writes=1-1\""),
            ),
            (
                &at_bound,
                format!(
                    "line 1 {PLACE}; the line reads \"{}\\\\{}\"",
                    "x".repeat(100),
                    "y".repeat(27)
                ),
            ),
            (
                &above,
                format!(
                    "line 1 {PLACE}; the line holds 129 bytes and opens \"{}\\\\{}\"",
                    "x".repeat(100),
                    "y".repeat(27)
                ),
            ),
            (
                &counted,
                format!(
                    "line 1 {PLACE}; the line holds 129 bytes and opens \"{}\"",
                    "x".repeat(127)
                ),
            ),
            (
                &clipped,
                format!(
                    "line 1 {PLACE}; the line holds 129 bytes and opens \"{}\u{e9}\"",
                    "x".repeat(126)
                ),
            ),
            (
                &long,
                format!(
                    "line 1 {PLACE}; the line holds 139 bytes and opens \"{}\"",
                    "x".repeat(127)
                ),
            ),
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
            assert_eq!(
                files.said(&["listed".as_ref(), "printed".as_ref()]),
                refused(&format!("\"printed\": {refusal}")),
                "listed over the file that compare refused as its printed one: {refusal}"
            );
        }
    }

    /// `compare` gives each build of the printed file its own verdict, in the file's order, and ends 0 only
    /// where each is `equal`; a printed file that holds no build ends 1 with the one line that says so. A
    /// build is held to every listed entry of its digest: where another entry of that digest holds other
    /// rows, ahead of the equal entry or behind it, the verdict is that entry's first difference. Where two
    /// entries of the digest each hold other rows, the verdict is that of the first of them in the file's
    /// order, with the family it differs in and the row of each side: a `compare` that took the last unequal
    /// entry, or the first family of the set in which any entry differs, would name the other family in one
    /// of the two orders.
    /// `compare` evaluates each printed build independently, even when builds share a digest.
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
        let whole = print(BUILD_A, ROWS);
        let equal = format!("{BUILD_A} equal\n");
        let differing = format!("{BUILD_A} differs family=Census held=listed\nlisted {CENSUS}\n");
        for (printed, report) in [
            (format!("{whole}{lacking}"), format!("{equal}{differing}")),
            (format!("{lacking}{whole}"), format!("{differing}{equal}")),
        ] {
            assert_eq!(
                compare(&files, &listed, &printed),
                reported(1, &report),
                "two printed builds of one digest, where a verdict kept for the digest repeats the first: {report}"
            );
        }
        let receipt = "family=Receipt reads=1-1 writes=1-1";
        let in_receipt = print(
            BUILD_A,
            &rows_with(receipt, "family=Receipt reads=1-2 writes=1-1"),
        );
        let in_census = print(
            BUILD_A,
            &rows_with(CENSUS, "family=Census reads=1-2 writes=1-1"),
        );
        assert_eq!(
            compare(&files, &format!("{in_receipt}{in_census}"), &whole),
            differs(
                "Receipt",
                "both",
                "listed family=Receipt reads=1-2 writes=1-1\nprinted family=Receipt reads=1-1 writes=1-1\n"
            )
        );
        assert_eq!(
            compare(&files, &format!("{in_census}{in_receipt}"), &whole),
            differs(
                "Census",
                "both",
                "listed family=Census reads=1-2 writes=1-1\nprinted family=Census reads=1-1 writes=1-1\n"
            )
        );
    }

    /// `listed` and `compare` read a valid file of sets above a mebibyte: 1,164 whole sets of 1,145 bytes
    /// each, 1,332,780 bytes, every one of another digest. `listed` prints the file back and ends 0, and
    /// `compare` ends 0 with `equal` for the file's last build as the one printed build, and with `equal`
    /// for each of the 1,164 builds where the file is the printed one as well. A word that refused a file
    /// above a mebibyte would end 2 with no entry and no verdict.
    #[test]
    fn listed_and_compare_read_a_valid_file_of_prints_above_a_mebibyte() {
        let files = Files::new("mebibyte");
        let build = |number: usize| format!("executable-sha256={number:064x}");
        let prints: Vec<String> = (1..=1164)
            .map(|number| print(&build(number), ROWS))
            .collect();
        let many = prints.concat();
        assert_eq!(
            (prints[0].len(), many.len()),
            (1145, 1_332_780),
            "premise: 1,164 prints of 1,145 bytes stand above a mebibyte"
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

    /// `compare` delivers every verdict of a report that exceeds the memory the process may hold: over two
    /// files within the bound whose verdicts together exceed that memory, it ends 1 with every verdict
    /// written. The listed entry names a family beyond the 26 by 262,144 letters, and each of the printed
    /// file's 1,000 builds of that digest differs in it, so each verdict repeats the name twice and the
    /// report holds more than 500 MiB; a shell sets the address space limit of the run to 256 MiB and becomes
    /// the program. A `compare` that gathered its report ahead of the first write would end there by a failed
    /// allocation, with no status. The case holds that the whole report is delivered under the limit and
    /// claims no instant of a write: a `compare` that held a bounded part of its report ahead of its
    /// writes would pass it. The control shows that the program starts under that limit, apart from
    /// the `formats` dispatch and from what `compare` makes of the two files: its answer to `--version`,
    /// which it gives ahead of that dispatch, is under the limit the answer it gives with none.
    /// Where it is not, the program did not start under the limit, and the case fails with the two answers,
    /// each with its status and both its streams. Behind the control the dispatch owes its answers under the
    /// limit: bare `formats` its usage with status 2, so a dispatch that passes the limit fails the case, and
    /// every other end of `compare` fails the case, a refusal of the long name among them.
    /// The directory is read back directly behind the start under the limit that the control makes, ahead
    /// of the control's judgment, and behind the probe: a start under the limit that left a file there fails
    /// the case by the directory, whether or not the program then ran.
    #[test]
    fn compare_delivers_every_verdict_of_a_report_above_its_memory_limit() {
        const PROGRAM: &str = env!("CARGO_BIN_EXE_kestrike-inspect");
        let files = Files::new("streamed");
        let long = format!("family={} reads=1-1 writes=1-1", "x".repeat(1 << 18));
        let whole = print(BUILD_A, ROWS);
        files.write("listed", &format!("{whole}{long}\n"));
        files.write("printed", &whole.repeat(1000));
        let before = listing(&files.0);
        let limited = |words: &[&str], errors: Stdio| {
            Command::new("/bin/sh")
                .env_clear()
                .current_dir(&files.0)
                .args(["-c", "ulimit -v 262144 && exec \"$@\"", "sh", PROGRAM])
                .args(words)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(errors)
                .spawn()
                .unwrap()
        };
        let usage = refused(USAGE);
        assert_eq!(
            files.said(&[]),
            usage,
            "premise: with no limit, bare `formats` prints its usage and ends 2"
        );
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        let said = |output: &Output| (status(output), text(&output.stdout), text(&output.stderr));
        let version = Command::new(PROGRAM)
            .env_clear()
            .current_dir(&files.0)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            status(&version).is_some() && version.stdout.starts_with(b"kestrike-inspect "),
            "premise: with no limit, `--version` prints the program's version and ends with a status: {version:?}"
        );
        let control = limited(&["--version"], Stdio::piped())
            .wait_with_output()
            .unwrap();
        assert_eq!(
            listing(&files.0),
            before,
            "the start under the limit changed the directory"
        );
        assert!(
            said(&control) == said(&version),
            "premise: the program starts under an address space limit of 256 MiB, where it answers \
             --version as it does under none: under the limit {control:?}, under none {version:?}"
        );
        let probe = limited(&["formats"], Stdio::piped())
            .wait_with_output()
            .unwrap();
        assert_eq!(
            listing(&files.0),
            before,
            "the probe under the limit changed the directory"
        );
        assert_eq!(
            said(&probe),
            usage,
            "the program starts under the limit, so bare `formats` owes its usage there: a dispatch that \
             passes the limit fails the case"
        );
        let mut run = limited(&["formats", "compare", "listed", "printed"], Stdio::null());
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

    /// A command line that names none of the three words, the word `compatible` among such lines, or gives
    /// `listed` or `compare` another count of files, a third file behind the two of `compare` among them,
    /// which a word that read its first two files and passed over the rest would answer with a verdict, ends 2 with
    /// the usage and no verdict, and so does a `built` with no `--record` or a second one, an option with no
    /// value, another option, two `--laid` paths of one last name or one of no last name. A file that cannot
    /// be read as text within the word's bound ends 2 as well, the record of `built` among them: an
    /// absent file, a directory, which is no regular file, bytes that are no UTF-8 and a file one byte above
    /// the bound. A file that its user may read and not write, in a directory that user may not write, is no
    /// such file: each word reads it and gives its report, where a word that opened its file for writing as
    /// well would end 2. That last part runs as the user that [`reader`] gives, one that cannot open such a
    /// file for writing: where the case's user opens it all the same, as the superuser does, the two words
    /// run as another user that owns the directory and its files, and a user that cannot change to one
    /// fails the case.
    #[test]
    fn a_refused_command_line_and_an_unreadable_file_end_2() {
        let files = Files::new("usage");
        files.write("whole", &print(BUILD_A, ROWS));
        let usage = refused(USAGE);
        let lines: [&[&str]; 16] = [
            &[],
            &["listed"],
            &["listed", "whole", "whole"],
            &["compare", "whole"],
            &["compare", "whole", "whole", "whole"],
            &["compatible", "whole", "whole"],
            &["compatible", "a", "b"],
            &["equal", "whole", "whole"],
            &["built"],
            &["built", "whole"],
            &["built", "--record"],
            &["built", "--record", "whole", "--record", "whole"],
            &["built", "--record", "whole", "--laid"],
            &["built", "--record", "whole", "--sets", "whole"],
            &[
                "built", "--record", "whole", "--laid", "a/whole", "--laid", "b/whole",
            ],
            &["built", "--record", "whole", "--laid", ".."],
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
            let lines: [&[&str]; 4] = [
                &["listed", name],
                &["compare", name, "whole"],
                &["compare", "whole", name],
                &["built", "--record", name],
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
            refused(
                "\"bound\": line 1 is no line of an entry in its place: an entry is the line format-set=1, \
                 then executable-sha256= with 64 lowercase hexadecimal digits, then its rows family=<name> \
                 reads=<low>-<high> writes=<low>-<high>, with a name of one or more ASCII letters and digits \
                 and each bound written in ASCII decimal digits, at most 4294967295, with no leading zero \
                 but for 0; the line reads \"\""
            ),
            "a file at the bound is read, and refused by its first line"
        );
        let mode = |name: &str, mode: u32| {
            fs::set_permissions(files.0.join(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("whole", 0o400);
        mode(".", 0o500);
        let user = reader(&files.0, &files.0.join("whole"));
        let said = ["listed", "compare"].map(|word| {
            let files_given = if word == "listed" { 1 } else { 2 };
            let mut words = vec![OsStr::new(word)];
            words.resize(1 + files_given, OsStr::new("whole"));
            files.said_as(&words, user)
        });
        mode(".", 0o700);
        assert_eq!(
            said,
            [
                reported(0, &print(BUILD_A, ROWS)),
                reported(0, &format!("{BUILD_A} equal\n")),
            ],
            "each word reads a file its user may only read"
        );
    }

    /// A pipe with no writer as a word's file is refused at once: each word, with the pipe in each place of a
    /// file, ends 2 with the reader's line for a file that is no regular file and no report, inside the ten
    /// seconds of [`ended`]. A word that opened its file as a regular file is opened would wait there for
    /// the pipe's writer, be killed at that limit and fail the case. Each of the four runs is held to the
    /// directory's listing, which lists the pipe by its name, mode and times and does not open it: a run
    /// that left an entry behind its refusal, or changed one, fails the case.
    #[test]
    fn a_pipe_with_no_writer_as_a_file_ends_2_and_waits_for_no_writer() {
        let files = Files::new("pipe");
        files.write("whole", &print(BUILD_A, ROWS));
        fifo(&files.0.join("pipe"));
        let lines: [&[&str]; 4] = [
            &["listed", "pipe"],
            &["compare", "pipe", "whole"],
            &["compare", "whole", "pipe"],
            &["built", "--record", "pipe"],
        ];
        for words in lines {
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&files.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            let before = listing(&files.0);
            let output = ended(command).unwrap();
            assert_eq!(
                listing(&files.0),
                before,
                "the run changed the directory: {words:?}"
            );
            let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
            assert_eq!(
                (status(&output), text(&output.stdout), text(&output.stderr)),
                refused("reading \"pipe\": not a regular file"),
                "{words:?}"
            );
        }
    }

    /// A report that cannot be written ends 2 and not by its verdict: on a device that takes no byte, on a
    /// descriptor opened for reading alone, on a regular file at the process's file size limit, where the
    /// word takes the limit's signal as the write's error, and on a pipe whose reader has gone. The run at
    /// the limit sets it to zero between fork and exec, with the signal's default action and the signal
    /// unblocked, and the premise's shell starts the same way, so a runner that ignores or blocks the signal
    /// hands neither down: a word that kept the signal's default disposition would
    /// end by the signal, with no status, as the premise's shell does. Each run's standard error is the one
    /// line that names the write with the kernel's error for that stream: a word that took a refused write
    /// for a written report would end by its verdict, and one that named the write and no cause would print
    /// a shorter line.
    /// The case covers `compare` of an equal and of a differing pair and `listed` of one file on each stream.
    /// With standard output closed at the program's start the runtime opens the null device in its place,
    /// which takes the report: each of the three runs ends by its verdict, 0, 1 and 0, with nothing on
    /// standard error.
    #[test]
    fn a_report_that_cannot_be_written_ends_2() {
        use std::os::unix::process::CommandExt;
        const PROGRAM: &str = env!("CARGO_BIN_EXE_kestrike-inspect");
        let files = Files::new("unwritten");
        let whole = files.write("whole", &print(BUILD_A, ROWS));
        let lacking = files.write("lacking", &print(BUILD_A, &rows_with(CENSUS, "")));
        assert_eq!(
            files.said(&["compare".as_ref(), whole, lacking]),
            differs("Census", "listed", &format!("listed {CENSUS}\n")),
            "premise: the second pair's compare differs and ends 1 where its report is written"
        );
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let unwritable = fs::File::open(files.0.join("whole")).unwrap();
        let report = files.0.join("report");
        assert_eq!(
            limit_s_signal(fs::File::create(&report).unwrap()),
            Some(libc::SIGXFSZ),
            "premise: a write at the limit ends a process by the limit's signal"
        );
        let at_limit = fs::OpenOptions::new().write(true).open(&report).unwrap();
        let runs = [
            (&["compare".as_ref(), whole, whole][..], 0),
            (&["compare".as_ref(), whole, lacking], 1),
            (&["listed".as_ref(), whole], 0),
        ];
        for (out, limit, cause) in [
            (full, None, "No space left on device (os error 28)"),
            (unwritable, None, "Bad file descriptor (os error 9)"),
            (at_limit, Some(0), "File too large (os error 27)"),
            (super::closed_pipe(), None, "Broken pipe (os error 32)"),
        ] {
            for (words, _) in runs {
                let before = listing(&files.0);
                let mut command = Command::new(PROGRAM);
                command
                    .env_clear()
                    .current_dir(&files.0)
                    .arg("formats")
                    .args(words)
                    .stdin(Stdio::null())
                    .stdout(out.try_clone().unwrap());
                let output = match limit {
                    Some(bytes) => limited(&mut command, bytes),
                    None => command.output().unwrap(),
                };
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert_eq!(
                    status(&output),
                    Some(2),
                    "{words:?}: an unwritten report ends 2 whatever the verdict: {stderr}"
                );
                assert_eq!(
                    stderr,
                    format!("kestrike-inspect: formats: writing the report: {cause}\n"),
                    "{words:?}"
                );
                assert_eq!(listing(&files.0), before, "a run changed the directory");
            }
        }
        for (words, verdict) in runs {
            let before = listing(&files.0);
            let mut command = Command::new(PROGRAM);
            command
                .env_clear()
                .current_dir(&files.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
            unsafe {
                command.pre_exec(|| match libc::close(1) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
            let output = command.output().unwrap();
            assert_eq!(
                (
                    status(&output),
                    String::from_utf8_lossy(&output.stderr).as_ref()
                ),
                (Some(verdict), ""),
                "{words:?} with standard output closed at the start: the null device takes the report"
            );
            assert_eq!(listing(&files.0), before, "a run changed the directory");
        }
    }

    /// The outputs of the fixture's build record, in the order of their names.
    const OUTPUTS: [&str; 7] = [
        "kestrike-bind",
        "kestrike-client",
        "kestrike-inspect",
        "kestrike-owner",
        "kestrike-reconciler",
        "kestrike-record",
        "kestrike-soak",
    ];

    /// The commit the fixture's record names as its source revision.
    const COMMIT: &str = "4203e75750356301cee51d23affda72c71fe6414";

    /// The file `name` of the fixture `tests/support/build_record/`: the record written by hand or the rows.
    /// The fixture's `programs.rs` holds the text of the seven programs that stand in for a build's outputs,
    /// six that print a set and the owner's, which refuses every command line; [`lay`] writes them into a
    /// case's directory.
    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/support/build_record")
            .join(name)
    }

    /// The SHA-256 of the file at `path` as `/usr/bin/sha256sum` prints it, which no code of the inspector
    /// computes.
    fn sha256sum(path: &Path) -> String {
        let summed = Command::new("/usr/bin/sha256sum")
            .arg(path)
            .output()
            .unwrap();
        assert!(summed.status.success(), "sha256sum {path:?}: {summed:?}");
        let printed = String::from_utf8(summed.stdout).unwrap();
        printed.split_once(' ').unwrap().0.to_owned()
    }

    /// The six outputs that print a set: each but the owner.
    fn printing() -> impl Iterator<Item = &'static str> {
        OUTPUTS.into_iter().filter(|name| *name != "kestrike-owner")
    }

    /// Lays the fixture into `files`: the record as `record`, each program under its output's name, written
    /// from the text of the fixture's `programs.rs`, and for each output that prints a capture `<name>.set`,
    /// the set under the digest `sha256sum` prints for the written program. Returns the record's text. The
    /// premise holds the fixture's rows to the rows written out above.
    fn lay(files: &Files) -> String {
        let rows = fs::read_to_string(fixture("rows")).unwrap();
        assert_eq!(rows, ROWS, "premise: the fixture's rows");
        for name in OUTPUTS {
            files.write(name, &programs::text(name));
        }
        fs::copy(fixture("record"), files.0.join("record")).unwrap();
        for name in printing() {
            let digest = format!("executable-sha256={}", sha256sum(&files.0.join(name)));
            files.write(&format!("{name}.set"), &print(&digest, ROWS));
        }
        fs::read_to_string(fixture("record")).unwrap()
    }

    /// The words of `built` over the record `record` with each path of `laid` and of `printed`.
    fn built<'a>(laid: &[&'a OsStr], printed: &[&'a OsStr]) -> Vec<&'a OsStr> {
        let mut words: Vec<&OsStr> = vec!["built".as_ref(), "--record".as_ref(), "record".as_ref()];
        for path in laid {
            words.extend([OsStr::new("--laid"), path]);
        }
        for path in printed {
            words.extend([OsStr::new("--printed"), path]);
        }
        words
    }

    /// The report of `built` over the fixture's record: the line of the record's digest, which `sha256sum`
    /// prints, and of its revision; each output's line of the record with the verdict `verdict` gives its
    /// name; and `rest`.
    fn report(record: &str, verdict: impl Fn(&str) -> String, rest: &str) -> String {
        let digest = sha256sum(&fixture("record"));
        let mut report = format!("build-record-sha256={digest} source-revision={COMMIT}\n");
        for line in record.lines().filter(|line| line.starts_with("output=")) {
            let name = line["output=".len()..].split(' ').next().unwrap();
            report.push_str(&format!("{line} {}\n", verdict(name)));
        }
        report + rest
    }

    /// Each output of the fixture as a word, a path relative to the case's directory.
    fn outputs() -> Vec<&'static OsStr> {
        OUTPUTS.into_iter().map(OsStr::new).collect()
    }

    /// `built` ends 0 where every output of the record has a laid file of the record's digest and every
    /// capture given is equal: its lines are the record's digest and revision, each output's line with
    /// `equal` and the laid path, each capture's digest line with `equal`, and the two counts. A second run
    /// prints the same lines, so no line holds a time, and each run leaves the directory as it stood. The
    /// second run reads files that its user may read and not write, in a directory that user may not write,
    /// where a `built` that opened a file for writing as well would end otherwise; it runs as the user that
    /// [`reader`] gives, one that cannot open such a file for writing: where the case's user opens it all
    /// the same, as the superuser does, the run is made as another user that owns the directory and its
    /// files, and a user that cannot change to one fails the case. The
    /// owner's line keeps the record's `because=it-prints-none` and the digest of the inspector, whose set
    /// stands for it. The binder's capture is given a second time: it gets a verdict line of its own, and
    /// the last line counts the record's six sets as with one capture of each, where a `built` that counted
    /// the captures in the place of the record's sets that an equal capture states would print 7 of 6.
    #[test]
    fn built_ends_0_twice_with_equal_lines_where_every_laid_file_and_every_capture_is_equal() {
        let files = Files::new("built-equal");
        let record = lay(&files);
        let given: Vec<&str> = printing().chain(["kestrike-bind"]).collect();
        let captures: Vec<String> = given.iter().map(|name| format!("{name}.set")).collect();
        let captures: Vec<&OsStr> = captures.iter().map(OsStr::new).collect();
        let equal: String = given
            .iter()
            .map(|name| {
                let digest = sha256sum(&files.0.join(name));
                format!("executable-sha256={digest} equal\n")
            })
            .collect();
        let whole = report(
            &record,
            |name| format!("equal path={name}"),
            &format!("{equal}laid=7/7 printed=6/6\n"),
        );
        let inspector = sha256sum(&files.0.join("kestrike-inspect"));
        let owner = format!(
            "set-printed-by={inspector} because=it-prints-none equal path=kestrike-owner\n"
        );
        assert!(whole.contains(&owner), "premise: the owner's line: {whole}");
        let words = built(&outputs(), &captures);
        assert_eq!(files.said(&words), reported(0, &whole));
        let mode = |name: &OsStr, mode: u32| {
            fs::set_permissions(files.0.join(name), fs::Permissions::from_mode(mode)).unwrap();
        };
        for name in outputs().into_iter().chain(captures.iter().copied()) {
            mode(name, 0o400);
        }
        mode("record".as_ref(), 0o400);
        mode(".".as_ref(), 0o500);
        let user = reader(&files.0, &files.0.join("record"));
        let second = files.said_as(&words, user);
        mode(".".as_ref(), 0o700);
        assert_eq!(
            second,
            reported(0, &whole),
            "a second run prints the same lines, over files its user may only read"
        );
    }

    /// `built` ends 1 with `differs` and the digest it computed for a laid file that differs from the
    /// record's output of its name: in one byte, and for two laid files that hold each other's bytes, the
    /// binder's under the client's name and the client's under the binder's. A `built` that matched a laid
    /// file to an output by its digest alone would read the two as equal.
    #[test]
    fn built_ends_1_with_differs_for_one_changed_byte_and_for_two_laid_files_that_swap_names() {
        let files = Files::new("built-differs");
        let record = lay(&files);
        let soak = files.0.join("kestrike-soak");
        let mut bytes = fs::read(&soak).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&soak, &bytes).unwrap();
        let changed = sha256sum(&soak);
        let verdict = |name: &str| match name {
            "kestrike-soak" => format!("differs laid-sha256={changed} path=kestrike-soak"),
            _ => format!("equal path={name}"),
        };
        assert_eq!(
            files.said(&built(&outputs(), &[])),
            reported(1, &report(&record, verdict, "laid=6/7 printed=0/6\n"))
        );
        files.write("kestrike-soak", &programs::text("kestrike-soak"));
        let swapped = Files::new("built-swapped");
        let (binder, client) = (
            swapped.0.join("kestrike-bind"),
            swapped.0.join("kestrike-client"),
        );
        swapped.write("kestrike-bind", &programs::text("kestrike-client"));
        swapped.write("kestrike-client", &programs::text("kestrike-bind"));
        let mut laid = outputs();
        (laid[0], laid[1]) = (binder.as_os_str(), client.as_os_str());
        let verdict = |name: &str| match name {
            "kestrike-bind" => format!(
                "differs laid-sha256={} path={}",
                sha256sum(&files.0.join("kestrike-client")),
                binder.display()
            ),
            "kestrike-client" => format!(
                "differs laid-sha256={} path={}",
                sha256sum(&files.0.join("kestrike-bind")),
                client.display()
            ),
            _ => format!("equal path={name}"),
        };
        assert_eq!(
            files.said(&built(&laid, &[])),
            reported(1, &report(&record, verdict, "laid=5/7 printed=0/6\n"))
        );
    }

    /// The end of `command` with its two streams. A thread reads each stream while the child runs, so the
    /// child waits at neither, and the wait for its end is bounded at sixty seconds, which leaves room for
    /// a loaded host: a child that still runs then is killed and the case fails. The bound holds an open
    /// that waits for a pipe's writer.
    fn ended_while_read(mut command: Command) -> Output {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = |mut stream: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                stream.read_to_end(&mut bytes).map(|_| bytes)
            })
        };
        let stdout = reader(Box::new(child.stdout.take().unwrap()));
        let stderr = reader(Box::new(child.stderr.take().unwrap()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the command waited at a pipe: {command:?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        Output {
            status,
            stdout: stdout.join().unwrap().unwrap(),
            stderr: stderr.join().unwrap().unwrap(),
        }
    }

    /// `built` judges every output where one has no laid file and a pipe with no writer stands at another's
    /// path: the first reads `missing`, the second `unread` with its path, each other output reads `equal`
    /// behind them, and the run ends 1 inside the sixty seconds of [`ended_while_read`]. A `built` that
    /// stopped at the first output it could not judge would print no line behind it, and one that opened a
    /// laid file as a regular file is opened would wait at the pipe for a writer. The pipe stands in a
    /// directory of its own, and the run is held to leaving the case's directory as it stood.
    #[test]
    fn built_judges_every_output_where_one_has_no_laid_file_and_a_pipe_stands_at_another_s_path() {
        let files = Files::new("built-missing");
        let record = lay(&files);
        let pipes = Files::new("built-pipe");
        let pipe = pipes.0.join("kestrike-record");
        fifo(&pipe);
        let laid: Vec<&OsStr> = OUTPUTS
            .into_iter()
            .filter(|name| *name != "kestrike-inspect")
            .map(|name| match name {
                "kestrike-record" => pipe.as_os_str(),
                _ => OsStr::new(name),
            })
            .collect();
        let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
        command
            .env_clear()
            .current_dir(&files.0)
            .arg("formats")
            .args(built(&laid, &[]))
            .stdin(Stdio::null());
        let before = listing(&files.0);
        let output = ended_while_read(command);
        assert_eq!(listing(&files.0), before, "the run changed the directory");
        let verdict = |name: &str| match name {
            "kestrike-inspect" => "missing".to_owned(),
            "kestrike-record" => format!("unread path={}", pipe.display()),
            _ => format!("equal path={name}"),
        };
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        assert_eq!(
            (status(&output), text(&output.stdout), text(&output.stderr)),
            reported(1, &report(&record, verdict, "laid=5/7 printed=0/6\n"))
        );
    }

    /// `built` ends 1 where every output has an equal laid file and something else is not equal: a further
    /// laid file, which reads `unrecorded` with the digest `built` computed for it, and a directory under no
    /// output's name, which reads `unrecorded unread`; a capture that states a digest outside the record,
    /// which reads `absent`; and a capture of the soak program's digest with one row changed, which reads
    /// `differs` with that family and both rows, and leaves the record's set of that digest out of the
    /// count. A `built` that passed over the captures it was given would end 0 over the last two. A capture
    /// that holds no set gets the one line `absent: the printed file states no build` beside seven equal
    /// outputs, and the run ends 1 with nothing on standard error: a `built` that asked only that each set
    /// of a capture be equal would end 0 over a capture of no set. It ends 1 as well where an equal capture
    /// stands beside the one of no set, with that capture's verdict and one printed set of six in its last
    /// line: a `built` that counted the equal sets over all its captures together would end 0 there.
    #[test]
    fn built_ends_1_for_a_further_laid_file_and_for_a_capture_that_is_not_equal_to_the_record_s_set()
     {
        let files = Files::new("built-further");
        let record = lay(&files);
        let further = files.write("further", "a file of no output\n");
        let digest = sha256sum(&files.0.join("further"));
        let other = Files::new("built-directory");
        let mut laid = outputs();
        laid.extend([further, other.0.as_os_str()]);
        let equal = |name: &str| format!("equal path={name}");
        let unrecorded = format!(
            "unrecorded laid-sha256={digest} path=further\nunrecorded unread path={}\n",
            other.0.display()
        );
        assert_eq!(
            files.said(&built(&laid, &[])),
            reported(
                1,
                &report(
                    &record,
                    equal,
                    &format!("{unrecorded}laid=7/7 printed=0/6\n")
                )
            )
        );
        let outside = files.write("outside.set", &print(BUILD_A, ROWS));
        let binder = sha256sum(&files.0.join("kestrike-bind"));
        let binder = format!("executable-sha256={binder}");
        let captures = [outside, OsStr::new("kestrike-bind.set")];
        assert_eq!(
            files.said(&built(&outputs(), &captures)),
            reported(
                1,
                &report(
                    &record,
                    equal,
                    &format!("{BUILD_A} absent\n{binder} equal\nlaid=7/7 printed=1/6\n")
                )
            )
        );
        let frame = "family=Frame reads=3-3 writes=3-3";
        let wider = "family=Frame reads=3-3 writes=3-4";
        let soak = sha256sum(&files.0.join("kestrike-soak"));
        let soak = format!("executable-sha256={soak}");
        let changed = files.write("changed.set", &print(&soak, &rows_with(frame, wider)));
        let differs =
            format!("{soak} differs family=Frame held=both\nlisted {frame}\nprinted {wider}\n");
        assert_eq!(
            files.said(&built(&outputs(), &[changed])),
            reported(
                1,
                &report(&record, equal, &format!("{differs}laid=7/7 printed=0/6\n"))
            )
        );
        let empty = files.write("empty.set", "");
        assert_eq!(
            files.said(&built(&outputs(), &[empty])),
            reported(
                1,
                &report(
                    &record,
                    equal,
                    "absent: the printed file states no build\nlaid=7/7 printed=0/6\n"
                )
            )
        );
        assert_eq!(
            files.said(&built(
                &outputs(),
                &[empty, OsStr::new("kestrike-bind.set")]
            )),
            reported(
                1,
                &report(
                    &record,
                    equal,
                    &format!(
                        "absent: the printed file states no build\n{binder} equal\nlaid=7/7 printed=1/6\n"
                    )
                )
            )
        );
    }

    /// `record` with its line `number`, counted from 1, replaced by `to`. The premise holds the line that
    /// is replaced to the opening `was`.
    fn with_line(record: &str, number: usize, was: &str, to: &str) -> String {
        let mut lines: Vec<&str> = record.lines().collect();
        assert!(
            lines[number - 1].starts_with(was),
            "premise: line {number} opens with {was}"
        );
        lines[number - 1] = to;
        lines.join("\n") + "\n"
    }

    /// `built` refuses a record whole, at status 2 with nothing on standard output, for each fault of its
    /// form, by the record's line: a line that is no line of a record in its place, the form line, an output
    /// line, a set's form line and a row among them, and an output that states `because=` for its own print;
    /// a revision with `-dirty`, in upper case or of 39 digits; an output's name out of the names' order; a
    /// name and a digest that two outputs share; an output that takes another file's set with no
    /// `because=`; an owner's line that names a digest of no output, or the binder's, where the form names
    /// the inspector's, and one that names the owner's own; another output than the owner that states
    /// `because=` with the inspector's digest; a
    /// set that no output prints, here one under the owner's digest, a second set of one digest and a set
    /// with no row; and a row whose range runs high to low or whose family stands twice in its set. Each
    /// record is the fixture with one line changed, but for four. Three are the fixture cut at a line's
    /// end: behind its last digest line, for the set with no row, and ahead of its last set, the soak
    /// program's, for an output whose set the record does not hold and, with that output's line changed as
    /// well, for one that takes the inspector's set with a `because=`. A reader that let any output take
    /// any printed set would read the owner's line with the binder's digest and the last of those cuts as
    /// records. The fourth is the fixture without its last byte: it holds every line of the record and no
    /// line feed behind the last one, where the form ends each line by one, and is refused by its last
    /// line. A reader that split the text at its line feeds and asked for none behind the last line would
    /// read it as the record and print `laid=7/7`. A capture that its reader refuses ends 2 as well, with
    /// the sentence that `compare` writes for such a file: it names the capture, states the refusal with the
    /// number the line has in the capture and quotes the line, where a `built` that printed the refusal's
    /// name and number alone would leave the line and its rule to a second read of the capture. The refusal
    /// is held for the refused capture alone and for it behind a capture that is equal, with nothing on
    /// standard output each time: a `built` that passed over a refusal where one capture is given would
    /// print its report, and one that judged each capture as it read it would print the lines of the record
    /// and the first capture's verdict ahead of the refusal. The laid files are whole in each run, so a
    /// `built` that judged them beside a record it should refuse would print lines.
    #[test]
    fn built_ends_2_with_no_line_for_a_record_that_is_not_of_its_form_and_for_a_refused_capture() {
        let files = Files::new("built-refused");
        let record = lay(&files);
        let digest = |name: &str| sha256sum(&files.0.join(name));
        let output = |name: &str, own: &str, set: &str| {
            format!("output={name} executable-sha256={own} set-printed-by={set}")
        };
        let (binder, client, inspector, owner, soak) = (
            digest("kestrike-bind"),
            digest("kestrike-client"),
            digest("kestrike-inspect"),
            digest("kestrike-owner"),
            digest("kestrike-soak"),
        );
        let because = "because=it-prints-none";
        let place =
            |number: usize| format!("line {number} is no line of a build record in its place");
        let revision = "line 2 states no revision of 40 or 64 lowercase hexadecimal digits";
        let rows: Vec<(usize, &str, String, String)> = vec![
            (1, "build-record=1", "build-record=2".to_owned(), place(1)),
            (
                3,
                "output=kestrike-bind ",
                "output=kestrike-bind".to_owned(),
                place(3),
            ),
            (
                3,
                "output=kestrike-bind ",
                format!("{} {because}", output("kestrike-bind", &binder, &binder)),
                place(3),
            ),
            (12, "family=ShardRecord ", "release=1".to_owned(), place(12)),
            (38, "format-set=1", "format-set=2".to_owned(), place(38)),
            (
                2,
                "source-revision=",
                format!("source-revision={COMMIT}-dirty"),
                revision.to_owned(),
            ),
            (
                2,
                "source-revision=",
                format!("source-revision={}", COMMIT.to_uppercase()),
                revision.to_owned(),
            ),
            (
                2,
                "source-revision=",
                format!("source-revision={}", &COMMIT[..39]),
                revision.to_owned(),
            ),
            (
                4,
                "output=kestrike-client ",
                output("kestrike-zz", &client, &client),
                "line 5 names an output out of the order of the names".to_owned(),
            ),
            (
                4,
                "output=kestrike-client ",
                output("kestrike-bind", &client, &client),
                "line 4 names an output that an earlier line names".to_owned(),
            ),
            (
                6,
                "output=kestrike-owner ",
                format!(
                    "{} {because}",
                    output("kestrike-owner", &inspector, &binder)
                ),
                "line 6 states a digest that an earlier output holds".to_owned(),
            ),
            (
                6,
                "output=kestrike-owner ",
                format!(
                    "{} {because}",
                    output("kestrike-owner", &owner, &"a".repeat(64))
                ),
                "line 6 takes the set of another file than kestrike-inspect".to_owned(),
            ),
            (
                6,
                "output=kestrike-owner ",
                format!("{} {because}", output("kestrike-owner", &owner, &binder)),
                "line 6 takes the set of another file than kestrike-inspect".to_owned(),
            ),
            (
                6,
                "output=kestrike-owner ",
                output("kestrike-owner", &owner, &inspector),
                "line 6 takes another file's set with no because=".to_owned(),
            ),
            (
                6,
                "output=kestrike-owner ",
                output("kestrike-owner", &owner, &owner),
                "line 6 gives kestrike-owner a set of its own print".to_owned(),
            ),
            (
                9,
                "output=kestrike-soak ",
                format!("{} {because}", output("kestrike-soak", &soak, &inspector)),
                "line 9 states because= for an output other than kestrike-owner".to_owned(),
            ),
            (
                151,
                "executable-sha256=",
                format!("executable-sha256={owner}"),
                "line 150 opens a set that no output of the record prints".to_owned(),
            ),
            (
                151,
                "executable-sha256=",
                format!("executable-sha256={client}"),
                "line 150 opens a second set of one digest".to_owned(),
            ),
            (
                15,
                "family=Census ",
                "family=Census reads=2-1 writes=1-1".to_owned(),
                "line 15 holds a range that runs high to low".to_owned(),
            ),
            (
                15,
                "family=Census ",
                "family=Receipt reads=1-1 writes=1-1".to_owned(),
                "line 16 names a family a second time in its set".to_owned(),
            ),
        ];
        let laid = outputs();
        let mut words = vec![OsStr::new("built"), "--record".as_ref(), "changed".as_ref()];
        for path in &laid {
            words.extend([OsStr::new("--laid"), path]);
        }
        for (number, was, to, sentence) in rows {
            files.write("changed", &with_line(&record, number, was, &to));
            assert_eq!(
                files.said(&words),
                refused(&format!("\"changed\": {sentence}")),
                "line {number} as {to}"
            );
        }
        let cut: Vec<&str> = record.lines().take(151).collect();
        assert!(
            cut[150].starts_with("executable-sha256="),
            "premise: the cut"
        );
        files.write("changed", &(cut.join("\n") + "\n"));
        assert_eq!(
            files.said(&words),
            refused("\"changed\": line 150 opens a set with no row")
        );
        assert_eq!(cut[149], "format-set=1", "premise: the last set opens");
        let unheld = cut[..149].join("\n") + "\n";
        files.write("changed", &unheld);
        assert_eq!(
            files.said(&words),
            refused("\"changed\": line 9 names a set that the record does not hold")
        );
        let taking = format!("{} {because}", output("kestrike-soak", &soak, &inspector));
        files.write(
            "changed",
            &with_line(&unheld, 9, "output=kestrike-soak ", &taking),
        );
        assert_eq!(
            files.said(&words),
            refused("\"changed\": line 9 states because= for an output other than kestrike-owner")
        );
        let unended = record.strip_suffix('\n');
        let unended = unended.expect("premise: a line feed ends the fixture's last line");
        assert_eq!(unended.lines().count(), 177, "premise: the fixture's lines");
        files.write("changed", unended);
        assert_eq!(
            files.said(&words),
            refused("\"changed\": line 177 is not ended by a line feed")
        );
        let capture = files.write("refused.set", "release=1\n");
        let equal = OsStr::new("kestrike-bind.set");
        assert_eq!(
            files.said(&built(&laid, &[equal])).0,
            Some(0),
            "premise: the capture ahead of the refused one is equal"
        );
        for captures in [&[capture][..], &[equal, capture]] {
            assert_eq!(
                files.said(&built(&laid, captures)),
                refused(
                    "\"refused.set\": line 1 is no line of an entry in its place: an entry is the line \
                     format-set=1, then executable-sha256= with 64 lowercase hexadecimal digits, then its \
                     rows family=<name> reads=<low>-<high> writes=<low>-<high>, with a name of one or more \
                     ASCII letters and digits and each bound written in ASCII decimal digits, at most \
                     4294967295, with no leading zero but for 0; the line reads \"release=1\""
                ),
                "{captures:?}"
            );
        }
    }

    /// A report of `built` that cannot be written ends 2 and not by its verdict: on a device that takes no
    /// byte and on a pipe whose reader has gone, for a run whose verdict is 0, every output with its equal
    /// laid file, and for one whose verdict is 1, with no laid file. A `built` that returned its verdict's
    /// status behind a failed write would end 0 or 1. Each run's standard error is the one line that names
    /// the write with the kernel's error for that stream. With standard output closed at the program's
    /// start the runtime opens the null device in its place, which takes the report, and each run ends by
    /// its verdict with nothing on standard error.
    #[test]
    fn built_ends_2_where_its_report_cannot_be_written_whatever_its_verdict() {
        use std::os::unix::process::CommandExt;
        let files = Files::new("built-unwritten");
        lay(&files);
        let (whole, none) = (built(&outputs(), &[]), built(&[], &[]));
        assert_eq!(
            [files.said(&whole).0, files.said(&none).0],
            [Some(0), Some(1)],
            "premise: the two verdicts where the report is written"
        );
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        for (out, cause) in [
            (full, "No space left on device (os error 28)"),
            (super::closed_pipe(), "Broken pipe (os error 32)"),
        ] {
            for words in [&whole, &none] {
                let before = listing(&files.0);
                let output = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"))
                    .env_clear()
                    .current_dir(&files.0)
                    .arg("formats")
                    .args(words)
                    .stdin(Stdio::null())
                    .stdout(out.try_clone().unwrap())
                    .output()
                    .unwrap();
                let stderr = String::from_utf8_lossy(&output.stderr);
                assert_eq!(status(&output), Some(2), "{words:?}: {stderr}");
                assert_eq!(
                    stderr,
                    format!("kestrike-inspect: formats: writing the report: {cause}\n"),
                    "{words:?}"
                );
                assert_eq!(listing(&files.0), before, "a run changed the directory");
            }
        }
        for (words, verdict) in [(&whole, 0), (&none, 1)] {
            let before = listing(&files.0);
            let mut command = Command::new(env!("CARGO_BIN_EXE_kestrike-inspect"));
            command
                .env_clear()
                .current_dir(&files.0)
                .arg("formats")
                .args(words)
                .stdin(Stdio::null());
            // SAFETY: The hook calls the async-signal-safe `close` between fork and exec.
            unsafe {
                command.pre_exec(|| match libc::close(1) {
                    0 => Ok(()),
                    _ => Err(std::io::Error::last_os_error()),
                });
            }
            let output = command.output().unwrap();
            assert_eq!(
                (
                    status(&output),
                    String::from_utf8_lossy(&output.stderr).as_ref()
                ),
                (Some(verdict), ""),
                "{words:?} with standard output closed at the start: the null device takes the report"
            );
            assert_eq!(listing(&files.0), before, "a run changed the directory");
        }
    }
}
