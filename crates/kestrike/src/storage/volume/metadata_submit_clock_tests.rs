//! A staged metadata command and the serving clock's reading at its submission.
//!
//! A metadata command is submitted on its own clock reading: a submission whose own
//! reading is at the window's exclusive end, absent or below the latest deadline sample submits nothing and
//! keeps the command staged; the same command is submitted on a reading just inside the window or once a
//! Report renewed the window.
//!
//! Every history attaches a volume over the reserving driver under a tenure whose Report window is 1000
//! microseconds long, with a serving clock the test sets. It drives the bootstrap to the probe of root slot
//! A, samples the deadlines two microseconds past the later of the window's start and the latest sample, and
//! stages the probe with a metadata step of quota zero. From there the clock moves without an owner turn, so
//! the latest sample stays inside the window while the submission's own reading does not.
//!
//! - `..._submitted_once_a_report_renewed_the_window`: the same refused readings, then the clock stays at the
//!   old window's end while owner turns run; a Report submitted at that instant renews the window, whose
//!   start becomes the old end, and the probe reaches the device.
//! - `..._submitted_on_a_first_reading_just_inside_the_window`: the counterpart. The same staged probe with no
//!   refused reading is submitted by its first step.
//!
//! Each history records what it sees into a value and returns, which drops the volume, before any
//! assertion runs. A premise that does not form is
//! returned as an error that names it.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::Disk;
use super::super::device::sim::SimControl;
use super::super::recovery::Slot;
use super::super::test_platform::TestPlatform;
use super::Volume;
use super::authority::{AuthorityRefusal, ServingClock};
use super::gate_fixture::{arena, attach_reserving, limits, medium, own, ticks};
use super::metadata::{Phase, Target};
use crate::failover::bounds::Bounds;
use crate::failover::serving::Machine;

/// The Report window's length in the bounds of these tenures, in the serving clock's microseconds.
const WINDOW: u64 = 1_000;
/// The command every history stages.
const PROBE: Target = Target::Probe {
    slot: Slot::A,
    charged: false,
};

/// A serving clock whose every reading is the value the test last set; `None` is a failed reading.
struct Reading(Rc<Cell<Option<u64>>>);
impl ServingClock for Reading {
    fn now_us(&self) -> Option<u64> {
        self.0.get()
    }
}

/// A reading on which the staged command must stay staged.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Refused {
    /// The window's exclusive end.
    AtTheEnd,
    /// A failed reading.
    Absent,
    /// One microsecond below the latest deadline sample.
    BelowTheSample,
}

/// The reading that submits the command after the refused ones.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Admitted {
    /// A reading one microsecond before the existing window's exclusive end.
    Inside,
    /// A reading at the old window's end, after a Report submitted at that instant renewed the window.
    Renewed,
    /// A reading one microsecond before the window's exclusive end, taken after a submission read that end.
    SteppedBack,
}

/// `Pass` captures the deadline state on the stepped-back reading and the outcome of the next metadata step.
#[derive(Debug, PartialEq)]
struct Pass {
    faulted: bool,
    refusal: Option<AuthorityRefusal>,
    /// The window's start, its end and the recorded close.
    window: (Option<u64>, Option<u64>, Option<u64>),
    faulted_at: Option<u64>,
    behind: After,
}

/// What one metadata step, or the owner turns of a renewal, left behind.
#[derive(Debug, PartialEq)]
struct After {
    /// What `Volume::metadata_step(1)` returned; `None` for the owner turns of a renewal.
    step: Option<u32>,
    /// Metadata commands the volume counted as submitted since the probe was staged.
    submitted: u64,
    /// Medium commands the driver counted since the probe was staged.
    medium: usize,
    /// The staged, unsubmitted commands.
    staged: Vec<Target>,
    /// The latest deadline sample.
    sample: u64,
    /// The Report window's start.
    window_start: Option<u64>,
}

/// What one history showed.
#[derive(Debug)]
struct Seen {
    /// The Report window when the probe was staged.
    window: (u64, u64),
    /// The deadline sample taken before the probe was staged.
    sample: u64,
    refused: Vec<(Refused, After)>,
    admitted: After,
    /// The deadline pass of an [`Admitted::SteppedBack`] history.
    pass: Option<Pass>,
}

type Tested<'s, 'a, D> = Volume<'s, 'a, TestPlatform, D>;

