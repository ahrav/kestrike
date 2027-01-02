//! The one table of the statuses `run` ends with, and the words of its command line.
//!
//! Each end of a `run` has one status, and the usage text lists them from the same table, so the status a
//! starter reads and the text an operator reads cannot differ. A park leaves through a stop or a
//! rerun, so the table holds no status for a label that parks. A run that keeps its process has no end and no
//! status, and the usage text says so in one line behind the table's. [`exited`] is the supervisor's reading
//! of the same table: the label of an end and whether a next start follows it.
//!
//! One end of an invocation of `run` stands outside the table, since it is no end of the word: where the
//! binary's entry cannot set a write signal's action it tries no word and ends with status 1 (`answered` in
//! `main.rs`), and the table's words for 1 do not describe that end.

use kestrike::bind::supervise::Exited;
pub(crate) use kestrike::bind::supervise::TAKEOVERS;
pub(crate) use kestrike::bind::supervise::takeover_word;
use kestrike::failover::report::Ended as Label;
use kestrike::host::{Exit, Rerun};

/// How a `run` ended. An end's discriminant is its status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum End {
    /// The incarnation ended stopped, as a stop request ends a tenure or a park. A stop request inside a
    /// bring-up ends that bring-up held ([`End::Held`]).
    Stopped = 0,
    /// The start ended short behind an accepted command line, configuration and key file, with no device left
    /// in reach of memory and ahead of every open: ahead of its plan where the thread's permitted CPUs or its
    /// own CPU do not read or it is permitted no second CPU; at its storage or its output streams; at its
    /// thread's bind, its stop guard or the owner lock; at the mark's lay, a listed host whose boot id does
    /// not read among them; at the mappings, the assignment, the store's client or the incarnation's inputs;
    /// or at a bring-up that was refused with nothing in reach.
    Failed = 1,
    /// The command line, the configuration, the key file or a value the start is planned from is refused, or the build
    /// names another host as its builder.
    Refused = 2,
    /// The incarnation ended for a cause the next one resolves from the records, or left its park so.
    Rerun = 3,
    /// The sequence holds at the shard record's last known tenure, or the bring-up ended short of serving,
    /// as on a stop request: a bring-up that ends short of `Live` with no flip and no foreign format ends
    /// held, and the library withdraws a bring-up's storage on a stop request, which ends it so.
    Held = 4,
    /// A later tenure of the shard exists.
    Deposed = 5,
    /// The incarnation ended, or left its park, on a fault: a park that a failed turn clock's own stop ended
    /// is left on the clock's fault.
    Fault = 6,
    /// The records name this host standby or in no role: this build runs no standby's wait, and no recovery
    /// ran.
    Waits = 7,
    /// A line of the run was not written whole: the last line on standard error names the two handoffs'
    /// tallies, and the line ahead of it the end.
    Unwritten = 8,
    /// A store request ended unknown or failed as unavailable, or no proof stands that none did (the
    /// incarnation returned no store client, an exit of it unwound, or the process kept a panic, also one
    /// that stood in no store call): the cycle is lost, and no start follows until the part that the run's
    /// line names is done.
    Cycle = 9,
    /// The run exits with `Marked` (status 10) before acquiring dataplane memory.
    Marked = 10,
    Planned = 11,
    /// A stop of a device was not proven on a listed host, inside the incarnation's stop, at a deadline or
    /// behind an unwind: the start's files and the mark of the boot stay.
    Left = 13,
}

/// The part of a runbook that carries every act behind a lost store cycle, by its heading and its file. Each
/// line of such an end names it, and no line carries an act of its own: a last line is cut, or dropped
/// whole, where the part is not.
macro_rules! part {
    () => {
        "the part `A lost store cycle` of docs/runbooks/failover/RB-hold-device.md"
    };
}

/// What each line of a lost store cycle asks, the run's and its supervisor's: the stop of every act on
/// every host until the part is done. None of them is checked by any code.
macro_rules! stop {
    () => {
        concat!(
            "start, detach, release, bind and wipe nothing on any host, except as ",
            part!(),
            " orders it, until that part is done"
        )
    };
}

