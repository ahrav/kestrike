//! A fault's class decides how the verifier reports a crash, and its reason is the one place the
//! stopped file is named. The tests check each constructor's class and path reporting.

use std::io;
use std::path::Path;

use super::fault::Fault;
use super::shared::{Crash, Unread};
use crate::json::Text;
use crate::ownership::PathError;

fn shown(fault: &Fault) -> String {
    fault.to_string()
}

#[test]
fn a_system_fault_takes_the_class_of_its_error_number_and_names_the_path() {
    let path = Path::new("/evidence/it's.txt");
    let at = |code: i32| Fault::system(path, &io::Error::from_raw_os_error(code));
    assert_eq!(
        shown(&at(libc::ENOENT)),
        "FileNotFoundError: [Errno 2] No such file or directory: \"/evidence/it's.txt\""
    );
    assert_eq!(at(libc::EACCES).class(), "PermissionError");
    assert_eq!(at(libc::EISDIR).class(), "IsADirectoryError");
    assert_eq!(
        shown(&at(libc::ELOOP)),
        "OSError: [Errno 40] Too many levels of symbolic links: \"/evidence/it's.txt\""
    );
    let uncoded = Fault::system(path, &io::Error::other("the read stopped"));
    assert_eq!(
        shown(&uncoded),
        "OSError: the read stopped: \"/evidence/it's.txt\""
    );
    let carried = Fault::from(PathError::new(
        Path::new("run.txt"),
        io::Error::from_raw_os_error(libc::EACCES),
    ));
    assert_eq!(
        shown(&carried),
        "PermissionError: [Errno 13] Permission denied: 'run.txt'"
    );
}

#[test]
fn a_refused_read_is_a_value_error_and_a_failed_call_an_os_error_each_naming_the_file() {
    let path = Path::new("logs/run.txt");
    let refused = Fault::unread(path, &Unread::Refused("it is no regular file".into()));
    assert_eq!(
        shown(&refused),
        "ValueError: logs/run.txt: it is no regular file"
    );
    let failed = Fault::unread(path, &Unread::System("[Errno 5] Input/output error".into()));
    assert_eq!(
        shown(&failed),
        "OSError: logs/run.txt: [Errno 5] Input/output error"
    );
    let no_room = "8192 more bytes do not fit in memory";
    let unheld = Fault::unread(path, &Unread::NoRoom(no_room.into()));
    assert_eq!(
        shown(&unheld),
        "OSError: logs/run.txt: 8192 more bytes do not fit in memory"
    );
}

#[test]
fn a_crash_keeps_its_sentence_under_the_class_crash() {
    let sentence = Text::from("unreadable fuzz.json: it nests deeper than 256 levels");
    let fault = Fault::from(Crash::new(sentence.clone()));
    assert_eq!(fault.class(), "Crash");
    assert_eq!(fault.reason(), &sentence);
    assert_eq!(
        Fault::new("KeyError", "'exit'"),
        Fault::new("KeyError", "'exit'")
    );
    assert_ne!(
        Fault::new("KeyError", "'exit'"),
        Fault::new("TypeError", "'exit'")
    );
}

/// The mark of a refused reservation stands on a fault that [`Fault::no_room`] made and on no
/// other, whatever the fault's words: the fault of a read buffer that found no room, the
/// fault a crash of [`Crash::no_room`] converts to, and the constructor's own. A fault of the
/// same class and the same reason that [`Fault::new`] made is none, so the mark is no reading
/// of the text, and the two print alike: the mark changes no word of the crash. A conversion
/// that dropped the mark, and a predicate that read the reason's words, each fail a row.
#[test]
fn a_refused_reservation_s_fault_carries_its_mark_and_prints_as_every_fault_does() {
    let path = Path::new("logs/run.txt");
    let room = "8192 more bytes do not fit in memory";
    let sentence = Text::from("unreadable fuzz.json: 32 more bytes do not fit in memory");
    let pairs = [
        (
            Fault::unread(path, &Unread::NoRoom(room.into())),
            Fault::new("OSError", format!("logs/run.txt: {room}")),
        ),
        (
            Fault::from(Crash::no_room(sentence.clone())),
            Fault::from(Crash::new(sentence.clone())),
        ),
        (
            Fault::no_room("Crash", sentence.clone()),
            Fault::new("Crash", sentence.clone()),
        ),
    ];
    for (marked, plain) in pairs {
        assert!(marked.found_no_room(), "{marked}");
        assert!(!plain.found_no_room(), "{plain}");
        assert_eq!(shown(&marked), shown(&plain));
        assert_ne!(marked, plain);
    }
    let crashes = [Crash::no_room(sentence.clone()), Crash::new(sentence)];
    assert_eq!(crashes.map(|crash| crash.found_no_room()), [true, false]);
    let read = Fault::unread(
        path,
        &Unread::System("[Errno 12] Cannot allocate memory".into()),
    );
    assert!(!read.found_no_room(), "a system call's error is no mark");
}
