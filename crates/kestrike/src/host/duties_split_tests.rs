use super::*;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::identity::Split;
use crate::failover::records::{Follow, VolumeRecord};
use crate::host::fencer_tests::{Driving, fencer_of};
use crate::host::lane::tests::{Locked, landed, locked_client};
use crate::host::plan::SplitVolumes;
use crate::host::recover::Sources;
use crate::host::recover::split::{self, Lead, Ranges};
use crate::host::recover_tests::inputs;
use crate::host::serve::Handover;
use crate::host::serve::loop_tests::{Shorted, TRUSTED, staged_on};
use crate::host::time_namespace::Source;
use crate::net::ownership::Shard;
use crate::storage::ServingClock;
use crate::storage::device::Operation;
use crate::storage::device::sim::{SimConfig, SimControl, media, sim_attached, sim_attached_on};
use crate::storage::gate_fixture::{Control, Reserving, arena_with, registry, reserving_as};
use crate::storage::store_tests::{client, seed_shard};
use crate::storage::volume_fixture::{BUFFER, MEDIA, config_for, facts_for};

const KILLED: &str = "the process is killed";

fn shards() -> [Shard; 2] {
    [shard(), Shard::new(shard().get() + 1).unwrap()]
}

#[derive(Clone, Default)]
struct Fuse {
    at: Option<u64>,
    steps: Rc<Cell<u64>>,
    blown: Rc<Cell<bool>>,
    open: Rc<Cell<bool>>,
}

impl Fuse {
    fn step(&self) {
        assert!(!self.blown.get(), "{KILLED}");
        if self.open.get() {
            return;
        }
        let step = self.steps.get();
        self.steps.set(step + 1);
        if self.at == Some(step) {
            self.blown.set(true);
            panic!("{KILLED}");
        }
    }
}

#[derive(Clone)]
struct Fused(Shared, Fuse);

impl Store for Fused {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.1.step();
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.1.step();
        self.0.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

struct Stepping {
    driving: Driving,
    control: SimControl,
    registry: Control,
    fuse: Fuse,
    seen: Cell<usize>,
}

impl Stepping {
    fn issued(&self) -> usize {
        let medium = [Operation::Read, Operation::Write].map(|op| self.control.accepted(op));
        self.registry.borrow().log.len() + medium.iter().sum::<usize>()
    }

    fn over(control: &SimControl, registry: &Control, fuse: &Fuse) -> Self {
        let clock = Self {
            driving: Driving::new(control, []),
            control: control.clone(),
            registry: registry.clone(),
            fuse: fuse.clone(),
            seen: Cell::new(0),
        };
        clock.seen.set(clock.issued());
        clock
    }
}

impl ServingClock for Stepping {
    fn now_us(&self) -> Option<u64> {
        let issued = self.issued();
        if issued > self.seen.replace(issued) {
            self.fuse.step();
        }
        self.driving.now_us()
    }
}

struct World {
    store: Shared,
    media: Media,
    registry: Control,
    local: RefCell<fresh_tests::Records>,
    held: [RefCell<Held>; 2],
    rounds: Cell<u64>,
    _split: SplitVolumes,
}

fn leads() -> ShardRecord {
    ShardRecord {
        standby: None,
        spare: None,
        follow: Some(Follow {
            leader: shard(),
            range: Split::new(2, 0).unwrap(),
            under: 0,
        }),
        ..fresh_tests::shard_record(0)
    }
}

impl World {
    fn new() -> Self {
        let _split = SplitVolumes::admitted();
        let store = Shared::new();
        seed_shard(&store, leads());
        let volume = VolumeRecord {
            layout: layout(),
            ..fresh_tests::volume_record()
        };
        let key = Key::Volume(volume.volume);
        client(&store).create::<VolumeRecord>(key, volume).unwrap();
        Self {
            store,
            media: media(2 * MEDIA),
            registry: registry(),
            local: RefCell::new(fresh_tests::records(&fresh_tests::Log::default())),
            held: Default::default(),
            rounds: Cell::new(0),
            _split,
        }
    }

    fn record(&self, range: usize) -> Option<ShardRecord> {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Shard(shards()[range]))?;
        Some(ShardRecord::decode(&item.value).unwrap())
    }

