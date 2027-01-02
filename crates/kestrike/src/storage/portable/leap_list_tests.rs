//! The host's list against texts written by hand: what a list adds behind the build's date, each cause that leaves the build's table alone, and a load that counts by the extended table.

use std::path::Path;

use super::SegmentV2;
use super::clock::{ClockScale, LEAPS, PhysicalClock};
use super::contract::ClockContract;
use super::leap_list::{HOST_LIST, LeapRefusal, LeapReport, LeapSource, LeapTable, sha1};
use super::recovery::Recovery;
use super::recovery_tests::{M, contract, reading};

const SECOND: u64 = 1_000_000_000;
/// 2027-07-01T00:00:00Z, the month behind the first month end that the build's table does not know.
const JULY: u64 = 1_814_400_000;
/// 2027-12-28T00:00:00Z.
const DECEMBER: u64 = 1_829_952_000;
/// 2027-09-10T00:00:00Z.
const SEPTEMBER: u64 = 1_820_534_400;
/// 2027-10-01T00:00:00Z.
const OCTOBER: u64 = 1_822_348_800;

/// A list with the leap seconds of 2015 and 2016, the rows `more`, the expiry `expires` in seconds since 1900 and the checksum `sum`, which `sha1sum` gives for the digits.
fn list(expires: &str, more: &str, sum: &str) -> String {
    format!(
        "#\tIn the following text, the symbol '#' introduces a comment.\n\
         #\n\
         #$\t4008000000\n\
         #@\t{expires}\n\
         #\n\
         3644697600      36      # 1 Jul 2015\n\
         3692217600      37      # 1 Jan 2017\n\
         {more}#\n\
         #h\t{sum}\n"
    )
}

/// The list that expires on 28 December 2027 and names no leap second behind 2016.
fn quiet() -> String {
    list(
        "4038940800",
        "",
        "89745769 19ed5a38 70f1527c e6125f33 72c4e946",
    )
}

fn extended(text: &str) -> LeapTable {
    LeapTable::extended(Some(text.as_bytes()))
}

fn host(known_until: u64) -> LeapReport {
    LeapReport {
        known_until,
        source: LeapSource::Host,
    }
}

/// The whole seconds of life behind `M` that a load at the label `at` gives a pair read at `read` with 30 days of life, under the month ends of `table`.
fn seconds_left(table: &LeapTable, read: u64, at: u64) -> u32 {
    let pair = (read + 30 * 86_400 * SECOND, 30 * 86_400_000);
    let local: ClockContract = contract(0);
    let at = reading(at, at);
    let recovery = Recovery::under(&table.leaps(), &local.encode(), &local, &at, Some(M));
    recovery.deadline(pair).unwrap() - (M / SECOND) as u32
}

/// A list that ends behind the build's table adds its own leap seconds and its date. A second that the host alone knows comes off a life that has met it, and a list that knows of none at that month end spares the life what the build's table takes for an unknown one.
#[test]
fn a_list_settles_the_month_ends_behind_the_builds_date() {
    let inserted = list(
        "4038940800",
        "4023388800      38      # 1 Jul 2027\n",
        "8e28613f cf13d1db 0fa5d69c aa5b8570 8053693a",
    );
    let (inserted, quiet) = (extended(&inserted), extended(&quiet()));
    assert_eq!(inserted.report, host(DECEMBER));
    assert_eq!(quiet.report, host(DECEMBER));
    assert_eq!(
        inserted.leaps().seconds,
        [(1_483_228_800, 1), (JULY, 1)],
        "the build's second and the host's"
    );
    assert_eq!(quiet.leaps().seconds, LEAPS.seconds);
    let (read, at) = ((JULY - 86_400) * SECOND, (JULY + 86_400) * SECOND);
    let left = |table: &LeapTable| seconds_left(table, read, at);
    let whole = 28 * 86_400;
    assert_eq!(left(&inserted), whole - 1, "a second that the host knows");
    assert_eq!(left(&quiet), whole, "no second, as the host knows");
    let build = LeapTable::build(None);
    assert_eq!(left(&build), whole - 1, "a month end that nobody settles");
}

/// A list past its date of expiry still settles the month ends ahead of that date. One that expires on 10 September 2027 is read on 20 September: the end of August takes nothing off a life, and the end of September, which it does not know, takes a second.
#[test]
fn an_expired_list_settles_the_month_ends_ahead_of_its_expiry() {
    let list = list(
        "4029523200",
        "",
        "9c13b9e6 9ed5d41a d45f3312 2d17b136 f480263c",
    );
    let table = extended(&list);
    assert_eq!(table.report, host(SEPTEMBER));
    let day = |days: u64| (SEPTEMBER + days * 86_400) * SECOND;
    let august = (SEPTEMBER - 11 * 86_400) * SECOND;
    assert_eq!(seconds_left(&table, august, day(10)), 9 * 86_400);
    assert_eq!(seconds_left(&table, day(10), day(25)), 15 * 86_400 - 1);
}

