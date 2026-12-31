//! The ownership monitor checks each volume's steps, each tagged with its
//! tenure: which tenure acted on the device after each fence, and which cut
//! each successor recovered from.
//!
//! A tenure's fence is the call in which its recovery returned its
//! capability: a takeover's preempt confirmed by its Report, or a same-host
//! restart. The monitor keeps the fences in order, each with its durable cut.
//! For each fenced tenure the monitor keeps the last accepted count, the floor
//! (the last accepted count reported when the first later tenure fenced) and
//! the accepted count at withdrawal. The harness asserts that a tenure it keeps
//! stepping holds no waiting command at the fence, so its last reported count
//! equals its device's count then. Among the histories this monitor judges, the
//! one exception is the takeover history
//! `deposed_commands`: its deposed tenure holds one write that it submitted
//! ahead of the fence and the device has not executed, so its last reported
//! count is one below its device's count then, and the monitor reads that write
//! as accepted after the fence though the device accepted it at its submit. The
//! monitor reports each violation under
//! [`Obligation::Restart`]:
//!
//! - [`O1`], "a deposed tenure's medium command, accepted after its
//!   successor's fence, succeeded", states NEW-EXCLUSION (obligation records
//!   `takeover-reservation-provider-premises` and
//!   `takeover-history-preserves-the-retained-set`): the reservation ends each
//!   command a preempted registration issues after the preempt. At restart
//!   fences, the related restart property is the Tenure model's
//!   `NoPredecessorEffectAfterFB`, which bounds late landings of writes an
//!   ended incarnation issued before the fence; O1 checks none of those writes,
//!   which fall under the exemption below. The harness reports no success for a
//!   tenure a restart superseded.
//!   A success ordinal at or above the tenure's floor breaks O1. O1 exempts
//!   successes whose acceptance ordinals are below the last accepted count
//!   reported before the first later fence; a command the device accepted
//!   before the fence but the monitor first saw afterward is not exempt.
//!   Whether a reservation ends a command queued before its preempt is the END
//!   premise, which stays open in these histories.
//! - [`O2`], "a withdrawn tenure's device accepted a medium command", states
//!   `DetectedLossWithdraws` and WITHDRAWN-EXITS-ONLY-TO-CLOSED (obligation
//!   record `serving-table-token-and-metadata-admission`). After a tenure's
//!   `Withdrawn`, each `Commands` step of that tenure reports at most its
//!   accepted count at withdrawal.
//! - [`O3`], "a successor recovered from a cut other than the one its volume
//!   last made durable", states `RootNamedByStore` and `O-RESTART` (obligation
//!   record `takeover-history-preserves-the-retained-set`). A `Recovered`
//!   step passes only where its cut equals the durable cut of its tenure's
//!   `Fenced` step.
//!
//!   The monitor holds the retired cuts, a set that only grows, and at most
//!   one inherited cut. A `Dropped` step counts when its tenure is the latest
//!   fenced tenure, its cut is the durable cut that fence read, a `Recovered`
//!   step of that tenure named that cut and passed, no counted drop retired
//!   the cut before, and its cause is `Saved` or `Limit`
//!   ([`LoadCause::counts`]). A counted drop adds its cut to the retired cuts
//!   and clears the inherited cut. An uncounted drop keeps the inherited cut
//!   if present; otherwise, the monitor inherits the cut the latest fence
//!   expected, if any. A fence expects its durable cut, or the inherited cut
//!   where the fence reads no durable cut, and a fence that reads a durable
//!   cut no counted drop retired clears the inherited cut. A `Recovered` step
//!   that names a cut passes where that cut is its fence's durable cut and no
//!   counted drop retired that cut, and one that names no cut passes where
//!   its fence expects none: a recovery that names a retired cut fails O3,
//!   and so does one that names no cut under a fence that expects a cut. A
//!   `Dropped` step of a tenure that no earlier step fenced is malformed.
//!
//! The monitor returns [`Inconclusive::Malformed`] with the tenure field for
//! any of these steps, wherever it lies in the list: a fence at or below an
//! earlier one, a step of a tenure never fenced, an accepted count below the
//! tenure's previous one, or a success ordinal at or above its step's accepted
//! count. Each rule reads a fenced tenure, so the monitor returns the same
//! verdict for an empty step list, at op 0, the index its first `Fenced` step
//! would hold. The next fence sets the earlier tenure's floor even if that
//! tenure emitted zero `Commands` steps. The monitor retains the accepted count
//! from the tenure's first `Withdrawn`. A step that breaks O1 and O2 fails O1.
//!
//! - `Fenced.durable` is the oracle cut of the checkpoint the shard record
//!   read at the fence names, and `None` when it names none. The store
//!   double's initial record names its checkpoint, which the harness maps to
//!   its seeded oracle cut, and the harness maps each checkpoint a tenure's
//!   serving duties publish to a cut of its own. When the harness
//!   recorded a whole-volume loss since the volume's previous `Fenced` step,
//!   or since the history began, the step carries `None`, so a cold start at
//!   the first fence after a recorded volume loss passes O3 where the
//!   inherited cut is `None`. A later fence
//!   with no new recorded loss carries the cut again while the record names
//!   its checkpoint, so a cold start there fails O3. A whole-volume loss
//!   recorded after a fence that carried the cut and before that tenure's
//!   first lookup is legal under `O-RESTART`, and the monitor fails a cold
//!   recovery of that tenure through O3. Both O3 failures are harness results.
//!   In the recorded histories, each volume loss precedes its fence and no
//!   cold start follows a second fence after one loss. Three recorded
//!   histories reach a `Fenced` step with no cut and no recorded loss, each
//!   through a fence that reads a shard record naming no checkpoint: the
//!   single-shard takeover of a record whose checkpoint a writer outside the
//!   hosts cleared, and the boot restarts of the fleet world's earlier-format
//!   cell and of its damaged-root control when the seeded record names none.
//!   In each, the attach refuses before its first device write and its
//!   `Recovered` step names no cut, which passes O3.
//! - A command accepted after the withdrawal inside the same owner poll counts
//!   as accepted before the withdrawal. A takeover that refuses after its
//!   preempt leaves its predecessor's floor unset. The harness reads successes
//!   only while a tenure's registration is gone from the reservation, so a
//!   tenure a restart superseded, which keeps its registration, reports an
//!   empty success list. The steps of a withdrawn owner that closes between
//!   samples end at its last sample.
//! - The harness scripts the fence: a deposed tenure's medium command the
//!   device has yet to execute completes with Reservation Conflict. On
//!   recorded histories O1 fails only through that script, O2 only through a
//!   step list, and O3 compares the harness's `Recovered` cut with its own
//!   `Fenced.durable` cut. The `Recovered` cut of an attach that wrote no
//!   device unit is the cut of the checkpoint the tenure's warm source
//!   carried into the attach, the value its restart or takeover built from
//!   its last read of the shard record; an attach that wrote names no cut.
//!   `Fenced.durable` is the cut of the checkpoint the record names when the
//!   harness emits the fence, and unset where the harness recorded a
//!   whole-volume loss since the volume's previous fence. The harness gives a
//!   checkpoint one cut, at its first naming. So with no such loss the two
//!   cuts are equal while the record names one checkpoint at both reads,
//!   whether or not the history has observed that checkpoint's capture at the
//!   fence, and behind such a loss a `Recovered` step that names a cut fails
//!   O3. The O1 control skips the script to
//!   inject a post-fence success that triggers O1, the control of the
//!   `deposed_commands` history skips it for the one write its deposed tenure
//!   submitted ahead of the fence, which then succeeds behind it and fails O1,
//!   and the fleet world's `StaleDeviceEffect` plant on its isolated-old-owner
//!   cell drops the script
//!   for a deposed tenure's FILL write, which fails O1. An O1 failure in these
//!   histories is a harness result until its replay traces the failure to
//!   cache code.
//! - The harness judges a device capture beyond its bound inconclusive. No test
//!   fills a capture past the bound its device starts with. Two cases of the
//!   takeover history tests lower a bound instead: one lowers a successor's to
//!   no event ahead of its bootstrap and reads this verdict from the world's
//!   judgment while that tenure is live, and one lowers a torn-down tenure's
//!   to the events its capture holds, so that the drain passes it, and reads
//!   the overflow flag of the step list. No control fails the seeded cycles'
//!   wiring of this verdict or the ownership arms of the actual-volume-loss
//!   control, and no count records how often each rule's precondition forms.
//! - The deposed-fill history and its control check that C's accepted-write
//!   count rises over a fill offered after D's fence; `so4` under `Frozen`
//!   checks that C's accepted-read count rises after the pause and that C's
//!   authority reports Conflict. The fleet's isolated-old-owner test checks for
//!   at least one scripted conflict on each FILL-first row. Its
//!   `StaleDeviceEffect` control checks the changed-media rule and the retained
//!   O1 verdict for the lowest-numbered FILL-first shard. In the first of those
//!   sentences C names the deposed tenure and D its successor. The device accepts the
//!   isolated-old-owner cell's deposed FILLs after the
//!   successor's fence. The scripted FILLs complete with Reservation Conflict;
//!   the `StaleDeviceEffect` control lets a FILL succeed, violating O1. The
//!   `deposed_commands` history and its control are another case: the device
//!   accepted their one write at its submit, ahead of the fence, and the
//!   monitor first reads it in a `Commands` step behind the fence. In the
//!   seeded cycles no `Commands` step of the superseded tenure follows its
//!   successor's fence. A passing run shows that O1 raised no violation on
//!   the recorded steps, not that the fence stopped a command of that tenure.
//! - The takeover history tests and the seeded cycles step the monitor; the
//!   library tests and the `sim_worker` long-run test run them. No swept
//!   profile steps it, so a swept campaign reads its three rule texts uncaught.
//!   O1 reads delivered successful completions: a write the device executed
//!   with no delivered completion is outside it, and a pass says nothing about
//!   a real reservation.

