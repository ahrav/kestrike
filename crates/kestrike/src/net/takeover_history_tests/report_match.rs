//! The report match: two legs that hold a load's own report to the history the harness wrote for it.
//!
//! The retention oracle judges the rows of a history: the restores of an activation against its retained set and
//! the reads against the restores. It reads no figure of a load's recovery report, so a change of a figure alone
//! leaves its verdict as it was. [`activate`] notes each load it records with a copy of the
//! owner's recovery report ([`Load`]), and [`World::judged`] runs [`judge`] over the history's rows and the notes,
//! behind the oracle and the ownership monitor. The legs read two figures of the report's warm report:
//!
//! - [`INSTALLED`]: the `Restore` rows of the load's tenure number the report's `installed` less the slots an
//!   invalidation retired ahead of the look at the resident slots that wrote the rows.
//! - [`FAILED_UNITS`]: the report's `failed_units` is the number of device units the load read of its checkpoint
//!   that a damage row of the load names and no later restore read whole, within the bound the rows leave open,
//!   which the paragraph on the count states.
//!
//! A load's damage rows are those behind the cut record of its cut and ahead of its `Activate` row, and those
//! `activate` wrote directly behind that row for the reads that lied to the load's own bootstrap. The leg counts
//! the units the load read: the units its checkpoint names under the layout of the warm read, and none where the
//! attach began no warm read, so such a load reports no failed unit. Of those units, one of which the tenure's
//! device delivered no read with success was read by no check of the load, by the device's own capture, and a
//! damage row on it names no failed unit.
//!
//! The count follows the oracle's rule for row-unit damage (`oracle::retention`, `damages`), which accounts a
//! damage row to an entry of the judged cut whose row unit it names, until a restore shows the unit read whole. A
//! damaged unit on which the load's cut captured an entry counts until such a restore: a `Restore` row behind the
//! unit's last damage row, ahead of the load's activation or in the load's tenure, of an object and label that
//! the load's cut and the restore's cut each captured on the unit, by a `Captured` row that names the unit as its
//! row unit and stands ahead of the load's `Activate` row and, for the restore's cut, ahead of the activation of
//! the tenure that restored. The oracle applies that witness to each entry of the judged
//! cut. The leg applies it once for a unit, since a load reads a unit whole or fails it whole. A restore of an
//! entry that either cut captured on another unit, as another label of the object may be, shows nothing of the
//! unit.
//!
//! The rows leave one thing open, and the leg bounds `failed_units` by it. A damaged unit on which the load's cut
//! captured no entry, as the slot's first unit, accounts to no entry under the oracle's rule and no restore can
//! show it read whole, so the report may count it or leave it out: the leg holds `failed_units` to no less than
//! the counted units and to no more than the counted units with the units of no entry. A unit the load's own
//! bootstrap was lied to about always counts, with or without an entry.
//!
//! The legs judge a note whose activation names a cut, at its `Activate` row: the row at the noted index or, where
//! a history moved it, the one `Activate` row of the noted tenure and cut. A load that named no cut read no
//! checkpoint and stays unjudged. The failed-units leg leaves a load unjudged when a whole-volume damage row lies
//! among its damage rows, since that row names no unit, and when the load began a warm read and ended with no
//! verdict of its slot, neither open nor refused as unloadable, since it then counted no failed unit of the units
//! it read.
//!
//! A note the legs cannot judge stops the judgment with a sentence that names what it lacks ([`judge`]): no
//! `Activate` row of the note's tenure and cut at the noted index and not exactly one elsewhere, no one cut record
//! of its cut ahead of its activation where the count depends on its place, a warm read under another layout than
//! the fixture's, under which the harness writes its `Captured` rows, or one that does not hold its checkpoint's
//! units, or other damage rows behind its `Activate` row than those
//! of its lies, which `activate` wrote there first, ahead of the tenure's restores. Each is a fault of the history's own bookkeeping, as a row
//! rewritten by hand leaves it, and no figure of a report passes behind one. The installed leg needs none of the
//! last three, and it is judged ahead of such a stop.
//!
//! The legs reach the loads of a history that `World::judged` judges and no other. `World::judged_history`,
//! `World::judged_group` and the cycles' own judgment of a window call the oracle without them. A history that
//! fails by the oracle or by the ownership monitor returns that verdict, and the legs do not run.

use std::collections::BTreeMap;
use std::ops::Range;

use super::*;
use crate::failover::records::Layout;
use crate::oracle::{OpId, Violation};
use crate::storage::checkpoint::Plant;

/// The rule of the installed leg.
const INSTALLED: &str = "a load's installed count differs from the restores of its tenure";
/// The rule of the failed-units leg.
const FAILED_UNITS: &str = "a load's failed units differ from the damaged units of its slot";

/// What a note lacks when the judgment stops on it: no one `Activate` row of its tenure and cut.
const NO_ROW: &str = "the report match lacks the one Activate row of a noted load's tenure and cut";
/// What a note lacks when the judgment stops on it: the one cut record of its cut ahead of its activation, where
/// the rows between the places a record could stand hold a row the count reads.
const NO_RECORD: &str =
    "the report match lacks the one cut record of a noted load's cut ahead of its activation";
/// What a note lacks when the judgment stops on it: a layout of its warm read that holds its checkpoint's units.
const NO_UNITS: &str =
    "the report match lacks the units of a noted load's checkpoint under its layout";
/// What a note lacks when the judgment stops on it: the damage rows of its lies as the first damage rows behind
/// its `Activate` row.
const NO_LIE_ROWS: &str =
    "the report match lacks the damage rows of a noted load's lies behind its Activate row";

/// One load as [`activate`] noted it.
pub(super) struct Load {
    /// The tenure that loaded, and the cut its activation names.
    tenure: Tenure,
    cut: Option<CutId>,
    /// The index of the load's `Activate` row in the world's events when `activate` noted it.
    at: usize,
    /// The units of the damage rows `activate` wrote directly behind the `Activate` row, in row order, one for each
    /// read that lied to the tenure's bootstrap.
    lies: Vec<u32>,
    /// The device units the load read of the checkpoint its activation names: the units the checkpoint names in
    /// its slot under the layout of the warm read, and none where the attach began no warm read. `None` for a load
    /// that names no cut and for a checkpoint whose units that layout does not hold, on which the judgment stops.
    slot: Option<Range<u32>>,
    /// The units of `slot` of which the tenure's device delivered no read with success. A damage row on one names
    /// no unit that a check of the load read, so it is no failed unit.
    unread: Vec<u32>,
    /// Whether the load's count of failed units stands: its attach began no warm read, or the load ended with a
    /// verdict of its slot, open or refused as unloadable. A load that began a warm read and ended otherwise, as
    /// one stopped ahead of its slot's checks, counted no failed unit of the units it read, and the failed-units
    /// leg leaves it unjudged.
    staged: bool,
    /// The owner's recovery report at the activation, of which the legs read the warm report.
    report: crate::storage::RecoveryReport,
    /// The slots the load installed that an invalidation retired ahead of the look at the resident slots that
    /// wrote its `Restore` rows, each counted from its install on.
    retired: u64,
}

