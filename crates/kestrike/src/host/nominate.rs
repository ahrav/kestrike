//! The lab nomination of a standby: the order of the writes by which a lab command, on the second owner host
//! of a lab pair, names that host the standby of its shard and hands its waiting owner the witness of a
//! nomination. Every store write is one of the reconciler's own gated writes, made through the reconciler's
//! functions over the store the caller hands in. The module compiles for tests and under the lab cfg alone
//! and constructs no gate; [`lab_nominate`], under the lab cfg alone, is the one way a binary reaches it.
//!
//! Invariants:
//!
//! - ORDER: one nomination makes, in this order: the standby's attach record
//!   (`Reconciler::record_standby`); the wait for the pair that the standby's own wait enrolls, which the
//!   nomination reads and never writes; a read of the shard's `(g, owner, E)`; the census slot of the
//!   candidate at that target (`Reconciler::reserve`); the designation (`Reconciler::designate`); the fence
//!   of the owner that target names (FENCE-STATED); a second read of the target; and the witness, which
//!   names that target and expires [`WITNESS_US`] behind a reading of the clock its caller gives. Behind
//!   the witness it looks for the standby's service.
//! - RECONCILER-WRITES: every store write is the reconciler's, under the standby gate the caller passes,
//!   and the module calls no write of the store client: the designation is `Reconciler::designate`, which
//!   holds the census slot, the tenure and the enrolled pair to its own reads. The enrollment is the
//!   standby's, under that process's own gate and owner lock (`enroll_standby` in the standby's wait).
//! - FENCE-STATED: a takeover's first step refuses until the volume's record holds the takeover fence's
//!   mark of the owner it displaces, which the zone loop writes behind the control plane's detach of that
//!   owner's instance. A lab pair has no such loop, so the nomination writes the fence through the
//!   reconciler's functions in the loop's order ([`fenced`]): `Reconciler::deposition` and
//!   `Reconciler::end_deposed`, which ends the owner's attach entry; two listings of the volume, each
//!   stated behind a wait of the zone loop's settle time on the caller's clock, with the reading at which
//!   it was stated; and `Reconciler::deposition` again and `Reconciler::mark_deposed`. The listings are the
//!   caller's, from its configuration. The limit, in the words every record of a lab takeover states: the
//!   fence's mark is a lab command's, written over two listings stated from the configuration; the former
//!   owner's instance kept its attachment; no run under it is evidence for the fence or for a control
//!   plane's detach; what stands between a former owner and the volume is its end, its lost processes or
//!   its withdrawal behind the ended attach entry, and the device's reservation, which is the former
//!   owner's own until the standby's next start preempts it. A mark that stands is written no second time,
//!   and the waits are made only ahead of a mark to write.
//! - STALE-RETRIES: a step that finds another `(g, owner, E)` than the one read ahead of it, a write that
//!   lost its version condition, and a second read that shows another target each start again at the read
//!   of the target. The census slot and the designation follow the record: a reservation over a slot of
//!   the earlier target takes the record's target, and a designation that stands is written no second
//!   time.
//! - REFUSAL-ENDS: every other refusal ends the nomination with that refusal and no further write, the
//!   census's refusal of the candidate among them.
//! - NOTHING-OF-THE-OWNER: a nomination takes no status, record or report of the shard's owner and no
//!   evidence that a host is gone: it tells the reservation that no host is lost. Its writes are the same
//!   beside an owner that serves and beside one whose processes are lost. An owner that serves reads the
//!   end of its attach entry at its next poll and withdraws with no request.
//! - WITNESS-RENEWED: where a witness expired with no service of the standby, the nomination reads the
//!   shard's record again. While the record names the owner of the witnessed target, it starts again at
//!   that read and writes the next witness. Once the record names the standby's host owner, the takeover's
//!   write committed: no witness is owed, and the nomination looks for the service alone.
//! - CANDIDATE-STATED: no agent of a lab host seals a report, so the candidate report the census reads is
//!   one the nomination states ([`candidate`]): its writer is the standby's host, its recovery gauge shows
//!   one free slot, and every other gauge reads unavailable. It is no observation of a host.
//! - NO-LISTING: the attach record is written with no control plane's listing, so the nomination stands
//!   for the absence of the standby's attachment that `Reconciler::record_standby` leaves to its caller.
//!   On a lab pair the standby's instance holds the attachment from the start, so that absence does not
//!   hold: every record of a lab takeover names it a limit.
//! - OWN-LOG: the store client of a nomination works under a watermark log of its own, the file
//!   [`NOMINATE_LOG`] of the standby's state directory, which [`session`] records empty at each
//!   nomination's start: a nomination uses no value that an earlier one read. It takes no owner lock and
//!   opens no file of the store session's log, which the standby's owner holds under its lock.

