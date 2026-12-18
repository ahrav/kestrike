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
//! of the unit. A damaged unit that holds no restored row has no such restore and stays counted after a repair;
//! the slot's first unit, which holds no entry row, is one.
//!
//! The legs judge a note whose `Activate` row stands at the noted index with the noted tenure and cut, and whose
//! activation names a cut. A load that named no cut read no checkpoint, and a row that a history pushed or rewrote
//! by hand has no note or no longer matches one; both stay unjudged. The failed-units leg also leaves a load
//! unjudged when the fixture's layout does not hold the slot of its checkpoint, when the history holds no cut
//! record of its cut ahead of its activation, since the load's damage rows then have no first row, and when a
//! whole-volume damage row lies among them, since that row names no unit.
//!
//! The legs reach the loads of a history that `World::judged` judges and no other. `World::judged_history`,
//! `World::judged_group` and the cycles' own judgment of a window call the oracle without them. A history that
//! fails by the oracle or by the ownership monitor returns that verdict, and the legs do not run.

use std::collections::BTreeMap;
use std::ops::Range;

use super::*;
use crate::oracle::{OpId, Violation};
use crate::storage::checkpoint::Plant;

/// The rule of the installed leg.
const INSTALLED: &str = "a load's installed count differs from the restores of its tenure";
/// The rule of the failed-units leg.
const FAILED_UNITS: &str = "a load's failed units differ from the damaged units of its slot";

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
    /// The device units the loaded checkpoint names in its slot. `None` for a load that names no cut and for a
    /// checkpoint whose slot the fixture's layout does not hold.
    slot: Option<Range<u32>>,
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
    /// checkpoint the tenure's warm source carried.
    pub(super) fn noted(
        serving: &Serving<'_>,
        cut: Option<CutId>,
        (at, lies): (usize, usize),
        retired: u64,
    ) -> Self {
        let loaded = serving.restores.filter(|_| cut.is_some());
        let slot = loaded.and_then(|named| {
            let first = crate::storage::warm_sim::layout().prefix_unit(named.slot, 0)?;
            let first = u32::try_from(first).ok()?;
            Some(first..first.saturating_add(named.units))
        });
        Self {
            tenure: serving.tenure,
            cut,
            at,
            lies,
            slot,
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

    /// Whether the load's report breaks the installed leg and the failed-units leg against `events`, in that
    /// order; neither for a load the legs do not judge.
    fn broken(&self, events: &[Event]) -> [bool; 2] {
        let Some(cut) = self.judged(events) else {
            return [false; 2];
        };
        let warm = self.report.warm;
        let restored = |event: &&Event| matches!(event, Event::Restore { tenure, .. } if *tenure == self.tenure);
        let restores = events.iter().filter(restored).count() as u64;
        let damaged = self.damaged_units(events, cut);
        [
            restores + self.retired != warm.installed,
            damaged.is_some_and(|units| units != u64::from(warm.failed_units)),
        ]
    }

    /// The number of units of the loaded checkpoint that a damage row of the load names and no restore read whole
    /// since, as the module states both. `None` leaves the failed-units leg unjudged: the note names no unit of
    /// the checkpoint, `events` holds no cut record of `cut` ahead of the load's activation, or a whole-volume
    /// damage row stands among the load's damage rows.
    fn damaged_units(&self, events: &[Event], cut: CutId) -> Option<u64> {
        let slot = self.slot.as_ref()?;
        let recorded = |event: &Event| matches!(event, Event::Cut { cut: of } if *of == cut);
        let first = events[..self.at].iter().position(recorded)? + 1;
        let rows = events.iter().enumerate();
        // Each damaged unit of the slot with the index of the last damage row that names it.
        let mut damaged = BTreeMap::new();
        for (at, event) in rows.take(self.at + 1 + self.lies).skip(first) {
            match event {
                Event::VolumeLost => return None,
                Event::Damaged { unit } if slot.contains(unit) => {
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
pub(super) fn judge(events: &[Event], loads: &[Load]) -> Result<(), Verdict> {
    for load in loads {
        let [installed, failed_units] = load.broken(events);
        if installed {
            return Err(violation(load.at, INSTALLED));
        }
        if failed_units {
            return Err(violation(load.at, FAILED_UNITS));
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
        lies: 0,
        slot: Some(9..12),
        report: Default::default(),
        retired: 0,
    }
}

/// The rule of each leg the one load of `world` breaks, the installed leg first.
fn broken(world: &World) -> Vec<&'static str> {
    assert_eq!(world.loads.len(), 1, "the loads of the history");
    let legs = world.loads[0].broken(&world.events);
    let rules = [INSTALLED, FAILED_UNITS].into_iter().zip(legs);
    rules
        .filter_map(|(rule, broken)| broken.then_some(rule))
        .collect()
}

/// A load's report is held to the history by a leg for each figure, on the lost arm of the injected-damage history
/// with a row-unit fault: C's load loses the nine objects with a row on the damaged unit and restores the other 41.
///
/// - The true report, 41 installed and one failed unit, passes both legs, and the history passes the oracle with
///   the nine lost members excused.
/// - With `installed` raised or lowered by one over the same rows, the history fails by the installed leg and the
///   failed-units leg passes. One slot retired ahead of the look at the resident slots accounts for one install
///   more than the rows, and not for the rows' own count.
/// - With `failed_units` raised or lowered by one over the same rows, the history fails by the failed-units leg
///   and the installed leg passes.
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
    let counted = refused.loads[0].report.warm.installed;
    assert_eq!(counted, 0, "a refused load installs nothing");
    assert_eq!(broken(&refused), [""; 0], "the refused load");
    refused.loads[0].report.warm.installed += 1;
    assert_eq!(
        broken(&refused),
        [installed],
        "a refused load that counts one"
    );
    let retention = "a retained entry outside every damage set was lost on host loss";
    assert_eq!(violated(refused.judged()), (Obligation::Restart, retention));
}

/// A leg judges no load whose rows give it no ground, on the history of the lost arm with both figures of the
/// report raised by one, which breaks both legs: `judge` names the installed leg, the first, at the load's
/// `Activate` row. A note that names no unit of the checkpoint, a whole-volume damage row in the place of the
/// unit's damage row, and another cut's record in the place of the record of the load's cut, with or without a
/// record of the load's cut behind the activation, each leave the failed-units leg unjudged, and the installed leg
/// still fails. An `Activate` row rewritten to name another cut or another tenure is a row that no note stands for,
/// and neither leg judges the load.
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
    let first_leg = Verdict::Violation(Violation {
        obligation: Obligation::Restart,
        op: OpId(activation as u32),
        rule: INSTALLED,
    });
    assert_eq!(judge(&world.events, &world.loads), Err(first_leg));
    let slot = world.loads[0].slot.take();
    assert_eq!(broken(&world), [INSTALLED], "no unit of the checkpoint");
    world.loads[0].slot = slot;
    let damage = row(&world, |event| matches!(event, Event::Damaged { .. }));
    let unit = std::mem::replace(&mut world.events[damage], Event::VolumeLost);
    assert_eq!(broken(&world), [INSTALLED], "a whole-volume damage row");
    world.events[damage] = unit;
    let other = CutId(CUT.0 + 1);
    let record = row(&world, |event| matches!(event, Event::Cut { .. }));
    let cut = std::mem::replace(&mut world.events[record], Event::Cut { cut: other });
    assert_eq!(broken(&world), [INSTALLED], "no record of the load's cut");
    world.events.push(Event::Cut { cut: CUT });
    assert_eq!(
        broken(&world),
        [INSTALLED],
        "a record behind the activation"
    );
    world.events.pop();
    world.events[record] = cut;
    assert_eq!(broken(&world), [INSTALLED, FAILED_UNITS], "the rows again");
    let tenure = world.loads[0].tenure;
    let rewritten = [(tenure, Some(other)), (Tenure { g: 3, a: 14 }, Some(CUT))];
    for (tenure, cut) in rewritten {
        world.events[activation] = Event::Activate { tenure, cut };
        assert_eq!(broken(&world), [""; 0], "{tenure:?} of {cut:?}");
    }
}

/// `judge` judges each noted load and names the first one that fails by the index of its `Activate` row, over rows
/// built by hand: two tenures that each activate the cut and restore one entry. A report of one install for each
/// passes; two installs in the second load's report fail at its row; two in both fail at the first load's row; and
/// one failed unit in the first load's report, with no damage row, fails at that load's row by the failed-units
/// leg, ahead of the second load's installs. A note whose index holds another row than its `Activate` row, and a
/// load that names no cut, are left unjudged whatever their reports count.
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
    let events = [Event::Cut { cut: CUT }, activate(earlier)];
    let mut moved = note(earlier, 0);
    moved.report.warm.installed = 5;
    assert_eq!(
        judge(&events, &[moved]),
        Ok(()),
        "a row off the noted index"
    );
    let events = [Event::Activate {
        tenure: earlier,
        cut: None,
    }];
    let mut cold = note(earlier, 0);
    (cold.cut, cold.report.warm.installed) = (None, 5);
    assert_eq!(judge(&events, &[cold]), Ok(()), "a load that names no cut");
}

/// A history that the ownership monitor fails returns the monitor's verdict ahead of a broken leg, on the control
/// of the deposed fill with no fence: the legs alone fail C's load, whose report is raised by one install, and
/// `World::judged` returns the monitor's rule.
#[test]
fn a_history_the_ownership_monitor_fails_returns_its_verdict_ahead_of_a_broken_leg() {
    let (mut world, ..) = deposed_fill(false);
    let units = Some(9..11);
    assert_eq!(world.loads[0].slot, units, "a checkpoint of four entries");
    world.loads[0].report.warm.installed += 1;
    let legs = judge(&world.events, &world.loads).expect_err("the legs fail C's load");
    assert_eq!(legs.violated(), Some((Obligation::Restart, INSTALLED)));
    let fence =
        "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
    assert_eq!(violated(world.judged()), (Obligation::Restart, fence));
}

/// The failed-units leg counts the units of the checkpoint that the load's damage rows name, and stops counting a
/// unit by the oracle's rule for row-unit damage, over rows built by hand. The checkpoint names the device units 9
/// to 11. The load's cut captured object 1's first label on unit 10 and its second label on unit 11, and another
/// cut captured the first label on unit 11. Each row of the table gives the rows ahead of the cut record, between
/// it and the `Activate` row, and behind that row; the `Captured` rows stand ahead of them all, so the first of the
/// rows between stands directly behind the cut record.
///
/// A damage row counts where it stands between the cut record and the `Activate` row and names a unit of the
/// checkpoint, once for each unit; a whole-volume row outside those rows changes nothing. Only a restore of
/// object 1's first label from the load's cut, behind the unit's last damage row and either ahead of the
/// activation or in the load's tenure, shows the unit read whole. Of two damage rows behind the `Activate` row of a
/// note that counts one lie row, the first alone is the load's.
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
    let restore = |n, label, tenure, cut| Event::Restore {
        n,
        label,
        tenure,
        cut,
    };
    let damaged = |unit| Event::Damaged { unit };
    let counted = |[before, ahead, behind]: [Vec<Event>; 3], lies| {
        let mut events = vec![
            captured(first(1), unit, CUT),
            captured(SECOND, elsewhere, CUT),
            captured(first(1), elsewhere, other),
        ];
        events.extend(before);
        events.push(Event::Cut { cut: CUT });
        events.extend(ahead);
        let load = Load {
            lies,
            ..note(tenure, events.len())
        };
        events.push(Event::Activate {
            tenure,
            cut: Some(CUT),
        });
        events.extend(behind);
        load.damaged_units(&events, CUT)
    };
    let lied = [vec![], vec![], vec![damaged(unit), damaged(elsewhere)]];
    assert_eq!(counted(lied, 1), Some(1), "one lie row of two damage rows");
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
            "a restore of another object under that label",
            [vec![], hit(), vec![restore(2, first(1), tenure, CUT)]],
            1,
        ),
    ];
    for (name, rows, units) in table {
        assert_eq!(counted(rows, 0), Some(units), "{name}");
    }
}
