use super::*;
use crate::storage::IO_UNIT;
use crate::storage::warm_sim::{block_unit, region};

const SECOND_US: u64 = 1_000_000;

const LENGTHS: [u64; 3] = [SECOND_US / 4, 30 * SECOND_US, 3_600 * SECOND_US];

const SERVED: u32 = 6;

const READINGS: u32 = 26;

#[derive(Default)]
struct Kernel {
    now_us: Cell<u64>,
    suspended: Cell<bool>,
}

struct Slept(Rc<Kernel>);

impl ServingClock for Slept {
    fn now_us(&self) -> Option<u64> {
        (!self.0.suspended.get()).then(|| self.0.now_us.get())
    }

    fn clear_suspend(&mut self) {
        self.0.suspended.set(false);
    }

    fn suspended(&self) -> bool {
        self.0.suspended.get()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passes {
    Suspend(u64),
    Counted(u64),
}

fn start(
    world: &World,
    link: &Link,
    passes: Option<(u32, Passes)>,
    recovery: RecoveryStatus,
) -> Ran {
    let kernel = Rc::new(Kernel::default());
    let script = Rc::clone(&kernel);
    let mut served = 0;
    let drive = Drive {
        clock: Box::new(Slept(kernel)),
        reading: Box::new(move |reading, _, _| {
            script.now_us.set(script.now_us.get() + 100);
            match passes {
                Some((at, Passes::Suspend(us))) if at == reading => {
                    script.now_us.set(script.now_us.get() + us);
                    script.suspended.set(true);
                }
                Some((at, Passes::Counted(us))) if at == reading => {
                    script.now_us.set(script.now_us.get() + us);
                }
                _ => {}
            }
        }),
        hooked: Some(Box::new(move |_| {
            served += 1;
            (served >= SERVED).then_some(Exit::Stopped)
        })),
        recovery,
        ..Drive::plain()
    };
    incarnation(world, link, drive)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    Warm,
    Cold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Served(How),
    Withdrawn(How),
    Held,
    Dropped,
}

fn end(ran: &Ran) -> End {
    let ending = ran.ending.as_ref().expect("the sequence ran");
    let how = match &ending.open {
        Opening::Warm(..) => Some(How::Warm),
        Opening::Cold(..) => Some(How::Cold),
        Opening::Fresh(..) | Opening::Refused(_) => None,
    };
    let dropped = matches!(ending.fallback, Some(Fell::Back(Fallback::Dropped(_))));
    match (&ending.exit, how) {
        (Exit::Stopped, Some(how)) => End::Served(how),
        (Exit::Rerun(Rerun::Withdrawn), Some(how)) => End::Withdrawn(how),
        (Exit::Held { .. }, None) if dropped => End::Dropped,
        (Exit::Held { .. }, None) => End::Held,
        (exit, _) => panic!(
            "an end outside the model: {exit:?} behind {:?}",
            ending.open
        ),
    }
}

fn chain(world: &World, passes: Option<(u32, Passes)>) -> [(End, bool); 3] {
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    [passes, None, None].map(|passes| {
        let ran = start(world, &Link::default(), passes, recovery);
        recovery = ran.status;
        (end(&ran), shard_now(&world.store).checkpoint.is_some())
    })
}

fn zeroed() -> World {
    let world = World::warm(false);
    let media = world.media.clone().expect("the warm volume's media");
    let at = block_unit(region()) as usize * IO_UNIT;
    media.borrow_mut()[at..at + IO_UNIT].fill(0);
    world
}

const WARM: (End, bool) = (End::Served(How::Warm), true);
const COLD: (End, bool) = (End::Served(How::Cold), false);

#[test]
fn a_suspend_at_any_reading_of_a_warm_restart_costs_that_start_alone_and_no_checkpoint() {
    let mut firsts = [const { Vec::new() }; LENGTHS.len()];
    for at in 1..=READINGS {
        for (us, firsts) in LENGTHS.into_iter().zip(&mut firsts) {
            let counted = chain(&World::warm(false), Some((at, Passes::Counted(us))));
            assert_eq!(counted, [WARM; 3], "reading {at}, {us} us counted");
            let slept = chain(&World::warm(false), Some((at, Passes::Suspend(us))));
            let (first, named) = slept[0];
            let cost = [End::Served(How::Warm), End::Held, End::Withdrawn(How::Warm)];
            assert!(
                named && cost.contains(&first),
                "reading {at}, {us} us: {slept:?}"
            );
            assert_eq!(slept[1..], [WARM; 2], "reading {at}, {us} us: {slept:?}");
            firsts.push(first);
        }
    }
    let served = |end: &End| *end == End::Served(How::Warm);
    for (us, firsts) in LENGTHS.into_iter().zip(&firsts) {
        assert!(
            served(&firsts[0]),
            "premise: the first reading stands ahead of the fencing boundary"
        );
        let ended: Vec<End> = firsts.iter().copied().skip_while(served).collect();
        let behind = ended.iter().rev().take_while(|end| served(end)).count();
        let ended = &ended[..ended.len() - behind];
        let held = ended.iter().take_while(|end| **end == End::Held).count();
        let withdrawn = &ended[held..];
        assert!(held > 0 && !withdrawn.is_empty(), "{us} us: {firsts:?}");
        assert!(
            withdrawn
                .iter()
                .all(|end| *end == End::Withdrawn(How::Warm)),
            "{us} us: a start outlived a suspend between two that ended theirs: {firsts:?}"
        );
    }
}

#[test]
fn a_suspend_inside_a_restart_over_a_zeroed_certified_block_delays_the_drop_by_one_start() {
    let dropped = [(End::Dropped, false), COLD, COLD];
    let delayed = [(End::Held, true), (End::Dropped, false), COLD];
    let mut delays = 0;
    for at in 1..=READINGS {
        for us in LENGTHS {
            let counted = chain(&zeroed(), Some((at, Passes::Counted(us))));
            assert_eq!(counted, dropped, "reading {at}, {us} us counted");
            let slept = chain(&zeroed(), Some((at, Passes::Suspend(us))));
            assert!(
                slept == dropped || slept == delayed,
                "reading {at}, {us} us: {slept:?}"
            );
            delays += usize::from(slept == delayed);
        }
    }
    assert!(delays > 0, "no suspend fell ahead of the load's refusal");
}

#[path = "outside_suspend_status_tests.rs"]
mod status;
