//! The sweep runs the production takeover and same-host restart sequences of hosts A, B and C against one store
//! double and one modeled reservation table of the retained volume. It stops one sequence, the primary, before
//! each of its store requests and device commands in turn, runs every sequence of up to [`RACE_LEN`] other steps
//! at that cut, and then applies one [`Mode`] to the primary.
//!
//! [`Nvme`] models the reservation: one type-2 holder at a time. Register adds the issuing host's pair. A
//! Preempt-and-Abort by a registered host removes every registration under the preempted key, and the issuing
//! host becomes the holder when that key held the reservation. A preempt by an unregistered host returns
//! `Err(Failed(Some(CONFLICT)))`. For an absent key, a preempt returns `Ok(())` when
//! `self.absent_succeeds` is true and `Err(Failed(Some(CONFLICT)))` when it is false.
//!
//! The wide sweeps add four steps: [`Act::End`], [`Act::Reclaim`], [`Act::TakeoverLate`] and [`Act::Land`].
//!
//! The sweep fails on the first invariant violation:
//!
//! - ONE-TENURE-ONE-ADMISSION: at most one sequence returns a capability for one `(g, owner, E)`.
//! - HOLDER-AT-BOUNDARY: a sequence that returns a capability holds the reservation at its return, or the shard
//!   record names a tenure above the returned one. Where `outrun` is true, `World::admit` pushes
//!   [`Event::Outrun`] in place of that failure.
//! - WRITES-RISE: after the device accepts a medium command of tenure `T`, every later medium command it accepts
//!   has a tenure of at least `T`.
//!
//! [`matrix`] prints each path a second host takes while a first host holds the volume, with the checks that
//! refused the second host and their counts.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::Peer;
use crate::failover::evidence::Pair;
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::Exhid;
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{
    CoveragePage, Host, RecordedPair, ShardRecord, VolumeRecord, attachment_key, attachment_seq,
};
use crate::failover::restart::tests::{self as restart_tests, Stored, shard_now};
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover;
use crate::failover::takeover::tests::{
    Reservation, b_host, b_pair, c_host, c_pair, fence_page_zero, holder_of, holds_registered,
    instance_of, lineage_on, shard_record, successor_record, takeover as takeover_for, volume_now,
};
use crate::storage::gate_fixture::encode_report;
use crate::storage::page_coverage::{Fencing, Interval, Progress};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Outgoing, Refusal, Store, Unavailable, Write,
};
use crate::storage::store_tests::shard;
use crate::storage::{CacheVersion, DeviceStatus, EndedPreempt, LineagePreempt, SelfPreempt};

const RACE_LEN: usize = 3;
const DEEP_LEN: usize = 2;
const COVER_ROUNDS: usize = 3;
const VERSION: CacheVersion = CacheVersion(1);

/// NVMe status `0x83`, Reservation Conflict.
const CONFLICT: DeviceStatus = DeviceStatus::Nvme(0x83 << 1);

/// The three attached and enrolled hosts of the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Who {
    A,
    B,
    C,
}

const HOSTS: [Who; 3] = [Who::A, Who::B, Who::C];

impl Who {
    fn host(self) -> Host {
        match self {
            Self::A => restart_tests::host(),
            Self::B => b_host(),
            Self::C => c_host(),
        }
    }

    /// The sequence number of the host's attach entry in the volume record.
    fn seq(self) -> u32 {
        match self {
            Self::A => 0,
            Self::C => 1,
            Self::B => 2,
        }
    }

    /// The host's pair under the key of its attach entry (KEY-PER-ATTACH).
    fn pair(self) -> Pair {
        let fixture = match self {
            Self::A => return crate::failover::fresh::tests::local_record().pair(),
            Self::B => b_pair(),
            Self::C => c_pair(),
        };
        Pair {
            key: attachment_key(self.seq()).unwrap(),
            ..fixture
        }
    }

    fn local(self) -> Stored {
        let exhid = match self {
            Self::A => return Stored(Ok(crate::failover::fresh::tests::local_record())),
            Self::B => 0x5b,
            Self::C => 0x5c,
        };
        let key = attachment_key(self.seq()).unwrap().encode();
        Stored(Ok(successor_record(self.host(), key, exhid)))
    }

