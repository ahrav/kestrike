//! [`run`] publishes the complete record before writing the first `HOST` line.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::NAME;
use super::figure::Figures;
use super::record;
use super::share;
use super::unit::{self, Host};
use crate::measure::workload::Workload;
use crate::measure::{input, sha256};
use crate::stream::{catch_file_size_signal, emit};
use crate::tools::measure_pair::published;

const GENERATOR_PPM: u64 = 250_000;
const BURST_S: u64 = 20;
const FLAGS: &str = "--owners --run --cycle --workload --commit --executable --record \
                     --generator-ppm --burst-s --burst-bytes";
const ENDED: &str = "--ended takes EXIT=SHA256, an exit status of 0 to 255 and a lowercase SHA-256, and stands once \
                     for each --unit or not at all";
const UNIT: &str = "--unit takes DIR=SERIAL, with a SERIAL of 1 to 20 printable ASCII characters \
                    with no space and no =, or a volume ID";

pub(super) const USAGE: &str = "\
usage: measure-host judge --owners N --unit DIR=SERIAL [--unit DIR=SERIAL]... --run RUN --cycle CYCLE
         --workload FILE --commit COMMIT --executable SHA256 --record FILE [--generator-ppm PPM]
         [--burst-s N] [--burst-bytes N] [--ended EXIT=SHA256]...
       measure-host share --series FILE [--series FILE]... --record FILE
       measure-host start --owner DEVICE=SERIAL@CPUS [--owner ...]... --dir DIR [--load-at-us N] -- PROGRAM
       measure-host run --kind KIND --drive DEVICE=SERIAL@CPUS --ceiling FILE ... --dir DIR
run measures raw drives and the cache on them in pairs, share judges the cache's share of their ceiling and
start runs owners in step. Each of the three words alone prints its text.
On the measurement road this tool stands behind kestrike-measure and ahead of measure-trace:
docs/agents/tools.md, section The measurement road. Section The tool measure-host there states the rest.
judge gives one figure for the N owners that ran in step on this host in this boot, each one run of
kestrike-measure measure or kinds-measure. Run it behind the owners as the directories' user. DIR is an
owner's state directory as its owner left it: no file states its host, its boot or the time namespace of
its stamps, or ties cell-record to the drive of cell-identity. SERIAL is that drive's serial, 1 to 20
printable ASCII characters with no space and no =, or a volume ID (vol and hexadecimal digits); for the
kinds ebs and hdd a volume ID reads alike with and without its hyphen. COMMIT is the starter's word, so
SHA256, the executable's digest as measure-symbols prints it, is held beside it. PPM bounds each owner's
generator share, of saturation alone, 1 to 1000000 and 250000 where unset. No RUN begins with --.
--ended says how each unit's own command ended, once for each --unit and in their order: EXIT is its exit
status, or 128 and a signal's number where that signal ended it, and SHA256 the digest of its RECORD line's
object and line feed, which are the bytes of the record it sealed (sed -n 's/^RECORD //p' OUT | sha256sum, for
its output OUT). The word start keeps both: the exit or signal in start-record and OUT as owner-N.out. Without
--ended the exit of 0 that a cell-record reads is taken as it stands, and it does not prove that the command
exited 0: a command whose seal failed exits 1 and can leave a record of exit 0 at the name. The word run reads
each owner's exit itself and takes no figure where one is not 0.
A drive can serve a burst to the first load that asks for more than it holds. Beside each phase's own rate
the record states under settled the rate behind the burst: behind --burst-s seconds of the shared window, 5
to 86400 and 20 where unset, or for load behind the microsecond by which each owner had ended its own part
of --burst-bytes in it, an equal one, where given. A completion at settled.begin_us itself counts behind
seconds and is left out behind bytes. It is null where fewer than five seconds stand behind them, and where
an owner never ends its part. For saturation it
counts the hits alone.
steady-delivered-ppm is of the time in which steady offered load to every owner, from the shared window's
begin to the least of the owners' last intended sends of a get: the share of the gets due in it, by their
intended send, that ended hit or miss in it. Owners that all answer late read under 1000000 by the gets
they answered behind it. Where no get was due in it the line is absent and the record's ppm is null.
A refusal prints one word, the unit's serial and the reason:
  missing        another count of units than N, or an N of 0 (no unit); a directory that is absent or not
                 read, a link at DIR being followed; one of its three files that is absent, not read or a
                 link; a member of cell-record or cell-identity that is absent or of no form the cell
                 writes; an exit other than 0, read ahead of the kind, the generator and the samples; an
                 exit of 0 beside an EXIT of --ended other than 0, a failure or a hit reported from draining; counts from draining of
                 other phases than those that ran; five phases with no judged line; three phases with
                 one, with a verdict other than none or with a class other than characterization
  doubled        two units of one directory, serial, namespace or owner processor
  another-drive  an identity of another serial than SERIAL
  stale          another run, cycle, commit or executable than the call's, files of another boot, or a
                 cell-record of another digest than --ended gives
  unlike         a form other than 1; another kind, workload digest, stated concurrency or drive span than
                 FILE's; phases other than the five or the first three; units that differ in phases,
                 class, seed, tools digest, the rates of their volumes, shape, clock, compare,
                 pool_bytes, concurrency, fills_in_flight or journal
  serving        for the kind ebs alone, a record whose serving is absent or null: its owner served under a
                 clock that stood still and sent no Report behind its attach gate
  queue          a record whose io.queue states another count of queue pairs than its owner asked; an owner
                 that was granted fewer ends at its attach, and its record reads missing
  generator      a null generator, one whose share its members do not give or is at or above PPM, or one of
                 another saturation than the samples'; for a compare other than edges, compared bytes below
                 the hit bytes or beside none; under edges, compared bytes under 128 a hit or over the
                 records, body and metadata of at most 1 GiB, of the gets that ended hit or error
  judge          a samples file of another digest, run or seed than its record's, or of a short run and of
                 another kind or other phases; one of five phases that measure-judge samples refuses; one
                 of three with a get mismatched or off its tape; or one that no run of the cell writes
  apart          a shared window that is empty or under nine tenths of the shortest owner's span
  idle           an owner with no counted byte in a shared window, or under one tenth of an even share
