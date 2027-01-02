//! The ignored case `characterize` of the kind `io2`: the raw volume's figures under the kind's own workload, each printed under the id of the target row it bounds. Under the class `characterization` it starts `measure-judge fio-run` on the volume's kernel node and then `measure-judge fio` with that run's receipt, both through the cell's tools runner from the sealed tools, and prints eight `MEASURE` lines and a `RECORD`. It measures no cache and binds no device: the volume stands on the kernel's driver, and the run holds the state directory's owner lock to its end, so no command of the cell that is given the same state directory binds the volume while the run lives. The lock does not outlast the run, and the runner's kill of the tools program ends no fio. So the run stands under the cell's mark of an unproven stop, the entry `cell-unstopped` of the state directory, from ahead of `fio-run` to an end at which the runner read the exit of `fio-run` as 0, or to a cut that this case knows started no tool: a cut ahead of the runner, or the runner's refusal of a late start. Every other error of the runner, one ahead of its spawn of the tool included, and an exit of `fio-run` other than 0 leave the end of `fio-run` unproven: there the run prints its `RECORD`, keeps its lock until a mark of this boot stands, and leaves the mark; the cell's probe refuses under it every command that is given this state directory and binds the volume in this boot, and `RECORD` says so. `RECORD` offers the operator's removal of the entry only where the run reads it as the file it lodged: an entry of this boot's id that is another file is stated as a mark whose writer is unknown, which a reboot alone lifts. The operator removes the entry only where the state path has named the same directory since that `RECORD`; where a mount, a link or a name on that path changed in between, a reboot alone lifts the entry. A command given another state directory, another host the volume is attached to, and the cell's `fill` and `check` read no mark: the operator keeps them off the volume from ahead of the run until the later of this command's return and the writers' end, at which `fio-run` and every fio process it started have exited and no process holds the node.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::inputs::{Inputs, USAGE, Workload};
use super::super::cell::json;
use super::super::cell::measure::{
    Checked, MARK_PAUSE, Reads, Stopped as Custody, checked, clock_us, collides, custody_begun,
    custody_ended, inside, mark_written, marked as mark_refused, node_serial, queued, regular,
    sealing_inputs, settled, shown_attribute, state_rule, tagged,
};
use super::super::cell::owner::FORM;
use super::super::cell::record::{Binding, Ended, IDENTITY, LOAD_SOURCE, membered};
use super::super::cell::said;
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, Hashed, MEASURES, MEASURES_BYTES, Pinned, Printed, Tools, children_awaited,
    limits_as_errors, relayed, sha256_of, sha256_within, tool,
};
use super::admission::admitted;
use super::cell_form::{device, fitted, path_of, refused, unresolved};
use super::measure::{
    AdmittedDir, GUARDED_ELSEWHERE, aliased_input, colliding_input, load, locked_input, reread,
    reserved, reserved_input, serial_named, serial_reader, stepped, unmarked,
};
use super::relay::{CAPTURED, SUFFIX, clipped, renamed};
use super::tenure::identity;
use crate::storage::warm_cycle;

/// The raw figure that bounds each measure of the kind's rows, by the judge's names: a hit's rows take the raw read figures and a fill's the raw write figures. The rows stand in the order the judge prints the arm "none"'s measures, which is the order the case `measure` relays them in.
pub(super) const RAW: [(&str, &str); 5] = [
    ("hit-latency-p50", "raw-read-p50"),
    ("hit-latency-p99", "raw-read-p99"),
    ("fill-latency-p99", "raw-write-p99"),
    ("hit-throughput", "raw-read-rate"),
    ("fill-throughput", "raw-write-rate"),
];

/// The names of the three files a run leaves in the state directory, each with the run's name and cycle behind it: the fio-job text, fio's output and the receipt that binds the two to the run.
pub(super) const JOB: &str = "cell-raw-job";
pub(super) const OUTPUT: &str = "cell-raw-output";
pub(super) const RECEIPT: &str = "cell-raw-receipt";

/// The name the tools runner stages the output of `fio-run` under.
const RUN: &str = "cell-raw";

/// The most this case accepts of one of the run's files: the judge's own bound of a fio output. A read takes one byte more than this as a probe, and a file that gives that byte is refused with nothing of it accepted.
const RAW_BYTES: usize = 1 << 24;

/// The most this case hashes of fio's program: a file longer than this is refused by fio's variable from its length, with no byte read.
pub(super) const FIO_BYTES: u64 = 1 << 28;

const LIMIT_NOTE: &str = "the command passed its limit and ended in process with exit 1";

/// The cell uses this state-directory entry to mark an unproven stop.
const MARK: &str = "cell-unstopped";

/// What the note on a mark that stands says of it: where it stands, what is refused under it, what reads no mark, and what lifts it.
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

/// The note of [`Writer::Left`] under `fio_left`: but for the refusal of a late start, an error of the runner at `fio-run` can lie ahead of the start or behind it, and the note says so without stating a capture or a kill. Where `fio-run` started, it and every fio process it started can still write the volume. `unstopped` states the mark.
const FIO_LEFT_NOTE: &str = "the runner ended in an error at fio-run that cannot be told from one behind a start: if fio-run started, it and \
     every fio it started can still write the volume; unstopped states the mark";

