//! An `ebs` owner whose file states the rates of a fast volume, with a table of 956,874 keys. The load runs in virtual
//! time on the simulated volume, beside a store that answers in 20 ms.

use std::sync::atomic::Ordering;

use super::{
    DeviceKind, LAB, LIMITS, LISTED, LISTING_US, PUTS, ROUND_LASTS_US, ROUND_US, Reach, Role,
    Round, SLOTS, SOURCES, Stepping, TURNS, Upload, UploadOutcome, Volume, VolumeRecord, WINDOW,
    configured, created, first_generation, fresh_tests, media, numbered, nvme_facts, planned,
    planned_on, put, recorded_on, shared_table, single, single_reach_serving, tenure_under,
    turning_key, volume_record,
};
use crate::failover::records::Layout;
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::owner_tests::OWNER;
use crate::storage::{Rest, WorkBudget};

const KEYS: u64 = 956_874;
/// The PUTs that each of two clients keeps in flight: half of the plan's small places.
const EACH: usize = 104;
/// The turns of an owner that one round of 100 microseconds stands for.
const OWNER_TURNS: u32 = 8;

fn rated(volume_iops: u64, volume_bytes_per_sec: u64) -> Config {
    Config {
        volume_iops: Some(volume_iops),
        volume_bytes_per_sec: Some(volume_bytes_per_sec),
        ..unrated()
    }
}

fn unrated() -> Config {
    Config {
        endpoint: OWNER.endpoint,
        keys_max: KEYS,
        volume_bytes: 6 << 32,
        object_bytes: 241_059,
        ..configured()
    }
}

struct Set;

impl Drop for Set {
    fn drop(&mut self) {
        SLOTS.set(None);
        SOURCES.set(None);
        WINDOW.set(None);
        LIMITS.set(None);
        LISTING_US.set(None);
        TURNS.set(1);
        ROUND_LASTS_US.set(ROUND_US);
    }
}

/// What a load of PUTs met on a full table.
#[derive(Debug)]
struct Load {
    offered: u32,
    published: u64,
    evicted: u64,
    least_free: usize,
    /// The longest time from the storage's ask for a certified end to the end's rise in the store, in microseconds,
    /// and the commits of the shard record in it.
    longest_ask: (u64, u64),
    /// When each span of 5 ms or more with no published PUT ended, and its length, in microseconds.
    stands: Vec<(u64, u64)>,
    /// The checkpoints that passes published over the load.
    passes: u32,
    /// The most blocks that the suffix's reserved end stood past its head at a turn, which a start behind a crash there
    /// reads beside its replay.
    farthest: u64,
    /// The head at rest behind the load, and the reserved end that the store holds once a step certified that head.
    rest: (u64, u64),
    puts: crate::net::PutReport,
}

/// An owner and its load: `kind` is the device kind its volume is mapped to, `stated` whether its file states the
/// volume's rates, `body` the bytes of a PUT, `each` the PUTs that each of two clients keeps in flight, `rate` the
/// PUTs a second, and `long_removals` whether the journal names each removed object by its key, as on a kind whose
/// removals the plan does not shorten.
#[derive(Debug, Clone, Copy)]
struct Loaded {
    kind: Option<DeviceKind>,
    stated: bool,
    body: usize,
    each: usize,
    rate: u64,
    round_us: u64,
    turns: u32,
    long_removals: bool,
}

const DRIVE: Loaded = Loaded {
    kind: Some(DeviceKind::Nvme),
    stated: false,
    body: 1_000,
    each: 11,
    rate: 80_910,
    round_us: ROUND_US,
    turns: OWNER_TURNS,
    long_removals: false,
};

const FAST_DRIVE: Loaded = Loaded {
    rate: 250_000,
    round_us: 10,
    turns: 1,
    ..DRIVE
};

const FAST_EBS: Loaded = Loaded {
    kind: None,
    stated: true,
    body: 1_000,
    each: EACH,
    rate: 100_000,
    round_us: ROUND_US,
    turns: OWNER_TURNS,
    long_removals: false,
};

