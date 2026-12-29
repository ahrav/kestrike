//! `SlotDecode::finish` checks unit 0's row and entry counts when data units fail to decode.
//!
//! Decoded rows identify two sets of rows on undecoded units: missing suffixes of entries cut by a gap and missing
//! prefixes of entries that resume after a gap. A slot written whole that loses one or two units loads warm with the
//! entries whose rows all lie on intact units.

use super::capture::CaptureEntry;
use super::checkpoint::{Chunk, SlotLoad, UNIT_LEN, UnitDamage};
use super::checkpoint_tests::{canonical, checkpoint};
use super::compact_unit_tests::{
    Units, capacity, compact_slot, long_entries, read, sealed_under, twin, unit_0,
};
use super::{GuardedLoad, LoadRefusal};
use crate::storage::device::BlockWrite;
use crate::storage::record::HeaderMismatch;
use crate::storage::seeded::SplitMix64;

const CAPTURE: u32 = 5;
const BOTH: [BlockWrite; 2] = [BlockWrite::Atomic, BlockWrite::Sealed];
const FULL: usize = crate::failover::records::UNIT_ENTRIES as usize;
const ALL_FIELDS: u8 = 0x7f;
const ALL_BUT_INDEX_AND_COUNT: u8 = ALL_FIELDS & !(0b11 << 5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Rows = 0,
    Compact = 1,
}

const FORMS: [Form; 2] = [Form::Rows, Form::Compact];

impl Form {
    /// These bounds apply to data units before the last; the last data unit can contain fewer rows.
    fn bounds(self, write: BlockWrite) -> (usize, usize) {
        match self {
            Self::Rows => (FULL, FULL),
            Self::Compact => (capacity(write, 0), capacity(write, ALL_FIELDS)),
        }
    }
}

/// `Failed` changes the unit's last byte to trigger a chunk-check failure. `Unread` supplies a zero-byte read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    Failed,
    Unread,
}

const LOSSES: [Loss; 2] = [Loss::Failed, Loss::Unread];

struct Slot {
    write: BlockWrite,
    form: Form,
    entries: Vec<CaptureEntry>,
    plan: Vec<usize>,
    units: Units,
}

impl Slot {
    fn rows(write: BlockWrite, extents: &[usize]) -> Self {
        let entries = long_entries(extents);
        let units = twin(write, &entries);
        let total: usize = extents.iter().sum();
        let plan = (0..units.len() - 1).map(|at| (total - at * FULL).min(FULL));
        Self {
            write,
            form: Form::Rows,
            plan: plan.collect(),
            entries,
            units,
        }
    }

    fn compact(write: BlockWrite, extents: &[usize], plan: &[usize]) -> Self {
        let entries = long_entries(extents);
        let masked: Vec<(u8, usize)> = (plan.iter())
            .map(|&held| (ALL_BUT_INDEX_AND_COUNT, held))
            .collect();
        let units = compact_slot(write, checkpoint(CAPTURE), &entries, &masked);
        Self {
            write,
            form: Form::Compact,
            plan: plan.to_vec(),
            entries,
            units,
        }
    }

    fn packed(write: BlockWrite, form: Form, extents: &[usize]) -> Self {
        if form == Form::Rows {
            return Self::rows(write, extents);
        }
        let (least, total) = (form.bounds(write).0, extents.iter().sum::<usize>());
        let plan: Vec<usize> = (0..total.div_ceil(least))
            .map(|at| (total - at * least).min(least))
            .collect();
        Self::compact(write, extents, &plan)
    }

    fn stated(&self) -> (usize, usize) {
        (self.plan.iter().sum(), self.entries.len())
    }

    fn stating(&self, counts: (usize, usize)) -> Units {
        self.stating_under(CAPTURE, counts)
    }

    fn stating_under(&self, capture: u32, (rows, entries): (usize, usize)) -> Units {
        let mut units = self.units.clone();
        let payload = unit_0(self.form as u32, rows, entries, units.len());
        units[0] = sealed_under(self.write, checkpoint(capture), 0, &payload);
        units
    }

