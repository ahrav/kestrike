//! A stale takeover preempt unseats an owner whose ended-key preempt is outstanding. The first test lands that
//! ended-key preempt before each store request and device command of the owner's next restart.
//!
//! Hosts A, C and B each have a live attach on the same retained volume. Each host enrolls under the key of its
//! attach entry. The schedule runs the production takeover, owner poll, reclaim decision, ended-key preempt
//! resolution, attach end and same-host restart over one store double ([`Cutting`]) and one modeled reservation
//! table ([`Nvme`]). [`World::poll`] queues the preempt that `EndedPreempt::resolve` returns, and [`Act::Land`]
//! delivers the oldest queued preempt to [`Nvme`]. The queue stands in for the submission of
//! `Volume::owner_reclaim` through the volume's command table. [`Nvme`]'s ready step returns immediately, so a
//! queued preempt can land after the restart's ready wait (READY-COVERS-RECLAIM in `quint/tenure.qnt`).
//!
//! TAKEOVER-FENCE refuses [`RECIPE`]'s first step, C's takeover of A's live attach, as the second test asserts.
//! [`RECIPE`] runs with `takeover::tests::Unfenced` set, which supplies the mark that step 1 of the takeover reads.
//! [`RECIPE`] leaves A's preempt of C's ended key outstanding while C's ended key holds the reservation.
//! [`World::stopped`] runs schedule steps immediately before a selected store request or device command of A's
//! restart.
//!
//! [`Nvme`] models one type-2 holder. Register adds the issuing host's pair. A Preempt-and-Abort by a registered
//! host removes every other registration under the preempted key. The issuing host becomes the holder when the
//! preempted key held the reservation. A preempt by an unregistered host ends with status `0x83`.
//!
//! A's restart reads C's key as the holder, and C's entry is ended and unmarked. A's restart stops at
//! `Unfenced` with a `None` flip request. The landing ends with status `0x83` at every cut, and the
//! reservation stays with C's key.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use crate::failover::attachments::Peer;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::fresh::tests::{local_record, registrant};
use crate::failover::identity::{self, Exhid};
use crate::failover::poll::{self, Reads, Verdict};
use crate::failover::poll_tests::report_of;
use crate::failover::reconcile::{Readiness, Reconciler, StandbyGate};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    Host, Namespace, ShardRecord, VolumeRecord, attachment_key, attachment_seq,
};
use crate::failover::restart::tests::{self as restart_tests, Stored, shard_now};
use crate::failover::restart::{self, Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover;
use crate::failover::takeover::tests::{
    Reservation, b_host, c_host, holder_of, holds_registered, instance_of, lineage_on,
    shard_record, successor_record, takeover_of, volume_now,
};
use crate::storage::gate_fixture::{bounds_of, encode_report, limits};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::shard;
use crate::storage::{DeviceStatus, EndedPreempt, HolderRefusal, LineagePreempt, SelfPreempt};

/// NVMe status `0x83`, Reservation Conflict.
const CONFLICT: DeviceStatus = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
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

    /// The number of the host's attach entry in the volume record.
    fn seq(self) -> u32 {
        match self {
            Self::A => 0,
            Self::C => 1,
            Self::B => 2,
        }
    }

    /// The local record's pair carries the key of the host's attach entry (KEY-PER-ATTACH).
    fn local(self) -> LocalRecord {
        let exhid = match self {
            Self::A => return local_record(),
            Self::B => 0x5b,
            Self::C => 0x5c,
        };
        let key = attachment_key(self.seq()).unwrap().encode();
        successor_record(self.host(), key, exhid)
    }

    fn pair(self) -> Pair {
        self.local().pair()
    }

    fn cntlid(self) -> u16 {
        match self {
            Self::A => 1,
            Self::C => 2,
            Self::B => 3,
        }
    }
}

/// One step of a schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Designate(Who),
    /// The takeover's preempt lands at a later [`Act::Land`].
    Takeover(Who),
    Restart(Who),
    End(Who),
    /// On a continuing verdict, the ended-key preempt lands at a later [`Act::Land`].
    Poll(Who),
    /// The oldest outstanding preempt lands.
    Land,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LateKind {
    Takeover,
    Ended,
}

/// An outstanding preempt of `key` that `issuer` submitted under `pair`.
#[derive(Debug, Clone, Copy)]
struct Late {
    issuer: Who,
    pair: Pair,
    key: identity::Key,
    kind: LateKind,
}

