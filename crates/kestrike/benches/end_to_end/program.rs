//! The program's words and its run: `measure SETTINGS` and `load SETTINGS`, each with two
//! further words or none, the two digests of the owner's patch set as the run's order states
//! them. `load` is the same run, for the exercise of an owner's loss under a client's load.
//! `--version` or `-V` among the words is answered ahead of both, through the library's
//! `version::answer`, with that answer's status: no file is read and nothing is started.
//!
//! A run sets its core limit, reads its settings file, its plan and its tape, takes the
//! library's guard of its stop signals, starts the two children of `page_command` where the
//! settings file names one, sets the three signals of a refused write ignored, starts the
//! hosted client, waits for the first active session, creates the samples file and drives the
//! tape through the adapter.
//! Behind the driver's return it prints one line for each measured phase the driver began,
//! `statuses`, the phase's word and the phase's failed puts by wire status as a JSON object, in
//! which `none` names the puts that failed with no status: a completion that read failed with
//! none, and a put whose submit found admission closed for good. A put that ends otherwise is
//! counted nowhere. A phase with no line was not reached, which is no count of zero, and the
//! read-back, which opens no phase, has no line.
//! Behind a file that closed it then prints `samples_sha256`, a space and the SHA-256 of the
//! bytes the driver wrote into the file, as the driver's dry run prints it.
//!
//! With `page_command` the adapter answers the driver's two asks of the volume's statistics
//! page, each through the child of its bound. The child runs `COMMAND open RUN` ahead of the
//! saturation's span or `COMMAND close RUN` behind it, `RUN` the plan's run, and the command
//! writes one reading on its standard output, in the raw volume case's forms with the edge's
//! own word, and ends at status 0; the program looks for that end for 20 seconds. `page.rs`
//! states the children, the wait and the form. The samples file then holds the two readings
//! around the span's two lines. An open with no answer stops the run ahead of the span,
//! since a request that a slow command places later would be served inside it. A close with
//! no answer is written as the one line
//! `{"page":"close","state":"unanswered","failed":REASON}`, and the run goes on. `REASON` is
//! one of four: `page_command took no ask`, `page_command passed its wait`,
//! `page_command ended with another status than 0` and
//! `page_command answered outside the form`.
//!
//! The program holds an answer to its form and to nothing more: of the duties below it can
//! check the first alone. What a command owes:
//!
//! - ONE READING AT STATUS 0, INSIDE THE WAIT: it writes one reading of its edge in the form
//!   and ends at status 0 inside 20 seconds. The wait bounds how long the program looks, and
//!   not which ended command it takes: the answer of a command that ran longer is taken
//!   where a look finds it ended.
//! - NO WORK OF THE OPEN LEFT FOR THE SPAN: at the open it ends at status 0 only where the
//!   work it sent has ended, was withdrawn with an answer to the withdrawal, or was never
//!   sent. The driver starts the span as the open returns, so a request that is still under
//!   way is served inside the span. A command that gave up on a request it sent and cannot
//!   tell which of the three holds ends at another status, which stops the run; the one line
//!   of a reading that gave none, at status 0, says that nothing is left under way.
//! - ONE VOLUME AND ONE CLOCK: it asks one volume for both readings, stamps both on one
//!   clock, the owner's, and answers the one line of a reading that gave none where it
//!   cannot. The samples file holds its stamps as given.
//! - NO OTHER WRITER: it leaves no process behind that holds its standard output. The
//!   program reads that output to its end once, at the look that finds the command ended: a
//!   writer the command left can write behind that look, unread, or ahead of it, among the
//!   command's bytes.
//! - ITS OWN PROCESSES: it ends each process it started. The program ends its two children
//!   and knows no other, as the first limit below states.
//! - NOTHING PROTECTED IN ITS LINES: its lines hold nothing that its operator protects, its
//!   own path among them. The program writes them into the samples file as given.
//!
//! The exit status is 0 where the samples file closed, and under `load` also where the driver
//! stopped at a read-back that was no hit; 1 for every other stop of the driver, for a signal
//! that asked the program to stop, for a line that is not written whole, for a stop of the
//! client whose release a stage held, and for a run's sentence that the error stream does not
//! take where the status would be 0; and 2 for a fault of the words, of the core limit, of an
//! input, of the guard of the stop signals, of a child that was not made, of a `SIGCHLD` under
//! which a run with `page_command` makes no child, of the write signals where the system does
//! not set them ignored, or of a start that was refused and not contained. Among the
//! driver's stops at status 1 is a read-back of other bytes, also where a read-back of its
//! turn was no hit: the driver gives the other bytes as that turn's stop, in whichever order
//! the two were decided. Another is an open of the saturation's span that got no answer, under
//! `load` as well: its sentence is `the run stopped ahead of saturation: ` and the reason.
//! Behind such an open the driver flushes the samples file, and a flush that fails is the
//! run's stop in that one's place, with its own sentence, which names the file's fault.
//!
//! A signal that asks the program to stop is `SIGTERM`, or `SIGINT` or `SIGHUP` where the
//! program was not started with it ignored. The program reads it at three places, each at
//! status 1, under `load` as well, and each with the signal's name behind its sentence:
//!
//! - Ahead of its children: `the run was asked to stop ahead of the client's start: `. No
//!   child and no client is started.
//! - In the wait for a session: `the run was asked to stop ahead of its first request: `.
//!   No samples file is created and no request is submitted.
//! - Ahead of a turn of the driver, in the driver's own sentence: `the run was asked to stop: `.
//!   The driver takes no further turn and flushes the samples file, which holds the open
//!   phase's opening line and the rows that had ended and neither last line, and the program
//!   prints the `statuses` lines of the phases the driver began and no digest.
//!
//! Behind the second and the third the program stops the client it started, as behind every
//! run. A signal behind the driver's return is not read and changes no status.
//!
//! A fault of the plan, of the tape, of the command or of the samples file is named by its
//! setting and never by its path: a path is a value of the settings file, which holds the
//! credential. Behind the setting stands one of two kinds of word. The system's own word
//! stands for a file that is not read or not created, for a child that is not made and for
//! a disposition of `SIGCHLD` that is not read. A
//! word of the program or of its readers stands for the rest: the refusal of a plan or of a
//! tape by its reader, `no regular file with an execute bit` for a command of another kind
//! or mode, `SIGCHLD is ignored or set with SA_NOCLDWAIT, so a child's end cannot be read`
//! for a disposition under which the program makes no child, and the four reasons of an
//! ask. The claim holds for the sentences and the lines
//! that the program itself forms, and `page.rs` states the two places that hold the
//! command's path all the same: a command's own lines, and the command lines of the children.
//!
//! The program stops the client it started, in ordinary code and inside one guard. Behind the
//! run it writes the run's lines and its sentence, then calls the runtime's stop and reads
//! whether the stop's report holds a release. Where it holds one that ran to its end, the exit
//! status is the run's. Where it holds one that a stage held, the program writes one sentence
//! more, `the hosted client's stop held its release at the stage ` and the stage in the
//! library's name for it, with no cause, and the exit status is the run's or 1, whichever is
//! higher: the stages from that one on did not run, and the process ends.
//! Where it holds none, the stop returned on a containment's notice, as where the port's stop
//! stays unproven: no release is known to have run, and the program says so on the error
//! stream and parks for good, so the process stays, with every line of the run written, until
//! the host or the device is confirmed contained from outside. A start that the runtime returns
//! as contained parks the program the same way, with no run and no exit status. The guard is
//! one catch of an unwinding panic around the whole of the program, from the read of its words
//! to the stop. A panic that unwinds to it, the polling thread's own among them, which the stop
//! hands on, has dropped the runtime on its way where one was started, and the drop takes the
//! stop's path. The program then parks for good and gives no exit status: the process stays,
//! with its memory, until it is ended from outside. The guard takes a panic of a build whose
//! panics unwind, as the workspace's profiles build; a build whose panics abort unwinds no
//! frame and runs no stop.
//!
//! Four limits of the program:
//!
//! - THE COMMAND'S OWN PROCESSES: the program ends its two children and no other process. A
//!   process that the command started is the command's to end: the program knows none, kills
//!   none and waits for none, so one that outlives the command's own end can still reach the
//!   owner inside the span, and one that holds the command's standard output can write into
//!   its answer. The program gives the command its two words and no way to an owner's host:
//!   the run's order names a command that reaches it.
//! - THREE SIGNALS ARE TAKEN, AND A TAKEN ONE IS READ AT A TURN: from ahead of its children
//!   to the return of its client's stop the program holds the library's guard of the stop
//!   signals, `StopRequest`. Under it `SIGTERM`, and each of `SIGINT` and `SIGHUP` that the
//!   program was not started with ignored, sets a record and ends nothing. The program reads
//!   the record once ahead of its children, at each pass of its wait for a session and,
//!   through the driver's ask of its client, ahead of each turn, and nowhere else. So the
//!   hosted client's start is not interrupted: a signal inside it is read at the wait's first
//!   pass, behind a start that ran whole. No read stands inside an ask of `page_command`,
//!   which holds the driver for up to its wait of 20 seconds, or inside a phase's bound,
//!   which holds it for up to `port_wait_us`, as the fourth limit states. A signal behind the
//!   driver's return is not read at all. Every other signal whose action ends the process
//!   ends it with no stop, and so does one of the three ahead of the guard or behind its
//!   return: the release does not run, the port's stop is not proven and the host is left as
//!   a death by signal leaves it. No drop of the children runs either: a shell that still
//!   waits ends at its input's end, and a command that had begun runs on to its own end, so
//!   the launcher of a measured run ends what such an end leaves. A thread of the runtime
//!   that parks sets `SIGINT`, `SIGHUP` and `SIGQUIT` to ignore for the whole process, over
//!   the guard's handler too, and the program sets `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` to
//!   ignore for it ahead of its client's start, as THE WRITE SIGNALS ARE IGNORED AHEAD OF THE
//!   CLIENT holds it, and at no other place. The guard
//!   is given back as the program's body returns, ahead of the park behind a contained start
//!   and behind a stop that returned no release: a program parked there takes `SIGTERM` by
//!   the action it was started with. Where the program's thread unwinds between its client's
//!   start and its stop, the runtime's drop takes the stop's path under the guard, and where
//!   that drop parks the thread, the guard stands: `SIGTERM` then sets the record, which
//!   nothing reads, and ends no process.
//! - THE THREE FILES ARE READ WHOLE: the settings file, the plan and the tape are each read
//!   into memory to their end, with no check of the file's owner, mode or kind and no bound on
//!   its size.
//! - NO TURN AT A BOUND: at a phase's bound the adapter takes snapshots of the handle's
//!   counters with no turn between them, until one holds a read of the port at or behind the
//!   bound or `port_wait_us` has passed. For that span it takes no open ticket and submits no
//!   held request again. A snapshot that holds no read of the port ends the wait for the port
//!   at once, whatever `port_wait_us` is, with each of the port's six counts missing: no read
//!   was made yet, or the port's counts are withdrawn for the runtime's life. A closing bound
//!   whose snapshot counts a turn of the polling thread that has not returned from its call
//!   takes further snapshots, within the same `port_wait_us`, until one counts it returned.
//!
//! Invariants owned by this module:
//!
//! - CHILDREN FIRST, AND NONE LEFT: the program makes its two children in [`started`], ahead
//!   of its call of the client's start, and makes no process from that call on: an ask turns
//!   a waiting shell into the command. Both children end as [`ran`] returns, at every end of
//!   a run that returns or unwinds, and inside [`started`] where the write signals are not
//!   set ignored or the start is refused or
//!   unwinds, so they end ahead of the client's stop and of each park of the program. A
//!   signal whose action ends the process is no such end, as the second limit above states.
//! - A CHILD'S END IS READ, OR NO CHILD IS MADE: with `page_command` set, [`started`] reads
//!   the disposition of `SIGCHLD` ahead of its first child, through the library's
//!   `bind::children_stay_waitable`. Where `SIGCHLD` is ignored or set with `SA_NOCLDWAIT`,
//!   the system reaps each child by itself: a wait then answers that no child stands, which
//!   an ask reads as an end with another status than 0, and the number of a child that the
//!   system took back can name another process where a drop kills. So the run ends there at
//!   status 2 with `page_command did not start: ` and the reason, with no child made and no
//!   start of its client called; a disposition that is not read ends it the same way, with
//!   the system's word. The guard of the stop signals stands ahead of this read, in [`run`],
//!   so it covers each child from its start to its end. The read is one read: a disposition
//!   that the process changes behind it is not seen, and an ask then reads as `page.rs`
//!   states. A run with no `page_command` makes no child and no such read.
//! - THE WRITE SIGNALS ARE IGNORED AHEAD OF THE CLIENT: in [`started`], behind its two
//!   children and directly ahead of its call of the client's start, the program sets
//!   `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` ignored for the process, through the library's
//!   `native::ignore_write_signals`. The driver writes the samples file, and the program its
//!   lines and its sentence, while the client runs, ahead of the stop. A write that starts at
//!   or past the file size limit, or to a pipe whose reader has closed, then fails as a write:
//!   the run ends at status 1 and the client is stopped, where the signal's default action
//!   would end the process with no stop. A write to the controlling terminal from the
//!   background goes through, where `SIGTTOU` would stop the process with its client
//!   running. A program that the process starts behind the call inherits the three
//!   dispositions, so the children are made ahead of it and `page_command` starts with the
//!   dispositions the program was started with. Where the system refuses the call, the run
//!   ends at status 2 with the system's word, both children have ended and no client is
//!   started.
//! - A STOP SIGNAL REACHES THE CLIENT'S STOP: the program takes the guard of its stop
//!   signals ahead of its children and of its client's start, and keeps it until that
//!   client's stop has returned. A guard that is refused ends the run at status 2 with
//!   nothing started. A signal the guard records ends the run at status 1 at the next of the
//!   program's reads of the record, as the second limit states them, and the program then
//!   stops the client it started in ordinary code, as behind every other end of a run: the
//!   release runs, and the mark of the boot is the stop's to lift. A signal whose record no
//!   read finds, behind the driver's return, leaves the run's status as it is.
//! - ACTIVATION FIRST: the driver is called, and with it the first key of the tape is offered,
//!   only behind a read of the handle's counters in which a peer row shows an active session
//!   and behind which the clock still reads less than `start_wait_us` past the wait's begin.
//!   Where no read does both, one that shows a session at or behind that bound among them, or
//!   the client's start is refused and not contained, the run ends at status 2 with no samples
//!   file created and no request submitted. A wait of zero admits no read. A signal that asks
//!   the program to stop ends the wait at its next pass, at status 1, with no samples file
//!   created and no request submitted either.
//! - A CONTAINED CLIENT KEEPS ITS PROCESS: behind a start that the runtime returns as contained
//!   and behind a stop whose report holds no release, the device is not shown stopped and no
//!   release is known to have run, so the program gives no exit status: [`behind`] decides it
//!   from the start's refusal or the stop's report, and the program then parks its thread for
//!   good behind one attempt at its sentence on the error stream. The three signals of a
//!   refused write stand ignored since ahead of the client's start, so the sentence's write
//!   does not end the process.
//! - THE STREAMS ARE FILES: the program writes its lines and its sentences through files over
//!   duplicates of descriptors 1 and 2, which [`streams`] makes at its start. The standard
//!   library's own handles take a write to a descriptor that is closed or open for no writing
//!   as done, so a line or a sentence that such a descriptor lost would read as written, and a
//!   run could end at status 0 with its lines lost. Through a file the write returns its
//!   error: a line that is not written whole ends the run at status 1, and a sentence that
//!   the error stream does not take leaves no status 0. A descriptor that gives no duplicate,
//!   as a closed one, gives a stream that answers each write with that refusal. The lines of
//!   the load's progress are the driver's, which writes them through the standard library's
//!   handle of standard error as a best effort.
//! - NO KEY IN A CORE FILE: ahead of its first read of the settings file, which holds the
//!   credential, the program sets both limits of the process's core file to one byte through
//!   the library's `soak::core_bounded`. A hard limit of zero that the process may not raise
//!   stays, and the program writes the library's warning of a core pattern that pipes to a
//!   collector; a limit that is not set otherwise ends the run at status 2 with no file read.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt as _};
use std::path::Path;
use std::process::ExitCode;