    fn row_units(&self) -> Vec<Vec<usize>> {
        let plan = (1..).zip(&self.plan);
        let mut units = plan.flat_map(|(unit, &held)| std::iter::repeat_n(unit, held));
        let entries = self.entries.iter();
        let rows = entries.map(|entry| units.by_ref().take(entry.extents.len()).collect());
        rows.collect()
    }

    fn whole_outside(&self, lost: &[usize]) -> Vec<CaptureEntry> {
        let entries = self.row_units().into_iter().zip(&self.entries);
        let kept = entries.filter(|(units, _)| units.iter().all(|unit| !lost.contains(unit)));
        canonical(kept.map(|(_, entry)| entry.clone()).collect())
    }

    fn gaps(&self, lost: &[usize]) -> Vec<Gap> {
        let data = self.plan.len();
        let mut gaps: Vec<Gap> = Vec::new();
        let mut gap_of = vec![None; data + 1];
        for unit in (1..=data).filter(|unit| lost.contains(unit)) {
            if unit == 1 || !lost.contains(&(unit - 1)) {
                gaps.push(Gap::default());
            }
            let gap = gaps.last_mut().unwrap();
            (gap.units, gap.rows) = (gap.units + 1, gap.rows + self.plan[unit - 1]);
            gap.last = unit == data;
            gap_of[unit] = Some(gaps.len() - 1);
        }
        for units in self.row_units() {
            let hidden: Vec<usize> = units.iter().filter_map(|&unit| gap_of[unit]).collect();
            match hidden.len() == units.len() {
                true => gaps[hidden[0]].lone.push(units.len()),
                false => hidden.iter().for_each(|&gap| gaps[gap].witnessed += 1),
            }
            let (first, last) = (units[0], units[units.len() - 1]);
            for &gap in hidden
                .iter()
                .filter(|_| gap_of[first].is_none() && gap_of[last].is_none())
            {
                gaps[gap].spanned = true;
            }
        }
        gaps
    }

    /// `judged` returns `Ok` with the reason the forged counts load warm, or `Err` with whether unit 0 fails its own
    /// check.
    fn judged(&self, lost: &[usize], forged: Forged) -> Result<&'static str, bool> {
        if lost.contains(&0) {
            return Ok("unit 0 is lost, so the decode reads no count");
        }
        let (rows, entries) = forged.counts(self.stated());
        let data = self.plan.len();
        if rows <= (data - 1) * FULL || rows > data * FULL || entries > rows {
            return Err(true);
        }
        let (fewest, most) = self.form.bounds(self.write);
        let gaps = self.gaps(lost);
        let kept = |unit: &usize| !lost.contains(unit);
        let decoded: usize = (1..=data)
            .filter(kept)
            .map(|unit| self.plan[unit - 1])
            .sum();
        let placed = self.row_units();
        let shown = placed.iter().filter(|units| units.iter().any(kept));
        let shown = shown.count();
        let witnessed: usize = gaps.iter().map(|gap| gap.witnessed).sum();
        let least = |gap: &Gap| {
            let last = usize::from(gap.last);
            fewest * (gap.units - last) + last
        };
        let widest = |gap: &Gap| match gap.spanned {
            true => gap.witnessed,
            false => most * gap.units,
        };
        let floor = decoded
            + gaps
                .iter()
                .map(|gap| least(gap).max(gap.witnessed))
                .sum::<usize>();
        let ceiling = decoded + gaps.iter().map(widest).sum::<usize>();
        if !(floor..=ceiling).contains(&rows) || entries < shown {
            return Err(false);
        }
        let (free, unseen) = (rows - decoded - witnessed, entries - shown);
        let inner: usize = gaps.iter().filter(|gap| !gap.last).map(widest).sum();
        let holds_lone = |gap: &&Gap| match gap.last {
            true => least(gap).max(rows.saturating_sub(decoded + inner)) > gap.witnessed,
            false => !gap.spanned && least(gap) > gap.witnessed,
        };
        let lone = gaps
            .iter()
            .filter(holds_lone)
            .count()
            .max(usize::from(free > 0));
        match unseen > free || unseen < lone {
            true => Err(false),
            false => Ok(forged.admitted()),
        }
    }
}