use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use crate::bind::supervise::WITNESS_US;
use crate::bind::{HeldDirectory, KEPT_ACT, KeptStaging};
use crate::failover::attachments::{Peer, Unlisted};
use crate::failover::bounds::Bounds;
use crate::failover::detect::host::Revalidated;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{
    Binding, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{ERA, ShardRecord, VolumeRecord};
use crate::failover::report::{
    BuildIdentity, Detector, Gauge, Headroom, HostReport, HostState, Members, SCHEMA, WriterId,
};
use crate::failover::retire::Target;
use crate::failover::standbys::{Population, Zone};
use crate::failover::zone_loop::config::DETACH_SETTLE_US;
use crate::net::ownership::Shard;
use crate::storage::store::{
    Client, FileLog, Key, Refusal, Store, StoreError, Watermark, WatermarkLog,
};

/// The name of a nomination's watermark log in the standby's state directory (OWN-LOG).
pub(crate) const NOMINATE_LOG: &str = "nominate-watermark";

/// The census of a lab cell: its one zone, and the one slot its one shard takes.
const ZONE: Zone = Zone(1);
const POPULATION: Population = Population { cap: 1 };

/// Whether `name` is an entry of a nomination's watermark log in the state directory, in any ASCII case, as
/// [`log_entry`](super::owner_store::log_entry) reads the store session's.
pub(crate) fn log_entry(name: &[u8]) -> bool {
    super::owner_store::entry_of(name, NOMINATE_LOG)
}

/// The standby a nomination names: its shard, its volume, host and instance, the instance of each owner
/// host of the pair, which the attach record binds an unbound live entry to, and the owner's bounds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Standby<'s> {
    pub(crate) shard: Shard,
    pub(crate) holder: Holder,
    pub(crate) peers: &'s [Peer],
    pub(crate) bounds: &'s Bounds,
}

/// What a nomination reads and does beside the store: the standby host's `CLOCK_BOOTTIME` in microseconds,
/// `None` where the clock gives no reading; the wait between two looks; the listing of the volume as the
/// caller states it; the write of a witness for the standby's owner; and whether the standby's record shows
/// a child that serves.
pub(crate) struct Beside<'b> {
    pub(crate) now_us: &'b mut dyn FnMut() -> Option<u64>,
    pub(crate) pause: &'b mut dyn FnMut() -> io::Result<()>,
    pub(crate) listed: &'b mut dyn FnMut() -> Result<Vec<String>, Unlisted>,
    pub(crate) witness: &'b mut dyn FnMut(&Revalidated) -> io::Result<()>,
    pub(crate) serves: &'b mut dyn FnMut() -> io::Result<bool>,
}

/// Why a nomination ended short (REFUSAL-ENDS).
#[derive(Debug)]
pub(crate) enum Unnominated {
    /// The attach record's refusal.
    Attach(ReconcileError),
    /// A read of the volume's record or of the shard's failed.
    Records(StoreError),
    /// The census's refusal of the candidate, or the reservation's store error.
    Census(ReconcileError),
    Designation(ReconcileError),
    /// A refusal of the fence's end or of its mark.
    Fence(ReconcileError),
    /// The caller stated no listing of the volume.
    Listing,
    /// The standby host's clock gave no reading, so a witness has no expiry.
    Clock,
    Witness(io::Error),
    /// The wait between two looks, or the look at the standby's record, failed.
    Look(io::Error),
}

