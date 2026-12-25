//! The files a role's run leaves beside its receipt, to which [`defect`] holds the receipt ahead of a
//! credit: the two transcripts of each recorded case, and the case's exit event in the observer's
//! log of the receipt's episode.
//!
//! The lane makes a role's run directory under its artifacts directory, directly under it where the
//! run's id holds no path separator, and writes the receipt and each case's transcripts there. A
//! sweep hands every role one artifacts directory and, where none is named, the observer directory
//! `observer` under it. The log of a receipt's episode is then `observer/<episode>.jsonl` in the
//! directory that holds the receipt's own directory. Every read starts from the receipt's file: the
//! judge resolves each receipt's path once, behind every link, ahead of the read of its bytes, and
//! the receipt's own directory is the directory that holds that file. The section's `artifacts` is
//! relative to the role's working directory, which a judge started elsewhere does not share, and is
//! not read.
//!
//! The reads hold a receipt to what stands at those places and to nothing more. A receipt of a
//! role that ran with no observer directory, or with one named elsewhere, or whose run directory
//! stands deeper than directly under the artifacts directory, as a run id that holds a separator
//! puts it, has no exit event at that place; a receipt whose file stands in a directory that lacks
//! a transcript's name has no transcript beside it: each has a defect. A link to a receipt is held
//! to the files beside the receipt it names, not to those beside the link. The reads do not show
//! that the transcripts they find came from the receipt's run, so a receipt copied beside another
//! run's files is held to those, and they hold the log to the receipt's own record of its exit
//! event: the caller trusts both directories.
//!
//! Every exit event of a case under the receipt's episode, profile and role must carry the case's
//! `exit`: a role started twice under one episode, which a sweep refuses and the lane's `run` does
//! not, leaves both runs' events in the log, and each run's receipt has a defect where the other
//! run ended the case with another status, while a second event of the same status keeps the
//! credit. The log must also hold the event the receipt's case records under `end`, so an exit
//! event of another run of the role does not stand for the receipt's own: a receipt whose `end` is
//! null, as a role with no observer directory writes it, has a defect beside any log.
//!
//! A transcript is opened and not read, so a case's summary and witnesses are not counted again
//! from it. Each recorded case claims its pair of transcripts once for a whole judgment, by the
//! identity of the receipt's directory and the case's stem, and a second case or receipt that
//! names the same pair has a defect: two receipts laid in one directory whose cases share a stem
//! are not both credited by one pair. A pair copied beside a receipt that stands alone in its
//! directory is still credited. Each open follows links. The log is read with no lock, behind the
//! run: a judge started while a role still appends can read a part of a line, which is a log that
//! cannot be read.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use crate::hardware_lane::record::keyed;
use crate::hardware_lane::{artifact_name, is_episode_name, shape};
use crate::json::{self, Object, Value};
use crate::paths::single;
use crate::python::{equal, repr, str_of};
use crate::text::{Text, newlines, strip_str, text};

/// The words a reason names each transcript by, beside the extension the lane writes it under
/// behind the case's stem.
const TRANSCRIPTS: [(&str, &str); 2] =
    [("standard output", "stdout"), ("standard error", "stderr")];

/// The observer directory's name under a sweep's artifacts directory where the sweep is given none.
const OBSERVER: &str = "observer";

/// The pairs of transcripts the cases of one judgment have claimed, each by the identity of the
/// receipt's directory, its device and inode, and the case's stem. The identity is the directory's
/// own, so another spelling of its path and a link to it name the same claim; a transcript's own
/// inode is no part of it.
pub(super) type Claims = BTreeSet<((u64, u64), String)>;

/// The exit events of one role in the observer's log of its episode, each the object its line
/// holds, and the log's path as a reason writes it.
struct Exits {
    log: String,
    events: Vec<Value>,
}

