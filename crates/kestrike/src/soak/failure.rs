//! [`SoakFailure`]'s `Display` text explains the failure; [`SoakFailure::remedy`] gives the operator's next
//! action.

use std::fmt;
use std::io;

use super::SoakFailure;
use crate::failover::records::Reach;
use crate::storage::MetadataOutcome;

/// `FillCause` identifies the fill step reported by [`SoakFailure::Fill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillCause {
    Admission,
    Reservation,
    Receive,
    Write,
    Overdue,
    Publication,
}

impl fmt::Display for FillCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Admission => "the storage's admission decision refused it",
            Self::Reservation => {
                "the storage refused its reservation with a refusal the soak does not retry"
            }
            Self::Receive => "the volume refused its bytes with a refusal the soak does not retry",
            Self::Write => "a write of it failed",
            Self::Overdue => "a write of it was still outstanding when the soak stopped waiting",
            Self::Publication => "the volume refused its publication",
        })
    }
}

/// `ReceiptError` holds the kind and the raw OS code of a receipt write's or flush's error, so [`SoakFailure`]
/// stays `Copy`. Its `Debug` and `Display` forms are the OS error's own text where the error carries a code and
/// the kind's text otherwise.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ReceiptError {
    kind: io::ErrorKind,
    code: Option<i32>,
}

impl ReceiptError {
    pub(crate) fn of(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            code: error.raw_os_error(),
        }
    }

    pub(super) fn exists(&self) -> bool {
        self.code == Some(libc::EEXIST)
    }
}

impl fmt::Display for ReceiptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.code {
            Some(code) => write!(f, "{}", io::Error::from_raw_os_error(code)),
            None => write!(f, "{}", self.kind),
        }
    }
}

impl fmt::Debug for ReceiptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for SoakFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bytes { key, generation } => write!(
                f,
                "a complete read of key {key} returned bytes other than the content of generation {generation}, which the soak published under that key"
            ),
            Self::Cancelled { id, .. } => write!(
                f,
                "the volume ended read {id} Cancelled, and the soak holds no accepted cancel request of its own on that read"
            ),
            Self::Stalled { id, deadline, .. } => write!(
                f,
                "read {id} was still live at its deadline, {deadline} microseconds after the run began, so the volume gave it no verdict by that deadline"
            ),
            Self::Missing { key, generation } => write!(
                f,
                "a lookup found no record of key {key} while the volume still owed generation {generation}, published under it: no invalidation of the soak's and no eviction or expiry the storage reported had removed it"
            ),
            Self::Read { key, status } => write!(
                f,
                "a read of published key {key} ended {status:?}, neither complete nor cancelled"
            ),
            Self::Refused { key, refusal } => write!(
                f,
                "the volume refused a read of published key {key} with {refusal:?}, a refusal the soak does not absorb"
            ),
            Self::Begin { key, error } => write!(
                f,
                "the storage refused to begin a fill of key {key} with {error:?}, a refusal the soak does not retry"
            ),
            Self::Fill { key, cause } => {
                write!(f, "the fill of key {key} ended unpublished: {cause}")
            }
            Self::Lookup { key, error } => {
                write!(f, "a lookup of published key {key} failed with {error:?}")
            }
            Self::Invalidate { key, error } => write!(
                f,
                "an invalidation of published key {key} failed with {error:?}"
            ),
            Self::Coverage { error } => write!(
                f,
                "the open storage refused a coverage advance to the last assigned feed position with {error:?}"
            ),
            Self::Credits {
                leases,
                reported: Some(reported),
            } => write!(
                f,
                "the storage reports {reported} reserved lease credits where the soak's ledger accounts for {leases}"
            ),
            Self::Credits {
                leases,
                reported: None,
            } => write!(
                f,
                "the storage gave no lease report where the soak's ledger accounts for {leases} credits"
            ),
            Self::Untracked => f.write_str("a read ended that the soak's ledger did not hold"),
            Self::Inconclusive => f.write_str(
                "the soak could not go on: its ledger was full at its next operation, or its close found no way to read a published key back within its patience",
            ),
            Self::Metadata { outcome } => write!(
                f,
                "the volume's metadata ended {outcome:?}: {}",
                metadata_cause(outcome)
            ),
            Self::Withheld => f.write_str(
                "the volume withheld its readiness while the storage stayed open and the device present",
            ),
            Self::NeverServing => f.write_str(
                "the serving authority never reached Serving, so the volume admitted no fill and no read",
            ),
            Self::Maintenance {
                contended,
                clock_unavailable,
            } => write!(
                f,
                "maintenance met a poisoned or busy gate, a malformed table or a contended commit ({contended} counted), or its expiry sweep drew no clock sample (clock unavailable: {clock_unavailable})"
            ),
            Self::Interrupted => {
                f.write_str("a SIGTERM, SIGINT or SIGHUP ended the run before its duration")
            }
            Self::Receipt { error, withdrawn } => {
                write!(f, "a line of the receipt did not reach its file: {error}")?;
                match withdrawn {
                    Some(cause) => write!(
                        f,
                        ", and the volume's serving authority withdrew with cause {cause:?}"
                    ),
                    None => Ok(()),
                }
            }
            Self::Withdrawn { cause } => write!(
                f,
                "the volume's serving authority withdrew with cause {cause:?}"
            ),
            Self::Records { class, error } => write!(
                f,
                "a read of the tenure's shard record in the soak store failed with {error:?}, an error of class {class:?}"
            ),
            Self::Unrenewed { reads, store } => {
                write!(
                    f,
                    "the tenure's record window closed, and {reads} due reads of its shard record since its last renewal left it closed"
                )?;
                match store {
                    Some(class) => write!(f, ", the last on a store error of class {class:?}"),
                    None => Ok(()),
                }
            }
            Self::Label => f.write_str(
                "the tenure's label could not be held to this run: the soak store holds no enrolled read of the tenure, its record names another tenure or another writer, a later attempt superseded this one, or its pending label names another format than the volume's",
            ),
        }
    }
}

