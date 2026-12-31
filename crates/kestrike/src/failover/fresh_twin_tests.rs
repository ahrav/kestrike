//! These cases run a paused incarnation of a host beside a later start of the same host.

use std::any::Any;
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use super::*;
use crate::failover::attachments::{ControlPlane, Unlisted};
use crate::failover::fresh::resume::Hold;
use crate::failover::records::Namespace;
use crate::failover::sim::on_threads;
use crate::storage::store::{Item, Outcome, Store, Unavailable, Write};

const BUMP: usize = 5;
const CONNECT: usize = 6;
const ACQUIRE: usize = 8;
const CONFIRM: usize = 13;
const PAGES: usize = 14;
const FENCE: usize = 16;
const CLOSE: usize = 18;

pub(crate) struct Stands;

type Wake = Box<dyn FnOnce()>;

#[derive(Default)]
pub(crate) struct Life {
    pub(crate) acts: Cell<usize>,
    heard: RefCell<Vec<Rc<dyn Any>>>,
    pub(crate) stands_at: Cell<Option<usize>>,
    loses_the_reply_of: Cell<Option<usize>>,
    wakes: RefCell<Vec<(usize, Wake)>>,
    names: RefCell<Vec<String>>,
}

impl Life {
    fn act<R: Clone + 'static>(&self, live: impl FnOnce() -> R) -> R {
        let at = self.acts.get();
        self.acts.set(at + 1);
        if let Some(reply) = self.heard.borrow().get(at) {
            let reply = reply.downcast_ref::<R>();
            return reply.expect("a rerun makes the same acts").clone();
        }
        if self.stands_at.get() == Some(at) {
            resume_unwind(Box::new(Stands));
        }
        while let Some(wake) = self.due(at) {
            wake();
        }
        let reply = live();
        self.heard.borrow_mut().push(Rc::new(reply.clone()));
        reply
    }

    fn named<R: Clone + 'static>(&self, name: String, live: impl FnOnce() -> R) -> R {
        if self.acts.get() == self.names.borrow().len() {
            self.names.borrow_mut().push(name);
        }
        self.act(live)
    }

    pub(crate) fn at(&self, name: &str, nth: usize) -> usize {
        let names = self.names.borrow();
        let mut found = (0..names.len()).filter(|&at| names[at] == name);
        found
            .nth(nth)
            .unwrap_or_else(|| panic!("no {name} {nth} in {names:?}"))
    }

    fn due(&self, at: usize) -> Option<Wake> {
        let mut wakes = self.wakes.borrow_mut();
        let next = wakes.iter().position(|(due, _)| *due == at)?;
        Some(wakes.remove(next).1)
    }
}

type Lock = Rc<Cell<Option<&'static str>>>;

#[derive(Clone)]
struct World {
    store: Shared,
    card: Rc<RefCell<Card>>,
    log: Log,
    locked: Option<Lock>,
}

impl World {
    fn clear_reservation(&self) {
        let mut card = self.card.borrow_mut();
        card.entries.clear();
        card.rtype = 0;
    }

    fn new(locks: bool) -> Self {
        let log = Log::default();
        Self {
            store: store(shard_record(0), volume_record()),
            card: Rc::new(RefCell::new(Card::new(&log))),
            log,
            locked: locks.then(Lock::default),
        }
    }

    fn fences(&self) -> Vec<u64> {
        (0..shard_record(0).pages.get())
            .map(|page| {
                let read = client(&self.store).read::<CoveragePage>(Key::Page(shard(), page));
                read.unwrap().value().fence
            })
            .collect()
    }
}

pub(crate) struct Seam<T> {
    pub(crate) life: Rc<Life>,
    pub(crate) inner: T,
}

struct Plug {
    card: Rc<RefCell<Card>>,
    name: &'static str,
    locked: Option<Lock>,
}

impl Plug {
    fn connects(&self) -> bool {
        self.locked.as_ref().is_none_or(|lock| {
            let free = lock.get().is_none_or(|holder| holder == self.name);
            if free {
                lock.set(Some(self.name));
            }
            free
        })
    }
}