    fn disk(&self, range: Option<u64>) -> (Reserving, SimControl) {
        let facts = facts_for(2 * MEDIA, BUFFER);
        let (disk, control) = match range {
            None => {
                let capacity = 2 * MEDIA;
                let config = SimConfig {
                    capacity,
                    ..config_for(7)
                };
                sim_attached(config, self.media.clone(), facts)
            }
            Some(at) => sim_attached_on(config_for(7), self.media.clone(), facts, at * MEDIA),
        };
        let own = fresh_tests::own();
        (reserving_as(disk, &self.registry, own, 1), control)
    }

    fn lead(&self, fuse: &Fuse) -> Result<Lead<Reserving>, Exit> {
        let (disk, control) = self.disk(None);
        let clock = Stepping::over(&control, &self.registry, fuse);
        let arena = arena_with(16, 9);
        let fencer = fencer_of(disk, fresh_tests::own(), &arena, &clock);
        let mut client =
            Client::open(Fused(self.store.clone(), fuse.clone()), MemLog::default()).unwrap();
        let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        let lead = split::lead(
            (&HostGate::qualified(), &Source::INITIAL),
            Ranges {
                count: 2,
                length: MEDIA,
                followers: &shards()[1..],
            },
            &inputs(),
            |_, _, _, _| Ok(()),
            Sources {
                client: &mut client,
                local: &mut *self.local.borrow_mut(),
                plane: &mut fresh_tests::plane(),
                refusals: &mut Default::default(),
            },
            fencer,
            (&mut status, 0),
        );
        lead.map_err(|ended| ended.exit)
    }
}

fn ranged<R>(
    world: &World,
    (lead, fuse): (&Lead<Reserving>, &Fuse),
    range: usize,
    body: impl for<'w> FnOnce(Result<Stage<'w>, Shorted<'w>>) -> R,
) -> R {
    let own = shards()[range];
    let part = lead.parts.part(range);
    let part = part.expect("the range has its part");
    let (disk, control) = world.disk(Some(range as u64));
    let clock = Stepping::over(&control, &world.registry, fuse);
    let link = crate::host::link::Link::default();
    let handover = Handover {
        shard: own,
        ..crate::host::serve::tests::unread(&link)
    };
    let store = Fused(world.store.clone(), fuse.clone());
    staged_on(
        (
            world.store.clone(),
            world.media.clone(),
            world.registry.clone(),
        ),
        (|| crate::storage::warm_sim::storage(1), 0, TRUSTED),
        (clock, |arena, clock, serving| {
            let clock: &Stepping = clock;
            let fencer = fencer_of(disk, fresh_tests::own(), arena, clock);
            let mut client = Client::open(store, MemLog::default()).unwrap();
            let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
            let tenure = split::opened(
                (&HostGate::qualified(), &Source::INITIAL),
                part,
                &inputs().of_shard(own),
                &mut client,
                fencer,
                serving,
                (&mut status, 0),
            );
            let tenure =
                tenure.unwrap_or_else(|ended| panic!("range {range} ended {:?}", ended.exit));
            (*tenure, control)
        }),
        (None, handover),
        body,
    )
}

fn payload(range: usize, n: u8, round: u64) -> Vec<u8> {
    let mut bytes = [0x30 + range as u8; 40];
    bytes[1..9].copy_from_slice(&round.to_le_bytes());
    bytes[9] = n;
    [&object_key(n)[..4], &bytes[..]].concat()
}

fn tenure(world: &World, range: usize, stage: Stage<'_>, keys: &[u8]) -> Result<(), String> {
    let client = client(&stage.store);
    let lane = Lane::inline(client, stage.storage);
    tenure_in(world, range, (stage, lane), keys)
}

