//! The lab build's six words of the exercise on a lab host pair: `start`, `kill`, `supervised-restart`,
//! `stop`, `stop-proven` and `start-kept`. Each acts on one volume's supervised owner through its unit and its supervisor's record, and
//! each is a thin caller: the bind command's run, the kill, the record's read and the reading of whether a
//! recorded child runs are functions of the kernel crate (`kestrike::bind::supervise`), and the unit is
//! asked through the bind tree's tool runner.
//! No word constructs a gate or starts an owner: the unit's supervisor does. The words themselves open no
//! device, and one of them takes an owner lock: `stop-proven`, behind its stop, for its read of the mark of
//! the boot, and gives it up behind that read. `start` runs the bind command its caller gives, which acts
//! on what its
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
//!   the note of the kill, which stands in the state directory's kill file as well. One `kill` runs at a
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
//! - `stop-proven --config FILE`: it holds the record's newest child, which has no end and runs, reads
//!   its unit's invocation and control group, that group's events with a process in it and [`KEPT`] as
//!   active, names the unit under
//!   [`KEPT`] for the running boot (LOADED-BEHIND-ITS-STOP), reads the boot clock and, behind that
//!   reading, once more that the held child runs, runs `stop`, and
//!   ends at 0 only with the proof of an orderly end (ORDERLY-BY-PROOF), which its line names. Behind
//!   the stop it reads the record, then the mark of the boot in the state directory, under the volume's
//!   owner lock, which it takes for that read alone, then the unit and the group. A read
//!   ahead of the stop request that does not hold ends the word at 1 with the unit not asked to stop,
//!   and status 1 says that in every case.
//!   Without
//!   the proof it ends at [`UNPROVEN`] and names what it read: the stop is no event of the exercise, and
//!   the host is held until its next boot. It ends so as well where standard output refused the proof's
//!   report, behind which its caller holds no proof. It sends no signal of its own, releases nothing and starts
//!   nothing: the unit's stop is the service manager's `SIGTERM` and, behind the unit's stop timeout,
//!   its `SIGKILL`, and a stop that the manager ended so gives no proof.
//! - `start-kept --config FILE`: it runs no bind command and asks for the unit on the binding that
//!   stands. It ends at [`UNKEPT`], with the unit not asked for, unless the mappings record is of this
//!   instance and this boot, its binding
//!   names the volume of the record's newest child, that child has an end, that end is none behind
//!   which the supervisor starts no child, and the unit reads
//!   `inactive` or `failed`. It then waits as `start` does, for a child started behind that
//!   end that serves, and prints it with the tenure of its open line, which must stand above the ended
//!   child's where the open file held both, and with the ended child. A child between the ended one
//!   and the record's newest that ended with no service is waited across; one of the ended child's
//!   volume there that reached the phase `Serving`, or that a signal ended, ends the word at 1 by
//!   name ([`lost`]): the child that serves then stands behind a child that served and was lost, and
//!   its line would name an orderly restart that was none. Both words take FILE and its unit
//!   as `stop` does, and read the record and the open file through one hold of the state directory,
//!   under the record's rule (`lab_recorded`).
//!
//! What the words keep:
//!
//! - WORDS-RUN-NOTHING-REFUSED: a command line that is none of the six forms, a FILE that is no
//!   configuration of a unit, a BIND-PROGRAM that is no absolute path and a configuration that is refused
//!   each end the word at status 2 with nothing run: no bind command, no request of the unit, no signal.
//!   The clause on a unit is of `start`, `stop`, `stop-proven` and `start-kept`, and it is judged by the
//!   file's place and ending and
//!   the letters of its stem alone: a name that the service manager refuses is refused there, behind the
//!   bind. `kill` and `supervised-restart` act on the state directory of any configuration that loads,
//!   so `kill` sends its signal for a file outside the unit's directory too.
//! - UNIT-BY-ITS-FILE: `start`, `stop`, `stop-proven` and `start-kept` act on the unit
//!   `kestrike-owner@<i>.service` whose `ExecStart`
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
//!   `supervised-restart`, `kill`, `stop-proven` and `start-kept`, stands in the PID namespace and the
//!   time namespace of the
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
//!   `supervised-restart` hold the record to no rule of its owner and its mode, which `kill`,
//!   `stop-proven` and `start-kept` do,
//!   so they read, and end at 0 over, a record that those three refuse; they act on nothing.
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
//!   taken; where either failed, the words read the child by its last `status` line. `start-kept`
//!   reads a child that serves through the same function as `start` (`serving`), among the children
//!   started behind the ended one: it takes no such child as one that serves, and over a newest child
//!   with no end, with its custody line and with a process that runs at the look it ends short with
//!   status 1 behind the same line.
//!   The words take the record's
//!   children as the kernel crate's reader lists them: a whole `start` line that does not read is no
//!   child, and this build's writer writes no such line. While such a line is the record's last whole
//!   `start` line, `start` and `supervised-restart` read the child ahead of it, `kill` refuses the
//!   record, and `stop-proven` and `start-kept` take it as one with no newest child; a `start` line
//!   that reads, behind it, is the record's newest child again.
//! - WAITS-HAVE-NO-BOUND: `start`, `supervised-restart` and `start-kept` give their waits no bound. A
//!   child that ends
//!   short is followed by the supervisor's next one, which can be the one that serves, so none of them
//!   ends
//!   short behind a child's end. `start` and `start-kept` end short where the unit reads `inactive` or
//!   `failed`.
//!   `start` and `start-kept`, and `supervised-restart` where no kill file names a child of the record,
//!   end short over a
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
//!   The caller's deadline bounds each of the three. The one step of the words with a bound of its own
//!   is a request of
//!   the unit, or a look at it, under the tool runner's envelope: `systemctl` is killed 30 s behind its
//!   start and its end awaited for 5 s more, so one such run returns inside 35 s. The 35 s cover one run
//!   of `systemctl` and no word: `start` makes one request and then one look a wait, with no bound on
//!   their count, `start-kept` one look ahead of its request and then the same, and `stop` one request
//!   and at the most [`STOP_LOOKS`] looks. A `start` that ends at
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
//! - ORDERLY-BY-PROOF: a stop was orderly only where three reads agree ([`orderly`]). The supervisor's
//!   record shows the child that the word held ahead of its request, which ran and had no end, as its
//!   newest child still, with its end as an exit at status 0, the status of an incarnation that ended
//!   stopped, at a time that does not lie ahead of the word's reading of the boot clock right ahead of
//!   its request, and with no byte behind that `end` line (`Run::closes` of the kernel crate's
//!   reader). An end that the record times ahead of that reading is one the stop did not cause: the
//!   child ended by itself between the word's first read and its request. A byte behind the `end`
//!   line, of a whole line or of a part that a write left, is a later event of the record, as the end
//!   of a later child whose `start` write left no whole line: the reader gives such lines to no child,
//!   so the held child stays the record's newest. That status is no word of the child's release: a
//!   `run` whose incarnation stopped with its
//!   release held and a device left in reach ends at status 0 as well, on a host that its configuration
//!   lists as one that may run with no IOMMU, with its files and its mark of the boot standing. The
//!   child's own word of its release is that mark: a start lays it ahead of its device work and lifts it
//!   behind a release alone (LIFTED-BEHIND-A-RELEASE of the kernel crate's mark guard). So the second
//!   read is of the mark, behind the stop ([`unmarked`]): no mark of the running boot stands in the
//!   state directory, at its name or where a removal set it aside, as the admission of a start judges
//!   the marks, and a mark that stands or does not read is no proof. On a host that is not listed a
//!   start lays no mark, and one whose release is held keeps its process and has no end. And the unit
//!   reads as loaded, under the invocation that `stop-proven` read ahead of its
//!   request, as `inactive`, with the result `success` and a main process that exited by its own code
//!   (`ExecMainCode=1`, the kernel's `CLD_EXITED`) at status 0 with a stamp of that exit, and the
//!   kernel's `cgroup.events` of the group the unit named ahead of the request, which the word read
//!   there with a process in it, reads `populated 0`, or
//!   the group is gone. No read shows that no process of the unit lives outside that group. The pin of
//!   the child refuses a stop asked while the supervisor stands in its backoff, or inside the second
//!   between a child's spawn and its `start` line: the record's newest child then has an end, or is not
//!   in the record yet. The time of an `end` line is the supervisor's reading behind its wait for the
//!   child, so a held child that ended by itself inside that wait's delay ahead of the word's reading
//!   can be timed behind the reading. Behind the clock's reading and ahead of its request the word
//!   therefore reads once more whether the held child runs, and ends with the unit not asked to stop
//!   where it does not: that child ended ahead of the request. One limit stays, the one instant
//!   between that look and the request: a held child that ends by itself there is timed behind the
//!   reading, and its end passes as the stop's. The state
//!   `inactive` alone is no proof,
//!   since a unit reads so behind a forced
//!   kill, and neither is the result alone: a unit that the service manager has dropped prints
//!   `success` and status 0 as its defaults, under no invocation.
//! - LOADED-BEHIND-ITS-STOP: the service manager unloads a unit that is inactive, not failed and named
//!   by no loaded unit, and its results with it, so behind a stop that ended in order the proof would
//!   read a unit loaded anew. Ahead of its stop request `stop-proven` therefore asks
//!   `systemctl add-wants --runtime` of [`KEPT`] for its unit: a loaded target then names the unit, and
//!   the manager keeps its state. The link lies under `/run` and enables the unit for the running boot
//!   alone: the request starts nothing, and nothing stands for a later boot. The word removes nothing.
//!   A later start of that target's wants would start a unit that
//!   is stopped and not masked. A refused act ends the word with the unit not asked to stop.
//! - BIND-AHEAD-OF-THE-UNIT holds for `start` as it reads. `start-kept` asks for the unit with no bind,
//!   and requires in the bind's place what an earlier `start` left: the mappings record of the state
//!   directory, as the kernel crate rules it and of this instance and this boot, as `nominate` holds
//!   it, whose binding names the volume of the record's newest
//!   child, that child's end, and a unit that reads `inactive` or `failed`. That read shows that this
//!   unit did not run at that look, and not that no owner runs: a child whose start line is not written
//!   yet stands outside the record. The end is read by the supervisor's own table of the statuses of
//!   `run` (`run::exited`), and an end that the table reads as the volume's last under its supervisor
//!   is no end that the word starts over ([`last_end`]): the supervisor starts no child behind the end
//!   of a store cycle, at status 9, or behind a refusal, at status 2, the unit starts no supervisor
//!   behind either, and each waits for an operator, the first for the reset. A unit that reads
//!   `failed` behind such an end says nothing else: the word ends with the unit not asked for and
//!   names the end.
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

