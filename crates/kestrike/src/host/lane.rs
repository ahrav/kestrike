//! After recovery, the lane thread holds the owner process's store [`Client`] and runs the serving tenure's store
//! requests as [`Job`]s. The lane's second thread runs the attachment [`Listing`]s. The owner thread submits both and
//! adopts each [`Done`] by polling.
//!
//! Invariants:
//!
//! - STORE-OFF-POLL: on a threaded lane, every store request of a serving tenure runs in `ran` on the lane thread.
//!   [`Lane::submit`] and [`Lane::poll`] wait for no store request: `submit` takes the queue lock, which the lane
//!   thread holds only to pick a job, and `poll` reads the count of completions the thread sent and, when one
//!   landed or the thread ended, the completion channel once. The inline lane of test builds runs each job on its
//!   caller's thread inside `submit`. After `Inline::defer` enables queuing, `submit` queues each job and each
//!   `Inline::release_deferred` call runs the oldest queued job, if any.
//! - ONE-ISSUER: one thread holds the client and runs one job at a time, to its end. A request of unknown outcome may
//!   still commit after the next request issues (SERIAL-ISSUE of `storage::store::client`).
//! - BOUNDED: at most [`DEPTH`] jobs are outstanding, from their submit to the adoption of their completion, and at
//!   most one of each kind; a submit past either bound, or to a lane whose thread ended, returns its job unrun.
//! - VIEW-FIRST: on a threaded lane, a queued [`Job::View`] runs before every other queued job; the others run in
//!   submission order. A View submitted while a job runs waits for that job to end.
//! - SET-BY-VALUE: a job that writes the shard record moves the tenure's [`PossiblyNamed`] to the lane thread, and its
//!   completion moves the set back, so one thread holds the set at a time. [`Job::Transfer`] writes the shard record
//!   without the set: the withdrawn owner submits it after the acknowledged certify returned the set. The caller holds
//!   one set per tenure (PossNamedCoversStore of [`checkpoint`]). A [`Done::Panicked`] completion, or a close with the
//!   job outstanding, loses the set, and the caller ends the tenure.
//! - CONTAINED: a job unwind that reaches `ran` completes as [`Done::Panicked`], and the thread keeps the client; a
//!   panic raised while another unwinds aborts the process. When the lane thread ended outside that containment,
//!   `poll` delivers the completions it sent, then one `Done::Panicked` for each outstanding job with none.
//! - JOINED: on a threaded lane, [`Lane::end`] and `Drop` close the queue, drop the jobs the thread has not taken, and
//!   join both threads, which waits for the running job and the outstanding listing. Dropping an inline `Lane` discards
//!   queued jobs and the completions of outstanding jobs.
//! - MONITORS-HANDED-BACK: after each job `ran` runs, a contained panic included, the lane thread copies the
//!   client's [`Monitors`] into the completion it sends, so [`Lane::monitors`] is the copy taken after the last
//!   adopted job that carried one; a [`Done::Panicked`] that `poll` delivers for an ended thread keeps the earlier
//!   copy. The owner thread reads it with no lock and no syscall beyond the poll's channel receive.

use std::collections::VecDeque;
use std::mem::Discriminant;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{Scope, ScopedJoinHandle};

