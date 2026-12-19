use super::*;
use crate::failover::records::UNIT_ENTRIES;
use crate::storage::checkpoint::UnitDamage;

pub(super) const WIDE: u8 = 48;

const GROW: Plan = Plan {
    keys: WIDE,
    fill_to: 46,
    ..Plan::of(3_000, 150)
};

pub(super) const READ: Plan = Plan {
    keys: WIDE,
    ..VERIFY
};

const LOSSY: Plan = Plan {
    forget: true,
    ..READ
};

const DAMAGE: [(&str, usize); 1] = [("retention-damage", 1)];

/// Returns volume unit numbers in slot order: unit 0, then the two data units.
fn named_slot(record: &ShardRecord) -> Option<[u64; 3]> {
    let named = record.checkpoint.filter(|named| named.units == 3)?;
    let first = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
    Some([first, first + 1, first + 2])
}

fn wide(seed: u64) -> (World, Ever) {
    let mut world = World::seeded(seed);
    let mut ever = Ever::new();
    for _ in 0..8 {
        let built = world.incarnate(Identity::owner(), GROW, None);
        let ran = built.ran();
        assert_eq!(ran.exit, Exit::Stopped);
        ever.extend(ran.ever.iter().cloned());
        let (head, durable) = ran.log.expect("the building tenure's log");
        if named_slot(&built.after).is_some() && head == durable {
            return (world, ever);
        }
    }
    panic!("no building tenure of seed {seed} left a slot of two data units");
}

pub(super) struct Roomy {
    pub(super) world: World,
    pub(super) ever: Ever,
    pub(super) slot: [u64; 3],
}

pub(super) fn roomy(seed: u64) -> Roomy {
    let (mut world, mut ever) = wide(seed);
    let held = world.held.clone();
    let prep = world.incarnate(Identity::owner(), READ, None);
    let ran = prep.ran();
    let whole = Tally {
        hits: held.len() as u64,
        ..Tally::default()
    };
    assert_eq!(
        tally(ran, &held, &ever),
        whole,
        "the control serves the ledger"
    );
    assert_eq!(ran.publications, 1, "the preparing tenure published");
    assert!(
        held.len() as u64 > UNIT_ENTRIES,
        "the ledger passes one data unit's rows: {}",
        held.len()
    );
    ever.extend(ran.ever.iter().cloned());
    let slot = named_slot(&prep.after).expect("a slot of two data units");
    Roomy { world, ever, slot }
}

fn lie(unit: u64) -> Option<ReadFault> {
    Some(ReadFault {
        unit,
        bad: Bad::Lying,
        times: 1,
    })
}

fn unit_bytes(world: &World, unit: u64) -> Vec<u8> {
    let at = usize::try_from(unit * UNIT).unwrap();
    world.volume.1.borrow()[at..at + IO_UNIT].to_vec()
}

struct Lossy {
    world: World,
    ever: Ever,
    inc: Inc,
    gone: Vec<u8>,
}

