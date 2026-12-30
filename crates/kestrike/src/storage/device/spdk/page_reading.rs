//! The lines of one reading of a volume's statistics page, as the raw volume case writes them into its
//! samples file: one writer for the case and for a lab owner's ask. The module compiles for tests and under
//! the lab cfg alone, since outside the cases its one caller is a lab build of the owner binary.
//!
//! A reading that returned a page is three lines ([`paged`]): the counters with the clock at the request and
//! at the return and the reading's sequence number, then the bins of the read histogram and of the write
//! histogram. A reading that gave no page is one line ([`pageless`]): its state, one word of the closed set
//! `unanswered`, `out-of-sequence`, `unasked`, `lost` and `failed`, and its reason in words. A reader tells
//! the states by that member and by no word of the reason, and no reason holds a character that a JSON text
//! escapes.

use super::statistics::{EbsStatistics, StatisticsError, StatisticsFailure};

/// How long a reading may take from its request, in microseconds, before it is written as one that did not
/// return. The bound is judged at the clock's read behind each service call of the driver and cuts no call
/// short. It stands far below the driver's own threshold for a slow admin command.
pub const BOUND_US: u64 = 1_000_000;

/// The one line of a reading that gave no page, `at` a span's `open` or `close`, with its `state`, one
/// word of the closed set the module's text gives, and its reason in words. A reason holds no character a
/// JSON text escapes.
pub fn pageless(at: &str, state: &str, reason: &str) -> String {
    format!("{{\"page\":\"{at}\",\"state\":\"{state}\",\"failed\":\"{reason}\"}}\n")
}

/// The state of a reading the driver published with no page, and why it holds none, in words: `lost`
/// where the driver's reason is its lost device, and `failed` for every other failure.
pub fn unread(failure: StatisticsFailure) -> (&'static str, String) {
    let reason = match failure {
        StatisticsFailure::Refused(code) => {
            format!("the driver's submit of the page command was refused with the code {code}")
        }
        StatisticsFailure::Status(word) => {
            format!("the page command completed with the status word {word:#06x}")
        }
        StatisticsFailure::Parse(StatisticsError::Magic(magic)) => {
            format!("the page opens with {magic:#010x} and not with the statistics page's magic")
        }
        StatisticsFailure::Parse(StatisticsError::Bins(bins)) => {
            format!("a histogram of the page names {bins} bins, more than a page holds")
        }
        StatisticsFailure::DeviceGone(None) => "the driver's device is gone".to_owned(),
        StatisticsFailure::DeviceGone(Some(code)) => {
            format!("the driver's device is gone with the code {code}")
        }
    };
    let state = match failure {
        StatisticsFailure::DeviceGone(_) => "lost",
        _ => "failed",
    };
    (state, reason)
}

/// The three lines of a reading that returned `page`, `at` a span's `open` or `close`: the counters with
/// the clock at the request and at the return and the reading's sequence number, reads and writes apart,
/// then the bins of the read histogram and of the write histogram. The page's queue length is a state of
/// the moment and is written nowhere.
pub fn paged(
    at: &str,
    (asked_us, returned_us, sequence): (u64, u64, u64),
    page: &EbsStatistics,
) -> String {
    let mut lines = format!(
        "{{\"page\":\"{at}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},\"read\":{{\"ops\":{},\"bytes\":{},\"time_us\":{}}},\"write\":{{\"ops\":{},\"bytes\":{},\"time_us\":{}}},\"exceeded\":{{\"volume_iops_us\":{},\"volume_throughput_us\":{},\"instance_iops_us\":{},\"instance_throughput_us\":{}}}}}\n",
        page.read_ops,
        page.read_bytes,
        page.read_time_us,
        page.write_ops,
        page.write_bytes,
        page.write_time_us,
        page.volume_exceeded_iops_us,
        page.volume_exceeded_throughput_us,
        page.instance_exceeded_iops_us,
        page.instance_exceeded_throughput_us,
    );
    let histograms = [
        ("page_read_latency", page.read_latency.bins()),
        ("page_write_latency", page.write_latency.bins()),
    ];
    for (name, bins) in histograms {
        let bins: Vec<String> = bins
            .iter()
            .map(|bin| format!("[{},{},{}]", bin.lower_us, bin.upper_us, bin.count))
            .collect();
        lines.push_str(&format!("{{\"{name}\":[{}]}}\n", bins.join(",")));
    }
    lines
}

/// The reason of a reading that the driver had not published at a clock's read [`BOUND_US`] behind its
/// request, which read `asked_us`.
pub fn unanswered(asked_us: u64) -> String {
    format!("the reading asked at {asked_us} did not return inside {BOUND_US} microseconds")
}

/// The reason of a reading that the driver published as number `sequence` where the number read ahead of
/// the request was `before` and the next is another.
pub fn out_of_sequence(sequence: u64, before: u64) -> String {
    format!("the reading came out of sequence, as number {sequence} behind number {before}")
}

#[cfg(test)]
#[path = "page_reading_tests.rs"]
mod tests;