use kestrike::bind::supervise::{Killed, Run, Waited, kill, killed, ran, recorded, running};
use kestrike::bind::{Host, Kernel, Mappings, OwnerLock, SysfsKernel, pause};
use kestrike::failover::report::Phase;
use kestrike::host::config::Config;
use kestrike::host::lab::lab_recorded;
use kestrike::storage::{BootClock, ServingClock};

use crate::run::exited;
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
/// `stop-proven`: the stop gave no proof of an orderly end.
pub(crate) const UNPROVEN: u8 = 6;
/// `start-kept`: the mappings record, the record's newest child or the unit does not read as the word
/// requires, and the unit was not asked for.
pub(crate) const UNKEPT: u8 = 7;

/// The statuses of the six words, each with the words the usage text prints for it. Status 1 and status 2
/// are the ones the words `supervise` and `status` end with for the same two ends.
pub(crate) const STATUSES: [(u8, &str); 8] = [
    (DONE, "the word did what its form states"),
    (
        FAILED,
        "the word ended short behind a configuration it accepted; a kill that ends so sent no signal, a \
         start whose report of the bind was refused ends so with the unit not asked for, whatever the \
         bind's status was, and a stop-proven that ends so did not ask its unit to stop",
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
    (
        UNPROVEN,
        "stop-proven: the stop gave no proof of an orderly end, or standard output refused the proof's \
         report; it is no event of the exercise, and the host is held until its next boot",
    ),
    (
        UNKEPT,
        "start-kept: the mappings record is not this host's from this boot, its binding does not name \
         the volume of a newest child of the record that has an end, that end is one behind which the \
         supervisor starts no child, or the unit does not read inactive or failed, and the unit was not \
         asked for",
    ),
];

/// The six command lines this module answers and what each word prints, ahead of the statuses' table.
const FORMS: &str = "\
usage: kestrike-owner start --config FILE -- BIND-PROGRAM [WORD...]
       kestrike-owner kill --config FILE
       kestrike-owner supervised-restart --config FILE
       kestrike-owner stop --config FILE
       kestrike-owner stop-proven --config FILE
       kestrike-owner start-kept --config FILE
start, stop, stop-proven and start-kept take FILE as /etc/kestrike-owner/<i>.conf and act on the unit \
kestrike-owner@<i>.service. \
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
second to the first reading. Its caller stands in \
the PID namespace and the time namespace of the supervisor that wrote the record, as the callers of \
start, of supervised-restart, of stop-proven and of start-kept do: each of the five reads a child as \
one that runs by the process \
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
stop-proven reads the unit's InvocationID and ControlGroup, asks \
`systemctl add-wants --runtime multi-user.target` of the unit, runs stop, whose line it prints first, and \
prints `stop-proven unit=U invocation=I volume=V incarnation=N end_us=T result=success group=G \
kept=multi-user.target` only \
with the proof of an orderly end: the child N that the record showed as its newest ahead of the stop \
request, with no end and a process that runs, is its newest child still and has an end line of exit 0, \
at T; no mark of the running boot stands in the state directory behind the stop, at the name \
cell-unstopped or where a removal set it aside, as a start's admission judges the marks, since a run \
whose release was held with a device left ends at status 0 too, on a host that may run with no IOMMU, \
and leaves its mark; and \
the unit reads loaded, under the invocation I, inactive, with the result success and a main process \
that exited by its own code at status 0 with a stamp of that exit, and the kernel's cgroup.events of \
the group G, which read `populated 1` ahead of the request, reads `populated 0`, or the group is gone. \
The word reads the marks under the volume's owner lock: it takes that lock behind its stop for that \
read and drops it behind the read, and a lock that it does not get is a mark that it did not read. \
Ahead of its stop request the word ends at status 1 with the unit not asked to stop where the record's \
newest child does not run, where the group's events do not read `populated 1`, and where \
multi-user.target does not read active: so it refuses a stop asked while the supervisor stands in its \
backoff, or inside the second between a child's spawn and its start line. Right ahead of its stop \
request the word reads this host's boot clock, the clock of the record's times, and ends at status 1 \
with the unit not asked to stop where the clock gives no reading. An end line of the child N whose \
time lies ahead of that reading is no proof: the child ended by itself ahead of the request. Neither \
is an end line with a byte of the record behind it, of a whole line or of a part that a write left: a \
later child whose start line left no whole line is no child for the reader, and its lines stand \
behind the end of the child N. The time of an end line is the supervisor's reading behind its wait, \
so behind the clock's reading the word reads once more whether the child N runs, and ends at status 1 \
with the unit not asked to stop where it does not: the child ended ahead of the request. One limit: \
a child that ends by itself in the one instant between that look and the request is timed behind the \
reading, and its end passes as the stop's. No \
read shows that no process of the unit lives outside the group G. Without the proof it ends at status \
6 and names \
what it read: the stop is no event of the exercise, and the host is held until its next boot. From its \
stop request on the word ends at status 0 or at status 6, and at status 6 as well where standard \
output refused its report: status 1 says in every case that the unit was not asked to stop, and behind \
each end at 6 its caller holds the host. It \
sends no signal of its own, releases nothing and starts nothing: the unit's stop is the manager's \
SIGTERM and, behind the unit's stop timeout, its SIGKILL, and a stop the manager ended so gives no \
proof. The service manager unloads a stopped unit that \
no loaded unit names, and its results with it: the want keeps the unit loaded behind its stop, and a \
refused want ends the word at status 1 with the unit not asked to stop. Its link, \
/run/systemd/system/multi-user.target.wants/kestrike-owner@<i>.service, enables the unit for the \
running boot alone; the request starts nothing, and nothing stands for a later boot. The word removes \
nothing: a later start of that target's wants would start a \
unit that is stopped and not masked, and a removal of the link and `systemctl daemon-reload` take it \
away. A second stop-proven in one boot finds the link standing; the manager's documentation states no \
exit of the want over a link that stands. The proof's end of the owner, at status 0 with no mark of the \
boot left, shows of the device that the \
owner closed its admission, left its driver running for the terminals of its open commands for half a \
second at the most and then disabled its controller, a stop read from the controller's enable and ready \
bits, with no record of its journal left pending. It does not show that every write the owner sent had \
completed: a command still out behind that wait ends with the disable, and the next start's ready wait \
and its preempt are where the code ends such a write.
start-kept runs no bind command. Where the mappings record is of this instance and this boot, its \
binding names the volume of the record's \
newest child, that child has an end, that end is none behind which the supervisor starts no child, \
and the unit reads inactive or failed, it asks for the unit and \
prints \
`start-kept volume=V incarnation=N serving_us=T tenure=G.A above=G.A ended=M` once a child started \
behind that \
end serves, as start reads it: tenure is of that child's open line and above of the ended child's, M, \
as the open file held each, an accepted open read whole. It ends at status 7 with the unit not asked \
for where one of the five does not hold, and names which; the unit's state shows that this unit did \
not run at that look, and not that no owner runs. The end is read by the supervisor's table of the \
statuses of run: behind an exit at status 2 or 9 the supervisor starts no child and the unit no \
supervisor, each waits for an operator, behind status 9 for the reset, and start-kept starts nothing \
over it. It ends at status 1 where the tenure did \
not rise, where a child of another volume serves, where a child of that volume between the ended \
child and the record's newest reached the phase Serving or was ended by a signal, a child that served \
and was lost, by that child's name, where the newest child started behind that end keeps \
its custody while its process runs, behind the line that start prints over such a child, and where the \
record no longer reads or no longer \
holds the ended child's start, and prints `tenure=unread` \
in the two words' place where the open file held no tenure of the ended child.
The words read the last 16 MiB of the supervisor's record, and of a longer record they pass over the \
first line of those bytes, whole or cut: a child whose start line stands ahead of them, or is that \
first line, is not seen. They take the record's children as the reader lists them: a whole start line that \
does not read is no child. While such a line is the record's last whole start line, start and \
supervised-restart read the child ahead of it, \
supervised-restart behind a kill waits on where the noted child has no end, until its caller's \
deadline, and kill refuses the record; a start line that reads, behind it, is the newest child again. \
stop-proven and start-kept take such a record as one with no newest child: stop-proven ends at status \
1 with the unit not asked to stop, or behind its stop with no proof, and start-kept at status 7, or at \
status 1 in its wait. \
This build's writer writes no such line. One limit: start and supervised-restart hold the record to no \
rule of its owner and its mode, which kill, stop-proven and start-kept do, through one hold of the \
state directory by which the last two read the open file as well, so start and supervised-restart end \
at 0 over a record that the other three \
refuse. A child that keeps its custody and parks is no child that serves, whatever its last status \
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
compare within one boot: a boot between the kill and the report voids the line. start, \
supervised-restart and start-kept wait \
with no bound of their own, and their caller's deadline ends them. One such wait is a limit: a child \
that ends with status 2 or 9 is the last under its supervisor, which starts no child behind it and \
ends, and the unit starts no supervisor behind those statuses. supervised-restart reads no unit: \
behind a kill, where the killed child's successor ends so ahead of a Serving status of it, and with \
no kill file that names a child of the record, where the newest child ends so, it waits on until its \
caller's deadline. The one step with a bound is a \
request of the unit, or a look at it: systemctl is killed 30 s behind its start and its end awaited for \
5 s more, so one such run returns inside 35 s. The 35 s cover one run of systemctl and no word: start \
and start-kept make one request and then one look a wait, and stop one request and at the most 1240 \
looks. A start \
that ends at status 1 there can leave the unit's \
start queued.
statuses:";

/// The usage text: the six forms, what each word prints, and each status of [`STATUSES`].
pub(crate) fn usage() -> String {
    let mut usage = FORMS.to_owned();
    for (status, words) in STATUSES {
        usage.push_str(&format!("\n  {status}  {words}"));
    }
    usage
}

/// The directory the unit `kestrike-owner@.service` reads its instances' configurations from.
pub(crate) const UNITS: &str = "/etc/kestrike-owner";
/// The directory under which the kernel shows each control group at its path.
pub(crate) const GROUPS: &str = "/sys/fs/cgroup";
/// The target under which `stop-proven` names its unit for the running boot (LOADED-BEHIND-ITS-STOP). The
/// word reads it as `active` ahead of the want, and ends with the unit not asked to stop where it reads
/// otherwise: under a target that is not active the stopped unit would be unloaded all the same.
pub(crate) const KEPT: &str = "multi-user.target";
/// The properties of its unit that `stop-proven` reads in one run of `systemctl show`, which prints each
/// as a line `NAME=VALUE`.
pub(crate) const SHOWN: &str = "--property=LoadState,ActiveState,InvocationID,Result,ExecMainCode,\
    ExecMainStatus,ExecMainExitTimestampMonotonic,ControlGroup";
/// The wait between two looks at the record or at the unit.
const LOOK: Duration = Duration::from_millis(250);
/// The most looks `stop` takes at its unit, 310 s of waits: the unit's stop timeout twice, which the
/// service manager can take to end a supervisor that does not end on its `SIGTERM`, and ten seconds.
pub(crate) const STOP_LOOKS: u32 = 1240;
/// The number of `SIGKILL`, as an `end` line of the supervisor's record states the signal that ended a
/// child.
const SIGKILL: i32 = 9;

/// A command line of one of the six forms: the word it opens with and, for `start`, the bind command.
enum Asked<'w> {
    Start(&'w OsStr, &'w [OsString]),
    Kill,
    Restarted,
    Stop,
    Proven,
    Kept,
}