use super::gate::HostGate;
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::evidence::Pair;
use crate::failover::flip::volume_state;
use crate::failover::loss::Receipt;
use crate::failover::reconcile::{StandbyGate, flip_pends};
use crate::failover::records::{
    Host, ShardRecord, StatedLimits, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::retire::{Stale, Target};
use crate::net::ownership::Shard;
use crate::storage::checkpoint::{
    self, CaptureEpoch, CutIntact, LostTries, PossiblyNamed, StagedCheckpoint, SuffixBounds,
    SuffixDue, WriteRefused,
};
use crate::storage::page_coverage::{PageReply, PageRequest};
use crate::storage::store::{
    Alarm, CallTimes, Client, Key, Outgoing, Read, Store, StoreError, Tally, Transferred,
    WatermarkLog,
};
use crate::storage::{CpuSet, LoadedEnds, Platform, Storage, contain};

/// The most jobs outstanding at once.
pub const DEPTH: usize = 4;

/// A store job the lane thread runs. Each variant is one kind; the lane holds at most one job of each kind.
#[derive(Debug)]
pub enum Job {
    /// `sent_at` is a serving-clock sample the submitter takes before the submit,
    /// which [`Done::View`] returns unchanged. A View can wait in the queue and behind the job running at its submit,
    /// so the shard read is sent at or after `sent_at` and before the completion's adoption: `sent_at` is a lower
    /// bound on the send time, and the adoption time an upper bound.
    View {
        volume: VolumeId,
        shard: Shard,
        sent_at: u64,
        paired: bool,
    },
    /// Confirms the tenure's set over `read` with an own shard-record write ([`checkpoint::confirm`]).
    Confirm {
        possible: PossiblyNamed,
        read: Read<ShardRecord>,
        own: Target,
        holds: (u64, u64),
    },
    /// `ends` identifies the predecessor suffix ends the load certified for the owner's attach.
    /// Over a storage that returns `None` for its block-write verdict the job sends no store request and returns the
    /// read with `false`.
    Open {
        possible: PossiblyNamed,
        read: Read<ShardRecord>,
        own: Target,
        ends: LoadedEnds,
        bounds: SuffixBounds,
        holds: (u64, u64),
    },
    /// Each request represents an in-flight write to a distinct page.
    Page { requests: Vec<PageRequest> },
    /// Runs one store step of the tenure's open suffix over `read`, which shows `own`, under `bounds`.
    Step {
        possible: PossiblyNamed,
        read: Read<ShardRecord>,
        own: Target,
        bounds: SuffixBounds,
        holds: (u64, u64),
    },
    PageStep {
        requests: Vec<PageRequest>,
        possible: PossiblyNamed,
        read: Read<ShardRecord>,
        own: Target,
        bounds: SuffixBounds,
        holds: (u64, u64),
    },
    /// Publishes `staged` over `read`, which shows `own`, under the proof `cut` and the capture epoch `epoch` the owner
    /// thread read directly before the submit. The tenure knows `read`'s checkpoint when its set holds that slot.
    Publish(Box<Publish>),
    /// Certifies the suffix of `session` to `end` over `read`, which shows `own`, or confirms `read` when it records
    /// no suffix of `session`.
    Certify {
        possible: PossiblyNamed,
        read: Read<ShardRecord>,
        own: Target,
        session: u64,
        end: u64,
        holds: (u64, u64),
    },
    /// The withdrawn owner's planned transfer ([`Client::transfer`]) of `read`, the record its certify committed, to
    /// `target` for the tenure `outgoing` names. The job carries the standby gate and its completion returns it.
    ///
    /// ENDED-GRANTS-NOTHING: the job reads the volume record of `read`'s active volume after the shard read whose
    /// version the write conditions on, and issues the write only when that record enrolls a pair for `target`'s live
    /// attach. A target whose entry reads ended, gone or unenrolled refuses `Stale(Target)`, and a failed read returns
    /// its error. Each error ends the job before the shard write. An attach end can commit between the volume read and
    /// the shard write.
    ///
    /// HOLD-UNDER-NAMED-SHARD (`failover::flip`): a shard's step acts on no volume that another shard's record
    /// owns, so the job judges the volume record that read returned under `read` by [`volume_state`] and refuses
    /// `Stale(Target)`, with no write, where the record names another shard than `read`'s. A record that names no
    /// shard passes, as it passes every reader of the rule. A name that lands behind the volume read is read at
    /// the target's role read, which parks on it (`host::recover`).
    Transfer {
        gate: StandbyGate,
        read: Read<ShardRecord>,
        outgoing: Outgoing,
        target: Host,
        own: Option<StatedLimits>,
    },
    /// The owner's pair drop: an exact-version replace of `read`, the volume record a [`Job::View`] returned, with
    /// [`VolumeRecord::dropped`] of `pairs` for `session`, which keeps the record's fence (EndOrder). The caller
    /// passes the pairs that [`Owner::owner_reclaim`](crate::net::Owner::owner_reclaim) returned for the poll that
    /// judged `read`, less each pair of a host the View's shard record names owner or standby (NAMED-PAIR-KEPT in
    /// `host::duties`). The job returns a client refusal, a lost version condition or an unknown outcome unchanged,
    /// and the owner rereads the record on its next poll.
    Drop {
        read: Read<VolumeRecord>,
        pairs: Vec<Pair>,
        session: u64,
    },
    /// Sends on `started` from the lane thread, then waits until `release` receives or hangs up.
    #[cfg(test)]
    Hold {
        started: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
    },
    /// Completes at once.
    #[cfg(test)]
    Mark,
}

/// A job's completion, which [`Lane::poll`] adopts once. A shard-record job's completion returns the set it carried.
#[derive(Debug)]
pub enum Done {
    /// The two reads' results and the job's `sent_at`. The lane issues the shard read whatever the volume read
    /// returned; both use one client, so a client withdrawn before the View refuses both with no request.
    View {
        sent_at: u64,
        volume: Result<Read<VolumeRecord>, StoreError>,
        shard: Result<Read<ShardRecord>, StoreError>,
    },
    /// The set and [`checkpoint::confirm`]'s result.
    Confirm {
        possible: PossiblyNamed,
        confirmed: Result<Read<ShardRecord>, WriteRefused>,
    },
    /// The set and [`checkpoint::open_suffix`]'s result: the last committed read, or the supplied read when the call
    /// wrote nothing, and whether this call opened the suffix log. `false` follows a record that names no checkpoint,
    /// an unsettled floor, a busy or poisoned capture mutex, closed storage, invalid bounds, or a log already open or
    /// used. Where the returned read holds a suffix of the tenure's session, an Open over that read and set with no
    /// `ends` reuses that suffix with no store request. Where the read holds none, that Open sends the reservation's
    /// write when `SuffixLog::place` returns `Ok(true)` under the storage's capture mutex; if the placement returns
    /// `Ok(false)` or the capture mutex try fails, that Open returns the read with `false` ahead of every store
    /// request.
    /// An error can follow writes that committed. `false` also follows a storage that returns `None` for its
    /// block-write verdict.
    /// `spent` is the opening's decision that the read record leaves no LSN for a suffix of the tenure. The opening
    /// takes it behind its ownership, layout and manifest checks and ahead of its certification write, so it stands
    /// beside a refused or unanswered certification as beside `WriteRefused::Spent`.
    /// `lost` holds the open's tries of the capture mutex that found it held.
    Open {
        possible: PossiblyNamed,
        opened: Result<(Read<ShardRecord>, bool), WriteRefused>,
        spent: bool,
        lost: LostTries,
    },
    Listing {
        plane: Plane,
        listed: Result<Vec<String>, Unlisted>,
        sent_at: u64,
    },
    Page {
        replies: Vec<PageReply>,
    },
    /// The step's set, its last committed read or first refusal, and the signals the log raised before its writes.
    /// `due` is `None` if the step's sample finds the storage in finalization or fails its one try of the capture
    /// mutex, the storage or opened log belongs to a different pair than the set, or the set does not hold the read
    /// under `own`. `lost` holds the step's tries of the capture mutex that found it held.
    Step {
        possible: PossiblyNamed,
        stepped: Result<Read<ShardRecord>, WriteRefused>,
        due: Option<SuffixDue>,
        lost: LostTries,
    },
    PageStep {
        replies: Vec<PageReply>,
        possible: PossiblyNamed,
        stepped: Result<Read<ShardRecord>, WriteRefused>,
        due: Option<SuffixDue>,
        lost: LostTries,
    },
    /// The Publish's set and stage, and the committed read or the refusal.
    Publish {
        possible: PossiblyNamed,
        staged: StagedCheckpoint,
        published: Result<Read<ShardRecord>, WriteRefused>,
    },
    Certify {
        possible: PossiblyNamed,
        certified: Result<Read<ShardRecord>, WriteRefused>,
    },
    /// The gate the job carried and [`Client::transfer`]'s result, or the enrollment read's refusal with no write:
    /// `Stale(Target)` for a target the volume record leaves unenrolled or a volume record that names another shard
    /// than the job's read, and the read's error for a failed read.
    Transfer {
        gate: StandbyGate,
        transferred: Result<Transferred, StoreError>,
    },
    /// The replace's result; `None` when [`VolumeRecord::dropped`] admitted no record and the job issued no request.
    Drop {
        dropped: Option<Result<Read<VolumeRecord>, StoreError>>,
    },
    #[cfg(test)]
    Held,
    #[cfg(test)]
    Marked,
    /// A shard-record write the job began has an unknown outcome and may commit, and the job's set is lost, so the
    /// caller ends the tenure on `Panicked`. When the lane thread ended, a `Panicked` job may never have run. A refused
    /// submit returns the unrun job to the caller.
    Panicked,
}

/// Runs `job` over `client` and `storage` on the calling thread: the lane thread, or the submitting thread of an
/// inline test lane.
fn ran<S: Store, L: WatermarkLog, P: Platform>(
    job: Job,
    client: &mut Client<S, L>,
    storage: &Storage<P>,
) -> Done {
    let run = || match job {
        Job::View {
            volume,
            shard,
            sent_at,
            paired,
        } => {
            let (volume, shard) = match paired {
                true => client.read_view(volume, shard, sent_at),
                false => {
                    let volume = client.read_volume(volume);
                    (volume, client.read_sent(Key::Shard(shard), sent_at))
                }
            };
            Done::View {
                sent_at,
                volume,
                shard,
            }
        }
        Job::Confirm {
            mut possible,
            read,
            own,
            holds,
        } => {
            let confirmed = client.again(holds, |client| {
                checkpoint::confirm(client, &mut possible, &read, own)
            });
            Done::Confirm {
                possible,
                confirmed,
            }
        }
        Job::Open {
            mut possible,
            read,
            own,
            ends,
            bounds,
            holds,
        } => {
            let mut lost = LostTries::default();
            let (opened, spent) = client.again(holds, |client| {
                checkpoint::open_suffix(
                    client,
                    &mut possible,
                    (read, own),
                    (storage, &ends),
                    bounds,
                    &mut lost,
                )
            });
            Done::Open {
                possible,
                opened,
                spent,
                lost,
            }
        }
        #[cfg(test)]
        Job::Page { requests } if LANE_HOOK.get().is_some() => {
            paged(
                requests.iter().map(PageRequest::page),
                Point::PageSubmitted,
                client,
            );
            let replies = PageRequest::run_all(requests, client);
            paged(
                replies.iter().map(PageReply::page),
                Point::PageReturned,
                client,
            );
            Done::Page { replies }
        }
        Job::Page { requests } => Done::Page {
            replies: PageRequest::run_all(requests, client),
        },
        Job::Step {
            mut possible,
            read,
            own,
            bounds,
            holds,
        } => {
            let mut lost = LostTries::default();
            let (stepped, due) = client.again(holds, |client| {
                checkpoint::suffix_step(
                    client,
                    &mut possible,
                    (read, own),
                    storage,
                    bounds,
                    &mut lost,
                )
            });
            Done::Step {
                possible,
                stepped,
                due,
                lost,
            }
        }
        Job::PageStep {
            requests,
            mut possible,
            read,
            own,
            bounds,
            holds,
        } => {
            let mut lost = LostTries::default();
            #[cfg(test)]
            paged(
                requests.iter().map(PageRequest::page),
                Point::PageSubmitted,
                client,
            );
            let (replies, (stepped, due)) = PageRequest::run_beside(requests, client, |client| {
                client.again(holds, |client| {
                    checkpoint::suffix_step(
                        client,
                        &mut possible,
                        (read, own),
                        storage,
                        bounds,
                        &mut lost,
                    )
                })
            });
            #[cfg(test)]
            paged(
                replies.iter().map(PageReply::page),
                Point::PageReturned,
                client,
            );
            Done::PageStep {
                replies,
                possible,
                stepped,
                due,
                lost,
            }
        }
        Job::Publish(publish) => {
            let Publish {
                mut possible,
                read,
                own,
                cut,
                epoch,
                mut staged,
                loss,
                holds,
            } = *publish;
            // The tenure knows the checkpoints its set holds: a read naming a slot outside it is refused `Known`.
            let known = (read.value().checkpoint).filter(|named| possible.contains(named.slot));
            #[cfg(test)]
            reached(|| Some(Point::PublishSubmitted));
            let published = match loss.as_ref().is_some_and(crate::storage::LossWord::is_lost) {
                true => Err(WriteRefused::Lost),
                false => client.again(holds, |client| {
                    checkpoint::publish(
                        client,
                        &mut possible,
                        &read,
                        (own, known),
                        (&cut, epoch),
                        &mut staged,
                    )
                }),
            };
            #[cfg(test)]
            reached(|| {
                let committed = published.as_ref().ok()?;
                committed.value().checkpoint.map(Point::PublishCommitted)
            });
            Done::Publish {
                possible,
                staged,
                published,
            }
        }
        Job::Certify {
            mut possible,
            read,
            own,
            session,
            end,
            holds,
        } => {
            let ancestry = read.value().ancestry;
            let own_suffix = (ancestry.as_slice().iter()).any(|suffix| suffix.session == session);
            // A tenure whose log never opened records no suffix of its own: its own exact-version write over the
            // record settles the set and proves the record still holds the tenure.
            let certified = client.again(holds, |client| match own_suffix {
                true => checkpoint::certify(client, &mut possible, (&read, own), end),
                false => checkpoint::confirm(client, &mut possible, &read, own),
            });
            Done::Certify {
                possible,
                certified,
            }
        }
        Job::Transfer {
            gate,
            read,
            outgoing,
            target,
            own,
        } => {
            #[cfg(test)]
            let skips = crate::host::duties::transfer_tests::planted_enrollment_unread();
            #[cfg(not(test))]
            let skips = false;
            let enrolled = match skips {
                true => Ok(()),
                false => admits_transfer(client, read.value(), target, own.as_ref()),
            };
            #[cfg(test)]
            let enrolled = enrolled.inspect(|()| reached(|| Some(Point::TransferSubmitted)));
            let transferred =
                enrolled.and_then(|()| client.transfer(&gate, &read, &outgoing, target));
            #[cfg(test)]
            reached(|| Some(Point::Transferred));
            Done::Transfer { gate, transferred }
        }
        Job::Drop {
            read,
            pairs,
            session,
        } => Done::Drop {
            dropped: (read.value().dropped(&pairs, session))
                .map(|next| client.replace(&read, next)),
        },
        #[cfg(test)]
        Job::Hold { started, release } => {
            let _ = started.send(());
            let _ = release.recv();
            Done::Held
        }
        #[cfg(test)]
        Job::Mark => Done::Marked,
    };
    contain(run).unwrap_or(Done::Panicked)
}

/// A point of a capture pass, or of a Publish, a transfer or a page request on the lane, that a test build's hook is
/// told of.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    /// No pass runs.
    Idle,
    /// The walk ended, and the encode is not dispatched.
    WalkDone,
    /// The stage's units below this index stand written and read back, and the write of the unit at it, which is
    /// above 0, is not submitted.
    UnitWritten(u32),
    /// Every unit read back equal, and the Publish is not submitted.
    UnitsVerified,
    /// The lane runs the Publish, ahead of its store write.
    PublishSubmitted,
    /// The Publish's store write returned the committed record, which names this checkpoint.
    PublishCommitted(crate::failover::records::NamedCheckpoint),
    /// The lane read the target's enrollment for a transfer, whose store write is not made.
    TransferSubmitted,
    /// The lane's transfer ended, by its store write or by a refusal ahead of it.
    Transferred,
    /// The lane runs a job that carries a request of this coverage page, ahead of each store request of the job.
    PageSubmitted(u16),
    /// The job's requests returned, that of this page with an answer of any kind, and its completion is not sent.
    PageReturned(u16),
}

