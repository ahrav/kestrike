//! The program's words and its run: `measure SETTINGS` and `load SETTINGS`, each with two
//! further words or none, the two digests of the owner's patch set as the run's order states
//! them. `load` is the same run, for the exercise of an owner's loss under a client's load.
//!
//! A run reads its settings file, its plan and its tape, starts the hosted client, waits for
//! the first active session, creates the samples file and drives the tape through the adapter.
//! Behind the driver's return it prints one line for each measured phase the driver began,
//! `statuses`, the phase's word and the phase's failed puts by wire status as a JSON object, in
//! which `none` names the puts that failed with no status: a completion that read failed with
//! none, and a put whose submit found admission closed for good. A put that ends otherwise is
//! counted nowhere. A phase with no line was not reached, which is no count of zero, and the
//! read-back, which opens no phase, has no line.
//! Behind a file that closed it then prints `samples_sha256`, a space and the SHA-256 of the
//! bytes the driver wrote into the file, as the driver's dry run prints it.
//!
//! The exit status is 0 where the samples file closed, and under `load` also where the driver
//! stopped at a read-back that was no hit; 1 for every other stop of the driver and for a line
//! that is not written whole; and 2 for a fault of the words, of an input or of the start.
//!
//! The program stops the client it started, in ordinary code and inside one guard. Behind the
//! run it writes the run's lines and its sentence, then calls the runtime's stop and reads no
//! member of the stop's report: the exit status is the run's. The stop does not return where
//! the runtime contains, as where the port's stop stays unproven, and the process then stays
//! with every line of the run written. The guard is one catch of an unwinding panic around the
//! whole of the program, from the read of its words to the stop. A panic that unwinds to it,
//! the polling thread's own among them, which the stop hands on, has dropped the runtime on its
//! way where one was started, and the drop takes the stop's path. The program then parks for
//! good and gives no exit status: the process stays, with its memory, until it is ended from
//! outside. The guard takes a panic of a build whose panics unwind, as the workspace's profiles
//! build; a build whose panics abort unwinds no frame and runs no stop.
//!
//! Three limits of the program:
//!
//! - NO SIGNAL HANDLER: the program installs none, and the runtime installs none of its own. A
//!   signal whose action ends the process ends it with no stop: the release does not run, the
//!   port's stop is not proven and the host is left as a death by signal leaves it. A thread
//!   of the runtime that parks sets `SIGINT`, `SIGHUP` and `SIGQUIT` to ignore for the whole
//!   process.
//! - THE THREE FILES ARE READ WHOLE: the settings file, the plan and the tape are each read
//!   into memory to their end, with no check of the file's owner, mode or kind and no bound on
//!   its size.
//! - NO TURN AT A BOUND: at a phase's bound the adapter takes snapshots of the handle's
//!   counters with no turn between them, until one holds a read of the port at or behind the
//!   bound or `port_wait_us` has passed. For that span it takes no open ticket and submits no
//!   held request again.
//!
//! Invariant owned by this module:
//!
//! - ACTIVATION FIRST: the driver is called, and with it the first key of the tape is offered,
//!   only behind a read of the handle's counters in which a peer row shows an active session.
//!   Where none does inside `start_wait_us`, or the client does not start, the run ends at
//!   status 2 with no samples file created and no request submitted.

use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;

use kestrike::native::hosted::start;
use sha2::{Digest as _, Sha256};

use super::adapter::{Adapter, Hosted, Statuses};
use super::driver::{Stop, drive};
use super::plan::Plan;
use super::samples::{Cause, Pair, Patches, Phase};
use super::settings::Settings;
use super::tape::Tape;

const NAME: &str = "kestrike-end-to-end";

const USAGE: &str = "usage: kestrike-end-to-end measure SETTINGS [OWNER_INSTALL OWNER_COMMIT]
       kestrike-end-to-end load SETTINGS [OWNER_INSTALL OWNER_COMMIT]
