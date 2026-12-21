//! The mappings file's two formats as this build takes them: it writes format 4, and it reads format 4 and
//! format 5, the record of a bind that recorded the mark of its bound instance.
//!
//! A format 5 record is a format 4 record with one more line, `nvme.instance=<n>`, behind `nvme.pci`, and the
//! first line `format=5`. Each format 5 text here is built by hand from the bytes the writer wrote for the same
//! record with no mark, so no expected text comes from a writer of format 5: this build has none.

use std::fs;

use super::mappings::Mappings;
use super::mappings_tests::sample;
use super::other_format_tests::{Answer, Answers, Seen, answers_to, with_format_line};

/// The mark the hand-built records carry: the highest number of 64 bits.
const MARK: &str = "18446744073709551615";

/// `text`, a format 4 record, as the format 5 record whose device entry carries the mark `value` spells: the
/// first line `format=5`, and the line `nvme.instance=<value>` behind the `nvme.pci` line, or at the end of a
/// record with no controller.
fn marked(text: &str, format: &str, value: &str) -> String {
    let line = format!("nvme.instance={value}\n");
    let text = with_format_line(text, format, "format=5");
    match text.find("nvme.pci=") {
        Some(at) => {
            let end = at + text[at..].find('\n').unwrap() + 1;
            format!("{}{line}{}", &text[..end], &text[end..])
        }
        None => text + &line,
    }
}

/// The bytes this build writes for a record whose entry carries no mark are format 4's, as a build that knew no
/// format 5 wrote them: the expected text is spelled here line by line. A writer that named its records format
/// 5, or wrote an empty mark line, would differ.
#[test]
fn a_record_with_no_mark_is_written_as_the_format_4_bytes() {
    let dir = crate::scratch::own_dir(&super::fixture::temp_base(), "marked-format-4", 0o700);
    let path = dir.join("mappings");
    sample(Some("nvme")).write(&path).unwrap();
    let written = fs::read_to_string(&path).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let expected = [
        "format=4",
        "instance=i-0123456789abcdef0",
        "boot=6f2a9a1c-0000-4000-8000-000000000001",
        "wc.kernel=6.1.0-wc",
        "wc.config_sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "wc.patch=wc-1",
        "wc.modules=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:\
         bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb:4C1D2E3F4A5B6C7D8E9F0A1",
        "nvme.volume=vol-0123456789abcdef0",
        "nvme.bdf=0000:00:1f.0",
        "nvme.nsid=1",
        "nvme.sector_size=512",
        "nvme.capacity=68719476736",
        "nvme.original_driver=nvme",
        "nvme.original_override=nvme",
        "nvme.kind=ebs",
        "nvme.serial=vol0123456789abcdef0",
        "nvme.pci=1d0f:8061",
        "",
    ]
    .join("\n");
    assert_eq!(written, expected);
}

/// A format 5 record reads as the format 4 record of the same lines with the mark its line spells: both readers
/// return the written record with that one member set, for a controller alone and for a controller with the
/// ENI. A record with no controller is no format 5 record: the mark's line stands for a controller's entry, and
/// the reader refuses it at the entry's first missing key. A reader that dropped the mark, or that took the
/// line for a key outside its format, fails here.
#[test]
fn a_format_5_record_reads_as_its_format_4_lines_with_the_mark() {
    let seen = answers_to("marked-read", |text, format| {
        vec![("format 5".to_owned(), marked(text, format, MARK))]
    });
    let read: Vec<(&str, String)> = seen
        .iter()
        .map(|(shape, _, answers)| {
            assert_eq!(answers.read, answers.read_regular, "{shape}");
            let read = match &answers.read {
                Answer::Record(record) => {
                    let mut record = record.clone();
                    let entry = record.nvme.as_mut().unwrap();
                    let mark = format!("{:?}", entry.instance.take());
                    let written = super::other_format_tests::records()
                        .into_iter()
                        .find(|(written, _)| written == shape)
                        .map(|(_, record)| record);
                    assert_eq!(Some(*record), written, "{shape}: the other members");
                    mark
                }
                other => format!("{other:?}"),
            };
            (*shape, read)
        })
        .collect();
    assert_eq!(
        read,
        [
            ("owner", format!("Some(InstanceMark({MARK}))")),
            ("owner with ENI", format!("Some(InstanceMark({MARK}))")),
            ("client", "Format(\"nvme.volume\")".to_owned()),
        ]
    );
}

/// What each edit of a record's text answers, from both readers, for every shape of record.
fn each_answers(seen: &[Seen], answer: fn() -> Answer) -> Vec<Seen> {
    seen.iter()
        .map(|(shape, edit, _)| (*shape, edit.clone(), Answers::both(answer)))
        .collect()
}

/// The two formats hold each other out. A format 5 record whose entry lacks the mark's line is refused naming
/// that line, with every other line as format 4 holds it: the number says the record carries a mark. A format 4
/// record that holds the mark's line is refused as one that holds any key outside its format. A reader that
/// took the line wherever it stood, or that read format 5 as format 4 with an optional line, fails here.
#[test]
fn a_format_5_record_without_the_mark_and_a_format_4_record_with_it_are_refused() {
    let without = answers_to("marked-without", |text, format| {
        vec![(
            "format 5 without the line".to_owned(),
            with_format_line(text, format, "format=5"),
        )]
    });
    assert_eq!(without.len(), 3);
    assert_eq!(
        without,
        each_answers(&without, || Answer::Format("nvme.instance"))
    );
    let with = answers_to("marked-with", |text, _| {
        vec![(
            "format 4 with the line".to_owned(),
            format!("{text}nvme.instance={MARK}\n"),
        )]
    });
    assert_eq!(with.len(), 3);
    assert_eq!(with, each_answers(&with, || Answer::Format("key")));
}

