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
    /// that stood in no store call): the cycle ended, and the next start follows a reset.
    Cycle = 9,
    /// The run exits with `Marked` (status 10) before acquiring dataplane memory.
    Marked = 10,
    Planned = 11,
    /// A stop of a device was not proven on a listed host, inside the incarnation's stop, at a deadline or
    /// behind an unwind: the start's files and the mark of the boot stay.
    Left = 13,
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
        "a store request ended unknown or failed as unavailable, or the cycle's end is not proven, as \
         behind any panic the process contained; the run's line names what the next start follows: four \
         acts of its operator, or, where a device is left in reach of memory or the lift of the mark was \
         refused, the stop of the cycle's clients and a reset alone, since under the mark of the boot \
         that start, one run by hand with the unit down, proves the devices quiet or asks for a reboot \
         of the host ahead of the other acts",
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

/// The four acts of an operator ahead of a new store cycle's first start, each with its target and the
/// detach with the reading that shows it: none of them is checked by any code. [`NEW_CYCLE`] ends with
/// these words and each constant below it holds them, so no line names an act that another leaves out.
macro_rules! acts {
    () => {
        "the stop of each client of the ended cycle, a reset, the wipe of the volume's whole metadata \
         prefix, and the volume's detach from every host, read back in a listing of the volume that shows \
         no attachment left, with its attach and its bind anew"
    };
}

/// What the next start behind the end of a store cycle follows, where that end left no device in reach of
/// memory. The last line of such a run of one owner holds these words (`closed` of `start`), and the
/// supervisor's line behind status 9 ends with them, behind its clauses on the other ends. The table's words
/// for that status name neither the wipe nor the detach and send their reader to the run's line.
pub(crate) const NEW_CYCLE: &str = concat!(
    "the next start follows four acts of its operator: ",
    acts!()
);

/// How a mark of this boot is settled behind a cycle's end, and the acts behind it. The supervisor has
/// ended with status 9, and the unit stays down to the last act: under the unit a start whose proof passed
/// ends with status 10, and the supervisor's next child can serve over a volume that nobody wiped. A `run`
/// by hand ends at the mark, ahead of its incarnation, so its words behind the configuration reach no
/// record: the two that the line fills in are those of a supervisor's first child.
macro_rules! by_hand {
    () => {
        concat!(
            "one `kestrike-owner run --config FILE --incarnation N --ended none --takeover unsettled` \
             by hand, N any whole number above zero, with the unit down and on unchanged mappings: \
             under that mark it serves nothing, and it ends with status 10 behind a passed proof and \
             behind a refused one, so only its line that holds `lifted it` lets its operator go on; \
             where its line asks for a reboot of the host, keep the unit from starting at that boot \
             first, since behind a reboot the mark binds nothing and a unit that starts can serve over \
             a volume that nobody wiped; behind any other end of that run, read the mark again; behind \
             the lift or the reboot, with the unit still down and each client still stopped, follow \
             four acts of its operator, the reset among them made a second time: ",
            acts!(),
            "; only then start the unit"
        )
    };
}

/// What follows the end of a store cycle that left a device in reach of memory under the mark of the
/// boot (`left` of `start`). The proof reads the recorded controller and the recorded network function
/// under their bound claims: a detach takes that controller away, and the binder refuses a release and a
/// bind under the mark. A start that finds no mark goes on, so the mark is read ahead of the run. The
/// line's last words, which the guide finds it by, name a next start: the words say that it is that run.
pub(crate) const PROVEN_FIRST: &str = concat!(
    "the unit stays down behind this end, at which its supervisor ends with status 9, until the acts of \
     this line are done, and the next start that its last words name is the run by hand below and no \
     start of the unit: behind the stop of each client of the ended cycle and a first reset, and with \
     no detach, no release and no bind of the volume ahead of it, the proof of quiet devices comes \
     first; read that the entry cell-unstopped of the state directory holds this boot's id: where it \
     does not, start nothing, leave the mappings as they are and go by \
     docs/runbooks/failover/RB-hold-device.md on a stop that is not proven, since a start that finds no \
     mark proves nothing, goes on and can serve; where it does, the proof is ",
    by_hand!()
);

/// What follows a cycle's end behind a proven stop whose lift of the mark was refused (`settled` of
/// `start`): the mark can stand at its name or where the removal set it aside, or be gone.
pub(crate) const MARK_FIRST: &str = concat!(
    "the lift of the mark of this boot was refused, as this line's end says, so the mark comes first, \
     ahead of any detach, since the binder refuses a release and a bind of the volume under it, and the \
     unit stays down until the acts of this line are done: behind the stop of each client of the ended \
     cycle and a first reset, read the entries cell-unstopped and cell-unstopped.<pid>.aside of the \
     state directory: where none holds this boot's id, the four acts below follow with no run ahead of \
     them; where one does, the mark is settled by ",
    by_hand!()
);

/// What follows a cycle's end in a process that keeps its custody (`left` of `start`): it ends with no
/// status, so its supervisor reads its end alone as a child's death and starts the next child. The line's
/// last words ask for the end of the process (`KEPT` of `hold`), and these say by what.
pub(crate) const UNIT_FIRST: &str = concat!(
    "this process keeps its custody and ends with no status 9, so its supervisor lives and starts its \
     next child behind this process's end: end it, as this line's last words ask, by the stop of its \
     whole unit and not by a kill of this process alone, and wait for its end; then, with the unit \
     down, the next start follows four acts of its operator: ",
    acts!()
);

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
///   behind a cycle's end follows a reset. Every other end is followed by the next start.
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
