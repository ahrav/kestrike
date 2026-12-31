//! A periodic Report that expires after the table collected its terminal.
//!
//! An expired collected Report holds the next Report until its terminal applies, so one
//! expired Report exists at a time and a later deadline pass keeps its retiring refusal.
//!
//! Each test runs one history over the reserving gate fixture with a settable serving clock:
//!
//! 1. The attach gate passes at time 10: the driver logged Register, Acquire and the gate's Report.
//! 2. One period later the volume submits its first periodic Report. That one Report shows a retiring
//!    condition, and no later Report would: the driver withholds its bytes with
//!    `ReportError::DuplicateOwnHostId { records: 2 }`, or its entries name a foreign holder, and the
//!    history takes the condition away again once the Report completed.
//! 3. The table collects that Report's terminal into `Volume::scratch`, or the driver keeps the
//!    completion back so the table collects nothing.
//! 4. The clock passes the Report's deadline by one and a poll runs with an output that has no room, so
//!    the deadline pass runs and a collected terminal stays in `Volume::scratch`.
//! 5. With the clock unchanged a poll with room applies what the table holds.
//!
//! The history records what the volume shows after step 4 and after step 5. A step that does not reach
//! the state the history needs ends the run with `Err` naming the premise. The fixture is gone before a
//! test asserts. A collected terminal withdraws the tenure on the turn of step 5 with its retiring
//! refusal. The counterpart keeps the completion back: the deadline pass cancels the Report, the refusal reads
//! `ReportTimeout` and the late completion withdraws nothing.

use super::super::device::ReportError;
use super::authority::AuthorityRefusal;
use super::authority_tests::Clock;
use super::gate_fixture::{Control, Registry, Reserving, arena, attach_reserving, foreign, ticks};
use crate::failover::evidence::Registrant;
use crate::failover::serving::State;

/// The serving clock's reading while the gate runs.
const START: u64 = 10;

/// The gate submits its Report at `START`. The fixture's `u64::MAX` window limit saturates the end at `u64::MAX`,
/// and the last close reads `None`.
const STANDING: (Option<u64>, Option<u64>, Option<u64>) = (Some(START), Some(u64::MAX), None);

/// How the one periodic Report shows its retiring condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Condition {
    /// The driver's check withholds the Report's bytes with `DuplicateOwnHostId { records: 2 }`.
    Withheld,
    /// The Report's entries show another host's pair as the holder.
    ForeignHolder,
}

/// What the volume shows at one point of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shown {
    /// `AuthorityReport::state`.
    state: State,
    /// Whether `AuthorityReport::withdrawal` names a cause.
    withdrawn: bool,
    /// `AuthorityReport::refusal`.
    refusal: Option<AuthorityRefusal>,
    /// `AuthorityReport::own_records`.
    own_records: Option<u32>,
    /// Reservation commands the driver logged since the attach; the gate logs three.
    logged: usize,
    /// Terminals the table collected that have not applied, the length of `Volume::scratch`.
    held: usize,
    /// `VolumeReport::stale` above its value when the periodic Report was submitted.
    stale: u64,
    /// `Volume::serving_window`.
    window: (Option<u64>, Option<u64>, Option<u64>),
}

/// The two points a history records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    /// After the deadline pass of step 4.
    expired: Shown,
    /// After the poll with room of step 5.
    applied: Shown,
}

