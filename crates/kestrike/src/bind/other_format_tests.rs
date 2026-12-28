//! A mappings file of another format.
//!
//! A mappings file names its format in its `format` line, and a reader that
//! finds no `format` line naming its own format answers `Version` before it
//! reads any other key. A file of another format can hold keys this format
//! lacks and can lack keys this format requires, so `Version` holds whatever
//! the other lines say, from `Mappings::read` (the binder's read) and from
//! `Mappings::read_regular` (the owner's locked read).
//!
//! Each test writes a record with the current writer, edits the text, reads it
//! through both readers into plain values, removes its directory, and asserts
//! last.

use std::fs;
use std::path::PathBuf;

use super::mappings::{Mappings, MappingsError};
use super::mappings_tests::{eni, sample};

/// How one read of a file ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// The reader returned a record, held here.
    Record(Box<Mappings>),
    Version,
    /// `Format` with the field it names.
    Format(&'static str),
    /// Any other error, in its debug form.
    Other(String),
}

impl From<Result<Mappings, MappingsError>> for Answer {
    fn from(result: Result<Mappings, MappingsError>) -> Self {
        match result {
            Ok(record) => Self::Record(Box::new(record)),
            Err(MappingsError::Version) => Self::Version,
            Err(MappingsError::Format(field)) => Self::Format(field),
            Err(other) => Self::Other(format!("{other:?}")),
        }
    }
}

/// The answers of the two readers to one file.
#[derive(Debug, PartialEq, Eq)]
struct Answers {
    read: Answer,
    read_regular: Answer,
}

impl Answers {
    fn both(answer: impl Fn() -> Answer) -> Self {
        Self {
            read: answer(),
            read_regular: answer(),
        }
    }
}

