//! Cases of the capture of a table's build entries: the lines a writer gives held to a capture written out
//! here, each way a capture is not whole refused by the line that shows it, and the list with its verdict.
//! The hexadecimal digits of the keys and values below are those `xxd -p` writes for the texts beside them.

use crate::failover::rollout::capture::{
    Capture, Listed, Unwhole, end, head, item, list, page, read,
};
use crate::failover::rollout::print::entries;

const TABLE_ID: &str = "01234567-89ab-cdef-1032-547698badcfe";

/// The entry of the reconciler in zone 1 whose executable's digest is the bytes 0 to 31, which recorded no
/// revision and declares one family.
const PK_A: &str =
    "build#1#reconciler#000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SET_A: &str = "format-set=1\n\
                     executable-sha256=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n\
                     family=Census reads=1-1 writes=1-1\n";
const PK_A_HEX: &str = "6275696c642331237265636f6e63696c6572233030303130323033303430353036303730383039306130\
                        6230633064306530663130313131323133313431353136313731383139316131623163316431653166";
const VAL_A_HEX: &str = "6275696c642d656e7472793d310a6b696e643d7265636f6e63696c65720a7a6f6e653d310a7265766973\
                         696f6e3d756e7265636f726465640a666f726d61742d7365743d310a65786563757461626c652d736861\
                         3235363d3030303130323033303430353036303730383039306130623063306430653066313031313132\
                         31333134313531363137313831393161316231633164316531660a66616d696c793d43656e7375732072\
                         656164733d312d31207772697465733d312d310a";

/// The entry of a second build, whose digest opens with `ff`: a recorded revision and two families, one of
/// them beyond this build's.
const PK_B: &str =
    "build#1#reconciler#ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const SET_B: &str = "format-set=1\n\
                     executable-sha256=ff0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f\n\
                     family=Census reads=1-2 writes=2-2\n\
                     family=Later9 reads=3-4 writes=4-4\n";
const PK_B_HEX: &str = "6275696c642331237265636f6e63696c6572236666303130323033303430353036303730383039306130\
                        6230633064306530663130313131323133313431353136313731383139316131623163316431653166";
const VAL_B_HEX: &str = "6275696c642d656e7472793d310a6b696e643d7265636f6e63696c65720a7a6f6e653d310a7265766973\
                         696f6e3d303132333435363738396162636465663031323334353637383961626364656630313233343536\
                         370a666f726d61742d7365743d310a65786563757461626c652d7368613235363d666630313032303330\
                         343035303630373038303930613062306330643065306631303131313231333134313531363137313831\
                         393161316231633164316531660a66616d696c793d43656e7375732072656164733d312d322077726974\
                         65733d322d320a66616d696c793d4c61746572392072656164733d332d34207772697465733d342d340a";

/// `build#origin` and the origin of the table [`TABLE_ID`].
const ORIGIN_HEX: &str = "6275696c64236f726967696e";
const ORIGIN_VAL_HEX: &str = "6275696c642d6f726967696e3d310a7461626c652d69643d30313233343536372d383961622d636465\
                              662d313033322d3534373639386261646366650a";

/// `shard#7` and `volume#vol-0a`.
const SHARD_HEX: &str = "73686172642337";
const VOLUME_HEX: &str = "766f6c756d6523766f6c2d3061";

/// The eight lines of a capture of two pages: the first holds entry A, the origin and the shard record's
/// key, the second entry B and one more key.
fn lines() -> Vec<String> {
    vec![
        "build-capture=1".to_owned(),
        format!("table=kestrike-store table-id={TABLE_ID}"),
        format!("page=1 behind=- next={SHARD_HEX} keys=3 builds=2 read=20270102T131500Z"),
        format!("item pk={PK_A_HEX} ver=1 val={VAL_A_HEX}"),
        format!("item pk={ORIGIN_HEX} ver=1 val={ORIGIN_VAL_HEX}"),
        format!("page=2 behind={SHARD_HEX} next=- keys=2 builds=1 read=20270102T131501Z"),
        format!("item pk={PK_B_HEX} ver=3 val={VAL_B_HEX}"),
        "end pages=2 keys=5 builds=3".to_owned(),
    ]
}

