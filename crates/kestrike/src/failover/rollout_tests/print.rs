//! Cases of a build's print: the text [`text`] writes, read back by [`read`] and by [`entries`], and each
//! refusal of the two readers by its exact error. The expected texts are written out here, and the digest of
//! the running test build is computed here from the bytes of its executable.

use sha2::{Digest, Sha256};

use crate::failover::rollout::print::{
    Entry, PrintRefusal, RowRefusal, build_line, entries, read, report, row, text,
};
use crate::failover::rollout::{Family, FormatRefusal, FormatSet, Versions};

/// The digest of [`PRINT`]: the bytes 0 to 31 in order.
fn digest() -> [u8; 32] {
    std::array::from_fn(|at| u8::try_from(at).unwrap())
}

/// The set of [`PRINT`]: the family at place `at` reads `10 + at` to `30 + at` and writes `20 + at` to
/// `25 + at`, and the last family reads up to the largest version.
fn set() -> FormatSet {
    let rows = std::array::from_fn(|at| {
        let place = u32::try_from(at).unwrap();
        let high = if at + 1 == Family::COUNT {
            u32::MAX
        } else {
            30 + place
        };
        Versions {
            reads: (10 + place, high),
            writes: (20 + place, 25 + place),
        }
    });
    FormatSet::new(rows).unwrap()
}

/// The print of [`digest`] and [`set`], written out.
const PRINT: &str = "\
build=000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f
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
";

/// The lines of [`PRINT`], the build line first.
fn lines() -> Vec<String> {
    PRINT.lines().map(str::to_owned).collect()
}

/// `lines` as a text, each line ended by a line feed.
fn joined(lines: &[String]) -> String {
    lines.iter().map(|line| format!("{line}\n")).collect()
}

/// [`PRINT`] with its line `number`, counted from 1, replaced by `line`.
fn with_line(number: usize, line: &str) -> String {
    let mut lines = lines();
    lines[number - 1] = line.to_owned();
    joined(&lines)
}

/// A print is the build line and one row for each of the 21 families in the set's order, each family by its
/// variant's name with its read range ahead of its write range; a build whose executable was not read prints
/// `build=unread` over the same rows. A print that swapped a row's two ranges, two bounds of a range or two
/// families' rows, or that wrote the digest's bytes in another order or case, differs from the text here.
#[test]
fn a_print_is_the_build_line_and_one_row_for_each_family_in_the_set_s_order() {
    assert_eq!(Family::COUNT, 21);
    assert_eq!(text(Some(&digest()), &set()), PRINT);
    assert_eq!(PRINT.lines().count(), 1 + Family::COUNT);
    let unread = text(None, &set());
    let (build, rows) = unread.split_once('\n').unwrap();
    assert_eq!(build, "build=unread");
    assert_eq!(rows, PRINT.split_once('\n').unwrap().1);
}

/// A print reads back as the digest and the set it states, with and without the last line's line feed, and
/// an unread build reads back as no digest.
#[test]
fn a_print_reads_back_as_its_digest_and_its_set() {
    assert_eq!(read(PRINT), Ok((Some(digest()), set())));
    assert_eq!(
        read(PRINT.strip_suffix('\n').unwrap()),
        Ok((Some(digest()), set()))
    );
    assert_eq!(read(&text(None, &set())), Ok((None, set())));
}

/// The print of the running test build states the SHA-256 of the bytes of this process's executable and reads
/// back as the set this build declares, and the word's status is 0. The digest is computed here, from the
/// file the kernel names as the executable.
#[test]
fn the_print_of_the_running_build_reads_back_as_the_declared_set() {
    let executable = std::fs::read("/proc/self/exe").unwrap();
    let expected: [u8; 32] = Sha256::digest(&executable).into();
    let mut out = Vec::new();
    assert_eq!(report(&mut out), 0);
    let print = String::from_utf8(out).unwrap();
    assert_eq!(read(&print), Ok((Some(expected), FormatSet::current())));
    assert_eq!(print, text(Some(&expected), &FormatSet::current()));
}

