use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::super::command::said;
use super::super::record::or_null;
use super::super::share::members;
use super::super::unit::listed;
use super::gate::WORDS;
use super::held::holder;
use super::owners::{Asked, CPUS_BELOW, KIND, LOCAL, OWN, Owner, Ran};
use crate::environ::{self, Environ};
use crate::hardware_host::{Clocks, System};
use crate::measure::input;
use crate::measure::tape::quoted;
use crate::process::{self, INTERRUPT};
use crate::tools::measure_pair::published;
use crate::tools::measure_raw::processors;

const CPUS_LEAST: usize = 2;
const SLACK_S: u64 = 120;
const LIMIT_MAX_S: u64 = 604_800;
const RECORD: &str = "start-record";
const NODE: &str = "/sys/devices/system/node/node0/hugepages/hugepages-2048kB/free_hugepages";

const USAGE: &str = "\
usage: measure-host start --owner DEVICE=SERIAL@CPUS [--owner DEVICE=SERIAL@CPUS]... --dir DIR
                          [--load-at-us N] -- PROGRAM [ARGUMENT]...
start runs PROGRAM once for each owner on this host, in step through each one's step gate, and waits for all
of them. PROGRAM is kestrike-measure measure in a run of the kind ebs, and kestrike-measure kinds-measure with
KESTRIKE_CELL_KIND set to nvme or hdd for those kinds. This command's environment holds the variables that
the owners share, KESTRIKE_CELL_LIMIT_S among them. The command adds each owner's own and refuses one that is
set already: KESTRIKE_CELL_DEVICE and _ADMITTED_SERIAL from --owner; _STATE, a new directory of mode 0700 in
DIR; _STEP, the ends of two pipes that no other owner inherits; and _HUGEPAGES, an equal share of node 0's
free 2 MiB pages. Where KESTRIKE_CELL_KIND is set it also adds _SERIAL, the drive's serial, and _VOLUME, a
cache name made from that serial; an st1 volume gets its volume ID as _VOLUME and no _SERIAL.
DIR is a new directory, which the command makes.
CPUS is a list as 0-3,8 of two processors or more below 128, on which the owner alone runs. The measuring
thread takes the one it starts on, and the others hold its helpers.
No owner starts while a drive is held: the command asks every 200 ms, for 180 seconds at the most, whether a
process has a drive open or udev holds events back, and starts all owners once two asks in a row find none.
udev opens a drive again behind a writer's close, and an owner refuses to bind a drive that anyone has open.
An owner writes a phase's word when it is ready for the phase. The command writes the word back to all once
every owner's stands, and load not before --load-at-us, microseconds of CLOCK_MONOTONIC. The words are load,
steady, saturation, restart and refill, or the first three where KESTRIKE_CELL_ENDS reads saturation.
An owner that ends its gate early or writes another word closes every gate, and so do SIGINT, SIGTERM and
SIGHUP to this command: each owner then ends by itself at its next wait. The command signals no owner. On a
host with no IOMMU a killed owner leaves its drive able to write to memory. An owner's own limit ends it, and
the command waits at most that limit and 120 seconds more; it then ends, names the owner and leaves it running.
DIR keeps each owner's state directory owner-N, its standard output owner-N.out and error owner-N.err, and
start-record, one JSON object with the count of asks, each release's instant, each owner's exit or signal, and the refusal, which
ends with the first line of a failed owner's error.
Exit 0: every owner exited 0 behind its last phase. Exit 1: another end; start-record holds the cause. Exit 2:
a usage fault, too few pages, a variable or a clock that is not read, or an entry at DIR. Exit 3: start-record
is not written.
";

pub(in super::super) fn owner(word: Option<&OsString>) -> Option<Owner> {
    let (device, rest) = word?.to_str()?.split_once('=')?;
    let (serial, cpus) = rest.rsplit_once('@')?;
    let cpus = processors(cpus)?;
    let held = cpus.len() >= CPUS_LEAST && cpus.iter().all(|cpu| *cpu < CPUS_BELOW);
    (device.starts_with("/dev/") && !serial.is_empty() && held).then(|| Owner {
        device: device.to_owned(),
        serial: serial.to_owned(),
        cpus,
    })
}

pub(in super::super) fn doubled(owners: &[Owner]) -> Option<String> {
    owners.iter().enumerate().find_map(|(at, one)| {
        let before = &owners[..at];
        let other = before.iter().find(|other| {
            one.device == other.device
                || one.serial == other.serial
                || one.cpus.iter().any(|cpu| other.cpus.contains(cpu))
        })?;
        let (one, other) = (&one.serial, &other.serial);
        Some(format!(
            "the owners of {other} and {one} share a drive or a processor"
        ))
    })
}

fn number(name: &str, text: Option<&OsString>) -> Result<u64, String> {
    let read = text.and_then(|text| text.to_str()?.parse().ok());
    read.ok_or_else(|| format!("{name} takes a whole number, not {text:?}"))
}