fn history(condition: Condition, collected: bool) -> Result<Seen, String> {
    let arena = arena();
    let storage = super::volume_tests::storage(2);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let time = std::rc::Rc::new(std::cell::Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(std::rc::Rc::clone(&time))));
    ticks(&mut volume, &control, 8);
    let gate = volume.authority_report();
    if registry.borrow().log.len() != 3
        || gate.state != State::Recovering
        || gate.own_records != Some(1)
    {
        return Err(format!(
            "premise: the gate passes with three commands and one own record, saw {} commands and {gate:?}",
            registry.borrow().log.len()
        ));
    }
    let period = volume.authority.bounds.report_period();
    let deadline = volume.authority.bounds.report_deadline();
    let stale = volume.report().stale;

    // Step 2: the one periodic Report, with its retiring condition.
    {
        let mut registry = registry.borrow_mut();
        match condition {
            Condition::Withheld => {
                registry.report_check = Some(ReportError::DuplicateOwnHostId { records: 2 });
            }
            Condition::ForeignHolder => {
                for entry in &mut registry.entries {
                    entry.holder = false;
                }
                registry.entries.push(Registrant {
                    cntlid: 11,
                    holder: true,
                    pair: foreign(),
                });
            }
        }
        if !collected {
            registry.budget = Some(0);
        }
    }
    let submitted = START + period;
    time.set(submitted);
    ticks(&mut volume, &control, 1);
    if registry.borrow().log.len() != 4 || volume.authority.report.is_none() {
        return Err(format!(
            "premise: the volume submits one periodic Report, the driver logged {} commands",
            registry.borrow().log.len()
        ));
    }

    // Step 3: the driver completes the Report into the table, or keeps the completion back.
    volume.table.poll(&mut volume.scratch);
    if volume.scratch.len() != usize::from(collected) {
        return Err(format!(
            "premise: the table holds {} collected terminals, expected {}",
            volume.scratch.len(),
            usize::from(collected)
        ));
    }
    {
        let mut registry = registry.borrow_mut();
        registry.report_check = None;
        if condition == Condition::ForeignHolder {
            registry.entries.pop();
            for entry in &mut registry.entries {
                entry.holder = true;
            }
        }
    }

    let shown = |volume: &super::Volume<'_, '_, _, _>| {
        let report = volume.authority_report();
        Shown {
            state: report.state,
            withdrawn: report.withdrawal.is_some(),
            refusal: report.refusal,
            own_records: report.own_records,
            logged: registry.borrow().log.len(),
            held: volume.scratch.len(),
            stale: volume.report().stale - stale,
            window: volume.serving_window(),
        }
    };

    let window = volume.serving_window();
    assert!(
        window.1.is_some_and(|end| end > submitted + deadline + 1),
        "premise: the window outlasts the Report's deadline, {window:?}"
    );

    // Step 4: the deadline pass, under an output with no room.
    time.set(submitted + deadline + 1);
    let mut full = Vec::with_capacity(1);
    control.tick(64);
    let _ = volume.poll_storage(0, &mut full);
    let expired = shown(&volume);
    assert_eq!(
        volume.serving_window(),
        window,
        "the deadline pass leaves the window of a Recovering tenure as it stood"
    );

    // Step 5: the clock stays, and a poll with room applies what the table holds.
    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 1);
    let applied = shown(&volume);
    Ok(Seen { expired, applied })
}

/// The Report expired while its terminal waited: nothing withdrew yet and no further Report went out.
fn waiting(held: usize) -> Shown {
    Shown {
        state: State::Recovering,
        withdrawn: false,
        refusal: Some(AuthorityRefusal::ReportTimeout),
        own_records: Some(1),
        logged: 4,
        held,
        stale: 0,
        window: STANDING,
    }
}

/// The withheld case: the collected terminal of the expired Report applies with room and
/// withdraws the tenure with `OwnHostId` and two own records. `stale` is unchanged and the driver logged
/// no fifth command.
#[test]
fn a_collected_expired_report_withheld_for_its_own_host_id_withdraws_when_its_terminal_applies() {
    let seen = history(Condition::Withheld, true);
    assert_eq!(
        seen,
        Ok(Seen {
            expired: waiting(1),
            applied: Shown {
                state: State::Withdrawn,
                withdrawn: true,
                refusal: Some(AuthorityRefusal::OwnHostId),
                own_records: Some(2),
                logged: 4,
                held: 0,
                stale: 0,
                window: (None, None, None),
            },
        }),
        "a deadline pass keeps the retiring refusal of a collected Report"
    );
}

