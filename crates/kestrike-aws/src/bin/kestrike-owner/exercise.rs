//! The lab build's four words of the exercise on a lab host pair: `start`, `kill`, `supervised-restart` and
//! `stop`. Each acts on one volume's supervised owner through its unit and its supervisor's record, and
//! each is a thin caller: the bind command's run, the kill, the record's read and the reading of whether a
//! recorded child runs are functions of the kernel crate (`kestrike::bind::supervise`), and the unit is
//! asked through the bind tree's tool runner.
//! No word constructs a gate or starts an owner: the unit's supervisor does. The words themselves open no
//! device and take no owner lock; `start` runs the bind command its caller gives, which acts on what its
//! own words name, and no word checks that those name the configuration's volume or state directory; the
//! child that `kill` ends holds its device.
//!
//! - `start --config FILE -- BIND-PROGRAM [WORD...]`: it runs the bind command once, prints
//!   `bind status=N line=...` with the command's status and the first line of at most 65,536 bytes of its
//!   standard output, with bytes that are no text replaced and a carriage return printed as a space, asks
//!   the unit to start where that status is 0, and ends at 0 once the supervisor's record shows a child
//!   that serves, or a newest child that waits: one with no end, whose last `status`
//!   line is of the phase `Standby` and whose process runs, as on a host the records name standby or in
//!   no role; it prints the time of that status line as `standby_us`, and that line shows no role. It
//!   ends at status 1 over a newest child that keeps its custody while its process runs
//!   (SERVES-MEANS-RUNS).
//! - `kill --config FILE`: it sends `SIGKILL` to the record's newest child alone, through a descriptor
//!   held to the process ID, the start tick and the command line that the record states of it, and prints
//!   the note of the kill, which stands in the state directory's kill file as well. With no child named it
//!   takes the record's newest child whichever it is, as a run by hand does. With
//!   `--child VOLUME INCARNATION PID TICK` behind the file it takes the child that its caller judged, by
//!   the volume, the incarnation, the process ID and the start tick of that child's `start` line: where
//!   the record's newest child with no end is another one, it sends no signal, ends at status 1 and its
//!   line names the child it found (`Judged` and `Unkilled::Another` of the kernel crate). One `kill` runs at a
//!   time over a state directory. A kill leaves the mark of the boot and the pool's files where the
//!   killed child had laid the mark, as a start does on a host that its configuration lists as one that
//!   may run with no IOMMU: the owner's next start under that mark proves its devices quiet, lifts the
//!   mark and ends with status 10, and the start behind it goes on; where that start is refused, the
//!   hold-device runbook (`docs/runbooks/failover/RB-hold-device.md`) restores the host.
//! - `supervised-restart --config FILE`: it starts nothing and reads the record as it stands. Behind a
//!   kill it waits until the record shows the killed child's end by signal 9 and a child of the killed
//!   one's volume, started behind it, that reached the phase `Serving`, and prints the times of the
//!   restart on one line. Where no kill file
//!   names a child of the record, as in a run that sends no kill, it waits until the newest child serves,
//!   as `start` reads it, and prints that child, or ends short as `start` does over a newest child that
//!   keeps its custody while its process runs. Behind a kill it ends short over such a child as well,
//!   where the record shows the killed child's end by signal 9 and no child of the note's volume behind
//!   it that reached `Serving`.
//! - `stop --config FILE`: it asks the unit to stop and ends at 0 once the unit reads `inactive`, inside a
//!   stated bound. It releases nothing: the volume's binding stays as `start` left it.
//!
//! What the words keep:
//!
//! - WORDS-RUN-NOTHING-REFUSED: a command line that is none of the four forms, a FILE that is no
//!   configuration of a unit, a BIND-PROGRAM that is no absolute path and a configuration that is refused
//!   each end the word at status 2 with nothing run: no bind command, no request of the unit, no signal.
//!   The clause on a unit is of `start` and `stop`, and it is judged by the file's place and ending and
//!   the letters of its stem alone: a name that the service manager refuses is refused there, behind the
//!   bind. `kill` and `supervised-restart` act on the state directory of any configuration that loads,
//!   so `kill` sends its signal for a file outside the unit's directory too.
//! - UNIT-BY-ITS-FILE: `start` and `stop` act on the unit `kestrike-owner@<i>.service` whose `ExecStart`
//!   reads `FILE`: `FILE` is `<i>.conf` in the unit's configuration directory, and `<i>` is its stem. The
//!   unit is the one the file names, and the child is the one of the state directory's record, whichever
//!   unit's supervisor holds that directory.
//! - BIND-AHEAD-OF-THE-UNIT: the unit is asked for only behind a bind command that ended at status 0. The
//!   bind command takes this command's environment, working directory and standard error, as the bind
//!   runbook runs the bind from its operator's shell, and it is the caller's whole command: the word adds
//!   no word to it and searches no path for it.
//! - SERVES-MEANS-RUNS: the record holds no mark of a supervisor's start, and a supervisor that ended
//!   without its child's `end` line, at its unit's stop timeout or at a loss of power, leaves a newest
//!   child that the record shows at the phase `Serving` with no end, whatever the unit reads then: a unit
//!   reads `active` from its supervisor's exec, ahead of that supervisor's first `start` line. So `start`
//!   and `supervised-restart` take the record's newest child as one that serves only where the record
//!   shows no end of it and no custody line of it, the last `status` line that this build reads for it is of
//!   the phase `Serving`, and
//!   the process that its `start` line names runs at the look (`running` of the kernel crate, under the
//!   bound of that identity: a process of the same ID, start tick and command line, or one of another
//!   boot, reads as the child). Each word that reads a child as one that runs, `start`,
//!   `supervised-restart` and `kill`, stands in the PID namespace and the time namespace of the
//!   supervisor that wrote the record: in another PID namespace the recorded ID names another process or
//!   none, and in a time namespace that shifts the boot clock the process's start tick reads otherwise,
//!   so there a child that runs reads as one that does not. A `status` line whose phase or withdrawal
//!   label this build does not know changes nothing, so the record is read with the build that wrote it
//!   or a later one. As a limit, the
//!   supervisor takes a status as written also where its
//!   line's write failed and writes no line for that phase again, so the record can lack a child's change
//!   of phase for good, and the words read the phase of the last line that was written. The `Serving`
//!   line that the rule asks for can stand in the record from before the word began, and its age rules
//!   no child out: the rule's conditions hold for such a child as for any other, a last `status` line
//!   that this build reads of the phase `Serving`, no end, no custody line and a process that runs at
//!   the look. The restart's line behind a kill whose note names a child of the record is no such
//!   reading: it takes the record's history (TIMES-OF-THE-RECORD). A further limit: `start` and
//!   `supervised-restart` hold the record to no rule of its owner and its mode, which `kill` alone does,
//!   so they read, and end at 0 over, a record that `kill` refuses; they act on nothing.
//!   An owner that keeps its custody and parks prints a line under the kernel crate's custody tag
//!   (`CUSTODY`), which the supervisor writes into its record as a `line` line of that child, and it need
//!   not publish a status behind it: an owner that parks inside a serving turn leaves `Serving` as its
//!   last `status` line. The kernel crate's reader gives each child that line (`Run::custody`), and
//!   `status` prints such a newest start as `KeepsCustody`. The two words take no such child as one that
//!   serves, whether the custody line stands behind the child's last `status` line or ahead of it. The
//!   supervisor starts no child until that process has ended, so over a newest child with no end, with
//!   its custody line and with a process that runs at the look, `start`, and `supervised-restart` where
//!   no kill file names a child of the record, end short with status 1 behind the line that names the
//!   child and its custody. That end needs a process that the words can hold to the process ID, the start
//!   tick and the command line of the child's `start` line: a parked child whose `start` line holds no
//!   start tick is never read as one that runs, and the words wait on over it. Behind a kill
//!   `supervised-restart` ends so, behind the same line, where the
//!   record shows the noted child's end by signal 9 and, behind it, no child of the note's volume that
//!   reached `Serving`. That end is one look's reading (WAITS-HAVE-NO-BOUND): a `Serving` status that the
//!   parked child published before it parked can still reach the record behind its custody line, and a
//!   second run of the word with the same note then prints the restart's times. A successor that served
//!   is the restart's, whether or
//!   not it or a later child parked since (TIMES-OF-THE-RECORD). One function holds the reading for both
//!   words (`parked`), and it reads the record's newest child whatever volume its `start` line names: a
//!   parked child of another volume keeps the supervisor from its next start as well, and the line
//!   states that child's own volume. Where that child's process does not run at the look and the record
//!   does not show its end yet, as right behind a kill, the two words take it as they take a child in
//!   another phase and wait on, since the supervisor's next child can serve. The record holds the custody
//!   line only where the owner's write of it and the supervisor's write of its `line` line were both
//!   taken; where either failed, the words read the child by its last `status` line.
//!   The words take the record's
//!   children as the kernel crate's reader lists them: a whole `start` line that does not read is no
//!   child, and this build's writer writes no such line. While such a line is the record's last whole
//!   `start` line, `start` and `supervised-restart` read the child ahead of it and `kill` refuses the
//!   record; a `start` line that reads, behind it, is the record's newest child again.
//! - WAITS-HAVE-NO-BOUND: `start` and `supervised-restart` give their waits no bound. A child that ends
//!   short is followed by the supervisor's next one, which can be the one that serves, so neither ends
//!   short behind a child's end. `start` ends short where the unit reads `inactive` or `failed`.
//!   `start`, and `supervised-restart` where no kill file names a child of the record, end short over a
//!   newest child that keeps its custody while its process runs (SERVES-MEANS-RUNS): the supervisor
//!   starts no child behind it until that process has ended.
//!   `supervised-restart` reads no unit. Behind a kill it ends short where the record shows the noted
//!   child's end otherwise than by signal 9, and where it shows no end of that child and a child started
//!   behind it: a child takes no line behind a later start, so no line of the record could end that wait.
//!   It ends short as well where the record shows that child's end by signal 9, no child of the note's
//!   volume behind it that reached `Serving`, and a newest child that keeps its custody while its process
//!   runs, as a successor does that parked ahead of its first `Serving` status: the supervisor starts no
//!   child behind that one while its process runs. That end is one look's reading. The supervisor writes
//!   a child's output lines into its record ahead of that child's status frames, each in a write of its
//!   own, and an owner's relay writes a status into its status pipe up to 10 ms behind the status's
//!   publication, while a park writes its custody line straight to standard output. So a look can read
//!   the custody line of a successor whose `Serving` status, published before the park, reaches the
//!   record behind it; a second run of the word with the same note then prints the restart's times.
//!   The park is one of two records behind which the supervisor starts no child. The other is a child's
//!   end at a last status: a `run` that ends with status 2 or 9 is the volume's last end under its
//!   supervisor, which starts no child behind it and ends, and the unit starts no supervisor behind
//!   those two statuses. Over a newest child that parks the word ends short, as stated above. Behind a
//!   successor's end at a last status, ahead of a `Serving` status of it, the word waits on to its
//!   caller's deadline, with no bound of its own, as a limit: it reads no unit, and an ended child is no
//!   child that parks. With no kill file that names a child of the record it waits the same way behind
//!   such an end of the newest child.
//!   Where the record shows no end of the noted child and, behind it, a whole `start` line that is no
//!   child, the word waits on, since the reader lists no child behind the noted one. It waits so only
//!   while that line is the record's last whole `start` line: a `start` line that reads, behind it, is a
//!   child started behind the noted one, and the word then ends short.
//!   The caller's deadline bounds both. The one step of the words with a bound of its own is a request of
//!   the unit, or a look at it, under the tool runner's envelope: `systemctl` is killed 30 s behind its
//!   start and its end awaited for 5 s more, so one such run returns inside 35 s. The 35 s cover one run
//!   of `systemctl` and no word: `start` makes one request and then one look a wait, with no bound on
//!   their count, and `stop` one request and at the most [`STOP_LOOKS`] looks. A `start` that ends at
//!   status 1 there can leave the unit's start queued with the service manager.
//! - REPORTS-OR-NO-ZERO: each word's report is one line on standard output, and a word whose report that
//!   stream refused does not end at 0.
//! - RECORD-BY-ITS-END: the words read the supervisor's record through the kernel crate's reader, which
//!   takes the record's last 16 MiB. Of a record longer than that, the reader passes over the first
//!   line of those bytes, whole or cut, since it does not tell the two apart. So a child whose `start`
//!   line stands ahead of those bytes, or is their first line in such a record, is seen by no word.
//! - A-SENT-SIGNAL-IS-NO-STATUS-1: `kill` ends at status 1 only where it sent no signal. Such a kill
//!   keeps an earlier kill's note where it is refused ahead of its removal of the kill file or at that
//!   removal; one whose signal the kernel refused has removed it and writes none. Behind a signal
//!   that was sent it ends at 0, or at [`UNNOTED`] where the kill file's write was not confirmed or the
//!   report was refused. Behind a sent signal no earlier kill's note stands: the kill file holds this
//!   kill's note where its write was confirmed, and can hold it where it was not, since the write
//!   installs the file and then syncs the directory. So behind [`UNNOTED`] `supervised-restart` prints
//!   the form of the note it reads. No second `kill` is sent behind either status: each `kill` takes
//!   the record's newest child anew, which is the killed child until the record shows its end, so a
//!   second one can signal that child again and replace the first note's readings, and is the
//!   supervisor's next child once that child's `start` line stands.
//! - TIMES-OF-THE-RECORD: every time the words print is a reading of the owner host's boot clock in
//!   microseconds: the two readings the kill took around its signal, and the times of lines of the
//!   supervisor's record. The caller of `kill` stands in the PID namespace and the time namespace of the
//!   supervisor that wrote the record, beside the one boot. Each of the two readings falls back by itself
//!   where the clock refused it twice, the first to 0 and the second to the first reading, so a first
//!   reading of 0 can stand ahead of a second one that was read. The record holds a `status` line for a child's first status and for each
//!   change of its phase or of its withdrawal label, and none for a status of a period, so
//!   `last_status_us` is the time of the killed child's last such change and no time of its last status
//!   period. `successor`, `started_us` and `serving_us` are of the first child of the note's volume behind
//!   the killed one that
//!   reached `Serving`, whether or not that child still runs or has parked with its custody line since;
//!   `first_status_us` is the first `status`
//!   line, behind the killed child's end, of a child of that volume whose `start` line the record holds as
//!   a child's,
//!   whichever such child wrote it. Where a child ended short ahead of the successor, it is that child's
//!   where that child wrote a `status` line, which a short child need not have done, and the successor's
//!   own where none did. A child behind the killed one whose `start` line names another volume, as a
//!   supervisor leaves it that ran over the same state directory under a configuration of another volume,
//!   is no successor and gives no time, so every child that the line reads is of the volume it states.
//!   The times of a restart's line compare within one boot: the record
//!   holds no mark of its boot, so a boot between the kill and the report voids the line.
//!
//! The statuses stand in one table ([`STATUSES`]), which the usage text prints.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::time::Duration;