fn name_of_key(key: &Key) -> String {
    match key {
        Key::Shard(_) => "shard".to_owned(),
        Key::Volume(_) => "volume".to_owned(),
        Key::Page(_, page) => format!("page {page}"),
        other => panic!("no start reads or writes {other:?}"),
    }
}

impl Store for Seam<Shared> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let name = format!("read {}", name_of_key(key));
        self.life.named(name, || self.inner.read(key))
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let name = format!("write {}", name_of_key(key));
        let lost = self.life.loses_the_reply_of.get() == Some(self.life.acts.get());
        self.life.named(name, || {
            let outcome = self.inner.write(key, write);
            match lost {
                true => Outcome::Unknown,
                false => outcome,
            }
        })
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

impl ControlPlane for Seam<Plane> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.life
            .named("listing".to_owned(), || self.inner.attachments(volume))
    }
}

impl LocalRecords for Seam<Rc<RefCell<Records>>> {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        let mut inner = self.inner.borrow_mut();
        self.life.named("local record".to_owned(), || {
            inner.persist(holder, attempt, key)
        })
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        let mut inner = self.inner.borrow_mut();
        self.life
            .named("marker".to_owned(), || inner.retain_refusal(record))
    }
}

impl restart::LocalSource for Seam<Rc<RefCell<Records>>> {
    fn local(&self) -> Result<LocalRecord, Local> {
        self.life
            .named("local read".to_owned(), || self.inner.borrow().local())
    }
}

impl Seam<Plug> {
    fn asks<R: Clone + 'static>(&self, command: impl FnOnce(&mut Card) -> R) -> R {
        self.life.named("device".to_owned(), || {
            command(&mut self.inner.card.borrow_mut())
        })
    }
}

impl Device for Seam<Plug> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.life
            .named("connect".to_owned(), || match self.inner.connects() {
                true => Device::set_host_id(&mut *self.inner.card.borrow_mut(), exhid),
                false => Err(Failed(None)),
            })
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.asks(|card| Device::register(card, own))
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.asks(|card| card.acquire(own))
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.asks(Device::report)
    }

    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &Session,
    ) -> Result<Option<Unwritten>, Failed> {
        self.asks(|card| card.look(fenced, units, session))
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        self.asks(|card| Device::write(card, fenced, unit, bytes))
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        self.asks(|card| Device::read(card, fenced, unit))
    }
}

impl restart::Device for Seam<Plug> {
    fn start(&mut self) -> Result<(), restart::Driver> {
        self.life
            .named("connect".to_owned(), || match self.inner.connects() {
                true => self.inner.card.borrow_mut().start(),
                false => Err(restart::Driver::LiveQueues),
            })
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.asks(|card| card.ready())
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.asks(|card| restart::Device::set_host_id(card, exhid))
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.asks(restart::Device::report)
    }

    fn preempt(&mut self, preempt: crate::storage::SelfPreempt) -> Result<(), Failed> {
        self.asks(|card| card.preempt(preempt))
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.asks(|card| restart::Device::register(card, own))
    }

    fn preempt_lineage(&mut self, preempt: crate::storage::LineagePreempt) -> Result<(), Failed> {
        self.asks(|card| card.preempt_lineage(preempt))
    }
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Stands,
    First(Target),
    Resumed(Target),
    Restarted(Target),
    Fresh(Refused),
    Held(Hold),
    Refused(restart::Refused),
}