impl std::fmt::Display for Unnominated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Attach(refused) => write!(f, "the standby's attach record: {refused:?}"),
            Self::Records(error) => write!(f, "the records: {error:?}"),
            Self::Census(refused) => write!(f, "the census slot: {refused:?}"),
            Self::Designation(refused) => write!(f, "the designation: {refused:?}"),
            Self::Fence(refused) => write!(f, "the fence of the former owner: {refused:?}"),
            Self::Listing => f.write_str("the listing of the volume was not stated"),
            Self::Clock => f.write_str("the boot clock gave no reading"),
            Self::Witness(error) => write!(f, "the witness file: {error}"),
            Self::Look(error) => write!(f, "the look at the standby's record: {error}"),
        }
    }
}

/// The candidate report of the standby `holder` (CANDIDATE-STATED): the report the census reads in the
/// place of one a host agent sealed. The census reads its writer's host and, for a candidate whose attach
/// is live, its recovery gauge alone.
fn candidate(holder: &Holder) -> HostReport {
    let unread = Gauge::Unavailable;
    HostReport {
        schema: SCHEMA,
        writer: WriterId {
            host: holder.host,
            boot: [0; 16],
        },
        sequence: 1,
        sealed_at_us: 0,
        host: HostState {
            build: BuildIdentity {
                era: ERA,
                digest: None,
            },
            headroom: Headroom {
                ram: unread,
                cpu_load: unread,
                iops: unread,
                bandwidth: unread,
                attachments: unread,
                workers: unread,
                recovery: Gauge::known(0, 1),
            },
            health: None,
            detector: Detector::UNAVAILABLE,
            producer_missing: Members::Unavailable,
            recovery_io: unread,
            instance: Some(holder.instance),
            entries_refused: None,
            other_version_frames: None,
            other_version_statuses: None,
        },
        entries: Vec::new(),
    }
}

/// Whether `refused` says that the record a step read moved under it (STALE-RETRIES): another
/// `(g, owner, E)` than the step names, or a write that lost its version condition.
fn moved(refused: &ReconcileError) -> bool {
    let lost = ReconcileError::Store(StoreError::Refused(Refusal::Condition));
    matches!(refused, ReconcileError::Stale) || *refused == lost
}

/// The clock, the wait and the listing of [`Beside`], as a fence takes them.
type Stated<'f> = (
    &'f mut dyn FnMut() -> Option<u64>,
    &'f mut dyn FnMut() -> io::Result<()>,
    &'f mut dyn FnMut() -> Result<Vec<String>, Unlisted>,
);

/// Writes the takeover fence of the owner that `target` names, for `standby` (FENCE-STATED): the end of that
/// owner's attach entry, then, behind two listings a settle time apart, its mark. It writes nothing where
/// the volume's record holds that owner's mark.
///
/// # Errors
///
/// [`Unnominated::Fence`] with the refusal of a deposition, of the end or of the mark, and the errors of the
/// volume's read, of the listing, of the clock and of the wait.
fn fenced<S: Store, L: WatermarkLog>(
    gate: &StandbyGate,
    reconciler: &mut Reconciler<S, L>,
    standby: &Standby<'_>,
    target: Target,
    (now_us, pause, listed): Stated<'_>,
) -> Result<(), Unnominated> {
    let Standby {
        shard,
        holder,
        peers,
        ..
    } = *standby;
    let (host, former) = (holder.host, target.owner);
    let held = reconciler.read::<VolumeRecord>(Key::Volume(holder.volume));
    let held = held.map_err(Unnominated::Records)?;
    if held.value().deposed(former).is_some() {
        return Ok(());
    }
    let lookup = peers.iter().find(|peer| peer.host == former);
    let lookup = lookup.map(|peer| peer.instance);
    let mut now = || now_us().ok_or(Unnominated::Clock);
    let mut stated = || listed().map_err(|Unlisted| Unnominated::Listing);
    let shown = stated()?;
    let ended = reconciler
        .deposition(gate, shard, target, host, former, peers, &[])
        .and_then(|deposed| {
            reconciler.end_deposed(gate, &deposed, lookup, peers, &shown, (&[], &[]))
        });
    ended.map_err(Unnominated::Fence)?;
    // The settle time runs from the end's return to the first listing, and from that listing to the second.
    let requested = now()?;
    let mut settled = |after: u64| -> Result<(u64, Vec<String>), Unnominated> {
        while now()?.saturating_sub(after) < DETACH_SETTLE_US {
            pause().map_err(Unnominated::Look)?;
        }
        let at = now()?;
        Ok((at, stated()?))
    };
    let first = settled(requested)?;
    let second = settled(first.0)?;
    let listings = [&first, &second].map(|(at, rows)| Listing {
        at: *at,
        instances: rows,
    });
    let timing = Settle {
        requested,
        settle: DETACH_SETTLE_US,
    };
    let newest = || Ok(second.1.clone());
    let marked = reconciler
        .deposition(gate, shard, target, host, former, peers, &[])
        .and_then(|deposed| {
            reconciler.mark_deposed(gate, &deposed, peers, &listings, &[], timing, newest)
        });
    marked.map_err(Unnominated::Fence)
}

