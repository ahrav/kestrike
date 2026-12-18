//! The report match: two legs that hold a load's own report to the history the harness wrote for it.
//!
//! The retention oracle judges the rows of a history: the restores of an activation against its retained set and
//! the reads against the restores. It reads no figure of a load's recovery report, so a load whose resident set is
//! right and whose report counts another set passes it. [`activate`] notes each load it records with a copy of the
//! owner's recovery report ([`Load`]), and [`World::judged`] runs [`judge`] over the history's rows and the notes,
//! behind the oracle and the ownership monitor. The legs read two figures of the report's warm report:
//!
//! - [`INSTALLED`]: the `Restore` rows of the load's tenure number the report's `installed` less the slots an
//!   invalidation retired ahead of the look at the resident slots that wrote the rows.
//! - [`FAILED_UNITS`]: the report's `failed_units` is the number of device units of the loaded checkpoint that a
//!   damage row of the load names and no later restore read whole.
//!
//! A load's damage rows are those between the cut record of its cut and its `Activate` row, and those `activate`
//! wrote directly behind that row for the reads that lied to the load's own bootstrap. A damaged unit stops counting
//! by the oracle's own rule for row-unit damage (`oracle::retention`, `damages`). A `Restore` row shows the unit
//! read whole when it stands behind the unit's last damage row, ahead of the load's activation or in the load's
//! tenure, and its cut holds a `Captured` row of the restored object and label that names the unit as its row
//! unit. A restore of another label of the object, or from a cut that captured the entry elsewhere, shows nothing
//! of the unit.
//!
//! The legs judge a note whose `Activate` row stands at the noted index with the noted tenure and cut, and whose
//! activation names a cut. A load that named no cut read no checkpoint, and a row that a history pushed or rewrote
//! by hand has no note or no longer matches one; both stay unjudged. The failed-units leg also leaves a load
//! unjudged when the history holds no cut record of its cut ahead of its activation, since the load's damage rows
//! then have no first row, and when a whole-volume damage row lies among them, since that row names no unit.
//!
//! The legs reach the loads of a history that `World::judged` judges and no other. `World::judged_history`,
//! `World::judged_group` and the cycles' own judgment of a window call the oracle without them. A history that
//! fails by the oracle or by the ownership monitor returns that verdict, and the legs do not run.

use std::collections::BTreeMap;
use std::ops::Range;

use super::*;
use crate::oracle::{OpId, Violation};
use crate::storage::checkpoint::{PLANT, Plant};

/// The rule of the installed leg.
pub(super) const INSTALLED: &str =
    "a load's installed count differs from the restores of its tenure";
/// The rule of the failed-units leg.
pub(super) const FAILED_UNITS: &str =
    "a load's failed units differ from the damaged units of its slot";

/// One load as [`activate`] noted it.
pub(super) struct Load {
    /// The tenure that loaded, and the cut its activation names.
    tenure: Tenure,
    cut: Option<CutId>,
    /// The index of the load's `Activate` row in the world's events.
    at: usize,
    /// The damage rows `activate` wrote directly behind the `Activate` row, one for each read that lied to the
    /// tenure's bootstrap.
    lies: usize,
    /// The device units the loaded checkpoint names in its slot; empty for a load that names no cut.
    slot: Range<u32>,
    /// The owner's recovery report at the activation, of which the legs read the warm report.
    report: crate::storage::RecoveryReport,
    /// The restored slots an invalidation retired between the load's commit and the look at the resident slots
    /// that wrote its `Restore` rows.
    retired: u64,
}