/// The PUTs of `loaded` for `span_us`, each of a key of its own, over a volume that holds as many objects as it takes,
/// so each PUT evicts one. The store answers a call in `store_us`, and a view is read each `view_us`. A round of 100
/// microseconds stands for eight turns: the owner's one turn has the caps of eight, and the script makes the seven
/// maintenance calls it leaves out, each at the storage's least, which an owner with room gives a call. On the simulated
/// volume a device command takes two rounds.
fn puts_on_a_full_table(loaded: Loaded, span_us: u64, (store_us, view_us): (u64, u64)) -> Load {
    let _memory = super::holding_mib(match loaded.rate {
        250_000.. => 860,
        _ if span_us > 500_000 => 650,
        _ => 630,
    });
    let Loaded {
        kind,
        stated,
        body,
        each,
        rate,
        round_us,
        turns,
        long_removals,
    } = loaded;
    let config = match stated {
        true => rated(256_000, 4_194_304_000),
        false => unrated(),
    };
    let plan = match kind {
        Some(kind) => planned_on(&config, kind),
        None => planned(&config),
    };
    let mut plan = plan.expect("the configuration plans");
    if long_removals {
        plan.configured.volume.short_removals = false;
        let storage = plan.configured.validate();
        plan.storage = storage.expect("the plan's storage in the long form");
    }
    let single_reach = matches!(kind, Some(DeviceKind::Nvme | DeviceKind::Hdd));
    let volume = match kind {
        Some(DeviceKind::Hdd) => super::rotating(&plan, config.volume_bytes),
        Some(DeviceKind::Nvme) => {
            let record = VolumeRecord {
                layout: plan.layout(),
                ..volume_record()
            };
            let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
            Volume {
                store: created(shard, |shared| fresh_tests::store(shared, record)),
                media: media(config.volume_bytes),
                registry: shared_table(Vec::new()),
            }
        }
        _ => Volume::fresh(&plan, config.volume_bytes),
    };
    let _set = Set;
    SLOTS.set(Some(each as u32));
    SOURCES.set(Some(256));
    WINDOW.set(Some(16));
    TURNS.set(turns);
    if !single_reach {
        LIMITS.set(Some(config.limits));
    }
    let object = vec![0x5A_u8; body];
    let mut lanes: Vec<(Upload, Option<u32>)> = vec![(None, None); 2 * each];
    let (mut placed, mut began, mut last_us) = (false, None::<u64>, 0_u64);
    let (mut offered, mut published, mut evicted) = (0_u32, 0_u64, 0_u64);
    let (mut least_free, mut stands) = (usize::MAX, Vec::new());
    let (mut raised, mut asked, mut longest_ask) = (0_u64, None::<(u64, u64)>, (0_u64, 0_u64));
    let (mut cut, mut passes, mut farthest) = (None::<u64>, 0_u32, 0_u64);
    let mut rest = (0_u64, 0_u64);
    let script = &mut |round: &mut Round<'_, '_>| {
        round.control.clear_capture();
        if !std::mem::replace(&mut placed, true) {
            let work = || WorkBudget::new(1 << 16);
            for n in 0..KEYS {
                let Ok(claim) = round.storage.reserve(Some(4), Some(body), &mut work()) else {
                    break;
                };
                let Ok(bound) = claim.complete(numbered(n), u64::MAX, &mut work()) else {
                    panic!("object {n} binds");
                };
                assert!(bound.publish(4, &mut work()).is_ok(), "object {n}");
            }
            if !single_reach {
                round.pace.set(2);
            }
            return;
        }
        if round.storage.with_suffix(|log| log.is_open()) != Ok(true) {
            return;
        }
        let now = round.now;
        volume.blank_behind(&plan.layout(), now);
        let elapsed = now
            - *began.get_or_insert_with(|| {
                LISTED.set(0);
                now
            });
        ROUND_LASTS_US.set(round_us);
        for _ in 1..turns {
            let least = round.storage.maintain_minimum();
            let called = round.storage.maintain(&mut WorkBudget::new(least));
            called.expect("a live storage serves a maintenance call");
        }
        let domain = round.storage.domain_report().expect("the domain reads");
        least_free = least_free.min(domain.free_slots);
        let shard = volume.shard();
        let own = (shard.ancestry.as_slice().last()).copied();
        let head = round
            .storage
            .with_suffix(|log| log.head())
            .expect("the log");
        farthest = farthest.max(own.map_or(0, |own| own.end.saturating_sub(head)));
        passes += u32::from(cut.replace(shard.cut).is_some_and(|cut| cut != shard.cut));
        let certified = own.map_or(0, |own| own.certified);
        let commits = super::shard_commits(&volume);
        if certified != raised {
            raised = certified;
            if let Some((from, before)) = asked.take() {
                longest_ask = longest_ask.max((now - from, commits - before));
            }
        } else if round.storage.asks_certified() {
            asked.get_or_insert((now, commits));
        }
        let due = elapsed.min(span_us) * rate / 1_000_000;
        for (client, lanes) in round.clients.iter_mut().zip(lanes.chunks_mut(each)) {
            for _ in 0..TURNS.get() {
                client.poll(now);
                for (upload, lane) in lanes.iter_mut() {
                    if lane.is_none() && u64::from(offered) < due {
                        offered += 1;
                        *lane = Some(offered);
                    }
                    let Some(name) = *lane else {
                        continue;
                    };
                    let key = (turning_key(name), 0);
                    if let Some(end) = put(client, upload, key, &object, now).0 {
                        *lane = None;
                        if end == UploadOutcome::Published {
                            published += 1;
                            if elapsed - last_us >= 5_000 {
                                stands.push((elapsed, elapsed - last_us));
                            }
                            last_us = elapsed;
                        }
                    }
                }
            }
        }
        let rests = own.is_some_and(|own| own.certified == head);
        if elapsed >= span_us && rests && lanes.iter().all(|(_, lane)| lane.is_none()) {
            rest = (head, own.map_or(0, |own| own.end));
            evicted = round.storage.maintain_totals().evicted;
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us,
        view_us,
        walk_slots: Some(410),
        ..LAB
    };
    let serving = (2, Some(stepping));
    let exit = match kind.filter(|_| single_reach) {
        Some(kind) => {
            let facts = match kind {
                DeviceKind::Hdd => super::hdd_facts(config.volume_bytes),
                _ => nvme_facts(config.volume_bytes),
            };
            let device = (kind, facts);
            let held = (config.volume_bytes, &volume);
            single_reach_serving(device, &plan, held, serving, script)
        }
        None => {
            let fresh = (Role::Fresh, &volume);
            tenure_under(&plan, config.volume_bytes, fresh, serving, script).0
        }
    };
    assert_eq!(exit, Exit::Stopped);
    let puts = PUTS.get().expect("the owner's report");
    Load {
        offered,
        published,
        evicted,
        least_free,
        longest_ask,
        stands,
        passes,
        farthest,
        rest,
        puts,
    }
}

/// A volume that an earlier build laid out holds 7,016 slots above its keys and the 64 spare ones: 963,954 entries,
/// four slots of 23,513 units, the nine units of the prefix and 16,384 blocks, with three more by which the prefix
/// rounds to the root's four units.
const STANDING: Layout = Layout {
    units: 9 + 4 * 23_513 + 16_387,
    slots: 4,
    slot_units: 23_513,
    entries: 956_874 + 64 + 7_016,
};

/// The room of an `ebs` owner follows the rate its file states, where that is more than it keeps with none stated, and
/// moves no layout. At 4,194,304,000 bytes a second
/// the marks hold 176,128 units and 18,576 slots, and at 131,072,000 they hold 5,504 of each on a volume mapped to no kind. The storage is told 80
/// of those 172 ms, and asks for a step at half of that. The free-slot mark is one slot in 1,024 of
/// the 956,938 that no removal is counted in, 934, with the room's slots above: 19,510, and 7,080 where the 6,438 lie
/// inside the slots that the layout keeps beside its keys. With no rate stated a mapped volume keeps what its kind's
/// greatest rate retires in 172 ms, 167,968 units and 10,058 slots, and at 131,072,000 bytes a second
/// it keeps them as well.
///
/// A mapped volume that kept its kind's reserve under a greater stated rate fails its row, and so does one that a lower
/// stated rate took it from. A layout whose slots followed
/// the rest's time refuses the standing volume.
#[test]
fn an_ebs_volume_that_stands_plans_over_its_own_layout_and_rests_by_the_rate_its_file_states() {
    let fast = rated(256_000, 4_194_304_000);
    let slow = rated(3_000, 131_072_000);
    let mapped = Some(DeviceKind::Ebs);
    let rows = [
        (&fast, None, (81_920, 8_640), 934 + 18_576),
        (&fast, mapped, (81_920, 8_640), 934 + 18_576),
        (&slow, None, (2_560, 2_560), 7_080),
        (&slow, mapped, (78_125, 7_016), 934 + 10_058),
        (&unrated(), None, (1_638, 1_638), 7_080),
        (&unrated(), mapped, (78_125, 7_016), 934 + 10_058),
    ];
    for (config, kind, (units, slots), floor) in rows {
        let row = format!(
            "{:?} bytes a second on {kind:?}",
            config.volume_bytes_per_sec
        );
        let plan = recorded_on(config, kind, &STANDING);
        let plan = plan.unwrap_or_else(|refused| panic!("{row}: {refused}"));
        assert_eq!(plan.layout(), STANDING, "{row}");
        assert_eq!(plan.rest, Rest { units, slots }, "{row}");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        assert_eq!(marks.min_free_slots, floor, "{row}");
        let new = match kind {
            Some(kind) => planned_on(config, kind),
            None => planned(config),
        };
        let new = new.expect("a new volume plans").layout();
        let longer = match config.volume_iops {
            Some(_) => 65_536 - 16_384,
            None => 0,
        };
        let units = STANDING.units + longer;
        assert_eq!(new, Layout { units, ..STANDING }, "{row}: a new volume");
    }
}

/// 100,000 PUTs a second on an `ebs` volume that states its rates. A removed slot returns once the store acknowledges
/// a certified end above it. The step is asked at half of the 8,640 slots the storage is told, 43 ms in, and two calls
/// pass before it ends. At 50 ms a call those are 14,320 slots of the 19,510 of the mark.
///
/// A mark that holds what the rate retires in 120 ms, or half of the rest, is spent by then, and PUTs wait for a slot.
#[test]
fn an_ebs_owner_at_100_000_small_puts_a_second_beside_a_store_of_50_milliseconds_keeps_a_slot_free()
{
    LISTING_US.set(Some(300_000));
    // The second of load holds the end of a listing of 300 ms.
    a_load_finds_room(FAST_EBS, 1_000_000, (50_000, 50_000));
    assert!(LISTED.get() >= 1, "premise: a listing ends in the load");
}

/// The step's call waits behind the view's read, so two store calls pass between the storage's ask and its answer.
#[test]
fn a_full_owner_keeps_a_slot_free_beside_a_store_of_50_milliseconds_with_a_call_out_and_a_view_ahead_of_its_step()
 {
    const CALL_US: u64 = 50_000;
    let mapped = Loaded {
        kind: Some(DeviceKind::Ebs),
        stated: false,
        body: 1_000,
        each: 100,
        rate: 58_480,
        round_us: ROUND_US,
        turns: OWNER_TURNS,
        long_removals: false,
    };
    let rows = [(DRIVE, 200_000), (mapped, 250_000)];
    let runs = rows.map(|(loaded, view_us)| {
        let run =
            std::thread::spawn(move || a_load_finds_room(loaded, 500_000, (CALL_US, view_us)));
        (loaded, 2 * CALL_US, run)
    });
    for (loaded, calls_us, run) in runs {
        let load = run.join().expect("each PUT of the load found room");
        let (asked_us, commits) = load.longest_ask;
        // The ask and the answer are each read in a round of their own.
        assert!(
            asked_us + 200 >= calls_us && commits < 3,
            "premise: {calls_us} us of whole calls stood between the ask and its answer, and {commits} of them wrote the \
             shard record, so one read a view: {loaded:?}: {load:?}"
        );
    }
}

#[test]
fn a_full_drive_that_takes_250_000_small_puts_a_second_for_6_s_keeps_a_slot_free_as_at_its_set_rate()
 {
    const STORE: (u64, u64) = (20_000, 50_000);
    let set = Loaded {
        rate: DRIVE.rate,
        ..FAST_DRIVE
    };
    let loads = [set, FAST_DRIVE]
        .map(|loaded| std::thread::spawn(move || a_load_finds_room(loaded, 6_000_000, STORE)));
    let [set, fast] = loads.map(|load| load.join().expect("each PUT of the load found room"));
    assert_eq!(
        set.evicted,
        u64::from(set.offered) + 956_874 - (963_954 - 18_822),
        "at the set rate the table rests its entries less the mark of 18,822 slots"
    );
    assert!(fast.least_free >= 1_000, "{fast:?}");
}

#[test]
fn a_full_drive_at_250_000_small_puts_a_second_beside_a_store_of_40_milliseconds_refuses_none() {
    const SPAN_US: u64 = 2_500_000;
    let load = puts_on_a_full_table(FAST_DRIVE, SPAN_US, (40_000, 100_000));
    assert_eq!(
        (load.offered, load.published),
        (625_000, 625_000),
        "{load:?}"
    );
}

/// A pass's Publish and the view behind it stand between two steps of the store lane, so 80 ms pass from the sample of
/// the step ahead of them until the step behind them lands. At 340,000 PUTs a second the log takes more than 1,024
/// blocks in that time where a block holds 22 evicting PUTs, in the long form of a removal. The first blocks of that
/// load come fast enough for a pass to be asked within its first 50 ms. In the short form they do not, and the first
/// pass waits for half the region, which this load does not reach.
///
/// A step that raises the reserved end within the margin alone can leave 1,024 blocks and a few for it: every PUT
/// then stands behind the pass that publishes half a second into the load.
#[test]
fn a_full_drive_at_340_000_small_puts_a_second_beside_a_store_of_20_milliseconds_has_no_stand_behind_a_pass()
 {
    let loaded = Loaded {
        rate: 340_000,
        long_removals: true,
        ..FAST_DRIVE
    };
    let load = puts_on_a_full_table(loaded, 700_000, (20_000, 50_000));
    assert_eq!(
        (load.offered, load.published),
        (238_000, 238_000),
        "{load:?}"
    );
    assert!(
        load.passes >= 1,
        "premise: a pass publishes in the load: {load:?}"
    );
    // The first 60 ms spend the mark's free slots before the store's first answer returns a removed one.
    let behind = load.stands.iter().filter(|(at, _)| *at > 100_000);
    assert_eq!(behind.count(), 0, "{load:?}");
}

/// A start reads the blocks up to the reserved end that the store holds. Behind a crash at any turn of a load those are
/// at most the 2,048 blocks of one step past the head, on each device kind. Behind the load the head rests, and the step
/// that certifies it leaves the end 2,048 blocks past it.
///
/// A step that counts its blocks from the reserved end, or a longer one, passes that bound. One that reserves a block too
/// many shows at the resting head, where no later record hides the block.
#[test]
fn the_reserved_end_stands_at_most_2_048_blocks_past_the_head_on_each_device_kind() {
    let slow = Loaded {
        each: 100,
        round_us: ROUND_US,
        turns: OWNER_TURNS,
        ..DRIVE
    };
    let loads = [
        (DeviceKind::Nvme, 80_910),
        (DeviceKind::Ebs, 50_000),
        (DeviceKind::Hdd, 5_000),
    ];
    let runs = loads.map(|(kind, rate)| {
        let loaded = Loaded {
            kind: Some(kind),
            rate,
            ..slow
        };
        let run =
            std::thread::spawn(move || puts_on_a_full_table(loaded, 500_000, (20_000, 100_000)));
        (kind, run)
    });
    for (kind, run) in runs {
        let load = run.join().expect("the load ends");
        assert!(load.published > 0, "premise: {kind:?}: {load:?}");
        assert_eq!(load.farthest, 2_048, "{kind:?}: {load:?}");
        let (head, end) = load.rest;
        assert!(
            head > 0,
            "premise: {kind:?}: the log took the load: {load:?}"
        );
        assert_eq!(end - head, 2_048, "{kind:?}: at rest: {load:?}");
    }
}

fn a_load_finds_room(loaded: Loaded, span_us: u64, store: (u64, u64)) -> Load {
    let load = puts_on_a_full_table(loaded, span_us, store);
    let offered = span_us * loaded.rate / 1_000_000;
    let row = format!("{loaded:?} beside a store and a view of {store:?} us");
    assert_eq!(u64::from(load.offered), offered, "premise: {row}");
    assert!(
        load.evicted >= offered,
        "premise: {row}: the table was full: {load:?}"
    );
    assert_eq!(
        (load.published, load.puts.room_waits, &load.stands[..]),
        (offered, 0, &[][..]),
        "{row}: each PUT is published, none waits for a slot and none stands: {load:?}"
    );
    assert!(load.least_free > 0, "{row}: {load:?}");
    load
}

/// A stated rate raises what an owner keeps free and never lowers it. On a volume of 8 GiB that states 4,000 operations
/// and 1,073,741,824 bytes a second, 172 ms of the rate are 45,088 units, and the kind's greatest rate retires
/// 167,968, of which the same volume keeps one part in 16 with no rate stated. At 4,194,304,000 bytes the rate's
/// 176,128 stand above.
///
/// The wrong form keeps the stated rate's units alone: the free room is then so small that it lies in pieces, and no
/// run of the largest body's 63 units is among them.
#[test]
fn a_stated_rate_keeps_no_less_free_than_the_same_ebs_volume_with_no_rate_stated() {
    let sized = |gib: u64, bytes: Option<u64>| Config {
        volume_bytes: gib << 30,
        keys_max: 200_000,
        volume_iops: bytes.map(|_| 4_000),
        volume_bytes_per_sec: bytes,
        ..unrated()
    };
    let kept = |config: &Config, kind| {
        let plan = match kind {
            Some(kind) => planned_on(config, kind),
            None => planned(config),
        };
        let plan = plan.expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        // The retired allowance less what the PUTs of the plan and two journal blocks take of it.
        let put = plan.owner.put;
        let small = u64::from(put.small_puts);
        let promised = u64::from(put.puts) * 63 - small * 59;
        let beside =
            (2 * promised + 1).max(6_931.min(plan.storage.geometry().payload_units() / 128));
        (
            plan.rest,
            marks.retired_units - beside,
            marks.min_free_slots,
        )
    };
    let mapped = Some(DeviceKind::Ebs);
    for (gib, kind) in [(8, mapped), (64, mapped), (8, None), (64, None)] {
        let (rest, units, slots) = kept(&sized(gib, None), kind);
        for mib in [90, 125, 500, 1_024, 2_048, 4_000, 16_000] {
            let row = format!("{gib} GiB on {kind:?} at {mib} MiB a second");
            let (stated, low, floor) = kept(&sized(gib, Some(mib << 20)), kind);
            assert!(
                stated.units >= rest.units && stated.slots >= rest.slots,
                "{row}: the storage is told {stated:?}, and {rest:?} with no rate"
            );
            assert!(
                low >= units && floor >= slots,
                "{row}: the marks hold {low} units for removals and {floor} slots, and {units} and {slots} with \
                 no rate"
            );
        }
    }
    let (rest, ..) = kept(&sized(8, Some(1 << 30)), mapped);
    assert_eq!(rest.units, 78_125);
    let (rest, ..) = kept(&sized(64, Some(4_000 << 20)), mapped);
    assert_eq!(rest.units, 81_920, "80 ms of 4,194,304,000 bytes a second");
}

/// An `ebs` volume of 98,240 keys has free slots for 16 small PUTs beside its 4 large ones with no rate stated. At
/// 256,000 operations and 4,194,304,000 bytes a second its 48 large PUTs take every one, and it has no place for a
/// small PUT.
///
/// The wrong form takes what the volume keeps with no rate from the small places of the rated plan: the rated owner
/// then keeps 4,678 slots for removals where the same volume keeps 6,144 with no rate.
#[test]
fn a_rate_that_leaves_no_small_place_keeps_no_fewer_slots_free_than_the_volume_with_no_rate_stated()
{
    let kept = |config: &Config, kind: Option<DeviceKind>| {
        let plan = kind.map_or_else(|| planned(config), |kind| planned_on(config, kind));
        let plan = plan.expect("the configuration plans");
        let marks = plan.storage.volume().maintenance.expect("watermarks");
        let put = plan.owner.put;
        let places = (put.puts - put.small_puts, put.small_puts);
        (places, plan.rest.slots, marks.min_free_slots)
    };
    let sized = |config: Config| Config {
        keys_max: 98_240,
        ..config
    };
    for kind in [Some(DeviceKind::Ebs), None] {
        let (places, slots, floor) = kept(&sized(unrated()), kind);
        assert_eq!(places, (4, 16), "premise: {kind:?} with no rate");
        let (places, stated, low) = kept(&sized(rated(256_000, 4_194_304_000)), kind);
        assert_eq!(places, (48, 0), "premise: {kind:?} at the rate");
        assert!(
            stated >= slots && low >= floor,
            "{kind:?}: the storage is told {stated} slots and keeps {low} free, and {slots} and {floor} with no rate"
        );
    }
}
