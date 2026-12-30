//! A mapping's huge-page share over listings written by hand.

use std::io;

use super::area_listing::{HugeShare, PagesUnread, huge_shares};
use super::mapping::Region;

const CONTROL: (Region, usize, usize) = (Region::Control, 0x40_0000, 0x60_0000);
const INDEX: (Region, usize, usize) = (Region::Index, 0x100_0000, 0x40_1000);

fn area(range: &str, count: &str) -> String {
    format!(
        "{range} rw-p 00000000 00:00 0 \nSize: 4 kB\n{count}ShmemPmdMapped: 2048 kB\nVmFlags: rd wr\n"
    )
}

fn huge(kilobytes: usize) -> String {
    format!("AnonHugePages: {kilobytes:8} kB\n")
}

fn read(listing: &str) -> [Result<usize, PagesUnread>; 2] {
    let shares = huge_shares(Ok(listing.as_bytes()), &[CONTROL, INDEX]);
    let [control, index] = shares[..] else {
        panic!("one share for each mapping: {shares:?}");
    };
    let named = |share: HugeShare| (share.region, share.bytes);
    assert_eq!(
        (named(control), named(index)),
        ((Region::Control, 0x60_0000), (Region::Index, 0x40_1000))
    );
    [control.huge, index.huge]
}

#[test]
fn a_share_sums_the_huge_bytes_of_the_mapping_s_own_areas_alone() {
    let neighbour = area("200000-400000", &huge(2048));
    let index = area("1000000-1401000", &huge(0));
    let all = [
        neighbour.clone(),
        area("400000-a00000", &huge(6144)),
        index.clone(),
    ]
    .concat();
    assert_eq!(
        read(&all),
        [Ok(6_291_456), Ok(0)],
        "all of one mapping and none of the other"
    );
    let halves = [
        area("400000-800000", &huge(2048)),
        area("800000-a00000", &huge(2048)),
    ]
    .concat();
    assert_eq!(
        read(&[neighbour, halves, index].concat()),
        [Ok(4_194_304), Ok(0)],
        "a part"
    );
}

#[test]
fn a_mapping_whose_account_cannot_be_read_gives_no_count_and_leaves_the_other_s() {
    let index = area("1000000-1401000", &huge(4096));
    let other = Ok(4_194_304);
    let with = |control: String| read(&[control, index.clone()].concat());
    assert_eq!(
        with(String::new()),
        [Err(PagesUnread::Bounds), other],
        "no area"
    );
    for (range, what) in [
        ("400000-c00000", "an area that reaches past the mapping"),
        ("200000-a00000", "an area that begins ahead of it"),
        ("400000-800000", "a gap at its end"),
        ("600000-a00000", "a gap at its start"),
    ] {
        assert_eq!(
            with(area(range, &huge(2048))),
            [Err(PagesUnread::Bounds), other],
            "{what}"
        );
    }
    let uncounted = area("400000-a00000", "");
    assert_eq!(
        with(uncounted),
        [Err(PagesUnread::Count), other],
        "an area with no count"
    );
}

#[test]
fn a_listing_that_fails_or_holds_a_malformed_count_gives_no_count_of_any_mapping() {
    let malformed = Err(PagesUnread::Listing(io::ErrorKind::InvalidData));
    for count in [
        "AnonHugePages: 2048\n".to_owned(),
        "AnonHugePages: many kB\n".to_owned(),
        "AnonHugePages: 18446744073709551615 kB\n".to_owned(),
        huge(6145),
        huge(2048).repeat(2),
    ] {
        let listing = [
            area("400000-a00000", &count),
            area("1000000-1401000", &huge(0)),
        ]
        .concat();
        assert_eq!(read(&listing), [malformed; 2], "{count:?}");
    }
    let refused: io::Result<&[u8]> = Err(io::ErrorKind::PermissionDenied.into());
    let shares = huge_shares(refused, &[CONTROL]);
    assert_eq!(
        shares[0].huge,
        Err(PagesUnread::Listing(io::ErrorKind::PermissionDenied))
    );
}

#[test]
fn a_share_reads_as_the_words_of_a_start_s_line() {
    let share = |huge| {
        HugeShare {
            region: Region::Index,
            bytes: 45_522_944,
            huge,
        }
        .to_string()
    };
    assert_eq!(share(Ok(0)), "0 of the index mapping's 45522944 bytes");
    let denied = PagesUnread::Listing(io::ErrorKind::PermissionDenied);
    assert_eq!(
        share(Err(denied)),
        "unread of the index mapping's 45522944 bytes (/proc/self/smaps: permission denied)"
    );
}
