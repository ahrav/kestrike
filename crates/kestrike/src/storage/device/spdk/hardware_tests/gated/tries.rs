//! The record of what a crash exercise's `fill` sent: `cell-tries` in the state directory, one JSON line for each
//! try of each put and each invalidation, behind one header line a fill. [`Tried`] is the call that the fill's
//! connect returns around the channel's: it enters each try with the owner's reply and two readings of the
//! fill's clock, and sends an act that was not acknowledged again inside a bound. Behind the fill,
//! [`Tries::printed`] joins each try to the line that the owner's endings record holds of it and prints the
//! lines `TRY`, `ENDING` and `TRIES`.
//!
//! Invariants:
//!
//! - TRY-ENTERED: each request of a put or an invalidation that [`Tried`] hands the channel's call, and each
//!   dial that fails, has one line, appended and synced ahead of the return of its reply to the loop and ahead
//!   of the next send. The line states what came back: the cell's fold of the reply, or `none` with the
//!   channel's text. A try whose call, dial or reply reading unwinds is entered with what was known at the
//!   unwind, and the unwind goes on.
//! - ONE-ACT-UP: the loop above [`Tried`] sees one act and one reply or one error of it: the acknowledgment, or
//!   the last reply or error as it stands. A get passes through with no line and is sent once.
//! - SENT-AGAIN-INSIDE: an act is sent again only behind a try with no acknowledgment whose reply reading lies
//!   less than the bound behind the act's first send reading, and only where the reading ahead of that send
//!   does. It is not sent again behind the channel's text of another run or cycle, behind a reply under
//!   another session than the header's, behind a reading that is absent or went back, behind a latch, or,
//!   beside an instant that the fill serves, behind an error of a call: there the act in flight waits for the
//!   kill, and the fill reads the cut from that first error's text.
//! - LATCH: behind a header or a line that was not appended and synced the record takes no later line and
//!   [`Tried`] hands the channel no later request; a header that was not written is ahead of any send. The
//!   reply of the try whose line failed goes back as it stands, and [`Tries::printed`] ends a fill that would
//!   end at 0 at 1.
//! - BEHIND-THE-LOOKS: the record is created at the fill's first put, not at its connect. The standing fill
//!   looks twice at the directory's room for its reserve, ahead of its connect and behind it, and sends its
//!   first act behind both, so the record changes the answer of neither look.
//! - NULL-NOT-ZERO: a member with no value is `null`: `place` of a put outside the pattern's order, which a
//!   stream's refill is, `session` and the two readings where none came, `why` beside a reply, and `boot_id`
//!   where the host gave none.
//! - READ-AS-WRITTEN: [`read`] returns each fill's header with its whole lines in the file's order. It refuses
//!   a line that holds a member outside [`Header`] and [`Try`], takes a regular file of at most
//!   [`RECORD_LIMIT`] bytes, and tells a cut last line of a fill from a whole one: bytes with no line feed at
//!   the file's end, and a line that is no entry directly ahead of a later fill's header.
//! - NO-GUESS: a try joins the owner's line by order alone, the k-th try with a reply of one session,
//!   operation, key and version to the line whose `arrival` is k, and only where the counts of such tries
//!   and of such lines are equal. Every other try reads `unjoined`, and a figure that holds an absent
//!   reading reads `null`.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::super::cell::binding::Host;
use super::super::cell::channel::{Call, Replied, Reply, outcome};
use super::super::cell::commands::{Seen, Var, told, within};
use super::super::cell::exercise::{Exercise, in_host_time, last_start};
use super::super::cell::inputs::Reader;
use super::super::cell::measure::{clock_us, inside, tagged};
use super::super::cell::ops::{Op, Outcome, Request};
use super::super::cell::owner::FORM;
use super::super::cell::pattern::{Act, Pattern};
use super::super::cell::rules::Opening;
use super::super::cell::state;
use super::crash::WATCH;
use super::endings::{self, Appender, Create};
use super::hold::Journal;
use super::instants::{Given, admits, line};

