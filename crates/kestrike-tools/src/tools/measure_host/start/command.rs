use std::ffi::OsString;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};

use super::super::command::said;
use super::super::record::or_null;
use super::super::share::rows::members;
use super::super::unit::{in_host_time, listed, namespace};
use super::gate::{WORDS, stepped};
use super::held::holder;
use super::owners::{Asked, CPUS_BELOW, KIND, LOCAL, OWN, Owner, Ran};
use crate::environ::{self, Environ};
use crate::hardware_host::{self, BOOT_ID, Clocks, System};
use crate::measure::input;
use crate::measure::tape::quoted;
use crate::ownership::shared_directories;
use crate::process::{self, INTERRUPT};
use crate::tools::measure_pair::published;
use crate::tools::measure_raw::{self, LIMIT_MAX_S, processors};

const CPUS_LEAST: usize = 2;
const SERIAL_MOST: usize = 20;
const SLACK_S: u64 = 120;
const RECORD: &str = "start-record";
const NODE: &str = "/sys/devices/system/node/node0/hugepages/hugepages-2048kB/free_hugepages";
const COUNT_MAX_BYTES: usize = 4096;
const HOST_PID_INO: u64 = 0xEFFF_FFFC;
const FILLS: &str = "KESTRIKE_CELL_FILLS";

const USAGE: &str = "\
usage: measure-host start --owner DEVICE=SERIAL@CPUS [--owner DEVICE=SERIAL@CPUS]... --dir DIR
                          [--load-at-us N] -- PROGRAM [ARGUMENT]...
start runs PROGRAM once for each owner on this host, in step through each one's step gate, and waits for all
of them. PROGRAM is kestrike-measure measure in a run of the kind ebs, and kestrike-measure kinds-measure with
KESTRIKE_CELL_KIND set to nvme or hdd for those kinds. This command's environment holds the variables that
the owners share, KESTRIKE_CELL_LIMIT_S among them. The command adds each owner's own and refuses one that is
set already: KESTRIKE_CELL_DEVICE and _ADMITTED_SERIAL from --owner; _STATE, a new directory of mode 0700 in
DIR; _STEP, the ends of two pipes that no other owner inherits; and _HUGEPAGES, an equal share of node 0's
free 2 MiB pages, which bounds the owner's arena alone: its driver takes further pages from the same pool, so
leave some free. Where KESTRIKE_CELL_KIND is set it also adds _SERIAL, the drive's serial, and _VOLUME, a
cache name made from that serial; an st1 volume gets its volume ID as _VOLUME and no _SERIAL.
DIR is a new directory, which the command makes: an absolute path with no .. in it, below directories that no
other user can write.
DEVICE is the plain node of a whole NVMe namespace, as /dev/nvme0n1, and no partition, link or other path: the
command finds a drive's holder by that name. The kind hdd is an st1 volume, whose SERIAL is its volume ID, or a
directly attached rotating disk under any other SERIAL.
CPUS is a list as 0-3,8 of two processors or more below 128, to which the owner is bound and no other owner of
the call. Take them from node 0, where the pages are, and keep other work and this command off them and off
their sibling threads. The measuring thread takes the one it starts on, and the others hold its helpers.
No owner starts while a drive is held: the command asks every 200 ms, for 180 seconds at the most, whether a
process has a drive open or udev holds events back, and starts all owners once two asks in a row find none.
The asks read the open files of the host's processes ahead of the first start, so the command refuses to run
in another PID namespace than the host's, and an owner's bind is the whole check. Each owner overwrites its
drive ahead of load.
udev opens a drive again behind a writer's close, and an owner refuses to bind a drive that anyone has open.
An owner writes a phase's word when it is ready for the phase. The command writes the word back to all once
every owner's stands, and load not before --load-at-us, microseconds of the host's CLOCK_MONOTONIC in this
boot, which has to come ahead of the command's own end. The words are load, steady, saturation, restart and
refill, or the first three where KESTRIKE_CELL_ENDS reads saturation. Where KESTRIKE_CELL_FILLS reads load or
load,reads, the composed measure's run stops at its phases of fills too: fills-load stands behind load, and
fills-back behind it where the first owner to stand there writes that word; where it writes steady, no owner
is asked for fills-back. reads adds no word, since that phase has no stop, and another value is refused ahead
of any start.
An owner that exits or ends its gate early or writes another word closes every gate, and so do SIGINT, SIGTERM
and SIGHUP to this command: each owner then ends by itself at its next wait. An owner that exits while a
process it started holds its gate open is a fault as well. PROGRAM leaves its gate's ends
open in no process that it starts. The command signals no owner. On a host with no IOMMU a killed owner leaves
its drive able to write to memory. An owner's own limit ends it, and the command waits at most that limit and
120 seconds more behind its asks, beside the start of an owner that the kernel holds; it then ends, names the owner and leaves
it running. docs/agents/tools.md, section Owners in step, says when its drive may be bound again.
DIR keeps each owner's state directory owner-N, its standard output owner-N.out and error owner-N.err, and
start-record, one JSON object with the boot, the count of asks, the releases, each owner's exit or signal and the
refusal, which ends with the first line of a failed owner's error. released_us of a phase is the clock's reading
ahead of its first word, for a phase whose word every owner's pipe took. Under an owner whose exit and signal are
null and whose pid is not, unread says what the last look found.
Exit 0: every owner exited 0 behind its last phase, and no signal arrived while an owner ran. Exit 1: another end; start-record
holds the cause. Exit 2: a usage fault, too few pages, a variable, the boot or the host's clock that is not read,
a PID or time namespace other than the host's, or an entry at DIR. Exit 3: a write failed, and start-record may stand; its text follows on standard error.
";

