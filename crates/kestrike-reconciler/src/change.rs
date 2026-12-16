//! [`phrases`] states what one checked directory changes from another as short phrases: the version, the zone
//! hold, the role limit, each host added, each host's state, partition and color, each replaced key by its host's
//! number, and each shard added, removed or given another layout. `run` writes them to standard error for a
//! directory its tick admitted, and `check` prints them for a candidate file.
//!
//! NO-KEY-TEXT: each phrase is built from this module's own words and from numbers: a version, a host or shard
//! number, a partition, a color, a role limit.

use kestrike::failover::zone_loop::directory::{
    Directory, DirectoryState, HostEntry, ReconcilerProjection,
};

use crate::directory::Keys;

/// A directory with the keys of the file it was read from.
pub type Keyed = (Directory<ReconcilerProjection>, Keys);

/// The file's word for `state`.
fn state(state: DirectoryState) -> &'static str {
    match state {
        DirectoryState::Active => "active",
        DirectoryState::Draining => "draining",
        DirectoryState::Retired => "retired",
    }
}

/// Appends the phrases for a host that both directories list.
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

/// The phrases for what `next` changes from `prior`, the version first. A host that `prior` lists gets phrases
/// for its state, partition, color and keys; `Directory::succeeds` judges its removal, instance and zone.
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
                let (number, state) = (entry.host.get(), state(entry.state));
                out.push(format!("host {number} added, {state}"));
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
    out
}

#[cfg(test)]
#[path = "change_tests.rs"]
mod tests;
