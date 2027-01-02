//! The page exchange of a lab owner's state directory: the files by which the lab word `page` hands one
//! request for a reading of the volume's statistics page to the owner that serves on the same host, and by
//! which that owner hands its answer back. The module holds both sides and opens no device: the reading
//! itself is the ask's (`storage::device::page_reading`), which the owner's serving turns run.
//!
//! The directory is [`DIRECTORY_NAME`] in the state directory, of mode `0o700` and of the state directory's
//! user. A request is the file `request-ID` and its answer the file `answer-ID`. `ID` is the request's
//! deadline and the asking process's ID, joined by a hyphen, so two words that ask at once place two names.
//! A request holds five lines, `form 1`, `id ID`, `run NAME`, `at open` or `at close`, and `deadline_us N`:
//! `NAME` is 1 to 64 lower-case letters, digits and hyphens, and `N` a reading of the boot clock in
//! microseconds. An answer holds the lines of the reading and nothing else.
//!
//! Invariants this module keeps:
//!
//! - WHOLE-FILES: each file is written by the private record writer, which writes it under the lock of its
//!   staging file and installs it whole by a rename at mode `0o600`, and is read under a bound,
//!   [`REQUEST_BYTES`] or [`ANSWER_BYTES`], from a regular
//!   file of that mode and of the directory's user. A reader therefore reads a whole file or none.
//!   The writer looks at the installed name once behind its rename, and the other side may have taken the
//!   file by then, so a write counts as placed once its rename ran ([`placed`]).
//! - ONE-TAKER: the owner's side takes a request by reading and then unlinking it, and hands it on only
//!   where its unlink removed the entry. A word unlinks its own request at its end, so an unlink that finds
//!   nothing says the word took the request back, and the request is dropped.
//! - NOTHING-OLDER: the owner's side removes every request and answer that stands at its start. Each is
//!   older than the incarnation that starts, whose driver numbers its readings anew, and a deadline of
//!   an earlier boot names a time of a clock that began again.
//! - HELD-START: the owner's side makes, holds and empties the exchange's directory through the held state
//!   directory it is handed, the one its caller holds the owner lock of, and looks no path up. A state
//!   directory that was renamed behind its lock is still the one the start works in, and a directory that
//!   took its path keeps every entry. The word's side holds no lock and opens the state directory by its
//!   path, so it reaches whichever exchange that path names at its open, with whatever owner's side serves
//!   that one. The lock covers the state directory and not the directory under the exchange's name: that
//!   each state directory has a directory of its own there, one that no other state directory shows under
//!   that name, as a mount over the name would, is a premise that no code checks. Two state directories
//!   that show one directory there share its requests, and the start of each removes what stands in it.
//! - MADE-AT-0700: the owner's start sets the mode `0o700`, whole, on a directory that it has just made,
//!   through a descriptor of that directory: a directory made under a state directory that carries the
//!   set-group-ID bit inherits the bit, and a creation's mode passes through the process's umask. The
//!   start sets no mode on a directory that stood, which is held to the rule as it stands and refused
//!   under any other mode. The descriptor is opened by the name right behind the creation, with no link
//!   followed; a directory that the same user puts under the name between the two is not told from the
//!   one the start made.
//! - NO-ANSWER-TO-THE-UNREAD: a request that is cut, of another form, under another name than its `id`
//!   or otherwise not the text [`Request`] writes is removed and handed to nobody.
//! - OWN-REQUEST-GONE: the word's side withdraws its own request at its end, by an unlink. Where no answer
//!   came it says what that unlink saw ([`Withdrawn`]) and nothing of what an owner did beyond it: a
//!   request that was gone, which an owner's side read, refused or removed at its start; one that still
//!   stood and is withdrawn; or the unlink's own error, behind which the request may stand. It tells the
//!   wait that ran to its end from the one that a clock with no reading ended ([`Unanswered`]).
//!
//! What the module leaves open: an answer that the owner's side writes behind the word's last look stands
//! until the owner's next start removes it, and so does one whose removal by the word failed. A request's
//! `ID` is its deadline's microsecond and the word's process ID, so words of two process-ID namespaces over
//! one directory can bear one `ID`. A user who can write the directory can place a request of any
//! deadline and remove any file; the directory is held to the state directory's user and to no group.

use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