/// A `Gap` spans adjacent lost data units. `witnessed` counts rows in the run whose entries have a decoded row.
/// `lone` stores the row count of each entry wholly inside the run.
#[derive(Debug, Default)]
struct Gap {
    units: usize,
    last: bool,
    rows: usize,
    witnessed: usize,
    spanned: bool,
    lone: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Forged {
    EntryMore,
    RowFewer,
    EntryFewer,
    RowMore,
}

const FORGERIES: [Forged; 4] = [
    Forged::EntryMore,
    Forged::RowFewer,
    Forged::EntryFewer,
    Forged::RowMore,
];

impl Forged {
    fn counts(self, (rows, entries): (usize, usize)) -> (usize, usize) {
        match self {
            Self::EntryMore => (rows, entries + 1),
            Self::RowFewer => (rows - 1, entries),
            Self::EntryFewer => (rows, entries - 1),
            Self::RowMore => (rows + 1, entries),
        }
    }

    fn admitted(self) -> &'static str {
        match self {
            Self::EntryMore => "a lost entry of two or more rows has a row for one more entry",
            Self::RowFewer => "a lost entry and a run of lost units can each give up a row",
            Self::EntryFewer => {
                "the decoded units require fewer lost entries than the count states"
            }
            Self::RowMore => "the lost units may hold one more row, and a lost entry may own it",
        }
    }
}

fn load(
    write: BlockWrite,
    units: &[Box<[u8; UNIT_LEN]>],
    lost: &[usize],
    loss: Loss,
    window: usize,
) -> SlotLoad {
    let image = |unit: usize| {
        let mut image = units[unit].clone();
        image[UNIT_LEN - 1] ^= u8::from(lost.contains(&unit));
        image
    };
    let returned = |unit: &usize| loss == Loss::Failed || !lost.contains(unit);
    let images: Vec<_> = (0..units.len())
        .map(|unit| Some(unit).filter(returned).map(image))
        .collect();
    let fed: Vec<Option<&[u8]>> = images
        .iter()
        .map(|image| image.as_ref().map(|image| &image[..]))
        .collect();
    read(write, (CAPTURE, units.len() as u32), &fed, window)
}

fn lists(lost: &[usize], loss: Loss) -> (Vec<u32>, Vec<u32>) {
    let lost: Vec<u32> = lost.iter().map(|&unit| unit as u32).collect();
    match loss {
        Loss::Failed => (lost, vec![]),
        Loss::Unread => (vec![], lost),
    }
}

fn assert_warm(load: &SlotLoad, kept: &[CaptureEntry], lost: (Vec<u32>, Vec<u32>), what: &str) {
    let damage = load.damage.as_ref().expect(what);
    let listed = (damage.failed.clone(), damage.unread.clone());
    assert_eq!(listed, lost, "{what}");
    assert_eq!(load.load(), GuardedLoad::Warm(kept.to_vec()), "{what}");
}

fn assert_cold(load: &SlotLoad, lost: (Vec<u32>, Vec<u32>), what: &str) {
    let damage = load.damage.as_ref().expect(what);
    let listed = (damage.failed.clone(), damage.unread.clone());
    assert_eq!(listed, lost, "{what}");
    let stale = LoadRefusal::StaleWrite;
    assert_eq!(
        (load.verdict, damage.alarm()),
        (Err(stale), stale),
        "{what}"
    );
}

