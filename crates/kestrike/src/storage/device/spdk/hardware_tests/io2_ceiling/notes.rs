//! What a characterization says to its operator: the note behind the cell's usage text, and what `RECORD` states of a writer or a mark that stays.

/// What a refused run prints behind the cell's usage text: how the entry departs from that text, and what the operator keeps while a run or a fio it left can write. Its paragraph on the device quotes one line of the help of `measure-judge` and the name that `fio-run` hands fio; both are words of `crates/kestrike-tools/src/tools/measure_judge.rs` and change with them.
pub(super) const NOTE: &str = "\
The shared usage text names the cell's own case. This entry characterizes the raw volume of the kind io2 under the
ids of another measure: it measures no cache and binds no device. Run the ignored case that was started here in
place of the case that text names, with that text's variables under the class characterization and no other, so
with no KESTRIKE_CELL_TARGETS, and with no KESTRIKE_CELL_STEP, which is refused. Beside them:
  KESTRIKE_CELL_ADMITTED_SERIAL
                             the serial of the volume to write, as the record that approved the volume states it
                             and not as the node shows it. The shared text calls it optional or names none, and
                             this entry refuses a run without it. An EBS volume's serial is its id less the
                             hyphen: the role that provisioned the volume to be overwritten by this run states it
  KESTRIKE_CELL_FIO          fio's program, an absolute path that holds no '=' and leads through no mount of
                             type proc, to a regular file with an execute bit of at most 268435456 bytes, outside
                             the names a run keeps in the state directory. Name fio 3.32 itself: measure-judge
                             fio takes the output of no other release, which it reads only behind the run, and
                             the run finds no writer that a launcher starts in another PID namespace
The run starts fio's program and the tools at KESTRIKE_CELL_TOOLS as root and writes in the state directory, so each
of the three paths is refused unless it is the resolved one, with no link in it, and root or the command's user owns
each entry on it, with no write for the group or others, on file systems of the types tmpfs, ext2 to ext4, xfs,
btrfs, f2fs, bcachefs and overlay with no ID mapping. A directory with the sticky bit passes while the entry below it
stands on its mount. fio-run opens fio's path again by its name, so keep the path, its mounts and the file as they
are until the writers' end. The path of the workload file is not held so: RECORD's workload_sha256 says which bytes
the run took.
KESTRIKE_CELL_DEVICE is the volume's kernel node, with no binding on record and one block of 4096 bytes behind the
span. Its serial is compared with the named one ahead of fio-run, the last time under the number of the node that
the run then holds open until it ends, and another volume is refused there. RECORD states that serial and that
number under device. The run does not hand this name to the tools. It makes a block node of its own with the held
number, cell-raw-node in the state directory, of mode 0600, and hands fio-run that one, which RECORD states under
device.handed and which the receipt has to name with its number. The kernel gives the number to no other device
while the run holds the volume open, so each open of that node in that time, by fio-run or by fio, reaches the named
volume, whatever stands at KESTRIKE_CELL_DEVICE by then. The run is refused ahead of its mark where the state
directory's mount is nodev, where the host makes no block node and where cell-raw-node stands already. It hands out
the name in KESTRIKE_CELL_DEVICE in the place of the node at none of them.
The run seals a copy of the file at KESTRIKE_CELL_TOOLS and states its digest, tools_sha256. It does not check what
that copy opens, and no check reads the serial of what fio writes. So start a run only with tools whose fio-run
hands fio the name of a descriptor that it holds of --device, and with none whose help does not say so. For such
tools alone
  \"$KESTRIKE_CELL_TOOLS\" \"$KESTRIKE_CELL_TOP\" measure-judge --help
