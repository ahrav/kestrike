//! Cases of the reader of a file of sets: [`entries`] over texts written out here, each refusal by its exact
//! error and line, and one entry of the declared set held to the text [`set_text`] writes and to the reader
//! of one set, [`Declared::read`].

use crate::failover::rollout::print::{Entry, RowRefusal, entries};
use crate::failover::rollout::{Family, FormatSet, Versions};
use crate::version::{Declared, SetRefusal, family_row, set_text};

const FORM: &str = "format-set=1";
const DIGEST: &str =
    "executable-sha256=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const CENSUS: &str = "family=Census reads=13-33 writes=23-28";

/// The digest that [`DIGEST`] states: the bytes 0 to 31 in order.
fn digest() -> [u8; 32] {
    std::array::from_fn(|at| u8::try_from(at).unwrap())
}

/// One whole entry: the form line, [`DIGEST`] and a row for each of the 26 families, where the family at
/// place `at` reads `10 + at` to `30 + at` and writes `20 + at` to `25 + at`, and `AttachmentEra` reads up to
/// the largest version.
const SET: &str = "\
format-set=1
executable-sha256=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
family=ShardRecord reads=10-30 writes=20-25
family=VolumeRecord reads=11-31 writes=21-26
family=CoveragePage reads=12-32 writes=22-27
family=Census reads=13-33 writes=23-28
family=Receipt reads=14-34 writes=24-29
family=HostRecord reads=15-35 writes=25-30
family=Activation reads=16-36 writes=26-31
family=RecordHeader reads=17-37 writes=27-32
family=RecoveryBlock reads=18-38 writes=28-33
family=CheckpointUnit reads=19-39 writes=29-34
family=Watermark reads=20-40 writes=30-35
family=Assignment reads=21-41 writes=31-36
family=Frame reads=22-42 writes=32-37
family=ClockContract reads=23-43 writes=33-38
family=Mappings reads=24-44 writes=34-39
family=Link reads=25-45 writes=35-40
family=Report reads=26-46 writes=36-41
family=Request reads=27-47 writes=37-42
family=Heartbeat reads=28-48 writes=38-43
family=Probe reads=29-49 writes=39-44
family=AttachmentEra reads=30-4294967295 writes=40-45
family=TakeoverFence reads=31-51 writes=41-46
family=WaveGrade reads=32-52 writes=42-47
family=GenerationWait reads=33-53 writes=43-48
family=SuffixRun reads=34-54 writes=44-49
family=SuffixBound reads=35-55 writes=45-50
";

/// [`SET`] with `line` at the 1-based line `number`.
fn with_line(number: usize, line: &str) -> String {
    let mut lines: Vec<&str> = SET.lines().collect();
    lines[number - 1] = line;
    lines.iter().map(|line| format!("{line}\n")).collect()
}

fn versions([read_low, read_high, write_low, write_high]: [u32; 4]) -> Versions {
    Versions {
        reads: (read_low, read_high),
        writes: (write_low, write_high),
    }
}

fn rows(rows: &[(&str, [u32; 4])]) -> Vec<(String, Versions)> {
    rows.iter()
        .map(|(family, ranges)| ((*family).to_owned(), versions(*ranges)))
        .collect()
}

/// An entry of the running build's set displays as the text `set_text` writes for its digest, which both
/// readers take back: the six programs' word and a file of sets hold one form.
#[test]
fn an_entry_of_the_declared_set_is_the_text_set_text_writes_and_reads_back_through_both_readers() {
    let set = FormatSet::current();
    let entry = Entry {
        digest: digest(),
        rows: (Family::ALL.iter())
            .map(|family| (format!("{family:?}"), set.versions(*family)))
            .collect(),
    };
    let text = entry.to_string();
    assert_eq!(text, set_text(&digest()));
    assert_eq!(text.lines().count(), 2 + Family::COUNT);
    assert!(text.starts_with(&format!("{FORM}\n{DIGEST}\nfamily=ShardRecord reads=")));
    assert_eq!(entry.digest_line(), DIGEST);
    assert_eq!(entries(&text), Ok(vec![entry]));
    let digest = digest();
    assert_eq!(Declared::read(&text), Ok(Declared { digest, set }));
    assert_eq!(family_row("Census", versions([13, 33, 23, 28])), CENSUS);
}