/// The record's name in the state directory.
pub(super) const NAME: &str = "cell-tries";
/// The short names of the fill's two variables: the bound of an act's resends, counted from the act's first
/// send, and the pause between a try's end and the next send, each in milliseconds.
pub(crate) const BOUND: &str = "FILL_BOUND_MS";
pub(crate) const PAUSE: &str = "FILL_PAUSE_MS";
/// A fill resends inside 1000 ms, 10 ms behind a try's end, where its variables are unset or empty.
pub(super) const DEFAULT_BOUND_MS: u64 = 1000;
pub(super) const DEFAULT_PAUSE_MS: u64 = 10;
pub(super) const MAX_BOUND_MS: u64 = 600_000;
pub(super) const MAX_PAUSE_MS: u64 = 1000;
/// The error of the cell's channel for an owner of another run or cycle, as `Remote::received` in
/// `cell/channel.rs` returns it. A case holds the constant to the channel's text.
pub(super) const ANOTHER: &str = "the owner is of another run or cycle";
/// What a try's line states in the place of the channel's text where its call, its dial or its reply reading
/// unwound ahead of a reply.
pub(super) const UNWOUND: &str = "the try unwound ahead of its reply";
/// The most bytes of a record that [`read`] takes. A try's line is at most 330 bytes and a header at most 260:
/// each number at twenty digits, the run at 64 bytes, the boot id at 36, and a `why` of the channel's longest
/// text. So the bound takes more than 810,000 tries, the same order as the endings record's reader takes lines.
/// It is the reader's alone: the writer holds a record to no length, a pattern of the most keys writes more
/// than the bound at one try an act, and a record past the bound is refused, not read as a cut one.
pub(super) const RECORD_LIMIT: usize = 256 << 20;

/// What a `fill` is given of its resends: the bound and the pause, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Inputs {
    pub(crate) bound_ms: u64,
    pub(crate) pause_ms: u64,
}

impl Default for Inputs {
    fn default() -> Self {
        Self {
            bound_ms: DEFAULT_BOUND_MS,
            pause_ms: DEFAULT_PAUSE_MS,
        }
    }
}

impl Inputs {
    /// `read` takes the two variables. An unset or empty variable takes its default.
    ///
    /// # Errors
    ///
    /// `read` returns the variable's name with the values it admits: for text that is no whole number, for a
    /// bound outside 1 to [`MAX_BOUND_MS`] and for a pause above [`MAX_PAUSE_MS`].
    pub(crate) fn read(var: Var<'_>) -> Result<Self, String> {
        let number = |short: &str, unset: u64, least: u64, most: u64| {
            let Some(text) = Reader(var).set(short)?.filter(|text| !text.is_empty()) else {
                return Ok(unset);
            };
            // The number's reader takes the text this read returned, so each variable is read once.
            let read = Reader(&|_| Some(text.clone().into())).number(short).ok();
            (read.filter(|number| (least..=most).contains(number)))
                .ok_or_else(|| admits(short, &format!("a whole number of {least} to {most}")))
        };
        Ok(Self {
            bound_ms: number(BOUND, DEFAULT_BOUND_MS, 1, MAX_BOUND_MS)?,
            pause_ms: number(PAUSE, DEFAULT_PAUSE_MS, 0, MAX_PAUSE_MS)?,
        })
    }
}

/// The header line of one fill, its members in the order of the type: the cell's form, the run and the cycle,
/// the ordinal of the last start and the session of its open record, the fill's two inputs, the exercise's
/// limit, which bounds one try's wait, and the host's boot id with whether the fill's readings are the host's
/// monotonic clock, by the cell's own read of the time namespace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Header {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) start: u64,
    pub(super) session: Option<u64>,
    pub(super) bound_ms: u64,
    pub(super) pause_ms: u64,
    pub(super) limit_s: u64,
    pub(super) boot_id: Option<String>,
    pub(super) host_time: bool,
}

/// One try's line, its members in the order of the type. `seq` counts the fill's lines and `place` the pattern's
/// acts, each from 0 behind its header; `try` counts the act's tries from 1. `session` is the reply's.
/// `outcome` is the cell's fold of the reply for a put or an invalidation, `acked`, `refused` or `error`, and
/// `none` with no reply, where `why` holds the channel's text. `send_us` is the fill's clock ahead of the
/// request's hand to the channel's call, or ahead of the dial of a try whose dial failed, and `reply_us` the
/// clock behind the reply, the error or the failed dial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Try {
    pub(super) seq: u64,
    pub(super) place: Option<u64>,
    pub(super) op: String,
    pub(super) key: u64,
    pub(super) version: u64,
    #[serde(rename = "try")]
    pub(super) attempt: u64,
    pub(super) session: Option<u64>,
    pub(super) outcome: String,
    pub(super) why: Option<String>,
    pub(super) send_us: Option<u64>,
    pub(super) reply_us: Option<u64>,
}

/// A whole line of the record: a fill's header or a try.
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Header(Header),
    Try(Try),
}

/// One fill's part of a record: its header, its whole lines, and whether its last line was cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Part {
    pub(super) header: Header,
    pub(super) tries: Vec<Try>,
    pub(super) cut: bool,
}

/// A record as [`read`] takes it: its fills in the file's order, whether bytes with no line feed stand at its
/// end, which are the cut line of the last fill, and the count of its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Read {
    pub(super) parts: Vec<Part>,
    pub(super) cut: bool,
    pub(super) bytes: usize,
}

