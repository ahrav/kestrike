//! `Record::publish` enforces the reader's 65,536-byte limit.

use super::super::hosted::Record;
use super::*;

/// `format=1` and its line feed are 9 bytes and `pad=` and its line feed 5, so a pad of 65,522 bytes gives a record of 65,536 bytes.
#[test]
fn a_record_of_more_bytes_than_a_reader_takes_is_not_published() {
    let state = scratch("record-bound");
    let directory = held(&state);
    let record = |pad: usize| {
        Record::default()
            .with("format", "1")
            .with("pad", "x".repeat(pad))
    };
    std::fs::write(state.join("end"), "an earlier record\n").unwrap();
    let over = record(65_523).publish(&directory, "end");
    let kept = std::fs::read_to_string(state.join("end")).unwrap();
    let entries = names(&state);
    let at = record(65_522).publish(&directory, "end");
    let length = std::fs::metadata(state.join("end")).unwrap().len();
    let _ = std::fs::remove_dir_all(&state);
    let refusal =
        "the end record: its pairs hold 65537 bytes, above the 65536 a record holds at most";
    assert_eq!(over, Err(refusal.to_owned()));
    assert_eq!(kept, "an earlier record\n", "the earlier record stands");
    assert_eq!(entries, ["end"], "nothing is staged");
    assert_eq!((at, length), (Ok(()), 65_536), "a record at the bound");
}