/// A writer that takes one byte a call, refuses the byte behind its first `most`, and refuses its flush where
/// `flushes` is false.
struct Sparing {
    taken: Vec<u8>,
    most: usize,
    flushes: bool,
}

impl std::io::Write for Sparing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.taken.len() == self.most {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.taken.extend(bytes.first());
        Ok(bytes.len().min(1))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.flushes {
            Ok(())
        } else {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }
}

/// A print that its stream refuses ends the word with status 1, so no caller reads a print that was not
/// written as done: a stream that takes no byte, one that refuses a byte behind the print's first hundred, and
/// one that takes every byte and refuses the flush. A stream that takes one byte a call takes the whole print,
/// the bytes a stream that takes any count holds, and ends the word 0. A `report` that took a short write for
/// the whole print would end 0 beside a print cut short, and one that dropped the flush's error would end 0
/// beside a print its stream did not keep.
#[test]
fn a_print_that_its_stream_refuses_ends_1() {
    let stream = |most, flushes| Sparing {
        taken: Vec::new(),
        most,
        flushes,
    };
    assert_eq!(report(&mut stream(0, true)), 1);
    assert_eq!(report(&mut stream(100, true)), 1);
    assert_eq!(report(&mut stream(usize::MAX, false)), 1);
    let (mut whole, mut sparing) = (Vec::new(), stream(usize::MAX, true));
    assert_eq!((report(&mut whole), report(&mut sparing)), (0, 0));
    assert!(whole.len() > 100, "premise: a print holds more bytes");
    assert_eq!(sparing.taken, whole);
}

/// `read` refuses a first line that is no build line, at line 1: an empty text and an empty line, a family
/// row, a digest of 63 or 65 digits, a digest in capitals, a digest behind a sign, a digest of 64 bytes in
/// letters that are no ASCII, each across two pairs and each a pair of its own, another word in the digest's
/// place and none, and a build line behind a space.
#[test]
fn read_refuses_a_first_line_that_is_no_build_line() {
    let digits = &lines()[0]["build=".len()..];
    let firsts = [
        String::new(),
        lines()[1].clone(),
        format!("build={}", &digits[1..]),
        format!("build={digits}0"),
        format!("build={}", digits.to_uppercase()),
        format!("build=+{}", &digits[1..]),
        format!("build=0{}0", "\u{e9}".repeat(31)),
        format!("build={}", "\u{e9}".repeat(32)),
        "build=none".to_owned(),
        "build=".to_owned(),
        format!(" build={digits}"),
    ];
    assert_eq!(read(""), Err(PrintRefusal::Line(1)));
    for first in firsts {
        assert_eq!(
            read(&with_line(1, &first)),
            Err(PrintRefusal::Line(1)),
            "{first:?}"
        );
    }
}

/// `read` refuses, by its number, a line behind the first that is no row of one of the 21 families as the
/// print writes it: a second build line, an empty line, a line that ends in a carriage return, a row with a
/// second space, a row with a leading zero, a sign or a missing bound, a row with its two ranges in the other
/// order, a row with a word behind its ranges, a row with a bound above the bounds' type, a row in capitals, a
/// family's name in lower case or with a letter that is no ASCII, a row of a family beyond the 21 and a row
/// with no name.
#[test]
fn read_refuses_a_line_that_is_no_row_of_the_set_s_families() {
    let lines = lines();
    let others = [
        lines[0].clone(),
        String::new(),
        format!("{}\r", lines[3]),
        "family=Census  reads=13-33 writes=23-28".to_owned(),
        "family=Census reads=013-33 writes=23-28".to_owned(),
        "family=Census reads=+13-33 writes=23-28".to_owned(),
        "family=Census reads=13- writes=23-28".to_owned(),
        "family=Census reads=13 writes=23-28".to_owned(),
        "family=Census writes=23-28 reads=13-33".to_owned(),
        "family=Census reads=13-33 writes=23-28 more".to_owned(),
        "family=Census reads=13-33 writes=23-4294967296".to_owned(),
        "FAMILY=Census reads=13-33 writes=23-28".to_owned(),
        "family=census reads=13-33 writes=23-28".to_owned(),
        "family=C\u{e9}nsus reads=13-33 writes=23-28".to_owned(),
        "family=Status reads=13-33 writes=23-28".to_owned(),
        "family= reads=13-33 writes=23-28".to_owned(),
    ];
    for other in others {
        assert_eq!(
            read(&with_line(5, &other)),
            Err(PrintRefusal::Line(5)),
            "{other:?}"
        );
    }
    let mut longer = lines.clone();
    longer.push("family=Status reads=1-1 writes=1-1".to_owned());
    assert_eq!(read(&joined(&longer)), Err(PrintRefusal::Line(23)));
}