/// The hook of the pass takes the pass's point, `None` between two of them, and the checkpoint of this tenure that
/// the duties' read names. The pass makes no transition in a turn for which the hook returns `true`. Each hook is a
/// plain reference, so a thread with none tests one word.
#[cfg(test)]
pub(crate) type PassHook =
    &'static dyn Fn(Option<Point>, Option<crate::failover::records::NamedCheckpoint>) -> bool;

/// The hook of the lane runs on the lane thread and holds that thread until it returns. Its unwind ends the job as
/// [`Done::Panicked`] (CONTAINED).
#[cfg(test)]
pub(crate) type LaneHook = &'static (dyn Fn(Point) + Sync);

/// What the lane thread's hook asks for at a page's point: the read of the key through the lane's client, and the call
/// that takes it. The thread runs the call as it runs the hook.
#[cfg(test)]
pub(crate) type PageAsk = (
    Key,
    Box<dyn FnOnce(Result<Read<crate::failover::records::CoveragePage>, StoreError>)>,
);

#[cfg(test)]
thread_local! {
    /// What the lane thread's hook left at the page's point it was last told of, which `paged` takes.
    pub(crate) static PAGE_ASK: std::cell::Cell<Option<PageAsk>> =
        const { std::cell::Cell::new(None) };
    /// The owner thread's hook of its capture pass, which `Duties::capture` reads once a turn.
    pub(crate) static PASS_HOOK: std::cell::Cell<Option<PassHook>> =
        const { std::cell::Cell::new(None) };
    /// The lane thread's hook. [`Lane::start`] takes it from the starting thread and hands it to the lane thread.
    pub(crate) static LANE_HOOK: std::cell::Cell<Option<LaneHook>> =
        const { std::cell::Cell::new(None) };
}

