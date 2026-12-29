//! This module formats initial directory listings and changes between checked directories.

use kestrike::failover::records::{Host, Layout};
use kestrike::failover::zone_loop::directory::{
    Directory, DirectoryState, DiskEntry, HostEntry, MAX_HOSTS, ReconcilerProjection,
};

use crate::directory::Keys;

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
