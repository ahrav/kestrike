//! The one table of the statuses `run` ends with, and the words of its command line.
//!
//! Each end of a `run` has one status, and the usage text lists them from the same table, so the status a
//! starter reads and the text an operator reads cannot differ. An incarnation's exit maps to an end by its
//! label: the closed set of labels holds eight, of which three park, and a park leaves through a stop or a
//! rerun, so the table holds no status for a label that parks.

use kestrike::failover::report::Ended as Label;
use kestrike::host::Exit;

/// How a `run` ended. An end's discriminant is its status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum End {
    /// A stop request ended the tenure, the bring-up or the park.
    Stopped = 0,
    /// The start ended short behind an accepted command line, configuration, key file and plan, ahead of
    /// every open.
    Failed = 1,
    /// The command line, the configuration, the key file or a value the start is planned from is refused.
    Refused = 2,
    /// The incarnation ended for a cause the next one resolves from the records, or left its park so.
    Rerun = 3,
    /// The sequence holds at the shard record's last known tenure.
    Held = 4,
    /// A later tenure of the shard exists.
    Deposed = 5,
    /// The incarnation ended on a fault.
    Fault = 6,
    /// The records name this host standby or in no role: this build runs no standby's wait, and no recovery
    /// ran.
    Waits = 7,
    /// A line of the incarnation was not written whole; the last line on standard error names the end.
    Unwritten = 8,
    /// A store request ended unknown or failed as unavailable: the cycle ended, and the next start follows
    /// a reset.
    Cycle = 9,
    /// A mark of the boot stands in the state directory that the start cannot tell stale: no memory was
    /// taken and no device touched.
    Marked = 10,
}

/// Each end with its status and the words the usage text gives it, in status order.
pub(crate) const ENDS: [(End, u8, &str); 11] = [
    (
        End::Stopped,
        End::Stopped.status(),
        "a stop request ended the incarnation",
    ),
    (
        End::Failed,
        End::Failed.status(),
        "the start ended short behind an accepted configuration, ahead of every open",
    ),
    (
        End::Refused,
        End::Refused.status(),
        "the command line, the configuration, the key file or a value the start is planned from is refused",
    ),
    (
        End::Rerun,
        End::Rerun.status(),
        "the incarnation ended, or left its park, for a cause the next one resolves from the records",
    ),
    (
        End::Held,
        End::Held.status(),
        "the sequence holds at the shard record's last known tenure",
    ),
    (
        End::Deposed,
        End::Deposed.status(),
        "a later tenure of the shard exists",
    ),
    (
        End::Fault,
        End::Fault.status(),
        "the incarnation ended on a fault",
    ),
    (
        End::Waits,
        End::Waits.status(),
        "the records name this host standby or in no role; this build runs no standby's wait, and no \
         recovery ran",
    ),
    (
        End::Unwritten,
        End::Unwritten.status(),
        "a line of the incarnation was not written whole; the last line on standard error names the end",
    ),
    (
        End::Cycle,
        End::Cycle.status(),
        "a store request ended unknown or failed as unavailable; the next start follows a reset",
    ),
    (
        End::Marked,
        End::Marked.status(),
        "a mark of the boot stands in the state directory: a process took its device in this boot and no \
         stop of it was proven, or the mark cannot be told stale; reboot the host before the next start",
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
    /// The end's status.
    pub(crate) const fn status(self) -> u8 {
        self as u8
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
         LABEL  the label of the volume's last end: {}\nexit status:",
        labels.join(", ")
    );
    for (_, status, words) in ENDS {
        usage.push_str(&format!("\n  {status}  {words}"));
    }
    usage.push_str(
        "\n  behind a start or a stop that leaves a device unproven the process does not end: it keeps its \
         custody and waits to be contained",
    );
    usage
}