/// Tells the lane thread's hook the point that `point` gives. A thread with no hook reads [`LANE_HOOK`] alone.
#[cfg(test)]
fn reached(point: impl FnOnce() -> Option<Point>) {
    if let Some(hook) = LANE_HOOK.get()
        && let Some(point) = point()
    {
        hook(point);
    }
}

/// Tells the lane thread's hook the `point` of each of `pages` and answers what it asks there. A thread with no hook
/// reads [`LANE_HOOK`] alone.
#[cfg(test)]
fn paged<S: Store, L: WatermarkLog>(
    pages: impl Iterator<Item = u16>,
    point: fn(u16) -> Point,
    client: &mut Client<S, L>,
) {
    let Some(hook) = LANE_HOOK.get() else {
        return;
    };
    for page in pages {
        hook(point(page));
        if let Some((key, ask)) = PAGE_ASK.take() {
            ask(client.read(key));
        }
    }
}

pub(crate) fn transferable(record: &ShardRecord, held: &VolumeRecord, target: Host) -> bool {
    let active = volume_state(record, held) == Ok(VolumeState::Active);
    let unmodified = held.modification.is_none();
    let mut owned = (held.pairs.iter()).filter(|recorded| recorded.host == record.owner);
    active
        && unmodified
        && held.enrolled(target).is_some()
        && owned.any(|recorded| held.preemptable(recorded))
}

pub(crate) fn admits_transfer<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    record: &ShardRecord,
    target: Host,
    own: Option<&StatedLimits>,
) -> Result<(), StoreError> {
    let refused = StoreError::Stale(Stale::Target);
    let volume = client.read::<VolumeRecord>(Key::Volume(record.active))?;
    if !transferable(record, volume.value(), target) {
        return Err(refused);
    }
    let stated = own.zip(volume.value().stated(target));
    if stated.is_some_and(|(own, stated)| !stated.holds(own)) {
        return Err(refused);
    }
    if record.spare.is_none() {
        return Ok(());
    }
    match client.read::<Receipt>(Key::Replacement(record.shard)) {
        Err(StoreError::Absent) => Ok(()),
        Ok(receipt) if !flip_pends(record, receipt.value()) => Ok(()),
        Ok(_) => Err(refused),
        Err(error) => Err(error),
    }
}