/// What the mark's lift is handed where the end of `fio-run` is not proven, and what `RECORD` states of a mark that stays.
const UNPROVEN: &str = "the end of fio-run is unproven";
const UNSTOPPED_NOTE: &str = concat!(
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

/// The entry identifies only the boot. If [`state::own`] finds a different file than the one this run lodged, or fails, the writer of the current-boot mark remains unknown, and `RECORD` states this note: only a host reboot lifts the mark.
const UNOWNED_NOTE: &str = concat!(
    "the end of fio-run is unproven: ",
    mark_words!(
        "",
        "the entry holds this boot's id and is not read as the file this run lodged there, so its writer is unknown: \
         it can be the mark of a driver's stop that was not proven, and a reboot of the host alone lifts it"
    )
);

/// What `RECORD` states behind the cell's words on a mark that could not be written again at an unproven end, when the record is printed: the run then keeps its lock and writes the mark again.
const UNWRITTEN_NOTE: &str = "the mark could not be written again when this record was printed: the process keeps the owner lock and \
     writes the mark again until it stands, and ending it is a killed owner; until the mark stands no command is \
     refused by it, and fio-run or a fio it started can still write the volume";

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry characterizes the raw volume of the kind io2: it
measures no cache and binds no device. Run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2::characterize::characterize --nocapture
with that text's variables as the case measure of this module takes them, under the class characterization
and no other, so with no KESTRIKE_CELL_TARGETS, and with
  KESTRIKE_CELL_FIO          fio's program, an absolute path that holds no '=', which fio-run refuses in
                             the program it starts, and whose resolution meets no entry on a mount of
                             type proc of this process's mount list, /proc/self/mountinfo, which
                             fio-run refuses as well, to a regular file with an execute bit of at most
                             268435456 bytes, outside the names the cell keeps in the state directory
                             and outside the names of the measure case's capture samples and receipt there,
                             at which no shared input stands either; it is read under the command's limit, which
                             the read asks ahead of each block: a limit that has passed at such an
                             asking refuses the command by KESTRIKE_CELL_LIMIT_S with exit 2 and no
                             RECORD, and one that passes behind the read's last asking ends no read: a
                             run that then reaches the reading ahead of fio-run starts no tool and
                             ends with exit 1 and RECORD; and
                             measure-judge fio takes the output of fio 3.32 alone, which it reads behind
                             the run: a fio of another release fills the span and yields no line
The shared input check runs whole, so a shape or a CPU set it refuses for the cache is refused here as well.
KESTRIKE_CELL_ADMITTED_SERIAL holds in the baseline's executor as well, whose shared text does not name it: the
serial the caller admitted for the volume, 1 to 20 printable ASCII characters with no space and no =. A value
of another form is refused by that name ahead of the state directory. The device probe refuses by
KESTRIKE_CELL_DEVICE, ahead of every tool, a node whose serial reads otherwise. It compares the serial at that
one reading, so the operator's duty below on the node's name stands. Unset, it compares nothing, and the run
takes the volume at the device's name.
KESTRIKE_CELL_LIMIT_S is refused at or below the seconds of the raw run's five timed sections, three of
durations.steady_s and two of durations.saturation_s; the job that fills the span ahead of them takes its own
time on top, so set the limit well above that sum. Ahead of fio-run the limit is read once: a run that has
less than that sum left at that reading starts no tool, ends with exit 1 and has written no byte of the
volume. The reading holds for its moment alone: it is no promise that the sum is left when the tool starts,
or that the run ends inside its limit.
KESTRIKE_CELL_DEVICE is the volume's kernel node. The run is refused where the state directory records a
binding of the volume, bound or stale: the cell's stop, or its pass that empties the state directory, comes
first. It is refused by KESTRIKE_CELL_BYTES where the volume holds no block of 4096 bytes behind that span,
as the measure case refuses such a volume. Ahead of every tool the node at the device's name is opened once,
with no link followed, and held to the volume the probe read: a block device whose number is the one the
kernel shows under the volume's name and whose serial is the probe's, by the attributes of that one open,
with no byte of the volume read. fio-run is handed the node's name and
opens it itself, so a node put at the name between that check and the tool's open is written; behind
fio-run the node at the name is read again and held to the same number and serial, and the receipt's
device, which fio-run read through its own opens of the name, is held to a block device of that number: a
run whose fio-run opened a node of another type or number, and a run behind which the name shows another
volume, prints no line. fio opens the name itself and the receipt states no serial, so a node that stood at
the name for fio's open alone is not seen, and the write is not prevented: the operator keeps the node's
name on the volume until the later of this entry's return and the writers' end, at which fio-run and every
fio process it started have exited and no process holds the node. The writers' end can be later than this
entry's return, and the duty holds also for a run that ends with no receipt, a timeout or an interruption.
The run takes the guard of this module's runs on the state directory and then its owner lock, and holds
both to its end. The directory the lock holds is one of mode 0700 that root owns, by the cell's rule of a
state directory, and it holds no owner file, cell-owner: this entry writes the volume and retires no owner
file, so the cell's pass that empties the state directory comes first where one stands. It holds no identity
record, cell-identity, either: a run of the cell that claimed the directory can have passed its probe and
not yet bound the volume, and no mark installed behind that probe would refuse it, so the same pass comes
first there as well. An owner file of another state directory is not read. The entry runs as root in the
host's PID namespace.
Under that lock and ahead of the volume's probe the run compares the device and inode of each level of each
shared input path and of fio's program, and of each level of the target of a link a path leads through, with
the reserved entries of the directory the lock holds and with every entry of the cell's device directory,
/var/lib/kestrike-cell. An input that is such an entry, lies below one or is reached through a link that is
one is refused by its variable, fio's program by KESTRIKE_CELL_FIO, with exit 2, whatever spelling leads
there: a hard link, another mount of the state directory and a link at a staging name read the same numbers.
Two of the reserved entries end the run ahead of this comparison: where cell-owner or cell-identity stands
in the directory the lock holds, the run is refused by KESTRIKE_CELL_STATE, so an input or a fio program
that reaches one of the two under another spelling than the state path's is refused by that variable and
not by its own.
The reserved entries of the state directory are cell-record, cell-samples, cell-samples-capture, cell-receipt,
cell-identity, mappings, cell-unstopped, cell-owner, cell-owner-scope, cell-release, cell-discard,
soak-store, soak-store.kept, soak-store.removed, soak-store.retiring and soak-store.keeping, each also with
.tmp behind its name; mappings, mappings.tmp and
bind.lock inside cell-release; every entry inside soak-store, soak-store.kept and soak-store.removed, the
store's records; and every entry whose name ahead of its first dot is soak-store. An input with
a level that cannot be read, otherwise than as a missing entry, or whose path leads through more than forty
links nested one in another, is refused by its variable as well. A reserved entry that cannot be read, a
device directory that stands and cannot be listed among them, refuses the run by KESTRIKE_CELL_STATE.
Under its guard and ahead of that lock, the run compares each shared input and fio's program in the same way
with the entry at bind.lock in the state directory, the owner lock's file: an input that is that entry or is
reached through it is refused by its variable, fio's program by KESTRIKE_CELL_FIO, with exit 2, with no lock
taken and the entry's mode as it stood. In a candidate's executor the lock's acquisition sets that file's mode
to 0600; in the baseline's executor, over the start form of the cell, it sets no mode on a lock file that
stands.
The run writes the volume: fio's first job fills the first sizes.volume_gib GiB, and the jobs of two more
sections write there.
It starts two commands of the sealed tools, each under the command's limit:
  measure-judge fio-run --workload W --device D --fio F --job J --output O --receipt R
  measure-judge fio --workload W --output P --receipt Q
W is a sealed copy of the workload file's bytes as this entry read them behind the input check: they equal,
byte for byte, its read ahead of the check, and they parse to the workload the check admitted. Both
commands are handed it, so the span that fio-run writes comes from those bytes, whatever stands at the
file's name by then.
J, O and R are cell-raw-job, cell-raw-output and cell-raw-receipt in the state directory, each with a dot,
the run's name, a dot and the cycle behind it. fio-run takes new names, and stages the receipt under R with
.part behind it: where one of the four stands in the directory the lock holds, a link that leads nowhere
among them, this entry is refused with exit 2 by the cycle's variable, ahead of its mark and of every tool,
and removes nothing, so a second run
of one run and cycle needs the first one's files moved away, a .part file that an ended fio-run left among
them. A name that comes to stand behind that check is the tool's to refuse: the run ends with exit 1, and
its mark stays. J, O and R stay in the state directory behind the run, and the operator keeps them, and the
state path with its ancestors, unchanged from the start of fio-run until the later of this entry's return
and the writers' end: behind an exit 0 of fio-run this entry reads fio's file and then O, R and J, each
once, ahead of its return.
fio-run starts fio by the path of KESTRIKE_CELL_FIO. Behind fio-run the file at that path is read again,
under the limit, and held to the digest of the input check. Each of the two reads hashes the bytes it reads
up to the file's end, at most the length the file had at its opening, and reads one byte more as a probe of
growth, and a file that grew is refused.
The two reads stand around the run of fio-run and do not pin the image that ran: a file replaced and put
back between them is not seen. The operator keeps fio's path and its bytes unchanged from the input check
until that same end. RECORD's digest of fio is the input check's; only a run that reached and passed the
read behind fio-run read the file a second time and found it equal.
Behind fio-run this entry reads J, O and R once, through the directory its lock holds, and seals what it
read of O and R: P and Q are those sealed copies. The receipt is held to the digests of W, of P and of the
saved job text J ahead of the judge; J is hashed for that comparison alone, and neither sealed, handed to
the judge nor stated in RECORD by a digest.
The receipt is held as well to the names of F, D, J and O as this entry handed them to fio-run, so a receipt of another run or
cycle gives no line; equal names authenticate no receipt. The judge is handed P and Q, and RECORD states their digests, so the lines are of the bytes the digests
name. A change of O or R behind that read reaches neither the judge nor RECORD.
Ahead of fio-run this entry writes cell-unstopped in the state directory, the cell's mark of an unproven
stop, with this boot's id. It removes the mark behind the two commands, still under its lock, only where the
runner read the exit of fio-run as 0 or at a cut this entry knows started no tool: a cut ahead of the
runner, or the runner's refusal of a late start. At every other end the mark stays: every other error of
the runner at fio-run, one ahead of its spawn of the tool included, which this entry does not tell from an
error behind a start; the limit in fio-run; an exit of fio-run other than 0; and an exit the runner could
not read. At such an end this entry prints RECORD and then keeps its guard and its lock and writes the mark
again until a mark of this boot stands in the directory the lock holds, past the command's limit where it
takes that long; ending the process ahead of that is a killed owner. The runner ends a tool at the command's
limit, or where it cannot capture the tool's output, by a kill
of the tools program alone. That kill is an attempt and ends no fio: fio-run and every fio it started can
still write the volume while this entry returns and releases its lock.
An exit of fio-run other than 0 is also what each refusal of fio-run ahead of fio's start gives, and this
entry makes only some of those refusals itself ahead of its mark: behind each of the others the run ends
with exit 1 and the mark stands on a volume that no job wrote, and the operator lifts it as RECORD offers
under unstopped, or by a reboot. By their class those others are the workload's, fio-run's rules of fit for
the workload's sizes and its span and a class of large_object_bytes of weight 0; the host's, a mount list
that fio-run's own reads refuse, a kernel before 5.8, an ignored SIGCHLD, and a path it is handed that
meets a mount of type proc or an entry on a device that no row of the mount list names; and the device's
and the program's, a device that is mounted or held open exclusively, one shorter than the span, a device
name that gives fio no word, and a program whose first line is neither the ELF magic nor a #! line.
Under the mark every command of the kind and of the cell that is given this state directory and binds the
volume is refused in this boot, in the cell's words on an unproven stop, though no driver was stopped: this
entry, the case measure of this module, and the cell's measure, start, tenure and release. A reboot of the
host lifts the entry. The entry holds a boot's id and no word of its writer: one that a measure run's tenure
left behind a driver's stop that was not proven is lifted by a reboot alone. The operator removes it only
where a characterization's RECORD offers its removal under unstopped, which it does where that run read the
entry as the file it lodged, once that characterization has returned, fio-run and every fio process it
started have exited and no process holds the node, and where no other command of the cell has run in that
state directory since that RECORD; where one has, a reboot alone lifts the entry. The operator removes the
entry only where the state path has named the same directory since that RECORD; where a mount, a link or a
name on that path changed in between, a reboot alone lifts the entry. The removal comes behind
the return alone: behind RECORD this entry installs the mark again where it is absent, so an entry removed
ahead of the return stands again. An entry of this boot's id that the run does not read as the file it lodged, another writer's
among them, is stated under unstopped as a mark whose writer is unknown, with no removal offered. The record
reads the entry at its own moment and names no file: an entry that another writer puts at the name behind
the record is not told from it. This entry is refused with exit 2 where the mark stands with this boot's id
at its start,
and where the file at its name holds no boot's id; a mark of another boot is removed and written anew.
Where the install of the mark fails behind its link, as where the sync of the state directory fails, this
entry removes the file it linked and is refused by KESTRIKE_CELL_DEVICE with exit 2, with no RECORD and no
tool started. Where that removal fails as well, the refusal says that cell-unstopped stays: the entry can
then stand with this boot's id on a volume that no job wrote, it refuses every later command that reads the
mark in this boot, and no RECORD offers its removal, so a reboot of the host lifts it.
What the mark does not cover: a command given another state directory for the same volume reads no mark;
the cell's fill and check do not read it; a pass that empties the state directory removes it; and the runner
ends one process and no process group. The mark, the guard and the owner lock exclude the commands given
this state directory alone, on this host: the operator keeps every other state directory, and every other
host the volume is attached to, off the volume from ahead of the run until the later of this entry's return
and the writers' end.
RECORD's unstopped alone states the mark: that it stands behind the run, as the file this entry lodged or
as an entry of this boot's id whose writer is unknown; that it could not be written again
when the record was printed, in which reading no command is refused by it until this entry's rewrite holds;
or that its removal at a proven end did not complete, in which the entry may or may not stand and the run
ends with exit 1 and no line. fio_left
states the writer alone: that the runner ended in an error at fio-run that cannot be told from one behind a
start, so that fio-run or a fio it started can still write the volume if fio-run started. fio_left stays
null behind an exit of fio-run other than 0, which is
the tool's own end: fio-run ends so where it cannot read fio's exit, with its own words on its error stream
that fio may have written the device. So a null fio_left and this entry's return are no proof that every
writer stopped; the mark stays there as well.
The run prints eight MEASURE lines, each under the id of the target row its raw line bounds, with
members.warm_install_run: raw-read-p50 as hit-latency-p50 and hit-latency-p50-capture, raw-read-p99 as
hit-latency-p99 and hit-latency-p99-capture, raw-write-p99 as fill-latency-p99, raw-read-rate as
hit-throughput and hit-throughput-capture, and raw-write-rate as fill-throughput. A latency line carries the
raw line's value, low and high as measure-judge fio printed them. The raw jobs move whole blocks of 4096
bytes and a rate row counts the bytes of bodies, so a rate line carries the raw rate in body bytes a second:
fio's bytes a second times the sum of the classes' bodies over the sum of their whole-block lengths, at the
workload's weights, rounded down. The factor takes the kind's weights, so a printed rate is the body bytes a
second that the kind's mix carries at fio's byte rate, and it is exact where the job's requests hold the
classes at those weights; low and high are the converted extrema that the raw judge printed: fio's least and
greatest window in which bytes completed, each widened where needed to hold the whole-job rate, so neither
is promised to be the rate of one window. The conversion is the same for every run and
adjusts no figure to a check. The tools take each whole-block length's share in whole percents and pace each
length of a paced section as a job of its own at that share, so a workload whose weights give a length no
whole percent is refused by the workload's variable: its raw jobs would draw another mix. A workload whose
rates.miss_share is 0 is refused by the workload's variable as well: the raw run would have no write to
measure. fio-run refuses such a workload, and a path of fio's program through a mount of type proc, before it
starts fio, with an exit that this entry reads as an end of fio-run that is not proven; so this entry refuses
both with exit 2 ahead of the state directory's creation, with no mark written and no tool started. fio-run
refuses in the same way a run whose mount list it cannot read or reads as longer than 1048576 bytes, so this
entry refuses KESTRIKE_CELL_FIO with exit 2 where its own read of that list fails, where the list is longer
than that bound and where the entry at the list's name is no regular file, with no mark written and no tool
started; it reads the list ahead of the state directory's creation and once more ahead of its read of fio's
program.
RECORD states form, the run, the cycle, the kind, the seed, the class, the commit, the digests of the test
executable, of the sealed tools and of the workload file, rustc, the load averages with their source at the
start and the end, under working the open-loop rate the tools pace the rated jobs from, the device's node
and serial with device.rdev, the device number the node was held to ahead of the run, as one whole number,
fio's path and the digest of its file, warm.install_run, and under raw the three files' names,
the digests of the output and of the receipt as this entry read and sealed them behind fio-run, the seven
lines the judge printed, and under raw.rates the two sums, bodies and blocks, with fio's own figures and the
printed ones for each of the two rate lines. The digests and the lines are null unless both tools ended with exit 0
and each check this entry makes around their runs held; they stand in a run that the limit ended behind the
judge or whose raw lines lack a row's counterpart. rates is null in a run that printed no line. measures is
the count of the lines printed, cut states what ended a run early, limit that the run passed its limit,
fio_left that the runner ended in an error at fio-run that cannot be told from one behind a start,
unstopped that the mark cell-unstopped
stands behind the run, could not be written again when the record was printed, or was under a removal that
did not complete, and
exit the run's status. The record is printed and not
published in the state directory.
Exit 0 with the eight lines and RECORD; exit 1 with RECORD and no MEASURE line for a run that a tool, a
check or the limit ended. Exit 1 also where standard output refuses a write: the lines written ahead of the
refused write stand, RECORD can be missing or cut short, and such an output is no characterization. Exit 2
with this text for a refused variable, class, kind, state or device, for a limit that ends the input
check's read of fio's program, for a mark of an unproven stop that
stands at the start, and for a caller that is not root in the host's PID namespace.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("characterize: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The class this case runs under: `characterization` alone, the raw volume's. Every other class is the cache's, which the case `measure` takes.
pub(super) fn class_admitted(class: &str) -> Result<(), String> {
    match class {
        "characterization" => Ok(()),
        _ => Err(
            "KESTRIKE_CELL_CLASS: this entry characterizes the raw volume, under the class characterization alone"
                .to_owned(),
        ),
    }
}

/// What one read of the regular file with an execute bit at `path` gave, through one descriptor and with `timely` asked ahead of each block: [`Hashed::Whole`] with the SHA-256 of the bytes its reads returned up to the file's end, at most the length the file had at its opening, [`Hashed::Longer`] for a file that grew under the read, and [`Hashed::Late`] where `timely` refused a block. The digest takes no byte past the length the file had at its opening, and it is of what the reads returned, which a writer of the file can change under them; the read takes one byte more as a probe of growth, which enters no digest. `None` for another entry, for a file with no execute bit, for one above [`FIO_BYTES`] by its length at the opening, and for one that cannot be read.
pub(super) fn executable_sha256(path: &Path, timely: &mut dyn FnMut() -> bool) -> Option<Hashed> {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let file = opened.ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 || meta.len() > FIO_BYTES {
        return None;
    }
    sha256_within(&file, meta.len(), timely).ok()
}

/// fio's program: the absolute path `KESTRIKE_CELL_FIO` names and the SHA-256 of the file there, read under `clock` as the read of fio's file behind `fio-run` is. The variable is refused by its name where it is unset or no absolute path in UTF-8 with no `=` that resolves outside procfs, or where the process's mount list cannot be read, is longer than the bound of its read or is no regular file ([`fio_named`]), where the path stands at or below a name the cell's run writes in the state directory `state` or that check cannot read, where it stands at or below a name the module's measure case publishes its capture samples or its receipt under there, which that case's next run removes as an earlier run's, and where the entry is no regular file with an execute bit of at most [`FIO_BYTES`], grew under the read or cannot be read. A read that the command's limit ends is refused by the limit's variable.
pub(super) fn fio_of(
    var: &dyn Fn(&str) -> Option<OsString>,
    state: &Path,
    (clock, limit_us): Clock<'_>,
) -> Result<(PathBuf, String), String> {
    let path = fio_named(var)?;
    fio_placed(state, &path)?;
    let refused = |rule: &str| refused("FIO", &path.display().to_string(), rule);
    match executable_sha256(&path, &mut || inside(clock(), limit_us)) {
        Some(Hashed::Whole(sha256)) => Ok((path, sha256)),
        Some(Hashed::Late) => {
            Err("KESTRIKE_CELL_LIMIT_S: the limit passed in the read of fio's program".to_owned())
        }
        Some(Hashed::Longer) => Err(refused("a file that keeps its length under the read")),
        None => Err(refused(&format!(
            "a regular file with an execute bit of at most {FIO_BYTES} bytes that the command reads"
        ))),
    }
}

/// Whether fio's program at `path` stands clear of the state directory `state`: at or below no name the cell's run writes there, which that check holds as taken where it cannot read it, and at or below no name of the measure case's capture samples or receipt, by the entry of any level of the path or of a link's target it leads through. A path that is not clear is refused by fio's variable, and a state directory that cannot be resolved by the state's. The driver asks it of the state path ahead of the lock and again of the directory the lock holds.
pub(super) fn fio_placed(state: &Path, path: &Path) -> Result<(), String> {
    let named = std::fs::canonicalize(state).map_err(|error| unresolved(state, error.kind()))?;
    let refused = |rule: &str| Err(refused("FIO", &path.display().to_string(), rule));
    match collides(&named, path) {
        Ok(true) => {
            refused("a path at or below no name the cell's run writes in the state directory")
        }
        Err(error) => refused(&format!(
            "a path the check walks against the names the cell's run writes in the state directory: the walk gave {:?}",
            error.kind()
        )),
        Ok(false) if reserved(state, path) => refused(
            "a path at or below no name of the measure case's capture samples or receipt in the state directory",
        ),
        Ok(false) => Ok(()),
    }
}

/// `aliased` checks shared inputs first, then `fio`, against reserved entries present in `held` and in the cell's device directory at lookup time. [`aliased_input`] compares each level of the input's path, and of each link's target it leads through, with those entries by device and inode, so an input that is a reserved entry or lies below a reserved directory is refused. The reserved entries are the ones [`aliased_input`] reads, each name of the state directory with its `.tmp` form: the record, the samples, the capture samples, the receipt, the identity record, the bind's mappings file, the custody mark, the owner file, its scope, the release's handoff directory with the three entries that the release unlinks inside that directory, the soak store with its kept and removed forms and the records inside each of the three, the store's two markers, and every entry of the device directory. A missing input passes; on a match or other input lookup error, `aliased` returns the input's variable (`FIO` for `fio`).
pub(super) fn aliased(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry apart from each entry the run reserves in the state directory and in the device directory";
    compared(inputs, fio, rule, |inputs| aliased_input(var, inputs, held))
}

/// `unlocked` checks the shared inputs first, then `fio`, against the entry at the owner lock's name in `held`, the held form of the run's guarded directory, by device and inode (`measure::locked_input`). The run makes this check under its guard and ahead of its acquisition of the owner lock, which in a candidate's executor sets the mode of a lock file that stands to 0600, where the start form's acquisition sets no mode on a lock file that stands: an input or a fio program that is a second name of that file is refused by its variable with its mode as it stood and no lock taken.
pub(super) fn unlocked(
    var: &dyn Fn(&str) -> Option<OsString>,
    inputs: &Inputs,
    held: &Path,
    fio: &Path,
) -> Result<(), String> {
    let rule = "a path that the check reads to an entry other than the owner lock's file in the state directory";
    compared(inputs, fio, rule, |inputs| locked_input(var, inputs, held))
}

/// The refusal of the first input that `taken` names, of `inputs` first and then of `fio`, fio's program, which `taken` is handed in the workload's place and which is refused by fio's variable.
fn compared(
    inputs: &Inputs,
    fio: &Path,
    rule: &str,
    taken: impl Fn(&Inputs) -> Option<&'static str>,
) -> Result<(), String> {
    if let Some(name) = taken(inputs) {
        return Err(name.to_owned());
    }
    let placed = Inputs {
        workload: fio.to_owned(),
        ..inputs.clone()
    };
    match taken(&placed) {
        None => Ok(()),
        Some("KESTRIKE_CELL_WORKLOAD") => Err(refused("FIO", &fio.display().to_string(), rule)),
        Some(name) => Err(name.to_owned()),
    }
}

const MOUNTS: &str = "/proc/self/mountinfo";

/// `procfs_devices` returns device numbers comparable to `MetadataExt::dev()`. Each row of `list`, the text of the process's mount list, whose file system type is `proc` and whose third field parses as `major:minor` contributes one number.
pub(super) fn procfs_devices(list: &[u8]) -> Vec<u64> {
    let device = |row: &str| {
        let (ahead, behind) = row.split_once(" - ")?;
        let (major, minor) = ahead.split(' ').nth(2)?.split_once(':')?;
        let (major, minor) = (major.parse().ok()?, minor.parse().ok()?);
        (behind.split(' ').next() == Some("proc")).then(|| libc::makedev(major, minor))
    };
    let list = String::from_utf8_lossy(list);
    list.lines().filter_map(device).collect()
}

/// `through_procfs` returns `true` as soon as resolution of absolute `path` encounters a device in `procfs`, including while resolving a symlink target. It returns `false` if resolution finishes first, a metadata or link read fails, `..` follows a non-directory, or the walk needs to follow a 41st symlink.
pub(super) fn through_procfs(path: &Path, procfs: &[u64]) -> bool {
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    let (mut pending, mut at) = (parts(path), PathBuf::from("/"));
    let (mut directory, mut links) = (true, 0);
    while let Some(part) = pending.pop() {
        match part.to_str() {
            Some("/") => at = PathBuf::from("/"),
            Some(".") => {}
            Some("..") if !directory || std::fs::symlink_metadata(at.join(".")).is_err() => {
                return false;
            }
            Some("..") => drop(at.pop()),
            _ => at.push(&part),
        }
        let Ok(entry) = std::fs::symlink_metadata(&at) else {
            return false;
        };
        if procfs.contains(&entry.dev()) {
            return true;
        }
        directory = entry.is_dir();
        if entry.file_type().is_symlink() {
            links += 1;
            let Ok(target) = std::fs::read_link(&at) else {
                return false;
            };
            if links > 40 {
                return false;
            }
            at.pop();
            directory = true;
            pending.extend(parts(&target));
        }
    }
    false
}

/// The driver calls `fio_named` to read `/proc/self/mountinfo` before creating the state directory; [`fio_of`] calls `fio_named` again for a fresh read before reading fio's program.
pub(super) fn fio_named(var: &dyn Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    fio_named_by(var, Path::new(MOUNTS))
}

/// [`fio_named`] with the mount list read at `list`, through the cell's bounded reader of regular files (`regular` of the cell's measure): one open with no link followed at the name and no wait for a FIFO's writer, and at most 1 MiB, the bound that `fio-run` holds its own reads of the list to. A list above that bound, by the length its file states at the open or by the bytes the read returns, an entry of another type than a regular file and a list that cannot be read each refuse `KESTRIKE_CELL_FIO` here, ahead of the state directory and of the mark: `fio-run` refuses such a list behind the mark, with an exit that the driver reads as a writer whose end is not proven.
pub(super) fn fio_named_by(
    var: &dyn Fn(&str) -> Option<OsString>,
    list: &Path,
) -> Result<PathBuf, String> {
    fio_listed(var, regular(list))
}

/// The driver checks `fio-run`'s path requirements before writing its mark because `Writer::Exited` classifies a runner refusal as an unproven writer end. `fio_listed` requires an absolute UTF-8 `KESTRIKE_CELL_FIO` path and a readable mount list. It propagates the error of `cell_form::path_of` for a path that is unset, not UTF-8 or not absolute, and returns a `cell_form::refused` error if the mount list cannot be read, the path contains `=` (which `/usr/bin/env` interprets as an assignment), or `through_procfs` encounters a listed `proc` device. A metadata or link read error ends the walk and yields `Ok(path)`.
pub(super) fn fio_listed(
    var: &dyn Fn(&str) -> Option<OsString>,
    list: std::io::Result<Vec<u8>>,
) -> Result<PathBuf, String> {
    let path = path_of(var, "FIO")?;
    let refused = |rule: &str| refused("FIO", &path.display().to_string(), rule);
    let unlisted = |error: std::io::Error| {
        let kind = error.kind();
        refused(&format!(
            "a path held against the process's mount list {MOUNTS}: the read gave {kind:?}"
        ))
    };
    let procfs = list.map_err(unlisted)?;
    if path.as_os_str().as_encoded_bytes().contains(&b'=') {
        return Err(refused(
            "a path with no =, which /usr/bin/env reads as an assignment",
        ));
    }
    match through_procfs(&path, &procfs_devices(&procfs)) {
        true => Err(refused("a path that leads through no procfs mount")),
        false => Ok(path),
    }
}

/// The driver reports a zero `rates.miss_share` under `KESTRIKE_CELL_WORKLOAD` before creating the state directory. A zero share leaves the raw run without writes to measure, so `fio-run` would reject the workload before starting fio.
pub(super) fn misses_admitted(bytes: &[u8]) -> Result<(), String> {
    use json::Value as Read;
    let top = match json::parse(bytes) {
        Ok(Read::Object(top)) => top,
        _ => Vec::new(),
    };
    let rates: &[(String, Read)] = match member(&top, "rates") {
        Some(Read::Object(rates)) => rates,
        _ => &[],
    };
    let none = match member(rates, "miss_share") {
        Some(Read::Integer(share)) => *share == 0,
        Some(Read::Decimal(share)) => (share.strip_prefix("0."))
            .is_some_and(|digits| digits.bytes().all(|digit| digit == b'0')),
        _ => false,
    };
    match none {
        true => Err(
            "KESTRIKE_CELL_WORKLOAD: its rates.miss_share is 0, so the raw run has no write to measure, and fio-run refuses it before it starts fio"
                .to_owned(),
        ),
        false => Ok(()),
    }
}

/// The seconds of the raw run's five timed sections, three of `steady_s` and two of `saturation_s`, in a width that holds the sum of any two durations of 64 bits.
pub(super) fn timed_s((steady_s, saturation_s): (u64, u64)) -> u128 {
    u128::from(steady_s) * 3 + u128::from(saturation_s) * 2
}

/// The limit a run needs to pass: the seconds of the raw run's five timed sections, as [`timed_s`] gives them. The job that fills the span ahead of them has no stated length, and the admission and the judge take time of their own, so a limit above this floor can still end the run: the check ahead of `fio-run` reads what is left. A limit at or below the floor leaves no time beside the timed sections and is refused by its variable behind the signal's setting, the step gate, the reads of the workload, the shared input checks, the admission of the class, the check of the names of the capture samples and the receipt and the form of fio's variable, and ahead of the state directory's creation, the guard, the owner lock, every tool's start and every write, since a limit that ends `fio-run` can leave the fio it started running. The sum and the comparison are of 128 bits, so a sum above the greatest limit refuses every limit.
pub(super) fn limit_admitted(limit_s: u64, spans: (u64, u64)) -> Result<(), String> {
    let timed_s = timed_s(spans);
    match u128::from(limit_s) > timed_s {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_LIMIT_S: not above the {timed_s} seconds of the raw run's timed jobs"
        )),
    }
}

