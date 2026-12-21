//! The one table of the statuses `run` ends with, and the words of its command line.
//!
//! Each end of a `run` has one status, and the usage text lists them from the same table, so the status a
//! starter reads and the text an operator reads cannot differ. An incarnation's exit maps to an end by its
//! label: the closed set of labels holds eight, of which three park, and a park leaves through a stop or a
//! rerun, so the table holds no status for a label that parks.

use kestrike::bind::supervise;
use kestrike::bind::supervise::Exited;
use kestrike::failover::report::Ended as Label;
use kestrike::host::Exit;

/// The words of `--ended`, each with the label it names: `none` for a first start, and the eight labels. The
/// table is the supervisor's, which gives a child the word of the volume's last end and writes the same word
/// into its record.
pub(crate) use supervise::LABELS;
/// The word of [`LABELS`] that names a label.
pub(crate) use supervise::word;

/// How a `run` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// A stop request ended the tenure, the bring-up or the park.
    Stopped,
    /// The start ended short behind an accepted configuration, ahead of every open: a held owner lock, an
    /// assignment that does not verify, a store that does not open, a dataplane that does not start.
    Failed,
    /// The command line or the configuration is refused; nothing was locked, opened or bound.
    Refused,
    /// The incarnation ended for a cause the next one resolves from the records, or left its park so.
    Rerun,
    /// The sequence holds at the shard record's last known tenure.
    Held,
    /// A later tenure of the shard exists.
    Deposed,
    /// The incarnation ended on a fault.
    Fault,
    /// The records name this host standby or in no role: no recovery ran.
    Waits,
    /// A line of the incarnation was not written whole; the last line on standard error names the end.
    Unwritten,
    /// A store request ended unknown or failed as unavailable: the cycle ended, and the next start follows
    /// a reset.
    Cycle,
}

/// Each end with its status and the words the usage text gives it, in status order.
pub(crate) const ENDS: [(End, u8, &str); 10] = [
    (End::Stopped, 0, "a stop request ended the incarnation"),
    (
        End::Failed,
        1,
        "the start ended short behind an accepted configuration, ahead of every open",
    ),
    (
        End::Refused,
        2,
        "the command line or the configuration is refused",
    ),
    (
        End::Rerun,
        3,
        "the incarnation ended, or left its park, for a cause the next one resolves from the records",
    ),
    (
        End::Held,
        4,
        "the sequence holds at the shard record's last known tenure",
    ),
    (End::Deposed, 5, "a later tenure of the shard exists"),
    (End::Fault, 6, "the incarnation ended on a fault"),
    (
        End::Waits,
        7,
        "the records name this host standby or in no role, and no recovery ran",
    ),
    (
        End::Unwritten,
        8,
        "a line of the incarnation was not written whole; the last line on standard error names the end",
    ),
    (
        End::Cycle,
        9,
        "a store request ended unknown or failed as unavailable; the next start follows a reset",
    ),
];

impl End {
    /// The end's status, from [`ENDS`].
    pub(crate) fn status(self) -> u8 {
        let listed = ENDS.iter().find(|(end, ..)| *end == self);
        listed.map_or(End::Failed as u8, |(_, status, _)| *status)
    }

    /// The end of an incarnation whose one exit is `exit` and whose park, where one ran, ended `left`. An
    /// exit that parks ends by its park's end. Where no park ran behind it, the incarnation lost its store
    /// client, and its starter reruns the process as behind a park that a failed role read ended: the stop
    /// behind such an exit was proven, since a `run` whose stop stays unproven does not end.
    pub(crate) fn of(exit: &Exit, left: Option<&Exit>) -> Self {
        match (exit, left) {
            (parked, Some(left)) if parked.parks() => Self::of(left, None),
            (Exit::Stopped, _) => Self::Stopped,
            (Exit::Held { .. }, _) => Self::Held,
            (Exit::Deposed, _) => Self::Deposed,
            (Exit::Fault(_), _) => Self::Fault,
            (Exit::Rerun(_) | Exit::Retire(_) | Exit::Refused(_) | Exit::Retired, _) => Self::Rerun,
        }
    }
}

/// What the supervisor makes of the status a `run` it started ended with, where that start carried the label
/// `carried`: the label of the end, which the supervisor's record states and the next start carries, and
/// whether the supervisor starts no next child.
///
/// - A stop, a rerun, a hold, a deposal and a fault name their labels, and the end of a store cycle names a
///   fault, which is the exit its turn ends the tenure with.
/// - A start that ended short and a refused command line or configuration ran no incarnation, so the label
///   of the volume's last end stands: the label that start carried.
/// - A waiting role ended with no exit of the closed set, the status of a line that was not written whole
///   hides the exit, and a status outside the table is no end of `run`: each names no label.
/// - The end of a store cycle is the volume's last end under its supervisor: the start behind it follows a
///   reset, which is an operator's.
pub(crate) fn exited(status: i32, carried: Option<Label>) -> Exited {
    let listed = ENDS
        .iter()
        .find(|(_, listed, _)| i32::from(*listed) == status);
    let end = listed.map(|(end, ..)| *end);
    let label = match end {
        Some(End::Stopped) => Some(Label::Stopped),
        Some(End::Failed | End::Refused) => carried,
        Some(End::Rerun) => Some(Label::Rerun),
        Some(End::Held) => Some(Label::Held),
        Some(End::Deposed) => Some(Label::Deposed),
        Some(End::Fault | End::Cycle) => Some(Label::Fault),
        Some(End::Waits | End::Unwritten) | None => None,
    };
    Exited {
        label,
        last: end == Some(End::Cycle),
    }
}

/// The usage text: the one command line, its words and each status of [`ENDS`].
pub(crate) fn usage() -> String {
    let labels: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    let mut usage = format!(
        "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL [--status-fd D]\n  \
         N      the incarnation the starter assigns this run, a whole number above zero\n  \
         LABEL  the label of the volume's last end: {}\n  \
         D      the descriptor a supervisor left open for the run's statuses, the write end of its status \
         pipe\nexit status:\n",
        labels.join(", ")
    );
    for (_, status, words) in ENDS {
        usage.push_str(&format!("  {status}  {words}\n"));
    }
    usage.push_str(
        "  behind a stop of a device that stays unproven the process does not end: it keeps its custody and \
         waits to be contained",
    );
    usage
}
