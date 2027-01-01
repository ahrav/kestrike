//! Whether a writer of the product can put into the store a shard record that contradicts what a live tenure
//! wrote. The cases here are a run of that question: they start one tenure of this host through the host's own
//! sequences, on the store double and the simulated device, and call the product's writers of the shard record
//! beside it, in the orders a store admits.
//!
//! The tenure is a [`Stage`]'s: a restart's or a first acquisition's owner at `Live`, whose duties run their
//! View, Confirm, Open, suffix steps and capture passes through an inline lane, so its Publishes, its opening and
//! its chain writes are the product's own ([`Duties::turn`](super::Duties::turn), `host::lane`,
//! `storage::checkpoint`). Its store client writes through [`Watched`], which notes each shard write the client
//! sends with the store's reply and gives a write the fault arm its schedule names. Every other writer gets a
//! client of its own over the same store, as another process holds one, and is called ahead of a job of the
//! tenure, so that the job's request arrives behind the writer's commit, or behind it, so that the writer's
//! commit stands between the tenure's write and its next read ([`Writer`], [`Order`]). A lost answer is an arm
//! of the store double on one write of the tenure ([`ARMS`]); the duties' next View, Confirm and pass are its
//! resend.
//!
//! Behind every call the run reads the record from the store and hands the read to the case's comparison with
//! what the run knows of the tenure from outside the record: the record its stage started from, the ends its
//! load raised, each Publish its lane ran with the checkpoint and the cut it carried, and whether a byte of that
//! Publish left for the store ([`Known`], [`Seen`]). A writer that ends the tenure (a bump, a takeover, a
//! transfer, a flip) leaves a record of another `(g, owner, E)`; from there the run holds the three fields to
//! what that write left, so the tenure's later requests are a deposed writer's.
//!
//! What the cases do not show. The store is the double of `storage::store::sim` and the device is simulated: a
//! deployed store's replies, a store that breaks the contract of `storage::store::contract`, and a drive are not
//! run. A writer that is no part of this crate (an operator's tool, another program with the table's
//! credentials) is not run either; the exact-version condition is what the store holds against it. A writer is
//! called through the store client's operation that its caller reaches, over a read of its own, and not through
//! the reconciler's, the takeover's or the restart's whole sequence, whose own checks ahead of the write stay
//! read from the source; so a call can stand where that caller would not make it, as the fallback's clear does
//! beside a tenure at `Live`. The schedules are the ones [`explore`] lists, one writer and one arm a run, and
//! no search over all of them.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::Open;
use super::capture_tests::{capturing_on, fresh_store};
use super::tests::{Filling, fill_step, log_open, rewrite};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{
    Ancestry, EXECUTION, Execution, NamedCheckpoint, Namespace, Record, ShardRecord, TenureBinding,
    VolumeId,
};
use crate::failover::retire::{Stale, Target};
use crate::failover::takeover::tests::{c_host, d_host, instance_of};
use crate::host::Exit;
use crate::host::fallback::Fallback;
use crate::host::incarnation::Fell;
use crate::host::link::Link;
use crate::host::recover_tests::{Identity, own_holds};
use crate::host::serve::loop_tests::{
    Stage, staged_fresh, staged_over, staged_over_on, staged_unsettled_as,
};
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::checkpoint::{self, PossiblyNamed};
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::Control;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{
    Client, Enrolled, Item, Key, Outcome, Outgoing, Read, Refusal, Store, StoreError, Unavailable,
    Version, Write,
};
use crate::storage::store_tests::{shard, stored};
use crate::storage::warm_sim::{object_key, row_unit, storage};
use crate::storage::{FormatId, IO_UNIT, Session, WorkBudget};

/// The three fields of a shard record that a tenure's Publishes and its chain writes decide: the named
/// checkpoint, its cut and the ancestry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Fields {
    pub(super) name: Option<NamedCheckpoint>,
    pub(super) cut: u64,
    pub(super) chain: Ancestry,
}

impl Fields {
    pub(super) fn of(record: &ShardRecord) -> Self {
        Self {
            name: record.checkpoint,
            cut: record.cut,
            chain: record.ancestry,
        }
    }

    /// What a flip, a supersession and the fallback's clear leave: no checkpoint, no cut and no suffix.
    fn cleared() -> Self {
        Self {
            name: None,
            cut: 0,
            chain: Ancestry::default(),
        }
    }
}