/// The run of a bind command: the program and its words in, and its exit status and the first line of its
/// standard output back. Its error has two causes: a program that did not start, and a program that ran
/// while the read of its output or the wait for its end failed. Behind the second the bind command ran.
pub(crate) type Bind<'a> = &'a dyn Fn(&OsStr, &[OsString]) -> io::Result<(ExitStatus, Vec<u8>)>;

/// What a word reads and does beside its files: the unit's configuration directory, the directory of the
/// kernel's control groups, the run of
/// `systemctl` with its words, which returns that program's standard output, the run of the bind command,
/// whether a child of the record runs, the host's instance and boot as a bind stamps its record with
/// them, one reading of the host's boot clock in microseconds, the clock of the record's times, or none
/// where the clock gives none, the wait between two looks, and the two streams it prints to. The
/// process's own invocation gives the bind tree's tool runner and the kernel crate's run of a bind
/// command, its reading of a recorded child, of the host's two identifiers, its boot clock and its pause.
pub(crate) struct Exercise<'a> {
    pub(crate) units: &'a Path,
    pub(crate) groups: &'a Path,
    pub(crate) systemctl: &'a dyn Fn(&[&str]) -> io::Result<String>,
    pub(crate) bind: Bind<'a>,
    pub(crate) running: &'a dyn Fn(&Run) -> bool,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    pub(crate) clock: &'a dyn Fn() -> Option<u64>,
    pub(crate) pause: &'a dyn Fn(Duration) -> io::Result<()>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's standard output as the six words write their reports to it: a duplicate of descriptor 1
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

