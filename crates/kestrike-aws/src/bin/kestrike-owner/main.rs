//! `kestrike-owner`, the owner process of one attached cache volume on a lab host.
//!
//! A default build refuses every invocation with exit status 2: it prints one line on standard error, its
//! refusal, reads no argument and no file, and opens no device, table or store. Ahead of the line it sets the
//! three signals a write can be answered with ignored, by the C library's call and with no item of the kernel
//! crate, so the status is 2 also where standard error refuses the write, as a file at its size limit does:
//! no complete line is owed there, the stream holds none of it or a prefix of it, and standard output stays
//! empty; where a signal's action cannot be set it writes nothing and exits 2. A pipe
//! that takes no write holds the process. A build under the lab cfg prints
//! the lab line first, which says that the program is a lab build, names the cfg and ends with two digests of the
//! native patch set, the linked install's and the build's. The digests are constants of the build, which the
//! kernel crate's `native` module states, so the line is printed with no file read. Ahead of the line a lab
//! build sets the three signals a write can be answered with ignored, so the line is its first output and,
//! where the three are set, no write of it ends or stops the process. The line is a notice to the
//! reader of standard error: where its write fails, the result is dropped and the build goes on as it would
//! behind a line that was written.
//! The lab build recognizes fourteen commands: `init`, `reset`, `format-set`, `retire`, `abandon`, `run`, `supervise`,
//! `status`, `launch`, `start`, `kill`, `supervised-restart`, `stop` and `page`. Beside them it answers `--version`
//! and `-V`, each only as the command line's one word: behind the lab line it writes one line to standard output,
//! `kestrike-owner` and the source revision its build command recorded in `KESTRIKE_SOURCE_REVISION`, through the
//! kernel crate's `version::answer` with no format line. Its status is 0 behind a complete write of a recorded
//! revision's line, and not for the option alone. A build whose command recorded
//! none exits with status 1 behind one of three ends: where the answer cannot block `SIGXFSZ`, it writes neither
//! of its lines; behind a complete write of the line with `unrecorded` in the revision's place, it tries a line
//! on standard error that names the variable; and where it cannot make its own handle of standard output, or
//! the write on that handle fails, it tries a line on standard error that states that error in the other's
//! place. The first and the third end are a recorded revision's as well, at status 1. All of these are ends
//! of a process that reached `main`: a lab build links the native install, whose processor check can end a
//! start ahead of `main`, with its own refusal tried on standard error, its own status, 126, and neither the
//! lab line nor a version line (`crates/spdk-sys/native/cpu.c`).
//! With a word behind it, or behind another word, the option is read as any other word at that place: the
//! entry chooses the module and hands it the words as it does with no option among them. One such command
//! line can end otherwise for the option all the same: `start --config FILE -- PROGRAM -V`, where PROGRAM is
//! this lab build by its absolute path, starts that program with `-V` as its one word, which answers it, and
//! `start` goes by that program's status, as it does for every program of its caller. No word behind `--` is
//! scanned for an option. For an empty argument list, an unknown
//! first argument, a version option with a word behind it among them, or `format-set` with trailing arguments, it
//! tries `UNANSWERED` on standard error and exits with
//! status 2, whether that stream took the line or not: the
//! default build's refusal says that the build constructs no host gate, and a lab build's `run` constructs
//! both gates; a lab build's `supervise` makes a host gate as well, for the agent of its supervisor's shell
//! (`supervised_agent` of `kestrike::bind`). The serving composition of `kestrike::host` stands
//! behind the host gate and the standby gate, whose lab constructors compile under the lab cfg alone. No
//! manifest, Cargo configuration,
//! workflow or unit file sets that cfg, so no shipped build of this binary is an owner. On 64-bit Linux, the one
//! target on which this package depends on the kernel crate, a build that receives the cfg from its environment
//! fails at that crate's lab guard, in the host gate's file, unless the environment also names the cfg's setter
//! in the guard's marker, a variable that a setter gives to its build's environment and to no compiler flags.
//!
//! Under the lab cfg the test build of this target holds the lab cases (`lab_tests`), which construct both gates
//! from the qualification of a verified assignment, the cases of the word `run` and the cases of the words
//! `supervise` and `status` (`supervise_tests`), with those of the word `launch`, of the exercise's four
//! words and of the word `page`.
//! Under the lab cfg the binary also answers the three words of its lab module (`lab`), `init`, `reset` and
//! `format-set`, behind its lab line. The three construct no gate, serve no volume and open no device; `init` and
//! `reset` each load the configuration their command line names and work on the files and the store records that
//! the lab module's documentation lists, and `format-set` prints the format set the build declares, under the
//! SHA-256 of the regular file at `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel
//! started, the program's executable where the program is started by that executable's path, on standard
//! output and reads nothing else.
//! `retire` and `abandon` use `kestrike::failover::acts` to operate on the state directory's store.
//! `run` executes one owner incarnation. It first validates its command line, the named configuration, its key file
//! and the startup planning inputs. It then
//! reads the mark of the boot under the state directory's owner lock, constructs both gates from the
//! qualification of the state directory's verified assignment, and serves the volume of its mappings through
//! the incarnation function, behind the bound claim of the mapped device entry. The bound claim requires the
//! instance mark recorded at bind time and rejects every format 4 entry before dataplane acquisition.
//! The seventh, the eighth and the ninth word, `supervise`, `status` and `launch`, and the fourteenth, `page`,
//! are the module `supervise`.
//! `supervise` is the owner's supervisor, the command of the
//! unit `kestrike-owner@.service`: a parent process that starts each incarnation of one volume's owner as its
//! child `run`, takes that child's statuses from a status pipe and publishes them to the volume's status
//! cell, reads each end through the child's process descriptor and starts the next behind it, after a
//! backoff or, behind a planned end of a run of 50 s or longer, with no wait, until it is asked to stop or a child ends with a status that waits for an operator. It opens no
//! device. `status` reads the supervisor's record, prints its newest start with that start's latest phase,
//! its newest end and the lines that start's child left in it, and opens no device. `launch` reads three
//! digests and writes nothing but its three lines, to its standard output: the executable that answers it,
//! from its own image; the digest that the newest complete start in the part of the record it examines
//! states for the file that start's child executed when its supervisor opened it; and the file at the path
//! the kernel names for this invocation's executable at that lookup, which it opens only where a pin of
//! the entry shows a regular file. Each line states a digest that was read or
//! `unread` with its cause. The first is the running supervisor's own digest only where that supervisor
//! was started from the same file and the file was not replaced since, which the word does not show.
//! The tenth to the thirteenth word are the module `exercise`, the commands of the exercise on a lab host pair. `start`
//! runs the bind command its words give it, asks the supervisor's unit to start behind a bind that ended at
//! status 0, and ends at 0 once the supervisor's record shows its newest child serving, with no end and no
//! custody line of it, and that child's process runs; it ends at status 1, behind one line that names the
//! child, where that child has no end, keeps its custody and its process runs, a process held to the
//! process ID, the start tick and the command line of its `start` line: over a parked child whose `start`
//! line holds no start tick it waits on. `kill` sends `SIGKILL`
//! to the record's newest child alone, through a descriptor held to the identity the record states of it.
//! `supervised-restart` starts nothing and prints, from the record, the times of the restart behind a
//! kill; it ends at status 1 over the record's newest child, whatever its volume, where that child has no
//! end and keeps its custody while its process runs, in two cases: where no kill file names a child of
//! the record, as `start` ends over such a child, and where the record shows the killed child's end by
//! signal 9 and no child of the killed one's volume served behind it. In the second case
//! that end is one look's reading, as the module states (WAITS-HAVE-NO-BOUND). `stop` asks the unit to
//! stop and ends once it reads
//! inactive. None of the four starts an owner.
//! The words themselves open no device and take no owner lock; `start` runs the bind command its caller
//! gives, which acts on what its own words name, and no word checks that those name the configuration's
//! volume or state directory; the child that `kill` ends holds its device.
//! `page` hands one request for a reading of the volume's statistics page, for the run and the edge its
//! command line names, to the owner that serves the state directory on the same host, through files of
//! that directory, and prints that owner's answer, the lines of the raw volume case, on standard output.
//! It takes no gate, no owner lock and no device.

