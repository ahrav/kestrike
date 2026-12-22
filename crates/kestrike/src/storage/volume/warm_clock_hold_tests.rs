//! These warm-attach tests vary provider readings and monotonic time to exercise SNAPSHOT-HOLD on a writer's checkpoint.

use super::*;
use crate::storage::portable::scripted::TEST_EARLIEST;
use crate::storage::portable::{ClockReason, Reading, Trust, Untrusted};
use crate::storage::volume::clock::{Clock, SNAPSHOT_HOLD_NS};
use crate::storage::volume::open::OpenReason;
use crate::storage::volume::report::ClockHold;
use crate::storage::volume::warm::ONE_READING;

const MILLISECOND: u64 = 1_000_000;
const FIRST: u64 = 7_000_000_000;
const WAITING: Reading = Reading::untrusted(Untrusted::NoWriterUpdate);
const TRUSTED: Reading = Reading {
    earliest: TEST_EARLIEST,
    latest: TEST_EARLIEST + 2 * MILLISECOND,
    trust: Trust::Trusted,
};
const OBJECTS: u8 = 3;

#[derive(Debug)]
struct Attached {
    outcome: MetadataOutcome,
    readiness: State,
    warm: WarmReport,
    open: String,
    readings: usize,
    most_in_a_tick: usize,
    held: bool,
    served_whole: u8,
    resident: usize,
    writes: usize,
}

/// On each warm-attach tick, `at(k)` supplies the monotonic sample, where `k` counts provider readings observed before the tick.
fn attached(script: &[Reading], at: impl Fn(usize) -> Option<u64>, ticks: usize) -> Attached {
    let (store, _, named, layout, ..) = checkpointed(OBJECTS);
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            let (clock, readings) = ScriptedClock::with_script();
            readings.queue(script);
            readings.observe(|| 0);
            volume.clock = Clock::new(clock);
            let mut most_in_a_tick = 0;
            for _ in 0..ticks {
                if !volume.readiness().initializing() {
                    break;
                }
                let taken = readings.observed().len();
                storage.platform.ticks(&[at(taken)]);
                super::super::tests::tick(volume, control);
                most_in_a_tick = most_in_a_tick.max(readings.observed().len() - taken);
            }
            let mut attached = Attached {
                outcome: volume.metadata_outcome(),
                readiness: volume.readiness(),
                warm: volume.recovery_report().warm,
                open: volume.open_reason().to_string(),
                readings: readings.observed().len(),
                most_in_a_tick,
                held: volume.metadata.snapshot_hold.is_some(),
                served_whole: 0,
                resident: resident(storage),
                writes: writes(control),
            };
            if attached.readiness == State::Loaded {
                live(storage, volume);
                for n in 1..=OBJECTS {
                    let body = [&key(n)[..4], &[n; 40][..]].concat();
                    let whole = served(storage, volume, control, n) == body;
                    attached.served_whole += u8::from(whole);
                }
            }
            attached
        },
    )
}

fn stepping(step: u64) -> impl Fn(usize) -> Option<u64> {
    move |taken| Some(FIRST + taken as u64 * step)
}

const STEP: u64 = 100 * MILLISECOND;

fn refused_for(cause: Untrusted) -> String {
    use crate::storage::portable::recovery::Withheld;
    let reason = ClockReason::of(Withheld::Untrusted, &Reading::untrusted(cause));
    OpenReason::unloadable(LoadRefusal::Unrestorable, Some(LoadCause::Clock), reason).to_string()
}

/// `judged` returns the first failed rule. `later` counts expected readings after the first; `step` is the expected interval in nanoseconds.
fn judged(attached: &Attached, later: u32, step: u64) -> Result<(), &'static str> {
    let loaded = (attached.outcome, attached.readiness) == (MetadataOutcome::Open, State::Loaded);
    let whole = attached.warm.installed == u64::from(OBJECTS) && attached.served_whole == OBJECTS;
    if !(loaded && whole) {
        return Err("HeldInstalls");
    }
    let account = ClockHold {
        reads: later,
        ns: u64::from(later) * step,
    };
    if attached.warm.clock_hold != account {
        return Err("HoldAccount");
    }
    if attached.readings != later as usize + 1 || attached.most_in_a_tick > 1 {
        return Err("OneReadingATick");
    }
    Ok(())
}

#[test]
fn a_load_held_inside_the_bound_installs_under_the_first_trusted_reading() {
    for later in [1, 2, 24] {
        let script = [vec![WAITING; later as usize], vec![TRUSTED]].concat();
        let attached = attached(&script, stepping(STEP), 256);
        assert_eq!(
            judged(&attached, later, STEP),
            Ok(()),
            "{later}: {attached:?}"
        );
        let caused = (attached.warm.cause, attached.warm.reason);
        assert_eq!((caused, attached.writes), ((None, None), 0), "{later}");
    }
}

