#[cfg(target_os = "linux")]
use std::cell::Cell;
#[cfg(target_os = "linux")]
use std::fs::OpenOptions;
use std::fs::{self, DirBuilder};
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::thread::JoinHandle;
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

use super::{Evidence, Readings, evidence};
#[cfg(target_os = "linux")]
use crate::hardware_host::within::{BESIDE, partner, released, returned_during};
use crate::paths::DEPTH;
use crate::paths::tests::{Scratch, on_main_thread_stack};
use crate::red_green::reasons::tests::{leg, options};
use crate::red_green::reasons::{NO_EVIDENCE, base_reason, head_reason};
use crate::text::{Text, text};

const TEST: &str = "storage::device::table_tests::a_poll_reports_each_completion_once";
const EXPECT: &str = "a poll counts that completion as delivered";

pub(crate) fn mkfifo(path: &Path) {
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.expect("mkfifo starts").success(), "the FIFO is made");
}

/// The value of `F_SETSIG` in Linux's `fcntl.h`.
#[cfg(target_os = "linux")]
const F_SETSIG: libc::c_int = 10;

/// The value of `F_GETSIG` in Linux's `fcntl.h`.
#[cfg(target_os = "linux")]
const F_GETSIG: libc::c_int = 11;

/// `LEASE_WAIT` bounds how long [`write_leased`] repeats `F_SETLEASE` after `EAGAIN` for a file
/// outside NFS and SMB.
#[cfg(target_os = "linux")]
const LEASE_WAIT: Duration = Duration::from_secs(30);

/// `NETWORK_WAIT` bounds how long [`write_leased`] repeats `F_SETLEASE` after `EAGAIN` for a file
/// on NFS or SMB.
#[cfg(target_os = "linux")]
const NETWORK_WAIT: Duration = Duration::from_secs(2);

/// `write_leased` requests a write lease on `file` and selects `SIGURG`, which the process ignores
/// by default, for the lease-break signal. `write_leased` returns `false` on `EINVAL`, or when a
/// file on NFS or SMB still answers `EAGAIN` after [`NETWORK_WAIT`].
///
/// The kernel answers `EAGAIN` while another open file description of the file stands. A forked
/// child can retain an inherited descriptor after the parent closes its copy, so `write_leased`
/// retries after `EAGAIN` each millisecond, for up to [`NETWORK_WAIT`] on NFS or SMB and for up to
/// [`LEASE_WAIT`] elsewhere.
///
/// # Panics
///
/// `write_leased` panics with `shown` if `F_SETSIG` fails, if `F_SETLEASE` fails with an error
/// other than `EINVAL` and `EAGAIN`, or if `F_SETLEASE` answers `EAGAIN` for a file outside NFS
/// and SMB once [`LEASE_WAIT`] has passed.
#[cfg(target_os = "linux")]
pub(crate) fn write_leased(file: &fs::File, shown: &Path) -> bool {
    write_leased_within(file, shown, LEASE_WAIT, &on_a_network_file_system)
}

#[cfg(target_os = "linux")]
fn write_leased_within(
    file: &fs::File,
    shown: &Path,
    limit: Duration,
    networked: &dyn Fn(&fs::File) -> bool,
) -> bool {
    let descriptor = file.as_raw_fd();
    let began = Instant::now();
    let mut classified = None;
    loop {
        // `F_SETLEASE` with `F_UNLCK` resets the description's lease-break signal to 0, the
        // default `SIGIO`, whose default action ends the process. `networked` can remove a
        // lease through `file`, so each request selects `SIGURG` again.
        // SAFETY: `file` keeps the descriptor open, and `F_SETSIG` takes an integer argument.
        let set = unsafe { libc::fcntl(descriptor, F_SETSIG, libc::SIGURG as libc::c_ulong) };
        assert_eq!(
            set,
            0,
            "{}: F_SETSIG: {}",
            shown.display(),
            io::Error::last_os_error()
        );
        // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer argument.
        let taken =
            unsafe { libc::fcntl(descriptor, libc::F_SETLEASE, libc::F_WRLCK as libc::c_ulong) };
        if taken == 0 {
            return true;
        }
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINVAL) => return false,
            Some(libc::EAGAIN) => {
                let waited = began.elapsed();
                let network = *classified.get_or_insert_with(|| networked(file));
                if network && waited >= limit.min(NETWORK_WAIT) {
                    return false;
                }
                if !network && waited >= limit {
                    panic!(
                        "{}: F_SETLEASE still answers EAGAIN after {limit:?}: another open file \
                         description of the file, or another lease on it, outlasts the wait",
                        shown.display()
                    );
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            _ => panic!("{}: F_SETLEASE: {error}", shown.display()),
        }
    }
}

