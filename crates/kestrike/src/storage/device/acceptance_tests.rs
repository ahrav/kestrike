use super::acceptance::{
    AtomicReading, CacheReading, DeviceAcceptance, LossReading, LossState, Mechanism, Named,
    Observation, OpenReport, OwnershipReading, Provenance, Supply, SupplyRefusal, SupplyVerdict,
    Unreported, attaches_kind, attaches_row, hdd_on_ebs, mechanism,
};
use std::mem::offset_of;

use super::{IdentityPart, SpdkAttachError};

use super::identify::{
    AttachFacts, BlockWrite, IdentifyMalformed, IdentifyRaw, IdentifySnapshot, ReadShare,
};
use super::identify_fixture::{
    EBS, Fields, HDD_8061, HDD_CD02, MULTI_ATTACH_IO2, NVME_CD01, edited, facts, facts_sized,
    shared,
};
use super::identify_saved_pages_tests::{page as saved_page, sha256};
use super::profile::{AtomicsRefusal, DeriveRefusal, ProfileRefusal, UnitSource};
use crate::bind::{DeviceKind, NvmeBinding};
use crate::failover::admission::AdmissionError;
use crate::oracle::guard_tests::{test_source, tokens, workspace};

const KINDS: [DeviceKind; 3] = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];

const EBS_PCI: (u16, u16) = (0x1d0f, 0x8061);
const CD01: (u16, u16) = (0x1d0f, 0xcd01);
const CD02: (u16, u16) = (0x1d0f, 0xcd02);

type Key = (DeviceKind, (u16, u16));

fn identities() -> [Key; crate::bind::IDENTITIES.len()] {
    crate::bind::IDENTITIES.map(|row| (row.kind, row.identity.pci))
}

/// Sorting lets callers compare identity rows independently of table order.
fn by_key<T>(mut rows: Vec<T>, key: impl Fn(&T) -> Key) -> Vec<T> {
    rows.sort_by_key(|row| {
        let (kind, pci) = key(row);
        (kind.name(), pci)
    });
    rows
}

fn attached_sealed(facts: &AttachFacts, assumed: bool) -> Vec<(Key, DeviceAcceptance)> {
    let mut rows = Vec::new();
    for (kind, pci) in identities() {
        let _assumed = assumed.then(|| super::acceptance::assume_supplies(kind));
        let record = record_at(kind, pci, facts, true);
        let sealed = record.block_write() == BlockWrite::Sealed;
        if sealed && attaches_kind(kind, pci) && !record.unsupplied() {
            rows.push(((kind, pci), record));
        }
    }
    by_key(rows, |(key, _)| *key)
}

pub(super) fn fields_of(kind: DeviceKind, pci: (u16, u16)) -> Fields {
    match (kind, pci) {
        (DeviceKind::Ebs, EBS_PCI) => EBS,
        (DeviceKind::Nvme, CD01) => NVME_CD01,
        (DeviceKind::Hdd, EBS_PCI) => HDD_8061,
        (DeviceKind::Hdd, CD02) => HDD_CD02,
        row => panic!("the identity row {row:?} has no Identify fixture"),
    }
}

const fn pci(kind: DeviceKind) -> (u16, u16) {
    match kind {
        DeviceKind::Ebs => EBS_PCI,
        DeviceKind::Nvme => CD01,
        DeviceKind::Hdd => CD02,
    }
}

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
    record_at(kind, pci(kind), facts, share_fits)
}

fn record_at(
    kind: DeviceKind,
    pci: (u16, u16),
    facts: &AttachFacts,
    share_fits: bool,
) -> DeviceAcceptance {
    DeviceAcceptance::form(
        kind,
        "0000:00:1f.0".to_owned(),
        "Amazon Elastic Block Store".to_owned(),
        pci,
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
const ACCEPTED_S1: SupplyVerdict = ACCEPTED[0];
const ACCEPTED_S2: SupplyVerdict = ACCEPTED[1];
const SEALED: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::Sealed);

const SINGLE_REACH: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::SingleReach);
const LABEL_AT_OPEN: SupplyVerdict = SupplyVerdict::Accepted(Mechanism::LabelAtOpen);

const fn unselected_loss(kind: DeviceKind) -> SupplyVerdict {
    match kind {
        DeviceKind::Ebs => ACCEPTED[3],
        DeviceKind::Nvme => LABEL_AT_OPEN,
        DeviceKind::Hdd => NO_MECHANISM,
    }
}

const FACTS: &str = "attach_facts=identity,vfio-pci,device-lock,connect statement_facts=ready";

#[test]
fn the_record_writes_the_five_facts_on_an_accepted_single_reach_slot_alone() {
    let facts = facts(EBS);
    let s3 = |ownership: Option<Mechanism>| {
        let row = [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            ownership,
            Some(Mechanism::ControlPlaneListing),
        ];
        let record = under(row, &facts);
        let text = record.to_string();
        let line = text.lines().find(|line| line.starts_with("S3 ")).unwrap();
        (line.to_owned(), record.ownership().reading().to_string())
    };
    let (line, reading) = s3(Some(Mechanism::SingleReach));
    assert_eq!(line, format!("S3 Mechanism::SingleReach {reading} {FACTS}"));
    let (line, reading) = s3(None);
    assert_eq!(line, format!("S3 SupplyRefusal::NoMechanism {reading}"));
    let (line, reading) = s3(Some(Mechanism::NvmeReservations));
    assert_eq!(line, format!("S3 Mechanism::NvmeReservations {reading}"));
}