use kestrike::bind::supervise::{
    Judged, Killed, Run, Waited, kill, killed, ran, recorded, running,
};
use kestrike::bind::{Kernel, SysfsKernel, pause};
use kestrike::failover::report::Phase;
use kestrike::host::config::Config;

use crate::supervise::{FAILED, REFUSED, loaded, said};

/// The word did what its form states.
pub(crate) const DONE: u8 = 0;
/// `start`: the bind command ended at another status than 0, and the unit was not asked for.
pub(crate) const UNBOUND: u8 = 3;
/// `stop`: the unit reads `failed`, or did not read `inactive` inside the bound of the word's wait.
pub(crate) const UNSTOPPED: u8 = 4;
/// `kill`: the signal was sent, and the kill file's write was not confirmed or standard output refused
/// the note.
pub(crate) const UNNOTED: u8 = 5;

/// The statuses of the four words, each with the words the usage text prints for it. Status 1 and status 2
/// are the ones the words `supervise` and `status` end with for the same two ends.
pub(crate) const STATUSES: [(u8, &str); 6] = [
    (DONE, "the word did what its form states"),
    (
        FAILED,
        "the word ended short behind a configuration it accepted; a kill that ends so sent no signal, and \
         a start whose report of the bind was refused ends so with the unit not asked for, whatever the \
         bind's status was",
    ),
    (
        REFUSED,
        "the command line or the configuration is refused, and nothing was run",
    ),
    (
        UNBOUND,
        "start: the bind command's status was not 0, and the unit was not asked for",
    ),
    (
        UNSTOPPED,
        "stop: the unit reads failed, or did not read inactive in 1240 looks a quarter of a second apart",
    ),
    (
        UNNOTED,
        "kill: the signal was sent, and the kill file's write was not confirmed or standard output refused \
         the note",
    ),
];

