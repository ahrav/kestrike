//! [`road`] selects whole-device or per-range ownership from `config.owners`. [`Several`] holds the per-range
//! plans in owner-index order.
//!
//! Invariants:
//!
//! - ONE-IS-WHOLE: for `config.owners == super::config::OWNERS`, [`road`] returns [`Road::Whole`] before
//!   per-owner planning.
//! - EVERY-OWNER-PLANNED: [`Several`] holds one [`Planned`] for each owner index. Each plan comes from
//!   [`Plan::of_owner`] and each configuration from [`Config::owner`].

use std::path::Path;

use super::config::Config;
use super::owner_body::{Owner, body};
use super::owners::{self, Holding, Over, Owners, Ran};
use super::plan::{Plan, Refused};
use super::time_namespace;
use crate::bind::{
    BootMark, BudgetsRefusal, Host, NvmeBinding, OWNER_PROCESSORS, OwnerBudgets, Seating,
};
use crate::failover::records::delta_blocks;
use crate::native::{ArenaRegistration, RegistrationError, Retained, Unregistered, Watchdog};
use crate::storage::device::Native;
use crate::storage::{CpuSet, Drive, HostShare};

const HUGEPAGE: u64 = 2 << 20;

#[derive(Debug)]
pub struct Planned {
    pub config: Config,
    pub plan: Plan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unplanned {
    pub owner: u8,
    pub refused: Refused,
}

#[derive(Debug)]
pub struct Several {
    owners: Vec<Planned>,
}

#[derive(Debug)]
pub enum Road {
    Whole,
    Ranges(Several),
}

/// # Errors
///
/// [`road`] returns [`Unplanned`] with the index of the first owner that [`Plan::of_owner`] or
/// [`Config::owner`] refuses.
pub fn road(config: &Config, recovery: CpuSet, mapped: &NvmeBinding) -> Result<Road, Unplanned> {
    if config.owners == super::config::OWNERS {
        return Ok(Road::Whole);
    }
    let mut owners = Vec::with_capacity(usize::from(config.owners));
    for owner in 0..config.owners {
        let unplanned = |refused| Unplanned { owner, refused };
        let plan = Plan::of_owner(config, recovery, Some(mapped), owner).map_err(unplanned)?;
        let Some(config) = config.owner(owner) else {
            let refusal = format!("owner {owner} has no configuration of its own");
            return Err(unplanned(Refused {
                keys: &["owners"],
                refusal,
            }));
        };
        owners.push(Planned { config, plan });
    }
    Ok(Road::Ranges(Several { owners }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub owners: u8,
    pub arena: u64,
    pub budgets: u64,
    pub journal: u64,
    pub pass: u32,
    pub share: HostShare,
}

impl Cost {
    pub fn arenas(&self) -> u64 {
        self.arena.saturating_mul(u64::from(self.owners))
    }

    pub fn hugepages(&self) -> u64 {
        (self.arena.div_ceil(HUGEPAGE)).saturating_mul(u64::from(self.owners))
    }

    pub fn memory(&self) -> u64 {
        self.budgets.saturating_mul(u64::from(self.owners))
    }

    pub fn journals(&self) -> u64 {
        self.journal.saturating_mul(u64::from(self.owners))
    }

    pub fn passes(&self) -> u64 {
        u64::from(self.pass).saturating_mul(u64::from(self.owners))
    }

    pub fn processors(&self) -> usize {
        usize::from(self.owners).saturating_mul(OWNER_PROCESSORS)
    }
}

#[derive(Debug)]
pub enum Unfit {
    Arena { owner: usize, refused: String },
    Host(BudgetsRefusal),
}

impl std::fmt::Display for Unfit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Arena { owner, refused } => write!(f, "owner {owner}: {refused}"),
            Self::Host(refused) => write!(f, "{refused}"),
        }
    }
}

