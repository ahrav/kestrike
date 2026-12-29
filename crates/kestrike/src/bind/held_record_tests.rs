use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use super::super::OwnerLock;
use super::super::authority_tests::states;
use super::{HELD_RECORD_NAME, HeldEntry, HeldRecord};

const BOOT: &str = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0";

const TEXT: &str = "kestrike-held-memory 1\n\
                    boot 0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0\n\
                    start 0\n\
                    function 0000:00:1f.0\n\
                    serial vol0123456789abcdef0\n\
                    file 8388608 arena\n\
                    file 2097152 library 0\n\
                    start 3\n\
                    function 0000:00:1f.0\n\
                    function 0000:00:06.0\n\
                    serial AWS1 2345\n\
                    card 0000:00:06.0\n\
                    file 4096 arena\n\
                    end\n";

fn record() -> HeldRecord {
    let entry =
        |number, functions: &[&str], serial: &str, card: Option<&str>, files: &[(&str, u64)]| {
            HeldEntry {
                number,
                functions: functions
                    .iter()
                    .map(|&function| function.to_owned())
                    .collect(),
                serial: serial.to_owned(),
                card: card.map(str::to_owned),
                files: (files.iter())
                    .map(|&(name, bytes)| (name.to_owned(), bytes))
                    .collect(),
            }
        };
    let volume = "0000:00:1f.0";
    let first = [("arena", 8_388_608), ("library 0", 2_097_152)];
    HeldRecord {
        boot: BOOT.to_owned(),
        entries: vec![
            entry(0, &[volume], "vol0123456789abcdef0", None, &first),
            entry(
                3,
                &[volume, "0000:00:06.0"],
                "AWS1 2345",
                Some("0000:00:06.0"),
                &[("arena", 4096)],
            ),
        ],
    }
}

#[test]
fn a_record_of_two_starts_encodes_to_its_text_and_the_text_decodes_to_the_record() {
    assert_eq!(record().encode().as_deref(), Some(TEXT));
    assert_eq!(HeldRecord::decode(TEXT), Some(record()));
}

#[test]
fn a_record_cut_behind_any_of_its_lines_decodes_to_no_record() {
    let cuts: Vec<usize> = (TEXT.match_indices('\n'))
        .map(|(at, _)| at + 1)
        .filter(|&at| at < TEXT.len())
        .collect();
    assert_eq!(cuts.len(), 13, "premise: the text has fourteen lines");
    let decoded: Vec<&str> = (cuts.iter())
        .map(|&at| &TEXT[..at])
        .filter(|cut| HeldRecord::decode(cut).is_some())
        .collect();
    assert_eq!(
        decoded, [""; 0],
        "the cut texts that decoded to a record. A form with no closing line reads a record cut behind a \
         start's last file as a whole record of fewer files, and the start checks none of the rest"
    );
}

#[test]
fn a_text_that_departs_from_the_record_s_form_in_one_place_decodes_to_no_record() {
    let swapped = TEXT.replace(
        "serial vol0123456789abcdef0\nfile 8388608 arena\n",
        "file 8388608 arena\nserial vol0123456789abcdef0\n",
    );
    let wrong = [
        ("no last line feed", TEXT.trim_end().to_owned()),
        ("a second line feed at the end", format!("{TEXT}\n")),
        ("carriage returns", TEXT.replace('\n', "\r\n")),
        ("another head", TEXT.replace("memory 1", "memory 2")),
        (
            "an upper-case boot id",
            TEXT.replace("0f1e2d3c", "0F1E2D3C"),
        ),
        (
            "a number with a leading zero",
            TEXT.replace("start 3", "start 03"),
        ),
        ("a start's number twice", TEXT.replace("start 3", "start 0")),
        ("a file's name twice", TEXT.replace("library 0", "arena")),
        (
            "a length with a sign",
            TEXT.replace("file 4096", "file +4096"),
        ),
        ("a file ahead of the serial", swapped),
        ("a second serial", TEXT.replace("card 0000", "serial 0000")),
        (
            "a key the form does not hold",
            TEXT.replace("card ", "nic "),
        ),
        (
            "a start with no function",
            TEXT.replace("start 0\nfunction 0000:00:1f.0\n", "start 0\n"),
        ),
        (
            "a start with no file",
            TEXT.replace("file 4096 arena\n", ""),
        ),
        (
            "a file's name with a slash",
            TEXT.replace("library 0", "library/0"),
        ),
        (
            "a line ahead of the first start",
            TEXT.replace("start 0\n", ""),
        ),
        (
            "two spaces behind a key",
            TEXT.replace("serial AWS1", "serial  AWS1"),
        ),
        (
            "a function twice",
            TEXT.replace("0000:00:06.0\nserial", "0000:00:1f.0\nserial"),
        ),
    ];
    let decoded: Vec<&str> = (wrong.iter())
        .filter(|(_, text)| HeldRecord::decode(text).is_some())
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(decoded, [""; 0], "the texts that decoded to a record");
    let unformed = HeldRecord {
        boot: "no boot id".to_owned(),
        ..record()
    };
    assert_eq!(unformed.encode(), None);
}

struct Place {
    state: PathBuf,
    lock: OwnerLock,
}