impl Load {
    /// The note of `serving`'s load, whose activation names `cut`, whose `Activate` row stands at index `at` of
    /// the world's events with `lies` damage rows directly behind it, and of whose installed entries an
    /// invalidation retired `retired` ahead of the look at the resident slots. The slot is the one of the
    /// checkpoint the tenure's warm source carried; a checkpoint whose slot the fixture's layout does not hold
    /// names no unit here.
    pub(super) fn noted(
        serving: &Serving<'_>,
        cut: Option<CutId>,
        (at, lies): (usize, usize),
        retired: u64,
    ) -> Self {
        let loaded = serving.restores.filter(|_| cut.is_some());
        let units = loaded.and_then(|named| {
            let first = crate::storage::warm_sim::layout().prefix_unit(named.slot, 0)?;
            let first = u32::try_from(first).ok()?;
            Some(first..first.saturating_add(named.units))
        });
        Self {
            tenure: serving.tenure,
            cut,
            at,
            lies,
            slot: units.unwrap_or(0..0),
            report: serving.owner.recovery_report(),
            retired,
        }
    }

    /// The cut of a load the legs judge: one whose activation names a cut and whose `Activate` row stands in
    /// `events` as noted.
    fn judged(&self, events: &[Event]) -> Option<CutId> {
        let cut = self.cut?;
        let stands = matches!(
            events.get(self.at),
            Some(Event::Activate { tenure, cut: named }) if *tenure == self.tenure && *named == Some(cut)
        );
        stands.then_some(cut)
    }

    /// The rule of each leg the load's report breaks against `events`, the installed leg first; none for a load
    /// the legs do not judge.
    fn broken(&self, events: &[Event]) -> Vec<&'static str> {
        let Some(cut) = self.judged(events) else {
            return Vec::new();
        };
        let warm = self.report.warm;
        let restored = |event: &&Event| matches!(event, Event::Restore { tenure, .. } if *tenure == self.tenure);
        let restores = events.iter().filter(restored).count() as u64;
        let installed = (restores + self.retired != warm.installed).then_some(INSTALLED);
        let damaged = self.damaged_units(events, cut);
        let failed = damaged.filter(|&units| units != u64::from(warm.failed_units));
        (installed.into_iter())
            .chain(failed.map(|_| FAILED_UNITS))
            .collect()
    }

    /// The number of units of the loaded checkpoint that a damage row of the load names and no restore read whole
    /// since, as the module states both. `None` leaves the failed-units leg unjudged: `events` holds no cut record
    /// of `cut` ahead of the load's activation, or a whole-volume damage row among the load's damage rows.
    fn damaged_units(&self, events: &[Event], cut: CutId) -> Option<u64> {
        let recorded = |event: &Event| matches!(event, Event::Cut { cut: of } if *of == cut);
        let from = events[..self.at].iter().position(recorded)? + 1;
        let rows = events.iter().enumerate();
        // Each damaged unit of the slot with the index of the last damage row that names it.
        let mut damaged = BTreeMap::new();
        for (at, event) in rows.take(self.at + 1 + self.lies).skip(from) {
            match event {
                Event::VolumeLost => return None,
                Event::Damaged { unit } if self.slot.contains(unit) => {
                    damaged.insert(*unit, at);
                }
                _ => {}
            }
        }
        let whole = |unit: u32, since: usize| {
            events.iter().enumerate().any(|(at, event)| match event {
                Event::Restore {
                    n,
                    label,
                    tenure,
                    cut: from,
                } => {
                    at > since
                        && (at < self.at || *tenure == self.tenure)
                        && captured_on(events, (*n, *label, *from), unit)
                }
                _ => false,
            })
        };
        let standing = damaged
            .iter()
            .filter(|&(&unit, &since)| !whole(unit, since));
        Some(standing.count() as u64)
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

/// Judges each noted load of `loads` against `events`, the world's history rows, in the order `activate` noted
/// them.
///
/// # Errors
///
/// A `Restart` violation whose rule is the first leg that the first failing load breaks, [`INSTALLED`] ahead of
/// [`FAILED_UNITS`]. Its op is the index of that load's `Activate` row in `events`, which is no row number of the
/// oracle's history.
pub(super) fn judge(events: &[Event], loads: &[Load]) -> Result<(), Verdict> {
    for load in loads {
        if let Some(&rule) = load.broken(events).first() {
            return Err(Verdict::Violation(Violation {
                obligation: Obligation::Restart,
                op: OpId(load.at as u32),
                rule,
            }));
        }
    }
    Ok(())
}

/// The row-unit arms of the injected-damage history under the reader's `plant`: tenure A's cut of 50 objects, the
/// unit of the last object's row flipped on the media with its damage row, C's takeover and warm load, and a read of
/// every object by a load that opens. Returns the world, the load's outcome and the objects with a row on the
/// damaged unit.
fn lost_row_unit(plant: Option<Plant>) -> (World, MetadataOutcome, Vec<u8>) {
    let mut world = World::new(50, false);
    let last = world.objects.last().expect("an object").n;
    let (row, _) = world.units(last);
    let lost = world.on_unit(row);
    world.corrupt(row);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("the takeover");
    PLANT.with(|planted| planted.set(plant));
    let outcome = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            PLANT.with(|planted| planted.set(None));
            if outcome == MetadataOutcome::Open {
                serving.read_all(world);
            }
            outcome
        },
    );
    (world, outcome, lost)
}

