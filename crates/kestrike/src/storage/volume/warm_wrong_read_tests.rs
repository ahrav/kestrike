use super::*;
use crate::host::fallback::{Account, Verdict, decide};
use crate::storage::device::{BlockWrite, DeviceStatus};
use crate::storage::recovery::{Labeled, Slot};
use crate::storage::volume::sealed_sim_tests::wide_root;
use crate::storage::volume_fixture::{MEDIA, OneBlock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    cold_root: bool,
    droppable: bool,
    verdict: Verdict,
    resident: usize,
    served: Vec<Option<Vec<u8>>>,
    writes: usize,
    reads: Vec<(u64, u32)>,
    planted: Vec<(u64, Kind)>,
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
    end.unchanged = *medium.borrow() == before;
    end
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
    end.unchanged = *medium.borrow() == before;
    end
}

fn attach_cold(medium: &Media, label: Labeled, plan: &Plan) -> End {
    let copy = copy_of(medium);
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

/// What happens beside an attach once it submitted more reads than the number says.
type Beside = (usize, Box<dyn FnOnce()>);

thread_local! {
    static BESIDE: std::cell::RefCell<Option<Beside>> = const { std::cell::RefCell::new(None) };
}

fn run<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, '_>,
    control: &SimControl,
    plan: &Plan,
    cold: bool,
) -> End {
    let (mut seen, mut planted) = (0, Vec::new());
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
                if let Some(fault) = kind.fault(start)
                    && control.try_fault(token, fault).is_ok()
                {
                    planted.push((start, kind));
                }
            }
        }
        seen = reads.len();
        let due = BESIDE.with_borrow_mut(|beside| beside.take_if(|(behind, _)| seen > *behind));
        if let Some((_, happens)) = due {
            happens();
        }
        super::super::tests::tick(volume, control);
    }
    let outcome = volume.metadata_outcome();
    let report = volume.recovery_report().warm;
    let droppable = volume.recovery.warm_droppable();
    let account = Account {
        outcome,
        cause: report.cause,
        unread_units: report.unread_units,
        failed_read: report.failed_reads.any,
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
        cold_root: report.cold_root,
        droppable,
        verdict: decide(&account),
        resident: if cold { 0 } else { resident(storage) },
        served,
        writes: writes(control),
        reads,
        planted,
        unchanged: false,
    }
}

fn same_end(a: &End, b: &End) -> bool {
    let shown = |end: &End| {
        (
            end.outcome,
            end.cause,
            end.counts,
            end.served.clone(),
            end.verdict,
            end.unchanged,
            end.reads.clone(),
        )
    };
    shown(a) == shown(b)
}

fn copy_of(store: &Media) -> Media {
    let medium = media(MEDIA);
    medium.borrow_mut().copy_from_slice(&store.borrow());
    medium
}

fn rooted_at(store: &Media, at: usize, root: &[u8]) -> Media {
    let medium = copy_of(store);
    medium.borrow_mut()[at..at + root.len()].copy_from_slice(root);
    medium
}

/// Slot A holds a valid root whose format ID differs from slot B's and whose generation is one above slot B's, or one below it when `lower` is set.
fn another_id_in_slot_a(store: &Media, layout: &Layout, sealed: bool, lower: bool) -> Media {
    use crate::storage::recovery::{FormatId, Root};
    use crate::storage::volume_fixture::decoded_roots;
    let slots = crate::storage::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: layout.units,
    };
    let [_, Some((own, in_b))] = decoded_roots(store, slots) else {
        panic!("premise: the store's slot B root")
    };
    let other = FormatId([!own.0[0]; 16]);
    let generation = match lower {
        true => in_b.generation - 1,
        false => in_b.generation + 1,
    };
    let root = Root::reset(
        generation,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let medium = copy_of(store);
    if sealed {
        crate::storage::volume::sealed_sim_tests::place_sectored_over(
            &medium,
            layout.units,
            other,
            &root,
            Slot::A,
        );
    } else {
        let mut bytes = medium.borrow_mut();
        let block = &mut bytes[..IO_UNIT];
        crate::storage::recovery::encode(Crc32c::detect(), slots, other, &root, Slot::A, block);
    }
    medium
}

/// Slot B holds the store's root resealed after the version change.
fn another_version_in_slot_b(store: &Media) -> Media {
    let medium = copy_of(store);
    {
        let mut bytes = medium.borrow_mut();
        let block = &mut bytes[IO_UNIT..2 * IO_UNIT];
        crate::storage::volume::sealed_sim_tests::another_version(block);
        crate::storage::recovery::sealed_tests::reseal(block);
    }
    medium
}

