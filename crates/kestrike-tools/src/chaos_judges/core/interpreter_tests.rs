use super::{Footprint, Point, VALIDITY, room};

/// The size of the recorder's locale archive in bytes.
const ARCHIVE_BYTES: u64 = 223_542_144;

#[test]
fn the_ledger_s_limit_stands_the_difference_of_the_bounds_above_the_sources() {
    assert_eq!(VALIDITY.least(Point::Sources), 28_500);
    assert_eq!(VALIDITY.least(Point::Ledger), 28_500 + 12_288);
    assert_eq!(VALIDITY.least(Point::Start), 17_850);
    assert_eq!(VALIDITY.least(Point::Load), 22_650);
    assert_eq!(VALIDITY.least(Point::First), 286_500);
    assert_eq!(VALIDITY.least(Point::Later), 287_250);
}

#[test]
fn a_limit_with_room_for_the_archive_counts_less_the_archive() {
    let mapped = ARCHIVE_BYTES.div_ceil(1024);
    assert_eq!(mapped, 218_303);
    assert_eq!(room(256_000, None), 256_000);
    assert_eq!(room(256_000, Some(ARCHIVE_BYTES)), 256_000 - mapped - 446);
    assert_eq!(room(mapped + 6_946, Some(ARCHIVE_BYTES)), 6_946 - 446);
    assert_eq!(room(mapped + 6_945, Some(ARCHIVE_BYTES)), mapped + 6_945);
    assert_eq!(room(102_400, Some(ARCHIVE_BYTES)), 102_400);
    assert_eq!(room(0, Some(u64::MAX)), 0);
}

/// `first_refused` returns the first stage whose minimum exceeds the room available under
/// `limit` KiB.
fn first_refused(footprint: &Footprint, limit: u64, archive: bool) -> Option<Point> {
    let room = room(limit, archive.then_some(ARCHIVE_BYTES));
    [
        Point::Start,
        Point::Load,
        Point::Sources,
        Point::Ledger,
        Point::First,
        Point::Later,
    ]
    .into_iter()
    .find(|point| room < footprint.least(*point))
}

#[test]
fn the_recorded_limits_of_the_validity_script_fall_in_their_stages() {
    let under_c = [
        (20_000, Some(Point::Load)),
        (25_000, Some(Point::Sources)),
        (32_000, Some(Point::Ledger)),
        (38_000, Some(Point::Ledger)),
        (102_400, Some(Point::First)),
        (284_000, Some(Point::First)),
        (286_900, Some(Point::Later)),
        (409_600, None),
    ];
    for (limit, stage) in under_c {
        assert_eq!(first_refused(&VALIDITY, limit, false), stage, "{limit}");
    }
    let with_archive = [
        (102_400, Some(Point::First)),
        (228_000, Some(Point::Start)),
        (236_000, Some(Point::Start)),
        (238_000, Some(Point::Load)),
        (244_000, Some(Point::Sources)),
        (250_000, Some(Point::Ledger)),
        (256_000, Some(Point::Ledger)),
        (258_000, Some(Point::Ledger)),
        (409_600, Some(Point::First)),
        (500_000, Some(Point::First)),
        (1_048_576, None),
    ];
    for (limit, stage) in with_archive {
        assert_eq!(first_refused(&VALIDITY, limit, true), stage, "{limit}");
    }
}
