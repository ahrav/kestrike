//! The phase of the schedule under late observations, and the refusal of a period of zero.

use super::slots::{SlotError, Slots};
use std::time::{Duration, Instant};

#[test]
fn a_late_start_keeps_the_phase_and_makes_up_no_slot() {
    let ms = Duration::from_millis;
    let at = Instant::now();
    let mut slots = Slots::open(at + ms(10), ms(10)).unwrap();
    assert_eq!(slots.take(at + ms(9)).unwrap(), None);
    let one = slots.take(at + ms(11)).unwrap().unwrap();
    let late_slots = 1 + usize::from(slots.take(at + ms(11)).unwrap().is_some());
    assert_eq!((one.sequence, one.late_by, late_slots), (1, ms(1), 1));
    assert_eq!(
        slots.deadline(),
        at + ms(20),
        "lateness does not move the phase"
    );

    let two = slots.take(at + ms(46)).unwrap().unwrap();
    assert_eq!((two.sequence, two.late_by), (2, ms(26)));
    let made_up = usize::from(slots.take(at + ms(46)).unwrap().is_some());
    assert_eq!(
        made_up, 0,
        "missed slots cannot be replayed as extra starts at this wake"
    );
    assert_eq!(slots.take(at + ms(49)).unwrap(), None);
    let five = slots.take(at + ms(50)).unwrap().unwrap();
    assert_eq!((five.sequence, five.late_by), (5, ms(0)));

    let mut other = Slots::open(at + ms(2), ms(7)).unwrap();
    assert_eq!(other.take(at + ms(2)).unwrap().unwrap().sequence, 1);
    assert_eq!(other.deadline(), at + ms(9));
    let two = other.take(at + ms(10)).unwrap().unwrap();
    assert_eq!((two.sequence, two.late_by), (2, ms(1)));
    assert_eq!(other.deadline(), at + ms(16));
}

#[test]
fn a_zero_period_cannot_open_a_slot_source() {
    assert!(matches!(
        Slots::open(Instant::now(), Duration::ZERO),
        Err(SlotError::ZeroPeriod)
    ));
}
