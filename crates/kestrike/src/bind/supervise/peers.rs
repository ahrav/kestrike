//! The peers file of a supervised host: the one file from which the supervisor's agent takes the hosts of its
//! zone, each with its placement, its state, the address of its agent and its two detection keys, in the form
//! of the directory's host projection (`failover::zone_loop::directory`).
//!
//! The file is text, one `key=value` line a field: `format=1` first, `version=N`, the directory version,
//! `zone=N`, and one line `host.H=INSTANCE;PARTITION;COLOR;STATE;ADDRESS;HEARTBEAT;PROBE` for each host `H`:
//! its instance, its placement partition and deploy color, its directory state (`active`, `draining` or
//! `retired`), the IPv4 address and port of its agent, and its heartbeat key and its probe key, 64 lowercase
//! hexadecimal digits each. A host's entry file, which another host's word joins into its own peers file,
//! is one such `host.H=` line and nothing else.
//!
//! Invariants owned by this module:
//!
//! - HOST-PROJECTION-ONLY: a peers file yields a [`Directory`] of the host projection through
//!   `Directory::new`, which refuses a key of the reconciler's kinds, a host with one key and not the other
//!   and a key value that two entries share, so a file holds each listed host's heartbeat key and probe key
//!   and has no place for a report key or a request key. The listing it states holds no shard, no disk and
//!   no hold, which the agent does not read.
//! - WHOLE-OR-NOT: [`Peers::read`] returns a listing only where the whole file passes the file rules of the
//!   owner's configuration (`host::config::read_in`: a regular file of the caller's user or of root that no
//!   group and no other user may access, of 65,536 bytes at the most), every line parses, `Directory::new`
//!   admits the listing and the premise of one nomination holds (PREMISE-OF-ONE). A start's reading and each
//!   reading behind it run this one function, so a file is turned down by the same rule at both. [`install`]
//!   writes a file only behind the same reading of the bytes it is about to write, into a new file at the
//!   staging name, which it renames over the peers file (REPORT-WHOLE of `report`, whose writer it is). So a
//!   reader finds the file of one install, the earlier or the new one, and takes it whole or refuses it
//!   whole.
//! - KEYS-UNSAID: a refusal names a line number or a field and holds no byte of the file. [`Peer`] and
//!   [`Peers`] implement `Debug` by hand and print host numbers, placements and addresses alone, and the two
//!   key types derive no `Debug`. The one text that holds a key is the line [`line`] writes into a file of
//!   mode 0600.
//! - PREMISE-OF-ONE: a listing is admitted for a host only where, for each other listed host that is not
//!   retired, the hosts that are not retired outside that host's partition, other than the reading host,
//!   stand in [`QUORUM_MIN`] partitions or more ([`Unadmitted::Premise`]). Below it the reading host could
//!   gather no quorum on that host's loss whatever the other hosts answer (INDIRECT-QUORUM of
//!   `failover::detect::host`), so an agent under such a listing would stand by for nothing.
//! - BELOW-SAID: a listing that keeps the premise can still stand below the partitions a zone needs: four
//!   partitions or more with two hosts or more in each, or three with three or more in each, over the hosts
//!   that are not retired. [`Peers::below`] says so and refuses nothing: under such a listing the loss of one
//!   host more can leave a standby without its quorum, and a run under it shows no zone of that shape. The
//!   caller says it in one line.

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::net::SocketAddrV4;
use std::path::Path;

use super::super::OwnerLock;
use super::super::held_directory::HeldDirectory;
use super::super::wc::hex;
use super::report::replaced;
use crate::failover::admission::AdmissionError;
use crate::failover::arbiter::{Partition, QUORUM_MIN};
use crate::failover::attachments::InstanceId;
use crate::failover::detect::beat::BeatKey;
use crate::failover::detect::probe::ProbeKey;
use crate::failover::records::Host;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryRefusal, DirectoryState, HostEntry, HostProjection,
    Listing, Placement,
};
use crate::host::config::{FileError, lines_of, read, read_in};
use crate::host::keys::key;
use crate::host::zone_link::HOSTS;