/// `read` reads the record in `dir`. It returns `None` where no entry stands at the record's name.
///
/// # Errors
///
/// `read` names the record and none of its text: for an entry that is no regular file of at most
/// [`RECORD_LIMIT`] bytes, for one it cannot read, for a first line that is no header, and for a whole line
/// that is neither a header nor a try, a line with a member outside them among those, unless that line
/// stands directly ahead of a header: there it is the cut end of the fill ahead, which the next fill closed
/// with a line feed.
pub(super) fn read(dir: &Path) -> Result<Option<Read>, String> {
    read_within(dir, RECORD_LIMIT)
}

/// [`read`] under a bound of `limit` bytes.
pub(super) fn read_within(dir: &Path, limit: usize) -> Result<Option<Read>, String> {
    let bytes = match state::read_bounded(dir, NAME, limit) {
        Ok(Some(bytes)) if bytes.len() <= limit => bytes,
        Ok(Some(_)) => return Err(format!("{NAME} passes {limit} bytes")),
        Ok(None) => return Ok(None),
        Err(error) => return Err(format!("{NAME}: {:?}", error.kind())),
    };
    let feed = |byte: &u8| *byte == b'\n';
    let whole = bytes.iter().rposition(feed).map_or(0, |last| last + 1);
    let entries: Vec<Option<Entry>> = (bytes[..whole].split_inclusive(feed))
        .map(|line| {
            // The typed decode alone would take an array of the members' values in their order as well.
            let object = line.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{');
            object.then(|| serde_json::from_slice(line).ok()).flatten()
        })
        .collect();
    let refused = |at: usize| format!("{NAME}: line {} is no line of the record", at + 1);
    let headers: Vec<bool> = (entries.iter())
        .map(|entry| matches!(entry, Some(Entry::Header(_))))
        .collect();
    let mut parts: Vec<Part> = Vec::new();
    for (at, entry) in entries.into_iter().enumerate() {
        match (entry, parts.last_mut()) {
            (Some(Entry::Header(header)), _) => parts.push(Part {
                header,
                tries: Vec::new(),
                cut: false,
            }),
            (Some(Entry::Try(entered)), Some(part)) => part.tries.push(entered),
            (None, Some(part)) if headers.get(at + 1) == Some(&true) => part.cut = true,
            _ => return Err(refused(at)),
        }
    }
    let cut = whole < bytes.len();
    match parts.last_mut() {
        Some(part) => part.cut |= cut,
        None if cut => return Err(refused(0)),
        None => {}
    }
    Ok(Some(Read {
        parts,
        cut,
        bytes: bytes.len(),
    }))
}

/// `filed` opens the record `name` in `dir` for appends: through the endings record's appender where no entry
/// stands at the name, which creates it at mode 0600 and syncs the directory, and as the standing file where
/// one does. It follows no link at the name and waits on no FIFO there.
///
/// # Errors
///
/// The error of the creation or of the open, and `InvalidData` for a standing entry that is no regular file.
pub(super) fn filed(dir: &Path, name: &str) -> io::Result<Box<dyn Journal>> {
    match endings::filed(dir, name) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let file = std::fs::OpenOptions::new()
                .append(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(dir.join(name))?;
            match file.metadata()?.is_file() {
                true => Ok(Box::new(Appender(file))),
                false => Err(io::ErrorKind::InvalidData.into()),
            }
        }
        filed => filed,
    }
}

/// What a fill's record is written and read through: the fill's clock, its pause, the journal of a record at
/// a name in a directory, and what the host shows of its boot and its time namespace.
pub(crate) struct Seams<'t> {
    pub(crate) clock: &'t dyn Fn() -> Option<u64>,
    pub(crate) pause: &'t dyn Fn(Duration),
    pub(crate) journal: &'t Create<'t>,
    pub(crate) seen: Seen,
}

impl Seams<'static> {
    /// The seams of a fill on a cell: the cell's clock, the thread's sleep, the record's file, and the host's
    /// boot id with the cell's read of its time namespace.
    pub(crate) fn host() -> Self {
        Self {
            clock: &clock_us,
            pause: &std::thread::sleep,
            journal: &filed,
            seen: Seen {
                boot: Host::system().instance_and_boot().map(|(_, boot)| boot),
                host_time: in_host_time(Path::new("/proc")).unwrap_or(false),
            },
        }
    }
}

/// What the header states of the fill beside its inputs and the host: the run, the cycle, the last start's
/// ordinal, the session of that start's open record and the exercise's limit.
pub(super) struct Fill<'f> {
    pub(super) run: &'f str,
    pub(super) cycle: u64,
    pub(super) start: u64,
    pub(super) session: Option<u64>,
    pub(super) limit_s: u64,
}

/// A dial of the channel behind a call's error: the fill's connect again, for the same opening.
pub(super) type Dial<'d, C> = Box<dyn Fn() -> Result<C, String> + 'd>;