fn lost_slot_b(store: &Media) -> Media {
    let medium = copy_of(store);
    medium.borrow_mut()[IO_UNIT..2 * IO_UNIT].fill(0);
    medium
}

fn names_a_device(label: Labeled, clean: &End, end: &End) -> bool {
    let named = matches!(
        end.outcome,
        MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice
    );
    let committed = matches!(label, Labeled::Committed(_));
    committed && named && end.outcome != clean.outcome && !alike(end)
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

fn plans(reads: usize, beyond: usize) -> Vec<Vec<(usize, Kind)>> {
    let mut plans: Vec<Vec<(usize, Kind)>> = Vec::new();
    for at in 0..reads + beyond {
        for kind in KINDS {
            plans.push(vec![(at, kind)]);
        }
    }
    for first in 0..reads + beyond {
        for second in first + 1..reads + beyond + 1 {
            for kind in LYING {
                plans.push(vec![(first, kind), (second, kind)]);
            }
        }
    }
    plans
}

fn alike(end: &End) -> bool {
    end.planted.len() == 2 && end.planted[0] == end.planted[1]
}

struct Swept {
    breaks: Vec<String>,
    met: usize,
    unreadable: usize,
}

impl Swept {
    fn new() -> Self {
        Self {
            breaks: Vec::new(),
            met: 0,
            unreadable: 0,
        }
    }

    fn count(&mut self, plan: &Plan, end: &End) {
        let lie = plan.len() == 1 && LYING.contains(&plan[0].1) && end.planted.len() == 1;
        self.met += usize::from(lie);
        let unreadable = matches!(end.outcome, MetadataOutcome::SlotUnreadable { .. });
        self.unreadable += usize::from(lie && unreadable);
    }

    fn judge(self, name: &str, unreadable: Option<bool>) {
        assert!(
            self.breaks.is_empty(),
            "{name}: {} plans end against the rule, the first: {}",
            self.breaks.len(),
            self.breaks[0]
        );
        assert!(
            self.met > 0 && unreadable.is_none_or(|some| (self.unreadable > 0) == some),
            "{name}: premise: {} single reads answered with other bytes met a read, and {} of them ended slot-unreadable",
            self.met,
            self.unreadable
        );
    }
}

fn unread_nominal(end: &End) -> bool {
    let failed = |(at, kind): &(u64, Kind)| {
        *at < 2 * IO_UNIT as u64 && matches!(kind, Kind::Failed | Kind::Short)
    };
    end.planted.iter().any(failed)
}

fn warm_ground(
    (name, label): (&str, Labeled),
    load: &dyn Fn(&Plan) -> End,
    swept: &mut Swept,
    passes_unread: bool,
) {
    let clean = load(&[]);
    let clean_open = clean.outcome == MetadataOutcome::Open;
    for plan in plans(clean.reads.len(), 3) {
        let end = load(&plan);
        let after = load(&[]);
        swept.count(&plan, &end);
        let open = end.outcome == MetadataOutcome::Open;
        let short =
            open && (!clean_open || end.counts != clean.counts || end.served != clean.served);
        let drops = end.verdict == Verdict::Drop && clean.verdict != Verdict::Drop;
        let droppable = end.droppable && !clean.droppable;
        let mut broken = Vec::new();
        if !open && (drops || droppable) && !alike(&end) {
            broken.push("a drop");
        }
        if short && !alike(&end) && !(passes_unread && unread_nominal(&end)) {
            broken.push("another open");
        }
        if end.writes != 0 || !end.unchanged {
            broken.push("a write");
        }
        if !same_end(&after, &clean) {
            broken.push("a trace in the next attach");
        }
        if names_a_device(label, &clean, &end) {
            broken.push("another device named");
        }
        if !broken.is_empty() {
            swept
                .breaks
                .push(format!("{name}: {broken:?} under {plan:?}: {end:?}"));
        }
    }
}

fn goes_on(end: &End) -> bool {
    let open = matches!(
        end.outcome,
        MetadataOutcome::Unformatted | MetadataOutcome::Open
    );
    open || end.writes != 0 || !end.unchanged
}

fn cold_ground((name, label): (&str, Labeled), load: &dyn Fn(&Plan) -> End, swept: &mut Swept) {
    let clean = load(&[]);
    for plan in plans(clean.reads.len(), 9) {
        let end = load(&plan);
        swept.count(&plan, &end);
        if goes_on(&end) && !goes_on(&clean) && !alike(&end) {
            swept
                .breaks
                .push(format!("{name}: the open goes on under {plan:?}: {end:?}"));
        }
        if names_a_device(label, &clean, &end) {
            swept.breaks.push(format!(
                "{name}: the open names another device under {plan:?}: {end:?}"
            ));
        }
    }
}

fn warm_sweep(sealed: bool) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let headed = copy_of(&store);
    headed.borrow_mut()[..4096].copy_from_slice(&wide_root(8192, false, Slot::A)[..4096]);
    let another_id = "a root of another ID in slot A above the store's";
    let media = [
        ("the store's own roots", copy_of(&store)),
        ("a longer root's first block in slot A", headed),
        (
            "a root of 8,192 bytes in slot A",
            rooted_at(&store, 0, &wide_root(8192, false, Slot::A)),
        ),
        (
            "a root of 12,288 bytes in slot A",
            rooted_at(&store, 0, &wide_root(12_288, false, Slot::A)),
        ),
        (
            "a root of 8,192 bytes at byte 8,192",
            rooted_at(&store, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "a root of 12,288 bytes at byte 12,288",
            rooted_at(&store, 12_288, &wide_root(12_288, false, Slot::B)),
        ),
        (
            another_id,
            another_id_in_slot_a(&store, &layout, sealed, false),
        ),
        (
            "the store's slot A root beside a zeroed slot B",
            lost_slot_b(&store),
        ),
        (
            "a lower root of another ID in slot A",
            another_id_in_slot_a(&store, &layout, sealed, true),
        ),
        (
            "the store's slot A root beside a zeroed slot B and a root of 8,192 bytes at byte 8,192",
            rooted_at(&lost_slot_b(&store), 8192, &wide_root(8192, false, Slot::B)),
        ),
    ];
    let labels = [
        Labeled::Committed(own),
        Labeled::Shared,
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ];
    let mut swept = Swept::new();
    for (medium_name, medium) in &media {
        for label in labels {
            let name = format!("sealed {sealed}, {medium_name}, {label:?}");
            let load = |plan: &Plan| attach(medium, label, (named, layout), plan);
            // For sealed `another_id` media with `Labeled::Committed(own)`, the sweep accepts `unread_nominal(&end)` as an alternative to `alike(&end)` when `short` is true.
            let passes_unread =
                sealed && *medium_name == another_id && label == Labeled::Committed(own);
            warm_ground((&name, label), &load, &mut swept, passes_unread);
        }
    }
    swept.judge("a warm attach", Some(true));
}

fn damaged_behind(store: &Media, layout: &Layout, capturing: u64) -> (Media, Suffix) {
    let torn = copy_of(store);
    plant_suffix(&torn, layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    let damaged = Suffix {
        session: capturing,
        start: 0,
        certified: 1,
        end: 1,
    };
    (torn, damaged)
}

fn behind_sweep(sealed: bool) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let (torn, damaged) = damaged_behind(&store, &layout, capturing);
    let media = [
        ("a damaged suffix block", copy_of(&torn)),
        (
            "a root of 8,192 bytes at byte 8,192",
            rooted_at(&torn, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "a root of 12,288 bytes at byte 12,288",
            rooted_at(&torn, 12_288, &wide_root(12_288, false, Slot::B)),
        ),
        (
            "a root of 8,192 bytes in slot A",
            rooted_at(&torn, 0, &wide_root(8192, false, Slot::A)),
        ),
    ];
    let mut swept = Swept::new();
    for (medium_name, medium) in &media {
        for label in [Labeled::Committed(own), Labeled::Shared] {
            let name = format!("sealed {sealed}, {medium_name}, {label:?}");
            let load =
                |plan: &Plan| attach_behind(medium, label, (named, layout, vec![damaged]), plan);
            warm_ground((&name, label), &load, &mut swept, false);
        }
    }
    swept.judge("a refused load", Some(true));
}

fn cold_sweep(sealed: bool) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = own_format(&store, named, layout);
    let blank = media(MEDIA);
    let media = [
        ("a blank medium", copy_of(&blank)),
        ("the store's own roots", copy_of(&store)),
        (
            "a blank medium with a root of 8,192 bytes at byte 8,192",
            rooted_at(&blank, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "the store's own roots with a root of 8,192 bytes at byte 8,192",
            rooted_at(&store, 8192, &wide_root(8192, false, Slot::B)),
        ),
        (
            "a root of 8,192 bytes in slot A",
            rooted_at(&blank, 0, &wide_root(8192, false, Slot::A)),
        ),
        (
            "the store's slot A root beside a root of another version",
            another_version_in_slot_b(&store),
        ),
        (
            "the store's slot A root beside a zeroed slot B",
            lost_slot_b(&store),
        ),
        (
            "a lower root of another ID in slot A",
            another_id_in_slot_a(&store, &layout, sealed, true),
        ),
    ];
    let labels = [
        Labeled::Unlabeled,
        Labeled::Pending(own),
        Labeled::Committed(own),
        Labeled::Shared,
    ];
    let mut swept = Swept::new();
    for (medium_name, medium) in &media {
        for label in labels {
            let name = format!("sealed {sealed}, {medium_name}, {label:?}");
            let load = |plan: &Plan| attach_cold(medium, label, plan);
            cold_ground((&name, label), &load, &mut swept);
        }
    }
    swept.judge("a cold open", Some(true));
}

#[test]
fn a_warm_attach_on_a_sealed_area_opens_nothing_more_drops_nothing_and_writes_nothing_under_each_wrong_read()
 {
    warm_sweep(true);
}

#[test]
fn a_warm_attach_on_an_atomic_area_opens_nothing_more_drops_nothing_and_writes_nothing_under_each_wrong_read()
 {
    warm_sweep(false);
}

#[test]
fn a_refused_load_on_a_sealed_area_keeps_its_hold_under_each_wrong_read_of_the_root_area() {
    behind_sweep(true);
}

#[test]
fn a_refused_load_on_an_atomic_area_keeps_its_hold_under_each_wrong_read_of_the_root_area() {
    behind_sweep(false);
}

#[test]
fn a_cold_open_on_a_sealed_area_that_is_refused_clean_goes_on_under_no_wrong_read() {
    cold_sweep(true);
}

#[test]
fn a_cold_open_on_an_atomic_area_that_is_refused_clean_goes_on_under_no_wrong_read() {
    cold_sweep(false);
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
        .expect("premise: the read stands in the attach")
}

/// Slot A or B holds a root above every session the record names, and the start's first read of one of the two slots
/// returns wrong bytes with success: changed ones, or those of the block above. The start reads that slot a second
/// time, holds as over an unread device and writes nothing. The next start reads both slots right and holds as behind a
/// record that went back.
#[test]
fn one_wrong_read_beside_a_higher_root_holds_the_start_and_leaves_the_root_for_the_next() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let clean = store.borrow().clone();
    let own = Labeled::Committed(own_format(&store, named, layout));
    for (label, high) in [Labeled::Shared, own]
        .into_iter()
        .flat_map(|label| [(label, Slot::A), (label, Slot::B)])
    {
        *store.borrow_mut() = clean.clone();
        super::floor_tests::place(&store, high, (1 << 32) + 1_000);
        for (at, slot) in [(0, Slot::A), (1, Slot::B)] {
            for kind in [Kind::Changed, Kind::Above] {
                let case = format!("{label:?}, {high:?} the higher, {kind:?} at {slot:?}");
                let wrong = attach(&store, label, (named, layout), &[(at, kind)]);
                assert_eq!(wrong.planted.len(), 1, "{case}: premise");
                assert_eq!(
                    (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
                    (MetadataOutcome::SlotUnreadable { slot }, 0, 0, true),
                    "{case}"
                );
                let after = attach(&store, label, (named, layout), &[]);
                assert_eq!(
                    (after.outcome, after.writes, after.unchanged),
                    (MetadataOutcome::RecordBehind, 0, true),
                    "{case}: the next start"
                );
            }
        }
    }
}

#[test]
fn one_changed_read_of_another_root_position_ends_a_warm_attach_slot_unreadable_where_the_clean_one_reads_format_mismatch()
 {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let label = Labeled::Committed(own_format(&store, named, layout));
    let medium = rooted_at(&store, 8192, &wide_root(8192, false, Slot::B));
    let clean = attach(&medium, label, (named, layout), &[]);
    assert_eq!(
        (clean.outcome, clean.resident, clean.writes),
        (MetadataOutcome::FormatMismatch, 0, 0),
        "premise: the clean attach ends format-mismatch over a whole root of another layout at byte 8,192"
    );
    for at in [8192, 12_288] {
        let plan = [(nth_read_at(&clean, at, 0), Kind::Changed)];
        let wrong = attach(&medium, label, (named, layout), &plan);
        let after = attach(&medium, label, (named, layout), &[]);
        assert_eq!(
            wrong.planted,
            [(at, Kind::Changed)],
            "premise: the plant met its read"
        );
        assert_eq!(
            (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                0,
                0,
                true
            ),
            "byte {at}: one read that reports success over changed bytes holds the attach: {wrong:?}"
        );
        assert_eq!(
            wrong.reads.last(),
            Some(&(at, 4096)),
            "byte {at}: the attach ends at the block's second read"
        );
        assert!(
            same_end(&after, &clean),
            "byte {at}: the attach behind it ends format-mismatch again over the same bytes"
        );
    }
}

fn held_behind_one_changed_read(sealed: bool, label_of: fn(crate::storage::FormatId) -> Labeled) {
    let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let label = label_of(own_format(&store, named, layout));
    let (torn, damaged) = damaged_behind(&store, &layout, capturing);
    let medium = rooted_at(&torn, 8192, &wide_root(8192, false, Slot::B));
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
    assert_eq!(
        wrong.planted,
        [(8192, Kind::Changed)],
        "premise: the plant met its read"
    );
    assert!(
        same_end(&after, &clean) && wrong.unchanged && wrong.writes == 0,
        "the attach behind it ends as the clean one over the same bytes"
    );
    assert_eq!(
        (wrong.verdict, wrong.cold_root),
        (clean.verdict, false),
        "sealed {sealed}, {label:?}: one read that reports success over changed bytes leaves the refusal held: {wrong:?}"
    );
    assert_eq!(
        wrong.reads.last(),
        Some(&(8192, 4096)),
        "sealed {sealed}, {label:?}: the root reads end at the block's second read"
    );
}

#[test]
fn one_changed_read_of_a_slot_b_candidate_leaves_a_held_refusal_held_on_a_sealed_area() {
    held_behind_one_changed_read(true, |_| Labeled::Shared);
    held_behind_one_changed_read(true, Labeled::Committed);
}

#[test]
fn one_changed_read_of_another_root_position_leaves_format_mismatch_held_on_an_atomic_area() {
    held_behind_one_changed_read(false, Labeled::Committed);
}

#[test]
fn two_reads_of_another_root_position_that_return_the_same_other_bytes_clear_it() {
    for sealed in [true, false] {
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let medium = rooted_at(&media(MEDIA), 8192, &wide_root(8192, false, Slot::B));
        let label = Labeled::Unlabeled;
        let clean = attach_cold(&medium, label, &[]);
        let refused = match sealed {
            true => MetadataOutcome::FormatMismatch,
            false => MetadataOutcome::OtherDevice,
        };
        assert_eq!(
            (clean.outcome, clean.writes),
            (refused, 0),
            "sealed {sealed}: premise: the clean open finds the root at byte 8,192"
        );
        let first = nth_read_at(&clean, 8192, 0);
        let once = attach_cold(&medium, label, &[(first, Kind::Above)]);
        assert_eq!(
            (once.outcome, once.writes, once.unchanged),
            (MetadataOutcome::SlotUnreadable { slot: Slot::B }, 0, true),
            "sealed {sealed}: one read of byte 8,192 that returns the block above it: {once:?}"
        );
        let second = nth_read_at(&once, 8192, 1);
        let twice = attach_cold(
            &medium,
            label,
            &[(first, Kind::Above), (second, Kind::Above)],
        );
        assert_eq!(
            twice.planted,
            [(8192, Kind::Above), (8192, Kind::Above)],
            "sealed {sealed}: premise: both plants met a read of byte 8,192"
        );
        assert_eq!(
            (twice.outcome, twice.writes),
            (MetadataOutcome::Unformatted, 0),
            "sealed {sealed}: two reads of byte 8,192 that return the same other bytes pass the comparison: {twice:?}"
        );
    }
}

fn root_reads(end: &End) -> Vec<u64> {
    let area = crate::storage::recovery::ROOT_AREA as u64;
    let reads = end.reads.iter().filter(|read| read.0 < area);
    reads.map(|read| read.0).collect()
}

#[test]
fn one_changed_read_of_a_nominal_slot_ends_a_shared_cold_open_on_an_atomic_area_slot_unreadable_where_the_clean_one_is_refused()
 {
    let (store, _, _, _, _, _) = checkpointed(3);
    let label = Labeled::Shared;
    let grounds = [
        (
            "a root of 8,192 bytes in slot A",
            rooted_at(&media(MEDIA), 0, &wide_root(8192, false, Slot::A)),
            Slot::A,
        ),
        (
            "a root of another version in slot B",
            another_version_in_slot_b(&store),
            Slot::B,
        ),
    ];
    for (name, medium, slot) in &grounds {
        let clean = attach_cold(medium, label, &[]);
        let refused = match slot {
            Slot::A => clean.outcome == MetadataOutcome::FormatMismatch,
            Slot::B => matches!(
                clean.outcome,
                MetadataOutcome::Unsupported { slot: Slot::B, .. }
            ),
        };
        assert!(
            refused && clean.writes == 0 && root_reads(&clean) == [0, 4096],
            "{name}: premise: the clean open is refused on the two nominal reads: {clean:?}"
        );
        let at = slot.block() * 4096;
        let plan = [(nth_read_at(&clean, at, 0), Kind::Changed)];
        let wrong = attach_cold(medium, label, &plan);
        assert_eq!(
            wrong.planted,
            [(at, Kind::Changed)],
            "{name}: premise: the plant met its read"
        );
        assert_eq!(
            (wrong.outcome, wrong.writes, wrong.unchanged),
            (MetadataOutcome::SlotUnreadable { slot: *slot }, 0, true),
            "{name}: one read that reports success over changed bytes holds the open: {wrong:?}"
        );
        assert_eq!(
            root_reads(&wrong),
            [0, 4096, at],
            "{name}: the open ends at the slot's second read"
        );
    }
    let blank = attach_cold(&media(MEDIA), label, &[]);
    assert_eq!(
        (blank.outcome, root_reads(&blank)),
        (MetadataOutcome::Unformatted, vec![0, 4096, 0, 4096]),
        "a first format reads each nominal slot twice"
    );
    let lost = copy_of(&store);
    lost.borrow_mut()[IO_UNIT..2 * IO_UNIT].fill(0);
    let beside = attach_cold(&lost, label, &[]);
    assert_eq!(
        (beside.outcome, root_reads(&beside)),
        (MetadataOutcome::Open, vec![0, 4096, 4096]),
        "a cold open beside a lost root reads that slot twice"
    );
    let whole = attach_cold(&store, label, &[]);
    assert_eq!(
        (whole.outcome, root_reads(&whole)),
        (MetadataOutcome::Open, vec![0, 4096]),
        "a cold open over two valid roots reads each slot once"
    );
}

#[test]
fn one_changed_read_of_slot_a_withholds_the_drop_of_a_refused_load_under_the_shared_label_on_an_atomic_area()
 {
    use crate::host::fallback::Held;
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let label = Labeled::Shared;
    let (torn, damaged) = damaged_behind(&store, &layout, capturing);
    let source = || (named, layout, vec![damaged]);
    let medium = rooted_at(&torn, 0, &wide_root(8192, false, Slot::A));
    let clean = attach_behind(&medium, label, source(), &[]);
    assert_eq!(
        (clean.verdict, clean.cold_root, clean.writes),
        (Verdict::Hold(Held::Root), false, 0),
        "premise: the clean attach is refused and the host's rule holds its checkpoint: {clean:?}"
    );
    let wrong = attach_behind(&medium, label, source(), &[(0, Kind::Changed)]);
    let after = attach_behind(&medium, label, source(), &[]);
    assert_eq!(
        wrong.planted,
        [(0, Kind::Changed)],
        "premise: the plant met slot A's first read"
    );
    assert_eq!(
        (wrong.outcome, wrong.verdict, wrong.cold_root),
        (
            MetadataOutcome::SlotUnreadable { slot: Slot::A },
            Verdict::Hold(Held::Outcome),
            false
        ),
        "one read that reports success over changed bytes leaves the refusal held: {wrong:?}"
    );
    assert_eq!(
        root_reads(&wrong),
        [0, 4096, 0],
        "the root reads end at slot A's second read"
    );
    assert!(
        same_end(&after, &clean) && wrong.unchanged && wrong.writes == 0,
        "the attach behind it ends as the clean one over the same bytes"
    );
    let whole = attach_behind(&torn, label, source(), &[]);
    assert_eq!(
        (whole.verdict, root_reads(&whole)),
        (Verdict::Drop, vec![0, 4096]),
        "a refused load over two valid roots drops on the gate's two reads: {whole:?}"
    );
    let lost = copy_of(&torn);
    lost.borrow_mut()[..IO_UNIT].fill(0);
    let beside = attach_behind(&lost, label, source(), &[]);
    assert_eq!(
        (beside.verdict, root_reads(&beside)),
        (Verdict::Drop, vec![0, 4096, 0, 0, 4096, 0]),
        "a refused load beside a lost root reads the pair again ahead of its drop: {beside:?}"
    );
    let opened = attach(&lost, label, (named, layout), &[]);
    assert_eq!(
        (opened.outcome, root_reads(&opened)),
        (MetadataOutcome::Open, vec![0, 4096, 0]),
        "a load that opens beside a lost root reads that slot twice"
    );
}

/// Slot A is blank at both of the gate's reads, slot B holds a lower root and the certified suffix is damaged, so the
/// load is refused and its checkpoint would drop. A root that the former owner sent lands in slot A behind the second
/// read, under a session past this start's: no fence waits for that write. The refusal reads the pair again and holds
/// the checkpoint. Where the write does not land it drops.
#[test]
fn a_former_owner_s_root_that_lands_behind_the_gate_holds_the_checkpoint_of_a_refused_load() {
    use crate::host::fallback::Held;
    let (store, _, named, layout, capturing, _) = checkpointed(3);
    let (torn, damaged) = damaged_behind(&store, &layout, capturing);
    torn.borrow_mut()[..IO_UNIT].fill(0);
    for (lands, verdict) in [(false, Verdict::Drop), (true, Verdict::Hold(Held::Root))] {
        let medium = copy_of(&torn);
        if lands {
            let medium = medium.clone();
            let root = move || super::floor_tests::place(&medium, Slot::A, (1 << 32) + 84);
            BESIDE.set(Some((3, Box::new(root))));
        }
        let source = (named, layout, vec![damaged]);
        let end = attach_behind(&medium, Labeled::Shared, source, &[]);
        assert!(BESIDE.take().is_none(), "premise: the write landed");
        assert_eq!(root_reads(&end)[..3], [0, 4096, 0], "{lands}: the gate");
        assert_eq!(
            (end.verdict, end.cold_root, end.writes, end.unchanged),
            (verdict, !lands, 0, !lands),
            "the former owner's root lands: {lands}"
        );
    }
}

#[test]
fn one_wrong_read_of_slot_a_beside_the_label_s_root_ends_a_sealed_warm_attach_slot_unreadable_where_the_clean_one_reads_format_mismatch()
 {
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let label = Labeled::Committed(own_format(&store, named, layout));
    let medium = another_id_in_slot_a(&store, &layout, true, false);
    let clean = attach(&medium, label, (named, layout), &[]);
    assert_eq!(
        (
            clean.outcome,
            clean.resident,
            clean.writes,
            root_reads(&clean)
        ),
        (MetadataOutcome::FormatMismatch, 0, 0, vec![0, 4096]),
        "premise: the clean attach ends format-mismatch beside a root of another ID in slot A"
    );
    for kind in [Kind::Changed, Kind::Above] {
        let wrong = attach(&medium, label, (named, layout), &[(0, kind)]);
        let after = attach(&medium, label, (named, layout), &[]);
        assert_eq!(
            wrong.planted,
            [(0, kind)],
            "{kind:?}: premise: the plant met slot A's read"
        );
        assert_eq!(
            (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                0,
                0,
                true
            ),
            "{kind:?}: one wrong read of slot A holds the attach: {wrong:?}"
        );
        assert_eq!(
            root_reads(&wrong),
            [0, 4096, 0],
            "{kind:?}: the attach ends at slot A's second read"
        );
        assert!(
            same_end(&after, &clean),
            "{kind:?}: the attach behind it ends format-mismatch again over the same bytes"
        );
    }
    let whole = attach(&store, label, (named, layout), &[]);
    assert_eq!(
        (whole.outcome, whole.resident, root_reads(&whole)),
        (MetadataOutcome::Open, 3, vec![0, 4096]),
        "a load over two roots of the label's ID reads each slot once"
    );
    let lost = copy_of(&store);
    lost.borrow_mut()[..IO_UNIT].fill(0);
    let beside = attach(&lost, label, (named, layout), &[]);
    assert_eq!(
        (beside.outcome, beside.resident, root_reads(&beside)),
        (MetadataOutcome::Open, 3, vec![0, 4096, 0]),
        "a load beside a lost root reads that slot twice"
    );
}

type Open<'m> = (&'static str, Box<dyn Fn(&Plan) -> End + 'm>);

fn opens<'m>(
    medium: &'m Media,
    label: Labeled,
    source: (NamedCheckpoint, Layout),
) -> [Open<'m>; 2] {
    [
        (
            "a warm attach",
            Box::new(move |plan| attach(medium, label, source, plan)),
        ),
        (
            "a cold open",
            Box::new(move |plan| attach_cold(medium, label, plan)),
        ),
    ]
}

fn first_reads(sealed: bool) -> Vec<u64> {
    match sealed {
        true => vec![0, 4096, 8192, 12_288, 16_384],
        false => (0..8).map(|block| block * 4096).collect(),
    }
}

#[test]
fn one_read_of_the_label_s_root_that_returns_the_zeroed_slot_beside_it_ends_slot_unreadable_and_names_no_blank_device()
 {
    for sealed in [true, false] {
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let (store, _, named, layout, _, _) = checkpointed(3);
        let label = Labeled::Committed(own_format(&store, named, layout));
        let medium = lost_slot_b(&store);
        for (name, open) in opens(&medium, label, (named, layout)) {
            let clean = open(&[]);
            assert_eq!(
                clean.outcome,
                MetadataOutcome::Open,
                "sealed {sealed}, {name}: premise: the clean open goes on beside the lost root: {clean:?}"
            );
            let wrong = open(&[(0, Kind::Above)]);
            assert_eq!(
                wrong.planted,
                [(0, Kind::Above)],
                "sealed {sealed}, {name}: premise: the plant met slot A's read"
            );
            assert_eq!(
                (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::A },
                    0,
                    0,
                    true
                ),
                "sealed {sealed}, {name}: one read of slot A that returns the zeroed slot B holds the open: {wrong:?}"
            );
            assert_eq!(
                wrong.reads.last(),
                Some(&(0, 4096)),
                "sealed {sealed}, {name}: the open ends at slot A's second read"
            );
            let after = open(&[]);
            assert!(
                same_end(&after, &clean),
                "sealed {sealed}, {name}: the open behind it goes on as the clean one"
            );
        }
        let blank = media(MEDIA);
        let first = first_reads(sealed);
        for (name, open) in opens(&blank, label, (named, layout)) {
            let end = open(&[]);
            assert_eq!(
                (end.outcome, end.writes, root_reads(&end)),
                (
                    MetadataOutcome::BlankDevice,
                    0,
                    [&first[..], &first[..]].concat()
                ),
                "sealed {sealed}, {name}: a blank device ends blank-device behind two reads of each block"
            );
        }
    }
}

