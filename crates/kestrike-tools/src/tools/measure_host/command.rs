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

const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const GENERATOR_PPM: u64 = 250_000;
const BURST_S: u64 = 20;
const FLAGS: [&str; 10] = [
    "--owners",
    "--run",
    "--cycle",
    "--workload",
    "--commit",
    "--executable",
    "--record",
    "--generator-ppm",
    "--burst-s",
    "--burst-bytes",
];

const USAGE: &str = "\
usage: measure-host judge --owners N --unit DIR=SERIAL [--unit DIR=SERIAL]... --run RUN
                          --cycle CYCLE --workload FILE --commit COMMIT --executable SHA256
                          --record FILE [--generator-ppm PPM] [--burst-s N] [--burst-bytes N]
       measure-host share --series FILE [--series FILE]... --record FILE
       measure-host start --owner DEVICE=SERIAL@CPUS [--owner ...]... --dir DIR [--load-at-us N] -- PROGRAM
       measure-host run --kind KIND --drive DEVICE=SERIAL@CPUS --ceiling FILE ... --dir DIR
run measures raw drives and the cache on them in pairs, share judges the cache's share of their ceiling and
start runs owners in step. Each of the three words alone prints its text.
On the measurement road this tool stands behind kestrike-measure and ahead of measure-trace:
docs/agents/tools.md, section The measurement road.
judge gives one figure for the N owners that ran in step on this host in this boot, each one run of
kestrike-measure measure or kinds-measure on the host's clocks. Run it behind the owners as the
directories' user. The guide's section The tool measure-host states what each line and the record hold.
DIR is an owner's state directory as its owner left it: no file states its host, boot or clock, or ties
cell-record to the drive of cell-identity. SERIAL is that drive's serial; for the kinds ebs and hdd a volume
ID reads alike with and without its hyphen. COMMIT is the starter's word, so SHA256, the executable's
digest as measure-symbols prints it, is held beside it. PPM bounds each owner's generator share, which is
of saturation alone, 1 to 1000000 and 250000 where unset.
A drive can serve a burst to the first load that asks for more than it holds. Beside each phase's own rate
the record states under settled the rate behind the burst: behind --burst-s seconds of the shared window, 5
to 86400 and 20 where unset, or for load behind the first --burst-bytes bytes that ended in it, where given.
It is null where fewer than five seconds stand behind them. For saturation it counts the hits alone.
A refusal prints one word, the unit's serial and the reason:
  missing        another count of units than N (no unit); a directory, file or member that is absent, not
                 read, a link or of no known form; an exit other than 0, which is read ahead of the kind,
                 the generator and the samples; an exit of 0 beside a failure or, for five phases, with
                 no judged line
  doubled        two units of one directory, serial, namespace or owner processor
  another-drive  an identity of another serial than SERIAL
  stale          another run, cycle, commit or executable than the call's, or files of another boot
  unlike         a form other than 1; another kind, workload digest or drive span than FILE's; phases other
                 than the five or the first three; or units that differ in phases, class, seed, tools
                 digest, shape, clock, compare or journal
  queue          an owner that held another count of queue pairs than it asked
  generator      a null generator, one whose share its members do not give, one of another saturation
                 than the samples', or a share at or above PPM
  judge          a samples file of another digest, run or seed than its record's; one that the reader, the
                 judge or the tape check of measure-judge samples refuses; or a phase with a size the tape
                 does not give, a load fill not acknowledged or an end that the cell does not write
  apart          a shared window that is empty or under nine tenths of the shortest owner's span
  idle           an owner with no counted byte in a shared window, or under one tenth of an even share
Files are of another boot where cell-record was last modified ahead of the kernel's btime or cell-samples
ends above this command's CLOCK_MONOTONIC. This is a screen: a wall clock that stepped back and files
copied from another boot or host can pass it, and one that stepped forward can fail this boot's. The
namespace of a cell-identity older than btime is null and doubles none. In a line HOST, low and high are
the values at the ranks of a nominal 95 percent interval, or null. --record writes one JSON object to FILE,
a new file, also at exit 1; its member exit is the judgment alone.
Exit 0: the record and every line are written whole. Exit 1: a refusal, with its record and no HOST
line. Exit 2: a usage fault, another system than 64-bit Linux, a workload file, clock or boot that is not
read, a time namespace other than the host's, or an entry at FILE ahead of the reads; no record is
written. Exit 3: a write failed, and FILE may stand.
";

