//! The files a role's run leaves beside its receipt, to which [`defect`] holds the receipt ahead of a
//! credit: the two transcripts of each recorded case, and the case's exit event in the observer's
//! log of the receipt's episode.
//!
//! The lane makes a role's run directory directly under its artifacts directory and writes the
//! receipt and each case's transcripts there. A sweep hands every role one artifacts directory and,
//! where none is named, the observer directory `observer` under it. The log of a receipt's episode
//! is therefore `observer/<episode>.jsonl` in the directory that holds the receipt's own directory.
//! Every read starts from the receipt's path. The section's `artifacts` is relative to the role's
//! working directory, which a judge started elsewhere does not share, and is not read.
//!
//! A receipt of a role that ran with no observer directory, or with one named elsewhere, has no
//! exit event at that place, and a receipt that stands away from its run directory has no
//! transcript beside it: each has a defect. A transcript is opened and not read, so a case's
//! summary and witnesses are not counted again from it.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::hardware_lane::record::keyed;
use crate::hardware_lane::{artifact_name, is_episode_name};
use crate::json::{self, Object, Value};
use crate::paths::parent_os;
use crate::python::{equal, repr, str_of};
use crate::text::{Text, text};

/// The words a reason names each transcript by, beside the extension the lane writes it under
/// behind the case's stem.
const TRANSCRIPTS: [(&str, &str); 2] =
    [("standard output", "stdout"), ("standard error", "stderr")];

/// The observer directory's name under a sweep's artifacts directory where the sweep is given none.
const OBSERVER: &str = "observer";

/// The exit events of one role in the observer's log of its episode, and the log's path as a reason
/// writes it.
struct Exits {
    log: String,
    events: Vec<Object>,
}

/// `defect` returns the first reason the files beside `receipt` leave a role uncredited, and none
/// where each recorded case of `section`, the receipt's `hardware` section, has its files. `receipt`
/// is the path the receipt was read by, and its own directory is that path's parent as a pure POSIX
/// path, `.` for a bare file name.
///
/// The recorded cases are read in the receipt's order, and for each one, in this order:
///
/// 1. The standard output transcript `<stem>.stdout` and the standard error transcript
///    `<stem>.stderr` in the receipt's own directory, with the stem [`artifact_name`] gives the
///    case's `id`. Each must open, through any links, as a regular file; neither is read.
/// 2. The log `../observer/<episode>.jsonl` from that directory, for an `episode` that is one file
///    name by [`is_episode_name`]. It must open as a regular file of UTF-8 text whose nonblank lines
///    are each one JSON document.
/// 3. The log's events of kind `exit` that carry the section's `episode`, `profile` and `role` and
///    the case's `id`. One must stand, and the `status` of each must equal the case's `exit`, an
///    absent member read as null.
///
/// Values compare by Python's `==`, as the pass over a receipt's own values compares them. The
/// caller has judged the receipt with [`judge_profile`](crate::hardware_lane::judge_profile), which
/// leaves no reason only where the recorded `id`s are the declared ones in their order. `defect`
/// takes no case on that judgment's word: `cases` other than an array and a case with no text `id`
/// are defects too.
pub(super) fn defect(receipt: &Path, section: &Object) -> Option<Text> {
    let run = PathBuf::from(OsString::from_vec(parent_os(
        receipt.as_os_str().as_bytes(),
    )));
    let role = str_of(keyed(Some(section), "role"));
    let uncredited =
        |defect: Text| text!("role ", role, " uncredited by its run's files: ", defect);
    let Value::Array(cases) = keyed(Some(section), "cases") else {
        return Some(uncredited(Text::from(
            "the receipt records no list of cases",
        )));
    };
    let exits = exits(&run, section);
    let found = cases
        .iter()
        .find_map(|case| case_defect(&run, case, &exits));
    found.map(uncredited)
}