impl End {
    fn tenure(&self) -> Option<Target> {
        match self {
            Self::First(tenure) | Self::Resumed(tenure) | Self::Restarted(tenure) => Some(*tenure),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Process {
    world: World,
    name: &'static str,
    life: Rc<Life>,
    local: Rc<RefCell<Records>>,
}

impl Process {
    fn of(world: &World, name: &'static str) -> Self {
        let mut local = records(&world.log);
        local.record = Some(local_record());
        Self {
            world: world.clone(),
            name,
            life: Rc::default(),
            local: Rc::new(RefCell::new(local)),
        }
    }

    fn seam<T>(&self, inner: T) -> Seam<T> {
        Seam {
            life: Rc::clone(&self.life),
            inner,
        }
    }

    fn sequence(&self) -> End {
        let mut client = Client::open(
            self.seam(self.world.store.clone()),
            crate::storage::store::sim::MemLog::default(),
        )
        .unwrap();
        let mut listing = self.seam(plane());
        let mut local = self.seam(Rc::clone(&self.local));
        let mut plug = self.seam(Plug {
            card: Rc::clone(&self.world.card),
            name: self.name,
            locked: self.world.locked.clone(),
        });
        let refusals = &mut Refusals::default();
        if self.name == FIRST {
            let run = fresh().run(&mut client, &mut listing, &mut local, &mut plug, refusals);
            return match run {
                Ok(activated) => End::First(activated.session().target()),
                Err(refused) => End::Fresh(refused),
            };
        }
        let restart = restart::tests::restart_of(shard(), holder());
        let refused = match restart.run(&mut client, &local, &mut plug) {
            Ok(restarted) => return End::Restarted(restarted.session().target()),
            Err(refused) if refused.check != restart::Check::Unheld => {
                return End::Refused(refused);
            }
            Err(refused) => refused,
        };
        assert_eq!((refused.flip, refused.recovery.is_some()), (None, true));
        match fresh().resume(&mut client, &mut listing, &mut local, &mut plug, refusals) {
            Ok(Ok(activated)) => End::Resumed(activated.session().target()),
            Ok(Err(refused)) => End::Fresh(refused),
            Err(hold) => End::Held(hold),
        }
    }

    fn wake(&self, stands_at: Option<usize>) -> End {
        self.life.acts.set(0);
        self.life.stands_at.set(stands_at);
        let end = match catch_unwind(AssertUnwindSafe(|| self.sequence())) {
            Ok(end) => end,
            Err(payload) if payload.is::<Stands>() => return End::Stands,
            Err(payload) => resume_unwind(payload),
        };
        if let Some(lock) = &self.world.locked
            && end.tenure().is_none()
            && lock.get() == Some(self.name)
        {
            lock.set(None);
        }
        end
    }
}

const FIRST: &str = "first";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Road {
    #[default]
    First,
    Restart,
    Resume,
}

impl Road {
    const fn bump(self) -> usize {
        match self {
            Self::First => BUMP,
            Self::Restart => 8,
            Self::Resume => 14,
        }
    }

    const fn pages(self) -> usize {
        match self {
            Self::First => PAGES,
            Self::Restart => 12,
            Self::Resume => 23,
        }
    }

    const fn fence(self) -> usize {
        self.pages() + 2
    }

    const fn close(self) -> usize {
        self.pages() + 4
    }

    const fn last(self) -> usize {
        match self {
            Self::First => CLOSE,
            Self::Restart | Self::Resume => Self::Resume.close(),
        }
    }
}

struct Raced {
    world: World,
    later: Process,
    ends: (End, End),
}

#[derive(Clone, Copy)]
struct Ahead {
    at: usize,
    wakes: usize,
}

#[derive(Clone, Copy, Default)]
struct Paused {
    road: Road,
    ahead: Option<Ahead>,
    locks: bool,
    bump_reply_lost: bool,
    loses_its_registration: bool,
    at: usize,
}

fn stands(world: &World, paused: Paused) -> Process {
    let name = match paused.road {
        Road::First => FIRST,
        Road::Restart | Road::Resume => "second",
    };
    let process = Process::of(world, name);
    let lost = paused.bump_reply_lost.then_some(BUMP);
    process.life.loses_the_reply_of.set(lost);
    assert_eq!(process.wake(Some(paused.at)), End::Stands);
    assert_eq!(process.life.at("write shard", 0), paused.road.bump());
    process
}

fn raced(paused: Paused, wakes: [usize; 2], rests_at: usize) -> Raced {
    let world = World::new(paused.locks);
    let ahead = (paused.road != Road::First).then(|| {
        let ahead = Process::of(&world, FIRST);
        let at = paused.ahead.map_or(PAGES, |ahead| ahead.at);
        assert_eq!(ahead.wake(Some(at)), End::Stands);
        ahead
    });
    if paused.road == Road::Resume {
        world.clear_reservation();
    }
    let first = stands(&world, paused);
    if paused.loses_its_registration {
        world.clear_reservation();
    }
    let later = Process::of(&world, "later");
    if let (Some(ahead), Some(Ahead { wakes, .. })) = (ahead, paused.ahead) {
        let wake: Wake = Box::new(move || assert_eq!(ahead.wake(None).tenure(), None));
        later.life.wakes.borrow_mut().push((wakes, wake));
    }
    let ended = Rc::new(RefCell::new(End::Stands));
    for (at, rests) in [(wakes[0], Some(rests_at)), (wakes[1], None)] {
        let (first, ended) = (first.clone(), Rc::clone(&ended));
        let wake: Wake = Box::new(move || {
            if *ended.borrow() == End::Stands {
                let end = first.wake(rests);
                *ended.borrow_mut() = end;
            }
        });
        later.life.wakes.borrow_mut().push((at, wake));
    }
    let end = later.wake(None);
    let behind = later.life.wakes.take();
    behind.into_iter().for_each(|(_, wake)| wake());
    let first = ended.replace(End::Stands);
    Raced {
        world,
        later,
        ends: (first, end),
    }
}

fn undisturbed(paused: Paused) -> Rc<Life> {
    let paused = Paused {
        locks: false,
        ..paused
    };
    raced(paused, [usize::MAX; 2], usize::MAX).later.life
}

fn name_of(end: &End) -> &'static str {
    match end {
        End::Stands => "stands",
        End::First(_) => "first",
        End::Resumed(_) => "resumed",
        End::Restarted(_) => "restarted",
        End::Fresh(refused) => match (&refused.check, refused.flip) {
            (Check::Superseded, None) => "superseded",
            (Check::Bump(StoreError::Refused(Refusal::Condition)), None) => "bump lost",
            (Check::Activation(Fault::Foreign(_)), None) => "foreign unit",
            (Check::HostId(Failed(None)), Some(_)) => "no device",
            (Check::NotSole(_), Some(_)) => "not sole",
            (Check::Fence(_), None) => "fence lost",
            (Check::Confirm(StoreError::Refused(Refusal::Condition)), None) => "close lost",
            (Check::Restart, None) => "over at attempt 1",
            (Check::Bump(StoreError::Unknown), Some(_)) => "bump unknown",
            _ => "another refusal",
        },
        End::Held(Hold::Held) => "a holder appeared",
        End::Held(Hold::Fenced(_)) => "page 0 fenced",
        End::Held(_) => "another hold",
        End::Refused(refused) => match refused.check {
            restart::Check::Driver(restart::Driver::LiveQueues) => "locked out",
            restart::Check::Bump(StoreError::Refused(Refusal::Condition)) => "bump lost",
            restart::Check::Confirm(StoreError::Refused(Refusal::Condition)) => "close lost",
            restart::Check::Coverage(FenceRefused::Fence(_)) => "fence lost",
            _ => "another refusal",
        },
    }
}

type Pairs = std::collections::BTreeSet<(&'static str, &'static str)>;

fn every_race(paused: Paused, pauses: std::ops::RangeInclusive<usize>) -> Pairs {
    let mut races = Vec::new();
    for at in pauses {
        let paused = Paused { at, ..paused };
        let acts = undisturbed(paused).acts.get();
        for wakes in (0..=acts).flat_map(|one| (one..=acts).map(move |two| [one, two])) {
            for rests_at in at..=paused.road.last() + 1 {
                races.push((paused, wakes, rests_at));
            }
        }
    }
    let seen = on_threads(races.len(), |index| {
        let (paused, wakes, rests_at) = races[index];
        let ran = raced(paused, wakes, rests_at);
        let name = format!("{} {wakes:?} {rests_at}: {:?}", paused.at, ran.ends);
        one_owner(&ran, &name);
        let (first, later) = &ran.ends;
        (name_of(first), name_of(later))
    });
    seen.into_iter().collect()
}

fn one_owner(ran: &Raced, name: &str) {
    let (first_end, later_end) = &ran.ends;
    let (first, later) = (first_end.tenure(), later_end.tenure());
    assert_ne!(
        first.map(|at| at.attempts),
        later.map(|at| at.attempts).or(Some(0)),
        "{name}"
    );
    let owner = match (first, later) {
        (Some(_), Some(restarted)) => {
            let displaced = matches!(later_end, End::Restarted(_)) && ran.world.locked.is_none();
            assert!(displaced, "{name}: two owners");
            restarted
        }
        (None, None) => {
            let mut next = ran.later.clone();
            let ends = (0..3).map(|_| {
                next.life = Rc::default();
                next.wake(None)
            });
            let served = ends.filter_map(|end| end.tenure()).next();
            served.unwrap_or_else(|| panic!("{name}: no later start serves"))
        }
        (one, other) => one.or(other).unwrap(),
    };
    let record = shard_now(&ran.world.store);
    assert_eq!(Target::of(&record), owner, "{name}");
    let session = (owner.generation.get() << 32) | u64::from(2 * owner.attempts);
    assert!(
        ran.world.fences().iter().all(|fence| *fence == session),
        "{name}"
    );
    assert!(!ran.later.local.borrow().refused, "{name}: no marker");
}

#[test]
fn a_paused_first_start_that_wakes_at_any_act_of_the_resume_leaves_one_owner() {
    let unlocked = every_race(Paused::default(), CONNECT..=ACQUIRE);
    let expected = [
        ("first", "bump lost"),
        ("first", "a holder appeared"),
        ("first", "page 0 fenced"),
        ("first", "restarted"),
        ("close lost", "restarted"),
        ("fence lost", "restarted"),
        ("foreign unit", "resumed"),
        ("superseded", "foreign unit"),
        ("superseded", "restarted"),
        ("superseded", "resumed"),
    ];
    assert_eq!(unlocked, Pairs::from(expected));
    let locks = Paused {
        locks: true,
        ..Paused::default()
    };
    let locked = every_race(locks, CONNECT..=CONNECT);
    let expected = [("first", "locked out"), ("no device", "resumed")];
    assert_eq!(locked, Pairs::from(expected));
}

#[test]
fn a_paused_first_start_whose_bump_landed_behind_a_lost_reply_leaves_the_shard_to_the_resume() {
    for locks in [false, true] {
        let lost = Paused {
            locks,
            bump_reply_lost: true,
            ..Paused::default()
        };
        let seen = every_race(lost, BUMP + 1..=BUMP + 2);
        let expected = [
            ("bump unknown", "resumed"),
            ("over at attempt 1", "resumed"),
        ];
        assert_eq!(seen, Pairs::from(expected), "one device lock: {locks}");
    }
}

const CLEARED: Paused = Paused {
    road: Road::First,
    ahead: None,
    locks: false,
    bump_reply_lost: false,
    loses_its_registration: true,
    at: 0,
};

#[test]
fn of_a_first_start_whose_registration_went_behind_its_acquire_and_a_resume_one_takes_a_tenure() {
    let ahead_of_the_confirm = every_race(CLEARED, ACQUIRE + 1..=CONFIRM - 1);
    let expected = [
        ("first", "bump lost"),
        ("first", "page 0 fenced"),
        ("not sole", "resumed"),
        ("close lost", "resumed"),
        ("fence lost", "resumed"),
        ("foreign unit", "resumed"),
        ("superseded", "foreign unit"),
        ("superseded", "resumed"),
    ];
    assert_eq!(ahead_of_the_confirm, Pairs::from(expected));
    let from_the_confirm_on = every_race(CLEARED, CONFIRM..=CLOSE);
    let expected = [
        ("first", "bump lost"),
        ("first", "page 0 fenced"),
        ("close lost", "resumed"),
        ("fence lost", "resumed"),
        ("superseded", "resumed"),
    ];
    assert_eq!(from_the_confirm_on, Pairs::from(expected));
}

fn behind_the_confirm(stands_at: usize, (act, nth): (&str, usize)) -> (End, End) {
    let paused = Paused {
        at: stands_at,
        ..CLEARED
    };
    let later = undisturbed(paused);
    let confirms = later.at("read shard", 1);
    let wakes = [confirms, later.at(act, nth) + 1];
    let ran = raced(paused, wakes, stands_at.max(CONFIRM + 1));
    one_owner(
        &ran,
        &format!("stands at {stands_at}, wakes behind {act} {nth}"),
    );
    ran.ends
}

#[test]
fn a_first_start_paused_behind_its_confirm_leaves_the_shard_to_the_resume_wherever_it_wakes_behind_the_bump()
 {
    let resumed = End::Resumed(Target::of(&shard_record(2)));
    for stands_at in CONFIRM..=FENCE {
        for (wakes_behind, end) in [
            (("write shard", 0), "close lost"),
            (("write shard", 1), "close lost"),
            (("write page 0", 0), "fence lost"),
            (("write page 1", 0), "fence lost"),
            (("write shard", 2), "fence lost"),
        ] {
            let (first, later) = behind_the_confirm(stands_at, wakes_behind);
            let name = format!("stands at {stands_at}, wakes behind {wakes_behind:?}");
            assert_eq!(later, resumed, "{name}");
            assert_eq!(name_of(&first), end, "{name}");
        }
    }
}

#[test]
fn a_first_start_that_closed_ahead_of_the_resume_s_bump_takes_the_one_tenure() {
    let attempt_1 = Target::of(&shard_record(1));
    for stands_at in CONFIRM..=FENCE {
        let (first, later) = behind_the_confirm(stands_at, ("read page 0", 0));
        assert_eq!(first, End::First(attempt_1), "stands at {stands_at}");
        assert_eq!(name_of(&later), "bump lost", "stands at {stands_at}");
    }
    let world = World::new(false);
    let first = Process::of(&world, "first");
    assert_eq!(first.wake(None), End::First(attempt_1));
    assert_eq!(first.life.at("write shard", 2), CLOSE);
    world.clear_reservation();
    let later = Process::of(&world, "later").wake(None);
    let session = (attempt_1.generation.get() << 32) | 2;
    assert_eq!(later, End::Held(Hold::Fenced(session)));
    assert_eq!(shard_now(&world.store), shard_record(1));
}

#[test]
fn of_a_restart_paused_behind_its_bump_and_a_resume_one_takes_a_tenure() {
    let paused = Paused {
        road: Road::Restart,
        ..CLEARED
    };
    let bump = Road::Restart.bump();
    let ahead_of_report_2 = every_race(paused, bump + 1..=bump + 2);
    let expected = [
        ("a holder appeared", "resumed"),
        ("bump lost", "resumed"),
        ("close lost", "restarted"),
        ("close lost", "resumed"),
        ("fence lost", "restarted"),
        ("fence lost", "resumed"),
        ("foreign unit", "superseded"),
        ("page 0 fenced", "resumed"),
        ("resumed", "a holder appeared"),
        ("resumed", "bump lost"),
        ("resumed", "foreign unit"),
        ("resumed", "page 0 fenced"),
        ("resumed", "restarted"),
        ("resumed", "superseded"),
        ("superseded", "foreign unit"),
        ("superseded", "restarted"),
        ("superseded", "resumed"),
    ];
    assert_eq!(ahead_of_report_2, Pairs::from(expected));
    let behind_report_2 = every_race(paused, bump + 3..=Road::Restart.close());
    let expected = [
        ("restarted", "bump lost"),
        ("restarted", "page 0 fenced"),
        ("close lost", "resumed"),
        ("fence lost", "resumed"),
    ];
    assert_eq!(behind_report_2, Pairs::from(expected));
}

fn wakes_whole(paused: Paused, wakes: usize) {
    let ran = raced(paused, [wakes, usize::MAX], usize::MAX);
    let Paused {
        road, ahead, at, ..
    } = paused;
    let ahead = ahead.map(|ahead| (ahead.at, ahead.wakes));
    let name = format!("{road:?} at {at}, first {ahead:?}, wakes {wakes}");
    let life = &ran.later.life;
    let fenced_ahead_of = |act: usize| {
        at > road.fence() || wakes <= act || ahead.is_some_and(|(_, wakes)| wakes <= act)
    };
    let later_loses = if fenced_ahead_of(life.at("read page 0", 0)) {
        Some("page 0 fenced")
    } else {
        (wakes <= life.at("write shard", 0)).then_some("bump lost")
    };
    let (paused, later) = &ran.ends;
    match later_loses {
        Some(end) => {
            let kept = Some(Target::of(&shard_record(2)));
            assert_eq!((paused.tenure(), name_of(later)), (kept, end), "{name}");
        }
        None => {
            let lost = ["close lost", "fence lost"].contains(&name_of(paused));
            assert!(lost, "{name}: {paused:?}");
            assert_eq!(later, &End::Resumed(Target::of(&shard_record(3))), "{name}");
        }
    }
    one_owner(&ran, &name);
}

#[test]
fn a_restart_or_a_resume_that_wakes_ahead_of_a_later_resume_s_bump_keeps_the_shard_and_loses_it_behind()
 {
    for road in [Road::Restart, Road::Resume] {
        for at in road.pages()..=road.close() {
            let paused = Paused {
                road,
                at,
                ..CLEARED
            };
            for wakes in 0..=undisturbed(paused).acts.get() {
                wakes_whole(paused, wakes);
            }
        }
    }
}

#[test]
fn a_restart_or_a_resume_closes_where_the_first_start_fences_ahead_of_it_and_behind_its_bump() {
    let roads = [Road::Restart, Road::Resume];
    let pauses: Vec<_> = (roads.into_iter())
        .flat_map(|road| (road.pages()..=road.close()).map(move |at| (road, at)))
        .collect();
    on_threads(pauses.len(), |pause| {
        let (road, at) = pauses[pause];
        let paused = Paused {
            road,
            at,
            ..CLEARED
        };
        let acts = undisturbed(paused).acts.get();
        for (first, wakes) in (0..=acts).flat_map(|one| (0..=acts).map(move |two| (one, two))) {
            for at in PAGES..=FENCE {
                let ahead = Some(Ahead { at, wakes: first });
                wakes_whole(Paused { ahead, ..paused }, wakes);
            }
        }
    });
}

#[test]
fn each_close_a_restart_loses_takes_another_writer_s_commit_and_the_next_start_with_none_serves() {
    let world = World::new(false);
    assert_eq!(Process::of(&world, FIRST).wake(Some(PAGES)), End::Stands);
    let bumped = |attempts| Target::of(&shard_record(attempts));
    for attempts in 2..=4 {
        let start = Process::of(&world, "later");
        let store = world.store.clone();
        let commit: Wake = Box::new(move || {
            let mut other = client(&store);
            let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            other.replace(&read, *read.value()).unwrap();
        });
        let wakes = &start.life.wakes;
        wakes.borrow_mut().push((Road::Restart.fence(), commit));
        let refused = End::Refused(restart::Refused {
            check: restart::Check::Confirm(StoreError::Refused(Refusal::Condition)),
            flip: None,
            recovery: Some(bumped(attempts)),
        });
        assert_eq!(start.wake(None), refused);
    }
    let next = Process::of(&world, "later").wake(None);
    assert_eq!(next, End::Restarted(bumped(5)));
}