#[test]
fn one_read_of_the_label_s_root_that_returns_the_block_above_it_beside_a_lower_root_of_another_id_ends_slot_unreadable_and_names_no_other_device()
 {
    for sealed in [true, false] {
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let (store, _, named, layout, _, _) = checkpointed(3);
        let label = Labeled::Committed(own_format(&store, named, layout));
        let medium = another_id_in_slot_a(&store, &layout, sealed, true);
        for (name, open) in opens(&medium, label, (named, layout)) {
            let clean = open(&[]);
            assert_eq!(
                clean.outcome,
                MetadataOutcome::Open,
                "sealed {sealed}, {name}: premise: the clean open goes on beside the lower root of another ID: {clean:?}"
            );
            let wrong = open(&[(1, Kind::Above)]);
            assert_eq!(
                wrong.planted,
                [(4096, Kind::Above)],
                "sealed {sealed}, {name}: premise: the plant met slot B's read"
            );
            assert_eq!(
                (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    0,
                    0,
                    true
                ),
                "sealed {sealed}, {name}: one read of slot B that returns the block above it holds the open: {wrong:?}"
            );
            assert_eq!(
                wrong.reads.last(),
                Some(&(4096, 4096)),
                "sealed {sealed}, {name}: the open ends at slot B's second read"
            );
            let after = open(&[]);
            assert!(
                same_end(&after, &clean),
                "sealed {sealed}, {name}: the open behind it goes on as the clean one"
            );
        }
        let other = lost_slot_b(&medium);
        let first = first_reads(sealed);
        for (name, open) in opens(&other, label, (named, layout)) {
            let end = open(&[]);
            assert_eq!(
                (end.outcome, end.writes, root_reads(&end)),
                (
                    MetadataOutcome::OtherDevice,
                    0,
                    [&first[..], &first[1..]].concat()
                ),
                "sealed {sealed}, {name}: another ID's root beside a zeroed slot B ends other-device behind a second read of each block that showed no root"
            );
        }
    }
}

