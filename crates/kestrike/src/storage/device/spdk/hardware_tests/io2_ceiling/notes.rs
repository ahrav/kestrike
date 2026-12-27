//! What a characterization says to its operator: the note behind the cell's usage text, and what `RECORD` states of a writer or a mark that stays.

/// What a refused run prints behind the cell's usage text: how the entry departs from that text, and what the operator keeps while a run or a fio it left can write.
pub(super) const NOTE: &str = "\
The shared usage text names the cell's own case. This entry characterizes the raw volume of the kind io2 under the
ids of another measure: it measures no cache and binds no device. Run the ignored case that was started here in
place of the case that text names, with that text's variables under the class characterization and no other, so
with no KESTRIKE_CELL_TARGETS, and with no KESTRIKE_CELL_STEP, which is refused. Beside them:
  KESTRIKE_CELL_ADMITTED_SERIAL
                             the serial of the volume to write, as the record that approved the volume states it
                             and not as the node shows it. The shared text calls it optional or names none, and
                             this entry refuses a run without it
  KESTRIKE_CELL_FIO          fio's program, an absolute path that holds no '=' and leads through no mount of
                             type proc, to a regular file with an execute bit of at most 268435456 bytes that root
                             or the command's user owns and that neither its group nor others can write, outside
                             the names a run keeps in the state directory. fio-run opens the path again by its
                             name and runs the program as root, so the path is refused where another account can
                             put an entry on it, one behind a link among them. Keep it so until the writers'
                             end. Use fio 3.32: measure-judge fio takes the output of no other release, which it
                             reads only behind the run
KESTRIKE_CELL_DEVICE is the volume's kernel node, with no binding on record and one block of 4096 bytes behind the
span. Its serial is compared with the named one once, ahead of fio-run, and another volume is refused there. fio-run
and fio then open the node by its name, so a volume that takes the name behind that check is written: the check of
the node behind fio-run withholds the lines and prevents no write.
KESTRIKE_CELL_LIMIT_S lies above the seconds of the raw run's five timed sections, three of durations.steady_s
and two of durations.saturation_s; the job that fills the span ahead of them takes its own time on top.
The state directory is of mode 0700 and root's, and holds no cell-owner and no cell-identity: the cell's pass that
empties it comes first. That pass takes an entry cell-unstopped away as well, so look for that entry ahead of the
pass and keep to what stands below on it. The run holds the directory's owner lock and takes no cell-lifecycle.lock.
The entry runs as root in the host's PID namespace.
The run writes the volume. It starts two commands of the sealed tools, each under the limit:
  measure-judge fio-run --workload W --device D --fio F --job J --output O --receipt R
  measure-judge fio --workload W --output P --receipt Q
W, P and Q are sealed copies of the workload file, of O and of R. J, O and R are cell-raw-job, cell-raw-output and
cell-raw-receipt in the state directory, each with a dot, the run's name, a dot and the cycle behind it. They stay
there, and a second run of one run and cycle is refused until each of them that stands, and a .part file beside R
where one stands, is moved away, which waits for the writers' end below. A receipt that stands is no sign of it.
The writers' end is reached where this command has returned, fio-run and every fio it started have exited and no
process holds the node. From ahead of the run until then, behind a timeout or an interruption as well, the operator
keeps the state path, J, O, R, the node's name and fio's file unchanged, and keeps off the volume every other host,
every command of another state directory, the cell's fill and check, and kestrike-bind with any state directory,
which read no mark. Where the end cannot be shown, reboot this host: a search for a process's name or its session
shows no end of a fio.
Ahead of fio-run the entry cell-unstopped is written in the state directory with this boot's id. Under it every
command of the kind and of the cell that is given this directory and binds the volume is refused in this boot. The
run removes it where fio-run exited 0 and every process that it left has ended, and at a cut that it knows started
no tool: one ahead of the tools' runner, or the runner's refusal of a late start. At every other end the entry
stays, an error of the runner ahead of its start of fio-run among them. It can stay as well where this command is
killed ahead of its RECORD, and where its install failed and the removal behind it did not complete.
Take an entry that stands as the sign that a fio can still write the volume, or that a driver's stop was not proven,
with no fio at all: a kill of the tools at the limit ends no fio. A reboot of the host lifts an entry that holds a
boot's id. Remove such an entry by hand only where RECORD offers that under unstopped, and as it states there. An
entry that holds no boot's id is refused in every boot, with no RECORD: reboot the host and then remove the file, as
that refusal says. Run no pass that empties the directory while a fio of the run can live, nor over an entry that no
RECORD of this run offers to remove, until the host is reset, by a platform reset and no kexec.
unstopped also states a mark that this command could not confirm again, which may or may not stand: it keeps its
lock and writes the mark until it is confirmed, so leave it running. And it states a removal that did not complete.
The run prints one MEASURE line for each id of its measure, with members.warm_install_run, and RECORD. A time stands
as measure-judge fio printed it. A rate is in body bytes a second: fio's bytes a second times the classes' bodies
over their whole blocks of 4096 bytes, at the workload's weights, rounded down; RECORD states both forms under
raw.rates. The classes of one whole-block length hold a whole percent of the weights, and rates.miss_share is above 0.
RECORD is printed on standard output alone, so keep that output. This entry writes no cell-record and removes none,
so one that stands is of another run. RECORD holds this entry's own members and no other that the shared text names.
Exit 0 with the lines and RECORD. Exit 1 with RECORD and no line for a run that a tool, a check or the limit ended,
one that started no tool among them. Exit 1 where standard output refuses a write: the lines ahead of it stand, RECORD
is missing or cut short, and such an output is no characterization; where cell-unstopped stands then, a reboot alone
lifts it. Exit 2 with this text for a refusal ahead of the mark or at its install. In a build over the cell of the
kind's start commit the wait behind a kill at the limit has no bound: where the killed tool does not leave the
kernel, this command stays past its limit with no RECORD, which is an end that is not proven.";