/// The name of the peers file in the state directory.
pub const PEERS_NAME: &str = "peers";

/// The name of this host's own entry file in the state directory.
pub const ENTRY_NAME: &str = "peers.entry";

/// The format this reader understands, the value of the file's `format` line.
const FORMAT: &str = "1";

/// One listed host: its directory entry, the address of its agent and its two detection keys (KEYS-UNSAID).
#[derive(Clone)]
pub struct Peer {
    pub entry: HostEntry,
    pub address: SocketAddrV4,
    pub heartbeat: BeatKey,
    pub probe: ProbeKey,
}

impl fmt::Debug for Peer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Peer");
        shown.field("entry", &self.entry);
        shown.field("address", &self.address);
        shown.finish_non_exhaustive()
    }
}

/// Why a peers file or an entry file was refused (KEYS-UNSAID).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unadmitted {
    /// The file rules refused the file.
    File(FileError),
    /// The first line is no `format` line, or names another format than this reader's.
    Format,
    /// The line at this number, counted from 1, holds no `=`, names no key of the format or holds a value
    /// that is no text.
    Line(usize),
    /// The line at this number repeats a key an earlier line held.
    Repeated(usize),
    /// The file holds no line of this key.
    Missing(&'static str),
    /// The value of the line at this number is outside its type: a number, a host line's seven fields, or
    /// one of them.
    Value(usize),
    /// The file lists more hosts than a linked agent's detector tracks.
    TooMany,
    /// `Directory::new` refused the listing.
    Listing(DirectoryRefusal),
    /// The listing breaks PREMISE-OF-ONE for this listed host: its possible probers stand in fewer than
    /// [`QUORUM_MIN`] partitions.
    Premise(Host),
    /// An entry file holds another line than one host's.
    Entry,
}

/// The listing of one peers file that passed WHOLE-OR-NOT: the directory with its host projection, and the
/// address of each listed host's agent, in host order.
#[derive(Clone)]
pub struct Peers {
    directory: Directory<HostProjection>,
    addresses: Vec<(Host, SocketAddrV4)>,
    /// Whether the listing stands below the partitions a zone needs (BELOW-SAID).
    below: bool,
}

impl fmt::Debug for Peers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Peers");
        shown.field("version", &self.directory.version());
        shown.field("addresses", &self.addresses);
        shown.finish_non_exhaustive()
    }
}

/// The value of a directory state in a host line.
fn state_word(state: DirectoryState) -> &'static str {
    match state {
        DirectoryState::Active => "active",
        DirectoryState::Draining => "draining",
        DirectoryState::Retired => "retired",
    }
}

/// The line of `peer` in a peers file and in an entry file, with no line feed. It holds the peer's two keys,
/// so its one use is a file of mode 0600 (KEYS-UNSAID).
fn line(peer: &Peer) -> String {
    let Peer {
        entry,
        address,
        heartbeat,
        probe,
    } = peer;
    format!(
        "host.{}={};{};{};{};{address};{};{}",
        entry.host.get(),
        entry.instance.as_str(),
        entry.placement.partition.0,
        entry.placement.color.0,
        state_word(entry.state),
        hex(heartbeat.0),
        hex(probe.0)
    )
}

/// A key of 64 lowercase hexadecimal digits.
fn lowercase_key(digits: &str) -> Option<[u8; 32]> {
    let lowercase = |digit: u8| digit.is_ascii_digit() || (b'a'..=b'f').contains(&digit);
    key(digits.as_bytes()).filter(|_| digits.bytes().all(lowercase))
}