#[test]
fn the_report_writes_its_instance_and_boot_as_one_word_each() {
    let record = form(DeviceKind::Ebs, EBS);
    let first = |instance: &str, boot: &str| {
        let text = record.report(Provenance { instance, boot }).to_string();
        text.lines().next().unwrap().to_owned()
    };
    let line = first("i-01\r\u{1b}[2J\né", "6f2a\u{1b}]0;x\r\u{9b}");
    assert!(
        line.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
        "{line:?}"
    );
    assert!(
        line.starts_with(
            "instance=i-01\\u{d}\\u{1b}[2J\\u{a}\\u{e9} boot=6f2a\\u{1b}]0;x\\u{d}\\u{9b} address="
        ),
        "{line:?}"
    );
    let (instance, boot) = (
        "i-0123456789abcdef0",
        "6f2a9a1c-0000-4000-8000-000000000001",
    );
    assert!(
        first(instance, boot).starts_with(&format!("instance={instance} boot={boot} address=")),
        "{}",
        first(instance, boot)
    );
    let quoted = first(r#"i\0'1""#, r#"b\1'2"é"#);
    assert!(
        quoted.starts_with(r#"instance=i\u{5c}0'1" boot=b\u{5c}1'2"\u{e9} address="#),
        "{quoted}"
    );
    let forged = first("i-1 boot=x", "b verdict=accepted");
    assert!(
        forged.starts_with(
            r"instance=i-1\u{20}boot\u{3d}x boot=b\u{20}verdict\u{3d}accepted address="
        ),
        "{forged}"
    );
    assert_eq!(
        (
            forged.matches("instance=").count(),
            forged.matches("boot=").count(),
            forged.matches("verdict=").count(),
        ),
        (1, 1, 0),
        "a blank or `=` of an ID adds no field to the line: {forged}"
    );
    let serial = Fields {
        serial: "s nsid=9 kind=x",
        ..EBS
    };
    let record = form(DeviceKind::Ebs, serial).report(MAPPED).to_string();
    let line = record.lines().next().unwrap();
    assert!(
        line.ends_with(r" kind=ebs serial=s\u{20}nsid\u{3d}9\u{20}kind\u{3d}x nsid=1"),
        "a blank or `=` of the controller's serial adds no field to the line: {line}"
    );
}

#[test]
fn no_mechanism_is_s4_of_the_hdd_row_on_1d0f_cd02_outside_the_assumed_supplies() {
    let local = |loss| {
        [
            Some(Mechanism::CompletionWithoutVolatileCache),
            Some(Mechanism::IdentifyAtomicUnit),
            Some(Mechanism::SingleReach),
            loss,
        ]
    };
    for (kind, pci) in identities() {
        let at = format!("{kind} on {}", crate::bind::format_pci(pci));
        let hdd = (kind, pci) == (DeviceKind::Hdd, CD02);
        let built = match (kind, pci) {
            (DeviceKind::Ebs, _) => FULL,
            (DeviceKind::Hdd, CD02) => local(None),
            (DeviceKind::Nvme | DeviceKind::Hdd, _) => local(Some(Mechanism::LabelAtOpen)),
        };
        assert_eq!(
            SUPPLIES.map(|supply| mechanism(kind, pci, supply)),
            built,
            "{at}: the table outside the assumed supplies"
        );
        let record = record_at(kind, pci, &facts(EBS), true);
        assert_eq!(record.unsupplied(), hdd, "{at}");
        assert_eq!(record.loss().verdict() == NO_MECHANISM, hdd, "{at}");
        assert_eq!(attaches_kind(kind, pci), !hdd, "{at}");
        let others = [0, 1, 2].map(|slot| record.verdicts()[slot]);
        assert!(!others.contains(&NO_MECHANISM), "{at}: {others:?}");
        if hdd {
            assert_eq!(record.ownership().verdict(), SINGLE_REACH, "{at}");
            let _assumed = super::acceptance::assume_supplies(kind);
            assert_eq!(
                SUPPLIES.map(|supply| mechanism(kind, pci, supply)),
                local(Some(Mechanism::LabelAtOpen)),
                "{at}: the test build's assumed supplies"
            );
            let record = record_at(kind, pci, &facts(EBS), true);
            assert!(record.accepted() && !record.unsupplied(), "{at}: {record}");
            assert_eq!(record.loss().verdict(), LABEL_AT_OPEN, "{at}");
            assert!(attaches_kind(kind, pci), "{at}");
        }
    }
    let local_none = local(None).map(|m| m.filter(|m| m.supply() != Supply::Ownership));
    for (kind, pci) in [(DeviceKind::Nvme, EBS_PCI), (DeviceKind::Ebs, CD01)] {
        let row = SUPPLIES.map(|supply| mechanism(kind, pci, supply));
        let expected = match kind {
            DeviceKind::Ebs => FULL,
            DeviceKind::Nvme | DeviceKind::Hdd => local_none,
        };
        assert_eq!(
            row, expected,
            "{kind}: a pair outside the reach table holds no single-reach mechanism"
        );
    }
}

#[test]
fn the_table_accepts_the_nvme_row_with_no_selection_and_serves_kind_refuses_it_there() {
    use super::acceptance::{assume_label, assume_supplies, serves_kind};
    let (kind, pci) = (DeviceKind::Nvme, CD01);
    let labelled = [
        Some(Mechanism::CompletionWithoutVolatileCache),
        Some(Mechanism::IdentifyAtomicUnit),
        Some(Mechanism::SingleReach),
        Some(Mechanism::LabelAtOpen),
    ];
    let row = move || SUPPLIES.map(|supply| mechanism(kind, pci, supply));
    assert_eq!(
        row(),
        labelled,
        "a table that reads S4 of nvme from the thread's selection holds no mechanism here"
    );
    let apart = std::thread::spawn(row);
    assert_eq!(apart.join().unwrap(), labelled, "another thread");
    let record = record_at(kind, pci, &facts(NVME_CD01), true);
    assert_eq!(
        record.verdicts(),
        [ACCEPTED_S1, SEALED, SINGLE_REACH, LABEL_AT_OPEN],
        "{record}"
    );
    assert_eq!(
        *record.loss().reading(),
        LossReading::LabelAtOpen {
            state: LossState::Instance
        }
    );
    assert!(record.accepted() && !record.unsupplied(), "{record}");
    assert!(attaches_kind(kind, pci));
    assert!(
        !serves_kind(kind, pci),
        "a serving rule that follows the table admits an attach authority for nvme in every build"
    );
    assert!(
        !std::thread::spawn(move || serves_kind(kind, pci))
            .join()
            .unwrap()
    );
    {
        let _other = assume_supplies(DeviceKind::Hdd);
        assert!(!serves_kind(kind, pci), "the selection of another kind");
    }
    for select in [assume_supplies, assume_label] {
        let selected = select(kind);
        assert!(serves_kind(kind, pci));
        assert_eq!(row(), labelled);
        drop(selected);
        assert!(!serves_kind(kind, pci), "the guard's drop");
    }
    assert!(
        serves_kind(DeviceKind::Ebs, EBS_PCI),
        "control: the shared row is served with no selection"
    );
    for (kind, pci) in [(DeviceKind::Nvme, EBS_PCI), (DeviceKind::Ebs, CD01)] {
        assert!(!serves_kind(kind, pci), "{kind}: no identity row");
    }
    assert!(!serves_kind(DeviceKind::Hdd, CD02) && !attaches_kind(DeviceKind::Hdd, CD02));
    let _selected = assume_label(DeviceKind::Hdd);
    assert!(serves_kind(DeviceKind::Hdd, CD02) && attaches_kind(DeviceKind::Hdd, CD02));
}

#[test]
fn the_soak_s_rule_accepts_the_nvme_row_of_instance_reach_and_the_st1_row_of_attached_reach_alone_whatever_the_thread_selects()
 {
    use super::acceptance::{assume_label, assume_supplies, serves_kind, soaks_kind};
    let rows = [
        (DeviceKind::Ebs, EBS_PCI, false),
        (DeviceKind::Nvme, CD01, true),
        (DeviceKind::Hdd, EBS_PCI, true),
        (DeviceKind::Hdd, CD02, false),
        (DeviceKind::Nvme, EBS_PCI, false),
        (DeviceKind::Nvme, CD02, false),
        (DeviceKind::Ebs, CD01, false),
    ];
    let read = move || rows.map(|(kind, pci, _)| soaks_kind(kind, pci));
    let expected = rows.map(|(_, _, soaked)| soaked);
    assert_eq!(
        read(),
        expected,
        "a rule that reads the thread's selection, as `serves_kind` does, refuses nvme and the st1 row here"
    );
    assert_eq!(
        std::thread::spawn(read).join().unwrap(),
        expected,
        "another thread"
    );
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        for select in [assume_supplies, assume_label] {
            let _selected = select(kind);
            assert!(
                kind != DeviceKind::Hdd || attaches_kind(kind, CD02),
                "premise: under its selection the device table attaches hdd on the instance pair"
            );
            assert_eq!(
                read(),
                expected,
                "{kind} selected: a rule that follows the table and the reach takes hdd on the instance pair"
            );
        }
    }
    for (kind, pci) in [(DeviceKind::Nvme, CD01), (DeviceKind::Hdd, EBS_PCI)] {
        assert!(
            attaches_kind(kind, pci) && !serves_kind(kind, pci),
            "{kind}: the device table attaches the row the soak's rule accepts, and the serving rule refuses it"
        );
    }
}

#[test]
fn the_exclusion_selector_answers_each_recorded_identity_by_its_ownership_mechanism() {
    use super::acceptance::{Exclusion, exclusion};
    use crate::failover::records::Reach;
    let rows = [
        ("ebs", EBS_PCI, Some(Exclusion::Reservations)),
        ("nvme", CD01, Some(Exclusion::SingleReach(Reach::Instance))),
        ("hdd", CD02, Some(Exclusion::SingleReach(Reach::Instance))),
        (
            "hdd",
            EBS_PCI,
            Some(Exclusion::SingleReach(Reach::Attached)),
        ),
        ("nvme", EBS_PCI, None),
        ("floppy", CD01, None),
    ];
    for (kind, pci, expected) in rows {
        assert_eq!(exclusion(kind, pci), expected, "{kind} on {pci:04x?}");
    }
}

#[test]
fn a_kind_attaches_exactly_when_its_record_is_supplied() {
    let rows = identities();
    for (kind, pci) in rows {
        let record = record_at(kind, pci, &facts(EBS), true);
        assert_eq!(attaches_kind(kind, pci), !record.unsupplied(), "{kind}");
    }
    assert_eq!(
        rows.map(|(kind, pci)| ((kind, pci), attaches_kind(kind, pci))),
        rows.map(|(kind, pci)| ((kind, pci), (kind, pci) != (DeviceKind::Hdd, CD02))),
        "outside the assumed supplies every row attaches but hdd on 1d0f:cd02"
    );
    let single = |(kind, _): &&(DeviceKind, (u16, u16))| *kind != DeviceKind::Ebs;
    assert_eq!(rows.iter().filter(single).count(), 3);
    for (kind, pci) in rows.iter().filter(single) {
        let _assumed = super::acceptance::assume_supplies(*kind);
        let record = record_at(*kind, *pci, &facts(EBS), true);
        assert_eq!(attaches_kind(*kind, *pci), !record.unsupplied(), "{kind}");
        assert!(
            attaches_kind(*kind, *pci),
            "{kind}: under the assumed supplies"
        );
    }
    for (kind, pci) in [
        (DeviceKind::Ebs, CD01),
        (DeviceKind::Ebs, (0x144d, 0x8061)),
        (DeviceKind::Nvme, CD02),
        (DeviceKind::Hdd, CD01),
    ] {
        assert!(
            !attaches_kind(kind, pci),
            "{kind} on {pci:04x?} is no identity row"
        );
    }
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
    for (kind, pci) in identities() {
        for supply in SUPPLIES {
            assert!(
                mechanism(kind, pci, supply).is_none_or(|mechanism| mechanism.supply() == supply),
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
        mechanism(DeviceKind::Ebs, EBS_PCI, Supply::Durable),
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
        mechanism(DeviceKind::Ebs, EBS_PCI, Supply::Atomic),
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
        KINDS.map(|kind| mechanism(kind, pci(kind), Supply::Ownership)),
        [
            Some(Mechanism::NvmeReservations),
            Some(Mechanism::SingleReach),
            Some(Mechanism::SingleReach)
        ]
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
            shared_namespace: false,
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
fn s4_reads_the_label_at_open_with_the_instance_s_or_the_volume_s_state_on_single_reach() {
    let label = |state| LossReading::LabelAtOpen { state };
    let rows = [
        (
            DeviceKind::Ebs,
            EBS_PCI,
            Mechanism::ControlPlaneListing,
            LossReading::NothingAtAttach,
            "reading=nothing-at-attach",
        ),
        (
            DeviceKind::Nvme,
            CD01,
            Mechanism::LabelAtOpen,
            label(LossState::Instance),
            "reading=label-at-open state=instance",
        ),
        (
            DeviceKind::Hdd,
            CD02,
            Mechanism::LabelAtOpen,
            label(LossState::Instance),
            "reading=label-at-open state=instance",
        ),
        (
            DeviceKind::Hdd,
            EBS_PCI,
            Mechanism::LabelAtOpen,
            label(LossState::Volume),
            "reading=label-at-open state=volume",
        ),
    ];
    const LIMIT: &str =
        " limit=a-failure-under-a-running-instance-shows-as-io-errors-and-at-the-next-open";
    for (kind, pci, mechanism_of, reading, text) in rows {
        let _assumed = (kind != DeviceKind::Ebs).then(|| super::acceptance::assume_supplies(kind));
        assert_eq!(
            mechanism(kind, pci, Supply::Loss),
            Some(mechanism_of),
            "{kind}"
        );
        let record = record_at(kind, pci, &facts(EBS), true);
        assert_eq!(*record.loss().reading(), reading, "{kind}");
        assert_eq!(
            record.loss().verdict(),
            SupplyVerdict::Accepted(mechanism_of),
            "{kind}"
        );
        let printed = record.to_string();
        let line = printed
            .lines()
            .find(|line| line.starts_with("S4 "))
            .unwrap();
        let limit = if mechanism_of == Mechanism::LabelAtOpen {
            LIMIT
        } else {
            ""
        };
        assert_eq!(
            line,
            format!("S4 Mechanism::{mechanism_of:?} {text}{limit}"),
            "{kind}"
        );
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
    assert!(!disagreeing.accepted());
    let text = disagreeing.to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[2..],
        [
            "S1 Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false",
            "S2 AtomicsRefusal::UnitsDisagree standard=16 vendor=32 sector_size=512 awupf=0 nawupf=15 namespace_atomics=true unit=none",
            "S3 Mechanism::NvmeReservations extended_host_id=false reservations=false share_fits=true shared_namespace=false",
            "S4 Mechanism::ControlPlaneListing reading=nothing-at-attach",
            "verdict=refused",
        ]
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
                        shared_namespace: false,
                    }),
                    "{kind}"
                );
                let expected = match (kind, unit) {
                    (DeviceKind::Ebs, None) => [ineligible, ineligible, ACCEPTED[2], ACCEPTED[3]],
                    (DeviceKind::Ebs, Some(_)) => ACCEPTED,
                    (DeviceKind::Nvme | DeviceKind::Hdd, None) => {
                        [ineligible, ineligible, SINGLE_REACH, unselected_loss(kind)]
                    }
                    (DeviceKind::Nvme | DeviceKind::Hdd, Some(_)) => [
                        ACCEPTED_S1,
                        ACCEPTED_S2,
                        SINGLE_REACH,
                        unselected_loss(kind),
                    ],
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
        let loss = match kind {
            DeviceKind::Nvme => LossReading::LabelAtOpen {
                state: LossState::Instance,
            },
            DeviceKind::Ebs | DeviceKind::Hdd => LossReading::NothingAtAttach,
        };
        assert_eq!(
            *record.loss().reading(),
            loss,
            "{kind}: S4 reads no snapshot, and outside the assumed supplies nvme alone reads the label at open"
        );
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

fn local_under(
    kind: DeviceKind,
    row: [Option<Mechanism>; 4],
    facts: &AttachFacts,
) -> DeviceAcceptance {
    DeviceAcceptance::with_row(
        kind,
        row,
        "0000:00:1f.0".to_owned(),
        "Amazon EC2 NVMe Instance Storage".to_owned(),
        (0x1d0f, 0xcd01),
        facts,
        true,
    )
}

#[test]
fn the_sealed_rule_alone_changes_s2_of_a_full_local_row_below_4096_bytes() {
    let row = [
        Some(Mechanism::CompletionWithoutVolatileCache),
        Some(Mechanism::IdentifyAtomicUnit),
        Some(Mechanism::NvmeReservations),
        Some(Mechanism::ControlPlaneListing),
    ];
    let accepted = row.map(|mechanism| SupplyVerdict::Accepted(mechanism.unwrap()));
    let below = facts(NVME_CD01);
    let at_floor = facts(Fields {
        awun: 7,
        awupf: 7,
        ..NVME_CD01
    });
    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let record = local_under(kind, row, &below);
        let mut expected = accepted;
        expected[1] = SEALED;
        assert_eq!(record.verdicts(), expected, "{kind}");
        assert!(!record.unsupplied(), "{kind}");
        assert_eq!(record.block_write(), BlockWrite::Sealed, "{kind}");
        assert_eq!(
            Mechanism::Sealed.supply(),
            Supply::Atomic,
            "{kind}: the mechanism the sealed rule puts in the S2 slot names the supply S2"
        );
        let record = local_under(kind, row, &at_floor);
        assert_eq!(record.verdicts(), accepted, "{kind}");
        assert!(!record.unsupplied(), "{kind}");
        assert_eq!(record.block_write(), BlockWrite::Atomic, "{kind}");
    }
}

#[test]
fn the_verdict_table_judges_s1_and_s2_of_nvme_and_hdd_with_sealed_blocks_below_4096_bytes() {
    let derive = |refusal| SupplyVerdict::Refused(SupplyRefusal::Derive(refusal));
    let cached = derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    ));
    let mut mismatched = facts(NVME_CD01);
    mismatched.identity.serial = "AWS0000000000000000F".to_owned();
    let disagreeing = derive(DeriveRefusal::Atomics(AtomicsRefusal::UnitsDisagree {
        standard: 32,
        vendor: 16,
    }));
    let malformed = derive(DeriveRefusal::Ineligible(ProfileRefusal::Malformed(
        IdentifyMalformed::SectorSize(8),
    )));
    let cases = [
        (
            "hdd 8061: 16 KiB",
            facts(HDD_8061),
            Some((32, UnitSource::Both)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "eight blocks: 4 KiB",
            facts(Fields {
                awun: 7,
                awupf: 7,
                ..NVME_CD01
            }),
            Some((8, UnitSource::Standard)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "one 4096-byte block",
            facts(Fields {
                lbads: 12,
                ..NVME_CD01
            }),
            Some((1, UnitSource::OneBlock)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "nvme cd01: one 512-byte block",
            facts(NVME_CD01),
            Some((1, UnitSource::OneBlock)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "four blocks: 2 KiB",
            facts(Fields {
                awun: 3,
                awupf: 3,
                ..NVME_CD01
            }),
            Some((4, UnitSource::Standard)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "a normal unit of 8 blocks over a power-fail unit of 4: 2 KiB",
            facts(Fields {
                awun: 7,
                awupf: 3,
                ..NVME_CD01
            }),
            Some((4, UnitSource::Standard)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "a namespace normal unit of 8 blocks over a power-fail unit of 4: 2 KiB",
            facts(Fields {
                nsfeat: 2,
                nawun: 7,
                nawupf: 3,
                ..NVME_CD01
            }),
            Some((4, UnitSource::Standard)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "seven vendor blocks: 3,584 bytes",
            facts(Fields {
                nsfeat: 0x10,
                vendor: Some((6, 6, 0)),
                ..HDD_8061
            }),
            Some((7, UnitSource::Vendor)),
            [ACCEPTED_S1, SEALED],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "64 blocks: 32 KiB",
            facts(Fields {
                awun: 63,
                awupf: 63,
                ..NVME_CD01
            }),
            Some((64, UnitSource::Standard)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "32 vendor blocks: 16 KiB",
            facts(Fields {
                nsfeat: HDD_8061.nsfeat & !2,
                ..HDD_8061
            }),
            Some((32, UnitSource::Vendor)),
            [ACCEPTED_S1, ACCEPTED_S2],
            [ACCEPTED_S1, ACCEPTED_S2],
        ),
        (
            "hdd cd02: a write cache",
            facts(HDD_CD02),
            None,
            [cached, cached],
            [cached, cached],
        ),
        (
            "a write cache beside another vendor unit",
            facts(Fields {
                vwc: 1,
                vendor: Some((15, 7, 31)),
                ..HDD_8061
            }),
            None,
            [cached, cached],
            [cached, cached],
        ),
        (
            "mismatched serial",
            mismatched,
            None,
            [derive(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch)); 2],
            [derive(DeriveRefusal::Ineligible(ProfileRefusal::Mismatch)); 2],
        ),
        (
            "another vendor unit",
            facts(Fields {
                vendor: Some((15, 7, 31)),
                ..HDD_8061
            }),
            None,
            [ACCEPTED_S1, disagreeing],
            [ACCEPTED_S1, disagreeing],
        ),
    ];
    for (name, facts, unit, local, ebs) in cases {
        for kind in KINDS {
            let record = record(kind, &facts, true);
            let expected = match kind {
                DeviceKind::Ebs => [
                    ebs[0],
                    ebs[1],
                    SupplyVerdict::Accepted(Mechanism::NvmeReservations),
                    unselected_loss(kind),
                ],
                DeviceKind::Nvme | DeviceKind::Hdd => {
                    [local[0], local[1], SINGLE_REACH, unselected_loss(kind)]
                }
            };
            assert_eq!(record.verdicts(), expected, "{name} on {kind}");
            assert_eq!(
                record.block_write() == BlockWrite::Sealed,
                expected[1] == SEALED,
                "{name} on {kind}"
            );
            assert!(
                kind != DeviceKind::Ebs || record.block_write() == BlockWrite::Atomic,
                "{name}: ebs never reads Sealed"
            );
            assert_eq!(
                record.unsupplied(),
                kind == DeviceKind::Hdd,
                "{name} on {kind}: outside the assumed supplies S4 of an hdd row reads no mechanism"
            );
            let Observation::Read(atomic) = *record.atomic().reading() else {
                panic!("{name}: the pages decode");
            };
            assert_eq!(atomic.unit, unit, "{name} on {kind}");
        }
    }
    let undecodable = facts(Fields {
        lbads: 8,
        ..NVME_CD01
    });
    for kind in KINDS {
        let record = record(kind, &undecodable, true);
        assert_eq!(
            record.verdicts()[..2],
            [malformed, malformed],
            "malformed on {kind}"
        );
    }
}

fn unit_sources(lbads: u8, blocks: u16) -> [(&'static str, Fields); 2] {
    let standard = Fields {
        lbads,
        awun: blocks,
        awupf: blocks,
        ..NVME_CD01
    };
    let vendor = Fields {
        lbads,
        nsfeat: 0x10,
        vendor: Some((blocks, blocks, 0)),
        ..HDD_8061
    };
    [("standard", standard), ("vendor", vendor)]
}

/// Every case enters through the Identify pages: the decode, the profile's
/// derivation and the S2 verdict run as at attach. `lbads` 8 is a 256-byte
/// logical block, which the decode refuses; `lbads` 13 is an 8,192-byte block,
/// which the profile refuses because a sector size must divide 4,096.
#[test]
fn a_sealed_verdict_holds_a_derived_unit_of_whole_512_byte_sectors_below_4096_bytes() {
    let mut sealed_units = std::collections::BTreeSet::new();
    let mut atomic_at_boundary = false;
    for lbads in 8..=13u8 {
        for blocks in 0..=15u16 {
            for (source, fields) in unit_sources(lbads, blocks) {
                let facts = facts(fields);
                for kind in KINDS {
                    let record = record(kind, &facts, true);
                    let name = format!("lbads {lbads}, {source} {blocks} on {kind}");
                    let reading = *record.atomic().reading();
                    assert_eq!(
                        reading == Observation::Undecodable(IdentifyMalformed::SectorSize(8)),
                        lbads == 8,
                        "{name}: the decode refuses a 256-byte logical block and no other"
                    );
                    let unit_bytes = match reading {
                        Observation::Read(AtomicReading {
                            sector_size,
                            unit: Some((unit, _)),
                            ..
                        }) => Some(unit * u64::from(sector_size)),
                        Observation::Read(_) | Observation::Undecodable(_) => None,
                    };
                    if lbads == 13 {
                        assert_eq!(
                            unit_bytes, None,
                            "{name}: an 8,192-byte logical block derives no unit"
                        );
                    }
                    let sealed = record.block_write() == BlockWrite::Sealed;
                    assert_eq!(
                        sealed,
                        record.verdicts()[1] == SEALED,
                        "{name}: the block-write mode is Sealed exactly where S2 accepts the sealed mechanism"
                    );
                    let credited = unit_bytes
                        .is_some_and(|bytes| (512..4096).contains(&bytes) && bytes % 512 == 0);
                    assert_eq!(
                        sealed,
                        kind != DeviceKind::Ebs && credited,
                        "{name}: S2 is Sealed exactly for a unit of whole 512-byte sectors below 4,096 bytes on nvme and hdd"
                    );
                    if sealed {
                        sealed_units.insert(unit_bytes.unwrap());
                    }
                    if unit_bytes == Some(4096) && kind != DeviceKind::Ebs {
                        assert_eq!(
                            record.verdicts()[1],
                            ACCEPTED_S2,
                            "{name}: a unit of 4,096 bytes takes the atomic mechanism"
                        );
                        atomic_at_boundary = true;
                    }
                }
            }
        }
    }
    let whole_sectors: std::collections::BTreeSet<u64> = (1..8).map(|k| 512 * k).collect();
    assert_eq!(sealed_units, whole_sectors);
    assert!(
        atomic_at_boundary,
        "a derived unit of 4,096 bytes was judged"
    );

    let literal: [(u8, u16, u64, SupplyVerdict); 6] = [
        (10, 0, 1024, SEALED),
        (10, 1, 2048, SEALED),
        (10, 2, 3072, SEALED),
        (10, 3, 4096, ACCEPTED_S2),
        (11, 0, 2048, SEALED),
        (11, 1, 4096, ACCEPTED_S2),
    ];
    for (lbads, blocks, bytes, local) in literal {
        let sources = unit_sources(lbads, blocks);
        let three_blocks = blocks == 2;
        for (source, fields) in sources {
            if three_blocks && source == "standard" {
                continue;
            }
            let facts = facts(fields);
            for kind in KINDS {
                let record = record(kind, &facts, true);
                let name = format!("lbads {lbads}, {source} {blocks} on {kind}: {bytes} bytes");
                let Observation::Read(reading) = *record.atomic().reading() else {
                    panic!("{name}: the pages decode");
                };
                assert_eq!(reading.sector_size, 1 << lbads, "{name}");
                let unit = reading
                    .unit
                    .map(|(unit, _)| unit * u64::from(reading.sector_size));
                assert_eq!(unit, Some(bytes), "{name}");
                let expected = match kind {
                    DeviceKind::Ebs => ACCEPTED_S2,
                    DeviceKind::Nvme | DeviceKind::Hdd => local,
                };
                assert_eq!(record.verdicts()[1], expected, "{name}");
                assert_eq!(
                    record.block_write() == BlockWrite::Sealed,
                    expected == SEALED,
                    "{name}"
                );
            }
        }
    }
}

fn patterns(tokens: &[&str]) -> Vec<bool> {
    let mut marked = vec![false; tokens.len()];
    let opens = |at: &usize| tokens[at - 1] == "!" && matches!(tokens[*at], "(" | "[" | "{");
    for open in (2..tokens.len()).filter(opens) {
        let (mut depth, mut pattern) = match tokens[open - 2] {
            "matches" => (1, false),
            "coded" => (1, true),
            _ => continue,
        };
        let mut guard = false;
        for at in open + 1..tokens.len() {
            depth += i32::from(matches!(tokens[at], "(" | "[" | "{"));
            depth -= i32::from(matches!(tokens[at], ")" | "]" | "}"));
            if depth == 0 {
                break;
            }
            guard |= pattern && depth == 1 && tokens[at] == "if";
            pattern |= depth == 1 && tokens[at] == ",";
            marked[at] |= pattern && !guard;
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
                "," | ";" if depth > 0 => {}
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
fn a_refused_ebs_record_writes_each_derive_refusal_and_each_undecodable_reading() {
    let identity = "address=0000:00:1f.0 kind=ebs serial=vol0123456789abcdef0 nsid=1";
    let cached = form(DeviceKind::Ebs, Fields { vwc: 1, ..EBS });
    let expected = [
        identity,
        "model=\"Amazon Elastic Block Store\" pci=1d0f:8061 sector_size=512 capacity=68719476736",
        "S1 ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
        "S2 ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none",
        "S3 Mechanism::NvmeReservations extended_host_id=false reservations=false share_fits=true shared_namespace=false",
        "S4 Mechanism::ControlPlaneListing reading=nothing-at-attach",
        "verdict=refused",
    ];
    assert_eq!(cached.to_string(), expected.join("\n"));
    let malformed = form(DeviceKind::Ebs, Fields { lbads: 8, ..EBS });
    let refusal = "ProfileRefusal::Malformed malformed=SectorSize(8)";
    let slots = [
        format!("S1 {refusal} undecodable=sector-size exponent=8"),
        format!("S2 {refusal} undecodable=sector-size exponent=8"),
        "S3 Mechanism::NvmeReservations undecodable=sector-size exponent=8".to_owned(),
        "S4 Mechanism::ControlPlaneListing reading=nothing-at-attach".to_owned(),
        "verdict=refused".to_owned(),
    ];
    let text = malformed.to_string();
    assert_eq!(text.lines().skip(2).collect::<Vec<_>>(), slots, "{text}");
}

#[test]
fn every_derive_refusal_writes_the_code_of_its_inner_refusal_with_its_fields() {
    let cases = [
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Incomplete),
            "ProfileRefusal::Incomplete",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Malformed(IdentifyMalformed::Text)),
            "ProfileRefusal::Malformed malformed=Text",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Malformed(IdentifyMalformed::LbaFormat {
                index: 3,
                last: 1,
            })),
            "ProfileRefusal::Malformed malformed=LbaFormat { index: 3, last: 1 }",
        ),
        (
            DeriveRefusal::Ineligible(ProfileRefusal::Mismatch),
            "ProfileRefusal::Mismatch",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitsDisagree {
                standard: 8,
                vendor: 16,
            }),
            "AtomicsRefusal::UnitsDisagree standard=8 vendor=16",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::BoundaryOffset {
                offset: 16,
                period: 32,
            }),
            "AtomicsRefusal::BoundaryOffset offset=16 period=32",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::SectorSize { sector_size: 8192 }),
            "AtomicsRefusal::SectorSize sector_size=8192",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitExceedsCommand {
                unit_bytes: 1 << 20,
                command: 1 << 18,
            }),
            "AtomicsRefusal::UnitExceedsCommand unit_bytes=1048576 command=262144",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::UnitNotGranularityPower {
                unit: 24,
                granularity: 8,
            }),
            "AtomicsRefusal::UnitNotGranularityPower unit=24 granularity=8",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::StripeNotPowerOfTwo { stripe: 3 }),
            "AtomicsRefusal::StripeNotPowerOfTwo stripe=3",
        ),
        (
            DeriveRefusal::Atomics(AtomicsRefusal::NoQualifyingRange),
            "AtomicsRefusal::NoQualifyingRange",
        ),
    ];
    for (refusal, text) in cases {
        let verdict = SupplyVerdict::Refused(SupplyRefusal::Derive(refusal));
        assert_eq!(verdict.to_string(), text);
    }
}

#[test]
fn each_ownership_flag_writes_under_its_own_name() {
    let cases = [
        (
            (true, false, false),
            "extended_host_id=true reservations=false share_fits=false shared_namespace=false",
        ),
        (
            (false, true, false),
            "extended_host_id=false reservations=true share_fits=false shared_namespace=false",
        ),
        (
            (false, false, true),
            "extended_host_id=false reservations=false share_fits=true shared_namespace=false",
        ),
    ];
    for ((extended_host_id, reservations, share_fits), text) in cases {
        let reading = OwnershipReading {
            extended_host_id,
            reservations,
            share_fits,
            shared_namespace: false,
        };
        assert_eq!(reading.to_string(), text);
    }
}

#[test]
fn every_atomic_unit_source_writes_its_own_word() {
    let reading = |unit| AtomicReading {
        sector_size: 4096,
        awupf: 1,
        nawupf: 7,
        namespace_atomics: true,
        unit,
    };
    let fields = "sector_size=4096 awupf=1 nawupf=7 namespace_atomics=true";
    for (unit, text) in [
        (
            Some((1, UnitSource::OneBlock)),
            "unit=1 unit_source=one-block",
        ),
        (
            Some((8, UnitSource::Standard)),
            "unit=8 unit_source=standard",
        ),
        (Some((4, UnitSource::Vendor)), "unit=4 unit_source=vendor"),
        (Some((8, UnitSource::Both)), "unit=8 unit_source=both"),
        (None, "unit=none"),
    ] {
        assert_eq!(reading(unit).to_string(), format!("{fields} {text}"));
    }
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
        (
            "impl A { fn b(&self) -> bool { matches!(self.v(), V::Refused(r) if r == R::NoMechanism) } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> bool { matches!(self.v(), V::Refused(R::NoMechanism) if self.ok()) } }",
            vec![],
        ),
        (
            "fn b() { matches!(v, V::X if matches![w, V::Refused(R::NoMechanism)]) }",
            vec![],
        ),
        (
            "fn b() { matches! { v, V::Refused(r) if r == R::NoMechanism } }",
            vec!["::b"],
        ),
        (
            "fn b() { matches! { v, V::Refused(R::NoMechanism) } }",
            vec![],
        ),
        (
            "fn b() { matches!(if c { v } else { w }, V::Refused(R::NoMechanism)) }",
            vec![],
        ),
        (
            "fn b() { matches!(v, V::<{ if W { 1 } else { 2 } }>::Refused(R::NoMechanism)) }",
            vec![],
        ),
        (
            "fn b() { matches!(v, V::X if c) || matches!(w, V::Refused(R::NoMechanism)) }",
            vec![],
        ),
        (
            "impl A { fn b(&self) -> u8 { match self.v() { v if matches!(v, V::Refused(r) if r == R::NoMechanism) => 1, _ => 0 } } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> u8 { match self.v() { v if self.is(v, R::NoMechanism) => 1, _ => 0 } } }",
            vec!["A::b"],
        ),
        (
            "impl A { fn b(&self) -> u8 { match self.v() { V::Pair(R::NoMechanism, _) => 1, _ => 0 } } }",
            vec![],
        ),
        (
            "impl A { fn b(&self) -> u8 { match self.v() { v if { let w = v; w == R::NoMechanism } => 1, _ => 0 } } }",
            vec!["A::b"],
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
        ("coded!(SupplyRefusal: NoMechanism; wraps Derive);", vec![]),
        (
            "impl A { fn b(&self) -> V { refused!(R::NoMechanism) } }",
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

#[test]
fn form_over_writes_the_s2_verdict_into_the_facts_it_returns() {
    for (kind, fields, expected) in [
        (DeviceKind::Nvme, NVME_CD01, BlockWrite::Sealed),
        (DeviceKind::Hdd, NVME_CD01, BlockWrite::Sealed),
        (DeviceKind::Ebs, NVME_CD01, BlockWrite::Atomic),
        (DeviceKind::Hdd, HDD_8061, BlockWrite::Atomic),
        (DeviceKind::Hdd, HDD_CD02, BlockWrite::Atomic),
    ] {
        for held in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let mut given = facts(fields);
            given.block_write = held;
            let (returned, record) = DeviceAcceptance::form_over(
                kind,
                "0000:00:1f.0".to_owned(),
                "Amazon Elastic Block Store".to_owned(),
                (0x1d0f, 0x8061),
                given.clone(),
                true,
            );
            assert_eq!(returned.block_write, expected, "{kind}");
            assert_eq!(record.block_write(), expected, "{kind}");
            given.block_write = expected;
            given.read_share = record.read_share();
            given.kind = kind;
            assert_eq!(returned, given, "{kind}: every other fact stands");
        }
    }
}

/// `HDD_8061`, the `st1` row, carries the `EBS` row's Identify model and controller identity, and its `hdd` kind
/// alone keeps the read share.
#[test]
fn form_over_writes_the_kind_s_read_share_into_the_facts_it_returns() {
    for (kind, fields, pci, expected) in [
        (DeviceKind::Ebs, EBS, EBS_PCI, ReadShare::Lent),
        (
            DeviceKind::Nvme,
            NVME_CD01,
            (0x1d0f, 0xcd01),
            ReadShare::Kept,
        ),
        (DeviceKind::Hdd, HDD_CD02, (0x1d0f, 0xcd02), ReadShare::Kept),
        (DeviceKind::Hdd, HDD_8061, EBS_PCI, ReadShare::Kept),
    ] {
        for held in [ReadShare::Lent, ReadShare::Kept] {
            let mut given = facts(fields);
            given.read_share = held;
            let (returned, record) = DeviceAcceptance::form_over(
                kind,
                "0000:00:1f.0".to_owned(),
                fields.model.to_owned(),
                pci,
                given.clone(),
                true,
            );
            let row = format!("{kind} at {pci:04x?}");
            assert_eq!(returned.read_share, expected, "{row}");
            assert_eq!(record.read_share(), expected, "{row}");
            given.read_share = expected;
            given.block_write = record.block_write();
            assert_eq!(
                returned.kind, kind,
                "{row}: the facts name the record's kind"
            );
            given.kind = kind;
            assert_eq!(returned, given, "{row}: every other fact stands");
        }
    }
    assert_eq!(
        (HDD_8061.model, HDD_8061.vid),
        (EBS.model, EBS.vid),
        "the st1 row's Identify data name the EBS block store"
    );
}

#[test]
fn hdd_on_ebs_holds_for_the_hdd_row_of_the_ebs_controller_alone() {
    let rows = [
        (DeviceKind::Ebs, EBS, EBS_PCI, false),
        (DeviceKind::Nvme, NVME_CD01, CD01, false),
        (DeviceKind::Hdd, HDD_CD02, CD02, false),
        (DeviceKind::Hdd, HDD_8061, EBS_PCI, true),
    ];
    assert_eq!(
        by_key(rows.map(|row| (row.0, row.2)).to_vec(), |key| *key),
        by_key(identities().to_vec(), |key| *key),
        "premise: the rows are the identity table's"
    );
    for (kind, fields, pci, expected) in rows {
        let (returned, _) = DeviceAcceptance::form_over(
            kind,
            "0000:00:1f.0".to_owned(),
            fields.model.to_owned(),
            pci,
            facts(fields),
            true,
        );
        assert_eq!(hdd_on_ebs(&returned), expected, "{kind} at {pci:04x?}");
    }
}

/// Facts of `DeviceKind::Ebs` and of `DeviceKind::Hdd` can share `ReadShare::Kept` and the EBS model, so
/// `hdd_on_ebs` tells them apart by `kind`.
#[test]
fn hdd_on_ebs_reads_the_kind_beside_the_share_and_the_model() {
    let (mut stated, _) = DeviceAcceptance::form_over(
        DeviceKind::Ebs,
        "0000:00:1f.0".to_owned(),
        EBS.model.to_owned(),
        EBS_PCI,
        facts(EBS),
        true,
    );
    assert_eq!(
        (stated.kind, stated.read_share),
        (DeviceKind::Ebs, ReadShare::Lent),
        "premise: the ebs row forms facts of its kind under a lent share"
    );
    stated.read_share = ReadShare::Kept;
    assert!(
        !hdd_on_ebs(&stated),
        "ebs facts with a kept share under the EBS model"
    );
    stated.kind = DeviceKind::Hdd;
    assert!(
        hdd_on_ebs(&stated),
        "the same share and model under the kind hdd"
    );
    stated.read_share = ReadShare::Lent;
    assert!(
        !hdd_on_ebs(&stated),
        "the kind hdd and the EBS model under a lent share"
    );
}

#[test]
fn the_nvme_row_and_the_st1_row_attach_under_the_sealed_verdict_with_no_selection_so_every_build_declares_the_sealed_root_s_write()
 {
    use crate::failover::rollout::{Family, FormatSet};
    let below = facts(NVME_CD01);
    let sealed_rows = |assumed: bool| {
        let rows = attached_sealed(&below, assumed);
        rows.into_iter().map(|(key, _)| key).collect::<Vec<_>>()
    };
    assert_eq!(
        sealed_rows(false),
        [(DeviceKind::Hdd, EBS_PCI), (DeviceKind::Nvme, CD01)],
        "with no selection the nvme row and the st1 row attach under the sealed verdict, and hdd on 1d0f:cd02 does not"
    );
    for (kind, pci) in sealed_rows(false) {
        assert!(
            !super::acceptance::serves_kind(kind, pci),
            "{kind}: a row that attaches sealed is served only under a test's selection"
        );
    }
    let single_reach = vec![
        (DeviceKind::Nvme, CD01),
        (DeviceKind::Hdd, EBS_PCI),
        (DeviceKind::Hdd, CD02),
    ];
    assert_eq!(
        sealed_rows(true),
        by_key(single_reach, |key| *key),
        "premise: under the test build's assumed supplies each single-reach row attaches under the sealed verdict"
    );
    let versions = FormatSet::current().versions(Family::RecoveryBlock);
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    assert_eq!(versions.reads, (atomic, sealed));
    assert_eq!(
        versions.writes,
        (atomic, sealed),
        "a format row that declares the atomic root alone passes this build beside a build whose reads end at the atomic root"
    );
}

#[test]
fn no_sealed_verdict_row_of_shared_reach_attaches_under_the_assumed_supplies() {
    let mut attached = Vec::new();
    for shared in [false, true] {
        for (key, record) in attached_sealed(&sharing(NVME_CD01, shared), true) {
            assert_eq!(record.ownership().verdict(), SINGLE_REACH, "{record}");
            attached.push((key, shared));
        }
    }
    let clear = vec![
        ((DeviceKind::Nvme, CD01), false),
        ((DeviceKind::Hdd, EBS_PCI), false),
        ((DeviceKind::Hdd, CD02), false),
    ];
    assert_eq!(
        by_key(attached, |(key, _)| *key),
        by_key(clear, |(key, _)| *key),
        "the three single-reach rows with the sharing bit clear attach sealed, and no row with it set"
    );
}

/// `sharing` derives `AttachFacts` from `fields` with NMIC bit 0 of the Identify Namespace structure set to `shared`.
fn sharing(fields: Fields, shared: bool) -> AttachFacts {
    let at = offset_of!(spdk_sys::spdk_nvme_ns_data, nmic);
    edited(facts(fields), |_, namespace| {
        namespace[at] = (namespace[at] & !1) | u8::from(shared);
    })
}

#[test]
fn the_readings_of_a_multi_attach_volume_reserve_under_ebs_and_end_an_hdd_attach_unsupplied() {
    let read = shared(MULTI_ATTACH_IO2);
    let raw = read.identify.raw();
    let (controller, namespace) = (raw.controller(), raw.namespace());
    let ctratt = offset_of!(spdk_sys::spdk_nvme_ctrlr_data, ctratt);
    let oncs = offset_of!(spdk_sys::spdk_nvme_ctrlr_data, oncs);
    assert_eq!(
        (
            namespace[offset_of!(spdk_sys::spdk_nvme_ns_data, nmic)],
            namespace[offset_of!(spdk_sys::spdk_nvme_ns_data, nsrescap)],
            controller[offset_of!(spdk_sys::spdk_nvme_ctrlr_data, cmic)],
            u32::from_le_bytes(controller[ctratt..ctratt + 4].try_into().unwrap()),
            u16::from_le_bytes(controller[oncs..oncs + 2].try_into().unwrap()),
        ),
        (
            MULTI_ATTACH_IO2.nmic,
            MULTI_ATTACH_IO2.rescap,
            MULTI_ATTACH_IO2.cmic,
            MULTI_ATTACH_IO2.ctratt,
            MULTI_ATTACH_IO2.oncs,
        ),
        "the pages hold each value where the binding's structures place its field"
    );
    let capable = Observation::Read(OwnershipReading {
        extended_host_id: true,
        reservations: true,
        share_fits: true,
        shared_namespace: true,
    });
    let ebs = record_at(DeviceKind::Ebs, EBS_PCI, &read, true);
    assert_eq!(*ebs.ownership().reading(), capable, "{ebs}");
    assert_eq!(ebs.verdicts(), ACCEPTED, "{ebs}");
    assert!(ebs.accepted() && !ebs.unsupplied(), "{ebs}");
    let _label = super::acceptance::assume_label(DeviceKind::Hdd);
    let hdd = record_at(DeviceKind::Hdd, EBS_PCI, &read, true);
    assert_eq!(*hdd.ownership().reading(), capable, "{hdd}");
    assert_eq!(
        hdd.ownership().verdict(),
        SupplyVerdict::Refused(SupplyRefusal::SharedNamespace),
        "{hdd}"
    );
    assert!(hdd.unsupplied() && !hdd.accepted(), "{hdd}");
    assert_eq!(
        [0, 1, 3].map(|slot| hdd.verdicts()[slot]),
        [ACCEPTED_S1, ACCEPTED_S2, LABEL_AT_OPEN],
        "{hdd}: the sharing bit refuses S3 alone"
    );
}

/// `st1_namespace.hex` holds the Identify Namespace page of one `st1` volume of 4,194,304,000 blocks. The
/// case pairs the saved namespace page with the [`HDD_8061`] controller page. An `hdd` attach at the EBS
/// identity reads NMIC bit 0 clear and accepts S3 by single reach. The reading and verdict assertions
/// precede the byte and digest assertions, so a page with NMIC bit 0 set fails at the sharing reading.
#[test]
fn the_saved_page_of_an_st1_volume_reads_the_sharing_bit_clear_and_an_hdd_attach_accepts_single_reach()
 {
    let page = saved_page(include_str!(
        "identify_saved_pages_fixtures/st1_namespace.hex"
    ));
    assert_eq!(page.len(), 4096);
    let read = edited(facts_sized(HDD_8061, 4_194_304_000), |_, namespace| {
        namespace.copy_from_slice(&page);
    });
    let _label = super::acceptance::assume_label(DeviceKind::Hdd);
    let hdd = record_at(DeviceKind::Hdd, EBS_PCI, &read, true);
    let shared = match hdd.ownership().reading() {
        Observation::Read(reading) => Some(reading.shared_namespace),
        Observation::Undecodable(_) => None,
    };
    assert_eq!(shared, Some(false), "{hdd}");
    assert_eq!(
        hdd.verdicts(),
        [ACCEPTED_S1, ACCEPTED_S2, SINGLE_REACH, LABEL_AT_OPEN],
        "{hdd}"
    );
    assert!(hdd.accepted() && !hdd.unsupplied(), "{hdd}");
    let nmic = offset_of!(spdk_sys::spdk_nvme_ns_data, nmic);
    assert_eq!((nmic, page[nmic]), (30, 0), "NMIC");
    assert_eq!(
        sha256(&page),
        "d628ef25bb8c5c6137fabf6aec514dd995a060e77bd904def9a61030bc09f685"
    );
}

#[test]
fn a_set_sharing_bit_refuses_s3_of_every_single_reach_row_and_ends_the_attach_unsupplied() {
    let shared_namespace = SupplyVerdict::Refused(SupplyRefusal::SharedNamespace);
    for (kind, pci) in identities() {
        let fields = fields_of(kind, pci);
        let at = format!("{kind} on {}", crate::bind::format_pci(pci));
        let _assumed = (kind != DeviceKind::Ebs).then(|| super::acceptance::assume_supplies(kind));
        let clear = record_at(kind, pci, &sharing(fields, false), true);
        let set = record_at(kind, pci, &sharing(fields, true), true);
        let reading = |record: &DeviceAcceptance| match record.ownership().reading() {
            Observation::Read(reading) => Some(reading.shared_namespace),
            Observation::Undecodable(_) => None,
        };
        assert_eq!(
            (reading(&clear), reading(&set)),
            (Some(false), Some(true)),
            "{at}"
        );
        if kind == DeviceKind::Ebs {
            assert_eq!(
                set.verdicts(),
                clear.verdicts(),
                "{at}: control, the bit changes no verdict of a reserving row"
            );
            assert!(!set.unsupplied(), "{at}");
            continue;
        }
        assert_eq!(clear.ownership().verdict(), SINGLE_REACH, "{at}");
        assert!(clear.accepted() && !clear.unsupplied(), "{at}: {clear}");
        let verdict = set.ownership().verdict();
        assert_eq!(
            verdict, shared_namespace,
            "{at}: with the sharing bit set S3 reads {verdict:?}"
        );
        assert!(set.unsupplied(), "{at}: the attach ends unsupplied");
        assert_eq!(
            [0, 1, 3].map(|slot| set.verdicts()[slot]),
            [0, 1, 3].map(|slot| clear.verdicts()[slot]),
            "{at}: the bit refuses S3 alone"
        );
        let line = set.to_string();
        let s3 = line.lines().find(|line| line.starts_with("S3 ")).unwrap();
        assert!(
            s3.starts_with("S3 SupplyRefusal::SharedNamespace ")
                && s3.contains("shared_namespace=true"),
            "{at}: {s3}"
        );
    }
}

fn single_reach_rows() -> impl Iterator<Item = (DeviceKind, (u16, u16))> {
    (identities().into_iter()).filter(|(kind, _)| *kind != DeviceKind::Ebs)
}

/// A cold bootstrap reads slot B at the recorded unit offset after slot A verifies. With units up to 262,144
/// bytes, both slots end within 524,288 bytes.
#[test]
fn a_single_reach_disk_below_524288_bytes_refuses_s2_and_ends_the_attach_unsupplied() {
    for (kind, pci) in identities() {
        let at = format!("{kind} on {}", crate::bind::format_pci(pci));
        let quiet = Fields {
            vwc: 0,
            ..fields_of(kind, pci)
        };
        let [short, whole] =
            [1023, 1024].map(|sectors| record_at(kind, pci, &facts_sized(quiet, sectors), true));
        let sector = u64::from(whole.identity().sector_size);
        assert_eq!(
            (short.identity().capacity, whole.identity().capacity),
            (524_288 - sector, 524_288),
            "{at}: one sector below 524,288 bytes, and 524,288 bytes"
        );
        if kind == DeviceKind::Ebs {
            assert_eq!(
                short.verdicts(),
                whole.verdicts(),
                "{at}: control, the capacity changes no verdict of a reserving row"
            );
            assert!(!short.unsupplied(), "{at}");
            continue;
        }
        let below = SupplyRefusal::BelowRootSpan {
            capacity: 524_288 - sector,
            least: 524_288,
        };
        let verdict = short.atomic().verdict();
        assert_eq!(verdict, SupplyVerdict::Refused(below), "{at}");
        assert!(
            short.unsupplied() && !short.accepted(),
            "{at}: the attach ends unsupplied"
        );
        let atomic = whole.atomic().verdict();
        assert!(
            [ACCEPTED_S2, SEALED].contains(&atomic),
            "{at}: at 524,288 bytes S2 reads {atomic}"
        );
        assert_eq!(
            [0, 2, 3].map(|slot| short.verdicts()[slot]),
            [0, 2, 3].map(|slot| whole.verdicts()[slot]),
            "{at}: the capacity refuses S2 alone"
        );
        let line = short.to_string();
        let s2 = line.lines().find(|line| line.starts_with("S2 ")).unwrap();
        let stated = format!(
            "S2 SupplyRefusal::BelowRootSpan capacity={} least=524288 ",
            524_288 - sector
        );
        assert!(s2.starts_with(&stated), "{at}: {s2}");
    }
}

/// `assume_label` gives S4 of a single-reach row its label at open and leaves every other verdict to its mechanism. On a device without a volatile write cache S1 to S3 read the verdicts they read with no selection, the record is supplied and the kind attaches. The selection covers its own kind on its own thread until the guard drops, and `ebs` keeps its table under it.
#[test]
fn the_label_selection_accepts_s4_and_leaves_s1_and_s2_to_their_mechanisms() {
    for (kind, pci) in single_reach_rows() {
        let at = format!("{kind} on {}", crate::bind::format_pci(pci));
        let quiet = facts(Fields {
            vwc: 0,
            ..fields_of(kind, pci)
        });
        let unselected = record_at(kind, pci, &quiet, true);
        let hdd = (kind, pci) == (DeviceKind::Hdd, CD02);
        let loss = if hdd { NO_MECHANISM } else { LABEL_AT_OPEN };
        assert_eq!(unselected.loss().verdict(), loss, "{at}");
        assert_eq!(unselected.unsupplied(), hdd, "{at}");
        assert_eq!(attaches_kind(kind, pci), !hdd, "{at}");
        {
            let _label = super::acceptance::assume_label(kind);
            let loss = mechanism(kind, pci, Supply::Loss);
            assert_eq!(loss, Some(Mechanism::LabelAtOpen), "{at}");
            let labelled = record_at(kind, pci, &quiet, true);
            assert_eq!(labelled.loss().verdict(), LABEL_AT_OPEN, "{at}");
            let read = matches!(labelled.loss().reading(), LossReading::LabelAtOpen { .. });
            assert!(read, "{at}: {labelled}");
            assert_eq!(
                [0, 1, 2].map(|slot| labelled.verdicts()[slot]),
                [0, 1, 2].map(|slot| unselected.verdicts()[slot]),
                "{at}: S1 to S3 read the verdicts their mechanisms judge"
            );
            assert_eq!(labelled.durable().verdict(), ACCEPTED_S1, "{at}");
            let atomic = labelled.atomic().verdict();
            assert!([ACCEPTED_S2, SEALED].contains(&atomic), "{at}: {atomic}");
            assert_eq!(labelled.ownership().verdict(), SINGLE_REACH, "{at}");
            assert!(labelled.accepted() && !labelled.unsupplied(), "{at}");
            assert!(attaches_kind(kind, pci), "{at}");
            for (other, other_pci) in identities() {
                let labels = mechanism(other, other_pci, Supply::Loss);
                let own = other != DeviceKind::Ebs && (other == kind || other_pci != CD02);
                assert_eq!(labels == Some(Mechanism::LabelAtOpen), own, "{at}: {other}");
            }
            let apart = std::thread::spawn(move || mechanism(kind, pci, Supply::Loss));
            let elsewhere = (!hdd).then_some(Mechanism::LabelAtOpen);
            assert_eq!(apart.join().unwrap(), elsewhere, "{at}: another thread");
        }
        let dropped = (!hdd).then_some(Mechanism::LabelAtOpen);
        assert_eq!(
            mechanism(kind, pci, Supply::Loss),
            dropped,
            "{at}: the drop"
        );
        assert_eq!(attaches_kind(kind, pci), !hdd, "{at}: the drop");
    }
    let ebs = record(DeviceKind::Ebs, &facts(EBS), true);
    let _label = super::acceptance::assume_label(DeviceKind::Ebs);
    let row = SUPPLIES.map(|supply| mechanism(DeviceKind::Ebs, EBS_PCI, supply));
    assert_eq!(row, FULL);
    assert_eq!(record(DeviceKind::Ebs, &facts(EBS), true), ebs);
}

/// Under `assume_label` a device with a volatile write cache reads S1 and S2 refused by the persistence profile while S4 reads its label: the record is supplied and not accepted. `assume_supplies` accepts the same device unjudged, and the drop of its guard restores the label selection it replaced.
#[test]
fn a_volatile_write_cache_refuses_s1_under_the_label_selection() {
    let cached = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    for (kind, pci) in single_reach_rows() {
        let at = format!("{kind} on {}", crate::bind::format_pci(pci));
        let caching = facts(Fields {
            vwc: 1,
            ..fields_of(kind, pci)
        });
        let _label = super::acceptance::assume_label(kind);
        let judged = record_at(kind, pci, &caching, true);
        assert_eq!(
            judged.verdicts(),
            [cached, cached, SINGLE_REACH, LABEL_AT_OPEN],
            "{at}"
        );
        assert_eq!(
            *judged.durable().reading(),
            Observation::Read(CacheReading {
                volatile_write_cache: true
            }),
            "{at}"
        );
        assert!(!judged.accepted() && !judged.unsupplied(), "{at}");
        let text = judged.to_string();
        let s1 = text.lines().find(|line| line.starts_with("S1 ")).unwrap();
        assert_eq!(
            s1, "S1 ProfileRefusal::VolatileWriteCache volatile_write_cache=true",
            "{at}"
        );
        {
            let _assumed = super::acceptance::assume_supplies(kind);
            let unjudged = record_at(kind, pci, &caching, true);
            assert!(unjudged.accepted(), "{at}: {unjudged}");
        }
        let again = record_at(kind, pci, &caching, true);
        assert_eq!(again, judged, "{at}: the label selection stands again");
    }
}

const MAPPED: Provenance<'static> = Provenance {
    instance: "i-0123456789abcdef0",
    boot: "6f2a9a1c-0000-4000-8000-000000000001",
};

const VOLUME: &str = "vol-0123456789abcdef0";

fn attached(kind: DeviceKind, facts: &AttachFacts) -> DeviceAcceptance {
    let row = crate::bind::identity_row(kind, pci(kind)).unwrap();
    DeviceAcceptance::form(
        kind,
        "0000:00:1f.0".to_owned(),
        row.identity.model.to_owned(),
        pci(kind),
        facts,
        true,
    )
}

fn mapped(record: &DeviceAcceptance) -> NvmeBinding {
    let identity = record.identity();
    NvmeBinding {
        volume: VOLUME.to_owned(),
        bdf: identity.address.clone(),
        nsid: identity.nsid,
        sector_size: identity.sector_size,
        capacity: identity.capacity,
        original_driver: "nvme".to_owned(),
        original_override: None,
        kind: record.kind(),
        serial: identity.serial.clone(),
        pci: identity.pci,
    }
}

fn opened(
    device: &NvmeBinding,
    attached: Result<&DeviceAcceptance, &SpdkAttachError>,
) -> (String, String, bool) {
    let named = Named::of(device).unwrap_or_else(|field| panic!("{field:?}"));
    let report = OpenReport::of(named, MAPPED, attached)
        .unwrap_or_else(|unreported| panic!("{unreported:?}"));
    let text = report.to_string();
    let (head, line) = match text.rsplit_once('\n') {
        Some((head, line)) => (head.to_owned(), line.to_owned()),
        None => (String::new(), text),
    };
    (head, line, report.accepted())
}

const EBS_NAMED: &str = "device kind=ebs serial=vol0123456789abcdef0 volume=vol-0123456789abcdef0";
const NVME_NAMED: &str =
    "device kind=nvme serial=AWS1F2E3D4C5B6A79801 volume=vol-0123456789abcdef0";
const HDD_NAMED: &str = "device kind=hdd serial=AWS1F2E3D4C5B6A79801 volume=vol-0123456789abcdef0";

#[test]
fn an_attached_record_that_accepts_every_supply_reports_accepted_with_the_four_slots() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let (head, line, accepted) = opened(&mapped(&record), Ok(&record));
    assert!(accepted && record.accepted());
    assert_eq!(
        line,
        format!(
            "{EBS_NAMED} verdict=accepted \
             supply=S1 reason=Mechanism::CompletionWithoutVolatileCache volatile_write_cache=false \
             supply=S2 reason=Mechanism::IdentifyAtomicUnit sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=32 unit_source=both \
             supply=S3 reason=Mechanism::NvmeReservations extended_host_id=false reservations=false share_fits=true shared_namespace=false \
             supply=S4 reason=Mechanism::ControlPlaneListing reading=nothing-at-attach"
        )
    );
    assert_eq!(
        head,
        record.report(MAPPED).to_string(),
        "the record's report stands ahead of the device line"
    );
}

#[test]
fn a_refused_record_reports_each_class_of_supply_refusal_by_its_code_and_reading() {
    let no_mechanism = attached(DeviceKind::Hdd, &facts(NVME_CD01));
    let shared = {
        let _assumed = super::acceptance::assume_supplies(DeviceKind::Nvme);
        attached(DeviceKind::Nvme, &sharing(NVME_CD01, true))
    };
    let ineligible = attached(DeviceKind::Ebs, &facts(Fields { vwc: 1, ..EBS }));
    let atomics = attached(DeviceKind::Ebs, &facts(Fields { nawupf: 15, ..EBS }));
    let cases = [
        (
            "NoMechanism",
            &no_mechanism,
            true,
            format!(
                "{HDD_NAMED} verdict=refused supply=S4 reason=SupplyRefusal::NoMechanism reading=nothing-at-attach"
            ),
        ),
        (
            "SharedNamespace",
            &shared,
            true,
            format!(
                "{NVME_NAMED} verdict=refused supply=S3 reason=SupplyRefusal::SharedNamespace \
                 extended_host_id=false reservations=false share_fits=true shared_namespace=true"
            ),
        ),
        (
            "Derive(Ineligible)",
            &ineligible,
            false,
            format!(
                "{EBS_NAMED} verdict=refused \
                 supply=S1 reason=ProfileRefusal::VolatileWriteCache volatile_write_cache=true \
                 supply=S2 reason=ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none"
            ),
        ),
        (
            "Derive(Atomics)",
            &atomics,
            false,
            format!(
                "{EBS_NAMED} verdict=refused supply=S2 reason=AtomicsRefusal::UnitsDisagree standard=16 vendor=32 \
                 sector_size=512 awupf=0 nawupf=15 namespace_atomics=true unit=none"
            ),
        ),
    ];
    for (class, record, unsupplied, expected) in cases {
        assert_eq!(record.unsupplied(), unsupplied, "{class}: {record}");
        let refusal = SpdkAttachError::Unsupplied(Box::new(record.clone()));
        let attached = match unsupplied {
            true => Err(&refusal),
            false => Ok(record),
        };
        let (head, line, accepted) = opened(&mapped(record), attached);
        assert!(!accepted, "{class}");
        assert_eq!(line, expected, "{class}");
        assert_eq!(head, record.report(MAPPED).to_string(), "{class}");
    }
}

#[test]
fn an_attach_refused_ahead_of_the_record_reports_the_refusal_s_code_under_the_mapped_device() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    let cases = [
        (SpdkAttachError::Connect, "SpdkAttachError::Connect"),
        (
            SpdkAttachError::KernelBinding,
            "SpdkAttachError::KernelBinding",
        ),
        (
            SpdkAttachError::Identity(IdentityPart::Serial {
                read: Some("vol0fedcba9876543210".to_owned()),
            }),
            "SpdkAttachError::Identity part=serial read=\"vol0fedcba9876543210\"",
        ),
        (
            SpdkAttachError::DeviceLock(std::io::ErrorKind::WouldBlock),
            "SpdkAttachError::DeviceLock error=WouldBlock",
        ),
        (
            SpdkAttachError::Authority(AdmissionError::Instance),
            "SpdkAttachError::Authority error=Instance",
        ),
    ];
    for (refusal, code) in cases {
        let (head, line, accepted) = opened(&device, Err(&refusal));
        assert!(!accepted, "{code}");
        assert_eq!(
            head, "",
            "{code}: no record stands ahead of the device line"
        );
        assert_eq!(line, format!("{EBS_NAMED} verdict=refused reason={code}"));
    }
}

#[test]
fn an_unsupplied_refusal_reads_refused_whatever_its_record_holds() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    assert!(record.accepted());
    let refusal = SpdkAttachError::Unsupplied(Box::new(record.clone()));
    let (head, line, accepted) = opened(&mapped(&record), Err(&refusal));
    assert!(!accepted, "the attach returned no driver");
    assert_eq!(
        line,
        format!("{EBS_NAMED} verdict=refused reason=SpdkAttachError::Unsupplied"),
        "a record that refuses no slot leaves the refusal's code as the reason"
    );
    assert_eq!(head, record.report(MAPPED).to_string());
}

#[test]
fn a_qpair_refusal_stands_behind_the_record_the_attach_formed_ahead_of_it() {
    let accepting = attached(DeviceKind::Ebs, &facts(EBS));
    let refusing = attached(DeviceKind::Ebs, &facts(Fields { vwc: 1, ..EBS }));
    assert!(accepting.accepted() && !refusing.accepted() && !refusing.unsupplied());
    let cases = [
        (&accepting, String::new()),
        (
            &refusing,
            " supply=S1 reason=ProfileRefusal::VolatileWriteCache volatile_write_cache=true \
             supply=S2 reason=ProfileRefusal::VolatileWriteCache sector_size=512 awupf=0 nawupf=31 namespace_atomics=true unit=none"
                .to_owned(),
        ),
    ];
    for (record, slots) in cases {
        let refusal = SpdkAttachError::Qpair(Box::new(record.clone()));
        let (head, line, accepted) = opened(&mapped(record), Err(&refusal));
        assert!(!accepted, "the attach returned no driver");
        assert_eq!(
            head,
            record.report(MAPPED).to_string(),
            "the record stands above the device line"
        );
        assert_eq!(
            line,
            format!("{EBS_NAMED} verdict=refused{slots} reason=SpdkAttachError::Qpair"),
            "the refusal's code stands behind the record's refused slots"
        );
    }
}

#[test]
fn a_record_formed_for_another_device_than_the_mapped_one_gives_no_report() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    assert!(record.formed_for(&device));
    type Differ = fn(&mut NvmeBinding);
    let differing: [(&str, Differ); 9] = [
        ("address", |device| device.bdf = "0000:00:1f.1".to_owned()),
        ("kind", |device| device.kind = DeviceKind::Hdd),
        ("serial", |device| {
            device.serial.pop();
            device.serial.push('x');
        }),
        ("nsid", |device| device.nsid += 1),
        ("pci vendor", |device| device.pci.0 ^= 1),
        ("pci device", |device| device.pci.1 ^= 1),
        ("sector size", |device| device.sector_size *= 2),
        ("capacity", |device| device.capacity += 512),
        ("volume", |device| {
            device.volume = "vol-0fedcba9876543210".to_owned();
        }),
    ];
    let unsupplied = SpdkAttachError::Unsupplied(Box::new(record.clone()));
    let qpair = SpdkAttachError::Qpair(Box::new(record.clone()));
    for (field, differ) in differing {
        let mut other = device.clone();
        differ(&mut other);
        assert!(!record.formed_for(&other), "{field}");
        let named = Named::of(&other).unwrap();
        for attached in [Ok(&record), Err(&unsupplied), Err(&qpair)] {
            let refused = OpenReport::of(named, MAPPED, attached).map(|report| report.to_string());
            assert_eq!(refused, Err(Unreported::Moved(&record)), "{field}");
        }
        let unformed = OpenReport::of(named, MAPPED, Err(&SpdkAttachError::Connect));
        assert!(
            unformed.is_ok(),
            "{field}: a refusal that formed no record is reported under the mapped device"
        );
    }
    let mut unbound = device.clone();
    unbound.original_driver.push('x');
    unbound.original_override = Some("other".to_owned());
    assert!(
        record.formed_for(&unbound),
        "the record holds neither the driver nor the override the device left"
    );
}

