//! The cases of the reading's lines: each line the module writes is held to a literal worked by hand in the
//! raw volume case's form.

use super::super::statistics::{StatisticsError, StatisticsFailure, parse};
use super::super::statistics_tests::page;
use super::{BOUND_US, out_of_sequence, paged, pageless, unanswered, unread};

/// A page is three lines and a reading with no page one, each byte for byte the raw volume case's: the
/// counters with the two stamps and the sequence number, reads and writes apart, then each histogram's
/// bins, and no member with the queue length, the page's 110; the state and the reason of each failure
/// the driver publishes, `lost` for a device that is gone and `failed` for every other; and the two
/// sentences of a reading that did not return and of one out of sequence, the first with the bound of one
/// second. A writer that put a member elsewhere, wrote the queue length, took another word for a state or
/// another bound fails at its line.
#[test]
fn a_page_is_three_lines_and_a_reading_with_no_page_one_line_of_its_state_and_reason() {
    let parsed = parse(&page(10, &[(0, 128, 5), (128, 256, 7)])).unwrap();
    let written = paged("open", (13_000, 16_000, 5), &parsed);
    let expected = concat!(
        r#"{"page":"open","asked_us":13000,"returned_us":16000,"sequence":5,"#,
        r#""read":{"ops":10,"bytes":30,"time_us":50},"write":{"ops":20,"bytes":40,"time_us":60},"#,
        r#""exceeded":{"volume_iops_us":70,"volume_throughput_us":80,"instance_iops_us":90,"#,
        r#""instance_throughput_us":100}}"#,
        "\n",
        r#"{"page_read_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
        r#"{"page_write_latency":[[0,128,5],[128,256,7]]}"#,
        "\n",
    );
    assert_eq!(written, expected);
    let rows = [
        (
            StatisticsFailure::Refused(-12),
            "failed",
            "the driver's submit of the page command was refused with the code -12",
        ),
        (
            StatisticsFailure::Status(0x0004),
            "failed",
            "the page command completed with the status word 0x0004",
        ),
        (
            StatisticsFailure::Parse(StatisticsError::Magic(0)),
            "failed",
            "the page opens with 0x00000000 and not with the statistics page's magic",
        ),
        (
            StatisticsFailure::Parse(StatisticsError::Bins(65)),
            "failed",
            "a histogram of the page names 65 bins, more than a page holds",
        ),
        (
            StatisticsFailure::DeviceGone(None),
            "lost",
            "the driver's device is gone",
        ),
        (
            StatisticsFailure::DeviceGone(Some(6)),
            "lost",
            "the driver's device is gone with the code 6",
        ),
    ];
    for (failure, state, reason) in rows {
        assert_eq!(unread(failure), (state, reason.to_owned()), "{failure:?}");
    }
    assert_eq!(
        pageless("close", "lost", "the driver's device is gone"),
        "{\"page\":\"close\",\"state\":\"lost\",\"failed\":\"the driver's device is gone\"}\n"
    );
    assert_eq!(BOUND_US, 1_000_000);
    assert_eq!(
        unanswered(7),
        "the reading asked at 7 did not return inside 1000000 microseconds"
    );
    assert_eq!(
        out_of_sequence(7, 5),
        "the reading came out of sequence, as number 7 behind number 5"
    );
}