/// `RECORD`'s `limit` of a run that passed its limit.
pub(super) const LIMIT_NOTE: &str = "the command passed its limit and ended in process with exit 1";

/// Of a mark that stands: where it stands, what is refused under it, what reads no mark, and what lifts it.
macro_rules! mark_words {
    ($of:literal, $lift:literal) => {
        concat!(
            "the entry cell-unstopped stands in the state directory, and under it every command of the kind and of the \
             cell that is given this state directory and binds the volume is refused in this boot, in the cell's words \
             on an unproven stop",
            $of,
            "; a command given another state directory, another host \
             the volume is attached to, and the cell's fill and check read no mark, so the operator keeps them off the \
             volume by hand, from ahead of the run until this run's command has returned, fio-run and every fio \
             process it started have exited and no process holds the node; ",
            $lift
        )
    };
}

/// `RECORD`'s `fio_left`: the runner's error is not told from one ahead of the start, so the note states neither side.
pub(super) const FIO_LEFT_NOTE: &str = "the runner ended in an error at fio-run that cannot be told from one behind a start: if fio-run started, it and \
     every fio it started can still write the volume; unstopped states the mark";

/// What the cell's lift of the mark is handed where the writer's end is not proven.
pub(super) const UNPROVEN: &str = "the end of fio-run is unproven";

/// `RECORD`'s `unstopped` where the mark reads as the file this run lodged.
pub(super) const UNSTOPPED_NOTE: &str = concat!(
    "the end of fio-run is unproven: ",
    mark_words!(
        ", though no driver was stopped",
        "a reboot of the host lifts the mark, or the operator's removal of the entry once this run's command has \
         returned, they have exited and no process holds the node, where no other command of the cell has run in \
         this state directory since this record; where one has, a reboot alone lifts the mark; the operator \
         removes the entry only where the state path has named the same directory since this record; where a \
         mount, a link or a name on that path changed in between, a reboot alone lifts the entry"
    )
);

/// `RECORD`'s `unstopped` where it does not. The entry names no writer, so a removal by hand could lift another driver's mark.
pub(super) const UNOWNED_NOTE: &str = concat!(
    "the end of fio-run is unproven: ",
    mark_words!(
        "",
        "the entry holds this boot's id and is not read as the file this run lodged there, so its writer is unknown: \
         it can be the mark of a driver's stop that was not proven, and a reboot of the host alone lifts it"
    )
);

/// `RECORD`'s `unstopped` where the mark reads as that file and the state path leads elsewhere by then. An entry at that path is another run's, so no removal is offered.
pub(super) const MOVED_NOTE: &str = "the end of fio-run is unproven: the entry cell-unstopped stands in the directory that the run's lock holds, and \
     the state path does not name that directory any more, so a command given that path reads no mark of this run: the \
     operator keeps every command and every other host off the volume by hand until this run's command has returned, \
     fio-run and every fio process it started have exited and no process holds the node; an entry cell-unstopped at the \
     state path is another run's and stays, and a reboot of the host alone lifts this run's";

/// `RECORD`'s `unstopped`, behind the cell's words, where the mark could not be written again.
pub(super) const UNWRITTEN_NOTE: &str = "the mark could not be written again when this record was printed: the process keeps the owner lock and \
     writes the mark again until it stands, and ending it is a killed owner; until the mark stands no command is \
     refused by it, and fio-run or a fio it started can still write the volume";
