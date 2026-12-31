//! The lab build's words `supervise`, `status`, `launch`, `page` and `ends`: the supervisor of one volume's
//! owner, the read of its record, the read of three executables' digests beside that record, the ask for
//! one reading of the volume's statistics page, and the read of every end of that record with the newest
//! open line. The first three and the last are thin callers of the
//! supervisor's shell and of its reader (`kestrike::bind::supervise`), and `page` of the page exchange in
//! that module's tree (`kestrike::bind::supervise::page`).
//! `supervise` opens no device and starts `run` as its child; `status`, `launch` and `ends` read the
//! supervisor's record and open no device; `page` opens no device and reads no record. `status`, `launch`
//! and `ends` take no
//! lock. `page` takes no owner lock; the writer of its request takes the lock of the request's staging
//! file, as the private record writer does for each file it installs. `supervise` takes the owner lock
//! through the shell alone, once and ahead of its first child, for the shell's one read of the host key and
//! the assignment.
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
//!   over to it, and the shell's own host agent takes from it where the shell built one. Behind its lock
//!   and ahead of its first child the shell builds that agent from the state directory's host key and
//!   verified assignment, under a host gate this lab build makes for it (`supervised_agent` of
//!   `kestrike::bind`), and the agent seals a host report each second into the file `report` of the state
//!   directory. Where the read or the construction refuses, the shell says
//!   `kestrike-owner: supervise: agent none: CLASS` once on standard error, builds no agent and
//!   supervises as it does with one. Every end is followed by the next start,
//!   behind the policy's backoff, or with no wait behind a planned end of a run of 50 s or longer, but two: a
//!   refusal of the child's command line, configuration, key file, host or a value of its start, and the end of
//!   its store cycle. Behind either the supervision ends with the child's status, and the next start is an
//!   operator's. A child runs the executable that stands at this executable's path at that start. The shell
//!   opens the state directory by its path once, behind the admission: a directory that the same user or
//!   root exchanges between the two is not seen, as for the owner lock of the lab's other words.
//! - `status --config FILE`: it loads the configuration as `supervise` does and prints, from the
//!   supervisor's record, the newest start with its latest phase, the newest end with the withdrawal label
//!   of the last tenure that withdrew ahead of it, and the lines of another tag that the newest start's
//!   child printed, the newest sixteen. It takes no lock, so it reads while a supervisor runs and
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
//!     supervisor took no digest inside its bound;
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
//!   digits. A reader takes the text behind the line's first ` path=` to the line's end and turns each
//!   such escape back into its byte, so two different paths never print alike. A cause is the word's own
//!   text, with an error's text behind it where it names one; each line feed and carriage return of it is
//!   printed as a space. The one cause that stands ahead of a path is the word's own text and holds no
//!   ` path=`; a third line whose cause opens with `this executable's path:` holds that cause to its end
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
//! - `page --config FILE --run NAME --at open|close`: it loads the configuration as `status` does, holds
//!   its process to the initial time namespace, as the owner does ahead of its first clock reading, and
//!   places one request in the directory `page-requests` of the state directory: the run `NAME`, 1 to 64
//!   lower-case letters, digits and hyphens, the edge, and a deadline five seconds ahead of the boot
//!   clock. The owner that serves that state directory takes the request on its own thread, asks its
//!   driver for one reading of the volume's statistics page and writes its answer beside the request.
//!   That owner requests the same page by itself about once a second, so the ask reads the driver's latest
//!   publication behind its own service call and takes it by its own receipt: it passes over one page of a
//!   command that was out at its request, and it takes as its own the latest publication that it reads
//!   with its receipt ended, under the next number or the one behind it. That is the outcome that ended
//!   the receipt, or a later one where the driver published one ahead of the ask's read, as a refused
//!   submit of the owner's next page command does; no page of a command that was submitted ahead of the
//!   request is answered. The ask holds its reading to three seconds from its request and ends at two
//!   seconds behind the deadline, so a request that the owner takes later than four seconds behind the
//!   word's start has less than three seconds, and where its answer has not left by then it ends there
//!   with none. The hardware cases' cell states that an `io2` volume ends a page at the later of its ask
//!   and 990 ms behind the last page's end and that an `st1` volume ends one in 1,000 ms, each read on one
//!   volume. The three seconds allow for two such holds, one for a command of the owner's that was out at
//!   the request and one for the ask's own, and for a third second that no run has shown: no case runs an
//!   owner on a device. A page's line states the clock at which the ask read the page, and the word prints
//!   it up to one of its looks later.
//!   The word looks for the answer each 10 ms until two seconds behind the deadline, prints it on standard
//!   output and removes it, and withdraws its own request at its end. An answer is the raw volume case's
//!   lines of one reading and nothing else: the three lines of a page, or the one line
//!   `{"page":AT,"state":WORD,"failed":REASON}` of a reading that gave none, whose state is `failed` (a
//!   refused or failed page command, or a page that does not parse, or no clock reading behind the
//!   request), `lost` (the driver's device is gone, at a `close`), `unanswered` (the ask read no reading
//!   inside three seconds of the request), `out-of-sequence` (a publication above the number the ask kept
//!   that is neither taken as the ask's own by its receipt nor the one page of a command that was out at
//!   the request) or `unasked`
//!   (a deadline that had passed or stood more than five seconds ahead, a `close` whose run is not the
//!   run of the last `open` that owner's incarnation answered, an earlier request's page command that has
//!   not ended, or no clock reading for the request). An `open` gets no answer from an owner whose driver
//!   published the loss of its device: the word then ends with status 1. Where a write of the answer
//!   fails, standard output can hold a prefix of the answer and the status is 1, so a caller uses standard
//!   output behind status 0 alone. A command that a measuring program starts with the arguments
//!   `EDGE` and `RUN` calls the word as `kestrike-owner page --config FILE --run "$2" --at "$1"`. The
//!   word takes no gate, no owner lock and no device, so it answers beside the supervisor and the owner
//!   it asks.
//! - `ends --config FILE`: it loads the configuration as `status` does and prints, from the supervisor's
//!   record, every end in the record's order, each as its `end` line holds it: the volume, the incarnation,
//!   the time, the wait's `exit=` or `signal=` and the `label=`. Where the child of an end stated the cause
//!   of its exit, the printed line ends ` cause=` and that text. A child `run` states it as the last line
//!   of its standard output, the text that `Cause::Exit` prints for its incarnation's one exit
//!   (`lines::caused` of `run`), and the supervisor that took the line whole wrote the text on a line of
//!   its own directly behind the `end` line. An end with no such line is printed as it stands: the word
//!   states no cause that it or the supervisor made of a wait, and a child that a signal ended ahead of
//!   its line has none. Behind the ends the word prints the open file's one line, the newest open line
//!   that a child of the state directory printed, whichever child printed it and whether its open was
//!   refused. It sorts nothing and compares no time and no incarnation: the record outlives a boot and
//!   holds no mark between two boots' lines, and neither file states the boot or the host report of a
//!   line. The record is read from its first byte to the length it had at its open, whatever that length
//!   is. The open file is read first and the record behind it, so the two are two reads: a supervisor that
//!   runs beside the word can write an end or replace the open file between them.
//!
//!   The word takes no lock and no gate, opens no device and makes no entry. It holds the state directory
//!   by one descriptor and opens the two entries through it for reading, each pinned and regular with no
//!   link followed, and it writes to its two inherited streams alone, so it leaves both files as they
//!   stood where neither stream is directed into one of them. A record with no end gives no end's line.
//!   The word ends short, and says so in one line on standard error that names the supervisor's record,
//!   the open file or standard output, at a file that is absent or cannot be read; at a whole `end` line
//!   or `cause` line of the record that does not read as the record's writer writes it; at a whole `cause`
//!   line that stands directly behind no `end` line of its volume, incarnation and time; at an open file
//!   that does not hold one whole open line; and where its standard output refuses a line. It passes over
//!   each line of another kind and each part of a line that a write left, as `status` does, and takes no
//!   `cause` line for an end across one.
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
//! and with [`REFUSED`] as `supervise` does. `page` ends with [`STOPPED`] only where an answer came and its
//! standard output took the lines, the answer and nothing else; with [`FAILED`] where no answer came, the
//! exchange's directory being absent or refused among the causes, and where the time namespace is refused,
//! each with an empty standard output and one line on standard error; and also with [`FAILED`] where its
//! standard output refused the lines, behind which that stream can hold a prefix of the answer. Behind a
//! request that was placed the line says what the word saw of that request when it withdrew it, and
//! nothing of what an owner did beyond that: the request was gone from the directory, so an owner's side
//! read it, refused it or removed it at its start; it still stood and was withdrawn, so, behind a wait
//! that ran to its end, no answer came inside the word's wait and no owner's side took the request,
//! which a word reads also beside an owner whose helper hands on no other request until the answer to an
//! earlier one came; or the withdrawal failed otherwise, with its error. Where the boot clock gave no
//! reading at a look for the answer the line says that, and not that the wait passed. `page` ends with
//! [`REFUSED`] for a command line of another form, a run of another form among them, and as `supervise`
//! does for a configuration. `ends` ends with [`STOPPED`] only where it read both files and its standard
//! output took every line; with [`FAILED`] where it ended short, behind which standard output holds
//! nothing for a fault of the open file and can hold the ends ahead of any other fault; and with
//! [`REFUSED`] as `supervise` does. A caller uses its standard output behind status 0 alone.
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
//! - The volume's status cell starts empty and is the shell's alone: the word makes a new cell for its one
//!   call of the shell, and nothing else of the process publishes to it or takes from it.
//! - The three write signals are ignored for the process ahead of the call (`ignore_write_signals`, at the
//!   binary's entry), so a write of the record, of the open file or of the report at the file size limit
//!   fails as a write, which the shell says. A child the shell starts inherits the ignored actions.
//!
//! What the supervisor sees of an owner that does not end. The policy's bounds cover a restart: the time an
//! incarnation runs behind its last status, the backoff and the next start up to its first status. A child
//! that runs is no end, whatever it publishes, and the supervisor starts nothing beside it. So a `run` that
//! keeps its process is waited on until the unit's stop time ends both, and an owner that parks is waited on
//! for the park's life. A park that publishes no parked status behind its `Starting` status leaves that
//! status as its last: under a host agent that a sync names a standby to, this wait passes the agent's
//! restart grace, the agent reads the process silent, and the host's standby may be nominated. The
//! supervisor's own agent is given no sync and names no standby, so its health bit stays healthy and it
//! nominates nobody. The policy names no such wait, and this word adds none.
//!
//! What an operator reads of such a child: `status` shows the newest start with the phase of its last
//! status, no later end, and the lines that child printed, a parked restart's request among them; a line
//! of an earlier start is not shown behind a later one. A restart's refusal that recurs on every start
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

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use kestrike::bind::supervise::page::{Edge, Request, Unanswered, Withdrawn, asked};
use kestrike::bind::supervise::{
    Failed, POLICY, Program, Stopped, Supervision, Unshown, file_sha256, newest, supervise,
};
use kestrike::bind::{Host, Mappings, escaped_path};
use kestrike::failover::records::VolumeId;
use kestrike::failover::report::BuildIdentity;
use kestrike::host::config::Config;
use kestrike::host::lab::{LabStop, lab_provision};
use kestrike::host::link::StatusCell;
use kestrike::host::several::volumes;
use kestrike::host::time_namespace::{Source, check};
use kestrike::native::Handoff;
use kestrike::storage::{BootClock, ServingClock};