/// The device units `named` names in its slot under `layout`. `None` where the layout does not hold the slot, and
/// where the checkpoint names no unit or more units than a slot holds. A range that ends past the last unit a
/// `u32` names is `None` as well: a damage row names its unit in a `u32`, and no world of the harness holds a
/// device of that many units.
fn named_units(named: NamedCheckpoint, layout: &Layout) -> Option<Range<u32>> {
    if !(1..=layout.slot_units).contains(&named.units) {
        return None;
    }
    let first = u32::try_from(layout.prefix_unit(named.slot, 0)?).ok()?;
    Some(first..first.checked_add(named.units)?)
}

/// The units of `slot` of which the device delivered no read with success, by the commands and deliveries of a
/// tenure's device in `capture`: the device's evidence that no check of the load read them.
fn undelivered(capture: &[BoundaryEvent], slot: &Range<u32>) -> Vec<u32> {
    let mut commands: Vec<(u64, bool, Range<u64>)> = Vec::new();
    let mut arrived: Vec<Range<u64>> = Vec::new();
    for event in capture {
        match event {
            BoundaryEvent::Submitted {
                token,
                write,
                start,
                len,
                ..
            } => commands.push((*token, *write, *start..*start + u64::from(*len))),
            BoundaryEvent::Delivered {
                token,
                success: true,
            } => {
                // A token names its latest command: a write delivered under a token an earlier read held
                // delivers no read.
                let command = commands.iter().rev().find(|(of, ..)| of == token);
                let read = command.filter(|(_, write, _)| !write);
                arrived.extend(read.map(|(.., bytes)| bytes.clone()));
            }
            BoundaryEvent::Delivered { .. } => {}
        }
    }
    let unit = IO_UNIT as u64;
    let whole = |at: &u32| {
        let first = u64::from(*at) * unit;
        let covers = |bytes: &Range<u64>| bytes.start <= first && first + unit <= bytes.end;
        arrived.iter().any(covers)
    };
    slot.clone().filter(|at| !whole(at)).collect()
}

impl Load {
    /// The note of `serving`'s load, whose activation names `cut`, whose `Activate` row stands at index `at` of
    /// the world's events with one damage row for each unit of `lies` directly behind it, and of whose installed
    /// entries an invalidation retired `retired` ahead of the look at the resident slots. The checkpoint is the
    /// one the tenure's warm source carried, and the layout the one of the warm read the attach began.
    pub(super) fn noted(
        serving: &Serving<'_>,
        cut: Option<CutId>,
        (at, lies): (usize, &[u32]),
        retired: u64,
    ) -> Self {
        let loaded = serving.restores.filter(|_| cut.is_some());
        let fixture = crate::storage::warm_sim::layout();
        let slot = loaded.and_then(|named| match serving.owner.warm_layout() {
            // The harness writes its `Captured` rows under the fixture's layout, so a warm read under another
            // layout has no rows to be held to, and the judgment stops on its note.
            Some(layout) if layout != fixture => None,
            Some(layout) => named_units(named, &layout),
            // The attach began no warm read, so the load read no unit of the checkpoint.
            None => Some(0..0),
        });
        let capture = crate::net::adapters::boundary(&serving.control.capture());
        let unread = slot.as_ref().map(|units| undelivered(&capture, units));
        let outcome = serving.owner.volume_metadata_outcome();
        let ended = matches!(
            outcome,
            MetadataOutcome::Open | MetadataOutcome::Unloadable(_)
        );
        let staged = ended || serving.owner.warm_layout().is_none();
        Self {
            tenure: serving.tenure,
            cut,
            at,
            lies: lies.to_vec(),
            slot,
            unread: unread.unwrap_or_default(),
            staged,
            report: serving.owner.recovery_report(),
            retired,
        }
    }

    /// The cut of a load the legs judge and the index of its `Activate` row in `events`: a load whose activation
    /// names a cut, at the row of the noted index or, where a history moved it, at the one `Activate` row of the
    /// noted tenure and cut. `None` for a load that names no cut.
    ///
    /// # Panics
    ///
    /// With [`NO_ROW`] when no row of the noted tenure and cut stands at the noted index and `events` holds none
    /// or more than one elsewhere.
    fn judged(&self, events: &[Event]) -> Option<(CutId, usize)> {
        let cut = self.cut?;
        let own = |event: &Event| {
            matches!(
                event,
                Event::Activate { tenure, cut: named } if *tenure == self.tenure && *named == Some(cut)
            )
        };
        if events.get(self.at).is_some_and(own) {
            return Some((cut, self.at));
        }
        let rows = events.iter().enumerate().filter(|(_, event)| own(event));
        let rows: Vec<usize> = rows.map(|(at, _)| at).collect();
        let [at] = rows[..] else {
            let (tenure, noted) = (self.tenure, self.at);
            panic!("{NO_ROW}: {tenure:?} of {cut:?}, noted at index {noted}, stands at {rows:?}");
        };
        Some((cut, at))
    }

    /// The index of the load's `Activate` row in `events`, whether the load's report breaks the installed leg
    /// against `events`, and whether it breaks the failed-units leg. `None` for a load that names no cut.
    ///
    /// # Errors
    ///
    /// The failed-units leg's part is the sentence of what the leg lacks, as [`Load::damaged_units`] states it.
    ///
    /// # Panics
    ///
    /// As [`Load::judged`] states.
    fn broken(&self, events: &[Event]) -> Option<(usize, bool, Result<bool, String>)> {
        let (cut, at) = self.judged(events)?;
        let warm = self.report.warm;
        let restored = |event: &&Event| matches!(event, Event::Restore { tenure, .. } if *tenure == self.tenure);
        let restores = events.iter().filter(restored).count() as u64;
        let installed = warm.installed.checked_sub(self.retired) != Some(restores);
        let failed = u64::from(warm.failed_units);
        let held = |units: Option<(u64, u64)>| {
            units.is_some_and(|(counted, open)| !(counted..=counted + open).contains(&failed))
        };
        let failed_units = self.damaged_units(events, (cut, at)).map(held);
        Some((at, installed, failed_units))
    }