/// `read` refuses a print that lacks a family's row by that family, whichever family it is, also where the
/// row is the last.
#[test]
fn read_refuses_a_missing_family_by_that_family() {
    for family in Family::ALL {
        let mut lines = lines();
        lines.remove(1 + family.position());
        assert_eq!(
            read(&joined(&lines)),
            Err(PrintRefusal::Missing(family)),
            "{family:?}"
        );
    }
    assert_eq!(
        read(&lines()[0]),
        Err(PrintRefusal::Missing(Family::ShardRecord))
    );
}

/// `read` refuses a family's second row by that family: directly behind the first, behind the last row, and
/// in the place of another family's row, where the print lacks that other family as well; and a second row
/// with other ranges, valid by themselves, as it refuses a second copy of the first.
#[test]
fn read_refuses_a_repeated_family_by_that_family() {
    let lines = lines();
    let census = lines[4].clone();
    let mut twice = lines.clone();
    twice.insert(5, census.clone());
    assert_eq!(
        read(&joined(&twice)),
        Err(PrintRefusal::Repeated(Family::Census))
    );
    let mut behind = lines.clone();
    behind.push(census.clone());
    assert_eq!(
        read(&joined(&behind)),
        Err(PrintRefusal::Repeated(Family::Census))
    );
    for second in [census.as_str(), "family=Census reads=1-2 writes=1-1"] {
        assert_eq!(
            read(&with_line(9, second)),
            Err(PrintRefusal::Repeated(Family::Census)),
            "{second}"
        );
    }
}

/// `read` refuses a print that holds each family's one row with two rows exchanged, by the family whose row
/// stands first out of its place, also where a row holds a range the set's constructor refuses.
#[test]
fn read_refuses_a_misplaced_family_by_the_first_row_out_of_its_place() {
    let mut exchanged = lines();
    exchanged.swap(4, 5);
    assert_eq!(
        read(&joined(&exchanged)),
        Err(PrintRefusal::Misplaced(Family::Receipt))
    );
    exchanged[5] = "family=Census reads=13-33 writes=28-23".to_owned();
    assert_eq!(
        read(&joined(&exchanged)),
        Err(PrintRefusal::Misplaced(Family::Receipt))
    );
    let mut last_first = lines();
    let last = last_first.pop().unwrap();
    last_first.insert(1, last);
    assert_eq!(
        read(&joined(&last_first)),
        Err(PrintRefusal::Misplaced(Family::AttachmentEra))
    );
}

/// `read` refuses a range the set's constructor refuses, with the constructor's own refusal: writes that run
/// high to low, reads that run high to low, and writes that hold a version outside the reads.
#[test]
fn read_refuses_a_range_the_set_s_constructor_refuses() {
    for row in [
        "family=Census reads=13-33 writes=28-23",
        "family=Census reads=33-13 writes=23-28",
        "family=Census reads=13-33 writes=23-34",
        "family=Census reads=13-33 writes=12-28",
    ] {
        assert_eq!(
            read(&with_line(5, row)),
            Err(PrintRefusal::Set(FormatRefusal::Range(Family::Census))),
            "{row}"
        );
    }
}