/// A form line with its digest line opens an entry and each row belongs to the entry opened last. An entry
/// may hold no row, lack a family, name one beyond the 26 or in another case, and repeat an earlier entry's
/// digest; the last line's line feed may be absent, and an empty text holds no entry.
#[test]
fn entries_reads_each_print_of_a_file_with_the_rows_it_holds() {
    let file = format!(
        "{FORM}\n{DIGEST}\n{FORM}\n{DIGEST}\nfamily=Census reads=1-2 writes=3-4\nfamily=Status reads=5-5 writes=5-5\nfamily=census reads=6-6 writes=6-6\n{FORM}\n{DIGEST}\nfamily=Census reads=1-2 writes=1-2"
    );
    let expected = vec![
        Entry {
            digest: digest(),
            rows: Vec::new(),
        },
        Entry {
            digest: digest(),
            rows: rows(&[
                ("Census", [1, 2, 3, 4]),
                ("Status", [5, 5, 5, 5]),
                ("census", [6, 6, 6, 6]),
            ]),
        },
        Entry {
            digest: digest(),
            rows: rows(&[("Census", [1, 2, 1, 2])]),
        },
    ];
    assert_eq!(entries(&file), Ok(expected));
    assert_eq!(entries(""), Ok(Vec::new()));
    let whole = entries(SET).unwrap();
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].digest, digest());
    assert_eq!(whole[0].rows.len(), 26);
    assert_eq!(
        whole[0].rows[3],
        ("Census".to_owned(), versions([13, 33, 23, 28]))
    );
    assert_eq!(
        whole[0].rows[20],
        ("AttachmentEra".to_owned(), versions([30, u32::MAX, 40, 45]))
    );
    assert_eq!(whole[0].to_string(), SET);
    assert_eq!(entries(SET.strip_suffix('\n').unwrap()), Ok(whole));
}

/// A line is taken only in the bytes the writer gives it: a row with a leading zero, a sign, a missing or
/// oversized bound, another order, further text, another keyword case or a name of other bytes, a form line
/// of another form, and a digest of another length, case or alphabet are each refused by their line. A text
/// that opens with `build=`, with the digest's 64 digits or with `unread` behind it, is refused at its first
/// line: a reader that took that line for an entry's head would read the file as a set.
/// With `build=` and the 64 digits at line 2, `entries` reports `RowRefusal::Line(2)` and [`Declared::read`]
/// reports `SetRefusal::Digest`. The refusal of a line out of place prints as one sentence, held here as a
/// literal: the line's number, the lines of an entry, and the two rules of a row that the rows above break
/// and its form does not show. A `Display` that printed the refusal's name and number, or the form of a
/// row alone, would print another text.
#[test]
fn entries_refuses_a_line_that_is_no_form_line_no_digest_line_and_no_row() {
    let (carried, spaced) = (format!("{CENSUS}\r"), format!("{CENSUS} "));
    let others = [
        "",
        "family=Census reads=013-33 writes=23-28",
        "family=Census reads=+13-33 writes=23-28",
        "family=Census reads=13- writes=23-28",
        "family=Census reads=13-33 writes=23-4294967296",
        "family=Census writes=23-28 reads=13-33",
        "family=Census reads=13-33 writes=23-28 more",
        "FAMILY=Census reads=13-33 writes=23-28",
        "family= reads=1-1 writes=1-1",
        "family=Cen.sus reads=1-1 writes=1-1",
        "family=C\u{e9}nsus reads=1-1 writes=1-1",
        "release=1",
        "build=unread",
        "format-set=2",
        "format-set=01",
        "format-set=1 ",
        "format-set=1\r",
        "executable-sha256=",
        &carried,
        &spaced,
    ];
    for other in others {
        assert_eq!(
            entries(&with_line(6, other)),
            Err(RowRefusal::Line(6)),
            "{other:?}"
        );
    }
    assert_eq!(
        RowRefusal::Line(6).to_string(),
        "line 6 is no line of an entry in its place: an entry is the line format-set=1, then \
         executable-sha256= with 64 lowercase hexadecimal digits, then its rows family=<name> \
         reads=<low>-<high> writes=<low>-<high>, with a name of one or more ASCII letters and digits and \
         each bound written in ASCII decimal digits, at most 4294967295, with no leading zero but for 0"
    );
    let digits = &DIGEST["executable-sha256=".len()..];
    assert_eq!(digits.len(), 64);
    let stated = [
        digits[1..].to_owned(),
        format!("{digits}0"),
        digits.to_uppercase(),
        format!("+{}", &digits[1..]),
        format!("{}\r", &digits[1..]),
        "\u{e9}".repeat(32),
    ];
    for stated in stated {
        let line = format!("executable-sha256={stated}");
        assert_eq!(
            entries(&with_line(2, &line)),
            Err(RowRefusal::Line(2)),
            "{line:?}"
        );
    }
    let build_line = with_line(2, &format!("build={digits}"));
    assert_eq!(
        entries(&build_line),
        Err(RowRefusal::Line(2)),
        "entries, build= and the 64 digits behind the form line; a reader that takes build= as a second \
         spelling of the digest line reads an entry"
    );
    assert_eq!(
        Declared::read(SET).map(|read| read.digest),
        Ok(digest()),
        "premise: Declared::read takes the text whose second line the next text changes"
    );
    assert_eq!(
        Declared::read(&build_line),
        Err(SetRefusal::Digest),
        "Declared::read, build= and the 64 digits behind the form line; a reader that takes build= as a \
         second spelling of the digest line reads a set"
    );
    let rows: String = (SET.lines().skip(2))
        .map(|row| format!("{row}\n"))
        .collect();
    for head in [format!("build={digits}"), "build=unread".to_owned()] {
        assert_eq!(
            entries(&format!("{head}\n{rows}")),
            Err(RowRefusal::Line(1)),
            "{head:?}"
        );
    }
}