/// Whether the volume stands with no binding on record: the one step of the cell's probe under which this case runs. Every other step reads a mappings record in the state directory, of a bound volume or a stale one, and the case is refused there by the device's variable: it changes no record and returns no device.
pub(super) fn unbound(step: Binding) -> Result<(), String> {
    match step {
        Binding::Bind => Ok(()),
        Binding::Reuse | Binding::RemoveThenBind | Binding::Refuse => Err(
            "KESTRIKE_CELL_DEVICE: the state directory records a binding of the volume, and this entry runs on the kernel node of a volume with none on record"
                .to_owned(),
        ),
    }
}

/// Whether this case runs on the volume the cell's probe read, by the probe's step and the volume's bytes `size`: the volume stands with no binding on record, as [`unbound`] holds it, and it holds the run's span of `bytes` with the margin the cell's measure asks of a volume, one block of 4,096 bytes behind the span. A volume with no such block is refused by the bytes' variable, as the measure case refuses it, so the raw run writes no volume that the measure case refuses for its size.
pub(super) fn volume_admitted((step, size): (Binding, u64), bytes: u64) -> Result<(), String> {
    unbound(step)?;
    fitted(bytes, size)
}

/// What one open of a node gave of its attributes: its device number, and whether it is a block device.
pub(super) type Node = (u64, bool);