/// What a connected fill keeps of its record: the state directory it stands in, the count of the fills
/// ahead of its own in the file, the session of its header, the header's text until the fill's first put
/// writes it and whether it was written, the journal, the count of the fill's lines, the count of the
/// record's bytes and, behind a text that was not appended and synced, the cause.
struct Begun {
    dir: File,
    ahead: usize,
    session: Option<u64>,
    header: Option<String>,
    headed: bool,
    journal: Option<Box<dyn Journal>>,
    lines: u64,
    bytes: usize,
    latched: Option<String>,
}

impl Begun {
    /// `taken` appends `text` and syncs it through the fill's journal, which `opened` makes where the fill
    /// holds none yet, and says whether it did. A text that is not appended and synced, by a failure or by an
    /// unwind of the journal, latches the record: what the journal took of it stands in the file. A latched
    /// record takes no text.
    fn taken(&mut self, text: String, opened: &Create<'_>) -> bool {
        if self.latched.is_some() {
            return false;
        }
        let (journal, dir, appended) = (self.journal.take(), within(&self.dir), text.len());
        let synced = crate::storage::contain(move || {
            let mut journal = match journal {
                Some(journal) => journal,
                None => opened(&dir, NAME)?,
            };
            journal.append(text.as_bytes())?;
            journal.sync().map(|()| journal)
        });
        let cause = match synced {
            Ok(Ok(journal)) => {
                self.journal = Some(journal);
                self.grown(appended);
                return true;
            }
            Ok(Err(error)) => format!("{:?}", error.kind()),
            Err(_) => "its journal unwound".to_owned(),
        };
        self.latched = Some(format!("{NAME}: {cause}; the fill sends no later request"));
        false
    }

    /// The record took `appended` bytes more. At the append that takes it past [`RECORD_LIMIT`] the fill says
    /// so on the error stream, once, and goes on: it sends each act and writes each line as before, and its
    /// end reads no record of that length back.
    fn grown(&mut self, appended: usize) {
        let ahead = self.bytes;
        self.bytes = ahead.saturating_add(appended);
        if ahead <= RECORD_LIMIT && self.bytes > RECORD_LIMIT {
            told(format_args!(
                "{NAME} passes {RECORD_LIMIT} bytes: the fill goes on, and its end reads no record of that \
                 length back"
            ));
        }
    }
}

/// The tries of one `fill` command: its inputs, whether it serves an instant, its seams, and the record once
/// the fill connected. It outlives the fill's call, which enters its lines here, so the command reads the
/// record back behind the fill.
pub(crate) struct Tries<'t> {
    inputs: Inputs,
    serves: bool,
    seams: Seams<'t>,
    begun: RefCell<Option<Begun>>,
}

impl<'t> Tries<'t> {
    /// The tries of a fill that was given `inputs` and `given`. Beside an instant that the fill serves
    /// ([`Given::served`]) no error of a call is dialled again.
    pub(crate) fn new(inputs: Inputs, given: &Given, seams: Seams<'t>) -> Self {
        Self {
            inputs,
            serves: given.served().is_some(),
            seams,
            begun: RefCell::new(None),
        }
    }