#[test]
fn an_attach_that_read_another_mappings_record_than_the_entry_gives_no_report() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    let named = Named::of(&device).unwrap();
    let cases = [
        (SpdkAttachError::Mappings, Unreported::Unread),
        (
            SpdkAttachError::Authority(AdmissionError::Binding),
            Unreported::Changed,
        ),
    ];
    for (refusal, unreported) in cases {
        let report = OpenReport::of(named, MAPPED, Err(&refusal)).map(|report| report.to_string());
        assert_eq!(report, Err(unreported), "{refusal:?}");
    }
}

#[test]
fn the_device_line_writes_a_serial_as_one_word_without_an_equals_sign() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let line_of = |serial: &str| {
        let mut device = mapped(&record);
        device.serial = serial.to_owned();
        let (head, line, accepted) = opened(&device, Err(&SpdkAttachError::Connect));
        assert!(!accepted && head.is_empty(), "{serial:?}");
        line
    };
    let forged = line_of("v=1 verdict=accepted");
    assert_eq!(
        forged,
        "device kind=ebs serial=v\\u{3d}1\\u{20}verdict\\u{3d}accepted volume=vol-0123456789abcdef0 \
         verdict=refused reason=SpdkAttachError::Connect"
    );
    assert_eq!(
        forged.find("verdict="),
        forged.find("verdict=refused"),
        "the first `verdict=` of the line is the report's: {forged}"
    );
    assert_eq!(forged.matches("verdict=").count(), 1, "{forged}");
    assert_eq!(forged.split(' ').count(), 6, "{forged}");
    let escaped = line_of("a\\b\t\u{1b}[2J\u{e9}");
    assert_eq!(
        escaped,
        "device kind=ebs serial=a\\u{5c}b\\u{9}\\u{1b}[2J\\u{e9} volume=vol-0123456789abcdef0 \
         verdict=refused reason=SpdkAttachError::Connect",
        "a backslash reads `\\u{{5c}}`, as each character outside `!` to `~` reads its code"
    );
    assert!(
        escaped.bytes().all(|byte| (0x20..=0x7e).contains(&byte)),
        "{escaped:?}"
    );
    assert_ne!(
        line_of("a b"),
        line_of("a\\u{20}b"),
        "a serial that holds the text of an escape reads another word than the escaped serial"
    );
    let plain = line_of("AWS1F2E3D4C5B6A79801");
    assert!(
        plain.starts_with("device kind=ebs serial=AWS1F2E3D4C5B6A79801 volume="),
        "a serial of `!` to `~` without a backslash or `=` stands as recorded: {plain}"
    );
}

