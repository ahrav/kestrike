use super::*;

pub(super) const UNFIT: &str = "open volume=vol-0123456789abcdef0 incarnation=3 refused warm plan past the engine budget, \
                     cold plan attached";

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
            assert!(next.charged <= cold, "{budget}: {}", next.charged);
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
