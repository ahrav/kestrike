//! The child samples `VmHWM` as a lower bound for the peak its exit handler writes.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::time::{Duration, Instant};

use crate::exact_child::{self, ExactChild, Outcome, credited, entered};
use crate::own_peak::{LINE_MAX, line, process_id};
use crate::scratch::own_dir;

const CHILD: &str = "own_peak_tests::only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it";
const DEADLINE: Duration = Duration::from_secs(60);
const HELD: usize = 64 << 20;
const REPORT: &str = "high water ";
const OWN: &str = "own peak ";
const LIMITED: &str = "KESTRIKE_OWN_PEAK_FILE_SIZE_LIMIT";
const LARGER: &str = "KESTRIKE_OWN_PEAK_LARGER_CHILD";
const WAITED: &str = "waited peak ";
const WINDOW: u64 = 32 << 10;

fn peak_kib(who: libc::c_int) -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes one `rusage` through a pointer to `usage`.
    assert_eq!(unsafe { libc::getrusage(who, usage.as_mut_ptr()) }, 0);
    // SAFETY: `getrusage` returned 0, so it filled `usage`.
    u64::try_from(unsafe { usage.assume_init() }.ru_maxrss).expect("a count of KiB")
}

fn own_kib() -> u64 {
    peak_kib(libc::RUSAGE_SELF)
}

fn hold_in_a_child(kib: u64) {
    let bytes = (kib << 10).to_string();
    let held = std::process::Command::new("/bin/sh")
        .args([
            "-c",
            "head -c \"$1\" /dev/zero | tail -c \"$1\" > /dev/null",
        ])
        .args(["sh", &bytes])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .status()
        .expect("the shell starts");
    assert!(held.success(), "{held}");
}

fn high_water_kib() -> u64 {
    let status = fs::read_to_string("/proc/self/status").expect("the status reads");
    let row = status
        .lines()
        .find_map(|row| row.strip_prefix("VmHWM:"))
        .expect("a VmHWM row");
    let kib = row.trim().strip_suffix(" kB").expect("a figure in kB");
    kib.parse().expect("a count of KiB")
}

#[test]
fn a_peak_s_line_is_its_decimal_digits_and_a_line_feed() {
    for (peak, text) in [
        (0, "0\n"),
        (7, "7\n"),
        (4_537_888, "4537888\n"),
        (u64::MAX, "18446744073709551615\n"),
    ] {
        let (bytes, first) = line(peak);
        assert_eq!(&bytes[first..], text.as_bytes(), "{peak}");
    }
    assert_eq!(LINE_MAX, "18446744073709551615\n".len());
}

#[test]
fn a_runner_s_id_is_one_to_ten_digits_of_a_positive_process_id() {
    for (text, id) in [
        ("1", Some(1)),
        ("4194304", Some(4_194_304)),
        ("2147483647", Some(i32::MAX)),
        ("0", None),
        ("", None),
        ("2147483648", None),
        ("12345678901", None),
        ("+5", None),
        ("-5", None),
        (" 5", None),
        ("5\n", None),
        ("0x10", None),
    ] {
        assert_eq!(process_id(text.as_bytes()), id, "{text:?}");
    }
}

#[test]
fn only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it() {
    if exact_child::is_child(CHILD) {
        exact_child::report(&entered(CHILD));
        let held = vec![1u8; HELD];
        exact_child::report(&format!("{REPORT}{}", high_water_kib()));
        let own = own_kib();
        exact_child::report(&format!("{OWN}{own}"));
        drop(std::hint::black_box(held));
        let on = |mode: &str| std::env::var_os(mode).is_some_and(|value| value == "1");
        if on(LARGER) {
            hold_in_a_child(own + 2 * WINDOW);
            let waited = peak_kib(libc::RUSAGE_CHILDREN);
            exact_child::report(&format!("{WAITED}{waited}"));
        }
        if on(LIMITED) {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            // SAFETY: `limit` is a valid `rlimit`, which `getrlimit` fills before `setrlimit` reads it.
            unsafe {
                assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit), 0);
                limit.rlim_cur = 0;
                assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &raw const limit), 0);
            }
        }
        return;
    }
    let scratch = own_dir(&std::env::temp_dir(), "own-peak", 0o700);
    let parent = std::process::id().to_string();
    let grandparent = std::os::unix::process::parent_id().to_string();
    for (runner, writes) in [(parent.as_str(), true), (grandparent.as_str(), false)] {
        let place = scratch.join(format!("own-{writes}"));
        File::create_new(&place).expect("the file is made");
        let variables = [
            ("PEAK_RSS_OWN", place.as_os_str()),
            ("PEAK_RSS_RUNNER", OsStr::new(runner)),
            (LARGER, OsStr::new("1")),
            (LIMITED, OsStr::new("0")),
        ];
        let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
        let outcome = child.finish(Instant::now() + DEADLINE);
        assert!(credited(CHILD, &outcome), "{outcome:?}");
        let Outcome::Completed { reports } = outcome else {
            panic!("a credited child completed");
        };
        let stated = |prefix: &str| -> u64 {
            reports
                .iter()
                .find_map(|report| report.strip_prefix(prefix))
                .expect("the child's sample")
                .parse()
                .expect("a count of KiB")
        };
        let (sampled, own) = (stated(REPORT), stated(OWN));
        let text = fs::read_to_string(&place).expect("the file reads");
        if writes {
            let peak: u64 = text
                .strip_suffix('\n')
                .expect("a whole line")
                .parse()
                .expect("a count of KiB");
            assert!(sampled >= (HELD >> 10) as u64, "{sampled}");
            assert!(peak >= own && peak - own < WINDOW, "{peak} against {own}");
            let waited = stated(WAITED);
            assert!(waited >= own + WINDOW, "{waited} against {own}");
        } else {
            assert_eq!(text, "", "runner {runner}");
        }
    }
    let pipe = scratch.join("own-pipe");
    let named = std::ffi::CString::new(pipe.to_str().expect("a UTF-8 path")).expect("no NUL");
    // SAFETY: `named` is a NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    let variables = [
        ("PEAK_RSS_OWN", pipe.as_os_str()),
        ("PEAK_RSS_RUNNER", OsStr::new(&parent)),
        (LARGER, OsStr::new("0")),
        (LIMITED, OsStr::new("0")),
    ];
    let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CHILD, &outcome), "{outcome:?}");
    let limited = scratch.join("own-limited");
    File::create_new(&limited).expect("the file is made");
    let variables = [
        ("PEAK_RSS_OWN", limited.as_os_str()),
        ("PEAK_RSS_RUNNER", OsStr::new(&parent)),
        (LARGER, OsStr::new("0")),
        (LIMITED, OsStr::new("1")),
    ];
    let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    assert!(credited(CHILD, &outcome), "{outcome:?}");
    assert_eq!(fs::read(&limited).expect("the file reads"), b"");
    for name in ["own-true", "own-false", "own-pipe", "own-limited"] {
        fs::remove_file(scratch.join(name)).expect("the file is removed");
    }
    fs::remove_dir(&scratch).expect("the scratch is removed");
}
