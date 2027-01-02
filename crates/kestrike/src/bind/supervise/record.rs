//! The two record files of a supervised volume, in its state directory: the supervisor's record, to which the
//! shell appends; and the open file, which holds the newest open line the child printed.
//!
//! A line of the record is its kind, then `volume=`, `incarnation=` and `at_us=`, the reading of the host's
//! boot clock in microseconds at which the shell wrote it, or for an `end` line the reading right behind the
//! wait that returned the end, then the kind's own fields:
//!
//! - `start`: `pid=`, the child's process ID; `started=`, the clock tick since boot its process started in,
//!   or `none` where the process table did not show it; `executable-sha256=`, the SHA-256, as 64 lowercase
//!   hexadecimal digits, of the bytes the supervisor read from the file the child's process executed when
//!   the supervisor's helper thread opened it, the kernel's link of the process, behind the spawn and
//!   beside the shell's loop, or `unread` where the shell took no digest inside 1 s of the spawn's return
//!   (`IMAGE_WAIT` of `shell`): the image could not be read, the child had ended ahead of the open, the
//!   read was still out at that bound, the shell had not offered the read by that bound, an earlier
//!   start's read was still out at this start, or the helper thread had not started; `command=`, its
//!   command line to the line's end. A child that ends behind the open does not read `unread` for that
//!   reason. The file is the program of the command line only where that program had not replaced itself
//!   by a further exec ahead of the open: where it had, once or more than once, the line states, under
//!   the first program's command line, the digest of the image the process ran at the open. The digest is
//!   of the bytes that were read: bytes of the file that another hand changes behind the open are not
//!   excluded. The digest's field stands in that one place: the
//!   command line's text neither supplies a digest nor invalidates the field's. A line that an earlier
//!   build wrote holds no such field, and reads as a start whose digest is `unread`. A reader of the build
//!   before the field stops at `pid=` and ignores the field.
//! - `status`: `phase=`, the phase of a status the child wrote to its status pipe, and for the phase
//!   `Withdrawn` `withdrawal=`, the withdrawal label of the status's volume entry where that entry is the
//!   status's own and holds one (`Agent::own_entry` of `host::agent`). Each
//!   is the name of the label's variant in the report's label table, which holds no other text for it.
//! - `counts`: `reports_late=`, the count of that name in the own volume entry of the latest status of
//!   this child for that owner which held an entry of its own, or `none` where that entry stated no
//!   count or no status of this child for that owner held an entry of its own, and for an owner of
//!   several that share a drive
//!   `shard=`, that owner's shard. The shell writes one such line for each owner behind a child's end,
//!   ahead of the `end` line.
//! - `end`: `exit=` with the exit code or `signal=` with the signal number, as the wait through the child's
//!   descriptor returned it, and `label=`, the exit label by its word of [`LABELS`].
//! - `line`: `text=`, a line of the child's standard output that does not begin with the open line's tag, to
//!   the line's end, as the shell took it: the line's first 4,096 bytes, with each carriage return written
//!   as a space. The record does not tell a line that was cut there from one of that length.
//! - `cut`: `bound=`, the bound in bytes of the shell's take of the standard output a child left behind its
//!   end: the shell stopped reading there and had not read the stream's end. It is the take's bound and no
//!   count of bytes. What stood in the stream behind it is in neither file, and that is nothing where the
//!   child left exactly the bound.
//!
//! [`KINDS`] is the one list of those six kinds: the writer holds each line's word to it, and the rule
//! that tells a record reads a first line against it (RECORD-TOLD).
//!
//! Invariants owned by this module:
//!
//! - RECORD-TOLD: a supervisor appends to its own record alone, and neither its start nor a reset changes
//!   a file under the record's name or the open file's that has not that file's form. [`Record::open`],
//!   which judges the open file ahead of the record's create and the record ahead of its first append, and
//!   [`reset_files`], ahead of a reset's first removal, each read the first bytes of the file under
//!   either name, to a bound or to the file's end, and refuse the entry by its name where they are not
//!   recognized by this build ([`a_record`], [`an_open_file`]). An operator leaves such a file under its
//!   name, stops the supervisor's unit and escalates with the line, as the runbook of a lab start
//!   orders behind every line of status 1 that it names no act for
//!   (`docs/runbooks/failover/RB-activation.md`): while the file stands there it ends each start ahead
//!   of its first child, and the way back is written nowhere. The
//!   rule is a check of a file's form and no proof of who wrote it: a file of another maker that has
//!   the form is taken, and a record whose first line is outside the forms below is refused and kept,
//!   whoever wrote it. Each judges the
//!   two files as they stand then, at the start and ahead of the reset's first removal, and not again:
//!   a file that is laid under the open file's name behind that is replaced at the child's next open
//!   line (OPEN-WHOLE). A record is told by its first line, which is the bytes of the read up to their
//!   first line feed, or all of them where they hold none. A record's line is a kind of [`KINDS`] and
//!   then, each behind one space, the three fields as [`Record::append`] prints them and the record's
//!   reader reads them, by the one function of both ([`head`]): `volume=` with a volume's name,
//!   `incarnation=` with an incarnation, which is above zero, and `at_us=` with a time, each number in
//!   the digits that print it, with no sign and no zero ahead of another digit; and a space behind the
//!   last. A beginning of it is the bytes of such a line from the first to any one of them, also none:
//!   the rule takes a part only where a line of the writer begins with it ([`begins`]). A first line
//!   that ends in carriage returns, which close a part (LINES-WHOLE), is a
//!   record's where the bytes ahead of them are such a beginning, and one that no line feed ends where
//!   its bytes are. A first line that a line feed ends with no carriage return ahead is a record's only
//!   where it holds the kind and the three fields whole, each with its value, and that space. The rule
//!   ends at those three fields, so a `start` line of an earlier build, which holds no digest, passes.
//!   It takes those beginnings since a true record opens with one in four ways: a file of no byte is a
//!   new record or one that a reset emptied; a part with no line feed is a first write that was cut; a
//!   part closed by a carriage return is one that a later line closed, and by two where the close's own
//!   write was cut behind its carriage return; and a carriage return alone is the close of a part that a
//!   reset emptied. No true record opens with a beginning that a line feed alone closes: a line goes out
//!   in one write that ends in the line's one line feed, and the write's only other line feed is the
//!   close's, behind its carriage return, so a line feed with no carriage return ahead stands behind a
//!   whole line. A file whose first byte is zero passes as well: the record is written with no sync, so
//!   behind a loss of power its first bytes can read as zeros, and a supervisor has to start over such a
//!   record. The open file is told exactly, since it is written whole (OPEN-WHOLE) and a reset leaves it
//!   with no byte: it holds no byte, or it begins with the open line's tag, is no longer than the
//!   longest line the shell takes and its line feed, and holds one line feed, its last byte. The
//!   record's rule takes a file of another maker, which a start then appends to and a reset empties,
//!   only where the file opens as a record of the writer can: with a line of a kind whose three fields
//!   hold a volume's name, an incarnation and a time as the writer prints them; where the read holds no
//!   line feed, with a beginning of such a line, one or two letters that begin a kind among them; with
//!   such a beginning, also none, and then carriage returns, as a text whose lines end in a carriage
//!   return and a line feed is where it opens with a blank line; and with a first byte of zero. A file
//!   of another maker is taken as the
//!   open file, and replaced at the child's next open line, where it has the open file's form, as
//!   `open notes` and a line feed, one line that an operator wrote with the open line's tag: the rule
//!   tells a file by its form and not by who wrote it.
//! - ONE-SUPERVISOR: [`Record::open`] takes an exclusive lock on a descriptor of the state directory it
//!   holds, ahead of the record's create, and keeps it for the record's life, so a second supervisor of the
//!   same state directory is refused there, ahead of its first child and of any record of its own, and the
//!   record has one writer. The lock is the directory's and no entry's: a record that is renamed away or
//!   removed under a running supervisor leaves the lock where it stood. The running supervisor's lines
//!   follow a record that is renamed, and are lost with one that is removed. A directory made anew at the
//!   state directory's path is another directory, with a lock of its own. A record is not moved into
//!   another state directory while its supervisor runs, since that directory's lock does not hold its
//!   writer.
//! - LINES-WHOLE: each line goes to the record in one write to a file opened for appending, with its line
//!   feed. Behind a write that took a part of a line, the next one opens with a carriage return and a line
//!   feed, so the part stands on a line of its own that ends in a carriage return. No whole line holds a
//!   carriage return, since each one of a line's fields is written as a space, so a reader tells a part from
//!   a whole line by that last byte, whatever the part's text reads as. A reader splits the record at the
//!   line feed alone: one that took a carriage return and a line feed together as a line's end would take
//!   a part for a whole line. A write that took nothing, by a refusal or a count of 0, left the file as it
//!   stood, and the next line opens as it would have. [`Record::open`] reads the file's last byte for the
//!   same: a part of a line that an earlier supervisor's last write left is closed so ahead of this
//!   record's first line.
//! - OPEN-WHOLE: the open file is replaced through the record writer's staged rename
//!   (`Mappings::write_private_in`), so a reader finds the earlier line or the new one, whole: the child's
//!   open line as the shell took it, which is its first 4,096 bytes.
//! - HELD-STATE: [`Record::open`] holds the state directory by a descriptor: the record's file, the open
//!   file and its staging name resolve in it, whatever its path names by then, and the record's file is
//!   opened as each record of a held directory is, pinned and regular (`HeldDirectory::regular_placed`),
//!   refused where it has more than one link, since the record is appended to in place, refused where its
//!   first line has not a record's form (RECORD-TOLD), and then set to append. An open file that stands is opened
//!   the same way, to read, and refused where it has not an open file's form, ahead of the record's
//!   create: a start that turns back over either entry has made and changed nothing. [`reset_files`]
//!   opens the two names by the same look, ahead of a reset's first removal, so neither a start nor a
//!   reset takes a file that is mounted at one of the two names.
//! - ONE-SPELLING: [`LABELS`] is the one table of the exit labels' words. The record's `label=`, the word a
//!   starter gives a child for the volume's last end and a reader of the record all take a label's word
//!   from it.
//!   Each label word matches `[a-z-]+` ([`label_form`]).
//! - EMPTYING-TOLD: the record keeps the length its own appends left its file at, the length at its open
//!   and what each write took since, and [`Record::emptied`] reads the file's length through the append
//!   descriptor and answers once where the file is shorter than that. The record has one writer
//!   (ONE-SUPERVISOR), so a shorter file is one that another hand cut. The one code of the tree that
//!   does is a reset's emptying ([`emptied_in_place`]), behind the store's removals, which empties the
//!   file under the record's name only where it reads as a record (RECORD-TOLD); every other cut of
//!   the file while its supervisor holds it answers the same, a rotation that copies and truncates among
//!   them. The length is kept by
//!   count and not read behind an append, so a line appended behind the emptying hides nothing: the file
//!   then holds that line alone, short of the count by what was cut. A record that held no byte when it
//!   was emptied tells nothing. Where the file was renamed away or replaced under its name, the
//!   descriptor still reads the old file and reads no file under the name, so the emptying of a new file
//!   under the name is missed. The
//!   supervisor's agent asks ahead of each of its
//!   turns (ERASED-ON-RESET of `agent`); nothing of the answer reaches a start.
//!
//! The record is written with no sync: it is what an operator and a starter read of a running supervisor.
//! A start is turned down by the form of the file under either name, and it reads no history of the
//! record: of its record the supervisor reads the first bytes, [`HEAD`]
//! of them at most, at its open, to hold the file to a record's form (RECORD-TOLD), the last
//! byte, once, at its open, to tell a line that was cut (`unterminated`), and the file's length, there and
//! ahead of its agent's turns (EMPTYING-TOLD). What the first line's fields hold is judged for its form
//! and kept by nothing: no start, end, label or time of an earlier line decides what a start does. Each `at_us` is a reading of the boot clock of the boot that
//! wrote its line, and the core numbers a volume's incarnations within a boot. The file outlives a boot and
//! holds no mark between two boots' lines, so the times and the incarnations of two lines compare only
//! where both lines are of one boot. The record grows by its lines until a reset of the state directory
//! empties it in place, and the open file with it ([`reset_files`], [`emptied_in_place`]); no other code of
//! the tree truncates or removes either.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use super::super::behind_open::first_bytes;
use super::super::canonical_number;
use super::super::held_directory::HeldDirectory;
use super::super::mappings::{Mappings, STAGING_SUFFIX};
use super::super::tool::{Word, raw};
use super::child::LINE_BYTES;
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase, Withdrawal};
use crate::host::incarnation::OPEN;
use crate::host::link::Incarnation;
use crate::net::ownership::Shard;
use crate::version::DIGEST;