#[test]
fn a_device_line_names_only_a_volume_of_the_bind_s_form_and_a_serial_of_the_identify_field_s_width()
{
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    let named = |change: &dyn Fn(&mut NvmeBinding)| {
        let mut changed = device.clone();
        change(&mut changed);
        Named::of(&changed)
            .map(|_| ())
            .map_err(|error| format!("{error:?}"))
    };
    for volume in [
        "",
        "vol-",
        "vol-xyz",
        "VOL-0123",
        "vol0123456789abcdef0",
        "vol-1 verdict=accepted",
        "vol-1\nverdict=accepted",
        "vol-0123456789abcdef01",
    ] {
        assert_eq!(
            named(&|device| device.volume = volume.to_owned()),
            Err(r#"Format("nvme.volume")"#.to_owned()),
            "{volume:?}"
        );
    }
    for volume in ["vol-0", "vol-0123456789ABCDEF0", VOLUME] {
        assert_eq!(
            named(&|device| device.volume = volume.to_owned()),
            Ok(()),
            "{volume:?}"
        );
    }
    for serial in [String::new(), "s".repeat(21), "\u{e9}".repeat(11)] {
        assert_eq!(
            named(&|device| device.serial.clone_from(&serial)),
            Err(r#"Format("nvme.serial")"#.to_owned()),
            "{serial:?}"
        );
    }
    for serial in ["s".to_owned(), "s".repeat(20), "\u{e9}".repeat(10)] {
        assert_eq!(
            named(&|device| device.serial.clone_from(&serial)),
            Ok(()),
            "{serial:?}"
        );
    }
    let mut widest = device.clone();
    widest.serial = "\u{7f}".repeat(20);
    let (_, line, _) = opened(&widest, Err(&SpdkAttachError::Connect));
    let word = line.split(' ').nth(2).unwrap();
    assert_eq!(
        word.len(),
        "serial=".len() + 20 * "\\u{7f}".len(),
        "the widest serial word holds six characters for each byte: {line}"
    );
}

#[test]
fn a_volume_with_upper_case_digits_is_named_only_on_a_row_whose_serial_is_the_volume_id() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    for (kind, pci, upper_case) in [
        (DeviceKind::Ebs, EBS_PCI, Ok(())),
        (DeviceKind::Hdd, EBS_PCI, Ok(())),
        (DeviceKind::Nvme, CD01, Err(r#"Format("nvme.volume")"#)),
        (DeviceKind::Hdd, CD02, Err(r#"Format("nvme.volume")"#)),
        (DeviceKind::Nvme, EBS_PCI, Err(r#"Format("nvme.volume")"#)),
        (DeviceKind::Ebs, CD01, Err(r#"Format("nvme.volume")"#)),
    ] {
        let printed = |volume: &str| {
            let mut changed = device.clone();
            (changed.kind, changed.pci) = (kind, pci);
            volume.clone_into(&mut changed.volume);
            let named = Named::of(&changed).map_err(|error| format!("{error:?}"))?;
            let line = OpenReport::of(named, MAPPED, Err(&SpdkAttachError::Connect))
                .map_err(|unreported| format!("{unreported:?}"))?
                .to_string();
            let word = line
                .split(' ')
                .find_map(|word| word.strip_prefix("volume="));
            word.map(str::to_owned).ok_or(line)
        };
        for volume in ["vol-0123456789ABCDEF0", "vol-0123456789abcdeF0"] {
            assert_eq!(
                printed(volume),
                upper_case
                    .map(|()| volume.to_owned())
                    .map_err(str::to_owned),
                "{kind:?} {pci:x?} {volume}"
            );
        }
        for volume in ["vol-0", "vol-01234567", VOLUME] {
            assert_eq!(
                printed(volume),
                Ok(volume.to_owned()),
                "{kind:?} {pci:x?} {volume}"
            );
        }
        for volume in ["vol0123456789abcdef0", "vol-0123456789abcdef01", "vol-"] {
            assert_eq!(
                printed(volume),
                Err(r#"Format("nvme.volume")"#.to_owned()),
                "{kind:?} {pci:x?} {volume}"
            );
        }
    }
}

#[test]
fn a_text_the_attach_read_from_the_controller_stands_between_double_quotes_behind_the_verdict() {
    let record = attached(DeviceKind::Ebs, &facts(EBS));
    let device = mapped(&record);
    let read = "x\" supply=S1 reason=y verdict=accepted";
    let refusal = SpdkAttachError::Identity(IdentityPart::Model {
        read: Some(read.to_owned()),
    });
    let (head, line, accepted) = opened(&device, Err(&refusal));
    assert!(!accepted && head.is_empty());
    assert_eq!(
        line,
        format!(
            "{EBS_NAMED} verdict=refused reason=SpdkAttachError::Identity part=model \
             read=\"x\\\" supply=S1 reason=y verdict=accepted\""
        ),
        "the code writes the text between double quotes, its quote behind a backslash"
    );
    let (ahead, quoted) = line.split_once(" read=").unwrap();
    assert_eq!(quoted, format!("{read:?}"));
    assert!(
        !ahead.contains("supply=") && ahead.matches("verdict=").count() == 1,
        "every word the controller's text adds stands between the quotes: {line}"
    );
    assert_eq!(
        ahead.split(' ').nth(5),
        Some("reason=SpdkAttachError::Identity"),
        "the first word behind the verdict is the refusal's code: {line}"
    );
}

#[test]
fn only_the_acceptance_mode_s_inspection_forms_an_open_report() {
    let source = |path: &str| {
        let found = workspace().iter().find(|(file, _)| file == path);
        &found.unwrap_or_else(|| panic!("{path} is a source file")).1
    };
    let callers: Vec<&str> = workspace()
        .iter()
        .filter(|(path, text)| !test_source(path) && text.contains("OpenReport::of("))
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(callers, ["crates/kestrike/src/soak/acceptance.rs"]);
    let mode = tokens(source("crates/kestrike/src/soak/acceptance.rs"));
    let attaches: Vec<&str> = mode
        .windows(7)
        .filter(|window| window[..2] == ["SpdkDisk", "::"])
        .map(|window| window[6])
        .collect();
    assert_eq!(
        attaches,
        ["inspect_within"],
        "the mode's one attach is the inspection inside the attach phase's deadline, which connects with no host \
         identifier"
    );
    let report = tokens(source("crates/kestrike/src/storage/device/acceptance.rs"));
    let crate_only = |name: [&str; 2]| {
        let at = report.windows(2).position(|window| window == name);
        at.is_some_and(|at| at >= 4 && report[at - 4..at] == ["pub", "(", "crate", ")"])
    };
    assert!(crate_only(["struct", "OpenReport"]), "the report's type");
    let constructor = report
        .windows(4)
        .rposition(|window| window == ["fn", "of", "(", "device"])
        .expect("the report's constructor");
    assert_eq!(
        report[constructor - 4..constructor],
        ["pub", "(", "crate", ")"],
        "the report's constructor"
    );
    for module in [
        "crates/kestrike/src/storage/device/mod.rs",
        "crates/kestrike/src/storage/mod.rs",
    ] {
        let exports = tokens(source(module));
        let named = exports.iter().position(|token| *token == "OpenReport");
        let named = named.unwrap_or_else(|| panic!("{module} names the report"));
        let used = exports[..named].iter().rposition(|token| *token == "use");
        let used = used.unwrap_or_else(|| panic!("{module} names the report in a use"));
        assert_eq!(
            exports[used - 4..used],
            ["pub", "(", "crate", ")"],
            "{module} exports the report to the crate alone"
        );
    }
}

/// What a running driver holds of the two Identify structures its attach captured: each fact the attach decodes
/// and reads, NMIC bit 0, the torn-write fields and RESCAP, at the byte the NVMe specifications and the EBS
/// vendor data give each, and nothing else. Later bytes that differ in one such field do not hold; bytes that
/// differ in an allocation count or in a field no reading takes still hold, so a refresh of the namespace's
/// count of used blocks alone is no change of the device. A snapshot whose pages did not decode is held whole.
#[test]
fn the_running_compare_holds_each_accepted_fact_and_passes_the_allocation_counts() {
    use super::acceptance::facts_hold;
    let accepted = facts(EBS).identify;
    let raw = accepted.raw();
    let holds = |of_controller: bool, at: usize, bits: u8| {
        let (mut c, mut n) = (*raw.controller(), *raw.namespace());
        let page = if of_controller { &mut c } else { &mut n };
        page[at] ^= bits;
        facts_hold(&accepted, &c, &n)
    };
    assert!(
        facts_hold(&accepted, raw.controller(), raw.namespace()),
        "equal bytes"
    );
    let held = [
        ("the controller's vendor", true, 0, 1),
        ("the serial", true, 4, 1),
        ("the model", true, 24, 1),
        ("the firmware", true, 64, 1),
        ("MDTS", true, 77, 1),
        ("the version", true, 81, 1),
        ("CTRATT", true, 96, 1),
        ("ONCS", true, 520, 0x20),
        ("the volatile write cache", true, 525, 1),
        ("AWUN", true, 526, 1),
        ("AWUPF", true, 528, 1),
        ("ACWU", true, 532, 1),
        ("NSZE", false, 0, 1),
        ("NSFEAT bit 1", false, 24, 1 << 1),
        ("NSFEAT bit 6", false, 24, 1 << 6),
        ("the active format's index", false, 26, 1),
        ("NMIC bit 0", false, 30, 1),
        ("RESCAP", false, 31, 1),
        ("NAWUN", false, 34, 1),
        ("NAWUPF", false, 36, 1),
        ("NACWU", false, 38, 1),
        ("NABSN", false, 40, 1),
        ("NABO", false, 42, 1),
        ("NABSPF", false, 44, 1),
        ("NOIOB", false, 46, 1),
        ("the active format's metadata size", false, 128, 1),
        ("the active format's block size", false, 130, 1),
        ("NTWPU", false, 640, 1),
        ("NTWPG", false, 642, 1),
        ("NTWPB", false, 644, 1),
    ];
    for (name, of_controller, at, bits) in held {
        assert!(!holds(of_controller, at, bits), "{name} is held");
    }
    let passed = [
        ("NCAP", false, 8, 1),
        ("NUSE", false, 16, 1),
        ("NSFEAT bit 0", false, 24, 1),
        ("NMIC bit 1", false, 30, 1 << 1),
        ("FPI", false, 32, 1),
        ("NVMCAP", false, 48, 1),
        ("NGUID", false, 104, 1),
        ("an unselected format", false, 132, 1),
        ("a vendor byte beside the torn-write fields", false, 648, 1),
        ("the controller's OACS", true, 256, 1),
        ("the controller's last vendor byte", true, 4095, 1),
    ];
    for (name, of_controller, at, bits) in passed {
        assert!(
            holds(of_controller, at, bits),
            "{name} is no fact the attach takes"
        );
    }
    let mut undecodable = Box::new(*raw.namespace());
    undecodable[130] = 0;
    let parts = IdentifyRaw::from_parts(1, Box::new(*raw.controller()), undecodable);
    let whole = IdentifySnapshot::new(parts, accepted.transfer());
    assert!(whole.decoded().is_err(), "premise: the pages do not decode");
    let (c, mut n) = (*whole.raw().controller(), *whole.raw().namespace());
    assert!(facts_hold(&whole, &c, &n), "the same undecodable pages");
    n[16] ^= 1;
    assert!(
        !facts_hold(&whole, &c, &n),
        "pages that did not decode are held byte for byte"
    );
}

#[test]
fn the_table_accepts_the_st1_row_with_no_selection_and_serves_kind_refuses_it_there() {
    use super::acceptance::{assume_label, assume_supplies, serves_kind};
    let (kind, pci) = (DeviceKind::Hdd, EBS_PCI);
    let labelled = [
        Some(Mechanism::CompletionWithoutVolatileCache),
        Some(Mechanism::IdentifyAtomicUnit),
        Some(Mechanism::SingleReach),
        Some(Mechanism::LabelAtOpen),
    ];
    let row = move || SUPPLIES.map(|supply| mechanism(kind, pci, supply));
    assert_eq!(
        row(),
        labelled,
        "a table that reads S4 of hdd from the thread's selection on every pair holds no mechanism here"
    );
    let apart = std::thread::spawn(row);
    assert_eq!(apart.join().unwrap(), labelled, "another thread");
    let record = record_at(kind, pci, &facts(HDD_8061), true);
    assert_eq!(
        record.verdicts(),
        [ACCEPTED_S1, ACCEPTED_S2, SINGLE_REACH, LABEL_AT_OPEN],
        "{record}"
    );
    assert_eq!(
        *record.loss().reading(),
        LossReading::LabelAtOpen {
            state: LossState::Volume
        }
    );
    assert!(record.accepted() && !record.unsupplied(), "{record}");
    assert!(attaches_kind(kind, pci));
    assert!(
        !serves_kind(kind, pci),
        "a serving rule that follows the table admits an attach authority for an st1 volume in every build"
    );
    assert!(
        !std::thread::spawn(move || serves_kind(kind, pci))
            .join()
            .unwrap()
    );
    {
        let _other = assume_supplies(DeviceKind::Nvme);
        assert!(!serves_kind(kind, pci), "the selection of another kind");
    }
    for select in [assume_supplies, assume_label] {
        let selected = select(kind);
        assert!(serves_kind(kind, pci));
        assert_eq!(row(), labelled);
        drop(selected);
        assert!(!serves_kind(kind, pci), "the guard's drop");
    }
    assert_eq!(
        mechanism(DeviceKind::Hdd, CD02, Supply::Loss),
        None,
        "the direct disk's pair keeps its S4 behind the selection"
    );
}

#[test]
fn the_direct_seek_disk_on_1d0f_cd02_stays_refused_by_s1_with_and_without_the_label() {
    let cached = SupplyVerdict::Refused(SupplyRefusal::Derive(DeriveRefusal::Ineligible(
        ProfileRefusal::VolatileWriteCache,
    )));
    let captured = facts(HDD_CD02);
    let unselected = record_at(DeviceKind::Hdd, CD02, &captured, true);
    assert_eq!(
        unselected.verdicts(),
        [cached, cached, SINGLE_REACH, NO_MECHANISM],
        "{unselected}"
    );
    assert!(!unselected.accepted() && unselected.unsupplied());
    assert!(!attaches_kind(DeviceKind::Hdd, CD02));
    let _label = super::acceptance::assume_label(DeviceKind::Hdd);
    let labelled = record_at(DeviceKind::Hdd, CD02, &captured, true);
    assert_eq!(
        labelled.verdicts(),
        [cached, cached, SINGLE_REACH, LABEL_AT_OPEN],
        "{labelled}"
    );
    assert!(
        !labelled.accepted(),
        "a table that gives every hdd pair its label and reads acceptance from the supplied slots accepts a disk with a volatile write cache: {labelled}"
    );
    assert_eq!(
        *labelled.durable().reading(),
        Observation::Read(CacheReading {
            volatile_write_cache: true
        })
    );
    let text = labelled.to_string();
    let s1 = text.lines().find(|line| line.starts_with("S1 ")).unwrap();
    assert_eq!(
        s1,
        "S1 ProfileRefusal::VolatileWriteCache volatile_write_cache=true"
    );
    assert!(text.ends_with("verdict=refused"), "{text}");
}

#[test]
fn an_area_on_the_shared_reach_is_atomic_at_every_atomic_unit() {
    use crate::failover::records::Reach;
    let below = |fields: Fields| Fields {
        nsfeat: 0,
        awun: 0,
        awupf: 0,
        nawun: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: None,
        ..fields
    };
    let write = |key: Key, fields: Fields, assumed: bool| {
        let _assumed = assumed.then(|| super::acceptance::assume_supplies(key.0));
        record_at(key.0, key.1, &facts(fields), true).block_write()
    };
    let (mut shared, mut sealed) = (Vec::new(), Vec::new());
    for key in identities() {
        let fields = fields_of(key.0, key.1);
        let at_floor = Fields {
            awun: 7,
            awupf: 7,
            ..below(fields)
        };
        if crate::bind::identity_reach(key.0, key.1) != Reach::Shared {
            sealed.push(write(key, below(fields), true) == BlockWrite::Sealed);
            continue;
        }
        shared.push(key);
        for (name, fields) in [
            ("below", below(fields)),
            ("floor", at_floor),
            ("own", fields),
        ] {
            for assumed in [false, true] {
                let area = write(key, fields, assumed);
                assert_eq!(area, BlockWrite::Atomic, "{key:?} {name} {assumed}");
            }
        }
    }
    assert_eq!(
        shared,
        [(DeviceKind::Ebs, EBS_PCI)],
        "the rows of shared reach"
    );
    assert!(
        sealed.iter().any(|&sealed| sealed),
        "a row of single reach reads Sealed under the same facts below the unit: {sealed:?}"
    );
}
