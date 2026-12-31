//! When a fresh start loses the reply to its first bump, it reads the shard record from the store and sends the bump
//! again where the record still holds the start's tenure at `E = 0`.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

use super::attachments::{ControlPlane, InstanceId, Unlisted};
use super::fresh::tests::{
    Card, Log, Records, fresh_of, holder, holding, plane, plane_of, records, shard_now,
    shard_record, store, volume_record,
};
use super::fresh::{Check, Refusals, Refused, SETTLE_ROUNDS, SETTLE_SPAN_US, SETTLE_WAIT_US};
use super::poll::Holder;
use super::reconcile::{Reconciler, StandbyGate};
use super::record::{Binding, LocalRecord};
use super::records::{
    Ancestry, EventKind, NamedCheckpoint, Namespace, Record, ShardRecord, Suffix, VolumeId,
    VolumeRecord, VolumeState, attachment_key,
};
use super::restart::{self, LocalSource};
use super::retire::Target;
use super::sim::{FOREIGN, Plane};
use crate::net::ownership::ShardGeneration;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Refusal, Store, StoreError, Unavailable, Write,
};
use crate::storage::store_tests::{SPARE, client, shard};

const BUMP: usize = 4;
const VOLUME_REREAD: usize = 5;
const SETTLING_READ: usize = 6;
const SECOND_BUMP: usize = 7;
const COMMANDS: [&str; 7] = [
    "host", "register", "acquire", "report", "look", "write", "read",
];
const LOST: Arm = Arm::Timeout { commit: false };

struct Exited;

/// `Stepped` runs `then` once, ahead of request `at`, counted from one. Each request advances `now_us` by `call_us`
/// and each pause by its duration. When `call_us` is `None`, `pause` returns `None`.
struct Stepped {
    inner: Shared,
    asked: Rc<Cell<usize>>,
    at: usize,
    then: Option<Box<dyn FnOnce()>>,
    call_us: Option<u64>,
    now_us: Rc<Cell<u64>>,
    read_at: Rc<RefCell<Vec<u64>>>,
    order: Log,
}

impl Stepped {
    fn over(store: &Shared, at: usize, then: impl FnOnce() + 'static) -> Self {
        Self {
            inner: store.clone(),
            asked: Rc::default(),
            at,
            then: Some(Box::new(then)),
            call_us: None,
            now_us: Rc::default(),
            read_at: Rc::default(),
            order: Log::default(),
        }
    }

    fn asks(&mut self) {
        self.asked.set(self.asked.get() + 1);
        if self.asked.get() == self.at
            && let Some(then) = self.then.take()
        {
            then();
        }
    }

    fn spends(&self) {
        let spent = self.call_us.unwrap_or(0);
        self.now_us.set(self.now_us.get() + spent);
    }
}

impl Store for Stepped {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.asks();
        self.read_at.borrow_mut().push(self.now_us.get());
        self.spends();
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.asks();
        self.order.borrow_mut().push("write");
        self.spends();
        self.inner.write(key, write)
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.call_us?;
        self.now_us.set(self.now_us.get() + us);
        Some(self.now_us.get())
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn awaiting(arms: &[Arm]) -> Shared {
    let store = store(shard_record(0), volume_record());
    for _ in 1..BUMP {
        store.schedule(Arm::Pass);
    }
    for &arm in arms {
        store.schedule(arm);
    }
    store
}

type End = Result<u32, Refused>;

struct Host {
    log: Log,
    local: Records,
    card: Card,
}

impl Host {
    fn new() -> Self {
        let log = Log::default();
        Self {
            local: records(&log),
            card: Card::new(&log),
            log,
        }
    }

