use super::block::FormatId;
use super::block::Layout;
use super::root::{
    self, Decision, Head, HeadSlots, Labeled, Probed, Root, StoreLabel, decide, decide_kept,
    decide_under, warm_gate, warm_gate_under,
};
use super::unwritten_tests::{armed, atomic_area, led_root, probed, seed};
use super::{MetadataOutcome, Slot, Undecodable};
use crate::storage::record::Crc32c;
use crate::storage::recovery::session_at;
use crate::storage::seeded::SplitMix64;

const OWN: FormatId = FormatId([0x11; 16]);
const OTHER: FormatId = FormatId([0x22; 16]);
const THIRD: FormatId = FormatId([0x33; 16]);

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

fn ranked(format: FormatId, (generation, sequence): (u64, u64)) -> Probed {
    let reset = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    Some(Ok((format, Root { sequence, ..reset })))
}

fn blank() -> Probed {
    Some(Err(Undecodable::Blank))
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
        (Unlabeled, blank(), invalid(), Decision::Unformatted),
        (Unlabeled, below(OWN), invalid(), refused(OtherDevice)),
        (Unlabeled, invalid(), below(OTHER), refused(OtherDevice)),
        (Unlabeled, above(OWN), above(OWN), refused(OtherDevice)),
        (Unlabeled, UNREADABLE, invalid(), unreadable(Slot::A)),
        (Unlabeled, below(OWN), UNREADABLE, unreadable(Slot::B)),
        (Pending(OWN), invalid(), invalid(), Decision::Unformatted),
        (Pending(OWN), invalid(), blank(), Decision::Unformatted),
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
        (Committed(OWN), blank(), above(OTHER), refused(OtherDevice)),
        (Committed(OWN), invalid(), above(OTHER), unreadable(Slot::A)),
        (Committed(OWN), invalid(), below(OTHER), unreadable(Slot::A)),
        (Committed(OWN), below(OTHER), invalid(), unreadable(Slot::B)),
        (Committed(OWN), blank(), blank(), refused(BlankDevice)),
        (Committed(OWN), blank(), invalid(), unreadable(Slot::B)),
        (Committed(OWN), invalid(), blank(), unreadable(Slot::A)),
        (Committed(OWN), invalid(), invalid(), unreadable(Slot::A)),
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
        (
            Committed(OTHER),
            foreign(),
            below(OWN),
            Some(Unsupported {
                slot: Slot::A,
                version: 0x8003,
            }),
        ),
        (
            Committed(OWN),
            below(OTHER),
            below(OTHER),
            Some(OtherDevice),
        ),
        (
            Committed(OWN),
            below(OWN),
            below(OTHER),
            Some(FormatMismatch),
        ),
        (
            Committed(OWN),
            below(OTHER),
            below(OWN),
            Some(FormatMismatch),
        ),
        (
            Committed(OWN),
            below(OTHER),
            below(FormatId([0x33; 16])),
            Some(FormatMismatch),
        ),
        (
            Committed(OTHER),
            tie_root(Slot::A, false),
            tie_root(Slot::B, true),
            Some(OtherDevice),
        ),
        (
            Committed(OWN),
            UNREADABLE,
            below(OTHER),
            unreadable(Slot::A),
        ),
        (
            Committed(OWN),
            below(OTHER),
            UNREADABLE,
            unreadable(Slot::B),
        ),
        (Committed(OWN), blank(), below(OTHER), Some(OtherDevice)),
        (Committed(OWN), below(OTHER), invalid(), unreadable(Slot::B)),
        (Committed(OWN), invalid(), below(OTHER), unreadable(Slot::A)),
        (Committed(OWN), layout(), below(OTHER), Some(FormatMismatch)),
        (Committed(OWN), below(OTHER), layout(), Some(FormatMismatch)),
        (
            Committed(OWN),
            below(OTHER),
            unsupported(),
            Some(Unsupported {
                slot: Slot::B,
                version: 9,
            }),
        ),
        (
            Committed(OWN),
            below(OTHER),
            foreign(),
            Some(Unsupported {
                slot: Slot::B,
                version: 0x8003,
            }),
        ),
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
        (Committed(OWN), blank(), blank(), Some(BlankDevice)),
        (Committed(OWN), blank(), invalid(), unreadable(Slot::B)),
        (Committed(OWN), invalid(), blank(), unreadable(Slot::A)),
        (Committed(OWN), invalid(), invalid(), unreadable(Slot::A)),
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
            Some(Unsupported {
                slot: Slot::A,
                version: 9,
            }),
        ),
        (Committed(OWN), below(OTHER), layout(), Some(FormatMismatch)),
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
            blank(),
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
fn a_shared_record_takes_the_baseline_s_result_on_both_gates_outside_its_lower_root_rule() {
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

/// `EARLIER` samples three session values below [`session`] with the same `g`.
const EARLIER: [u64; 3] = [(1 << 32) + 2, (1 << 32) + 4, (1 << 32) + 14];

#[test]
fn a_shared_record_s_cold_decision_resets_over_the_lower_generation_of_two_format_ids_below_its_session()
 {
    let mut opened = 0;
    for (at, &low) in EARLIER.iter().enumerate() {
        for &high in &EARLIER[at + 1..] {
            for (stale, kept) in [(0, 0), (9, 0), (0, 9)] {
                let (lower, higher) = (ranked(OTHER, (low, stale)), ranked(OWN, (high, kept)));
                for (a, b, first) in [(&lower, &higher, Slot::A), (&higher, &lower, Slot::B)] {
                    let row =
                        format!("{low}.{stale} below {high}.{kept}, written first at {first:?}");
                    assert_eq!(
                        decide_under(a, b, &session(), Labeled::Shared),
                        reset(OWN, first),
                        "{row}"
                    );
                    assert_eq!(
                        decide(a, b, &session()),
                        refused(MetadataOutcome::FormatMismatch),
                        "{row}: premise: the baseline decision refuses the pair"
                    );
                    assert_eq!(warm_gate_under(a, b, Labeled::Shared), None, "{row}");
                    let in_a = if first == Slot::A { OTHER } else { OWN };
                    assert_eq!(
                        root::warm_format(a, b, Labeled::Shared),
                        Some(in_a),
                        "{row}: the warm format is slot A's"
                    );
                    opened += 1;
                }
            }
        }
    }
    assert_eq!(
        opened, 18,
        "three pairs of generations, three pairs of sequences, two slot orders"
    );
}

#[test]
fn a_shared_record_keeps_the_refusal_over_two_format_ids_at_one_generation_of_another_g_or_at_its_session()
 {
    use MetadataOutcome::{FormatMismatch, SlotUnreadable, Unsupported};
    let at = session().get();
    let own = |generation: u64, sequence: u64| ranked(OWN, (generation, sequence));
    let other = |generation: u64, sequence: u64| ranked(OTHER, (generation, sequence));
    let unsupported_in = |slot| Unsupported { slot, version: 9 };
    let rows: Vec<(&str, Probed, Probed, MetadataOutcome)> = vec![
        (
            "one generation",
            other(at - 2, 0),
            own(at - 2, 0),
            FormatMismatch,
        ),
        (
            "one generation, a higher sequence in B",
            other(at - 2, 0),
            own(at - 2, 1),
            FormatMismatch,
        ),
        (
            "one generation, a higher sequence in A",
            other(at - 2, 1),
            own(at - 2, 0),
            FormatMismatch,
        ),
        (
            "the lower root of generation 0",
            other(5, 0),
            own(at - 2, 0),
            FormatMismatch,
        ),
        (
            "both roots of generation 0",
            other(4, 0),
            own(5, 0),
            FormatMismatch,
        ),
        (
            "the higher root at the session",
            other(at - 2, 0),
            own(at, 0),
            FormatMismatch,
        ),
        (
            "the higher root above the session",
            other(at - 2, 0),
            own(at + 2, 0),
            FormatMismatch,
        ),
        (
            "the higher root of the next generation",
            other(at - 2, 0),
            own(2 << 32, 0),
            FormatMismatch,
        ),
        (
            "both roots at or above the session",
            other(at, 0),
            own(at + 2, 0),
            FormatMismatch,
        ),
        (
            "slot A unreadable",
            UNREADABLE,
            own(at - 2, 0),
            SlotUnreadable { slot: Slot::A },
        ),
        (
            "slot B unreadable",
            other(at - 4, 0),
            UNREADABLE,
            SlotUnreadable { slot: Slot::B },
        ),
        (
            "slot A of another version",
            unsupported(),
            own(at - 2, 0),
            unsupported_in(Slot::A),
        ),
        (
            "slot B of another version",
            other(at - 4, 0),
            unsupported(),
            unsupported_in(Slot::B),
        ),
        (
            "slot A of another layout",
            layout(),
            own(at - 2, 0),
            FormatMismatch,
        ),
        (
            "slot B of another layout",
            other(at - 4, 0),
            layout(),
            FormatMismatch,
        ),
    ];
    for (row, a, b, outcome) in rows {
        for (a, b) in [(&a, &b), (&b, &a)] {
            let swapped = match outcome {
                SlotUnreadable { .. } if a.is_none() => SlotUnreadable { slot: Slot::A },
                SlotUnreadable { .. } => SlotUnreadable { slot: Slot::B },
                Unsupported { .. } if *a == unsupported() => unsupported_in(Slot::A),
                Unsupported { .. } => unsupported_in(Slot::B),
                outcome => outcome,
            };
            assert_eq!(
                decide_under(a, b, &session(), Labeled::Shared),
                refused(swapped),
                "{row}: {a:?} {b:?}"
            );
            assert_eq!(
                decide(a, b, &session()),
                refused(swapped),
                "{row}: premise: the baseline decision"
            );
        }
    }
    let next = session_at(2, 7);
    assert_eq!(next.get() >> 32, 2, "premise: a session of generation 2");
    for (low, high) in [(EARLIER[0], EARLIER[1]), (EARLIER[2], (2 << 32) + 2)] {
        let (a, b) = (other(low, 0), own(high, 0));
        assert!(
            low < high && high < next.get(),
            "premise: both below the session"
        );
        assert_eq!(
            decide_under(&a, &b, &next, Labeled::Shared),
            refused(FormatMismatch),
            "a root of generation 1 under a session of generation 2: {low} {high}"
        );
    }
}

#[test]
fn root_validation_s_refusals_stand_under_every_label_except_beside_a_committed_label_s_higher_root()
 {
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
    let mut outranked = 0;
    for (a, b) in pairs() {
        let baseline = decide(&a, &b, &session());
        let Decision::Refused(outcome) = baseline else {
            continue;
        };
        if outcome == MetadataOutcome::StaleSession {
            continue;
        }
        for label in labels {
            let higher = [(&a, &b), (&b, &a)]
                .iter()
                .any(|&(own, other)| *own == above(OWN) && *other == below(OTHER));
            let expected = if label == Labeled::Committed(OWN) && higher {
                outranked += 1;
                refused(MetadataOutcome::StaleSession)
            } else {
                baseline
            };
            assert_eq!(
                decide_under(&a, &b, &session(), label),
                expected,
                "{label:?} {a:?} {b:?}"
            );
        }
    }
    assert_eq!(
        outranked, 2,
        "the label's root at the session above the other ID's root, in each slot order"
    );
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
            let zeroed = (a.clone(), b.clone()) == (blank(), blank());
            assert!(
                gated != Some(MetadataOutcome::BlankDevice) || zeroed,
                "{label:?} {a:?} {b:?}: only two zeroed slots read blank"
            );
        }
    }
}