    /// `connecting` is the connect of a fill over `dial`: it dials, takes up the record of the state directory
    /// that the fill pinned, and returns [`Tried`] around the channel's call, with `dial` kept for the
    /// channel's next error.
    ///
    /// # Errors
    ///
    /// The connect returns the dial's error, an error where the last start's ordinal cannot be read, and
    /// [`Tries::begun`]'s.
    pub(crate) fn connecting<'s, C: Call + 's>(
        &'s self,
        dial: impl Fn(&Exercise, &Pattern, &Opening) -> Result<C, String> + 's,
    ) -> impl FnOnce(&Exercise, &Pattern, &Opening) -> Result<Tried<'s, C>, String> {
        move |exercise, pattern, opening| {
            let call = dial(exercise, pattern, opening)?;
            let base = exercise.base.clone();
            let start = last_start(&base.state)
                .map_err(|error| format!("the state directory: {:?}", error.kind()))?;
            let fill = Fill {
                run: &base.run,
                cycle: base.cycle,
                start,
                session: opening.session,
                limit_s: base.limit_s,
            };
            let acts = pattern.acts();
            let (exercise, pattern, opening) = (exercise.clone(), pattern.clone(), opening.clone());
            let again: Dial<'s, C> = Box::new(move || dial(&exercise, &pattern, &opening));
            self.begun(&base.state, &fill, acts, (call, again))
        }
    }

    /// `begun` takes up the record in `dir` for the fill that `fill` states, behind the fill's dial: it reads
    /// a standing record, holds the fill to it, and returns [`Tried`] around `call`. It writes nothing: the
    /// fill's header is written by [`Tries::headed`] ahead of the first put, which stands behind the standing
    /// fill's two looks at the directory's room, so the record takes no entry that those looks count. Behind
    /// a standing record whose last line was cut the header takes a line feed ahead of it, so it is a line of
    /// its own.
    ///
    /// # Errors
    ///
    /// `begun` returns an error, ahead of any send, for a state directory it cannot hold and for a standing
    /// record that [`read`] refuses or that holds a header of another run or cycle.
    pub(super) fn begun<'s, C: Call>(
        &'s self,
        dir: &Path,
        fill: &Fill<'_>,
        acts: Vec<Act>,
        (call, again): (C, Dial<'s, C>),
    ) -> Result<Tried<'s, C>, String> {
        let held = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(dir)
            .map_err(|error| format!("the state directory, held for {NAME}: {:?}", error.kind()))?;
        let standing = read(dir)?;
        let parts = standing.as_ref().map_or(&[][..], |read| &read.parts);
        let same =
            |part: &Part| (part.header.run.as_str(), part.header.cycle) == (fill.run, fill.cycle);
        if !parts.iter().all(same) {
            return Err(format!("{NAME} stands from another run or cycle"));
        }
        let header = Header {
            form: FORM,
            run: fill.run.to_owned(),
            cycle: fill.cycle,
            start: fill.start,
            session: fill.session,
            bound_ms: self.inputs.bound_ms,
            pause_ms: self.inputs.pause_ms,
            limit_s: fill.limit_s,
            boot_id: self.seams.seen.boot.clone(),
            host_time: self.seams.seen.host_time,
        };
        let closed = standing.as_ref().is_some_and(|read| read.cut);
        let header = format!("{}{}", if closed { "\n" } else { "" }, line(&header));
        *self.begun.borrow_mut() = Some(Begun {
            dir: held,
            ahead: parts.len(),
            session: fill.session,
            header: Some(header),
            headed: false,
            journal: None,
            lines: 0,
            bytes: standing.as_ref().map_or(0, |read| read.bytes),
            latched: None,
        });
        Ok(Tried {
            tries: self,
            call: Some(call),
            again,
            acts,
            at: 0,
        })
    }

    /// `headed` writes the fill's header where it is not written yet: it creates the record, or opens the
    /// standing one, and appends the header, synced. [`Tried`] calls it ahead of the first try of each put.
    ///
    /// # Errors
    ///
    /// The cause of the latch, for a header that was not appended and synced and for a record that latched
    /// at a later line.
    fn headed(&self) -> Result<(), String> {
        let mut begun = self.begun.borrow_mut();
        let begun = begun.as_mut().ok_or("the fill holds no record")?;
        if let Some(header) = begun.header.take() {
            begun.headed = begun.taken(header, self.seams.journal);
        }
        begun.latched.clone().map_or(Ok(()), Err)
    }

    /// `entered` appends `entered` as the fill's next line and syncs it, and says whether it did, as
    /// [`Begun::taken`] states.
    fn entered(&self, mut entered: Try) -> bool {
        let mut begun = self.begun.borrow_mut();
        let Some(begun) = begun.as_mut() else {
            return false;
        };
        entered.seq = begun.lines;
        let taken = begun.taken(line(&entered), self.seams.journal);
        begun.lines += u64::from(taken);
        taken
    }

    /// Why the record took no later line, and `None` for a record that took each line handed to it.
    fn latched(&self) -> Option<String> {
        let begun = self.begun.borrow();
        begun.as_ref().and_then(|begun| begun.latched.clone())
    }

    /// The session of the fill's header: the open record's.
    fn session(&self) -> Option<u64> {
        self.begun.borrow().as_ref().and_then(|begun| begun.session)
    }

    /// `printed` ends the command behind the fill's return with `exit`. For a fill that wrote its header it
    /// reads the record back with the owner's endings records, prints one `TRY` line for each try of this
    /// fill, the owner's lines of each act whose counts differ as `ENDING`, and `TRIES`, and returns `exit`.
    /// A fill that made no connection or handed down no put wrote no header, and prints none of the three.
    ///
    /// It returns 1 for a fill that ended at 0 where the record latched, where the record cannot be read
    /// back, a record past [`RECORD_LIMIT`] among those, and where standard output refuses a line, and tells
    /// the cause on the error stream; another exit of the fill stays. An endings record that its reader
    /// refuses is told there too, and changes no exit: its tries read `unjoined`.
    pub(crate) fn printed(&self, exit: i32, out: &mut impl Write) -> i32 {
        let Some(begun) = self.begun.borrow_mut().take() else {
            return exit;
        };
        let joined = match begun.headed {
            true => self.joined(&begun),
            false => Ok((Vec::new(), Vec::new())),
        };
        let written = joined.and_then(|(lines, unread)| {
            for why in unread {
                told(format_args!("{why}"));
            }
            (lines.iter())
                .try_for_each(|(tag, text)| tagged(out, tag, text))
                .map_err(|error| format!("standard output: {:?}", error.kind()))
        });
        let causes = [written.err(), begun.latched];
        for why in causes.iter().flatten() {
            told(format_args!("{why}"));
        }
        match exit == 0 && causes.iter().any(Option::is_some) {
            true => 1,
            false => exit,
        }
    }

    /// `joined` reads the record back and joins it to the owner's endings records of the starts its headers
    /// name. Where a try with a reply has no line yet, it reads those records again, one pause of [`WATCH`]
    /// between two reads, for at most one bound of the fill's clock: the owner writes a line at the end of
    /// the turn that sent the reply. It returns the lines to print, each with its tag, and the refusal of
    /// each endings record that its reader refused.
    fn joined(&self, begun: &Begun) -> Result<Joined, String> {
        let dir = within(&begun.dir);
        let read = read(&dir)?.ok_or_else(|| format!("{NAME} left its name"))?;
        let own = (read.parts.get(begun.ahead))
            .ok_or_else(|| format!("{NAME} holds no header of this fill"))?;
        let starts: BTreeSet<u64> = read.parts.iter().map(|part| part.header.start).collect();
        let mut replied: BTreeMap<Joint<'_>, usize> = BTreeMap::new();
        for entered in read.parts.iter().flat_map(|part| &part.tries) {
            if let Some(session) = entered.session {
                *replied.entry(joint(session, entered)).or_insert(0) += 1;
            }
        }
        let clock = self.seams.clock;
        let bound_us = self.inputs.bound_ms.saturating_mul(1000);
        let limit = clock().and_then(|now| now.checked_add(bound_us));
        let (owned, unread) = loop {
            let (owned, unread) = owned(&dir, &starts);
            let short = {
                let theirs = grouped(&owned);
                let lacks = |(joint, tries): (&Joint<'_>, &usize)| {
                    theirs.get(joint).map_or(0, Vec::len) < *tries
                };
                replied.iter().any(lacks)
            };
            if !short || !limit.is_some_and(|limit| inside(clock(), limit)) {
                break (owned, unread);
            }
            (self.seams.pause)(WATCH);
        };
        let theirs = grouped(&owned);
        // An act joins where its tries with a reply and its lines are equal in count, the lines' arrivals 1 to
        // that count in their order.
        let whole = |joint: &Joint<'_>| {
            let lines = theirs.get(joint).map_or(&[][..], Vec::as_slice);
            let counted = (1..)
                .zip(lines)
                .all(|(arrival, line)| line.arrival == arrival);
            counted && lines.len() == replied.get(joint).copied().unwrap_or(0)
        };
        let word =
            |number: Option<u64>| number.map_or("null".to_owned(), |number| number.to_string());
        let (mut nth, mut open) = (BTreeMap::new(), BTreeSet::new());
        let mut lines = Vec::new();
        for (at, part) in read.parts.iter().enumerate() {
            for entered in &part.tries {
                let line = entered.session.and_then(|session| {
                    let joint = joint(session, entered);
                    let place: &mut usize = nth.entry(joint).or_insert(0);
                    *place += 1;
                    let lines = theirs.get(&joint).filter(|_| whole(&joint))?;
                    lines.get(*place - 1).copied()
                });
                if at != begun.ahead {
                    continue;
                }
                if let Some(session) = entered.session.or(own.header.session) {
                    let joint = joint(session, entered);
                    if !whole(&joint) {
                        open.insert(joint);
                    }
                }
                let (status, phase) = match line {
                    Some(line) => (
                        line.status
                            .map_or("none".to_owned(), |status| status.to_string()),
                        line.phase.clone().unwrap_or_else(|| "none".to_owned()),
                    ),
                    None => ("unjoined".to_owned(), "unjoined".to_owned()),
                };
                let us = (entered.send_us.zip(entered.reply_us))
                    .and_then(|(send, reply)| reply.checked_sub(send));
                let (place, op, outcome) = (word(entered.place), &entered.op, &entered.outcome);
                let (key, version, attempt) = (entered.key, entered.version, entered.attempt);
                let text = format!(
                    "{place} {op} {key} {version} {attempt} {outcome} {status} {phase} {}",
                    word(us)
                );
                lines.push(("TRY", text));
            }
        }
        let none = |text: Option<String>| text.unwrap_or_else(|| "none".to_owned());
        for line in &owned {
            if open.contains(&(line.session, line.op.as_str(), line.key, line.version)) {
                let (status, phase) = (line.status.map(|status| status.to_string()), &line.phase);
                let (status, phase) = (none(status), none(phase.clone()));
                let (op, key, version, arrival) = (&line.op, line.key, line.version, line.arrival);
                let text = format!(
                    "{op} {key} {version} {arrival} {} {status} {phase}",
                    line.ending
                );
                lines.push(("ENDING", text));
            }
        }
        let acked = Outcome::Acked.word();
        let unacknowledged = |entered: &&Try| entered.outcome != acked;
        // The time of each act that holds an unacknowledged try, from its first send to the reply of the last
        // such try; `None` where a reading of the two is absent or the second lies ahead of the first.
        let spans: Vec<Option<u64>> = (own.tries.chunk_by(|_, next| next.attempt != 1))
            .filter_map(|act| {
                let last = act.iter().rfind(unacknowledged)?;
                let (send, reply) = (act[0].send_us, last.reply_us);
                Some(
                    send.zip(reply)
                        .and_then(|(send, reply)| reply.checked_sub(send)),
                )
            })
            .collect();
        let longest = match spans.iter().copied().collect::<Option<Vec<u64>>>() {
            None => "null".to_owned(),
            Some(spans) => none(spans.into_iter().max().map(|longest| longest.to_string())),
        };
        let text = format!(
            "acts={} tries={} unacknowledged={} longest_us={longest} bound_ms={} pause_ms={}",
            own.tries
                .iter()
                .filter(|entered| entered.attempt == 1)
                .count(),
            own.tries.len(),
            own.tries.iter().filter(unacknowledged).count(),
            own.header.bound_ms,
            own.header.pause_ms
        );
        lines.push(("TRIES", text));
        Ok((lines, unread))
    }
}