/// `defect` returns the first reason the files beside `receipt` leave a role uncredited, and none
/// where each recorded case of `section`, the receipt's `hardware` section, has its files. `receipt`
/// is the path of the receipt's file as the judge resolved it ahead of the read of its bytes: behind
/// every link, or absolute where the path resolves to no file. The receipt's own directory is that
/// path's parent.
///
/// The log is read once for a receipt, ahead of its cases. The recorded cases are then judged in the
/// receipt's order, and the list below orders the defects of one case:
///
/// 1. The standard output transcript `<stem>.stdout` and the standard error transcript
///    `<stem>.stderr` in the receipt's own directory, with the stem [`artifact_name`] gives the
///    case's `id`. Each must open, through any links, as a regular file; neither is read.
/// 2. The claim of that pair in `claims`, which the caller keeps for one whole judgment: the
///    identity of the receipt's directory with the stem. A case that names a pair another case of
///    the judgment has claimed, of this receipt or of one read ahead of it, has a defect. Two
///    stems in one directory are two claims, and so is one stem in two directories.
/// 3. The log `../observer/<episode>.jsonl` from that directory, for an `episode` that is one file
///    name by [`is_episode_name`]. It must open as a regular file of UTF-8 text whose nonblank lines
///    are each one JSON document that repeats no member of an object, with `\r\n` and `\r` read as
///    `\n`. A line of another role's event that repeats a member leaves this receipt with the defect
///    too.
/// 4. The log's events of kind `exit` that carry the section's `episode`, `profile` and `role` and
///    the case's `id`. One must stand, and the `status` of each must equal the case's `exit`, an
///    absent member read as null.
/// 5. The case's `end`: the exit event the lane's observer appended for the case, which the role
///    wrote whole into the receipt, and null where the role ran with no observer directory. It must
///    be an object, and one of those events of the log must equal it in every member. The log then
///    holds the exit event of the receipt's own run, where an event of another run of the role
///    under the same episode, of the same status, does not stand for it.
///
/// Values compare by Python's `==`, as the pass over a receipt's own values compares them. The
/// caller has judged the receipt with [`judge_profile`](crate::hardware_lane::judge_profile), which
/// leaves no reason only where the section stands and its recorded `id`s are the declared ones in
/// their order. `defect` rests on none of that: an absent section, `cases` other than an array that
/// holds a case, and a case whose `id` is no text or whose stem is no single file name are defects
/// too.
pub(super) fn defect(
    receipt: &Path,
    section: Option<&Object>,
    claims: &mut Claims,
) -> Option<Text> {
    let run = receipt.parent().unwrap_or(Path::new(""));
    let found = match keyed(section, "cases") {
        Value::Array(cases) if !cases.is_empty() => {
            let exits = exits(run, section);
            let directory = identity(run);
            let mut cases = cases.iter();
            cases.find_map(|case| case_defect(run, case, &exits, &directory, claims))
        }
        _ => Some(Text::from("the receipt records no case")),
    };
    let role = str_of(keyed(section, "role"));
    found.map(|defect| text!("role ", role, " uncredited by its run's files: ", defect))
}

/// The identity of the directory `run`: its device and inode behind every link. An empty path is
/// the working directory.
///
/// # Errors
///
/// `identity` returns the text of the status read's error.
fn identity(run: &Path) -> Result<(u64, u64), String> {
    let run = match run.as_os_str().is_empty() {
        true => Path::new("."),
        false => run,
    };
    let held = fs::metadata(run).map_err(|error| error.to_string())?;
    Ok((held.dev(), held.ino()))
}

