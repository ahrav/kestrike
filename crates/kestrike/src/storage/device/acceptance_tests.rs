use super::acceptance::{
    AtomicReading, CacheReading, DeviceAcceptance, LossReading, Mechanism, Observation,
    OwnershipReading, Supply, SupplyRefusal, SupplyVerdict, attaches_kind, attaches_row, mechanism,
};
use std::mem::offset_of;

use super::identify::{AttachFacts, IdentifyMalformed, IdentifyRaw, IdentifySnapshot};
use super::identify_fixture::{EBS, Fields, facts};
use super::profile::{AtomicsRefusal, DeriveRefusal, ProfileRefusal, UnitSource};
use crate::bind::DeviceKind;
use crate::bind::kind_guard_tests::{test_source, workspace};
use crate::oracle::guard_tests::tokens;

const KINDS: [DeviceKind; 3] = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];

const SUPPLIES: [Supply; 4] = [
    Supply::Durable,
    Supply::Atomic,
    Supply::Ownership,
    Supply::Loss,
];

const FULL: [Option<Mechanism>; 4] = [
    Some(Mechanism::CompletionWithoutVolatileCache),
    Some(Mechanism::IdentifyAtomicUnit),
    Some(Mechanism::NvmeReservations),
    Some(Mechanism::ControlPlaneListing),
];

const ACCEPTED: [SupplyVerdict; 4] = [
    SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache),
    SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit),
    SupplyVerdict::Accepted(Mechanism::NvmeReservations),
    SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
];

fn record(kind: DeviceKind, facts: &AttachFacts, share_fits: bool) -> DeviceAcceptance {
    DeviceAcceptance::form(
        kind,
        "0000:00:1f.0".to_owned(),
        "Amazon Elastic Block Store".to_owned(),
        (0x1d0f, 0x8061),
        facts,
        share_fits,
    )
}

fn under(row: [Option<Mechanism>; 4], facts: &AttachFacts) -> DeviceAcceptance {
    DeviceAcceptance::with_row(
        DeviceKind::Ebs,
        row,
        "0000:00:1f.0".to_owned(),
        "Amazon Elastic Block Store".to_owned(),
        (0x1d0f, 0x8061),
        facts,
        true,
    )
}

fn form(kind: DeviceKind, fields: Fields) -> DeviceAcceptance {
    record(kind, &facts(fields), true)
}

const NO_MECHANISM: SupplyVerdict = SupplyVerdict::Refused(SupplyRefusal::NoMechanism);

#[test]
fn no_mechanism_is_every_verdict_of_nvme_and_hdd_and_none_of_ebs() {
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        assert_eq!(SUPPLIES.map(|supply| mechanism(kind, supply)), [None; 4]);
        let record = form(kind, EBS);
        assert_eq!(record.verdicts(), [NO_MECHANISM; 4], "{kind}");
        assert!(record.unsupplied(), "{kind}");
    }
    let record = form(DeviceKind::Ebs, EBS);
    assert!(!record.verdicts().contains(&NO_MECHANISM));
    assert!(!record.unsupplied());
}

#[test]
fn a_kind_attaches_exactly_when_its_record_is_supplied() {
    for kind in KINDS {
        assert_eq!(attaches_kind(kind), !form(kind, EBS).unsupplied(), "{kind}");
    }
    assert!(attaches_kind(DeviceKind::Ebs));
    for supply in SUPPLIES {
        let mut row = FULL;
        row[supply.index()] = None;
        assert_eq!(
            (attaches_row(row), under(row, &facts(EBS)).unsupplied()),
            (false, true),
            "a row with a mechanism for every supply but {supply:?} does not attach, and its record is unsupplied"
        );
    }
}

#[test]
fn each_mechanism_of_the_table_stands_in_the_slot_of_its_own_supply() {
    for kind in KINDS {
        for supply in SUPPLIES {
            assert!(
                mechanism(kind, supply).is_none_or(|mechanism| mechanism.supply() == supply),
                "{kind} {supply:?}"
            );
        }
    }
}