fn blank_device_refuses_the_format() {
    let decided = decide_under(&blank(), &blank(), &session(), Labeled::Committed(OWN));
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

const RANKS: [(u64, u64); 4] = [(3, 0), (3, 1), (4, 0), (4, 1)];

type Ranked = (FormatId, (u64, u64));

/// `two_id_pairs` generates 96 ordered pairs per label: 6 ordered pairs of distinct format IDs × 4 choices from `RANKS` per root.
fn two_id_pairs() -> Vec<(Labeled, Ranked, Ranked)> {
    let labels = [
        Labeled::Shared,
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
    ];
    let roots: Vec<_> = [OWN, OTHER, THIRD]
        .into_iter()
        .flat_map(|format| RANKS.map(|rank| (format, rank)))
        .collect();
    let mut pairs = Vec::new();
    for label in labels {
        for &a in &roots {
            for &b in roots.iter().filter(|b| b.0 != a.0) {
                pairs.push((label, a, b));
            }
        }
    }
    pairs
}

#[test]
fn of_two_format_ids_of_another_generation_only_a_committed_label_s_strictly_higher_root_opens() {
    use MetadataOutcome::FormatMismatch;
    assert!(
        RANKS
            .iter()
            .all(|&(generation, _)| generation < session().get())
    );
    let (mut opened, mut tied, mut higher, mut unmatched, mut unlabeled) = (0, 0, 0, 0, 0);
    for (label, (f, p), (g, q)) in two_id_pairs() {
        let (a, b) = (ranked(f, p), ranked(g, q));
        let cold = decide_under(&a, &b, &session(), label);
        let warm = warm_gate_under(&a, &b, label);
        let own = [(f, p, q, Slot::B), (g, q, p, Slot::A)]
            .into_iter()
            .find(|(format, ..)| *format == OWN);
        let expected = match (label, own) {
            (Labeled::Committed(_), Some((_, own, other, stale))) if own > other => {
                opened += 1;
                (reset(OWN, stale), None)
            }
            (Labeled::Committed(_), Some((_, own, other, _))) => {
                *(if own == other { &mut tied } else { &mut higher }) += 1;
                (refused(FormatMismatch), Some(FormatMismatch))
            }
            (Labeled::Committed(_), None) => {
                unmatched += 1;
                (refused(FormatMismatch), Some(FormatMismatch))
            }
            (Labeled::Shared, _) => {
                unlabeled += 1;
                (refused(FormatMismatch), None)
            }
            (Labeled::Unlabeled | Labeled::Pending(_), _) => {
                unlabeled += 1;
                (refused(FormatMismatch), Some(FormatMismatch))
            }
        };
        assert_eq!((cold, warm), expected, "{label:?} {f:?}{p:?} {g:?}{q:?}");
    }
    assert_eq!(
        (opened, tied, higher, unmatched, unlabeled),
        (24, 16, 24, 32, 288),
        "opened, ties, higher roots of another ID, pairs without the label's ID, other labels"
    );
}

fn a_root_at_or_above_the_label_s_root_is_refused() {
    let at = session().get();
    let label = Labeled::Committed(OWN);
    for (own, other) in [
        ((at - 2, 0), (at - 2, 0)),
        ((at - 2, 1), (at - 2, 1)),
        ((at - 2, 0), (at - 2, 1)),
        ((at - 2, 0), (at - 1, 0)),
    ] {
        let (kept, beside) = (ranked(OWN, own), ranked(OTHER, other));
        for (a, b) in [(&kept, &beside), (&beside, &kept)] {
            let cold = decide_under(a, b, &session(), label);
            let warm = warm_gate_under(a, b, label);
            assert!(
                cold == refused(MetadataOutcome::FormatMismatch)
                    && warm == Some(MetadataOutcome::FormatMismatch),
                "a root of another ID at or above the label's root is served: {a:?} {b:?} decides {cold:?} cold and {warm:?} warm"
            );
        }
    }
}

#[test]
fn a_root_of_another_id_that_ties_or_stands_higher_keeps_the_refusal_on_both_gates() {
    a_root_at_or_above_the_label_s_root_is_refused();
}

#[test]
#[should_panic(expected = "a root of another ID at or above the label's root is served")]
fn negative_control_a_gate_that_takes_the_label_s_root_at_any_order_serves_beside_a_tied_root() {
    let _reset = Reset::planting(root::Plant::AnyOrder);
    a_root_at_or_above_the_label_s_root_is_refused();
}

fn blank_device_refuses_the_warm_load() {
    let gated = warm_gate_under(&blank(), &blank(), Labeled::Committed(OWN));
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
        Self::planting(root::Plant::IgnoreLabel)
    }

    pub(crate) fn planting(plant: root::Plant) -> Self {
        root::PLANT.with(|cell| cell.set(Some(plant)));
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

fn arbitrary_slots_read_damaged() {
    let both = |outcome| (Some(outcome), refused(outcome));
    let zeroed = vec![0; SLOTS.unit as usize];
    assert_eq!(
        gated(&zeroed, &zeroed),
        both(MetadataOutcome::BlankDevice),
        "two zeroed slots"
    );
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
            both(MetadataOutcome::SlotUnreadable { slot: Slot::A }),
            "seed {ARBITRARY:#x}: two slots of arbitrary bytes, {bytes}, read damaged under a committed label (Plant::MagicAlone fails here)"
        );
    }
}