/// The targets of the staged, unsubmitted commands, in cell order.
fn staged<D: Disk>(volume: &Tested<'_, '_, D>) -> Vec<Target> {
    (volume.metadata.commands.iter().flatten())
        .filter(|command| command.buffer.is_some())
        .map(|command| command.target)
        .collect()
}

/// Whether no metadata command is staged or outstanding and the bootstrap is at the probe of slot A.
fn at_the_first_probe<D: Disk>(volume: &Tested<'_, '_, D>) -> bool {
    volume.metadata.commands.iter().all(Option::is_none)
        && matches!(volume.metadata.phase, Phase::ProbeA)
}

/// Ticks the device and applies its terminals until the bootstrap is idle at the probe of slot A, checking
/// before each metadata step, so the probe is not staged yet. Returns whether 64 rounds reached it.
fn settle<D: Disk>(volume: &mut Tested<'_, '_, D>, control: &SimControl) -> bool {
    let mut out = Vec::with_capacity(16);
    for _ in 0..64 {
        if at_the_first_probe(volume) {
            return true;
        }
        control.tick(64);
        volume.poll_terminals(0, &out);
        if at_the_first_probe(volume) {
            return true;
        }
        let _ = volume.poll_storage(0, &mut out);
        out.clear();
    }
    false
}

fn window<D: Disk>(volume: &Tested<'_, '_, D>) -> Option<(u64, u64)> {
    let machine = &volume.authority.machine;
    Some((machine.window_start()?, machine.window_end()?))
}

/// Stages the probe of slot A with the deadlines sampled inside the window, tries each reading of `refused`
/// in order with one metadata step, then the `admitted` reading. `Err` names a premise that did not form.
fn history(refused: &[Refused], admitted: Admitted) -> Result<Seen, String> {
    let bounds = Bounds::new(limits().registrants(), 1, WINDOW, 100, 100, 0)
        .map_err(|error| format!("the bounds: {error:?}"))?;
    let session = crate::storage::next_session();
    let time = Rc::new(Cell::new(Some(0)));
    let authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(Reading(Rc::clone(&time))),
        session,
    );
    let buffers = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, _registry) = attach_reserving(&storage, &buffers, authority);
    let volume = &mut volume;

    if !settle(volume, &control) {
        return Err("the bootstrap did not reach the probe of slot A within 64 ticks".into());
    }
    let (start, end) = window(volume).ok_or("the tenure has no Report window")?;
    let sample = start.max(volume.authority.now) + 2;
    if sample >= end - 1 {
        return Err(format!(
            "the sample {sample} leaves no room inside {start}..{end}"
        ));
    }
    time.set(Some(sample));
    volume.authority_deadlines();
    if volume.authority.now != sample || volume.authority.refusal.is_some() {
        return Err(format!(
            "the deadline sample: now {}, refusal {:?}",
            volume.authority.now, volume.authority.refusal
        ));
    }
    let staging = volume.metadata_step(0);
    if staging != 0 || staged(volume) != [PROBE] {
        return Err(format!(
            "a step of quota zero submitted {staging} and staged {:?}",
            staged(volume)
        ));
    }
    if window(volume) != Some((start, end)) {
        return Err(format!("the window moved to {:?}", window(volume)));
    }

    let (submitted, device) = (volume.report.metadata_submitted, medium(&control));
    let after = |volume: &Tested<'_, '_, _>, step: Option<u32>| After {
        step,
        submitted: volume.report.metadata_submitted - submitted,
        medium: medium(&control) - device,
        staged: staged(volume),
        sample: volume.authority.now,
        window_start: volume.authority.machine.window_start(),
    };
    let mut seen = Vec::new();
    for &reading in refused {
        time.set(match reading {
            Refused::AtTheEnd => Some(end),
            Refused::Absent => None,
            Refused::BelowTheSample => Some(sample - 1),
        });
        let step = volume.metadata_step(1);
        seen.push((reading, after(volume, Some(step))));
    }
    let mut pass = None;
    let admitted = match admitted {
        Admitted::Inside => {
            time.set(Some(end - 1));
            let step = volume.metadata_step(1);
            after(volume, Some(step))
        }
        Admitted::Renewed => {
            time.set(Some(end));
            ticks(volume, &control, 8);
            after(volume, None)
        }
        Admitted::SteppedBack => {
            time.set(Some(end - 1));
            let step = volume.metadata_step(1);
            let before = after(volume, Some(step));
            let faulted = volume.authority_deadlines();
            let step = volume.metadata_step(1);
            pass = Some(Pass {
                faulted,
                refusal: volume.authority.refusal,
                window: volume.serving_window(),
                faulted_at: volume.authority.faulted_at,
                behind: after(volume, Some(step)),
            });
            before
        }
    };
    Ok(Seen {
        window: (start, end),
        sample,
        refused: seen,
        admitted,
        pass,
    })
}

