use super::{civil_from_days, days_from_civil, days_in, posix_seconds};

/// Each calendar second reads as its POSIX seconds, and a second `time.strptime` refuses reads as
/// none: values recorded from `calendar.timegm(time.strptime(text, format))`, `format` being
/// `"%Y-%m-%dT%H:%M:%S"` for a text with `T` and `"%Y-%m-%d %H:%M:%S"` for one with a space.
#[test]
fn a_calendar_second_is_its_posix_seconds_and_a_missing_day_is_none() {
    let cases = [
        ("1970-01-01T00:00:00", Some(0)),
        ("1969-12-31T23:59:59", Some(-1)),
        ("0001-01-01T00:00:00", Some(-62_135_596_800)),
        ("9999-12-31T23:59:59", Some(253_402_300_799)),
        ("2400-02-29T12:00:00", Some(13_574_606_400)),
        ("2000-02-29 00:00:00", Some(951_782_400)),
        ("1970-01-01T00:00:60", Some(60)),
        ("1970-01-01T00:00:61", Some(61)),
        ("1970-01-01T00:00:62", None),
        ("2100-02-29T00:00:00", None),
        ("1900-02-29T00:00:00", None),
        ("2026-04-31T00:00:00", None),
        ("0000-06-01T00:00:00", None),
        ("2026-00-01T00:00:00", None),
        ("2026-13-01T00:00:00", None),
        ("2026-01-00T00:00:00", None),
        ("2026-11-27T24:00:00", None),
        ("2026-11-27T23:60:00", None),
        ("2026-11-27T23:59", None),
        ("2026/11/27T23:59:59", None),
        ("2026-11-2xT23:59:59", None),
        ("2026-11-27T23:59:5é", None),
    ];
    for (text, seconds) in cases {
        assert_eq!(posix_seconds(text), seconds, "{text}");
    }
}

#[test]
fn each_day_of_the_years_1_to_9999_converts_both_ways() {
    let first = days_from_civil(1, 1, 1).unwrap();
    let last = days_from_civil(9999, 12, 31).unwrap();
    assert_eq!(
        (first, days_from_civil(1970, 1, 1), last),
        (-719_162, Some(0), 2_932_896)
    );
    let mut expected = (1, 1, 1);
    for day in first..=last {
        let date = civil_from_days(day);
        assert_eq!(date, expected, "day {day}");
        assert_eq!(days_from_civil(date.0, date.1, date.2), Some(day));
        let (year, month, of_month) = date;
        expected = if of_month < days_in(year, month).unwrap() {
            (year, month, of_month + 1)
        } else if month < 12 {
            (year, month + 1, 1)
        } else {
            (year + 1, 1, 1)
        };
    }
}

#[test]
fn each_end_of_the_day_offsets_converts_both_ways_and_the_days_beyond_are_none() {
    let ends = [
        (i64::MIN, (-25_252_734_927_764_585, 6, 7)),
        (i64::MIN + 1, (-25_252_734_927_764_585, 6, 8)),
        (i64::MIN / 86_400, (-292_277_022_657, 1, 28)),
        (i64::MAX / 86_400, (292_277_026_596, 12, 4)),
        (
            i64::try_from(u64::MAX / 86_400).unwrap(),
            (584_554_051_223, 11, 9),
        ),
        (i64::MAX - 1, (25_252_734_927_768_524, 7, 26)),
        (i64::MAX, (25_252_734_927_768_524, 7, 27)),
    ];
    for (day, date) in ends {
        assert_eq!(civil_from_days(day), date, "day {day}");
        let (year, month, of_month) = date;
        assert_eq!(
            days_from_civil(year, month, of_month),
            Some(day),
            "day {day}"
        );
    }
    let (year, month, day) = civil_from_days(i64::MAX);
    let after = if day < days_in(year, month).unwrap() {
        (year, month, day + 1)
    } else if month < 12 {
        (year, month + 1, 1)
    } else {
        (year + 1, 1, 1)
    };
    assert_eq!(days_from_civil(after.0, after.1, after.2), None);
    let (year, month, day) = civil_from_days(i64::MIN);
    let before = if day > 1 {
        (year, month, day - 1)
    } else if month > 1 {
        (year, month - 1, days_in(year, month - 1).unwrap())
    } else {
        (year - 1, 12, 31)
    };
    assert_eq!(days_from_civil(before.0, before.1, before.2), None);
    assert_eq!(days_from_civil(i64::MAX, 12, 31), None);
    assert_eq!(days_from_civil(i64::MIN, 1, 1), None);
}