/// The four command lines this module answers and what each word prints, ahead of the statuses' table.
const FORMS: &str = "\
usage: kestrike-owner start --config FILE -- BIND-PROGRAM [WORD...]
       kestrike-owner kill --config FILE [--child VOLUME INCARNATION PID TICK]
       kestrike-owner supervised-restart --config FILE
       kestrike-owner stop --config FILE
start and stop take FILE as /etc/kestrike-owner/<i>.conf and act on the unit kestrike-owner@<i>.service. \
They are run in the host's own mount namespace, as the bind is.
start runs BIND-PROGRAM, an absolute path, with its WORDs, once, with this command's environment, working \
directory and standard error, as the bind runbook runs the bind from its operator's shell. It prints \
`bind status=N line=<the program's first output line>`, with `status=signal:N` for a program a signal \
ended and `status=wait:0x<raw>` for a wait status that is neither an exit nor a signal, and asks for the \
unit only behind status 0. The line is the first line of at most 65,536 bytes of the program's standard \
output, with bytes that are no text replaced and a carriage return printed as a space. It then prints \
`start volume=V incarnation=N serving_us=T` once the supervisor's record shows no end of its newest \
child and no custody line of it, a line whose text opens with `custody `, the last status line that \
this build reads for that child is of the phase Serving, and the \
process that child's start line names runs at that look. A status line whose phase or label this build \
does not know changes nothing, so the record is read with the build that wrote it or a later one. A \
child whose start line holds no start tick is never taken \
as one that serves. Where the newest child has no end, the last status line that this build reads \
for it is of the phase Standby and its process runs, start prints \
`start volume=V incarnation=N standby_us=T` in that \
line's place, T being the time of that status line, and ends at 0: the host waits as a standby or in no \
role, and the line shows no role. A start that ends short, or that its \
caller ends, can leave the volume bound and the unit started.
kill prints `kill volume=V incarnation=N pid=P start_us=T before_us=T after_us=T`: the child it sent \
SIGKILL, the time of that child's start line in the supervisor's record, and the two readings around the \
signal; each of the two falls back by itself where the clock refused it twice, the first to 0 and the \
second to the first reading. With no child named, kill takes the newest child of the supervisor's \
record whichever it is, as a run by hand does. With --child it takes the child that its caller judged, \
by the volume, the incarnation, the process ID and the start tick of that child's start line in the \
record, in that order: where the record's newest child with no end is another one, kill sends no \
signal, ends with status 1 and its line names the child it found; operands that do not read as those \
four are refused with status 2. Its caller stands in \
the PID namespace and the time namespace of the supervisor that wrote the record, as the callers of \
start and of supervised-restart do: each of the three reads a child as one that runs by the process \
under its recorded ID, with its start tick and its command line. A child that is still inside its exec \
shows no command line: a kill at that look, right behind the child's start, ends with status 1 and the \
line that the process under the recorded ID could not be held to the record. The same line stands \
for a process that has ended and is not reaped yet, for another process under the recorded ID and for \
a start tick or a command line that does not read. Where no process holds the recorded ID any more, \
the kill ends with status 1 as well and its line reads `the recorded child's descriptor: ` with the \
kernel's error. A kill that ends with status 1 sent no signal. A kill run again reads \
the record's newest child anew, at that later look: that is the refused child only while no later \
child has started, so a second run ends whichever child the record then names as its newest, or is \
refused again. One kill runs at a \
time over a state directory. A kill that sends no signal keeps the kill file of an earlier kill, but \
for one whose signal the kernel refused, which has removed it and writes none. Behind a signal that was \
sent no earlier kill's note stands: the kill file holds this kill's note where its write was confirmed \
and can hold it where it was not, so behind a kill that ended at status 5 supervised-restart prints the \
form of the note it reads. The child that kill ends \
held its devices' queues: the volume's controller and the host's card can go on writing into memory \
that was the process's, and the card can send such memory to the other host. Run kill only on a host \
that carries no other measured owner, no other job and no process whose memory matters, and take no \
counted run on that host behind the kill until the mark of the boot is lifted. A kill leaves the mark \
of the boot and the pool's files where the killed child had laid the mark, as a start does on a host \
that its configuration lists as one that may run with no IOMMU: the owner's next start under that \
mark proves its devices quiet, lifts the mark and ends with status 10, and the start behind it goes \
on; where that start is refused, docs/runbooks/failover/RB-hold-device.md restores the host.
supervised-restart starts nothing and reads the record as it stands, so a cycle's reset stands ahead of \
it. It reads the kill file once, at its start, so it is run behind the kill's return. Behind a kill it \
prints `supervised-restart volume=V killed=N successor=M signal_sent_us=A..B \
end_seen_us=T started_us=T serving_us=T last_status_us=T first_status_us=T`: A and B are the kill's two \
readings; end_seen_us is the time of the killed child's end line; successor, started_us and serving_us \
are of the first child of the note's volume behind it that reached the phase Serving, whether or not \
that child still runs or has parked since; \
last_status_us is the time of the killed \
child's last status line, its last change of phase or of withdrawal label and no time of its last status \
period, or `none` for a child killed ahead of its first status; first_status_us is the time of the first \
status line, behind the killed child's end, of a child of that volume whose start line the record holds, \
whichever \
such child wrote it: a child that ended short ahead of the successor need not have written one. A child \
of another volume behind the killed one is passed over: it is no successor and gives no time. It \
ends at status 1 where the \
record shows the killed child's end otherwise than by signal 9, or no end of it and a child started \
behind it, or its end by signal 9, no child of the note's volume behind it that reached the phase \
Serving, and a newest child that keeps its custody while its process runs. Where no kill file names \
a child of \
the record it prints `supervised-restart volume=V serving=N` once the newest child serves, as start \
reads it: no end of it and no custody line of it in the record, its last status line that this build \
reads of the phase Serving, \
and its process running at that look.
stop prints `stop unit=U state=inactive`.
The words read the last 16 MiB of the supervisor's record, and of a longer record they pass over the \
first line of those bytes, whole or cut: a child whose start line stands ahead of them, or is that \
first line, is not seen. They take the record's children as the reader lists them: a whole start line that \
does not read is no child. While such a line is the record's last whole start line, start and \
supervised-restart read the child ahead of it, \
supervised-restart behind a kill waits on where the noted child has no end, until its caller's \
deadline, and kill refuses the record; a start line that reads, behind it, is the newest child again. \
This build's writer writes no such line. One limit: start and supervised-restart hold the record to no \
rule of its owner and its mode, which kill alone does, so they end at 0 over a record that kill \
refuses. A child that keeps its custody and parks is no child that serves, whatever its last status \
line says: status prints it as KeepsCustody, and the supervisor starts no child until its process is \
ended. Over a newest child with no end, with its custody line and with a process that runs at the \
look, start, and supervised-restart where no kill file names a child of the record, end at status 1 \
behind the line `incarnation N of volume V keeps its custody and serves nothing: the supervisor starts \
no child until that process is ended`; they wait on where the record does not show that child's end \
yet and its process is not read as one that runs at the look. Behind a kill supervised-restart ends \
at status 1 behind \
the same line, where the record shows the killed child's end by signal 9 and no child of the note's \
volume behind it that reached the phase Serving: the supervisor starts no child behind a parked one \
while its process runs. That end is one look's reading: a Serving status that the parked child \
published before it parked can still reach the record behind its custody line, and supervised-restart \
run again with the same note then prints the times. That newest child is the record's, whatever volume \
its start line \
names, and the line states its volume. The words read a process as the child's by the process ID, \
the start tick and the command line of its start line, so a parked child whose start line holds no \
start tick is never read as one that runs: the words wait on over it and print no such line.
Every time is a reading of this host's boot clock in microseconds, and the times of a restart's line \
compare within one boot: a boot between the kill and the report voids the line. start and \
supervised-restart wait \
with no bound of their own, and their caller's deadline ends them. One such wait is a limit: a child \
that ends with status 2 or 9 is the last under its supervisor, which starts no child behind it and \
ends, and the unit starts no supervisor behind those statuses. supervised-restart reads no unit: \
behind a kill, where the killed child's successor ends so ahead of a Serving status of it, and with \
no kill file that names a child of the record, where the newest child ends so, it waits on until its \
caller's deadline. The one step with a bound is a \
request of the unit, or a look at it: systemctl is killed 30 s behind its start and its end awaited for \
5 s more, so one such run returns inside 35 s. The 35 s cover one run of systemctl and no word: start \
makes one request and then one look a wait, and stop one request and at the most 1240 looks. A start \
that ends at status 1 there can leave the unit's \
start queued.
statuses:";