    /// The damaged units the failed-units leg holds the report to, for the load of `cut` whose `Activate` row
    /// stands at index `at` of `events`, as the module states them: the units the load read of its checkpoint that
    /// a damage row of the load names, on which the load's cut captured an entry and which no restore read whole
    /// since; and beside them the damaged units on which the cut captured no entry, which the report may count or
    /// leave out. `None` leaves the leg unjudged: a whole-volume damage row stands among the load's damage rows,
    /// or the load began a warm read and ended with no verdict of its slot.
    ///
    /// # Errors
    ///
    /// The sentence of what the leg lacks: [`NO_UNITS`] when the note names no range of units, [`NO_RECORD`] when
    /// `events` holds no cut record of `cut` ahead of the activation, or more than one, and a row the count reads
    /// stands where the window's readings differ, and [`NO_LIE_ROWS`] when the first damage
    /// rows behind the `Activate` row are not the damage rows of the noted lies.
    fn damaged_units(
        &self,
        events: &[Event],
        (cut, at): (CutId, usize),
    ) -> Result<Option<(u64, u64)>, String> {
        let tenure = self.tenure;
        if !self.staged {
            return Ok(None);
        }
        let Some(slot) = self.slot.as_ref() else {
            return Err(format!("{NO_UNITS}: {tenure:?} of {cut:?}"));
        };
        let ahead = &events[..at];
        let read = |unit: &u32| slot.contains(unit) && !self.unread.contains(unit);
        let counts = |event: &Event| match event {
            Event::VolumeLost => true,
            Event::Damaged { unit } => read(unit),
            _ => false,
        };
        // The window opens behind the cut record. With no record, or with more than one, it opens where every
        // reading of them agrees: no row that the count reads stands where the readings differ.
        let recorded = |event: &Event| matches!(event, Event::Cut { cut: of } if *of == cut);
        let records = ahead
            .iter()
            .enumerate()
            .filter(|(_, event)| recorded(event));
        let records: Vec<usize> = records.map(|(row, _)| row).collect();
        let (differ, record) = match records[..] {
            [] => (0..at, at),
            [one] => (one..one, one + 1),
            [first, .., last] => (first + 1..last, last + 1),
        };
        if events[differ].iter().any(counts) {
            return Err(format!("{NO_RECORD}: {tenure:?} of {cut:?}"));
        }
        // Each damaged unit the load read with the index of the last damage row that names it.
        let mut damaged = BTreeMap::new();
        for (row, event) in events.iter().enumerate().take(at).skip(record) {
            match event {
                Event::VolumeLost => return Ok(None),
                Event::Damaged { unit } if read(unit) => {
                    damaged.insert(*unit, row);
                }
                _ => {}
            }
        }
        // The rows of the tenure behind its `Activate` row and ahead of its first restore or read; the damage
        // rows among them open with the noted lies, which `activate` writes ahead of the tenure's restores.
        let behind = events.iter().enumerate().skip(at + 1);
        let behind = behind.take_while(|(_, event)| {
            let later = matches!(
                event,
                Event::Activate { .. } | Event::Restore { .. } | Event::Read { .. }
            );
            !later
        });
        let mut lied = behind.filter_map(|(row, event)| match event {
            Event::Damaged { unit } => Some((*unit, row)),
            _ => None,
        });
        // The units the load's own bootstrap was lied to about: the device delivered those reads, so each counts.
        let mut taken = Vec::new();
        for lie in &self.lies {
            match lied.next() {
                Some((unit, row)) if unit == *lie => {
                    if read(&unit) {
                        damaged.insert(unit, row);
                        taken.push(unit);
                    }
                }
                _ => {
                    let lies = &self.lies;
                    return Err(format!(
                        "{NO_LIE_ROWS}: {tenure:?} of {cut:?}, lied about {lies:?}"
                    ));
                }
            }
        }
        let entry = |unit: u32| {
            ahead.iter().any(|event| {
                matches!(
                    event,
                    Event::Captured { units: (row, _), cut: of, .. } if (*row, *of) == (unit, cut)
                )
            })
        };
        // The rows ahead of the activation of the tenure that wrote the `Restore` row at index `row`, and ahead
        // of the judged load's own: a restore reads what its cut captured before its tenure opened.
        let opened = |restorer: Tenure, row: usize| {
            let activated = |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == restorer);
            let own = events[..row].iter().rposition(activated);
            &events[..own.unwrap_or(row).min(at)]
        };
        let whole = |unit: u32, since: usize| {
            events.iter().enumerate().any(|(row, event)| match event {
                Event::Restore {
                    n,
                    label,
                    tenure,
                    cut: from,
                } => {
                    row > since
                        && (row < at || *tenure == self.tenure)
                        && captured_on(ahead, (*n, *label, cut), unit)
                        && captured_on(opened(*tenure, row), (*n, *label, *from), unit)
                }
                _ => false,
            })
        };
        let (mut counted, mut open) = (0, 0);
        for (&unit, &since) in &damaged {
            if !entry(unit) && !taken.contains(&unit) {
                open += 1;
            } else if !whole(unit, since) {
                counted += 1;
            }
        }
        Ok(Some((counted, open)))
    }
}

/// Whether a `Captured` row of `cut` names `unit` as the row unit of object `n` under `label`.
fn captured_on(events: &[Event], (n, label, cut): (u8, Label, CutId), unit: u32) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            Event::Captured { n: of, label: under, units: (row, _), cut: from }
                if (*of, *under, *from, *row) == (n, label, cut, unit)
        )
    })
}

/// A `Restart` violation of `rule` whose op is `at`, the index of a load's `Activate` row in the world's events.
/// The rule catalog of `net::world_tests::narrate::rules` holds each text a call passes.
fn violation(at: usize, rule: &'static str) -> Verdict {
    Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule,
    })
}

/// Judges each noted load of `loads` against `events`, the world's history rows, in the order `activate` noted
/// them.
///
/// # Errors
///
/// A `Restart` violation whose rule is the first leg that the first failing load breaks, [`INSTALLED`] ahead of
/// [`FAILED_UNITS`]. Its op is the index of that load's `Activate` row in `events`, which is no row number of the
/// oracle's history.
///
/// # Panics
///
/// When a noted load that names a cut lacks what the legs judge it by, with the sentence that names the lack:
/// [`NO_ROW`], which stops both legs, and [`NO_RECORD`], [`NO_UNITS`] or [`NO_LIE_ROWS`], which stop the
/// failed-units leg behind the installed leg's judgment of the same load. The judgment of such a history stops,
/// so no report passes behind a note the legs cannot judge.
pub(super) fn judge(events: &[Event], loads: &[Load]) -> Result<(), Verdict> {
    for load in loads {
        let Some((at, installed, failed_units)) = load.broken(events) else {
            continue;
        };
        if installed {
            return Err(violation(at, INSTALLED));
        }
        match failed_units {
            Ok(true) => return Err(violation(at, FAILED_UNITS)),
            Ok(false) => {}
            Err(lack) => panic!("{lack}"),
        }
    }
    Ok(())
}

/// The row-unit arms of the injected-damage history under the reader's `plant`: tenure A's cut of 50 objects, the
/// unit of the last object's row flipped on the media with its damage row, and C's takeover, warm load and read of
/// every object ([`taken_over_under_lies`], with no lie listed). Returns the world, the load's outcome and the
/// objects with a row on the damaged unit.
fn lost_row_unit(plant: Option<Plant>) -> (World, MetadataOutcome, Vec<u8>) {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    let lost = world.on_unit(row);
    world.corrupt(row);
    let (outcome, ..) = taken_over_under_lies(&mut world, plant, None, "the row-unit arm");
    (world, outcome, lost)
}

/// A note built by hand: `tenure`'s load of [`CUT`] whose `Activate` row stands at index `at`, over a checkpoint
/// of the device units 9 to 11, with a report that counts no install and no failed unit.
fn note(tenure: Tenure, at: usize) -> Load {
    Load {
        tenure,
        cut: Some(CUT),
        at,
        lies: Vec::new(),
        slot: Some(9..12),
        unread: Vec::new(),
        staged: true,
        report: Default::default(),
        retired: 0,
    }
}

