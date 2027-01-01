//! This module formats initial directory listings and changes between checked directories.

use std::collections::BTreeSet;
use std::fmt;

use kestrike::failover::records::{Host, Layout};
use kestrike::failover::zone_loop::directory::{
    Directory, DirectoryState, DiskEntry, HostEntry, MAX_HOSTS, ReconcilerProjection, ShardEntry,
};
use kestrike::net::ownership::Shard;

use crate::directory::{Keys, Named, Rows};

/// A directory with the keys of the file it was read from.
pub type Keyed = (Directory<ReconcilerProjection>, Keys);

const BYTES: &str = "SHA-256 of its 32 bytes";

fn state(state: DirectoryState) -> &'static str {
    match state {
        DirectoryState::Active => "active",
        DirectoryState::Draining => "draining",
        DirectoryState::Retired => "retired",
    }
}

fn fields(layout: Layout) -> [(&'static str, u64); 4] {
    let Layout {
        units,
        slots,
        slot_units,
        entries,
    } = layout;
    [
        ("units", units),
        ("slots", u64::from(slots)),
        ("slot_units", u64::from(slot_units)),
        ("entries", u64::from(entries)),
    ]
}

fn values(layout: Layout) -> String {
    let words = fields(layout).map(|(name, value)| format!("{name} {value}"));
    words.join(", ")
}

fn moved(from: Layout, to: Layout) -> String {
    let pairs = fields(from).into_iter().zip(fields(to));
    let words: Vec<String> = pairs
        .filter(|((_, from), (_, to))| from != to)
        .map(|((name, from), (_, to))| format!("{name} {from} -> {to}"))
        .collect();
    words.join(", ")
}

fn digest(key: Option<String>) -> String {
    key.unwrap_or_else(|| "absent".to_owned())
}

fn placed(entry: &HostEntry, keys: &Keys, word: &str) -> String {
    let (number, state, placed) = (entry.host.get(), state(entry.state), entry.placement);
    let instance = entry.instance.as_str();
    let report = digest(keys.report_digest(entry.host));
    let request = digest(keys.request_digest(entry.host));
    format!(
        "host {number} {word}, {state}, instance {instance}, zone {}, partition {}, color {}, report key {BYTES} \
         {report}, request key {BYTES} {request}",
        placed.zone.0, placed.partition.0, placed.color.0
    )
}

fn host(next: &HostEntry, prior: &HostEntry, out: &mut Vec<String>) {
    let number = next.host.get();
    if next.state != prior.state {
        let (from, to) = (state(prior.state), state(next.state));
        out.push(format!("host {number} state {from} -> {to}"));
    }
    let (from, to) = (prior.placement, next.placement);
    if from.partition != to.partition {
        let (from, to) = (from.partition.0, to.partition.0);
        out.push(format!("host {number} partition {from} -> {to}"));
    }
    if from.color != to.color {
        let (from, to) = (from.color.0, to.color.0);
        out.push(format!("host {number} color {from} -> {to}"));
    }
}

fn held_by(entry: &DiskEntry, word: &str) -> String {
    let (volume, host) = (entry.volume.as_str(), entry.host.get());
    let (reach, units) = (entry.reach.word(), entry.units);
    format!("disk {volume} {word}, host {host}, reach {reach}, units {units}")
}

fn disk(next: &DiskEntry, prior: &DiskEntry, out: &mut Vec<String>) {
    let volume = next.volume.as_str();
    if next.host != prior.host {
        let (from, to) = (prior.host.get(), next.host.get());
        out.push(format!("disk {volume} host {from} -> {to}"));
    }
    if next.reach != prior.reach {
        let (from, to) = (prior.reach.word(), next.reach.word());
        out.push(format!("disk {volume} reach {from} -> {to}"));
    }
    if next.units != prior.units {
        let (from, to) = (prior.units, next.units);
        out.push(format!("disk {volume} units {from} -> {to}"));
    }
}

/// `phrases` always reports the version first, even when `next` and `prior` have the same version, and the host
/// count of `next` last, even when the two list the same hosts.
pub fn phrases(next: &Keyed, prior: &Keyed) -> Vec<String> {
    let ((next, next_keys), (prior, prior_keys)) = (next, prior);
    let mut out = vec![format!("version {} -> {}", prior.version(), next.version())];
    if next.zone_hold() != prior.zone_hold() {
        let (from, to) = (prior.zone_hold(), next.zone_hold());
        out.push(format!("zone_hold {from} -> {to}"));
    }
    if next.host_roles_max() != prior.host_roles_max() {
        let (from, to) = (prior.host_roles_max(), next.host_roles_max());
        out.push(format!("host_roles_max {from} -> {to}"));
    }
    for entry in next.hosts() {
        match prior.host(entry.host) {
            Some(earlier) => host(entry, earlier, &mut out),
            None => out.push(placed(entry, next_keys, "added")),
        }
    }
    let (reports, requests) = next_keys.replaced(prior_keys);
    for host in reports {
        let (number, digest) = (host.get(), digest(next_keys.report_digest(host)));
        out.push(format!(
            "host {number} report key replaced, {BYTES} {digest}"
        ));
    }
    for host in requests {
        let (number, digest) = (host.get(), digest(next_keys.request_digest(host)));
        out.push(format!(
            "host {number} request key replaced, {BYTES} {digest}"
        ));
    }
    let listed = |directory: &Directory<ReconcilerProjection>, shard| {
        let at = directory
            .shards()
            .binary_search_by_key(&shard, |entry| entry.shard);
        at.ok().map(|at| directory.shards()[at].layout)
    };
    for entry in next.shards() {
        let number = entry.shard.get();
        match listed(prior, entry.shard) {
            None => out.push(format!("shard {number} added, {}", values(entry.layout))),
            Some(layout) if layout != entry.layout => {
                let words = moved(layout, entry.layout);
                out.push(format!("shard {number} layout changed, {words}"));
            }
            Some(_) => {}
        }
    }
    for entry in prior.shards() {
        if listed(next, entry.shard).is_none() {
            out.push(format!("shard {} removed", entry.shard.get()));
        }
    }
    let held = |directory: &Directory<ReconcilerProjection>, volume| {
        let disks = directory.disks();
        let at = disks.binary_search_by_key(&volume, |entry| entry.volume);
        at.ok().map(|at| disks[at])
    };
    for entry in next.disks() {
        match held(prior, entry.volume) {
            Some(earlier) => disk(entry, &earlier, &mut out),
            None => out.push(held_by(entry, "added")),
        }
    }
    for entry in prior.disks() {
        if held(next, entry.volume).is_none() {
            out.push(format!("disk {} removed", entry.volume.as_str()));
        }
    }
    let hosts = next.hosts().len();
    out.push(format!("{hosts} of at most {MAX_HOSTS} hosts listed"));
    out
}

pub fn listing(first: &Keyed) -> Vec<String> {
    let (first, keys) = first;
    let mut out = vec![
        format!("version {}", first.version()),
        format!("zone_hold {}", first.zone_hold()),
        format!("host_roles_max {}", first.host_roles_max()),
    ];
    let hosts = first.hosts().iter();
    out.extend(hosts.map(|entry| placed(entry, keys, "listed")));
    for entry in first.shards() {
        let number = entry.shard.get();
        out.push(format!("shard {number} listed, {}", values(entry.layout)));
    }
    out.extend(first.disks().iter().map(|entry| held_by(entry, "listed")));
    out
}

pub fn retired(next: &Keyed, prior: Option<&Keyed>) -> Vec<Host> {
    let retired = |entry: &HostEntry| entry.state == DirectoryState::Retired;
    let before = |host| prior.and_then(|(prior, _)| prior.host(host));
    let hosts = next.0.hosts().iter().filter(|entry| retired(entry));
    hosts
        .filter(|entry| !before(entry.host).is_some_and(retired))
        .map(|entry| entry.host)
        .collect()
}

/// Only `DirectoryState::Draining` in `prior` counts as a drain. Unlisted hosts count as undrained.
pub fn undrained(retired: &[Host], prior: &Keyed) -> Vec<Host> {
    let drained = |host: &Host| {
        let listed = prior.0.host(*host);
        listed.is_some_and(|entry| entry.state == DirectoryState::Draining)
    };
    let hosts = retired.iter().filter(|host| !drained(host));
    hosts.copied().collect()
}

/// `--lost` treats `entry.instance` as terminated based on the operator's assertion.
pub fn lost(entry: &HostEntry) -> String {
    let (number, instance) = (entry.host.get(), entry.instance.as_str());
    format!(
        "host {number} is retired with no drain under `--lost {number}`, the word for a host whose instance \
         {instance} reads terminated; this command reads no instance"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unkept {
    /// Only the repaired file lists the host.
    Left(Host),
    /// Only the candidate lists the host.
    Added(Host),
    /// `Changed` lists field differences from the repaired row with the fewest differences for the host, plus
    /// any report or request key mismatches.
    Changed(Host, Vec<&'static str>),
    ShardLeft(Shard),
    ShardAdded(Shard),
    ShardChanged(Shard, Vec<&'static str>),
    Value(&'static str),
}

impl fmt::Display for Unkept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Left(host) => write!(f, "it leaves out host {}", host.get()),
            Self::Added(host) => write!(f, "it adds host {}", host.get()),
            Self::Changed(host, fields) => {
                let fields = fields.join(", ");
                write!(f, "it changes the {fields} of host {}", host.get())
            }
            Self::ShardLeft(shard) => write!(f, "it leaves out shard {}", shard.get()),
            Self::ShardAdded(shard) => write!(f, "it adds shard {}", shard.get()),
            Self::ShardChanged(shard, fields) => {
                let fields = fields.join(", ");
                write!(f, "it changes the {fields} of shard {}", shard.get())
            }
            Self::Value(name) => write!(f, "it changes {name}"),
        }
    }
}

fn differing(next: &HostEntry, held: &HostEntry) -> Vec<&'static str> {
    let (to, from) = (next.placement, held.placement);
    let fields = [
        ("instance", next.instance != held.instance),
        ("zone", to.zone != from.zone),
        ("partition", to.partition != from.partition),
        ("color", to.color != from.color),
        ("state", next.state != held.state),
    ];
    let differs = fields.iter().filter(|(_, differs)| *differs);
    differs.map(|(name, _)| *name).collect()
}

/// Gives a row of `named` in `held` the number under which `next` alone lists that row's values, as a row whose
/// number was typed over, and returns each such row as it stood with the row of `next` that took it. A row stays
/// where `next` keeps its values under `named` or under an earlier number, so equal rows give one number at most,
/// and the last row of `named` whose values no earlier number took stays for `named` itself.
fn retype<T: Copy + PartialEq, N: Copy + PartialEq>(
    held: &mut [T],
    next: &[T],
    named: N,
    number: fn(&mut T) -> &mut N,
) -> Vec<(T, T)> {
    let of = |mut row: T| *number(&mut row);
    let own = next.iter().copied().find(|row| of(*row) == named);
    let mut taken: Vec<(T, T)> = Vec::new();
    for row in next {
        let mut typed = *row;
        *number(&mut typed) = named;
        let moved = |row: &T| taken.iter().any(|(typed, _)| typed == row);
        let known = held.iter().any(|held| of(*held) == of(*row));
        let other = |held: &T| of(*held) == named && *held != typed && !moved(held);
        let last = !held.iter().any(other);
        let stays = known || last || own == Some(typed) || moved(&typed);
        let place = held.iter_mut().find(|held| **held == typed);
        if let (false, Some(place)) = (stays, place) {
            *place = *row;
            taken.push((typed, *row));
        }
    }
    taken
}

fn host_row(row: &HostEntry) -> String {
    let (number, instance) = (row.host.get(), row.instance.as_str());
    let (placed, state) = (row.placement, state(row.state));
    format!(
        "host {number} with instance {instance}, zone {}, partition {}, color {}, state {state}",
        placed.zone.0, placed.partition.0, placed.color.0
    )
}

fn shard_row(row: &ShardEntry) -> String {
    format!("shard {} with {}", row.shard.get(), values(row.layout))
}

/// Lists each row of `named` whose number was typed over under the number that `next` gives it, and returns one
/// phrase for each. The file does not tell which of its rows was typed over, so each phrase names the row that
/// `next` takes for it.
pub(crate) fn renumber(rows: &mut Rows, (next, _): &Keyed, named: Option<Named>) -> Vec<String> {
    match named {
        Some(Named::Host(host)) => {
            let taken = retype(&mut rows.hosts, next.hosts(), host, |row| &mut row.host);
            let phrase = |(held, row): &(HostEntry, HostEntry)| {
                let (held, number) = (host_row(held), row.host.get());
                format!(
                    "the candidate takes the row of {held} as host {number}, and keeps a report key and a request key \
                     that the file gives host {number}, where it gives any"
                )
            };
            taken.iter().map(phrase).collect()
        }
        Some(Named::Shard(shard)) => {
            let taken = retype(&mut rows.shards, next.shards(), shard, |row| &mut row.shard);
            let phrase = |(held, row): &(ShardEntry, ShardEntry)| {
                let (held, number) = (shard_row(held), row.shard.get());
                format!("the candidate takes the row of {held} as shard {number}")
            };
            taken.iter().map(phrase).collect()
        }
        Some(Named::RolesMax) | None => Vec::new(),
    }
}

/// The phrase of a candidate that [`unkept`] passes and that lists fewer rows than the file, which then listed a
/// number more than once. It names each row that the candidate leaves out.
pub(crate) fn short((next, _): &Keyed, rows: &Rows) -> Option<String> {
    let words = |hosts: &[HostEntry], shards: &[ShardEntry]| -> Vec<String> {
        let hosts = hosts.iter().map(host_row);
        hosts.chain(shards.iter().map(shard_row)).collect()
    };
    let held = words(&rows.hosts, &rows.shards);
    let next = words(next.hosts(), next.shards());
    let lacks = |(at, row): &(usize, &String)| !next.contains(row) || held[..*at].contains(row);
    let lost = held.iter().enumerate().filter(lacks);
    let lost: Vec<String> = lost.map(|(_, row)| format!("a row of {row}")).collect();
    let (has, had, lost) = (next.len(), held.len(), lost.join(" and "));
    (has < had).then(|| {
        format!(
            "the candidate has {has} rows of hosts and shards where the failing file has {had}, and leaves out {lost}"
        )
    })
}

pub(crate) fn unkept(next: &Keyed, rows: &Rows, named: Option<Named>) -> Vec<Unkept> {
    let host = match named {
        Some(Named::Host(host)) => Some(host),
        _ => None,
    };
    let mut out = unkept_hosts(next, rows, host);
    let (next, _) = next;
    let held: BTreeSet<Shard> = rows.shards.iter().map(|entry| entry.shard).collect();
    let listed: BTreeSet<Shard> = next.shards().iter().map(|entry| entry.shard).collect();
    let left = held.difference(&listed);
    out.extend(left.map(|shard| Unkept::ShardLeft(*shard)));
    let kept = (next.shards().iter()).filter(|entry| named != Some(Named::Shard(entry.shard)));
    for entry in kept {
        let rows = rows.shards.iter().filter(|row| row.shard == entry.shard);
        let differing = |row: &ShardEntry| -> Vec<&'static str> {
            let pairs = fields(entry.layout).into_iter().zip(fields(row.layout));
            let differing = pairs.filter(|((_, to), (_, from))| to != from);
            differing.map(|((name, _), _)| name).collect()
        };
        let fields = rows.map(differing).min_by_key(Vec::len).unwrap_or_default();
        if !fields.is_empty() {
            out.push(Unkept::ShardChanged(entry.shard, fields));
        }
    }
    let added = listed.difference(&held);
    out.extend(added.map(|shard| Unkept::ShardAdded(*shard)));
    if next.zone_hold() != rows.zone_hold {
        out.push(Unkept::Value("zone_hold"));
    }
    if next.host_roles_max().get() != rows.host_roles_max && named != Some(Named::RolesMax) {
        out.push(Unkept::Value("host_roles_max"));
    }
    out
}

/// `unkept_hosts` reports differences between `next` and `rows`. A host of `rows` that `next` omits is `Left`, and a
/// host of `next` outside `rows` other than `named` is `Added`. A host other than `named` is `Changed` when its
/// row in `next` differs from every `rows` entry for that host, or `rows` holds report or request digests for
/// the host and the candidate fails to match any digest of the corresponding kind.
fn unkept_hosts(next: &Keyed, rows: &Rows, named: Option<Host>) -> Vec<Unkept> {
    let (next, keys) = next;
    let mut listed: Vec<Host> = rows.hosts.iter().map(|entry| entry.host).collect();
    listed.sort_unstable();
    listed.dedup();
    let mut out: Vec<Unkept> = (listed.iter())
        .filter(|host| next.host(**host).is_none())
        .map(|host| Unkept::Left(*host))
        .collect();
    for host in listed.iter().filter(|host| Some(**host) != named) {
        let Some(entry) = next.host(*host) else {
            continue;
        };
        let held = rows.hosts.iter().filter(|held| held.host == *host);
        let mut fields = (held.map(|held| differing(entry, held)))
            .min_by_key(Vec::len)
            .unwrap_or_default();
        let (reports, requests) = rows.key_digests(*host);
        let kept = |held: &[String], key: Option<String>| {
            held.is_empty() || key.is_some_and(|key| held.contains(&key))
        };
        if !kept(&reports, keys.report_digest(*host)) {
            fields.push("report key");
        }
        if !kept(&requests, keys.request_digest(*host)) {
            fields.push("request key");
        }
        if !fields.is_empty() {
            out.push(Unkept::Changed(*host, fields));
        }
    }
    let added = next.hosts().iter().map(|entry| entry.host);
    let added = added.filter(|host| Some(*host) != named && listed.binary_search(host).is_err());
    out.extend(added.map(Unkept::Added));
    out
}

/// `check` accepts cross-zone additions and activations; these lines are advisory.
pub fn outside(next: &Keyed, prior: &Keyed) -> Vec<String> {
    let (next, prior) = (&next.0, &prior.0);
    let zone = next.zone();
    let mut out = Vec::new();
    for entry in next.hosts() {
        let act = match prior.host(entry.host) {
            _ if entry.placement.zone == zone => continue,
            None => "added",
            Some(earlier)
                if entry.state == DirectoryState::Active && earlier.state != entry.state =>
            {
                "set to `active`"
            }
            Some(_) => continue,
        };
        let (number, other) = (entry.host.get(), entry.placement.zone.0);
        out.push(format!(
            "host {number} is {act} with zone {other}, another zone than the directory file's zone {}",
            zone.0
        ));
    }
    out
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
