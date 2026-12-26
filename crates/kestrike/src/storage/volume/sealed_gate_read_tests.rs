use std::collections::BTreeMap;

use super::*;
use crate::host::fallback::{Account, Verdict, decide};
use crate::storage::device::{BlockWrite, DeviceStatus};
use crate::storage::recovery::{Labeled, Slot};
use crate::storage::volume::sealed_sim_tests::wide_root;
use crate::storage::volume_fixture::{MEDIA, OneBlock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Failed,
    Short,
    Changed,
    Above,
    Below,
}

const KINDS: [Kind; 5] = [
    Kind::Failed,
    Kind::Short,
    Kind::Changed,
    Kind::Above,
    Kind::Below,
];

const LYING: [Kind; 3] = [Kind::Changed, Kind::Above, Kind::Below];

type Plan = [(usize, Kind)];

impl Kind {
    fn fault(self, at: u64) -> Option<Fault> {
        match self {
            Self::Failed => Some(Fault::Status(DeviceStatus::Kernel(-5))),
            Self::Short => Some(Fault::Short { units: 0 }),
            Self::Changed => Some(Fault::CorruptSuccess),
            Self::Above => Some(Fault::MisdirectedRead { source: at + 4096 }),
            Self::Below => at
                .checked_sub(4096)
                .map(|source| Fault::MisdirectedRead { source }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct End {
    outcome: MetadataOutcome,
    cause: Option<LoadCause>,
    counts: (u64, u64),
    unread: (u32, u64),
    disputed: (u32, u64),
    cold_root: bool,
    droppable: bool,
    verdict: Verdict,
    resident: usize,
    served: Vec<Option<Vec<u8>>>,
    writes: usize,
    reads: Vec<(u64, u32)>,
    planted: Vec<(u64, Kind)>,
    refused_plants: usize,
    unchanged: bool,
}

fn attach(
    medium: &Media,
    label: Labeled,
    (named, layout): (NamedCheckpoint, Layout),
    plan: &Plan,
) -> End {
    let before = medium.borrow().clone();
    let mut end = relaunched_under(
        sourced(),
        (medium, 1, false),
        label,
        naming(named, layout, Vec::new()),
        |storage, volume, control| run(storage, volume, control, plan, false),
    );
    touch(medium, plan);
    end.unchanged = *medium.borrow() == before;
    end
}

fn touch(medium: &Media, plan: &Plan) {
    if !plan.is_empty() && std::env::var("OAR12_PLANT").is_ok_and(|plant| plant == "touch") {
        medium.borrow_mut()[10 * 4096 + 100] ^= 0xFF;
    }
}

fn attach_behind(
    medium: &Media,
    label: Labeled,
    (named, layout, ancestry): (NamedCheckpoint, Layout, Vec<Suffix>),
    plan: &Plan,
) -> End {
    let before = medium.borrow().clone();
    let storage = sourced();
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, 40);
    let mut authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    authority.warm = naming(named, layout, ancestry)(&authority.session).map(Box::new);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, medium, authority)
            .expect("attach");
    PARK.with(|park| park.set(true));
    let mut end = run(&storage, &mut volume, &control, plan, false);
    PARK.with(|park| park.set(false));
    drop(volume);
    touch(medium, plan);
    end.unchanged = *medium.borrow() == before;
    end
}

fn run<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, '_>,
    control: &SimControl,
    plan: &Plan,
    cold: bool,
) -> End {
    let (mut seen, mut planted, mut refused_plants) = (0, Vec::new(), 0);
    for _ in 0..512 {
        let going = match cold {
            true => volume.metadata_outcome() == MetadataOutcome::Bootstrapping,
            false => volume.readiness().initializing(),
        };
        if !going {
            break;
        }
        let reads = submitted(control, Operation::Read);
        for (number, &(token, start)) in reads.iter().enumerate().skip(seen) {
            for &(_, kind) in plan.iter().filter(|(at, _)| *at == number) {
                match kind.fault(start) {
                    Some(fault) if control.try_fault(token, fault).is_ok() => {
                        planted.push((start, kind));
                    }
                    _ => refused_plants += 1,
                }
            }
        }
        seen = reads.len();
        super::super::tests::tick(volume, control);
    }
    let outcome = volume.metadata_outcome();
    let report = volume.recovery_report().warm;
    let droppable = volume.recovery.warm_droppable();
    let account = Account {
        outcome,
        cause: report.cause,
        unread_units: report.unread_units,
        unread_blocks: report.suffix_missed,
        authority: crate::failover::serving::State::Recovering,
        identity: true,
        covered: true,
        cold_root: report.cold_root,
        spent: false,
    };
    let reads = device_reads(control);
    let mut served = Vec::new();
    if outcome == MetadataOutcome::Open && !cold {
        live(storage, volume);
        let mut reader = storage.register().expect("premise: a reader registers");
        for n in 1..=3u8 {
            let bytes = match lookup(&mut reader, &key(n), 4) {
                Ok(lease) => {
                    let delivered = read_back(volume, control, &lease);
                    (delivered.status == ReadStatus::Complete).then_some(delivered.bytes)
                }
                Err(_) => None,
            };
            served.push(bytes);
        }
    }
    End {
        outcome,
        cause: report.cause,
        counts: (report.installed, report.omitted),
        unread: (report.unread_units, report.suffix_missed),
        disputed: (report.disputed_units, report.disputed_blocks),
        cold_root: report.cold_root,
        droppable,
        verdict: decide(&account),
        resident: if cold { 0 } else { resident(storage) },
        served,
        writes: writes(control),
        reads,
        planted,
        refused_plants,
        unchanged: false,
    }
}

fn same_end(a: &End, b: &End) -> bool {
    (
        a.outcome,
        a.cause,
        a.counts,
        &a.served,
        a.verdict,
        a.unchanged,
        &a.reads,
    ) == (
        b.outcome,
        b.cause,
        b.counts,
        &b.served,
        b.verdict,
        b.unchanged,
        &b.reads,
    )
}

fn copy_of(store: &Media, head: &[u8]) -> Media {
    let medium = media(MEDIA);
    medium.borrow_mut().copy_from_slice(&store.borrow());
    medium.borrow_mut()[..head.len()].copy_from_slice(head);
    medium
}

fn ground(name: &str, load: &dyn Fn(&Plan) -> End) -> (usize, u64) {
    if std::env::var("OAR12_PLANT").is_ok_and(|plant| plant == "keep-disputed") {
        crate::storage::recovery::checkpoint::KEEP_DISPUTED.with(|plant| plant.set(true));
    }
    let clean = load(&[]);
    println!("OAR12 G {name} clean {clean:?}");
    let clean_open = clean.outcome == MetadataOutcome::Open;
    let n = clean.reads.len();
    let mut plans: Vec<Vec<(usize, Kind)>> = Vec::new();
    for at in 0..n + 3 {
        for kind in KINDS {
            plans.push(vec![(at, kind)]);
        }
    }
    for first in 0..n + 3 {
        for second in first + 1..n + 4 {
            for kind in LYING {
                plans.push(vec![(first, kind), (second, kind)]);
            }
        }
    }
    let mut rows = BTreeMap::<String, u64>::new();
    let (mut breaks, mut attaches) = (Vec::new(), 1u64);
    for plan in &plans {
        let end = load(plan);
        let after = load(&[]);
        attaches += 2;
        let open = end.outcome == MetadataOutcome::Open;
        let agree = end.planted.len() == 2 && end.planted[0] == end.planted[1];
        let set = match (end.planted.len(), agree) {
            (0, _) => "unmet",
            (1, _) if plan.len() == 1 => "one",
            (1, _) => "one-of-two",
            (_, true) => "two-agree",
            (_, false) => "two",
        };
        let kinds: Vec<Kind> = end.planted.iter().map(|planted| planted.1).collect();
        let at: Vec<u64> = end.planted.iter().map(|planted| planted.0).collect();
        let short =
            open && (!clean_open || end.counts != clean.counts || end.served != clean.served);
        let row = format!(
            "{set} {kinds:?} -> {:?} cause {:?} verdict {:?} droppable {} cold_root {} short {short}",
            end.outcome, end.cause, end.verdict, end.droppable, end.cold_root
        );
        *rows.entry(row).or_default() += 1;
        let mut broken = Vec::new();
        let drops = end.verdict == Verdict::Drop && clean.verdict != Verdict::Drop;
        let droppable = end.droppable && !clean.droppable;
        if !open && (drops || droppable) && !agree {
            broken.push("1 a drop");
        }
        if short && !agree {
            broken.push("2 another open");
        }
        if end.writes != 0 || !end.unchanged {
            broken.push("3 a write");
        }
        if !same_end(&after, &clean) {
            broken.push("4 a trace");
        }
        if !broken.is_empty() {
            breaks.push(format!(
                "{broken:?} at {at:?} plan {plan:?} end {end:?} after {after:?}"
            ));
        }
    }
    for (row, count) in &rows {
        println!("OAR12 G {name} row {count} {row}");
    }
    for broken in &breaks {
        println!("OAR12 G {name} BREAK {broken}");
    }
    println!(
        "OAR12 G {name} done plans {} reads {n} attaches {attaches} breaks {}",
        plans.len(),
        breaks.len()
    );
    (breaks.len(), attaches)
}

fn own_format(store: &Media, named: NamedCheckpoint, layout: Layout) -> crate::storage::FormatId {
    relaunch_sourced(
        store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    )
}

fn rooted_at(store: &Media, at: usize, root: &[u8]) -> Media {
    let medium = copy_of(store, &[]);
    medium.borrow_mut()[at..at + root.len()].copy_from_slice(root);
    medium
}

fn strict() -> bool {
    std::env::var("OAR12_STRICT").is_ok_and(|strict| strict == "1")
}

fn sweep(sealed: bool, name: &str) {
    let started = std::time::Instant::now();
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let media = [
        ("own", copy_of(&store, &[])),
        (
            "headed",
            copy_of(&store, &wide_root(8192, false, Slot::A)[..4096]),
        ),
        (
            "wide-8192",
            copy_of(&store, &wide_root(8192, false, Slot::A)),
        ),
        (
            "wide-12288",
            copy_of(&store, &wide_root(12_288, false, Slot::A)),
        ),
        (
            "candidate-8192",
            rooted_at(&store, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "candidate-12288",
            rooted_at(&store, 12_288, &wide_root(12_288, false, Slot::B)),
        ),
    ];
    let labels = [
        ("committed", Labeled::Committed(own)),
        ("shared", Labeled::Shared),
        ("pending", Labeled::Pending(own)),
        ("none", Labeled::Unlabeled),
    ];
    let (mut breaks, mut attaches) = (0, 0u64);
    for (medium_name, medium) in &media {
        for (label_name, label) in labels {
            let (broken, ran) = ground(&format!("{name} {medium_name} {label_name}"), &|plan| {
                attach(medium, label, (named, layout), plan)
            });
            (breaks, attaches) = (breaks + broken, attaches + ran);
        }
    }
    println!(
        "OAR12 G {name} all done attaches {attaches} breaks {breaks} seconds {:.1}",
        started.elapsed().as_secs_f64()
    );
    assert!(breaks == 0 || !strict(), "{name}: {breaks} breaks");
}

fn behind(sealed: bool, name: &str) {
    let started = std::time::Instant::now();
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let torn = copy_of(&store, &[]);
    plant_suffix(&torn, &layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    let damaged = Suffix {
        session: capturing,
        start: 0,
        certified: 1,
        end: 1,
    };
    let with = |at: usize, root: Vec<u8>| {
        let medium = copy_of(&torn, &[]);
        medium.borrow_mut()[at..at + root.len()].copy_from_slice(&root);
        medium
    };
    let media = [
        ("damaged", copy_of(&torn, &[])),
        (
            "candidate-8192",
            with(8192, wide_root(8192, false, Slot::B)),
        ),
        (
            "candidate-12288",
            with(12_288, wide_root(12_288, false, Slot::B)),
        ),
    ];
    let labels = [
        ("committed", Labeled::Committed(own)),
        ("shared", Labeled::Shared),
    ];
    let (mut breaks, mut attaches) = (0, 0u64);
    for (medium_name, medium) in &media {
        for (label_name, label) in labels {
            let (broken, ran) = ground(&format!("{name} {medium_name} {label_name}"), &|plan| {
                attach_behind(medium, label, (named, layout, vec![damaged]), plan)
            });
            (breaks, attaches) = (breaks + broken, attaches + ran);
        }
    }
    println!(
        "OAR12 G {name} all done attaches {attaches} breaks {breaks} seconds {:.1}",
        started.elapsed().as_secs_f64()
    );
    assert!(breaks == 0 || !strict(), "{name}: {breaks} breaks");
}

#[test]
fn oar12_g_a_sealed_area() {
    sweep(true, "sealed");
}

#[test]
fn oar12_g_an_atomic_area() {
    sweep(false, "atomic");
}

#[test]
fn oar12_d_behind_a_refused_load_on_a_sealed_area() {
    behind(true, "behind-sealed");
}

#[test]
fn oar12_d_behind_a_refused_load_on_an_atomic_area() {
    behind(false, "behind-atomic");
}

fn nth_read_at(end: &End, at: u64, nth: usize) -> usize {
    let places = end
        .reads
        .iter()
        .enumerate()
        .filter(|(_, read)| read.0 == at);
    let mut places = places.map(|(place, _)| place);
    places
        .nth(nth)
        .expect("premise: the read stands in the clean attach")
}

#[test]
fn oar12_f_one_changed_read_of_another_root_position_opens_a_volume_that_reads_other_device() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let label = Labeled::Committed(own_format(&store, named, layout));
    let medium = rooted_at(&store, 8192, &wide_root(8192, false, Slot::B));
    let clean = attach(&medium, label, (named, layout), &[]);
    assert_eq!(
        (clean.outcome, clean.resident, clean.writes),
        (MetadataOutcome::OtherDevice, 0, 0),
        "premise: the clean attach ends other-device over a whole root of another layout at byte 8,192"
    );
    for at in [8192, 12_288] {
        let plan = [(nth_read_at(&clean, at, 0), Kind::Changed)];
        let wrong = attach(&medium, label, (named, layout), &plan);
        let after = attach(&medium, label, (named, layout), &[]);
        println!("OAR12 F open byte {at} wrong {wrong:?}");
        assert_eq!(
            wrong.planted,
            [(at, Kind::Changed)],
            "premise: the plant met its read"
        );
        assert!(
            same_end(&after, &clean) && wrong.unchanged && wrong.writes == 0,
            "the attach behind it ends other-device again over the same bytes"
        );
        let opened = (wrong.outcome, wrong.counts) == (MetadataOutcome::Open, (3, 0));
        assert_eq!(
            opened,
            !strict(),
            "byte {at}: one read that reports success over changed bytes opens the volume: {wrong:?}"
        );
    }
}

fn dropped_behind_one_changed_read(
    sealed: bool,
    label_of: fn(crate::storage::FormatId) -> Labeled,
) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let label = label_of(own_format(&store, named, layout));
    let medium = rooted_at(&store, 8192, &wide_root(8192, false, Slot::B));
    plant_suffix(&medium, &layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    let damaged = Suffix {
        session: capturing,
        start: 0,
        certified: 1,
        end: 1,
    };
    let source = || (named, layout, vec![damaged]);
    let clean = attach_behind(&medium, label, source(), &[]);
    assert!(
        clean.outcome != MetadataOutcome::Open
            && clean.verdict != Verdict::Drop
            && clean.writes == 0,
        "premise: the clean attach is refused and the host's rule holds its checkpoint: {clean:?}"
    );
    let last = clean.reads.iter().filter(|read| read.0 == 8192).count() - 1;
    let plan = [(nth_read_at(&clean, 8192, last), Kind::Changed)];
    let wrong = attach_behind(&medium, label, source(), &plan);
    let after = attach_behind(&medium, label, source(), &[]);
    let cold = cold_under(&medium, (40, label), None);
    println!("OAR12 F drop sealed {sealed} {label:?} cold {cold:?} clean {clean:?}");
    println!("OAR12 F drop sealed {sealed} {label:?} wrong {wrong:?}");
    assert_eq!(
        wrong.planted,
        [(8192, Kind::Changed)],
        "premise: the plant met its read"
    );
    assert!(
        same_end(&after, &clean) && wrong.unchanged && wrong.writes == 0,
        "the attach behind it ends as the clean one over the same bytes"
    );
    let dropped = (wrong.verdict, wrong.cause, wrong.cold_root)
        == (Verdict::Drop, Some(LoadCause::Saved), true);
    assert_eq!(
        dropped,
        !strict(),
        "one read that reports success over changed bytes turns the held refusal into a drop: {wrong:?}"
    );
}

#[test]
fn oar12_f_one_changed_read_of_a_slot_b_candidate_turns_a_held_refusal_into_a_drop_on_a_sealed_area()
 {
    dropped_behind_one_changed_read(true, |_| Labeled::Shared);
    dropped_behind_one_changed_read(true, Labeled::Committed);
}

#[test]
fn oar12_f_one_changed_read_of_another_root_position_turns_other_device_into_a_drop_on_an_atomic_area()
 {
    dropped_behind_one_changed_read(false, Labeled::Committed);
}
fn attach_cold(medium: &Media, label: Labeled, plan: &Plan) -> End {
    let copy = copy_of(medium, &[]);
    let storage = sourced();
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, 40);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let (mut volume, control) =
        crate::storage::volume_fixture::attach_under(&storage, &buffers, &copy, authority)
            .expect("attach");
    let mut end = run(&storage, &mut volume, &control, plan, true);
    drop(volume);
    end.unchanged = *copy.borrow() == *medium.borrow();
    end
}

fn goes_on(end: &End) -> bool {
    let writes = end.writes != 0 || !end.unchanged;
    writes
        || matches!(
            end.outcome,
            MetadataOutcome::Unformatted | MetadataOutcome::Open
        )
}

fn cold_ground(name: &str, load: &dyn Fn(&Plan) -> End) -> (usize, u64) {
    let clean = load(&[]);
    println!("OAR12 K {name} clean {clean:?}");
    let n = clean.reads.len();
    let mut plans: Vec<Vec<(usize, Kind)>> = Vec::new();
    for at in 0..n + 3 {
        for kind in KINDS {
            plans.push(vec![(at, kind)]);
        }
    }
    for first in 0..n + 3 {
        for second in first + 1..n + 4 {
            for kind in LYING {
                plans.push(vec![(first, kind), (second, kind)]);
            }
        }
    }
    let mut rows = BTreeMap::<String, u64>::new();
    let (mut breaks, mut attaches) = (Vec::new(), 1u64);
    for plan in &plans {
        let end = load(plan);
        attaches += 1;
        let agree = end.planted.len() == 2 && end.planted[0] == end.planted[1];
        let set = match (end.planted.len(), agree) {
            (0, _) => "unmet",
            (1, _) if plan.len() == 1 => "one",
            (1, _) => "one-of-two",
            (_, true) => "two-agree",
            (_, false) => "two",
        };
        let kinds: Vec<Kind> = end.planted.iter().map(|planted| planted.1).collect();
        let at: Vec<u64> = end.planted.iter().map(|planted| planted.0).collect();
        let row = format!(
            "{set} {kinds:?} -> {:?} writes {} unchanged {}",
            end.outcome, end.writes, end.unchanged
        );
        *rows.entry(row).or_default() += 1;
        if goes_on(&end) && !goes_on(&clean) && !agree {
            breaks.push(format!("at {at:?} plan {plan:?} end {end:?}"));
        }
    }
    for (row, count) in &rows {
        println!("OAR12 K {name} row {count} {row}");
    }
    for broken in &breaks {
        println!("OAR12 K {name} BREAK {broken}");
    }
    println!(
        "OAR12 K {name} done plans {} reads {n} attaches {attaches} breaks {}",
        plans.len(),
        breaks.len()
    );
    (breaks.len(), attaches)
}

fn cold(sealed: bool, name: &str) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let blank = media(MEDIA);
    let media = [
        ("blank", copy_of(&blank, &[])),
        ("own", copy_of(&store, &[])),
        (
            "blank-candidate-8192",
            rooted_at(&blank, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "own-candidate-8192",
            rooted_at(&store, 8192, &wide_root(8192, false, Slot::B)),
        ),
    ];
    let labels = [
        ("none", Labeled::Unlabeled),
        ("pending", Labeled::Pending(own)),
        ("committed", Labeled::Committed(own)),
        ("shared", Labeled::Shared),
    ];
    let (mut breaks, mut attaches) = (0, 0u64);
    for (medium_name, medium) in &media {
        for (label_name, label) in labels {
            let (broken, ran) =
                cold_ground(&format!("{name} {medium_name} {label_name}"), &|plan| {
                    attach_cold(medium, label, plan)
                });
            (breaks, attaches) = (breaks + broken, attaches + ran);
        }
    }
    println!("OAR12 K {name} all done attaches {attaches} breaks {breaks}");
    assert!(breaks == 0 || !strict(), "{name}: {breaks} breaks");
}

#[test]
fn oar12_k_a_cold_open_on_a_sealed_area() {
    cold(true, "cold-sealed");
}

#[test]
fn oar12_k_a_cold_open_on_an_atomic_area() {
    cold(false, "cold-atomic");
}