/// The usage text: the four forms, what each word prints, and each status of [`STATUSES`].
pub(crate) fn usage() -> String {
    let mut usage = FORMS.to_owned();
    for (status, words) in STATUSES {
        usage.push_str(&format!("\n  {status}  {words}"));
    }
    usage
}

/// The directory the unit `kestrike-owner@.service` reads its instances' configurations from.
pub(crate) const UNITS: &str = "/etc/kestrike-owner";
/// The wait between two looks at the record or at the unit.
const LOOK: Duration = Duration::from_millis(250);
/// The most looks `stop` takes at its unit, 310 s of waits: the unit's stop timeout twice, which the
/// service manager can take to end a supervisor that does not end on its `SIGTERM`, and ten seconds.
pub(crate) const STOP_LOOKS: u32 = 1240;
/// The number of `SIGKILL`, as an `end` line of the supervisor's record states the signal that ended a
/// child.
const SIGKILL: i32 = 9;

/// A command line of one of the four forms: the word it opens with and, for `start`, the bind command,
/// and for `kill` the child that the command line names, or none.
enum Asked<'w> {
    Start(&'w OsStr, &'w [OsString]),
    Kill(Option<Judged>),
    Restarted,
    Stop,
}

/// The run of a bind command: the program and its words in, and its exit status and the first line of its
/// standard output back. Its error has two causes: a program that did not start, and a program that ran
/// while the read of its output or the wait for its end failed. Behind the second the bind command ran.
pub(crate) type Bind<'a> = &'a dyn Fn(&OsStr, &[OsString]) -> io::Result<(ExitStatus, Vec<u8>)>;