/// Unit 1 ends on the long entry's first row. A warm load requires enough capacity in the lost trailing units for
/// the remaining rows.
#[test]
fn a_cut_entry_needing_more_rows_than_a_form_0_tail_holds_loads_the_slot_cold() {
    let with = |long: usize| [&[1; 40][..], &[long]].concat();
    for write in BOTH {
        let short = Slot::rows(write, &with(3));
        let (exact, over) = (Slot::rows(write, &with(42)), Slot::rows(write, &with(43)));
        let double = Slot::rows(write, &with(44));
        assert_eq!(
            (&short.plan[..], &exact.plan[..]),
            (&[41, 2][..], &[41, 41][..])
        );
        assert_eq!(
            (&over.plan[..], &double.plan[..]),
            (&[41, 41, 1][..], &[41, 41, 2][..])
        );
        assert_eq!(
            short.stating(short.stated()),
            short.units,
            "premise: unit 0 as the encoder writes it"
        );
        let kept = canonical(short.entries[..40].to_vec());
        let cases: [(Units, &[usize], bool, &str); 6] = [
            (
                short.units.clone(),
                &[2],
                true,
                "2 rows counted for a rest of 2",
            ),
            (
                short.stating((42, 41)),
                &[2],
                false,
                "1 row counted for a rest of 2",
            ),
            (
                exact.units.clone(),
                &[0, 2],
                true,
                "a rest of 41 beside a lost unit 0",
            ),
            (
                over.units[..3].to_vec(),
                &[0, 2],
                false,
                "a rest of 42 beside a lost unit 0",
            ),
            (
                double.units.clone(),
                &[2, 3],
                true,
                "43 rows counted for a rest of 43 on two units",
            ),
            (
                double.stating((83, 41)),
                &[2, 3],
                false,
                "42 rows counted for a rest of 43 on two units",
            ),
        ];
        for (units, lost, warm, case) in cases {
            for (loss, window) in LOSSES
                .into_iter()
                .flat_map(|loss| (1..=units.len()).map(move |window| (loss, window)))
            {
                let what = format!("{write:?}, {case}, {loss:?}, windows of {window}");
                let load = load(write, &units, lost, loss, window);
                match warm {
                    true => assert_warm(&load, &kept, lists(lost, loss), &what),
                    false => assert_cold(&load, lists(lost, loss), &what),
                }
            }
        }
    }
}

fn both_forms() -> impl Iterator<Item = (BlockWrite, Form)> {
    BOTH.into_iter()
        .flat_map(|write| FORMS.map(|form| (write, form)))
}

type Layout<'a> = (&'a str, Vec<usize>, &'a [usize], Vec<usize>, usize);

fn judge_forged(slot: &Slot, lost: &[usize], forged: (usize, usize), what: &str) {
    let kept = slot.whole_outside(lost);
    let more = slot.stating(forged);
    for loss in LOSSES {
        for window in 1..=slot.units.len() {
            let what = format!(
                "{:?}, {:?}, {what}, {loss:?}, windows of {window}",
                slot.write, slot.form
            );
            let written = load(slot.write, &slot.units, lost, loss, window);
            assert_warm(&written, &kept, lists(lost, loss), &what);
            let forged = load(slot.write, &more, lost, loss, window);
            assert_cold(&forged, lists(lost, loss), &what);
        }
    }
}

/// Unit 1 ends on the first row of an entry of three rows, and unit 2 is lost. Both rows that unit 0 counts beyond
/// unit 1 belong to that entry, so an entry count one above the written count loads the slot cold.
#[test]
fn an_entry_count_with_no_row_left_for_its_last_entry_loads_the_slot_cold() {
    for (write, form) in both_forms() {
        let per = form.bounds(write).0;
        let slot = Slot::packed(write, form, &[&vec![1; per - 1][..], &[3]].concat());
        assert_eq!(
            (&slot.plan[..], slot.stated()),
            (&[per, 2][..], (per + 2, per))
        );
        assert_eq!(slot.whole_outside(&[2]).len(), per - 1);
        let more = (per + 2, per + 1);
        judge_forged(
            &slot,
            &[2],
            more,
            "the rest of a cut entry on the lost tail",
        );
    }
}