use super::super::held_directory::HeldDirectory;
use super::super::mappings::{DISPLACED_SUFFIX, Mappings, STAGING_SUFFIX};
use super::super::record_step::RecordStep;

/// The name of the exchange's directory in the state directory.
pub const DIRECTORY_NAME: &str = "page-requests";
/// What a request's file name opens with, ahead of its `ID`.
const REQUEST: &str = "request-";
/// What an answer's file name opens with, ahead of its request's `ID`.
const ANSWER: &str = "answer-";
/// The most bytes a request holds: its five lines at their longest are 153.
const REQUEST_BYTES: u64 = 256;
/// The most bytes an answer holds. A page of 64 bins of the longest figures is three lines of fewer than
/// 4,096 bytes each.
const ANSWER_BYTES: u64 = 16 << 10;
/// How far ahead of the boot clock a word sets its request's deadline, in microseconds. The ask refuses a
/// deadline further ahead than this.
pub const AHEAD_US: u64 = 5_000_000;
/// How long behind a request's deadline its word still looks for the answer, in microseconds. The ask ends
/// with no answer at a clock reading further behind the deadline than this.
pub const BEHIND_US: u64 = 2_000_000;
/// How often the owner's side looks for a request.
pub const OWNER_LOOK: Duration = Duration::from_millis(50);
/// How often the word's side looks for its answer.
const WORD_LOOK: Duration = Duration::from_millis(10);

/// The edge of a run's span that a reading stands at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Open,
    Close,
}

impl Edge {
    /// The edge's word in a request and in the lines of a reading.
    pub fn word(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
        }
    }

    /// The edge `word` names, `open` or `close`.
    pub fn of(word: &str) -> Option<Self> {
        [Self::Open, Self::Close]
            .into_iter()
            .find(|edge| edge.word() == word)
    }
}

/// One request for a reading: its `ID`, the run it belongs to, the edge of the run's span it stands at,
/// and the reading of the boot clock, in microseconds, by which an owner must take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub run: String,
    pub edge: Edge,
    pub deadline_us: u64,
}

impl Request {
    /// The request of the process `pid` for `run` at `edge` under `deadline_us`, or `None` where `run` is
    /// no name of 1 to 64 lower-case letters, digits and hyphens.
    pub fn new(run: &str, edge: Edge, deadline_us: u64, pid: u32) -> Option<Self> {
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
        ((1..=64).contains(&run.len()) && run.bytes().all(plain)).then(|| Self {
            id: format!("{deadline_us}-{pid}"),
            run: run.to_owned(),
            edge,
            deadline_us,
        })
    }

    /// The five lines of the request's file.
    fn text(&self) -> String {
        let Self {
            id,
            run,
            edge,
            deadline_us,
        } = self;
        format!(
            "form 1\nid {id}\nrun {run}\nat {}\ndeadline_us {deadline_us}\n",
            edge.word()
        )
    }

    /// The request that `text`, the bytes of the file `request-ID`, states, or `None` where the text is
    /// not, byte for byte, what a request of that `id` writes (NO-ANSWER-TO-THE-UNREAD).
    fn read(id: &str, text: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(text).ok()?;
        let mut stated = text.lines().skip(2);
        let run = stated.next()?.strip_prefix("run ")?;
        let edge = Edge::of(stated.next()?.strip_prefix("at ")?)?;
        let (deadline_us, pid) = id.split_once('-')?;
        let read = Self::new(run, edge, deadline_us.parse().ok()?, pid.parse().ok()?)?;
        (read.id == id && read.text() == text).then_some(read)
    }
}

/// Whether `meta` is a file of mode `0o600` that `user` owns (WHOLE-FILES).
fn private(meta: &std::fs::Metadata, user: u32) -> bool {
    meta.mode() & 0o7777 == 0o600 && meta.uid() == user
}

/// Writes `bytes` as the file `name` of `directory` through the private record writer (WHOLE-FILES).
///
/// # Errors
///
/// The writer's error where its rename did not run or left another file under the name. Behind a rename
/// that ran the file counts as placed, whatever the writer's look at the name or its sync answered: the
/// other side may have read and unlinked the file by then.
fn placed(directory: &HeldDirectory, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut reached = RecordStep::Create;
    let written = Mappings::write_private_reached(directory, OsStr::new(name), bytes, &mut reached);
    match written {
        Err(error) if !matches!(reached, RecordStep::DirectorySync) => Err(error),
        _ => Ok(()),
    }
}