const KEEP: &str = "keep the receipt, the file of its name with .partial behind it where one stands, and the volume as they stand until someone has read them: start no run, release, bind or zeroing on this volume, and escalate with this failure's lines and both files. A partial file that this run made holds this run's lines, and the receipt's name then holds what stood before the run. A next run that concludes at the same receipt path replaces the receipt";

macro_rules! rerun {
    ($what:literal) => {
        concat!(
            "this run proves nothing about the volume",
            $what,
            " once this process has exited, and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt"
        )
    };
}

const RECEIPT: &str = "this run is no verdict on the volume: a line of its receipt did not reach the file, and the run ended at that line. Clear the cause the line above names: give the receipt's file system room, make the receipt writable, or give its pipe a reader that stays. Then run again once this process has exited. Where the receipt is a file, give that run a receipt path of its own: a run at this path replaces what this run wrote, and it is refused while the file of this receipt's name with .partial behind it stands";

const SLOT_UNREADABLE: &str = "this run proves nothing about the volume past the read of a root slot that failed, and it compared no root of the volume with the session it took from the soak store. Where the soak-store of this state directory is the one that last attached the volume, neither restored, copied in nor made anew since, run the soak again once this process has exited, and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt. Where that is not established, start no run and take the act of a stale session: restore the soak-store of the state directory that last attached the volume, or bind a replacement volume into a new state directory. A pass of the second run does not explain this run's failed read, so keep both receipts. Where a second run ends SlotUnreadable as well, take the volume out of use: keep both receipts and the volume as they stand, start no further run, release, bind or zeroing on this volume, and escalate with both runs' lines and receipts";

const BLANK_DEVICE: &str = "the volume's root slots decode invalid while the soak store in the state directory's soak-store directory holds a committed label of this volume, as a zeroing behind that label leaves them and as one misread of both root slots does. Where that soak-store is the one that last attached the volume, neither restored, copied in nor made anew since, run the soak once more, once this process has exited and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt. Where that is not established, or where that run ends BlankDevice as well, the label stays with the store: restore the volume the store last attached, or replace the volume, and its replacement takes a new state directory; zeroing the root slots leaves its payload records under sessions a new store would issue again";

const STALE_SESSION: &str = "a valid root slot of the volume holds a session at or above the one this run took from the soak store in the state directory's soak-store directory, so that store is not the one that last attached the volume. Do not repeat the run under this store: each run raises its session, so a repeat passes once the count is above the volume's, and the volume then holds the sessions of two stores. Restore the soak-store of the state directory that last attached the volume, or bind a replacement volume into a new state directory; zeroing the root slots leaves its payload records under sessions a new store would issue again";

macro_rules! format_mismatch {
    ($($tail:literal)?) => {
        concat!(
            "the volume's root slots record another metadata layout or format. Zeroing the root area, the volume's first 32768 bytes, where every layout of this build puts both root slots, discards its recovery state and every object its payload holds, so zero it only for a volume whose contents may go, while kestrike-bind --release has returned it to its kernel driver, and only under the soak store that last attached the volume: the next run formats it under that store's next session, which is above every session its leftover payload records carry. A volume this store did not last attach is replaced, and its replacement takes a new state directory"
            $(, $tail)?
        )
    };
}

impl SoakFailure {
    /// A `true` result means the remedy calls for another soak run.
    pub(crate) fn reruns(&self) -> bool {
        matches!(
            self,
            Self::Inconclusive
                | Self::Interrupted
                | Self::NeverServing
                | Self::Receipt {
                    withdrawn: None,
                    ..
                }
        )
    }