/// Each end with its status and the words the usage text gives it, in status order.
pub(crate) const ENDS: [(End, u8, &str); 13] = [
    (
        End::Stopped,
        End::Stopped.status(),
        "the incarnation ended stopped, as a stop request ends a tenure or a park; a stop request inside \
         a bring-up ends it held, with status 4",
    ),
    (
        End::Failed,
        End::Failed.status(),
        "the start ended short behind an accepted configuration and key file: the run's line says where, and \
         says what the next start does where a device was left in reach of memory",
    ),
    (
        End::Refused,
        End::Refused.status(),
        "the command line, the configuration, the key file or a value the start is planned from is refused, or \
         another host built this program",
    ),
    (
        End::Rerun,
        End::Rerun.status(),
        "the incarnation ended, or left its park, for a cause the next one resolves from the records",
    ),
    (
        End::Held,
        End::Held.status(),
        "the sequence holds at the shard record's last known tenure, or the bring-up ended short of \
         serving, as on a stop request",
    ),
    (
        End::Deposed,
        End::Deposed.status(),
        "a later tenure of the shard exists",
    ),
    (
        End::Fault,
        End::Fault.status(),
        "the incarnation ended, or left its park, on a fault",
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
        "a line of the run was not written whole; the last line on standard error names the tallies of \
         the two streams, and the line ahead of it the end",
    ),
    (
        End::Cycle,
        End::Cycle.status(),
        concat!(
            "a store request ended unknown or failed as unavailable, or the cycle's end is not proven, as \
             behind any panic the process contained; the run's line names the state that this end left, \
             and behind it ",
            stop!()
        ),
    ),
    (
        End::Marked,
        End::Marked.status(),
        "the mark of the boot in the state directory ended the start, with no memory of the dataplane \
         taken: a mark of this boot stands that no proven stop lifted, at its name or where a removal set \
         it aside, or the mark cannot be read, told stale or removed, or the directory cannot be listed \
         for it, or this start's proofs of each function the mappings record lifted the mark; the run's \
         line says which end it is, and names the reboot where one is asked; a proof that the line \
         names by a step has read its function, the volume's controller or the network function the \
         line names, and from step 6 on, as behind a lift, it can have written the controller's \
         disable or the network device's reset",
    ),
    (
        End::Planned,
        End::Planned.status(),
        "the serving tenure ended as planned: a roll at its bound, a restart request, or a transfer that \
         left the records naming the tenure; the next incarnation resolves its role from the records",
    ),
    (
        End::Left,
        End::Left.status(),
        "a stop of a device was not proven on a host that may run without an IOMMU, inside the \
         incarnation's stop, at a deadline or behind an unwind: a next start that finds the mark of the boot \
         proves the devices quiet or asks for a reboot of the host, and one that finds none goes on",
    ),
];

/// The supervisor's words behind status 9, behind its own clause on the child's status. They speak first of
/// a child's line that did not arrive whole or is another run's, and give no state of their own: the
/// supervisor takes its child's standard output and not the line of the child's end, which goes to standard
/// error and can be lost while the status arrives.
pub(crate) const UNREAD: &str = concat!(
    "where the child's own line of that end, which opens `kestrike-owner: run: the store cycle is lost` \
     on its standard error ahead of this line, is missing, cut or not to be told from another run's, \
     the state that the end left is not known; in every state no next child follows, and ",
    stop!()
);

/// What the end of a store cycle left, as the line of that end names it ahead of its stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    /// No device is left in reach of memory: each stop is proven, also where a later stage of the release
    /// is held, and the mark of the boot was lifted or none was laid.
    Released,
    /// The process ends with a device in reach of memory, under the mark of the boot.
    Reached,
    /// No device is left in reach of memory, and the lift of the mark was refused.
    Marked,
    /// The process keeps its custody and does not end.
    Kept,
}

impl Lost {
    /// The state's words in a line. Those of a kept custody name the one end of its process behind which no
    /// next child starts: its supervisor lives, and reads a kill of the process alone as a child's death.
    pub(crate) const fn words(self) -> &'static str {
        match self {
            Self::Released => "no device is left in reach of memory",
            Self::Reached => "a device is left in reach of memory",
            Self::Marked => "the lift of the mark of this boot was refused",
            Self::Kept => {
                "this process keeps its custody, which the stop of its whole unit ends and no kill of \
                 this process alone"
            }
        }
    }
}

/// The most bytes of its cause that the line of a lost store cycle holds. A handoff takes a line of 4,096
/// bytes or drops it whole (`LINE_BYTES` of `lines`), so a cause with no bound can take the stop and the
/// part away with it.
pub(crate) const CAUSE_BYTES: usize = 1024;

/// The line of a lost store cycle that left `state` behind `cause`: the state, the stop of every act and
/// the part, and the cause last, cut at [`CAUSE_BYTES`] on a character's boundary, with the cut told ahead
/// of it.
pub(crate) fn lost(state: Lost, cause: &str) -> String {
    let mut kept = cause.len().min(CAUSE_BYTES);
    while !cause.is_char_boundary(kept) {
        kept -= 1;
    }
    let cut = match kept == cause.len() {
        true => String::new(),
        false => format!(", cut to its first {kept} of {} bytes", cause.len()),
    };
    format!(
        "the store cycle is lost, and {}: {}; cause{cut}: {}",
        state.words(),
        stop!(),
        &cause[..kept]
    )
}