/// Whether `name` is a request's or an answer's name in the exchange's directory, by what it opens with: the
/// entries an owner's side removes at its start, staging entries of either among them (NOTHING-OLDER).
pub(crate) fn exchanged(name: &[u8]) -> bool {
    name.starts_with(REQUEST.as_bytes()) || name.starts_with(ANSWER.as_bytes())
}

/// One side's hold on the exchange's directory, with the user its files are held to.
#[derive(Debug)]
pub struct Exchange {
    directory: HeldDirectory,
    user: u32,
}

impl Exchange {
    /// The exchange's directory in the held state directory `state`.
    ///
    /// # Errors
    ///
    /// The lookup's error, `NotFound` where no entry stands under the name, and `PermissionDenied` for a
    /// directory of another mode than `0o700` or of another user than the state directory's.
    fn held(state: &HeldDirectory) -> io::Result<Self> {
        let user = state.metadata()?.uid();
        Self::held_of(state, user)
    }

    /// The exchange's directory in the held state directory `state`, held to `user`, the user that
    /// [`held`](Self::held) reads of the state directory.
    ///
    /// # Errors
    ///
    /// As [`held`](Self::held), with `user` in the place of the state directory's user.
    fn held_of(state: &HeldDirectory, user: u32) -> io::Result<Self> {
        let directory = state.subdirectory(OsStr::new(DIRECTORY_NAME))?;
        let own = directory.metadata()?;
        if own.mode() & 0o7777 != 0o700 || own.uid() != user {
            let refused = format!(
                "the directory {DIRECTORY_NAME} is not of mode 0700 and of its state directory's user"
            );
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, refused));
        }
        Ok(Self { directory, user })
    }

    /// The owner's side at its start, over the held state directory `state`, the one its caller holds the
    /// owner lock of: it makes the directory where none stands, sets the mode of the directory it made
    /// (MADE-AT-0700), and removes every request and answer in it,
    /// staging entries of either among them (NOTHING-OLDER). It looks no path up, so it works in the
    /// directory `state` holds, whatever stands under that directory's path by then (HELD-START).
    ///
    /// # Errors
    ///
    /// The error of the directory's creation, of the open or the mode of the directory it made, of its
    /// hold ([`held`](Self::held)), of its listing or of a
    /// removal that failed otherwise than by finding nothing.
    pub fn begin(state: &HeldDirectory) -> io::Result<Self> {
        let name = OsStr::new(DIRECTORY_NAME);
        match state.make_directory(name, 0o700) {
            Ok(()) => {
                let made = state.subdirectory(name)?.readable()?;
                made.set_permissions(Permissions::from_mode(0o700))?;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        let begun = Self::held(state)?;
        for name in begun.directory.names_where(exchanged)? {
            match begun.directory.unlink(&name) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(begun)
    }

    /// One look of the owner's side: the request of the earliest deadline, taken by reading and then
    /// unlinking it (ONE-TAKER), or `None` where none stands. A request the look cannot read as one is
    /// removed and the look goes on to the next (NO-ANSWER-TO-THE-UNREAD). A listing that fails reads as
    /// no request.
    pub fn take(&self) -> Option<Request> {
        let installed = |name: &[u8]| {
            let suffixed = |suffix: &str| name.ends_with(suffix.as_bytes());
            name.starts_with(REQUEST.as_bytes())
                && !suffixed(STAGING_SUFFIX)
                && !suffixed(DISPLACED_SUFFIX)
        };
        let deadline = |name: &OsString| {
            let id = name.as_bytes()[REQUEST.len()..].split(|byte| *byte == b'-');
            let digits = id
                .take(1)
                .find_map(|digits| std::str::from_utf8(digits).ok());
            digits.and_then(|digits| digits.parse::<u64>().ok())
        };
        let mut waiting = self.directory.names_where(installed).ok()?;
        // A name that states no deadline sorts first and is removed as it is read.
        waiting.sort_by_key(deadline);
        waiting.into_iter().find_map(|name| {
            let accept = |meta: &std::fs::Metadata| private(meta, self.user);
            let text = Mappings::read_bytes_in(&self.directory, &name, REQUEST_BYTES, accept);
            self.directory.unlink(&name).ok()?;
            let id = name.to_str()?.strip_prefix(REQUEST)?;
            Request::read(id, &text.ok()?)
        })
    }

    /// Writes `lines` as the answer to the request `id`.
    ///
    /// # Errors
    ///
    /// As [`placed`].
    pub fn answer(&self, id: &str, lines: &str) -> io::Result<()> {
        placed(&self.directory, &format!("{ANSWER}{id}"), lines.as_bytes())
    }
}

/// What a word saw of its own request when it withdrew it at its end (OWN-REQUEST-GONE).
#[derive(Debug)]
pub enum Withdrawn {
    /// The request was gone from the directory: an owner's side read it, refused it or removed it at its
    /// start, since no other party unlinks a request.
    Gone,
    /// The request still stood, and the word's unlink removed it.
    Stood,
    /// The unlink failed otherwise than by finding nothing, so the request may still stand.
    Failed(io::Error),
}

/// Why a word holds no answer.
#[derive(Debug)]
pub enum Unanswered {
    /// No exchange directory stands in the state directory: no owner has served it.
    Absent,
    /// The state directory or the exchange's directory was refused, the boot clock gave no reading for the
    /// deadline, or the request was not placed.
    Refused(io::Error),
    /// No answer stood at a look up to [`BEHIND_US`] behind the deadline: the wait ran to its end.
    Silent(Withdrawn),
    /// The boot clock gave no reading at a look for the answer, behind a request that was placed. The wait
    /// ended at that look and is no wait that ran to its end: it says nothing of the deadline.
    Unread(Withdrawn),
}

/// The word's side: places one request of this process for `run` at `edge` in the state directory at
/// `state`, under a deadline [`AHEAD_US`] ahead of `clock`, looks for its answer each [`WORD_LOOK`] of
/// `pause`, and returns the answer's bytes, which it unlinks. The wait ends with no answer at a look where
/// `clock` reads more than [`BEHIND_US`] behind the deadline, and at a look where it gives no reading. At
/// its end the word withdraws its own request by an unlink (OWN-REQUEST-GONE).
///
/// # Errors
///
/// [`Unanswered`], by its variants: `Silent` for the wait that ran to its end and `Unread` for the one a
/// clock with no reading ended, each with what the withdrawal saw. A `run` that is no name of a request is
/// `Refused` as `InvalidInput`.
pub fn asked(
    state: &Path,
    (run, edge): (&str, Edge),
    mut clock: impl FnMut() -> Option<u64>,
    pause: impl Fn(Duration),
) -> Result<Vec<u8>, Unanswered> {
    let held = HeldDirectory::open(state).and_then(|state| Exchange::held(&state));
    let Exchange { directory, user } = held.map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Unanswered::Absent,
        _ => Unanswered::Refused(error),
    })?;
    let unread = || io::Error::other("the boot clock gave no reading");
    let deadline_us = clock().ok_or_else(unread)?.saturating_add(AHEAD_US);
    let request = Request::new(run, edge, deadline_us, std::process::id())
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let (asking, answer) = (
        format!("{REQUEST}{}", request.id),
        format!("{ANSWER}{}", request.id),
    );
    placed(&directory, &asking, request.text().as_bytes())?;
    let answered: Result<Vec<u8>, fn(Withdrawn) -> Unanswered> = loop {
        let accept = |meta: &std::fs::Metadata| private(meta, user);
        let read = Mappings::read_bytes_in(&directory, OsStr::new(&answer), ANSWER_BYTES, accept);
        if let Ok(lines) = read {
            let _ = directory.unlink(OsStr::new(&answer));
            break Ok(lines);
        }
        match clock() {
            None => break Err(Unanswered::Unread),
            Some(now_us) if now_us.saturating_sub(deadline_us) > BEHIND_US => {
                break Err(Unanswered::Silent);
            }
            Some(_) => pause(WORD_LOOK),
        }
    };
    let withdrawn = match directory.unlink(OsStr::new(&asking)) {
        Ok(()) => Withdrawn::Stood,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Withdrawn::Gone,
        Err(error) => Withdrawn::Failed(error),
    };
    answered.map_err(|unanswered| unanswered(withdrawn))
}

impl From<io::Error> for Unanswered {
    fn from(error: io::Error) -> Self {
        Self::Refused(error)
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