/// The three shapes a record takes: an owner's controller alone, an owner's
/// controller with the ENI, and a client's ENI alone.
fn records() -> [(&'static str, Mappings); 3] {
    let owner = sample(Some("nvme"));
    let mut both = sample(None);
    both.eni = Some(eni(2));
    let mut client = sample(None);
    client.nvme = None;
    client.eni = Some(eni(1));
    [
        ("owner", owner),
        ("owner with ENI", both),
        ("client", client),
    ]
}

fn scratch(name: &str) -> PathBuf {
    crate::scratch::own_dir(
        &super::fixture::temp_base(),
        &format!("mappings-other-format-{name}"),
        0o700,
    )
}

/// Whether `format`, the writer's `format` line, is neither of the two lines the edits put in its place, so
/// each edit names another format than the writer's.
fn names_neither_edit(format: &str) -> bool {
    format != "format=3" && format != "format=5"
}

/// One file a test read: the record's shape, the edit made to the
/// writer's text, and what the two readers answered.
type Seen = (&'static str, String, Answers);

/// Writes each record with the current writer and returns, for every edit
/// `edits` makes of the written text, what both readers answer to the edited
/// file. `edits` receives the written text and the one `format` line in it.
///
/// # Panics
///
/// `answers_to` requires a `format=` line that [`names_neither_edit`]
/// accepts, and panics otherwise.
fn answers_to(name: &str, edits: impl Fn(&str, &str) -> Vec<(String, String)>) -> Vec<Seen> {
    let dir = scratch(name);
    let path = dir.join("mappings");
    let mut seen = Vec::new();
    for (shape, record) in records() {
        record.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let formats: Vec<&str> = text
            .lines()
            .filter(|line| line.starts_with("format="))
            .collect();
        assert_eq!(formats.len(), 1, "premise: one format line in {text:?}");
        let format = formats[0];
        assert!(
            names_neither_edit(format),
            "premise: the writer's format line {format:?} is neither format=3 nor format=5"
        );
        for (edit, edited) in edits(&text, format) {
            fs::write(&path, edited).unwrap();
            let answers = Answers {
                read: Mappings::read(&path).into(),
                read_regular: Mappings::read_regular(&path).into(),
            };
            seen.push((shape, edit, answers));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    seen
}

/// `text` with its `format` line replaced by `line`, every other line as written.
fn with_format_line(text: &str, format: &str, line: &str) -> String {
    text.replacen(&format!("{format}\n"), &format!("{line}\n"), 1)
}

/// Every file of `seen` paired with the answers `Version` from both readers.
fn all_version(seen: &[Seen]) -> Vec<(&'static str, String, Answers)> {
    seen.iter()
        .map(|(shape, edit, _)| (*shape, edit.clone(), Answers::both(|| Answer::Version)))
        .collect()
}

/// The control: the text the current writer wrote, unedited, reads back as
/// the record written, from both readers.
#[test]
fn a_record_the_current_writer_wrote_reads_back_equal_from_both_readers() {
    let seen = answers_to("current", |text, _| {
        vec![("as written".to_owned(), text.to_owned())]
    });
    let expected: Vec<Seen> = records()
        .into_iter()
        .map(|(shape, record)| {
            let record = Box::new(record);
            (
                shape,
                "as written".to_owned(),
                Answers::both(|| Answer::Record(record.clone())),
            )
        })
        .collect();
    assert_eq!(seen, expected);
}

/// A file whose `format` line names an older or a newer format, with every
/// other line as the current writer wrote it, is refused as `Version`: the
/// other lines parsing as a current record does not make it one.
#[test]
fn an_older_or_newer_format_line_returns_version_with_the_other_lines_unchanged() {
    let seen = answers_to("unchanged", |text, format| {
        ["format=3", "format=5"]
            .into_iter()
            .map(|line| (line.to_owned(), with_format_line(text, format, line)))
            .collect()
    });
    assert_eq!(seen.len(), 6);
    assert_eq!(seen, all_version(&seen));
}

/// A file whose `format` line names an older or a newer format and that
/// holds a key this format lacks is refused as `Version`, not as
/// `Format("key")`: the version is judged before any key. The key is added
/// in the head, in the controller's section and in the ENI's section.
#[test]
fn an_older_or_newer_format_line_returns_version_with_a_key_this_format_lacks() {
    let seen = answers_to("added-key", |text, format| {
        let mut edits = Vec::new();
        for line in ["format=3", "format=5"] {
            for key in ["later=1", "nvme.later=1", "eni.later=1"] {
                let edited = with_format_line(text, format, line) + key + "\n";
                edits.push((format!("{line} with {key}"), edited));
            }
        }
        edits
    });
    assert_eq!(seen.len(), 18);
    assert_eq!(seen, all_version(&seen));
}

/// The control for the added keys: under the current `format` line each of
/// them is a key this format lacks, and both readers answer `Format("key")`.
#[test]
fn the_current_format_line_with_a_key_this_format_lacks_returns_format_key() {
    let seen = answers_to("current-key", |text, _| {
        ["later=1", "nvme.later=1", "eni.later=1"]
            .into_iter()
            .map(|key| (key.to_owned(), format!("{text}{key}\n")))
            .collect()
    });
    let expected: Vec<Seen> = seen
        .iter()
        .map(|(shape, edit, _)| {
            (
                *shape,
                edit.clone(),
                Answers::both(|| Answer::Format("key")),
            )
        })
        .collect();
    assert_eq!(seen.len(), 9);
    assert_eq!(seen, expected);
}

/// A file with no `format` line at all is refused as `Version`, with its
/// other lines as written and with a key this format lacks added.
#[test]
fn a_file_with_no_format_line_returns_version() {
    let seen = answers_to("no-format", |text, format| {
        let without = text.replacen(&format!("{format}\n"), "", 1);
        vec![
            ("no format line".to_owned(), without.clone()),
            (
                "no format line with later=1".to_owned(),
                without + "later=1\n",
            ),
        ]
    });
    assert_eq!(seen.len(), 6);
    assert_eq!(seen, all_version(&seen));
}

/// `names_neither_edit` rejects `format=3` because the matching edit would preserve the writer's format.
#[test]
fn a_writer_s_line_of_format_3_fails_the_premise() {
    assert!(names_neither_edit("format=4"));
    assert!(!names_neither_edit("format=3"));
}

/// `names_neither_edit` rejects `format=5` because the matching edit would preserve the writer's format.
#[test]
fn a_writer_s_line_of_format_5_fails_the_premise() {
    assert!(!names_neither_edit("format=5"));
}

/// Both readers return `Version` for a `format` line whose value differs
/// from the current format's text by a leading `0`, space or `+`, or by a
/// trailing `0`, `.1` or space.
#[test]
fn a_format_line_whose_value_only_resembles_the_current_format_returns_version() {
    let seen = answers_to("resembles", |text, format| {
        let prefixed = ["0", " ", "+"].map(|prefix| format.replacen('=', &format!("={prefix}"), 1));
        let suffixed = ["0", ".1", " "].map(|suffix| format!("{format}{suffix}"));
        (prefixed.into_iter().chain(suffixed))
            .map(|line| (line.clone(), with_format_line(text, format, &line)))
            .collect()
    });
    assert_eq!(seen.len(), 18);
    assert_eq!(seen, all_version(&seen));
}

fn held_answer(dir: &std::path::Path) -> Answer {
    let held = super::held_directory::HeldDirectory::open(dir).unwrap();
    Mappings::read_in(&held, std::ffi::OsStr::new("mappings")).into()
}

#[test]
fn a_held_directory_read_names_the_one_other_format_a_record_holds_and_this_build_s() {
    let build = super::MAPPINGS_VERSION;
    let named =
        |record: u32| -> Answer { Err(MappingsError::OtherVersion { record, build }).into() };
    let repeated = || Answer::Format("format");
    let current = format!("format={build}");
    let mixed = [
        format!("{current}\nformat=3"),
        format!("format=3\n{current}"),
    ];
    let rows: [(&str, Answer, Answer); 15] = [
        ("format=3", named(3), Answer::Version),
        ("format=5", named(5), Answer::Version),
        ("format=1", named(1), Answer::Version),
        ("format=4294967295", named(u32::MAX), Answer::Version),
        ("format=3\nlater=1", named(3), Answer::Version),
        ("format=3\nformat=5", Answer::Version, Answer::Version),
        ("format=3\nformat=3", Answer::Version, Answer::Version),
        ("format=0", Answer::Version, Answer::Version),
        ("format=03", Answer::Version, Answer::Version),
        ("format=+3", Answer::Version, Answer::Version),
        ("format=3 ", Answer::Version, Answer::Version),
        ("format=4294967296", Answer::Version, Answer::Version),
        ("format=", Answer::Version, Answer::Version),
        (&mixed[0], repeated(), repeated()),
        (&mixed[1], repeated(), repeated()),
    ];
    assert_eq!(
        named(3),
        Answer::Other(format!("OtherVersion {{ record: 3, build: {build} }}"))
    );
    let dir = scratch("held");
    let path = dir.join("mappings");
    let mut seen = Vec::new();
    for (shape, record) in records() {
        record.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(&current).count(), 1, "premise: {text:?}");
        let by_name: Answer = Mappings::read_naming(&path).into();
        assert_eq!(by_name, Answer::Record(Box::new(record.clone())));
        assert_eq!(held_answer(&dir), Answer::Record(Box::new(record)));
        let without = text.replacen(&format!("{current}\n"), "", 1);
        fs::write(&path, &without).unwrap();
        let by_name = Mappings::read_naming(&path).into();
        let read = (held_answer(&dir), by_name, Mappings::read(&path).into());
        seen.push((
            shape,
            "no format line",
            read,
            (Answer::Version, Answer::Version, Answer::Version),
        ));
        for (line, held, by_path) in &rows {
            fs::write(&path, with_format_line(&text, &current, line)).unwrap();
            let by_name = Mappings::read_naming(&path).into();
            let read = (held_answer(&dir), by_name, Mappings::read(&path).into());
            let expected = (held.clone(), held.clone(), by_path.clone());
            seen.push((shape, *line, read, expected));
        }
    }
    fs::remove_dir_all(dir).unwrap();
    let wrong: Vec<_> = (seen.iter())
        .filter(|(_, _, read, expected)| read != expected)
        .collect();
    assert_eq!(seen.len(), 48);
    assert!(wrong.is_empty(), "{wrong:#?}");
}