#[test]
#[should_panic(expected = "stands in slot 0")]
fn a_mechanism_in_the_slot_of_another_supply_is_refused() {
    under(
        [Some(Mechanism::ControlPlaneListing), None, None, None],
        &facts(EBS),
    );
}

#[test]
fn completion_without_volatile_cache_accepts_s1_of_an_ebs_device_without_a_write_cache() {
    assert_eq!(
        mechanism(DeviceKind::Ebs, Supply::Durable),
        Some(Mechanism::CompletionWithoutVolatileCache)
    );
    let record = form(DeviceKind::Ebs, EBS);
    assert_eq!(
        record.durable().verdict(),
        SupplyVerdict::Accepted(Mechanism::CompletionWithoutVolatileCache)
    );
    assert_eq!(
        *record.durable().reading(),
        Observation::Read(CacheReading {
            volatile_write_cache: false
        })
    );
}

#[test]
fn identify_atomic_unit_accepts_s2_with_the_derived_unit_and_its_source() {
    assert_eq!(
        mechanism(DeviceKind::Ebs, Supply::Atomic),
        Some(Mechanism::IdentifyAtomicUnit)
    );
    let record = form(DeviceKind::Ebs, EBS);
    assert_eq!(
        record.atomic().verdict(),
        SupplyVerdict::Accepted(Mechanism::IdentifyAtomicUnit)
    );
    assert_eq!(
        *record.atomic().reading(),
        Observation::Read(AtomicReading {
            sector_size: 512,
            awupf: 0,
            nawupf: 31,
            namespace_atomics: true,
            unit: Some((32, UnitSource::Both)),
        })
    );
}

fn with_bits(fields: Fields, ctratt: u8, oncs: u16) -> AttachFacts {
    let mut facts = facts(fields);
    let raw = facts.identify.raw();
    let (mut controller, namespace) = (Box::new(*raw.controller()), Box::new(*raw.namespace()));
    controller[offset_of!(spdk_sys::spdk_nvme_ctrlr_data, ctratt)] |= ctratt;
    let at = offset_of!(spdk_sys::spdk_nvme_ctrlr_data, oncs);
    let [low, high] = oncs.to_le_bytes();
    controller[at] |= low;
    controller[at + 1] |= high;
    facts.identify = IdentifySnapshot::new(
        IdentifyRaw::from_parts(raw.record().nsid, controller, namespace),
        fields.limits,
    );
    facts
}

fn reserving(fields: Fields) -> AttachFacts {
    with_bits(fields, 1, 1 << 5)
}

#[test]
fn nvme_reservations_accepts_s3_of_ebs_alone_with_its_reading() {
    assert_eq!(
        KINDS.map(|kind| mechanism(kind, Supply::Ownership)),
        [Some(Mechanism::NvmeReservations), None, None]
    );
    let ownership = |facts: &AttachFacts| {
        let record = record(DeviceKind::Ebs, facts, true);
        (*record.ownership().reading(), record.ownership().verdict())
    };
    let reading = |extended_host_id, reservations| {
        Observation::Read(OwnershipReading {
            extended_host_id,
            reservations,
            share_fits: true,
        })
    };
    let accepted = SupplyVerdict::Accepted(Mechanism::NvmeReservations);
    assert_eq!(ownership(&reserving(EBS)), (reading(true, true), accepted));
    assert_eq!(
        ownership(&with_bits(EBS, 1, 0)),
        (reading(true, false), accepted),
        "ONCS bit 5 clear is a reading, and the verdict stands on the row"
    );
    let unrelated = (0b1111_1110, !(1 << 5));
    assert_eq!(
        ownership(&with_bits(EBS, unrelated.0, unrelated.1)),
        (reading(false, false), accepted),
        "every other CTRATT and ONCS bit set, bits 0 and 5 clear"
    );
    assert_eq!(
        ownership(&with_bits(EBS, 0xff, 0xffff)),
        (reading(true, true), accepted),
        "bits 0 and 5 set beside every other bit"
    );
}