prints a line that opens with \"FILE and JOBFILE each read /proc/self/fd/0/N\". The help states what the tools are
written to do and proves nothing of the file. Keep that file and its path unchanged from this check until the run
has ended. Other tools hand fio the node's name: fio opens it itself, and what takes the name ahead of fio's own
opens can be written. With the tools named here the name stays open to that up to fio-run's first open of it and no
longer: fio's standard input is fio-run's own descriptor directory, the name that fio is handed is /proc/self/fd/0/N
with N the held node's number in it, and a volume that takes the node's name later is not written through it. That
rests on the kernel leading the descriptor's name to the held node, which fio-run does not check, and on two facts
read of fio 3.32 alone: it keeps standard input as inherited, by processes and by threads, and opens a file name
with open(2). Such a fio-run opens the node's name twice more and writes through neither open: directly ahead of
fio's start and behind an exit 0 of fio. Where the name shows another file there or none, or is not read, it exits 1
with no receipt. Neither that exit nor RECORD's cut shows whether fio wrote: at every end of this command but exit
2, take whatever could have stood at the name at the tools' first open of it as written. Unless the tools that ran
are known to have handed fio the name of a descriptor that they held of --device, take whatever could have stood at
the name at any of fio's own opens as written as well. The node that those tools hold is the run's own,
cell-raw-node in the state directory.
So exit 0 shows that the volume written is the named one where the tools open the node that they are handed and
nothing that runs as root puts another entry at its name. Keep the tools file and its path unchanged until the run
has ended. Neither an exit 1 of fio-run nor RECORD's cut shows whether fio wrote: at every end of this command but
exit 2, take the named volume as written. Where RECORD's cut says that the writes may have reached another device,
take whatever could have stood at KESTRIKE_CELL_DEVICE or at cell-raw-node in that time as written as well.
The name in KESTRIKE_CELL_DEVICE is looked at once more behind fio-run. Where that look fails, no line prints and
RECORD's cut says that the writes may have reached another device.
KESTRIKE_CELL_LIMIT_S lies above the seconds of the raw run's five timed sections, three of durations.steady_s
and two of durations.saturation_s; the job that fills the span ahead of them takes its own time on top.
The state directory is of mode 0700 and root's. Its path holds no ';', no '#' and no control character, since
fio-run takes no device name with one. The directory holds no cell-owner and no cell-identity: the cell's pass that
empties it comes first, behind the proof that a device which was bound under it is handed back. A pass can take an
entry cell-unstopped away as well, and one that reads the entry refuses over it, so look for that entry ahead of the
pass and keep to what stands below on it. The run holds the directory's owner lock and takes no cell-lifecycle.lock.
The entry runs as root in the host's PID namespace.
The run writes the volume. It starts two commands of the sealed tools, each under the limit:
  measure-judge fio-run --workload W --device D --fio F --job J --output O --receipt R
  measure-judge fio --workload W --output P --receipt Q
D is the run's own node. W, P and Q are sealed copies of the workload file, of O and of R. J, O and R are
cell-raw-job, cell-raw-output and cell-raw-receipt in the state directory, each with a dot, the run's name, a dot
and the cycle behind it. They stay there, and a second run of one run and cycle is refused until each of them that
stands, and a .part file beside R where one stands, is moved away, which waits for the writers' end below. A receipt
that stands is no sign of it.
The writers' end is reached where this command has returned, fio-run and every fio it started have exited and no
process holds the node. From ahead of the run until then, behind a timeout or an interruption as well, the operator
keeps the state path, J, O, R, a .part file beside R, cell-raw-node, the name in KESTRIKE_CELL_DEVICE and fio's file
unchanged, and keeps off the volume every other host, every command of another state directory, the cell's fill and
check, and kestrike-bind with any state directory, which read no mark. Where the end cannot be shown, reboot this
host: a search for a process's name or its session shows no end of a fio.
Ahead of fio-run the entry cell-unstopped is written in the state directory with this boot's id. Under it every
command of the kind and of the cell that is given this directory and binds the volume is refused in this boot. The
run removes it where fio-run exited 0 and no process that it left in this PID namespace runs, and at a cut that it
knows started no tool: one ahead of the tools' runner, or the runner's refusal of a late start. At every other end
the entry stays, an error of the runner ahead of its start of fio-run among them. It can stay as well where this
command is killed ahead of its RECORD, and where its install failed and the removal behind it did not complete.
Take an entry that stands as the sign that a fio can still write the volume, or that a driver's stop was not proven,
with no fio at all: a kill of the tools at the limit ends no fio. What lifts it follows from its writer:
  RECORD states under unstopped that it is this run's own: a reboot of this host, or the removal by hand that RECORD
  offers, as it states there.
  Every other entry, one with no RECORD of its run or a cut one among them: a platform reset of this host and no
  kexec, ahead of the next bind, of a removal by hand and of a pass alike.
