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
                "the tenure's label could not be held to this run: the soak store holds no enrolled read of the tenure, its record names another tenure or another writer, a later attempt superseded this one, its pending label names another format than the volume's, or the store's label record could not be written",
            ),
        }
    }
}

const KEEP: &str = "keep the receipt, the file of its name with .partial behind it where one stands, and the volume as they stand until someone has read them: start no run, release, bind or zeroing on this volume, and escalate with this failure's lines and both files. A partial file that this run made holds this run's lines, and the receipt's name then holds what stood before the run. A next run that concludes at the same receipt path replaces the receipt";

macro_rules! receipt_failed {
    ($line:literal, $then:literal) => {
        concat!(
            "this run is no verdict on the volume: a line of its receipt ",
            $line,
            ", and the run ended at that line. Clear the cause the line above names: give the receipt's file system room, make the receipt writable, or give its pipe a reader that stays. ",
            $then,
            " once this process has exited. Where the receipt is a file, give that run a receipt path of its own: a run at this path replaces what this run wrote, and it is refused while the file of this receipt's name with .partial behind it stands"
        )
    };
}

/// What a line that ends a run ahead of its verdict says of a further run, where another host may serve the volume.
const FURTHER: &str = "kestrike-soak: this line orders no run: a further run goes by RB-bind-volume, \"What the run leaves on the volume\", alone, which says when none is allowed";

/// The orders of a run in the lines that end one ahead of its verdict, each with what stands in its place. Each holds the
/// text that stands around its order, so a path that only spells an order keeps its bytes.
const ORDERS: [(&str, &str); 19] = [
    ("on its mount, and run again", "on its mount"),
    ("`chmod 600`) and run again", "`chmod 600`)"),
    ("`chmod 700`) and run again", "`chmod 700`)"),
    ("keeps what it holds, and run again", "keeps what it holds"),
    (
        "out of the state directory and run again",
        "out of the state directory",
    ),
    ("and one CPU more, and run again", "and one CPU more"),
    ("or raise that limit, and run again", "or raise that limit"),
    (" and run again, with room", ", with room"),
    ("expired session; run again, and ", "expired session; "),
    ("both gave way, so try again", "both gave way"),
    (
        "run the bind again and then the soak, and where",
        "run the bind again, and where",
    ),
    (
        "run the binary that wrote it; the log",
        "leave it to the binary that wrote it; the log",
    ),
    (
        "wrote the record, run the binary that",
        "wrote the record, leave it to the binary that",
    ),
    (
        "in place and run the binary that wrote the watermark",
        "in place and leave it to the binary that wrote the watermark",
    ),
    (
        "publishes there: run as that user or as root, or name",
        "publishes there: a run of that user or of root can; or name",
    ),
    (
        "frames; start the process where",
        "frames; that is put right where",
    ),
    (
        "probed; start the process again once",
        "probed; that is put right once",
    ),
    (
        "its check, run kestrike-soak in the host's own mount namespace",
        "its check, a soak needs the host's own mount namespace",
    ),
    (
        "lift that cause and start where the kernel's own",
        "lift that cause until the kernel's own",
    ),
];

/// The restore of a refused store, and what stands ahead of it where another host may serve the volume.
const RESTORED: (&str, &str) = (
    "restore the soak store that last attached this volume",
    "with no run, bind or owner at work on the state directory and no entry at its soak-store, restore the soak store that last attached this volume",
);

/// Acts that put a cause right and have a further run behind them that they do not name.
const REPAIRS: [&str; 3] = [
    "give KESTRIKE_MAPPINGS the mappings path",
    "do not run again while",
    "create the file first, which the run then opens",
];

/// `line`, which ends a run ahead of its verdict, as it prints over a volume of `reach`: `None` stands for a run that
/// ended ahead of the record that tells it. On a single reach the line stays. Elsewhere it keeps what was wrong and how
/// it is put right, each order of a run goes, and [`FURTHER`] follows. The orders go here and not where they are
/// written: the arena's, the registration's and the lock's texts are other programs' as well. The command that a line
/// gives for a release, with the directory it names, stays byte for byte.
pub(super) fn unordered(reach: Option<Reach>, line: String) -> String {
    if reach.is_some_and(|reach| reach != Reach::Shared) {
        return line;
    }
    let command = line.find(" kestrike-bind --release --state-dir ");
    let (words, command) = line.split_at(command.unwrap_or(line.len()));
    let plain = (ORDERS.iter().chain([&RESTORED]))
        .fold(words.to_owned(), |words, (order, instead)| {
            words.replace(order, instead)
        });
    match plain != words || REPAIRS.iter().any(|act| words.contains(act)) {
        true => format!("{plain}{command}\n{FURTHER}"),
        false => line,
    }
}

