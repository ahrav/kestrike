//! The child samples `VmHWM` as a lower bound for the peak its exit handler writes.

use std::fs::{self, File};
use std::time::{Duration, Instant};

use crate::exact_child::{self, ExactChild, Outcome, credited, entered};
use crate::own_peak::{LINE_MAX, line, process_id};
use crate::scratch::own_dir;

const CHILD: &str = "own_peak_tests::only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it";
const DEADLINE: Duration = Duration::from_secs(60);
const HELD: usize = 64 << 20;
const REPORT: &str = "high water ";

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

/// A child whose `PEAK_RSS_RUNNER` names its parent writes a peak at least as large as the sampled `VmHWM` and
/// less than 32 MiB above it. A child whose variable names its grandparent leaves the file empty.
#[test]
fn only_a_child_of_the_named_runner_writes_its_peak_and_the_kernel_s_mark_bounds_it() {
    if exact_child::is_child(CHILD) {
        exact_child::report(&entered(CHILD));
        let held = vec![1u8; HELD];
        exact_child::report(&format!("{REPORT}{}", high_water_kib()));
        drop(std::hint::black_box(held));
        return;
    }
    let scratch = own_dir(&std::env::temp_dir(), "own-peak", 0o700);
    let parent = std::process::id().to_string();
    let grandparent = std::os::unix::process::parent_id().to_string();
    for (runner, writes) in [(parent.as_str(), true), (grandparent.as_str(), false)] {
        let place = scratch.join(format!("own-{writes}"));
        File::create_new(&place).expect("the file is made");
        let named = place.to_str().expect("a UTF-8 path");
        let variables = [("PEAK_RSS_OWN", named), ("PEAK_RSS_RUNNER", runner)];
        let child = ExactChild::spawn(CHILD, &variables).expect("the child starts");
        let outcome = child.finish(Instant::now() + DEADLINE);
        assert!(credited(CHILD, &outcome), "{outcome:?}");
        let Outcome::Completed { reports } = outcome else {
            panic!("a credited child completed");
        };
        let sampled: u64 = reports
            .iter()
            .find_map(|report| report.strip_prefix(REPORT))
            .expect("the child's sample")
            .parse()
            .expect("a count of KiB");
        let text = fs::read_to_string(&place).expect("the file reads");
        if writes {
            let peak: u64 = text
                .strip_suffix('\n')
                .expect("a whole line")
                .parse()
                .expect("a count of KiB");
            assert!(sampled >= (HELD >> 10) as u64, "{sampled}");
            assert!(
                peak >= sampled && peak - sampled < 32 << 10,
                "{peak} against {sampled}"
            );
        } else {
            assert_eq!(text, "", "runner {runner}");
        }
    }
    fs::remove_dir_all(&scratch).expect("the scratch is removed");
}