/// One Publish job of the tenure's lane: the checkpoint its stage names, the cut its proof carries, and whether
/// a byte of it left for the store. A Publish that the client or the store class refused ahead of the request
/// left none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Published {
    pub(super) named: NamedCheckpoint,
    pub(super) cut: u64,
    pub(super) left: bool,
}

/// What a run knows of the tenure from outside the record it judges.
#[derive(Debug)]
pub(super) struct Known {
    /// The tenure's `(g, owner, E)`, from its session.
    pub(super) own: Target,
    /// The tenure's session `g·2^32 + 2E`.
    pub(super) session: u64,
    /// Whether the tenure's attach committed a warm load.
    pub(super) warm: bool,
    /// Each `(session, certified end)` that load raised; none behind a cold attach.
    pub(super) loaded: Vec<(u64, u64)>,
    /// The record the store held when the stage's owner stood `Live`, ahead of every job of its duties.
    pub(super) start: ShardRecord,
    /// Each Publish job the tenure's lane ran, in order.
    pub(super) published: Vec<Published>,
    /// The name each earlier read of the record showed, with its version, in version order.
    pub(super) names: Vec<(Version, Option<NamedCheckpoint>)>,
    /// The three fields of each shard write that the tenure's client sent and that the store did not answer as
    /// uncommitted.
    pub(super) sent: Vec<Fields>,
    /// Whether the fallback's clear committed under the tenure's name in this run.
    pub(super) dropped: bool,
}

/// One read of the record behind one call, under the tenure's own `(g, owner, E)`.
#[derive(Debug)]
pub(super) struct Seen<'k> {
    pub(super) call: &'k str,
    pub(super) version: Version,
    pub(super) record: ShardRecord,
    pub(super) known: &'k Known,
}

impl Seen<'_> {
    pub(super) fn fields(&self) -> Fields {
        Fields::of(&self.record)
    }
}

/// One shard write of the tenure's client as the store took it: the version it was conditioned on, the record
/// it carried and the store's reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SentWrite {
    pub(super) expect: Version,
    pub(super) record: ShardRecord,
    pub(super) outcome: Outcome,
}

#[derive(Default)]
struct Wire {
    sent: RefCell<Vec<SentWrite>>,
    arms: Cell<[Option<(usize, Arm)>; 2]>,
}

/// The tenure's store: the cases' store, with each exact-version shard write noted beside its reply. The write
/// whose index among them a schedule names takes that schedule's arm, scheduled as the write arrives so that no
/// other request takes it.
struct Watched {
    inner: Shared,
    wire: Rc<Wire>,
}

impl Store for Watched {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Key::Shard(_), Write::Exact { expect, value }) = (key, write) else {
            return self.inner.write(key, write);
        };
        let record = ShardRecord::decode(value).expect("the client encodes the record it sends");
        let at = self.wire.sent.borrow().len();
        for (armed, arm) in self.wire.arms.get().into_iter().flatten() {
            if armed == at {
                self.inner.schedule(arm);
            }
        }
        let outcome = self.inner.write(key, write);
        self.wire.sent.borrow_mut().push(SentWrite {
            expect: *expect,
            record,
            outcome,
        });
        outcome
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

/// A writer of the shard record beside the tenure's duties, named for the store client's operation that its
/// caller in the product reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Writer {
    /// `Client::designate`, the reconciler's designation of a standby.
    Designate,
    /// `Client::replace` of the read value: the reconciler's write-back and its standby confirmation, and the
    /// first acquisition's settling write.
    WriteBack,
    /// `Client::confirm_shard`, the single-reach restart's confirmation.
    ConfirmShard,
    /// `Client::replace` of the read value with no spare, the reconciler's settlement of a retired spare.
    DropSpare,
    /// `Client::replace` of the read value with a spare, the reconciler's naming of one.
    AddSpare,
    /// `Client::label_pending`, the renewal's pending label.
    LabelPending,
    /// `Client::label_commit`, the renewal's committed label.
    LabelCommit,
    /// `Client::drop_checkpoint` as the fallback calls it, with the checkpoint the read names.
    DropCheckpoint,
    /// `checkpoint::certify` over a set of its own, as a planned exit's certify job runs it.
    Certify,
    /// `Client::create_shard` of the read value, the reconciler's create.
    CreateShard,
    /// `Client::bump`, the restart's and the first acquisition's bump.
    Bump,
    /// `Client::bump_bound`, the single-reach restart's bump.
    BumpBound,
    /// `Client::take_over` by the standby the read names.
    TakeOver,
    /// `Client::transfer` to the standby the read names, the planned transfer's write.
    Transfer,
    /// `Client::flip`, the reconciler's flip to the spare.
    Flip,
    /// `Client::supersede`, the reconciler's next single-reach generation.
    Supersede,
}