fn tenure_in<S: Store, L: crate::storage::store::WatermarkLog>(
    world: &World,
    range: usize,
    (mut stage, lane): (Stage<'_>, Lane<'_, S, L, TestPlatform>),
    keys: &[u8],
) -> Result<(), String> {
    let _reserve = plan_reserve_in_small();
    let mut duties = step_duties_in(lane, Some(policy_every(1_000_000)), STEP_US);
    duties.periods =
        crate::host::duties::tests::brisk_periods().with_step(NonZeroU64::new(STEP_US).unwrap());
    let storage = stage.storage;
    let round = world.rounds.get();
    let failure = RefCell::new(None::<String>);
    let (read, done) = (Cell::new(false), Cell::new(false));
    let mut wanted = KEYS;
    let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
    let (mut filled, mut filling, mut behind) = (0, None, None);
    let mut turns = 0;
    let (served, _) = stage.serve_until(
        |rounds, _, stop| {
            let active = rounds.client.borrow().state() == SessionState::Active;
            if active && pending.is_none() && !read.get() {
                match wanted.next() {
                    Some(n) => pending = Some((n, rounds.get(n), Vec::new())),
                    None => read.set(true),
                }
            }
            if let Some((n, id, bytes)) = pending.as_mut()
                && let Some(outcome) = rounds.fetched(*id, bytes)
            {
                let got = (*n, outcome, std::mem::take(bytes));
                if let Err(wrong) = judged(&world.held[range].borrow(), got) {
                    failure.replace(Some(format!("range {range}: {wrong}")));
                }
                pending = None;
            }
            if done.get() || failure.borrow().is_some() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            landed(&duties.lane);
            tick_fills(storage, now);
            turns += 1;
            if turns > CYCLE_TURNS {
                let idle = storage.with_suffix(|log| log.idle());
                failure.replace(Some(format!(
                    "range {range} stalled at fill {filled}: read {}, open {:?}, idle {idle:?}",
                    read.get(),
                    duties.open
                )));
            }
            if duties.open != Open::Opened || !read.get() || done.get() {
                return exit;
            }
            if let Some(&n) = keys.get(filled) {
                let bytes = payload(range, n, round);
                match fill(owner, storage, &mut filling, (n, &bytes)) {
                    Some(Ok(())) => {
                        world.held[range].borrow_mut().insert(n, bytes);
                        filled += 1;
                    }
                    Some(Err(FillPublishError::History(_) | FillPublishError::Superseded))
                    | None => {}
                    Some(Err(other)) => {
                        failure.replace(Some(format!("range {range}: fill of {n}: {other:?}")));
                    }
                }
                return exit;
            }
            let published = (duties.capture.as_ref()).map_or(0, |capture| capture.published);
            let from = *behind.get_or_insert(published);
            let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
            done.set(idle && (keys.is_empty() || published > from));
            exit
        },
    );
    drop(duties.end());
    if let Some(failure) = failure.take() {
        return Err(failure);
    }
    match served.exit {
        Exit::Stopped => Ok(()),
        exit => Err(format!("range {range} ended {exit:?}")),
    }
}

fn life(world: &World, at: Option<u64>, keys: &[u8]) -> Result<bool, String> {
    let fuse = Fuse {
        at,
        ..Fuse::default()
    };
    world.rounds.set(world.rounds.get() + 1);
    let ran = crate::sim::unwind::caught(|| {
        let lead = (world.lead(&fuse)).map_err(|exit| format!("the holder ended {exit:?}"))?;
        ranged(world, (&lead, &fuse), 0, |first| {
            let first = first.map_err(|short| format!("range 0: {:?}", short.unbrought.exit))?;
            ranged(world, (&lead, &fuse), 1, |second| {
                let second = second.map_err(|short| format!("range 1: {:?}", short.unbrought.exit));
                let second = second?;
                fuse.open.set(true);
                tenure(world, 1, second, keys)
            })?;
            tenure(world, 0, first, keys)
        })
    });
    match (fuse.blown.get(), ran) {
        (true, _) => Ok(false),
        (false, Ok(ended)) => ended.map(|()| true),
        (false, Err(panicked)) => Err(panicked),
    }
}

fn history(at: Option<u64>) -> Result<[bool; 2], String> {
    let world = World::new();
    let step = |what: &str, ran: Result<bool, String>| {
        ran.map_err(|wrong| format!("a kill at step {at:?}: {what}: {wrong}"))
    };
    let first = !step("the first start", life(&world, at, &[]))?;
    step("the fills", life(&world, None, &[1, 2, 3]))?;
    let again = !step("the restart", life(&world, at, &[]))?;
    step("behind it", life(&world, None, &[4, 5, 6]))?;
    let warm = |range| {
        world
            .record(range)
            .is_some_and(|record| record.checkpoint.is_some())
    };
    if !(warm(0) && warm(1)) {
        return Err("premise: each range names a checkpoint of its own".to_owned());
    }
    step("the last reads", life(&world, None, &[]))?;
    Ok([first, again])
}