fn arguments(args: &[OsString], environ: Environ) -> Result<Asked, String> {
    let split = args.iter().position(|word| word == "--");
    let split = split.ok_or("a program behind -- is missing")?;
    let (own, program) = (&args[..split], &args[split + 1..]);
    let (program, rest) = program
        .split_first()
        .ok_or("a program behind -- is missing")?;
    let (mut owners, mut others) = (Vec::new(), Vec::new());
    let mut words = own.iter();
    while let Some(flag) = words.next() {
        match flag == "--owner" {
            true => owners.push(owner(words.next()).ok_or(
                "--owner takes DEVICE=SERIAL@CPUS, a node under /dev and two processors or more \
                 below 128",
            )?),
            false => others.extend([Some(flag), words.next()].into_iter().flatten().cloned()),
        }
    }
    let [dir, load_at] = input::flags(&others, ["--dir", "--load-at-us"])?;
    if owners.is_empty() {
        return Err("--owner is missing".to_owned());
    }
    if let Some(why) = doubled(&owners) {
        return Err(why);
    }
    if let Some(name) = OWN
        .iter()
        .chain(&LOCAL)
        .find(|name| environ::get(&environ, name).is_some())
    {
        return Err(format!("{name} is set, and each owner gets its own"));
    }
    let kind = environ::get(&environ, KIND);
    if let Some(kind) = kind.filter(|kind| *kind != "nvme" && *kind != "hdd") {
        return Err(format!("{KIND} reads {kind:?} and takes nvme or hdd"));
    }
    let limit = "KESTRIKE_CELL_LIMIT_S";
    let limit_s = number(
        limit,
        environ::get(&environ, limit)
            .map(|value| value.to_owned())
            .as_ref(),
    )?;
    if !(1..=LIMIT_MAX_S).contains(&limit_s) {
        return Err(format!("{limit} takes 1 to {LIMIT_MAX_S}"));
    }
    let words = match environ::get(&environ, "KESTRIKE_CELL_ENDS") {
        None => &WORDS[..],
        Some(end) if end == "saturation" => &WORDS[..3],
        Some(end) => return Err(format!("KESTRIKE_CELL_ENDS reads {end:?}")),
    };
    Ok(Asked {
        program: program.clone(),
        args: rest.to_vec(),
        environ,
        owners,
        dir: PathBuf::from(dir.ok_or("--dir is missing")?),
        pages: 0,
        words,
        load_at_us: load_at.map_or(Ok(0), |at| number("--load-at-us", Some(at)))?,
        limit_us: (limit_s + SLACK_S) * 1_000_000,
    })
}

fn share(free: &str, owners: usize) -> Result<u64, String> {
    let free: u64 = free
        .trim()
        .parse()
        .map_err(|_| format!("node 0's free pages read {free:?}"))?;
    match free / owners as u64 {
        0 => Err(format!(
            "node 0 has {free} free 2 MiB pages for {owners} owners"
        )),
        share => Ok(share),
    }
}

pub(in super::super) fn free_share(owners: usize) -> Result<u64, String> {
    let free = fs::read_to_string(Path::new(NODE)).map_err(|error| format!("{NODE}: {error}"))?;
    share(&free, owners)
}

fn record(asked: &Asked, ran: &Ran) -> String {
    let owners = asked.owners.iter().zip(&ran.owners).map(|(owner, ended)| {
        members([
            ("device", quoted(&owner.device)),
            ("serial", quoted(&owner.serial)),
            ("cpus", listed(owner.cpus.iter().map(u32::to_string))),
            ("state", quoted(&ended.state.to_string_lossy())),
            ("pid", or_null(ended.pid)),
            ("exit", or_null(ended.exit)),
            ("signal", or_null(ended.signal)),
        ])
    });
    let releases = ran
        .released_us
        .iter()
        .map(|(word, at)| members([("phase", quoted(word)), ("released_us", at.to_string())]));
    let record = members([
        ("form", "1".to_owned()),
        ("word", quoted("start")),
        ("load_at_us", asked.load_at_us.to_string()),
        ("hugepages", asked.pages.to_string()),
        ("owners", listed(owners)),
        ("free_asks", ran.asks.to_string()),
        ("releases", listed(releases)),
        ("refusal", or_null(ran.refusal.as_deref().map(quoted))),
        ("exit", u8::from(ran.refusal.is_some()).to_string()),
    ]);
    format!("{record}\n")
}

pub(in super::super) fn kept(asked: &Asked) -> Result<Ran, String> {
    let now_us = || System.monotonic_ns().map(|now| now / 1_000);
    let (proc, queue) = (Path::new("/proc"), Path::new("/run/udev/queue"));
    let ran = asked.ran(&now_us, &|device| holder(proc, queue, device));
    let ran = ran.map_err(|error| format!("{:?}: {error}", asked.dir))?;
    published(&asked.dir.join(RECORD), &record(asked, &ran)).map(|()| ran)
}

fn prepared(args: &[OsString]) -> Result<Asked, String> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    if !input::supported(os, arch) {
        return Err("the command runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned());
    }
    let environ = std::env::vars_os().collect();
    let mut asked = arguments(args, environ).map_err(|why| format!("{why}\n{USAGE}"))?;
    if asked.dir.symlink_metadata().is_ok() {
        return Err(format!("{:?}: an entry stands at --dir", asked.dir));
    }
    asked.pages = free_share(asked.owners.len())?;
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    INTERRUPT
        .check()
        .map_err(|signal| format!("signal {} arrived", signal.0))?;
    Ok(asked)
}

pub(in super::super) fn run(args: &[OsString]) -> u8 {
    let asked = match prepared(args) {
        Ok(asked) => asked,
        Err(why) => {
            said(&why);
            return 2;
        }
    };
    let ran = match kept(&asked) {
        Ok(ran) => ran,
        Err(why) => {
            said(&why);
            return if asked.dir.join(RECORD).exists() {
                3
            } else {
                2
            };
        }
    };
    if let Some(why) = &ran.refusal {
        said(why);
    }
    u8::from(ran.refusal.is_some())
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