/// The rule of each leg the one load of `world` breaks, the installed leg first; none for an unjudged load.
///
/// # Panics
///
/// With the sentence of what the failed-units leg lacks, where it lacks it.
fn broken(world: &World) -> Vec<&'static str> {
    assert_eq!(world.loads.len(), 1, "the loads of the history");
    let judged = world.loads[0].broken(&world.events);
    let legs = judged.map_or([false; 2], |(_, installed, failed_units)| {
        [
            installed,
            failed_units.unwrap_or_else(|lack| panic!("{lack}")),
        ]
    });
    let rules = [INSTALLED, FAILED_UNITS].into_iter().zip(legs);
    rules
        .filter_map(|(rule, broken)| broken.then_some(rule))
        .collect()
}

/// A load's report is held to the history by a leg for each figure, on the lost arm of the injected-damage history
/// with a row-unit fault: C's load loses the nine objects with a row on the damaged unit and restores the other 41.
///
/// - The true report, 41 installed and one failed unit, passes both legs, and the history passes the oracle with
///   the nine lost members excused. The rule catalog lists each leg's rule under the scope `oracle` and no other.
/// - With `installed` raised or lowered by one over the same rows, or counted as none, the history fails by the
///   installed leg and the failed-units leg passes. One slot retired ahead of the look at the resident slots
///   accounts for one install more than the rows, and not for the rows' own count; a retired count above every
///   install fails the leg and does not wrap.
/// - With `failed_units` raised or lowered by one over the same rows, the history fails by the failed-units leg
///   and the installed leg passes.
/// - Under the reader that refuses the whole slot on a damaged unit, the load is refused and the history fails by
///   the oracle's retention rule, ahead of the legs. The legs alone pass the refused load, which reads no `Restore`
///   row against 0 installed and counts the damaged unit failed. With no install counted, its report with no
///   failed unit fails by the failed-units leg alone, and with `installed` raised by one it fails by the installed
///   leg.
///
/// The repaired arm, in which a restore of the damaged unit's rows retires its damage row against 0 failed units,
/// is `injected_damage_loses_exactly_its_damage_set_and_a_repeated_landing_repairs_it`, which `World::judged`
/// judges with the legs.
#[test]
fn a_wrong_figure_of_a_loads_report_over_a_right_set_fails_by_the_leg_that_names_it() {
    let installed = "a load's installed count differs from the restores of its tenure";
    let failed_units = "a load's failed units differ from the damaged units of its slot";
    for rule in [installed, failed_units] {
        let scoped = crate::net::world_tests::narrate::rules::scoped();
        let scopes = scoped.filter_map(|(scope, text)| (text == rule).then_some(scope));
        let scopes: Vec<&str> = scopes.collect();
        assert_eq!(scopes, ["oracle"], "the catalog's scope of {rule}");
    }
    let (mut world, outcome, mut lost) = lost_row_unit(None);
    assert_eq!(outcome, MetadataOutcome::Open);
    lost.sort_unstable();
    let kept: Vec<u8> = (1..=50).filter(|n| !lost.contains(n)).collect();
    assert_eq!(
        (lost.len(), world.restored()),
        (9, kept),
        "the load loses the rows of the damaged unit alone"
    );
    assert_eq!(broken(&world), [""; 0], "the true report");
    let warm = world.loads[0].report.warm;
    assert_eq!(
        (warm.installed, warm.failed_units),
        (41, 1),
        "the true report"
    );
    let units = Some(9..12);
    assert_eq!(world.loads[0].slot, units, "the checkpoint's three units");
    let account = account(world.judged());
    let mut excused: Vec<u8> = account.excused.iter().map(|(key, _)| key.0).collect();
    excused.sort_unstable();
    assert_eq!((account.members, account.served, excused), (50, 41, lost));

    world.loads[0].report.warm.installed += 1;
    assert_eq!(broken(&world), [installed], "installed raised by one");
    assert_eq!(violated(world.judged()), (Obligation::Restart, installed));
    world.loads[0].retired = 1;
    assert_eq!(
        broken(&world),
        [""; 0],
        "one install retired ahead of the look"
    );
    world.loads[0].report.warm.installed = 41;
    assert_eq!(
        broken(&world),
        [installed],
        "a retired slot never installed"
    );
    world.loads[0].retired = 0;
    world.loads[0].report.warm.installed = 40;
    assert_eq!(broken(&world), [installed], "installed lowered by one");
    world.loads[0].report.warm.installed = 0;
    assert_eq!(broken(&world), [installed], "no install counted");
    world.loads[0].retired = u64::MAX;
    assert_eq!(
        broken(&world),
        [installed],
        "more slots retired than installed"
    );
    world.loads[0].retired = 0;
    world.loads[0].report.warm = warm;
    world.loads[0].report.warm.failed_units += 1;
    assert_eq!(broken(&world), [failed_units], "failed_units raised by one");
    assert_eq!(
        violated(world.judged()),
        (Obligation::Restart, failed_units)
    );
    world.loads[0].report.warm.failed_units = 0;
    assert_eq!(
        broken(&world),
        [failed_units],
        "failed_units lowered by one"
    );

    let (mut refused, outcome, _) = lost_row_unit(Some(Plant::AllOrNothing));
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(outcome, stale, "the control reader refuses the load");
    assert_eq!(
        refused.restored(),
        [0; 0],
        "a refused load restores nothing"
    );
    let counted = refused.loads[0].report.warm;
    assert_eq!(
        (counted.installed, counted.failed_units),
        (0, 1),
        "a refused load installs nothing and counts the damaged unit"
    );
    assert_eq!(broken(&refused), [""; 0], "the refused load");
    refused.loads[0].report.warm.failed_units = 0;
    assert_eq!(
        broken(&refused),
        [failed_units],
        "a refused load that counts no failed unit"
    );
    refused.loads[0].report.warm = counted;
    refused.loads[0].report.warm.installed += 1;
    assert_eq!(
        broken(&refused),
        [installed],
        "a refused load that counts one"
    );
    let retention = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(refused.judged()), (Obligation::Restart, retention));
}