/// Whether `file` stands on NFS or SMB, whose clients answer `F_SETLEASE` with `EAGAIN` where the
/// server grants no delegation.
#[cfg(target_os = "linux")]
pub(crate) fn on_a_network_file_system(file: &fs::File) -> bool {
    // SAFETY: all-zero bytes are a valid `statfs`, which `fstatfs` overwrites for the open descriptor
    // of `file`.
    let kind = unsafe {
        let mut status: libc::statfs = std::mem::zeroed();
        assert_eq!(libc::fstatfs(file.as_raw_fd(), &mut status), 0);
        status.f_type
    };
    [0x6969, 0x517b, 0xff53_4d42_u32 as _, 0xfe53_4d42_u32 as _].contains(&kind)
}

/// A write lease this process holds on a file, released by a thread of its own once a lease break begins
/// or after 30 seconds.
#[cfg(target_os = "linux")]
pub(crate) struct Lease(JoinHandle<bool>);

#[cfg(target_os = "linux")]
impl Lease {
    /// `take` requests a lease on `path` through [`write_leased`] and returns `None` if
    /// [`write_leased`] returns `false`.
    ///
    /// # Panics
    ///
    /// `take` panics if opening `path` fails or [`write_leased`] panics.
    pub(crate) fn take(path: &Path) -> Option<Self> {
        let file = fs::File::open(path).expect("the leased file opens");
        write_leased(&file, path).then(|| Self::holding(file))
    }

    /// On the first `EAGAIN`, the classifier runs `at_first_refusal` before calling
    /// [`on_a_network_file_system`]. `take_behind_refusal` returns `None` if the lease request
    /// fails.
    ///
    /// # Panics
    ///
    /// `take_behind_refusal` panics if opening `path` fails, if [`write_leased_within`] panics, if
    /// `at_first_refusal` panics, or if `F_SETLEASE` grants the lease before `at_first_refusal`
    /// runs.
    fn take_behind_refusal(path: &Path, at_first_refusal: impl FnOnce()) -> Option<Self> {
        let file = fs::File::open(path).expect("the leased file opens");
        let pending = Cell::new(Some(at_first_refusal));
        let networked = |file: &fs::File| {
            if let Some(act) = pending.take() {
                act();
            }
            on_a_network_file_system(file)
        };
        let granted = write_leased_within(&file, path, LEASE_WAIT, &networked);
        if !granted {
            return None;
        }
        assert!(
            pending.take().is_none(),
            "{}: F_SETLEASE granted the lease with no refusal ahead of the grant",
            path.display()
        );
        Some(Self::holding(file))
    }

    fn holding(file: fs::File) -> Self {
        Self(std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(30);
            while Instant::now() < deadline {
                // SAFETY: `file` is owned by this thread and open for each call.
                let held = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETLEASE) };
                if held != libc::F_WRLCK {
                    // SAFETY: as above.
                    let released =
                        unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_UNLCK) };
                    return released == 0;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            false
        }))
    }

    /// Whether a lease break began and the lease was released.
    pub(crate) fn broken(self) -> bool {
        self.0.join().expect("the lease thread ends")
    }
}

fn receipt(scratch: &Scratch) -> PathBuf {
    let receipt = scratch.0.join("receipts/local-1-1");
    fs::create_dir_all(&receipt).expect("the receipt is made");
    for name in [
        "local-1-1-1-base",
        "local-1-1-1-head.2",
        "local-1-1-1-base.3",
        "local-1-1-1-base.4",
        "local-1-1-1-base.\u{663}",
        "local-1-1-2-base",
        "local-1-1-1-base.x",
        "local-1-1-1-base.",
        "local-1-1-1-head.2/local-1-1-1-base",
        "local-1-1-1-base2",
        "local-9-9-1-base",
        "local-1-1-1-base.10",
        "local-1-1-1-base.11",
        "local-1-1-1-base.13",
    ] {
        DirBuilder::new()
            .mode(0o700)
            .create(receipt.join(name))
            .expect("the leg is made");
        fs::write(receipt.join(name).join("attempt-1.stdout"), EXPECT).expect("written");
        if !name.ends_with(".3") && !name.ends_with(".4") {
            fs::write(receipt.join(name).join("artifact.json"), "{}\n").expect("written");
        }
    }
    fs::create_dir(receipt.join("local-1-1-1-base.9")).expect("made");
    fs::write(
        receipt.join("local-1-1-1-base.9/attempt-1.stdout"),
        "other\n",
    )
    .expect("written");
    symlink(
        "../local-1-1-1-base/artifact.json",
        receipt.join("local-1-1-1-base.9/artifact.json"),
    )
    .expect("linked");
    symlink(
        "../local-1-1-1-head.2/attempt-1.stderr",
        receipt.join("local-1-1-1-base.10/attempt-1.stderr"),
    )
    .expect("linked");
    symlink(
        "attempt-1.stderr",
        receipt.join("local-1-1-1-base.11/attempt-1.stderr"),
    )
    .expect("linked");
    symlink("loop", receipt.join("loop")).expect("linked");
    fs::create_dir(receipt.join("local-1-1-1-base.3/artifact.json")).expect("made");
    fs::write(receipt.join("local-1-1-1-head.2/attempt-1.stderr"), "").expect("written");
    fs::create_dir(receipt.join("local-1-1-1-base.5")).expect("made");
    fs::write(receipt.join("local-1-1-1-base.5/artifact.json"), "{}\n").expect("written");
    mkfifo(&receipt.join("local-1-1-1-base.5/attempt-1.stdout"));
    fs::create_dir(receipt.join("local-1-1-1-base.5/attempt-1.stderr")).expect("made");
    let outside = scratch.0.join("outside/local-1-1-1-base");
    fs::create_dir_all(&outside).expect("made");
    fs::write(outside.join("artifact.json"), "{}\n").expect("written");
    fs::create_dir(receipt.join("local-1-1-1-base.6")).expect("made");
    symlink(
        outside.join("artifact.json"),
        receipt.join("local-1-1-1-base.6/artifact.json"),
    )
    .expect("linked");
    symlink(receipt.join("local-1-1-1-base"), scratch.0.join("via")).expect("linked");
    fs::create_dir(receipt.join("local-1-1-1-base.7")).expect("made");
    symlink(
        "artifact.json",
        receipt.join("local-1-1-1-base.7/artifact.json"),
    )
    .expect("linked");
    fs::create_dir(receipt.join("local-1-1-1-base.8")).expect("made");
    fs::write(receipt.join("local-1-1-1-base.8/artifact.json"), "{}\n").expect("written");
    let locked = receipt.join("local-1-1-1-base.8/attempt-1.stderr");
    fs::write(&locked, "").expect("written");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("locked");
    let socket = scratch.0.join("s");
    UnixListener::bind(&socket).expect("the socket is bound");
    fs::rename(
        &socket,
        receipt.join("local-1-1-1-base.13/attempt-1.stderr"),
    )
    .expect("moved");
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).expect("made");
    fs::write(elsewhere.join("artifact.json"), ELSEWHERE[0]).expect("written");
    fs::write(elsewhere.join("attempt-1.stdout"), ELSEWHERE[1]).expect("written");
    fs::write(elsewhere.join("attempt-1.stderr"), ELSEWHERE[2]).expect("written");
    symlink(&elsewhere, receipt.join("local-1-1-1-base.16")).expect("linked");
    receipt
}