    fn of_the_spare() -> Self {
        let binding = Binding {
            instance: spare_holder().instance.as_str().to_owned(),
            volume: spare_holder().volume.as_str().to_owned(),
            attachment: "vol-0b-attach".to_owned(),
        };
        let record = LocalRecord::fresh(binding, attachment_key(0).unwrap(), || Some([0xB7; 16]));
        let record = record.unwrap();
        let log = Log::default();
        let mut card = Card::new(&log);
        card.own = Some(record.pair());
        Self {
            local: holding(&log, record),
            card,
            log,
        }
    }

    fn start<S: Store>(&mut self, store: S, log: MemLog) -> End {
        self.start_as(&holder(), store, log, &mut plane())
    }

    fn start_as<S: Store>(
        &mut self,
        holder: &Holder,
        store: S,
        log: MemLog,
        plane: &mut impl ControlPlane,
    ) -> End {
        let mut client = Client::open(store, log).unwrap();
        let refusals = &mut Refusals::default();
        fresh_of(shard(), *holder)
            .run(
                &mut client,
                plane,
                &mut self.local,
                &mut self.card,
                refusals,
            )
            .map(|activated| activated.session().target().attempts)
    }

    fn commands(&self) -> Vec<&'static str> {
        let log = self.log.borrow();
        log.iter().copied().filter(|&at| at != "record").collect()
    }
}

fn spare_holder() -> Holder {
    Holder {
        volume: shard_record(0).spare.unwrap().0,
        host: super::records::Host::new(SPARE).unwrap(),
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
    }
}

struct Later {
    first: Option<Plane>,
    then: Plane,
    order: Log,
}

impl Later {
    fn new(then: Plane) -> Self {
        Self {
            first: Some(plane()),
            then,
            order: Log::default(),
        }
    }
}

impl ControlPlane for Later {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        let listed = match self.first.take() {
            Some(mut first) => first.attachments(volume),
            None => self.then.attachments(volume),
        };
        let answer = listed.as_ref().map_or("no listing", |_| "listing");
        self.order.borrow_mut().push(answer);
        listed
    }
}

fn unknown() -> End {
    Err(Refused {
        check: Check::Bump(StoreError::Unknown),
        flip: Some(Target::of(&shard_record(0))),
    })
}

fn over() -> End {
    Err(Refused {
        check: Check::Restart,
        flip: None,
    })
}

fn bumps(store: &Shared) -> usize {
    let store = store.0.borrow();
    let versions = store.versions(&Key::Shard(shard())).iter();
    let attempts: Vec<u32> = versions
        .map(|item| ShardRecord::decode(&item.value).unwrap().attempts)
        .collect();
    attempts.windows(2).filter(|pair| pair[0] < pair[1]).count()
}

fn requests_of(arms: &[Arm]) -> (End, usize) {
    let store = awaiting(arms);
    let stepped = Stepped::over(&store, 0, || ());
    let asked = Rc::clone(&stepped.asked);
    let end = Host::new().start(stepped, MemLog::default());
    (end, asked.get())
}

#[test]
fn a_lost_first_bump_is_sent_again_over_the_version_that_the_settling_read_returned() {
    let (end, undisturbed) = requests_of(&[]);
    assert_eq!(end, Ok(1));
    for lost in [LOST, Arm::Throttled { commit: false }, Arm::Unavailable] {
        assert_eq!(requests_of(&[lost]), (Ok(1), undisturbed + 3), "{lost:?}");
        let store = awaiting(&[lost]);
        let mut host = Host::new();
        assert_eq!(host.start(store.clone(), MemLog::default()), Ok(1));
        assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
        assert_eq!(host.commands(), COMMANDS, "{lost:?}");
        assert!(!host.local.refused, "{lost:?}: no retention");
    }
}