/// What a word reads and does beside its files: the unit's configuration directory, the run of
/// `systemctl` with its words, which returns that program's standard output, the run of the bind command,
/// whether a child of the record runs, the wait between two looks, and the two streams it prints to. The
/// process's own invocation gives the bind tree's tool runner and the kernel crate's run of a bind
/// command, its reading of a recorded child and its pause.
pub(crate) struct Exercise<'a> {
    pub(crate) units: &'a Path,
    pub(crate) systemctl: &'a dyn Fn(&[&str]) -> io::Result<String>,
    pub(crate) bind: Bind<'a>,
    pub(crate) running: &'a dyn Fn(&Run) -> bool,
    pub(crate) pause: &'a dyn Fn(Duration) -> io::Result<()>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's standard output as the four words write their reports to it: a duplicate of descriptor 1
/// as a file, as the word `format-set` writes its set. The process's own handle answers a write with
/// success where the descriptor is open for reading alone, and the duplicate's write returns that error,
/// so the word sees its report refused (REPORTS-OR-NO-ZERO). Where the duplicate could not be made, each
/// write is refused with that cause's words, and the word ends as one whose report its stream refused.
/// The refusal carries no kind of its cause: a caller that writes a whole line makes a write of the kind
/// `Interrupted` again, and behind a duplicate that was not made every write would end that way.
pub(crate) enum Reports {
    Own(File),
    Unmade(io::Error),
}

impl Write for Reports {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Own(out) => out.write(bytes),
            Self::Unmade(cause) => Err(io::Error::other(cause.to_string())),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Own(out) => out.flush(),
            Self::Unmade(_) => Ok(()),
        }
    }
}

/// A standard stream of the process as a word writes to it: a duplicate of `stream`'s descriptor as a
/// file, whose write returns the refusal of a descriptor that is open for reading alone, and a stream
/// that refuses each write where no duplicate could be made, as of a descriptor that is closed
/// (REPORTS-OR-NO-ZERO).
pub(crate) fn checked(stream: &impl AsFd) -> Reports {
    let own = stream.as_fd().try_clone_to_owned();
    own.map_or_else(Reports::Unmade, |own| Reports::Own(File::from(own)))
}