fn text(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// The capture with the 1-based lines `from` to `to` taken out.
fn without(from: usize, to: usize) -> String {
    let mut lines = lines();
    lines.drain(from - 1..to);
    text(&lines)
}

/// The capture with `line` at the 1-based line `number`.
fn with_line(number: usize, line: &str) -> String {
    let mut lines = lines();
    lines[number - 1] = line.to_owned();
    text(&lines)
}

fn unhexed(digits: &str) -> Vec<u8> {
    let digits = digits.as_bytes().chunks(2);
    digits
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

/// The lines a writer gives for two pages are the capture written out here, digit for digit, and the reader
/// takes that capture back as its table, the stamps of its first and last page and its three items. A
/// writer that wrote a key or a value in another alphabet, or left a count out, would differ from the text.
#[test]
fn the_lines_a_writer_gives_are_the_capture_written_here_and_read_back_as_its_items() {
    let (value_a, value_b) = (unhexed(VAL_A_HEX), unhexed(VAL_B_HEX));
    let origin = unhexed(ORIGIN_VAL_HEX);
    let written = [
        head("kestrike-store", TABLE_ID),
        page(1, (None, Some("shard#7")), (3, 2), "20270102T131500Z"),
        item(PK_A, Some((1, &value_a))),
        item("build#origin", Some((1, &origin))),
        page(2, (Some("shard#7"), None), (2, 1), "20270102T131501Z"),
        item(PK_B, Some((3, &value_b))),
        end(2, 5, 3),
    ];
    let written = written.concat();
    assert_eq!(written, text(&lines()));
    assert_eq!(item(PK_B, None), format!("gone pk={PK_B_HEX}\n"));
    let stamps = ("20270102T131500Z".to_owned(), "20270102T131501Z".to_owned());
    let capture = Capture {
        table: "kestrike-store".to_owned(),
        table_id: TABLE_ID.to_owned(),
        read: stamps,
        items: vec![
            (PK_A.to_owned(), 1, value_a),
            ("build#origin".to_owned(), 1, origin),
            (PK_B.to_owned(), 3, value_b),
        ],
    };
    assert_eq!(read(&written), Ok(capture));
    let empty = format!(
        "{}{}{}",
        head("t", TABLE_ID),
        page(1, (None, None), (0, 0), "20270102T131500Z"),
        end(1, 0, 0)
    );
    assert_eq!(read(&empty).map(|capture| capture.items), Ok(Vec::new()));
}

/// A capture with a page missing is refused by the line that shows it: without its first page the page
/// numbered 2 stands where page 1 belongs; without its second page the end line stands where a page
/// belongs, since page 1 names a key to go on from; without its end line, or cut inside a line, the text
/// ends ahead of its end; and a page that lost one of its items states a count its lines do not hold. A
/// reader that took the lines it found for the table would print a list with a build missing.
#[test]
fn a_capture_that_lost_a_page_a_line_or_its_end_is_refused_by_the_line_that_shows_it() {
    let whole = text(&lines());
    let inside = whole.find("val=").unwrap() + 40;
    let table = [
        (without(3, 5), Unwhole::Line(3)),
        (without(6, 7), Unwhole::Line(6)),
        (without(8, 8), Unwhole::Cut(7)),
        (without(4, 4), Unwhole::Count(3)),
        (without(7, 7), Unwhole::Count(6)),
        (whole[..whole.len() - 1].to_owned(), Unwhole::Cut(8)),
        (whole[..inside].to_owned(), Unwhole::Cut(4)),
        (without(2, 8), Unwhole::Cut(1)),
        (String::new(), Unwhole::Form),
        ("build-capture=1".to_owned(), Unwhole::Form),
    ];
    for (capture, refusal) in table {
        assert_eq!(read(&capture), Err(refusal), "{capture}");
        let listed = list(&capture);
        assert_eq!(
            (listed.sets.as_str(), listed.lines.len(), listed.whole),
            ("", 1, false),
            "{listed:?}"
        );
        assert!(listed.lines[0].starts_with("not whole: "), "{listed:?}");
    }
}

/// A capture whose pages are no one reading from the table's start to its end is refused: a first page read
/// behind a key, a page read behind another key than the page ahead of it names, and a page behind the one
/// that ended the table. So is one whose counts its lines do not hold, one that holds a key twice, one with
/// an item that was gone at its read, and one with a line of another form in any place.
#[test]
fn a_capture_of_two_readings_of_wrong_counts_or_with_a_line_of_another_form_is_refused() {
    let page = |number: usize, behind: &str, next: &str| {
        format!("page={number} behind={behind} next={next} keys=2 builds=1 read=20270102T131501Z")
    };
    let behind_the_end = {
        let mut lines = lines();
        lines.insert(
            7,
            "page=3 behind=- next=- keys=0 builds=0 read=20270102T131502Z".to_owned(),
        );
        text(&lines)
    };
    let behind_the_last = format!("{}end pages=2 keys=5 builds=3\n", text(&lines()));
    let upper = VAL_B_HEX.to_uppercase();
    let table = [
        (
            with_line(
                3,
                &format!(
                    "page=1 behind={VOLUME_HEX} next={SHARD_HEX} keys=3 builds=2 read=20270102T131500Z"
                ),
            ),
            Unwhole::Gap(3),
        ),
        (with_line(6, &page(2, VOLUME_HEX, "-")), Unwhole::Gap(6)),
        (with_line(6, &page(2, "-", "-")), Unwhole::Gap(6)),
        (behind_the_end, Unwhole::Gap(8)),
        (
            with_line(8, "end pages=2 keys=6 builds=3"),
            Unwhole::Count(8),
        ),
        (
            with_line(8, "end pages=3 keys=5 builds=3"),
            Unwhole::Count(8),
        ),
        (
            with_line(8, "end pages=2 keys=5 builds=2"),
            Unwhole::Count(8),
        ),
        (
            with_line(
                3,
                &format!("page=1 behind=- next={SHARD_HEX} keys=1 builds=2 read=20270102T131500Z"),
            ),
            Unwhole::Count(3),
        ),
        (
            with_line(7, &format!("item pk={PK_A_HEX} ver=3 val={VAL_B_HEX}")),
            Unwhole::Twice(7),
        ),
        (
            with_line(7, &format!("gone pk={PK_B_HEX}")),
            Unwhole::Gone(7),
        ),
        (with_line(1, "build-capture=2"), Unwhole::Form),
        (
            with_line(
                2,
                "table=kestrike-store table-id=0123456789abcdef1032547698badcfe",
            ),
            Unwhole::Line(2),
        ),
        (
            with_line(2, &format!("table= table-id={TABLE_ID}")),
            Unwhole::Line(2),
        ),
        (with_line(6, &page(3, SHARD_HEX, "-")), Unwhole::Line(6)),
        (
            with_line(6, &format!("{} more", page(2, SHARD_HEX, "-"))),
            Unwhole::Line(6),
        ),
        (
            with_line(6, &page(2, SHARD_HEX, "-").replace("131501Z", "13150Z")),
            Unwhole::Line(6),
        ),
        (
            with_line(7, &format!("item pk={SHARD_HEX} ver=3 val={VAL_B_HEX}")),
            Unwhole::Line(7),
        ),
        (
            with_line(7, &format!("item pk={PK_B_HEX} ver=03 val={VAL_B_HEX}")),
            Unwhole::Line(7),
        ),
        (
            with_line(7, &format!("item pk={PK_B_HEX} ver=3 val={upper}")),
            Unwhole::Line(7),
        ),
        (
            with_line(7, &format!("item pk={PK_B_HEX} ver=3 val={VAL_B_HEX}0")),
            Unwhole::Line(7),
        ),
        (with_line(8, "end pages=2 keys=5"), Unwhole::Line(8)),
        (behind_the_last, Unwhole::Line(9)),
    ];
    for (capture, refusal) in table {
        assert_eq!(read(&capture), Err(refusal), "{capture}");
    }
}

/// The list of a whole capture whose origin names the capture's table: standard output is the two entries'
/// sets as their values hold them, a file of sets that `entries` reads as two entries, one for each build;
/// standard error is one line an entry with its kind, zone, digest and revision, the count and the verdict
/// `whole` with the table, its TableId and the stamps of the first and the last page. The verdict's line says
/// itself that a build which wrote to the table and put no entry is not named.
#[test]
fn a_whole_capture_with_its_table_s_origin_lists_each_entry_s_set_and_reads_whole() {
    let listed = list(&text(&lines()));
    let digits = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let expected = Listed {
        sets: format!("{SET_A}{SET_B}"),
        lines: vec![
            format!(
                "build entry {PK_A}: kind=reconciler zone=1 executable-sha256=00{digits} revision=unrecorded"
            ),
            format!(
                "build entry {PK_B}: kind=reconciler zone=1 executable-sha256=ff{digits} \
                 revision=0123456789abcdef0123456789abcdef01234567"
            ),
            "entries=2".to_owned(),
            format!(
                "whole: the table was read whole, every entry decodes and the origin is this table's; a build \
                 that wrote to the table and put no entry is not named; table \"kestrike-store\", TableId \
                 {TABLE_ID}, pages read from 20270102T131500Z to 20270102T131501Z"
            ),
        ],
        whole: true,
    };
    assert_eq!(listed, expected);
    let sets = entries(&listed.sets).unwrap();
    let firsts: Vec<u8> = sets.iter().map(|set| set.digest[0]).collect();
    assert_eq!(firsts, [0x00, 0xff]);
    assert_eq!(sets[1].rows.len(), 2);
}

/// A capture with no origin lists its entries and reads `not whole from the start`, in those words, and so
/// does one whose origin names another table than the capture's, as a table restored from a backup holds
/// it. A command that read such a list as whole would vouch for the builds that wrote before the list began.
#[test]
fn a_capture_without_its_table_s_origin_lists_its_entries_and_reads_not_whole_from_the_start() {
    let place = |id: &str| {
        format!(
            "table \"kestrike-store\", TableId {id}, pages read from 20270102T131500Z to 20270102T131501Z"
        )
    };
    let mut lines_without = lines();
    lines_without.remove(4);
    lines_without[2] = lines_without[2].replace("builds=2", "builds=1");
    lines_without[6] = "end pages=2 keys=5 builds=2".to_owned();
    let listed = list(&text(&lines_without));
    assert_eq!(
        (listed.sets.as_str(), listed.whole),
        (&*format!("{SET_A}{SET_B}"), false)
    );
    assert_eq!(listed.lines.len(), 4, "{listed:?}");
    assert_eq!(listed.lines[2], "entries=2");
    assert_eq!(
        listed.lines[3],
        format!(
            "not whole from the start: the capture holds no build#origin, so the list says nothing of the \
             builds that wrote to the table before its first entry; {}",
            place(TABLE_ID)
        )
    );
    let restored = "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1d03";
    let listed = list(&with_line(
        2,
        &format!("table=kestrike-store table-id={restored}"),
    ));
    assert_eq!(
        (listed.sets.as_str(), listed.whole),
        (&*format!("{SET_A}{SET_B}"), false)
    );
    assert_eq!(
        listed.lines[3],
        format!(
            "not whole from the start: build#origin names the table {TABLE_ID}, so it was made in another \
             table than this one; {}",
            place(restored)
        )
    );
}

/// An entry of a form this build does not know is named by its key, on its own line and in the verdict,
/// which is then not `whole`; the entries that decode are listed beside it. The same holds for an origin of
/// another form. A command that skipped such an item would print a whole list with a build missing.
#[test]
fn an_entry_or_an_origin_of_a_form_this_build_does_not_know_is_named_and_the_list_is_not_whole() {
    let later = "6275696c642d656e7472793d320a";
    let listed = list(&with_line(
        7,
        &format!("item pk={PK_B_HEX} ver=3 val={later}"),
    ));
    assert_eq!((listed.sets.as_str(), listed.whole), (SET_A, false));
    assert_eq!(
        listed.lines[1],
        format!(
            "build entry {PK_B}: not read: the value is of a form this build does not know: its first line \
             is neither build-entry=1 nor build-origin=1 in its place"
        )
    );
    assert_eq!(listed.lines[2], "entries=1");
    assert!(
        listed.lines[3].starts_with(&format!("not whole: the entry {PK_B} is not read; table ")),
        "{listed:?}"
    );
    let listed = list(&with_line(
        5,
        &format!("item pk={ORIGIN_HEX} ver=1 val={later}"),
    ));
    assert_eq!(
        (listed.sets.as_str(), listed.whole),
        (&*format!("{SET_A}{SET_B}"), false)
    );
    assert!(
        listed.lines[3].starts_with("not whole: build#origin is not read: the value is of a form"),
        "{listed:?}"
    );
}