use crate::run::{Words, exited};

/// A stop request was carried out and no child is left; for `status`, the record was read and its lines
/// were handed to standard output; for `launch`, the three digests were read and printed; for `page`, an
/// answer came and was printed; for `ends`, both files were read and every line was printed.
pub(crate) const STOPPED: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The command line or the configuration is refused, with nothing locked or started; or a child ended with
/// the status of a refusal, and the supervisor started no next child.
pub(crate) const REFUSED: u8 = 2;
/// A child's store cycle ended: the supervisor started no next child, and the next start follows a reset.
pub(crate) const CYCLE: u8 = 9;

/// The five command lines this module answers.
const USAGE: &str = "usage: kestrike-owner supervise --config FILE\n       kestrike-owner status --config FILE\n       \
                     kestrike-owner launch --config FILE\n       \
                     kestrike-owner page --config FILE --run NAME --at open|close\n       \
                     kestrike-owner ends --config FILE";

/// Lines the handoff in front of standard error holds at a time: the shell says a line where a record
/// write, a start or a forward fails, and the word one line at its end.
const LINES: usize = 16;
/// The longest line the handoff takes, in bytes.
const LINE_BYTES: usize = 4096;
/// How long the word's end waits for the handoff's drain thread to write what it holds.
const DRAIN: Duration = Duration::from_secs(2);