/// The words of `--ended`, each with the label it names: `none` where the last end left no label, at a first
/// start, and the labels. The table is the one table of the exit labels'
/// words, which the supervisor's shell holds (`kestrike::bind::supervise`).
pub(crate) use kestrike::bind::supervise::LABELS;
/// The word of [`LABELS`] that names a label.
pub(crate) use kestrike::bind::supervise::word;

impl End {
    /// The end's status.
    pub(crate) const fn status(self) -> u8 {
        self as u8
    }

    /// The end of an incarnation whose one exit is `exit` and whose park, where one ran, ended `left`. An
    /// exit that parks ends by its park's end. Where no park ran behind it, the incarnation lost its store
    /// client: by its label that is a rerun, and the run's reading of its cycle ends such a run with the
    /// cycle's status (`tenure::Cycle`). The stop behind such an exit was proven, since a `run` whose stop
    /// stays unproven does not end.
    pub(crate) fn of(exit: &Exit, left: Option<&Exit>) -> Self {
        match (exit, left) {
            (parked, Some(left)) if parked.parks() => Self::of(left, None),
            (Exit::Stopped, _) => Self::Stopped,
            (Exit::Held { .. }, _) => Self::Held,
            (Exit::Deposed, _) => Self::Deposed,
            (Exit::Fault(_), _) => Self::Fault,
            (Exit::Rerun(Rerun::Planned), _) => Self::Planned,
            (Exit::Rerun(_) | Exit::Retire(_) | Exit::Refused(_) | Exit::Retired, _) => Self::Rerun,
        }
    }
}

/// What the supervisor makes of the status a `run` it started ended with, where that start carried the label
/// `carried`: the label of the end, which the supervisor's record states and the next start carries, and
/// whether the supervisor starts no child behind it.
///
/// - A stop, a rerun, a hold, a deposal and a fault name their labels, and the end of a store cycle names a
///   fault.
/// - A start that ended short, a refusal and a start the mark of the boot refused ran no incarnation, so the
///   label of the volume's last end stands: the label that start carried.
/// - A waiting role ended with no exit of the closed set, the status of a line that was not written whole
///   hides the exit, and a status outside the table is no end of `run`: each names no label.
/// - Behind a refusal and behind the end of a store cycle the supervisor starts no child, and each waits for
///   an operator: no restart changes a refused configuration, key file or value of the start, and the start
///   behind a cycle's end follows a reset, by the part that its line names: no start follows until that part
///   is done. Every other end is followed
///   by the next start.
pub(crate) fn exited(status: i32, carried: Option<Label>) -> Exited {
    let listed = ENDS
        .iter()
        .find(|(_, listed, _)| i32::from(*listed) == status);
    let end = listed.map(|(end, ..)| *end);
    let label = match end {
        Some(End::Stopped) => Some(Label::Stopped),
        Some(End::Failed | End::Refused | End::Marked) => carried,
        Some(End::Rerun | End::Planned) => Some(Label::Rerun),
        Some(End::Held) => Some(Label::Held),
        Some(End::Deposed) => Some(Label::Deposed),
        Some(End::Fault | End::Cycle) => Some(Label::Fault),
        Some(End::Waits | End::Unwritten | End::Left) | None => None,
    };
    Exited {
        label,
        last: matches!(end, Some(End::Refused | End::Cycle)),
        planned: end == Some(End::Planned),
    }
}

/// The usage text: the one command line, its words and each status of [`ENDS`].
pub(crate) fn usage() -> String {
    let labels: Vec<&str> = LABELS.iter().map(|(word, _)| *word).collect();
    let mut usage = format!(
        "usage: kestrike-owner run --config FILE --incarnation N --ended LABEL --takeover STATE\n  \
         N      the incarnation the starter assigns this run, a whole number above zero\n  \
         LABEL  the label of the volume's last end: {}\n  \
         STATE  the starter's reading of the takeovers of the volume's earlier runs: {}, or {} where it \
         keeps one or does not know one's outcome\nexit status:",
        labels.join(", "),
        takeover_word(false),
        takeover_word(true)
    );
    for (_, status, words) in ENDS {
        usage.push_str(&format!("\n  {status}  {words}"));
    }
    usage.push_str(
        "\n  behind a start or a stop that leaves a device unproven on a host with an IOMMU the process does \
         not end: it keeps its custody, and its line asks for its end, behind the end of its store cycle \
         by the stop of its whole unit",
    );
    usage
}