fn rotated(first: usize) -> [Refused; 2] {
    let mut readings = [Refused::Absent, Refused::BelowTheSample];
    readings.rotate_left(first);
    readings
}

/// The judgment on the refused readings: each submitted nothing and kept the probe staged.
fn held_on_every_refused_reading(seen: &Seen, order: &[Refused]) {
    assert_eq!(
        seen.refused.len(),
        order.len(),
        "every refused reading was tried"
    );
    for (reading, after) in &seen.refused {
        assert_eq!(
            after,
            &After {
                step: Some(0),
                submitted: 0,
                medium: 0,
                staged: vec![PROBE],
                sample: seen.sample,
                window_start: Some(seen.window.0),
            },
            "a submission whose own reading is {reading:?} submits nothing and keeps the command staged (order {order:?}, window {:?})",
            seen.window
        );
    }
}

#[test]
fn a_staged_probe_is_held_on_each_refused_reading_and_submitted_just_inside_the_window() {
    for first in 0..2 {
        let order = rotated(first);
        let seen = history(&order, Admitted::Inside);
        let seen = seen.expect("premise");
        held_on_every_refused_reading(&seen, &order);
        assert_eq!(
            seen.admitted.step,
            Some(1),
            "a reading just inside the window submits the command (order {order:?})"
        );
        assert!(
            seen.admitted.submitted > 0 && seen.admitted.medium > 0,
            "the admitted reading sends the command to the device: {:?}",
            seen.admitted
        );
        assert!(
            !seen.admitted.staged.contains(&PROBE),
            "the command left its staged state: {:?}",
            seen.admitted
        );
    }
}

#[test]
fn a_staged_probe_is_held_on_each_refused_reading_and_submitted_once_a_report_renewed_the_window() {
    for first in 0..3 {
        let mut order = [Refused::AtTheEnd, Refused::Absent, Refused::BelowTheSample];
        order.rotate_left(first);
        let seen = history(&order, Admitted::Renewed);
        let seen = seen.expect("premise");
        held_on_every_refused_reading(&seen, &order);
        assert_eq!(
            seen.admitted.window_start,
            Some(seen.window.1),
            "a Report submitted at the old end renewed the window (order {order:?})"
        );
        assert!(
            seen.admitted.submitted > 0 && seen.admitted.medium > 0,
            "the command is submitted once a Report renewed the window: {:?}",
            seen.admitted
        );
    }
}

#[test]
fn a_staged_probe_stays_staged_when_the_clock_steps_back_from_the_window_s_end() {
    let seen = history(&[Refused::AtTheEnd], Admitted::SteppedBack);
    let seen = seen.expect("premise");
    let (start, end) = seen.window;
    let staged = |sample| After {
        step: Some(0),
        submitted: 0,
        medium: 0,
        staged: vec![PROBE],
        sample,
        window_start: Some(start),
    };
    held_on_every_refused_reading(&seen, &[Refused::AtTheEnd]);
    assert_eq!(
        seen.admitted,
        staged(seen.sample),
        "a reading of {} behind one of {end} keeps the probe staged, above the sample {}",
        end - 1,
        seen.sample
    );
    assert_eq!(
        seen.pass,
        Some(Pass {
            faulted: true,
            refusal: Some(AuthorityRefusal::Clock),
            window: (Some(start), Some(end), Some(end)),
            faulted_at: Some(seen.sample),
            behind: staged(end),
        }),
        "the deadline pass on that reading records the clock fault, closes the window at the end the submission \
         read and keeps the probe staged"
    );
}

#[test]
fn a_staged_probe_is_submitted_on_a_first_reading_just_inside_the_window() {
    let seen = history(&[], Admitted::Inside);
    let seen = seen.expect("premise");
    assert_eq!(
        seen.admitted,
        After {
            step: Some(1),
            submitted: 1,
            medium: 1,
            staged: Vec::new(),
            sample: seen.sample,
            window_start: Some(seen.window.0),
        },
        "a first reading just inside the window submits the staged probe and nothing else"
    );
}