/// The process's own invocation, whose words behind its name are `words`: the status of one of the four
/// words, or `None` where the first word is none of them.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let mut out = checked(&io::stdout());
    let mut err = io::stderr();
    let mut exercise = Exercise {
        units: Path::new(UNITS),
        systemctl: &|words| SysfsKernel.run("systemctl", words, ""),
        bind: &ran,
        running: &running,
        pause: &pause,
        out: &mut out,
        err: &mut err,
    };
    exercise.invoked(words)
}

/// The line of a request of `unit`, or of a look at it, that the service manager refused.
fn unasked(unit: &str, error: &io::Error) -> String {
    format!("the unit {unit}: {error}")
}

/// The line of a newest child of `runs` that keeps its custody and serves nothing (SERVES-MEANS-RUNS): the
/// record shows no end of it and its custody line, and `running` reads the process that its `start` line
/// names as one that runs at this look. The supervisor starts no child behind it until that process has
/// ended. The line is that look's reading. For [`serving`] no later line changes it: a child with a custody
/// line serves nothing, whatever status follows. For [`restart`] behind a kill a later line can: a
/// `Serving` status that the child published before it parked can still reach the record behind the
/// custody line, and the child is then a successor that served (WAITS-HAVE-NO-BOUND). The child
/// is the record's newest whatever volume its `start` line names, and the line states that volume.
/// `None` for every other record, one whose newest child keeps its custody while its process does not run
/// among them: a process that has ended keeps the supervisor from no start, and its next child can serve.
fn parked(runs: &[Run], running: &dyn Fn(&Run) -> bool) -> Option<String> {
    let newest = runs
        .last()
        .filter(|newest| newest.end.is_none() && newest.custody)?;
    let (volume, incarnation) = (newest.start.volume.as_str(), newest.start.incarnation.get());
    running(newest).then(|| {
        format!(
            "incarnation {incarnation} of volume {volume} keeps its custody and serves nothing: the \
             supervisor starts no child until that process is ended"
        )
    })
}

/// What `runs` show of a child that serves (SERVES-MEANS-RUNS): the newest one with the time of its first
/// `Serving` status, where the record shows no end of it and no custody line of it, the last `status` line
/// that this build reads for it is of the phase `Serving`, and `running` reads the process that its `start`
/// line names as one that runs at this look; `None` where they show none yet.
///
/// # Errors
///
/// The line of [`parked`] for a newest child that the record shows with no end and with its custody line,
/// while `running` reads its process as one that runs at this look: it serves nothing, and the supervisor
/// starts no child behind it until that process has ended.
pub(crate) fn serving<'r>(
    runs: &'r [Run],
    running: &dyn Fn(&Run) -> bool,
) -> Option<Result<(&'r Run, u64), String>> {
    if let Some(kept) = parked(runs, running) {
        return Some(Err(kept));
    }
    let newest = runs
        .last()
        .filter(|newest| newest.end.is_none() && !newest.custody)?;
    let serves = newest.phase == Some(Phase::Serving) && running(newest);
    if !serves {
        return None;
    }
    Some(Ok((newest, newest.serving_us?)))
}

/// The child of `runs` that waits, with the time of its last `status` line: the newest one, where the
/// record shows no end of it, the last `status` line written for it is of the phase `Standby`, the phase
/// of a host the records name standby or in no role, and `running` reads the process that its `start`
/// line names as one that runs at this look. The shell writes a `status` line for a change of phase, so
/// that line's time is the time the child reached the phase.
fn waiting<'r>(runs: &'r [Run], running: &dyn Fn(&Run) -> bool) -> Option<(&'r Run, u64)> {
    let newest = runs.last()?;
    let waits = newest.end.is_none() && newest.phase == Some(Phase::Standby) && running(newest);
    if !waits {
        return None;
    }
    Some((newest, newest.last_status_us?))
}

/// What `runs`, the children of a record, show of the restart behind the kill that `note` holds, as the
/// report of `supervised-restart` behind its first word (TIMES-OF-THE-RECORD); `None` where they do not
/// show it yet. The successor and the first status are of children of the note's volume: a child behind
/// the noted one whose `start` line names another volume is passed over for both. A note that names no
/// child of `runs` is read as none. It is an earlier cycle's, whose record a reset emptied, or its
/// child's `start` line stands ahead of the record's last 16 MiB, which a look reads, or is the first
/// line of those bytes in a longer record, which the reader passes over whole or cut
/// (RECORD-BY-ITS-END). With such a note or with none the report is the child that serves, as [`serving`]
/// reads it.
///
/// # Errors
///
/// The line of a killed child whose end the record shows otherwise than by signal 9, and of one that the
/// record shows with no end and a child started behind it; the line of [`parked`] for a newest child that
/// keeps its custody, where the record shows the killed child's end by signal 9 and no child of the
/// note's volume behind it that reached `Serving`, which is one look's reading: a `Serving` status that
/// the parked child published before it parked can still reach the record, and a call over that record
/// returns the times; and, with no note that names a child of the record,
/// the line of [`serving`] for such a newest child.
fn restart(
    note: Option<&Killed>,
    runs: &[Run],
    running: &dyn Fn(&Run) -> bool,
) -> Option<Result<String, String>> {
    let at = note.and_then(|note| runs.iter().rposition(|run| note.names(run)));
    let Some((note, at)) = note.zip(at) else {
        let served = serving(runs, running)?;
        return Some(served.map(|(run, _)| {
            let (volume, serving) = (run.start.volume.as_str(), run.start.incarnation.get());
            format!("volume={volume} serving={serving}")
        }));
    };
    let (ended, later) = (&runs[at], &runs[at + 1..]);
    let (volume, killed) = (note.volume.as_str(), note.incarnation.get());
    let Some(end) = ended.end.as_ref() else {
        // A child takes no line behind a later start, so its end can come only while it is the last.
        let unended = format!(
            "the record shows no end of incarnation {killed} and a child started behind it"
        );
        return (!later.is_empty()).then_some(Err(unended));
    };
    if end.waited != Waited::Signal(SIGKILL) {
        let waited = end.waited;
        return Some(Err(format!(
            "the record shows the end of incarnation {killed} as {waited}, and no end by signal 9"
        )));
    }
    // A child of another volume is no successor of the noted one and gives the line no time.
    let own = || later.iter().filter(|run| run.start.volume == note.volume);
    let Some((successor, serving_us)) = own().find_map(|run| Some((run, run.serving_us?))) else {
        // No child of the note's volume served yet. The supervisor starts none behind a newest child that
        // parks, and the word ends short over it, by this look's reading. It starts none behind a child's
        // end at a last status either: `parked` passes over an ended child, so the word waits on there,
        // as it does where the supervisor's next child can serve.
        return parked(runs, running).map(Err);
    };
    let first_us = own().find_map(|run| run.first_status_us)?;
    let last_us = ended.last_status_us;
    let last_us = last_us.map_or_else(|| "none".to_owned(), |at_us| at_us.to_string());
    let (next, started_us) = (successor.start.incarnation.get(), successor.start.at_us);
    let (before_us, after_us, end_us) = (note.before_us, note.after_us, end.at_us);
    Some(Ok(format!(
        "volume={volume} killed={killed} successor={next} signal_sent_us={before_us}..{after_us} \
         end_seen_us={end_us} started_us={started_us} serving_us={serving_us} \
         last_status_us={last_us} first_status_us={first_us}"
    )))
}