use std::io::Write;
use std::process::ExitCode;

#[cfg(kestrike_lab)]
mod exercise;
#[cfg(kestrike_lab)]
mod lab;
#[cfg(all(test, kestrike_lab))]
mod lab_tests;
#[cfg(kestrike_lab)]
mod run;
#[cfg(kestrike_lab)]
mod supervise;
#[cfg(all(test, kestrike_lab))]
mod supervise_tests;

/// The refusal's line: the one line a default build prints. A build under the lab cfg prints it at no command
/// line: `answered` gives a status for every one, and `main` returns that status ahead of the statement that
/// writes this line.
const REFUSAL: &str = "kestrike-owner: refused: this build constructs no host gate, so it serves no volume and opens no device, table or store";

/// The first line a build under the lab cfg prints, up to the pair that ends it: the words that say the program
/// is a lab build and name the cfg, one space and `patches=`. Behind them the line holds two digests of the
/// native patch set, the one the linked install's build record states ahead of the one of the checkout the
/// build read, as `lab::pair` writes them. Two acts of the process stand ahead of the line, the collection of
/// its words and the setting of the write signals, and neither reads or writes a file. `answered` hands the
/// line over in one buffer, its line feed with it, and one `write_all`, so a stream that takes that write whole
/// shows no other writer's bytes inside the line.
#[cfg(kestrike_lab)]
const LAB: &str = "kestrike-owner: lab build: this binary was compiled under the cfg kestrike_lab; it stays on the lab host that built it and is no release artifact patches=";