#[test]
fn a_late_copy_of_the_first_bump_wins_ahead_of_the_second_and_fails_its_condition_behind_it() {
    let (_, last) = requests_of(&[LOST]);
    for at in VOLUME_REREAD..=last {
        let store = awaiting(&[Arm::Hold]);
        let (late, landed) = (store.clone(), Rc::new(RefCell::new(Vec::new())));
        let outcomes = Rc::clone(&landed);
        let stepped = Stepped::over(&store, at, move || *outcomes.borrow_mut() = late.release());
        let mut host = Host::new();
        let end = host.start(stepped, MemLog::default());
        assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
        let landed = landed.take();
        if at <= SECOND_BUMP {
            assert!(
                matches!(landed[..], [Outcome::Committed(_)]),
                "request {at}"
            );
            assert_eq!((end, host.commands()), (over(), vec![]), "request {at}");
            assert!(!host.local.refused, "request {at}: no retention");
        } else {
            assert_eq!(landed, [Outcome::NotCommitted(Refusal::Condition)]);
            assert_eq!((end, host.commands()), (Ok(1), COMMANDS.to_vec()));
            assert!(!host.local.refused, "request {at}: no retention");
        }
    }
}

#[test]
fn a_late_copy_of_the_first_bump_fails_its_condition_behind_each_device_command() {
    for command in COMMANDS {
        let store = awaiting(&[Arm::Hold]);
        let (late, landed) = (store.clone(), Rc::new(RefCell::new(Vec::new())));
        let outcomes = Rc::clone(&landed);
        let mut host = Host::new();
        let release = move || *outcomes.borrow_mut() = late.release();
        host.card.on = Some((command, Box::new(release)));
        let end = host.start(store.clone(), MemLog::default());
        assert_eq!((end, host.commands()), (Ok(1), COMMANDS.to_vec()));
        let refused = [Outcome::NotCommitted(Refusal::Condition)];
        assert_eq!(landed.take(), refused, "{command}");
        assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
    }
}

#[test]
fn a_flip_to_another_host_ahead_of_the_settlement_leaves_the_start_with_no_session_and_no_command()
{
    for at in [VOLUME_REREAD, SETTLING_READ, SECOND_BUMP] {
        let store = awaiting(&[LOST]);
        let racing = store.clone();
        let flip = move || {
            let read = Target::of(&shard_now(&racing));
            let mut reconciler = Reconciler::new(client(&racing));
            let gate = StandbyGate::qualified();
            reconciler.flip(&gate, shard(), read).unwrap();
        };
        let mut host = Host::new();
        let end = host.start(Stepped::over(&store, at, flip), MemLog::default());
        assert_eq!((end, host.commands()), (unknown(), vec![]), "request {at}");
        let successor = shard_now(&store);
        assert_ne!(successor.owner, holder().host, "request {at}");
        assert_eq!((bumps(&store), successor.attempts), (0, 0), "request {at}");
    }
}

#[test]
fn a_paused_incarnation_of_the_host_that_wins_the_first_attempt_keeps_it() {
    for at in [VOLUME_REREAD, SETTLING_READ, SECOND_BUMP] {
        let store = awaiting(&[LOST]);
        let (shared, twin) = (store.clone(), Rc::new(RefCell::new(None)));
        let served = Rc::clone(&twin);
        let wakes = move || {
            let mut host = Host::new();
            let end = host.start(shared.clone(), MemLog::default());
            *served.borrow_mut() = Some((end, host.commands()));
        };
        let mut host = Host::new();
        let end = host.start(Stepped::over(&store, at, wakes), MemLog::default());
        assert_eq!(twin.take(), Some((Ok(1), COMMANDS.to_vec())));
        assert_eq!((end, host.commands()), (over(), vec![]), "request {at}");
        assert!(!host.local.refused, "request {at}: no retention");
        assert_eq!(shard_now(&store), shard_record(1), "request {at}");
    }
}

