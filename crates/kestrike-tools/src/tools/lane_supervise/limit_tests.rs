use std::time::Duration;

use super::limit;

#[test]
fn a_count_reads_in_its_unit_and_in_seconds_without_one() {
    let rows = [
        ("0", 0),
        ("7", 7),
        ("30s", 30),
        ("20m", 1_200),
        ("2h", 7_200),
        ("1d", 86_400),
        ("000090", 90),
        ("999999h", 999_999 * 3_600),
    ];
    for (text, seconds) in rows {
        assert_eq!(limit(text), Some(Duration::from_secs(seconds)), "{text}");
    }
}

#[test]
fn a_fraction_counts_in_the_unit_of_its_number() {
    let rows = [
        ("1.5m", Duration::from_secs(90)),
        ("0.5", Duration::from_millis(500)),
        ("2.", Duration::from_secs(2)),
        ("0.25h", Duration::from_secs(900)),
        ("1.000000001s", Duration::new(1, 1)),
        ("0.1d", Duration::from_secs(8_640)),
    ];
    for (text, read) in rows {
        assert_eq!(limit(text), Some(read), "{text}");
    }
}

#[test]
fn a_part_below_one_nanosecond_rounds_up_to_one() {
    assert_eq!(limit("0.0000000001"), Some(Duration::new(0, 1)));
    assert_eq!(limit("0.0000000000000000001"), Some(Duration::new(0, 1)));
    assert_eq!(limit("0.0000000010000000000"), Some(Duration::new(0, 1)));
    assert_eq!(limit("0.9999999999s"), Some(Duration::from_secs(1)));
    assert_eq!(
        limit("0.9999999999999999999999m"),
        Some(Duration::from_secs(60))
    );
}

#[test]
fn a_text_of_another_form_reads_as_no_limit() {
    for text in [
        "", "s", ".5", "1e3", "inf", "-1", "+1", "1 ", " 1", "1ms", "1S", "1.5.5", "1,5", "0x10",
        "1line", "١", "1.s.", "1..", "m1",
    ] {
        assert_eq!(limit(text), None, "{text:?}");
    }
}

#[test]
fn a_count_past_the_range_of_seconds_reads_as_no_limit() {
    assert_eq!(
        limit("18446744073709551615"),
        Some(Duration::from_secs(u64::MAX))
    );
    assert_eq!(limit("18446744073709551616"), None);
    assert_eq!(limit("18446744073709551615m"), None);
    assert_eq!(limit("18446744073709551615.9999999999"), None);
    assert_eq!(
        limit("307445734561825860m"),
        Some(Duration::from_secs(u64::MAX - 15))
    );
    assert_eq!(limit("307445734561825861m"), None);
}