/// [`Job::Publish`] carries the inputs for [`checkpoint::publish`] to the lane thread.
#[derive(Debug)]
pub struct Publish {
    pub possible: PossiblyNamed,
    pub read: Read<ShardRecord>,
    pub own: Target,
    pub cut: CutIntact,
    pub epoch: CaptureEpoch,
    pub staged: StagedCheckpoint,
    pub holds: (u64, u64),
    /// `loss` carries `owner.loss_word()` to the lane thread. If `LossWord::is_lost` returns `true`, the lane sets `published` to `Err(WriteRefused::Lost)` and returns `possible` and `staged` unchanged.
    pub loss: Option<crate::storage::LossWord>,
}

pub struct Plane(pub Box<dyn ControlPlane + Send>);

impl std::fmt::Debug for Plane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Plane")
    }
}

impl ControlPlane for Plane {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0.attachments(volume)
    }
}

/// After a job, the lane thread snapshots the store client's monitors. `outcomes` covers the period since
/// `Client::open`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Monitors {
    pub outcomes: Tally,
    pub alarm: Alarm,
    pub silent: u64,
    pub calls: Option<CallTimes>,
}

impl Monitors {
    fn of<S: Store, L: WatermarkLog>(client: &Client<S, L>) -> Self {
        Self {
            outcomes: client.outcomes(),
            alarm: client.alarm(),
            silent: client.silent(),
            calls: client.call_times(),
        }
    }
}

#[derive(Debug)]
pub struct Listing {
    pub plane: Plane,
    pub volume: VolumeId,
    pub sent_at: u64,
}

impl Listing {
    fn ran(self) -> Done {
        let Self {
            mut plane,
            volume,
            sent_at,
        } = self;
        let run = || {
            let listed = plane.0.attachments(&volume);
            Done::Listing {
                plane,
                listed,
                sent_at,
            }
        };
        contain(run).unwrap_or(Done::Panicked)
    }
}

type Kind = Discriminant<Job>;

/// A completion as the lane hands it back: its job's kind, the completion and the monitors after the job.
type Handed = (Kind, Done, Monitors);

struct Queue {
    jobs: VecDeque<Job>,
    ended: bool,
}

impl Queue {
    /// The queued [`Job::View`], else the oldest job.
    fn take(&mut self) -> Option<Job> {
        let view = (self.jobs.iter()).position(|job| matches!(job, Job::View { .. }));
        self.jobs.remove(view.unwrap_or(0))
    }
}

/// The bit of [`Waiting::landed`] that the lane thread sets when its body ends.
const GONE: u64 = 1 << 63;

struct Waiting {
    queue: Mutex<Queue>,
    ready: Condvar,
    /// The count of completions the lane thread sent, which it raises after each send, with [`GONE`] set once its
    /// body ended. A poll that reads the count it already adopted returns without reading the channel.
    landed: AtomicU64,
    /// The count of times the lane thread began a wait on an empty open queue, raised under the queue lock before
    /// the wait releases it: a test that holds the lock and reads a count finds the thread inside that wait.
    #[cfg(test)]
    waits: AtomicU64,
}

impl Waiting {
    fn new() -> Self {
        let queue = Queue {
            jobs: VecDeque::with_capacity(DEPTH),
            ended: false,
        };
        Self {
            queue: Mutex::new(queue),
            ready: Condvar::new(),
            landed: AtomicU64::new(0),
            #[cfg(test)]
            waits: AtomicU64::new(0),
        }
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The next job the queue picks, waiting while it is empty and open; `None` once the lane ended.
    fn next(&self) -> Option<Job> {
        let mut queue = self.queue();
        while queue.jobs.is_empty() && !queue.ended {
            #[cfg(test)]
            self.waits.fetch_add(1, Ordering::Relaxed);
            queue = (self.ready.wait(queue)).unwrap_or_else(PoisonError::into_inner);
        }
        queue.take()
    }

    /// Closes the queue and returns the jobs the thread has not taken, for the caller to drop outside the lock.
    fn close(&self) -> VecDeque<Job> {
        let unrun = {
            let mut queue = self.queue();
            queue.ended = true;
            std::mem::take(&mut queue.jobs)
        };
        self.ready.notify_all();
        unrun
    }

    fn end(&self) {
        drop(self.close());
    }
}

/// Runs when the lane thread's body returns or unwinds. It closes the queue before it publishes [`GONE`], so any
/// submit after a poll observed `GONE` finds the queue closed and returns its job unrun. It publishes `GONE` before
/// it drops the unrun jobs, so a job destructor that unwinds leaves `GONE` set.
struct Closed<'a>(&'a Waiting);

impl Drop for Closed<'_> {
    fn drop(&mut self) {
        let unrun = self.0.close();
        self.0.landed.fetch_or(GONE, Ordering::Release);
        drop(unrun);
    }
}

struct Raised<'a>(&'a AtomicBool);

impl Drop for Raised<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct Lister<'scope> {
    asks: Option<SyncSender<Listing>>,
    told: mpsc::Receiver<Done>,
    landed: Arc<AtomicBool>,
    handle: Option<ScopedJoinHandle<'scope, Option<()>>>,
}

impl<'scope> Lister<'scope> {
    fn start<'env>(scope: &'scope Scope<'scope, 'env>, cpus: CpuSet) -> std::io::Result<Self> {
        let landed = Arc::new(AtomicBool::new(false));
        let (asks, asked) = mpsc::sync_channel::<Listing>(1);
        let (tells, told) = mpsc::sync_channel(1);
        let raised = Arc::clone(&landed);
        let handle = placed(scope, "lane-listing", cpus, move || {
            let _ended = Raised(&raised);
            let tells = tells;
            while let Ok(listing) = asked.recv() {
                if tells.send(listing.ran()).is_err() {
                    break;
                }
                raised.store(true, Ordering::Release);
            }
            Some(())
        })?;
        Ok(Self {
            asks: Some(asks),
            told,
            landed,
            handle: Some(handle),
        })
    }

    fn ask(&self, listing: Listing) -> Result<(), Box<Listing>> {
        let Some(asks) = &self.asks else {
            return Err(Box::new(listing));
        };
        asks.try_send(listing).map_err(|refused| match refused {
            TrySendError::Full(listing) | TrySendError::Disconnected(listing) => Box::new(listing),
        })
    }

    #[inline(always)]
    fn poll(&self) -> Option<Done> {
        if !self.landed.load(Ordering::Acquire) {
            return None;
        }
        self.landed.store(false, Ordering::Relaxed);
        Some(self.told.try_recv().unwrap_or(Done::Panicked))
    }
}