#[test]
fn a_start_that_ends_inside_the_settlement_leaves_no_marker_and_no_second_first_attempt() {
    for late in [false, true] {
        for at in [VOLUME_REREAD, SETTLING_READ, SECOND_BUMP, SECOND_BUMP + 1] {
            let name = format!("the process ends ahead of request {at}, late copy {late}");
            let store = awaiting(&[Arm::Hold]);
            let mut host = Host::new();
            let exits = Stepped::over(&store, at, || resume_unwind(Box::new(Exited)));
            let run = catch_unwind(AssertUnwindSafe(|| host.start(exits, MemLog::default())));
            assert!(run.is_err_and(|payload| payload.is::<Exited>()), "{name}");
            if late {
                store.release();
            }
            let left = shard_now(&store).attempts;
            assert_eq!(left, u32::from(late || at > SECOND_BUMP), "{name}");
            let issued = host.commands().len();
            if left == 0 {
                assert_eq!(
                    host.start(store.clone(), MemLog::default()),
                    Ok(1),
                    "{name}"
                );
                assert_eq!(host.commands()[issued..], COMMANDS, "{name}");
            } else {
                let restart = restart::tests::restart_of(shard(), holder());
                let refused = restart
                    .run(&mut client(&store), &host.local, &mut Card::new(&host.log))
                    .unwrap_err();
                let sent = matches!(
                    refused.check,
                    restart::Check::Unheld | restart::Check::NotHolding(_)
                );
                assert!(sent, "{name}: {refused:?}");
            }
            assert!(host.local.local().is_ok(), "{name}: no marker stands");
            store.release();
            assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
        }
    }
}

#[test]
fn a_second_bump_with_no_acknowledged_commit_goes_back_to_the_read() {
    let (_, undisturbed) = requests_of(&[]);
    for second in [
        LOST,
        Arm::Throttled { commit: false },
        Arm::Unavailable,
        Arm::Unsent,
    ] {
        let arms = [LOST, Arm::Pass, Arm::Pass, second];
        assert_eq!(requests_of(&arms), (Ok(1), undisturbed + 6), "{second:?}");
    }
    for second in [
        Arm::Timeout { commit: true },
        Arm::Throttled { commit: true },
    ] {
        let store = awaiting(&[LOST, Arm::Pass, Arm::Pass, second]);
        let mut host = Host::new();
        let end = host.start(store.clone(), MemLog::default());
        assert_eq!((end, host.commands()), (over(), vec![]), "{second:?}");
        assert!(!host.local.refused, "{second:?}");
        assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
    }
}

#[test]
fn a_record_that_another_writer_moved_at_the_first_tenure_takes_the_second_bump_at_its_version() {
    for at in [VOLUME_REREAD, SETTLING_READ, SECOND_BUMP] {
        let store = awaiting(&[Arm::Hold]);
        let other = store.clone();
        let moves = move || {
            let mut writer = client(&other);
            let read = writer.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            let next = ShardRecord {
                spare: None,
                ..*read.value()
            };
            writer.replace(&read, next).unwrap();
        };
        let mut host = Host::new();
        let end = host.start(Stepped::over(&store, at, moves), MemLog::default());
        assert_eq!(end, Ok(1), "request {at}");
        assert_eq!(store.release(), [Outcome::NotCommitted(Refusal::Condition)]);
        let stands = ShardRecord {
            spare: None,
            ..shard_record(1)
        };
        assert_eq!(
            (bumps(&store), shard_now(&store)),
            (1, stands),
            "request {at}"
        );
    }
}

#[test]
fn a_store_silent_past_the_bound_leaves_the_refusal_of_the_unknown_bump() {
    let silent = vec![Arm::Unavailable; 2 * SETTLE_ROUNDS];
    let store = awaiting(&[&[LOST][..], &silent].concat());
    let stepped = Stepped::over(&store, 0, || ());
    let asked = Rc::clone(&stepped.asked);
    let mut host = Host::new();
    let end = host.start(stepped, MemLog::default());
    assert_eq!((end, host.commands()), (unknown(), vec![]));
    assert_eq!(asked.get(), BUMP + SETTLE_ROUNDS);
    assert!(host.local.refused);
    let answers = [&[LOST][..], &silent[..SETTLE_ROUNDS - 1]].concat();
    assert_eq!(
        requests_of(&answers).0,
        Ok(1),
        "the last round's read settles"
    );
}

