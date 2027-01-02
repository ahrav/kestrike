use std::fmt::Debug;
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::owners::{Over, Owned, Owners, Ran};
use super::range_serves::{Opened, RangeServes};
use super::several::{
    Frames, Linux, Parts, Places, Ports, Ranged, Serves, Several, Unstarted, guarded, silenced,
};
use super::several_start::Readied;
use super::supervise::Policy;
use super::time_namespace::Source;
use crate::bind::Host;
use crate::failover::report::Ended;
use crate::native::{Asked, LentDrive, OwnerPorts, SeveralEnded, Stays};
use crate::storage::device::Native;
use crate::storage::store::{Store, WatermarkLog};
use crate::storage::{Drive, LinuxPlatform};

pub struct Process<'p, Q, S> {
    pub several: &'p Several,
    pub ready: &'p Readied,
    pub host: &'p Host,
    pub locks: &'p Path,
    pub permitted: &'p [u32],
    pub standing: u32,
    pub controller: Option<&'p str>,
    pub bind: &'p (dyn Fn(u32) -> io::Result<Option<io::Error>> + Sync),
    pub ports: &'p Q,
    pub serves: &'p S,
    pub ranges: &'p [Owned<'p>],
    pub stop: &'p AtomicBool,
    pub said: &'p (dyn Fn(String) + Sync),
}

pub struct Pace<'p> {
    pub policy: Policy,
    pub ended: Option<Ended>,
    pub time: &'p Source<'p>,
    pub now_us: &'p mut dyn FnMut() -> u64,
    pub park: &'p mut dyn FnMut(),
}

/// # Errors
///
/// If `several.run` returns [`Unstarted`], `driven` drops `drive` and propagates the error.
pub fn driven<'l, N, F, Q, S>(
    process: &Process<'_, Q, S>,
    frames: &F,
    pace: Pace<'_>,
    drive: Drive<'l, N>,
) -> Result<(Ran<Drive<'l, N>>, Over), Unstarted>
where
    N: Native,
    F: Frames,
    Q: Ports<F::Platform>,
    Q::Refusal: Debug,
    S: Serves<F::Platform, N, Q>,
{
    let Process {
        several,
        ready,
        said,
        ..
    } = *process;
    let places = Places::new(process.host, process.locks, several.owners().len());
    let ranged = Ranged::new(Parts {
        several,
        cards: ready.cards(),
        places: &places,
        permitted: process.permitted,
        standing: process.standing,
        controller: process.controller,
        bind: process.bind,
        frames,
        ground: ready.admitted().ground(),
        held: ready.held(),
        ports: process.ports,
        serves: process.serves,
        said,
    });
    let owners = Owners {
        holder: guarded(drive, ranged.serial(), said),
        ranges: process.ranges,
        policy: pace.policy,
        ended: pace.ended,
        time: pace.time,
        stop: process.stop,
        now_us: pace.now_us,
        park: pace.park,
    };
    let ran = several.run(ready.admitted(), owners, &ranged, said)?;
    let over = ran.over;
    let ran = Ran {
        over,
        held: ran.held,
        holder: ran.holder.into_inner(),
    };
    Ok((ran, over))
}

pub fn driven_on_linux<'e, 'l, N, C, S, L>(
    process: &Process<'_, OwnerPorts<'e>, RangeServes<'_, LinuxPlatform, C>>,
    supervisor: Arc<Asked>,
    pace: Pace<'_>,
    lent: LentDrive<'_, 'l, N>,
) -> Result<(Ran<Drive<'l, N>>, Over), Unstarted>
where
    N: Native,
    C: Fn(usize) -> Result<Opened<S, L>, String> + Sync,
    S: Store + Send,
    L: WatermarkLog + Send,
{
    let frames = unsafe { Linux::new(lent.registrations, supervisor) };
    driven(process, &frames, pace, lent.drive)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Refused,
    Reset,
    Asked,
    Faulted,
    Spent,
}

/// What the line of a process whose store cycle ended tells its operator: the supervisor starts no child
/// behind that end, so the reset comes ahead of the next start.
pub const RESET: &str = "no start follows until an operator has made the reset";

/// How a process of several owners finished, and the reason its line states.
///
/// THE RESET IS SAID ONCE: the line of a proven end whose store cycle ended holds [`RESET`]. The line of an
/// unproven end names the cycle's end and leaves [`RESET`] to the act of the process's end where `reset`
/// is set: that end cuts a long reason and keeps its act whole, so the sentence stands behind the cut.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a process whose devices are not shown stopped ends by its own act"]
pub enum Finished {
    Proven { way: Way, line: String },
    Unproven { reset: bool, line: String },
}

impl Finished {
    pub fn of<E: Debug>(ended: SeveralEnded<Over, E>, cycle: bool) -> Self {
        let SeveralEnded {
            body,
            release,
            stopped,
            unlifted,
            unreturned,
        } = ended;
        let (way, mut line) = match body {
            Err(refused) => {
                let line = format!("the start of the owners is refused: {refused:?}");
                (Way::Refused, line)
            }
            Ok(over) => {
                let (way, why): (Way, String) = match over {
                    Over::Requested => (Way::Asked, "a stop was asked".into()),
                    Over::Closed | Over::Kept => (
                        Way::Faulted,
                        "the drive closed for a cause of its own".into(),
                    ),
                    Over::Silent(owner) => (Way::Faulted, silenced(owner)),
                    Over::Full => (
                        Way::Spent,
                        "the host has no room for a further start".into(),
                    ),
                    Over::Done => (Way::Spent, "no owner starts again in this process".into()),
                };
                (way, format!("the owners of the drive ended: {why}"))
            }
        };
        let kept = match release {
            Ok(_) => None,
            Err(Stays::Stage(held)) => Some(format!(
                "its release is held at {:?} behind {:?}: {:?}",
                held.stage, held.ran, held.cause
            )),
            Err(Stays::Close(held)) => Some(held.to_string()),
        };
        let files =
            unreturned.map(|error| format!("the start's directories in the pool stay: {error}"));
        let mark = unlifted.map(|refused| refused.to_string());
        let reset = cycle.then(|| match stopped {
            true => format!("an owner's store cycle ended: {RESET}"),
            false => "an owner's store cycle ended".to_owned(),
        });
        for more in [kept, files, mark, reset].into_iter().flatten() {
            line.push_str("; ");
            line.push_str(&more);
        }
        if !stopped {
            line.push_str("; a device is left in reach of memory");
            return Self::Unproven { reset: cycle, line };
        }
        let way = if cycle { Way::Reset } else { way };
        Self::Proven { way, line }
    }
}

#[cfg(test)]
#[path = "range_process_tests.rs"]
mod tests;