#[test]
fn control_plane_listing_accepts_s4_of_ebs_alone_and_s4_reads_nothing_at_attach() {
    assert_eq!(
        KINDS.map(|kind| mechanism(kind, Supply::Loss)),
        [Some(Mechanism::ControlPlaneListing), None, None]
    );
    for kind in KINDS {
        let record = form(kind, EBS);
        assert_eq!(*record.loss().reading(), LossReading::NothingAtAttach);
        let expected = match kind {
            DeviceKind::Ebs => SupplyVerdict::Accepted(Mechanism::ControlPlaneListing),
            DeviceKind::Nvme | DeviceKind::Hdd => NO_MECHANISM,
        };
        assert_eq!(record.loss().verdict(), expected, "{kind}");
    }
}

#[test]
fn derive_refuses_s1_and_s2_on_an_ineligible_device_and_s2_alone_on_refused_atomics() {
    let cached = form(DeviceKind::Ebs, Fields { vwc: 1, ..EBS });
    let ineligible = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    assert_eq!(
        cached.verdicts(),
        [ineligible, ineligible, ACCEPTED[2], ACCEPTED[3]]
    );
    assert!(
        !cached.unsupplied(),
        "a derive refusal leaves the attach to the volume"
    );
    let disagreeing = form(DeviceKind::Ebs, Fields { nawupf: 15, ..EBS });
    assert_eq!(
        disagreeing.verdicts(),
        [
            ACCEPTED[0],
            SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Atomics(
                AtomicsRefusal::UnitsDisagree {
                    standard: 16,
                    vendor: 32,
                }
            ))),
            ACCEPTED[2],
            ACCEPTED[3],
        ]
    );
    assert_eq!(
        *disagreeing.atomic().reading(),
        Observation::Read(AtomicReading {
            sector_size: 512,
            awupf: 0,
            nawupf: 15,
            namespace_atomics: true,
            unit: None,
        }),
        "NAWUPF reads 15 beside NABSPF 31, and a refused derivation gives no unit"
    );
}

#[test]
fn every_kind_reads_s1_to_s3_from_the_pages_and_judges_each_supply_by_its_mechanism() {
    let ineligible = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    let cached = Fields {
        vwc: 1,
        awupf: 3,
        ..EBS
    };
    for kind in KINDS {
        for (fields, unit) in [(cached, None), (EBS, Some((32, UnitSource::Both)))] {
            for share_fits in [false, true] {
                let record = record(kind, &facts(fields), share_fits);
                assert_eq!(record.kind(), kind);
                assert_eq!(
                    *record.durable().reading(),
                    Observation::Read(CacheReading {
                        volatile_write_cache: fields.vwc == 1
                    }),
                    "{kind}"
                );
                assert_eq!(
                    *record.atomic().reading(),
                    Observation::Read(AtomicReading {
                        sector_size: 512,
                        awupf: fields.awupf,
                        nawupf: 31,
                        namespace_atomics: true,
                        unit,
                    }),
                    "{kind}: the unit is read on every kind"
                );
                assert_eq!(
                    *record.ownership().reading(),
                    Observation::Read(OwnershipReading {
                        extended_host_id: false,
                        reservations: false,
                        share_fits,
                    }),
                    "{kind}"
                );
                let expected = match (kind, unit) {
                    (DeviceKind::Ebs, None) => [ineligible, ineligible, ACCEPTED[2], ACCEPTED[3]],
                    (DeviceKind::Ebs, Some(_)) => ACCEPTED,
                    (DeviceKind::Nvme | DeviceKind::Hdd, _) => [NO_MECHANISM; 4],
                };
                assert_eq!(record.verdicts(), expected, "{kind}");
            }
        }
    }
}