/// The artifact and the two attempt outputs of a directory outside the receipt.
const ELSEWHERE: [&str; 3] = [
    "{\"elsewhere\": 1}\n",
    "elsewhere stdout\n",
    "elsewhere stderr\n",
];

fn read(artifact: PathBuf, streams: &[&str]) -> Evidence {
    let output = |stream: &str| {
        let data = if stream == "stdout" { EXPECT } else { "" };
        streams.contains(&stream).then(|| data.as_bytes().to_vec())
    };
    Evidence::Read(Readings {
        artifact,
        data: b"{}\n".to_vec(),
        outputs: [output("stdout"), output("stderr")],
    })
}

enum Expected {
    Absent,
    Unreadable(PathBuf),
    Read(&'static str, &'static [&'static str]),
}

/// A leg's evidence counts only as `artifact.json` directly in its own directory of this run's receipt,
/// read through links. Only regular attempt output files contribute to a leg's readings, each read at
/// the target of a link. An announcement that holds a NUL, or a surrogate that encodes to no byte, names
/// no artifact.
#[test]
fn a_leg_counts_only_its_own_readable_artifact_and_a_reported_verdict() {
    let scratch = Scratch::new("red-green-evidence");
    let receipt = receipt(&scratch);
    let at = |name: &str| receipt.join(name).join("artifact.json");
    let mut rows: Vec<(&str, &str, Option<PathBuf>, &str, Expected)> = vec![
        (
            "its own artifact",
            "base",
            Some(at("local-1-1-1-base")),
            "1",
            Expected::Read("local-1-1-1-base", &["stdout"]),
        ),
        (
            "a suffixed directory",
            "head",
            Some(at("local-1-1-1-head.2")),
            "1",
            Expected::Read("local-1-1-1-head.2", &["stdout", "stderr"]),
        ),
        (
            "another leg's artifact",
            "head",
            Some(at("local-1-1-1-base")),
            "1",
            Expected::Absent,
        ),
        (
            "an attempt output for the artifact",
            "base",
            Some(receipt.join("local-1-1-1-base/attempt-1.stdout")),
            "1",
            Expected::Absent,
        ),
        (
            "a directory outside the receipt",
            "base",
            Some(scratch.0.join("outside/local-1-1-1-base/artifact.json")),
            "1",
            Expected::Absent,
        ),
        (
            "an artifact that is a directory",
            "base",
            Some(at("local-1-1-1-base.3")),
            "1",
            Expected::Unreadable(at("local-1-1-1-base.3")),
        ),
        (
            "an artifact that is absent",
            "base",
            Some(at("local-1-1-1-base.4")),
            "1",
            Expected::Unreadable(at("local-1-1-1-base.4")),
        ),
        (
            "a suffix of other decimal digits",
            "base",
            Some(at("local-1-1-1-base.\u{663}")),
            "1",
            Expected::Read("local-1-1-1-base.\u{663}", &["stdout"]),
        ),
        (
            "a suffix that is no number",
            "base",
            Some(at("local-1-1-1-base.x")),
            "1",
            Expected::Absent,
        ),
        (
            "another attempt's directory",
            "base",
            Some(at("local-1-1-2-base")),
            "1",
            Expected::Absent,
        ),
        (
            "this attempt's directory",
            "base",
            Some(at("local-1-1-2-base")),
            "2",
            Expected::Read("local-1-1-2-base", &["stdout"]),
        ),
        (
            "a link to its own directory",
            "base",
            Some(scratch.0.join("via/artifact.json")),
            "1",
            Expected::Read("local-1-1-1-base", &["stdout"]),
        ),
        (
            "a path through ..",
            "base",
            Some(receipt.join("local-1-1-1-base/../local-1-1-1-base/artifact.json")),
            "1",
            Expected::Read("local-1-1-1-base", &["stdout"]),
        ),
        (
            "outputs that are a FIFO and a directory",
            "base",
            Some(at("local-1-1-1-base.5")),
            "1",
            Expected::Read("local-1-1-1-base.5", &[]),
        ),
        (
            "an artifact that links out of the receipt",
            "base",
            Some(at("local-1-1-1-base.6")),
            "1",
            Expected::Absent,
        ),
        (
            "an artifact that links to itself",
            "base",
            Some(at("local-1-1-1-base.7")),
            "1",
            Expected::Unreadable(at("local-1-1-1-base.7")),
        ),
        (
            "an empty suffix",
            "base",
            Some(at("local-1-1-1-base.")),
            "1",
            Expected::Absent,
        ),
        (
            "an own-named directory below another leg's",
            "base",
            Some(at("local-1-1-1-head.2/local-1-1-1-base")),
            "1",
            Expected::Absent,
        ),
        (
            "digits without a dot",
            "base",
            Some(at("local-1-1-1-base2")),
            "1",
            Expected::Absent,
        ),
        (
            "another run's name",
            "base",
            Some(at("local-9-9-1-base")),
            "1",
            Expected::Absent,
        ),
        (
            "an artifact that links to another directory of the leg",
            "base",
            Some(at("local-1-1-1-base.9")),
            "1",
            Expected::Read("local-1-1-1-base", &["stdout"]),
        ),
        (
            "an attempt output that links to a regular file",
            "base",
            Some(at("local-1-1-1-base.10")),
            "1",
            Expected::Read("local-1-1-1-base.10", &["stdout", "stderr"]),
        ),
        (
            "an attempt output that links to itself",
            "base",
            Some(at("local-1-1-1-base.11")),
            "1",
            Expected::Read("local-1-1-1-base.11", &["stdout"]),
        ),
        (
            "a looping link before ..",
            "base",
            Some(receipt.join("loop/../local-1-1-1-base/artifact.json")),
            "1",
            Expected::Read("local-1-1-1-base", &["stdout"]),
        ),
        (
            "a looping link before a repeated separator",
            "base",
            Some(receipt.join("loop//../local-1-1-1-base/artifact.json")),
            "1",
            Expected::Absent,
        ),
        (
            "a looping link before a root of two slashes",
            "base",
            Some(PathBuf::from(format!(
                "{}/loop//{}/local-1-1-1-base/artifact.json",
                receipt.display(),
                receipt.display()
            ))),
            "1",
            Expected::Absent,
        ),
        (
            "an attempt output that is a socket",
            "base",
            Some(at("local-1-1-1-base.13")),
            "1",
            Expected::Read("local-1-1-1-base.13", &["stdout"]),
        ),
        (
            "a leg-named link to a directory outside the receipt",
            "base",
            Some(at("local-1-1-1-base.16")),
            "1",
            Expected::Absent,
        ),
        (
            "a NUL behind a looping link",
            "base",
            Some(receipt.join("loop/../x\0/../local-1-1-1-base/artifact.json")),
            "1",
            Expected::Absent,
        ),
        (
            "a NUL in a component that .. removes",
            "base",
            Some(receipt.join("x\0/../local-1-1-1-base/artifact.json")),
            "1",
            Expected::Absent,
        ),
        (
            "a NUL in a kept component",
            "base",
            Some(receipt.join("local-1-1-1-base/artifact.json\0")),
            "1",
            Expected::Absent,
        ),
        ("no announcement", "base", None, "1", Expected::Absent),
    ];
    let locked = receipt.join("local-1-1-1-base.8/attempt-1.stderr");
    if fs::File::open(&locked).is_err() {
        rows.push((
            "an attempt output that cannot be read",
            "base",
            Some(at("local-1-1-1-base.8")),
            "1",
            Expected::Unreadable(locked.clone()),
        ));
    } else {
        eprintln!(
            "a mode 000 file opens for this user, so the unreadable attempt output row is not run"
        );
    }
    for (name, leg, announced, attempt, expected) in rows {
        let announced = announced.map(|path| Text::from_os(path.as_os_str()));
        let found = evidence(&receipt, &Text::from(attempt), leg, announced.as_ref())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        match expected {
            Expected::Absent => assert_eq!(found, Evidence::Absent, "{name}"),
            Expected::Unreadable(path) => {
                let Evidence::Unreadable(error) = &found else {
                    panic!("{name}: {found:?}");
                };
                let named = Text::from_os(path.as_os_str());
                let opening = text!(named, ": ");
                assert!(error.starts_with(&opening), "{name}: {error:?}");
            }
            Expected::Read(directory, streams) => {
                assert_eq!(found, read(at(directory), streams), "{name}");
            }
        }
    }
    let clean = Text::from_os(receipt.as_os_str());
    let through = |before: &str, component: u32| {
        let component = Text::from_code_points([component]).expect("a code point");
        text!(
            &clean,
            before,
            component,
            "/../local-1-1-1-base/artifact.json"
        )
    };
    for (name, announced, expected) in [
        (
            "a component that .. removes",
            through("/", u32::from('x')),
            read(at("local-1-1-1-base"), &["stdout"]),
        ),
        (
            "a surrogate that encodes to no byte",
            through("/", 0xd800),
            Evidence::Absent,
        ),
        (
            "a surrogate that encodes to no byte behind a looping link",
            through("/loop/../", 0xd800),
            Evidence::Absent,
        ),
    ] {
        let found = evidence(&receipt, &Text::from("1"), "base", Some(&announced));
        assert_eq!(found.expect("the path resolves"), expected, "{name}");
    }
    let behind = receipt.join("loop/../local-1-1-1-base.16/artifact.json");
    let found = evidence(
        &receipt,
        &Text::from("1"),
        "base",
        Some(&Text::from_os(behind.as_os_str())),
    );
    let [data, stdout, stderr] = ELSEWHERE.map(|bytes| bytes.as_bytes().to_vec());
    let elsewhere = Evidence::Read(Readings {
        artifact: at("local-1-1-1-base.16"),
        data,
        outputs: [Some(stdout), Some(stderr)],
    });
    assert_eq!(
        found.expect("the path resolves"),
        elsewhere,
        "a leg-named link behind a looping link"
    );
    let artifact = at("local-1-1-1-base");
    let options = options(TEST, EXPECT);
    for code in [0, 6] {
        let found = base_reason(&mut leg(code, "", Evidence::Absent), &options);
        let expected = format!("the runner did not complete the base leg: exit {code}, verdict ''");
        assert_eq!(found, Some(Text::from(expected)));
    }
    let unreported = head_reason(&leg(1, "", read(artifact.clone(), &["stdout", "stderr"])));
    assert_eq!(
        unreported,
        Some(Text::from("the head leg did not pass: exit 1, verdict ''"))
    );
    let (red, green) = (
        "reproduced: reproduced on attempt 1",
        "not reproduced in 1 attempts",
    );
    for streams in [&["stdout"][..], &["stderr"], &["stdout", "stderr"]] {
        let complete = streams.len() == 2;
        let base = base_reason(&mut leg(1, red, read(artifact.clone(), streams)), &options);
        let refused = Text::from(format!("the base leg failed but {NO_EVIDENCE}: {red}"));
        assert_eq!(base, (!complete).then_some(refused), "{streams:?}");
        let head = head_reason(&leg(0, green, read(artifact.clone(), streams)));
        let refused = Text::from(format!("the head leg passed but {NO_EVIDENCE}: {green}"));
        assert_eq!(head, (!complete).then_some(refused), "{streams:?}");
    }
}

/// An `artifact.json` that is a FIFO is no record: the read opens no FIFO, waits for no writer and
/// gives the leg's evidence as unreadable by the artifact's path. A read whose open waits for a
/// writer is released by a writer the case opens, and fails the case.
#[cfg(target_os = "linux")]
#[test]
fn an_artifact_that_is_a_fifo_is_unreadable_and_its_read_waits_for_no_writer() {
    let scratch = Scratch::new("red-green-evidence");
    let receipt = scratch.0.join("local-1-1");
    let leg = receipt.join("local-1-1-1-base");
    fs::create_dir_all(&leg).expect("the leg is made");
    fs::write(leg.join("attempt-1.stdout"), EXPECT).expect("written");
    let artifact = leg.join("artifact.json");
    mkfifo(&artifact);
    let announced = Text::from_os(artifact.as_os_str());
    let (root, pipe) = (receipt.clone(), artifact.clone());
    let found = released(
        "the read of an artifact that is a FIFO with no writer",
        move || {
            evidence(&root, &Text::from("1"), "base", Some(&announced))
                .map_err(|error| error.to_string())
        },
        move || partner(&pipe),
    );
    let unreadable = text!(
        Text::from_os(artifact.as_os_str()),
        ": the entry is no regular file"
    );
    assert_eq!(found, Ok(Evidence::Unreadable(unreadable)));
}

/// A leg of one run with its artifact and its two attempt outputs, each a short regular file.
#[cfg(target_os = "linux")]
fn one_leg(scratch: &Scratch) -> (PathBuf, PathBuf) {
    let receipt = scratch.0.join("local-1-1");
    let leg = receipt.join("local-1-1-1-base");
    fs::create_dir_all(&leg).expect("the leg is made");
    fs::write(leg.join("artifact.json"), "{}\n").expect("written");
    fs::write(leg.join("attempt-1.stdout"), EXPECT).expect("written");
    fs::write(leg.join("attempt-1.stderr"), "").expect("written");
    (receipt, leg)
}

/// Holds the read of the leg's file `name`, whose length stands at `index` of the lengths read,
/// to `bound`. A file of exactly the bound is read to its last byte. A file of one byte
/// more is unreadable by its path, and no part of it is returned: a read to the file's end gives
/// the leg's readings there. The case compares the lengths read and the sentence of an
/// unreadable file, so a failure prints no file.
///
/// A file of twice the bound holds the read to its length, which the evidence does not show:
/// the reads of that call return the bound and one byte of the file to the thread, with
/// [`BESIDE`] for the leg's other two files. A read to the file's end that turns the file down
/// by its length afterwards gives the same evidence and fails there.
#[cfg(target_os = "linux")]
fn held_to_its_bound(name: &str, index: usize, bound: u64) {
    // What the leg's evidence is with the file `name` at `length` bytes: the length read of each
    // of the three files, or the sentence of the unreadable one, and the bytes that the call's
    // reads returned.
    let read = |length: u64| {
        let scratch = Scratch::new("red-green-evidence-bound");
        let (receipt, leg) = one_leg(&scratch);
        let file = OpenOptions::new()
            .write(true)
            .open(leg.join(name))
            .expect("the leg's file opens");
        crate::hit_gate::test_support::sparse(&file, length);
        drop(file);
        let announced = Text::from_os(leg.join("artifact.json").as_os_str());
        let (found, returned) = returned_during(|| {
            evidence(&receipt, &Text::from("1"), "base", Some(&announced))
                .expect("the path resolves")
        });
        let found = match found {
            Evidence::Read(readings) => {
                let [out, err] = readings
                    .outputs
                    .map(|output| output.map(|bytes| bytes.len()));
                Ok([Some(readings.data.len()), out, err])
            }
            Evidence::Unreadable(sentence) => Err(Some(sentence)),
            Evidence::Absent => Err(None),
        };
        (found, returned, leg.join(name))
    };
    let whole = usize::try_from(bound).expect("the bound fits usize");
    let (found, ..) = read(bound);
    assert_eq!(
        found.map(|lengths| lengths[index]),
        Ok(Some(whole)),
        "{name} of the bound"
    );
    let longer = |path: &Path| {
        Err(Some(text!(
            Text::from_os(path.as_os_str()),
            ": longer than ",
            bound.to_string(),
            " bytes"
        )))
    };
    let (found, _, path) = read(bound + 1);
    assert_eq!(found, longer(&path), "{name} one byte past the bound");
    let (found, returned, path) = read(2 * bound);
    assert_eq!(found, longer(&path), "{name} of twice the bound");
    if let Some(returned) = returned {
        assert!(
            bound < returned && returned <= bound + 1 + BESIDE,
            "the reads returned {returned} bytes beside {name} of twice the bound"
        );
    }
}

/// `evidence` reads the artifact within 16 MiB, the bound that the plant runner holds for the
/// same record.
#[cfg(target_os = "linux")]
#[test]
fn an_artifact_is_read_within_its_bound_and_one_byte_past_it_is_unreadable() {
    held_to_its_bound("artifact.json", 0, 16 << 20);
}

/// `evidence` reads an attempt's standard output within 64 MiB, the bound within which the
/// runner itself reads that output.
#[cfg(target_os = "linux")]
#[test]
fn a_standard_output_is_read_within_its_bound_and_one_byte_past_it_is_unreadable() {
    held_to_its_bound("attempt-1.stdout", 1, 64 << 20);
}

/// `evidence` reads an attempt's standard error within the bound of its standard output.
#[cfg(target_os = "linux")]
#[test]
fn a_standard_error_is_read_within_its_bound_and_one_byte_past_it_is_unreadable() {
    held_to_its_bound("attempt-1.stderr", 2, 64 << 20);
}

/// An attempt output that links to a file outside the leg's directory is read at its target, and the base
/// leg's search finds the expected text in the target's bytes.
#[test]
fn an_attempt_output_that_links_outside_the_leg_is_read_at_its_target() {
    for (index, stream) in ["stdout", "stderr"].into_iter().enumerate() {
        let scratch = Scratch::new("red-green-evidence");
        let receipt = scratch.0.join("local-1-1");
        let leg_directory = receipt.join("local-1-1-1-base");
        fs::create_dir_all(&leg_directory).expect("the leg is made");
        fs::write(leg_directory.join("artifact.json"), "{}\n").expect("written");
        let target = scratch.0.join("target");
        fs::write(&target, format!("linked {EXPECT}\n")).expect("written");
        let peer = ["stderr", "stdout"][index];
        fs::write(leg_directory.join(format!("attempt-1.{peer}")), "peer\n").expect("written");
        symlink(&target, leg_directory.join(format!("attempt-1.{stream}"))).expect("linked");
        let artifact = leg_directory.join("artifact.json");
        let announced = Text::from_os(artifact.as_os_str());
        let found = evidence(&receipt, &Text::from("1"), "base", Some(&announced))
            .expect("the path resolves");
        let mut outputs = [Some(b"peer\n".to_vec()), Some(b"peer\n".to_vec())];
        outputs[index] = Some(format!("linked {EXPECT}\n").into_bytes());
        let expected = Evidence::Read(Readings {
            artifact,
            data: b"{}\n".to_vec(),
            outputs,
        });
        assert_eq!(found, expected, "{stream}");
        let mut judged = leg(1, "reproduced: on attempt 1", found);
        let reason = base_reason(&mut judged, &options(TEST, EXPECT));
        assert_eq!(reason, None, "{stream}");
        assert_eq!(judged.expect_streams, Some(vec![stream]), "{stream}");
    }
}

/// An attempt output under another process's write lease is read once the lease breaks.
#[cfg(target_os = "linux")]
#[test]
fn an_attempt_output_under_a_write_lease_is_read_once_the_lease_breaks() {
    let scratch = Scratch::new("red-green-evidence");
    let receipt = scratch.0.join("local-1-1");
    let leg_directory = receipt.join("local-1-1-1-base");
    fs::create_dir_all(&leg_directory).expect("the leg is made");
    fs::write(leg_directory.join("artifact.json"), "{}\n").expect("written");
    fs::write(leg_directory.join("attempt-1.stdout"), EXPECT).expect("written");
    fs::write(leg_directory.join("attempt-1.stderr"), "").expect("written");
    let Some(lease) = Lease::take(&leg_directory.join("attempt-1.stdout")) else {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return;
    };
    let artifact = leg_directory.join("artifact.json");
    let announced = Text::from_os(artifact.as_os_str());
    let found = evidence(&receipt, &Text::from("1"), "base", Some(&announced));
    assert!(lease.broken(), "the read opens the leased output");
    assert_eq!(
        found.expect("the path resolves"),
        read(artifact, &["stdout", "stderr"])
    );
}

/// `leasable` returns the scratch directory and file path after acquiring and releasing a write
/// lease, or `None` if [`write_leased`] returns `false`.
#[cfg(target_os = "linux")]
fn leasable() -> Option<(Scratch, PathBuf)> {
    let scratch = Scratch::new("red-green-lease");
    let path = scratch.0.join("leased.txt");
    fs::write(&path, EXPECT).expect("written");
    let file = fs::File::open(&path).expect("the file opens");
    if !write_leased(&file, &path) {
        eprintln!("the filesystem refuses a write lease, so the property is not exercised");
        return None;
    }
    unleased(&file);
    Some((scratch, path))
}

/// `unleased` removes the write lease that `file`'s open file description holds.
///
/// # Panics
///
/// `unleased` panics if `F_SETLEASE` fails.
#[cfg(target_os = "linux")]
fn unleased(file: &fs::File) {
    // SAFETY: `file` keeps the descriptor open, and `F_SETLEASE` takes an integer argument.
    let removed = unsafe {
        libc::fcntl(
            file.as_raw_fd(),
            libc::F_SETLEASE,
            libc::F_UNLCK as libc::c_ulong,
        )
    };
    assert_eq!(removed, 0, "F_SETLEASE: {}", io::Error::last_os_error());
}

#[cfg(target_os = "linux")]
#[test]
fn a_write_lease_is_taken_once_the_file_s_other_open_file_description_closes() {
    let Some((_scratch, path)) = leasable() else {
        return;
    };
    let other = fs::File::open(&path).expect("the file opens");
    let closed = Cell::new(false);
    let lease = Lease::take_behind_refusal(&path, || {
        drop(other);
        closed.set(true);
    })
    .expect("the lease is taken once the other description closes");
    assert!(closed.get(), "the closure runs at the refusal");
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path);
    assert_eq!(
        opened.map(drop).map_err(|error| error.raw_os_error()),
        Err(Some(libc::EWOULDBLOCK)),
        "the open meets the lease"
    );
    assert!(lease.broken(), "the open breaks the lease");
}

/// A second open file description that outlasts the bound ends the wait with a panic that names
/// the file and the bound.
#[cfg(target_os = "linux")]
#[test]
fn a_write_lease_refused_past_the_bound_panics_with_the_file_and_the_bound() {
    let Some((_scratch, path)) = leasable() else {
        return;
    };
    let other = fs::File::open(&path).expect("the file opens");
    let file = fs::File::open(&path).expect("the file opens");
    if on_a_network_file_system(&file) {
        eprintln!("a refusal on NFS or SMB reads as no lease, so the property is not exercised");
        return;
    }
    let limit = Duration::from_millis(20);
    let began = Instant::now();
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        write_leased_within(&file, &path, limit, &on_a_network_file_system)
    }));
    let took = began.elapsed();
    let payload = refused.expect_err("the request is refused while the other description stands");
    assert_eq!(
        payload.downcast_ref::<String>(),
        Some(&format!(
            "{}: F_SETLEASE still answers EAGAIN after {limit:?}: another open file description \
             of the file, or another lease on it, outlasts the wait",
            path.display()
        ))
    );
    assert!(took >= limit, "{took:?}");
    drop(other);
    assert!(
        write_leased(&file, &path),
        "the lease is granted once the other description closes"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_refusal_on_a_network_file_system_is_retried_and_reads_as_no_lease_past_its_wait() {
    let Some((_scratch, path)) = leasable() else {
        return;
    };
    let other = fs::File::open(&path).expect("the file opens");
    let file = fs::File::open(&path).expect("the file opens");
    let limit = Duration::from_millis(20);
    let began = Instant::now();
    assert!(
        !write_leased_within(&file, &path, limit, &|_| true),
        "a refusal that stands reads as no lease"
    );
    let took = began.elapsed();
    assert!(took >= limit, "{took:?}");
    let closer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        drop(other);
    });
    assert!(
        write_leased_within(&file, &path, LEASE_WAIT, &|_| true),
        "the lease is granted once the other description closes"
    );
    closer.join().expect("the closer ends");
}