#[test]
fn two_slots_of_arbitrary_bytes_read_damaged_under_a_committed_label_and_two_zeroed_slots_blank() {
    arbitrary_slots_read_damaged();
    let failed = armed(arbitrary_slots_read_damaged);
    assert!(
        failed.contains("behind the root magic, read damaged under a committed label (Plant::MagicAlone fails here)"),
        "{failed}"
    );
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
#[path = "label_pair_tests.rs"]
pub(crate) mod grids;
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
        (Unstated, &own, opens),
        (Unstated, &stale, refused(StaleSession)),
        (Nothing, &own, refused(OtherDevice)),
        (Nothing, &stale, refused(OtherDevice)),
        (Pending(OWN), &own, opens),
        (Pending(OTHER), &own, refused(OtherDevice)),
        (Committed(OWN), &own, opens),
        (Committed(OWN), &stale, refused(StaleSession)),
        (Committed(OTHER), &stale, refused(OtherDevice)),
        (Unrecorded, &own, opens),
        (Unrecorded, &odd, refused(OtherDevice)),
        (Unrecorded, &elder, refused(OtherDevice)),
        (Unrecorded, &stale, refused(StaleSession)),
    ];
    let blank = invalid();
    for (label, a, cold) in rows {
        let decided = decide(a, &blank, &session());
        let kept = decide_kept(decided, (a, &blank), &session(), label);
        assert_eq!(kept, cold, "{label:?} over {a:?}");
    }
    let lower = valid(OTHER, session().get() - 4);
    let level = valid(OTHER, session().get() - 2);
    let shared = |b: &Probed| decide_under(&own, b, &session(), Labeled::Shared);
    assert_eq!(
        (shared(&lower), shared(&level)),
        (reset(OWN, Slot::B), refused(FormatMismatch)),
        "premise: the shared decision resets over the lower root of another ID and refuses two IDs at one generation"
    );
    let pairs = [
        (Unstated, reset(OWN, Slot::B)),
        (Unrecorded, refused(FormatMismatch)),
        (Nothing, refused(FormatMismatch)),
        (Pending(OWN), refused(FormatMismatch)),
        (Committed(OWN), refused(FormatMismatch)),
        (Committed(OTHER), refused(FormatMismatch)),
    ];
    for (label, over_lower) in pairs {
        let kept = decide_kept(Decision::Unformatted, (&blank, &blank), &session(), label);
        assert_eq!(kept, Decision::Unformatted, "{label:?}");
        let kept = decide_kept(shared(&lower), (&own, &lower), &session(), label);
        assert_eq!(
            kept, over_lower,
            "{label:?} over a lower root of another ID"
        );
        let kept = decide_kept(shared(&level), (&own, &level), &session(), label);
        assert_eq!(
            kept,
            refused(FormatMismatch),
            "{label:?} over two IDs at one generation"
        );
    }
}