/// The peer a host line states for the zone `zone`: the text behind `host.` up to the line's end.
fn peer(line: &str, zone: Zone) -> Option<Peer> {
    let (host, fields) = line.split_once('=')?;
    let host = Host::new(canonical(host)?)?;
    let mut fields = fields.split(';');
    let mut field = || fields.next();
    let instance = InstanceId::new(field()?)?;
    let partition = Partition(canonical(field()?)?);
    let color = Color(canonical(field()?)?);
    let state = match field()? {
        "active" => DirectoryState::Active,
        "draining" => DirectoryState::Draining,
        "retired" => DirectoryState::Retired,
        _ => return None,
    };
    let address = field()?.parse().ok()?;
    let heartbeat = BeatKey(lowercase_key(field()?)?);
    let probe = ProbeKey(lowercase_key(field()?)?);
    let placement = Placement {
        zone,
        partition,
        color,
    };
    let entry = HostEntry {
        host,
        instance,
        placement,
        state,
    };
    let peer = Peer {
        entry,
        address,
        heartbeat,
        probe,
    };
    fields.next().is_none().then_some(peer)
}

/// A number in its one spelling: digits alone, with no sign and no leading zero.
fn canonical<N: std::str::FromStr + ToString>(digits: &str) -> Option<N> {
    let number: N = digits.parse().ok()?;
    (number.to_string() == digits).then_some(number)
}

/// Whether the hosts of `peers` that are not retired stand in the partitions a zone needs (BELOW-SAID).
fn placed(peers: &[Peer]) -> bool {
    let mut partitions: Vec<(u32, usize)> = Vec::new();
    for peer in peers {
        if peer.entry.state == DirectoryState::Retired {
            continue;
        }
        let partition = peer.entry.placement.partition.0;
        match partitions.iter_mut().find(|(held, _)| *held == partition) {
            Some((_, hosts)) => *hosts += 1,
            None => partitions.push((partition, 1)),
        }
    }
    let least = partitions.iter().map(|(_, hosts)| *hosts).min();
    matches!((partitions.len(), least), (4.., Some(2..)) | (3, Some(3..)))
}

/// The first host of `peers`, other than `own` and not retired, for which PREMISE-OF-ONE fails at `own`.
fn unpremised(peers: &[Peer], own: Host) -> Option<Host> {
    let live = |peer: &&Peer| peer.entry.state != DirectoryState::Retired && peer.entry.host != own;
    (peers.iter())
        .filter(live)
        .map(|suspect| suspect.entry)
        .find_map(|suspect| {
            let mut partitions: Vec<u32> = (peers.iter())
                .filter(live)
                .map(|prober| prober.entry.placement.partition.0)
                .filter(|partition| *partition != suspect.placement.partition.0)
                .collect();
            partitions.sort_unstable();
            partitions.dedup();
            (partitions.len() < QUORUM_MIN).then_some(suspect.host)
        })
}

/// The text of a peers file of `version` for the zone `zone` that lists `peers`, in the order given.
fn text(version: u64, zone: Zone, peers: &[Peer]) -> String {
    let mut text = format!("format={FORMAT}\nversion={version}\nzone={}\n", zone.0);
    for peer in peers {
        text.push_str(&line(peer));
        text.push('\n');
    }
    text
}

impl Peers {
    /// The listing the bytes of a peers file state for the host `own` (WHOLE-OR-NOT).
    ///
    /// # Errors
    ///
    /// In order: `Format` for a first line that is no `format` line of this reader's format; at the first
    /// offending line behind it `Line`, `Repeated` or `Value`; `Missing` for a file with no `version` or no
    /// `zone` line; `TooMany`; `Listing` with the directory's refusal; and `Premise`.
    pub fn parse(bytes: &[u8], own: Host) -> Result<Self, Unadmitted> {
        let mut lines = lines_of(bytes).enumerate();
        let first = lines.next().map(|(_, line)| line);
        if first != Some(format!("format={FORMAT}").as_bytes()) {
            return Err(Unadmitted::Format);
        }
        let (mut version, mut zone, mut hosts) = (None, None, Vec::new());
        for (at, line) in lines {
            let at = at + 1;
            let line = std::str::from_utf8(line).map_err(|_| Unadmitted::Line(at))?;
            if let Some(host) = line.strip_prefix("host.") {
                hosts.push((at, host));
                continue;
            }
            let (key, value) = line.split_once('=').ok_or(Unadmitted::Line(at))?;
            let repeated = match key {
                "version" => {
                    let stated = canonical::<u64>(value).ok_or(Unadmitted::Value(at))?;
                    version.replace(stated).is_some()
                }
                "zone" => {
                    let stated = canonical::<u16>(value).ok_or(Unadmitted::Value(at))?;
                    zone.replace(Zone(stated)).is_some()
                }
                _ => return Err(Unadmitted::Line(at)),
            };
            if repeated {
                return Err(Unadmitted::Repeated(at));
            }
        }
        let version = version.ok_or(Unadmitted::Missing("version"))?;
        let zone = zone.ok_or(Unadmitted::Missing("zone"))?;
        if hosts.len() > HOSTS {
            return Err(Unadmitted::TooMany);
        }
        let stated = |(at, host): (usize, &str)| peer(host, zone).ok_or(Unadmitted::Value(at));
        let peers: Vec<Peer> = hosts.into_iter().map(stated).collect::<Result<_, _>>()?;
        Self::listed(version, zone, &peers, own)
    }