#[test]
fn control_a_stage_that_judges_its_first_reading_fails_the_held_install() {
    struct Planted;
    impl Drop for Planted {
        fn drop(&mut self) {
            ONE_READING.with(|plant| plant.set(false));
        }
    }
    let planted = Planted;
    ONE_READING.with(|plant| plant.set(true));
    let attached = attached(&[WAITING, TRUSTED], stepping(STEP), 256);
    drop(planted);
    assert_eq!(
        judged(&attached, 1, STEP),
        Err("HeldInstalls"),
        "{attached:?}"
    );
    assert_eq!(attached.open, refused_for(Untrusted::NoWriterUpdate));
    assert_eq!(attached.readings, 1, "{attached:?}");
}

#[test]
fn a_load_held_through_the_bound_is_refused_for_the_clock_with_the_cause_no_writer_update() {
    let attached = attached(&[WAITING], stepping(SNAPSHOT_HOLD_NS / 5), 256);
    let ended = (attached.outcome, attached.readiness);
    let refused = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
    assert_eq!(ended, (refused, State::Withheld), "{attached:?}");
    assert_eq!(attached.open, refused_for(Untrusted::NoWriterUpdate));
    assert_eq!(attached.warm.cause, Some(LoadCause::Clock));
    let account = ClockHold {
        reads: 5,
        ns: SNAPSHOT_HOLD_NS,
    };
    assert_eq!(attached.warm.clock_hold, account);
    assert_eq!((attached.readings, attached.most_in_a_tick), (6, 1));
    let left = (attached.held, attached.resident, attached.writes);
    assert_eq!(left, (false, 0, 0), "{attached:?}");
}

#[test]
fn a_hold_continues_one_nanosecond_inside_the_bound_and_ends_at_the_bound() {
    let at = |taken: usize| Some(FIRST + [0, SNAPSHOT_HOLD_NS - 1, SNAPSHOT_HOLD_NS][taken.min(2)]);
    let inside = attached(&[WAITING, TRUSTED], at, 256);
    assert_eq!(
        judged(&inside, 1, SNAPSHOT_HOLD_NS - 1),
        Ok(()),
        "{inside:?}"
    );
    let account = ClockHold {
        reads: 2,
        ns: SNAPSHOT_HOLD_NS,
    };
    let refused = attached(&[WAITING], at, 256);
    assert_eq!(refused.open, refused_for(Untrusted::NoWriterUpdate));
    assert_eq!((refused.readings, refused.warm.clock_hold), (3, account));
    let trusted_at_the_bound = attached(&[WAITING, WAITING, TRUSTED], at, 256);
    assert_eq!(
        (
            trusted_at_the_bound.outcome,
            trusted_at_the_bound.served_whole
        ),
        (MetadataOutcome::Open, OBJECTS),
        "{trusted_at_the_bound:?}"
    );
    assert_eq!(trusted_at_the_bound.warm.clock_hold, account);
}

#[test]
fn a_first_reading_of_any_other_cause_refuses_with_no_second_reading() {
    use Untrusted::*;
    for cause in [
        Unknown,
        Disrupted,
        Stale,
        Unsupported,
        Malformed,
        Missing,
        DisruptionSupportOff,
        MarkerUnavailable,
        MarkerMismatch,
        Suspended,
        NoSnapshot,
        UnboundedBracket,
        UnorderedWriter,
    ] {
        let attached = attached(&[Reading::untrusted(cause), TRUSTED], stepping(STEP), 256);
        assert_eq!(attached.open, refused_for(cause), "{cause:?}");
        let taken = (attached.readings, attached.warm.clock_hold);
        assert_eq!(taken, (1, ClockHold::default()), "{cause:?}");
        let left = (attached.readiness, attached.resident, attached.writes);
        assert_eq!(left, (State::Withheld, 0, 0), "{cause:?}");
    }
}

#[test]
fn a_first_trusted_reading_installs_with_no_second_reading() {
    let attached = attached(&[TRUSTED, WAITING], stepping(STEP), 256);
    assert_eq!(judged(&attached, 0, STEP), Ok(()), "{attached:?}");
}

