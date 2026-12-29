//! The lab build's words `supervise`, `status` and `launch`: the supervisor of one volume's owner, the read of
//! its record, and the read of three executables' digests beside that record. Each is a thin caller of the
//! supervisor's shell and of its reader (`kestrike::bind::supervise`).
//! `supervise` opens no device and starts `run` as its child; `status` and `launch` read the supervisor's
//! record and open no device. None takes the owner lock.
//!
//! - `supervise --config FILE`, the command of one unit a volume (`kestrike-owner@.service`): it loads the
//!   configuration through the admission the lab's other words pass (`lab_provision`), which holds the
//!   state directory private to its user, reads the volume the state directory's mappings record, makes
//!   the handoff in front of standard error, installs the stop guard and runs the shell over this
//!   executable's word `run`, under the shell's policy. The shell starts each incarnation as
//!   `run --config FILE --incarnation N --ended LABEL --takeover STATE --status-fd D`, with the label of
//!   the last end this supervision read, `none` for its first child, by the one table of the labels' words,
//!   and the number under which the shell leaves the write end of that child's status pipe open, and reads
//!   each end against the table of the statuses of `run` (`run::exited`). The volume's status cell is this
//!   process's own: the shell publishes each status of the running child to it and hands a final status
//!   over to it, and no host agent of this tree takes from it. Every end is followed by the next start,
//!   behind the policy's backoff, or with no wait behind a planned end of a run of 50 s or longer, but two: a
//!   refusal of the child's command line, configuration, key file or a value of its start, and the end of
//!   its store cycle. Behind either the supervision ends with the child's status, and the next start is an
//!   operator's. A child runs the executable that stands at this executable's path at that start. The shell
//!   opens the state directory by its path once, behind the admission: a directory that the same user or
//!   root exchanges between the two is not seen, as for the owner lock of the lab's other words.
//! - `status --config FILE`: it loads the configuration as `supervise` does and prints, from the
//!   supervisor's record, the newest start with its latest phase, the newest end with the withdrawal label
//!   of the last tenure that withdrew ahead of it, and the lines of another tag that the newest start's
//!   child printed, the newest sixteen. A `run` this supervisor started prints the copy of its last line
//!   among them, under the tag `ended `: the line that names its end, as the unit's journal holds it. Where
//!   a later start stands behind the newest end, `status` prints that end's copy behind the `end` line,
//!   under the end's incarnation. It takes no lock, so it reads while a supervisor runs and
//!   while an owner is parked.
//! - `launch --config FILE`: it loads the configuration as `status` does and prints three lines on standard
//!   output, each with a SHA-256 as 64 lowercase hexadecimal digits behind `executable-sha256=`, or with
//!   `unread` there and `cause=` and the cause behind it:
//!   - `answering`: the executable that answers the word, read from this process's own image, the
//!     kernel's link `/proc/self/exe`;
//!   - `newest-start`: the newest complete start in the part of the record that the word examined, with its
//!     volume, its incarnation and its process ID, and the digest that start's line states. The examined
//!     part is the whole record or, of a record longer than 16 MiB, what stands behind the first line feed
//!     of its last 16 MiB: the reader passes over the first line of a tail that begins behind the record's
//!     first byte, a whole line among them. The digest is the SHA-256 of the bytes the supervisor read from
//!     the file the child's process executed when the supervisor's helper thread opened it, which is the
//!     program that supervisor started only where that program had not replaced itself by a further exec
//!     ahead of the open. `unread` where the record cannot be read, where no complete start stands in the
//!     examined part, as for an empty record and for one whose starts all stand ahead of that part, or
//!     where the newest `start` line states no digest: a line of a build before the field, and one whose
//!     supervisor took no digest inside its bound. Where that start's command names its program by one
//!     reading, the line ends with ` program=` and the program's path, in the third line's spelling: the
//!     path that start's supervisor started its child from, which it read once, at its own start, and
//!     starts each later child from. A line feed or a carriage return of that path reads as a blank, as
//!     the record holds it. A command names its program so where it holds the words ` run
//!     --config ` once, behind a program: the record writes a blank between two words and inside a word
//!     alike, so a command that holds them twice, as one whose program's path holds them, gives no
//!     `program=`. The third line reads this invocation's path. Where the two paths differ, as behind a
//!     link that was switched under a running supervisor and for a word started by another path, the
//!     third line's digest is of a file that this supervisor starts no child from;
//!   - `would-start`: a read of the file at the path the kernel names for this invocation's executable,
//!     at this lookup, with that path behind `path=` to the line's end.
//!     The entry at the path is pinned with no open for data, and only where the pin shows a regular file
//!     is that same file opened and read (`file_sha256` of the supervisor's module): a device, a FIFO, a
//!     directory or a link at the path reads `unread` and is opened for no data. The line says what
//!     stands at that path at the lookup. It says nothing of the path that a supervisor which already runs
//!     holds, which that supervisor read once at its own start, and it promises nothing behind a later
//!     rename. The word looks up the literal path the kernel names. Where the executable's file was
//!     replaced, that name ends ` (deleted)`, and the line reads `unread` where no readable regular file
//!     stands at that literal name; a file that is so named is read. Equal digests on two lines do not
//!     show one file: two files of the same bytes read alike.
//!
//!   Each of the three is one line, whatever bytes the path and a cause hold. The path is printed in the
//!   spelling of `escape_ascii`, the one the binder's lines name a state directory by
//!   (`kestrike::bind::escaped_path`): a byte of printable ASCII stands as itself, but for the backslash,
//!   the single and the double quote, which stand behind a backslash; a tab, a carriage return and a line
//!   feed read `\t`, `\r` and `\n`; and every other byte reads `\x` and its two lowercase hexadecimal
//!   digits. A reader takes the text behind the line's first ` path=`, and behind the second line's first
//!   ` program=`, to the line's end and turns each
//!   such escape back into its byte, so two different paths never print alike. A cause is the word's own
//!   text, with an error's text behind it where it names one; each line feed and carriage return of it is
//!   printed as a space. The one cause that stands ahead of a path, on the second line and on the third,
//!   is the word's own text and holds no ` path=` and no ` program=`; a third line whose cause opens with
//!   `this executable's path:` holds that cause to its end
//!   and no path, since the lookup gave none.
//!
//!   The word takes no lock, makes no entry and no record, opens no device and constructs no gate, so it
//!   answers beside a running supervisor, and it reads no process but itself. It opens no file for writing
//!   and writes to its two inherited output streams alone, the lab line and its refusals to standard error
//!   and its three lines to standard output, so it leaves the record's bytes as they stood where neither
//!   stream is directed into the record or into another file it reads. It needs what `status` needs, a
//!   configuration and places that the lab's admission passes (`lab_provision`). The admission opens, reads
//!   and parses the configuration's file, a regular file of its user or of root that no group and no other
//!   user may access, in a directory private to its user. It walks the state directory by its metadata,
//!   holds it private to its user and opens it as a directory. That directory's store may be absent; where
//!   an entry stands at its name, it is opened as a directory through the state directory, with no link
//!   followed. Of the key file's place the admission checks the file's directory, private to its user,
//!   the file's own name and its staging name by their metadata alone, with no byte of a key read and with
//!   no need for the key file to exist. The admission reads the kernel's process files, the table of
//!   mounts and the overflow user ID among them. For three digests the word needs a readable image of its
//!   own, a readable file at its path and a readable record. The first line is the digest of the lab
//!   executable that answered. It is the running supervisor's own digest only where that supervisor was
//!   started from the same file and the file was not replaced since, and the word shows neither. A digest
//!   is printed only for the thing it was read from.
//!
//! The statuses of `supervise`, one table: [`STOPPED`] for a stop request that was carried out, with no child
//! left; [`FAILED`] for a supervision that ended short, a second supervisor of one state directory among
//! them; [`REFUSED`] for a command line or a configuration that is refused, ahead of the supervisor's lock,
//! and behind a child that ended with the status of a refusal; and [`CYCLE`] behind a child whose store
//! cycle ended. The unit restarts the supervisor behind every status but [`REFUSED`] and [`CYCLE`]. `status`
//! ends with [`STOPPED`] where it read the record, whether or not its standard output took the lines,
//! with [`FAILED`] where the record cannot be read, and with [`REFUSED`] as `supervise` does. `launch` ends
//! with [`STOPPED`] only where it read all three digests and its standard output took the lines, with
//! [`FAILED`] where one of the three reads `unread`, an examined part of the record with no complete start
//! among them, and also where its standard output refused the lines, which it then says on standard error,
//! and with [`REFUSED`] as `supervise` does.
//!
//! What the calling process owes the shell (the text of the shell's `supervise`), and how this word holds
//! each:
//!
//! - The call stands on the process's first thread: `main` calls the word there and runs on to the
//!   process's end, so the signal the kernel sends a child at its starter's end is sent at this process's
//!   end.
//! - The process sets no action of `SIGCHLD` and starts no child but through the shell: the binary's entry
//!   sets the three write signals, this word the stop guard's `SIGTERM`, and no code of the binary another.
//!   A starter that hands the process `SIGCHLD` ignored breaks the duty from outside: the word does not read
//!   the action it inherits.
//! - The shell's lines go to a handoff in front of standard error (`kestrike::native::Handoff`), which
//!   takes a line whole or refuses it without a wait: a reader that stops reading standard error holds no
//!   turn of the shell. A line the handoff refuses is dropped and changes no status.
//! - Behind an error of the shell the word prints the error, ends with [`FAILED`] and calls the shell no
//!   second time. The process's end then sends a child that still stands its `SIGTERM`.
//!
//! What the supervisor sees of an owner that does not end. The policy's bounds cover a restart: the time an
//! incarnation runs behind its last status, the backoff and the next start up to its first status. A child
//! that runs is no end, whatever it publishes, and the supervisor starts nothing beside it. So a `run` that
//! keeps its process is waited on until the unit's stop time ends both, and an owner that parks is waited on
//! for the park's life. A park that publishes no parked status behind its `Starting` status leaves that
//! status as its last: this wait passes the host agent's restart grace, the agent reads the process silent,
//! and the host's standby may be nominated. The policy names no such wait, and this word adds none.
//!
//! What an operator reads of such a child: `status` shows the newest start with the phase of its last
//! status, no later end, and the lines that child printed, a parked restart's request among them; a line
//! of an earlier start is not shown behind a later one, but for the copy of the last line of the newest
//! end's child. A restart's refusal that recurs on every start
//! parks every child the same way. On this tree a child killed inside a fresh first acquisition leaves such
//! records: one killed between its acknowledged bump and its Acquire leaves a reservation nobody holds,
//! over which each later restart refuses with no flip (NO-HOLDER-HOLD of the restart sequence), and one
//! killed behind the rename of its refusal marker leaves a retained refusal that each later start reads.
//! `status` tells none of these apart beyond the phase and the kept lines, and it does not show the two
//! signatures of a predecessor's late landing. A header mismatch at a first extent under another key's
//! record is answered as missing and counts among the read defects of the owner's report entry
//! (`entries.read_defects`), on whose rise the alarm row `read-defect` fires; a fingerprint's collision
//! raises the same count, so the count names the class and not the item. A first block header that a
//! restart finds damaged in a suffix is a hole, classed by where it lies and by no predecessor session: the
//! entry's retention account counts its suffix among those whose first hole is damage or ends their
//! unflushed tail, which a torn write raises as well.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use kestrike::bind::supervise::{
    Failed, POLICY, Program, Stopped, Supervision, file_sha256, newest, newest_start, supervise,
};
use kestrike::bind::{Host, Mappings, escaped_path};
use kestrike::failover::records::VolumeId;
use kestrike::failover::report::BuildIdentity;
use kestrike::host::config::Config;
use kestrike::host::lab::{LabStop, lab_provision};
use kestrike::host::link::StatusCell;
use kestrike::host::time_namespace::Source;
use kestrike::native::Handoff;