impl Drop for Lister<'_> {
    fn drop(&mut self) {
        self.asks = None;
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn placed<'scope, T: Send + 'scope>(
    scope: &'scope Scope<'scope, '_>,
    name: &str,
    cpus: CpuSet,
    body: impl FnOnce() -> Option<T> + Send + 'scope,
) -> std::io::Result<ScopedJoinHandle<'scope, Option<T>>> {
    let (placed, placement) = mpsc::sync_channel(1);
    let owner = super::panic_note::owner();
    let builder = std::thread::Builder::new().name(name.to_owned());
    #[expect(
        clippy::disallowed_methods,
        reason = "the simulation worker sets INLINE_RECOVERY to run the lane's work on its own thread"
    )]
    let handle = builder.spawn_scoped(scope, move || {
        super::panic_note::adopt(owner);
        let applied = cpus.apply_current();
        let stands = applied.is_ok();
        let _ = placed.send(applied);
        #[cfg(test)]
        if !stands {
            tests::refused_placement_sent();
        }
        stands.then(body).flatten()
    })?;
    let applied = (placement.recv())
        .unwrap_or_else(|_| Err(std::io::Error::other("the lane ended before its placement")));
    if let Err(error) = applied {
        let _ = handle.join();
        return Err(error);
    }
    Ok(handle)
}

enum Mode<'scope, S, L, P: Platform> {
    Thread {
        waiting: Arc<Waiting>,
        done: mpsc::Receiver<Handed>,
        /// The count of completions the owner took from `done`.
        adopted: u64,
        handle: Option<ScopedJoinHandle<'scope, Option<Client<S, L>>>>,
        lister: Lister<'scope>,
        storage: &'scope Storage<P>,
    },
    #[cfg(test)]
    Inline(Box<Inline<'scope, S, L, P>>),
}

/// After [`Inline::defer`], `submit` queues each job.
#[cfg(test)]
pub(crate) struct Inline<'scope, S, L, P: Platform> {
    client: Option<Client<S, L>>,
    storage: &'scope Storage<P>,
    held: VecDeque<Handed>,
    released: VecDeque<Handed>,
    holding: bool,
    /// [`Inline::defer`] initializes the queue; [`Inline::release_deferred`] runs one queued job per call in FIFO order.
    deferred: Option<VecDeque<Job>>,
    sampled: VecDeque<Option<(u64, u64)>>,
    opens: Vec<Result<bool, WriteRefused>>,
    listing: Option<Beside>,
}

#[cfg(test)]
enum Beside {
    Queued(Listing),
    Held(Done),
    Landed(Done),
}

/// One owner process's store lane. [`Lane::end`] returns the client to the caller.
pub struct Lane<'scope, S, L, P: Platform> {
    mode: Mode<'scope, S, L, P>,
    /// The kind of each job submitted and not yet adopted.
    outstanding: Vec<Kind>,
    listing: bool,
    /// The client's monitors at the lane's start.
    started: Monitors,
    /// The monitors the last adopted completion carried.
    monitors: Option<Monitors>,
}

impl<'scope, S, L, P> Lane<'scope, S, L, P>
where
    S: Store + Send + 'scope,
    L: WatermarkLog + Send + 'scope,
    P: Platform,
{
    /// Starts the lane thread in `scope` over the client `client` holds and `storage`, placed on `cpus`, the
    /// recovery helpers' CPU set. The client leaves `client` for the thread once the thread stands on `cpus`.
    /// Under `INLINE_RECOVERY`, a test build returns an inline lane that runs each job on the submitting thread.
    ///
    /// # Errors
    ///
    /// If the thread's start or its placement on `cpus` fails, `start` returns the error and the client stays in
    /// `client`: the thread that failed never held it.
    ///
    /// # Panics
    ///
    /// When `client` holds no client.
    pub fn start<'env>(
        _gate: &HostGate,
        scope: &'scope Scope<'scope, 'env>,
        client: &mut Option<Client<S, L>>,
        storage: &'scope Storage<P>,
        cpus: CpuSet,
    ) -> std::io::Result<Self> {
        // The client is read in its place here and leaves it at one of the two takes below.
        const OFFERED: &str = "a client to start the lane over";
        let started = Monitors::of(client.as_ref().expect(OFFERED));
        // An inline lane takes no hook: a hold on the submitting thread would stop the owner's turn.
        #[cfg(test)]
        let hook = LANE_HOOK.take();
        #[cfg(test)]
        if crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get) {
            return Ok(Self::inline(client.take().expect(OFFERED), storage));
        }
        let waiting = Arc::new(Waiting::new());
        // At most `DEPTH` completions wait for adoption (BOUNDED), so a send never waits.
        let (sender, done) = mpsc::sync_channel(DEPTH);
        // The client crosses to the thread on this channel, behind a placement that held.
        let (handing, handed) = mpsc::sync_channel(1);
        let queue = Arc::clone(&waiting);
        let handle = placed(scope, "store-lane", cpus, move || {
            let _closed = Closed(&queue);
            #[cfg(test)]
            LANE_HOOK.set(hook);
            // The sender drops before `_closed` marks the thread gone, so a poll that reads the mark finds the
            // channel disconnected once it is empty.
            let sender = sender;
            let mut client: Client<S, L> = handed.recv().ok()?;
            while let Some(job) = queue.next() {
                let kind = std::mem::discriminant(&job);
                let done = ran(job, &mut client, storage);
                if sender.send((kind, done, Monitors::of(&client))).is_err() {
                    break;
                }
                queue.landed.fetch_add(1, Ordering::Release);
            }
            Some(client)
        })?;
        let lister = match Lister::start(scope, cpus) {
            Ok(lister) => lister,
            Err(error) => {
                drop(handing);
                let _ = handle.join();
                return Err(error);
            }
        };
        // The channel holds one client, so the send waits for nothing. It fails only where the thread ended, and
        // returns the client, which goes back to its place.
        if let Err(mpsc::SendError(unsent)) = handing.send(client.take().expect(OFFERED)) {
            *client = Some(unsent);
            let _ = handle.join();
            return Err(std::io::Error::other("the lane ended before its client"));
        }
        Ok(Self {
            mode: Mode::Thread {
                waiting,
                done,
                adopted: 0,
                handle: Some(handle),
                lister,
                storage,
            },
            outstanding: Vec::with_capacity(DEPTH),
            listing: false,
            started,
            monitors: None,
        })
    }
}