/// What [`Tries::joined`] hands the fill's end: the lines to print, each with its tag, and the refusal of each
/// endings record that its reader refused.
type Joined = (Vec<(&'static str, String)>, Vec<String>);

/// What a try with a reply and a line of the owner's record are joined by: the session, the operation, the
/// key and the version.
type Joint<'j> = (u64, &'j str, u64, u64);

fn joint(session: u64, entered: &Try) -> Joint<'_> {
    (session, entered.op.as_str(), entered.key, entered.version)
}

/// The whole lines of the endings records of `starts` in `dir`, in the order of the starts and of each
/// record's lines, and the refusal of each record that its reader refused. A start with no record gives no
/// line.
fn owned(dir: &Path, starts: &BTreeSet<u64>) -> (Vec<endings::Line>, Vec<String>) {
    let (mut lines, mut refused) = (Vec::new(), Vec::new());
    for start in starts {
        match endings::read(dir, *start) {
            Ok(Some(read)) => lines.extend(read.lines),
            Ok(None) => {}
            Err(why) => refused.push(why),
        }
    }
    (lines, refused)
}

/// `lines` by what they are joined by, each group in the order of `lines`.
fn grouped(lines: &[endings::Line]) -> BTreeMap<Joint<'_>, Vec<&endings::Line>> {
    let mut groups: BTreeMap<Joint<'_>, Vec<&endings::Line>> = BTreeMap::new();
    for line in lines {
        let joint = (line.session, line.op.as_str(), line.key, line.version);
        groups.entry(joint).or_default().push(line);
    }
    groups
}