const FIRST: FormatId = FormatId([0x44; 16]);

fn headed(slots: HeadSlots, first: Labeled) -> Option<Head> {
    Some(Head { slots, first })
}

fn both_gates(
    pair: &(Probed, Probed),
    label: Labeled,
    head: Option<Head>,
) -> (Option<MetadataOutcome>, Decision) {
    (
        warm_gate_under(&pair.0, &pair.1, (label, head)),
        decide_under(&pair.0, &pair.1, &session(), (label, head)),
    )
}

#[test]
fn a_range_whose_own_slots_hold_arbitrary_bytes_ends_by_the_drive_s_first_slots() {
    let area = atomic_area(SLOTS.metadata_units);
    let zeroed = vec![0; SLOTS.unit as usize];
    let mut words = SplitMix64::new(ARBITRARY);
    let mut seeded = [zeroed.clone(), zeroed.clone()];
    seeded.iter_mut().for_each(|slot| seed(&mut words, slot));
    let own = (
        probed(&area, &seeded[0], Slot::A),
        probed(&area, &seeded[1], Slot::B),
    );
    let unit = (
        probed(&area, &zeroed, Slot::A),
        probed(&area, &zeroed, Slot::B),
    );
    let zeros = HeadSlots::of(&unit.0, &unit.1);
    assert_eq!(zeros, HeadSlots::Zeros);
    let committed = Labeled::Committed(OWN);
    let ends = |outcome| (Some(outcome), refused(outcome));
    let unreadable = |slot| ends(MetadataOutcome::SlotUnreadable { slot });
    assert_eq!(
        both_gates(&own, committed, None),
        unreadable(Slot::A),
        "a whole drive"
    );
    for first in [Labeled::Unlabeled, Labeled::Pending(FIRST)] {
        assert_eq!(
            both_gates(&own, committed, headed(zeros, first)),
            unreadable(Slot::A),
            "{first:?}: no root was recorded at the head, so its zeros say nothing of the drive"
        );
    }
    let recorded = headed(zeros, Labeled::Committed(FIRST));
    let blank = ends(MetadataOutcome::BlankDevice);
    assert_eq!(both_gates(&own, committed, recorded), blank);
    let damaged = |slot: Slot| match slot {
        Slot::A => (own.0.clone(), unit.1.clone()),
        Slot::B => (unit.0.clone(), own.1.clone()),
    };
    for slot in [Slot::A, Slot::B] {
        assert_eq!(
            both_gates(&damaged(slot), committed, None),
            unreadable(slot),
            "a whole drive with slot {slot:?} damaged waits for a person"
        );
        assert_eq!(
            both_gates(&damaged(slot), committed, recorded),
            blank,
            "slot {slot:?} damaged: the first range committed its roots at the head, so zeros there are \
             another drive's, a blank one, and the bytes in one slot of this range are not this range's \
             damaged root"
        );
    }
}

