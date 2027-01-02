//! The lab build's words `peers` and `agent`: the maker of a host's peers file, and the host's agent alone.
//! Both are thin callers of the supervisor's module of the kernel crate (`kestrike::bind::supervise`), load
//! the configuration through the admission the lab's other words pass, and need the zone link the
//! configuration states: a configuration without one is refused. Neither opens a device, constructs a gate of
//! its own or starts a process.
//!
//! - `peers --config FILE --version N --zone Z --partition P --address A [ENTRY ...]`: under the owner lock of
//!   the state directory it makes this host's own line, from the host number and the port of the zone link,
//!   the partition and the IPv4 address its words state, the instance of the directory's verified assignment
//!   and the heartbeat key and the probe key that derive from the directory's host key. It writes that line
//!   as the file `peers.entry` of the state directory and installs the file `peers` there from it and from
//!   each `ENTRY`, the `peers.entry` of another host, at the directory version `N` for the zone `Z`. Both
//!   files are of mode 0600 and renamed into place. A listing that the directory's checks or the premise of
//!   one nomination refuse is not installed. The word reads no key of another host but from that host's
//!   entry file, writes no key to either of its streams, and prints the listed host numbers on standard
//!   output. An entry file leaves its host by a road that keeps it closed to other users: a copy under the
//!   operator's own account over an authenticated channel into a directory private to the lab's user.
//! - `agent --config FILE`: the agent of a host that serves no shard (`agent_alone`). Its first line says
//!   that it runs the agent alone and opens no device. It holds the supervisor's lock and the owner lock of
//!   the state directory to its end, reads the host key and the assignment as `supervise` does, which asks
//!   for the mappings record of a bound volume, ends where the zone's records name its host, and then sends
//!   and hears heartbeats and answers probes until `SIGTERM`. It installs no host report and writes nothing
//!   into the zone's store.
//!
//! The statuses are the supervisor's table (`supervise`): [`STOPPED`] for a word that ran to its end,
//! [`REFUSED`] for a command line or a configuration that is refused and for a zone link that is not kept,
//! and [`FAILED`] for a word that ended short behind a configuration it accepted.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::os::fd::AsFd;
use std::path::Path;
use std::time::Duration;

use kestrike::bind::supervise::peers::{Own, made};
use kestrike::bind::supervise::{Alone, Failed, agent_alone};
use kestrike::bind::{Mappings, OwnerLock};
use kestrike::failover::arbiter::Partition;
use kestrike::failover::records::VolumeId;
use kestrike::failover::standbys::Zone;
use kestrike::host::lab::LabStop;
use kestrike::host::time_namespace::Source;
use kestrike::native::Handoff;

use crate::supervise::{FAILED, REFUSED, STOPPED, linked, loaded, said};

/// The two command lines this module answers.
const USAGE: &str = "usage: kestrike-owner peers --config FILE --version N --zone Z --partition P --address A [ENTRY ...]\n       \
                     kestrike-owner agent --config FILE";

/// The first line of the word `agent`.
const ALONE: &str = "agent: this word runs the host's agent alone and opens no device";

/// Lines the handoff in front of standard error holds at a time, and the longest it takes, in bytes.
const LINES: usize = 64;
const LINE_BYTES: usize = 4096;
/// How long the word's end waits for the handoff's drain thread to write what it holds.
const DRAIN: Duration = Duration::from_secs(2);

/// The process's own invocation, whose words behind its name are `words`: the status of `peers` or of
/// `agent`, or `None` where the first word is neither.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, rest) = words.split_first()?;
    let (mut out, mut err) = (io::stdout(), io::stderr());
    match word.to_str()? {
        "peers" => Some(peers(rest, &mut out, &mut err)),
        "agent" => Some(agent(rest, &mut err)),
        _ => None,
    }
}

/// The usage text on `err`, and the status of a refused command line.
fn usage(err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "{USAGE}");
    REFUSED
}