use super::ids::{CutId, OpId, Tenure};
use super::obligation::Obligation;
use super::outcome::LoadCause;
use super::row::Field;
use super::verdict::{Inconclusive, Verdict, Violation};

pub(crate) const O1: &str =
    "a deposed tenure's medium command, accepted after its successor's fence, succeeded";
pub(crate) const O2: &str = "a withdrawn tenure's device accepted a medium command";
pub(crate) const O3: &str =
    "a successor recovered from a cut other than the one its volume last made durable";

/// The harness emits each step during the call that causes it; [`judge`]
/// reads steps in emission order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// `durable` is the harness's cut of the checkpoint the shard record read
    /// at the fence names, when it names one and no whole-volume loss was
    /// recorded since the volume's previous fence, or since the history
    /// began, and `None` otherwise.
    Fenced {
        tenure: Tenure,
        durable: Option<CutId>,
    },
    /// After one owner turn: the medium commands the tenure's device has
    /// accepted, and the acceptance ordinals, from zero, of those that
    /// completed with success.
    Commands {
        tenure: Tenure,
        accepted: u64,
        succeeded: Vec<u64>,
    },
    Withdrawn {
        tenure: Tenure,
    },
    /// The harness emits `Recovered` for both refused and opened loads.
    Recovered {
        tenure: Tenure,
        cut: Option<CutId>,
    },
    /// `tenure`'s write cleared the checkpoint of `cut` from the shard record.
    Dropped {
        tenure: Tenure,
        cut: CutId,
        cause: LoadCause,
    },
}