/// The list of the build's own edition parses with the checksum that it carries and adds nothing, since it ends where the build's table does. One that ends a second later adds its date. So the later of the two dates stands in either order.
#[test]
fn a_list_that_ends_no_later_than_the_builds_table_adds_nothing() {
    let edition = "#$\t3992312697\n#@\t4023129600\n\
        2272060800 10\n2287785600 11\n2303683200 12\n2335219200 13\n2366755200 14\n2398291200 15\n\
        2429913600 16\n2461449600 17\n2492985600 18\n2524521600 19\n2571782400 20\n2603318400 21\n\
        2634854400 22\n2698012800 23\n2776982400 24\n2840140800 25\n2871676800 26\n2918937600 27\n\
        2950473600 28\n2982009600 29\n3029443200 30\n3076704000 31\n3124137600 32\n3345062400 33\n\
        3439756800 34\n3550089600 35\n3644697600 36\n3692217600 37\n\
        #h\ta9bad145 84c31c70 758402aa b37bfd54 5923836a\n";
    let older = LeapTable::build(Some(LeapRefusal::Older));
    assert_eq!(extended(edition), older);
    let same = list(
        "4023129600",
        "",
        "7d2d5c16 403bf1e8 cc3b8332 46a81d60 695ec6d0",
    );
    assert_eq!(extended(&same), older);
    let later = list(
        "4023129601",
        "",
        "4c79bda5 2baa94b7 79ab38a7 41e329c1 a800bfe1",
    );
    assert_eq!(extended(&later).report, host(LEAPS.known_until + 1));
}

/// A list that names a leap second up to the build's date that the build's table lacks, or lacks one that the table names, is left out whole.
#[test]
fn a_list_that_contradicts_the_builds_table_adds_nothing() {
    let refused = LeapTable::build(Some(LeapRefusal::Contradicts));
    let more = list(
        "4038940800",
        "3786825600      38      # 1 Jan 2020\n",
        "bb97c9d7 f0e6acfa 4c1efff0 190d0ebb 7ebff9c4",
    );
    assert_eq!(extended(&more), refused);
    let fewer = "#$\t4008000000\n#@\t4038940800\n\
        3439756800 34\n3550089600 35\n3644697600 36\n\
        #h\t5c8c3c2b 8f7d90d4 2e9ad24f 72271b49 02518800\n";
    assert_eq!(extended(fewer), refused);
}

/// A list speaks for the time up to its expiry. One that names a leap second behind it, inserted or removed, is left out whole, whether it expires weeks or one second ahead of that second, and so is one whose last update lies a second behind its expiry. So a removed second that a list names behind its expiry lengthens no life: the load takes the month end for an unknown one. A second and an update at the instant of the expiry stand.
#[test]
fn a_list_that_speaks_of_time_behind_its_expiry_adds_nothing() {
    let refused = LeapTable::build(Some(LeapRefusal::Contradicts));
    let october = |expires, count: u32, sum| {
        let row = format!("4031337600      {count}      # 1 Oct 2027\n");
        extended(&list(expires, &row, sum))
    };
    for (count, leap, weeks, second, at) in [
        (
            38,
            1,
            "f0bc5e94 48c424b9 e8445e72 4416baaf 71b2e749",
            "2fbad0a9 5b5a311b bebaccf5 2aa89ec2 dda112de",
            "3c8806e0 d4af4b40 4a6100a1 ce11894f 437337a2",
        ),
        (
            36,
            -1,
            "dc7e49ff fa7f2fcb b8b665ce 913b40d6 3ae4ee64",
            "fda40b97 d1ede857 74355c23 fdc7cf0d 048a9073",
            "138610bd 6997bf07 653966d6 5294f575 c77f229d",
        ),
    ] {
        let behind = october("4029523200", count, weeks);
        assert_eq!(behind, refused, "{leap}, three weeks behind");
        let (read, label) = ((OCTOBER - 86_400) * SECOND, (OCTOBER + 86_400) * SECOND);
        assert_eq!(seconds_left(&behind, read, label), 28 * 86_400 - 1);
        let behind = october("4031337599", count, second);
        assert_eq!(behind, refused, "{leap}, a second behind");
        let stands = october("4031337600", count, at);
        assert_eq!(stands.report, host(OCTOBER), "{leap}, at the expiry");
        let seconds = [LEAPS.seconds, &[(OCTOBER, leap)]].concat();
        assert_eq!(stands.leaps().seconds, seconds);
    }
    let updated = |update, sum| {
        let text = list("4038940800", "", sum);
        extended(&text.replacen("4008000000", update, 1))
    };
    let behind = updated("4038940801", "6152ddf6 514942cb ada5f425 0cbacc48 265ae4a3");
    assert_eq!(behind, refused, "an update a second behind");
    let stands = updated("4038940800", "d539266a 0ebdcbe7 4f45d097 dcc7a93b 751e59b4");
    assert_eq!(stands.report, host(DECEMBER), "an update at the expiry");
}