Runs the measuring driver over a hosted client and creates the driver's samples file. SETTINGS
is a file of lines, each a name, a space and a value, with no default: the paths plan, tape and
samples, every value of the hosted client's configuration, the adapter's settings and the
owner's composition as the run's order states it. OWNER_INSTALL and OWNER_COMMIT are the two
digests of the owner's patch set as the order states them, each 64 lowercase hexadecimal
digits; without them the samples header states no pair for the owner. load is the same run
and ends at status 0 also where the driver stops at a read-back that is no hit.";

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
/// form, a file that is not read or is refused by its reader, and a count of the adapter's
/// slots under the plan's concurrency, with which a run could not hold the workload's width.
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
    let read = |path: &Path| {
        let text = fs::read_to_string(path);
        text.map_err(|error| format!("{}: {error}", path.display()))
    };
    let named = |path: &Path, reason: String| format!("{}: {reason}", path.display());
    let file = Path::new(file);
    let settings = Settings::read(&read(file)?).map_err(|reason| named(file, reason))?;
    let plan = Plan::read(&read(&settings.plan)?);
    let plan = plan.map_err(|reason| named(&settings.plan, reason))?;
    let tape = Tape::read(&read(&settings.tape)?, plan);
    let tape = tape.map_err(|reason| named(&settings.tape, reason))?;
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

/// The run of `order` behind the client's start, over `hosted`: waits for the first active
/// session as ACTIVATION FIRST holds it, creates the samples file, drives the tape through an
/// adapter and prints the run's lines on `out`.
pub(super) fn ran<H: Hosted>(hosted: H, order: &Order, out: &mut dyn Write) -> Ended {
    let (settings, began_us) = (&order.settings, hosted.now_us());
    let mut rows = hosted.active();
    while rows != Some(true) {
        if hosted.now_us().saturating_sub(began_us) >= settings.start_wait_us {
            let seen = match rows {
                None => "the handle's counters hold no peer row",
                Some(_) => "no peer row of the handle's counters shows an active session",
            };
            let wait = "inside start_wait_us, so no request was submitted";
            return (2, Some(format!("{seen} {wait}")));
        }
        std::hint::spin_loop();
        rows = hosted.active();
    }
    // The file is created new, with no write bit for the group or for others.
    let mut options = OpenOptions::new();
    let created = options.write(true).create_new(true).mode(0o644);
    let file = match created.open(&settings.samples) {
        Ok(file) => file,
        Err(error) => return (2, Some(format!("{}: {error}", settings.samples.display()))),
    };
    let mut adapter = Adapter::new(hosted, settings.tuning, settings.members.clone());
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
        // Under `load` a read-back that is no hit is the exercise's own end.
        Err(
            stop @ Stop::Failed {
                phase: Phase::ReadBack,
                cause: Cause::Miss | Cause::Refused | Cause::Error,
                ..
            },
        ) if order.load => (0, Some(stop.to_string())),
        Err(stop) => (1, Some(stop.to_string())),
    };
    match out.write_all(lines.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => (status, said),
        Err(error) => (1, Some(format!("a line is not written whole: {error}"))),
    }
}

/// Writes a run's sentence on the error stream and gives its exit status.
fn closed((status, said): Ended) -> ExitCode {
    if let Some(said) = said {
        let _ = writeln!(io::stderr(), "{NAME}: {said}");
    }
    ExitCode::from(status)
}

/// The program: reads its words, starts the hosted client, runs the order over its handle and
/// stops the client, inside the one guard the module's text states.
pub(crate) fn main() -> ExitCode {
    let program = || {
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let client = Pair::new(spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES);
        let order = match client.and_then(|client| order(&args, client)) {
            Ok(order) => order,
            Err(reason) => return closed((2, Some(reason))),
        };
        let runtime = match start(order.settings.config.clone()) {
            Ok(runtime) => runtime,
            Err(refused) => {
                let reason = format!("the hosted client did not start: {refused:?}");
                return closed((2, Some(reason)));
            }
        };
        // The run's sentence is written ahead of the stop, which a containment does not
        // return from.
        let status = closed(ran(runtime.handle(), &order, &mut io::stdout()));
        drop(runtime.stop());
        status
    };
    match std::panic::catch_unwind(program) {
        Ok(status) => status,
        Err(_) => loop {
            std::thread::park();
        },
    }
}