pub(super) const WRITERS: [Writer; 16] = [
    Writer::Designate,
    Writer::WriteBack,
    Writer::ConfirmShard,
    Writer::DropSpare,
    Writer::AddSpare,
    Writer::LabelPending,
    Writer::LabelCommit,
    Writer::DropCheckpoint,
    Writer::Certify,
    Writer::CreateShard,
    Writer::Bump,
    Writer::BumpBound,
    Writer::TakeOver,
    Writer::Transfer,
    Writer::Flip,
    Writer::Supersede,
];

/// `Ok` for a write the store acknowledged, and the client's error in words otherwise.
pub(super) type Wrote = Result<(), String>;

fn worded<T, E: std::fmt::Debug>(written: Result<T, E>) -> Wrote {
    written.map(drop).map_err(|error| format!("{error:?}"))
}

impl Writer {
    /// One call of the writer over a read of its own, through a client of its own. `session` is the tenure's,
    /// which the fallback, the renewal and the transfer pass their operation.
    fn writes(self, store: &Shared, session: &Session) -> Wrote {
        let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
        let read: Read<ShardRecord> = client.read(Key::Shard(shard())).unwrap();
        let record = *read.value();
        let named = Target::of(&record);
        let successor = record.standby.unwrap_or(c_host());
        let label = FormatId([7; 16]);
        let volume = VolumeId::new("vol-0c0c").unwrap();
        match self {
            Self::Designate => worded(client.designate(&read, named, d_host())),
            Self::WriteBack => worded(client.replace(&read, record)),
            Self::ConfirmShard => worded(client.confirm_shard(&read)),
            Self::DropSpare => worded(client.replace(
                &read,
                ShardRecord {
                    spare: None,
                    ..record
                },
            )),
            Self::AddSpare => worded(client.replace(
                &read,
                ShardRecord {
                    spare: Some((volume, successor)),
                    ..record
                },
            )),
            Self::LabelPending => {
                worded(client.label_pending(&Enrolled::planted(read), session, label))
            }
            Self::LabelCommit => {
                worded(client.label_commit(&Enrolled::planted(read), session, label))
            }
            Self::DropCheckpoint => worded(
                (record.checkpoint)
                    .ok_or(StoreError::Stale(Stale::Target))
                    .and_then(|refused| client.drop_checkpoint(&read, session, refused)),
            ),
            Self::Certify => {
                let layout = client.read_volume(session.active()).unwrap().value().layout;
                let own = session.get();
                let mut possible =
                    PossiblyNamed::new((session.shard(), own), layout, record.checkpoint);
                let chain = record.ancestry;
                let suffix = chain.as_slice().iter().find(|suffix| suffix.session == own);
                let end = suffix.map_or(record.cut, |suffix| suffix.end);
                let tenure = (&read, session.target());
                worded(checkpoint::certify(&mut client, &mut possible, tenure, end))
            }
            Self::CreateShard => worded(client.create_shard(record)),
            Self::Bump => worded(client.bump(&read)),
            Self::BumpBound => {
                let binding = TenureBinding {
                    instance: instance_of(record.owner),
                    execution: Execution::new([7; EXECUTION]),
                };
                worded(client.bump_bound(&read, binding))
            }
            Self::TakeOver => worded(client.take_over(&read, named, successor)),
            Self::Transfer => {
                let outgoing = Outgoing::of(session);
                worded(client.transfer(&StandbyGate::qualified(), &read, &outgoing, successor))
            }
            Self::Flip => worded(client.flip(&read)),
            Self::Supersede => worded(client.supersede(&read, volume, successor)),
        }
    }
}

/// Where a writer's call stands beside a job of the tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Order {
    /// Ahead of the job, whose read is then one version old: the job's request arrives behind the writer's
    /// commit.
    Before,
    /// Behind the job, ahead of the tenure's next read.
    After,
}