#[test]
fn one_read_of_the_label_s_root_that_returns_the_zeroed_slot_beside_it_ends_slot_unreadable_where_another_id_s_root_stands_at_another_position()
 {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let label = Labeled::Committed(own_format(&store, named, layout));
    let medium = rooted_at(&lost_slot_b(&store), 8192, &wide_root(8192, false, Slot::B));
    for (name, open) in opens(&medium, label, (named, layout)) {
        let clean = open(&[]);
        assert_eq!(
            (clean.outcome, clean.writes),
            (MetadataOutcome::FormatMismatch, 0),
            "{name}: premise: the clean open ends format-mismatch beside the label's root: {clean:?}"
        );
        let wrong = open(&[(0, Kind::Above)]);
        assert_eq!(
            wrong.planted,
            [(0, Kind::Above)],
            "{name}: premise: the plant met slot A's read"
        );
        assert_eq!(
            (wrong.outcome, wrong.resident, wrong.writes, wrong.unchanged),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::A },
                0,
                0,
                true
            ),
            "{name}: one read of slot A that returns the zeroed slot B holds the open: {wrong:?}"
        );
        assert_eq!(
            wrong.reads.last(),
            Some(&(0, 4096)),
            "{name}: the open ends at slot A's second read"
        );
    }
}