use crate::run::{Words, exited};

/// A stop request was carried out and no child is left; for `status`, the record was read and its lines
/// were handed to standard output; for `launch`, the three digests were read and printed.
pub(crate) const STOPPED: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The command line or the configuration is refused, with nothing locked or started; or a child ended with
/// the status of a refusal, and the supervisor started no next child.
pub(crate) const REFUSED: u8 = 2;
/// A child's store cycle ended: the supervisor started no next child, and the next start follows a reset.
pub(crate) const CYCLE: u8 = 9;

/// The three command lines this module answers.
const USAGE: &str = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                     kestrike-owner launch --config FILE";

/// Lines the handoff in front of standard error holds at a time: the shell says a line where a record
/// write, a start or a forward fails, and the word one line at its end.
const LINES: usize = 16;
/// The longest line the handoff takes, in bytes.
const LINE_BYTES: usize = 4096;
/// How long the word's end waits for the handoff's drain thread to write what it holds.
const DRAIN: Duration = Duration::from_secs(2);

/// Hands `line` to `err` as the command's word to its operator, whole in one call. A stream that refuses the
/// line changes no status.
fn said(err: &mut dyn Write, line: impl std::fmt::Display) {
    let _ = err.write_all(format!("kestrike-owner: {line}\n").as_bytes());
}

