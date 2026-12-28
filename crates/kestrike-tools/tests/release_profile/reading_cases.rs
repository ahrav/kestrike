use super::reading::judged;
use super::text::{Profile, Record};

/// A profile of one loop that holds 9,600 of 10,000 counts, three functions of `net` with 100 each
/// and one other with 100, each under the crate hash `hash`.
fn recorded(hash: &str) -> Vec<Record> {
    let record = |path: &str, shape: u64, count: u64| Record {
        name: format!("_RNvNtCs{hash}_8kestrike{path}"),
        hash: shape,
        counters: vec![count],
        kinds: Vec::new(),
    };
    vec![
        record("5store8checksum", 1, 9_600),
        record("3net4poll", 2, 100),
        record("3net4send", 3, 100),
        record("3net4recv", 4, 100),
        record("4host5start", 5, 100),
    ]
}

fn profile(records: Vec<Record>) -> Profile {
    Profile {
        header: vec![":ir".to_owned()],
        records,
    }
}

#[test]
fn a_profile_fits_the_tree_it_was_recorded_on_whole() {
    let recorded = profile(recorded("AAAAAAAAAAA"));
    let reading = judged(&recorded, std::slice::from_ref(&recorded));
    assert_eq!((reading.all, reading.rest), ((10_000, 10_000), (400, 400)));
    assert!(reading.fits());
    let lines = reading.lines();
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with(
            "release-profile: fit: 100.00 percent of the profile's counts lie in functions the \
             builds hold with the same shape, and 100.00 percent of the counts outside the \
             largest function, _RNvNtCs_8kestrike5store8checksum;"
        ),
        "{lines:?}"
    );
}

/// A reading that named a function by its name alone would say nothing of whether the name is gone
/// or the shape changed, and one in whole percent would give this function no share.
#[test]
fn a_changed_function_is_named_with_its_share_and_what_the_builds_hold_of_it() {
    let mut recorded = recorded("AAAAAAAAAAA");
    recorded[4].counters = vec![5_000];
    let mut built = recorded.clone();
    built[1].hash = 20;
    built[2].name.push('x');
    let reading = judged(&profile(recorded), &[profile(built)]);
    assert_eq!(
        (reading.all, reading.rest),
        ((14_700, 14_900), (5_100, 5_300))
    );
    assert!(reading.fits());
    assert_eq!(
        reading.lines()[1..],
        [
            "release-profile: lost: 0.67 percent of the counts, \
             _RNvNtCsAAAAAAAAAAA_8kestrike3net4poll: the builds hold it with another shape",
            "release-profile: lost: 0.67 percent of the counts, \
             _RNvNtCsAAAAAAAAAAA_8kestrike3net4send: no build holds its name",
        ]
    );
}

#[test]
fn a_profile_whose_crate_hashes_all_moved_does_not_fit() {
    let reading = judged(
        &profile(recorded("AAAAAAAAAAA")),
        &[profile(recorded("BBBBBBBBBBB"))],
    );
    assert_eq!((reading.all, reading.rest), ((0, 10_000), (0, 400)));
    assert!(!reading.fits());
    assert_eq!(reading.lost.len(), 5);
    assert!(reading.lost.iter().all(|(_, _, reshaped)| !reshaped));
}

/// A bound on the share of all counts alone would pass this profile at 97 percent, with every
/// function of `net` unguided. The loop is written under two crate hashes, and a reading that left
/// out one of its two names would keep the other in the second share.
#[test]
fn the_largest_function_intact_with_every_function_of_net_changed_does_not_fit() {
    let mut recorded = recorded("AAAAAAAAAAA");
    recorded.extend(self::recorded("BBBBBBBBBBB"));
    let mut built = recorded.clone();
    for record in built
        .iter_mut()
        .filter(|record| record.name.contains("3net"))
    {
        record.hash += 10;
    }
    let reading = judged(&profile(recorded), &[profile(built)]);
    assert_eq!((reading.all, reading.rest), ((19_400, 20_000), (200, 800)));
    assert_eq!(reading.largest, "_RNvNtCs_8kestrike5store8checksum");
    assert!(!reading.fits());
}

#[test]
fn a_profile_with_no_count_does_not_fit() {
    let reading = judged(&profile(Vec::new()), &[profile(recorded("AAAAAAAAAAA"))]);
    assert!(!reading.fits());
    assert!(reading.lines()[0].contains("no count of the profile's counts"));
}