#[test]
fn two_owners_of_one_volume_killed_at_each_step_of_a_start_open_again_warm_and_serve_no_wrong_byte()
{
    assert_eq!(
        history(None),
        Ok([false; 2]),
        "premise: an unkilled history"
    );
    let mut killed = [0; 2];
    for at in 0.. {
        let took = history(Some(at)).unwrap_or_else(|wrong| panic!("{wrong}"));
        for (killed, took) in killed.iter_mut().zip(took) {
            *killed += u32::from(took);
        }
        if took == [false; 2] {
            break;
        }
    }
    assert!(killed.iter().all(|killed| *killed > 20), "{killed:?} steps");
}

impl World {
    fn commits(&self) -> usize {
        let store = self.store.0.borrow();
        store.keys().map(|key| store.commit_count(key)).sum()
    }

    fn sent(&self) -> Vec<&'static str> {
        crate::host::fencer_tests::commands(&self.registry)
    }

    fn led_by(self, edit: impl FnOnce(ShardRecord) -> ShardRecord) -> Self {
        let world = Self {
            store: Shared::new(),
            ..self
        };
        seed_shard(&world.store, edit(leads()));
        let volume = VolumeRecord {
            layout: layout(),
            ..fresh_tests::volume_record()
        };
        let key = Key::Volume(volume.volume);
        client(&world.store)
            .create::<VolumeRecord>(key, volume)
            .unwrap();
        world
    }

    fn open(&self, lead: &Lead<Reserving>, range: usize) -> Result<ShardRecord, (Exit, usize)> {
        let (disk, control) = self.disk(Some(range as u64));
        let clock = Stepping::over(&control, &self.registry, &Fuse::default());
        let arena = arena_with(16, 9);
        let mut client = Client::open(self.store.clone(), MemLog::default()).unwrap();
        let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        let opened = split::opened(
            (&HostGate::qualified(), &Source::INITIAL),
            lead.parts.part(range).expect("the range has its part"),
            &inputs().of_shard(shards()[range]),
            &mut client,
            fencer_of(disk, fresh_tests::own(), &arena, &clock),
            Box::new(crate::storage::gate_fixture::Ticking::default()),
            (&mut status, 0),
        );
        match opened {
            Ok(tenure) => {
                let record = self.record(range).unwrap();
                assert_eq!(
                    tenure.target(),
                    crate::failover::retire::Target::of(&record)
                );
                Ok(record)
            }
            Err(ended) => Err((ended.exit, control.accepted(Operation::Write))),
        }
    }
}

#[test]
fn each_range_opens_behind_one_report_of_its_own_and_range_1_under_the_attempt_that_range_0_serves()
{
    let world = World::new();
    let start = |first: &[&str], attempts: u32| {
        let before = world.sent().len();
        let lead = world.lead(&Fuse::default()).expect("the holder's start");
        assert_eq!(world.sent()[before..], *first);
        for range in 0..2 {
            let sent = world.sent().len();
            let record = world.open(&lead, range).expect("the range opens");
            assert_eq!(world.sent()[sent..], ["report"], "range {range}");
            let under = record.follow.map(|follow| follow.under);
            let wanted = [(attempts, Some(0)), (attempts, Some(attempts))][range];
            assert_eq!((record.attempts, under), wanted, "range {range}");
        }
        assert!(lead.parts.part(0).is_none(), "range 0 has one part");
        assert!(lead.parts.part(2).is_none());
    };
    start(&["register", "acquire", "report"], 1);
    start(&["report", "preempt", "report"], 2);
    start(&["report", "preempt", "report"], 3);
}

