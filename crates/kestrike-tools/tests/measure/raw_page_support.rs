//! The lines of a reading of the volume's statistics page that returned a page, as the cases of the tool
//! `measure-raw-pair` write them into a made volume's file. Two files declare this one as a module, each
//! under its own targets, so a made file of either build holds one text for such a reading: the library's
//! cases from `src/tools/measure_raw_pair/raw_tests.rs`, on every target, and the case module
//! `tests/raw_page_support.rs` of the `tools` test executable, on the targets of its one caller there. The
//! file stands in a case's directory and is no case module itself, so that executable builds it nowhere
//! else.

/// The three lines of a reading of the statistics page that returned a page, `at` a part's `open` or `close`,
/// as the raw volume case writes them: the stamps and the sequence number given, ten counters that differ
/// from each other, two bins of reads and one of writes.
pub(crate) fn page_lines(at: &str, (asked_us, returned_us, sequence): (u64, u64, u64)) -> String {
    format!(
        "{{\"page\":\"{at}\",\"asked_us\":{asked_us},\"returned_us\":{returned_us},\"sequence\":{sequence},\"read\":{{\"ops\":11,\"bytes\":13,\"time_us\":15}},\"write\":{{\"ops\":12,\"bytes\":14,\"time_us\":16}},\"exceeded\":{{\"volume_iops_us\":17,\"volume_throughput_us\":18,\"instance_iops_us\":19,\"instance_throughput_us\":20}}}}\n{{\"page_read_latency\":[[0,128,5],[128,256,7]]}}\n{{\"page_write_latency\":[[256,512,9]]}}\n"
    )
}