/// The mark's line holds one canonical decimal number of 64 bits, once. Both readers refuse, naming the line, a
/// value that is empty, signed, spaced, zero-padded, hexadecimal or one past 64 bits, and a second line of the
/// key, also where both lines hold one number. A reader that parsed the value leniently would read two texts as
/// one mark.
#[test]
fn a_format_5_record_refuses_a_mark_that_is_no_canonical_number_and_a_second_mark_line() {
    const VALUES: [&str; 8] = [
        "",
        "+7",
        "-7",
        " 7",
        "7 ",
        "007",
        "0x7",
        "18446744073709551616",
    ];
    let seen = answers_to("marked-values", |text, format| {
        let mut edits: Vec<(String, String)> = VALUES
            .into_iter()
            .map(|value| (format!("{value:?}"), marked(text, format, value)))
            .collect();
        let twice = marked(text, format, "7") + "nvme.instance=7\n";
        edits.push(("the line twice".to_owned(), twice));
        edits
    });
    let owners: Vec<Seen> = seen
        .into_iter()
        .filter(|(shape, _, _)| *shape != "client")
        .collect();
    assert_eq!(owners.len(), 2 * (VALUES.len() + 1));
    assert_eq!(
        owners,
        each_answers(&owners, || Answer::Format("nvme.instance"))
    );
}

/// This build writes no byte of format 5: its writer refuses an entry that carries a mark, as it refuses every
/// record its reader would read as another, and leaves the record's name as it stood. The entry is one a format
/// 5 record gave, so nothing here builds a mark of its own. A writer that dropped the mark would have written
/// the format 4 record, and a later read would hold a claim to the PCI pair alone with no word of it.
#[test]
fn the_writer_refuses_an_entry_that_carries_a_mark_and_writes_nothing() {
    let dir = crate::scratch::own_dir(&super::fixture::temp_base(), "marked-writer", 0o700);
    let path = dir.join("mappings");
    let unmarked = sample(Some("nvme"));
    unmarked.write(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let record = marked(&text, "format=4", MARK);
    fs::write(&path, &record).unwrap();
    let read = Mappings::read(&path).unwrap();
    let refused = read.write(&path).map_err(|error| error.kind());
    let standing = fs::read_to_string(&path).unwrap();
    let elsewhere = read.write(&dir.join("other")).map_err(|error| error.kind());
    let listed: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        (refused, elsewhere),
        (
            Err(std::io::ErrorKind::InvalidInput),
            Err(std::io::ErrorKind::InvalidInput)
        )
    );
    assert_eq!(standing, record, "the standing record keeps its bytes");
    assert_eq!(
        listed,
        ["mappings"],
        "no record and no staging file was written"
    );
    assert_ne!(read, unmarked, "premise: the read entry carries the mark");
}

/// A release over a format 5 record, as a later build's bind wrote it on the host: this build reads the record,
/// restores the controller to its recorded driver and removes the record, and writes no record again, so no
/// entry under the record's name or its staging name stands behind it. The record is placed by hand: the
/// format 4 record of the fixture's controller on `vfio-pci`, with the first line `format=5` and the mark's
/// line, whose number a `stat` of the fixture's function directory read. A release that refused the format, or
/// that wrote the record back in format 4, fails here.
#[test]
fn a_release_over_a_format_5_record_restores_the_controller_and_leaves_no_record() {
    use std::os::unix::fs::MetadataExt;

    use super::binder::mappings_path;
    use super::binder_tests::{new_binder, observed};
    use super::expected_identity_tests::recorded_on_vfio;
    use super::fixture::{BDF, Fixture};
    use super::identity::ControllerIdentity;

    let fixture = Fixture::new(4096);
    let recorded = recorded_on_vfio(&fixture, ControllerIdentity::EBS).map(drop);
    let path = mappings_path(&fixture.state_dir());
    let text = fs::read_to_string(&path).unwrap();
    let mark = fs::metadata(fixture.host.pci(BDF)).unwrap().ino();
    fs::write(&path, marked(&text, "format=4", &mark.to_string())).unwrap();
    let read = Mappings::read(&path).map(|record| {
        let entry = record.nvme.unwrap();
        (entry.bdf, format!("{:?}", entry.instance))
    });
    let before = observed(&fixture, BDF).0;
    let binder = new_binder(&fixture);
    let released = binder.release(&[]).map_err(|error| format!("{error:?}"));
    let after = observed(&fixture, BDF).0;
    let left: Vec<String> = fs::read_dir(fixture.state_dir())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("mappings"))
        .collect();
    drop(binder);
    drop(fixture);
    assert_eq!(recorded, Ok(()), "premise: the record is written");
    assert_eq!(
        (read.ok(), before.as_deref()),
        (
            Some((BDF.to_owned(), format!("Some(InstanceMark({mark}))"))),
            Some("vfio-pci")
        ),
        "premise: a format 5 record of the controller on vfio-pci, with the number of its function's directory"
    );
    assert_eq!(
        (released, after.as_deref(), left),
        (Ok(()), Some("nvme"), Vec::new()),
        "the release restores the controller and leaves no record and no staging file"
    );
}
