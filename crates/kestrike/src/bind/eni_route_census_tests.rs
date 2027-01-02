//! The reader of the kernel's IPv6 route counts, `route_census`, held to the text of `rt6_stats`, and the
//! three answers of `settled_table`, each held by itself over scripted listings and readings.

use std::io;

use super::route_census;
use crate::bind::fixture::Fixture;

/// `route_census` hands out the seven counts of `rt6_stats` as the file holds them, each in its place. A file of
/// seven distinct counts, none of them zero, reads as those seven numbers in the file's order: the expected
/// array is each field's value worked by hand, as `0b03` is 11 times 256 and 3. A reader that left a count out,
/// handed two out in each other's places or read a field in another base would hand out another array. A field
/// that is no hexadecimal number refuses the file as `InvalidData` in the third place and in the sixth as well,
/// two of the places that the census of a capture's IPv6 program leaves out (`Host::shown_census`): the reader
/// holds every field to its form, whichever of its callers compares the count.
#[test]
fn the_route_census_is_the_file_s_seven_counts_each_in_its_place() {
    let fixture = Fixture::new(512);
    let net = fixture.root.join("proc/thread-self/net");
    let read = |text: &str| {
        fixture.file("proc/thread-self/net/rt6_stats", text);
        route_census(&net).map_err(|error| error.kind())
    };
    assert_eq!(
        read("0011 002a 0b03 00c4 0105 f006 0a17\n"),
        Ok([17, 42, 2819, 196, 261, 61446, 2583])
    );
    for (text, place) in [
        ("0011 002a 0b0g 00c4 0105 f006 0a17\n", "third"),
        ("0011 002a 0b03 00c4 0105 f00g 0a17\n", "sixth"),
    ] {
        assert_eq!(
            read(text),
            Err(io::ErrorKind::InvalidData),
            "a field that is no hexadecimal number in the {place} place"
        );
    }
}

/// `settled_table` answers with three values, and each row holds each of them by itself: the text of the
/// later of the two listings that agree, as the kernel printed it; the census that listing stood under,
/// all seven counts of the reading ahead of it; and whether the four counts that traffic leaves still
/// differed between any two readings that the call took. The listings of the kernel's route table and the
/// readings of the census are scripted one by one, and the expected values are written out by hand from
/// the script.
///
/// In each row the two listings that agree differ in their reference count alone, the seventh field of
/// their one line, so the text tells the later listing from the earlier. In the first row every reading
/// is the same: the answer is the second listing's text, that reading and no move. In the second the first
/// listing, of another line, stands under readings whose fourth count is one higher, and the two that
/// agree under the first row's reading: the census is the answering listing's, which shows nothing of the
/// earlier counts, and the move is told. In the third the reading ahead of the first listing alone holds
/// the fourth count one higher, so the call passes over that listing: the move is told all the same. In
/// the fourth the two listings that agree stand under readings that differ in the third count alone, which
/// traffic moves: the census is the later listing's, with its own third count, and no move is told. In the
/// fifth the two listings that agree stand under readings that differ in the seventh count, as a route
/// discarded between the two moves it, and in the fifth, which reads above zero at the later listing: the
/// census is the later listing's in all seven counts, that fifth among them, and the move is told. It is
/// the one row where a move is told and the two listings that agree stand under different readings.
///
/// The wrong builds this rejects: one that answers with the earlier listing's text or census, also one
/// that does so only where it tells a move; one that hands the four still counts back in the census's
/// place, or the census with its fifth count as zero; one that tells a move from the readings around
/// the answering listing alone, or from the readings behind its listings alone; and one that holds all
/// seven counts to each other.
///
/// Each script hands its reads out from a thread of its own, which ends once the script is drained
/// (`TableReads::left`). Both are drained and joined ahead of the row's first assertion, so a row that
/// fails leaves no thread behind.
#[test]
fn the_settled_table_answers_with_its_later_listing_that_listing_s_census_and_whether_a_still_count_moved()
 {
    use crate::bind::eni_tests::{census_line, table_reads};
    const STILL: [u32; 7] = [0x36, 0x1c, 0x01, 0x1d, 0x00, 0x02, 0x319];
    const ADDED: [u32; 7] = [0x36, 0x1c, 0x01, 0x1e, 0x00, 0x02, 0x319];
    const BUSY: [u32; 7] = [0x36, 0x1c, 0x02, 0x1d, 0x00, 0x02, 0x319];
    const DISCARDED: [u32; 7] = [0x36, 0x1c, 0x01, 0x1d, 0x03, 0x02, 0x31a];
    let zero = "0".repeat(32);
    let line = |destination: &str, references: &str| {
        format!(
            "{destination} 40 {zero} 00 {zero} 00000100 {references} 00000000 00000001     ens6\n"
        )
    };
    let other = line("20010db8000100000000000000000000", "00000001");
    let (earlier, later) = (
        line("fe800000000000000000000000000000", "00000001"),
        line("fe800000000000000000000000000000", "00000002"),
    );
    type Row<'a> = (&'a [&'a str], &'a [[u32; 7]], [u32; 7], bool, &'a str);
    let rows: [Row<'_>; 5] = [
        (
            &[&earlier, &later],
            &[STILL, STILL, STILL, STILL],
            STILL,
            false,
            "every reading alike",
        ),
        (
            &[&other, &earlier, &later],
            &[ADDED, ADDED, STILL, STILL, STILL, STILL],
            STILL,
            true,
            "the first listing under a fourth count one higher",
        ),
        (
            &[&earlier, &earlier, &later],
            &[ADDED, STILL, STILL, STILL, STILL, STILL],
            STILL,
            true,
            "the reading ahead of the first listing alone with the fourth count one higher",
        ),
        (
            &[&earlier, &later],
            &[STILL, STILL, BUSY, BUSY],
            BUSY,
            false,
            "the two listings under readings that differ in the third count alone",
        ),
        (
            &[&earlier, &later],
            &[STILL, STILL, DISCARDED, DISCARDED],
            DISCARDED,
            true,
            "the two listings under readings that differ in the seventh count and in the fifth",
        ),
    ];
    for (listings, readings, census, moved, row) in rows {
        let fixture = Fixture::new(512);
        let net = fixture.root.join("proc/thread-self/net");
        let script: Vec<String> = readings.iter().map(census_line).collect();
        let script: Vec<&str> = script.iter().map(String::as_str).collect();
        let tables = table_reads(&fixture, "proc/thread-self/net/ipv6_route", listings);
        let stats = table_reads(&fixture, "proc/thread-self/net/rt6_stats", &script);
        let answer = super::settled_table(&net, "ipv6_route", || Ok(()));
        let left = (tables.left(), stats.left());
        let (text, under, told) = answer.unwrap_or_else(|error| panic!("{row}: {error}"));
        assert_eq!(text, later, "{row}: the text is the later listing's");
        assert_eq!(
            under, census,
            "{row}: the census is the answering listing's, all seven counts"
        );
        assert_eq!(
            told, moved,
            "{row}: whether a still count differed between two readings"
        );
        assert_eq!(
            left,
            (0, 0),
            "{row}: (the listings left untaken, the readings left untaken)"
        );
    }
}