/// The first defect of the recorded case `case` among the files of the run directory `run` and the
/// role's exit events `exits`, as [`defect`] orders them.
fn case_defect(run: &Path, case: &Value, exits: &Result<Exits, Text>) -> Option<Text> {
    let entry = match case {
        Value::Object(entry) => Some(entry),
        _ => None,
    };
    let id = keyed(entry, "id");
    let Value::String(name) = id else {
        return Some(text!(
            "a recorded case names no transcript by its id ",
            repr(id)
        ));
    };
    let stem = artifact_name(name);
    for (stream, extension) in TRANSCRIPTS {
        let path = run.join(format!("{stem}.{extension}"));
        if let Err(cause) = regular(&path) {
            let at = shown(&path);
            return Some(text!(
                name,
                " has no ",
                stream,
                " transcript at ",
                at,
                ": ",
                cause
            ));
        }
    }
    let exits = match exits {
        Ok(exits) => exits,
        Err(cause) => return Some(text!(name, " has no exit event: ", cause)),
    };
    let exit = keyed(entry, "exit");
    let mut statuses = exits
        .events
        .iter()
        .filter(|event| equal(keyed(Some(event), "case"), id))
        .map(|event| keyed(Some(event), "status"))
        .peekable();
    if statuses.peek().is_none() {
        let log = &exits.log;
        return Some(text!(
            name,
            " has no exit event in the observer's log ",
            log
        ));
    }
    let other = statuses.find(|status| !equal(status, exit))?;
    let (exit, status) = (repr(exit), repr(other));
    Some(text!(
        name,
        " exited ",
        exit,
        " by its receipt and ",
        status,
        " by its exit event"
    ))
}

/// `exits` reads the observer's log of the episode `section` names, from the run directory `run`, and
/// keeps its events of kind `exit` for the section's `episode`, `profile` and `role`. A line that is
/// a JSON document other than an object is no event.
///
/// # Errors
///
/// `exits` returns the sentence of an `episode` that names no log, and of a log that does not open
/// as a regular file, cannot be read, is not UTF-8 or holds a nonblank line that is no JSON document.
fn exits(run: &Path, section: &Object) -> Result<Exits, Text> {
    let named = |key: &str| keyed(Some(section), key);
    let episode = named("episode");
    let name = match episode {
        Value::String(name) if is_episode_name(name) => name,
        _ => {
            let episode = repr(episode);
            return Err(text!(
                "the receipt's episode ",
                episode,
                " names no observer log"
            ));
        }
    };
    let path = run.join("..").join(OBSERVER).join(format!("{name}.jsonl"));
    let log = shown(&path);
    let unread = |cause: Text| text!("the observer's log ", log, " cannot be read: ", cause);
    let mut bytes = Vec::new();
    let read = regular(&path).and_then(|mut file| match file.read_to_end(&mut bytes) {
        Ok(_) => Ok(()),
        Err(error) => Err(Text::from(error.to_string())),
    });
    read.map_err(unread)?;
    let lines =
        std::str::from_utf8(&bytes).map_err(|error| unread(Text::from(error.to_string())))?;
    let kind = Value::String(Text::from("exit"));
    let wanted = [
        ("kind", &kind),
        ("episode", episode),
        ("profile", named("profile")),
        ("role", named("role")),
    ];
    let mut events = Vec::new();
    for line in lines.split('\n').filter(|line| !line.trim().is_empty()) {
        let event = json::parse(line).map_err(|error| unread(Text::from(error.to_string())))?;
        let Value::Object(event) = event else {
            continue;
        };
        if wanted
            .iter()
            .all(|(key, value)| equal(keyed(Some(&event), key), value))
        {
            events.push(event);
        }
    }
    Ok(Exits { log, events })
}

/// `regular` opens `path` for reading, through any links and without waiting on a FIFO's writer, and
/// returns the file where it is a regular file.
///
/// # Errors
///
/// `regular` returns the text of the open's or the status read's error, and a sentence for an entry
/// that is no regular file.
fn regular(path: &Path) -> Result<File, Text> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    match opened.and_then(|file| Ok((file.metadata()?.is_file(), file))) {
        Ok((true, file)) => Ok(file),
        Ok((false, _)) => Err(Text::from("the entry is no regular file")),
        Err(error) => Err(Text::from(error.to_string())),
    }
}

/// The path as a reason writes it, between apostrophes by [`Text::repr`].
fn shown(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
}