/// The foreign holder case: the collected terminal of the expired Report applies with room and
/// withdraws the tenure with the foreign holder's refusal. The foreign key's epoch is above the own one.
#[test]
fn a_collected_expired_report_naming_a_foreign_holder_withdraws_when_its_terminal_applies() {
    let seen = history(Condition::ForeignHolder, true);
    assert_eq!(
        seen,
        Ok(Seen {
            expired: waiting(1),
            applied: Shown {
                state: State::Withdrawn,
                withdrawn: true,
                refusal: Some(AuthorityRefusal::ForeignHigher),
                own_records: Some(1),
                logged: 4,
                held: 0,
                stale: 0,
                window: (None, None, None),
            },
        }),
        "a deadline pass keeps the retiring refusal of a collected Report"
    );
}

/// The counterpart: the table has not collected the Report when its deadline passes. The deadline pass
/// cancels it, the refusal reads `ReportTimeout`, and its late completion counts as stale and withdraws
/// nothing.
#[test]
fn an_uncollected_expired_report_is_cancelled_and_withdraws_nothing() {
    let seen = history(Condition::Withheld, false);
    // Step 4 reads the clock one tick after the Report deadline, which falls one Report period plus one Report
    // deadline after `START`. The fixture sets both intervals to 100. Step 4 submits the next Report, whose
    // terminal renews the window from `next`.
    let next = START + 100 + 100 + 1;
    assert_eq!(
        seen,
        Ok(Seen {
            expired: Shown {
                logged: 5,
                ..waiting(0)
            },
            applied: Shown {
                logged: 5,
                stale: 1,
                window: (Some(next), Some(u64::MAX), None),
                ..waiting(0)
            },
        }),
        "a Report the table has not collected at its deadline is cancelled and that turn submits the next one; \
         the Recovering tenure's window keeps both bounds through the deadline pass with no close recorded, and \
         the next Report's terminal renews it from that Report's submission"
    );
}

/// `script` sets the registry between the gate's pass at `START` and the whole poll that submits the first
/// periodic Report one period later. Returns the serving clock's cell and that poll's reading.
fn periodic_report_out(
    volume: &mut super::Volume<'_, '_, super::super::test_platform::TestPlatform, Reserving>,
    control: &super::super::device::sim::SimControl,
    registry: &Control,
    script: impl FnOnce(&mut Registry),
) -> (std::rc::Rc<std::cell::Cell<u64>>, u64) {
    let time = std::rc::Rc::new(std::cell::Cell::new(START));
    volume.set_serving_clock(Box::new(Clock(std::rc::Rc::clone(&time))));
    ticks(volume, control, 8);
    assert_eq!(
        registry.borrow().log.len(),
        3,
        "premise: the gate passed with its three commands"
    );
    script(&mut registry.borrow_mut());
    let submitted = START + volume.authority.bounds.report_period();
    time.set(submitted);
    ticks(volume, control, 1);
    assert!(
        registry.borrow().log.len() == 4 && volume.authority.report.is_some(),
        "premise: the volume submitted one periodic Report"
    );
    (time, submitted)
}