pub(in super::super) fn owner(flag: &str, word: Option<&OsString>) -> Result<Owner, String> {
    let read = || {
        let (device, rest) = word?.to_str()?.split_once('=')?;
        let (serial, cpus) = rest.rsplit_once('@')?;
        let cpus = processors(cpus)?;
        let held = cpus.len() >= CPUS_LEAST && cpus.iter().all(|cpu| *cpu < CPUS_BELOW);
        let node = device.strip_prefix("/dev/").and_then(namespace);
        let plain = |byte: u8| byte.is_ascii_graphic() && !b"=@".contains(&byte);
        let named = (1..=SERIAL_MOST).contains(&serial.len()) && serial.bytes().all(plain);
        (node.is_some() && named && held).then(|| Owner {
            device: device.to_owned(),
            serial: serial.to_owned(),
            cpus,
        })
    };
    read().ok_or_else(|| {
        format!(
            "{flag} takes DEVICE=SERIAL@CPUS, the node of a whole NVMe namespace as /dev/nvme0n1 \
             and two processors or more below 128, and not {word:?}; a SERIAL is 1 to {SERIAL_MOST} \
             printable ASCII characters with no space, no = and no @"
        )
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

pub(in super::super) fn absolute(dir: PathBuf) -> Result<PathBuf, String> {
    let up = dir.components().any(|part| part == Component::ParentDir);
    let formed = dir.is_absolute() && !up && dir.to_str().is_some();
    let why = "--dir takes an absolute path in UTF-8 with no .. in it";
    formed.then_some(dir).ok_or(why.to_owned())
}

fn number(name: &str, text: Option<&OsString>) -> Result<u64, String> {
    let read = text.and_then(|text| measure_raw::number(name, text.to_str()?).ok());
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
            true => owners.push(owner("--owner", words.next())?),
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
    let limit_s = number(limit, environ::get(&environ, limit))?;
    if !(1..=LIMIT_MAX_S).contains(&limit_s) {
        return Err(format!("{limit} takes 1 to {LIMIT_MAX_S}"));
    }
    let dir = absolute(PathBuf::from(dir.ok_or("--dir is missing")?))?;
    let words = match environ::get(&environ, "KESTRIKE_CELL_ENDS") {
        None => &WORDS[..],
        Some(end) if end == "saturation" => &WORDS[..3],
        Some(end) => return Err(format!("KESTRIKE_CELL_ENDS reads {end:?}")),
    };
    let filled = match environ::get(&environ, FILLS) {
        None => false,
        Some(fills) => match fills.to_str() {
            Some("load" | "load,reads") => true,
            Some("reads") => false,
            _ => {
                let rule = "takes load, reads or load,reads";
                return Err(format!("{FILLS} reads {fills:?} and {rule}"));
            }
        },
    };
    let words = stepped(words, filled);
    Ok(Asked {
        program: program.clone(),
        args: rest.to_vec(),
        environ,
        owners,
        dir,
        pages: 0,
        words,
        load_at_us: load_at.map_or(Ok(0), |at| number("--load-at-us", Some(at)))?,
        limit_us: (limit_s + SLACK_S) * 1_000_000,
    })
}

fn share(free: &str, owners: usize) -> Result<u64, String> {
    let read = free
        .parse()
        .ok()
        .filter(|read: &u64| read.to_string() == free);
    let free = read.ok_or_else(|| format!("node 0's free pages read {free:?}"))?;
    match free / owners as u64 {
        0 => Err(format!(
            "node 0 has {free} free 2 MiB pages for {owners} owners"
        )),
        share => Ok(share),
    }
}

fn free(count: &Path) -> Result<String, String> {
    let read = hardware_host::read_within(count, COUNT_MAX_BYTES).unwrap_or(None);
    let read = read.and_then(|text| text.to_str().map(str::to_owned));
    read.ok_or_else(|| format!("{count:?} is not read"))
}

pub(in super::super) fn free_share(owners: usize) -> Result<u64, String> {
    share(&free(Path::new(NODE))?, owners)
}

fn host_clock(namespaces: &Path) -> io::Result<bool> {
    let own = in_host_time(namespaces)?;
    let inode = |name: &str| match namespaces.join(name).metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        meta => meta.map(|meta| Some(meta.ino())),
    };
    Ok(own && inode("time")? == inode("time_for_children")?)
}

/// The kernel gives the `ns/pid` file of the host's PID namespace the inode `HOST_PID_INO`.
fn host_pids(namespaces: &Path) -> io::Result<bool> {
    Ok(namespaces.join("pid").metadata()?.ino() == HOST_PID_INO)
}

fn record(asked: &Asked, ran: &Ran, boot: &str) -> String {
    let owners = asked.owners.iter().zip(&ran.owners).map(|(owner, ended)| {
        members([
            ("device", quoted(&owner.device)),
            ("serial", quoted(&owner.serial)),
            ("cpus", listed(owner.cpus.iter().map(u32::to_string))),
            ("state", quoted(&ended.state.to_string_lossy())),
            ("pid", or_null(ended.pid)),
            ("exit", or_null(ended.exit)),
            ("signal", or_null(ended.signal)),
            ("unread", or_null(ended.unread.as_deref().map(quoted))),
        ])
    });
    let releases = ran
        .released_us
        .iter()
        .map(|(word, at)| members([("phase", quoted(word)), ("released_us", at.to_string())]));
    let record = members([
        ("form", "1".to_owned()),
        ("word", quoted("start")),
        ("boot_id", quoted(boot)),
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

pub(in super::super) fn destination(dir: &Path) -> Result<PathBuf, String> {
    let host = host_clock(Path::new("/proc/self/ns"));
    if !host.map_err(|error| format!("the time namespace is not read: {error}"))? {
        return Err("a time namespace of this command is not the host's".to_owned());
    }
    let host = host_pids(Path::new("/proc/self/ns"));
    if !host.map_err(|error| format!("the PID namespace is not read: {error}"))? {
        let why = "the PID namespace of this command is not the host's, so it sees no holder \
                   of a drive outside its own";
        return Err(why.to_owned());
    }
    if dir.symlink_metadata().is_ok() {
        return Err(format!("{dir:?}: an entry stands at --dir"));
    }
    let above = dir.parent().unwrap_or(dir).canonicalize();
    let above = above.map_err(|error| format!("--dir {dir:?}: {error}"))?;
    let shared = shared_directories(&above).map_err(|error| format!("--dir: {error}"))?;
    if !shared.is_empty() {
        return Err(format!("--dir: another user can write {shared:?}"));
    }
    let dir = above.join(dir.file_name().unwrap_or_default());
    match dir.to_str() {
        Some(_) => Ok(dir),
        None => Err(format!("--dir leads to {dir:?}, which is not UTF-8")),
    }
}

fn prepared(args: &[OsString], environ: Environ) -> Result<Asked, String> {
    let mut asked = arguments(args, environ).map_err(|why| format!("{why}\n{USAGE}"))?;
    asked.dir = destination(&asked.dir)?;
    asked.pages = free_share(asked.owners.len())?;
    process::install_handlers()
        .map_err(|error| format!("the signal handlers are not installed: {error}"))?;
    process::refuse_ignored_sigchld()?;
    INTERRUPT
        .check()
        .map_err(|signal| format!("signal {} arrived", signal.0))?;
    Ok(asked)
}

type Fault = (u8, String);

fn written(asked: &Asked, ran: &Ran, boot: &str) -> Result<(), Fault> {
    let record = record(asked, ran, boot);
    let written = published(&asked.dir.join(RECORD), &record);
    written.map_err(|why| (3, format!("{why}\nits text: {record}")))
}

/// `kept` returns `Ran` even when writing `start-record` fails; the inner result reports the write
/// outcome.
pub(in super::super) fn kept(asked: &Asked) -> Result<(Ran, Result<(), Fault>), Fault> {
    let boot = hardware_host::boot_id(Path::new(BOOT_ID));
    let boot = boot.and_then(|boot| boot.to_str().map(str::to_owned));
    let boot = boot.ok_or((2, format!("{BOOT_ID} holds no boot ID")))?;
    let now_us = || System.monotonic_ns().map(|now| now / 1_000);
    let (proc, queue) = (Path::new("/proc"), Path::new("/run/udev/queue"));
    let ran = asked.ran(&now_us, &|device| holder(proc, queue, device), &INTERRUPT);
    let ran = ran.map_err(|error| (2, format!("{:?}: {error}", asked.dir)))?;
    let written = written(asked, &ran, &boot);
    Ok((ran, written))
}

pub(in super::super) fn run(args: &[OsString]) -> u8 {
    let asked = prepared(args, std::env::vars_os().collect()).map_err(|why| (2, why));
    let ended = asked.and_then(|asked| kept(&asked));
    match ended.and_then(|(ran, written)| written.map(|()| ran)) {
        Ok(ran) => {
            let refusal = ran.refusal.iter().cloned();
            let left = ran.owners.iter().enumerate().filter_map(|(at, owner)| {
                Some(format!("owner {at}: {}", owner.unread.as_deref()?))
            });
            let exit = u8::from(ran.refusal.is_some());
            refusal.chain(left).fold(exit, |exit, why| said(&why, exit))
        }
        Err((exit, why)) => said(&why, exit),
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