type Outstanding = Rc<RefCell<VecDeque<Late>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Designated(Who),
    Admitted {
        act: Act,
        e: u32,
        lineage: bool,
        holds: bool,
    },
    TakeoverRefused(Act, takeover::Check),
    RestartRefused {
        who: Who,
        check: restart::Check,
        flip: Option<Target>,
    },
    Ended {
        who: Who,
        named: bool,
    },
    Polled(Who, Verdict),
    Submitted {
        who: Who,
        key: identity::Key,
    },
    Landed {
        kind: LateKind,
        issuer: Who,
        status: Result<(), Failed>,
        holder_before: Option<Who>,
        holder_after: Option<Who>,
        registered_before: Vec<Who>,
        registered_after: Vec<Who>,
        owner: Host,
    },
}

/// `at` is a zero-based step index. `Tick` runs the pending `race` before recording the matching step.
struct Tick {
    seen: RefCell<Vec<&'static str>>,
    at: usize,
    race: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Tick {
    fn step(&self, name: &'static str) {
        if self.seen.borrow().len() == self.at {
            self.fire();
        }
        self.seen.borrow_mut().push(name);
    }

    fn fire(&self) {
        let race = self.race.borrow_mut().take();
        if let Some(race) = race {
            race();
        }
    }
}

fn step(tick: &Option<Rc<Tick>>, name: &'static str) {
    if let Some(tick) = tick {
        tick.step(name);
    }
}

struct Cutting {
    inner: Shared,
    tick: Option<Rc<Tick>>,
}

impl Store for Cutting {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        step(&self.tick, "read");
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        step(&self.tick, "write");
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn registered(reservation: &Reservation, pair: Pair) -> bool {
    reservation.entries.iter().any(|entry| entry.pair == pair)
}

/// One host's controller on the shared reservation table.
struct Nvme {
    who: Who,
    reservation: Rc<RefCell<Reservation>>,
    tick: Option<Rc<Tick>>,
    late: Outstanding,
}

impl Nvme {
    fn command<E>(&self, name: &'static str) -> Result<(), E> {
        step(&self.tick, name);
        Ok(())
    }

    fn report_bytes(&self) -> Vec<u8> {
        step(&self.tick, "report");
        let reservation = self.reservation.borrow();
        encode_report(reservation.rtype, &reservation.entries)
    }

    fn register_pair(&self, own: Pair) {
        step(&self.tick, "register");
        let mut reservation = self.reservation.borrow_mut();
        if !registered(&reservation, own) {
            let entry = registrant(own, self.who.cntlid(), false);
            reservation.entries.push(entry);
        }
    }

    /// `preempt_key` uses `own.key` as CRKEY and `preempted` as PRKEY.
    fn preempt_key(&self, own: Pair, preempted: identity::Key) -> Result<(), Failed> {
        step(&self.tick, "preempt");
        let mut reservation = self.reservation.borrow_mut();
        if !registered(&reservation, own) {
            return Err(Failed(Some(CONFLICT)));
        }
        let under = |entry: &Registrant| entry.pair.key == preempted;
        let held = (reservation.entries.iter()).any(|entry| entry.holder && under(entry));
        assert!(
            held || preempted != own.key,
            "the table models a self preempt of the holder alone"
        );
        reservation
            .entries
            .retain(|entry| entry.pair == own || !under(entry));
        if held {
            for entry in &mut reservation.entries {
                entry.holder = entry.pair == own;
            }
        }
        Ok(())
    }
}

impl takeover::Device for Nvme {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start")
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Ok(self.report_bytes())
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.register_pair(own);
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        assert_eq!(preempt.pair(), self.who.pair(), "{:?}", self.who);
        self.late.borrow_mut().push_back(Late {
            issuer: self.who,
            pair: preempt.pair(),
            key: preempt.preempted(),
            kind: LateKind::Takeover,
        });
        Err(Failed(None))
    }
}

impl restart::Device for Nvme {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start")
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        Ok(self.report_bytes())
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.preempt_key(preempt.pair(), preempt.pair().key)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.register_pair(own);
        Ok(())
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.preempt_key(preempt.pair(), preempt.preempted())
    }
}

const RECIPE: [Act; 9] = [
    Act::Takeover(Who::C),
    Act::Poll(Who::A),
    Act::Designate(Who::A),
    Act::Takeover(Who::A),
    Act::Restart(Who::A),
    Act::End(Who::C),
    Act::Poll(Who::A),
    Act::Land,
    Act::Poll(Who::A),
];

