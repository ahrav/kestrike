//! The host's agent alone: one call that runs the agent of a host which serves no shard, over a state
//! directory that holds an owner's provision and no owner. The host is one more voice of its zone: its agent
//! sends and hears heartbeats, answers probes and asks, and so votes on an owner that another host's standby
//! suspects. It is the supervisor's agent (`agent`) under the same zone link, peers file, port, clock and
//! reader of the zone's records, with no shell around it: no child, no status and no record line.
//!
//! Invariants owned by this module:
//!
//! - LOCKS-TO-THE-END: the call takes the supervisor's lock of the state directory, as a supervision does
//!   (`Record::open`), and the owner lock, under which it reads the host key and the verified assignment by
//!   the shell's own steps (`keyed::read_kept`), and it holds both until it returns. So while it runs no
//!   supervisor starts over the state directory, no owner's process takes the owner lock there, and no second
//!   call runs: a host number speaks through one agent.
//! - VOTER-NOT-OWNER: the call reads the zone's records once at its start, through the reader it was handed
//!   and ahead of its port's bind, and ends where a record names its host as owner or standby, or where the
//!   records do not read. A host is a voter or an owner's. The reading is one look: a record that comes to
//!   name the host behind the start ends nothing, and the operator keeps such a host out of the records.
//! - NO-REPORT-NO-WRITE: the agent's turn seals a report by its period, and the call installs none and hands
//!   none on, so no file and no reader holds a report of this host: the zone's loop reads a listed host with
//!   no report as unknown and names it for no standby. The call writes nothing into the zone's store, which
//!   it reads through its reader alone, and no state of ownership, durability or fencing. In the state
//!   directory it writes what the two locks' acquisitions write and an empty supervisor's record where none
//!   stood.
//! - HEARD-SAID: beside its start's lines, the call says one line for each change of what its detector reads
//!   of a host it tracks: the liveness of the host's last window close, and whether a healthy heartbeat of the
//!   last window and jitter stands behind it. It tracks the hosts the zone's records name.
//! - STOP-ENDS-IT-ALONE: the call returns once `stop` reads set, which it reads each turn, a turn of the
//!   supervisor's loop apart. It starts no process, so its end ends none and signals none.

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::super::descriptor;
use super::agent::{BELOW, Sealer, Unlinked};
use super::keyed;
use super::record::Record;
use super::shell::{Failed, Linked, reading};
use crate::failover::attachments::InstanceId;
use crate::failover::records::VolumeId;
use crate::host::time_namespace::Source;
use crate::host::zone_link::TURN_US;
use crate::storage::BootClock;

/// The text every line of the call on its error stream begins with.
const SAID: &str = "kestrike-owner: agent: ";

/// What one call of [`agent_alone`] runs over.
pub struct Alone<'a> {
    /// The state directory, which holds the host key, the assignment and the peers file.
    pub state: &'a Path,
    /// The volume the state directory's mappings record binds, which no process opens.
    pub volume: VolumeId,
    /// The instance of the configuration's attachment, which the assignment names.
    pub instance: InstanceId,
    pub time: &'a Source<'a>,
    /// The zone link, with the clock provider and the reader of the zone's records.
    pub zone: Linked<'a>,
    /// The stop request, which the call reads once a turn.
    pub stop: &'a AtomicBool,
    /// The stream of the call's lines, each offered once and whole in one `write` call.
    pub err: &'a mut dyn Write,
}

/// Runs the agent of a host alone until `stop` reads set (LOCKS-TO-THE-END, VOTER-NOT-OWNER,
/// NO-REPORT-NO-WRITE, HEARD-SAID, STOP-ENDS-IT-ALONE).
///
/// # Errors
///
/// [`Failed::Supervised`] where a supervisor or another call holds the state directory, [`Failed::Record`]
/// where its record does not open, [`Failed::Poll`] for a refused sleep, and [`Failed::Unlinked`] where the
/// link is not kept: the one read or the agent's construction refused, the owner lock held by an owner's
/// process among the causes, the zone's records did not read or name this host, or a step of the link
/// itself failed. Each stands ahead of the first datagram.
pub fn agent_alone(alone: Alone<'_>) -> Result<(), Failed> {
    let Alone {
        state,
        volume,
        instance,
        time,
        zone,
        stop,
        err,
    } = alone;
    let mut say = |line: &dyn std::fmt::Display| {
        let _ = err.write(format!("{SAID}{line}\n").as_bytes());
    };
    let mut record = match Record::open(state, volume) {
        Ok(Some(record)) => record,
        Ok(None) => return Err(Failed::Supervised),
        Err(error) => return Err(Failed::Record(error)),
    };
    let unlinked = |refused: keyed::Refused| Failed::Unlinked(Unlinked::Agent(refused.to_string()));
    let kept = keyed::read_kept(record.state(), state, (instance, volume));
    let (lock, key, assignment) = kept.map_err(unlinked)?;
    let Linked {
        link,
        clock,
        mut records,
    } = zone;
    let own = link.host();
    let listed = records.read();
    let listed = listed.map_err(|error| Failed::Unlinked(Unlinked::Records(error.kind())))?;
    let names = |record: &&crate::failover::records::ShardRecord| {
        record.owner == own || record.standby == Some(own)
    };
    if let Some(named) = listed.iter().find(names) {
        return Err(Failed::Unlinked(Unlinked::Named(named.shard)));
    }
    let shown = clock.is_some();
    let sealer = Sealer::new(&key, &assignment, time, Some(link)).map_err(unlinked)?;
    let linked = sealer.linked(link, record.state(), clock, records);
    let mut sealer = linked.map_err(Failed::Unlinked)?.alone();
    let partition = sealer.partition().unwrap_or(0);
    say(&format_args!(
        "alone: host={} partition={partition} reads the peers file of {} and the zone's records in {}, \
         opens no device and starts no process",
        own.get(),
        state.display(),
        link.store().display(),
    ));
    say(&sealer.in_force(link, shown));
    if sealer.below() {
        say(&BELOW);
    }
    let (mut clock, mut read_us) = (BootClock::default(), 0);
    while !stop.load(Ordering::Acquire) {
        descriptor::poll::<0>([], Duration::from_micros(TURN_US)).map_err(Failed::Poll)?;
        read_us = reading(&mut clock, read_us);
        // NO-REPORT-NO-WRITE: a sealer that runs alone installs nothing, so its turn returns no failure.
        let _ = sealer.turn(&[], &mut record, read_us);
        for line in sealer.said() {
            say(&line);
        }
        // An agent that is handed no status addresses no local process.
        drop(sealer.given());
    }
    drop(lock);
    Ok(())
}