/// `mknodat` creates the inode; the requester's `open` creates its sole open file description.
/// [`leasable`] establishes that the scratch file system grants leases, so a request that returns
/// no lease for the made file fails the case.
#[cfg(target_os = "linux")]
#[test]
fn a_lease_granted_with_no_refusal_ahead_of_it_is_a_panic_that_names_the_file() {
    use rustix::fs::{CWD, FileType, Mode, mknodat};
    let Some((scratch, _probed)) = leasable() else {
        return;
    };
    let path = scratch.0.join("made.txt");
    mknodat(
        CWD,
        &path,
        FileType::RegularFile,
        Mode::from_raw_mode(0o600),
        0,
    )
    .expect("the file is made");
    let ran = Cell::new(false);
    let taken = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Lease::take_behind_refusal(&path, || ran.set(true)).is_some()
    }));
    match taken {
        Ok(false) => panic!(
            "the request returned no lease on a file system that grants one: the closure ran: {}",
            ran.get()
        ),
        Ok(true) => panic!("the request returned a lease where it met no other description"),
        Err(payload) => {
            assert_eq!(
                payload.downcast_ref::<String>(),
                Some(&format!(
                    "{}: F_SETLEASE granted the lease with no refusal ahead of the grant",
                    path.display()
                ))
            );
            assert!(!ran.get(), "the grant comes ahead of the closure");
        }
    }
}