struct World {
    store: Shared,
    reservation: Rc<RefCell<Reservation>>,
    admitted: RefCell<BTreeMap<Who, Target>>,
    late: Outstanding,
    events: RefCell<Vec<Event>>,
}

fn attached() -> VolumeRecord {
    let successors = [Who::C, Who::B].map(|who| (who.host(), who.pair()));
    let owner = (Who::A.host(), Who::A.pair());
    let mut volume = lineage_on(restart_tests::volume_id(), owner, &successors);
    for event in &mut volume.events {
        event.instance = Some(instance_of(event.host));
    }
    for who in HOSTS {
        assert_eq!(attachment_seq(who.pair().key), Some(who.seq()), "{who:?}");
        assert_eq!(volume.live(who.host()), Some(who.seq()), "{who:?}");
        assert_eq!(volume.enrolled(who.host()), Some(who.pair()), "{who:?}");
    }
    volume
}

impl World {
    fn new() -> Rc<Self> {
        let world = Rc::new(Self {
            store: restart_tests::store(shard_record(), attached()),
            reservation: holds_registered(Who::A.pair(), &[]),
            admitted: RefCell::default(),
            late: Rc::default(),
            events: RefCell::default(),
        });
        world.run(Act::Restart(Who::A));
        world
    }

    fn recipe() -> Rc<Self> {
        let world = Self::new();
        RECIPE.into_iter().for_each(|act| world.run(act));
        world
    }

    fn client(&self, tick: Option<Rc<Tick>>) -> Client<Cutting, MemLog> {
        let inner = self.store.clone();
        Client::open(Cutting { inner, tick }, MemLog::default()).unwrap()
    }

    fn nvme(&self, who: Who, tick: Option<Rc<Tick>>) -> Nvme {
        Nvme {
            who,
            reservation: self.reservation.clone(),
            tick,
            late: self.late.clone(),
        }
    }

    fn registered(&self) -> Vec<Who> {
        let reservation = self.reservation.borrow();
        let held = |who: &Who| registered(&reservation, who.pair());
        HOSTS.into_iter().filter(held).collect()
    }

    fn holder(&self) -> Option<Who> {
        let reservation = self.reservation.borrow();
        let mut holders = reservation.entries.iter().filter(|entry| entry.holder);
        let held = holders.next().filter(|_| holders.next().is_none())?;
        HOSTS.into_iter().find(|who| who.pair() == held.pair)
    }

    fn serves(&self) -> Option<Who> {
        let named = shard_now(&self.store);
        let volume = volume_now(&self.store);
        HOSTS.into_iter().find(|who| {
            named.owner == who.host()
                && self.holder() == Some(*who)
                && !volume.ended(who.host())
                && self.admitted.borrow().get(who) == Some(&Target::of(&named))
        })
    }

    fn admit(&self, who: Who, act: Act, done: restart::Restarted) {
        let target = done.session().target();
        self.admitted.borrow_mut().insert(who, target);
        let event = Event::Admitted {
            act,
            e: target.attempts,
            lineage: done.lineage(),
            holds: self.holder() == Some(who),
        };
        self.events.borrow_mut().push(event);
    }

    fn designate(&self, who: Who) {
        let host = who.host();
        let volume = restart_tests::volume_id();
        let ready = Reconciler::new(self.client(None)).standby_ready(shard(), volume, host);
        assert!(matches!(ready, Ok(Readiness::Ready)), "{who:?} {ready:?}");
        assert!(volume_now(&self.store).enrolled(host).is_some(), "{who:?}");
        let mut client = self.client(None);
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let target = Target::of(read.value());
        client.designate(&read, target, host).unwrap();
        self.events.borrow_mut().push(Event::Designated(who));
    }

    fn take_over(&self, act: Act, who: Who) {
        self.admitted.borrow_mut().remove(&who);
        let _mark = takeover::tests::Unfenced::set();
        let mut device = self.nvme(who, None);
        let local = Stored(Ok(who.local()));
        let sequence = takeover_of(&self.store, who.host());
        match sequence.run(&mut self.client(None), &local, &mut device) {
            Ok(done) => self.admit(who, act, done),
            Err(refused) => {
                let event = Event::TakeoverRefused(act, refused.check);
                self.events.borrow_mut().push(event);
            }
        }
    }

