//! [`Cause`]: why an incarnation's open was refused, as one typed value that prints one reason code.
//!
//! Invariants:
//!
//! - ONE-CODE: [`Cause`]'s `Display` writes the reason code first, with no space in it, so the text ahead of the
//!   first space names the refusal. A check of an ownership sequence writes its module ahead of its name
//!   (`fresh::Check::Variant`, `restart::Check::Variant`, `takeover::Check::Variant`), since the three enums share
//!   the name; an [`OpenReason`] writes its own `Display` and nothing else; an exit writes `Exit::Variant`. The
//!   value a variant carries follows behind a space as ` field=value`, and a fault's text as it stands. A cause
//!   holds a refusal: no step builds one over the three reasons of an accepted open
//!   (`OpenReason::OpenedWarm`, `OpenedCold`, `OpenedFresh`), whose texts are two words.
//! - CAUSE-KEPT: where a refusing step returns a typed value, the cause is that value, and no step formats it into
//!   text before the incarnation's result carries it: a sequence's check, a single-reach check, the attach error
//!   the connect returned, and the volume attach's error. Two kinds of refusal carry no value of their own. A
//!   bring-up's other setup refusals (the facade's issue, its registration, the owner's start and the coverage's
//!   install) reach the result as the text of their [`Exit::Fault`], which [`Cause::Exit`] holds; and a connect
//!   that attached and then failed a readiness step other than an install's attach error leaves only its
//!   sequence's `Check::Ready`, the fresh path's `Check::HostId`, or `SingleReachCheck::Ready` inside
//!   [`Cause::Open`] for a record of single reach. An install that refused with an attach error is a cause as the
//!   connect's own attach error is: a Host Identifier command that did not end in the driver's admin timeout
//!   reads `SpdkAttachError::HostIdUnconfirmed failure=Timeout`. The ends an incarnation adds around these steps
//!   are listed where it states this rule (`incarnation`'s CAUSE-KEPT).
//! - DEADLINE-NAMED: a refusal whose fencer timed a command out at its step's deadline is [`Cause::Late`] over
//!   the refusal's own cause, and prints ` deadline=passed` behind that cause's text. A self Preempt-and-Abort
//!   that passed its deadline reads `restart::Check::Preempt failed=Failed(None) deadline=passed`, and the same
//!   check behind a refused submit reads `restart::Check::Preempt failed=Failed(None)`.

use std::fmt;

use super::exit::Exit;
use super::time_namespace::Refused;
use crate::failover::admission::AdmissionError;
use crate::failover::single_reach::SingleReachCheck;
use crate::failover::{fresh, restart, takeover};
use crate::storage::Coded;
use crate::storage::OpenReason;

/// Why an open was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// The fresh first acquisition refused, ahead of the volume's attach.
    Fresh(fresh::Check),
    /// The same-host restart refused, ahead of the volume's attach.
    Restart(restart::Check),
    /// The named standby's takeover refused, ahead of the volume's attach.
    Takeover(takeover::Check),
    /// A refusal [`OpenReason`] codes: a driver attach error no check of the sequence names
    /// ([`OpenReason::Driver`]), a refused volume attach ([`OpenReason::Attach`]), a single-reach sequence's check,
    /// and the metadata outcome or load refusal of a bring-up that ended short of `Live`.
    Open(OpenReason),
    /// The process failed the check of its time namespace at a phase's start (CHECK-FIRST of `time_namespace`).
    TimeNamespace(Refused),
    /// An end that carries no check and no open reason: the exit, or the fault, that ended the open stands for it.
    Exit(Exit),
    /// The cause of a refusal whose fencer timed a command out at its step's deadline (DEADLINE-NAMED).
    Late(Box<Cause>),
}

impl Cause {
    pub(crate) fn file(&self) -> Option<&'static str> {
        match self {
            Self::Fresh(fresh::Check::Persist(AdmissionError::DurableWrite(unwritten)))
            | Self::Open(OpenReason::SingleReach(SingleReachCheck::Persist(
                AdmissionError::DurableWrite(unwritten),
            ))) => unwritten.entry.file(),
            _ => None,
        }
    }
}

impl fmt::Display for Cause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fresh(check) => check.write_code(f),
            Self::Restart(check) => check.write_code(f),
            Self::Takeover(check) => check.write_code(f),
            Self::Open(reason) => write!(f, "{reason}"),
            Self::TimeNamespace(refused) => write!(f, "{refused}"),
            Self::Exit(Exit::Stopped) => f.write_str("Exit::Stopped"),
            Self::Exit(Exit::Deposed) => f.write_str("Exit::Deposed"),
            Self::Exit(Exit::Retired) => f.write_str("Exit::Retired"),
            Self::Exit(Exit::Rerun(rerun)) => write!(f, "Exit::Rerun rerun={rerun:?}"),
            Self::Exit(Exit::Held { recovery }) => write!(f, "Exit::Held recovery={recovery:?}"),
            Self::Exit(Exit::Retire(target)) => write!(f, "Exit::Retire target={target:?}"),
            Self::Exit(Exit::Refused(refusal)) => write!(f, "Exit::Refused refusal={refusal:?}"),
            Self::Exit(Exit::Fault(text)) => write!(f, "Exit::Fault {text}"),
            Self::Late(cause) => write!(f, "{cause} deadline=passed"),
        }
    }
}

#[cfg(test)]
#[path = "cause_tests.rs"]
#[unit_test_attribute::left_out_of(storage_unit, sim_worker)]
mod tests;