/// Nominates `standby` through `reconciler`, under `gate` (ORDER, RECONCILER-WRITES). Returns once
/// `beside.serves` reads the standby's record as one whose newest child serves, with the last witness the
/// nomination wrote, `None` where the shard's record named the standby's host owner ahead of every witness.
/// The waits have no bound of their own: `beside.pause` ends one by its error, and the caller's deadline
/// bounds the call.
///
/// # Errors
///
/// [`Unnominated`], with no write behind the step that refused (REFUSAL-ENDS).
pub(crate) fn nominate<S: Store, L: WatermarkLog>(
    gate: &StandbyGate,
    reconciler: &mut Reconciler<S, L>,
    standby: &Standby<'_>,
    beside: Beside<'_>,
) -> Result<Option<Revalidated>, Unnominated> {
    let Standby {
        shard,
        holder,
        peers,
        bounds,
    } = *standby;
    let Beside {
        now_us,
        pause,
        listed,
        witness,
        serves,
    } = beside;
    let (volume, host) = (holder.volume, holder.host);
    // NO-LISTING: the attach record is written with no listing.
    let binding = Binding {
        instance: holder.instance,
        unbound: peers,
        listing: None,
        stated: &[],
    };
    loop {
        match reconciler.record_standby(gate, shard, volume, host, ERA, bounds, &binding) {
            Ok(_) => break,
            Err(refused) if moved(&refused) => {}
            Err(refused) => return Err(Unnominated::Attach(refused)),
        }
    }
    loop {
        let held = reconciler.read::<VolumeRecord>(Key::Volume(volume));
        if held
            .map_err(Unnominated::Records)?
            .value()
            .enrolled(host)
            .is_some()
        {
            break;
        }
        pause().map_err(Unnominated::Look)?;
    }
    let target = |reconciler: &mut Reconciler<S, L>| {
        let record = reconciler.read::<ShardRecord>(Key::Shard(shard));
        record
            .map(|record| Target::of(record.value()))
            .map_err(Unnominated::Records)
    };
    let candidate = candidate(&holder);
    let mut last = None;
    loop {
        let read = target(reconciler)?;
        if read.owner == host {
            // WITNESS-RENEWED: the takeover's write committed, and no witness is owed.
            while !serves().map_err(Unnominated::Look)? {
                pause().map_err(Unnominated::Look)?;
            }
            return Ok(last);
        }
        let reserved = reconciler.reserve(
            gate,
            &POPULATION,
            bounds,
            ZONE,
            shard,
            read,
            &candidate,
            |_| None,
            |_, _, _| false,
        );
        let slot = match reserved {
            Ok(slot) => slot,
            Err(refused) if moved(&refused) => continue,
            Err(refused) => return Err(Unnominated::Census(refused)),
        };
        match reconciler.designate(gate, &slot, volume) {
            Ok(_) => {}
            Err(refused) if moved(&refused) => continue,
            Err(refused) => return Err(Unnominated::Designation(refused)),
        }
        match fenced(
            gate,
            reconciler,
            standby,
            read,
            (&mut *now_us, &mut *pause, &mut *listed),
        ) {
            Ok(()) => {}
            Err(Unnominated::Fence(refused)) if moved(&refused) => continue,
            Err(refused) => return Err(refused),
        }
        if target(reconciler)? != read {
            continue;
        }
        let stated = Revalidated {
            shard,
            target: read,
            until_us: now_us()
                .ok_or(Unnominated::Clock)?
                .saturating_add(WITNESS_US),
        };
        witness(&stated).map_err(Unnominated::Witness)?;
        last = Some(stated);
        loop {
            if serves().map_err(Unnominated::Look)? {
                return Ok(last);
            }
            if now_us().ok_or(Unnominated::Clock)? >= stated.until_us {
                break;
            }
            pause().map_err(Unnominated::Look)?;
        }
    }
}