impl Cost {
    pub fn of<'p>(plans: impl IntoIterator<Item = &'p Plan>) -> Result<Option<Self>, Unfit> {
        let mut cost: Option<Self> = None;
        for (owner, plan) in plans.into_iter().enumerate() {
            let arena = plan.backing();
            let arena = arena.map_err(|refused| Unfit::Arena { owner, refused })?;
            let layout = plan.layout();
            let so_far = cost.unwrap_or(Self {
                owners: 0,
                arena: 0,
                budgets: 0,
                journal: 0,
                pass: 0,
                share: plan.recovery_share(),
            });
            cost = Some(Self {
                owners: so_far.owners.saturating_add(1),
                arena: so_far.arena.max(arena),
                budgets: so_far.budgets.max(plan.budgets()),
                journal: so_far.journal.max(delta_blocks(&layout)),
                pass: so_far.pass.max(layout.slot_units),
                share: so_far.share,
            });
        }
        Ok(cost)
    }
}

impl Several {
    pub fn owners(&self) -> &[Planned] {
        &self.owners
    }

    pub fn cost(&self) -> Result<Cost, Unfit> {
        let cost = Cost::of(self.owners.iter().map(|planned| &planned.plan))?;
        cost.ok_or(Unfit::Arena {
            owner: 0,
            refused: "the process plans no owner".to_owned(),
        })
    }

    pub fn admitted(
        &self,
        host: &Host,
        locks: &Path,
        seating: &Seating<'_>,
    ) -> Result<Cost, Unfit> {
        let cost = self.cost()?;
        let seating = Seating {
            arena: cost.arena,
            ..*seating
        };
        OwnerBudgets::admits(host, locks, cost.owners, cost.budgets, &seating)
            .map_err(Unfit::Host)?;
        Ok(cost)
    }

    pub fn run<H, O>(&self, owners: Owners<'_, H>, owner: &O) -> Result<Ran<H>, Unstarted>
    where
        H: Holding,
        O: Owner<Seat = H::Seat>,
    {
        let (planned, given) = (self.owners.len(), owners.ranges.len());
        if planned != given {
            return Err(Unstarted::Ranges { planned, given });
        }
        bodies(owners, owner).map_err(Unstarted::Time)
    }
}

pub fn bodies<H, O>(owners: Owners<'_, H>, owner: &O) -> Result<Ran<H>, time_namespace::Refused>
where
    H: Holding,
    O: Owner<Seat = H::Seat>,
{
    owners::run(owners, &|start| body(owner, start))
}

#[derive(Debug)]
pub enum Unstarted {
    Ranges { planned: usize, given: usize },
    Time(time_namespace::Refused),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Loop,
    Owners,
    Unproven,
    Proof,
    Undo,
    Detach,
}

pub enum Left<'a> {
    Registered(Box<ArenaRegistration<'a>>),
    Retained(Retained<'a>),
    Undone(Unregistered<'a>),
}

pub enum Closed<'l, 'a, N: Native> {
    Released {
        mark: Option<BootMark>,
        undone: Unregistered<'a>,
    },
    Kept {
        held: Held,
        refused: Option<RegistrationError>,
        drive: Box<Drive<'l, N>>,
        left: Left<'a>,
    },
}

pub fn close<'l, 'a, N: Native>(
    ran: Ran<Drive<'l, N>>,
    mut registration: ArenaRegistration<'a>,
    watchdog: &Watchdog,
) -> Closed<'l, 'a, N> {
    let Ran {
        over,
        holder: mut drive,
        held,
    } = ran;
    let kept = |held, refused, drive: Drive<'l, N>, left| Closed::Kept {
        held,
        refused,
        drive: Box::new(drive),
        left,
    };
    let registered = |registration| Left::Registered(Box::new(registration));
    if over == Over::Kept {
        return kept(Held::Loop, None, drive, registered(registration));
    }
    if !held.is_empty() {
        return kept(Held::Owners, None, drive, registered(registration));
    }
    let Some(proof) = drive.stop_proof() else {
        return kept(Held::Unproven, None, drive, registered(registration));
    };
    if let Err(refused) = registration.device_stopped(proof) {
        return kept(Held::Proof, Some(refused), drive, registered(registration));
    }
    let undone = match registration.unregister(watchdog) {
        Ok(undone) => undone,
        Err(retained) => return kept(Held::Undo, None, drive, Left::Retained(retained)),
    };
    match drive.detach(&undone) {
        Ok(mark) => Closed::Released { mark, undone },
        Err(drive) => Closed::Kept {
            held: Held::Detach,
            refused: None,
            drive,
            left: Left::Undone(undone),
        },
    }
}

#[cfg(test)]
#[path = "several_tests.rs"]
mod tests;