/// The rule of each leg the one load of `world` breaks.
fn broken(world: &World) -> Vec<&'static str> {
    assert_eq!(world.loads.len(), 1, "the loads of the history");
    world.loads[0].broken(&world.events)
}

/// A load's report is held to the history by a leg for each figure, on the lost arm of the injected-damage history
/// with a row-unit fault: C's load loses the nine objects with a row on the damaged unit and restores the other 41.
///
/// - The true report, 41 installed and one failed unit, passes both legs, and the history passes the oracle with
///   the nine lost members excused.
/// - With `installed` raised by one over the same rows, the history fails by the installed leg and the
///   failed-units leg passes. One slot retired ahead of the look at the resident slots accounts for that install.
/// - With `failed_units` raised by one over the same rows, the history fails by the failed-units leg and the
///   installed leg passes.
/// - Under the reader that refuses the whole slot on a damaged unit, the load is refused and the history fails by
///   the oracle's retention rule, ahead of the legs. The legs alone pass the refused load, which reads no `Restore`
///   row against 0 installed, and with `installed` raised by one they fail it by the installed leg.
///
/// The repaired arm, in which a restore of the damaged unit's rows retires its damage row against 0 failed units,
/// is `injected_damage_loses_exactly_its_damage_set_and_a_repeated_landing_repairs_it`, which `World::judged`
/// judges with the legs.
#[test]
fn a_wrong_figure_of_a_loads_report_over_a_right_set_fails_by_the_leg_that_names_it() {
    let installed = "a load's installed count differs from the restores of its tenure";
    let failed_units = "a load's failed units differ from the damaged units of its slot";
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
    world.loads[0].retired = 0;
    world.loads[0].report.warm = warm;
    world.loads[0].report.warm.failed_units += 1;
    assert_eq!(broken(&world), [failed_units], "failed_units raised by one");
    assert_eq!(
        violated(world.judged()),
        (Obligation::Restart, failed_units)
    );

    let (mut refused, outcome, _) = lost_row_unit(Some(Plant::AllOrNothing));
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(outcome, stale, "the control reader refuses the load");
    assert_eq!(
        refused.restored(),
        [0; 0],
        "a refused load restores nothing"
    );
    let counted = refused.loads[0].report.warm.installed;
    assert_eq!(counted, 0, "a refused load installs nothing");
    assert_eq!(broken(&refused), [""; 0], "the refused load");
    let retention = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(refused.judged()), (Obligation::Restart, retention));
    refused.loads[0].report.warm.installed += 1;
    assert_eq!(
        broken(&refused),
        [installed],
        "a refused load that counts one"
    );
    assert_eq!(violated(refused.judged()), (Obligation::Restart, retention));
}

