//! `KESTRIKE_CELL_CEILING` names the time ceiling of the capture policy that one gated tenure runs under.
//!
//! Invariants:
//!
//! - PLAN-GIVES-IT: Under the word [`PLAN`] the ceiling is the one that the product's plan of an owner's start gives
//!   its capture policy. No figure of it stands in this harness.
//! - UNSET-AS-BEFORE: With the variable unset a tenure runs under the ceiling its arming gives it
//!   ([`super::commands::ceiling`]).
//! - NO-CHECKPOINT-POINT: The word and a point at a checkpoint's write refuse the command that names both. Such a
//!   point sets its own tenure's ceiling, by which its hold stands inside the command's limit.

use super::super::cell::commands::Var;
use super::super::cell::inputs::Reader;
use super::instant::Instant;
use super::instants::{POINT, admits};
use crate::bind::mappings_tests::sample;
use crate::failover::bounds::Bounds;
use crate::host::duties::Periods;
use crate::host::lane::Plane;
use crate::host::plan::{Hosted, Plan, sizing::rated};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::{BootClock, EngineBudget, ReservationLimits};

pub(crate) const CEILING: &str = "CEILING";
pub(crate) const PLAN: &str = "plan";

/// `named` is the plan's ceiling in nanoseconds of the turn clock where the word of `var` names it, and `None` where
/// the variable is unset. `point` is the point of a kill that the command's words name.
///
/// # Errors
///
/// The variable's name with what it admits, for every other value, an empty one included, and for the word beside a
/// point at a checkpoint's write; and the plan's refusal.
pub(crate) fn named(var: Var<'_>, point: Option<Instant>) -> Result<Option<u64>, String> {
    let word = Reader(var).set(CEILING);
    match word.map_err(|_| admits(CEILING, PLAN))?.as_deref() {
        None => return Ok(None),
        Some(PLAN) => {}
        Some(_) => return Err(admits(CEILING, PLAN)),
    }
    if let Some(point @ (Instant::CheckpointWrite | Instant::CheckpointLanded)) = point {
        let beside = format!("no word beside {} of {}", point.name(), Reader::name(POINT));
        return Err(admits(CEILING, &beside));
    }
    let planned = planned_ns().map_err(|why| format!("{}: {why}", Reader::name(CEILING)))?;
    Ok(Some(planned))
}

/// The time ceiling of the capture policy in what [`Plan::serving`] gives an owner's start on a network disk. The
/// plan is the one of a volume of 1 GiB ([`rated`]); the plan's ceiling follows no size and no rate.
fn planned_ns() -> Result<u64, String> {
    let refused = |refusal: &dyn std::fmt::Debug| format!("the plan's start: {refusal:?}");
    let mapped = sample(None).nvme.ok_or("the sample's mapped device")?;
    let plan = rated(&mapped, (None, None), None, Plan::starting).map_err(|why| refused(&why))?;
    let limits = ReservationLimits::new(8, 2, 100_000, 200_000).map_err(|why| refused(&why))?;
    let bounds = Bounds::new(limits.registrants(), 1, 10_000_000, 100_000, 90_000, 0);
    let bounds = bounds.map_err(|why| refused(&why))?;
    let periods = Periods::new(&bounds, 50_000, 1_000_000, (5_000, 5_000));
    let periods = periods.map_err(|why| refused(&why))?;
    let hosted = Hosted::read_at_once(
        ScriptedClock::trusted(),
        TestPlatform::heap(4096),
        Box::new(BootClock::default()),
        EngineBudget::new(plan.allowance()),
    );
    let plane = Plane(Box::new(crate::failover::sim::Plane::default()));
    let capture = plan.serving(plane, periods, hosted).capture;
    let (policy, ..) = capture.ok_or("the plan's start captures nothing")?;
    Ok(policy.time_ceiling_ns)
}