fn lossy(base: &Roomy, plan: Plan, fault: Option<ReadFault>) -> Lossy {
    let (mut world, mut ever) = (base.world.fork(), base.ever.clone());
    let held = world.held.clone();
    let inc = world.incarnate(Identity::owner(), plan, fault);
    let ran = inc.ran();
    let warm = ran.warm.expect("the load's report").warm;
    let gone = ran.forgotten.clone();
    assert_eq!((warm.failed_units, warm.unread_units), (1, 0));
    assert!(matches!(
        warm.first_damage,
        Some(UnitDamage::Header { unit: 1 | 2, .. })
    ));
    assert!(!gone.is_empty() && gone.len() < held.len(), "{gone:?}");
    assert_eq!(warm.installed as usize, held.len() - gone.len());
    let served = Tally {
        hits: warm.installed,
        lost: gone.clone(),
        ..Tally::default()
    };
    assert_eq!(tally(ran, &held, &ever), served);
    assert!(
        firing(&ran.entries).starts_with(&DAMAGE),
        "{:?}",
        firing(&ran.entries)
    );
    ever.extend(ran.ever.iter().cloned());
    Lossy {
        world,
        ever,
        inc,
        gone,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Again {
    back: Vec<u8>,
    missing: Vec<u8>,
    behind_a_read: usize,
}

fn second(first: &Lossy, standby: bool) -> (Inc, Again) {
    let mut world = first.world.fork();
    let identity = match standby {
        false => Identity::owner(),
        true => {
            world.take_over();
            Identity::standby()
        }
    };
    let held = world.held.clone();
    let inc = world.incarnate(identity, READ, None);
    let ran = inc.ran();
    let warm = ran.warm.expect("the load's report").warm;
    assert_eq!((warm.failed_units, warm.unread_units), (0, 0));
    assert_eq!(warm.first_damage, None);
    assert_eq!(firing(&ran.entries), NONE, "standby {standby}");
    let served = tally(ran, &held, &first.ever);
    assert_eq!(served.hits as usize, held.len(), "standby {standby}");
    assert_eq!(
        (&served.lost, &served.stale, &served.wrong, served.odd),
        (&vec![], &vec![], &vec![], 0),
        "standby {standby}: {:?}",
        ran.odd
    );
    let mut again = Again {
        back: served.back,
        ..Again::default()
    };
    for n in (first.gone.iter()).filter(|n| !held.contains_key(n)) {
        if ran.served.get(n) == Some(&None) {
            again.missing.push(*n);
            let read = ran.payloads.get(n).is_some_and(|reads| !reads.is_empty());
            again.behind_a_read += usize::from(read);
        }
    }
    (inc, again)
}

fn refilled(first: &Lossy) -> usize {
    (first.gone.iter())
        .filter(|n| first.world.held.contains_key(n))
        .count()
}

#[test]
fn one_misread_of_a_data_unit_costs_its_rows_and_a_second_load_installs_them_again() {
    for seed in SEEDS {
        let base = roomy(seed);
        let held = base.world.held.len();
        let first_unit = UNIT_ENTRIES as usize;
        for (at, rows) in [(1, first_unit), (2, held - first_unit)] {
            let unit = base.slot[at];
            let before = unit_bytes(&base.world, unit);
            let first = lossy(&base, LOSSY, lie(unit));
            assert_eq!(first.gone.len(), rows, "seed {seed} unit {at}");
            assert_eq!(first.inc.applied, 1);
            assert_eq!(first.inc.ran().publications, 0);
            assert_eq!(first.inc.after.checkpoint, first.inc.before.checkpoint);
            assert_eq!(unit_bytes(&first.world, unit), before, "the unit is whole");
            for standby in [false, true] {
                let (inc, again) = second(&first, standby);
                let warm = inc.ran().warm.expect("the load's report").warm;
                assert_eq!(warm.installed as usize, held, "seed {seed} unit {at}");
                let all = Again {
                    back: first.gone.clone(),
                    ..Again::default()
                };
                assert_eq!(again, all, "seed {seed} unit {at} standby {standby}");
            }
        }
    }
}

#[test]
fn fills_behind_a_lossy_load_take_lost_entries_from_the_second_load_for_good() {
    for seed in SEEDS {
        let base = roomy(seed);
        let plan = Plan {
            mutating_turns: 40,
            ..LOSSY
        };
        let first = lossy(&base, plan, lie(base.slot[1]));
        let ran = first.inc.ran();
        assert!(
            ran.fills >= 5 && ran.publications == 0,
            "seed {seed}: {}",
            ran.fills
        );
        for standby in [false, true] {
            let (inc, again) = second(&first, standby);
            let warm = inc.ran().warm.expect("the load's report").warm;
            assert!(warm.slot_superseded > 0, "seed {seed}");
            assert!(
                !again.back.is_empty() && !again.missing.is_empty(),
                "{again:?}"
            );
            assert_eq!(
                again.back.len() + again.missing.len() + refilled(&first),
                first.gone.len(),
                "seed {seed} standby {standby}"
            );
            assert!(
                again.behind_a_read <= again.missing.len(),
                "seed {seed}: {again:?}"
            );
        }
    }
}

#[test]
fn a_publication_behind_a_lossy_load_keeps_the_rows_of_a_whole_unit_out() {
    for seed in SEEDS {
        let base = roomy(seed);
        let unit = base.slot[1];
        let before = unit_bytes(&base.world, unit);
        let plan = Plan {
            mutating_turns: 120,
            ..LOSSY
        };
        let first = lossy(&base, plan, lie(unit));
        assert!(first.inc.ran().publications >= 1, "seed {seed}");
        assert_ne!(first.inc.after.checkpoint, first.inc.before.checkpoint);
        assert_eq!(unit_bytes(&first.world, unit), before, "the unit is whole");
        for standby in [false, true] {
            let (inc, again) = second(&first, standby);
            let warm = inc.ran().warm.expect("the load's report").warm;
            assert_eq!(warm.installed as usize, first.world.held.len());
            assert_eq!(again.back, Vec::<u8>::new(), "seed {seed}");
            assert_eq!(again.missing.len(), first.gone.len() - refilled(&first));
            assert_eq!(again.behind_a_read, 0, "seed {seed}");
        }
    }
}

#[test]
fn a_tenure_with_no_room_publishes_a_misread_units_loss_at_its_opening() {
    for seed in SEEDS {
        let (world, ever) = wide(seed);
        let slot = named_slot(&shard_record(&world.volume.0)).expect("a slot of two data units");
        let base = Roomy { world, ever, slot };
        let first = lossy(&base, LOSSY, lie(slot[1]));
        assert_eq!(first.inc.ran().publications, 1, "seed {seed}");
        assert_ne!(first.inc.after.checkpoint, first.inc.before.checkpoint);
        for standby in [false, true] {
            let (inc, again) = second(&first, standby);
            let warm = inc.ran().warm.expect("the load's report").warm;
            assert_eq!(warm.installed as usize, first.world.held.len());
            let none = Again {
                missing: first.gone.clone(),
                ..Again::default()
            };
            assert_eq!(again, none, "seed {seed} standby {standby}");
        }
    }
}

#[test]
fn a_covered_invalidate_of_a_lost_key_keeps_its_object_out_of_the_second_load() {
    for seed in SEEDS {
        let base = roomy(seed);
        let plan = Plan { cover: 2, ..LOSSY };
        let first = lossy(&base, plan, lie(base.slot[1]));
        let covered = &first.inc.ran().covered;
        let keys: Vec<u8> = covered.iter().map(|(n, _)| *n).collect();
        assert_eq!(keys, first.gone[..2], "seed {seed}");
        assert!(
            covered.iter().all(|(_, label)| label == "held"),
            "{covered:?}"
        );
        for standby in [false, true] {
            let (inc, again) = second(&first, standby);
            let warm = inc.ran().warm.expect("the load's report").warm;
            assert_eq!(warm.omitted, 2, "seed {seed} standby {standby}");
            let rest = Again {
                back: first.gone[2..].to_vec(),
                missing: keys.clone(),
                behind_a_read: 0,
            };
            assert_eq!(again, rest, "seed {seed} standby {standby}");
        }
    }
}

#[test]
fn a_data_unit_damaged_at_rest_costs_its_rows_at_each_load_and_one_that_fails_its_reads_holds_each_start()
 {
    for seed in SEEDS {
        let base = roomy(seed);
        let unit = base.slot[1];
        let mut spoiled = Roomy {
            world: base.world.fork(),
            ever: base.ever.clone(),
            slot: base.slot,
        };
        damage(&spoiled.world.volume.1, unit, Rest::Xor);
        let first = lossy(&spoiled, LOSSY, None);
        assert_eq!(first.gone.len(), UNIT_ENTRIES as usize, "seed {seed}");
        assert_eq!(first.inc.ran().publications, 0);
        for standby in [false, true] {
            spoiled.world = first.world.fork();
            if standby {
                spoiled.world.take_over();
            }
            let held = spoiled.world.held.clone();
            let identity = match standby {
                false => Identity::owner(),
                true => Identity::standby(),
            };
            let inc = spoiled.world.incarnate(identity, LOSSY, None);
            let ran = inc.ran();
            let warm = ran.warm.expect("the load's report").warm;
            assert_eq!((warm.failed_units, warm.unread_units), (1, 0));
            assert_eq!(warm.installed as usize, held.len(), "seed {seed}");
            let served = Tally {
                hits: held.len() as u64,
                ..Tally::default()
            };
            assert_eq!(tally(ran, &held, &first.ever), served, "seed {seed}");
            assert!(firing(&ran.entries).starts_with(&DAMAGE));
        }
        let mut world = base.world.fork();
        let failing = Some(ReadFault {
            unit,
            bad: Bad::Failed,
            times: u64::MAX,
        });
        for start in 0..4 {
            if start == 2 {
                world.take_over();
            }
            let identity = match start < 2 {
                true => Identity::owner(),
                false => Identity::standby(),
            };
            let inc = world.incarnate(identity, READ, failing);
            assert!(
                inc.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
                "seed {seed} start {start}: {:?} {}",
                inc.end().outcome,
                inc.end().fell
            );
            assert_eq!(inc.after.checkpoint, inc.before.checkpoint);
        }
    }
}

#[test]
fn a_power_cut_behind_a_lossy_load_leaves_each_second_load_live_on_the_ledgers_bytes() {
    for seed in SEEDS {
        let base = roomy(seed);
        let plan = Plan {
            mutating_turns: 40,
            cuts: true,
            ..LOSSY
        };
        let first = lossy(&base, plan, lie(base.slot[1]));
        let cuts = &first.inc.ran().cuts;
        assert!(cuts.len() > 40, "seed {seed}: {}", cuts.len());
        let (mut early, mut behind_a_read) = (0, 0);
        for (cut, (store, media, held)) in cuts.iter().enumerate() {
            let mut world = World {
                volume: (copied_store(store), copied_media(media)),
                registry: own_holds(),
                held: held.clone(),
                choices: Choices::of(79),
            };
            let inc = world.incarnate(Identity::owner(), READ, None);
            let ran = inc.ran();
            let warm = ran.warm.expect("the load's report").warm;
            assert_eq!((warm.failed_units, warm.unread_units), (0, 0));
            assert_eq!(firing(&ran.entries), NONE, "seed {seed} cut {cut}");
            let served = tally(ran, held, &first.ever);
            assert_eq!(
                (&served.wrong, served.odd),
                (&vec![], 0),
                "seed {seed} cut {cut}: {:?}",
                ran.odd
            );
            for n in &served.stale {
                let since = (cuts.iter())
                    .position(|(_, _, earlier)| earlier.get(n) == held.get(n))
                    .expect("the cut's own ledger holds the fill");
                assert!(cut - since <= 1, "seed {seed} cut {cut} object {n}");
                early += 1;
            }
            behind_a_read += (first.gone.iter())
                .filter(|n| ran.served.get(n) == Some(&None))
                .filter(|n| ran.payloads.get(n).is_some_and(|reads| !reads.is_empty()))
                .count();
        }
        assert!(early > 0 && behind_a_read > 0, "seed {seed}");
    }
}