impl<'scope, S: Store, L: WatermarkLog, P: Platform> Lane<'scope, S, L, P> {
    #[cfg(test)]
    pub(crate) fn inline(client: Client<S, L>, storage: &'scope Storage<P>) -> Self {
        Self {
            started: Monitors::of(&client),
            monitors: None,
            mode: Mode::Inline(Box::new(Inline {
                client: Some(client),
                storage,
                held: VecDeque::new(),
                released: VecDeque::new(),
                holding: false,
                deferred: None,
                sampled: VecDeque::new(),
                opens: Vec::new(),
                listing: None,
            })),
            outstanding: Vec::with_capacity(DEPTH),
            listing: false,
        }
    }

    /// Queues `job`.
    ///
    /// # Errors
    ///
    /// `job`, unrun, when [`DEPTH`] jobs are outstanding, a job of its kind is, or the lane thread ended.
    pub fn submit(&mut self, job: Job) -> Result<(), Box<Job>> {
        #[cfg(test)]
        if matches!(job, Job::Transfer { .. }) && super::duties::transfer_tests::refuses_transfer()
        {
            return Err(Box::new(job));
        }
        let kind = std::mem::discriminant(&job);
        if self.outstanding.len() == DEPTH || self.outstanding.contains(&kind) {
            return Err(Box::new(job));
        }
        match &mut self.mode {
            Mode::Thread { waiting, .. } => {
                let mut queue = waiting.queue();
                if queue.ended {
                    return Err(Box::new(job));
                }
                queue.jobs.push_back(job);
                drop(queue);
                waiting.ready.notify_one();
            }
            #[cfg(test)]
            Mode::Inline(inline) => match inline.deferred.is_some() {
                true => inline.queue(job),
                false => inline.run(kind, job),
            },
        }
        self.outstanding.push(kind);
        Ok(())
    }

    pub fn list(&mut self, listing: Listing) -> Result<(), Box<Listing>> {
        if self.listing {
            return Err(Box::new(listing));
        }
        match &mut self.mode {
            Mode::Thread { lister, .. } => lister.ask(listing)?,
            #[cfg(test)]
            Mode::Inline(inline) => inline.list(listing),
        }
        self.listing = true;
        Ok(())
    }

    /// Adopts the oldest completion that landed, if one did, and frees its kind's place under BOUNDED. A lane with no
    /// job outstanding returns `None` without reading its channel, as does a threaded lane whose thread runs on and
    /// sent no completion since the last one adopted. Once the lane thread ended, `poll` delivers the completions it
    /// sent, then one [`Done::Panicked`] for each outstanding job with none.
    #[inline(always)]
    pub fn poll(&mut self) -> Option<Done> {
        let oldest = *self.outstanding.first()?;
        if let Mode::Thread {
            waiting, adopted, ..
        } = &self.mode
            && waiting.landed.load(Ordering::Acquire) == *adopted
        {
            return None;
        }
        self.landed(oldest)
    }

    #[inline]
    pub fn listed(&mut self) -> Option<Done> {
        if !self.listing {
            return None;
        }
        let listed = match &mut self.mode {
            Mode::Thread { lister, .. } => lister.poll(),
            #[cfg(test)]
            Mode::Inline(inline) => inline.listed(),
        }?;
        self.listing = false;
        Some(listed)
    }

    /// The part of [`Lane::poll`] that reads the completions, with `oldest` the oldest outstanding kind.
    #[inline(never)]
    fn landed(&mut self, oldest: Kind) -> Option<Done> {
        let (kind, done, monitors) = match &mut self.mode {
            Mode::Thread { done, adopted, .. } => match done.try_recv() {
                Ok((kind, done, monitors)) => {
                    *adopted += 1;
                    (kind, done, Some(monitors))
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => (oldest, Done::Panicked, None),
            },
            #[cfg(test)]
            Mode::Inline(inline) => {
                let (kind, done, monitors) = inline.released.pop_front()?;
                (kind, done, Some(monitors))
            }
        };
        self.outstanding.retain(|outstanding| *outstanding != kind);
        self.monitors = monitors.or(self.monitors);
        Some(done)
    }

    pub fn outstanding(&self) -> usize {
        self.outstanding.len()
    }

    pub fn is_idle(&self) -> bool {
        self.outstanding.is_empty() && !self.listing
    }

    /// The client's monitors as the lane thread copied them after the job of the last completion [`Lane::poll`]
    /// returned that carried them, `None` before the first.
    pub fn monitors(&self) -> Option<Monitors> {
        self.monitors
    }

    pub fn standing(&self) -> Monitors {
        self.monitors.unwrap_or(self.started)
    }

    /// The storage the lane's jobs run over.
    pub(crate) fn storage(&self) -> &'scope Storage<P> {
        match &self.mode {
            Mode::Thread { storage, .. } => storage,
            #[cfg(test)]
            Mode::Inline(inline) => inline.storage,
        }
    }

    /// Closes the queue, drops the jobs the thread has not taken, joins the thread once the job it runs ends, and
    /// returns the client. Every job still outstanding loses its completion and its set, and a shard-record write the
    /// thread took may have committed, so a caller that closes with a job outstanding ends the tenure.
    ///
    /// # Panics
    ///
    /// When the lane thread panicked outside the containment of `ran`.
    pub fn end(mut self) -> Client<S, L> {
        match &mut self.mode {
            Mode::Thread {
                waiting,
                handle,
                lister,
                ..
            } => {
                waiting.end();
                lister.asks = None;
                let handle = handle.take().expect("a live lane holds its thread");
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                    .expect("the thread of a started lane was handed the client")
            }
            #[cfg(test)]
            Mode::Inline(inline) => inline.client.take().expect("a live lane holds its client"),
        }
    }