/// A leg judges no load whose rows give it no ground, and the judgment stops on a note it cannot judge, on the
/// history of the lost arm with both figures of the report raised by one, which breaks both legs: `judge` names
/// the installed leg, the first, at the load's `Activate` row, and names it at the row's new index when an
/// unrelated row ahead of it moved it. A whole-volume damage row in the place of the unit's damage row leaves the
/// failed-units leg unjudged, and the installed leg still fails.
///
/// The judgment stops with the sentence that names what the note lacks: a note that names no unit of its
/// checkpoint, through `judge` and through `World::judged`, behind the installed leg, which still fails a raised
/// install count of that note; another cut's record in the place of the record of the
/// load's cut, with or without a record of the load's cut behind the activation; and an `Activate` row rewritten
/// to name another cut or another tenure, which leaves the note no row.
#[test]
fn a_leg_judges_no_load_whose_rows_give_it_no_ground() {
    let (mut world, ..) = lost_row_unit(None);
    world.loads[0].report.warm.installed += 1;
    world.loads[0].report.warm.failed_units += 1;
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "both figures");
    let row = |world: &World, of: fn(&Event) -> bool| {
        let at = world.events.iter().position(of);
        at.expect("a row of the kind")
    };
    let activation = row(&world, |event| matches!(event, Event::Activate { .. }));
    let first_leg = |at: usize| {
        Err(Verdict::Violation(Violation {
            obligation: Obligation::Restart,
            op: OpId(at as u32),
            rule: INSTALLED,
        }))
    };
    assert_eq!(judge(&world.events, &world.loads), first_leg(activation));
    let other = CutId(CUT.0 + 1);
    world.events.insert(0, Event::Cut { cut: other });
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "a moved row");
    let moved = first_leg(activation + 1);
    assert_eq!(judge(&world.events, &world.loads), moved, "a moved row");
    world.events.remove(0);
    let damage = row(&world, |event| matches!(event, Event::Damaged { .. }));
    let unit = std::mem::replace(&mut world.events[damage], Event::VolumeLost);
    assert_eq!(broken(&world), [INSTALLED], "a whole-volume damage row");
    world.events[damage] = unit;

    let stopped = |world: &World, lack: &str, name: &str| {
        let stop = refusal(|| {
            let _ = judge(&world.events, &world.loads);
        });
        assert!(stop.starts_with(lack), "{name}: {stop}");
    };
    let slot = world.loads[0].slot.take();
    let ahead = first_leg(activation);
    assert_eq!(
        judge(&world.events, &world.loads),
        ahead,
        "the installed leg ahead of a stop"
    );
    world.loads[0].report.warm.installed -= 1;
    stopped(&world, NO_UNITS, "no unit of the checkpoint");
    let whole = refusal(|| {
        let _ = world.judged();
    });
    assert!(whole.starts_with(NO_UNITS), "World::judged: {whole}");
    world.loads[0].slot = slot;
    let record = row(&world, |event| matches!(event, Event::Cut { .. }));
    let cut = std::mem::replace(&mut world.events[record], Event::Cut { cut: other });
    stopped(&world, NO_RECORD, "no record of the load's cut");
    world.events.push(Event::Cut { cut: CUT });
    stopped(&world, NO_RECORD, "a record behind the activation");
    world.events.pop();
    world.events[record] = cut;
    assert_eq!(broken(&world), [FAILED_UNITS], "the rows again");
    world.events.insert(0, Event::Cut { cut: CUT });
    assert_eq!(broken(&world), [FAILED_UNITS], "a second record");
    world.events.insert(1, Event::VolumeLost);
    stopped(&world, NO_RECORD, "a whole-volume row between two records");
    world.events.drain(..2);
    let tenure = world.loads[0].tenure;
    let rewritten = [(tenure, Some(other)), (Tenure { g: 3, a: 14 }, Some(CUT))];
    for (tenure, cut) in rewritten {
        world.events[activation] = Event::Activate { tenure, cut };
        stopped(&world, NO_ROW, &format!("{tenure:?} of {cut:?}"));
    }
}

/// `judge` judges each noted load and names the first one that fails by the index of its `Activate` row, over rows
/// built by hand: two tenures that each activate the cut and restore one entry. A report of one install for each
/// passes; two installs in the second load's report fail at its row; two in both fail at the first load's row; and
/// one failed unit in the first load's report, with no damage row, fails at that load's row by the failed-units
/// leg, ahead of the second load's installs. A note whose `Activate` row stands off the noted index is judged where
/// the row stands, and with two rows of its tenure and cut it is judged at the noted index. With two such rows and
/// neither at the noted index, and with no row of its tenure, the judgment stops for want of the note's one row. A
/// load that names no cut is left unjudged whatever its report counts.
#[test]
fn the_judge_names_the_first_failing_load_by_its_activation_row() {
    let [earlier, later] = [10, 12].map(|a| Tenure { g: 3, a });
    let cut = Some(CUT);
    let activate = |tenure| Event::Activate { tenure, cut };
    let restore = |tenure| Event::Restore {
        n: 1,
        label: first(1),
        tenure,
        cut: CUT,
    };
    let events = [
        Event::Cut { cut: CUT },
        activate(earlier),
        restore(earlier),
        activate(later),
        restore(later),
    ];
    let judged = |installed: [u64; 2]| {
        let mut loads = [note(earlier, 1), note(later, 3)];
        for (load, count) in loads.iter_mut().zip(installed) {
            load.report.warm.installed = count;
        }
        judge(&events, &loads)
    };
    let failed = |at, rule| {
        Err(Verdict::Violation(Violation {
            obligation: Obligation::Restart,
            op: OpId(at),
            rule,
        }))
    };
    assert_eq!(judged([1, 1]), Ok(()), "one restore for each install");
    assert_eq!(judged([1, 2]), failed(3, INSTALLED), "the second load");
    assert_eq!(
        judged([2, 2]),
        failed(1, INSTALLED),
        "the first of two failing loads"
    );
    let mut loads = [note(earlier, 1), note(later, 3)];
    loads[0].report.warm.installed = 1;
    loads[0].report.warm.failed_units = 1;
    loads[1].report.warm.installed = 2;
    assert_eq!(
        judge(&events, &loads),
        failed(1, FAILED_UNITS),
        "the first load's failed units ahead of the second load's installs"
    );
    let mut loads = [note(earlier, 1), note(later, 3)];
    loads[0].retired = u64::MAX;
    loads[1].report.warm.installed = 1;
    assert_eq!(
        judge(&events, &loads),
        failed(1, INSTALLED),
        "one restore against no install and every slot retired"
    );
    let events = [Event::Cut { cut: CUT }, activate(earlier)];
    let off = |at| {
        let mut moved = note(earlier, at);
        moved.report.warm.installed = 5;
        [moved]
    };
    assert_eq!(
        judge(&events, &off(0)),
        failed(1, INSTALLED),
        "a row off the noted index is judged where it stands"
    );
    let events = [
        Event::Cut { cut: CUT },
        activate(earlier),
        activate(earlier),
        activate(later),
    ];
    assert_eq!(
        judge(&events, &off(2)),
        failed(2, INSTALLED),
        "the row at the noted index, of two"
    );
    for (name, events, at) in [
        ("two rows off the noted index", &events[..], 3),
        ("no row of the noted tenure", &events[3..], 0),
    ] {
        let stop = refusal(|| {
            let _ = judge(events, &off(at));
        });
        assert!(stop.starts_with(NO_ROW), "{name}: {stop}");
    }
    let events = [Event::Activate {
        tenure: earlier,
        cut: None,
    }];
    let mut cold = note(earlier, 0);
    (cold.cut, cold.report.warm.installed) = (None, 5);
    assert_eq!(judge(&events, &[cold]), Ok(()), "a load that names no cut");
}

/// A history that the ownership monitor fails returns the monitor's verdict ahead of a broken leg, on the control
/// of the deposed fill with no fence: the legs pass the true reports and alone fail C's load, whose report is
/// raised by one install, at C's `Activate` row, and `World::judged` returns the monitor's rule.
#[test]
fn a_history_the_ownership_monitor_fails_returns_its_verdict_ahead_of_a_broken_leg() {
    let (mut world, ..) = deposed_fill(false);
    let units = Some(9..11);
    assert_eq!(world.loads[0].slot, units, "a checkpoint of four entries");
    assert_eq!(
        judge(&world.events, &world.loads),
        Ok(()),
        "the true reports"
    );
    world.loads[0].report.warm.installed += 1;
    let activated = |event: &Event| matches!(event, Event::Activate { .. });
    let at = world.events.iter().position(activated).expect("C's row");
    let legs = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: INSTALLED,
    });
    assert_eq!(judge(&world.events, &world.loads), Err(legs), "C's load");
    let fence =
        "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    assert_eq!(violated(world.judged()), (Obligation::Restart, fence));
}