    fn cntlid(self) -> u16 {
        match self {
            Self::A => 1,
            Self::B => 3,
            Self::C => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Act {
    /// The designation write that names the host standby, under the record and page-0 rules of
    /// `Reconciler::designate`.
    Designate(Who),
    /// The host's takeover for a nomination of the `(g, owner, E)` the shard record holds when the step starts.
    Takeover(Who),
    Restart(Who),
    /// The host's serving tenure covers one new key on its coverage page, the acknowledgment point of an
    /// INVALIDATE (ACK-ON-COMMIT).
    Cover(Who),
    /// The host's serving tenure writes the planned transfer to the standby the shard record names and keeps
    /// serving.
    Transfer(Who),
    /// The reconciler's end of the host's attach entry, `Reconciler::end_attach`.
    End(Who),
    /// One owner poll of the host's serving tenure. On a continuing verdict, the owner submits any ended-key
    /// preempt that reclaim resolves and drops the ended pairs an earlier poll sighted. The preempt lands at a
    /// later [`Act::Land`].
    Reclaim(Who),
    /// The host's takeover with its preempt left outstanding: the step ends at its deadline, and the command
    /// lands at a later [`Act::Land`].
    TakeoverLate(Who),
    /// The oldest outstanding reservation command lands.
    Land,
    /// The host's instance boots: its processes end and the table drops its registration.
    Boot(Who),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateKind {
    Takeover,
    Ended,
}

/// An outstanding preempt of `key` by `issuer`.
#[derive(Debug, Clone, Copy)]
struct Late {
    issuer: Who,
    key: crate::failover::identity::Key,
    kind: LateKind,
}

type Outstanding = Rc<RefCell<VecDeque<Late>>>;
type Commits = Rc<RefCell<Vec<(Host, Option<Host>)>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Resume,
    Crash,
    /// The store write at the cut returns an unknown outcome to the primary, whether it committed or failed
    /// its condition.
    LostReply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Plain(Act),
    /// The step's sequence stops before its request numbered by the second field, the steps of the third field
    /// run, and the sequence resumes.
    Paused(Act, usize, Vec<Act>),
}

/// Counts the primary's store requests and device commands and runs the race before the one numbered `at`.
struct Tick {
    seen: Cell<usize>,
    at: usize,
    race: RefCell<Option<Box<dyn FnOnce()>>>,
    mode: Mode,
    dead: Cell<bool>,
    lose: Cell<bool>,
    lost: Cell<bool>,
}

impl Tick {
    fn new(at: usize, race: Option<Box<dyn FnOnce()>>, mode: Mode) -> Rc<Self> {
        Rc::new(Self {
            seen: Cell::new(0),
            at,
            race: RefCell::new(race),
            mode,
            dead: Cell::new(false),
            lose: Cell::new(false),
            lost: Cell::new(false),
        })
    }

    fn step(&self) {
        let seen = self.seen.get();
        self.seen.set(seen + 1);
        self.lose.set(false);
        if seen == self.at {
            self.fire();
            self.lose.set(self.mode == Mode::LostReply);
        }
    }

    fn fire(&self) {
        let race = self.race.borrow_mut().take();
        if let Some(race) = race {
            race();
            self.dead.set(self.mode == Mode::Crash);
        }
    }
}

fn dead(tick: &Option<Rc<Tick>>) -> bool {
    tick.as_ref().is_some_and(|tick| {
        tick.step();
        tick.dead.get()
    })
}

struct Cutting {
    inner: Shared,
    tick: Option<Rc<Tick>>,
    /// The owner and the standby the shard record names at each committed write of a volume record.
    commits: Option<Commits>,
}

impl Store for Cutting {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if dead(&self.tick) {
            return Err(Unavailable);
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if dead(&self.tick) {
            return Outcome::NotCommitted(Refusal::Condition);
        }
        let outcome = self.inner.write(key, write);
        if let (Key::Volume(_), Outcome::Committed(_), Some(commits)) =
            (key, &outcome, &self.commits)
        {
            let named = shard_now(&self.inner);
            commits.borrow_mut().push((named.owner, named.standby));
        }
        match &self.tick {
            Some(tick) if tick.lose.replace(false) => {
                tick.lost.set(true);
                Outcome::Unknown
            }
            _ => outcome,
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

/// One host's controller on the shared reservation table.
struct Nvme {
    who: Who,
    reservation: Rc<RefCell<Reservation>>,
    tick: Option<Rc<Tick>>,
    exhid: Option<Exhid>,
    store: Shared,
    reported: Option<Tenure>,
    held: bool,
    landings: u64,
    landed: Rc<Cell<u64>>,
    absent_succeeds: bool,
    admitted: Rc<RefCell<BTreeMap<Who, Target>>>,
    deposed: Option<Who>,
    /// The queue a takeover's preempt joins under [`Act::TakeoverLate`].
    late: Option<Outstanding>,
    reacquires: bool,
    acquired: bool,
}

impl Nvme {
    fn command(&mut self) -> Result<(), Failed> {
        if dead(&self.tick) {
            return Err(Failed(None));
        }
        Ok(())
    }

    fn registered(&self) -> bool {
        let own = self.who.pair();
        self.reservation
            .borrow()
            .entries
            .iter()
            .any(|entry| entry.pair == own)
    }

    fn report_bytes(&mut self) -> Result<Vec<u8>, Failed> {
        self.command()?;
        self.reported = Some(tenure(Target::of(&shard_now(&self.store))));
        let reservation = self.reservation.borrow();
        let own = self.who.pair();
        self.held = (reservation.entries.iter()).any(|entry| entry.holder && entry.pair == own);
        self.landings = self.landed.get();
        Ok(encode_report(reservation.rtype, &reservation.entries))
    }

    fn register_own(&mut self) -> Result<(), Failed> {
        self.command()?;
        if !self.registered() {
            let entry = registrant(self.who.pair(), self.who.cntlid(), false);
            self.reservation.borrow_mut().entries.push(entry);
        }
        Ok(())
    }

    fn acquire_own(&mut self) -> Result<(), Failed> {
        self.command()?;
        let own = self.who.pair();
        let mut reservation = self.reservation.borrow_mut();
        let registered = reservation.entries.iter().any(|entry| entry.pair == own);
        let foreign = (reservation.entries.iter()).any(|entry| entry.holder && entry.pair != own);
        if !registered || foreign {
            return Err(Failed(Some(CONFLICT)));
        }
        for entry in &mut reservation.entries {
            entry.holder = entry.pair == own;
        }
        reservation.rtype = 2;
        self.acquired = true;
        Ok(())
    }

    /// Preempt-and-Abort uses the issuing host's key as CRKEY and `preempted` as PRKEY.
    fn preempt_key(&mut self, preempted: crate::failover::identity::Key) -> Result<(), Failed> {
        self.command()?;
        let own = self.who.pair();
        assert_eq!(
            self.exhid,
            Some(own.exhid),
            "the host ID precedes the preempt"
        );
        if !self.registered() {
            return Err(Failed(Some(CONFLICT)));
        }
        let mut reservation = self.reservation.borrow_mut();
        let held = reservation
            .entries
            .iter()
            .any(|entry| entry.holder && entry.pair.key == preempted);
        if !reservation
            .entries
            .iter()
            .any(|entry| entry.pair.key == preempted)
        {
            return match self.absent_succeeds {
                true => Ok(()),
                false => Err(Failed(Some(CONFLICT))),
            };
        }
        if own.key == preempted && !held {
            reservation.entries.retain(|entry| entry.pair != own);
            return Ok(());
        }
        if held {
            let admitted = self.admitted.borrow();
            let named = tenure(Target::of(&shard_now(&self.store)));
            let holder = reservation.entries.iter().find(|entry| entry.holder);
            self.deposed = HOSTS.into_iter().find(|who| {
                *who != self.who
                    && admitted
                        .get(who)
                        .is_some_and(|serving| tenure(*serving) == named)
                    && holder.is_some_and(|entry| entry.pair == who.pair())
            });
        }
        reservation
            .entries
            .retain(|entry| entry.pair == own || entry.pair.key != preempted);
        if held {
            for entry in &mut reservation.entries {
                entry.holder = entry.pair == own;
            }
            reservation.rtype = 2;
        }
        Ok(())
    }
}

impl takeover::Device for Nvme {
    fn start(&mut self) -> Result<(), Driver> {
        self.command().map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.command()?;
        self.exhid = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.report_bytes()
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        assert_eq!(own, self.who.pair());
        self.register_own()
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        assert_eq!(preempt.pair(), self.who.pair());
        if let Some(late) = self.late.clone() {
            self.command()?;
            late.borrow_mut().push_back(Late {
                issuer: self.who,
                key: preempt.preempted(),
                kind: LateKind::Takeover,
            });
            return Err(Failed(None));
        }
        self.preempt_key(preempt.preempted())
    }
}

impl restart::Device for Nvme {
    fn start(&mut self) -> Result<(), Driver> {
        self.command().map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.command()?;
        self.exhid = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.report_bytes()
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        assert_eq!(preempt.pair(), self.who.pair());
        self.preempt_key(self.who.pair().key)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        assert_eq!(own, self.who.pair());
        self.register_own()
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        assert_eq!(preempt.pair(), self.who.pair());
        self.preempt_key(preempt.preempted())
    }

    fn reacquires(&self) -> bool {
        self.reacquires
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        assert_eq!(own, self.who.pair());
        self.acquire_own()
    }
}

type Tenure = (u64, u32);

fn tenure(target: Target) -> Tenure {
    (target.generation.get(), target.attempts)
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Designated(Who),
    Skipped(Act),
    Admitted {
        act: Act,
        tenure: Tenure,
        holds: bool,
        first: Option<Who>,
    },
    Refused {
        act: Act,
        check: String,
        flip: bool,
        first: Option<Who>,
    },
    Covered {
        who: Who,
        tenure: Tenure,
        acknowledged: bool,
    },
    CoverWithdrew(Who),
    Transferred(Who),
    /// The sequence of `act` preempted the serving `holder` and then ended refused.
    Unseated {
        act: Act,
        holder: Who,
    },
    /// `role` records `who`'s shard role, if any, when the end write committed on `who`'s entry.
    Ended {
        who: Who,
        role: Option<&'static str>,
        witness: Option<bool>,
    },
    EndUnwritten {
        who: Who,
        refused: Option<String>,
    },
    Polled {
        who: Who,
        verdict: &'static str,
    },
    Submitted {
        who: Who,
        ended: Option<Who>,
    },
    Dropped {
        who: Who,
        committed: bool,
    },
    Landed {
        kind: LateKind,
        issuer: Who,
        took: bool,
        moved: Option<(Option<Who>, Option<Who>)>,
        to_owner: bool,
    },
    Outrun(Act),
    Booted {
        who: Who,
        held: bool,
    },
    /// After a boot, the unheld device admits medium commands from `who` while its serving tenure is below the
    /// highest tenure written.
    Readmitted {
        who: Who,
        tenure: Tenure,
    },
    Acquired(Who),
    Settled {
        serves: bool,
        rounds: usize,
    },
}

struct World {
    store: Shared,
    reservation: Rc<RefCell<Reservation>>,
    admitted: Rc<RefCell<BTreeMap<Who, Target>>>,
    fencings: RefCell<BTreeMap<Who, Fencing>>,
    outgoing: RefCell<BTreeMap<Who, Outgoing>>,
    acknowledged: RefCell<Vec<([u8; 32], Tenure)>>,
    keys: Cell<u8>,
    minted: RefCell<Vec<Tenure>>,
    written: Cell<Tenure>,
    events: RefCell<Vec<Event>>,
    broken: RefCell<Option<String>>,
    late: Outstanding,
    landed: Rc<Cell<u64>>,
    absent_succeeds: bool,
    /// `sighted` tracks the ended pairs each serving tenure observed at earlier polls for EndOrder.
    sighted: RefCell<BTreeMap<Who, Vec<RecordedPair>>>,
    reacquires: bool,
    boots: Cell<u32>,
}

fn bound_lineage() -> VolumeRecord {
    let successors = [Who::C, Who::B].map(|who| (who.host(), who.pair()));
    let owner = (Who::A.host(), Who::A.pair());
    let mut volume = lineage_on(restart_tests::volume_id(), owner, &successors);
    for event in &mut volume.events {
        event.instance = Some(instance_of(event.host));
    }
    for who in HOSTS {
        assert_eq!(attachment_seq(who.pair().key), Some(who.seq()), "{who:?}");
        assert_eq!(volume.live(who.host()), Some(who.seq()), "{who:?}");
    }
    volume
}

impl World {
    fn new() -> Rc<Self> {
        let store = restart_tests::store(shard_record(), bound_lineage());
        fence_page_zero(&store);
        let world = Rc::new(Self {
            store,
            reservation: holds_registered(Who::A.pair(), &[]),
            admitted: Rc::default(),
            fencings: RefCell::default(),
            outgoing: RefCell::default(),
            acknowledged: RefCell::default(),
            keys: Cell::new(0),
            minted: RefCell::default(),
            written: Cell::new((0, 0)),
            events: RefCell::default(),
            broken: RefCell::default(),
            late: Rc::default(),
            landed: Rc::default(),
            absent_succeeds: ABSENT_SUCCEEDS.with(Cell::get),
            sighted: RefCell::default(),
            reacquires: REACQUIRES.with(Cell::get),
            boots: Cell::new(0),
        });
        world.run(Act::Restart(Who::A), None);
        assert!(world.admitted.borrow().contains_key(&Who::A));
        world
    }

    fn client(&self, tick: Option<Rc<Tick>>) -> Client<Cutting, MemLog> {
        let store = Cutting {
            inner: self.store.clone(),
            tick,
            commits: None,
        };
        Client::open(store, MemLog::default()).unwrap()
    }

    fn nvme(&self, who: Who, tick: Option<Rc<Tick>>) -> Nvme {
        Nvme {
            who,
            reservation: self.reservation.clone(),
            tick,
            exhid: None,
            store: self.store.clone(),
            reported: None,
            held: false,
            landings: 0,
            landed: self.landed.clone(),
            absent_succeeds: self.absent_succeeds,
            admitted: self.admitted.clone(),
            deposed: None,
            late: None,
            reacquires: self.reacquires,
            acquired: false,
        }
    }

    fn holder(&self) -> Option<Who> {
        let reservation = self.reservation.borrow();
        let held = reservation.entries.iter().find(|entry| entry.holder)?;
        HOSTS.into_iter().find(|who| who.pair() == held.pair)
    }

    fn fail(&self, rule: &str, detail: String) {
        let mut broken = self.broken.borrow_mut();
        if broken.is_none() {
            *broken = Some(format!(
                "{rule}: {detail}; events {:?}",
                self.events.borrow()
            ));
        }
    }
}

impl World {
    fn first(&self, who: Who) -> Option<Who> {
        let holder = self.holder()?;
        (holder != who && self.admitted.borrow().contains_key(&holder)).then_some(holder)
    }

    /// The device accepts a medium command of `who` when `who` holds the reservation or the table holds no
    /// reservation.
    fn accepts(&self, who: Who) -> bool {
        let reservation = self.reservation.borrow();
        let mut holders = reservation.entries.iter().filter(|entry| entry.holder);
        holders.next().is_none_or(|held| held.pair == who.pair())
    }

    fn probe(&self) {
        let released = self.boots.get() > 0 && self.holder().is_none();
        for who in HOSTS {
            let Some(serving) = self.admitted.borrow().get(&who).copied() else {
                continue;
            };
            if !self.accepts(who) {
                continue;
            }
            if tenure(serving) < self.written.get() && released {
                let readmitted = Event::Readmitted {
                    who,
                    tenure: tenure(serving),
                };
                let mut events = self.events.borrow_mut();
                if !events.contains(&readmitted) {
                    events.push(readmitted);
                }
                continue;
            }
            if tenure(serving) < self.written.get() {
                self.fail(
                    "WRITES-RISE",
                    format!(
                        "{who:?} writes under {:?} after {:?}",
                        tenure(serving),
                        self.written.get()
                    ),
                );
            }
            self.written.set(self.written.get().max(tenure(serving)));
        }
    }

    /// When `who`'s attachment ends, the provider removes `who`'s registration, releasing the reservation if
    /// `who` held it.
    fn vanish(&self, who: Who) {
        let mut reservation = self.reservation.borrow_mut();
        let held = reservation
            .entries
            .iter()
            .any(|entry| entry.holder && entry.pair == who.pair());
        reservation.entries.retain(|entry| entry.pair != who.pair());
        if held {
            reservation.rtype = 0;
        }
    }

    fn boot(&self, who: Who) {
        let held = self.holder() == Some(who);
        self.withdraw(who);
        self.outgoing.borrow_mut().remove(&who);
        self.vanish(who);
        self.boots.set(self.boots.get() + 1);
        self.events.borrow_mut().push(Event::Booted { who, held });
    }

    fn admit(
        &self,
        who: Who,
        act: Act,
        done: restart::Restarted,
        (reported, first, outrun): (Option<Tenure>, Option<Who>, bool),
    ) {
        let target = done.session().target();
        let foreign = done.lineage() || matches!(act, Act::Takeover(_));
        let holds = self.holder() == Some(who);
        let minted = tenure(target);
        if self.minted.borrow().contains(&minted) {
            self.fail("ONE-TENURE-ONE-ADMISSION", format!("{act:?} at {minted:?}"));
        }
        if !holds && tenure(Target::of(&shard_now(&self.store))) <= minted {
            if outrun {
                self.events.borrow_mut().push(Event::Outrun(act));
            } else {
                self.fail("HOLDER-AT-BOUNDARY", format!("{act:?} at {minted:?}"));
            }
        }
        if foreign && reported != Some(minted) {
            self.fail(
                "RECORD-AT-REPORT-2",
                format!("{act:?} at {minted:?} over {reported:?}"),
            );
        }
        self.minted.borrow_mut().push(minted);
        self.admitted.borrow_mut().insert(who, target);
        self.sighted.borrow_mut().remove(&who);
        let (session, _, _, fencing, _, _) = done.into_parts();
        self.outgoing
            .borrow_mut()
            .insert(who, Outgoing::of(&session));
        self.fencings.borrow_mut().insert(who, fencing);
        self.events.borrow_mut().push(Event::Admitted {
            act,
            tenure: minted,
            holds,
            first,
        });
    }

    fn designate(&self, who: Who) {
        let mut client = self.client(None);
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let record = *read.value();
        let volume = volume_now(&self.store);
        let fence = client
            .read::<CoveragePage>(Key::Page(shard(), 0))
            .unwrap()
            .value()
            .fence;
        let served =
            fence >> 32 == record.generation.get() && crate::storage::Session::is_activated(fence);
        let admits = record.standby != Some(who.host())
            && volume.enrolled(who.host()).is_some()
            && crate::failover::reconcile::records_admit_standby(&record, &volume, who.host())
            && served;
        let event = if admits
            && client
                .designate(&read, Target::of(&record), who.host())
                .is_ok()
        {
            Event::Designated(who)
        } else {
            Event::Skipped(Act::Designate(who))
        };
        self.events.borrow_mut().push(event);
    }

    fn take_over(&self, who: Who, tick: Option<Rc<Tick>>, late: bool) {
        let act = match late {
            true => Act::TakeoverLate(who),
            false => Act::Takeover(who),
        };
        let first = self.first(who);
        self.admitted.borrow_mut().remove(&who);
        self.fencings.borrow_mut().remove(&who);
        let nominated = Target::of(&shard_now(&self.store));
        let mut client = self.client(tick.clone());
        let mut device = self.nvme(who, tick.clone());
        device.late = late.then(|| self.late.clone());
        let result =
            takeover_for(nominated, who.host()).run(&mut client, &who.local(), &mut device);
        if tick.is_some_and(|tick| tick.dead.get()) {
            return;
        }
        match result {
            Ok(done) => {
                let outrun = device.held && device.landings < self.landed.get();
                self.admit(who, act, done, (device.reported, first, outrun));
            }
            Err(refused) => {
                self.events.borrow_mut().push(Event::Refused {
                    act,
                    check: format!("{:?}", refused.check),
                    flip: false,
                    first,
                });
                self.unseated(act, device.deposed);
            }
        }
    }

    fn restart(&self, who: Who, tick: Option<Rc<Tick>>) {
        let act = Act::Restart(who);
        let first = self.first(who);
        self.admitted.borrow_mut().remove(&who);
        self.fencings.borrow_mut().remove(&who);
        let mut client = self.client(tick.clone());
        let mut device = self.nvme(who, tick.clone());
        let path = restart_tests::restart_of(shard(), holder_of(who.host()));
        let result = path.run(&mut client, &who.local(), &mut device);
        if tick.is_some_and(|tick| tick.dead.get()) {
            return;
        }
        match result {
            Ok(done) => {
                if device.acquired {
                    self.events.borrow_mut().push(Event::Acquired(who));
                }
                let outrun = device.held && device.landings < self.landed.get();
                self.admit(who, act, done, (device.reported, first, outrun));
            }
            Err(refused) => {
                self.events.borrow_mut().push(Event::Refused {
                    act,
                    check: format!("{:?}", refused.check),
                    flip: refused.flip.is_some(),
                    first,
                });
                self.unseated(act, device.deposed);
            }
        }
    }

    fn unseated(&self, act: Act, deposed: Option<Who>) {
        if let Some(holder) = deposed {
            self.events
                .borrow_mut()
                .push(Event::Unseated { act, holder });
        }
    }

    fn cover(&self, who: Who) {
        let serving = self.admitted.borrow().get(&who).copied();
        let fencing = self.fencings.borrow_mut().remove(&who);
        let (Some(serving), Some(mut fencing)) = (serving, fencing) else {
            self.events
                .borrow_mut()
                .push(Event::Skipped(Act::Cover(who)));
            return;
        };
        let key = [self.keys.get(); 32];
        self.keys.set(self.keys.get() + 1);
        let entry = (key, Interval::new(VERSION, VERSION).unwrap());
        let mut client = self.client(None);
        let mut outcome = Ok(Progress::Unresolved);
        for _ in 0..COVER_ROUNDS {
            outcome = fencing.cover_page(&mut client, &[entry]);
            if !matches!(outcome, Ok(Progress::Unresolved)) {
                break;
            }
        }
        let event = match outcome {
            Ok(progress) => {
                let acknowledged = progress == Progress::Done;
                if acknowledged {
                    self.acknowledged.borrow_mut().push((key, tenure(serving)));
                }
                self.fencings.borrow_mut().insert(who, fencing);
                Event::Covered {
                    who,
                    tenure: tenure(serving),
                    acknowledged,
                }
            }
            Err(_) => {
                self.admitted.borrow_mut().remove(&who);
                Event::CoverWithdrew(who)
            }
        };
        self.events.borrow_mut().push(event);
    }

    fn transfer(&self, who: Who) {
        let mut client = self.client(None);
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let outgoing = self.outgoing.borrow();
        let transferred = match (outgoing.get(&who), read.value().standby) {
            (Some(outgoing), Some(target))
                if self.admitted.borrow().contains_key(&who)
                    && volume_now(&self.store).enrolled(target).is_some() =>
            {
                client
                    .transfer(&StandbyGate::qualified(), &read, outgoing, target)
                    .is_ok()
            }
            _ => false,
        };
        self.events.borrow_mut().push(match transferred {
            true => Event::Transferred(who),
            false => Event::Skipped(Act::Transfer(who)),
        });
    }

    fn withdraw(&self, who: Who) {
        self.admitted.borrow_mut().remove(&who);
        self.fencings.borrow_mut().remove(&who);
        self.sighted.borrow_mut().remove(&who);
    }

    fn end(&self, who: Who, tick: Option<Rc<Tick>>) {
        let commits = Commits::default();
        let store = Cutting {
            inner: self.store.clone(),
            tick: tick.clone(),
            commits: Some(commits.clone()),
        };
        let client = Client::open(store, MemLog::default()).unwrap();
        let result = Reconciler::new(client).end_attach(
            &StandbyGate::qualified(),
            shard(),
            restart_tests::volume_id(),
            who.host(),
            who.seq(),
        );
        let committed = commits.borrow().first().copied();
        let event = match committed {
            Some((owner, standby)) => Event::Ended {
                who,
                role: if owner == who.host() {
                    Some("owner")
                } else if standby == Some(who.host()) {
                    Some("standby")
                } else {
                    None
                },
                witness: result.as_ref().ok().map(|ended| ended.named()),
            },
            None if tick.is_some_and(|tick| tick.dead.get()) => return,
            None => Event::EndUnwritten {
                who,
                refused: result.err().map(|refused| format!("{refused:?}")),
            },
        };
        self.events.borrow_mut().push(event);
    }

    fn reclaim(&self, who: Who) {
        let Some(serving) = self.admitted.borrow().get(&who).copied() else {
            self.events
                .borrow_mut()
                .push(Event::Skipped(Act::Reclaim(who)));
            return;
        };
        let bounds =
            crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
        let entries = self.reservation.borrow().entries.clone();
        let report = crate::failover::poll_tests::report_of(&entries);
        let volume = volume_now(&self.store);
        let named = shard_now(&self.store);
        let peers: Vec<Peer> = (HOSTS.into_iter().filter(|other| *other != who))
            .map(|other| Peer {
                host: other.host(),
                instance: instance_of(other.host()),
            })
            .collect();
        let listed = HOSTS.map(|host| instance_of(host.host()).as_str().to_owned());
        let reads = Reads {
            shard: Some(&named),
            volume: Some(&volume),
            listed: Some(&listed),
            peers: &peers,
        };
        let own = who.pair();
        let verdict = poll::poll(
            &holder_of(who.host()),
            serving,
            own,
            attachment_seq(own.key),
            Ok(&report),
            &reads,
            &bounds,
        );
        let label = match &verdict {
            Verdict::Continue => "continue",
            Verdict::Unobserved => "unobserved",
            Verdict::Deposed => "deposed",
            Verdict::Retire(_) => "retire",
            Verdict::Withdraw => "withdraw",
        };
        self.events.borrow_mut().push(Event::Polled {
            who,
            verdict: label,
        });
        if verdict != Verdict::Continue {
            if verdict != Verdict::Unobserved {
                self.withdraw(who);
            }
            return;
        }
        let reclaim = poll::reclaim(&report, &volume, &bounds);
        let outstanding = (self.late.borrow().iter())
            .any(|late| late.issuer == who && late.kind == LateKind::Ended);
        if let Some(key) = reclaim.preempt.filter(|_| !outstanding)
            && EndedPreempt::resolve(&report, &volume, key, own, &bounds).is_ok()
        {
            self.late.borrow_mut().push_back(Late {
                issuer: who,
                key,
                kind: LateKind::Ended,
            });
            self.events.borrow_mut().push(Event::Submitted {
                who,
                ended: HOSTS.into_iter().find(|host| host.pair().key == key),
            });
        }
        let ended: Vec<RecordedPair> = volume.ended_pairs().copied().collect();
        let seen = self.sighted.borrow_mut().insert(who, ended.clone());
        let seen = seen.unwrap_or_default();
        let dropped: Vec<Pair> = (reclaim.dropped.into_iter())
            .filter(|pair| (seen.iter()).any(|held| held.pair == *pair && ended.contains(held)))
            .collect();
        if dropped.is_empty() {
            return;
        }
        let session = crate::net::ownership::session_of(
            serving.generation.get() as u32,
            2 * serving.attempts,
        );
        let mut client = self.client(None);
        let read = client
            .read::<VolumeRecord>(Key::Volume(restart_tests::volume_id()))
            .unwrap();
        let committed = (read.value().dropped(&dropped, session))
            .is_some_and(|next| client.replace(&read, next).is_ok());
        self.events
            .borrow_mut()
            .push(Event::Dropped { who, committed });
    }

    fn land(&self) {
        let Some(late) = self.late.borrow_mut().pop_front() else {
            self.events.borrow_mut().push(Event::Skipped(Act::Land));
            return;
        };
        let before = self.holder();
        let mut device = self.nvme(late.issuer, None);
        device.exhid = Some(late.issuer.pair().exhid);
        let took = device.preempt_key(late.key).is_ok();
        let after = self.holder();
        if before != after {
            self.landed.set(self.landed.get() + 1);
        }
        let named = shard_now(&self.store).owner;
        self.events.borrow_mut().push(Event::Landed {
            kind: late.kind,
            issuer: late.issuer,
            took,
            moved: (before != after).then_some((before, after)),
            to_owner: after.is_some_and(|holder| holder.host() == named),
        });
        self.unseated(Act::Land, device.deposed);
    }

    fn carried(&self) {
        for (who, fencing) in self.fencings.borrow().iter() {
            let Some(serving) = self.admitted.borrow().get(who).copied() else {
                continue;
            };
            let Some(coverage) = fencing.coverage() else {
                continue;
            };
            for (key, by) in self.acknowledged.borrow().iter() {
                if *by < tenure(serving) && !coverage.covers(key, VERSION) {
                    self.fail(
                        "CARRY-FORWARD",
                        format!(
                            "{who:?} at {:?} lacks {by:?}'s key {}",
                            tenure(serving),
                            key[0]
                        ),
                    );
                }
            }
        }
    }

    fn run(&self, act: Act, tick: Option<Rc<Tick>>) {
        match act {
            Act::Designate(who) => self.designate(who),
            Act::Takeover(who) => self.take_over(who, tick, false),
            Act::TakeoverLate(who) => self.take_over(who, tick, true),
            Act::Restart(who) => self.restart(who, tick),
            Act::Cover(who) => self.cover(who),
            Act::Transfer(who) => self.transfer(who),
            Act::End(who) => self.end(who, tick),
            Act::Reclaim(who) => self.reclaim(who),
            Act::Land => self.land(),
            Act::Boot(who) => self.boot(who),
        }
        self.probe();
        self.carried();
    }
}

#[derive(Debug, Clone, Copy)]
enum Pre {
    Act(Act),
    Seize(Who),
}

struct Setup {
    name: &'static str,
    prelude: &'static [Pre],
    primaries: &'static [Act],
}

const SETUPS: [Setup; 3] = [
    Setup {
        name: "A serves and the record names C standby",
        prelude: &[],
        primaries: &[Act::Takeover(Who::C), Act::Restart(Who::A)],
    },
    Setup {
        name: "C's takeover write committed and C stopped before its first device command",
        prelude: &[Pre::Seize(Who::C)],
        primaries: &[Act::Restart(Who::C), Act::Restart(Who::A)],
    },
    Setup {
        name: "C serves after its takeover and the record names A standby",
        prelude: &[
            Pre::Act(Act::Takeover(Who::C)),
            Pre::Act(Act::Designate(Who::A)),
        ],
        primaries: &[Act::Takeover(Who::A), Act::Restart(Who::C)],
    },
];

impl World {
    fn prepared(setup: &Setup) -> Rc<Self> {
        let world = Self::new();
        for pre in setup.prelude {
            match *pre {
                Pre::Act(act) => world.run(act, None),
                Pre::Seize(who) => {
                    let mut client = world.client(None);
                    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                    client
                        .take_over(&read, Target::of(read.value()), who.host())
                        .unwrap();
                }
            }
        }
        world.events.borrow_mut().clear();
        world
    }
}

fn actor(act: Act) -> Who {
    match act {
        Act::Designate(who)
        | Act::Takeover(who)
        | Act::TakeoverLate(who)
        | Act::Restart(who)
        | Act::Cover(who)
        | Act::Transfer(who)
        | Act::End(who)
        | Act::Reclaim(who)
        | Act::Boot(who) => who,
        Act::Land => unreachable!("a landing has no actor"),
    }
}

fn kind(act: Act) -> &'static str {
    match act {
        Act::Takeover(_) | Act::TakeoverLate(_) => "takeover",
        Act::Restart(_) => "restart",
        Act::Designate(_)
        | Act::Cover(_)
        | Act::Transfer(_)
        | Act::End(_)
        | Act::Reclaim(_)
        | Act::Boot(_)
        | Act::Land => "other",
    }
}

#[derive(Default)]
struct Tally {
    unseated_runs: u64,
    runs: u64,
    rows: BTreeMap<(String, String), u64>,
    broken: Option<String>,
    /// `classes` counts each matching run once per class and stores the label and events of that class's first
    /// matching run.
    classes: BTreeMap<&'static str, (u64, String)>,
}

const FLIP: &str = "a sequence or a poll asked for a flip";
const END_ON_OWNER: &str = "an end committed on the host the record named owner";
const END_ON_STANDBY: &str = "an end committed on the host the record named standby";
const ENDED_MOVE: &str = "a landed ended-key preempt moved the reservation";
const TAKEOVER_MOVE: &str = "a landed takeover preempt moved the reservation";
const OUTRUN: &str =
    "a landing took the reservation between a sequence's last Report and its return";
const ENDED_MOVE_ASIDE: &str =
    "a landed ended-key preempt moved the reservation to a host the record did not name owner";
const BOOT_RELEASED: &str = "a boot of the holder's instance left nobody holding";
const READMITTED: &str = "the device accepted a medium command of a tenure below the highest written, with nobody holding";
const ACQUIRED: &str = "a restart acquired the reservation that nobody held";
const DARK: &str = "no tenure serves behind the settle rounds";
const SERVING: &str = "a tenure serves at the run's end";
const SETTLED: &str = "a tenure serves behind one settle round or more";

thread_local! {
    /// For a preempt of a key that no registrant carries, a world built with `ABSENT_SUCCEEDS` set returns
    /// `Ok(())`, and a world built with `ABSENT_SUCCEEDS` false returns `Err(Failed(Some(CONFLICT)))`.
    static ABSENT_SUCCEEDS: Cell<bool> = const { Cell::new(false) };
    static REACQUIRES: Cell<bool> = const { Cell::new(false) };
}

fn classes(events: &[Event]) -> Vec<&'static str> {
    let mut found = Vec::new();
    for event in events {
        let class = match event {
            Event::Refused { flip: true, .. }
            | Event::Polled {
                verdict: "retire", ..
            } => FLIP,
            Event::Ended {
                role: Some("owner"),
                ..
            } => END_ON_OWNER,
            Event::Ended {
                role: Some("standby"),
                ..
            } => END_ON_STANDBY,
            Event::Landed {
                kind: LateKind::Ended,
                moved: Some(_),
                to_owner: false,
                ..
            } => {
                if !found.contains(&ENDED_MOVE) {
                    found.push(ENDED_MOVE);
                }
                ENDED_MOVE_ASIDE
            }
            Event::Landed {
                kind: LateKind::Ended,
                moved: Some(_),
                ..
            } => ENDED_MOVE,
            Event::Landed {
                kind: LateKind::Takeover,
                moved: Some(_),
                ..
            } => TAKEOVER_MOVE,
            Event::Outrun(_) => OUTRUN,
            Event::Booted { held: true, .. } => BOOT_RELEASED,
            Event::Readmitted { .. } => READMITTED,
            Event::Acquired(_) => ACQUIRED,
            Event::Settled { serves: false, .. } => DARK,
            Event::Settled { rounds: 0, .. } => SERVING,
            Event::Settled { .. } => SETTLED,
            _ => continue,
        };
        if !found.contains(&class) {
            found.push(class);
        }
    }
    found
}

impl Tally {
    fn count(&mut self, event: &Event) {
        let (act, first, outcome) = match event {
            Event::Designated(_)
            | Event::Skipped(_)
            | Event::Covered { .. }
            | Event::CoverWithdrew(_)
            | Event::Outrun(_)
            | Event::Booted { .. }
            | Event::Readmitted { .. }
            | Event::Acquired(_)
            | Event::Settled { .. }
            | Event::Transferred(_) => return,
            Event::Ended { role, witness, .. } => {
                let outcome = format!("role at the commit {role:?}, witness named {witness:?}");
                *(self.rows)
                    .entry(("end committed".to_owned(), outcome))
                    .or_default() += 1;
                return;
            }
            Event::EndUnwritten { refused, .. } => {
                let outcome = format!("{refused:?}");
                *(self.rows)
                    .entry(("end with no write".to_owned(), outcome))
                    .or_default() += 1;
                return;
            }
            Event::Polled { verdict, .. } => {
                *(self.rows)
                    .entry(("owner poll".to_owned(), (*verdict).to_owned()))
                    .or_default() += 1;
                return;
            }
            Event::Submitted { .. } => {
                *(self.rows)
                    .entry(("reclaim".to_owned(), "preempt submitted".to_owned()))
                    .or_default() += 1;
                return;
            }
            Event::Dropped { committed, .. } => {
                let outcome = format!("pair drop committed {committed}");
                *(self.rows)
                    .entry(("reclaim".to_owned(), outcome))
                    .or_default() += 1;
                return;
            }
            Event::Landed {
                kind, took, moved, ..
            } => {
                let outcome = format!("{kind:?}, took {took}, moved {}", moved.is_some());
                *(self.rows)
                    .entry(("landing".to_owned(), outcome))
                    .or_default() += 1;
                return;
            }
            Event::Unseated { act, .. } => {
                let row = ("a preempt unseated the tenure the record named", act);
                *self
                    .rows
                    .entry((row.0.to_owned(), format!("{:?}", kind(*row.1))))
                    .or_default() += 1;
                return;
            }
            Event::Admitted {
                act, holds, first, ..
            } => (act, first, format!("admitted, holds: {holds}")),
            Event::Refused {
                act,
                check,
                flip,
                first,
            } => (act, first, format!("refused {check}, flip: {flip}")),
        };
        let path = kind(*act);
        let beside = if first.is_some() {
            "beside a serving holder"
        } else {
            "with no serving holder"
        };
        *self
            .rows
            .entry((format!("{path} {beside}"), outcome))
            .or_default() += 1;
    }
}

impl Tally {
    fn take(&mut self, world: &World, label: impl FnOnce() -> String) {
        self.runs += 1;
        let events = world.events.borrow();
        self.unseated_runs += u64::from(
            events
                .iter()
                .any(|event| matches!(event, Event::Unseated { .. })),
        );
        for event in events.iter() {
            self.count(event);
        }
        let found = classes(&events);
        if !found.is_empty() || world.broken.borrow().is_some() {
            let label = label();
            for class in found {
                let entry = self.classes.entry(class).or_default();
                entry.0 += 1;
                if entry.1.is_empty() {
                    entry.1 = format!("{label}; events {events:?}");
                }
            }
            if let Some(broken) = world.broken.borrow().as_ref() {
                self.broken
                    .get_or_insert_with(|| format!("{label}: {broken}"));
            }
        }
    }

    fn merge(&mut self, other: Self) {
        self.runs += other.runs;
        self.unseated_runs += other.unseated_runs;
        for (row, count) in other.rows {
            *self.rows.entry(row).or_default() += count;
        }
        for (class, (count, first)) in other.classes {
            let entry = self.classes.entry(class).or_default();
            entry.0 += count;
            if entry.1.is_empty() {
                entry.1 = first;
            }
        }
        if self.broken.is_none() {
            self.broken = other.broken;
        }
    }
}

fn alphabet(paused: &[Who]) -> Vec<Act> {
    let mut alphabet = Vec::new();
    for who in HOSTS {
        alphabet.extend([Act::Designate(who), Act::Cover(who), Act::Transfer(who)]);
        if !paused.contains(&who) {
            alphabet.extend([Act::Takeover(who), Act::Restart(who)]);
        }
    }
    alphabet
}

fn sequences(alphabet: &[Act], longest: usize) -> Vec<Vec<Act>> {
    let mut all = vec![Vec::new()];
    let mut last = all.clone();
    for _ in 0..longest {
        let mut next = Vec::new();
        for race in &last {
            for act in alphabet {
                let mut longer = race.clone();
                longer.push(*act);
                next.push(longer);
            }
        }
        all.extend(next.iter().cloned());
        last = next;
    }
    all
}

fn steps(setup: &Setup, primary: Act) -> usize {
    let world = World::prepared(setup);
    let tick = Tick::new(usize::MAX, None, Mode::Resume);
    world.run(primary, Some(tick.clone()));
    tick.seen.get()
}

impl World {
    /// Runs `steps` and returns whether each paused step stopped before its sequence ended.
    fn race(self: &Rc<Self>, steps: &[Step]) -> bool {
        let mut stopped = true;
        for step in steps {
            match step {
                Step::Plain(act) => self.run(*act, None),
                Step::Paused(act, cut, inner) => {
                    let (racing, inner) = (self.clone(), inner.clone());
                    let race = Box::new(move || {
                        for act in inner {
                            racing.run(act, None);
                        }
                    });
                    let tick = Tick::new(*cut, Some(race), Mode::Resume);
                    self.run(*act, Some(tick.clone()));
                    stopped &= tick.seen.get() > *cut;
                    tick.fire();
                }
            }
        }
        stopped
    }
}

/// The world after one run and whether every paused step of `race` stopped inside its sequence; `None` for a
/// [`Mode::LostReply`] run whose cut is a read or a device command.
fn play(
    setup: &Setup,
    primary: Act,
    (cut, mode): (usize, Mode),
    race: &[Step],
) -> Option<(Rc<World>, bool)> {
    let world = World::prepared(setup);
    let stopped = Rc::new(Cell::new(true));
    let (racing, steps, inside) = (world.clone(), race.to_vec(), stopped.clone());
    let race = Box::new(move || inside.set(racing.race(&steps)));
    let tick = Tick::new(cut, Some(race), mode);
    world.run(primary, Some(tick.clone()));
    tick.fire();
    if mode == Mode::LostReply {
        if !tick.lost.get() {
            return None;
        }
        let rerun = match primary {
            Act::End(_) => primary,
            _ => Act::Restart(actor(primary)),
        };
        world.run(rerun, None);
    }
    for who in HOSTS {
        world.run(Act::Cover(who), None);
    }
    Some((world, stopped.get()))
}

fn sweep_of(setup: &Setup, primary: Act, longest: usize) -> Tally {
    sweep_over(setup, primary, longest, alphabet, false)
}

fn wide(paused: &[Who]) -> Vec<Act> {
    let mut wide = alphabet(paused);
    for who in HOSTS {
        wide.extend([Act::End(who), Act::Reclaim(who)]);
        if !paused.contains(&who) {
            wide.push(Act::TakeoverLate(who));
        }
    }
    wide.push(Act::Land);
    wide
}

fn wide_sweep_of(setup: &Setup, primary: Act, longest: usize) -> Tally {
    sweep_over(setup, primary, longest, wide, true)
}

fn sweep_over(
    setup: &Setup,
    primary: Act,
    longest: usize,
    acts: fn(&[Who]) -> Vec<Act>,
    polled: bool,
) -> Tally {
    let mut tally = Tally::default();
    let last = steps(setup, primary);
    for cut in 0..=last {
        for mode in [Mode::Resume, Mode::Crash, Mode::LostReply] {
            if mode != Mode::Resume && cut == last {
                continue;
            }
            let paused = match (mode, primary) {
                (Mode::Crash, _) | (_, Act::End(_)) => Vec::new(),
                (Mode::Resume | Mode::LostReply, _) => vec![actor(primary)],
            };
            for race in sequences(&acts(&paused), longest) {
                let steps: Vec<Step> = race.iter().copied().map(Step::Plain).collect();
                let Some((world, _)) = play(setup, primary, (cut, mode), &steps) else {
                    break;
                };
                if polled {
                    for who in HOSTS {
                        world.run(Act::Reclaim(who), None);
                    }
                }
                tally.take(&world, || {
                    format!(
                        "{}: {primary:?} cut {cut} {mode:?} race {race:?}",
                        setup.name
                    )
                });
            }
        }
    }
    tally
}

fn deep_of(setup: &Setup, primary: Act, longest: usize) -> Tally {
    let mut tally = Tally::default();
    let host = actor(primary);
    let last = steps(setup, primary);
    let designations = HOSTS.map(|who| Some(Act::Designate(who)));
    for cut in 0..=last {
        for before in [None].into_iter().chain(designations) {
            for second in HOSTS.into_iter().filter(|who| *who != host) {
                for paused in [Act::Takeover(second), Act::Restart(second)] {
                    for inner in sequences(&alphabet(&[host, second]), longest) {
                        if inner.is_empty() {
                            continue;
                        }
                        for at in 0.. {
                            let mut race: Vec<Step> = before.into_iter().map(Step::Plain).collect();
                            race.push(Step::Paused(paused, at, inner.clone()));
                            let (world, stopped) =
                                play(setup, primary, (cut, Mode::Resume), &race).unwrap();
                            tally.take(&world, || {
                                format!("{}: {primary:?} cut {cut} race {race:?}", setup.name)
                            });
                            if !stopped {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    tally
}

fn on_threads(one: fn(&Setup, Act, usize) -> Tally, longest: usize) -> Tally {
    let mut tally = Tally::default();
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        for setup in &SETUPS {
            for &primary in setup.primaries {
                running.push(scope.spawn(move || one(setup, primary, longest)));
            }
        }
        for thread in running {
            tally.merge(thread.join().unwrap());
        }
    });
    tally
}

fn matrix(tally: &Tally) -> String {
    let mut table = format!(
        "runs: {}\nruns in which a preempt unseated the tenure the record named: {}\n",
        tally.runs, tally.unseated_runs
    );
    for ((path, outcome), count) in &tally.rows {
        table.push_str(&format!("{path} | {outcome} | {count}\n"));
    }
    for (class, (count, first)) in &tally.classes {
        table.push_str(&format!("CLASS {class} | {count} runs | first: {first}\n"));
    }
    table
}

#[test]
fn two_owners_of_one_retained_volume_keep_the_sweep_rules() {
    let tally = on_threads(sweep_of, RACE_LEN);
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert!(tally.runs > 50_000, "runs: {}", tally.runs);
    for path in ["takeover", "restart"] {
        let refused = tally.rows.iter().any(|((row, outcome), _)| {
            row.starts_with(path)
                && row.ends_with("beside a serving holder")
                && outcome.starts_with("refused")
        });
        assert!(refused, "{path}");
    }
}

#[test]
fn two_paused_sequences_keep_the_sweep_rules() {
    let tally = on_threads(deep_of, DEEP_LEN);
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
}

/// The sweep detects a rule violation when the lineage arm relies on its earlier shard read.
#[test]
fn control_a_lineage_arm_with_no_final_reread_breaks_a_sweep_rule() {
    let plant = restart_tests::Plant::NoFinalReread;
    let swept = || sweep_of(&SETUPS[1], Act::Restart(Who::C), RACE_LEN);
    let tally = restart_tests::with_plant(plant, swept);
    println!("{:?}", tally.broken);
    let broken = tally.broken.expect("the plant breaks a rule");
    assert!(broken.contains("RECORD-AT-REPORT-2"), "{broken}");
}

#[test]
fn a_released_reservation_readmits_the_preempted_predecessor_until_its_next_report() {
    use crate::failover::attachments::Peer;
    use crate::failover::poll::{Reads, Verdict, poll};
    use crate::failover::takeover::tests::instance_of;

    let world = World::new();
    let predecessor = world.admitted.borrow()[&Who::A];
    world.run(Act::Takeover(Who::C), None);
    world.run(Act::Cover(Who::C), None);
    let successor = world.admitted.borrow()[&Who::C];
    assert!(tenure(successor) > tenure(predecessor));
    assert!(world.accepts(Who::C) && !world.accepts(Who::A));
    assert_eq!(*world.broken.borrow(), None);
    let (key, by) = world.acknowledged.borrow()[0];
    assert_eq!(by, tenure(successor));

    world.vanish(Who::C);
    assert!(world.accepts(Who::A), "no reservation stands");
    let fencings = world.fencings.borrow();
    let stale = fencings[&Who::A].coverage().unwrap();
    assert!(!stale.covers(&key, VERSION), "the successor's INVALIDATE");
    drop(fencings);
    world.probe();
    let broken = world.broken.borrow().clone().expect("both tenures wrote");
    assert!(broken.starts_with("WRITES-RISE"), "{broken}");

    let entries = world.reservation.borrow().entries.clone();
    let report = crate::failover::poll_tests::report_of(&entries);
    let peers = [Who::B, Who::C].map(|who| Peer {
        host: who.host(),
        instance: instance_of(who.host()),
    });
    let listed = HOSTS.map(|who| instance_of(who.host()).as_str().to_owned());
    let unread = Reads {
        shard: None,
        volume: None,
        listed: Some(&listed),
        peers: &peers,
    };
    let verdict = poll(
        &holder_of(Who::A.host()),
        predecessor,
        Who::A.pair(),
        crate::failover::records::attachment_seq(Who::A.pair().key),
        Ok(&report),
        &unread,
        &crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits()),
    );
    println!("{verdict:?}");
    assert!(
        matches!(
            verdict,
            Verdict::Retire(_) | Verdict::Deposed | Verdict::Withdraw
        ),
        "{verdict:?}"
    );
}

const ENDS: [Setup; 4] = [
    Setup {
        name: "A serves and the record names C standby",
        prelude: &[],
        primaries: &[Act::End(Who::A), Act::End(Who::B), Act::End(Who::C)],
    },
    Setup {
        name: "C's takeover write committed and C stopped before its first device command",
        prelude: &[Pre::Seize(Who::C)],
        primaries: &[Act::End(Who::A), Act::End(Who::B), Act::End(Who::C)],
    },
    Setup {
        name: "C serves after its takeover and the record names A standby",
        prelude: &[
            Pre::Act(Act::Takeover(Who::C)),
            Pre::Act(Act::Designate(Who::A)),
        ],
        primaries: &[Act::End(Who::A), Act::End(Who::B), Act::End(Who::C)],
    },
    Setup {
        name: "C serves after its takeover and the record names no standby",
        prelude: &[Pre::Act(Act::Takeover(Who::C))],
        primaries: &[Act::End(Who::A), Act::End(Who::B), Act::End(Who::C)],
    },
];

const RECIPE: [Act; 9] = [
    Act::TakeoverLate(Who::C),
    Act::Reclaim(Who::A),
    Act::Designate(Who::A),
    Act::Takeover(Who::A),
    Act::Restart(Who::A),
    Act::End(Who::C),
    Act::Reclaim(Who::A),
    Act::Land,
    Act::Reclaim(Who::A),
];

const OUTSTANDING: [Setup; 2] = [
    Setup {
        name: "A serves with its preempt of C's ended key outstanding beside C's takeover preempt",
        prelude: &[
            Pre::Act(Act::TakeoverLate(Who::C)),
            Pre::Act(Act::Reclaim(Who::A)),
            Pre::Act(Act::Designate(Who::A)),
            Pre::Act(Act::Takeover(Who::A)),
            Pre::Act(Act::Restart(Who::A)),
            Pre::Act(Act::End(Who::C)),
            Pre::Act(Act::Reclaim(Who::A)),
        ],
        primaries: &[
            Act::Restart(Who::A),
            Act::Takeover(Who::B),
            Act::Restart(Who::C),
        ],
    },
    Setup {
        name: "C's takeover preempt landed and A withdrew with its preempt of C's ended key outstanding",
        prelude: &[
            Pre::Act(Act::TakeoverLate(Who::C)),
            Pre::Act(Act::Reclaim(Who::A)),
            Pre::Act(Act::Designate(Who::A)),
            Pre::Act(Act::Takeover(Who::A)),
            Pre::Act(Act::Restart(Who::A)),
            Pre::Act(Act::End(Who::C)),
            Pre::Act(Act::Reclaim(Who::A)),
            Pre::Act(Act::Land),
            Pre::Act(Act::Reclaim(Who::A)),
        ],
        primaries: &[
            Act::Restart(Who::A),
            Act::Takeover(Who::B),
            Act::Restart(Who::C),
        ],
    },
];

const WIDE_LEN: usize = 2;

fn threads_over(setups: &'static [Setup], absent_succeeds: bool) -> Tally {
    let mut tally = Tally::default();
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        for setup in setups {
            for &primary in setup.primaries {
                running.push(scope.spawn(move || {
                    ABSENT_SUCCEEDS.with(|answer| answer.set(absent_succeeds));
                    wide_sweep_of(setup, primary, WIDE_LEN)
                }));
            }
        }
        for thread in running {
            tally.merge(thread.join().unwrap());
        }
    });
    tally
}

fn runs_of(tally: &Tally, class: &str) -> u64 {
    tally.classes.get(class).map_or(0, |(runs, _)| *runs)
}

#[test]
fn the_reclaim_steps_keep_the_sweep_rules_beside_each_successor_path() {
    let tally = threads_over(&SETUPS, false);
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(runs_of(&tally, FLIP), 0);
    assert!(tally.runs > 100_000, "runs: {}", tally.runs);
    let refused = tally.rows.iter().any(|((row, outcome), _)| {
        row.starts_with("restart") && outcome == "refused Local(Ended), flip: false"
    });
    assert!(refused, "a restart of an ended host");
}

#[test]
fn an_end_stopped_at_each_store_request_keeps_the_sweep_rules() {
    let tally = threads_over(&ENDS, false);
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(runs_of(&tally, FLIP), 0);
    assert!(tally.runs > 50_000, "runs: {}", tally.runs);
    for class in [END_ON_OWNER, END_ON_STANDBY] {
        assert!(runs_of(&tally, class) > 0, "{class}");
    }
}

#[test]
fn an_outstanding_ended_key_preempt_keeps_the_sweep_rules_under_each_device_answer() {
    for absent_succeeds in [false, true] {
        let tally = threads_over(&OUTSTANDING, absent_succeeds);
        println!("{}", matrix(&tally));
        assert_eq!(tally.broken, None, "{absent_succeeds}");
        assert_eq!(runs_of(&tally, FLIP), 0, "{absent_succeeds}");
        assert!(tally.runs > 50_000, "runs: {}", tally.runs);
        for class in [ENDED_MOVE, OUTRUN] {
            assert!(runs_of(&tally, class) > 0, "{class} {absent_succeeds}");
        }
    }
}

fn told(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            Event::Designated(who) => format!("{who:?} designated"),
            Event::Refused {
                act, check, flip, ..
            } => format!("{act:?} refused {check}, flip {flip}"),
            Event::Admitted {
                act, tenure, holds, ..
            } => format!("{act:?} admitted at E {}, holds {holds}", tenure.1),
            Event::Polled { who, verdict } => format!("poll of {who:?}: {verdict}"),
            Event::Ended { who, role, .. } => format!("end of {who:?} committed, role {role:?}"),
            Event::Submitted { who, ended } => format!("{who:?} submits the preempt of {ended:?}"),
            Event::Landed {
                kind,
                issuer,
                took,
                moved,
                to_owner,
            } => format!(
                "{kind:?} preempt of {issuer:?} lands, took {took}, moved {moved:?}, to the owner {}",
                moved.is_some() && *to_owner
            ),
            Event::Unseated { holder, .. } => format!("{holder:?} unseated"),
            other => format!("{other:?}"),
        })
        .collect()
}

impl World {
    fn recipe(absent_succeeds: bool) -> Rc<Self> {
        ABSENT_SUCCEEDS.with(|answer| answer.set(absent_succeeds));
        let world = Self::new();
        world.events.borrow_mut().clear();
        for act in RECIPE {
            world.run(act, None);
        }
        world
    }

    fn told_since(&self, from: usize) -> Vec<String> {
        told(&self.events.borrow()[from..])
    }

    fn stopped(self: &Rc<Self>, primary: Act, cut: usize, race: &[Act]) -> Vec<String> {
        let from = self.events.borrow().len();
        let (racing, race) = (self.clone(), race.to_vec());
        let race = Box::new(move || {
            for act in race {
                racing.run(act, None);
            }
        });
        let tick = Tick::new(cut, Some(race), Mode::Resume);
        self.run(primary, Some(tick.clone()));
        tick.fire();
        self.told_since(from)
    }
}

const MOVED: &str =
    "Ended preempt of A lands, took true, moved Some((Some(C), Some(A))), to the owner true";

#[test]
fn a_late_ended_key_preempt_moves_the_reservation_behind_a_lineage_restart_s_register() {
    for absent_succeeds in [false, true] {
        let world = World::recipe(absent_succeeds);
        assert_eq!(
            world.told_since(0),
            [
                "TakeoverLate(C) refused Preempt(Failed(None)), flip false",
                "poll of A: deposed",
                "A designated",
                "Takeover(A) refused Holder(Own), flip false",
                "Restart(A) admitted at E 8, holds true",
                "end of C committed, role None",
                "poll of A: continue",
                "A submits the preempt of Some(C)",
                "Takeover preempt of C lands, took true, moved Some((Some(A), Some(C))), to the owner false",
                "A unseated",
                "poll of A: withdraw",
            ]
        );
        assert_eq!(world.holder(), Some(Who::C));
        assert_eq!(shard_now(&world.store).owner, Who::A.host());
        let count = Tick::new(usize::MAX, None, Mode::Resume);
        world.run(Act::Restart(Who::A), Some(count.clone()));
        let last = count.seen.get();
        let admitted = "Restart(A) admitted at E 9, holds true";
        let behind = match absent_succeeds {
            true => admitted,
            false => "Restart(A) refused Lineage(Preempt(Failed(Some(Nvme(262))))), flip false",
        };
        let mut moved = Vec::new();
        for cut in 0..=last {
            let world = World::recipe(absent_succeeds);
            let told = world.stopped(Act::Restart(Who::A), cut, &[Act::Land]);
            assert_eq!(told.len(), 2, "{cut} {told:?}");
            if told[0] == MOVED {
                moved.push(cut);
                assert_eq!(told[1], behind, "{cut}");
            } else {
                let landing = if cut == last { &told[1] } else { &told[0] };
                assert!(landing.contains("moved None"), "{cut} {told:?}");
                assert!(told.iter().any(|line| line == admitted), "{cut} {told:?}");
            }
            assert_eq!(world.holder(), Some(Who::A), "{cut}");
            let from = world.events.borrow().len();
            world.run(Act::Restart(Who::A), None);
            assert_eq!(
                world.told_since(from),
                ["Restart(A) admitted at E 10, holds true"],
                "{cut}"
            );
            assert_eq!(world.serves(None), Some(Who::A), "{cut}");
            assert_eq!(*world.broken.borrow(), None, "{cut}");
        }
        assert_eq!((last, moved), (20, vec![10, 11, 12]), "{absent_succeeds}");
    }
}

#[test]
fn a_late_ended_key_preempt_moves_the_reservation_to_a_host_a_takeover_write_displaced() {
    let world = World::recipe(false);
    let race = [Act::Designate(Who::B), Act::TakeoverLate(Who::B), Act::Land];
    assert_eq!(
        world.stopped(Act::Restart(Who::A), 10, &race),
        [
            "B designated",
            "TakeoverLate(B) refused Preempt(Failed(None)), flip false",
            "Ended preempt of A lands, took true, moved Some((Some(C), Some(A))), to the owner false",
            "Restart(A) refused Lineage(Superseded), flip false",
        ]
    );
    assert_eq!(world.holder(), Some(Who::A));
    assert_eq!(shard_now(&world.store).owner, Who::B.host());
    assert_eq!(world.serves(None), None);
    let from = world.events.borrow().len();
    world.run(Act::Land, None);
    world.run(Act::Restart(Who::B), None);
    let told = world.told_since(from);
    assert_eq!(
        told[0],
        "Takeover preempt of B lands, took false, moved None, to the owner false"
    );
    assert!(
        told[1].starts_with("Restart(B) admitted") && told[1].ends_with("holds true"),
        "{told:?}"
    );
    assert_eq!(world.serves(None), Some(Who::B));
    assert_eq!(*world.broken.borrow(), None);
}

impl World {
    fn serves(&self, dead: Option<Who>) -> Option<Who> {
        let named = shard_now(&self.store);
        let volume = volume_now(&self.store);
        HOSTS.into_iter().find(|who| {
            Some(*who) != dead
                && named.owner == who.host()
                && self.holder() == Some(*who)
                && !volume.ended(who.host())
                && (self.admitted.borrow().get(who))
                    .is_some_and(|serving| tenure(*serving) == tenure(Target::of(&named)))
        })
    }

    fn answer(&self, act: Act) -> String {
        let before = Target::of(&shard_now(&self.store));
        let from = self.events.borrow().len();
        self.run(act, None);
        let wrote = match Target::of(&shard_now(&self.store)) == before {
            true => "with no shard write",
            false => "behind its shard write",
        };
        format!("{} {wrote}", self.told_since(from).join("; "))
    }
}

type Ways = BTreeMap<(&'static str, String), (u64, String)>;

const WAY_LEN: usize = 4;

fn ways_back_of(setup: &Setup, primary: Act) -> Ways {
    let mut ways = Ways::new();
    let last = steps(setup, primary);
    let steps_of = |dead: Option<Who>| -> Vec<Act> {
        (HOSTS.into_iter().filter(|who| Some(*who) != dead))
            .flat_map(|who| {
                [
                    Act::Designate(who),
                    Act::Takeover(who),
                    Act::Restart(who),
                    Act::Reclaim(who),
                ]
            })
            .collect()
    };
    for cut in 0..=last {
        for race in sequences(&wide(&[]), 2) {
            let steps: Vec<Step> = race.iter().copied().map(Step::Plain).collect();
            let replay = |dead: Option<Who>| {
                let (world, _) = play(setup, primary, (cut, Mode::Resume), &steps).unwrap();
                if let Some(dead) = dead {
                    world.withdraw(dead);
                }
                world
            };
            let world = replay(None);
            let ended = world.events.borrow().iter().find_map(|event| match event {
                Event::Ended {
                    who,
                    role: Some(role),
                    ..
                } => Some((*who, *role)),
                _ => None,
            });
            let Some((who, role)) = ended else {
                continue;
            };
            let named = shard_now(&world.store);
            let volume = volume_now(&world.store);
            let owner = HOSTS.into_iter().find(|host| host.host() == named.owner);
            let dead = (role == "standby").then_some(owner).flatten();
            let live = (HOSTS.into_iter())
                .filter(|host| Some(*host) != dead && volume.live(host.host()).is_some())
                .count();
            let mut rows = vec![
                format!("its restart: {}", replay(dead).answer(Act::Restart(who))),
                format!("its takeover: {}", replay(dead).answer(Act::Takeover(who))),
            ];
            let mut found = match live {
                0 => Some("every attach beside the lost owner's is ended".to_owned()),
                _ => None,
            };
            for way in sequences(&steps_of(dead), WAY_LEN) {
                if found.is_some() {
                    break;
                }
                let world = replay(dead);
                for act in &way {
                    world.run(*act, None);
                }
                if let Some(broken) = world.broken.borrow().as_ref() {
                    found = Some(format!("a rule broke behind {way:?}: {broken}"));
                } else if world.serves(dead).is_some() {
                    found = Some(format!("a tenure serves behind {} steps", way.len()));
                    rows.push(format!("the first way: {way:?}"));
                }
            }
            rows.push(match found {
                Some(found) => format!("search: {found}"),
                None => format!("search: no tenure serves within {WAY_LEN} steps"),
            });
            let label = format!("{}: {primary:?} cut {cut} race {race:?}", setup.name);
            for row in rows {
                let entry = ways.entry((role, row)).or_default();
                entry.0 += 1;
                if entry.1.is_empty() {
                    entry.1 = label.clone();
                }
            }
        }
    }
    ways
}

#[test]
fn an_end_on_a_named_host_refuses_that_host_and_leaves_a_way_back_through_another() {
    let mut ways = Ways::new();
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        for setup in &ENDS {
            for &primary in setup.primaries {
                running.push(scope.spawn(move || ways_back_of(setup, primary)));
            }
        }
        for thread in running {
            for (row, (count, first)) in thread.join().unwrap() {
                let entry = ways.entry(row).or_default();
                entry.0 += count;
                if entry.1.is_empty() {
                    entry.1 = first;
                }
            }
        }
    });
    for ((role, row), (count, first)) in &ways {
        println!("WAY {role} | {row} | {count} | first: {first}");
    }
    let count = |role: &str, starts: &str, holds: &str| -> u64 {
        (ways.iter())
            .filter(|((of, row), _)| *of == role && row.starts_with(starts) && row.contains(holds))
            .map(|(_, (count, _))| *count)
            .sum()
    };
    let refused = "refused Local(Ended), flip false with no shard write";
    let owners = count("owner", "its restart:", "");
    let standbys = count("standby", "its takeover:", "");
    assert!(owners > 0 && standbys > 0, "{owners} {standbys}");
    assert_eq!(count("owner", "its restart:", refused), owners);
    assert_eq!(count("standby", "its takeover:", refused), standbys);
    assert_eq!(
        count("owner", "search: a tenure serves behind 2 steps", ""),
        owners
    );
    let served = count("standby", "search: a tenure serves behind", "");
    let closed = count(
        "standby",
        "search: every attach beside the lost owner's is ended",
        "",
    );
    assert_eq!(served + closed, standbys);
    assert!(closed > 0, "{closed}");
}

const BOOTS: [Setup; 6] = [
    Setup {
        name: "A serves and the record names C standby",
        prelude: &[],
        primaries: &[Act::Takeover(Who::C), Act::Restart(Who::A)],
    },
    Setup {
        name: "A's instance booted behind its tenure and the record names A owner and C standby",
        prelude: &[Pre::Act(Act::Boot(Who::A))],
        primaries: &[Act::Restart(Who::A), Act::Takeover(Who::C)],
    },
    Setup {
        name: "C's takeover write committed, C stopped before its first device command and A's instance booted",
        prelude: &[Pre::Seize(Who::C), Pre::Act(Act::Boot(Who::A))],
        primaries: &[Act::Restart(Who::C), Act::Restart(Who::A)],
    },
    Setup {
        name: "C serves after its takeover and the record names A standby",
        prelude: &[
            Pre::Act(Act::Takeover(Who::C)),
            Pre::Act(Act::Designate(Who::A)),
        ],
        primaries: &[Act::Takeover(Who::A), Act::Restart(Who::C)],
    },
    Setup {
        name: "C's instance booted behind its tenure, the record names A standby and A took no poll",
        prelude: &[
            Pre::Act(Act::Takeover(Who::C)),
            Pre::Act(Act::Designate(Who::A)),
            Pre::Act(Act::Boot(Who::C)),
        ],
        primaries: &[Act::Restart(Who::C), Act::Takeover(Who::A)],
    },
    Setup {
        name: "C's instance booted behind its tenure, the record names A standby and A's poll withdrew it",
        prelude: &[
            Pre::Act(Act::Takeover(Who::C)),
            Pre::Act(Act::Designate(Who::A)),
            Pre::Act(Act::Reclaim(Who::A)),
            Pre::Act(Act::Boot(Who::C)),
        ],
        primaries: &[Act::Restart(Who::C), Act::Takeover(Who::A)],
    },
];

const SETTLE_ROUNDS: usize = 3;
const BOOT_LEN: usize = 2;

fn booting(paused: &[Who]) -> Vec<Act> {
    let mut acts = alphabet(paused);
    for who in HOSTS {
        acts.push(Act::Reclaim(who));
        if !paused.contains(&who) {
            acts.push(Act::Boot(who));
        }
    }
    acts
}

fn wide_booting(paused: &[Who]) -> Vec<Act> {
    let mut acts = wide(paused);
    for who in HOSTS {
        if !paused.contains(&who) {
            acts.push(Act::Boot(who));
        }
    }
    acts
}

impl World {
    fn named(&self, role: fn(&ShardRecord) -> Option<Host>) -> Option<Who> {
        let host = role(&shard_now(&self.store))?;
        HOSTS.into_iter().find(|who| who.host() == host)
    }

    /// Lands each outstanding command, then runs up to [`SETTLE_ROUNDS`] rounds: each host's poll, the restart of
    /// the host the record names owner, a designation where the record names no standby, and the named standby's
    /// takeover. A round starts only while no tenure serves.
    fn settle(&self) {
        while !self.late.borrow().is_empty() {
            self.run(Act::Land, None);
        }
        let mut rounds = 0;
        while self.serves(None).is_none() && rounds < SETTLE_ROUNDS {
            rounds += 1;
            for who in HOSTS {
                self.run(Act::Reclaim(who), None);
            }
            if let Some(owner) = self.named(|record| Some(record.owner)) {
                self.run(Act::Restart(owner), None);
            }
            if self.serves(None).is_some() {
                break;
            }
            for who in HOSTS {
                if self.named(|record| record.standby).is_none() {
                    self.run(Act::Designate(who), None);
                }
            }
            if let Some(standby) = self.named(|record| record.standby) {
                self.run(Act::Takeover(standby), None);
            }
        }
        let serves = self.serves(None).is_some();
        self.events
            .borrow_mut()
            .push(Event::Settled { serves, rounds });
    }
}

type Acts = fn(&[Who]) -> Vec<Act>;

fn boot_sweep_of(setup: &Setup, primary: Act, (acts, longest): (Acts, usize)) -> Tally {
    let mut tally = Tally::default();
    let last = steps(setup, primary);
    for cut in 0..=last {
        for mode in [Mode::Resume, Mode::Crash, Mode::LostReply] {
            if mode != Mode::Resume && cut == last {
                continue;
            }
            let paused = match mode {
                Mode::Crash => Vec::new(),
                Mode::Resume | Mode::LostReply => vec![actor(primary)],
            };
            for race in sequences(&acts(&paused), longest) {
                let steps: Vec<Step> = race.iter().copied().map(Step::Plain).collect();
                let Some((world, _)) = play(setup, primary, (cut, mode), &steps) else {
                    break;
                };
                world.settle();
                tally.take(&world, || {
                    format!(
                        "{}: {primary:?} cut {cut} {mode:?} race {race:?}",
                        setup.name
                    )
                });
            }
        }
    }
    tally
}

/// The primary stops before each of its requests, a second host's sequence runs to each of its own requests,
/// the steps of `inner` run there, and both sequences resume.
fn deep_boot_sweep_of(setup: &Setup, primary: Act, (acts, longest): (Acts, usize)) -> Tally {
    let mut tally = Tally::default();
    let host = actor(primary);
    let last = steps(setup, primary);
    for cut in 0..=last {
        for second in HOSTS.into_iter().filter(|who| *who != host) {
            for before in [None, Some(Act::Designate(second))] {
                for paused in [Act::Takeover(second), Act::Restart(second)] {
                    for inner in sequences(&acts(&[host, second]), longest) {
                        for at in 0.. {
                            let mut race: Vec<Step> = before.into_iter().map(Step::Plain).collect();
                            race.push(Step::Paused(paused, at, inner.clone()));
                            let (world, stopped) =
                                play(setup, primary, (cut, Mode::Resume), &race).unwrap();
                            world.settle();
                            tally.take(&world, || {
                                format!("{}: {primary:?} cut {cut} race {race:?}", setup.name)
                            });
                            if !stopped {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }
    tally
}

type Sweep = fn(&Setup, Act, (Acts, usize)) -> Tally;

#[derive(Clone, Copy)]
struct Rig {
    /// Whether a restart's device offers the Acquire.
    reacquires: bool,
    /// The device's answer to a preempt of an absent key.
    absent_succeeds: bool,
    plant: Option<restart_tests::Plant>,
}

const HOLDS: Rig = Rig {
    reacquires: false,
    absent_succeeds: false,
    plant: None,
};

const ACQUIRES: Rig = Rig {
    reacquires: true,
    ..HOLDS
};

fn boots_over(setups: &'static [Setup], rig: Rig, sweep: Sweep, bound: (Acts, usize)) -> Tally {
    let mut tally = Tally::default();
    std::thread::scope(|scope| {
        let mut running = Vec::new();
        for setup in setups {
            for &primary in setup.primaries {
                running.push(scope.spawn(move || {
                    REACQUIRES.with(|arm| arm.set(rig.reacquires));
                    ABSENT_SUCCEEDS.with(|answer| answer.set(rig.absent_succeeds));
                    let swept = || sweep(setup, primary, bound);
                    match rig.plant {
                        Some(plant) => restart_tests::with_plant(plant, swept),
                        None => swept(),
                    }
                }));
            }
        }
        for thread in running {
            tally.merge(thread.join().unwrap());
        }
    });
    tally
}

#[test]
fn a_boot_at_each_cut_keeps_the_sweep_rules_where_the_restart_holds_unheld() {
    let tally = boots_over(&BOOTS, HOLDS, boot_sweep_of, (booting, BOOT_LEN));
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(tally.runs, 105_981);
    assert_eq!(runs_of(&tally, ACQUIRED), 0);
    assert_eq!(runs_of(&tally, BOOT_RELEASED), 3_674);
    assert_eq!(runs_of(&tally, DARK), 50_971);
    assert_eq!(runs_of(&tally, FLIP), 0);
}

#[test]
fn a_boot_at_each_cut_keeps_the_sweep_rules_where_the_restart_acquires() {
    let tally = boots_over(&BOOTS, ACQUIRES, boot_sweep_of, (booting, BOOT_LEN));
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(tally.runs, 148_785);
    assert_eq!(runs_of(&tally, ACQUIRED), 80_917);
    assert_eq!(runs_of(&tally, BOOT_RELEASED), 4_969);
    assert_eq!(runs_of(&tally, DARK), 0);
    assert_eq!(runs_of(&tally, FLIP), 0);
}

#[test]
fn control_an_unheld_arm_with_no_final_reread_breaks_a_sweep_rule() {
    let rig = Rig {
        plant: Some(restart_tests::Plant::NoFinalReread),
        ..ACQUIRES
    };
    let tally = boots_over(&BOOTS[1..2], rig, boot_sweep_of, (booting, 1));
    println!("{:?}", tally.broken);
    let broken = tally.broken.expect("the plant breaks a rule");
    assert!(broken.contains("RECORD-AT-REPORT-2"), "{broken}");
}

#[test]
fn a_boot_beside_ends_and_late_preempts_keeps_the_sweep_rules_where_the_restart_acquires() {
    let tally = boots_over(&BOOTS, ACQUIRES, boot_sweep_of, (wide_booting, BOOT_LEN));
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(tally.runs, 260_991);
    assert_eq!(runs_of(&tally, ACQUIRED), 139_754);
    assert_eq!(runs_of(&tally, DARK), 0);
    assert_eq!(runs_of(&tally, FLIP), 0);
}

#[test]
fn a_boot_inside_two_paused_sequences_keeps_the_sweep_rules_where_the_restart_acquires() {
    let tally = boots_over(&BOOTS, ACQUIRES, deep_boot_sweep_of, (booting, 1));
    println!("{}", matrix(&tally));
    assert_eq!(tally.broken, None);
    assert_eq!(tally.runs, 157_888);
    assert_eq!(runs_of(&tally, ACQUIRED), 64_104);
    assert_eq!(runs_of(&tally, DARK), 0);
    assert_eq!(runs_of(&tally, FLIP), 0);
}