    /// The listing of `peers` at `version` for `zone`, where `Directory::new` admits it and PREMISE-OF-ONE
    /// holds at `own`.
    fn listed(version: u64, zone: Zone, peers: &[Peer], own: Host) -> Result<Self, Unadmitted> {
        let listing = Listing {
            version,
            zone,
            zone_hold: false,
            host_roles_max: 1,
            hosts: peers.iter().map(|peer| peer.entry).collect(),
            shards: Vec::new(),
            disks: Vec::new(),
        };
        let keys = peers.iter().flat_map(|peer| {
            let host = peer.entry.host;
            [
                (host, DerivedKey::Heartbeat(peer.heartbeat)),
                (host, DerivedKey::Probe(peer.probe)),
            ]
        });
        let directory = Directory::new(listing, keys.collect()).map_err(Unadmitted::Listing)?;
        if let Some(host) = unpremised(peers, own) {
            return Err(Unadmitted::Premise(host));
        }
        let mut addresses: Vec<(Host, SocketAddrV4)> = (peers.iter())
            .map(|peer| (peer.entry.host, peer.address))
            .collect();
        addresses.sort_unstable_by_key(|(host, _)| *host);
        Ok(Self {
            directory,
            addresses,
            below: !placed(peers),
        })
    }

    /// The listing of the peers file of the state directory `state`, for the host `own` (WHOLE-OR-NOT).
    ///
    /// # Errors
    ///
    /// `File` for a file the file rules refuse, an absent one among them, and every refusal of
    /// [`Peers::parse`].
    pub fn read(state: &HeldDirectory, own: Host) -> Result<Self, Unadmitted> {
        let bytes = read_in(state, OsStr::new(PEERS_NAME)).map_err(Unadmitted::File)?;
        Self::parse(&bytes, own)
    }

    /// Whether the listing stands below the partitions a zone needs (BELOW-SAID).
    pub fn below(&self) -> bool {
        self.below
    }

    /// The directory with its host projection, as a sync hands it to the agent.
    pub fn directory(&self) -> &Directory<HostProjection> {
        &self.directory
    }

    /// The address of the agent of `host`, where the file lists the host.
    pub fn address(&self, host: Host) -> Option<SocketAddrV4> {
        let at = self
            .addresses
            .binary_search_by_key(&host, |(listed, _)| *listed);
        at.ok().map(|at| self.addresses[at].1)
    }
}

/// The peer the entry file at the absolute `path` states for the zone `zone`: one `host.H=` line and nothing
/// else, in a file the file rules of the owner's configuration admit.
///
/// # Errors
///
/// `File` for a file the file rules refuse, `Entry` for bytes that are not one host line, and `Value` for a
/// host line outside its type.
pub fn entry(path: &Path, zone: Zone) -> Result<Peer, Unadmitted> {
    let bytes = read(path).map_err(Unadmitted::File)?;
    let mut lines = lines_of(&bytes);
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err(Unadmitted::Entry);
    };
    let line = std::str::from_utf8(line).map_err(|_| Unadmitted::Entry)?;
    let host = line.strip_prefix("host.").ok_or(Unadmitted::Entry)?;
    peer(host, zone).ok_or(Unadmitted::Value(1))
}

