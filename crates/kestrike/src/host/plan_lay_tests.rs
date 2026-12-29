use std::sync::atomic::Ordering;

use super::{
    BEGUN, DeviceKind, LAB, Round, SlotRun, Stage, Stepping, Volume, WHOLE_SLOT, configured,
    created, first_generation, fresh_tests, media, nvme_facts, opened, planned_on, shared_table,
    single, single_reach_serving, tenure_under, volume_record,
};
use crate::failover::records::{FIRST_SLOT_UNIT, Reach, UNIT_ENTRIES, VolumeRecord, delta_blocks};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::duties::capture_tests::project_members;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::{ROUND_US, journal_units};
use crate::net::owner_tests::OWNER;
use crate::storage::SuffixRefusal;

const OBJECTS: u64 = 1_780_000;
const CALM_US: u64 = 300;
const EVICTING_US: u64 = 1_300;

struct Lay {
    kind: DeviceKind,
    region: u64,
    laid_at: u64,
    ends_at: u64,
    fills_a_second: u64,
}

#[derive(Debug)]
struct Pass {
    began_us: u64,
    left: u64,
    cut: u64,
    took_us: u64,
    free: u64,
}

#[derive(Debug)]
struct Laid {
    exit: Exit,
    passes: Vec<Pass>,
    refused: u64,
    first_refused_at: Option<u64>,
    other: u64,
}

struct Projected;

impl Drop for Projected {
    fn drop(&mut self) {
        project_members(None);
        WHOLE_SLOT.set(None);
        BEGUN.take();
    }
}

fn laid_then_evicting(lay: &Lay) -> Laid {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: 1 << 30,
        keys_max: OBJECTS,
        object_bytes: 1 << 10,
        engine_bytes: 1 << 32,
        ..configured()
    };
    let plan = planned_on(&config, lay.kind).expect("the sizing plans");
    assert_eq!(delta_blocks(&plan.layout()), lay.region, "premise");
    let slots = FIRST_SLOT_UNIT..journal_units(&plan.layout()).start;
    let single_reach = || {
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
    };
    let volume = match lay.kind {
        DeviceKind::Ebs => Volume::fresh(&plan, config.volume_bytes),
        _ => single_reach(),
    };
    let _projected = Projected;
    project_members(Some(0));
    let each = SlotRun {
        each: true,
        ..SlotRun::default()
    };
    WHOLE_SLOT.set(Some((1, each)));
    let (mut rounds, mut open, mut from) = (0_u64, false, None::<u64>);
    let (mut fills, mut refused, mut other) = (0_u64, 0_u64, 0_u64);
    let (mut first_refused_at, mut cut, mut published) = (None, 0_u64, Vec::new());
    let script = &mut |round: &mut Round<'_, '_>| {
        let now = round.now;
        round.control.clear_capture();
        round.control.advance_to(now);
        let log = (round.storage).with_suffix(|log| (log.head(), log.headroom(), log.is_open()));
        let (head, room, logs) = log.expect("the capture mutex is free ahead of the poll");
        let full = head >= lay.laid_at;
        let until = now - ROUND_US + if full { EVICTING_US } else { CALM_US };
        let ready = round.control.ready(Stage::Post);
        for (token, candidate) in ready.into_iter().zip(round.control.candidates(Stage::Post)) {
            let [.., high, mid, low] = candidate.0;
            if slots.contains(&u64::from(u32::from_be_bytes([0, high, mid, low]))) {
                let _already_delayed = round.control.try_delay(token, until);
            }
        }
        if round.stop.load(Ordering::Relaxed) {
            return;
        }
        rounds += 1;
        if !open {
            open = logs && rounds.is_multiple_of(50) && opened(&volume);
            return;
        }
        if volume.shard().cut != cut {
            let free = (cut + lay.region).saturating_sub(head);
            cut = volume.shard().cut;
            published.push((now, cut, free));
        }
        let began = *from.get_or_insert(now);
        while fills < (now - began) * lay.fills_a_second / 1_000_000 {
            fills += 1;
            match round.storage.probe_fill(now * 1_000) {
                Some(Ok(_)) => round.storage.probe_evicted(u64::from(full)),
                Some(Err(SuffixRefusal::Capacity)) => {
                    refused += 1;
                    first_refused_at.get_or_insert((head, room));
                }
                _ => other += 1,
            }
        }
        let members = OBJECTS * head.min(lay.laid_at) / lay.laid_at;
        project_members(Some(members));
        WHOLE_SLOT.set(WHOLE_SLOT.get().map(|(units, run)| match run.running {
            true => (units, run),
            false => (1 + members.div_ceil(UNIT_ENTRIES) as u32, run),
        }));
        if head >= lay.ends_at {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 20_000,
        ..LAB
    };
    let (bytes, serving) = (config.volume_bytes, (1, Some(stepping)));
    let exit = match lay.kind {
        DeviceKind::Ebs => tenure_under(&plan, bytes, (Role::Fresh, &volume), serving, script).0,
        kind => {
            let device = (kind, nvme_facts(bytes));
            single_reach_serving(device, &plan, (bytes, &volume), serving, script)
        }
    };
    let begun = BEGUN.take().into_iter().skip(1).zip(published);
    let passes = begun.map(|((began_us, left), (ended_us, cut, free))| Pass {
        began_us,
        left,
        cut,
        took_us: ended_us - began_us,
        free,
    });
    Laid {
        exit,
        passes: passes.collect(),
        refused,
        first_refused_at: first_refused_at.map(|(head, _)| head),
        other,
    }
}