/// The act of a refused store whose label record did not take the refusal's mark, or is not known to hold it. Such a
/// store can take the volume at a further run, so this act stands in the place of the failure's own.
pub(super) const UNMARKED: &str = "the label record of this soak-store is not confirmed as marked behind this refusal, so this store can take the volume at a further run: start no run, restore nothing, release, bind and zero nothing for this volume, keep this state directory as it stands, and escalate with this failure's lines and the receipt";

/// What stands ahead of each order of a further run on a volume of shared reach, in the words of the runbook's item
/// "What the run leaves on the volume".
macro_rules! three_things {
    () => {
        "only where three things are shown, that the volume is still given to this soak, that no other owner of it runs or may start, and that its registrants, read first, are none or this run's pair alone"
    };
}

/// The act behind a soak store that a volume of shared reach refuses. It orders a run of the same state directory
/// alone: a run of another one registers under another host ID, its Acquire is refused where the refused run's
/// registration holds the reservation, and it leaves a second registration there.
macro_rules! restore_here {
    () => {
        concat!(
            three_things!(),
            ", with no run, bind or owner at work on the state directory, restore whole, into an absent soak-store, the copy of this soak-store made behind the last run that opened the volume, and, only once the first `sync -f` on that soak-store has exited 0, since a later 0 on the same copy shows nothing, start one soak from this same state directory with a receipt path of its own; a copy made behind a refused run holds the refusal's label. Where one of the three cannot be shown, start nothing and escalate with this failure's lines and the receipt. Where the store of another state directory formatted the volume or last attached it, start no run under that directory, and escalate the same way: this run sent no unregister, so its registration may remain and may hold the reservation, and a run from another state directory registers beside it and takes it off at no end. RB-bind-volume, \"What the run leaves on the volume\", states the steps. Where no such copy stands, or the restored store is refused again, bind a replacement volume into a new state directory"
        )
    };
}

macro_rules! stale_session {
    ($further:literal, $restore:expr) => {
        concat!(
            "a valid root slot of the volume holds a session at or above the one this run took from the soak store in the state directory's soak-store directory, so that store is not the one that last attached the volume. ",
            $further,
            $restore,
            "; zeroing the root slots leaves its payload records under sessions a new store would issue again"
        )
    };
}

const OTHER_STORE: &str = concat!(
    "this run wrote nothing to the volume: a valid root slot carries another format ID than the label record of the soak store in the state directory's soak-store directory, or that record states that the store formatted no volume. Another store formatted the volume, or this soak-store is an older copy of the store that did, as a restore of the state directory's disk leaves it, or it ended StaleSession at an earlier run, which marked it as a store that formatted no volume. A further run under this store is no remedy: its label refuses the volume at every run. For an older copy, and for a store that ended StaleSession before, ",
    restore_here!(),
    ". A soak store that an earlier build made holds no label record: its first run under this build adopts the volume where its earlier sessions cover the volume's roots, and a store that is refused once is refused from then on. Where two state directories ever ran on one volume, the first to run under this build keeps it, so start neither and name both in the escalation"
);

const HELD_BACK: &str = "this run wrote no byte to the volume. On a volume of shared reach it sent no unregister, like every run that recorded a failure, and read no Report of what it left: its registration may remain and may hold a type-2 (Exclusive Access) reservation, under which the controller refuses the reads and writes of every other host, another owner's hosts among them. Its root slots hold no root of this cache and its first format was held back; the line on standard error that begins `kestrike-soak: the first format was held back:` names the check. One of three checks holds a format back: a 4096-byte block of a root slot that is neither zero nor this build's reset root holds one byte value more than 64 times, or more than 24 times in one of its eight 512-byte sectors, where a 512-byte sector that is all zeros is left out of both counts; a Btrfs or ZFS signature stands in the volume's first 262144 bytes; or a read of a signature place did not complete. A read that did not complete says nothing of the bytes of the volume: a further run, which the escalation can order in place of a zeroing, reads the place again and formats the volume where all three checks pass. The volume can be another owner's, as a mistyped volume ID binds it, so compare the volume in the receipt's run line with the volume meant. Keep the receipt, the volume and its binding as they stand: start no run, release, bind, zeroing or reboot for this volume, and escalate with this failure's lines and the receipt. The escalation can order a zeroing, for the volume meant alone and behind a read of its namespace under the kernel's nvme driver (lsblk -f, blkid -p; a read that finds no signature shows no empty volume): the volume's first 262144 bytes, which hold every place the three checks read, and then a new bind. A format that these checks pass shows no empty volume either: compressed or encrypted data, a short text over random bytes, data that fills whole 512-byte sectors densely and is followed by zeros, as a few sectors of encoded text or a boot sector of dense code with no partition table does, and data that leaves the root slots zero or untouched or lies behind the volume's first 262144 bytes pass them, and blkid -p may name none of these, so the read of the namespace ahead of the bind stays the first guard. A new volume whose unwritten bytes are independent and uniform is held back with a chance of about 8 in 10^16 under a unit of 4096 bytes and 3 in 10^15 under a unit of 16384. A store that stopped inside its own first format asks for no zeroing: its next run formats again. A next run at the same receipt path replaces the receipt at its first write";