/// The name of the supervisor's record in the state directory.
pub const RECORD_NAME: &str = "supervisor";
/// The name of the open file in the state directory.
pub const OPEN_NAME: &str = "open";

/// The kinds of a record's line, each by the word its lines open with: the one list of them. The writer
/// holds each line's word to it ([`Record::append`]) and [`a_record`] reads a first line against it, so
/// a kind that the writer gains is one that the rule passes (RECORD-TOLD).
const KINDS: [&str; 6] = ["start", "status", "counts", "end", "line", "cut"];

/// The three fields every line carries behind its kind, each by its name with the least value the
/// writer prints for it: a volume of one digit, the first incarnation and the boot clock's zero.
/// [`head`] reads a line's three words by the names, and the rule that tells a record completes a part
/// of a first line by the values (RECORD-TOLD).
const LEAST: [(&str, &str); 3] = [("volume=", "vol-0"), ("incarnation=", "1"), ("at_us=", "0")];

/// The most bytes a record's line holds through its three fields and the space behind them: a kind's
/// word of six letters, a volume's name of 21 bytes, two numbers of 20 digits each, the three fields'
/// names and four spaces. It bounds the read that tells a record (RECORD-TOLD).
const HEAD: usize = 96;

/// The words of the exit labels, each with the label it names: `none` for a volume with no last end and for
/// an unlabeled end, and the ten labels of the closed set (ONE-SPELLING).
pub const LABELS: [(&str, Option<Ended>); 11] = [
    ("none", None),
    ("stopped", Some(Ended::Stopped)),
    ("rerun", Some(Ended::Rerun)),
    ("held", Some(Ended::Held)),
    ("deposed", Some(Ended::Deposed)),
    ("retire", Some(Ended::Retire)),
    ("refused", Some(Ended::Refused)),
    ("retired", Some(Ended::Retired)),
    ("fault", Some(Ended::Fault)),
    ("role-changed", Some(Ended::RoleChanged)),
    ("takeover", Some(Ended::Takeover)),
];