    fn restart(&self, who: Who, tick: Option<Rc<Tick>>) {
        self.admitted.borrow_mut().remove(&who);
        let mut client = self.client(tick.clone());
        let mut device = self.nvme(who, tick);
        let local = Stored(Ok(who.local()));
        let sequence = restart_tests::restart_of(shard(), holder_of(who.host()));
        match sequence.run(&mut client, &local, &mut device) {
            Ok(done) => self.admit(who, Act::Restart(who), done),
            Err(refused) => {
                let event = Event::RestartRefused {
                    who,
                    check: refused.check,
                    flip: refused.flip,
                };
                self.events.borrow_mut().push(event);
            }
        }
    }

    fn end(&self, who: Who) {
        let volume = restart_tests::volume_id();
        let ended = Reconciler::new(self.client(None))
            .end_attach(
                &StandbyGate::qualified(),
                shard(),
                volume,
                who.host(),
                who.seq(),
            )
            .unwrap();
        assert!(volume_now(&self.store).ended(who.host()), "{who:?}");
        let named = ended.named();
        self.events.borrow_mut().push(Event::Ended { who, named });
    }

    fn poll(&self, who: Who) {
        let serving = self.admitted.borrow().get(&who).copied().unwrap();
        let bounds = bounds_of(limits());
        let entries = self.reservation.borrow().entries.clone();
        let report = report_of(&entries);
        let volume = volume_now(&self.store);
        let named = shard_now(&self.store);
        let others = HOSTS.into_iter().filter(|other| *other != who);
        let peers: Vec<Peer> = others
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
            led: None,
        };
        let own = who.pair();
        let verdict = poll::poll(
            &holder_of(who.host()),
            (shard(), serving),
            own,
            attachment_seq(own.key),
            Ok(&report),
            &reads,
            &bounds,
        );
        let event = Event::Polled(who, verdict.clone());
        self.events.borrow_mut().push(event);
        match verdict {
            Verdict::Continue => {}
            Verdict::Unobserved => return,
            Verdict::Deposed | Verdict::Retire(_) | Verdict::Withdraw => {
                self.admitted.borrow_mut().remove(&who);
                return;
            }
        }
        let reclaim = poll::reclaim(&report, &volume, &bounds);
        if let Some(key) = reclaim.preempt
            && let Ok(preempt) = EndedPreempt::resolve(&report, &volume, key, own, &bounds)
        {
            let key = preempt.ended();
            assert_eq!(preempt.pair(), own, "{who:?}");
            self.late.borrow_mut().push_back(Late {
                issuer: who,
                pair: preempt.pair(),
                key,
                kind: LateKind::Ended,
            });
            let event = Event::Submitted { who, key };
            self.events.borrow_mut().push(event);
        }
    }

    fn land(&self) {
        let late = self.late.borrow_mut().pop_front().unwrap();
        let holder_before = self.holder();
        let registered_before = self.registered();
        let device = self.nvme(late.issuer, None);
        let status = device.preempt_key(late.pair, late.key);
        let event = Event::Landed {
            kind: late.kind,
            issuer: late.issuer,
            status,
            holder_before,
            holder_after: self.holder(),
            registered_before,
            registered_after: self.registered(),
            owner: shard_now(&self.store).owner,
        };
        self.events.borrow_mut().push(event);
    }

    fn run(&self, act: Act) {
        match act {
            Act::Designate(who) => self.designate(who),
            Act::Takeover(who) => self.take_over(act, who),
            Act::Restart(who) => self.restart(who, None),
            Act::End(who) => self.end(who),
            Act::Poll(who) => self.poll(who),
            Act::Land => self.land(),
        }
    }

    fn since(&self, from: usize) -> Vec<Event> {
        self.events.borrow()[from..].to_vec()
    }

    /// `stopped` runs `race` before zero-based step `cut` of A's restart, or after the restart returns when the
    /// restart has at most `cut` steps. It returns the restart's step names and the events of the restart and `race`.
    fn stopped(self: &Rc<Self>, cut: usize, race: &[Act]) -> (Vec<&'static str>, Vec<Event>) {
        let from = self.events.borrow().len();
        let (racing, race) = (self.clone(), race.to_vec());
        let race: Box<dyn FnOnce()> =
            Box::new(move || race.into_iter().for_each(|act| racing.run(act)));
        let tick = Rc::new(Tick {
            seen: RefCell::default(),
            at: cut,
            race: RefCell::new(Some(race)),
        });
        self.restart(Who::A, Some(tick.clone()));
        tick.fire();
        (tick.seen.take(), self.since(from))
    }
}