#[test]
fn a_row_without_one_mechanism_refuses_that_supply_alone_and_is_unsupplied() {
    let facts = reserving(EBS);
    let full = under(FULL, &facts);
    assert_eq!(full.verdicts(), ACCEPTED);
    assert!(!full.unsupplied());
    for supply in SUPPLIES {
        let mut row = FULL;
        row[supply.index()] = None;
        let record = under(row, &facts);
        let mut expected = ACCEPTED;
        expected[supply.index()] = NO_MECHANISM;
        assert_eq!(record.verdicts(), expected, "{supply:?}");
        assert!(record.unsupplied(), "{supply:?}");
    }
    for (row, verdicts) in [
        (
            [FULL[0], None, None, None],
            [ACCEPTED[0], NO_MECHANISM, NO_MECHANISM, NO_MECHANISM],
        ),
        (
            [None, FULL[1], None, None],
            [NO_MECHANISM, ACCEPTED[1], NO_MECHANISM, NO_MECHANISM],
        ),
    ] {
        let record = under(row, &facts);
        let Observation::Read(atomic) = *record.atomic().reading() else {
            panic!("the pages decode");
        };
        assert_eq!(
            atomic.unit,
            Some((32, UnitSource::Both)),
            "one derivation serves a row with an S1 or an S2 mechanism alone"
        );
        assert_eq!(record.verdicts(), verdicts, "{row:?}");
        assert!(record.unsupplied(), "{row:?}");
    }
}

#[test]
fn the_s2_reading_holds_the_snapshot_s_block_size_and_the_identity_the_attached_one() {
    let mut facts = facts(EBS);
    facts.identity.sector_size = 4096;
    for kind in KINDS {
        let record = record(kind, &facts, true);
        assert_eq!(record.identity().sector_size, 4096, "{kind}");
        let Observation::Read(atomic) = *record.atomic().reading() else {
            panic!("{kind}: the pages decode");
        };
        assert_eq!(
            (atomic.sector_size, atomic.nawupf, atomic.namespace_atomics),
            (512, 31, true),
            "{kind}: the pages hold a 512-byte LBA format"
        );
        let Observation::Read(atomic) = *form(kind, Fields { lbads: 12, ..EBS }).atomic().reading()
        else {
            panic!("{kind}: the pages decode");
        };
        assert_eq!(atomic.sector_size, 4096, "{kind}");
    }
}

#[test]
fn the_s2_reading_holds_nawupf_as_the_page_reports_it_where_nsfeat_bit_1_is_clear() {
    let fields = Fields {
        nsfeat: 0x10,
        nawupf: 15,
        awupf: 3,
        ..EBS
    };
    for kind in KINDS {
        let Observation::Read(atomic) = *form(kind, fields).atomic().reading() else {
            panic!("{kind}: the pages decode");
        };
        assert_eq!(
            (atomic.awupf, atomic.nawupf, atomic.namespace_atomics),
            (3, 15, false),
            "{kind}"
        );
    }
}

#[test]
fn an_undecodable_snapshot_reads_undecodable_on_s1_to_s3_with_its_malformation() {
    for kind in KINDS {
        let record = form(kind, Fields { lbads: 8, ..EBS });
        let malformed = IdentifyMalformed::SectorSize(8);
        assert_eq!(
            *record.durable().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(
            *record.atomic().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(
            *record.ownership().reading(),
            Observation::Undecodable(malformed),
            "{kind}"
        );
        assert_eq!(*record.loss().reading(), LossReading::NothingAtAttach);
    }
    let ebs = form(DeviceKind::Ebs, Fields { lbads: 8, ..EBS });
    let malformed = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::Malformed(IdentifyMalformed::SectorSize(8)),
    )));
    assert_eq!(
        ebs.verdicts(),
        [malformed, malformed, ACCEPTED[2], ACCEPTED[3]]
    );
}