/// The word of [`LABELS`] that names `label`.
pub fn word(label: Option<Ended>) -> &'static str {
    let listed = LABELS.iter().find(|(_, named)| *named == label);
    listed.map_or("none", |(word, _)| word)
}

/// Whether `word` matches `[a-z-]+`, the form of a label's word (ONE-SPELLING).
pub(super) fn label_form(word: &str) -> bool {
    let letters = |byte: u8| byte.is_ascii_lowercase() || byte == b'-';
    !word.is_empty() && word.bytes().all(letters)
}

pub const TAKEOVERS: [(&str, bool); 2] = [("settled", false), ("unsettled", true)];

pub fn takeover_word(unsettled: bool) -> &'static str {
    TAKEOVERS[usize::from(unsettled)].0
}

/// How a wait through a child's descriptor read its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// The child exited with this code.
    Exit(i32),
    /// A signal of this number ended the child.
    Signal(i32),
}

impl fmt::Display for Waited {
    /// The field of an `end` line that states the wait: `exit=<code>` or `signal=<number>`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exit(code) => write!(f, "exit={code}"),
            Self::Signal(signal) => write!(f, "signal={signal}"),
        }
    }
}

/// The supervisor's record and the open file of one state directory (ONE-SUPERVISOR).
#[derive(Debug)]
pub(super) struct Record {
    /// The record's file, open for appending.
    file: File,
    /// The state directory, held by its descriptor (HELD-STATE).
    state: HeldDirectory,
    /// A readable descriptor of the state directory, with the supervisor's lock on it (ONE-SUPERVISOR).
    _locked: File,
    volume: VolumeId,
    /// Whether the file ends in a part of a line: the last write took a part of its line, or the file
    /// ended in one at the open (LINES-WHOLE).
    torn: bool,
    /// The length this record's own appends left the file at (EMPTYING-TOLD).
    end: u64,
}