#[test]
fn a_hold_ends_refused_at_the_first_reading_of_another_untrusted_cause() {
    for cause in [
        Untrusted::UnorderedWriter,
        Untrusted::Suspended,
        Untrusted::Stale,
    ] {
        let script = [WAITING, WAITING, Reading::untrusted(cause), TRUSTED];
        let attached = attached(&script, stepping(STEP), 256);
        assert_eq!(attached.open, refused_for(cause), "{cause:?}");
        let account = ClockHold {
            reads: 2,
            ns: 2 * STEP,
        };
        let taken = (attached.readings, attached.warm.clock_hold);
        assert_eq!(taken, (3, account), "{cause:?}");
        assert_eq!(attached.resident, 0, "{cause:?}");
    }
}

#[test]
fn a_first_reading_with_no_monotonic_sample_refuses_with_no_second_reading() {
    let attached = attached(&[WAITING, TRUSTED], |_| None, 256);
    assert_eq!(attached.open, refused_for(Untrusted::NoWriterUpdate));
    let taken = (attached.readings, attached.warm.clock_hold);
    assert_eq!(taken, (1, ClockHold::default()), "{attached:?}");
}

#[test]
fn a_hold_ends_refused_at_a_reading_whose_sample_is_missing_or_below_the_first() {
    for later in [None, Some(FIRST - 1)] {
        let at = move |taken: usize| if taken == 0 { Some(FIRST) } else { later };
        let attached = attached(&[WAITING], at, 256);
        assert_eq!(
            attached.open,
            refused_for(Untrusted::NoWriterUpdate),
            "{later:?}"
        );
        let account = ClockHold { reads: 1, ns: 0 };
        let taken = (attached.readings, attached.warm.clock_hold);
        assert_eq!(taken, (2, account), "{later:?}");
    }
}

#[test]
fn a_load_refused_ahead_of_the_clock_takes_one_reading_and_keeps_its_refusal() {
    use super::super::tests::{narrow, written};
    let (store, ..) = written(2);
    let refused = |_: &Storage<TestPlatform>, _: u64| {
        let mut load = SlotLoad::handed(Vec::new());
        (load.verdict, load.cause) = (Err(LoadRefusal::Limits), None);
        load
    };
    relaunch_in(narrow, &store, &[], refused, |storage, volume, control| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.queue(&[WAITING, TRUSTED]);
        readings.observe(|| 0);
        volume.clock = Clock::new(clock);
        storage.platform.ticks(&[Some(FIRST)]);
        settle(volume, control);
        let outcome = MetadataOutcome::Unloadable(LoadRefusal::Limits);
        assert_eq!(volume.metadata_outcome(), outcome);
        assert_eq!(readings.observed().len(), 1);
        assert!(volume.metadata.snapshot_hold.is_none());
        let warm = volume.recovery_report().warm;
        assert_eq!((warm.cause, warm.clock_hold), (None, ClockHold::default()));
    });
}

#[test]
fn a_held_load_takes_one_reading_a_tick_and_installs_nothing_while_the_monotonic_clock_stands() {
    let attached = attached(&[WAITING], |_| Some(FIRST), 96);
    let state = (attached.held, attached.readiness, attached.outcome);
    let holding = (true, State::Loading, MetadataOutcome::Bootstrapping);
    assert_eq!(state, holding, "{attached:?}");
    assert!(attached.readings > 8, "{attached:?}");
    assert_eq!(attached.most_in_a_tick, 1);
    let account = ClockHold {
        reads: attached.readings as u32 - 1,
        ns: 0,
    };
    assert_eq!(attached.warm.clock_hold, account);
    assert_eq!((attached.resident, attached.writes), (0, 0));
}

#[test]
fn a_held_load_alone_keeps_the_metadata_step_ready_until_its_reading_is_trusted() {
    let (store, _, named, layout, ..) = checkpointed(OBJECTS);
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &[], session.generation().get());
        WarmSource::new(&record, layout, session, &fenced(&[]))
    };
    relaunch_sourced(&store, 1, source, |storage, volume, control| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.queue(&[WAITING, WAITING, WAITING, TRUSTED]);
        readings.observe(|| 0);
        volume.clock = Clock::new(clock);
        storage.platform.ticks(&[Some(FIRST)]);
        for _ in 0..64 {
            if volume.metadata.snapshot_hold.is_some() {
                break;
            }
            super::super::tests::tick(volume, control);
        }
        assert_eq!(readings.observed().len(), 1, "the load is held");
        let metadata = &volume.metadata;
        let commands = metadata.commands.iter().all(Option::is_none);
        let stages = metadata.reading.is_none() && metadata.warm.is_none();
        let helpers = metadata.helpers.as_ref().is_some_and(|pool| pool.busy());
        assert_eq!(
            (metadata.staged, commands, stages, helpers),
            (0, true, true, false),
            "the held load is the step's one reason to run"
        );
        assert_eq!((control.pending(), control.outstanding()), (0, 0));
        assert!(
            volume.metadata_ready(),
            "a held load keeps the metadata step ready"
        );
        load(volume, control);
        assert_eq!(volume.readiness(), State::Loaded);
        assert_eq!(readings.observed().len(), 4);
        assert!(volume.metadata.snapshot_hold.is_none());
    });
}