#[test]
fn counted_rows_that_no_counted_entry_can_own_load_the_slot_cold() {
    for (write, form) in both_forms() {
        let per = form.bounds(write).0;
        let ones = |count: usize| vec![1; count];
        let tail = Slot::packed(write, form, &ones(per + 5));
        assert_eq!(
            (&tail.plan[..], tail.stated()),
            (&[per, 5][..], (per + 5, per + 5))
        );
        let none = (per + 5, per);
        judge_forged(&tail, &[2], none, "five lost rows and no lost entry");
        let runs = [ones(per), vec![per], ones(per), vec![3]].concat();
        let runs = Slot::packed(write, form, &runs);
        assert_eq!(
            (&runs.plan[..], runs.stated()),
            (&[per, per, per, 3][..], (3 * per + 3, 2 * per + 2))
        );
        let one = (3 * per + 3, 2 * per + 1);
        judge_forged(&runs, &[2, 4], one, "two lost runs and one lost entry");
    }
}

/// In each layout every row of the lost units belongs to an entry with a decoded row or to a lost one-row entry.
#[test]
fn an_entry_count_is_checked_across_a_window_edge_two_gaps_and_a_lost_first_row() {
    for (write, form) in both_forms() {
        let per = form.bounds(write).0;
        let ones = |count: usize| vec![1; count];
        let edge = [ones(per - 1), vec![per + 3]].concat();
        let gaps = [ones(per - 1), vec![2 * per + 11], ones(5)].concat();
        let first = [ones(per - 3), vec![5], ones(3)].concat();
        let cases: [Layout; 3] = [
            (
                "an entry across a window's edge",
                edge,
                &[3],
                vec![per, per, 2],
                per - 1,
            ),
            (
                "an entry across two gaps",
                gaps,
                &[2, 4],
                vec![per, per, per, 15],
                per - 1,
            ),
            (
                "an entry whose first row is lost",
                first,
                &[1],
                vec![per, 5],
                3,
            ),
        ];
        for (what, extents, lost, plan, kept) in cases {
            let slot = Slot::packed(write, form, &extents);
            assert_eq!(slot.plan, plan, "{what}");
            assert_eq!(slot.whole_outside(lost).len(), kept, "{what}");
            let (rows, entries) = slot.stated();
            judge_forged(&slot, lost, (rows, entries + 1), what);
        }
    }
}

#[test]
fn a_counted_entry_past_two_gaps_that_one_entry_each_fills_loads_the_slot_cold() {
    for write in BOTH {
        let least = Form::Compact.bounds(write).0;
        let long = 8 + least + 4;
        let extents = [
            &vec![1; least - 8][..],
            &[long],
            &vec![1; least - 12],
            &[long, 1],
        ]
        .concat();
        let slot = Slot::compact(write, &extents, &[least, least, least, least, 5]);
        let (rows, entries) = slot.stated();
        let gaps = slot.gaps(&[2, 4]);
        assert!(
            gaps.len() == 2 && gaps.iter().all(|gap| gap.spanned && gap.witnessed == least),
            "premise: one entry's rows fill each gap: {gaps:?}"
        );
        let more = (rows + 1, entries + 1);
        judge_forged(&slot, &[2, 4], more, "one more entry of one row");
    }
}

const DRAWS: usize = 1000;