impl Record {
    /// The record of `state` for the supervisor of `volume`, under an exclusive lock on the state directory
    /// that this value holds for its life (ONE-SUPERVISOR), with the record's file created where it is
    /// absent (HELD-STATE); or `None` where another process holds that lock, a supervisor of the same
    /// directory, in which case nothing is made. Under the lock the open file, where it stands, and then
    /// the record's file are each held to its form (RECORD-TOLD): the open file ahead of the
    /// record's create, and the record ahead of its first append, so over a file under either name that
    /// this build does not recognize
    /// the open ends with an error that names the entry, and has made and changed nothing.
    ///
    /// # Errors
    ///
    /// The error of the directory's two opens and of the lock, other than that another process holds it;
    /// for an open file that stands, each refusal of `HeldDirectory::regular_placed`, as for a link, a
    /// directory or a FIFO at that name, in a text that names the entry, the error of its read, and
    /// `InvalidData` for an open file that has not an open file's form; the error of the create, other
    /// than for an entry that stands; each
    /// refusal of `HeldDirectory::regular_placed`, as for a link, a directory or a FIFO at the record's
    /// name; `InvalidData` for a record whose file has more than one link; the error of the record's read
    /// and `InvalidData` for a file at the record's name whose first line has not a record's form; the error of
    /// [`appending`]; and the error of [`unterminated`].
    pub(super) fn open(state: &Path, volume: VolumeId) -> io::Result<Option<Self>> {
        let state = HeldDirectory::open(state)?;
        let locked = state.readable()?;
        match locked.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        }
        let other = |name: &str| {
            let other = format!(
                "the entry {name:?} of the state directory is no file of a supervisor by its first line, \
                 and a start appends to and replaces its own files alone; nothing is made or changed"
            );
            io::Error::new(io::ErrorKind::InvalidData, other)
        };
        // RECORD-TOLD: the open file is judged ahead of the record's create, so a start that turns back
        // over it has made no record.
        match state.regular_placed(OsStr::new(OPEN_NAME), false) {
            Ok(open)
                if an_open_file(&open).map_err(|error| {
                    let unread = format!("the entry {OPEN_NAME:?} of the state directory: {error}");
                    io::Error::new(error.kind(), unread)
                })? => {}
            Ok(_) => return Err(other(OPEN_NAME)),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let unopened = format!("the entry {OPEN_NAME:?} of the state directory: {error}");
                return Err(io::Error::new(error.kind(), unopened));
            }
        }
        let name = OsStr::new(RECORD_NAME);
        // The record is made only where none stands, by a create that fails where an entry stands by then.
        let create = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        match state.entry(name, create, 0o600) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        let file = state.regular_placed(name, true)?;
        // The record is appended to in place, so a second name of its file would take its lines.
        if file.metadata()?.nlink() != 1 {
            let linked = "the supervisor's record has more than one link";
            return Err(io::Error::new(io::ErrorKind::InvalidData, linked));
        }
        if !a_record(&file)? {
            return Err(other(RECORD_NAME));
        }
        appending(&file)?;
        let torn = unterminated(&file)?;
        let end = file.metadata()?.len();
        Ok(Some(Self {
            file,
            state,
            _locked: locked,
            volume,
            torn,
            end,
        }))
    }

    /// Whether another hand cut the record's file since the last call, or since the open: the file is
    /// shorter than this record's own appends left it (EMPTYING-TOLD). The answer is given once: the call
    /// takes the length it read as what the appends left. A length that cannot be read answers false.
    pub(super) fn emptied(&mut self) -> bool {
        let Ok(read) = self.file.metadata() else {
            return false;
        };
        let cut = read.len() < self.end;
        if cut {
            self.end = read.len();
        }
        cut
    }

    /// Appends one line of `kind` for `incarnation` at `at_us`, with `fields` behind the three every line
    /// carries (LINES-WHOLE). Each line feed and carriage return of `fields` is written as a space, so a
    /// line holds one line.
    ///
    /// # Panics
    ///
    /// Where `kind` is no word of [`KINDS`]: each caller is a method of this type that names a listed
    /// kind, and a line of another word would open a record that the next start refuses (RECORD-TOLD).
    ///
    /// # Errors
    ///
    /// The error of the write, which took nothing, or `WriteZero` for a write that took a part of the line
    /// or none of it.
    fn append(
        &mut self,
        kind: &str,
        incarnation: Incarnation,
        at_us: u64,
        fields: &[u8],
    ) -> io::Result<()> {
        assert!(KINDS.contains(&kind), "the kind {kind:?} is not listed");
        let (volume, incarnation) = (self.volume.as_str(), incarnation.get());
        let mut line = Vec::with_capacity(96 + fields.len());
        if self.torn {
            line.extend_from_slice(b"\r\n");
        }
        write!(
            line,
            "{kind} volume={volume} incarnation={incarnation} at_us={at_us} "
        )?;
        line.extend(fields.iter().map(|byte| match byte {
            b'\n' | b'\r' => b' ',
            byte => *byte,
        }));
        line.push(b'\n');
        let written = self.file.write(&line);
        // EMPTYING-TOLD: the length is kept by what each write took.
        self.end += written.as_ref().map_or(0, |taken| *taken as u64);
        match written {
            Ok(taken) if taken == line.len() => {
                self.torn = false;
                Ok(())
            }
            Ok(0) => Err(io::ErrorKind::WriteZero.into()),
            Ok(_) => {
                self.torn = true;
                Err(io::ErrorKind::WriteZero.into())
            }
            Err(error) => Err(error),
        }
    }

    /// The `start` line of the child `pid` the shell started as `incarnation` with `command`, whose process
    /// started in the clock tick `started` and ran the image of the SHA-256 `image` when the shell read it,
    /// `None` where the shell took no digest of that image inside its bound.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn started(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        (pid, started, image): (u32, Option<u64>, Option<[u8; 32]>),
        command: &[OsString],
    ) -> io::Result<()> {
        let started = started.map_or_else(|| "none".to_owned(), |tick| tick.to_string());
        let image = image.map_or_else(
            || "unread".to_owned(),
            |digest| digest.iter().map(|byte| format!("{byte:02x}")).collect(),
        );
        let mut fields =
            format!("pid={pid} started={started} {DIGEST}{image} command=").into_bytes();
        for (at, word) in command.iter().enumerate() {
            if at > 0 {
                fields.push(b' ');
            }
            fields.extend_from_slice(word.as_bytes());
        }
        self.append("start", incarnation, at_us, &fields)
    }

    /// The `status` line of a status of the child of `incarnation` in `phase`, with the withdrawal label
    /// `withdrawal` of its own volume entry, which the line carries for the phase `Withdrawn` alone.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn status(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        (phase, withdrawal): (Phase, Option<Withdrawal>),
        shard: Option<Shard>,
    ) -> io::Result<()> {
        let mut fields = match withdrawal {
            Some(label) if phase == Phase::Withdrawn => {
                format!("phase={phase:?} withdrawal={label:?}")
            }
            _ => format!("phase={phase:?}"),
        };
        if let Some(shard) = shard {
            fields.push_str(&format!(" shard={}", shard.get()));
        }
        self.append("status", incarnation, at_us, fields.as_bytes())
    }

    pub(super) fn counts(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        reports_late: Option<u32>,
        shard: Option<Shard>,
    ) -> io::Result<()> {
        let late = reports_late.map_or_else(|| "none".to_owned(), |late| late.to_string());
        let mut fields = format!("reports_late={late}");
        if let Some(shard) = shard {
            fields.push_str(&format!(" shard={}", shard.get()));
        }
        self.append("counts", incarnation, at_us, fields.as_bytes())
    }

    /// The `end` line of the child of `incarnation`, whose wait returned `waited` at `at_us`, under `label`.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn ended(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        waited: Waited,
        label: Option<Ended>,
    ) -> io::Result<()> {
        let fields = format!("{waited} label={}", word(label));
        self.append("end", incarnation, at_us, fields.as_bytes())
    }

    /// The `line` line of `text`, a line of the standard output of the child of `incarnation` that is no open
    /// line, without its line feed.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn line(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        text: &[u8],
    ) -> io::Result<()> {
        let mut fields = b"text=".to_vec();
        fields.extend_from_slice(text);
        self.append("line", incarnation, at_us, &fields)
    }

    /// The `cut` line of the child of `incarnation`: behind its end the shell stopped reading its standard
    /// output at its take's bound of `bound` bytes and had not read the stream's end.
    ///
    /// # Errors
    ///
    /// As [`append`](Self::append).
    pub(super) fn cut(
        &mut self,
        incarnation: Incarnation,
        at_us: u64,
        bound: usize,
    ) -> io::Result<()> {
        let fields = format!("bound={bound}");
        self.append("cut", incarnation, at_us, fields.as_bytes())
    }

    /// Replaces the open file with `line`, an open line of the child without its line feed (OPEN-WHOLE). An
    /// entry at the open file's staging name is one an earlier replacement of this record's one writer left
    /// ahead of its rename, and is removed first.
    ///
    /// # Errors
    ///
    /// The error of that removal, other than for a name that links nothing, and of the record write.
    pub(super) fn opened(&mut self, line: &[u8]) -> io::Result<()> {
        let mut whole = line.to_vec();
        whole.push(b'\n');
        replaced(&self.state, OsStr::new(OPEN_NAME), &whole)
    }

    /// The state directory the record holds (HELD-STATE): the directory whose lock this supervisor took, in
    /// which the shell's one read takes the owner lock.
    pub(super) fn state(&self) -> &HeldDirectory {
        &self.state
    }
}