use kestrike::failover::rollout::{Family, Versions};
use kestrike::native::StopRequest;
use kestrike::native::hosted::{Config, Handle, Runtime, StartError, StopReport, start};
use kestrike::version::{self, Access, Format};
use sha2::{Digest as _, Sha256};

use super::adapter::{Adapter, Hosted, Statuses};
use super::driver::{Stop, drive};
use super::page::{self, Children};
use super::plan::Plan;
use super::samples::{FORM, Pair, Patches};
use super::settings::Settings;
use super::tape::Tape;

const NAME: &str = "kestrike-end-to-end";

/// The source revision this build recorded, in the library's form of one.
const REVISION: Option<&str> = version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

/// The formats the program reads or writes: the hosted client's mappings and its frames, and
/// the form of the samples file.
const FORMATS: [Format; 3] = [
    Format::Family(Family::Mappings, Access::Reads),
    Format::Family(Family::Frame, Access::Both),
    Format::Own("samples", Versions::one(FORM as u32), Access::Writes),
];

const USAGE: &str = "usage: kestrike-end-to-end measure SETTINGS [OWNER_INSTALL OWNER_COMMIT]
       kestrike-end-to-end load SETTINGS [OWNER_INSTALL OWNER_COMMIT]
       kestrike-end-to-end --version | -V