#[cfg(kestrike_lab)]
const UNANSWERED: &str = "kestrike-owner: refused: this lab build answers the words init, reset, retire, abandon, run, supervise, status, launch, start, kill, supervised-restart, stop and page, and this command line opens with none of them";

/// The source revision the build command recorded in `KESTRIKE_SOURCE_REVISION`, which a lab build writes for
/// a version option: `None` where the command gave no value or the empty one. A nonempty value that is text
/// and stands outside the kernel crate's REVISION-FORM fails the build here, in the constant's evaluation. A
/// value that is no text fails it one step ahead, at `option_env!`, the look-up of the variable.
#[cfg(kestrike_lab)]
const REVISION: Option<&str> = kestrike::version::revision(option_env!("KESTRIKE_SOURCE_REVISION"));

/// For an empty argument list, an unknown first argument, or `format-set` with trailing arguments, the lab build
/// tries `UNANSWERED` on standard error and exits with status 2, whether that stream took the line or not.
/// `--version` and `-V` are answered where one
/// of them is the command line's one word, with the status of the kernel crate's `version::answer` for
/// `REVISION` and no format: 0 behind a recorded revision's line that standard output took whole, and 1
/// otherwise, at each end that the root's comment lists. At every other place each is a word like any
/// other: ahead of further words an
/// unknown first argument, behind `format-set` a trailing argument, and behind another lab word a word of
/// the command line that word's module judges.
///
/// The entry ignores the three write signals ahead of the lab line and of every lab word
/// (`ignore_write_signals`). `init` writes its provisioning files while it holds the
/// owner lock. `init` and `reset` write their lines behind the lock's release, and so does `run` its last
/// line, but for a run whose release was held, which keeps the lock to its end. Under the lock `run` writes
/// the lines its incarnation and its port hand to its two handoffs, whose drain threads write them, the one
/// line of a process it keeps, and the native environment its own log. `supervise` appends its record's lines and
/// replaces the open file while a child of its own runs and, where its shell built an agent, replaces the
/// file `report` of the state directory with each report the agent seals. Each such write can meet a
/// file at its size limit, a pipe whose reader closed, or a terminal that
/// stops a background writer. With the three ignored, a write at the limit or to the closed pipe fails as a
/// write and one to the terminal goes through, the lab line's among them: none of the three signals ends or
/// stops `init` or `run` under the lock or `supervise` over its child, and a word's status stands behind a
/// line its stream refused, for `format-set` the status of a set that could not be written.
///
/// Where a signal's action cannot be set, the lab line is still written first, no word is tried and no
/// version option is answered: the line
/// that says so goes to standard error behind the lab line and the status is the lab module's for a command
/// that ended short. That end is the entry's and no end of a word, whatever the first word is: the lab
/// module's statuses, the table of `run`, the statuses of `supervise` and the exercise's hold none of it, and
/// their words for status 1, which follow an accepted
/// configuration, do not describe it. Its two lines are written with at least one of the three signals at the
/// action the process started with, so a write that such a signal answers can still end or stop the process
/// there, with no lock held.
#[cfg(kestrike_lab)]
fn answered(words: &[std::ffi::OsString]) -> Option<u8> {
    let signals = kestrike::native::ignore_write_signals();
    let _ = std::io::stderr()
        .lock()
        .write_all(format!("{LAB}{}\n", lab::pair(kestrike::native::PATCHES)).as_bytes());
    if let Err(error) = signals {
        let line = format!("kestrike-owner: the write signals: {error}");
        let _ = writeln!(std::io::stderr().lock(), "{line}");
        return Some(lab::FAILED);
    }
    let answer = match words.first().and_then(|word| word.to_str()) {
        Some("format-set") => lab::format_set(words.iter().skip(1).cloned(), || {
            kestrike::failover::rollout::print::word("kestrike-owner")
        }),
        Some("--version" | "-V") if words.len() == 1 => {
            Some(kestrike::version::answer("kestrike-owner", REVISION, &[]))
        }
        _ => lab::invoked(words)
            .or_else(|| run::invoked(words))
            .or_else(|| supervise::invoked(words))
            .or_else(|| exercise::invoked(words)),
    };
    Some(answer.unwrap_or_else(|| {
        let _ = writeln!(std::io::stderr().lock(), "{UNANSWERED}");
        lab::REFUSED
    }))
}

fn main() -> ExitCode {
    #[cfg(kestrike_lab)]
    if let Some(status) = answered(&std::env::args_os().skip(1).collect::<Vec<_>>()) {
        return ExitCode::from(status);
    }
    #[cfg(not(kestrike_lab))]
    for signal in [libc::SIGXFSZ, libc::SIGPIPE, libc::SIGTTOU] {
        // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of
        // `signal` alone.
        if unsafe { libc::signal(signal, libc::SIG_IGN) } == libc::SIG_ERR {
            return ExitCode::from(2);
        }
    }
    let _ = writeln!(std::io::stderr().lock(), "{REFUSAL}");
    ExitCode::from(2)
}