#[test]
fn a_slow_store_ends_the_settlement_at_its_span() {
    let call_us = 1_000_000;
    let store = awaiting(&[&[LOST][..], &[Arm::Unavailable; SETTLE_ROUNDS]].concat());
    let mut stepped = Stepped::over(&store, 0, || ());
    stepped.call_us = Some(call_us);
    let read_at = Rc::clone(&stepped.read_at);
    let mut host = Host::new();
    assert_eq!(host.start(stepped, MemLog::default()), unknown());
    assert!(host.local.refused);
    let lost_at = 4 * call_us;
    let settling: Vec<u64> = read_at.borrow()[2..]
        .iter()
        .map(|at| at - lost_at)
        .collect();
    let every_three_seconds: Vec<u64> = (0..7).map(|round| round * 3_000_000).collect();
    assert_eq!(settling, every_three_seconds);
    assert_eq!((SETTLE_WAIT_US, SETTLE_SPAN_US), (2_000_000, 20_000_000));
}

#[test]
fn a_second_bump_whose_watermark_record_fails_refuses_at_its_own_committed_attempt() {
    let store = awaiting(&[LOST]);
    let log = MemLog::default();
    let fail = Rc::clone(&log.fail);
    let mut host = Host::new();
    let stepped = Stepped::over(&store, SECOND_BUMP, move || fail.set(true));
    let end = host.start(stepped, log);
    let own = Refused {
        check: Check::Bump(StoreError::Log),
        flip: Some(Target::of(&shard_record(1))),
    };
    assert_eq!((end, host.commands()), (Err(own), vec![]));
    assert!(!host.local.refused);
    assert_eq!(shard_now(&store), shard_record(1));
}

#[test]
fn a_settling_read_that_withdraws_the_client_leaves_the_refusal_of_the_unknown_bump() {
    let store = awaiting(&[Arm::Timeout { commit: true }]);
    let log = MemLog::default();
    let fail = Rc::clone(&log.fail);
    let mut stepped = Stepped::over(&store, SETTLING_READ, move || fail.set(true));
    stepped.call_us = Some(1);
    let (asked, now_us) = (Rc::clone(&stepped.asked), Rc::clone(&stepped.now_us));
    let mut host = Host::new();
    let end = host.start(stepped, log);
    assert_eq!((end, host.commands()), (unknown(), vec![]));
    assert_eq!((asked.get(), now_us.get()), (SETTLING_READ, 6), "no pause");
    assert!(host.local.refused);
}

#[test]
fn a_host_attached_behind_the_start_s_listing_ends_the_settlement_ahead_of_a_second_bump() {
    let mut joined = plane();
    let listed = joined.listed.get_mut(&holder().volume).unwrap();
    listed.push(FOREIGN.to_owned());
    let store = awaiting(&[LOST]);
    let mut host = Host::new();
    let mut listing = Later::new(joined);
    let end = host.start_as(&holder(), store.clone(), MemLog::default(), &mut listing);
    assert_eq!((end, host.commands()), (unknown(), vec![]));
    assert_eq!((bumps(&store), shard_now(&store)), (0, shard_record(0)));
    assert!(host.local.refused, "the refusal is retained");
}