fn drawn(rng: &mut SplitMix64, write: BlockWrite, form: Form) -> Slot {
    let mut below = |bound: usize| rng.below(bound as u64) as usize;
    let data = 1 + below(5);
    let least = form.bounds(write).0;
    let fewest = ((data - 1) * least).max((data - 1) * FULL) + 1;
    let total = fewest + below(data * FULL - fewest + 1);
    let (mut extents, mut left) = (Vec::new(), total);
    while left > 0 {
        let rows = match below(8) {
            0..=3 => 1,
            4 | 5 => 2 + below(3),
            6 => 5 + below(8),
            _ => 30 + below(71),
        };
        extents.push(rows.min(left));
        left -= rows.min(left);
    }
    if form == Form::Rows {
        return Slot::rows(write, &extents);
    }
    let most = capacity(write, ALL_BUT_INDEX_AND_COUNT);
    let (mut plan, mut left) = (Vec::new(), total);
    for at in 0..data - 1 {
        let later = (data - 2 - at) * least + 1;
        let held = least + below((left - later).min(most) - least + 1);
        plan.push(held);
        left -= held;
    }
    plan.push(left);
    Slot::compact(write, &extents, &plan)
}

fn drawn_loss(rng: &mut SplitMix64, named: usize) -> (Vec<usize>, usize) {
    let mut below = |bound: usize| rng.below(bound as u64) as usize;
    let mut lost = vec![below(named)];
    let second = below(2 * named);
    if second < named && second != lost[0] {
        lost.push(second);
        lost.sort_unstable();
    }
    (lost, 1 + below(named))
}

#[test]
fn a_slot_written_whole_that_loses_one_or_two_units_loads_warm_with_its_whole_entries() {
    let mut rng = SplitMix64::new(0x0695_5107);
    let (mut cut, mut resumed, mut headless, mut counted) = (0, 0, 0, 0);
    for (write, form) in both_forms() {
        for draw in 0..DRAWS {
            let slot = drawn(&mut rng, write, form);
            let (lost, window) = drawn_loss(&mut rng, slot.units.len());
            let kept = slot.whole_outside(&lost);
            let gaps = slot.gaps(&lost);
            let placed = slot.row_units();
            let behind = |gap: &Gap| gap.witnessed == gap.rows && !gap.last;
            cut += usize::from(gaps.iter().any(|gap| gap.last && gap.witnessed > 0));
            resumed += usize::from(gaps.iter().any(behind));
            headless += usize::from(placed.iter().any(|units| {
                lost.contains(&units[0]) && units.iter().any(|unit| !lost.contains(unit))
            }));
            counted += usize::from(!lost.contains(&0));
            for loss in LOSSES {
                let what = format!(
                    "{write:?}, {form:?}, draw {draw}, rows {:?} on units {:?}, lost {lost:?} as {loss:?}, windows of {window}",
                    slot.entries
                        .iter()
                        .map(|entry| entry.extents.len())
                        .collect::<Vec<_>>(),
                    slot.plan
                );
                let load = load(write, &slot.units, &lost, loss, window);
                assert_warm(&load, &kept, lists(&lost, loss), &what);
            }
        }
    }
    let reached = [cut, resumed, headless, counted];
    assert!(
        reached.iter().all(|&draws| draws >= 40),
        "{reached:?} of {} draws",
        4 * DRAWS
    );
}