/// The failed-units leg counts the units of the checkpoint that the load's damage rows name, and stops counting a
/// unit on the oracle's witness for row-unit damage, over rows built by hand. The checkpoint names the device units
/// 9 to 11. The load's cut captured object 1's first label on unit 10 and its second label on unit 11, a second
/// cut captured the first label on unit 11, and a third captured it on unit 10. Each row of the table gives the
/// rows ahead of the cut record, between it and the `Activate` row, and behind that row; the `Captured` rows stand
/// ahead of them all, so the first of the rows between stands directly behind the cut record.
///
/// A damage row counts where it stands between the cut record and the `Activate` row and names a unit of the
/// checkpoint on which the load's cut captured an entry, once for each unit; the checkpoint's first unit, on which
/// the cut captured none, is counted apart as a unit the report may count or leave out; a whole-volume row
/// outside those rows changes nothing.
/// A restore shows the unit read whole when it is a restore of object 1's first label, which the load's cut
/// captured on the unit, from a cut that captured it there as well, the load's own or the third, behind the unit's
/// last damage row and either ahead of the activation or in the load's tenure. A `Captured` row behind the
/// activation shows nothing, for the load's cut and for the restore's, and neither does one behind the activation
/// of an earlier tenure that restored. The first damage rows behind the `Activate` row
/// are the load's where they are the damage rows of the noted lies, as many as the note counts and in its order,
/// with a row of another kind passed over;
/// where they are other damage rows, the judgment stops for want of them.
#[test]
fn a_damaged_unit_stops_counting_only_behind_a_restore_that_read_it_whole() {
    let [earlier, tenure, later] = [10, 12, 14].map(|a| Tenure { g: 3, a });
    let (unit, elsewhere) = (10, 11);
    let [other, third, fourth] = [1, 2, 3].map(|n| CutId(CUT.0 + n));
    let captured = |label, row, cut| Event::Captured {
        n: 1,
        label,
        units: (row, 40),
        cut,
    };
    let restore = |n, label, tenure, cut| Event::Restore {
        n,
        label,
        tenure,
        cut,
    };
    let damaged = |unit| Event::Damaged { unit };
    let counted = |[before, ahead, behind]: [Vec<Event>; 3], lies: &[u32]| {
        let mut events = vec![
            captured(first(1), unit, CUT),
            captured(SECOND, elsewhere, CUT),
            captured(first(1), elsewhere, other),
            captured(first(1), unit, third),
        ];
        events.extend(before);
        events.push(Event::Cut { cut: CUT });
        events.extend(ahead);
        let load = Load {
            lies: lies.to_vec(),
            ..note(tenure, events.len())
        };
        events.push(Event::Activate {
            tenure,
            cut: Some(CUT),
        });
        events.extend(behind);
        let units = load.damaged_units(&events, (CUT, load.at));
        units.unwrap_or_else(|lack| panic!("{lack}"))
    };
    let behind = |units: &[u32]| {
        let rows = units.iter().map(|&unit| damaged(unit));
        [vec![], vec![], rows.collect()]
    };
    let lies = [
        ("the first of two rows", &[10, 12][..], &[10][..], (1, 0)),
        (
            "a first unit off the slot",
            &[12, 10][..],
            &[12][..],
            (0, 0),
        ),
        (
            "two lie rows of three",
            &[10, 11, 9][..],
            &[10, 11][..],
            (2, 0),
        ),
        ("three lie rows", &[10, 11, 9][..], &[10, 11, 9][..], (3, 0)),
        ("a lied unit of no entry", &[9][..], &[9][..], (1, 0)),
    ];
    for (name, rows, noted, units) in lies {
        assert_eq!(counted(behind(rows), noted), Some(units), "{name}");
    }
    let other_rows: [(&str, &[u32], &[u32]); 3] = [
        ("another unit's row behind the activation", &[10], &[11]),
        ("fewer rows than lies", &[10], &[10, 11]),
        ("the lie rows in another order", &[11, 10], &[10, 11]),
    ];
    for (name, rows, noted) in other_rows {
        let stop = refusal(|| {
            counted(behind(rows), noted);
        });
        assert!(stop.starts_with(NO_LIE_ROWS), "{name}: {stop}");
    }
    let passed_over = vec![Event::Cut { cut: other }, damaged(unit)];
    assert_eq!(
        counted([vec![], vec![], passed_over], &[unit]),
        Some((1, 0)),
        "a row of another kind ahead of the lie row"
    );
    let restored = vec![restore(1, SECOND, tenure, CUT), damaged(unit)];
    let stop = refusal(|| {
        counted([vec![], vec![], restored], &[unit]);
    });
    let behind_restores = "a damage row behind the tenure's restores";
    assert!(stop.starts_with(NO_LIE_ROWS), "{behind_restores}: {stop}");
    let first_unit = [vec![], vec![damaged(9), damaged(unit)], vec![]];
    assert_eq!(
        counted(first_unit, &[]),
        Some((1, 1)),
        "the checkpoint's first unit holds no entry"
    );
    let elsewhere_cut = [vec![captured(SECOND, 9, other)], vec![damaged(9)], vec![]];
    assert_eq!(
        counted(elsewhere_cut, &[]),
        Some((0, 1)),
        "an entry of another cut alone on the unit"
    );
    let captured_later = [vec![], vec![damaged(9)], vec![captured(SECOND, 9, CUT)]];
    assert_eq!(
        counted(captured_later, &[]),
        Some((0, 1)),
        "an entry the load's cut captured behind the activation"
    );
    let whole = || restore(1, first(1), earlier, CUT);
    let own = |label, cut| vec![restore(1, label, tenure, cut)];
    let hit = || vec![damaged(unit)];
    let table = [
        ("no restore", [vec![], hit(), vec![]], 1),
        ("ahead of the cut record", [hit(), vec![], vec![]], 0),
        ("behind the activation", [vec![], vec![], hit()], 0),
        (
            "a whole-volume row ahead of the cut record",
            [vec![Event::VolumeLost], hit(), vec![]],
            1,
        ),
        (
            "a whole-volume row behind the activation",
            [vec![], hit(), vec![Event::VolumeLost]],
            1,
        ),
        (
            "a unit outside the checkpoint",
            [vec![], vec![damaged(12)], vec![]],
            0,
        ),
        (
            "two damage rows of one unit",
            [vec![], vec![damaged(unit), damaged(unit)], vec![]],
            1,
        ),
        (
            "two damaged units",
            [vec![], vec![damaged(unit), damaged(elsewhere)], vec![]],
            2,
        ),
        (
            "the load's own restore",
            [vec![], hit(), own(first(1), CUT)],
            0,
        ),
        (
            "an earlier tenure's restore behind the damage row",
            [vec![], vec![damaged(unit), whole()], vec![]],
            0,
        ),
        (
            "a restore ahead of the damage row",
            [vec![], vec![whole(), damaged(unit)], vec![]],
            1,
        ),
        (
            "a restore ahead of the unit's second damage row",
            [vec![], vec![damaged(unit), whole(), damaged(unit)], vec![]],
            1,
        ),
        (
            "a restore between the damage rows of two units",
            [
                vec![],
                vec![damaged(unit), whole(), damaged(elsewhere)],
                vec![],
            ],
            1,
        ),
        (
            "an earlier tenure's restore behind the activation",
            [vec![], hit(), vec![whole()]],
            1,
        ),
        (
            "a later tenure's restore",
            [vec![], hit(), vec![restore(1, first(1), later, CUT)]],
            1,
        ),
        (
            "a restore of the label captured on another unit",
            [vec![], hit(), own(SECOND, CUT)],
            1,
        ),
        (
            "a restore from the cut that captured on another unit",
            [vec![], hit(), own(first(1), other)],
            1,
        ),
        (
            "an earlier tenure's restore from a third cut that captured on the unit as well",
            [
                vec![],
                vec![damaged(unit), restore(1, first(1), earlier, third)],
                vec![],
            ],
            0,
        ),
        (
            "a restore of an entry the load's cut captured on another unit",
            [vec![], vec![damaged(elsewhere)], own(first(1), other)],
            1,
        ),
        (
            "a captured row of the load's cut behind the activation",
            [
                vec![],
                vec![damaged(elsewhere)],
                vec![
                    restore(1, first(1), tenure, CUT),
                    captured(first(1), elsewhere, CUT),
                ],
            ],
            1,
        ),
        (
            "a captured row of the restore's cut behind the activation",
            [
                vec![],
                hit(),
                vec![
                    restore(1, first(1), tenure, fourth),
                    captured(first(1), unit, fourth),
                ],
            ],
            1,
        ),
        (
            "a captured row behind the activation of the earlier tenure that restored",
            [
                vec![],
                vec![
                    damaged(unit),
                    Event::Activate {
                        tenure: earlier,
                        cut: Some(fourth),
                    },
                    captured(first(1), unit, fourth),
                    restore(1, first(1), earlier, fourth),
                ],
                vec![],
            ],
            1,
        ),
        (
            "a unit below the checkpoint",
            [vec![], vec![damaged(8)], vec![]],
            0,
        ),
        (
            "a restore of another object under that label",
            [vec![], hit(), vec![restore(2, first(1), tenure, CUT)]],
            1,
        ),
    ];
    for (name, rows, units) in table {
        assert_eq!(counted(rows, &[]), Some((units, 0)), "{name}");
    }
}