macro_rules! format_mismatch {
    ($zero:expr, $tail:literal) => {
        concat!(
            "the volume's root slots record another metadata layout or format. Zeroing the root area, the volume's first 32768 bytes, where every layout of this build puts both root slots, discards its recovery state and every object its payload holds, so ",
            $zero,
            " only for the volume this state directory was bound for, never for one that can be another owner's, and only where its contents may go, while kestrike-bind --release has returned it to its kernel driver, and only under the soak store that last attached the volume: the next run formats it under that store's next session, which is above every session its leftover payload records carry. A volume this store did not last attach is replaced, and its replacement takes a new state directory",
            $tail
        )
    };
}

macro_rules! rerun {
    ($what:literal) => {
        concat!(
            "this run proves nothing about the volume",
            $what,
            " once this process has exited, and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt"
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

    pub(crate) fn yields_to_withdrawal(&self) -> bool {
        matches!(
            self,
            Self::Metadata {
                outcome: MetadataOutcome::FormatMismatch | MetadataOutcome::StaleSession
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
            } if single => receipt_failed!("did not reach the file", "Then run again"),
            Self::Receipt {
                withdrawn: None, ..
            } => receipt_failed!(
                "is not confirmed",
                "Then, only where the steps of RB-bind-volume allow a further run, run again"
            ),
            Self::Metadata { outcome } => match outcome {
                MetadataOutcome::FormatMismatch if single => format_mismatch!(
                    "zero it",
                    ". On a single-reach device whose soak store holds a committed label, the zeroed volume then ends BlankDevice, whose step follows that refusal"
                ),
                MetadataOutcome::FormatMismatch => format_mismatch!(
                    concat!(three_things!(), ", zero it,"),
                    ". Under the same three things alone the next run starts, from this same state directory. Where one of them cannot be shown, start nothing and escalate with this failure's lines and the receipt. RB-bind-volume, \"What the run leaves on the volume\", states the steps"
                ),
                MetadataOutcome::BlankDevice if single => {
                    "the volume's root slots are blank while the soak store in the state directory's soak-store directory holds a committed label of this volume, as a zeroing behind that label leaves it. The label stays with the store: restore the volume the store last attached, or replace the volume, and its replacement takes a new state directory; zeroing the root slots leaves its payload records under sessions a new store would issue again"
                }
                MetadataOutcome::StaleSession if single => stale_session!(
                    "On a device that one host reaches this run wrote nothing to the volume, and a further run under this store raises the store's attempt by one: it is refused the same way until that attempt passes both roots, and then it opens the volume cold. ",
                    "Restore the soak-store of the state directory that last attached the volume, or bind a replacement volume into a new state directory"
                ),
                MetadataOutcome::StaleSession => stale_session!(
                    "A further run under this store is no remedy: a store that did not format the volume is refused at every run, whatever its session count. For an older copy of the store that did, ",
                    restore_here!()
                ),
                MetadataOutcome::Unformatted => HELD_BACK,
                MetadataOutcome::OtherDevice if !single => OTHER_STORE,
                MetadataOutcome::Bootstrapping
                | MetadataOutcome::Open
                | MetadataOutcome::SlotUnreadable { .. }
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
    use crate::storage::{GateRefusal, GateStep};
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
        MetadataOutcome::Unfenced(GateRefusal::CommandFailed(
            GateStep::Register | GateStep::Acquire,
        )) => {
            "the attach was refused at its gate, ahead of any command to the medium: that command was refused, failed or had no answer within KESTRIKE_T_PA, a count of microseconds"
        }
        MetadataOutcome::Unfenced(GateRefusal::AuthorityLost) => {
            "the attach was refused at its gate, ahead of any command to the medium: the serving authority was lost while the gate ran, as where its Report had no answer within KESTRIKE_T_REPORT, a count of microseconds"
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