/// Replaces the entry `name` of the state directory `state` with `whole` through the record writer's staged
/// rename (`Mappings::write_private_in`), so a reader finds the earlier bytes or the new ones, whole. An
/// entry at the name's staging name is one an earlier replacement of the entry's one writer left ahead of
/// its rename, and is removed first.
///
/// # Errors
///
/// The error of that removal, other than for a name that links nothing, and of the record write.
pub(super) fn replaced(state: &HeldDirectory, name: &OsStr, whole: &[u8]) -> io::Result<()> {
    let mut staging = name.to_owned();
    staging.push(STAGING_SUFFIX);
    match state.unlink(&staging) {
        Ok(()) => {}
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Mappings::write_private_in(state, name, whole)
}

/// Whether `file`, the record under its supervisor's lock, ends in a part of a line: it holds bytes and the
/// last of them is no line feed. A file that is emptied between the read of its length and the read of that
/// byte ends in none.
///
/// # Errors
///
/// The error of the read of the file's length or of its last byte.
fn unterminated(file: &File) -> io::Result<bool> {
    let Some(last) = file.metadata()?.len().checked_sub(1) else {
        return Ok(false);
    };
    let mut byte = [0];
    let read = file.read_at(&mut byte, last)?;
    Ok(read == 1 && byte[0] != b'\n')
}

/// The three fields every line carries behind its kind, as [`Record::append`] prints them.
pub(super) struct Head {
    pub(super) volume: VolumeId,
    pub(super) incarnation: Incarnation,
    pub(super) at_us: u64,
}

/// The head of a line from the three words behind its kind: `volume=` with a volume's name,
/// `incarnation=` with an incarnation and `at_us=` with a time, each as the writer prints it
/// ([`Record::append`]): the name in its one form (`VolumeId::new`), and each number in the digits that
/// print it, with no sign and no zero ahead of another digit (`canonical_number`), the incarnation
/// above zero (`Incarnation::new`). It is the one reading of the three fields: the reader takes each
/// line's head by it (WHOLE-LINES-ONLY of `reader`), and the rule that tells a record holds a first line
/// to it (RECORD-TOLD).
pub(super) fn head<'l>(words: &mut impl Iterator<Item = &'l [u8]>) -> Option<Head> {
    let mut value = |field: usize| words.next()?.strip_prefix(LEAST[field].0.as_bytes());
    let volume = VolumeId::new(std::str::from_utf8(value(0)?).ok()?)?;
    let incarnation = Incarnation::new(canonical_number(value(1)?)?)?;
    let at_us = canonical_number(value(2)?)?;
    Some(Head {
        volume,
        incarnation,
        at_us,
    })
}