/// `write_leased_within` retries a lease request refused before the bound even when the classifier
/// returns after the bound. The classifier closes the competing file description and waits until
/// every inherited copy of it is closed, so the retry acquires the write lease.
/// After the classifier's `F_UNLCK`, the kernel sends `SIGURG` on a break request for the
/// retry's lease.
#[cfg(target_os = "linux")]
#[test]
fn a_request_behind_a_classifier_that_outlasts_the_bound_is_granted() {
    let Some((_scratch, path)) = leasable() else {
        return;
    };
    let other = Cell::new(Some(fs::File::open(&path).expect("the file opens")));
    let file = fs::File::open(&path).expect("the file opens");
    let limit = Duration::from_millis(20);
    let slow = |file: &fs::File| {
        drop(other.take());
        assert!(
            write_leased(file, &path),
            "the file's other descriptions close"
        );
        unleased(file);
        std::thread::sleep(2 * limit);
        false
    };
    assert!(
        write_leased_within(&file, &path, limit, &slow),
        "the lease is granted once the other description closes"
    );
    // SAFETY: `file` keeps the descriptor open, and `F_GETSIG` takes no argument.
    let signal = unsafe { libc::fcntl(file.as_raw_fd(), F_GETSIG) };
    assert_eq!(signal, libc::SIGURG, "the granted lease breaks with SIGURG");
}

/// An announcement through links nested past `DEPTH` is an error, where a chain of `DEPTH` links resolves.
#[test]
fn an_announcement_through_links_nested_past_the_depth_is_an_error() {
    on_main_thread_stack(|| {
        let scratch = Scratch::new("red-green-evidence");
        let receipt = scratch.0.join("local-1-1");
        fs::create_dir_all(receipt.join(format!("l{}", DEPTH + 1))).expect("made");
        for at in 0..=DEPTH {
            symlink(format!("l{}", at + 1), receipt.join(format!("l{at}"))).expect("linked");
        }
        let announce =
            |link: &str| Text::from_os(receipt.join(link).join("artifact.json").as_os_str());
        let within = evidence(&receipt, &Text::from("1"), "base", Some(&announce("l1")));
        assert_eq!(
            within.expect("a chain of DEPTH links resolves"),
            Evidence::Absent
        );
        let error = evidence(&receipt, &Text::from("1"), "base", Some(&announce("l0")))
            .expect_err("a chain past DEPTH is refused");
        assert!(
            error
                .to_string()
                .starts_with(&format!("links nest more than {DEPTH} deep at ")),
            "{error}"
        );
    });
}
