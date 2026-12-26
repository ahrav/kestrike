use super::capture::{Pass, nanos};
use super::capture_tests::{policy_every, published, shard_record};
use super::roll_tests::{Trigger, deadline, started_kind};
use super::step_tests::{
    Choices, Churn, Held, NEVER, Reached, cycle, run_cycle, step_duties, warm_objects,
};
use crate::failover::planned::ExitKind;
use crate::host::Exit;
use crate::host::serve::loop_tests::staged_over;
use crate::host::serve::tests::warm_volume_certified;
use crate::storage::owner_fixture::set_clock;

#[test]
fn a_current_checkpoint_and_a_due_handoff_roll_and_preserve_the_acknowledged_entries() {
    let volume = warm_volume_certified(0);
    let standby = shard_record(&volume.0).standby;
    crate::failover::takeover::tests::designate(&volume.0, None);
    super::roll_tests::reset();
    let mut held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(0x5a17c9e3), Reached::default());
    staged_over(volume.clone(), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline());
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let mut bound_at = None;
        let mut named = false;
        let (ended, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open() == super::Open::Opened
                    && !duties.roll_active()
                    && bound_at.is_none()
                {
                    churn.step(owner, storage, now);
                }
                if duties.roll_due() && !duties.roll_active() && bound_at.is_none() {
                    bound_at = Some(now);
                }
                if bound_at.is_some_and(|at| now >= at + 500) && !named {
                    crate::failover::takeover::tests::designate(&store, standby);
                    named = true;
                }
                let exit = duties.turn(owner, now);
                set_clock(storage, &[Some(nanos(now))]);
                exit
            },
        );
        held.remove(&11);
        held.remove(&12);
        assert!(named, "the late designation ran");
        assert_eq!(ended.exit, Exit::Rerun(crate::host::Rerun::Planned));
        assert_eq!(started_kind(), Some(ExitKind::Roll { publish: true }));
        assert!(published(&duties) > 0, "the roll's Publish committed");
        assert!(matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle));
    });
    crate::host::serve::tests::inline(|| {
        let (volume, _, _) = cycle(volume, &mut held, &mut choices, &mut reached)
            .unwrap_or_else(|failure| panic!("restart data oracle: {failure}"));
        let (volume, _, _) = run_cycle(
            volume,
            &mut held,
            &mut choices,
            &mut reached,
            Some(Trigger::Handoff),
        )
        .unwrap_or_else(|failure| panic!("second roll data oracle: {failure}"));
        let _ = cycle(volume, &mut held, &mut choices, &mut reached)
            .unwrap_or_else(|failure| panic!("second restart data oracle: {failure}"));
    });
}

#[test]
fn generated_late_standby_rolls_preserve_every_acknowledged_entry() {
    for seed in 0x5a17c9e3_u64..=0x5a17c9e3 + 63 {
        let mut held: Held = warm_objects();
        let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
        let mut volume = warm_volume_certified(0);
        let standby = shard_record(&volume.0).standby;
        for cycle_at in 0..3 {
            crate::failover::takeover::tests::designate(&volume.0, None);
            super::roll_tests::reset();
            staged_over(volume.clone(), |mut stage| {
                let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline());
                let storage = stage.storage;
                let store = stage.store.clone();
                let mut churn = Churn::new();
                let mut bound_at = None;
                let mut named = false;
                let (ended, _) = stage.serve_until(
                    |_, _, _| {},
                    |owner, now| {
                        if duties.open() == super::Open::Opened
                            && !duties.roll_active()
                            && bound_at.is_none()
                        {
                            churn.step(owner, storage, now);
                        }
                        if duties.roll_due() && !duties.roll_active() && bound_at.is_none() {
                            bound_at = Some(now);
                        }
                        if bound_at.is_some_and(|at| now >= at + 500) && !named {
                            crate::failover::takeover::tests::designate(&store, standby);
                            named = true;
                        }
                        let exit = duties.turn(owner, now);
                        set_clock(storage, &[Some(nanos(now))]);
                        exit
                    },
                );
                assert_eq!(
                    ended.exit,
                    Exit::Rerun(crate::host::Rerun::Planned),
                    "cycle {cycle_at}"
                );
            });
            held.remove(&11);
            held.remove(&12);
            let (next, _, _) = crate::host::serve::tests::inline(|| {
                cycle(volume, &mut held, &mut choices, &mut reached)
            })
            .unwrap_or_else(|failure| panic!("cycle {cycle_at}: {failure}"));
            volume = next;
        }
    }
}

#[test]
fn repeated_rolls_with_a_standby_present_preserve_every_acknowledged_entry() {
    let seed = 7_u64;
    let mut held: Held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    let mut volume = warm_volume_certified(0);
    for cycle_at in 0..3 {
        super::roll_tests::reset();
        staged_over(volume.clone(), |mut stage| {
            let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline());
            let storage = stage.storage;
            let mut churn = Churn::new();
            let (ended, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if duties.open() == super::Open::Opened && !duties.roll_active() {
                        churn.step(owner, storage, now);
                    }
                    let exit = duties.turn(owner, now);
                    set_clock(storage, &[Some(nanos(now))]);
                    exit
                },
            );
            assert_eq!(
                ended.exit,
                Exit::Rerun(crate::host::Rerun::Planned),
                "cycle {cycle_at}"
            );
        });
        held.remove(&11);
        held.remove(&12);
        let (next, _, _) = crate::host::serve::tests::inline(|| {
            cycle(volume, &mut held, &mut choices, &mut reached)
        })
        .unwrap_or_else(|failure| panic!("present cycle {cycle_at}: {failure}"));
        volume = next;
    }
}