/// Whether `reading` lies less than `bound_us` behind `first`. An absent reading lies outside the bound, and so
/// does one that lies ahead of `first`: neither gives a time.
fn within_bound(first: Option<u64>, reading: Option<u64>, bound_us: u64) -> bool {
    let elapsed = first
        .zip(reading)
        .and_then(|(first, reading)| reading.checked_sub(first));
    elapsed.is_some_and(|elapsed| elapsed < bound_us)
}

/// A try between its first reading and its line. It holds the line as far as it is known, and enters it at its
/// drop where [`Pending::entered`] did not: a call, a dial or a reading that unwinds leaves the try in the
/// record with what was known of it.
struct Pending<'p> {
    tries: &'p Tries<'p>,
    line: Option<Try>,
}

impl Pending<'_> {
    /// The line takes what came back of the try: a reply's session and the cell's fold of it, or the error's
    /// text beside `none`.
    fn came(&mut self, op: Op, result: &Result<Reply, String>) {
        let Some(line) = self.line.as_mut() else {
            return;
        };
        match result {
            Ok(reply) => {
                line.session = Some(reply.session);
                line.outcome = outcome(op, &reply.replied).word().to_owned();
                line.why = None;
            }
            Err(why) => line.why = Some(why.clone()),
        }
    }

    /// `entered` enters the try with its reply reading, and says whether its line was appended and synced.
    fn entered(mut self, reply_us: Option<u64>) -> bool {
        let Some(mut line) = self.line.take() else {
            return false;
        };
        line.reply_us = reply_us;
        self.tries.entered(line)
    }

    /// The try sent nothing and dialled nothing: it has no line.
    fn withdrawn(mut self) {
        self.line = None;
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if let Some(line) = self.line.take() {
            self.tries.entered(line);
        }
    }
}