/// The process's own invocation, whose words behind its name are `words`: the status of one of the six
/// words, or `None` where the first word is none of them.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let mut out = checked(&io::stdout());
    let mut err = io::stderr();
    let mut exercise = Exercise {
        units: Path::new(UNITS),
        groups: Path::new(GROUPS),
        systemctl: &|words| SysfsKernel.run("systemctl", words, ""),
        bind: &ran,
        running: &running,
        identity: &|| Host::system().shown_instance_and_boot(),
        clock: &boot_us,
        pause: &pause,
        out: &mut out,
        err: &mut err,
    };
    exercise.invoked(words)
}

/// One reading of this host's boot clock in microseconds, the clock of the times of the supervisor's
/// record, as `kill` reads it around its signal: from a clock of its own, and behind a reading that the
/// clock refused, its acknowledgment and one reading more. `None` where the clock refused that one too:
/// this reading takes no earlier one in its place.
fn boot_us() -> Option<u64> {
    let mut clock = BootClock::default();
    clock.now_us().or_else(|| {
        clock.clear_suspend();
        clock.now_us()
    })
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

/// The proof of an orderly end (ORDERLY-BY-PROOF), as the words of the report of `stop-proven` that name
/// the stopped child: `held`, the child the word held ahead of its request, where `newest`, the read of
/// the record behind the stop ([`newest`]), is that whole start, by its tick and its command line as
/// well ([`same`]), with an end that is an exit at status 0,
/// at a time that does not lie ahead of `asked_us`, the word's reading of the boot clock right ahead of
/// its request, and with no byte of the record behind that `end` line;
/// `marked`, the read of the mark of the boot behind the stop ([`unmarked`]), shows no mark that stands;
/// `shown`,
/// the unit's properties behind its stop, holds each line the proof asks, under `invocation`, which the
/// caller read ahead of the stop, and a stamp of the main process's exit, a number above 0; and `events`,
/// the read of the kernel's `cgroup.events` of the unit's group, which the caller read with a process
/// ahead of the stop, shows no process or no such group. Otherwise, what was
/// read: a read that failed reads nothing.
pub(crate) fn orderly(
    held: &Run,
    newest: Result<Run, String>,
    marked: Result<(), String>,
    asked_us: u64,
    invocation: &str,
    shown: &str,
    events: io::Result<String>,
) -> Result<String, String> {
    let newest = newest?;
    if !same(&newest, held) {
        // One read judges one child: the held child is the read's by its whole `start` line.
        let later = newest.start.incarnation.get();
        if newest.start == held.start {
            return Err(format!(
                "the record's newest child states the start of incarnation {later} under another \
                 start tick or command line than the child the word held"
            ));
        }
        return Err(format!(
            "the record's newest child is incarnation {later}, started behind the stop's request"
        ));
    }
    let Some(end) = (newest.end.as_ref()).filter(|end| end.waited == Waited::Exit(0)) else {
        let end = newest.end.as_ref().map(|end| end.waited.to_string());
        let end = end.as_deref().unwrap_or("no end");
        return Err(format!("the record's newest child shows {end}"));
    };
    // The end is the stop's own: the record times it at the request or behind it, and holds nothing
    // behind it.
    if end.at_us < asked_us {
        let ended_us = end.at_us;
        return Err(format!(
            "the record's newest child ended at {ended_us}, ahead of the stop's request at {asked_us}"
        ));
    }
    if !newest.closes {
        let behind = "the record holds bytes behind the end line of its newest child";
        return Err(behind.to_owned());
    }
    // The status says how the incarnation ended, and the mark whether the child gave its devices back.
    marked?;
    let asked = format!(
        "LoadState=loaded InvocationID={invocation} ActiveState=inactive Result=success \
         ExecMainCode=1 ExecMainStatus=0"
    );
    let read = |asked: &str| !invocation.is_empty() && shown.lines().any(|line| line == asked);
    if let Some(unread) = asked.split(' ').find(|asked| !read(asked)) {
        let shown = shown.trim_end().replace('\n', " ");
        return Err(format!("the unit does not read {unread}: {shown}"));
    }
    let stamp = "ExecMainExitTimestampMonotonic=";
    let stamp = shown.lines().find_map(|line| line.strip_prefix(stamp));
    if !stamp.is_some_and(|at| at.parse::<u64>().is_ok_and(|at| at > 0)) {
        return Err("the unit reads no stamp of its main process's exit".to_owned());
    }
    match events {
        Ok(events) if events.lines().any(|line| line == "populated 0") => {}
        Err(gone) if gone.kind() == io::ErrorKind::NotFound => {}
        Ok(_) => return Err("the unit's control group holds a process".to_owned()),
        Err(error) => return Err(format!("the events of the unit's control group: {error}")),
    }
    let (volume, child) = (newest.start.volume.as_str(), newest.start.incarnation.get());
    Ok(format!(
        "volume={volume} incarnation={child} end_us={}",
        end.at_us
    ))
}

/// Whether `read`, a child of a read of the record, is the child `held` of an earlier read: the two
/// hold one `start` line, by its volume, its incarnation, its time, its process ID and its digest
/// (`Run::start`), by the tick that its process started in and by its command line. The words hold a
/// process to its record by the ID, the tick and the command line, so a line that differs in one of
/// the last two names another process.
fn same(read: &Run, held: &Run) -> bool {
    (read.start, read.tick, &read.command) == (held.start, held.tick, &held.command)
}

/// The child's own word of its release, read behind its stop (ORDERLY-BY-PROOF): whether no mark of the
/// boot whose id reads `boot` stands in the state directory `state`, at the mark's name or where a
/// removal set it aside. The read is the one a start's admission makes of the marks, in the form that
/// changes no entry (`OwnerLock::unmarked_boot`), so a mark of another boot passes as it does there. It
/// is made under the volume's owner lock, which an owner that ended has given up and which this call
/// gives up at its return; taking it sweeps the staging names of the owner's records, as every start's
/// lock does.
///
/// # Errors
///
/// The line that names the mark: the admission's refusal for a mark that stands or does not read, a
/// mark beside a boot id that did not read among them, and the lock's error for a directory whose owner
/// lock was not taken, behind which no mark was read.
fn unmarked(state: &Path, boot: Option<&str>) -> Result<(), String> {
    let lock = OwnerLock::acquire(state).map_err(|error| {
        format!("the mark of the boot behind the stop: the owner lock of its directory: {error}")
    })?;
    let judged = lock.unmarked_boot(boot);
    judged.map_err(|refusal| format!("the mark of the boot behind the stop: {refusal}"))
}

/// The line of an end of `run` behind which its supervisor starts no child, by the supervisor's own
/// table of the statuses of `run` (`run::exited`): an exit at a status that the table reads as the
/// volume's last end under its supervisor, as the end of a store cycle and a refusal are. `None` for
/// every other end, an end by a signal among them, and for a child with no end.
fn last_end(run: &Run) -> Option<String> {
    let end = run.end.as_ref()?;
    let Waited::Exit(status) = end.waited else {
        return None;
    };
    exited(status, None).last.then(|| {
        format!(
            "the record's newest child ended at exit={status}, behind which its supervisor starts no \
             child: what that end asks of an operator, the reset behind the end of a store cycle, \
             stands ahead of a start"
        )
    })
}

/// The line of a child that served and was lost, or that a signal ended, behind `ended`, the child that
/// `start-kept` starts behind: `run` is of the ended child's volume, and the record shows that it reached
/// the phase `Serving` or shows its end by a signal. `None` for every other child: one of another
/// volume, and one that ended by an exit with no service, as a child does that lifted the mark of the
/// boot and ended.
fn lost(run: &Run, ended: &Run) -> Option<String> {
    let end = run.end.as_ref().map(|end| end.waited);
    let signalled = matches!(end, Some(Waited::Signal(_)));
    let lost = run.start.volume == ended.start.volume && (run.serving_us.is_some() || signalled);
    lost.then(|| {
        let (volume, child) = (run.start.volume.as_str(), run.start.incarnation.get());
        let served = match run.serving_us {
            Some(_) => "reached Serving",
            None => "did not serve",
        };
        let end = end.map_or_else(|| "no end".to_owned(), |end| end.to_string());
        format!(
            "incarnation {child} of volume {volume} stands between the ended child and the record's \
             newest, {served} and shows {end}: a child that served and was lost, or that a signal \
             ended, is no part of an orderly restart"
        )
    })
}

/// The newest child of the supervisor's record of `state` with the open file's bytes, read through one
/// hold of the directory under the record's rule (`lab_recorded`), which the two words of an orderly
/// change act on.
///
/// # Errors
///
/// What was read: a record that does not read or fails the rule of its owner and mode, one whose last
/// whole `start` line reads as no child, and one with no child.
fn newest(state: &Path) -> Result<(Run, Option<Vec<u8>>), String> {
    match lab_recorded(state) {
        Ok((mut runs, true, open)) => match runs.pop() {
            Some(run) => Ok((run, open)),
            None => Err("the record shows no child".to_owned()),
        },
        Ok(_) => Err("the record's last start line reads as no child".to_owned()),
        Err(error) => Err(format!("the supervisor's record or the open file: {error}")),
    }
}

/// The tenure `(g, a)` that `open`, the bytes of a state directory's open file, holds for `run`: of the
/// one line `open volume=V incarnation=N opened W tenure=G.A`, whole, that names the child's volume and
/// incarnation, with `W` one of `warm`, `cold` and `fresh`. `None` for
/// a file that names another child, holds a refused open or does not read so.
fn tenure(open: Option<&[u8]>, run: &Run) -> Option<(u64, u32)> {
    let line = std::str::from_utf8(open?).ok()?.strip_suffix('\n')?;
    let (volume, child) = (run.start.volume.as_str(), run.start.incarnation.get());
    let words = line.strip_prefix(&format!("open volume={volume} incarnation={child} opened "))?;
    let (opened, tenure) = words.split_once(" tenure=")?;
    let (g, a) = tenure.split_once('.')?;
    let accepted = ["warm", "cold", "fresh"].contains(&opened);
    accepted.then_some((g.parse().ok()?, a.parse().ok()?))
}

impl Exercise<'_> {
    /// The status of the word `words` name, or `None` where their first word is none of the six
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
            ("kill", [flag, file]) if flag == "--config" => (Asked::Kill, file),
            ("supervised-restart", [flag, file]) if flag == "--config" => (Asked::Restarted, file),
            ("stop", [flag, file]) if flag == "--config" => (Asked::Stop, file),
            ("stop-proven", [flag, file]) if flag == "--config" => (Asked::Proven, file),
            ("start-kept", [flag, file]) if flag == "--config" => (Asked::Kept, file),
            (
                "start" | "kill" | "supervised-restart" | "stop" | "stop-proven" | "start-kept",
                _,
            ) => {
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
            Asked::Proven => match self.placed(word, file) {
                Ok((unit, config)) => self.stop_proven(&config, &unit),
                Err(status) => status,
            },
            Asked::Kept => match self.placed(word, file) {
                Ok((unit, config)) => self.start_kept(&config, &unit),
                Err(status) => status,
            },
            Asked::Kill => match loaded(word, file, self.err) {
                Ok(config) => self.kill(&config),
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

    fn kill(&mut self, config: &Config) -> u8 {
        let (killed, noted) = match kill(&config.state) {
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

    fn stop_proven(&mut self, config: &Config, unit: &str) -> u8 {
        let word = "stop-proven";
        // Ahead of the request each read that fails ends the word with the unit not asked to stop.
        let unasked = |read: String| format!("{read}, and the unit is not asked to stop");
        // The child whose end the proof is of: the record's newest, which has no end and runs.
        let held = match newest(&config.state) {
            Ok((run, _)) if run.end.is_none() && (self.running)(&run) => run,
            Ok(_) => {
                let line = unasked("the record's newest child does not run".to_owned());
                return self.ended(word, FAILED, line);
            }
            Err(read) => return self.ended(word, FAILED, unasked(read)),
        };
        let ahead = match (self.systemctl)(&["show", SHOWN, unit]) {
            Ok(shown) => shown,
            Err(error) => {
                return self.ended(word, FAILED, unasked(self::unasked(unit, &error)));
            }
        };
        let named = |name: &str| {
            let read = ahead.lines().find_map(|line| line.strip_prefix(name));
            read.filter(|read| !read.is_empty())
        };
        let (Some(invocation), Some(group)) = (named("InvocationID="), named("ControlGroup="))
        else {
            let line =
                format!("unit={unit} reads no invocation or no group, and is not asked to stop");
            return self.ended(word, FAILED, line);
        };
        let events = (self.groups.join(group.trim_start_matches('/'))).join("cgroup.events");
        // The group stands at that path with a process ahead of the stop, so its file's absence behind
        // the stop is the removal of a group the word saw.
        let populated = std::fs::read_to_string(&events);
        if !populated.is_ok_and(|events| events.lines().any(|line| line == "populated 1")) {
            let line = format!("{} does not read `populated 1`", events.display());
            return self.ended(word, FAILED, unasked(line));
        }
        // LOADED-BEHIND-ITS-STOP: a loaded and active unit names the unit ahead of its stop.
        match self.state(KEPT) {
            Ok(state) if state == "active" => {}
            Ok(state) => {
                let line = unasked(format!("{KEPT} reads {state} and not active"));
                return self.ended(word, FAILED, line);
            }
            Err(error) => return self.ended(word, FAILED, unasked(self::unasked(KEPT, &error))),
        }
        if let Err(error) = (self.systemctl)(&["add-wants", "--runtime", KEPT, unit]) {
            let act = format!("systemctl add-wants --runtime {KEPT} {unit}");
            let line = format!("{act}: {error}; the unit is not asked to stop");
            return self.ended(word, FAILED, line);
        }
        // The clock is read right ahead of the request, as `kill` reads it ahead of its signal: an end
        // that the record times ahead of this reading is none that the stop caused.
        let Some(asked_us) = (self.clock)() else {
            let line = unasked("the boot clock gives no reading".to_owned());
            return self.ended(word, FAILED, line);
        };
        // The time of an `end` line is the supervisor's reading behind its wait, so a child that ended
        // by itself just ahead of the clock's reading can be timed behind it. Behind that reading the
        // held child is therefore read once more as one that runs: a child that no longer runs is
        // none that this request stops.
        if !(self.running)(&held) {
            let line =
                unasked("the record's newest child ended ahead of the stop's request".to_owned());
            return self.ended(word, FAILED, line);
        }
        // From the request of `stop` on, the word ends with the proof or as a stop that is no event. A
        // read of the unit, of the record or of the mark that fails reads nothing, which is no proof.
        // The record is read ahead of the mark, and the mark ahead of the unit.
        let proven = match self.stop(unit) {
            DONE => {
                let read = newest(&config.state).map(|(run, _)| run);
                let boot = (self.identity)().map(|(_, boot)| boot);
                let marked = unmarked(&config.state, boot.as_deref());
                let shown = (self.systemctl)(&["show", SHOWN, unit]).unwrap_or_default();
                orderly(
                    &held,
                    read,
                    marked,
                    asked_us,
                    invocation,
                    &shown,
                    std::fs::read_to_string(events),
                )
            }
            status => Err(format!("stop ended at status {status}")),
        };
        match proven {
            Ok(child) => {
                let unit = format!("unit={unit} invocation={invocation}");
                let report =
                    format!("{word} {unit} {child} result=success group={group} kept={KEPT}");
                // Status 1 says that the unit was not asked to stop, and here it was: a report that
                // standard output refused leaves its caller with no proof, as a stop without one does.
                match self.told(word, report) {
                    DONE => DONE,
                    _ => UNPROVEN,
                }
            }
            Err(read) => {
                let line = format!(
                    "{read}: no proof of an orderly end, so the stop is no event of the exercise and \
                     the host is held until its next boot"
                );
                self.ended(word, UNPROVEN, line)
            }
        }
    }

    fn start_kept(&mut self, config: &Config, unit: &str) -> u8 {
        let word = "start-kept";
        // In the bind's place, what an earlier `start` left: a mappings record of this instance and this
        // boot, as `nominate` holds it, whose binding names the volume of the record's newest child,
        // which has an end, under a unit that does not run.
        let unnamed = || "no mappings record names a volume".to_owned();
        let bound = Mappings::ruled_at(&config.state).map_err(|_| unnamed());
        let bound = bound.and_then(|mappings| match (self.identity)() {
            None => Err("the host's instance or its boot cannot be read".to_owned()),
            Some((own, boot)) => match mappings.check_current(&own, &boot) {
                Ok(()) => mappings.nvme.map(|nvme| nvme.volume).ok_or_else(unnamed),
                Err(other) => Err(format!(
                    "the mappings are not this host's from this boot: {other:?}"
                )),
            },
        });
        let kept = match (bound, newest(&config.state)) {
            (Err(read), _) | (Ok(_), Err(read)) => Err(read),
            (Ok(volume), Ok((ended, open))) => {
                let kept = ended.end.is_some() && ended.start.volume.as_str() == volume;
                let read = "the record's newest child has no end or is of another volume than the binding's";
                let kept = kept.then_some((ended, open)).ok_or_else(|| read.to_owned());
                // The supervisor starts no child behind a last end, and neither does this word.
                kept.and_then(|(ended, open)| match last_end(&ended) {
                    Some(last) => Err(last),
                    None => Ok((ended, open)),
                })
            }
        };
        let kept = kept.and_then(|kept| match self.state(unit) {
            Ok(state) if state == "inactive" || state == "failed" => Ok(kept),
            Ok(state) => Err(format!(
                "unit={unit} reads {state}, neither inactive nor failed"
            )),
            Err(error) => Err(unasked(unit, &error)),
        });
        let (ended, open) = match kept {
            Ok(kept) => kept,
            Err(read) => {
                let line = format!("{read}, and the unit is not asked for");
                return self.ended(word, UNKEPT, line);
            }
        };
        let below = tenure(open.as_deref(), &ended);
        if let Err(error) = (self.systemctl)(&["start", unit]) {
            return self.ended(word, FAILED, unasked(unit, &error));
        }
        loop {
            // A child between the ended one and the one that serves that ended with no service, as one
            // that lifted the mark of the boot and ended, is waited across: the supervisor starts the
            // next behind it. A record that
            // no longer reads so, or no longer holds the ended child's start, ends the word by name.
            let read = match lab_recorded(&config.state) {
                Ok((runs, true, open)) => Ok((runs, open)),
                Ok(_) => Err("the record's last start line reads as no child".to_owned()),
                Err(error) => Err(format!("the supervisor's record or the open file: {error}")),
            };
            let read = read.and_then(|(runs, open)| {
                let at = runs.iter().rposition(|run| same(run, &ended));
                let at = at.ok_or("the record no longer holds the ended child's start")?;
                Ok((runs, at + 1, open))
            });
            let (runs, behind, open) = match read {
                Ok(read) => read,
                Err(read) => return self.ended(word, FAILED, read),
            };
            // No child that served and was lost stands between the ended child and the record's newest,
            // which is the child that serves or the one the word waits on: such a child, and one that a
            // signal ended, ends the word by name ([`lost`]).
            let between = &runs[behind..];
            let between = &between[..between.len().saturating_sub(1)];
            if let Some(lost) = between.iter().find_map(|run| lost(run, &ended)) {
                return self.ended(word, FAILED, lost);
            }
            // A newest child behind the ended one that keeps its custody serves nothing, and the supervisor
            // starts no child behind it: the word ends over it as `start` does (SERVES-MEANS-RUNS).
            let served = match serving(&runs[behind..], self.running).transpose() {
                Ok(served) => served,
                Err(kept) => return self.ended(word, FAILED, kept),
            };
            if let Some((run, _)) = served.filter(|(run, _)| run.start.volume != ended.start.volume)
            {
                let line = format!(
                    "the child that serves is of the volume {}",
                    run.start.volume.as_str()
                );
                return self.ended(word, FAILED, line);
            }
            let above = served.and_then(|(run, _)| tenure(open.as_deref(), run));
            if let (Some(below), Some(above)) = (below, above)
                && above <= below
            {
                let line = format!("the tenure did not rise: {above:?} is not above {below:?}");
                return self.ended(word, FAILED, line);
            }
            // The serving child's open line is waited for where the ended child's tenure is held.
            if let Some((run, serving_us)) = served.filter(|_| below.is_none() || above.is_some()) {
                let (volume, child) = (run.start.volume.as_str(), run.start.incarnation.get());
                let tenure = below.zip(above).map_or_else(
                    || "unread".to_owned(),
                    |((g, a), (h, b))| format!("{h}.{b} above={g}.{a}"),
                );
                let report = format!(
                    "start-kept volume={volume} incarnation={child} serving_us={serving_us} \
                     tenure={tenure} ended={}",
                    ended.start.incarnation.get()
                );
                return self.told(word, report);
            }
            match self.state(unit) {
                Ok(state) if state == "inactive" || state == "failed" => {
                    let line = format!("unit={unit} state={state}: the unit does not run");
                    return self.ended(word, FAILED, line);
                }
                Ok(_) => {}
                Err(error) => return self.ended(word, FAILED, unasked(unit, &error)),
            }
            if let Err(error) = (self.pause)(LOOK) {
                return self.ended(word, FAILED, format_args!("the wait: {error}"));
            }
        }
    }
}