#[test]
fn every_row_of_the_head_table_holds() {
    let other = Some(MetadataOutcome::OtherDevice);
    let blank = Some(MetadataOutcome::BlankDevice);
    let unreadable = MetadataOutcome::SlotUnreadable { slot: Slot::A };
    let one = |id| HeadSlots::Roots(id, None);
    let two = |x, y| HeadSlots::Roots(x, Some(y));
    let (absent, pending, committed) = (
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
    );
    let (unrecorded, begun, recorded) = (
        Labeled::Unlabeled,
        Labeled::Pending(FIRST),
        Labeled::Committed(FIRST),
    );
    let own = (invalid(), invalid());
    // The range's label, the head, the first range's label, and the end the head gives.
    let rows: [(Labeled, HeadSlots, Labeled, Option<MetadataOutcome>); 32] = [
        (committed, HeadSlots::Zeros, recorded, blank),
        (committed, HeadSlots::Zeros, begun, None),
        (committed, HeadSlots::Zeros, unrecorded, None),
        (committed, HeadSlots::Zeros, Labeled::Shared, None),
        (committed, one(FIRST), recorded, None),
        (committed, one(FIRST), begun, None),
        (committed, two(OTHER, FIRST), recorded, None),
        (committed, two(FIRST, OTHER), recorded, None),
        (committed, one(OTHER), recorded, other),
        (committed, one(OTHER), begun, other),
        (committed, two(OTHER, THIRD), recorded, other),
        (committed, one(OWN), recorded, other),
        (committed, one(OTHER), unrecorded, None),
        (committed, one(OTHER), Labeled::Shared, None),
        (committed, HeadSlots::Other, recorded, None),
        (pending, HeadSlots::Zeros, recorded, None),
        (pending, HeadSlots::Zeros, unrecorded, None),
        (pending, one(FIRST), recorded, None),
        (pending, one(FIRST), begun, None),
        (pending, two(THIRD, FIRST), recorded, None),
        (pending, one(OTHER), recorded, other),
        (pending, one(OTHER), unrecorded, other),
        (pending, two(OTHER, THIRD), unrecorded, other),
        (pending, HeadSlots::Other, unrecorded, None),
        (absent, HeadSlots::Zeros, recorded, None),
        (absent, one(FIRST), recorded, None),
        (absent, one(FIRST), begun, None),
        (absent, one(OTHER), recorded, other),
        (absent, one(OTHER), begun, other),
        (absent, one(OTHER), unrecorded, other),
        (absent, one(OTHER), Labeled::Shared, other),
        (Labeled::Shared, one(OTHER), unrecorded, None),
    ];
    for (label, slots, first, ends) in rows {
        let row = (label, slots, first);
        let today = both_gates(&own, label, None);
        let cold = match (ends, label) {
            (Some(outcome), _) => refused(outcome),
            (None, Labeled::Committed(_)) => refused(unreadable),
            (None, _) => Decision::Unformatted,
        };
        assert_eq!(
            today.1,
            match label {
                Labeled::Committed(_) => refused(unreadable),
                _ => Decision::Unformatted,
            },
            "{row:?}: today's cold end"
        );
        let warm = match (ends, label) {
            (Some(outcome), Labeled::Committed(_)) => Some(outcome),
            _ => today.0,
        };
        assert_eq!(
            both_gates(&own, label, headed(slots, first)),
            (warm, cold),
            "{row:?}"
        );
    }
}

