//! The sweep runs the production takeover and same-host restart sequences of hosts A, B and C against one store
//! double and one modeled reservation table of the retained volume. It stops one sequence, the primary, before
//! each of its store requests and device commands in turn, runs every sequence of up to [`RACE_LEN`] other steps
//! at that cut, and then applies one [`Mode`] to the primary.
//!
//! [`Nvme`] models the reservation: one type-2 holder at a time. Register adds the issuing host's pair. A
//! Preempt-and-Abort by a registered host removes every registration under the preempted key, and the issuing
//! host becomes the holder when that key held the reservation. A preempt by an unregistered host, or of a key
//! that no registrant carries, ends with status `0x83`. A medium command succeeds only for the holder.
//!
//! The sweep fails on the first invariant violation:
//!
//! - ONE-TENURE-ONE-ADMISSION: at most one sequence returns a capability for one `(g, owner, E)`.
//! - HOLDER-AT-BOUNDARY: a sequence that returns a capability holds the reservation at its return, or the shard
//!   record names a tenure above the returned one.
//! - WRITES-RISE: after the device accepts a medium command of tenure `T`, every later medium command it accepts
//!   has a tenure of at least `T`.
//!
//! [`matrix`] prints each path a second host takes while a first host holds the volume, with the checks that
//! refused the second host and their counts.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::failover::evidence::Pair;
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::Exhid;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{CoveragePage, Host, ShardRecord};
use crate::failover::restart::tests::{self as restart_tests, Stored, shard_now};
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover;
use crate::failover::takeover::tests::{
    Reservation, b_host, b_pair, c_host, c_pair, fence_page_zero, holder_of, holds_registered,
    shard_record, stored_b, stored_c, takeover as takeover_for, volume_now, with_c_and_b,
};
use crate::storage::gate_fixture::encode_report;
use crate::storage::page_coverage::{Fencing, Interval, Progress};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Outgoing, Refusal, Store, Unavailable, Write,
};
use crate::storage::store_tests::shard;
use crate::storage::{CacheVersion, DeviceStatus, LineagePreempt, SelfPreempt};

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

    fn pair(self) -> Pair {
        match self {
            Self::A => restart_tests::own(),
            Self::B => b_pair(),
            Self::C => c_pair(),
        }
    }

    fn local(self) -> Stored {
        match self {
            Self::A => restart_tests::sample(),
            Self::B => stored_b(),
            Self::C => stored_c(),
        }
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
}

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
    admitted: Rc<RefCell<BTreeMap<Who, Target>>>,
    deposed: Option<Who>,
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
            return Err(Failed(Some(CONFLICT)));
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
}

impl World {
    fn new() -> Rc<Self> {
        let store = restart_tests::store(shard_record(), with_c_and_b());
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
        });
        world.run(Act::Restart(Who::A), None);
        assert!(world.admitted.borrow().contains_key(&Who::A));
        world
    }

    fn client(&self, tick: Option<Rc<Tick>>) -> Client<Cutting, MemLog> {
        let store = Cutting {
            inner: self.store.clone(),
            tick,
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
            admitted: self.admitted.clone(),
            deposed: None,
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
        for who in HOSTS {
            let Some(serving) = self.admitted.borrow().get(&who).copied() else {
                continue;
            };
            if !self.accepts(who) {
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

    fn admit(
        &self,
        who: Who,
        act: Act,
        done: restart::Restarted,
        (reported, first): (Option<Tenure>, Option<Who>),
    ) {
        let target = done.session().target();
        let foreign = done.lineage() || matches!(act, Act::Takeover(_));
        let holds = self.holder() == Some(who);
        let minted = tenure(target);
        if self.minted.borrow().contains(&minted) {
            self.fail("ONE-TENURE-ONE-ADMISSION", format!("{act:?} at {minted:?}"));
        }
        if !holds && tenure(Target::of(&shard_now(&self.store))) <= minted {
            self.fail("HOLDER-AT-BOUNDARY", format!("{act:?} at {minted:?}"));
        }
        if foreign && reported != Some(minted) {
            self.fail(
                "RECORD-AT-REPORT-2",
                format!("{act:?} at {minted:?} over {reported:?}"),
            );
        }
        self.minted.borrow_mut().push(minted);
        self.admitted.borrow_mut().insert(who, target);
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

    fn take_over(&self, who: Who, tick: Option<Rc<Tick>>) {
        let act = Act::Takeover(who);
        let first = self.first(who);
        self.admitted.borrow_mut().remove(&who);
        self.fencings.borrow_mut().remove(&who);
        let nominated = Target::of(&shard_now(&self.store));
        let mut client = self.client(tick.clone());
        let mut device = self.nvme(who, tick.clone());
        let result =
            takeover_for(nominated, who.host()).run(&mut client, &who.local(), &mut device);
        if tick.is_some_and(|tick| tick.dead.get()) {
            return;
        }
        match result {
            Ok(done) => self.admit(who, act, done, (device.reported, first)),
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
            Ok(done) => self.admit(who, act, done, (device.reported, first)),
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
            Act::Takeover(who) => self.take_over(who, tick),
            Act::Restart(who) => self.restart(who, tick),
            Act::Cover(who) => self.cover(who),
            Act::Transfer(who) => self.transfer(who),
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
        | Act::Restart(who)
        | Act::Cover(who)
        | Act::Transfer(who) => who,
    }
}

fn kind(act: Act) -> &'static str {
    match act {
        Act::Takeover(_) => "takeover",
        Act::Restart(_) => "restart",
        Act::Designate(_) | Act::Cover(_) | Act::Transfer(_) => "other",
    }
}

#[derive(Default)]
struct Tally {
    unseated_runs: u64,
    runs: u64,
    rows: BTreeMap<(String, String), u64>,
    broken: Option<String>,
}

impl Tally {
    fn count(&mut self, event: &Event) {
        let (act, first, outcome) = match event {
            Event::Designated(_)
            | Event::Skipped(_)
            | Event::Covered { .. }
            | Event::CoverWithdrew(_)
            | Event::Transferred(_) => return,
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
        if let Some(broken) = world.broken.borrow().as_ref() {
            self.broken
                .get_or_insert_with(|| format!("{}: {broken}", label()));
        }
    }

    fn merge(&mut self, other: Self) {
        self.runs += other.runs;
        self.unseated_runs += other.unseated_runs;
        for (row, count) in other.rows {
            *self.rows.entry(row).or_default() += count;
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
        world.run(Act::Restart(actor(primary)), None);
    }
    for who in HOSTS {
        world.run(Act::Cover(who), None);
    }
    Some((world, stopped.get()))
}

fn sweep_of(setup: &Setup, primary: Act, longest: usize) -> Tally {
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
            for race in sequences(&alphabet(&paused), longest) {
                let steps: Vec<Step> = race.iter().copied().map(Step::Plain).collect();
                let Some((world, _)) = play(setup, primary, (cut, mode), &steps) else {
                    break;
                };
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