Files are of another boot where cell-record was last modified ahead of the kernel's btime or cell-samples
ends above this command's CLOCK_MONOTONIC. This is a screen: a wall clock that stepped back and files
copied from another boot or host can pass it, and one that stepped forward can fail this boot's. By the
same screen the namespace of a cell-identity older than btime is null and doubles none. The record's
instance_type and boot_id are those of this command's host. In a line HOST, low and high are the values at
the ranks of a nominal 95 percent interval for independent requests, or null. --record writes one JSON
object to FILE, a new file, also at exit 1; its member exit is the judgment alone.
Exit 0: the record and every line are whole; with standard output closed the command writes the record,
prints no line and exits 0. Exit 1: a refusal, with its record and no HOST line. Exit 2:
a usage fault, another system than Linux on x86-64 or aarch64, a time namespace other than the host's or
not read, SIGXFSZ not caught, an entry at FILE, or a workload file, clock or boot not read; no record. Exit
3: the publication of FILE or the write of the lines failed, and FILE may stand: a sync that fails behind a
whole FILE ends 3 as well. A line that standard error refuses leaves the exit as it is.
";

pub(super) type Call = (Asked, Workload, Host);

pub(super) struct Asked {
    pub(super) owners: u64,
    pub(super) units: Vec<(PathBuf, String)>,
    /// The exit status of each unit's command and the SHA-256 of the record it printed, in the order of `units`, or
    /// none where the caller stated none.
    pub(super) ended: Vec<(u8, String)>,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) workload: PathBuf,
    pub(super) commit: String,
    pub(super) executable: String,
    pub(super) record: PathBuf,
    pub(super) bound_ppm: u64,
    pub(super) burst_s: u64,
    pub(super) burst_bytes: Option<u64>,
}

fn unit(word: &OsString) -> Option<(PathBuf, String)> {
    let bytes = word.as_bytes();
    let at = bytes.iter().rposition(|byte| *byte == b'=')?;
    let serial = std::str::from_utf8(&bytes[at + 1..]).ok()?;
    let short = serial.len() <= 20 || unit::volume(serial).is_some();
    let formed = !serial.is_empty() && short && serial.bytes().all(|byte| byte.is_ascii_graphic());
    let dir = PathBuf::from(OsString::from_vec(bytes[..at].to_vec()));
    (at > 0 && formed).then(|| (dir, serial.to_owned()))
}

fn ended(word: &OsString) -> Option<(u8, String)> {
    let (exit, sealed) = word.to_str()?.split_once('=')?;
    let plain = exit.bytes().all(|byte| byte.is_ascii_digit()) && sha256::is_hex(sealed);
    let exit = exit.parse().ok().filter(|_| plain)?;
    Some((exit, sealed.to_owned()))
}

