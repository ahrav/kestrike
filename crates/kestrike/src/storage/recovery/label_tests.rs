use super::block::FormatId;
use super::root::{
    self, Decision, Labeled, Probed, Root, decide, decide_under, warm_gate, warm_gate_under,
};
use super::{MetadataOutcome, Slot, Undecodable};
use crate::storage::recovery::session_at;

const OWN: FormatId = FormatId([0x11; 16]);
const OTHER: FormatId = FormatId([0x22; 16]);

fn session() -> super::Session {
    session_at(1, 7)
}

fn valid(format: FormatId, generation: u64) -> Probed {
    let root = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    Some(Ok((format, root)))
}

fn below(format: FormatId) -> Probed {
    valid(format, session().get() - 1)
}

fn above(format: FormatId) -> Probed {
    valid(format, session().get())
}

fn invalid() -> Probed {
    Some(Err(Undecodable::Invalid))
}

const UNREADABLE: Probed = None;

fn refused(outcome: MetadataOutcome) -> Decision {
    Decision::Refused(outcome)
}

fn reset(format: FormatId) -> Decision {
    Decision::Reset {
        format,
        session: session().get(),
        first: Slot::A,
    }
}

#[test]
fn every_row_of_the_cold_label_table_holds() {
    use Labeled::{Committed, Pending, Unlabeled};
    use MetadataOutcome::{BlankDevice, FormatMismatch, OtherDevice, SlotUnreadable, StaleSession};
    let unreadable = |slot| refused(SlotUnreadable { slot });
    let rows: Vec<(Labeled, Probed, Probed, Decision)> = vec![
        (Unlabeled, invalid(), invalid(), Decision::Unformatted),
        (Unlabeled, below(OWN), invalid(), refused(OtherDevice)),
        (Unlabeled, invalid(), below(OTHER), refused(OtherDevice)),
        (Unlabeled, above(OWN), above(OWN), refused(OtherDevice)),
        (Unlabeled, UNREADABLE, invalid(), unreadable(Slot::A)),
        (Unlabeled, below(OWN), UNREADABLE, unreadable(Slot::B)),
        (Pending(OWN), invalid(), invalid(), Decision::Unformatted),
        (Pending(OWN), below(OWN), invalid(), reset(OWN)),
        (Pending(OWN), below(OWN), below(OWN), reset(OWN)),
        (Pending(OWN), above(OWN), invalid(), refused(StaleSession)),
        (Pending(OWN), below(OTHER), invalid(), refused(OtherDevice)),
        (Pending(OWN), above(OTHER), invalid(), refused(OtherDevice)),
        (
            Pending(OWN),
            below(OWN),
            below(OTHER),
            refused(FormatMismatch),
        ),
        (Pending(OWN), UNREADABLE, below(OWN), unreadable(Slot::A)),
        (Pending(OWN), invalid(), UNREADABLE, unreadable(Slot::B)),
        (Committed(OWN), below(OWN), below(OWN), reset(OWN)),
        (Committed(OWN), invalid(), below(OWN), reset(OWN)),
        (
            Committed(OWN),
            above(OWN),
            below(OWN),
            refused(StaleSession),
        ),
        (
            Committed(OWN),
            below(OTHER),
            below(OTHER),
            refused(OtherDevice),
        ),
        (
            Committed(OWN),
            invalid(),
            above(OTHER),
            refused(OtherDevice),
        ),
        (Committed(OWN), invalid(), invalid(), refused(BlankDevice)),
        (Committed(OWN), UNREADABLE, invalid(), unreadable(Slot::A)),
        (Committed(OWN), UNREADABLE, UNREADABLE, unreadable(Slot::A)),
        (
            Committed(OWN),
            below(OWN),
            below(OTHER),
            refused(FormatMismatch),
        ),
    ];
    for (label, a, b, expected) in rows {
        let decided = match decide_under(&a, &b, &session(), label) {
            Decision::Reset {
                format, session, ..
            } => Decision::Reset {
                format,
                session,
                first: Slot::A,
            },
            decided => decided,
        };
        assert_eq!(decided, expected, "{label:?} {a:?} {b:?}");
    }
}