/// One open of the node at `path` for its attributes alone, with no link followed at the name and no wait for a device's readiness. The descriptor is closed ahead of the return, so the open that `fio-run` makes of the name meets no holder, and no byte of the node is read: a volume that answers no read holds this check for no read's time. The open itself can wait on the device, and no clock ends it. `None` for a name that does not open and for attributes that cannot be read.
pub(super) fn node_opened(path: &Path) -> Option<Node> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let mut options = std::fs::OpenOptions::new();
    let opened = options.read(true).custom_flags(flags).open(path);
    let meta = opened.ok()?.metadata().ok()?;
    Some((meta.rdev(), meta.file_type().is_block_device()))
}

/// The device number of the volume's kernel node, where the node at the device's name is the volume the cell's probe read: `serial` is the probe's serial and `namespace` the node's name, which the probe held to the controller of that serial. `open` opens the node that `fio-run` is handed, the entry `namespace` of the host's device directory, once and with no link followed, and the number is the one of that descriptor: it is held to a block device, to the number the kernel shows under the volume's name, and to `serial` as the kernel shows it under that number. The serial is compared as an identity's text, `cell_form::serial_shown`: the attribute less one final line feed and the ASCII spaces that then end it, so a serial that differs from `serial` by a leading space, a tab or a second line feed is refused as another volume's. The number's text is compared with its white space trimmed. So the node that is checked, the number that is returned and the serial are of one open, and a name that the kernel has given another volume since the probe is refused. A node that is another entry, a block device of another number or of another serial, and a node that cannot be opened are refused by the device's variable, ahead of every tool: `fio-run` takes a regular file and any block device at the name it is handed, so without this check a run could write another target under the probed volume's serial. The check and the tool's open are two reads of one name: `fio-run` refuses a path through a descriptor's link, so it is handed the node's name and opens it itself, and fio opens the name once more by itself. A node put at the name between this check and those opens is written, and nothing here prevents that write. Behind `fio-run` the driver asks this check again, and the receipt's device, which `fio-run` read through its own opens of the name, is held to a block device of this number: a run whose `fio-run` opened a node of another type or number, and a run behind which the name shows another number or another serial, prints no line. The receipt states no serial and no open of fio's, so a node that stood at the name for fio's open alone is seen by neither check, and the operator keeps the node's name on the volume until the later of the command's return and the writers' end, at which `fio-run` and every fio process it started have exited and no process holds the node; the duty holds also for a run that ends with no receipt, a timeout or an interruption.
pub(super) fn node_of(
    host: &Host,
    (serial, namespace): (&str, &str),
    open: &dyn Fn(&Path) -> Option<Node>,
) -> Result<u64, String> {
    let refused = || {
        "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read"
            .to_owned()
    };
    let (rdev, block) = open(&host.dev().join(namespace)).ok_or_else(refused)?;
    let sys = host.sys();
    let number = format!("{}:{}", libc::major(rdev), libc::minor(rdev));
    let named = shown_attribute(sys, &sys.join("block").join(namespace).join("dev"));
    let shown = super::cell_form::serial_shown(sys, &node_serial(sys, rdev));
    match block && named.as_deref() == Some(number.as_str()) && shown.as_deref() == Some(serial) {
        true => Ok(rdev),
        false => Err(refused()),
    }
}

/// The block of the tools' raw jobs: the raw mode rounds each class's body up to whole blocks of this length, and fio's rate lines count the bytes of those blocks.
pub(super) const RAW_BLOCK: u64 = 4096;

/// The raw lines that are rates in bytes a second, by the judge's names. Every other raw line is a time.
const RATES: [&str; 2] = ["raw-read-rate", "raw-write-rate"];

/// The two sums a raw rate is brought to a rate row's unit with, over the kind's classes at their weights: the bytes of the classes' bodies, which a rate row of the cache counts in body bytes a second, and the bodies' lengths in whole blocks of [`RAW_BLOCK`], which the raw jobs move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Sums {
    bodies: u64,
    /// Above 0, so that a rate divides by it.
    blocks: u64,
}

impl Sums {
    /// The sums over `classes`, each a body's bytes with its weight. `None` where no rate could be converted by them: a sum passes `u64`, no class of a body above 0 bytes has a weight, or the weights of the classes of one whole-block length are no whole percent of all the weights. The tools take each length's share in whole percents and pace each length of a paced section as a job of its own at that share, so only at such weights do the raw jobs draw their lengths as the cache's requests draw their classes.
    pub(super) fn of(classes: &[(u64, u64)]) -> Option<Self> {
        let (mut bodies, mut blocks, mut weights) = (0u64, 0u64, 0u64);
        let mut lengths: Vec<(u64, u64)> = Vec::new();
        for &(body, weight) in classes {
            let whole = body.div_ceil(RAW_BLOCK).checked_mul(RAW_BLOCK)?;
            bodies = bodies.checked_add(body.checked_mul(weight)?)?;
            blocks = blocks.checked_add(whole.checked_mul(weight)?)?;
            weights = weights.checked_add(weight)?;
            match lengths.iter_mut().find(|(length, _)| *length == whole) {
                Some((_, shared)) => *shared += weight,
                None => lengths.push((whole, weight)),
            }
        }
        if blocks == 0 {
            return None;
        }
        let whole_percents = (lengths.iter())
            .all(|&(_, shared)| u128::from(shared) * 100 % u128::from(weights) == 0);
        whole_percents.then_some(Self { bodies, blocks })
    }

    /// The sums over the class table of `workload`: each class's body with its weight, as the tools read them for the raw jobs.
    pub(super) fn of_workload(workload: &Workload) -> Option<Self> {
        let classes: Vec<(u64, u64)> = (workload.classes().iter().zip(workload.weights()))
            .map(|(class, &weight)| (class.body as u64, weight))
            .collect();
        Self::of(&classes)
    }

    /// The two sums: the bodies and then the blocks.
    pub(super) fn both(&self) -> (u64, u64) {
        (self.bodies, self.blocks)
    }

    /// `rate`, whole-block bytes a second, in body bytes a second: the rate times the bodies over the blocks, rounded down.
    fn in_body_bytes(&self, rate: u64) -> u64 {
        let bodies = u128::from(rate) * u128::from(self.bodies) / u128::from(self.blocks);
        u64::try_from(bodies).unwrap_or(u64::MAX)
    }
}

/// The value, low and high of a rate line's members `rest`, as the judge writes a count: three whole numbers and nothing else.
fn rate_figures(rest: &str) -> Option<[u64; 3]> {
    let rest = rest.strip_prefix("\"value\": ")?.strip_suffix('}')?;
    let (value, rest) = rest.split_once(", \"low\": ")?;
    let (low, high) = rest.split_once(", \"high\": ")?;
    let whole = |text: &str| match text.bytes().all(|byte| byte.is_ascii_digit()) {
        true => text.parse::<u64>().ok(),
        false => None,
    };
    Some([whole(value)?, whole(low)?, whole(high)?])
}