impl Exercise<'_> {
    /// The status of the word `words` name, or `None` where their first word is none of the four
    /// (WORDS-RUN-NOTHING-REFUSED).
    pub(crate) fn invoked(&mut self, words: &[OsString]) -> Option<u8> {
        let (word, rest) = words.split_first()?;
        let word = word.to_str()?;
        let (asked, file) = match (word, rest) {
            ("start", [flag, file, dashes, program, words @ ..])
                if flag == "--config" && dashes == "--" && Path::new(program).is_absolute() =>
            {
                (Asked::Start(program, words), file)
            }
            ("kill", [flag, file]) if flag == "--config" => (Asked::Kill(None), file),
            ("kill", [flag, file, named, volume, incarnation, pid, tick])
                if flag == "--config" && named == "--child" =>
            {
                // The child's four words, in the order of its `start` line's fields: words that do not
                // read as a child are a command line of no form.
                let words = [volume, incarnation, pid, tick].map(|word| word.to_str());
                let child = match words {
                    [Some(volume), Some(incarnation), Some(pid), Some(tick)] => {
                        Judged::named([volume, incarnation, pid, tick])
                    }
                    _ => None,
                };
                let Some(child) = child else {
                    let _ = writeln!(self.err, "{}", usage());
                    return Some(REFUSED);
                };
                (Asked::Kill(Some(child)), file)
            }
            ("supervised-restart", [flag, file]) if flag == "--config" => (Asked::Restarted, file),
            ("stop", [flag, file]) if flag == "--config" => (Asked::Stop, file),
            ("start" | "kill" | "supervised-restart" | "stop", _) => {
                let _ = writeln!(self.err, "{}", usage());
                return Some(REFUSED);
            }
            _ => return None,
        };
        let file = Path::new(file);
        Some(match asked {
            Asked::Start(program, words) => match self.placed(word, file) {
                Ok((unit, config)) => self.start(&config, &unit, program, words),
                Err(status) => status,
            },
            Asked::Stop => match self.placed(word, file) {
                Ok((unit, _)) => self.stop(&unit),
                Err(status) => status,
            },
            Asked::Kill(child) => match loaded(word, file, self.err) {
                Ok(config) => self.kill(&config, child.as_ref()),
                Err(status) => status,
            },
            Asked::Restarted => match loaded(word, file, self.err) {
                Ok(config) => self.restarted(&config),
                Err(status) => status,
            },
        })
    }

    /// The unit of the configuration `file` and that configuration, for `word`, which acts on the unit;
    /// or the status of the refusal behind the line that says so. The unit's name is read from the path's
    /// text alone, ahead of the configuration's load.
    fn placed(&mut self, word: &str, file: &Path) -> Result<(String, Config), u8> {
        let Some(unit) = self.unit(file) else {
            let units = self.units.display();
            let line = format!(
                "the configuration is refused: FILE is no <i>.conf of {units} whose stem names the \
                 unit kestrike-owner@<i>.service in letters, digits, `-`, `_` and `.`"
            );
            return Err(self.ended(word, REFUSED, line));
        };
        Ok((unit, loaded(word, file, self.err)?))
    }

    /// The unit whose `ExecStart` reads the configuration `file` (UNIT-BY-ITS-FILE), or `None` for a file
    /// that is no `<i>.conf` of the unit's configuration directory, by its text.
    fn unit(&self, file: &Path) -> Option<String> {
        let named =
            file.parent() == Some(self.units) && file.extension() == Some(OsStr::new("conf"));
        let instance = file.file_stem()?.to_str().filter(|_| named)?;
        let spelled = |letter: char| letter.is_ascii_alphanumeric() || "-_.".contains(letter);
        (!instance.is_empty() && instance.chars().all(spelled))
            .then(|| format!("kestrike-owner@{instance}.service"))
    }

    /// Prints `line` on the error stream as `word`'s last word to its operator and returns `status`. A
    /// stream that refuses the line changes no status.
    fn ended(&mut self, word: &str, status: u8, line: impl std::fmt::Display) -> u8 {
        said(self.err, format_args!("{word}: {line}"));
        status
    }

    /// Prints `line`, a report of `word`, on standard output, whole in one call, and returns [`DONE`]; or
    /// [`FAILED`] behind the line that says that the stream refused the report (REPORTS-OR-NO-ZERO).
    fn told(&mut self, word: &str, line: impl std::fmt::Display) -> u8 {
        let written = self.out.write_all(format!("{line}\n").as_bytes());
        match written.and_then(|()| self.out.flush()) {
            Ok(()) => DONE,
            Err(error) => {
                let line = format_args!("standard output refused the report: {error}");
                self.ended(word, FAILED, line)
            }
        }
    }

    /// What the service manager reads as the active state of `unit`.
    fn state(&self, unit: &str) -> io::Result<String> {
        let shown = (self.systemctl)(&["show", "--property=ActiveState", "--value", unit])?;
        Ok(shown.trim().to_owned())
    }

    /// The children of the supervisor's record in `state`, for `start`: none where no record stands, as
    /// ahead of a supervisor's first start.
    fn begun(&mut self, state: &Path) -> Result<Vec<Run>, u8> {
        match recorded(state) {
            Ok(runs) => Ok(runs),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => {
                let line = format_args!("the supervisor's record: {error}");
                Err(self.ended("start", FAILED, line))
            }
        }
    }

    fn start(&mut self, config: &Config, unit: &str, program: &OsStr, words: &[OsString]) -> u8 {
        let (status, line) = match (self.bind)(program, words) {
            Ok(ran) => ran,
            Err(error) => {
                return self.ended("start", FAILED, format_args!("the bind command: {error}"));
            }
        };
        // The line is one line of this report, as a line of the supervisor's record is one of its own.
        let line = String::from_utf8_lossy(&line).replace('\r', " ");
        let ended = match (status.code(), status.signal()) {
            (Some(code), _) => code.to_string(),
            (None, Some(signal)) => format!("signal:{signal}"),
            (None, None) => format!("wait:{:#x}", status.into_raw()),
        };
        let told = self.told("start", format_args!("bind status={ended} line={line}"));
        if told != DONE {
            return told;
        }
        if status.code() != Some(0) {
            let line = "the bind command's status is not 0, and the unit is not asked for";
            return self.ended("start", UNBOUND, line);
        }
        if let Err(error) = (self.systemctl)(&["start", unit]) {
            return self.ended("start", FAILED, unasked(unit, &error));
        }
        loop {
            let runs = match self.begun(&config.state) {
                Ok(runs) => runs,
                Err(status) => return status,
            };
            match serving(&runs, self.running) {
                Some(Ok((run, serving_us))) => {
                    let (volume, incarnation) =
                        (run.start.volume.as_str(), run.start.incarnation.get());
                    let report = format!(
                        "start volume={volume} incarnation={incarnation} serving_us={serving_us}"
                    );
                    return self.told("start", report);
                }
                Some(Err(kept)) => return self.ended("start", FAILED, kept),
                None => {}
            }
            if let Some((run, standby_us)) = waiting(&runs, self.running) {
                let (volume, incarnation) =
                    (run.start.volume.as_str(), run.start.incarnation.get());
                let report = format!(
                    "start volume={volume} incarnation={incarnation} standby_us={standby_us}"
                );
                return self.told("start", report);
            }
            match self.state(unit) {
                Ok(state) if state == "inactive" || state == "failed" => {
                    let line = format!(
                        "unit={unit} state={state}: the unit does not run, and the supervisor's \
                         record shows no child that serves"
                    );
                    return self.ended("start", FAILED, line);
                }
                Ok(_) => {}
                Err(error) => return self.ended("start", FAILED, unasked(unit, &error)),
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended("start", FAILED, format_args!("the wait: {error}"));
            }
        }
    }

    fn kill(&mut self, config: &Config, judged: Option<&Judged>) -> u8 {
        let (killed, noted) = match kill(&config.state, judged) {
            Ok(sent) => sent,
            Err(unkilled) => return self.ended("kill", FAILED, unkilled),
        };
        // A-SENT-SIGNAL-IS-NO-STATUS-1: the signal was sent, and the note goes to standard output whether
        // or not the kill file holds it.
        let told = self.told("kill", killed);
        match noted {
            Ok(()) if told == DONE => DONE,
            Ok(()) => UNNOTED,
            Err(error) => {
                let line = format_args!(
                    "the signal was sent, and the kill file's write was not confirmed: {error}"
                );
                self.ended("kill", UNNOTED, line)
            }
        }
    }

    fn restarted(&mut self, config: &Config) -> u8 {
        let word = "supervised-restart";
        let note = match killed(&config.state) {
            Ok(note) => note,
            Err(error) => return self.ended(word, FAILED, format_args!("the kill file: {error}")),
        };
        loop {
            let runs = match recorded(&config.state) {
                Ok(runs) => runs,
                Err(error) => {
                    let line = format_args!("the supervisor's record: {error}");
                    return self.ended(word, FAILED, line);
                }
            };
            match restart(note.as_ref(), &runs, self.running) {
                Some(Ok(report)) => return self.told(word, format_args!("{word} {report}")),
                Some(Err(line)) => return self.ended(word, FAILED, line),
                None => {}
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended(word, FAILED, format_args!("the wait: {error}"));
            }
        }
    }

    fn stop(&mut self, unit: &str) -> u8 {
        if let Err(error) = (self.systemctl)(&["stop", "--no-block", unit]) {
            return self.ended("stop", FAILED, unasked(unit, &error));
        }
        let mut state = String::new();
        for _ in 0..STOP_LOOKS {
            state = match self.state(unit) {
                Ok(state) => state,
                Err(error) => return self.ended("stop", FAILED, unasked(unit, &error)),
            };
            match state.as_str() {
                "inactive" => return self.told("stop", format!("stop unit={unit} state=inactive")),
                // A failed unit reads inactive at no later look.
                "failed" => break,
                _ => {}
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended("stop", FAILED, format_args!("the wait: {error}"));
            }
        }
        let line = format!("unit={unit} state={state}: the unit does not read inactive");
        self.ended("stop", UNSTOPPED, line)
    }
}