#[test]
fn a_volume_record_that_moved_behind_the_enrollment_ends_the_settlement_ahead_of_a_second_bump() {
    type Edit = fn(&mut VolumeRecord);
    let rows: [(&str, Edit); 4] = [
        ("retired", |held| held.state = VolumeState::Retired),
        ("another shard's", |held| {
            held.shard = Some(crate::net::ownership::Shard::new(shard().get() + 1).unwrap());
        }),
        ("attached to a second host", |held| {
            let era = held.events.last().unwrap().era;
            held.push(EventKind::Attach, spare_holder().host, era)
                .unwrap();
        }),
        ("with no enrolled pair", |held| held.pairs.clear()),
    ];
    for (name, edit) in rows {
        let store = awaiting(&[LOST]);
        let other = store.clone();
        let moves = move || {
            let key = Key::Volume(holder().volume);
            let item = other.0.borrow().current(&key).cloned().unwrap();
            let mut held = VolumeRecord::decode(&item.value).unwrap();
            edit(&mut held);
            let write = Write::Exact {
                expect: item.version,
                value: held.encode(),
            };
            let written = Store::write(&mut other.clone(), &key, &write);
            assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
        };
        let mut host = Host::new();
        let moved = Stepped::over(&store, VOLUME_REREAD, moves);
        let end = host.start(moved, MemLog::default());
        assert_eq!((end, host.commands()), (unknown(), vec![]), "{name}");
        assert_eq!(shard_now(&store), shard_record(0), "{name}");
        assert!(host.local.refused, "{name}: the refusal is retained");
    }
}

#[test]
fn a_listing_that_fails_inside_the_settlement_is_asked_again_in_the_next_round() {
    let store = awaiting(&[LOST]);
    let mut host = Host::new();
    let mut listing = Later::new(Plane { down: 1, ..plane() });
    let stepped = Stepped::over(&store, 0, || ());
    listing.order = Rc::clone(&stepped.order);
    let end = host.start_as(&holder(), stepped, MemLog::default(), &mut listing);
    assert_eq!((end, host.commands()), (Ok(1), COMMANDS.to_vec()));
    assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
    let through_the_second_bump = [
        "listing",
        "write",
        "write",
        "no listing",
        "listing",
        "write",
    ];
    assert_eq!(listing.order.borrow()[..6], through_the_second_bump);
}

#[test]
fn a_round_whose_reads_outlast_the_span_sends_no_bump() {
    let store = awaiting(&[&[LOST][..], &[Arm::Unavailable; 4]].concat());
    let mut stepped = Stepped::over(&store, 0, || ());
    stepped.call_us = Some(2_500_000);
    let asked = Rc::clone(&stepped.asked);
    let mut host = Host::new();
    let end = host.start(stepped, MemLog::default());
    assert_eq!((end, host.commands()), (unknown(), vec![]));
    assert_eq!(
        asked.get(),
        BUMP + 6,
        "the fifth round opens 18 s behind the lost reply and its two reads end at 23 s"
    );
    assert_eq!(shard_now(&store), shard_record(0));
}

#[test]
fn a_second_host_that_reached_its_boundary_behind_a_flip_keeps_the_shard_from_both_late_bumps() {
    let first_alone: &[Arm] = &[Arm::Hold];
    let both: &[Arm] = &[Arm::Hold, Arm::Pass, Arm::Pass, Arm::Hold];
    for (arms, at, held) in [
        (first_alone, VOLUME_REREAD, 1),
        (first_alone, SETTLING_READ, 1),
        (first_alone, SECOND_BUMP, 1),
        (both, SECOND_BUMP + 1, 2),
    ] {
        let store = awaiting(arms);
        let shared = store.clone();
        let seen = Rc::new(RefCell::new(None));
        let ran = Rc::clone(&seen);
        let flips = move || {
            let read = Target::of(&shard_now(&shared));
            let mut reconciler = Reconciler::new(client(&shared));
            reconciler
                .flip(&StandbyGate::qualified(), shard(), read)
                .unwrap();
            let mut second = Host::of_the_spare();
            let mut listed = plane_of(&spare_holder());
            let end = second.start_as(
                &spare_holder(),
                shared.clone(),
                MemLog::default(),
                &mut listed,
            );
            let owned = shard_now(&shared);
            *ran.borrow_mut() = Some((end, second.commands(), owned, shared.release()));
        };
        let mut host = Host::new();
        let end = host.start(Stepped::over(&store, at, flips), MemLog::default());
        let (second, commands, owned, late) = seen.take().expect("the second host ran");
        assert_eq!((second, commands), (Ok(1), COMMANDS.to_vec()), "{at}");
        assert_eq!(
            (owned.owner, owned.active, owned.attempts),
            (spare_holder().host, spare_holder().volume, 1),
            "{at}"
        );
        let refused = vec![Outcome::NotCommitted(Refusal::Condition); held];
        assert_eq!(late, refused, "{at}: each bump the store held");
        assert_eq!((end, host.commands()), (unknown(), vec![]), "{at}");
        assert_eq!(shard_now(&store), owned, "{at}: the second host's tenure");
        assert_eq!(bumps(&store), 1, "{at}: the second host's bump alone");
    }
}