/// The eight lines of a run from `raw`, the judge's raw lines of `kind`, with what `RECORD` states of the two rate lines: each row of the arm "none" and then each row of the capture arm, under its target's id, with the figures of its raw counterpart in [`RAW`] and the member `members.warm_install_run`, whose value `install_run` is. A capture row takes the figure of its twin, since both arms meet one device. A latency row takes its counterpart's value, low and high as the judge printed them. A rate row takes them in the row's own unit, body bytes a second: fio's whole-block bytes a second times the bodies over the blocks of `sums`, each rounded down. The conversion is the same for every run and takes no figure of a run but the rate itself. The second value holds the two sums and, for each raw rate line, fio's figures and the figures printed. A raw line that no row takes is dropped, and a row whose counterpart the judge did not print, or whose rate line holds another form than three whole numbers, refuses every line.
pub(super) fn under_targets(
    raw: &[String],
    kind: &str,
    sums: Sums,
    install_run: usize,
) -> Result<(Vec<String>, Value), String> {
    let members = |counterpart: &str| {
        let head = format!("MEASURE {{\"target\": \"{kind}.{counterpart}\", ");
        let rest = raw.iter().find_map(|line| line.strip_prefix(&head));
        rest.ok_or_else(|| format!("measure-judge printed no line of {counterpart}"))
    };
    let mut rates = json!({"bodies": sums.bodies, "blocks": sums.blocks});
    let mut lines = Vec::new();
    for (measure, counterpart) in RAW {
        let rest = members(counterpart)?;
        let stated = match RATES.contains(&counterpart) {
            false => rest.to_owned(),
            true => {
                let fio = rate_figures(rest).ok_or_else(|| {
                    format!("measure-judge printed {counterpart} in another form")
                })?;
                let [value, low, high] = fio.map(|rate| sums.in_body_bytes(rate));
                rates[counterpart] = json!({
                    "fio": {"value": fio[0], "low": fio[1], "high": fio[2]},
                    "printed": {"value": value, "low": low, "high": high},
                });
                format!("\"value\": {value}, \"low\": {low}, \"high\": {high}}}")
            }
        };
        let plain = format!("MEASURE {{\"target\": \"{kind}.{measure}\", {stated}");
        lines.push(membered(&plain, install_run));
    }
    // The capture arm's rows are the twins of finished plain lines, made by the renamer the measure case's relay makes its capture lines with.
    let twins = renamed(&lines, kind, (&CAPTURED[..], SUFFIX));
    lines.extend(twins);
    Ok((lines, rates))
}

/// What a characterization runs its two tools with: the run's inputs and kind, the sealed tools, fio's program with the digest its file had at the input check, the owner lock the run holds, the run's limit and the member its lines carry.
pub(super) struct Raw<'r> {
    pub(super) inputs: &'r Inputs,
    pub(super) kind: &'r str,
    /// `Err` names the step of the sealed image that was refused.
    pub(super) tools: &'r Result<Tools, String>,
    pub(super) fio: &'r Path,
    /// The SHA-256 of fio's file as the input check read it, which the file is held to behind `fio-run`. The two reads stand around the run of `fio-run`, which starts fio by its path: they show the file equal at both reads and do not pin the image that ran.
    pub(super) fio_sha256: &'r str,
    /// The device number of the volume's kernel node, as [`node_of`] read it ahead of the run, which the receipt's device is held to.
    pub(super) rdev: u64,
    /// The driver's check of the node behind `fio-run`: [`node_of`] again, over the same host, serial and name, once the tool has closed its own descriptor of the node. A number other than `rdev` and a refusal end the run ahead of the judge.
    pub(super) node: &'r dyn Fn() -> Result<u64, String>,
    /// The host's boot id, as the cell's probe read it, which the run's mark of an unproven stop holds.
    pub(super) boot: &'r str,
    /// The sealed copy of the workload file's bytes as the admission read them behind the input check: equal byte for byte to its read ahead of the check, and parsing to the workload the check admitted. Both tools are handed its path, so the span `fio-run` writes and the rows the judge reads come from those bytes, whatever stands at the file's name by then, and the run's receipt is held to its digest.
    pub(super) workload: &'r Pinned,
    /// The owner lock of the state directory, which the run holds to its end; `None` in a case that takes none.
    pub(super) sealing: Option<&'r OwnerLock>,
    pub(super) limit_us: u64,
    /// The microseconds of the raw run's five timed sections, which the limit has to leave at this case's one reading of the clock ahead of `fio-run`: a run with less left at that reading starts no tool and writes no byte of the volume. A run that passes the check can still be ended by the limit: behind a delay ahead of the tool's start that uses the whole limit up, where the runner refuses the late start and no byte of the volume was written, or once the tool has started, in the job that fills the span ahead of the timed jobs, which has no stated length, or in a timed job where a delay left less than their sum at the tool's start. Only a run whose tool started has written the volume.
    pub(super) timed_us: u64,
    /// The sums over the kind's classes that bring a raw rate to a rate row's unit.
    pub(super) sums: Sums,
    pub(super) install_run: usize,
}

/// What the driver states of a run in `RECORD` beside what the run's inputs and its two tool runs give.
pub(super) struct Stated<'s> {
    pub(super) executable_sha256: &'s str,
    /// The volume's serial, as the cell's probe read it.
    pub(super) serial: &'s str,
    /// The workload's open-loop rate, which the tools pace the raw run's rated jobs from.
    pub(super) rate: u64,
    pub(super) load_start: Option<String>,
}

/// What the two tool runs left: the judge's raw lines and the digests of fio's output and of the receipt, each of the sealed copy the judge was handed.
pub(super) struct Collected {
    pub(super) lines: Vec<String>,
    pub(super) output_sha256: String,
    pub(super) receipt_sha256: String,
}

/// What a run that ended early knows of the writer it started, which decides whether the run's mark leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Writer {
    /// The run's writer count is zero if the run stopped before the runner started, the runner refused a late start of `fio-run`, or `fio-run` exited with status 0.
    Ended,
    /// `fio-run` exited otherwise than 0. That is the tool's own end, and its text names ends at which fio or a job of it can live behind its exit, which this case cannot tell from a refusal that started no fio.
    Exited,
    /// A late-start refusal yields [`Writer::Ended`]. `Left` is every other error of the runner at `fio-run`, one ahead of the spawn among them: this case cannot tell such an error from one behind a start, and where `fio-run` started, fio can live on behind the runner's end.
    Left,
}

/// What ended the two tool runs early, with what that end knows of the writer.
pub(super) struct Stopped {
    why: String,
    writer: Writer,
}

impl Stopped {
    /// Failures before the runner starts `fio-run` carry [`Writer::Ended`].
    fn unstarted(why: String) -> Self {
        let writer = Writer::Ended;
        Self { why, writer }
    }

    /// Failures after the runner reads exit code 0 from `fio-run` carry [`Writer::Ended`].
    fn behind_exit_0(why: String) -> Self {
        let writer = Writer::Ended;
        Self { why, writer }
    }
}

/// What the run's end asks of the mark behind the two tool runs: `Ok(None)` for a mark that left, `Ok(Some(_))` for what `RECORD` states of a mark that stays, and `Err` for a removal at a proven end that did not complete, behind which the entry may or may not stand. The run under its mark answers with its own lift, and a case that hands the end a collection of its own with a mark that left, so no end removes a mark its caller did not install.
pub(super) type Lift<'l> =
    &'l dyn Fn(&Result<Collected, Stopped>) -> Result<Option<String>, String>;

/// Whether the end of the run's writer is proven by what the two tool runs left: they held, or what ended them knows the writer as [`Writer::Ended`]. The mark's lift and the run's hold behind its record both read it from this value, and neither from a note's text.
pub(super) fn proven(collected: &Result<Collected, Stopped>) -> bool {
    match collected {
        Ok(_) => true,
        Err(stopped) => stopped.writer == Writer::Ended,
    }
}