Runs the measuring driver over a hosted client and creates the driver's samples file. SETTINGS
is a file of lines, each a name, a space and a value, with no default: the paths plan, tape and
samples, every value of the hosted client's configuration, the adapter's settings and the
owner's composition as the run's order states it. One name may be absent, page_command: the
absolute path of a command that the program runs as COMMAND open RUN ahead of the saturation
span and as COMMAND close RUN behind it, RUN the plan's run. The command writes one reading of
the volume's statistics page on its standard output, in the raw volume case's forms, and ends
at status 0; the program looks for that end for 20 seconds. An open with no answer ends the
run at status 1, ahead of the span. The text of program.rs, in the program's directory
benches/end_to_end of the cache crate, lists what the command owes beside that. OWNER_INSTALL
and OWNER_COMMIT are the two digests of the owner's patch set as the order states them, each
64 lowercase hexadecimal digits; without them the samples header states no pair for the
owner. load is the same run and ends at status 0 also where the driver stops at a read-back
that is no hit.";

/// A run's exit status with its sentence for the error stream.
type Ended = (u8, Option<String>);

/// What the program's words and the files they name give a run.
pub(super) struct Order {
    pub(super) load: bool,
    pub(super) settings: Settings,
    pub(super) tape: Tape,
    pub(super) patches: Patches,
}