/// Whether `line` is a record's first line (RECORD-TOLD): the bytes of a first line less the carriage
/// returns that close a part, and `whole` where a line feed ends it with no carriage return ahead.
///
/// A line whose three fields stand whole, which is one with a space behind the third, is a record's
/// where its first word is a kind of [`KINDS`] and [`head`] reads the three. A `whole` line is a
/// record's in no other way. Any other line is a part, and a record's where a line of the writer begins
/// with it: its first word is a kind, or begins one where the line holds no space; each field that a
/// space closes stands whole; and the field the line ends in is a beginning of that field. [`head`]
/// judges the part as well, over the line that completes it by the least value of each field
/// ([`LEAST`]): a part that begins a field's name with its least value is completed to that, any other
/// part stands as the field itself, and each field behind the part takes its least value. That judges
/// each part rightly, since a beginning of a number that the writer prints is such a number itself,
/// and a beginning of a volume's name that is longer than `vol-` is such a name itself.
fn begins(line: &[u8], whole: bool) -> bool {
    let mut words = line.splitn(5, |byte| *byte == b' ');
    let kind = words.next().unwrap_or_default();
    let words: Vec<&[u8]> = words.collect();
    let listed = KINDS.iter().any(|listed| listed.as_bytes() == kind);
    // A space stands behind the third field, so the three stand whole.
    if words.len() == 4 {
        return listed && head(&mut words.into_iter()).is_some();
    }
    if whole {
        return false;
    }
    // A line of no space is one word, which begins a kind.
    let Some((part, closed)) = words.split_last() else {
        return KINDS.iter().any(|kind| kind.as_bytes().starts_with(line));
    };
    let least = |field: &(&str, &str)| [field.0, field.1].concat().into_bytes();
    let last = least(&LEAST[closed.len()]);
    let last = if last.starts_with(part) {
        last
    } else {
        part.to_vec()
    };
    let completed: Vec<Vec<u8>> = (closed.iter().map(|word| word.to_vec()))
        .chain([last])
        .chain(LEAST[words.len()..].iter().map(least))
        .collect();
    listed && head(&mut completed.iter().map(Vec::as_slice)).is_some()
}