impl Raw<'_> {
    /// The names of the run's three files in the state directory: [`JOB`], [`OUTPUT`] and [`RECEIPT`], each with the run's name and the cycle behind it.
    fn names(&self) -> [String; 3] {
        let (run, cycle) = (&self.inputs.run, self.inputs.cycle);
        [JOB, OUTPUT, RECEIPT].map(|name| format!("{name}.{run}.{cycle}"))
    }

    /// The directory the run's lock holds, or the state directory of a case that takes no lock.
    fn held(&self) -> PathBuf {
        match self.sealing {
            Some(lock) => binding::held_state(lock),
            None => self.inputs.state.clone(),
        }
    }

    /// The bytes of the regular file `name` in the directory the run's lock holds, read once with no link followed at the name. A file above [`RAW_BYTES`] is refused, as the judge refuses an output of that length. The read is bounded by that length and takes no reading of the clock.
    fn read(&self, name: &str) -> Result<Vec<u8>, String> {
        let read = state::read_bounded(&self.held(), name, RAW_BYTES);
        match read.map_err(|error| format!("{name}: {:?}", error.kind()))? {
            Some(bytes) if bytes.len() <= RAW_BYTES => Ok(bytes),
            Some(_) => Err(format!("{name}: above {RAW_BYTES} bytes")),
            None => Err(format!("{name}: no such file behind fio-run")),
        }
    }

    /// The two tool runs: `fio-run` on the device's kernel node, which writes the job text, fio's output and the receipt under the run's three names, and then `fio` over that output with the receipt, whose lines are held to the judge's form of a line of the run's kind. Both tools are handed the sealed copy of the workload's bytes, so neither reads the workload file's name again behind the input check. The state directory's name is compared with the directory the lock holds ahead of the reading that admits `fio-run`, behind an exit 0 of `fio-run`, and behind an exit 0 of the judge whose lines parsed, and at the last two the tools are held to their sealed image; an earlier end makes no trailing comparison. Behind `fio-run` the file at fio's path is held to the digest it had at the input check; the two reads stand around the run of `fio-run` and do not pin the image that ran. Then the output and the receipt are read once, through the directory the lock holds, and sealed: the receipt is held to the digests and to the names this run handed `fio-run`, the judge is handed the two sealed copies, and `RECORD` states their digests, so the lines the judge prints are of the bytes those digests name. The names of the job text and of the output go to `fio-run` by the state directory's name, since it refuses a path through a descriptor's link for them, and the receipt's name goes the same way, so that the run's four entries stand in one directory. The runner is handed the directory the lock holds as its state, so it makes and removes the stage of each tool's output there, on the calling thread, whatever stands at the state path's name; a run with no lock stages under the state path. So a state path moved behind a comparison receives the creates of `fio-run`, which opens its three names itself, while the stages and the reads behind `fio-run` go through the directory the lock holds: the operator keeps the state path and its ancestors unchanged until the later of the command's return and the writers' end, at which `fio-run` and every fio process it started have exited and no process holds the node.
    fn collected(&self, clock: &mut dyn FnMut() -> Option<u64>) -> Result<Collected, Stopped> {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let tools = (self.tools.as_ref()).map_err(|refused| Stopped::unstarted(refused.clone()))?;
        // With a lock, the runner creates and removes each tool's stage in the locked directory even if the state path names a different directory.
        let staged = sealing_inputs(inputs, self.sealing);
        let names = self.names();
        let [job, output, receipt] = names.each_ref().map(|name| inputs.state.join(name));
        let workload = self.workload.path();
        let held = |clock: &mut dyn FnMut() -> Option<u64>| {
            binding::state_held(self.sealing, &inputs.state)?;
            tools.unchanged((clock, limit_us))
        };
        binding::state_held(self.sealing, &inputs.state).map_err(Stopped::unstarted)?;
        // A run whose limit has passed starts no tool, so no writer is left where the runner's own refusal of a late start would read as an ended capture. Neither does a run whose limit leaves less than the timed jobs take: it would fill the span and then be ended.
        let left = (clock().filter(|now| *now < limit_us)).map(|now| limit_us - now);
        match left {
            None => {
                let passed = "the limit passed ahead of fio-run".to_owned();
                return Err(Stopped::unstarted(passed));
            }
            Some(left) if left < self.timed_us => {
                let timed_s = self.timed_us / 1_000_000;
                let short = format!(
                    "the limit leaves less than the {timed_s} seconds of the raw run's timed jobs ahead of fio-run"
                );
                return Err(Stopped::unstarted(short));
            }
            Some(_) => {}
        }
        let fio = self.fio;
        let words: [&OsStr; 14] = [
            "measure-judge".as_ref(),
            "fio-run".as_ref(),
            "--workload".as_ref(),
            workload.as_os_str(),
            "--device".as_ref(),
            inputs.device.as_os_str(),
            "--fio".as_ref(),
            fio.as_os_str(),
            "--job".as_ref(),
            job.as_os_str(),
            "--output".as_ref(),
            output.as_os_str(),
            "--receipt".as_ref(),
            receipt.as_os_str(),
        ];
        let run: Clock<'_> = (&mut *clock, limit_us);
        let ran = tool((&staged, tools), &words, (RUN, MEASURES_BYTES), run);
        let (code, _) = ran.map_err(|why| {
            // A late-start refusal yields `Ended`. `Left` covers all other `fio-run` runner errors, including pre-spawn failures.
            let unstarted = why == format!("{RUN}: the limit passed ahead of its start");
            let writer = match unstarted {
                true => Writer::Ended,
                false => Writer::Left,
            };
            Stopped { why, writer }
        })?;
        if code != 0 {
            return Err(Stopped {
                why: format!("measure-judge fio-run exited {code}"),
                writer: Writer::Exited,
            });
        }
        held(&mut *clock).map_err(Stopped::behind_exit_0)?;
        // The exit of `fio-run` was read as 0, so the tool has closed its descriptor of the node: the name is held to the probed volume again, by its number and its serial, ahead of every read of the run's files.
        match (self.node)() {
            Ok(rdev) if rdev == self.rdev => {}
            Ok(_) => {
                let other =
                    "the node at the device's name shows another device number behind fio-run";
                return Err(Stopped::behind_exit_0(other.to_owned()));
            }
            Err(refused) => {
                let behind = format!("{refused}, behind fio-run");
                return Err(Stopped::behind_exit_0(behind));
            }
        }
        (self.fio_unchanged(&mut *clock)).map_err(Stopped::behind_exit_0)?;
        // One read of the output and of the receipt is sealed, held to the receipt, handed to the judge and named in `RECORD`: a file changed at its name behind this read is not read again. The job text is read once and hashed against the receipt's digest alone: it is not sealed, not handed to the judge and not named in `RECORD` by a digest.
        let sealed = |name: &str| {
            let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
            Pinned::of(&self.read(name)?).map_err(failed)
        };
        let ran = sealed(&names[1]).map_err(Stopped::behind_exit_0)?;
        let receipt_read = (self.read(&names[2])).map_err(Stopped::behind_exit_0)?;
        let job_text = (self.read(&names[0])).map_err(Stopped::behind_exit_0)?;
        let job_sha256 = sha256_of(&job_text);
        receipt_bound(
            &receipt_read,
            (self.workload.sha256(), &job_sha256, ran.sha256()),
            self.rdev,
            [fio, &inputs.device, &job, &output],
        )
        .map_err(Stopped::behind_exit_0)?;
        let stated = Pinned::of(&receipt_read)
            .map_err(|error| Stopped::behind_exit_0(format!("{}: {:?}", names[2], error.kind())))?;
        let (ran_at, stated_at) = (ran.path(), stated.path());
        let words: [&OsStr; 8] = [
            "measure-judge".as_ref(),
            "fio".as_ref(),
            "--workload".as_ref(),
            workload.as_os_str(),
            "--output".as_ref(),
            ran_at.as_os_str(),
            "--receipt".as_ref(),
            stated_at.as_os_str(),
        ];
        let judge: Clock<'_> = (&mut *clock, limit_us);
        let judged = tool((&staged, tools), &words, (MEASURES, MEASURES_BYTES), judge);
        let (code, text) = judged.map_err(Stopped::behind_exit_0)?;
        if code != 0 {
            let exited = format!("measure-judge fio exited {code}");
            return Err(Stopped::behind_exit_0(exited));
        }
        let lines = relayed(&text, self.kind).map_err(Stopped::behind_exit_0)?;
        held(&mut *clock).map_err(Stopped::behind_exit_0)?;
        Ok(Collected {
            lines,
            output_sha256: ran.sha256().to_owned(),
            receipt_sha256: stated.sha256().to_owned(),
        })
    }

    /// The read of fio's file behind `fio-run`, under `clock`: the file at fio's path holds the digest it had at the input check. A read that the limit ends is stated as the limit's, and every other outcome, a file of another digest, one that grew under the read and one that cannot be read, as a file changed behind its digest.
    pub(super) fn fio_unchanged(
        &self,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Result<(), String> {
        match executable_sha256(self.fio, &mut || inside(clock(), self.limit_us)) {
            Some(Hashed::Whole(digest)) if digest == self.fio_sha256 => Ok(()),
            Some(Hashed::Late) => Err("fio's program: its recheck reached the limit".to_owned()),
            _ => Err("fio's program changed behind its digest".to_owned()),
        }
    }

    /// The members of `RECORD` that stand whatever the two tool runs give: the run, its inputs' digests, the device with the number its node was held to, fio's program and what `stated` holds.
    fn record(&self, stated: &Stated<'_>) -> Value {
        let inputs = self.inputs;
        json!({
            "form": FORM,
            "run": inputs.run,
            "cycle": inputs.cycle,
            "kind": self.kind,
            "seed": inputs.seed,
            "class": inputs.class,
            "commit": inputs.commit,
            "executable_sha256": stated.executable_sha256,
            "tools_sha256": self.tools.as_ref().ok().map(Tools::sha256),
            "rustc": env!("KESTRIKE_RUSTC_VERSION"),
            "load_source": LOAD_SOURCE,
            "load_start": stated.load_start,
            "workload_sha256": self.workload.sha256(),
            "working": {"requests_per_second": stated.rate},
            "device": {"node": inputs.device, "serial": stated.serial, "rdev": self.rdev},
            "fio": {"path": self.fio, "sha256": self.fio_sha256},
            "warm": {"install_run": self.install_run},
        })
    }

    /// The run under the cell's mark of an unproven stop, with whether the end of its writer is proven: the mark is installed in the directory the lock holds, with the probe's boot id, ahead of the first tool's start, and [`finished`](Self::finished) lifts or keeps it behind the two tool runs. A mark that stands with this boot's id, a file at its name that holds no boot's id, and an entry that another writer put at the name refuse the run by the device's variable, with no tool started and the entry left as it stands. Behind that reading of the mark and ahead of its install, an entry at one of the run's four names, the job text's, the output's, the receipt's and the receipt's staging name, refuses the run by the cycle's variable, with no mark written. `load` reads the host's load behind the two tool runs. The second value is [`proven`]'s reading of the two tool runs: where it is false the caller prints the end and then calls [`mark_held`](Self::mark_held), with the lock still held.
    pub(super) fn run(
        &self,
        stated: &Stated<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        load: &dyn Fn() -> Option<String>,
    ) -> Result<(Ended, bool), String> {
        // A mark that stands refuses the run first, in the cell's words, whatever else stands in the directory.
        mark_refused(&self.held(), self.boot)
            .map_err(|refused| format!("KESTRIKE_CELL_DEVICE: {refused}"))?;
        // `fio-run` takes new names and refuses a name that stands with exit 1, ahead of every fio, which this case cannot tell from an end with a fio left: the four names are looked up here, in the directory the lock holds and with no link followed, ahead of the mark, so a second run of one run and cycle is refused with no mark written and no tool started. A name that comes to stand behind this lookup is the tool's to refuse, and the mark then stays.
        let [job, output, receipt] = self.names();
        let part = format!("{receipt}.part");
        for name in [&job, &output, &receipt, &part] {
            let stands = match std::fs::symlink_metadata(self.held().join(name)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => format!("{:?}", error.kind()),
                Ok(_) => "it stands in the state directory, and fio-run takes new names".to_owned(),
            };
            return Err(format!("KESTRIKE_CELL_CYCLE: {name}: {stands}"));
        }
        custody_begun(&self.held(), self.boot, true)
            .map_err(|refused| format!("KESTRIKE_CELL_DEVICE: {}", refused.why()))?;
        let collected = self.collected(clock);
        let proven = proven(&collected);
        Ok((
            self.finished(stated, collected, clock, load, &|collected| {
                self.lifted(collected)
            }),
            proven,
        ))
    }

    /// The run of [`run`](Self::run) as a case takes it, which prints nothing: its end, behind the hold of [`mark_held`](Self::mark_held) where the end of the writer is unproven.
    pub(super) fn marked(
        &self,
        stated: &Stated<'_>,
        clock: &mut dyn FnMut() -> Option<u64>,
        load: &dyn Fn() -> Option<String>,
    ) -> Result<Ended, String> {
        let (ended, proven) = self.run(stated, clock, load)?;
        if !proven {
            self.mark_held(&mut || std::thread::sleep(MARK_PAUSE));
        }
        Ok(ended)
    }

    /// The hold behind an end at which the writer's end is unproven, as the measure case holds behind an unproven stop: the cell's own rewrite of the mark, in the directory the lock holds and with the probe's boot id, asked again behind each `pause` until a mark of this boot stands there. It returns at once where the mark stands, and it does not return while the mark cannot be written, the command's limit notwithstanding: the caller holds the guard and the owner lock across it, so no command given this state directory binds the volume ahead of the mark, and ending the process is a killed owner.
    pub(super) fn mark_held(&self, pause: &mut dyn FnMut()) {
        let boot = self.boot;
        mark_written(&self.held(), || Some(boot.to_owned()), pause);
    }

    /// The mark behind the two tool runs, still under the lock: it leaves where no writer of this run is left, which is where [`proven`] reads the runs' end as proven, and at every other end the cell writes it again. `Ok(None)` is a mark that left, `Ok(Some(_))` what `RECORD` states of the mark at an unproven end, and `Err` a removal at a proven end that did not complete, which another writer's entry at the name gives and an error behind the unlink as well, so that the entry may or may not stand. At an unproven end a mark of this boot either stands or could not be written again. Of a mark that stands, [`UNSTOPPED_NOTE`] states the entry that [`state::own`] reads as the file this run lodged, and [`UNOWNED_NOTE`] every other entry, one whose reading fails included. A mark that could not be written again is stated in the cell's words and [`UNWRITTEN_NOTE`]: no mark is then known to stand, and the run's hold behind its record writes it.
    fn lifted(&self, collected: &Result<Collected, Stopped>) -> Result<Option<String>, String> {
        let stop = match proven(collected) {
            true => Custody::Clean,
            false => Custody::Unproven(UNPROVEN.to_owned()),
        };
        match custody_ended(&self.held(), self.boot, true, Ok(((), stop))) {
            Ok(((), Custody::Clean)) => Ok(None),
            Ok(((), Custody::Unproven(what))) if what == UNPROVEN => {
                let own = matches!(state::own(&self.held(), MARK), Ok(true));
                let note = match own {
                    true => UNSTOPPED_NOTE,
                    false => UNOWNED_NOTE,
                };
                Ok(Some(note.to_owned()))
            }
            Ok(((), Custody::Unproven(what))) => Ok(Some(format!("{what}: {UNWRITTEN_NOTE}"))),
            Ok(((), Custody::Unfinished(what))) => Err(what),
            // The cell's end returns a refusal only for an end it is handed as one, and this case hands it none: were it to, nothing would be known of the mark, and the run states that.
            Err(refused) => Ok(Some(format!(
                "{}: the run's mark is unread behind the run",
                refused.why()
            ))),
        }
    }

    /// The run's end behind the two tool runs, from what they left or what ended them: a reading of `clock`, which a run at or past its limit ends with no line, what `lift` answers of the mark, a reading of `load`, and what [`concluded`](Self::concluded) makes of them. The reading and the load are taken behind a collection that held as behind one that was cut.
    pub(super) fn finished(
        &self,
        stated: &Stated<'_>,
        collected: Result<Collected, Stopped>,
        clock: &mut dyn FnMut() -> Option<u64>,
        load: &dyn Fn() -> Option<String>,
        lift: Lift<'_>,
    ) -> Ended {
        let late = !inside(clock(), self.limit_us);
        let mark = lift(&collected);
        self.concluded(stated, collected, (late, load()), mark)
    }

    /// The run's end from `collected`, what the two tool runs left or what ended them, `late`, whether the reading behind them lies at or past the limit, `load_end`, the host's load behind them, and `mark`, what [`lifted`](Self::lifted) gave. The end holds the eight lines where `collected` holds the runs' yield, so both tools ended with exit 0 and every check around their runs held, the judge's lines hold a counterpart of every row, each rate line is three whole numbers, the run is not late and its mark left. `RECORD` holds the members of [`record`](Self::record), under `raw` the names of the run's three files, the digests and the judge's lines where the two tool runs and the checks behind them held and null otherwise, and `rates` where the end holds its lines and null otherwise, and `measures`, the count of the lines the end holds, `cut`, `limit`, `fio_left`, `unstopped`, `load_end` and `exit`. An end that holds no line has exit 1 and states in `cut` what ended the run. The end is made ahead of every write of standard output: a refused write is [`printed`]'s to answer, with exit 1 and no `cut`.
    pub(super) fn concluded(
        &self,
        stated: &Stated<'_>,
        collected: Result<Collected, Stopped>,
        (late, load_end): (bool, Option<String>),
        mark: Result<Option<String>, String>,
    ) -> Ended {
        let mut record = self.record(stated);
        let fio_left = (collected.as_ref()).is_err_and(|stopped| stopped.writer == Writer::Left);
        let unremoved = (mark.as_ref().err()).map(|kept| {
            format!(
                "{kept}: the removal of the run's mark at its proven end did not complete, and the entry may or may not stand"
            )
        });
        // The lines are printed only where the mark left: a mark that stays beside two tool runs that held refuses them here, whatever the lift returns today.
        let stays = (mark.as_ref().ok()).and_then(Option::as_ref);
        let converted = match (&collected, late, &unremoved, stays) {
            (Err(stopped), _, _, _) => Err(stopped.why.clone()),
            (Ok(_), true, _, _) => Err("the limit passed behind the judge's run".to_owned()),
            (Ok(_), false, Some(unremoved), _) => Err(unremoved.clone()),
            (Ok(_), false, None, Some(note)) => Err(note.clone()),
            (Ok(collected), false, None, None) => {
                under_targets(&collected.lines, self.kind, self.sums, self.install_run)
            }
        };
        let unstopped = unremoved.or(mark.ok().flatten());
        let (measures, rates, cut) = match converted {
            Ok((lines, rates)) => (lines, Some(rates), None),
            Err(why) => (Vec::new(), None, Some(why)),
        };
        let raw = collected.as_ref().ok();
        let [job, output, receipt] = self.names();
        record["raw"] = json!({
            "job": job,
            "output": output,
            "receipt": receipt,
            "output_sha256": raw.map(|raw| &raw.output_sha256),
            "receipt_sha256": raw.map(|raw| &raw.receipt_sha256),
            "lines": raw.map(|raw| &raw.lines),
            "rates": rates,
        });
        record["measures"] = measures.len().into();
        record["cut"] = json!(cut.as_deref().map(clipped));
        record["limit"] = json!(late.then_some(LIMIT_NOTE));
        record["fio_left"] = json!(fio_left.then_some(FIO_LEFT_NOTE));
        record["unstopped"] = json!(unstopped);
        record["load_end"] = json!(load_end);
        let exit = i32::from(cut.is_some());
        record["exit"] = exit.into();
        Ended {
            exit,
            measures,
            record,
        }
    }
}