/// The first defect of the recorded case `case` among the files of the run directory `run`, of the
/// identity `directory`, the claims `claims` of the judgment's earlier cases and the role's exit
/// events `exits`, as [`defect`] orders them. A case whose two transcripts open claims them.
fn case_defect(
    run: &Path,
    case: &Value,
    exits: &Result<Exits, Text>,
    directory: &Result<(u64, u64), String>,
    claims: &mut Claims,
) -> Option<Text> {
    let entry = shape::object(case).ok();
    let id = keyed(entry, "id");
    let named = shape::string(id).ok();
    let named = named.map(|name| (name, artifact_name(name).to_string()));
    let Some((name, stem)) = named.filter(|(_, stem)| single(OsStr::new(stem))) else {
        let id = repr(id);
        return Some(text!("a recorded case names no transcript by its id ", id));
    };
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
    let own = match directory {
        Ok(directory) => (*directory, stem),
        Err(cause) => {
            let at = shown(run);
            return Some(text!(
                name,
                " has no transcripts of its own: the directory ",
                at,
                " cannot be read: ",
                cause
            ));
        }
    };
    if claims.contains(&own) {
        let (stem, at) = (Text::from(own.1.as_str()).repr(), shown(run));
        return Some(text!(
            name,
            " has no transcripts of its own: a case judged ahead of it claims the stem ",
            stem,
            " in ",
            at
        ));
    }
    claims.insert(own);
    let exits = match exits {
        Ok(exits) => exits,
        Err(cause) => return Some(text!(name, " has no exit event: ", cause)),
    };
    let log = &exits.log;
    let own = exits.events.iter();
    let own: Vec<&Value> = own
        .filter(|event| equal(member(event, "case"), id))
        .collect();
    if own.is_empty() {
        return Some(text!(
            name,
            " has no exit event in the observer's log ",
            log
        ));
    }
    let exit = keyed(entry, "exit");
    let mut statuses = own.iter().map(|event| member(event, "status"));
    if let Some(other) = statuses.find(|status| !equal(status, exit)) {
        let (exit, other) = (repr(exit), repr(other));
        return Some(text!(
            name,
            " exited ",
            exit,
            " by its receipt and ",
            other,
            " by its exit event"
        ));
    }
    let end = keyed(entry, "end");
    if shape::object(end).is_err() {
        let end = repr(end);
        return Some(text!(
            name,
            " records no exit event of its run: its end is ",
            end
        ));
    }
    if !own.iter().any(|event| equal(event, end)) {
        return Some(text!(
            name,
            " records an exit event that is not in the observer's log ",
            log
        ));
    }
    None
}

/// The member `key` of the event `event`, null where the event holds none.
fn member<'a>(event: &'a Value, key: &str) -> &'a Value {
    keyed(shape::object(event).ok(), key)
}

/// `exits` reads the observer's log of the episode `section` names, from the run directory `run`, and
/// keeps its events of kind `exit` for the section's `episode`, `profile` and `role`. A line that is
/// a JSON document other than an object is no event.
///
/// # Errors
///
/// `exits` returns the sentence of an `episode` that names no log, and of a log that does not open
/// as a regular file, cannot be read, is not UTF-8 or holds a nonblank line that is no JSON document
/// or that repeats a member of an object, whatever its kind.
fn exits(run: &Path, section: Option<&Object>) -> Result<Exits, Text> {
    let named = |key: &str| keyed(section, key);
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
    let unread = |cause: String| text!("the observer's log ", log, " cannot be read: ", cause);
    let mut bytes = Vec::new();
    let mut file = regular(&path).map_err(unread)?;
    let read = file.read_to_end(&mut bytes);
    read.map_err(|error| unread(error.to_string()))?;
    let lines = String::from_utf8(bytes).map_err(|error| unread(error.to_string()))?;
    let kind = Value::String(Text::from("exit"));
    let wanted = [
        ("kind", &kind),
        ("episode", episode),
        ("profile", named("profile")),
        ("role", named("role")),
    ];
    let mut events = Vec::new();
    let lines = newlines(lines);
    for line in lines.split('\n').filter(|line| !strip_str(line).is_empty()) {
        let event = json::parse_unique(line).map_err(|error| unread(error.to_string()))?;
        let Ok(members) = shape::object(&event) else {
            continue;
        };
        let ours = |(key, value): &(&str, &Value)| equal(keyed(Some(members), key), value);
        if wanted.iter().all(ours) {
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
fn regular(path: &Path) -> Result<File, String> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    match opened.and_then(|file| Ok((file.metadata()?.is_file(), file))) {
        Ok((true, file)) => Ok(file),
        Ok((false, _)) => Err("the entry is no regular file".to_owned()),
        Err(error) => Err(error.to_string()),
    }
}

/// The path as a reason writes it, between apostrophes by [`Text::repr`].
fn shown(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
}