/// The store client of one nomination over `store`, under the watermark log [`NOMINATE_LOG`] of the state
/// directory `state`, recorded empty by this call (OWN-LOG). It takes no lock.
///
/// # Errors
///
/// Each as the text its caller prints to its operator: the state directory's open, a staging entry of the
/// log that its sweep kept, and the log's record or the client's open over it.
pub(crate) fn session<S: Store>(state: &Path, store: S) -> Result<Client<S, FileLog>, String> {
    let failed = |error: io::Error| format!("nominate: the watermark log: {error}");
    let directory = HeldDirectory::open(state)
        .map_err(|error| format!("nominate: the state directory: {error}"))?;
    let mut log = FileLog::in_dir(directory.as_fd(), NOMINATE_LOG).map_err(failed)?;
    let (_, kept) = log.swept(directory.as_fd());
    if !kept.is_empty() {
        let kept = KeptStaging::joined(&kept, state, KEPT_ACT);
        return Err(format!("nominate: the watermark log: {kept}"));
    }
    log.record(&Watermark::default()).map_err(failed)?;
    Client::open(store, log).map_err(failed)
}

/// [`session`] and [`nominate`] for a lab build's word `nominate`, run on the standby's host beside its
/// waiting owner: the nomination of `holder` over `store`, the store both owner hosts read, under the
/// standby gate its caller built from the host's verified assignment. The witness goes to the witness file
/// of the state directory `state` (`bind::supervise::witnessed`), with its expiry on this host's boot clock.
/// `standby` is the standby with the instance of each owner host of the pair, `plane` the configured listing
/// of the volume, which the fence's two listings are stated from, and `looks` the wait between two looks and
/// the look at the standby's record, which answers whether its newest child serves.
///
/// # Errors
///
/// Each as the text its caller prints to its operator: those of [`session`], and the nomination's refusal.
#[cfg(kestrike_lab)]
pub fn lab_nominate<S: Store, K: crate::failover::attachments::ControlPlane>(
    gate: &StandbyGate,
    state: &Path,
    store: S,
    standby: (&Holder, &[Peer]),
    bounds: &Bounds,
    plane: &mut K,
    looks: (
        &mut dyn FnMut() -> io::Result<()>,
        &mut dyn FnMut() -> io::Result<bool>,
    ),
) -> Result<Option<Revalidated>, String> {
    use crate::storage::{BootClock, ServingClock};
    let ((holder, peers), (pause, serves)) = (standby, looks);
    let mut reconciler = Reconciler::new(session(state, store)?);
    let mut clock = BootClock::default();
    // A reading the clock refuses behind a suspend is acknowledged and taken once more.
    let mut now_us = || {
        clock.now_us().or_else(|| {
            clock.clear_suspend();
            clock.now_us()
        })
    };
    let standby = Standby {
        shard: super::owner_store::shard(),
        holder: *holder,
        peers,
        bounds,
    };
    let beside = Beside {
        now_us: &mut now_us,
        pause,
        listed: &mut || plane.attachments(&holder.volume),
        witness: &mut |witness| crate::bind::supervise::witnessed(state, witness),
        serves,
    };
    nominate(gate, &mut reconciler, &standby, beside)
        .map_err(|refused| format!("nominate: {refused}"))
}

#[cfg(test)]
#[path = "nominate_tests.rs"]
mod tests;