A reset or a reboot makes an entry that holds a boot's id stale. An entry of other bytes is refused in every boot, so
remove it by hand behind the reset. One that cannot be read or is no regular file is refused in every boot as well:
find what put it there first. Run no pass that empties the directory while a fio of the run can live.
unstopped also states a mark that this command could not confirm again, which may or may not stand: it keeps its
lock and writes the mark until it is confirmed, so leave it running. And it states a removal that did not complete.
The run removes cell-raw-node at each of its ends, and RECORD's cut says so where the removal failed. One that
stands behind this command was left by such an end or by a kill, and it refuses every later run in the directory: a
fio of that run can still write through it. Once the run no longer holds the volume, the kernel can give its number
to another one, and what opens the node then writes that one: detach no volume from this host and attach none to it
until the writers' end is reached. Keep to what stands above on cell-unstopped first, and remove the node by hand
once the writers' end is reached. A removal ahead of that end stops no writer that has opened it.
The run prints one MEASURE line for each id of its measure, with members.warm_install_run, and RECORD. A time stands
as measure-judge fio printed it. A rate is in body bytes a second: fio's bytes a second times the classes' bodies
over their whole blocks of 4096 bytes, at the workload's weights, rounded down; RECORD states both forms under
raw.rates. The classes of one whole-block length hold a whole percent of the weights, and rates.miss_share is above 0.
Both raw rates are taken with rates.concurrency requests in flight, and the writes' with one where rates.raw_flush is
true, as raw.depth states: they are what the volume gives under that demand and no maximum of the volume.
RECORD states the host's class and boot id under host, the volume's length under device, and the wall clock at the
run's begin and end. This run reads nothing of the rate that its volume was provisioned with, so the sheet of the
run states that rate from the provider's description.
RECORD is printed on standard output alone, so keep that output. This entry writes no cell-record and removes none,
so one that stands is of another run. RECORD holds this entry's own members and no other that the shared text names.
Exit 0 with the lines and RECORD. Exit 1 with RECORD and no line for a run that a tool, a check or the limit ended,
one that started no tool among them. Exit 1 with a line on standard error where standard output refuses a write,
where it has not taken the whole print an hour behind the run, where the time of the print's end is not read and
where no print starts: what it took is no result. The print's end is the clock's reading behind its last write, so a
print that ends past the hour is no result, also where standard output then holds every line of it.
So take a RECORD as a result at exit 0 alone. The directory's locks are held until the print is taken or the hour is
over, and are free behind it.
Exit 2 with this text for a refusal ahead of the mark or at its install. In a build over the cell of the kind's start
commit the wait behind a kill at the limit has no bound: where the killed tool does not leave the kernel, this command
stays past its limit with no RECORD, which is an end that is not proven.";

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

/// `RECORD`'s `unstopped` where the mark reads as the file this run lodged and the state path as the locked directory. Both are one look, so what the operator keeps begins ahead of the run and not at the record.
pub(super) const UNSTOPPED_NOTE: &str = concat!(
    "the end of fio-run is unproven: ",
    mark_words!(
        ", though no driver was stopped",
        "a reboot of the host lifts the mark, or the operator's removal of the entry once this run's command has \
         returned, they have exited and no process holds the node, where since ahead of this run no other command of \
         the cell has run in this state directory, the state path has named the same directory and nothing has \
         replaced, restored or changed the entry: the run read the path and the entry once; where one of these is \
         not known to hold, the entry can be another writer's, and a platform reset of the host, by no kexec, alone \
         lifts it"
    )
);

/// `RECORD`'s `unstopped` where it does not. The entry names no writer, so a removal by hand could lift another driver's mark.
pub(super) const UNOWNED_NOTE: &str = concat!(
    "the end of fio-run is unproven: ",
    mark_words!(
        "",
        "the entry holds this boot's id and is not read as the file this run lodged there, so its writer is unknown: \
         it can be the mark of a driver's stop that was not proven, and a platform reset of the host, by no kexec, \
         alone lifts it"
    )
);

/// `RECORD`'s `unstopped` where the state path is not read to name the locked directory, whoever wrote the mark. An entry at that path can be another run's, so no removal is offered.
pub(super) const MOVED_NOTE: &str = "the end of fio-run is unproven: the entry cell-unstopped stands in the directory that the run's lock holds, and \
     the state path was not read to name that directory, so a command given that path can read no such entry: the \
     operator keeps every command and every other host off the volume by hand until this run's command has returned, \
     fio-run and every fio process it started have exited and no process holds the node; an entry cell-unstopped at the \
     state path can be another run's and stays, and a platform reset of the host, by no kexec, alone lifts either";

/// What [`UNWRITTEN_NOTE`] takes behind it where the state path is not read to name the locked directory.
pub(super) const UNNAMED_NOTE: &str = "; the mark is written in the directory that the run's lock holds, and the state path was not read to name that \
     directory, so a command given that path can read no such mark once it stands";

/// `RECORD`'s `unstopped`, behind the cell's words, where the mark could not be written again.
pub(super) const UNWRITTEN_NOTE: &str = "the mark could not be written again when this record was made: the process keeps the owner lock and \
     writes the mark again until it stands, and ending it is a killed owner; until the mark stands no command is \
     refused by it, and fio-run or a fio it started can still write the volume";