/// The call of a fill's loop around the channel's call: it enters each try of a put or an invalidation in the
/// record and sends an act with no acknowledgment again inside the bound, as the module's invariants state.
/// `call` is the channel's, and `None` behind its error, which dropped its stream, until `again` dials anew.
/// `acts` are the pattern's, and `at` the next of them that the loop has not handed down.
pub(crate) struct Tried<'t, C> {
    tries: &'t Tries<'t>,
    call: Option<C>,
    again: Dial<'t, C>,
    acts: Vec<Act>,
    at: usize,
}

impl<C> Tried<'_, C> {
    /// The place of `request` in the pattern: the index of the pattern's next act where the request is that
    /// act, and `None` for a put outside the pattern's order, which a stream's refill is.
    fn placed(&mut self, request: &Request) -> Option<u64> {
        let next = self.acts.get(self.at)?;
        let asked = (request.op, request.key, request.version);
        ((next.op, next.key, next.version) == asked).then(|| {
            self.at += 1;
            self.at as u64 - 1
        })
    }
}

impl<C: Call> Call for Tried<'_, C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.called(request, &mut || {})
    }

    fn refused_as(&self) -> Option<&str> {
        self.call.as_ref().and_then(|call| call.refused_as())
    }

    /// `called` runs `sent` at the first try whose call ran its hook, and at no later one: over the cell's
    /// connection that is the first try that wrote its request whole.
    fn called(&mut self, request: Request, sent: &mut dyn FnMut()) -> Result<Reply, String> {
        let tries = self.tries;
        if let Some(latched) = tries.latched() {
            return Err(latched);
        }
        if request.op == Op::Get {
            let call = self.call.as_mut().ok_or("the fill holds no channel")?;
            let reply = call.called(request, sent);
            if reply.is_err() {
                self.call = None;
            }
            return reply;
        }
        tries.headed()?;
        let place = self.placed(&request);
        let (clock, inputs) = (tries.seams.clock, tries.inputs);
        let (bound_us, pause_us) = (inputs.bound_ms * 1000, inputs.pause_ms * 1000);
        let mut ran = false;
        let mut hook = || {
            if !std::mem::replace(&mut ran, true) {
                sent();
            }
        };
        // The act's first send reading, and the reply or the error of its last try.
        let (mut first, mut last) = (None, None);
        let mut attempt = 0_u64;
        loop {
            attempt += 1;
            let mut send_us = clock();
            // The bound is held at the reading ahead of each later send, so one that passed inside the sync,
            // the pause or the dial sends nothing more.
            if let Some(stands) = last.take_if(|_| !within_bound(first, send_us, bound_us)) {
                return stands;
            }
            let mut pending = Pending {
                tries,
                line: Some(Try {
                    seq: 0,
                    place,
                    op: request.op.word().to_owned(),
                    key: request.key,
                    version: request.version,
                    attempt,
                    session: None,
                    outcome: "none".to_owned(),
                    why: Some(UNWOUND.to_owned()),
                    send_us,
                    reply_us: None,
                }),
            };
            let mut dialled = Ok(());
            if self.call.is_none() {
                match (self.again)() {
                    Ok(call) => {
                        self.call = Some(call);
                        send_us = clock();
                        if let Some(stands) =
                            last.take_if(|_| !within_bound(first, send_us, bound_us))
                        {
                            pending.withdrawn();
                            return stands;
                        }
                        if let Some(line) = pending.line.as_mut() {
                            line.send_us = send_us;
                        }
                    }
                    Err(why) => dialled = Err(why),
                }
            }
            let result = match (dialled, self.call.as_mut()) {
                (Ok(()), Some(call)) => call.called(request, &mut hook),
                (Err(why), _) => Err(why),
                (Ok(()), None) => Err("the fill holds no channel".to_owned()),
            };
            pending.came(request.op, &result);
            let reply_us = clock();
            let entered = pending.entered(reply_us);
            if attempt == 1 {
                first = send_us;
            }
            let back = match &result {
                Ok(reply) => {
                    reply.replied == Replied::Acked || Some(reply.session) != tries.session()
                }
                Err(why) => why == ANOTHER || tries.serves,
            };
            if result.is_err() {
                self.call = None;
            }
            if back || !entered || !within_bound(first, reply_us, bound_us) {
                return result;
            }
            // The pause runs from the try's end: where the line's sync outlasted it, the next send follows
            // the sync.
            let spent = (clock().zip(reply_us)).and_then(|(now, reply)| now.checked_sub(reply));
            match spent {
                None => return result,
                Some(spent) if spent < pause_us => {
                    (tries.seams.pause)(Duration::from_micros(pause_us - spent));
                }
                Some(_) => {}
            }
            last = Some(result);
        }
    }
}