/// `patterns` treats the first top-level comma in `matches!(...)` and every subsequent token before the
/// closing `)` as pattern context, including any guard expression. In a match arm, pattern context runs from
/// the arm's start to its guard's `if`, or to its `=>` when it has no guard.
fn patterns(tokens: &[&str]) -> Vec<bool> {
    let mut marked = vec![false; tokens.len()];
    for open in (2..tokens.len()).filter(|&at| tokens[at - 2..=at] == ["matches", "!", "("]) {
        let (mut depth, mut pattern) = (1, false);
        for at in open + 1..tokens.len() {
            depth += i32::from(matches!(tokens[at], "(" | "[" | "{"));
            depth -= i32::from(matches!(tokens[at], ")" | "]" | "}"));
            if depth == 0 {
                break;
            }
            pattern |= depth == 1 && tokens[at] == ",";
            marked[at] |= pattern;
        }
    }
    for arrow in (1..tokens.len()).filter(|&at| tokens[at - 1..=at] == ["=", ">"]) {
        let arrow = arrow - 1;
        let (mut depth, mut start, mut end) = (0, arrow, arrow);
        while start > 0 {
            match tokens[start - 1] {
                ")" | "]" => depth += 1,
                "}" if depth > 0 || matches!(tokens[start], "=" | "if") => depth += 1,
                "(" | "[" | "{" if depth > 0 => depth -= 1,
                "(" | "[" | "{" | "}" | "," | ";" => break,
                "if" if depth == 0 => end = start - 1,
                _ => {}
            }
            start -= 1;
        }
        marked[start..end].fill(true);
    }
    marked
}

/// `constructions` names each `NoMechanism` token of `text` as `Type::function`, from the nearest `impl` and
/// `fn` above it. It skips pattern context and the variant's declaration at the head of `enum SupplyRefusal`.
fn constructions(text: &str) -> Vec<String> {
    let tokens = tokens(text);
    let pattern = patterns(&tokens);
    let (mut owner, mut function) = ("", "");
    let mut sites = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        match *token {
            "impl" => owner = tokens.get(at + 1).copied().unwrap_or_default(),
            "fn" => function = tokens.get(at + 1).copied().unwrap_or_default(),
            "NoMechanism"
                if !pattern[at] && !tokens[..at].ends_with(&["enum", "SupplyRefusal", "{"]) =>
            {
                sites.push(format!("{owner}::{function}"));
            }
            _ => {}
        }
    }
    sites
}

#[test]
fn the_reach_register_lists_judged_as_the_one_site_that_constructs_no_mechanism() {
    for (text, expected) in [
        (
            "impl A { fn b(&self) -> bool { self.v().contains(&R::NoMechanism) } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> bool { matches!(R::NoMechanism, R::Derive(_)) } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> bool { matches!(self.v(), V::Refused(R::NoMechanism)) } }",
            vec![],
        ),
        ("pub enum SupplyRefusal { NoMechanism, Derive(D) }", vec![]),
        ("pub enum Other { NoMechanism }", vec!["::"]),
        (
            "impl A { fn b(&self) -> u8 { match self.v() { V::Accepted(m) => m.code(), V::Refused(R::NoMechanism) => 1, V::Refused(R::Derive(r)) => { r.code() } } } }",
            vec![],
        ),
        (
            "impl A { fn b(&self) -> V { match self.k() { None => V::Refused(R::NoMechanism), Some(m) => m.judge() } } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> V { match self.k() { None => { V::Refused(R::NoMechanism) } Some(m) => m.judge() } } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> u8 { match self.r() { r if r == R::NoMechanism => 1, _ => 0 } } }",
            vec!["A::b"],
        ),
    ] {
        assert_eq!(constructions(text), expected, "{text}");
    }
    let sites: Vec<(&str, String)> = workspace()
        .iter()
        .filter(|(path, text)| !test_source(path) && text.contains("NoMechanism"))
        .flat_map(|(path, text)| {
            constructions(text)
                .into_iter()
                .map(move |site| (path.as_str(), site))
        })
        .collect();
    assert_eq!(
        sites,
        [(
            "crates/kestrike/src/storage/device/acceptance.rs",
            "DeviceAcceptance::judged".to_owned()
        )]
    );
    let register = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/reach/storage.json");
    let register = std::fs::read_to_string(register).unwrap();
    let rows: Vec<&str> = register
        .lines()
        .filter(|line| {
            line.starts_with(
                r#"{"enum":"storage::device::acceptance::SupplyRefusal","variant":"NoMechanism","#,
            )
        })
        .collect();
    let [row] = rows.as_slice() else {
        panic!("the register holds {} rows of NoMechanism", rows.len());
    };
    assert!(
        row.contains(
            r#""sites":[["storage/device/acceptance.rs","DeviceAcceptance::judged","path"]],"#
        ),
        "{row}"
    );
}