/// Hands `line` to `err` as the command's word to its operator, whole in one call. A stream that refuses the
/// line changes no status.
pub(crate) fn said(err: &mut dyn Write, line: impl std::fmt::Display) {
    let _ = err.write_all(format!("kestrike-owner: {line}\n").as_bytes());
}

/// The process's own invocation, whose words behind its name are `words`: the status of `supervise`, of
/// `status`, of `launch`, of `page` or of `ends`, or `None` where the first word is none of them. The
/// binary's entry
/// has set the
/// write signals ignored
/// ahead of it, so a write of the record at the file size limit fails as a write. `launch`, `page` and
/// `ends` print
/// through a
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
        "page" => {
            let out = out.as_fd().try_clone_to_owned().map(File::from);
            Some(page(rest, out, &mut err))
        }
        "ends" => {
            let out = out.as_fd().try_clone_to_owned().map(File::from);
            Some(ends(rest, out, &mut err))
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
    match loaded(command, &path, err) {
        Ok(config) => Ok((path, config)),
        Err(_) => Err(REFUSED),
    }
}

/// The configuration at `file`, for the word `command` of this module or of the exercise's: loaded through
/// the admission the lab's other words pass (`lab_provision`), or the status of the refusal behind the line
/// that says so.
pub(crate) fn loaded(command: &str, file: &Path, err: &mut dyn Write) -> Result<Config, u8> {
    match lab_provision(file, &Host::system()) {
        Ok((_, config)) => Ok(config),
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
            Ok(mappings) => (mappings.nvme)
                .and_then(|nvme| VolumeId::new(&nvme.volume).map(|volume| (volume, nvme))),
            Err(error) => {
                said(err, format_args!("supervise: the mappings: {error:?}"));
                return FAILED;
            }
        };
        let Some((volume, mapped)) = volume else {
            said(err, "supervise: the mappings record no volume");
            return FAILED;
        };
        let ranges = match volumes(config, &mapped) {
            Ok(ranges) => ranges,
            Err(refused) => {
                let line = format_args!("supervise: the configuration is refused: {refused}");
                said(err, line);
                return REFUSED;
            }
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
            instance: config.attachment,
            program: Program {
                path: program,
                words: &words,
                exited: &exited,
            },
            policy: POLICY,
            time: &time,
            cell: &cell,
            ranges: &ranges,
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
                 key file, its host or a value of its start: no next child is started, and the next start follows its \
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

/// The word `launch`: three lines on `out`, the standard output's duplicate, each a digest that was read
/// from the thing its line names or `unread` with the cause. The first is this process's own image; the
/// second the newest complete start in the part of the record that the word examined in the
/// configuration's state directory (the reader's `newest`), with the digest its line states; the third the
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
    let (started, recorded) = match newest(&config.state).map(|reading| reading.start) {
        Err(error) => (
            String::new(),
            Err(format!("the supervisor's record: {error}")),
        ),
        Ok(None) => (
            String::new(),
            unread("no complete start stands in the part of the record that the word examined"),
        ),
        Ok(Some(start)) => {
            let (volume, incarnation) = (start.volume.as_str(), start.incarnation.get());
            let named = format!(
                " volume={volume} incarnation={incarnation} pid={}",
                start.pid
            );
            let recorded = start
                .image
                .map_or_else(|| unread("the start's line states no digest"), Ok);
            (named, recorded)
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
        "answering {}\nnewest-start{started} {}\nwould-start {}{path}\n",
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

/// The word `ends`: on `out`, the standard output's duplicate, every end of the supervisor's record in the
/// configuration's state directory, in the record's order and as its `end` line holds it, with ` cause=`
/// and the text that its child stated where the record holds that text directly behind the end, and behind
/// the ends the open file's one line (the reader's `ends`). The word takes no lock and no gate, opens no
/// device and makes no entry, and it writes its lines to `out` and its refusals to `err` alone.
///
/// The status is [`STOPPED`] only where both files were read and `out` took every line, its last buffered
/// bytes among them, and [`FAILED`] where the read ended short or `out` refused a line, with the line on
/// `err` that names the supervisor's record, the open file or standard output. Behind [`FAILED`] `out` can
/// hold the ends ahead of the fault.
pub(crate) fn ends(words: &[OsString], out: io::Result<File>, err: &mut dyn Write) -> u8 {
    let (_, config) = match configured("ends", words, err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    let shown = out.map_err(Unshown::Output).and_then(|out| {
        let mut out = io::BufWriter::new(out);
        kestrike::bind::supervise::ends(&config.state, &mut out)?;
        out.flush().map_err(Unshown::Output)
    });
    match shown {
        Ok(()) => STOPPED,
        Err(unshown) => {
            said(err, format_args!("ends: {unshown}"));
            FAILED
        }
    }
}

/// The word `page`: hands one request for a reading of the volume's statistics page, for the run and the
/// edge its command line names, to the owner that serves the configuration's state directory on this host,
/// through the page exchange of that directory (`kestrike::bind::supervise::page`), and writes the
/// owner's answer, the lines of the reading and nothing else, to `out`, the standard output's duplicate.
/// The word takes no gate, no owner lock and no device; the writer of its request takes the lock of the
/// request's staging file. It holds its process to the initial time namespace ahead of its first clock
/// reading, as the owner does, so its deadline is a reading of the owner's boot clock.
///
/// The status is [`STOPPED`] only where an answer came and `out` took its lines; [`FAILED`] where the time
/// namespace is refused, where no answer came, the exchange's directory being absent or refused among the
/// causes, with `out` left empty and one line on `err` that says which and, behind a request that was
/// placed, what the word saw of that request when it withdrew it (`seen`), and also where `out` refused
/// the lines, with the line on `err` that names the stream and with whatever prefix of the answer `out`
/// took; and [`REFUSED`] for a command line of another form than
/// `--config FILE --run NAME --at open|close`, a run that is no name of a request among them, and for a
/// configuration that is refused. A clock that gives no reading at a look for the answer ends the word
/// with [`FAILED`] and a line of its own, which is no line of a wait that passed.
pub(crate) fn page(words: &[OsString], out: io::Result<File>, err: &mut dyn Write) -> u8 {
    let clock = BootClock::default();
    page_by(words, out, err, || clock.now_us())
}

/// [`page`] over `clock`, which gives one reading of the boot clock in microseconds, or none.
pub(crate) fn page_by(
    words: &[OsString],
    out: io::Result<File>,
    err: &mut dyn Write,
    clock: impl FnMut() -> Option<u64>,
) -> u8 {
    let named = match words {
        [_, _, run, name, at, edge] if run == "--run" && at == "--at" => name
            .to_str()
            .zip(edge.to_str().and_then(Edge::of))
            .filter(|(name, edge)| Request::new(name, *edge, 0, 0).is_some()),
        _ => None,
    };
    let Some(named) = named else {
        let _ = writeln!(err, "{USAGE}");
        return REFUSED;
    };
    let (_, config) = match configured("page", &words[..2], err) {
        Ok(configured) => configured,
        Err(status) => return status,
    };
    if let Err(refused) = check(&Source::host()) {
        said(err, format_args!("page: {refused}"));
        return FAILED;
    }
    let answer = asked(&config.state, named, clock, std::thread::sleep);
    let unanswered = match answer {
        Ok(lines) => match out.and_then(|mut out| out.write_all(&lines)) {
            Ok(()) => return STOPPED,
            Err(error) => format!("standard output: {error}"),
        },
        Err(Unanswered::Absent) => {
            "no answer: the state directory holds no directory page-requests, which a serving owner \
             makes at its start"
                .to_owned()
        }
        Err(Unanswered::Refused(error)) => format!("no answer: {error}"),
        Err(Unanswered::Silent(withdrawn)) => format!(
            "no answer came by two seconds behind the request's deadline: {}",
            seen(&withdrawn, true)
        ),
        Err(Unanswered::Unread(withdrawn)) => format!(
            "no answer: the boot clock gave no reading at a look for the answer: {}",
            seen(&withdrawn, false)
        ),
    };
    said(err, format_args!("page: {unanswered}"));
    FAILED
}

/// What the word saw of its own request when it withdrew it, in words, and nothing of what an owner did
/// beyond what that shows. A request that was gone was read, refused or removed at its start by an owner's
/// side, since no other party unlinks it. One that still stood behind a wait that ran to its end, `waited`,
/// was taken by no owner's side inside that wait, in which no answer came. The word reads that with no
/// owner over the directory, and also beside an owner whose helper hands on no other request until the
/// answer to an earlier one came. Behind a wait that the clock cut short a request that stood shows
/// nothing more. A withdrawal that failed otherwise names its error.
fn seen(withdrawn: &Withdrawn, waited: bool) -> String {
    let stood = "the request still stood and the word withdrew it";
    match withdrawn {
        Withdrawn::Gone => "the request was gone from the directory when the word withdrew it: an \
                            owner's side read it, refused it or removed it at its start"
            .to_owned(),
        Withdrawn::Stood if waited => {
            format!("{stood}: no owner's side took it inside the word's wait")
        }
        Withdrawn::Stood => stood.to_owned(),
        Withdrawn::Failed(error) => format!("the request's withdrawal failed: {error}"),
    }
}