fn held_by_c() -> Event {
    Event::RestartRefused {
        who: Who::A,
        check: restart::Check::Unfenced,
        flip: None,
    }
}

/// [`RECIPE`] ends with A withdrawn, C's key the sole registration and holder, and A's preempt of C's key
/// outstanding. A's next restart stops at `Unfenced` after its Report.
#[test]
fn the_recipe_leaves_an_ended_key_preempt_outstanding_under_the_ended_key_s_holding() {
    use Who::{A, C};
    let admitted = |e| Event::Admitted {
        act: Act::Restart(A),
        e,
        lineage: false,
        holds: true,
    };
    let world = World::recipe();
    let expected = [
        admitted(5),
        Event::TakeoverRefused(Act::Takeover(C), takeover::Check::Preempt(Failed(None))),
        Event::Polled(A, Verdict::Deposed),
        Event::Designated(A),
        Event::TakeoverRefused(
            Act::Takeover(A),
            takeover::Check::Holder(HolderRefusal::Own),
        ),
        admitted(8),
        Event::Ended {
            who: C,
            named: false,
        },
        Event::Polled(A, Verdict::Continue),
        Event::Submitted {
            who: A,
            key: C.pair().key,
        },
        Event::Landed {
            kind: LateKind::Takeover,
            issuer: C,
            status: Ok(()),
            holder_before: Some(A),
            holder_after: Some(C),
            registered_before: vec![A, C],
            registered_after: vec![C],
            owner: A.host(),
        },
        Event::Polled(A, Verdict::Withdraw),
    ];
    assert_eq!(world.since(0), expected);
    assert_eq!(world.late.borrow().len(), 1);

    let (steps, uncut) = world.stopped(usize::MAX, &[]);
    assert_eq!(uncut, [held_by_c()]);
    assert_eq!(steps.last(), Some(&"read"));
    let device: Vec<_> = steps.iter().filter(|step| **step != "read").collect();
    assert_eq!(device, [&"start", &"ready", &"host id", &"report"]);
    let named = shard_now(&world.store);
    assert_eq!((named.owner, named.attempts), (A.host(), 8));
}

/// At every restart cut, A's preempt returns `CONFLICT` because A's key is unregistered. C's key remains the sole
/// registration and holder.
#[test]
fn a_late_ended_key_preempt_finds_its_issuer_unregistered_at_each_cut_of_the_next_restart() {
    use Who::{A, C};
    let (steps, _) = World::recipe().stopped(usize::MAX, &[]);
    for cut in 0..=steps.len() {
        let world = World::recipe();
        let (_, events) = world.stopped(cut, &[Act::Land]);
        let landing = Event::Landed {
            kind: LateKind::Ended,
            issuer: A,
            status: Err(Failed(Some(CONFLICT))),
            holder_before: Some(C),
            holder_after: Some(C),
            registered_before: vec![C],
            registered_after: vec![C],
            owner: A.host(),
        };
        let expected = match cut < steps.len() {
            true => [landing, held_by_c()],
            false => [held_by_c(), landing],
        };
        assert_eq!(events, expected, "{cut}");
        assert!(world.late.borrow().is_empty(), "{cut}");
        let named = shard_now(&world.store);
        assert_eq!((named.owner, named.attempts), (A.host(), 8), "{cut}");
        assert_eq!(world.serves(), None, "{cut}");
    }
}

/// The takeover fence rejects C's takeover of A's live, unmarked attach with `Unfenced` before any store write or
/// device command.
#[test]
fn the_takeover_fence_refuses_the_recipe_s_first_takeover() {
    use Who::{A, C};
    let world = World::new();
    let tick = Rc::new(Tick {
        seen: RefCell::default(),
        at: usize::MAX,
        race: RefCell::default(),
    });
    let mut device = world.nvme(C, Some(tick.clone()));
    let local = Stored(Ok(C.local()));
    let sequence = takeover_of(&world.store, C.host());
    let ran = sequence.run(&mut world.client(None), &local, &mut device);
    assert_eq!(
        ran.err().map(|refused| refused.check),
        Some(takeover::Check::Unfenced)
    );
    assert!(tick.seen.borrow().is_empty());
    assert!(world.late.borrow().is_empty());
    assert_eq!((world.holder(), world.registered()), (Some(A), vec![A]));
    let named = shard_now(&world.store);
    assert_eq!((named.owner, named.attempts), (A.host(), 5));
}
