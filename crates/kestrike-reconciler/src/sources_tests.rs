use super::Failures;

/// Every clone counts into one tally. A take returns one line per source in name order, with the first failed call's
/// text and the count where a source counted more than one call, and leaves the tally empty for every clone.
#[test]
fn a_take_returns_one_line_per_source_with_its_first_text_and_empties_the_shared_tally() {
    let failures = Failures::default();
    assert_eq!(failures.take(), Vec::<String>::new());
    let shared = failures.clone();
    shared.note("volumes", &"DescribeVolumes returned UnauthorizedOperation");
    failures.note("store", &"GetItem returned A");
    shared.note("store", &"GetItem returned B");
    failures.note("store", &"GetItem returned C");
    assert_eq!(
        failures.take(),
        [
            "store: GetItem returned A; 3 calls of this source failed",
            "volumes: DescribeVolumes returned UnauthorizedOperation",
        ]
    );
    assert_eq!(shared.take(), Vec::<String>::new());
    shared.note("store", &"GetItem returned D");
    assert_eq!(failures.take(), ["store: GetItem returned D"]);
}
