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
                    file 4096 arena\n";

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