impl Place {
    fn new(tag: &str) -> Self {
        let owner = fs::metadata("/proc/self").unwrap().uid();
        let state = crate::scratch::own_dir(&states(owner), tag, 0o700);
        let lock = OwnerLock::acquire(&state).unwrap();
        Self { state, lock }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.state);
    }
}

#[test]
fn a_written_record_stands_whole_at_its_name_and_reads_back_and_a_removal_leaves_none() {
    let place = Place::new("held-record");
    let at = place.state.join(HELD_RECORD_NAME);
    assert_eq!(place.lock.held_record().unwrap(), None);
    place.lock.write_held_record(&record()).unwrap();
    assert_eq!(fs::read_to_string(&at).unwrap(), TEXT);
    let mode = fs::metadata(&at).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o600);
    assert_eq!(place.lock.held_record().unwrap(), Some(record()));
    let one = HeldRecord {
        entries: record().entries[..1].to_vec(),
        ..record()
    };
    place.lock.write_held_record(&one).unwrap();
    assert_eq!(place.lock.held_record().unwrap(), Some(one));
    place.lock.remove_held_record().unwrap();
    assert_eq!(place.lock.held_record().unwrap(), None);
    assert!(!at.exists());
}

#[test]
fn a_record_of_the_reader_s_most_bytes_is_written_and_one_byte_more_is_refused_with_the_record_as_it_stood()
 {
    let place = Place::new("held-record-bound");
    let at = place.state.join(HELD_RECORD_NAME);
    let sized = |bytes: usize| {
        let mut record = HeldRecord {
            entries: record().entries[..1].to_vec(),
            ..record()
        };
        let files = &mut record.entries[0].files;
        files.clear();
        let named = |file: usize, pad: &str| (format!("library-{file:04}-{pad}"), 2_097_152);
        files.extend((0..600).map(|file| named(file, &"x".repeat(80))));
        let short = record.encode().unwrap().len();
        let files = &mut record.entries[0].files;
        files.pop();
        files.push(named(599, &"y".repeat(bytes - short + 80)));
        assert_eq!(
            record.encode().unwrap().len(),
            bytes,
            "premise: the text's length"
        );
        record
    };
    let (most, more) = (sized(65_536), sized(65_537));
    place.lock.write_held_record(&most).unwrap();
    assert_eq!(place.lock.held_record().unwrap(), Some(most.clone()));
    let refused = place.lock.write_held_record(&more);
    let mut names: Vec<String> = fs::read_dir(&place.state)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(HELD_RECORD_NAME))
        .collect();
    names.sort();
    assert_eq!(
        (
            refused.map_err(|error| error.to_string()),
            fs::read(&at).unwrap().len(),
            place.lock.held_record().map_err(|error| error.kind()),
            names
        ),
        (
            Err(
                "the held-memory record is 65537 bytes long, and its reader takes 65536".to_owned()
            ),
            65_536,
            Ok(Some(most)),
            vec![HELD_RECORD_NAME.to_owned()]
        ),
        "(the write of one byte more; the record's length; the record read; the entries at the record's \
         name and beside it). A writer with no bound installs a record that every later start refuses \
         as one that does not read"
    );
}

#[test]
fn an_entry_at_the_record_s_name_that_holds_another_text_reads_as_invalid_data() {
    let place = Place::new("held-record-unread");
    let at = place.state.join(HELD_RECORD_NAME);
    for text in ["", "kestrike-held-memory 1\n", &TEXT[..TEXT.len() - 1]] {
        fs::write(&at, text).unwrap();
        let read = place.lock.held_record().map_err(|error| error.kind());
        assert_eq!(read, Err(std::io::ErrorKind::InvalidData), "{text:?}");
    }
    fs::remove_file(&at).unwrap();
    fs::create_dir(&at).unwrap();
    assert!(place.lock.held_record().is_err(), "a directory at the name");
}

#[test]
fn a_write_removes_the_whole_record_a_killed_write_staged_and_keeps_every_other_entry_at_that_name()
{
    let place = Place::new("held-record-staged");
    let (at, staged) = (
        place.state.join(HELD_RECORD_NAME),
        place.state.join(format!("{HELD_RECORD_NAME}.tmp")),
    );
    let one = HeldRecord {
        entries: record().entries[..1].to_vec(),
        ..record()
    };
    let one_text = one.encode().unwrap();
    place.lock.write_held_record(&record()).unwrap();
    fs::write(&staged, TEXT).unwrap();
    let written = place.lock.write_held_record(&one);
    assert_eq!(
        (
            written.as_ref().map_err(std::io::Error::kind),
            fs::read_to_string(&at).ok(),
            staged.exists()
        ),
        (Ok(&()), Some(one_text.clone()), false),
        "(the write beside a whole record at the staging name; the record; whether the staged entry \
         stands): {written:?}. A writer that sweeps nothing refuses every later record of the state \
         directory behind one killed write"
    );
    let cut = &TEXT[..TEXT.len() - 1];
    fs::write(&staged, cut).unwrap();
    let written = place.lock.write_held_record(&record());
    assert_eq!(
        (
            written.as_ref().map_err(std::io::Error::kind),
            fs::read_to_string(&at).ok(),
            fs::read_to_string(&staged).ok().as_deref()
        ),
        (
            Err(std::io::ErrorKind::AlreadyExists),
            Some(one_text),
            Some(cut)
        ),
        "(the write beside a text at the staging name that is no whole record; the record; the entry): \
         {written:?}"
    );
}