#[test]
fn forged_counts_load_cold_exactly_where_the_intact_units_refute_them() {
    let mut rng = SplitMix64::new(0x0695_5108);
    let mut ended = std::collections::BTreeMap::new();
    for (write, form) in both_forms() {
        for draw in 0..DRAWS {
            let slot = drawn(&mut rng, write, form);
            let (lost, window) = drawn_loss(&mut rng, slot.units.len());
            let kept = slot.whole_outside(&lost);
            let (rows, entries) = slot.stated();
            for forged in FORGERIES {
                let units = slot.stating(forged.counts((rows, entries)));
                let judged = slot.judged(&lost, forged);
                *ended.entry((forged as usize, judged)).or_insert(0) += 1;
                for loss in LOSSES {
                    let what = format!(
                        "{write:?}, {form:?}, draw {draw}, {forged:?}, rows {:?} on units {:?}, lost {lost:?} as {loss:?}, windows of {window}: {judged:?}",
                        slot.entries
                            .iter()
                            .map(|entry| entry.extents.len())
                            .collect::<Vec<_>>(),
                        slot.plan
                    );
                    let load = load(write, &units, &lost, loss, window);
                    let (mut failed, unread) = lists(&lost, loss);
                    match judged {
                        Ok(_) => assert_warm(&load, &kept, (failed, unread), &what),
                        Err(unit_0) => {
                            failed.splice(0..0, unit_0.then_some(0));
                            assert_cold(&load, (failed, unread), &what);
                            if form == Form::Rows {
                                let held = load.shards.iter().flatten().map(Chunk::len);
                                assert_eq!(
                                    (load.slot_found as usize, held.sum::<usize>()),
                                    (kept.len(), kept.len()),
                                    "{what}: found and held entries"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    assert_eq!(ended.len(), 15, "{ended:?}");
    assert!(ended.values().all(|&draws| draws >= 10), "{ended:?}");
}

#[test]
fn unit_0_of_an_earlier_publication_over_the_later_one_fails_its_identity_and_gives_the_load_no_count()
 {
    let mut rng = SplitMix64::new(0x0695_5109);
    let (mut refuted, mut whole) = (0, 0);
    let stale = UnitDamage::Header {
        unit: 0,
        mismatch: HeaderMismatch::Allocation {
            expected: u64::from(CAPTURE) << 32,
            found: u64::from(CAPTURE - 1) << 32,
        },
    };
    for (write, form) in both_forms() {
        for draw in 0..DRAWS {
            let slot = drawn(&mut rng, write, form);
            let (mut lost, window) = drawn_loss(&mut rng, slot.units.len());
            lost.retain(|&unit| unit != 0);
            let kept = slot.whole_outside(&lost);
            let named = slot.units.len();
            assert_eq!(slot.stating(slot.stated()), slot.units, "premise");
            for forged in FORGERIES {
                let judged = slot.judged(&lost, forged);
                if judged == Err(true) {
                    continue;
                }
                let what = format!(
                    "{write:?}, {form:?}, draw {draw}, {forged:?}, rows on units {:?}, lost {lost:?}, windows of {window}",
                    slot.plan
                );
                let counts = forged.counts(slot.stated());
                let earlier = slot.stating_under(CAPTURE - 1, counts)[0].clone();
                let alone: Vec<Option<&[u8]>> = (0..named)
                    .map(|unit| (unit == 0).then_some(&earlier[..]))
                    .collect();
                let own = read(write, (CAPTURE - 1, named as u32), &alone, 1);
                let own = own.damage.expect("the data units are unread");
                assert_eq!(
                    (own.failed, own.unread.len()),
                    (vec![], named - 1),
                    "premise: the earlier unit 0 is whole under its own publication: {what}"
                );
                let read_as_own = load(write, &slot.stating(counts), &lost, Loss::Failed, window);
                assert_eq!(
                    read_as_own.verdict.is_err(),
                    judged.is_err(),
                    "premise: the reader acts on these counts under the later identity: {what}"
                );
                refuted += usize::from(judged.is_err());
                whole += usize::from(lost.is_empty());
                let mut planted = slot.units.clone();
                planted[0] = earlier;
                for loss in LOSSES {
                    let what = format!("{what}, {loss:?}");
                    let load = load(write, &planted, &lost, loss, window);
                    let (mut failed, unread) = lists(&lost, loss);
                    failed.insert(0, 0);
                    assert_eq!(load.verdict, Ok(()), "{what}");
                    assert_eq!(
                        load.damage.as_ref().map(|damage| damage.first),
                        Some(stale),
                        "{what}"
                    );
                    assert_warm(&load, &kept, (failed, unread), &what);
                }
            }
        }
    }
    assert!(
        refuted >= 1_000 && whole >= 500,
        "premise: {refuted} plants whose counts refuse the slot under the later identity, {whole} beside no lost \
         unit"
    );
}