/// A digest line stands only directly behind a form line: at the head of a text, in a form line's place,
/// among the rows and behind a whole entry it is refused.
#[test]
fn entries_refuses_a_digest_line_with_no_form_line_directly_ahead_of_it() {
    assert_eq!(entries(&format!("{DIGEST}\n")), Err(RowRefusal::Line(1)));
    assert_eq!(entries(&with_line(1, DIGEST)), Err(RowRefusal::Line(1)));
    assert_eq!(entries(&with_line(3, DIGEST)), Err(RowRefusal::Line(3)));
    assert_eq!(entries(&with_line(6, DIGEST)), Err(RowRefusal::Line(6)));
    assert_eq!(
        entries(&format!("{SET}{DIGEST}\n{CENSUS}\n")),
        Err(RowRefusal::Line(29))
    );
}

/// The line behind a form line is the entry's digest line: a row, a second form line, an empty line, a
/// line of another form and a digest line that states no digit there are refused by that line, so no entry
/// stands under no digest. The digest line of no digit stands in the digest's own place and is refused as
/// a line: a reader that took it for a digest would open an entry under it.
#[test]
fn entries_refuses_a_line_behind_a_form_line_that_is_no_digest_line() {
    for other in [
        CENSUS,
        FORM,
        "",
        "format-set=2",
        "release=1",
        "executable-sha256=",
    ] {
        assert_eq!(
            entries(&with_line(2, other)),
            Err(RowRefusal::Line(2)),
            "{other:?}"
        );
    }
    assert_eq!(
        entries(&format!("{SET}{FORM}\n{CENSUS}\n")),
        Err(RowRefusal::Line(30))
    );
}

/// A text that ends at a form line is refused by the line its digest line would stand at, with and without
/// the form line's line feed.
#[test]
fn entries_refuses_a_form_line_that_ends_the_text_at_the_line_its_digest_line_would_stand_at() {
    assert_eq!(entries(FORM), Err(RowRefusal::Line(2)));
    assert_eq!(entries(&format!("{FORM}\n")), Err(RowRefusal::Line(2)));
    assert_eq!(
        entries(&format!("{SET}{FORM}\n")),
        Err(RowRefusal::Line(30))
    );
    assert_eq!(entries(&format!("{SET}{FORM}")), Err(RowRefusal::Line(30)));
    assert_eq!(entries(&with_line(28, FORM)), Err(RowRefusal::Line(29)));
}

/// A row belongs to an entry: one ahead of the first form line is refused as a line, ahead of the check of
/// its range.
#[test]
fn entries_refuses_a_row_ahead_of_every_entry() {
    assert_eq!(entries(&format!("{CENSUS}\n")), Err(RowRefusal::Line(1)));
    assert_eq!(entries(CENSUS), Err(RowRefusal::Line(1)));
    assert_eq!(
        entries(&format!("{CENSUS}\n{SET}")),
        Err(RowRefusal::Line(1))
    );
    assert_eq!(
        entries(&format!("family=Other reads=2-1 writes=1-1\n{SET}")),
        Err(RowRefusal::Line(1))
    );
}

/// A family stands once in an entry, whatever its second row's ranges, and a range runs low to high, in a
/// family of the 26 and beyond them; the range is judged ahead of the repeat. The same family in a second
/// entry is no repeat. Two rows of one family beyond the 26, each in its place under the entry and with
/// ranges that run low to high, are read up to the second, which is refused as the repeat: a reader that
/// looked for a repeat among the 26 alone would take both.
#[test]
fn entries_refuses_a_repeated_family_and_a_range_that_runs_high_to_low() {
    for second in [CENSUS, "family=Census reads=1-2 writes=1-1"] {
        assert_eq!(
            entries(&with_line(10, second)),
            Err(RowRefusal::Repeated(10)),
            "{second}"
        );
    }
    let other = "family=Other reads=1-1 writes=1-1";
    let once = entries(&format!("{SET}{other}\n")).unwrap();
    assert_eq!(
        once[0].rows.len(),
        27,
        "premise: one row of a family beyond the 26 is read"
    );
    assert_eq!(
        entries(&format!(
            "{SET}{other}\nfamily=Other reads=1-2 writes=1-1\n"
        )),
        Err(RowRefusal::Repeated(30))
    );
    for row in [
        "family=Other reads=2-1 writes=1-1",
        "family=Other reads=1-1 writes=2-1",
        "family=Census reads=2-1 writes=1-1",
    ] {
        assert_eq!(
            entries(&with_line(10, row)),
            Err(RowRefusal::Range(10)),
            "{row}"
        );
    }
    let twice = entries(&format!("{SET}{SET}")).unwrap();
    assert_eq!(twice.len(), 2);
    assert_eq!(twice[0], twice[1]);
    assert_eq!(twice[1].rows.len(), 26);
}
