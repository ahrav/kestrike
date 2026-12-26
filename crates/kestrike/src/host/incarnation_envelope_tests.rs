use super::*;

pub(super) const UNFIT: &str = "open volume=vol-0123456789abcdef0 incarnation=3 refused OpenReason::Unfit warm plan past the \
                     engine budget, cold plan attached";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Open {
    Refused,
    Unfit,
    Warm,
}

fn restart(world: &World, budget: usize, serving: fn() -> Serving) -> Ran {
    let drive = Drive {
        budget,
        serving: serving(),
        ..Drive::plain()
    };
    incarnation(world, &Link::default(), drive)
}

fn open(ran: &Ran) -> Open {
    match &ran.ending.as_ref().expect("the sequence ran").open {
        Opening::Warm(..) => Open::Warm,
        Opening::Refused(Cause::Open(OpenReason::Unfit)) => Open::Unfit,
        Opening::Refused(_) => Open::Refused,
        other => panic!("{other:?}"),
    }
}

pub(super) fn least(serving: fn() -> Serving, reaching: Open) -> usize {
    let (mut below, mut at) = (0, 1 << 26);
    while at - below > 1 {
        let middle = below + (at - below) / 2;
        match open(&restart(&World::warm(false), middle, serving)) >= reaching {
            true => at = middle,
            false => below = middle,
        }
    }
    at
}

pub(super) fn cleared(ending: &Ending<Recorder, MemLog, (), ()>) -> bool {
    matches!(ending.fallback, Some(Fell::Back(Fallback::Dropped(_))))
}

#[test]
fn a_restart_whose_warm_plan_passes_the_budget_clears_once_and_the_next_restart_opens_cold() {
    for serving in [linked as fn() -> Serving, capturing] {
        let (cold, warm) = (least(serving, Open::Unfit), least(serving, Open::Warm));
        assert!(cold < warm, "{cold} {warm}");
        let served = restart(&World::warm(false), warm, serving);
        assert_eq!((open(&served), served.charged), (Open::Warm, warm));
        for budget in [cold, warm - 1] {
            let world = World::warm(false);
            let refused = restart(&world, budget, serving);
            assert_eq!(open_lines(&refused), [UNFIT], "{budget}");
            let ending = refused.ending.expect("the sequence ran");
            let held = matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == 5);
            assert!(held && cleared(&ending), "{budget}: {:?}", ending.exit);
            let record = shard_now(&world.store);
            assert_eq!((record.attempts, record.checkpoint), (5, None), "{budget}");
            let next = restart(&world, budget, serving);
            let ending = next.ending.as_ref().expect("the sequence ran");
            assert!(
                matches!(ending.open, Opening::Cold(..)),
                "{budget}: {:?}",
                ending.open
            );
            assert_eq!(
                ending.exit,
                Exit::Stopped,
                "{budget}: the cold tenure served"
            );
            assert_eq!(next.charged, cold, "{budget}: the cold plan's sum");
        }
        let world = World::warm(false);
        for attempts in [5, 6] {
            let faulted = restart(&world, cold - 1, serving);
            let ending = faulted.ending.expect("the sequence ran");
            assert!(matches!(ending.exit, Exit::Fault(_)), "{:?}", ending.exit);
            assert!(!cleared(&ending), "{:?}", ending.fallback);
            let record = shard_now(&world.store);
            assert_eq!(
                (record.attempts, record.checkpoint.is_some()),
                (attempts, true)
            );
        }
    }
}

fn capturing_at_once() -> Serving {
    let (config, headroom) = capturing().capture.expect("the capture builder's inputs");
    let config = CaptureConfig {
        time_ceiling_ns: 1,
        ..config
    };
    Serving {
        capture: Some((config, headroom)),
        ..linked()
    }
}

fn pages(world: &World) -> Vec<Vec<u8>> {
    let mut client = Client::open(world.store.clone(), MemLog::default()).unwrap();
    let pages = 0..shard_now(&world.store).pages.get();
    let entries = pages.map(|page| {
        let read = client.read::<crate::failover::records::CoveragePage>(Key::Page(shard(), page));
        read.expect("the page").value().entries.clone()
    });
    entries.collect()
}

fn stopped_behind_its_own_checkpoint(covered: u8, budget: usize) -> World {
    use crate::storage::warm_sim::{acknowledged_invalidation, object_key};
    let world = World::warm(false);
    (5..5 + covered).for_each(|n| acknowledged_invalidation(&world.store, object_key(n)));
    let (store, seeded) = (world.store.clone(), shard_now(&world.store).checkpoint);
    let reading = move |_: u32, _: &SimControl, stop: &AtomicBool| {
        if shard_now(&store).checkpoint != seeded {
            stop.store(true, Ordering::Release);
        }
    };
    let drive = Drive {
        budget,
        serving: capturing_at_once(),
        hooked: Some(Box::new(|_| None)),
        reading: Box::new(reading),
        ..Drive::plain()
    };
    let ran = incarnation(&world, &Link::default(), drive);
    let ending = ran.ending.expect("the sequence ran");
    let warm = matches!(ending.open, Opening::Warm(..));
    assert!(warm, "{:?}", ending.open);
    assert_eq!(ending.exit, Exit::Stopped);
    let named = shard_now(&world.store).checkpoint;
    assert!(named.is_some() && named != seeded, "{named:?}");
    world
}

#[test]
fn a_capturing_tenure_s_stop_under_a_coverage_past_the_room_is_followed_by_one_clear_and_a_cold_tenure_that_serves()
 {
    let serving: fn() -> Serving = capturing_at_once;
    let roomy = stopped_behind_its_own_checkpoint(0, 1 << 26);
    let budget = restart(&roomy, 1 << 26, serving).charged;
    let bare = stopped_behind_its_own_checkpoint(0, budget);
    let stopped = shard_now(&bare.store);
    let loaded = restart(&bare, budget, serving);
    assert_eq!(
        (open(&loaded), loaded.charged),
        (Open::Warm, budget),
        "an empty coverage loads the stop's checkpoint at the budget"
    );

    let world = stopped_behind_its_own_checkpoint(64, budget);
    assert_eq!(
        shard_now(&world.store),
        stopped,
        "one record behind each stop"
    );
    let held = pages(&world);
    let entries =
        |page: &Vec<u8>| crate::storage::page_coverage::decode_entries(page).map(|held| held.len());
    assert_eq!(held.iter().filter_map(entries).sum::<usize>(), 64);
    let refused = restart(&world, budget, serving);
    assert_eq!(open_lines(&refused), [UNFIT]);
    let ending = refused.ending.expect("the sequence ran");
    let attempts = stopped.attempts + 1;
    let parked = matches!(ending.exit, Exit::Held { recovery } if recovery.attempts == attempts);
    assert!(parked && cleared(&ending), "{:?}", ending.exit);
    let cleared = ShardRecord {
        attempts,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..stopped
    };
    assert_eq!(shard_now(&world.store), cleared, "one clear");
    let next = restart(&world, budget, serving);
    let ending = next.ending.as_ref().expect("the sequence ran");
    assert!(
        matches!(ending.open, Opening::Cold(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(ending.exit, Exit::Stopped, "the cold tenure served");
    assert!(next.events.contains(&"turn"), "{:?}", next.events);
    assert_eq!(
        pages(&world),
        held,
        "each acknowledged interval stays on its page"
    );
}
