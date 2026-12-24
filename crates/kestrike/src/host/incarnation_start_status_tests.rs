use super::standby::{nominated, witness_of};
use super::*;
use crate::host::Inbound;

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

#[test]
fn a_standby_that_takes_over_publishes_its_wait_s_status_and_no_other_ahead_of_its_lane_s_start() {
    let world = World::standby();
    let link: &'static Link = Box::leak(Box::default());
    let witness = witness_of(&world.store);
    let seen = Rc::new(RefCell::new(Vec::<(u32, Phase)>::new()));
    let (parked, read) = (Rc::clone(&seen), Rc::clone(&seen));
    let mut deliver = move || {
        if let Some(status) = link.status.take() {
            parked.borrow_mut().push((0, status.phase));
        }
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let drive = Drive {
        entered: true,
        reading: Box::new(move |count, _, _| {
            if let Some(status) = link.status.take() {
                read.borrow_mut().push((count, status.phase));
            }
        }),
        ..nominated(&mut deliver)
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a takeover's tenure ends at the stop");
    assert_eq!(ending.exit, Exit::Stopped);
    let seen = seen.take();
    let started = (ran.order.iter()).position(|event| *event == "start");
    let started = started.expect("the lane starts behind the bring-up");
    let ahead = (ran.order[..started].iter())
        .filter(|event| **event == "clock")
        .count();
    let ahead = u32::try_from(ahead).unwrap();
    println!(
        "   a standby's takeover read its turn clock {} times, {ahead} of them ahead of its lane's start",
        ran.readings
    );
    println!(
        "   statuses taken, by the clock reading that took each, 0 for the view period: {seen:?}"
    );
    let early = seen.iter().filter(|(at, _)| *at <= ahead);
    let early: Vec<Phase> = early.map(|(_, phase)| *phase).collect();
    assert!(early.contains(&Phase::Standby), "{seen:?}");
    let waits = |phase: &Phase| matches!(phase, Phase::Starting | Phase::Standby);
    assert!(early.iter().all(waits), "{seen:?}");
    let later = seen.iter().find(|(at, _)| *at > ahead);
    let later = later.expect("the serving duties publish");
    assert!(
        matches!(later.1, Phase::Recovering | Phase::Serving),
        "{seen:?}"
    );
}
