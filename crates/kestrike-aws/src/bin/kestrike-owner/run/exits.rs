//! The one table of the statuses `run` ends with, and the words of its command line.
//!
//! Each end of a `run` has one status, and the usage text lists them from the same table, so the status a
//! starter reads and the text an operator reads cannot differ. An incarnation's exit maps to an end by its
//! label: the closed set of labels holds eight, of which three park, and a park leaves through a stop or a
//! rerun, so the table holds no status for a label that parks.

use kestrike::failover::report::Ended as Label;
use kestrike::host::Exit;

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
    /// The records name this host in no role: no recovery and no wait ran. A host the records name standby
    /// waits inside the incarnation and ends by the exit of its wait or of its takeover's tenure.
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
        "the records name this host in no role, and no recovery and no wait ran",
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

/// The words of `--ended`, each with the label it names: `none` for a first start, and the eight labels.
pub(crate) const LABELS: [(&str, Option<Label>); 9] = [
    ("none", None),
    ("stopped", Some(Label::Stopped)),
    ("rerun", Some(Label::Rerun)),
    ("held", Some(Label::Held)),
    ("deposed", Some(Label::Deposed)),
    ("retire", Some(Label::Retire)),
    ("refused", Some(Label::Refused)),
    ("retired", Some(Label::Retired)),
    ("fault", Some(Label::Fault)),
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

/// The word of [`LABELS`] that names `label`.
pub(crate) fn word(label: Option<Label>) -> &'static str {
    let listed = LABELS.iter().find(|(_, named)| *named == label);
    listed.map_or("none", |(word, _)| word)
}

/// The usage text: the one command line, its words and each status of [`ENDS`].
pub(crate) fn usage() -> String {
    let labels: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    let mut usage = format!(
        "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL\n  \
         N      the incarnation the starter assigns this run, a whole number above zero\n  \
         LABEL  the label of the volume's last end: {}\nexit status:\n",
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