#[test]
fn an_nvme_owner_whose_second_pass_meets_the_first_eviction_keeps_room_through_each_later_pass_and_refuses_no_fill()
 {
    let lay = Lay {
        kind: DeviceKind::Nvme,
        region: 65_539,
        laid_at: 69_500,
        ends_at: 200_000,
        fills_a_second: 95_000,
    };
    let laid = laid_then_evicting(&lay);
    assert_eq!(laid.exit, Exit::Stopped, "{laid:?}");
    let [first, met, beside, later @ ..] = &laid.passes[..] else {
        panic!("premise: the journal turns three times behind the lay: {laid:?}");
    };
    assert!(
        met.cut < lay.laid_at
            && lay.laid_at < first.cut + lay.region - met.free
            && (5_900_000..6_200_000).contains(&met.took_us)
            && (6_900_000..7_300_000).contains(&beside.took_us)
            && later.len() >= 2,
        "premise: the second pass begins where the table has doubled, ahead of the first eviction, and ends behind \
         it. It and the third take as long as those of a drive under closed fills: {laid:?}"
    );
    assert_eq!(
        (laid.first_refused_at, laid.refused, laid.other),
        (None, 0, 0),
        "no fill meets a full region, at the second turn or behind it: {laid:?}"
    );
    assert!(
        beside.free >= 7_400,
        "5.9 s counted one and a half times are 8.85 s, and the third pass takes 7.3 at the most. The 1.55 s \
         between them hold 6,463 blocks at 4,170 a second, and the margin holds 1,024: {laid:?}"
    );
    assert!(
        later.iter().all(|pass| pass.left <= 31_500),
        "a pass timed beside evictions leads the next by its own 7.3 s and the margin, 31,465 blocks. One begun at \
         half of the region has 32,769 left, and one counted one and a half times begins as the last one ends: \
         {laid:?}"
    );
}

#[test]
fn an_ebs_owner_s_pass_behind_the_first_eviction_begins_by_the_blocks_it_lets_in_where_they_are_over_half_the_region()
 {
    let lay = Lay {
        kind: DeviceKind::Ebs,
        region: 16_387,
        laid_at: 17_400,
        ends_at: 40_000,
        fills_a_second: 1_000,
    };
    let laid = laid_then_evicting(&lay);
    assert_eq!(laid.exit, Exit::Stopped, "{laid:?}");
    let behind = laid.passes.iter().skip_while(|pass| pass.cut < lay.laid_at);
    let behind: Vec<&Pass> = behind.collect();
    assert!(
        behind.len() >= 2 && behind.iter().all(|pass| pass.took_us > 7_500_000),
        "premise: at a block a fill each pass beside evictions lets in over 7,500 of the region's 16,387: {laid:?}"
    );
    assert_eq!((laid.refused, laid.other), (0, 0), "{laid:?}");
    assert!(
        behind.iter().all(|pass| pass.free >= 900),
        "a pass that leads by the blocks of one as long and the margin of 1,024 ends with most of the margin left. \
         One counted one and a half times passes the region, and by the rule for such a pass it would begin at half \
         of it, with 8,193 left, and end with some 500: {laid:?}"
    );
}