    pub fn remedy(&self, reach: Reach) -> &'static str {
        let single = reach != Reach::Shared;
        match self {
            Self::Inconclusive => {
                rerun!(" past the step at which it stopped: run the soak again")
            }
            Self::Interrupted => {
                rerun!(" past the signal that ended it: run the soak again for its whole duration")
            }
            Self::NeverServing => {
                rerun!(", which admitted no fill and no read: run the soak again")
            }
            Self::Receipt {
                withdrawn: None, ..
            } => RECEIPT,
            Self::Metadata { outcome } => match outcome {
                MetadataOutcome::FormatMismatch if single => format_mismatch!(
                    ". On a single-reach device whose soak store holds a committed label, the zeroed volume then ends BlankDevice, whose step follows that refusal"
                ),
                MetadataOutcome::FormatMismatch => format_mismatch!(),
                MetadataOutcome::BlankDevice if single => BLANK_DEVICE,
                MetadataOutcome::StaleSession => STALE_SESSION,
                MetadataOutcome::SlotUnreadable { .. } => SLOT_UNREADABLE,
                MetadataOutcome::Bootstrapping
                | MetadataOutcome::Unformatted
                | MetadataOutcome::Open
                | MetadataOutcome::Unsupported { .. }
                | MetadataOutcome::TiedRoots
                | MetadataOutcome::Unfenced(_)
                | MetadataOutcome::EntropyUnavailable
                | MetadataOutcome::MetadataFailed
                | MetadataOutcome::Collided
                | MetadataOutcome::ForeignFormat { .. }
                | MetadataOutcome::Unloadable(_)
                | MetadataOutcome::OtherDevice
                | MetadataOutcome::BlankDevice => KEEP,
            },
            Self::Bytes { .. }
            | Self::Cancelled { .. }
            | Self::Stalled { .. }
            | Self::Missing { .. }
            | Self::Read { .. }
            | Self::Refused { .. }
            | Self::Begin { .. }
            | Self::Fill { .. }
            | Self::Lookup { .. }
            | Self::Invalidate { .. }
            | Self::Coverage { .. }
            | Self::Credits { .. }
            | Self::Untracked
            | Self::Withheld
            | Self::Maintenance { .. }
            | Self::Receipt {
                withdrawn: Some(_), ..
            }
            | Self::Withdrawn { .. }
            | Self::Records { .. }
            | Self::Unrenewed { .. }
            | Self::Label => KEEP,
        }
    }
}

fn metadata_cause(outcome: &MetadataOutcome) -> &'static str {
    use crate::storage::GateRefusal;
    match outcome {
        MetadataOutcome::Bootstrapping => {
            "the bootstrap had not ended, waiting for serving authority, probing the root slots, writing its first roots or loading, or a stop or the volume's loss ended it with no evidence of whether a root write landed"
        }
        MetadataOutcome::Unformatted => {
            "both root slots decode invalid, and the volume was not formatted"
        }
        MetadataOutcome::Open => {
            "the volume stood open: both first roots are persisted, or a warm load committed its readiness"
        }
        MetadataOutcome::SlotUnreadable { .. } => {
            "the read of that root slot ended in a failure or a stop, or the command table refused its submit for good"
        }
        MetadataOutcome::Unsupported { .. } => {
            "that root slot holds a block of the encoding version shown, which this build reads as foreign or damaged"
        }
        MetadataOutcome::FormatMismatch => {
            "the root slots hold roots of two formats, or a slot records another layout than this build's"
        }
        MetadataOutcome::TiedRoots => {
            "both root slots hold roots of one generation and root sequence whose other fields differ"
        }
        MetadataOutcome::StaleSession => {
            "a valid root slot holds a session at or above the one this run took from its soak store"
        }
        MetadataOutcome::Unfenced(GateRefusal::ForeignHolder) => {
            "the attach was refused at its gate, ahead of any command to the medium: another registrant holds the volume's reservation"
        }
        MetadataOutcome::Unfenced(_) => {
            "the attach was refused at its gate for the reason shown, ahead of any command to the medium"
        }
        MetadataOutcome::EntropyUnavailable => "the format drew no entropy",
        MetadataOutcome::MetadataFailed => "a metadata write or the warm load failed for good",
        MetadataOutcome::Collided => "two restored keys share one fingerprint",
        MetadataOutcome::ForeignFormat { .. } => {
            "that root slot holds a whole root of the encoding version shown, which this build refuses, and neither slot holds a root of this build's version: another build formatted the volume"
        }
        MetadataOutcome::Unloadable(_) => {
            "the warm load refused for the reason shown, ahead of any device or record write"
        }
        MetadataOutcome::OtherDevice => {
            "a valid root carries another format ID than the soak store's label, or stands under a soak store that holds no label"
        }
        MetadataOutcome::BlankDevice => {
            "both root slots decode invalid under a committed label of the soak store"
        }
    }
}