#[test]
fn every_row_of_the_warm_label_table_holds() {
    use Labeled::{Committed, Pending, Unlabeled};
    use MetadataOutcome::{BlankDevice, OtherDevice, SlotUnreadable};
    let unreadable = |slot| Some(SlotUnreadable { slot });
    let rows: Vec<(Labeled, Probed, Probed, Option<MetadataOutcome>)> = vec![
        (Committed(OWN), below(OWN), below(OWN), None),
        (Committed(OWN), below(OWN), invalid(), None),
        (Committed(OWN), invalid(), above(OWN), None),
        (Committed(OWN), UNREADABLE, below(OWN), None),
        (Committed(OWN), below(OWN), UNREADABLE, None),
        (
            Committed(OWN),
            below(OTHER),
            below(OTHER),
            Some(OtherDevice),
        ),
        (Committed(OWN), below(OWN), below(OTHER), Some(OtherDevice)),
        (Committed(OWN), UNREADABLE, below(OTHER), Some(OtherDevice)),
        (Committed(OWN), invalid(), invalid(), Some(BlankDevice)),
        (Committed(OWN), UNREADABLE, invalid(), unreadable(Slot::A)),
        (Committed(OWN), invalid(), UNREADABLE, unreadable(Slot::B)),
        (Committed(OWN), UNREADABLE, UNREADABLE, unreadable(Slot::A)),
        (Pending(OWN), below(OWN), below(OWN), Some(OtherDevice)),
        (Pending(OWN), invalid(), invalid(), Some(OtherDevice)),
        (Unlabeled, below(OWN), below(OWN), Some(OtherDevice)),
        (Unlabeled, invalid(), invalid(), Some(OtherDevice)),
    ];
    for (label, a, b, expected) in rows {
        assert_eq!(
            warm_gate_under(&a, &b, label),
            expected,
            "{label:?} {a:?} {b:?}"
        );
    }
}

fn pairs() -> Vec<(Probed, Probed)> {
    let slots = || {
        [
            below(OWN),
            above(OWN),
            below(OTHER),
            invalid(),
            Some(Err(Undecodable::Unsupported { version: 9 })),
            Some(Err(Undecodable::Foreign { version: 0x8003 })),
            UNREADABLE,
        ]
    };
    slots()
        .into_iter()
        .flat_map(|a| slots().into_iter().map(move |b| (a.clone(), b)))
        .collect()
}

#[test]
fn a_shared_record_takes_the_baseline_s_result_on_both_gates() {
    for (a, b) in pairs() {
        assert_eq!(
            decide_under(&a, &b, &session(), Labeled::Shared),
            decide(&a, &b, &session()),
            "{a:?} {b:?}"
        );
        assert_eq!(
            warm_gate_under(&a, &b, Labeled::Shared),
            warm_gate(&a, &b),
            "{a:?} {b:?}"
        );
    }
}

#[test]
fn root_validation_s_refusals_stand_under_every_label() {
    let labels = [
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
        Labeled::Committed(OTHER),
    ];
    for (a, b) in pairs() {
        let baseline = decide(&a, &b, &session());
        let Decision::Refused(outcome) = baseline else {
            continue;
        };
        if outcome == MetadataOutcome::StaleSession {
            continue;
        }
        for label in labels {
            assert_eq!(
                decide_under(&a, &b, &session(), label),
                baseline,
                "{label:?} {a:?} {b:?}"
            );
        }
    }
}

fn blank_device_refuses_the_format() {
    let decided = decide_under(&invalid(), &invalid(), &session(), Labeled::Committed(OWN));
    assert_eq!(
        decided,
        refused(MetadataOutcome::BlankDevice),
        "a blank device under a committed label refuses its format"
    );
}

#[test]
fn a_blank_device_under_a_committed_label_refuses_its_format() {
    blank_device_refuses_the_format();
}

#[test]
#[should_panic(expected = "a blank device under a committed label refuses its format")]
fn negative_control_a_gate_that_ignores_the_label_formats_a_blank_device() {
    let _reset = Reset::plant();
    blank_device_refuses_the_format();
}

pub(crate) struct Reset;

impl Reset {
    pub(crate) fn plant() -> Self {
        root::PLANT.with(|plant| plant.set(Some(root::Plant::IgnoreLabel)));
        Self
    }
}

impl Drop for Reset {
    fn drop(&mut self) {
        root::PLANT.with(|plant| plant.set(None));
    }
}