struct Fence {
    tenure: Tenure,
    durable: Option<CutId>,
    /// `durable` when present; otherwise any expected cut the fence inherits from an uncounted `Dropped` step.
    expected: Option<CutId>,
    /// A `Recovered` step of this tenure sets `recovered` when it names a cut and passes O3.
    recovered: bool,
    /// The latest `Commands` count of this tenure, zero before its first `Commands` step.
    accepted: u64,
    /// The accepted count when the first later tenure fenced.
    floor: Option<u64>,
    /// The accepted count at the tenure's first `Withdrawn` step; a later `Withdrawn` leaves it unchanged.
    withdrawn: Option<u64>,
}

/// The monitor checks one volume's steps in order. It returns
/// [`Inconclusive::Malformed`] at op 0 for an empty step list, or at the first
/// malformed step even when a violation precedes it, and otherwise the first
/// violation, whose op is the step's index.
pub(crate) fn judge(steps: &[Step]) -> Result<(), Verdict> {
    if steps.is_empty() {
        return Err(Verdict::Inconclusive(Inconclusive::Malformed {
            op: OpId(0),
            field: Field::Tenure,
        }));
    }
    let mut fences: Vec<Fence> = Vec::new();
    // When `kept` holds a cut, a `Fenced` step with `durable: None` uses that cut as the expected
    // `Recovered.cut` for its tenure.
    let mut kept: Option<CutId> = None;
    let mut retired: Vec<CutId> = Vec::new();
    let mut first = None;
    for (at, step) in steps.iter().enumerate() {
        let op = OpId(u32::try_from(at).unwrap_or(u32::MAX));
        let malformed = Verdict::Inconclusive(Inconclusive::Malformed {
            op,
            field: Field::Tenure,
        });
        let violation = |rule| {
            Verdict::Violation(Violation {
                obligation: Obligation::Restart,
                op,
                rule,
            })
        };
        match step {
            Step::Fenced { tenure, durable } => {
                if fences.iter().any(|fence| fence.tenure >= *tenure) {
                    return Err(malformed);
                }
                for fence in &mut fences {
                    fence.floor.get_or_insert(fence.accepted);
                }
                fences.push(Fence {
                    tenure: *tenure,
                    durable: *durable,
                    expected: durable.or(kept),
                    recovered: false,
                    accepted: 0,
                    floor: None,
                    withdrawn: None,
                });
                if durable.is_some_and(|cut| !retired.contains(&cut)) {
                    kept = None;
                }
            }
            Step::Commands {
                tenure,
                accepted,
                succeeded,
            } => {
                let fence = fenced(&mut fences, *tenure).ok_or(malformed)?;
                let beyond = succeeded.iter().any(|ordinal| ordinal >= accepted);
                if *accepted < fence.accepted || beyond {
                    return Err(malformed);
                }
                let after = |floor: u64| succeeded.iter().any(|&ordinal| ordinal >= floor);
                if fence.floor.is_some_and(after) {
                    first.get_or_insert(violation(rule!(O1)));
                } else if fence.withdrawn.is_some_and(|count| *accepted > count) {
                    first.get_or_insert(violation(rule!(O2)));
                }
                fence.accepted = *accepted;
            }
            Step::Withdrawn { tenure } => {
                let fence = fenced(&mut fences, *tenure).ok_or(malformed)?;
                fence.withdrawn.get_or_insert(fence.accepted);
            }
            Step::Recovered { tenure, cut } => {
                let fence = fenced(&mut fences, *tenure).ok_or(malformed)?;
                let recovered = match cut {
                    Some(cut) => fence.durable == Some(*cut) && !retired.contains(cut),
                    None => fence.expected.is_none(),
                };
                fence.recovered |= recovered && cut.is_some();
                if !recovered {
                    first.get_or_insert(violation(rule!(O3)));
                }
            }
            Step::Dropped { tenure, cut, cause } => {
                let latest = fences.last_mut().ok_or(malformed)?;
                let observed = latest.tenure == *tenure && latest.durable == Some(*cut);
                if observed && latest.recovered && !retired.contains(cut) && cause.counts() {
                    kept = None;
                    retired.push(*cut);
                } else {
                    kept = kept.or(latest.expected);
                }
                fenced(&mut fences, *tenure).ok_or(malformed)?;
            }
        }
    }
    first.map_or(Ok(()), Err)
}

fn fenced(fences: &mut [Fence], tenure: Tenure) -> Option<&mut Fence> {
    fences.iter_mut().find(|fence| fence.tenure == tenure)
}