/// The word `peers`: the listed host numbers on `out` behind an install, and the refusal on `err`.
pub(crate) fn peers(words: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let [
        config,
        file,
        version,
        n,
        zone,
        z,
        partition,
        p,
        address,
        a,
        entries @ ..,
    ] = words
    else {
        return usage(err);
    };
    let flags = [config, version, zone, partition, address];
    if flags
        != [
            "--config",
            "--version",
            "--zone",
            "--partition",
            "--address",
        ]
    {
        return usage(err);
    }
    let number = |word: &OsString| word.to_str().map(str::to_owned);
    let stated = (
        number(n).and_then(|n| n.parse::<u64>().ok()),
        number(z).and_then(|z| z.parse::<u16>().ok()),
        number(p).and_then(|p| p.parse::<u32>().ok()),
        number(a).and_then(|a| a.parse::<Ipv4Addr>().ok()),
    );
    let (Some(version), Some(zone), Some(partition), Some(address)) = stated else {
        return usage(err);
    };
    let Ok(config) = loaded("peers", Path::new(file), err) else {
        return REFUSED;
    };
    let Some(link) = &config.zone else {
        said(err, "peers: the configuration states no zone link");
        return REFUSED;
    };
    let lock = match OwnerLock::acquire(&config.state) {
        Ok(lock) => lock,
        Err(error) => {
            said(
                err,
                format_args!("peers: the state directory's lock: {error}"),
            );
            return FAILED;
        }
    };
    let own = Own {
        host: link.host(),
        partition: Partition(partition),
        address: SocketAddrV4::new(address, link.port()),
    };
    let entries: Vec<&Path> = entries.iter().map(Path::new).collect();
    let listed = made(&lock, own, (version, Zone(zone)), &entries);
    // The lock is released ahead of the line, so a stream that blocks holds no owner out.
    drop(lock);
    match listed {
        Ok(hosts) => {
            let hosts: Vec<String> = hosts.iter().map(|host| host.get().to_string()).collect();
            let line = format!(
                "peers: version={version} zone={zone} hosts={}",
                hosts.join(",")
            );
            let _ = writeln!(out, "{line}");
            STOPPED
        }
        Err(unmade) => {
            said(
                err,
                format_args!("peers: no peers file is installed: {unmade:?}"),
            );
            FAILED
        }
    }
}

/// The word `agent` of the process's own invocation: its first line, then the command line and the
/// configuration, judged with their refusals on `err`, and the host's agent alone with its lines on a handoff
/// in front of the process's standard error, under the guard of the process's SIGTERM, which ends it.
pub(crate) fn agent(words: &[OsString], err: &mut dyn Write) -> u8 {
    said(err, ALONE);
    let [flag, file] = words else {
        return usage(err);
    };
    if flag != "--config" {
        return usage(err);
    }
    let Ok(config) = loaded("agent", Path::new(file), err) else {
        return REFUSED;
    };
    let volume = match Mappings::ruled_at(&config.state) {
        Ok(mappings) => (mappings.nvme).and_then(|nvme| VolumeId::new(&nvme.volume)),
        Err(error) => {
            said(err, format_args!("agent: the mappings: {error:?}"));
            return FAILED;
        }
    };
    let Some(volume) = volume else {
        said(err, "agent: the mappings record no volume");
        return FAILED;
    };
    let duplicate = io::stderr().as_fd().try_clone_to_owned();
    let lines =
        duplicate.and_then(|own| Handoff::over(File::from(own), "agent-lines", LINES, LINE_BYTES));
    let lines = match lines {
        Ok(lines) => lines,
        Err(error) => {
            said(err, format_args!("agent: standard error: {error}"));
            return FAILED;
        }
    };
    let stop = match LabStop::install() {
        Ok(stop) => stop,
        Err(error) => {
            said(&mut &lines, format_args!("agent: SIGTERM: {error}"));
            let _ = lines.finish(DRAIN);
            return FAILED;
        }
    };
    let word = |line: std::fmt::Arguments<'_>| said(&mut &lines, format_args!("agent: {line}"));
    let status = match linked(&config, stop.flag(), word) {
        None => {
            said(&mut &lines, "agent: the configuration states no zone link");
            REFUSED
        }
        Some(zone) => {
            let time = Source::host();
            let ended = agent_alone(Alone {
                state: &config.state,
                volume,
                instance: config.attachment,
                time: &time,
                zone,
                stop: stop.flag(),
                err: &mut &lines,
            });
            match ended {
                Ok(()) => STOPPED,
                Err(failed) => {
                    said(&mut &lines, format_args!("agent: {failed}"));
                    match failed {
                        Failed::Unlinked(_) | Failed::TimeNamespace(_) => REFUSED,
                        _ => FAILED,
                    }
                }
            }
        }
    };
    // A line the drain thread has not written inside the bound is left to it, and changes no status.
    let _ = lines.finish(DRAIN);
    drop(stop);
    status
}