/// A writer that hashes the bytes `out` accepts: what the run wrote into its samples file.
struct Hashed<W> {
    out: W,
    hash: Sha256,
}

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let taken = self.out.write(bytes)?;
        self.hash.update(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Reads the words `args` and the settings file, the plan and the tape they name. `client` is
/// the pair of this program's own patch set.
///
/// # Errors
///
/// The sentence of a usage or an input fault: words outside the usage, a digest out of its
/// form, a file that is not read or is refused by its reader, a `page_command` that leads to
/// no regular file with an execute bit, and a count of the adapter's
/// slots under the plan's concurrency, with which a run could not hold the workload's width.
/// A fault of the settings file names it by its path, which the words give; a fault of the
/// plan, of the tape or of the command names the setting, and holds no byte of the path the
/// settings file gives for it.
pub(super) fn order(args: &[OsString], client: Pair) -> Result<Order, String> {
    let words: Option<Vec<&str>> = args.iter().map(|word| word.to_str()).collect();
    let words = words.ok_or(USAGE)?;
    let [word @ ("measure" | "load"), file, owner @ ..] = words.as_slice() else {
        return Err(USAGE.to_owned());
    };
    let owner = match owner {
        [] => None,
        [install, commit] => Some(Pair::new(Some(install), commit)?),
        _ => return Err(USAGE.to_owned()),
    };
    let file = Path::new(file);
    let named = |reason: &dyn Display| format!("{}: {reason}", file.display());
    let text = fs::read_to_string(file).map_err(|error| named(&error))?;
    let settings = Settings::read(&text).map_err(|reason| named(&reason))?;
    let unread = |setting: &str, error: &io::Error| {
        format!("the file of the setting {setting} is not read: {error}")
    };
    let read = |setting: &str, path: &Path| {
        fs::read_to_string(path).map_err(|error| unread(setting, &error))
    };
    let refused =
        |setting: &str, reason: String| format!("the file of the setting {setting}: {reason}");
    let plan = Plan::read(&read("plan", &settings.plan)?);
    let plan = plan.map_err(|reason| refused("plan", reason))?;
    let tape = Tape::read(&read("tape", &settings.tape)?, plan);
    let tape = tape.map_err(|reason| refused("tape", reason))?;
    if let Some(command) = &settings.page_command {
        // The path is followed to its file, whose kind and mode are read and no byte of it.
        let file = fs::metadata(command);
        let file = file.map_err(|error| unread("page_command", &error))?;
        if !file.is_file() || file.permissions().mode() & 0o111 == 0 {
            let unfit = "no regular file with an execute bit".to_owned();
            return Err(refused("page_command", unfit));
        }
    }
    let (slots, width) = (settings.tuning.slots, tape.plan().concurrency());
    if slots < width {
        return Err(format!(
            "adapter_slots is {slots}, under the plan's concurrency of {width}"
        ));
    }
    Ok(Order {
        load: *word == "load",
        settings,
        tape,
        patches: Patches { client, owner },
    })
}

/// A phase's failed puts by wire status as a JSON object, `none` for a put that failed with no
/// status.
fn counted(counts: &Statuses) -> String {
    let named = |(status, count): (&Option<u16>, &u64)| {
        let name = status.map_or("none".to_owned(), |status| status.to_string());
        format!("\"{name}\":{count}")
    };
    let members: Vec<String> = counts.iter().map(named).collect();
    format!("{{{}}}", members.join(","))
}

/// The sentence of `stop`, a stop of the driver, where `unopened` is why the open of the
/// saturation's span got no answer, and `None` where it was answered or not asked. AN OPEN
/// IS ANSWERED OR STOPS: the open's reason stands in the place of the driver's sentence on
/// an answer of no line, and of no other. Behind that answer the driver flushes the samples
/// file, and a flush that fails is the run's stop in that one's place: it keeps its own
/// sentence, which names the file's fault.
pub(super) fn sentence(stop: &Stop, unopened: Option<&'static str>) -> String {
    match (stop, unopened) {
        // The driver stops on its client's interface at an open with no answer, ahead of
        // every other call of the client.
        (Stop::Client(_), Some(reason)) => format!("the run stopped ahead of saturation: {reason}"),
        _ => stop.to_string(),
    }
}

/// The program's entry ahead of the client's start, as NO KEY IN A CORE FILE holds it: calls
/// `bound`, which sets the process's core limit and answers as the library's
/// `soak::core_bounded` does, and only then reads the order of `args` with `client` as
/// [`order`] does. The warning of a hard limit of zero goes to `err` as a best effort, and the
/// run goes on.
///
/// # Errors
///
/// Status 2 with its sentence: a core limit that is not set, with the system's word, ahead of
/// any read; and each fault of [`order`].
pub(super) fn entered(
    bound: impl FnOnce() -> io::Result<bool>,
    args: &[OsString],
    client: Result<Pair, String>,
    err: &mut dyn Write,
) -> Result<Order, Ended> {
    match bound() {
        Ok(true) => {}
        Ok(false) => {
            let stays = kestrike::soak::CORE_AT_ZERO;
            let _ = writeln!(err, "{NAME}: the core limit: {stays}");
        }
        Err(error) => return Err((2, Some(format!("the core limit: {error}")))),
    }
    let order = client.and_then(|client| order(args, client));
    order.map_err(|reason| (2, Some(reason)))
}

/// Why a run has no client.
pub(super) enum Unstarted {
    /// A child of `page_command` was not made, or none was attempted under a disposition of
    /// `SIGCHLD` that lets no end of a child be read, and no client was started: the run's
    /// end, at status 2, whose sentence names the setting and holds the reason, the system's
    /// word where a call failed.
    Children(Ended),
    /// The write signals were not set ignored, and no client was started: the run's end, at
    /// status 2, whose sentence holds the system's word. Both children have ended.
    Signals(Ended),
    /// The client's start was refused, and both children have ended.
    Client(StartError),
}

/// Why the program makes no child under a disposition of `SIGCHLD` that lets the system
/// reap a child by itself.
const REAPED: &str = "SIGCHLD is ignored or set with SA_NOCLDWAIT, so a child's end cannot be read";

/// The program's starts in their order: the two children of `page_command`, where the
/// settings name one, and only behind them the client, through `start`, so the program
/// creates no process behind its client's start. A run with no `page_command` has no child.
/// Between the two it calls `ignore`, which sets the three signals of a refused write ignored
/// as the library's `native::ignore_write_signals` does, as THE WRITE SIGNALS ARE IGNORED
/// AHEAD OF THE CLIENT holds it.
///
/// A CHILD'S END IS READ, OR NO CHILD IS MADE: a run with `page_command` reads the
/// disposition of `SIGCHLD` ahead of its first child, through the library's reader of it,
/// and makes its children only where the system keeps an ended child until a wait reaps it.
/// A run with no `page_command` makes no such read.
///
/// # Errors
///
/// With `page_command`, ahead of any child and of any call of `ignore` and of `start`: a
/// `SIGCHLD` that is ignored or set with `SA_NOCLDWAIT`, and a disposition that is not read,
/// with the system's word. A child that was not made, ahead of any call of `ignore` and of
/// `start`; the refusal of `ignore`, ahead of any call of `start`; and the refusal of
/// `start`. Behind either refusal both children have ended: the return drops them.
pub(super) fn started<R>(
    order: &Order,
    ignore: impl FnOnce() -> io::Result<()>,
    start: impl FnOnce(Config) -> Result<R, StartError>,
) -> Result<(R, Option<Children>), Unstarted> {
    let run = order.tape.plan().run();
    let command = order.settings.page_command.as_deref();
    let unmade = |reason: &dyn Display| {
        let reason = format!("page_command did not start: {reason}");
        Unstarted::Children((2, Some(reason)))
    };
    if command.is_some() {
        let waitable = kestrike::bind::children_stay_waitable();
        if !waitable.map_err(|error| unmade(&error))? {
            return Err(unmade(&REAPED));
        }
    }
    let children = command.map(|command| Children::start(command, run, page::WAIT_US));
    let children = children.transpose().map_err(|error| unmade(&error))?;
    ignore().map_err(|error| {
        let reason = format!("the write signals: {error}");
        Unstarted::Signals((2, Some(reason)))
    })?;
    let client = start(order.settings.config.clone()).map_err(Unstarted::Client)?;
    Ok((client, children))
}

/// The run of `order` behind the client's start, over `hosted`: waits for the first active
/// session as ACTIVATION FIRST holds it, creates the samples file, drives the tape through an
/// adapter and prints the run's lines on `out`. The adapter asks `children`, where the run
/// has them, for the volume's page at the two bounds of the saturation's span; they end with
/// the adapter, as this call returns, at every end of it. A STOP SIGNAL REACHES THE CLIENT'S
/// STOP: a signal that asks the program to stop ends the wait at its next pass and the
/// driver ahead of its next turn, each at status 1.
pub(super) fn ran<H: Hosted>(
    hosted: H,
    order: &Order,
    children: Option<Children>,
    out: &mut dyn Write,
) -> Ended {
    let (settings, began_us) = (&order.settings, hosted.now_us());
    loop {
        // A STOP SIGNAL REACHES THE CLIENT'S STOP: the record is read at each pass, ahead of
        // the rows, so a signal ends the wait whatever the rows show.
        if let Some(signal) = StopRequest::asked() {
            let asked = "the run was asked to stop ahead of its first request";
            return (1, Some(format!("{asked}: {signal}")));
        }
        let rows = hosted.active();
        // The clock is read behind the rows, so a reading inside the wait places the rows
        // inside it too. At the bound itself a read counts no more, whatever it shows.
        if hosted.now_us().saturating_sub(began_us) >= settings.start_wait_us {
            let seen = match rows {
                None => "the handle's counters hold no peer row",
                Some(_) => "no peer row of the handle's counters shows an active session",
            };
            let wait = "inside start_wait_us, so no request was submitted";
            return (2, Some(format!("{seen} {wait}")));
        }
        if rows == Some(true) {
            break;
        }
        std::hint::spin_loop();
    }
    // The file is created new, with no write bit for the group or for others.
    let mut options = OpenOptions::new();
    let created = options.write(true).create_new(true).mode(0o644);
    let file = match created.open(&settings.samples) {
        Ok(file) => file,
        Err(error) => {
            let reason = format!("the file of the setting samples is not created: {error}");
            return (2, Some(reason));
        }
    };
    let adapter = Adapter::new(hosted, settings.tuning, settings.members.clone());
    let mut adapter = adapter.asking(children);
    let mut hashed = Hashed {
        out: &file,
        hash: Sha256::new(),
    };
    let (debug, patches) = (cfg!(debug_assertions), Some(&order.patches));
    let driven = drive(
        &mut adapter,
        &order.tape,
        debug,
        patches,
        BufWriter::new(&mut hashed),
    );
    let mut lines = String::new();
    for (phase, counts) in adapter.statuses() {
        lines += &format!("statuses {} {}\n", phase.word(), counted(counts));
    }
    let (status, said) = match driven {
        Ok(()) => match file.sync_data() {
            Ok(()) => {
                let digest = hashed.hash.finalize();
                let digits: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                lines += &format!("samples_sha256 {digits}\n");
                (0, None)
            }
            Err(error) => (1, Some(format!("the samples file is not synced: {error}"))),
        },
        // Under `load` a read-back that was not served is the exercise's own end.
        Err(stop) if order.load && stop.unserved() => (0, Some(stop.to_string())),
        // Every other stop ends the run at status 1, under `load` as well: among them an open
        // of the saturation's span that got no answer, which stopped the run ahead of the
        // span, and a signal that asked the program to stop.
        Err(stop) => (1, Some(sentence(&stop, adapter.unopened()))),
    };
    match out.write_all(lines.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => (status, said),
        Err(error) => (1, Some(format!("a line is not written whole: {error}"))),
    }
}

/// Writes a run's sentence on `err` and gives its exit status: the run's own, and 1 in the
/// place of 0 where `err` does not take the sentence whole, since a stop that nobody can read
/// is no status 0.
pub(super) fn closed((status, said): Ended, err: &mut dyn Write) -> u8 {
    let Some(said) = said else {
        return status;
    };
    match writeln!(err, "{NAME}: {said}").and_then(|()| err.flush()) {
        Ok(()) => status,
        Err(_) => status.max(1),
    }
}

/// What the program does behind its words: behind the answer of a version word, behind an
/// entry or a start that ended the run, or behind the end of its client's stop.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Behind {
    /// The process ends at this status.
    Ends(u8),
    /// The process stays for good, behind this sentence on the error stream.
    Stays(&'static str),
}

/// The sentence of a start that the runtime returned as contained.
const CONTAINED_START: &str = "the hosted client's start was contained: no release is known to \
                               have run, and the process stays until the host or the device is \
                               confirmed contained from outside";

/// The sentence of a stop whose report holds no release.
const CONTAINED_STOP: &str = "the hosted client's stop returned on a containment's notice: no \
                              release is known to have run, and the process stays until the host \
                              or the device is confirmed contained from outside";

/// The sentence of a stop whose report holds a release that a stage held, ahead of the stage.
const HELD_STOP: &str = "the hosted client's stop held its release at the stage ";

/// The sentence of a stop whose report holds a release that a stage held: [`HELD_STOP`] and
/// that stage in the library's name for it, with no cause. `None` for every other report.
pub(super) fn held_at(report: &StopReport) -> Option<String> {
    match &report.release {
        Some(Err(held)) => Some(format!("{HELD_STOP}{:?}", held.stage)),
        Some(Ok(_)) | None => None,
    }
}

/// A CONTAINED CLIENT KEEPS ITS PROCESS: what the program does behind `client`, the refusal of
/// its client's start, or the report of its client's stop beside the status the run left. A
/// start that was contained and a stop's report that holds no release keep the process, each
/// behind its sentence; every other refusal of a start ends at status 2. A report that holds
/// a release ends the process, whatever outcome it states: at the run's status where the
/// release ran to its end, and at that status or at 1, whichever is higher, where a stage
/// held it, so no release that left a stage undone ends at status 0. Each refusal of a start
/// is named, with no arm for the rest, so a new one does not compile until it is classed
/// here.
pub(super) fn behind(client: Result<(&StopReport, u8), &StartError>) -> Behind {
    match client {
        Err(StartError::Contained { .. }) => Behind::Stays(CONTAINED_START),
        Err(StartError::Config(_) | StartError::Started | StartError::Stage(_)) => Behind::Ends(2),
        Ok((StopReport { release: None, .. }, _)) => Behind::Stays(CONTAINED_STOP),
        Ok((
            StopReport {
                release: Some(Ok(_)),
                ..
            },
            status,
        )) => Behind::Ends(status),
        Ok((
            StopReport {
                release: Some(Err(_)),
                ..
            },
            status,
        )) => Behind::Ends(status.max(1)),
    }
}

/// Keeps the process for good behind one attempt at `why` on `err`: it parks the calling
/// thread as the guard's arm does. The sentence is a constant, so nothing is formed between
/// the runtime's notice and the park. A stay follows a client's start, ahead of which
/// [`started`] set the signals of a refused write ignored: a write that starts at or past the
/// file size limit fails as a write, and ends neither the process nor the hold with it.
fn stay(why: &str, err: &mut dyn Write) -> ! {
    let _ = writeln!(err, "{NAME}: {why}").and_then(|()| err.flush());
    loop {
        std::thread::park();
    }
}

/// A client that started, as the program holds it from its start to its stop.
pub(super) trait Running {
    type Handle: Hosted;

    /// The handle the run goes over.
    fn handle(&self) -> Self::Handle;

    /// Stops the client and gives the stop's report.
    fn stop(self) -> StopReport;
}

impl Running for Runtime {
    type Handle = Handle;

    fn handle(&self) -> Handle {
        Runtime::handle(self)
    }

    fn stop(self) -> StopReport {
        Runtime::stop(self)
    }
}

/// The program behind its words `args`, from its first read of them to its client's stop.
/// `--version` or `-V` among the words is answered through `answer` with the program's name,
/// its build's revision and its formats, ahead of everything else: `bound`, `signals` and
/// `start` are not called, and no file is read. Every other list of words is a run: the entry
/// as [`entered`] reads it under `bound`, the guard of the stop signals, which `signals`
/// installs as the library's `StopRequest::install` does, the starts as [`started`] orders
/// them around the library's `native::ignore_write_signals` and `start`, the run of the order
/// over the client's handle with the children of `page_command`, which writes its lines on
/// `out`, and the client's stop. Each sentence goes to `err`.
///
/// A STOP SIGNAL REACHES THE CLIENT'S STOP: the guard stands from ahead of the starts to
/// this call's return, which is behind the client's stop wherever a client started. A guard
/// that `signals` refuses ends the run at status 2 with the system's word, and a signal that
/// the guard recorded by the read ahead of the starts ends it at status 1, each with no child
/// and no client started.
///
/// Returns what the program does next, and stays nowhere itself: the process's end at the
/// answer's status or at the run's, or at 1 or above behind the sentence of a stop that held
/// its release, which [`held_at`] gives, and the stay behind a start that was contained or a
/// stop whose report holds no release, as [`behind`] decides it.
pub(super) fn run<R: Running, G>(
    args: &[OsString],
    answer: impl FnOnce(&str, Option<&str>, &[Format]) -> u8,
    bound: impl FnOnce() -> io::Result<bool>,
    signals: impl FnOnce() -> io::Result<G>,
    start: impl FnOnce(Config) -> Result<R, StartError>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Behind {
    if version::asked(args) {
        return Behind::Ends(answer(NAME, REVISION, &FORMATS));
    }
    let client = Pair::new(spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES);
    let order = match entered(bound, args, client, err) {
        Ok(order) => order,
        Err(ended) => return Behind::Ends(closed(ended, err)),
    };
    // The guard of the stop signals is dropped as this call returns, behind the client's stop.
    let _held = match signals() {
        Ok(held) => held,
        Err(error) => {
            let refused = format!("the stop signals: {error}");
            return Behind::Ends(closed((2, Some(refused)), err));
        }
    };
    if let Some(signal) = StopRequest::asked() {
        let asked = "the run was asked to stop ahead of the client's start";
        return Behind::Ends(closed((1, Some(format!("{asked}: {signal}"))), err));
    }
    let ignore = kestrike::native::ignore_write_signals;
    let (running, children) = match started(&order, ignore, start) {
        Ok(started) => started,
        Err(Unstarted::Children(ended) | Unstarted::Signals(ended)) => {
            return Behind::Ends(closed(ended, err));
        }
        Err(Unstarted::Client(refused)) => {
            return match behind(Err(&refused)) {
                Behind::Stays(why) => Behind::Stays(why),
                Behind::Ends(status) => {
                    let reason = format!("the hosted client did not start: {refused:?}");
                    Behind::Ends(closed((status, Some(reason)), err))
                }
            };
        }
    };
    // The run's lines and its sentence are written ahead of the stop: behind a stop that
    // returns no release the program writes its one sentence more and stays, and behind one
    // that held its release it writes the sentence of that stage and ends.
    let ended = ran(running.handle(), &order, children, out);
    let status = closed(ended, err);
    let report = running.stop();
    let status = match held_at(&report) {
        Some(said) => closed((status, Some(said)), err),
        None => status,
    };
    behind(Ok((&report, status)))
}

/// One standard stream as the program writes it: a file over a duplicate of the stream's
/// descriptor, or the refusal of that duplicate, which each write then answers.
pub(super) struct Stream(io::Result<File>);

impl Stream {
    /// The stream over a duplicate of the descriptor of `standard`.
    fn over(standard: impl AsFd) -> Stream {
        Stream(standard.as_fd().try_clone_to_owned().map(File::from))
    }

    /// The stream's file, or the duplicate's refusal in the system's word for it.
    fn file(&mut self) -> io::Result<&mut File> {
        match &mut self.0 {
            Ok(file) => Ok(file),
            Err(refused) => Err(match refused.raw_os_error() {
                Some(code) => io::Error::from_raw_os_error(code),
                None => io::Error::from(refused.kind()),
            }),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.file()?.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file()?.flush()
    }
}

/// THE STREAMS ARE FILES: the program's two streams, standard output and standard error,
/// each over a duplicate of its descriptor.
pub(super) fn streams() -> (Stream, Stream) {
    (Stream::over(io::stdout()), Stream::over(io::stderr()))
}

/// The program: reads its words and hands them to [`run`] with the library's version answer,
/// the library's bound of the core file, the library's guard of the stop signals, the hosted
/// client's start and its two streams as [`streams`] makes them, and ends or stays as that
/// call says, inside the one catch of an unwinding panic that the module's text states.
pub(crate) fn main() -> ExitCode {
    let program = || {
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let (mut out, mut err) = streams();
        let (bound, signals) = (kestrike::soak::core_bounded, StopRequest::install);
        match run(
            &args,
            version::answer,
            bound,
            signals,
            start,
            &mut out,
            &mut err,
        ) {
            Behind::Ends(status) => status,
            Behind::Stays(why) => stay(why, &mut err),
        }
    };
    match std::panic::catch_unwind(program) {
        Ok(status) => ExitCode::from(status),
        Err(_) => loop {
            std::thread::park();
        },
    }
}