fn arguments(args: &[OsString]) -> Result<Asked, String> {
    let Some((_, rest)) = args.split_first().filter(|(word, _)| *word == "judge") else {
        return Err("the first word is not judge, share, start or run".to_owned());
    };
    let (mut units, mut all_ended, mut others) = (Vec::new(), Vec::new(), Vec::new());
    let mut words = rest.iter();
    while let Some(flag) = words.next() {
        if flag == "--unit" {
            let named = words.next().and_then(unit);
            units.push(named.ok_or(UNIT)?);
        } else if flag == "--ended" {
            all_ended.push(words.next().and_then(ended).ok_or(ENDED)?);
        } else {
            others.push(flag.clone());
            others.extend(words.next().cloned());
        }
    }
    if !all_ended.is_empty() && all_ended.len() != units.len() {
        return Err(ENDED.to_owned());
    }
    let flags: Vec<&str> = FLAGS.split(' ').collect();
    let values = input::flags::<10>(&others, flags[..].try_into().expect("ten flags"))?;
    let value = |flag: &str| {
        let at = flags.iter().position(|name| *name == flag);
        values[at.expect("a flag of the list")].ok_or(format!("{flag} is missing"))
    };
    let text = |flag: &str, form: &str, held: &dyn Fn(&str) -> bool| {
        let text = value(flag)?.to_str().filter(|text| held(text));
        text.ok_or(format!("{flag} takes {form}"))
            .map(str::to_owned)
    };
    let number = |flag: &str| {
        let plain = |text: &str| {
            text.parse()
                .ok()
                .filter(|held: &u64| held.to_string() == text)
        };
        let number = value(flag)?.to_str().and_then(plain);
        number.ok_or(format!("{flag} takes a whole number in digits alone"))
    };
    let bound = value("--generator-ppm").map(|_| number("--generator-ppm"));
    let bound_ppm = bound.unwrap_or(Ok(GENERATOR_PPM))?;
    if !(1..=1_000_000).contains(&bound_ppm) {
        return Err("--generator-ppm takes 1 to 1000000".to_owned());
    }
    let burst = value("--burst-s").map(|_| number("--burst-s"));
    let burst_s = burst.unwrap_or(Ok(BURST_S))?;
    if !(5..=86_400).contains(&burst_s) {
        return Err("--burst-s takes 5 to 86400".to_owned());
    }
    let burst = value("--burst-bytes").map(|_| number("--burst-bytes"));
    let burst_bytes = burst.map_or(Ok(None), |bytes| bytes.map(Some))?;
    if burst_bytes == Some(0) {
        return Err("--burst-bytes takes 1 or more".to_owned());
    }
    let named = |run: &str| {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        (1..=64).contains(&run.len()) && run.bytes().all(plain)
    };
    let hex = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let commit = |commit: &str| commit.len() == 40 && commit.bytes().all(hex);
    Ok(Asked {
        owners: number("--owners")?,
        units,
        ended: all_ended,
        run: text("--run", "1 to 64 of A-Z a-z 0-9 . _ -", &named)?,
        cycle: number("--cycle")?,
        workload: PathBuf::from(value("--workload")?),
        commit: text("--commit", "40 lowercase hexadecimal digits", &commit)?,
        executable: text("--executable", "a lowercase SHA-256", &sha256::is_hex)?,
        record: PathBuf::from(value("--record")?),
        bound_ppm,
        burst_s,
        burst_bytes,
    })
}

fn prepared(args: &[OsString]) -> Result<Call, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asked = input::admit(os, arch, args, arguments);
    let asked = asked.map_err(|why| format!("{why}\n{USAGE}"))?;
    if asked.record.symlink_metadata().is_ok() {
        return Err(format!("{:?}: an entry stands at --record", asked.record));
    }
    let workload = input::file(&asked.workload, unit::TEXT_MAX_BYTES);
    let read = |bytes: Vec<u8>| Workload::read(&bytes).map_err(|why| why.to_string());
    let workload = workload.and_then(read);
    let workload = workload.map_err(|why| format!("{:?}: {why}", asked.workload))?;
    let host = unit::host(Path::new("/proc/self/ns"))?;
    Ok((asked, workload, host))
}

pub(super) fn said(text: &str, exit: u8) -> u8 {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {text}\n"));
    exit
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return said(&format!("SIGXFSZ cannot be caught: {error}"), 2);
    }
    match args.split_first() {
        Some((word, rest)) if word == "share" => return share::run(rest),
        #[cfg(all(
            target_pointer_width = "64",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        Some((word, rest)) if word == "start" || word == "run" => {
            let run = word == "run";
            return if run {
                super::run::run(top, rest)
            } else {
                super::start::run(rest)
            };
        }
        _ => {}
    }
    judged(args, true)
}

pub(super) fn judged(args: &[OsString], shown: bool) -> u8 {
    let call = match prepared(args) {
        Ok(call) => call,
        Err(why) => return said(&why, 2),
    };
    let judged = unit::read(&call).and_then(|units| Figures::of(&call, units));
    if let Err(refusal) = &judged {
        let serial = refusal.serial.as_deref().unwrap_or("no unit");
        said(&format!("{} {serial}: {}", refusal.word, refusal.why), 1);
    }
    let record = record::text(&call, &judged);
    let lines = judged.as_ref().ok().filter(|_| shown);
    let lines = lines.map(|held| record::lines(&call.1, held));
    let written = published(&call.0.record, &record).and_then(|()| {
        let written = emit(io::stdout().as_fd(), &lines.unwrap_or_default());
        written.map_err(|error| format!("the lines are not written whole: {error}"))
    });
    match written {
        Ok(()) => u8::from(judged.is_err()),
        Err(why) => said(&why, 3),
    }
}