/// The contract arms of the store double that a write of the tenure takes: a reply that is lost with the
/// write applied or not, a write that lands late, a second delivery, and a request that never leaves.
pub(super) const ARMS: [Arm; 10] = [
    Arm::Timeout { commit: true },
    Arm::Timeout { commit: false },
    Arm::Failure { commit: true },
    Arm::Failure { commit: false },
    Arm::Throttled { commit: true },
    Arm::Throttled { commit: false },
    Arm::Delay,
    Arm::Hold,
    Arm::Duplicate,
    Arm::Unsent,
];

/// The record a control writes raw over the one `Seen` shows, or `None` while the run has not reached the
/// state the control starts from.
pub(super) type Plant = fn(&Seen<'_>) -> Option<ShardRecord>;

/// One run's schedule beside the tenure's own jobs, which are counted from zero in the order its lane runs
/// them.
#[derive(Clone, Copy, Default)]
pub(super) struct Plan {
    /// One call of a writer beside the job of this index.
    pub(super) foreign: Option<(Writer, usize, Order)>,
    /// The arms of the tenure's shard writes of these indices, counted over the writes its client sends.
    pub(super) arms: [Option<(usize, Arm)>; 2],
    /// The job ahead of which the store applies the writes it parked; the run's end applies the rest.
    pub(super) release: Option<usize>,
    /// A control's raw writes, each ahead of the first job at which it returns a record, in order.
    pub(super) plants: [Option<Plant>; 2],
}

/// What one run did.
pub(super) struct Ran {
    /// The jobs the tenure's lane ran.
    pub(super) jobs: usize,
    /// Each shard write the tenure's client sent, with the index of the job that sent it.
    pub(super) sent: Vec<(usize, SentWrite)>,
    /// The store's reply to each write it parked and applied late.
    pub(super) parked: Vec<Outcome>,
    /// What the writer's call returned, where the schedule reached it.
    pub(super) called: Option<(Writer, Wrote)>,
    /// The raw writes the control made.
    pub(super) planted: usize,
    pub(super) known: Known,
    /// The `(g, owner, E)` the record held at the run's end.
    pub(super) last: Target,
    pub(super) exit: Exit,
    /// One line a read, for a failure's message.
    pub(super) trace: Vec<String>,
}

struct State {
    known: Known,
    /// The three fields the last read showed.
    fields: Fields,
    /// The record's `(g, owner, E)` and fields behind the write that ended the tenure.
    ended: Option<(Target, Fields)>,
    /// A control wrote the record raw.
    planted: bool,
    stop: bool,
    trace: Vec<String>,
}

/// The judgment a case makes of one read: `true` ends the run.
pub(super) type Judge<'j> = &'j mut dyn FnMut(&Seen<'_>) -> bool;

/// Reads the record behind `call` and judges it. A read under the tenure's own `(g, owner, E)` goes to the
/// case's judge, and the run itself holds its three fields to the record the tenure started from, to a write
/// the tenure's client sent that the store did not answer as uncommitted, or to the fallback's clear where that
/// committed; a control's raw write lifts that hold for the rest of its run. The write that ends the tenure
/// keeps the three fields or clears them, and every read behind it shows the record as that write left it.
fn look(call: &str, store: &Shared, state: &mut State, judge: Judge<'_>) {
    let (version, record) = stored(store);
    let (target, fields) = (Target::of(&record), Fields::of(&record));
    let line = format!(
        "{call}: version {} of {target:?} reads {fields:?}",
        version.get()
    );
    state.trace.push(line);
    match state.ended {
        Some(ended) => assert_eq!(
            (target, fields),
            ended,
            "{call}: behind the write that ended the tenure the record stands as that write left it"
        ),
        None if target == state.known.own => {
            let known = &state.known;
            let written = state.planted
                || fields == Fields::of(&known.start)
                || known.sent.contains(&fields)
                || (known.dropped && fields == Fields::cleared());
            assert!(
                written,
                "{call}: under the tenure's own name the record reads {fields:?}, which is neither the record \
                 the tenure started from nor a write its client sent"
            );
            let seen = Seen {
                call,
                version,
                record,
                known,
            };
            state.stop |= judge(&seen);
        }
        None => {
            let kept = fields == state.fields || fields == Fields::cleared();
            let before = state.fields;
            assert!(
                kept,
                "{call}: the write that ended the tenure left {fields:?} over {before:?}"
            );
            state.ended = Some((target, fields));
        }
    }
    state.fields = fields;
    if (state.known.names.last()).is_none_or(|(last, _)| *last != version) {
        state.known.names.push((version, fields.name));
    }
}

/// One call of `writer` beside a job of the tenure, and the read behind it. A certify is the tenure's own
/// write from outside its duties, so the fields it is defined to write, the read's with the tenure's own
/// suffix certified to its end, count among the tenure's sent writes ahead of the call.
fn call(
    (writer, beside): (Writer, &str),
    (store, session): (&Shared, &Session),
    state: &mut State,
    judge: Judge<'_>,
) -> (Writer, Wrote) {
    if writer == Writer::Certify {
        let read = stored(store).1;
        let mut chain = read.ancestry.as_slice().to_vec();
        for suffix in &mut chain {
            if suffix.session == session.get() {
                suffix.certified = suffix.end;
            }
        }
        state.known.sent.push(Fields {
            chain: Ancestry::new(&chain).expect("the read's own chain"),
            ..Fields::of(&read)
        });
    }
    let wrote = writer.writes(store, session);
    state.known.dropped |= writer == Writer::DropCheckpoint && wrote.is_ok();
    let words = format!("{writer:?} {beside}, which returned {wrote:?}");
    look(&words, store, state, judge);
    (writer, wrote)
}

/// The jobs a run lets the tenure's lane run, and the turns it lets the tenure take.
const JOBS: usize = 36;
const TURNS: usize = 1_500;

/// Runs `stage`'s tenure under `plan`: capturing duties over an inline lane whose jobs wait for this function
/// to run them, one at a time, with the plan's calls beside them and a read of the record behind each. The
/// tenure fills one object behind its open and one behind each of its first two publications and invalidates
/// a warm object beside each, so that its passes and its log hold entries.
fn drive<'w>(mut stage: Stage<'w>, plan: Plan, judge: Judge<'_>) -> Ran {
    let wire = Rc::new(Wire::default());
    wire.arms.set(plan.arms);
    let watched = Watched {
        inner: stage.store.clone(),
        wire: Rc::clone(&wire),
    };
    let mut duties = capturing_on(&stage, watched, MemLog::default());
    duties.lane.inline_mut().defer();
    let (store, storage) = (stage.store.clone(), stage.storage);
    let mut filling: Filling<'w> = None;
    let mut fills: [Option<bool>; 3] = [None; 3];
    let mut state: Option<State> = None;
    let (mut jobs, mut turns, mut planted) = (0, 0, 0);
    let (mut sent, mut called) = (Vec::new(), None);
    let mut parked = Vec::new();
    let ended = Cell::new(false);
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let state = state.get_or_insert_with(|| {
                let (version, start) = stored(&store);
                let session = owner.tenure();
                let own = session.target();
                assert_eq!(
                    Target::of(&start),
                    own,
                    "premise: the store names the tenure"
                );
                let loaded = owner.certified().expect("premise: the owner stands Live");
                State {
                    known: Known {
                        own,
                        session: session.get(),
                        warm: owner.warm_layout().is_some(),
                        loaded: loaded.as_slice().to_vec(),
                        start,
                        published: Vec::new(),
                        names: vec![(version, start.checkpoint)],
                        sent: Vec::new(),
                        dropped: false,
                    },
                    fields: Fields::of(&start),
                    ended: None,
                    planted: false,
                    stop: false,
                    trace: Vec::new(),
                }
            });
            let exit = duties.turn(owner, now);
            turns += 1;
            let published = duties
                .capture
                .as_ref()
                .map_or(0, |capture| capture.published);
            if duties.open == Open::Opened && log_open(storage) {
                let next = (0..fills.len()).find(|&at| fills[at].is_none());
                if let Some(at) = next.filter(|&at| published >= at as u64) {
                    let filled = fill_step(owner, storage, &mut filling, 9 + at as u8);
                    fills[at] = filled.map(|filled| filled.is_ok());
                    if fills[at].is_some() {
                        let mut budget = WorkBudget::new(1 << 20);
                        let _ = owner.invalidate(&object_key(4 - at as u8), 4, &mut budget);
                    }
                }
            }
            loop {
                let inline = duties.lane.inline_mut();
                if inline.deferred_len() == 0 {
                    // A listing the lane queued beside its jobs reads the control plane alone.
                    if !inline.release_deferred() {
                        break;
                    }
                    continue;
                }
                let queued: Vec<(NamedCheckpoint, u64)> = inline
                    .deferred()
                    .map(|publish| (publish.staged.named(), publish.cut.cut()))
                    .collect();
                while let Some(plant) = plan.plants.get(planted).copied().flatten() {
                    let (version, record) = stored(&store);
                    let seen = Seen {
                        call: "the control",
                        version,
                        record,
                        known: &state.known,
                    };
                    let Some(next) = plant(&seen) else {
                        break;
                    };
                    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |_| next);
                    (planted, state.planted) = (planted + 1, true);
                    let words = format!("the control's raw write {planted}");
                    look(&words, &store, state, &mut *judge);
                }
                if plan.release == Some(jobs) {
                    let applied = store.release();
                    let words = format!("the store applies {applied:?} ahead of job {jobs}");
                    look(&words, &store, state, &mut *judge);
                    parked.extend(applied);
                }
                let beside = |order: Order| {
                    let called = plan
                        .foreign
                        .filter(|&(_, at, when)| (at, when) == (jobs, order));
                    called.map(|(writer, ..)| writer)
                };
                if let Some(writer) = beside(Order::Before) {
                    let words = format!("ahead of job {jobs}");
                    let tenure = (&store, owner.tenure());
                    called = Some(call((writer, &words), tenure, state, &mut *judge));
                }
                let from = wire.sent.borrow().len();
                duties.lane.inline_mut().release_deferred();
                let sends: Vec<SentWrite> = wire.sent.borrow()[from..].to_vec();
                for send in &sends {
                    if !matches!(send.outcome, Outcome::NotCommitted(_)) {
                        state.known.sent.push(Fields::of(&send.record));
                    }
                    sent.push((jobs, *send));
                }
                if duties.lane.inline_mut().deferred().count() < queued.len() {
                    let (named, cut) = queued[0];
                    let unsent = Outcome::NotCommitted(Refusal::Unsent);
                    let left = (sends.iter()).any(|send| {
                        send.record.checkpoint == Some(named) && send.outcome != unsent
                    });
                    state.known.published.push(Published { named, cut, left });
                }
                let replies: Vec<Outcome> = sends.iter().map(|send| send.outcome).collect();
                let words =
                    format!("the tenure's job {jobs}, whose shard writes ended {replies:?}");
                look(&words, &store, state, &mut *judge);
                if let Some(writer) = beside(Order::After) {
                    let words = format!("behind job {jobs}");
                    let tenure = (&store, owner.tenure());
                    called = Some(call((writer, &words), tenure, state, &mut *judge));
                }
                jobs += 1;
            }
            ended.set(state.stop || jobs >= JOBS || turns >= TURNS);
            exit
        },
    );
    let mut state = state.expect("premise: the tenure took a turn");
    let applied = store.release();
    let words = format!("the store applies {applied:?} at the run's end");
    look(&words, &store, &mut state, judge);
    parked.extend(applied);
    Ran {
        jobs,
        sent,
        parked,
        called,
        planted,
        known: state.known,
        last: Target::of(&stored(&store).1),
        exit: served.exit,
        trace: state.trace,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Scenario {
    /// A restart over the warm volume, whose load reads its predecessor's checkpoint and suffix.
    Warm,
    /// A restart behind the fallback's clear of a checkpoint that the restart ahead of it refused to load: a cold
    /// attach at an `E` that earlier sessions of the generation stand below.
    Cold,
    /// A first acquisition on blank media: a cold attach at `E = 1`.
    Fresh,
}

/// The warm volume behind a restart whose load refused the named checkpoint, over one changed byte of its first
/// row unit, and whose settlement cleared the record through the fallback (`host::fallback`): the store, the
/// media and the reservation table as that restart left them.
fn cleared_volume() -> ((Shared, Media), Control) {
    let (store, media) = warm_volume_certified(1);
    let registry = own_holds();
    let named = (stored(&store).1.checkpoint).expect("premise: the warm record names a checkpoint");
    media.borrow_mut()[row_unit(named, 0) as usize * IO_UNIT + IO_UNIT / 2] ^= 0xff;
    let link = Link::default();
    let over = ((store.clone(), media.clone()), registry.clone());
    let fell = staged_unsettled_as(Identity::owner(), over, &link, |staged| {
        staged
            .err()
            .map(|short| short.settled(&link, &store).fallback)
    });
    assert!(
        matches!(fell, Some(Fell::Back(Fallback::Dropped(_)))),
        "premise: the refused load's settlement dropped the checkpoint, {fell:?}"
    );
    assert_eq!(Fields::of(&stored(&store).1), Fields::cleared(), "premise");
    ((store, media), registry)
}

/// One run of `scenario`'s tenure under `plan`.
pub(super) fn run(scenario: Scenario, plan: Plan, judge: Judge<'_>) -> Ran {
    match scenario {
        Scenario::Warm => staged_over(warm_volume_certified(0), |stage| drive(stage, plan, judge)),
        Scenario::Cold => {
            let (volume, registry) = cleared_volume();
            staged_over_on(
                volume,
                registry,
                || storage(1),
                |stage| drive(stage, plan, judge),
            )
        }
        Scenario::Fresh => staged_fresh(fresh_store(), |stage| drive(stage, plan, judge)),
    }
}

#[derive(Default)]
pub(super) struct Explored {
    pub(super) runs: usize,
    /// What each writer's call returned in each run that reached it, with the job it stood beside.
    pub(super) calls: Vec<(Writer, Order, usize, Wrote)>,
    /// The runs whose record ended under another `(g, owner, E)` than the tenure's.
    pub(super) ended: usize,
    /// The tenure's shard writes that the store refused on their version, over all runs.
    pub(super) late: usize,
    /// The Publish jobs of which no byte left, over all runs.
    pub(super) unsent: usize,
    /// The reads of the record, over all runs.
    pub(super) reads: usize,
    /// The tenure's shard writes whose answer was lost, over all runs.
    pub(super) lost: usize,
    /// The parked writes that the store applied late and committed, and those it then refused on their version.
    pub(super) parked: (usize, usize),
}

impl Explored {
    fn add(&mut self, plan: Plan, ran: &Ran) {
        self.runs += 1;
        if let (Some((_, job, order)), Some((writer, wrote))) = (plan.foreign, &ran.called) {
            self.calls.push((*writer, order, job, wrote.clone()));
        }
        self.ended += usize::from(ran.last != ran.known.own);
        let late = Outcome::NotCommitted(Refusal::Condition);
        self.late += (ran.sent.iter())
            .filter(|(_, send)| send.outcome == late)
            .count();
        self.unsent += (ran.known.published.iter())
            .filter(|published| !published.left)
            .count();
        self.reads += ran.trace.len();
        let lost = |(_, send): &&(usize, SentWrite)| {
            matches!(send.outcome, Outcome::Unknown | Outcome::Throttled)
        };
        self.lost += ran.sent.iter().filter(lost).count();
        let landed = |applied: &&Outcome| matches!(applied, Outcome::Committed(_));
        self.parked.0 += ran.parked.iter().filter(landed).count();
        self.parked.1 += ran
            .parked
            .iter()
            .filter(|applied| **applied == late)
            .count();
    }

    /// The calls of `writer` that the store acknowledged.
    pub(super) fn commits(&self, writer: Writer) -> usize {
        let of = |(called, _, _, wrote): &&(Writer, Order, usize, Wrote)| {
            *called == writer && wrote.is_ok()
        };
        self.calls.iter().filter(of).count()
    }

    /// Each distinct refusal a call of `writer` returned.
    pub(super) fn refusals(&self, writer: Writer) -> Vec<String> {
        let mut refusals: Vec<String> = (self.calls.iter())
            .filter(|(called, ..)| *called == writer)
            .filter_map(|(.., wrote)| wrote.clone().err())
            .collect();
        refusals.sort();
        refusals.dedup();
        refusals
    }
}

/// The most jobs and the most writes of the first run that a writer's call and an arm are placed beside.
const POINTS: usize = 14;

/// The schedules of one exploration over `base`, each a run of `scenario` that `judge` reads behind every call:
/// `base` alone; each writer of [`WRITERS`] ahead of and behind each job of `base`'s run that sent a shard
/// write; each arm of [`ARMS`] on each shard write of that run behind the one `base` arms; a parked write
/// applied ahead of a later job; and a writer's call behind a write whose answer the tenure lost. Returns
/// `base`'s run and the count over all of them.
pub(super) fn explore(scenario: Scenario, base: Plan, judge: Judge<'_>) -> (Ran, Explored) {
    let first = run(scenario, base, &mut *judge);
    let mut explored = Explored::default();
    explored.add(base, &first);
    let mut jobs: Vec<usize> = first.sent.iter().map(|(job, _)| *job).collect();
    jobs.dedup();
    for &job in jobs.iter().take(POINTS) {
        for writer in WRITERS {
            for order in [Order::Before, Order::After] {
                let plan = Plan {
                    foreign: Some((writer, job, order)),
                    ..base
                };
                explored.add(plan, &run(scenario, plan, &mut *judge));
            }
        }
    }
    let taken = base.arms[0].map_or(0, |(at, _)| at + 1);
    let writes = first.sent.iter().enumerate().take(POINTS).skip(taken);
    for (write, &(job, _)) in writes {
        for arm in ARMS {
            let armed = Plan {
                arms: [base.arms[0], Some((write, arm))],
                ..base
            };
            explored.add(armed, &run(scenario, armed, &mut *judge));
            let later = match arm {
                Arm::Hold => &[1, 2, 4][..],
                _ => &[],
            };
            for ahead in later {
                let plan = Plan {
                    release: Some(job + ahead),
                    ..armed
                };
                explored.add(plan, &run(scenario, plan, &mut *judge));
            }
            let behind = match arm {
                Arm::Timeout { .. } => &[Writer::Designate, Writer::WriteBack, Writer::Bump][..],
                _ => &[],
            };
            for &writer in behind {
                let plan = Plan {
                    foreign: Some((writer, job, Order::After)),
                    ..armed
                };
                explored.add(plan, &run(scenario, plan, &mut *judge));
            }
        }
    }
    (first, explored)
}

impl Writer {
    /// The one refusal every call of the writer returns over `scenario`'s record, for a writer that commits in
    /// no run of it: the records of these stages are of shared reach, which the single-reach operations and a
    /// create refuse, and a first acquisition's record names no standby.
    fn refused(self, scenario: Scenario) -> Option<&'static str> {
        match (self, scenario) {
            (Self::LabelPending | Self::LabelCommit, _) => Some("Stale(Target)"),
            (Self::BumpBound, _) => Some("Codec(Field)"),
            (Self::Supersede, _) => Some("Flip(Shared)"),
            (Self::CreateShard, _) => Some("Refused(Condition)"),
            (Self::DropCheckpoint, Scenario::Cold | Scenario::Fresh) => Some("Stale(Target)"),
            (Self::TakeOver | Self::Transfer, Scenario::Fresh) => Some("Stale(Target)"),
            _ => None,
        }
    }
}

