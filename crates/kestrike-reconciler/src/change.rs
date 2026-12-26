//! Phrases for the change between two checked directories. Key-replacement phrases contain only fixed text and
//! the host number.

use kestrike::failover::zone_loop::directory::{
    Directory, DirectoryState, DiskEntry, HostEntry, ReconcilerProjection,
};

use crate::directory::Keys;

/// A directory with the keys of the file it was read from.
pub type Keyed = (Directory<ReconcilerProjection>, Keys);

fn state(state: DirectoryState) -> &'static str {
    match state {
        DirectoryState::Active => "active",
        DirectoryState::Draining => "draining",
        DirectoryState::Retired => "retired",
    }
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

/// `phrases` always reports the version first, even when `next` and `prior` have the same version.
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
            None => {
                let (number, state, placed) =
                    (entry.host.get(), state(entry.state), entry.placement);
                let instance = entry.instance.as_str();
                out.push(format!(
                    "host {number} added, {state}, instance {instance}, zone {}, partition {}, color {}",
                    placed.zone.0, placed.partition.0, placed.color.0
                ));
            }
        }
    }
    let (reports, requests) = next_keys.replaced(prior_keys);
    for (kind, hosts) in [("report", reports), ("request", requests)] {
        for host in hosts {
            out.push(format!("host {} {kind} key replaced", host.get()));
        }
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
            None => out.push(format!("shard {number} added")),
            Some(layout) if layout != entry.layout => {
                out.push(format!("shard {number} layout changed"));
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
            None => out.push(format!(
                "disk {} added, host {}, reach {}, units {}",
                entry.volume.as_str(),
                entry.host.get(),
                entry.reach.word(),
                entry.units
            )),
        }
    }
    for entry in prior.disks() {
        if held(next, entry.volume).is_none() {
            out.push(format!("disk {} removed", entry.volume.as_str()));
        }
    }
    out
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