/// `entries` reads a file of several prints as one entry for each build line, with the rows under it in the
/// file's order: an entry of an unread build, an entry with no row, an entry that lacks families of the set,
/// an entry that names a family beyond the set, two entries of one build, and one family in two entries. A
/// row whose writes hold a version outside its reads is read as written, and a name in another case is
/// another family, read beside the first in one entry. An empty file holds no entry.
#[test]
fn entries_reads_each_print_of_a_file_with_the_rows_it_holds() {
    let build = build_line(Some(&digest()));
    let file = format!(
        "build=unread\n{build}\nfamily=Census reads=1-2 writes=3-4\nfamily=Status reads=5-5 writes=5-5\nfamily=census reads=6-6 writes=6-6\n{build}\nfamily=Census reads=1-2 writes=1-2"
    );
    let rows = |rows: &[(&str, [u32; 4])]| {
        rows.iter()
            .map(|(family, [read_low, read_high, write_low, write_high])| {
                let versions = Versions {
                    reads: (*read_low, *read_high),
                    writes: (*write_low, *write_high),
                };
                ((*family).to_owned(), versions)
            })
            .collect()
    };
    let expected = vec![
        Entry {
            build: None,
            rows: Vec::new(),
        },
        Entry {
            build: Some(digest()),
            rows: rows(&[
                ("Census", [1, 2, 3, 4]),
                ("Status", [5, 5, 5, 5]),
                ("census", [6, 6, 6, 6]),
            ]),
        },
        Entry {
            build: Some(digest()),
            rows: rows(&[("Census", [1, 2, 1, 2])]),
        },
    ];
    assert_eq!(entries(&file), Ok(expected));
    assert_eq!(entries(""), Ok(Vec::new()));
    let whole = entries(PRINT).unwrap();
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].to_string(), PRINT);
    assert_eq!(
        whole[0].rows[3],
        ("Census".to_owned(), set().versions(Family::Census))
    );
}

/// `entries` refuses, by its number, a line that is neither a build line nor a family row under one: a family
/// row ahead of every build line, an empty line, a row with a leading zero, a row with no name, a row whose
/// name holds a byte that is no ASCII letter or digit, a line of other words, a build line with no digest, and
/// a row or a build line in other bytes at its end than the print writes: a row that ends in a carriage
/// return, a row with a space behind it and a build line that ends in a carriage return, each of which a
/// reader that cut or trimmed its lines otherwise would take.
#[test]
fn entries_refuses_a_line_that_is_no_build_line_and_no_row_under_one() {
    let census = row("Census", set().versions(Family::Census));
    assert_eq!(entries(&format!("{census}\n")), Err(RowRefusal::Line(1)));
    let (carried, spaced) = (format!("{census}\r"), format!("{census} "));
    let build = format!("{}\r", lines()[0]);
    for other in [
        "",
        "family=Census reads=013-33 writes=23-28",
        "family= reads=1-1 writes=1-1",
        "family=Cen.sus reads=1-1 writes=1-1",
        "release=1",
        "build=",
        &carried,
        &spaced,
        &build,
    ] {
        assert_eq!(
            entries(&with_line(5, other)),
            Err(RowRefusal::Line(5)),
            "{other:?}"
        );
    }
}

/// `entries` refuses, by its number, a row that names a family a second time in its entry, a second copy of
/// the first row and a row with other ranges that are valid by themselves alike, and a row with a
/// range that runs high to low, also where that row's family stands in its entry already.
#[test]
fn entries_refuses_a_repeated_family_and_a_range_that_runs_high_to_low() {
    let census = lines()[4].clone();
    for second in [census.as_str(), "family=Census reads=1-2 writes=1-1"] {
        assert_eq!(
            entries(&with_line(9, second)),
            Err(RowRefusal::Repeated(9)),
            "{second}"
        );
    }
    for row in [
        "family=Other reads=2-1 writes=1-1",
        "family=Other reads=1-1 writes=2-1",
        "family=Census reads=2-1 writes=1-1",
    ] {
        assert_eq!(
            entries(&with_line(9, row)),
            Err(RowRefusal::Range(9)),
            "{row}"
        );
    }
}
