//! [`run`] publishes the complete record before writing the first `HOST` line.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use super::NAME;
use super::figure::Figures;
use super::record;
use super::unit::{self, Host};
use crate::measure::input;
use crate::measure::workload::Workload;
use crate::stream::{catch_file_size_signal, emit};
use crate::tools::measure_pair::published;

const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const GENERATOR_PPM: u64 = 250_000;
const FLAGS: [&str; 8] = [
    "--owners",
    "--run",
    "--cycle",
    "--workload",
    "--commit",
    "--executable",
    "--record",
    "--generator-ppm",
];

const USAGE: &str = "\
usage: measure-host judge --owners N --unit DIR=SERIAL [--unit DIR=SERIAL]... --run RUN
                          --cycle CYCLE --workload FILE --commit COMMIT --executable SHA256
                          --record FILE [--generator-ppm PPM]
On the measurement road this tool stands behind kestrike-measure and ahead of measure-trace:
docs/agents/tools.md, section The measurement road.
judge gives one figure for the N owners that ran in step on this host in this boot, each one run of
kestrike-measure measure or kinds-measure. DIR is an owner's state directory and SERIAL its drive's
serial, a volume ID with or without its hyphen. Run it behind the owners as the directories' user.
COMMIT is the starter's word, so SHA256, the executable's digest as measure-symbols prints it, is held
beside it. PPM bounds each owner's generator share, 1 to 1000000 and 250000 where unset. A refusal
prints one word, the unit's serial and the reason:
  missing        another count of units than N; a directory, file or member that is absent, not read
                 or of another type; an exit other than 0, with its cut; no judged line at exit 0
  doubled        two units of one directory, serial, namespace or owner processor
  another-drive  an identity of another serial than SERIAL
  stale          another run, cycle, commit or executable than the call's, or files of another boot
  unlike         a form other than 1; another kind or workload digest than FILE's; or units that
                 differ in class, seed, tools digest, the members of the shape or the identity's bytes
  generator      a generator share that is null or at or above PPM
  judge          a samples file of another digest, run or seed than its record's, or one that the
                 reader, the judge or the tape check of measure-judge samples refuses
  apart          a shared window that is empty or under nine tenths of the shortest owner's span
  idle           an owner with no counted byte in a shared window, or under one tenth of an even share
Files are of another boot where cell-record was last modified ahead of the kernel's btime, which a wall
clock that stepped back can hide, or cell-samples ends above this command's CLOCK_MONOTONIC.
The shared window of load, steady and saturation runs from the latest begin_us to the earliest
end_us. A get that hit and an acknowledged fill count where they ended inside it, both ends included.
restart and refill have no figure of the host. A figure is one line HOST of target, value, low and high:
  <kind>.load-throughput, .steady-throughput, .saturation-throughput: bytes a second
  <kind>.request-latency-p50, -p90, -p99: milliseconds of the counted requests of steady over all
    owners, by nearest rank from the intended send; hit-latency-p50, -p90 and -p99 of the hits,
    hit-latency-large-p99 of the largest object's and fill-latency-p99 of the fills. submit- ahead of
    a name counts from the submit. low and high are those of the 95 percent interval, null where no
    rank meets it and above 33554432 requests
  <kind>.steady-delivered-ppm: the gets that ended hit or miss over those that N owners at the
    workload's rate make due, in parts per million; it refuses nothing
--record writes one JSON object to FILE, a new file, also at exit 1, where its figures are null or
empty. clock and shape_selected of an owner are its cell-record's, null where it has none. condition,
ceiling and share are null: no ceiling stands beside the figure.
Exit 0: the record and every line are written whole. Exit 1: a refusal, with its record and no HOST
line. Exit 2: a usage fault, another system than 64-bit Linux, a workload file, clock or boot that is
not read, or an entry at FILE; no record is written. Exit 3: a write failed.
";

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
        return Err("the first word is not judge".to_owned());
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
        let value = at.and_then(|at| values[at]);
        value.ok_or(format!("{flag} is missing"))
    };
    let text = |flag: &str| {
        let text = value(flag)?.to_str().map(str::to_owned);
        text.ok_or(format!("{flag} takes a text of UTF-8 bytes"))
    };
    let number = |flag: &str| {
        let written = text(flag)?;
        let number = written.parse().ok();
        let plain = number.filter(|number: &u64| number.to_string() == written);
        plain.ok_or(format!("{flag} takes a whole number in digits alone"))
    };
    let bound = value("--generator-ppm").map(|_| number("--generator-ppm"));
    let bound_ppm = bound.unwrap_or(Ok(GENERATOR_PPM))?;
    if !(1..=1_000_000).contains(&bound_ppm) {
        return Err("--generator-ppm takes 1 to 1000000".to_owned());
    }
    Ok(Asked {
        owners: number("--owners")?,
        units,
        run: text("--run")?,
        cycle: number("--cycle")?,
        workload: PathBuf::from(value("--workload")?),
        commit: text("--commit")?,
        executable: text("--executable")?,
        record: PathBuf::from(value("--record")?),
        bound_ppm,
    })
}

fn prepared(asked: Asked) -> Result<(Asked, Workload, Host), String> {
    if asked.record.symlink_metadata().is_ok() {
        return Err(format!("{:?}: an entry stands at --record", asked.record));
    }
    let workload = input::file(&asked.workload, WORKLOAD_MAX_BYTES);
    let workload = workload.and_then(|bytes| {
        let read = Workload::read(&bytes);
        read.map_err(|refusal| refusal.to_string())
    });
    let workload = workload.map_err(|why| format!("{:?}: {why}", asked.workload))?;
    Ok((asked, workload, Host::read()?))
}

fn said(text: &str) {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {text}\n"));
}

pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        said(&format!("SIGXFSZ cannot be caught: {error}"));
        return 2;
    }
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let asked = input::admit(os, arch, args, arguments);
    let asked = asked.map_err(|why| format!("{why}\n{USAGE}"));
    let (asked, workload, host) = match asked.and_then(prepared) {
        Ok(prepared) => prepared,
        Err(why) => {
            said(&why);
            return 2;
        }
    };
    let judged = unit::read(&asked, &workload, &host)
        .and_then(|units| Figures::of(&asked, &workload, &host, units));
    if let Err(refusal) = &judged {
        let serial = refusal.serial.iter().map(|serial| format!(" {serial}"));
        let serial: String = serial.collect();
        said(&format!("{}{serial}: {}", refusal.word, refusal.why));
    }
    let record = record::text(&asked, &workload, &host, &judged);
    let lines = judged
        .as_ref()
        .map(|figures| record::lines(&workload, figures));
    let written = published(&asked.record, &record).and_then(|()| {
        let written = emit(io::stdout().as_fd(), &lines.unwrap_or_default());
        written.map_err(|error| format!("the lines are not written whole: {error}"))
    });
    if let Err(why) = written {
        said(&why);
        return 3;
    }
    u8::from(judged.is_err())
}