    #[cfg(test)]
    pub(crate) fn inline_mut(&mut self) -> &mut Inline<'scope, S, L, P> {
        match &mut self.mode {
            Mode::Inline(inline) => inline,
            Mode::Thread { .. } => panic!("a threaded lane"),
        }
    }

    /// The next completion through [`Lane::poll`]. A threaded lane with a job outstanding retries until 60 s have
    /// passed; an idle lane and an inline lane return the first poll's result.
    #[cfg(test)]
    pub(crate) fn wait(&mut self) -> Option<Done> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let done = self.poll();
            let inline = matches!(self.mode, Mode::Inline(_));
            if done.is_some() || inline || self.outstanding.is_empty() {
                return done;
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

#[cfg(test)]
impl<S: Store, L: WatermarkLog, P: Platform> Inline<'_, S, L, P> {
    /// `job` runs on the calling thread even when `holding` delays its completion delivery.
    fn run(&mut self, kind: Kind, job: Job) {
        let client = self.client.as_mut().expect("a live lane holds its client");
        // The submitting thread runs the job, and a hold there would stop the owner's turn.
        let hook = LANE_HOOK.take();
        let done = ran(job, client, self.storage);
        LANE_HOOK.set(hook);
        if let Done::Open { opened, .. } = &done {
            let opened = opened.as_ref().map(|(_, opened)| *opened);
            self.opens.push(opened.map_err(|refused| *refused));
        }
        let done = (kind, done, Monitors::of(client));
        if self.holding {
            self.held.push_back(done);
        } else {
            self.released.push_back(done);
        }
    }

    pub(crate) fn defer(&mut self) {
        self.deferred.get_or_insert_with(VecDeque::new);
    }

    /// A deferred `Job::Step` uses the `(head, durable)` pair captured at submission when `with_suffix` succeeds.
    fn queue(&mut self, job: Job) {
        let sample = match &job {
            Job::Step { .. } | Job::PageStep { .. } => {
                let sampled = self.storage.with_suffix(|log| (log.head(), log.durable()));
                sampled.ok()
            }
            _ => None,
        };
        self.sampled.push_back(sample);
        self.deferred
            .get_or_insert_with(VecDeque::new)
            .push_back(job);
    }

    pub(crate) fn deferred_len(&self) -> usize {
        self.deferred.as_ref().map_or(0, VecDeque::len)
    }

    pub(crate) fn release_deferred(&mut self) -> bool {
        let Some(job) = self.deferred.as_mut().and_then(VecDeque::pop_front) else {
            return match self.listing.take() {
                Some(Beside::Queued(listing)) => {
                    self.heard(listing.ran());
                    true
                }
                other => {
                    self.listing = other;
                    false
                }
            };
        };
        let sample = self.sampled.pop_front().flatten();
        checkpoint::SUBMITTED.with(|submitted| submitted.set(sample));
        self.run(std::mem::discriminant(&job), job);
        checkpoint::SUBMITTED.with(|submitted| submitted.set(None));
        true
    }

    pub(crate) fn deferred(&mut self) -> impl Iterator<Item = &mut Publish> {
        (self.deferred.iter_mut().flatten()).filter_map(|job| match job {
            Job::Publish(publish) => Some(&mut **publish),
            _ => None,
        })
    }
}

#[cfg(test)]
impl<S, L, P: Platform> Inline<'_, S, L, P> {
    fn list(&mut self, listing: Listing) {
        match self.deferred.is_some() {
            true => self.listing = Some(Beside::Queued(listing)),
            false => self.heard(listing.ran()),
        }
    }

    fn heard(&mut self, done: Done) {
        self.listing = Some(match self.holding {
            true => Beside::Held(done),
            false => Beside::Landed(done),
        });
    }

    fn listed(&mut self) -> Option<Done> {
        match self.listing.take() {
            Some(Beside::Landed(done)) => Some(done),
            other => {
                self.listing = other;
                None
            }
        }
    }

    pub(crate) fn lists(&self) -> bool {
        matches!(self.listing, Some(Beside::Queued(_) | Beside::Held(_)))
    }

    pub(crate) fn release_listing(&mut self) -> bool {
        let (done, released) = match self.listing.take() {
            Some(Beside::Queued(listing)) => (listing.ran(), true),
            Some(Beside::Held(done)) => (done, true),
            Some(Beside::Landed(done)) => (done, false),
            None => return false,
        };
        self.listing = Some(Beside::Landed(done));
        released
    }

    /// Holds every later completion until [`Inline::release`] lands it.
    pub(crate) fn hold(&mut self) {
        self.holding = true;
    }

    /// Lands the oldest held completion and reports whether one was held.
    pub(crate) fn release(&mut self) -> bool {
        let Some(done) = self.held.pop_front() else {
            return matches!(self.listing, Some(Beside::Held(_))) && self.release_listing();
        };
        self.released.push_back(done);
        true
    }

    pub(crate) fn held(&self) -> usize {
        self.held.len()
    }

    pub(crate) fn opens(&self) -> &[Result<bool, WriteRefused>] {
        &self.opens
    }

    /// Lands every held completion and lands later ones at once.
    pub(crate) fn release_all(&mut self) {
        self.holding = false;
        while self.release() {}
    }
}

impl<S, L, P: Platform> Drop for Lane<'_, S, L, P> {
    /// Closes the queue, drops the jobs the thread has not taken, and joins the thread, which returns the client to be
    /// dropped here. Every job still outstanding loses its completion and its set, as at [`Lane::end`].
    fn drop(&mut self) {
        match &mut self.mode {
            Mode::Thread {
                waiting,
                handle,
                lister,
                ..
            } => {
                waiting.end();
                lister.asks = None;
                if let Some(handle) = handle.take() {
                    let _ = handle.join();
                }
            }
            #[cfg(test)]
            Mode::Inline(_) => {}
        }
    }
}

#[cfg(test)]
#[path = "lane_tests.rs"]
pub(super) mod tests;
