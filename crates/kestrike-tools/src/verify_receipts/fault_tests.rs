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