/// The process's own invocation, whose words behind its name are `words`: the status of `supervise`, of
/// `status` or of `launch`, or `None` where the first word is none of them. The binary's entry has set the
/// write signals ignored
/// ahead of it, so a write of the record at the file size limit fails as a write. `launch` prints through a
/// duplicate of the standard output's descriptor, whose write returns the error that the process's own
/// handle hides for a descriptor open for reading alone.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, rest) = words.split_first()?;
    let (mut out, mut err) = (io::stdout(), io::stderr());
    match word.to_str()? {
        "status" => Some(status(rest, &mut out, &mut err)),
        "supervise" => Some(own(rest, &mut err)),
        "launch" => {
            let out = out.as_fd().try_clone_to_owned().map(File::from);
            // The kernel's name of this process's executable, the text that `supervise` starts as each child.
            // Where the executable's file was replaced or removed it ends ` (deleted)`, which stays on it.
            Some(launch(rest, std::env::current_exe(), out, &mut err))
        }
        _ => None,
    }
}

/// `supervise` of the process's own invocation: the command line and the configuration are judged first,
/// with their refusals on `err`. The shell then runs over this executable, with its lines and the word's last
/// line on a handoff in front of the process's standard error, and under the guard of the process's SIGTERM,
/// which stands ahead of the first child and until the shell has returned and the handoff has ended.
pub(crate) fn own(words: &[OsString], err: &mut dyn Write) -> u8 {
    let (path, config) = match configured("supervise", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    let program = match std::env::current_exe() {
        Ok(program) => program,
        Err(error) => {
            said(
                err,
                format_args!("supervise: this executable's path: {error}"),
            );
            return FAILED;
        }
    };
    let duplicate = io::stderr().as_fd().try_clone_to_owned();
    let lines = duplicate
        .and_then(|own| Handoff::over(File::from(own), "supervisor-lines", LINES, LINE_BYTES));
    let lines = match lines {
        Ok(lines) => lines,
        Err(error) => {
            said(err, format_args!("supervise: standard error: {error}"));
            return FAILED;
        }
    };
    let stop = match LabStop::install() {
        Ok(stop) => stop,
        Err(error) => {
            said(&mut &lines, format_args!("supervise: SIGTERM: {error}"));
            let _ = lines.finish(DRAIN);
            return FAILED;
        }
    };
    let supervised = Supervise {
        program: &program,
        stop: stop.flag(),
        err: &mut &lines,
    };
    let status = supervised.run(&path, &config);
    // A line the drain thread has not written inside the bound is left to it, and changes no status.
    let _ = lines.finish(DRAIN);
    drop(stop);
    status
}

/// The configuration that the words `--config FILE` of `command` name, with its path, or the status of the
/// refusal behind the line that says so: the usage text for another command line, and for the file the
/// refusal of the loader or of the admission of its places, which `init`, `reset` and `run` pass as well.
fn configured(
    command: &str,
    words: &[OsString],
    err: &mut dyn Write,
) -> Result<(PathBuf, Config), u8> {
    let [flag, file] = words else {
        let _ = writeln!(err, "{USAGE}");
        return Err(REFUSED);
    };
    if flag != "--config" {
        let _ = writeln!(err, "{USAGE}");
        return Err(REFUSED);
    }
    let path = PathBuf::from(file);
    match lab_provision(&path, &Host::system()) {
        Ok((_, config)) => Ok((path, config)),
        Err(refused) => {
            let line = format_args!("{command}: the configuration is refused: {refused}");
            said(err, line);
            Err(REFUSED)
        }
    }
}

/// What one supervision of the word reads beside its files: the program it starts as each incarnation, the
/// stop request, and the stream of its own lines, which takes each line whole in one call.
pub(crate) struct Supervise<'a> {
    pub(crate) program: &'a Path,
    pub(crate) stop: &'a AtomicBool,
    pub(crate) err: &'a mut dyn Write,
}

