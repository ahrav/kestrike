use super::block::FormatId;
use super::block::Layout;
use super::root::{
    self, Decision, Labeled, Probed, Root, StoreLabel, decide, decide_kept, decide_under,
    warm_gate, warm_gate_kept, warm_gate_under,
};
use super::unwritten_tests::{armed, atomic_area, led_root, probed, seed};
use super::{MetadataOutcome, Slot, Undecodable};
use crate::storage::record::Crc32c;
use crate::storage::recovery::session_at;
use crate::storage::seeded::SplitMix64;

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

fn tie_root(slot: Slot, earlier_incarnation: bool) -> Probed {
    let layout = Layout {
        unit: 4096,
        metadata_units: 16,
    };
    let mut block = [0; 4096];
    let crc = Crc32c::detect();
    let mut root = Root::reset(
        session().get() - 1,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    root.incarnation -= u64::from(earlier_incarnation);
    root::encode(crc, layout, OWN, &root, slot, &mut block);
    let decoded = root::decode(crc, layout, &block, slot);
    assert_eq!(
        decoded,
        Ok((OWN, root)),
        "the tie fixture decodes at {slot:?}"
    );
    Some(decoded)
}

fn above(format: FormatId) -> Probed {
    valid(format, session().get())
}

fn higher() -> Probed {
    valid(OWN, session().get() - 1)
}

fn lower() -> Probed {
    valid(OWN, session().get() - 2)
}

fn invalid() -> Probed {
    Some(Err(Undecodable::Invalid))
}

const UNREADABLE: Probed = None;

fn layout() -> Probed {
    Some(Err(Undecodable::ForeignLayout))
}

fn unsupported() -> Probed {
    Some(Err(Undecodable::Unsupported { version: 9 }))
}

fn foreign() -> Probed {
    Some(Err(Undecodable::Foreign { version: 0x8003 }))
}

fn refused(outcome: MetadataOutcome) -> Decision {
    Decision::Refused(outcome)
}

fn reset(format: FormatId, first: Slot) -> Decision {
    Decision::Reset {
        format,
        session: session().get(),
        first,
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
        (Pending(OWN), below(OWN), invalid(), reset(OWN, Slot::B)),
        (Pending(OWN), below(OWN), below(OWN), reset(OWN, Slot::A)),
        (Pending(OWN), invalid(), below(OWN), reset(OWN, Slot::A)),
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
        (Committed(OWN), below(OWN), below(OWN), reset(OWN, Slot::A)),
        (Committed(OWN), invalid(), below(OWN), reset(OWN, Slot::A)),
        (Committed(OWN), below(OWN), invalid(), reset(OWN, Slot::B)),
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
        (Pending(OWN), invalid(), above(OWN), refused(StaleSession)),
        (Committed(OWN), invalid(), above(OWN), refused(StaleSession)),
        (Committed(OWN), above(OWN), invalid(), refused(StaleSession)),
        (Pending(OWN), invalid(), below(OTHER), refused(OtherDevice)),
        (Pending(OWN), invalid(), above(OTHER), refused(OtherDevice)),
        (Pending(OWN), higher(), lower(), reset(OWN, Slot::B)),
        (Pending(OWN), lower(), higher(), reset(OWN, Slot::A)),
        (Committed(OWN), higher(), lower(), reset(OWN, Slot::B)),
        (Committed(OWN), lower(), higher(), reset(OWN, Slot::A)),
    ];
    for (label, a, b, expected) in rows {
        let decided = decide_under(&a, &b, &session(), label);
        assert_eq!(decided, expected, "{label:?} {a:?} {b:?}");
    }
}

#[test]
fn every_row_of_the_warm_label_table_holds() {
    use Labeled::{Committed, Pending, Unlabeled};
    use MetadataOutcome::{
        BlankDevice, ForeignFormat, FormatMismatch, OtherDevice, SlotUnreadable, Unsupported,
    };
    let unreadable = |slot| Some(SlotUnreadable { slot });
    let rows: Vec<(Labeled, Probed, Probed, Option<MetadataOutcome>)> = vec![
        (Committed(OWN), below(OWN), below(OWN), None),
        (Committed(OWN), below(OWN), invalid(), None),
        (Committed(OWN), invalid(), above(OWN), None),
        (Committed(OWN), UNREADABLE, below(OWN), None),
        (Committed(OWN), below(OWN), UNREADABLE, None),
        (Committed(OWN), below(OWN), layout(), None),
        (Committed(OWN), foreign(), below(OWN), None),
        (Committed(OTHER), foreign(), below(OWN), Some(OtherDevice)),
        (
            Committed(OWN),
            below(OTHER),
            below(OTHER),
            Some(OtherDevice),
        ),
        (Committed(OWN), below(OWN), below(OTHER), Some(OtherDevice)),
        (Committed(OWN), below(OTHER), below(OWN), Some(OtherDevice)),
        (Committed(OWN), UNREADABLE, below(OTHER), Some(OtherDevice)),
        (Committed(OWN), layout(), invalid(), Some(FormatMismatch)),
        (Committed(OWN), invalid(), layout(), Some(FormatMismatch)),
        (Committed(OWN), layout(), layout(), Some(FormatMismatch)),
        (
            Committed(OWN),
            unsupported(),
            invalid(),
            Some(Unsupported {
                slot: Slot::A,
                version: 9,
            }),
        ),
        (
            Committed(OWN),
            foreign(),
            invalid(),
            Some(ForeignFormat {
                slot: Slot::A,
                version: 0x8003,
            }),
        ),
        (Committed(OWN), invalid(), invalid(), Some(BlankDevice)),
        (Committed(OWN), UNREADABLE, invalid(), unreadable(Slot::A)),
        (Committed(OWN), invalid(), UNREADABLE, unreadable(Slot::B)),
        (Committed(OWN), UNREADABLE, UNREADABLE, unreadable(Slot::A)),
        (Pending(OWN), below(OWN), below(OWN), Some(OtherDevice)),
        (Pending(OWN), invalid(), invalid(), Some(OtherDevice)),
        (Pending(OWN), UNREADABLE, below(OWN), unreadable(Slot::A)),
        (Pending(OWN), layout(), invalid(), Some(FormatMismatch)),
        (
            Committed(OWN),
            invalid(),
            unsupported(),
            Some(Unsupported {
                slot: Slot::B,
                version: 9,
            }),
        ),
        (
            Committed(OWN),
            invalid(),
            foreign(),
            Some(ForeignFormat {
                slot: Slot::B,
                version: 0x8003,
            }),
        ),
        (
            Pending(OWN),
            invalid(),
            unsupported(),
            Some(Unsupported {
                slot: Slot::B,
                version: 9,
            }),
        ),
        (Pending(OWN), invalid(), layout(), Some(FormatMismatch)),
        (Unlabeled, below(OWN), below(OWN), Some(OtherDevice)),
        (Unlabeled, invalid(), invalid(), Some(OtherDevice)),
        (Unlabeled, UNREADABLE, UNREADABLE, unreadable(Slot::A)),
        (Unlabeled, invalid(), UNREADABLE, unreadable(Slot::B)),
        (Committed(OWN), unsupported(), below(OWN), None),
        (Committed(OWN), below(OWN), unsupported(), None),
        (
            Unlabeled,
            unsupported(),
            below(OWN),
            Some(Unsupported {
                slot: Slot::A,
                version: 9,
            }),
        ),
        (
            Pending(OWN),
            unsupported(),
            below(OWN),
            Some(Unsupported {
                slot: Slot::A,
                version: 9,
            }),
        ),
        (
            Committed(OWN),
            unsupported(),
            below(OTHER),
            Some(OtherDevice),
        ),
        (
            Committed(OWN),
            unsupported(),
            foreign(),
            Some(ForeignFormat {
                slot: Slot::B,
                version: 0x8003,
            }),
        ),
        (
            Unlabeled,
            unsupported(),
            foreign(),
            Some(ForeignFormat {
                slot: Slot::B,
                version: 0x8003,
            }),
        ),
        (
            Pending(OWN),
            unsupported(),
            foreign(),
            Some(ForeignFormat {
                slot: Slot::B,
                version: 0x8003,
            }),
        ),
        (
            Committed(OWN),
            unsupported(),
            UNREADABLE,
            unreadable(Slot::B),
        ),
        (
            Committed(OWN),
            UNREADABLE,
            unsupported(),
            unreadable(Slot::A),
        ),
        (Unlabeled, unsupported(), UNREADABLE, unreadable(Slot::B)),
        (Pending(OWN), unsupported(), UNREADABLE, unreadable(Slot::B)),
        (Labeled::Shared, unsupported(), below(OWN), None),
        (Labeled::Shared, unsupported(), below(OTHER), None),
        (Labeled::Shared, unsupported(), UNREADABLE, None),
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
    let slots = |slot| {
        [
            tie_root(slot, false),
            above(OWN),
            below(OTHER),
            tie_root(slot, true),
            invalid(),
            unsupported(),
            foreign(),
            layout(),
            UNREADABLE,
        ]
    };
    let b = slots(Slot::B);
    slots(Slot::A)
        .into_iter()
        .flat_map(|a| b.iter().cloned().map(move |b| (a.clone(), b)))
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
    assert!(
        pairs()
            .iter()
            .any(|(a, b)| decide(a, b, &session()) == refused(MetadataOutcome::TiedRoots)),
        "premise: a tied pair stands among the pairs"
    );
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

#[test]
fn the_warm_gate_s_refusals_stand_and_no_recognizable_root_reads_blank_under_a_label() {
    let labels = [
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
        Labeled::Committed(OTHER),
    ];
    for (a, b) in pairs() {
        for label in labels {
            let gated = warm_gate_under(&a, &b, label);
            if let Some(refusal) = warm_gate(&a, &b) {
                assert_eq!(gated, Some(refusal), "{label:?} {a:?} {b:?}");
            }
            let blank = (a.clone(), b.clone()) == (invalid(), invalid());
            assert!(
                gated != Some(MetadataOutcome::BlankDevice) || blank,
                "{label:?} {a:?} {b:?}: only two invalid slots read blank"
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

fn blank_device_refuses_the_warm_load() {
    let gated = warm_gate_under(&invalid(), &invalid(), Labeled::Committed(OWN));
    assert_eq!(
        gated,
        Some(MetadataOutcome::BlankDevice),
        "a blank device under a committed label refuses its warm load"
    );
}

#[test]
fn a_blank_device_under_a_committed_label_refuses_its_warm_load() {
    blank_device_refuses_the_warm_load();
}

#[test]
#[should_panic(expected = "a blank device under a committed label refuses its warm load")]
fn negative_control_a_warm_gate_that_ignores_the_label_loads_a_blank_device() {
    let _reset = Reset::plant();
    blank_device_refuses_the_warm_load();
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

const ARBITRARY: u64 = 0x0B1A_4C0D_E5EE_D002;

const SLOTS: Layout = Layout {
    unit: 4096,
    metadata_units: 16,
};

fn gated(a: &[u8], b: &[u8]) -> (Option<MetadataOutcome>, Decision) {
    let area = atomic_area(SLOTS.metadata_units);
    let (a, b) = (probed(&area, a, Slot::A), probed(&area, b, Slot::B));
    let label = Labeled::Committed(OWN);
    (
        warm_gate_under(&a, &b, label),
        decide_under(&a, &b, &session(), label),
    )
}

fn arbitrary_slots_read_blank() {
    let blank = (
        Some(MetadataOutcome::BlankDevice),
        refused(MetadataOutcome::BlankDevice),
    );
    let zeroed = vec![0; SLOTS.unit as usize];
    assert_eq!(gated(&zeroed, &zeroed), blank, "two zeroed slots");
    let mut words = SplitMix64::new(ARBITRARY);
    let mut seeded = [zeroed.clone(), zeroed];
    seeded.iter_mut().for_each(|slot| seed(&mut words, slot));
    let led = [led_root(&mut words, SLOTS), led_root(&mut words, SLOTS)];
    for (bytes, [a, b]) in [("seeded", &seeded), ("behind the root magic", &led)] {
        assert!(
            [a, b].iter().all(|slot| slot.iter().any(|&byte| byte != 0)),
            "seed {ARBITRARY:#x}: each {bytes} slot holds nonzero bytes"
        );
        assert_eq!(
            gated(a, b),
            blank,
            "seed {ARBITRARY:#x}: two slots of arbitrary bytes, {bytes}, read blank under a committed label (Plant::MagicAlone fails here)"
        );
    }
}

/// With `armed`, the seeded slots carrying the root magic fail the `BlankDevice` assertion.
#[test]
fn two_slots_of_arbitrary_bytes_read_blank_under_a_committed_label_as_zeroed_slots_do() {
    arbitrary_slots_read_blank();
    let failed = armed(arbitrary_slots_read_blank);
    assert!(
        failed.contains("behind the root magic, read blank under a committed label (Plant::MagicAlone fails here)"),
        "{failed}"
    );
}

#[path = "label_position_tests.rs"]
mod positions;

#[test]
fn every_row_of_the_store_label_table_holds() {
    use MetadataOutcome::{FormatMismatch, OtherDevice, StaleSession};
    use StoreLabel::{Committed, Nothing, Pending, Unrecorded, Unstated};
    let own = valid(OWN, session().get() - 2);
    let odd = valid(OWN, session().get() - 1);
    let elder = valid(OWN, session().get() - (1 << 32));
    let stale = above(OWN);
    let opens = reset(OWN, Slot::B);
    let rows = [
        (Unstated, &own, opens, None),
        (Unstated, &stale, refused(StaleSession), None),
        (Nothing, &own, refused(OtherDevice), Some(OtherDevice)),
        (Nothing, &stale, refused(OtherDevice), Some(OtherDevice)),
        (Pending(OWN), &own, opens, None),
        (
            Pending(OTHER),
            &own,
            refused(OtherDevice),
            Some(OtherDevice),
        ),
        (Committed(OWN), &own, opens, None),
        (Committed(OWN), &stale, refused(StaleSession), None),
        (
            Committed(OTHER),
            &stale,
            refused(OtherDevice),
            Some(OtherDevice),
        ),
        (Unrecorded, &own, opens, Some(OtherDevice)),
        (Unrecorded, &odd, refused(OtherDevice), Some(OtherDevice)),
        (Unrecorded, &elder, refused(OtherDevice), Some(OtherDevice)),
        (Unrecorded, &stale, refused(StaleSession), Some(OtherDevice)),
    ];
    let blank = invalid();
    for (label, a, cold, warm) in rows {
        let decided = decide(a, &blank, &session());
        let kept = decide_kept(decided, (a, &blank), &session(), label);
        assert_eq!(kept, cold, "{label:?} over {a:?}");
        let gated = warm_gate_kept(a, &blank, &session(), label);
        assert_eq!(gated, warm, "{label:?} over {a:?}");
    }
    for label in [Unstated, Unrecorded, Nothing, Pending(OWN), Committed(OWN)] {
        let kept = decide_kept(Decision::Unformatted, (&blank, &blank), &session(), label);
        assert_eq!(kept, Decision::Unformatted, "{label:?}");
        assert_eq!(warm_gate_kept(&blank, &blank, &session(), label), None);
        let two = (&own, &valid(OTHER, session().get() - 4));
        let kept = decide_kept(refused(FormatMismatch), two, &session(), label);
        assert_eq!(kept, refused(FormatMismatch), "{label:?}");
    }
}