/// Whether `file`, which stands under the record's name, has a record's form by its first line
/// (RECORD-TOLD): it holds no byte, its first byte is zero, or its first line, the bytes of the read up
/// to their first line feed or all of them where they hold none, is a record's ([`begins`]). Less the
/// carriage returns it ends in, which close a part, that line is a line of the writer through its three
/// fields or a beginning of one; and where a line feed ends it with no carriage return ahead, it holds
/// the kind and the three fields whole, as the one line feed that a supervisor writes behind no
/// carriage return stands behind a whole line. The read takes [`HEAD`] bytes, which hold the three
/// fields of every line.
///
/// # Errors
///
/// The error of the read.
fn a_record(file: &File) -> io::Result<bool> {
    let head = first_bytes(file, HEAD)?;
    if head.first().is_none_or(|first| *first == 0) {
        return Ok(true);
    }
    let feed = head.iter().position(|byte| *byte == b'\n');
    let first = &head[..feed.unwrap_or(head.len())];
    let mut line = first;
    while let [part @ .., b'\r'] = line {
        line = part;
    }
    Ok(begins(line, feed.is_some() && line.len() == first.len()))
}

/// Whether `file`, which stands under the open file's name, has an open file's form (RECORD-TOLD): it
/// holds no byte, as behind a reset, or it is one line as the shell writes it (OPEN-WHOLE): it begins
/// with the open line's tag, is no longer than the line's bound and its line feed, and holds one line
/// feed, its last byte. The read takes a byte more than such a file holds, so it reads a supervisor's
/// open file whole and tells a longer file by that byte.
///
/// # Errors
///
/// The error of the read.
fn an_open_file(file: &File) -> io::Result<bool> {
    let head = first_bytes(file, LINE_BYTES + 2)?;
    let feed = head.iter().position(|byte| *byte == b'\n');
    let line = head.len() <= LINE_BYTES + 1 && feed.is_some_and(|feed| feed + 1 == head.len());
    Ok(head.is_empty() || head.starts_with(OPEN.as_bytes()) && line)
}

/// Sets `file`, the record's descriptor as [`HeldDirectory::regular_placed`] opened it, to append: each write
/// then goes to the file's end as it stands at that write (LINES-WHOLE), also behind a reset that emptied the
/// file in place. The one `fcntl` sets the status
/// flags to `O_APPEND` alone, which takes away the `O_NONBLOCK` that open leaves, a flag a regular file does
/// not read.
///
/// # Errors
///
/// The `fcntl` error.
fn appending(file: &File) -> io::Result<()> {
    let words = [
        Word::from(file.as_raw_fd()),
        Word::from(libc::F_SETFL),
        Word::from(libc::O_APPEND),
        0,
        0,
        0,
    ];
    // SAFETY: `file` is a descriptor the caller holds open across the call; `F_SETFL` takes the flags by
    // value and touches no memory.
    kept_threads::descriptor::wrapped("fcntl", || unsafe { raw(libc::SYS_fcntl, words) })
}