/// What an exploration must have done for a case's judgment of its reads to mean anything: the first run's
/// tenure sent two Publishes or more and ended under its own name; each writer committed in some run, or
/// returned its one refusal in every run; some write of the tenure arrived behind another commit and was
/// refused on its version; some run ended under another tenure's name; and some write of the tenure lost its
/// answer, some parked write landed late and committed, some was refused on its version, and of some Publish
/// no byte left.
pub(super) fn ran_the_writers(scenario: Scenario, first: &Ran, explored: &Explored) {
    let sent = (first.known.published.iter())
        .filter(|published| published.left)
        .count();
    assert!(sent >= 2, "premise, {scenario:?}: {sent} Publishes left");
    assert_eq!(first.last, first.known.own, "premise, {scenario:?}");
    for writer in WRITERS {
        let (commits, refusals) = (explored.commits(writer), explored.refusals(writer));
        match writer.refused(scenario) {
            None => assert!(
                commits > 0,
                "premise, {scenario:?}: {writer:?} committed in no run and returned {refusals:?}"
            ),
            Some(refusal) => assert_eq!(
                (commits, refusals.as_slice()),
                (0, &[refusal.to_owned()][..]),
                "premise, {scenario:?}: {writer:?}"
            ),
        }
    }
    let (late, ended) = (explored.late, explored.ended);
    assert!(
        late > 0 && ended > 0,
        "premise, {scenario:?}: {late} {ended}"
    );
    let (lost, (landed, refused)) = (explored.lost, explored.parked);
    assert!(
        lost > 0 && landed > 0 && refused > 0 && explored.unsent > 0,
        "premise, {scenario:?}: {lost} {landed} {refused}"
    );
}

#[path = "duties_writers_chain_tests.rs"]
mod chain_tests;
#[path = "duties_writers_cut_tests.rs"]
mod cut_tests;
#[path = "duties_writers_name_tests.rs"]
mod name_tests;
#[path = "duties_writers_unsent_tests.rs"]
mod unsent_tests;