/// A leg judges no load whose rows give it no ground, on the history of the lost arm with both figures of the
/// report raised by one, which breaks both legs. A whole-volume damage row in the place of the unit's damage row
/// leaves the failed-units leg unjudged, and so does another cut's record in the place of the record of the load's
/// cut; the installed leg still fails both. An `Activate` row rewritten to name another cut is a row that no note
/// stands for, and neither leg judges the load.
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
    let damage = row(&world, |event| matches!(event, Event::Damaged { .. }));
    let unit = std::mem::replace(&mut world.events[damage], Event::VolumeLost);
    assert_eq!(broken(&world), [INSTALLED], "a whole-volume damage row");
    world.events[damage] = unit;
    let other = CutId(CUT.0 + 1);
    let record = row(&world, |event| matches!(event, Event::Cut { .. }));
    let cut = std::mem::replace(&mut world.events[record], Event::Cut { cut: other });
    assert_eq!(broken(&world), [INSTALLED], "no record of the load's cut");
    world.events[record] = cut;
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "the rows again");
    let activation = row(&world, |event| matches!(event, Event::Activate { .. }));
    let tenure = world.loads[0].tenure;
    world.events[activation] = Event::Activate {
        tenure,
        cut: Some(other),
    };
    assert_eq!(broken(&world), [""; 0], "a rewritten activation row");
    assert_eq!(judge(&world.events, &world.loads), Ok(()));
}

/// The failed-units leg stops counting a damaged unit by the oracle's rule for row-unit damage, over rows built by
/// hand: one object whose first label the load's cut captured on the damaged unit, whose second label that cut
/// captured on another unit, and whose first label another cut captured on another unit. Only a restore of the
/// first label from the load's cut, behind the unit's last damage row and either ahead of the activation or in the
/// load's tenure, shows the unit read whole.
#[test]
fn a_damaged_unit_stops_counting_only_behind_a_restore_that_read_it_whole() {
    let [earlier, tenure, later] = [10, 12, 14].map(|a| Tenure { g: 3, a });
    let (unit, elsewhere, other) = (10, 11, CutId(CUT.0 + 1));
    let captured = |label, row, cut| Event::Captured {
        n: 1,
        label,
        units: (row, 40),
        cut,
    };
    let restore = |label, tenure, cut| Event::Restore {
        n: 1,
        label,
        tenure,
        cut,
    };
    let damaged = || Event::Damaged { unit };
    let counted = |ahead: Vec<Event>, behind: Vec<Event>| {
        let mut events = vec![
            Event::Cut { cut: CUT },
            captured(first(1), unit, CUT),
            captured(SECOND, elsewhere, CUT),
            captured(first(1), elsewhere, other),
        ];
        events.extend(ahead);
        let load = Load {
            tenure,
            cut: Some(CUT),
            at: events.len(),
            lies: 0,
            slot: 9..12,
            report: Default::default(),
            retired: 0,
        };
        events.push(Event::Activate {
            tenure,
            cut: Some(CUT),
        });
        events.extend(behind);
        load.damaged_units(&events, CUT)
    };
    let whole = || restore(first(1), earlier, CUT);
    let table = [
        ("no restore", vec![damaged()], vec![], 1),
        (
            "the load's own restore",
            vec![damaged()],
            vec![restore(first(1), tenure, CUT)],
            0,
        ),
        (
            "an earlier tenure's restore behind the damage row",
            vec![damaged(), whole()],
            vec![],
            0,
        ),
        (
            "a restore ahead of the damage row",
            vec![whole(), damaged()],
            vec![],
            1,
        ),
        (
            "a restore ahead of the unit's second damage row",
            vec![damaged(), whole(), damaged()],
            vec![],
            1,
        ),
        (
            "a later tenure's restore",
            vec![damaged()],
            vec![restore(first(1), later, CUT)],
            1,
        ),
        (
            "a restore of the label captured on another unit",
            vec![damaged()],
            vec![restore(SECOND, tenure, CUT)],
            1,
        ),
        (
            "a restore from the cut that captured on another unit",
            vec![damaged()],
            vec![restore(first(1), tenure, other)],
            1,
        ),
    ];
    for (name, ahead, behind, units) in table {
        assert_eq!(counted(ahead, behind), Some(units), "{name}");
    }
}