fn landed(at: usize, writer: impl FnOnce(&Shared) + 'static) -> (End, Host, Shared) {
    let store = awaiting(&[LOST]);
    let shared = store.clone();
    let mut host = Host::new();
    let lands = Stepped::over(&store, at, move || writer(&shared));
    let end = host.start(lands, MemLog::default());
    (end, host, store)
}

fn rewritten(store: &Shared, edit: impl FnOnce(ShardRecord) -> ShardRecord) {
    let key = Key::Shard(shard());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let write = Write::Exact {
        expect: item.version,
        value: edit(ShardRecord::decode(&item.value).unwrap()).encode(),
    };
    let written = Store::write(&mut store.clone(), &key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

#[test]
fn a_record_that_reads_back_at_attempt_1_of_the_start_s_tenure_ends_it_for_the_restart() {
    let restart = Refused {
        check: Check::Restart,
        flip: None,
    };
    for at in [VOLUME_REREAD, SETTLING_READ, SECOND_BUMP] {
        let bumped = |store: &Shared| rewritten(store, |_| shard_record(1));
        let (end, host, store) = landed(at, bumped);
        assert_eq!(
            (end, host.commands()),
            (Err(restart.clone()), vec![]),
            "{at}"
        );
        assert!(!host.local.refused, "{at}: no marker");
        assert_eq!(restart.retirement(shard(), holder().volume), None);
        assert!(restart.check.restarts());
        assert_eq!((bumps(&store), shard_now(&store)), (1, shard_record(1)));
    }
}

#[test]
fn a_record_that_reads_back_at_any_other_tenure_keeps_the_refusal_of_the_unknown_bump() {
    type Moved = fn(ShardRecord) -> ShardRecord;
    let rows: [(&str, Moved); 6] = [
        ("attempt 2", |_| shard_record(2)),
        ("attempt 1 on another active volume", |_| ShardRecord {
            active: VolumeId::new("vol-0c").unwrap(),
            ..shard_record(1)
        }),
        ("attempt 1 with a checkpoint", |_| ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                slot: 0,
                session: (shard_record(1).generation.get() << 32) | 2,
                capture: 1,
                units: 1,
            }),
            ..shard_record(1)
        }),
        ("attempt 1 with a suffix", |_| ShardRecord {
            ancestry: Ancestry::new(&[Suffix {
                session: (shard_record(1).generation.get() << 32) | 2,
                start: 0,
                certified: 3,
                end: 3,
            }])
            .unwrap(),
            ..shard_record(1)
        }),
        ("attempt 1 of the next generation", |_| ShardRecord {
            generation: ShardGeneration::new(shard_record(1).generation.get() + 1).unwrap(),
            ..shard_record(1)
        }),
        ("attempt 1 of another host", |_| ShardRecord {
            owner: spare_holder().host,
            ..shard_record(1)
        }),
    ];
    for (name, moved) in rows {
        let (end, host, _) = landed(VOLUME_REREAD, move |store| rewritten(store, moved));
        assert_eq!((end, host.commands()), (unknown(), vec![]), "{name}");
        assert!(host.local.refused, "{name}: the refusal is retained");
    }
}