impl Supervise<'_> {
    /// Runs the shell over the state directory of `config`, the configuration at `path`, to the word's status.
    /// The shell is called once: behind its error the word says the error and returns.
    pub(crate) fn run(self, path: &Path, config: &Config) -> u8 {
        let Self { program, stop, err } = self;
        let volume = match Mappings::ruled_at(&config.state) {
            Ok(mappings) => mappings.nvme.and_then(|nvme| VolumeId::new(&nvme.volume)),
            Err(error) => {
                said(err, format_args!("supervise: the mappings: {error:?}"));
                return FAILED;
            }
        };
        let Some(volume) = volume else {
            said(err, "supervise: the mappings record no volume");
            return FAILED;
        };
        let words = |incarnation, ended, unsettled, status| {
            let words = Words {
                config: path.to_owned(),
                incarnation,
                ended,
                unsettled,
            };
            words.written_for(status)
        };
        let time = Source::host();
        let cell = StatusCell::default();
        let ended = supervise(Supervision {
            state: &config.state,
            volume,
            program: Program {
                path: program,
                words: &words,
                exited: &exited,
            },
            policy: POLICY,
            time: &time,
            cell: &cell,
            stop,
            err: &mut *err,
        });
        let (status, line) = ended_as(&ended);
        if let Some(line) = line {
            said(err, format_args!("supervise: {line}"));
        }
        status
    }
}

