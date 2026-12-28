use std::cell::Cell;
use std::panic::AssertUnwindSafe;

use super::{
    Plan, Ran, WINDOW_ARM, WINDOW_EXIT, WINDOW_FAULT, WINDOW_HOLD, WINDOW_RELEASE, WINDOW_SAW,
    WINDOW_TRACE, WindowFault, WindowTrace,
};
use crate::bind::DeviceKind;
use crate::host::Exit;
use crate::host::serve::loop_tests::PATIENCE_US;
use crate::storage::AttachFacts;
use crate::storage::store::sim::Arm;
use crate::storage::volume_fixture::OfKind;

const REST_NS: u64 = 215_000_000;
const PATIENCE: u64 = 40_000;

#[derive(Clone, Copy, Debug)]
enum End {
    Stop,
    Roll,
    Handoff,
}

impl End {
    fn name(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::Roll => "roll",
            Self::Handoff => "handoff",
        }
    }
}

fn hold_kind(kind: DeviceKind) -> OfKind {
    let set: fn(&mut AttachFacts) = match kind {
        DeviceKind::Hdd => |facts| facts.kind = DeviceKind::Hdd,
        DeviceKind::Ebs => |facts| facts.kind = DeviceKind::Ebs,
        DeviceKind::Nvme => |facts| facts.kind = DeviceKind::Nvme,
    };
    OfKind::hold(set)
}

fn clear_window() {
    WINDOW_FAULT.with(|cell| cell.set(None));
    WINDOW_EXIT.with(|cell| cell.set(false));
    WINDOW_HOLD.with(|cell| cell.set(false));
    WINDOW_SAW.with(|cell| cell.set(false));
    WINDOW_RELEASE.with(|cell| cell.set(false));
    WINDOW_ARM.with(|cell| cell.set(None));
    WINDOW_TRACE.with(|cell| *cell.borrow_mut() = WindowTrace::default());
}

struct Patience(Option<u64>);

impl Patience {
    fn set(us: u64) -> Self {
        let prior = PATIENCE_US.with(Cell::take);
        PATIENCE_US.with(|cell| cell.set(Some(us)));
        Self(prior)
    }
}

impl Drop for Patience {
    fn drop(&mut self) {
        PATIENCE_US.with(|cell| cell.set(self.0));
    }
}

fn plan_for(end: End, block: u8, fault: WindowFault) -> Plan {
    let turns = if block == 2 { 400 } else { 40 };
    let mut plan = Plan {
        flush_ns: if block == 0 { 1 } else { REST_NS },
        stop_at_rest: block == 1 && matches!(end, End::Stop),
        block,
        ..Plan::of(super::super::step_tests::NEVER, true, turns)
    };
    match end {
        End::Stop => {}
        End::Roll => {
            plan.request = Some((super::super::roll_tests::Trigger::Requested, 8));
            plan.mutating_turns = plan.mutating_turns.max(400);
        }
        End::Handoff => {
            plan.request = Some((super::super::roll_tests::Trigger::Transfer, 8));
            plan.mutating_turns = plan.mutating_turns.max(400);
        }
    }
    if let WindowFault::Cut { seed, .. } = fault {
        plan.cut = Some((u64::MAX, seed));
    }
    plan
}

fn kept(behind: &Ran, again: &Ran) -> bool {
    let Some((_, last)) = behind.states.last() else {
        return again.odd.is_empty() && again.warm;
    };
    again.odd.is_empty() && again.warm && again.served_set() == *last
}

fn trace_line() -> String {
    WINDOW_TRACE.with(|cell| {
        let trace = cell.borrow();
        format!(
            "rounds {} journal {} faulted {} refused {} held {} cut {} per-round {:?}",
            trace.rounds,
            trace.journal,
            trace.faulted,
            trace.refused,
            trace.held,
            trace.cut,
            &trace.journals[..trace.rounds.min(16) as usize]
        )
    })
}

fn run_one(
    kind: DeviceKind,
    end: End,
    block: u8,
    seed: u64,
    fault: WindowFault,
    arm: Option<Arm>,
) -> Result<(Ran, Result<Ran, String>, String), String> {
    clear_window();
    WINDOW_FAULT.with(|cell| cell.set(Some(fault)));
    WINDOW_HOLD.with(|cell| cell.set(block == 2));
    if let Some(arm) = arm {
        WINDOW_ARM.with(|cell| cell.set(Some(arm)));
    }
    let _patience = Patience::set(PATIENCE);
    let _kind = hold_kind(kind);
    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let mut world = super::World::seeded(seed);
        let ran = world.run(
            crate::host::recover_tests::Identity::owner(),
            plan_for(end, block, fault),
        );
        let warm = world.held.clone();
        let again = world
            .restart(
                crate::host::recover_tests::Identity::owner(),
                (&ran, ran.durable),
                &warm,
            )
            .map(|(again, _)| again);
        (ran, again)
    }));
    let line = format!(
        "{} {} block {block} seed {seed} {fault:?} {trace}",
        kind.name(),
        end.name(),
        trace = trace_line()
    );
    let (ran, again) = match outcome {
        Ok(pair) => pair,
        Err(_) => return Err(format!("{line} panicked")),
    };
    let line = format!(
        "{line} exit {:?} torn {} fills {:?} removals {:?}",
        ran.exit, ran.torn_down, ran.fills, ran.removals
    );
    let again = again.map_err(|error| format!("{line} {error}"));
    Ok((ran, again, line))
}

#[test]
fn a_clean_stop_with_one_resting_record_keeps_the_acknowledged_changes() {
    let (ran, again, line) =
        run_one(DeviceKind::Nvme, End::Stop, 1, 1, WindowFault::Clean, None).expect("a clean stop");
    assert!(ran.torn_down && matches!(ran.exit, Exit::Stopped), "{line}");
    let again = again.expect("the volume opens");
    assert!(again.warm && kept(&ran, &again), "{line}");
}

#[test]
fn a_stop_whose_seal_write_keeps_failing_still_finishes_stopped_and_keeps_the_change() {
    let (ran, again, line) =
        run_one(DeviceKind::Nvme, End::Stop, 1, 1, WindowFault::Stay, None).expect("the stop ran");
    assert!(ran.torn_down && matches!(ran.exit, Exit::Stopped), "{line}");
    let again = again.expect("the volume opens");
    assert!(
        again.warm && kept(&ran, &again),
        "a finished stop dropped an acknowledged change: {line}"
    );
}