/// Control: a take ends a Report by its deadline alone. The driver keeps the periodic Report's completion back and the
/// clock passes the Report's deadline by one. One take then leaves the table with one attached command fewer and
/// one abandoned command more, and the refusal reads `ReportTimeout`: the deadline pass at the take's start
/// detached the Report's command. The take handed the driver no command for it: the driver logged no fifth
/// reservation command and no medium command, and took the take's one pick. A take that left the Report attached
/// keeps both counts, and one that ended it by a command of its own logs a fifth.
#[test]
fn a_take_abandons_a_report_past_its_deadline_with_no_submission_and_one_pick() {
    use super::gate_fixture::{PickEvent, traced};
    let arena = arena();
    let storage = super::volume_tests::storage(2);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let (time, submitted) = periodic_report_out(&mut volume, &control, &registry, |registry| {
        registry.budget = Some(0);
    });
    let deadline = volume.authority.bounds.report_deadline();
    let before = volume.table.report();
    let medium = registry.borrow().medium;
    time.set(submitted + deadline + 1);
    let mut out = Vec::with_capacity(16);
    let (taken, events) = traced(|| volume.take_arrived(0, &mut out));
    let after = volume.table.report();
    let picks = events
        .iter()
        .filter(|event| matches!(event, PickEvent::Pick { .. }))
        .count();
    assert_eq!(
        (after.pending, after.abandoned),
        (before.pending - 1, before.abandoned + 1),
        "the take's deadline pass detached the Report's command, which the table keeps abandoned"
    );
    assert_eq!(
        volume.authority_report().refusal,
        Some(AuthorityRefusal::ReportTimeout)
    );
    assert_eq!(
        (taken.terminals, taken.waiting, out.len()),
        (0, false, 0),
        "the take applied no terminal and delivered no event"
    );
    assert_eq!(
        (registry.borrow().log.len(), registry.borrow().medium, picks),
        (4, medium, 1),
        "the take submitted no command and asked the driver for its one pick"
    );
}

/// A periodic Report that a whole poll writes behind its pick stays unannounced through each take. Two takes
/// make one pick each, ring zero times, execute zero Reports and keep the Report's command attached. The next
/// whole poll rings, and the take behind that poll applies the Report's terminal.
#[test]
fn a_report_written_behind_a_poll_s_pick_waits_through_the_takes_for_the_next_poll_s_ring() {
    use super::gate_fixture::{PickEvent, traced};
    let arena = arena();
    let storage = super::volume_tests::storage(2);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let _ = periodic_report_out(&mut volume, &control, &registry, |registry| {
        registry.reservations_unrung = true;
    });
    let before = volume.table.report();
    let (rung, answered) = (registry.borrow().rung.len(), registry.borrow().answered);
    let ended = volume.authority_report_counts().ended;
    let mut out = Vec::with_capacity(16);
    let traced_takes = [(); 2].map(|()| {
        let (taken, events) = traced(|| volume.take_arrived(0, &mut out));
        let picks = events
            .iter()
            .filter(|event| matches!(event, PickEvent::Pick { .. }))
            .count();
        (taken, picks)
    });
    assert_eq!(
        traced_takes.map(|(_, picks)| picks),
        [1, 1],
        "premise: each take asked the driver for its one pick; a first take of two picks ahead of a second of none makes two in all"
    );
    let takes = traced_takes.map(|(taken, _)| taken);
    assert_eq!(
        registry.borrow().rung.len() - rung,
        0,
        "no take rang; a take that polled through the ordinary pick rings behind each of its picks"
    );
    assert_eq!(
        (
            registry.borrow().answered - answered,
            volume.authority_report_counts().ended - ended,
            takes.map(|taken| taken.terminals),
            out.len()
        ),
        (0, 0, [0, 0], 0),
        "(Reports the driver executed, Reports the volume ended, terminals each take applied, events): a take whose pick released the written Report executes it and applies its terminal"
    );
    let after = volume.table.report();
    assert_eq!(
        (
            after.pending,
            after.abandoned,
            volume.authority.report.is_some(),
            registry.borrow().log.len()
        ),
        (before.pending, before.abandoned, true, 4),
        "the Report's command stays attached as the volume's current Report, and no further command went out"
    );
    ticks(&mut volume, &control, 1);
    let released = volume.table.report();
    assert_eq!(
        (
            registry.borrow().rung.len() - rung,
            registry.borrow().answered - answered,
            volume.authority.report.is_some()
        ),
        (1, 0, true),
        "the whole poll's one pick rings behind its hand-over, which releases the Report for a later pick"
    );
    let taken = volume.take_arrived(0, &mut out);
    let after = volume.table.report();
    assert_eq!(
        (
            registry.borrow().answered - answered,
            volume.authority_report_counts().ended - ended,
            taken.terminals,
            after.pending,
            volume.authority.report.is_none()
        ),
        (1, 1, 1, released.pending - 1, true),
        "the released Report completes, and the next take applies its terminal"
    );
}