/// The status of a supervision that ended `ended`, and the line that says why where it is no carried-out
/// stop. A child's end behind which the shell started no child is a refusal or the end of a store cycle, by
/// the table of the statuses of `run`, and the word ends with the child's status.
pub(crate) fn ended_as(ended: &Result<Stopped, Failed>) -> (u8, Option<String>) {
    match ended {
        Ok(Stopped::Requested) => (STOPPED, None),
        Ok(Stopped::Last(code)) if *code == i32::from(REFUSED) => {
            let line = format!(
                "the child ended with status {code}, a refusal of its command line, its configuration, its \
                 key file or a value of its start: no next child is started, and the next start follows its \
                 operator's correction"
            );
            (REFUSED, Some(line))
        }
        Ok(Stopped::Last(code)) => {
            let line = format!(
                "the child ended with status {code}, the end of its store cycle: no next child is started, \
                 and the next start follows a reset"
            );
            (CYCLE, Some(line))
        }
        Err(failed) => (FAILED, Some(failed.to_string())),
    }
}

/// The word `status`: from the record in the configuration's state directory, the newest start with its
/// latest phase, the newest end with the withdrawal label of the last tenure that withdrew ahead of it, and
/// the kept lines of the newest start, on `out`. A write that `out` refuses changes no status.
pub(crate) fn status(words: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (_, config) = match configured("status", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    match newest(&config.state) {
        Ok(reading) => {
            let _ = write!(out, "{reading}");
            STOPPED
        }
        Err(error) => {
            said(
                err,
                format_args!("status: the supervisor's record: {error}"),
            );
            FAILED
        }
    }
}

/// The digest's field of a line of `launch`: the 64 lowercase hexadecimal digits of a digest that was read,
/// or `unread` with the cause that kept it from being read. A cause holds one line: each line feed and
/// carriage return of its text, as an error's text can hold one, is written as a space, as the supervisor's
/// record writes those of its fields.
fn stated(digest: &Result<[u8; 32], String>) -> String {
    match digest {
        Ok(digest) => {
            let digits: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            format!("executable-sha256={digits}")
        }
        Err(cause) => {
            let cause = cause.replace(['\n', '\r'], " ");
            format!("executable-sha256=unread cause={cause}")
        }
    }
}

/// The words that stand behind the program in the command line a supervisor starts each child with, as a
/// `start` line holds them: a blank, `run`, a blank, `--config` and a blank (`Words::written`).
const PROGRAM_END: &[u8] = b" run --config ";

/// The program of `command`, a start's command line as the supervisor's record holds it: the bytes ahead of
/// [`PROGRAM_END`], where the command holds those words once and a program stands ahead of them. The record
/// writes a blank between two words and inside a word alike, so a command that holds the words twice, as
/// one whose program's path or whose configuration's path holds them, names its program by no one reading,
/// and the answer is `None`; so it is for a command of another form.
pub(crate) fn program_of(command: &[u8]) -> Option<&[u8]> {
    let mut found = (0..command.len()).filter(|at| command[*at..].starts_with(PROGRAM_END));
    let first = found.next().filter(|at| *at > 0)?;
    found.next().is_none().then(|| &command[..first])
}

/// The word `launch`: three lines on `out`, the standard output's duplicate, each a digest that was read
/// from the thing its line names or `unread` with the cause. The first is this process's own image; the
/// second the newest complete start in the part of the record that the word examined in the
/// configuration's state directory (the reader's `newest_start`), with the digest its line states and, where that
/// start's command names its program by one reading ([`program_of`]), that program's path at the line's
/// end; the third the
/// file at `next`, the path the kernel named for this invocation's executable at the lookup its caller
/// made. The word takes no lock and makes no entry, and it writes its lines to `out` and its refusals to
/// `err` alone.
///
/// The status is [`STOPPED`] only where all three digests were read and `out` took the lines, and
/// [`FAILED`] where one reads `unread`, an examined part of the record with no complete start among them,
/// and also
/// where `out` refused the lines, with the line on `err` that names the stream.
pub(crate) fn launch(
    words: &[OsString],
    next: io::Result<PathBuf>,
    out: io::Result<File>,
    err: &mut dyn Write,
) -> u8 {
    let (_, config) = match configured("launch", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    let unread = |cause: &str| Err(cause.to_owned());
    let answering = match BuildIdentity::running().digest {
        Some(digest) => Ok(digest),
        None => unread("/proc/self/exe could not be read"),
    };
    let (started, recorded, program) = match newest_start(&config.state) {
        Err(error) => (
            String::new(),
            Err(format!("the supervisor's record: {error}")),
            String::new(),
        ),
        Ok(None) => (
            String::new(),
            unread("no complete start stands in the part of the record that the word examined"),
            String::new(),
        ),
        Ok(Some((start, command))) => {
            let (volume, incarnation) = (start.volume.as_str(), start.incarnation.get());
            let named = format!(
                " volume={volume} incarnation={incarnation} pid={}",
                start.pid
            );
            let recorded = start
                .image
                .map_or_else(|| unread("the start's line states no digest"), Ok);
            let program = command.as_deref().and_then(program_of);
            let program = program.map_or_else(String::new, |program| {
                let program = Path::new(OsStr::from_bytes(program));
                format!(" program={}", escaped_path(program))
            });
            (named, recorded, program)
        }
    };
    let (next, path) = match next {
        Err(error) => (
            Err(format!("this executable's path: {error}")),
            String::new(),
        ),
        Ok(path) => {
            let next = match file_sha256(&path) {
                Some(digest) => Ok(digest),
                None => unread("no regular file there could be read"),
            };
            (next, format!(" path={}", escaped_path(&path)))
        }
    };
    let lines = format!(
        "answering {}\nnewest-start{started} {}{program}\nwould-start {}{path}\n",
        stated(&answering),
        stated(&recorded),
        stated(&next)
    );
    if let Err(error) = out.and_then(|mut out| out.write_all(lines.as_bytes())) {
        said(err, format_args!("launch: standard output: {error}"));
        return FAILED;
    }
    match (answering, recorded, next) {
        (Ok(_), Ok(_), Ok(_)) => STOPPED,
        _ => FAILED,
    }
}