/// A digit that its checksum does not cover leaves a list out, in a date, in a row and in the checksum itself.
#[test]
fn a_list_whose_checksum_does_not_hold_adds_nothing() {
    let refused = LeapTable::build(Some(LeapRefusal::Checksum));
    for (from, to) in [
        ("4038940800", "4038940801"),
        ("4008000000", "4008000001"),
        ("3644697600      36", "3628800000      36"),
        ("89745769", "89745768"),
    ] {
        let text = quiet().replacen(from, to, 1);
        assert_ne!(text, quiet(), "{from}");
        assert_eq!(extended(&text), refused, "{from}");
    }
}

/// A line that does not parse, a line that is missing or stands twice, and rows that are no leap seconds leave a list out, whatever its checksum.
#[test]
fn a_list_that_does_not_parse_adds_nothing() {
    let refused = LeapTable::build(Some(LeapRefusal::Malformed));
    let row = "3692217600      37      # 1 Jan 2017\n";
    for (from, to, form) in [
        ("#@\t4038940800\n", "", "no expiry"),
        ("#$\t4008000000\n", "", "no update"),
        ("#h\t", "#\t", "no checksum"),
        ("#@\t", "#@\t4038940800\n#@\t", "two expiries"),
        ("4038940800", "4038940800x", "an expiry with a letter"),
        ("4038940800", "+4038940800", "an expiry with a sign"),
        ("4038940800", "2208988799", "an expiry ahead of the epoch"),
        ("89745769 ", "", "a checksum of four words"),
        ("89745769", "8974576g", "a checksum with a letter past f"),
        (row, "3692217600\n", "a row of one word"),
        (row, "3692217600 37 1\n", "a row of three words"),
        (row, "3692217600 38\n", "two seconds at once"),
        (row, "3692217600 36\n", "no second"),
        (row, "3692217601 37\n", "a second past midnight"),
        (row, "3692304000 37\n", "the second day of a month"),
        (row, "3644697600 37\n", "a row that goes back"),
        (row, "", "one row"),
    ] {
        let text = quiet().replacen(from, to, 1);
        assert_ne!(text, quiet(), "{form}");
        assert_eq!(extended(&text), refused, "{form}");
    }
    let table = LeapTable::extended(Some(b"#$\t\xff\n"));
    assert_eq!(table, refused, "bytes that are no text");
}

/// A list that is absent, is a directory or is longer than a list is leaves the build's table alone. A file that holds a list extends it.
#[test]
fn a_list_that_cannot_be_read_adds_nothing() {
    let refused = LeapTable::build(Some(LeapRefusal::Unreadable));
    let room = std::env::temp_dir().join(format!("leap-list-{}", std::process::id()));
    std::fs::create_dir_all(&room).unwrap();
    assert_eq!(LeapTable::of_host(&room.join("absent")), refused, "absent");
    assert_eq!(LeapTable::of_host(&room), refused, "a directory");
    let path = room.join("leap-seconds.list");
    std::fs::write(&path, quiet()).unwrap();
    assert_eq!(LeapTable::of_host(&path).report, host(DECEMBER));
    let comment = "#".repeat((1 << 16) - quiet().len());
    std::fs::write(&path, quiet() + &comment).unwrap();
    assert_eq!(LeapTable::of_host(&path).report, host(DECEMBER), "the most");
    std::fs::write(&path, quiet() + &comment + "#").unwrap();
    assert_eq!(LeapTable::of_host(&path), refused, "a byte more");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&room).unwrap();
}

/// A table of a stepped scale's load names no smear, whatever the host's list says.
#[test]
fn the_host_list_moves_no_stepped_load() {
    let table = extended(&quiet());
    let at = (DECEMBER + 10 * 86_400) * SECOND;
    let smears = |scale| table.leaps().smears(scale, at);
    assert!(smears(ClockScale::UtcStepped).is_none());
    assert!(smears(ClockScale::UtcSmeared).is_some());
    assert!(HOST_LIST.ends_with("/leap-seconds.list"));
}

/// The two messages of FIPS 180-4's examples, of one block and of two.
#[test]
fn the_checksum_is_sha_1() {
    let one = [
        0xA999_3E36,
        0x4706_816A,
        0xBA3E_2571,
        0x7850_C26C,
        0x9CD0_D89D,
    ];
    assert_eq!(sha1(b"abc"), one);
    let two = [
        0x8498_3E44,
        0x1C3B_D26E,
        0xBAAE_4AA1,
        0xF951_29E5,
        0xE546_70F1,
    ];
    let text = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    assert_eq!(sha1(text), two);
}

/// The provider over the clock segment asks the host for its list, whatever the segment holds. Where the host has none the table names that cause, which the default of a provider does not.
#[test]
fn the_provider_over_the_clock_segment_asks_for_the_hosts_list() {
    let mut provider = SegmentV2::from_files(None, None, ClockScale::UtcSmeared, 1, 1).unwrap();
    let table = provider.leaps();
    assert_eq!(table, LeapTable::of_host(Path::new(HOST_LIST)));
    assert_ne!(table, LeapTable::build(None));
}