/// A checkpoint names units of its own slot alone. Under the fixture's layout slot 0 starts at device unit 9 and
/// each further slot one slot's width on, and under a layout of wider slots each slot starts where that layout
/// places it. A checkpoint of one unit and one of a whole slot name their units; a checkpoint of no unit, one of
/// more units than a slot holds and one in a slot past the layout name no range, so the failed-units leg judges no
/// load against the units of a neighbouring slot.
#[test]
fn a_checkpoint_names_units_of_its_own_slot_alone() {
    let fixture = crate::storage::warm_sim::layout();
    let wider = Layout {
        slot_units: fixture.slot_units + 1,
        ..fixture
    };
    let named = |slot, units| NamedCheckpoint {
        slot,
        session: 1,
        capture: 1,
        units,
    };
    for layout in [fixture, wider] {
        let width = layout.slot_units;
        for slot in 0..layout.slots {
            let start = 9 + slot * width;
            let units = |units| named_units(named(slot, units), &layout);
            assert_eq!(units(1), Some(start..start + 1), "slot {slot}");
            assert_eq!(units(width), Some(start..start + width), "slot {slot}");
            assert_eq!(units(0), None, "no unit in slot {slot}");
            assert_eq!(units(width + 1), None, "past slot {slot}");
        }
        let past = named_units(named(layout.slots, 1), &layout);
        assert_eq!(past, None, "a slot past the layout");
    }
}

/// A load that began no warm read read no unit of its checkpoint, so the failed-units leg holds its report to no
/// failed unit, on the row-unit arm over media of an earlier build's format: C's warm attach is refused at its root
/// probes, ahead of any read of the slot, and its activation names the cut. The damage row of the flipped row unit
/// names no unit that load read: the true report, which counts no failed unit, passes both legs, and a report of
/// one failed unit fails by the failed-units leg.
#[test]
fn a_load_that_began_no_warm_read_reports_no_failed_unit() {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    world.corrupt(row);
    fleet::earlier_format(&world.a.media, false);
    let (outcome, ..) = taken_over_under_lies(&mut world, None, None, "the root-probe arm");
    let refused = matches!(outcome, MetadataOutcome::ForeignFormat { .. });
    assert!(refused, "{outcome:?}");
    let load = &world.loads[0];
    assert_eq!(
        (load.cut, load.slot.clone(), load.report.warm.failed_units),
        (Some(CUT), Some(0..0), 0),
        "the load names the cut, read no unit and counts no failed unit"
    );
    assert_eq!(broken(&world), [""; 0], "the true report");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(
        broken(&world),
        [FAILED_UNITS],
        "a failed unit of a slot the load never read"
    );
}

/// The failed-units leg judges a live load whose bootstrap took a lie, on the unit arm of the lying-read history
/// under its first pinned root. The note holds the lied unit, whose damage row `activate` wrote directly behind the
/// `Activate` row, and the true report, one failed unit, passes `World::judged`. With no failed unit counted,
/// `World::judged` returns the failed-units leg's rule at the load's row, and returns it as well with a row of
/// another kind between the `Activate` row and the lie's damage row. With a damage row of another unit ahead of
/// the lie's, the first damage rows behind the activation are not the ones `activate` wrote, and the judgment
/// stops for want of them.
#[test]
fn a_lied_unit_of_a_live_load_fails_a_report_that_counts_none() {
    let drawn = Drawn::of(LYING_ROOTS[0]);
    let (mut world, _) = suffixed_of(drawn.count, 1, Suffix::Certified, Chain::Short);
    let unit = row_unit(world.a.named, 0) - 1 + drawn.data;
    let copy = world.lie_about_unit(unit, drawn.byte);
    let (outcome, ..) = taken_over_under_lies(&mut world, None, Some(copy), "the lied unit");
    assert_eq!(outcome, MetadataOutcome::Open);
    let (lies, failed) = (
        &world.loads[0].lies,
        world.loads[0].report.warm.failed_units,
    );
    assert_eq!((lies.as_slice(), failed), (&[unit][..], 1), "the lied unit");
    assert!(world.judged().is_ok(), "the true report");
    world.loads[0].report.warm.failed_units = 0;
    let c = world.loads[0].tenure;
    let activated = |event: &Event| matches!(event, Event::Activate { tenure, .. } if *tenure == c);
    let at = world.events.iter().position(activated).expect("C's row");
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: FAILED_UNITS,
    });
    assert_eq!(world.judged().expect_err("no failed unit counted"), leg);
    let other = CutId(CUT.0 + 1);
    world.events.insert(0, Event::Cut { cut: other });
    let moved = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32 + 1),
        rule: FAILED_UNITS,
    });
    let lie_behind = judge(&world.events, &world.loads);
    assert_eq!(lie_behind, Err(moved), "the lie row behind a moved row");
    world.events.remove(0);
    world.events.insert(at + 1, Event::Cut { cut: other });
    let passed_over = judge(&world.events, &world.loads);
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: FAILED_UNITS,
    });
    assert_eq!(
        passed_over,
        Err(leg),
        "a row of another kind ahead of the lie row"
    );
    world.events[at + 1] = Event::Damaged { unit: unit + 1 };
    let stop = refusal(|| {
        let _ = judge(&world.events, &world.loads);
    });
    assert!(stop.starts_with(NO_LIE_ROWS), "{stop}");
}