/// The member `key` of a JSON object's `members`, as the cell's reader kept them.
fn member<'m>(members: &'m [(String, json::Value)], key: &str) -> Option<&'m json::Value> {
    (members.iter().find(|(name, _)| name == key)).map(|(_, value)| value)
}

/// Holds a receipt of `fio-run` to the run: its `workload_sha256` is the digest of the sealed copy of the workload file's bytes, which `fio-run` was handed, its `job_sha256` is the digest of the job text as it stands saved under the run's name, its `output_sha256` is the digest of fio's output as this case read and sealed it, and its `device` is a block device of the number `rdev`, the number the node was held to ahead of the run. That device is what `fio-run` read through its own opens of the name: a run whose `fio-run` opened a node of another type or number prints no line. The receipt shows neither which device fio opened nor a serial, so a node that stood at the name for fio's open alone, and another volume under the same number, pass this check; the serial under that number is held by the driver's second check of the node behind `fio-run`. The saved job text is held to the text the receipt hashes; that shows the file as it stands behind the run, and does not show which bytes fio opened at its name. The receipt is also held to this invocation by the four names in `handed`, fio's program, the device, the job text and the output, as this run handed them to `fio-run`: the first word of its argument vector is fio's program, the fifth names the output, the sixth is the job text, and its device's path is the device, so a receipt and an output of another run or cycle, which name other files, give no line. Equal names do not authenticate a receipt, and a pair of the same names that was moved away and put back is not told from the run's own. The receipt's other members are the tool's own and are not compared here: its form and status, the second and third words of its argument vector, which the judge holds to the device's word and the workload's span, the fourth, which names the output's format, and the word, the length and the file identity of its device. The judge binds the receipt to the workload and the output it is handed, the same sealed copies; this holds the two to the bytes whose digests `RECORD` states, ahead of the judge's run. The receipt is read by the cell's own reader of JSON, which refuses a key that repeats in an object: a receipt that states a member twice is read as no receipt, where a reader that keeps the last member would hold it to that one.
fn receipt_bound(
    receipt: &[u8],
    (workload, job, output): (&str, &str, &str),
    rdev: u64,
    handed: [&Path; 4],
) -> Result<(), String> {
    use json::Value as Read;
    let members = match json::parse(receipt) {
        Ok(Read::Object(members)) => members,
        Ok(_) => return Err("the receipt is no JSON object behind fio-run".to_owned()),
        Err(fault) => return Err(format!("the receipt behind fio-run: {fault}")),
    };
    let digest = |key: &str, held: &str| matches!(member(&members, key), Some(Read::Text(stated)) if stated == held);
    if !digest("workload_sha256", workload) || !digest("output_sha256", output) {
        return Err(
            "the receipt names another workload file or another output than the run's".to_owned(),
        );
    }
    if !digest("job_sha256", job) {
        return Err("the receipt names another job text than the saved one".to_owned());
    }
    let [fio_at, device_at, job_at, output_at] = handed.map(Path::to_str);
    let named = |value: Option<&Read>, prefix: &str, held: Option<&str>| {
        let stated = match value {
            Some(Read::Text(stated)) => stated.strip_prefix(prefix),
            _ => None,
        };
        held.is_some() && stated == held
    };
    let words: &[Read] = match member(&members, "arguments") {
        Some(Read::Array(words)) => words,
        _ => &[],
    };
    let invoked = words.len() == 6
        && named(words.first(), "", fio_at)
        && named(words.get(4), "--output=", output_at)
        && named(words.get(5), "", job_at);
    if !invoked {
        return Err(
            "the receipt names another fio, output or job text than this run handed fio-run"
                .to_owned(),
        );
    }
    let node: &[(String, Read)] = match member(&members, "device") {
        Some(Read::Object(node)) => node,
        _ => &[],
    };
    let block = matches!(member(node, "type"), Some(Read::Text(kind)) if kind == "block");
    let numbered = matches!(member(node, "rdev"), Some(Read::Integer(number)) if *number == rdev);
    match block && numbered && named(member(node, "path"), "", device_at) {
        true => Ok(()),
        false => Err(
            "the receipt names another device than the block node of the probed volume".to_owned(),
        ),
    }
}

/// Prints a run's end on `out`: each line and then `RECORD`, each behind a line feed as the cell's commands print theirs. A write that fails ends the run with exit 1.
pub(super) fn printed(ended: &Ended, out: &mut impl Write) -> i32 {
    let lines = ended.measures.iter().try_for_each(|measure| {
        let (tag, text) = measure.split_once(' ').unwrap_or((measure, ""));
        tagged(out, tag, text)
    });
    match lines.and_then(|()| tagged(out, "RECORD", &ended.record.to_string())) {
        Ok(()) => ended.exit,
        Err(error) => {
            said::said(format_args!(
                "characterize: standard output: {:?}",
                error.kind()
            ));
            1
        }
    }
}

/// What a characterization holds once every refusal of its admission has passed: the run's inputs, what the run takes of its workload, the sealed copy of the workload's bytes, the digests, the sealed tools, fio's program, what the cell's probe read of the volume, and the guard of the module's runs with the owner lock, both held to the run's end.
struct Admission {
    inputs: Inputs,
    kind: String,
    rate: u64,
    limit_us: u64,
    timed_us: u64,
    sums: Sums,
    workload: Pinned,
    executable_sha256: String,
    tools: Result<Tools, String>,
    fio: PathBuf,
    fio_sha256: String,
    serial: String,
    namespace: String,
    host: Host,
    boot: String,
    rdev: u64,
    _guard: AdmittedDir,
    lock: OwnerLock,
}

/// Whether the directory the run holds takes a characterization: it is a directory of mode 0700 that root owns, by the cell's own rule of a state directory, read through the lock's descriptor, so the job text, the output and the receipt stand where no other user reads them while the state path leads to this directory: `fio-run` makes them by that path's name, so a path moved behind this check receives them elsewhere, and the operator keeps the state path and its ancestors unchanged until the later of the command's return and the writers' end, at which `fio-run` and every fio process it started have exited and no process holds the node; it holds no owner file; and it holds no identity record. The raw run writes the volume and retires nothing, so an owner file that stands there would authorize a warm open of a volume whose bytes are fio's: the cell's pass that empties the state directory comes first. An identity record is the claim of a run of the cell, which can have passed its probe, and with it the probe's read of the mark, and not yet bound the volume: the mark this run installs would not refuse it, so the directory is refused while the claim stands. Only an entry that is not there reads as absent. An owner file of another state directory is not read.
pub(super) fn held_admitted(held: &Path, owner: u32) -> Result<(), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    state_rule(&held.join("."), owner).map_err(stated)?;
    let absent = |name: &str, stands: &str| match std::fs::symlink_metadata(held.join(name)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(stated(format!("{name}: {:?}", error.kind()))),
        Ok(_) => Err(stated(format!(
            "{name} stands in the state directory, {stands}"
        ))),
    };
    absent(
        state::OWNER,
        "and this entry writes the volume and retires no owner file: the cell's pass that empties the state directory comes first",
    )?;
    absent(
        IDENTITY,
        "the claim of a run of the cell that can have passed its probe and not yet bound the volume: the cell's pass that empties the state directory comes first",
    )
}