/// The two record files of the state directory `state` that stand, each opened for writing, for a reset to
/// empty behind its removals: the supervisor's record and the open file. Each name is read through the held
/// directory with no link followed and opened as a start opens it, pinned, regular and on the state
/// directory's own mount (`HeldDirectory::regular_placed`, HELD-STATE): a file of another directory that
/// is mounted at one of the two names is refused ahead of the look at its form, whatever its first
/// line, so a reset empties no file that stands on another mount. `kept` names the files a reset keeps,
/// by device and inode, each with
/// the words a refusal names it by. The device, the inode and the link count are those of the opened file,
/// which is the file [`emptied_in_place`] empties, and the first bytes that hold a file to its form
/// are read through the same descriptor (RECORD-TOLD). Both names are judged ahead of the
/// return, so a reset that is refused over one of them has emptied neither. The caller's command took
/// the owner lock ahead of this look, and that lock's sweep can have removed a staging entry of the
/// state directory, so the refusal of a first line, and of a read that fails, says of the store that
/// nothing of it is removed, and of the two files that neither is emptied.
///
/// A reset takes and reads no lock of a supervisor: that lock is the state directory's (ONE-SUPERVISOR),
/// and a reset runs under the owner lock, which an owner holds for its whole run. So a reset runs with no
/// supervisor over the directory, or between two children of one that runs. Such a supervisor's agent
/// reads the emptying of the record that these files are opened for as the reset's sign (EMPTYING-TOLD):
/// a reset that left the record's bytes as they stood would leave that agent sealing the statuses of the
/// store it erased.
///
/// # Errors
///
/// As text for the caller's operator, with no file emptied: an entry under one of the two names that cannot
/// be read or opened, that is no regular file, that stands on another mount than the state directory,
/// that is a file of `kept` under another name, that has
/// more than one link, since a second name of a file that is emptied in place would lose its bytes, or
/// that this build does not recognize by its first line, since a reset empties records alone.
pub(crate) fn reset_files(
    state: &HeldDirectory,
    kept: &[((u64, u64), &str)],
) -> Result<Vec<(&'static str, File)>, String> {
    type Told = fn(&File) -> io::Result<bool>;
    let files: [(&str, Told); 2] = [(RECORD_NAME, a_record), (OPEN_NAME, an_open_file)];
    let mut records = Vec::new();
    for (name, told) in files {
        let unread = |error: io::Error| {
            format!(
                "supervisor's records: the entry {name:?} cannot be read; nothing of the store is removed and \
                 neither file is emptied: {error}"
            )
        };
        let entry = match state.link_metadata(name.as_ref()) {
            Ok(entry) => entry,
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(unread(error)),
        };
        if !entry.file_type().is_file() {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory is no regular file, and a \
                 reset empties records alone; nothing is removed"
            ));
        }
        // RECORD-TOLD, HELD-STATE: the look a start has. A file that is mounted at the name is another
        // directory's, and a reset changes a supervisor's file of this directory alone.
        let file = state.regular_placed(name.as_ref(), true).map_err(|error| {
            format!(
                "supervisor's records: the entry {name:?} does not open, and nothing is removed: {error}"
            )
        })?;
        let opened = file.metadata().map_err(unread)?;
        let numbers = (opened.dev(), opened.ino());
        if let Some((_, what)) = kept.iter().find(|(file, _)| *file == numbers) {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory is {what} under another name, \
                 which a reset keeps; nothing is removed"
            ));
        }
        if opened.nlink() != 1 {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory has more than one link, and \
                 a reset empties it in place; nothing is removed"
            ));
        }
        if !told(&file).map_err(unread)? {
            return Err(format!(
                "supervisor's records: the entry {name:?} of the state directory is no file of a supervisor \
                 by its first line, and a reset empties records alone; nothing of the store is removed and \
                 neither file is emptied"
            ));
        }
        records.push((name, file));
    }
    Ok(records)
}

/// Empties each file of `records`, which [`reset_files`] opened, in place: the file keeps its name and its
/// inode. A supervisor that runs across the reset writes its next line at the record's new end, since its
/// descriptor appends, and replaces the open file whole at its child's next open line. Where the record
/// ended in a part of a line ahead of the reset, that supervisor's next line follows a carriage return and a
/// line feed at the file's start, which a reader passes over (LINES-WHOLE). The emptying of the record is
/// the reset's sign to that supervisor's agent, which reads the record's length ahead of each of its turns
/// and drops the statuses it holds of the volume where the record is shorter than its supervisor's
/// appends left it (EMPTYING-TOLD, ERASED-ON-RESET of `agent`). A reset empties the record behind the
/// store's removals, so a turn that reads the sign reads it of a store that is gone.
///
/// # Errors
///
/// As text for the caller's operator: the first file that did not empty, with the files behind it as they
/// stood, which a further reset empties.
pub(crate) fn emptied_in_place(records: Vec<(&'static str, File)>) -> Result<(), String> {
    for (name, file) in records {
        file.set_len(0).map_err(|error| {
            format!("supervisor's records: the entry {name:?} was not emptied: {error}")
        })?;
    }
    Ok(())
}