/// `activate` notes every load of a history and `World::judged` judges each, on the deposed fill under the fence,
/// in which C's load and D's each activate the cut: the notes are the two activations in their order, the history
/// passes, and with D's report raised by one install `World::judged` returns the installed leg's rule at D's
/// `Activate` row.
#[test]
fn a_later_load_of_a_history_is_noted_and_fails_at_its_own_row() {
    let (mut world, ..) = deposed_fill(true);
    let activations = world.events.iter().enumerate();
    let activations = activations.filter_map(|(at, event)| match event {
        Event::Activate { tenure, cut } => Some((at, *tenure, *cut)),
        _ => None,
    });
    let activations: Vec<(usize, Tenure, Option<CutId>)> = activations.collect();
    let noted = world
        .loads
        .iter()
        .map(|load| (load.at, load.tenure, load.cut));
    assert_eq!(
        noted.collect::<Vec<_>>(),
        activations,
        "a note for each load"
    );
    let cut = Some(CUT);
    let [(_, c, _), (at, d, _)] = activations[..] else {
        panic!("two activations: {activations:?}");
    };
    assert_ne!(c, d, "two tenures");
    assert!(world.judged().is_ok(), "the true reports");
    world.loads[1].report.warm.installed += 1;
    let leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(at as u32),
        rule: INSTALLED,
    });
    assert_eq!(world.loads[1].cut, cut, "D's load names the cut");
    assert_eq!(world.judged().expect_err("D's raised report"), leg);
}

/// The failed-units leg holds a report within the bound the rows leave open and counts no unit the load never
/// read, over rows built by hand and on one history. With one damaged unit that holds an entry of the cut, the
/// report must count one failed unit; where the tenure's device delivered no read of that unit with success, the
/// report must count none, whatever unread units it counts itself. A damaged unit on which the cut captured no
/// entry may be counted or left out, and a second failed unit is one too many. The units a device delivered no
/// read of are those no successful read covers whole: a read that ended in an error, a write, a write delivered
/// under the token of that failed read, and a read of a neighbouring unit deliver none.
///
/// On the history, the first unit of the seeded checkpoint is flipped and landed again before C's takeover: the
/// load reads the repaired unit, restores every object and counts no failed unit, and `World::judged` passes; a
/// report of one failed unit passes the legs as well, and one of two fails by the failed-units leg.
#[test]
fn a_report_is_held_within_the_bounds_the_rows_leave_open() {
    let tenure = Tenure { g: 3, a: 12 };
    let rows = |unit| {
        [
            Event::Captured {
                n: 1,
                label: first(1),
                units: (10, 40),
                cut: CUT,
            },
            Event::Cut { cut: CUT },
            Event::Damaged { unit },
            Event::Activate {
                tenure,
                cut: Some(CUT),
            },
        ]
    };
    let failed_leg = |unit, unread: &[u32], (failed_units, unread_units)| {
        let mut load = note(tenure, 3);
        load.unread = unread.to_vec();
        let warm = &mut load.report.warm;
        (warm.failed_units, warm.unread_units) = (failed_units, unread_units);
        let (_, installed, failed_units) = load.broken(&rows(unit)).expect("a judged load");
        [installed, failed_units.expect("the leg's rows")]
    };
    let (read, unread): (&[u32], &[u32]) = (&[], &[10]);
    let table = [
        (10, read, (1, 0), false),
        (10, read, (0, 0), true),
        (10, read, (2, 0), true),
        (10, read, (0, 1), true),
        (10, unread, (0, 1), false),
        (10, unread, (0, 0), false),
        (10, unread, (1, 0), true),
        (9, read, (0, 0), false),
        (9, read, (1, 0), false),
        (9, read, (2, 0), true),
    ];
    for (unit, unread, counts, broken) in table {
        let legs = failed_leg(unit, unread, counts);
        assert_eq!(legs, [false, broken], "unit {unit}, {unread:?}: {counts:?}");
    }
    let mut stopped = note(tenure, 3);
    (stopped.staged, stopped.report.warm.failed_units) = (false, 5);
    let unjudged = stopped.broken(&rows(10)).map(|(_, _, leg)| leg);
    assert_eq!(
        unjudged,
        Some(Ok(false)),
        "a load with no verdict of its slot"
    );
    let unrecorded = [Event::Activate {
        tenure,
        cut: Some(CUT),
    }];
    let mut bare = note(tenure, 0);
    bare.report.warm.failed_units = 1;
    let counted = bare.broken(&unrecorded).map(|(_, _, leg)| leg);
    assert_eq!(counted, Some(Ok(true)), "no record and no damage row");

    let unit = IO_UNIT as u64;
    let submitted = |token, at: u64, units: u32| BoundaryEvent::Submitted {
        token,
        write: false,
        start: at * unit,
        len: units * IO_UNIT as u32,
        ordinal: token,
    };
    let wrote = BoundaryEvent::Submitted {
        token: 4,
        write: true,
        start: 11 * unit,
        len: IO_UNIT as u32,
        ordinal: 4,
    };
    let delivered = |token, success| BoundaryEvent::Delivered { token, success };
    let reused = BoundaryEvent::Submitted {
        token: 2,
        write: true,
        start: 10 * unit,
        len: IO_UNIT as u32,
        ordinal: 5,
    };
    let capture = [
        submitted(1, 9, 1),
        delivered(1, true),
        submitted(2, 10, 1),
        delivered(2, false),
        reused,
        delivered(2, true),
        submitted(3, 12, 2),
        delivered(3, true),
        wrote,
        delivered(4, true),
    ];
    assert_eq!(undelivered(&capture, &(9..14)), [10, 11], "9 to 13");
    assert_eq!(undelivered(&capture[..1], &(9..10)), [9], "no delivery");

    let mut world = World::new(50, false);
    let header = row_unit(world.a.named, 0) - 1;
    world.corrupt(header);
    assert!(world.land_again(header) > 0, "A wrote the first unit");
    let (outcome, ..) = taken_over_under_lies(&mut world, None, None, "the repaired unit");
    assert_eq!(outcome, MetadataOutcome::Open);
    let (slot, warm) = (world.loads[0].slot.clone(), world.loads[0].report.warm);
    assert_eq!(
        slot.map(|units| units.start),
        Some(header),
        "the first unit"
    );
    assert_eq!((warm.installed, warm.failed_units), (50, 0), "the load");
    assert!(world.judged().is_ok(), "the true report");
    world.loads[0].report.warm.failed_units = 1;
    assert_eq!(broken(&world), [""; 0], "the unit counted");
    world.loads[0].report.warm.failed_units = 2;
    assert_eq!(broken(&world), [FAILED_UNITS], "a second failed unit");
}