/// Why [`install`] left the peers file as it stood.
#[derive(Debug)]
pub enum Uninstalled {
    /// The listing of the peers it was given is refused; nothing was written.
    Unadmitted(Unadmitted),
    /// A write failed: the entry file's, which leaves the peers file untouched, or the peers file's.
    Write(io::Error),
}

/// Writes `own` as the entry file of `state` and installs the peers file of `state` at `version` for `zone`
/// from `own` and `others` (WHOLE-OR-NOT), each file of mode 0600 and renamed into place. The entry file is
/// written first: it states this host alone and is what another host's install joins.
///
/// # Errors
///
/// `Unadmitted` where the listing of `own` and `others` is refused, ahead of every write, and `Write` for a
/// write that failed.
pub fn install(
    state: &HeldDirectory,
    (version, zone): (u64, Zone),
    own: &Peer,
    others: &[Peer],
) -> Result<(), Uninstalled> {
    let mut peers = vec![own.clone()];
    peers.extend_from_slice(others);
    peers.sort_unstable_by_key(|peer| peer.entry.host);
    let text = text(version, zone, &peers);
    // The bytes are read as a reader will read them, so a file that is written is one a reader takes.
    Peers::parse(text.as_bytes(), own.entry.host).map_err(Uninstalled::Unadmitted)?;
    let entry = format!("{}\n", line(own));
    replaced(state, OsStr::new(ENTRY_NAME), entry.as_bytes()).map_err(Uninstalled::Write)?;
    replaced(state, OsStr::new(PEERS_NAME), text.as_bytes()).map_err(Uninstalled::Write)
}

/// What a host's word states of the host itself for its own line: its number, its partition and the address
/// of its agent. The instance is the verified assignment's and the two keys derive from the host key, so the
/// word states neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Own {
    pub host: Host,
    pub partition: Partition,
    pub address: SocketAddrV4,
}

/// Why [`made`] wrote no peers file.
#[derive(Debug)]
pub enum Unmade {
    /// The host key and the assignment of the locked state directory did not read and verify.
    Key(AdmissionError),
    /// The entry file at this place among the given ones is refused.
    Entry(usize, Unadmitted),
    /// The listing is refused, or a write failed.
    Uninstalled(Uninstalled),
}

/// Makes the peers file of the state directory under `lock` at `version` for `zone`: this host's own line
/// from `own`, the instance of the directory's verified assignment and the two keys that derive from the
/// directory's host key, read by the lock's one reader (`OwnerLock::keyed_assignment`), and one line from
/// each entry file of `entries`, another host's own. It writes this host's entry file beside it
/// ([`install`]). No key is returned or said (KEYS-UNSAID): the call returns the listed host numbers.
///
/// # Errors
///
/// The [`Unmade`] of the step that refused, with the peers file as it stood.
pub fn made(
    lock: &OwnerLock,
    own: Own,
    (version, zone): (u64, Zone),
    entries: &[&Path],
) -> Result<Vec<Host>, Unmade> {
    let (key, assignment) = lock.keyed_assignment().map_err(Unmade::Key)?;
    let instance = InstanceId::new(&assignment.fields().instance);
    let instance = instance.ok_or(Unmade::Key(AdmissionError::Instance))?;
    let placement = Placement {
        zone,
        partition: own.partition,
        color: Color(0),
    };
    let own = Peer {
        entry: HostEntry {
            host: own.host,
            instance,
            placement,
            state: DirectoryState::Active,
        },
        address: own.address,
        heartbeat: BeatKey::derive(&key),
        probe: ProbeKey::derive(&key),
    };
    let mut others = Vec::with_capacity(entries.len());
    for (at, path) in entries.iter().enumerate() {
        others.push(entry(path, zone).map_err(|refused| Unmade::Entry(at, refused))?);
    }
    install(lock.directory(), (version, zone), &own, &others).map_err(Unmade::Uninstalled)?;
    let mut listed: Vec<Host> = others.iter().map(|peer| peer.entry.host).collect();
    listed.push(own.entry.host);
    listed.sort_unstable();
    Ok(listed)
}