/// The guard of this module's runs on the directory at `state` and the state directory's owner lock, taken as the measure case's seal takes its lock: through the guarded directory's own descriptor, by its held form ([`AdmittedDir::held`]), and not by the name, so the lock file is made and the lock taken in the guarded directory, whatever stands at the name, and no other directory has a lock taken or a lock file made in it. Ahead of the acquisition the guarded directory is held to the cell's rule of a state directory, mode 0700 and `owner` as its owner, read through the guard's descriptor: a directory that the rule refuses is refused by the state's variable with no lock taken and no lock file made in it; the rule is read again under the lock ([`held_admitted`]), and a change of the directory's mode between the two reads is not prevented. The name is then held to the guarded directory by its numbers, with no link followed, and so is the lock's own directory: a name that leads to another directory or to none refuses the run with [`NAMED_ELSEWHERE`], and numbers of the guard or of the lock's own directory that cannot be read, or a lock whose own directory states other numbers, with [`GUARDED_ELSEWHERE`]; each refusal releases both.
///
/// After checking mode and owner, `guarded_lock` repeats the input check's overlap check through the guard's descriptor (`measure::held_apart`). If the state path changed after the input check and the opened directory overlaps the cell's device directory, `guarded_lock` returns the state variable's name before the acquisition creates the lock file.
pub(super) fn guarded_lock(state: &Path, owner: u32) -> Result<(AdmittedDir, OwnerLock), String> {
    guarded_lock_by(state, owner, OwnerLock::acquire)
}

/// [`guarded_lock`] with `acquire` as the acquisition of the owner lock at the path it is handed, which is the guard's held form: a case changes inside it what stands at the state directory's name.
pub(super) fn guarded_lock_by(
    state: &Path,
    owner: u32,
    acquire: impl FnOnce(&Path) -> std::io::Result<OwnerLock>,
) -> Result<(AdmittedDir, OwnerLock), String> {
    let device = Path::new(super::super::cell::device::DEVICE_DIR);
    guarded_lock_beside(state, owner, device, |_| Ok(()), acquire)
}

/// [`guarded_lock`] with `device` as the cell's device directory and `unlocked` as the check a run makes of the guarded directory, by its held form, behind the state rule and the overlap check and ahead of the acquisition: a refusal of `unlocked` ends the run with no lock asked for. A case runs the overlap check against a device directory it controls and hands in a check of its own.
pub(super) fn guarded_lock_beside(
    state: &Path,
    owner: u32,
    device: &Path,
    unlocked: impl FnOnce(&Path) -> Result<(), String>,
    acquire: impl FnOnce(&Path) -> std::io::Result<OwnerLock>,
) -> Result<(AdmittedDir, OwnerLock), String> {
    let guard = AdmittedDir::at(state)?;
    // The rule of mode and owner comes ahead of the acquisition, which makes the lock file: a directory the rule refuses gains no entry.
    state_rule(&guard.held().join("."), owner)
        .map_err(|why| format!("KESTRIKE_CELL_STATE: {why}"))?;
    super::measure::held_apart(&guard, device)?;
    unlocked(&guard.held())?;
    let lock = acquire(&guard.held())
        .map_err(|error| format!("KESTRIKE_CELL_STATE: the owner lock: {:?}", error.kind()))?;
    let guarded = guard.identity();
    let named = std::fs::symlink_metadata(state).ok();
    let named = named.map(|named| (named.dev(), named.ino()));
    match (
        guarded.is_some() && identity(&lock) == guarded,
        named == guarded,
    ) {
        (true, true) => Ok((guard, lock)),
        (true, false) => Err(NAMED_ELSEWHERE.to_owned()),
        (false, _) => Err(GUARDED_ELSEWHERE.to_owned()),
    }
}

/// The refusal of a run whose state path, behind the owner lock's acquisition, leads to another directory than the one its guard and its lock hold, or to none.
pub(super) const NAMED_ELSEWHERE: &str =
    "KESTRIKE_CELL_STATE: the path leads to another directory than the run's guard";

/// The admission of a characterization over `var`: each refusal in its order, and behind them what the run holds. The refusals of a variable's form and of the workload stand ahead of the state directory's creation, the read of fio's file behind it, and the guard, the directory's rule ahead of the owner lock and again under it, the probe and the node's check behind that; no tool is started and the volume is not written here.
fn admission(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Admission, String> {
    limits_as_errors().and_then(|()| children_awaited())?;
    if let Some(refusal) = stepped(var) {
        return Err(refusal.to_owned());
    }
    let serial = serial_named(var)?;
    let var = &serial_reader(var, serial.as_deref());
    let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        ..
    } = checked(var)?;
    class_admitted(&inputs.class)?;
    // The measure case of this module removes its capture samples and its receipt as an earlier run's output, so no input of this run stands there, as none of that case's does.
    if let Some(name) = reserved_input(var, &inputs) {
        return Err(name.to_owned());
    }
    fio_named(var)?;
    let spans = (plan.steady_s, plan.saturation_s);
    limit_admitted(inputs.limit_s, spans)?;
    let sums = Sums::of_workload(&workload).ok_or(
        "KESTRIKE_CELL_WORKLOAD: its classes give no conversion of a raw rate to body bytes a second: no class has a weight, or the classes of one whole-block length hold no whole percent of the weights",
    )?;
    let bytes = reread(&inputs, &workload, first.as_deref())?;
    misses_admitted(&bytes)?;
    // The bytes read behind the input check, which equal the read ahead of it and parse to the workload the check admitted, are sealed here and handed to both tools, so the span that `fio-run` writes is derived from them and from no later read of the file's name.
    let sealed = Pinned::of(&bytes).map_err(|error| {
        format!(
            "KESTRIKE_CELL_WORKLOAD: its sealed copy: {:?}",
            error.kind()
        )
    })?;
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return Err("characterize runs as root in the host's PID namespace".to_owned());
    }
    let binder = admitted(var, host, &inputs.state, &workload.kind)?;
    settled(&inputs.state, 0)?;
    let mut now = clock_us;
    let (fio, fio_sha256) = fio_of(var, &inputs.state, (&mut now, plan.limit_us))?;
    // The guard of this module's runs is taken ahead of the owner lock, as the case `measure` takes it, so a run of either case that lives in the directory refuses this one with no lock taken. The lock is held to the run's end and to the guarded directory: no command of the cell that is given this state directory binds the volume while fio runs on its kernel node. A command given another state directory is not held off by it, which the usage text leaves to the operator.
    // Under the guard and ahead of the owner lock's acquisition, the inputs and fio's program are compared with the entry at the lock's name: in a candidate's executor the acquisition sets that entry's mode, so an input that is the entry is refused here; the baseline's executor makes the same refusal, though the start form's acquisition sets no mode on a lock file that stands.
    let beside = Path::new(super::super::cell::device::DEVICE_DIR);
    let free = |held: &Path| unlocked(var, &inputs, held, &fio);
    let (guard, lock) = guarded_lock_beside(&inputs.state, 0, beside, free, OwnerLock::acquire)?;
    held_admitted(&binding::held_state(&lock), 0)?;
    // The inputs and fio's program are held against the admitted directory as well, through the lock's own descriptor: the checks ahead of the lock read the state path as it led then.
    let held_inputs = Inputs {
        state: binding::held_state(&lock).join("."),
        ..inputs.clone()
    };
    let held_name =
        reserved_input(var, &held_inputs).or_else(|| colliding_input(var, &held_inputs));
    if let Some(name) = held_name {
        return Err(name.to_owned());
    }
    fio_placed(&held_inputs.state, &fio)?;
    // After the checks by path, `aliased` compares the shared inputs and fio's program by device and inode under the owner lock, which catches a hard link of a reserved entry in the held directory.
    aliased(var, &inputs, &binding::held_state(&lock), &fio)?;
    // The cell's own probe reads the volume under the lock: its node, its serial and what the state directory records of a binding. The stop mark is read through the lock's descriptor ahead of it, as the case `measure` reads it: over the start commit's cell the probe takes the mark at the path the lock resolved, which can lead to another directory by then.
    let read = unmarked(binder.host(), |lock| {
        device(serial.as_deref(), &inputs, &binder, lock)
    });
    let device = read(&lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"))?;
    volume_admitted((device.step, device.size), inputs.bytes)?;
    // The node that `fio-run` is handed by its name is held to the probed volume ahead of every tool, and its number is kept for the receipt's device and for the check behind `fio-run`.
    let host = binder.host().clone();
    let rdev = node_of(&host, (&device.serial, &device.namespace), &node_opened)?;
    Ok(Admission {
        kind: workload.kind.clone(),
        rate: plan.rate,
        limit_us: plan.limit_us,
        timed_us: u64::try_from(timed_s(spans).saturating_mul(1_000_000)).unwrap_or(u64::MAX),
        sums,
        workload: sealed,
        executable_sha256,
        tools,
        fio,
        fio_sha256,
        serial: device.serial,
        namespace: device.namespace,
        host,
        boot: device.boot,
        rdev,
        _guard: guard,
        lock,
        inputs,
    })
}

fn characterized(var: &dyn Fn(&str) -> Option<OsString>) -> i32 {
    let admission = match admission(var) {
        Ok(admission) => admission,
        Err(reason) => return usage(&reason),
    };
    let stated = Stated {
        executable_sha256: &admission.executable_sha256,
        serial: &admission.serial,
        rate: admission.rate,
        load_start: load(),
    };
    let named = (admission.serial.as_str(), admission.namespace.as_str());
    let raw = Raw {
        inputs: &admission.inputs,
        kind: &admission.kind,
        tools: &admission.tools,
        fio: &admission.fio,
        fio_sha256: &admission.fio_sha256,
        rdev: admission.rdev,
        node: &|| node_of(&admission.host, named, &node_opened),
        boot: &admission.boot,
        workload: &admission.workload,
        sealing: Some(&admission.lock),
        limit_us: admission.limit_us,
        timed_us: admission.timed_us,
        sums: admission.sums,
        install_run: warm_cycle::install_run(),
    };
    // At an end where the writer's end is unproven the record is printed first, so the operator reads the run's end, and the guard and the owner lock, which the admission holds to this function's return, are then kept until a mark of this boot stands.
    match raw.run(&stated, &mut clock_us, &load) {
        Ok((ended, proven)) => {
            let exit = printed(&ended, &mut Printed);
            if !proven {
                raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE));
            }
            exit
        }
        Err(reason) => usage(&reason),
    }
}

/// The characterization of the raw volume on its kernel node; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume on its kernel node with no binding on record, fio, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn characterize() {
    said::entered();
    std::process::exit(queued(|| characterized(&|name| std::env::var_os(name))));
}