pub(super) type Call = (Asked, Workload, Host);

pub(super) struct Asked {
    pub(super) owners: u64,
    pub(super) units: Vec<(PathBuf, String)>,
    pub(super) run: String,
    pub(super) cycle: u64,
    workload: PathBuf,
    pub(super) commit: String,
    pub(super) executable: String,
    record: PathBuf,
    pub(super) bound_ppm: u64,
    pub(super) burst_s: u64,
    pub(super) burst_bytes: Option<u64>,
}

fn unit(word: &OsString) -> Option<(PathBuf, String)> {
    let bytes = word.as_bytes();
    let at = bytes.iter().rposition(|byte| *byte == b'=')?;
    let serial = std::str::from_utf8(&bytes[at + 1..]).ok()?;
    let formed = !serial.is_empty() && serial.bytes().all(|byte| byte.is_ascii_graphic());
    let dir = PathBuf::from(OsString::from_vec(bytes[..at].to_vec()));
    (at > 0 && formed).then(|| (dir, serial.to_owned()))
}

fn arguments(args: &[OsString]) -> Result<Asked, String> {
    let Some((_, rest)) = args.split_first().filter(|(word, _)| *word == "judge") else {
        return Err("the first word is not judge, share, start or run".to_owned());
    };
    let (mut units, mut others) = (Vec::new(), Vec::new());
    let mut words = rest.iter();
    while let Some(flag) = words.next() {
        if flag == "--unit" {
            let named = words.next().and_then(unit);
            units.push(named.ok_or("--unit takes DIR=SERIAL")?);
        } else {
            others.push(flag.clone());
            others.extend(words.next().cloned());
        }
    }
    let values = input::flags(&others, FLAGS)?;
    let value = |flag: &str| {
        let at = FLAGS.iter().position(|name| *name == flag);
        at.and_then(|at| values[at])
            .ok_or(format!("{flag} is missing"))
    };
    let text = |flag: &str, form: &str, held: &dyn Fn(&str) -> bool| {
        let text = value(flag)?.to_str().filter(|text| held(text));
        text.map(str::to_owned)
            .ok_or(format!("{flag} takes {form}"))
    };
    let number = |flag: &str| {
        let plain = |text: &str| text.parse().is_ok_and(|held: u64| held.to_string() == text);
        let text = text(flag, "a whole number in digits alone", &plain)?;
        text.parse::<u64>().map_err(|error| error.to_string())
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
    let workload = input::file(&asked.workload, WORKLOAD_MAX_BYTES);
    let read = |bytes: Vec<u8>| Workload::read(&bytes).map_err(|why| why.to_string());
    let workload = workload.and_then(read);
    let workload = workload.map_err(|why| format!("{:?}: {why}", asked.workload))?;
    Ok((asked, workload, unit::host()?))
}

pub(super) fn said(text: &str) {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {text}\n"));
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        said(&format!("SIGXFSZ cannot be caught: {error}"));
        return 2;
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
        Err(why) => {
            said(&why);
            return 2;
        }
    };
    let judged = unit::read(&call).and_then(|units| Figures::of(&call, units));
    if let Err(refusal) = &judged {
        let serial = refusal.serial.as_deref().unwrap_or("no unit");
        said(&format!("{} {serial}: {}", refusal.word, refusal.why));
    }
    let record = record::text(&call, &judged);
    let lines = judged.as_ref().ok().filter(|_| shown);
    let lines = lines.map(|held| record::lines(&call.1, held));
    let written = published(&call.0.record, &record).and_then(|()| {
        let written = emit(io::stdout().as_fd(), &lines.unwrap_or_default());
        written.map_err(|error| format!("the lines are not written whole: {error}"))
    });
    if let Err(why) = written {
        said(&why);
        return 3;
    }
    u8::from(judged.is_err())
}