#[test]
fn the_head_changes_no_end_of_a_pair_that_holds_a_valid_root_or_a_slot_whose_read_failed() {
    let heads = [
        headed(HeadSlots::Zeros, Labeled::Committed(FIRST)),
        headed(HeadSlots::Roots(OTHER, None), Labeled::Unlabeled),
        headed(
            HeadSlots::Roots(OTHER, Some(THIRD)),
            Labeled::Committed(FIRST),
        ),
        headed(HeadSlots::Other, Labeled::Pending(FIRST)),
    ];
    let labels = [
        Labeled::Shared,
        Labeled::Unlabeled,
        Labeled::Pending(OWN),
        Labeled::Committed(OWN),
    ];
    let decided = |probed: &Probed| matches!(probed, None | Some(Ok(_)));
    let kept: Vec<_> = pairs()
        .into_iter()
        .filter(|(a, b)| decided(a) || decided(b))
        .collect();
    assert!(
        kept.len() >= 8,
        "the pairs hold valid roots and unread slots: {}",
        kept.len()
    );
    for pair in &kept {
        for label in labels {
            let today = both_gates(pair, label, None);
            for head in heads {
                assert_eq!(
                    both_gates(pair, label, head),
                    today,
                    "{pair:?} {label:?} {head:?}"
                );
            }
        }
    }
}

#[test]
fn the_drive_s_first_slots_read_zeros_roots_or_neither() {
    let roots = |x, y| HeadSlots::Roots(x, y);
    let rows = [
        ((blank(), blank()), HeadSlots::Zeros),
        ((below(OWN), below(OWN)), roots(OWN, Some(OWN))),
        ((below(OWN), below(OTHER)), roots(OWN, Some(OTHER))),
        ((below(OTHER), invalid()), roots(OTHER, None)),
        ((blank(), below(OTHER)), roots(OTHER, None)),
        ((blank(), invalid()), HeadSlots::Other),
        ((invalid(), invalid()), HeadSlots::Other),
        ((foreign(), blank()), HeadSlots::Other),
        ((UNREADABLE, blank()), HeadSlots::Other),
        ((blank(), UNREADABLE), HeadSlots::Other),
        ((UNREADABLE, below(OWN)), HeadSlots::Other),
        ((below(OWN), UNREADABLE), HeadSlots::Other),
    ];
    for ((a, b), slots) in rows {
        assert_eq!(HeadSlots::of(&a, &b), slots, "{a:?} {b:?}");
    }
}
