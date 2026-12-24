use super::*;

#[test]
fn a_restart_that_serves_publishes_starting_and_no_other_status_ahead_of_its_lane_s_start() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let seen = Rc::new(RefCell::new(Vec::<(u32, Phase)>::new()));
    let taken = Rc::clone(&seen);
    let drive = Drive {
        entered: true,
        reading: Box::new(move |count, _, _| {
            if let Some(status) = link.status.take() {
                taken.borrow_mut().push((count, status.phase));
            }
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Stopped);
    let seen = seen.take();
    let started = (ran.order.iter()).position(|event| *event == "start");
    let started = started.expect("the lane starts behind the bring-up");
    let ahead = (ran.order[..started].iter())
        .filter(|event| **event == "clock")
        .count();
    let ahead = u32::try_from(ahead).unwrap();
    println!(
        "   a warm restart read its turn clock {} times, {ahead} of them ahead of its lane's start",
        ran.readings
    );
    println!("   statuses taken from the cell, by the reading that took each: {seen:?}");
    let early = seen.iter().filter(|(at, _)| *at <= ahead);
    let early: Vec<Phase> = early.map(|(_, phase)| *phase).collect();
    assert_eq!(early, [Phase::Starting], "{seen:?}");
    let later = seen.iter().find(|(at, _)| *at > ahead);
    let later = later.expect("the serving duties publish");
    assert!(
        matches!(later.1, Phase::Recovering | Phase::Serving),
        "{seen:?}"
    );
    assert!(
        ahead > 3,
        "the bring-up polls its owner at readings of its own"
    );
}