#[test]
fn a_start_of_a_split_volume_refuses_a_standby_a_spare_and_another_split_ahead_of_every_write() {
    let host = crate::failover::takeover::tests::c_host();
    let volume = crate::failover::records::VolumeId::new("vol-0fedcba9876543210").unwrap();
    let ranged = |leader, count, index| {
        Some(Follow {
            leader,
            range: Split::new(count, index).unwrap(),
            under: 0,
        })
    };
    type Edit<'e> = Box<dyn FnOnce(ShardRecord) -> ShardRecord + 'e>;
    let cases: [(&str, Edit<'_>); 4] = [
        (
            "names a standby or a spare",
            Box::new(move |record| ShardRecord {
                standby: Some(host),
                ..record
            }),
        ),
        (
            "names a standby or a spare",
            Box::new(move |record| ShardRecord {
                spare: Some((volume, host)),
                ..record
            }),
        ),
        (
            "belongs to one owner",
            Box::new(|record| ShardRecord {
                follow: None,
                ..record
            }),
        ),
        (
            "is of another split",
            Box::new(|record| ShardRecord {
                follow: ranged(shard(), 4, 0),
                ..record
            }),
        ),
    ];
    for (words, edit) in cases {
        let world = World::new().led_by(edit);
        let before = world.commits();
        match world.lead(&Fuse::default()).map(drop) {
            Err(Exit::Fault(why)) => assert!(why.contains(words), "{words}: {why}"),
            other => panic!("{words}: {other:?}"),
        }
        assert_eq!((world.commits(), world.sent()), (before, vec![]), "{words}");
    }
}

#[test]
fn a_record_of_range_1_that_follows_another_leader_ends_the_start_before_a_range_is_lent() {
    let world = World::new();
    let stray = ShardRecord {
        shard: shards()[1],
        follow: Some(Follow {
            leader: Shard::new(shard().get() + 7).unwrap(),
            range: Split::new(2, 1).unwrap(),
            under: 0,
        }),
        ..leads()
    };
    seed_shard(&world.store, stray);
    match world.lead(&Fuse::default()).map(drop) {
        Err(Exit::Fault(why)) => assert!(why.contains("another leader or range"), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(world.record(1), Some(stray), "the stray record stands");
}

#[test]
fn a_used_range_whose_record_was_lost_stays_shut_at_every_later_start() {
    let generation = |g| crate::net::ownership::ShardGeneration::new(g).unwrap();
    let world = World::new().led_by(|record| ShardRecord {
        generation: generation(2),
        ..record
    });
    assert_eq!(life(&world, None, &[1, 2, 3]), Ok(true));
    let lost = shards()[1];
    let kept = {
        let held = world.store.0.borrow();
        let mut kept = crate::storage::store::sim::SimStore::new();
        kept.namespace = held.namespace;
        for key in held.keys() {
            if matches!(key, Key::Shard(of) | Key::Page(of, _) if *of == lost) {
                continue;
            }
            for item in held.versions(key) {
                let write = match kept.current(key) {
                    None => Write::Create(item.value.clone()),
                    Some(now) => Write::Exact {
                        expect: now.version,
                        value: item.value.clone(),
                    },
                };
                assert!(matches!(kept.write(key, &write), Outcome::Committed(_)));
            }
        }
        kept
    };
    *world.store.0.borrow_mut() = kept;
    let used = || world.media.borrow()[MEDIA as usize..].to_vec();
    let bytes = used();
    let shut = |record: Option<ShardRecord>| {
        for start in 0..3 {
            match world.lead(&Fuse::default()).map(drop) {
                Err(Exit::Fault(why)) => assert!(why.contains("range 1 has no tenure"), "{why}"),
                other => panic!("start {start}: {other:?}"),
            }
            assert_eq!(world.record(1), record, "start {start}");
            assert!(used() == bytes, "start {start} wrote to range 1");
        }
    };
    shut(None);
    let unfollowed = ShardRecord {
        shard: lost,
        follow: Some(Follow {
            leader: shard(),
            range: Split::new(2, 1).unwrap(),
            under: 0,
        }),
        generation: generation(2),
        ..leads()
    };
    let of_another_generation = ShardRecord {
        generation: generation(1),
        attempts: 1,
        follow: unfollowed
            .follow
            .map(|follow| Follow { under: 1, ..follow }),
        ..unfollowed
    };
    let kept = world.store.0.borrow().clone();
    for record in [unfollowed, of_another_generation] {
        *world.store.0.borrow_mut() = kept.clone();
        seed_shard(&world.store, record);
        shut(Some(record));
    }
}

#[test]
fn an_incarnation_over_a_lent_driver_opens_its_part_and_with_no_part_ends_ahead_of_every_request() {
    use crate::host::fencer::Seated;
    use crate::host::incarnation::{Announce, Begun, Device, Waiting, begin};
    use crate::host::recover::Role;
    let world = World::new();
    let lead = world.lead(&Fuse::default()).expect("the holder's start");
    let fuse = Fuse::default();
    let begun = |part: Option<crate::host::recover::split::Part>| {
        let link = crate::host::link::Link::default();
        let (disk, control) = world.disk(Some(1));
        let clock = Stepping::over(&control, &world.registry, &Fuse::default());
        let arena = arena_with(16, 9);
        let store = Fused(world.store.clone(), fuse.clone());
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
        let stop = std::sync::atomic::AtomicBool::new(false);
        let own = fresh_tests::own();
        let begun = begin(
            (
                &HostGate::qualified(),
                &crate::failover::reconcile::StandbyGate::qualified(),
                &Source::INITIAL,
            ),
            &Announce {
                link: &link,
                run: crate::host::link::tests::run(2),
                ended: None,
                unsettled: false,
                tries: std::num::NonZeroU32::MIN,
                taken_us: 0,
            },
            (
                &inputs().of_shard(shards()[1]),
                &|_| None,
                crate::failover::records::Execution::new([0; 8]),
                |_: &mut Client<Fused, MemLog>, _, _: &VolumeRecord, _: &ShardRecord| Ok(()),
            ),
            Sources {
                client: &mut client,
                local: &mut *world.local.borrow_mut(),
                plane: &mut fresh_tests::plane(),
                refusals: &mut Default::default(),
            },
            Device {
                connect: Seated {
                    part,
                    connect: || Ok((disk, own)),
                },
                arena: &arena,
                clock: &clock,
                single: None,
            },
            Box::new(crate::storage::gate_fixture::Ticking::default()),
            (&mut status, || 0),
            Waiting {
                stop: &stop,
                period: |_| true,
                now: || 0,
                window_us: 0,
                persist: |_| unreachable!("a range's thread enrolls nothing"),
                attached: &mut || true,
            },
        );
        match begun {
            Begun::Tenure { tenure, role } => Ok((tenure.target().attempts, role)),
            Begun::Ended(ended) => Err((ended.exit, ended.parking)),
        }
    };
    let sent = world.sent().len();
    assert_eq!(begun(None), Err((Exit::Rerun(Rerun::Unactivated), None)));
    assert_eq!((fuse.steps.get(), world.sent().len()), (0, sent));
    assert_eq!(begun(lead.parts.part(1)), Ok((1, Role::Restart)));
    assert_eq!(
        begun(lead.parts.part(1)),
        Ok((2, Role::Restart)),
        "again in place"
    );
}

#[test]
fn a_leading_tenure_that_another_write_ended_opens_neither_range() {
    for range in 0..2 {
        let world = World::new();
        let lead = world.lead(&Fuse::default()).expect("the holder's start");
        let mut other = client(&world.store);
        let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        other.bump(&read).unwrap();
        let opened = world.open(&lead, range).map(drop);
        assert_eq!(opened, Err((Exit::Deposed, 0)), "range {range}");
    }
}

#[test]
fn a_store_lane_with_a_thread_of_its_own_publishes_the_checkpoint_of_each_range() {
    for range in 0..2 {
        let (world, fuse) = (World::new(), Fuse::default());
        world.rounds.set(1);
        let lead = world.lead(&fuse).expect("the holder's start");
        let checkpoint = ranged(&world, (&lead, &fuse), range, |stage| {
            let stage = stage.unwrap_or_else(|_| panic!("range {range} opens"));
            let store = Locked::of(&stage.store);
            let storage = stage.storage;
            std::thread::scope(|scope| {
                let lane = Lane::start(
                    &HostGate::qualified(),
                    scope,
                    &mut Some(locked_client(&store)),
                    storage,
                    crate::storage::CpuSet::current().unwrap(),
                );
                let lane = lane.expect("the lane's thread starts");
                tenure_in(&world, range, (stage, lane), &[1, 2, 3])
            })?;
            let read = locked_client(&store).read::<ShardRecord>(Key::Shard(shards()[range]));
            Ok::<_, String>(read.unwrap().value().checkpoint)
        });
        assert!(
            matches!(checkpoint, Ok(Some(_))),
            "range {range}: {checkpoint:?}"
        );
    }
}