#[test]
fn a_withdrawal_ends_a_held_load_with_no_further_reading_and_no_install() {
    let (store, _, named, layout, ..) = checkpointed(OBJECTS);
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &[], session.generation().get());
        WarmSource::new(&record, layout, session, &fenced(&[]))
    };
    relaunch_sourced(&store, 1, source, |storage, volume, control| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.queue(&[WAITING]);
        readings.observe(|| 0);
        volume.clock = Clock::new(clock);
        storage.platform.ticks(&[Some(FIRST)]);
        for _ in 0..64 {
            if readings.observed().len() == 3 {
                break;
            }
            super::super::tests::tick(volume, control);
        }
        assert!(volume.metadata.snapshot_hold.is_some() && volume.warms());
        assert_eq!(readings.observed().len(), 3);
        assert_eq!(storage.withdraw(), State::Withheld);
        for _ in 0..8 {
            super::super::tests::tick(volume, control);
        }
        assert_eq!(readings.observed().len(), 3, "no reading follows the stop");
        assert_eq!(volume.readiness(), State::Withheld);
        assert_ne!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!((resident(storage), writes(control)), (0, 0));
    });
}

/// The `script` must hold the load on its first reading. `judge` receives the total provider reading count, including that first reading.
fn held_under_a_closed_window<R>(
    script: &[Reading],
    later: u64,
    judge: impl FnOnce(&Storage<TestPlatform>, &TestVolume<'_, '_>, &SimControl, usize) -> R,
) -> R {
    use crate::failover::serving::Event;
    let (store, _, named, layout, ..) = checkpointed(OBJECTS);
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &[], session.generation().get());
        WarmSource::new(&record, layout, session, &fenced(&[]))
    };
    relaunch_sourced(&store, 1, source, |storage, volume, control| {
        let (clock, readings) = ScriptedClock::with_script();
        readings.queue(script);
        readings.observe(|| 0);
        volume.clock = Clock::new(clock);
        storage.platform.ticks(&[Some(FIRST)]);
        for _ in 0..64 {
            if volume.metadata.snapshot_hold.is_some() {
                break;
            }
            super::super::tests::tick(volume, control);
        }
        assert_eq!(readings.observed().len(), 1, "the load is held");
        let _ = volume.authority_event(Event::Expire { now: 0 });
        let closed = (volume.metadata_staging_admitted(), volume.readiness());
        assert_eq!(closed, (false, State::Loading), "the window is closed");
        storage.platform.ticks(&[Some(later)]);
        for _ in 0..16 {
            super::super::tests::tick(volume, control);
        }
        assert!(!volume.metadata_staging_admitted());
        judge(storage, volume, control, readings.observed().len())
    })
}

#[test]
fn a_hold_under_a_closed_authority_window_ends_refused_at_its_bound() {
    let at_the_bound = FIRST + SNAPSHOT_HOLD_NS;
    held_under_a_closed_window(
        &[WAITING],
        at_the_bound,
        |storage, volume, control, taken| {
            let refused = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);
            assert_eq!(volume.metadata_outcome(), refused);
            let reason = volume.open_reason().to_string();
            assert_eq!(reason, refused_for(Untrusted::NoWriterUpdate));
            assert_eq!(taken, 2, "the reading at the bound ends the hold");
            assert!(volume.metadata.snapshot_hold.is_none());
            assert_eq!((resident(storage), writes(control)), (0, 0));
        },
    );
}

#[test]
fn a_trusted_reading_under_a_closed_authority_window_stages_in_memory_and_installs_nothing() {
    let script = [WAITING, TRUSTED];
    held_under_a_closed_window(&script, FIRST + STEP, |storage, volume, control, taken| {
        assert_eq!(taken, 2, "the hold ends at the trusted reading");
        assert!(volume.metadata.snapshot_hold.is_none());
        let staged = super::super::tests::stage(volume);
        assert_eq!(staged, Some(super::super::Stage::Convert));
        let state = (volume.readiness(), volume.metadata_outcome());
        assert_eq!(state, (State::Loading, MetadataOutcome::Bootstrapping));
        assert_eq!((resident(storage), writes(control)), (0, 0));
    });
}
