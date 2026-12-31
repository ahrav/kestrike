//! Lists the files io_uring instances hold registered, for the in-use
//! check of a namespace a bind claims.
//!
//! A file registered with a ring stays open in the ring's registered-file
//! table after the process closes the descriptor it registered, and the ring
//! reads and writes it from there. The file then has no entry in any
//! descriptor table, so the descriptor walk does not report it. The ring
//! itself is a descriptor whose link reads [`RING`], and its `fdinfo` lists
//! the table under `UserFiles`: a count, then one line per slot, or per
//! filled slot on later kernels. Through Linux 6.13 the kernel prints each
//! name raw, so [`Scan`] reads the listing without trusting any line to end
//! it. A reader takes a record in pieces of [`CHUNK`] bytes and keeps no
//! line of it, so what it holds for one record stays under [`SCRATCH`]
//! bytes whatever the table another process registered.
//!
//! Through Linux 6.13 procfs prints for a registered file the inline name
//! buffer of the file's own directory entry: the file's name where the
//! name fits the buffer, and not its name where it is longer. From Linux
//! 6.14, by the kernel's source, it prints the text of the kernel's path
//! printer for the file, each space, tab, line break and backslash of it
//! as an octal escape: the file's path as the reader's root shows it, or
//! the label of a file that has none, such as `anon_inode:[pidfd]`. The
//! pass matches the last component of that text on every kernel, so it
//! reports names, not nodes: a device registered through a node under
//! another name is not reported, and a file elsewhere whose name is a
//! device's is. A device's node bound over a file of another name and
//! opened there prints the node's name through Linux 6.13, where that
//! name fits the buffer, and is reported.
//! A kernel that prints paths prints that file's path while the mount
//! stays attached, and the pass does not report the node where the last
//! component it reads of that path is not the device's name. Beside the
//! pass, the count of the namespace's open files
//! ([`recount`](super::count::recount)) stands behind its block node, and
//! no count stands behind its two character nodes.
//!
//! A slot whose text is `/` and no more shows no last component, and
//! neither does `/\040(deleted)`, as a kernel that prints paths prints a
//! root whose opened name is gone and a file named ` (deleted)` under a
//! root. Through Linux 6.13 the kernel prints `/` for the root directory
//! of a file system, for a namespace's file and, from Linux 6.9, for a
//! pidfd. An unnamed pipe prints an empty text there, which the pass reads
//! as an empty name and does not refuse. By the kernel's source a file
//! opened by handle prints `/` there too while no path connects it, and
//! that file can be a device's node; and a kernel that prints
//! paths prints `/` for the reader's own root directory and for what
//! stands at the root of a mount with no parent, as a device's node bound
//! over a file and opened there does once that mount is detached, whatever
//! the file's name. The pass reads no name from such a slot and cannot
//! tell a device's node from another file there, so it refuses the slot's
//! table as unread: it neither reports the slot's file nor answers without
//! it, whichever device it reads for. The refusal goes by the bytes a slot
//! prints, not by the state of a mount: a node whose mount stays attached
//! is refused as well where its path prints as `/\040(deleted)`, and stays
//! the limit stated above where its path prints otherwise and its last
//! component reads as another name than the device's.
//!
//! The pass finds a ring through a descriptor open on it, so it reports
//! the files of rings some task holds as a descriptor. A ring whose every
//! descriptor is closed stays alive while a task holds it registered
//! (`IORING_REGISTER_RING_FDS`) or mapped, keeps its registered files open,
//! and has no entry under procfs: the pass does not report its files.
//!
//! The pass reads the table under each process's ID, the table of each of
//! its other threads, since a thread can hold a ring in a private table,
//! and the table under the process's ID again, since a ring can move
//! between tables during the pass. A thread started without `CLONE_FILES`
//! after the threads are listed gets a copy of the table it starts from,
//! which the first read covers when that table is the process's. A thread
//! that execs takes over the process's ID with its own table and leaves
//! `task`, which the last read covers. When `kcmp` resolves the process
//! table's IDs to the tasks it lists, a thread that `kcmp` reports on the
//! table the process's ID names is read through the process's ID alone:
//! the reads before and after the threads read that table, a thread that
//! leaves it takes a copy of what it held, and an exec keeps it, or a copy
//! of it, under the process's ID or ends every thread on it. A
//! process, thread or descriptor that vanishes during the pass is skipped.
//! procfs reports `ENOENT` for it, or, for a task released between two
//! reads, `EACCES` from its `fd` directory or a link there and `ESRCH` from
//! its `fdinfo`; the pass takes such an error as a vanished task only when
//! the task's directory then reports `ENOENT`. Any other failure fails the
//! pass.
//!
//! The kernel returns a `task` directory's listing over several reads and
//! resumes by count once a thread it stood on has exited, so a listing that
//! threads exit during can pass over a thread that stays, and still names
//! as many tasks as the directory's link count reports when as many threads
//! start during it. The pass reads each thread's table as a first listing
//! names the thread. It then reads the link count. A count of one task
//! ends the step: that task holds the process's ID, and the pass reads the
//! table under that ID before and after. Otherwise the pass lists the
//! directory twice more, and then again, with the link count read between
//! each of these listings and the next, until two successive ones are
//! exact: the tasks both name are as many as the count between them
//! reports. Each task both name is in the process at the instant of that
//! count, on the premise that no thread takes the ID of another between two
//! successive listings, and the count leaves room for no other, so those
//! tasks are the process's threads at that instant, and a thread the
//! process holds from before the pass reads it to after is among them. The
//! first listing is in no pair: the pass reads tables between its names,
//! and the premise is held to the time two listings take with no read
//! between them. The pass reads each thread of the exact pair the first
//! listing did not, and fails when [`TASK_LISTINGS`] listings after the
//! first hold no exact pair.
//!
//! One pass over a table opens the task's `fd` directory, lists it, and
//! reads each link relative to that open directory as the listing returns
//! its name.
//! A descriptor that vanishes may be a ring the process moved to another
//! number, so each table is read at least twice, and again while a pass
//! shows a sign of a move, as [`Reader::files`] states. A ring that moves
//! during every pass over its table and leaves no such sign is not
//! reported: a ring's link names no file, so two passes cannot tell one
//! ring from another. A number counts as a sign only the first time it
//! reads as vanished, so a ring moved between two numbers before each read
//! of its link, each number having vanished once, is not reported either.
//!
//! The kernel lists a ring's table in the ring's `fdinfo` only where it
//! takes the ring's lock without waiting, and it holds that lock while it
//! prints the record. A reader reads a record that shows no table again,
//! up to [`READS`] reads, and behind them reads the number's link again,
//! as it does for a missing record: the reads opened the record by its
//! path, so a number that names no ring any more held a ring that left
//! it, whose number another file can have taken, and the passes go on,
//! while a number that still reads as a ring's fails the pass. A number
//! that names no ring so is a sign of a move at every pass that finds it
//! so: the pass saw a ring there and read no table of it, and a ring that
//! leaves its number between the read of its link and the open of its
//! record in every pass ends the reading at its bound of passes. The ring
//! that the pass saw there stays unread, and the reading answers without
//! it where no later pass meets it: a ring whose last descriptor closed,
//! and a ring that stands under a link at its number again and has left
//! it by the open of its record, with another ring's whole table there.
//! These are the two limits stated above, of a ring with no descriptor
//! and of a ring that two passes cannot tell from another. Two
//! processes can hold one ring, as a parent and the child it forked do,
//! and two readers of a round would read it at one time, each shown no
//! table while the kernel prints the record for the other. The readers of
//! a round therefore read the records of rings one at a time, under one
//! lock of the round, as [`Host::rings_of`] states. A holder of a ring's
//! lock outside the round, a submission or another process's read of the
//! record, still shows a reader no table.
//!
//! A child inherits its parent's rings at the fork, and a process that
//! starts after the listing passed its ID is not in that listing. So the
//! pass runs in rounds, as the descriptor walk does: each round lists the
//! process table again and reads the processes no earlier round listed, and
//! the pass ends with the first round that lists no such process. A
//! listing tells processes apart as the walk's does, by ID and the clock
//! tick the leader started in: a process under an ID an earlier round
//! listed with another start tick is one no round listed, and a process
//! without a start tick under an ID an earlier round listed without one
//! fails the pass. A ring that passes from parent to child by `fork` alone
//! through the whole pass is then read, or the pass fails, on two premises:
//! a child's ID is above its parent's while a listing runs, and no process
//! takes, within a pass, the ID of one that started in its own clock tick.
//! A pass whose every round lists a new process fails. A run lists a
//! process's threads once, to the exact pair or the count of one task, so
//! a ring that passes to a thread started after them, on a table of its
//! own, is left to the next run and to the closing passes, which list the
//! threads again.
//!
//! The rounds read each table at a different instant, so a ring that a
//! task not yet read hands to a task already read is in no table they
//! read. The pass therefore runs its rounds [`LISTINGS`] times, each from
//! no process listed, and reports the rings of every run: a ring some task
//! holds throughout is missed only when it changes tasks that way during
//! each run.
//!
//! The host starts a task in steps: it copies the parent's table for a
//! task that will not share it, and only later enters the task in the
//! process table and among its process's threads. Until that entry no
//! listing names the task, while its copy holds each ring the parent's
//! table held when copied, and each such ring holds its registered files.
//! The rounds read no such copy, so a ring that the table it was copied
//! from closed before a round read that table is in no table they read.
//! Once its runs have ended, the pass therefore makes closing passes,
//! under the guard that ends a descriptor walk, [`closed`]. A closing pass
//! lists the process table once and reads every listed process as a round
//! reads a new one, its threads listed again, on the calling thread alone:
//! a thread started for the pass would move the count that judges it. The
//! host counts each task, a thread included, as it enters the task in the
//! process table, and `stat` reports the count. The pass reads the count
//! before a closing pass and again [`ENTRY`](super::walk::ENTRY) after
//! that pass's last read, and ends with the first closing pass whose two
//! counts are equal. Between equal counts the host entered no task, so
//! every task the process table holds at the later count was in it when
//! the closing pass began, and that pass listed it. A task the host has
//! yet to count then had its table copied after that pass's last read,
//! from the table of a task the pass listed, on the premise every walk
//! relies on: the host enters a task in the process table, and among its
//! process's threads, and counts it, within
//! [`ENTRY`](super::walk::ENTRY) of copying a table for it. So a ring
//! that reaches a table only as the host copies that table from another
//! for a new task, by `fork` or `clone`, and that some table holds from
//! before the pass until it ends, sits in a table the pass read while the
//! ring was there. A task that stands between the copy of its table and its
//! entry for longer than that span, as the child of a fork by a process
//! with several gigabytes of memory in base pages does, is read by no
//! closing pass while it stands so, and the pass answers without a ring
//! held only in its copy. A process table whose `stat` shows no count,
//! and a host that enters a task in every window [`closed`] waits, each a
//! closing pass with the wait and the count behind it, fail the pass.
//!
//! A task that calls `unshare(CLONE_FILES)` moves onto a copy of its table,
//! and every other task on that table keeps it. The host takes the copy,
//! which holds each ring the table held then, before it installs it, and
//! the call enters no task, so no count shows it. A closing pass reads the
//! table under each process's ID before and after the process's threads,
//! and the table of each thread that `kcmp` does not place on that table.
//! Every pass relies on no task installing a copy of its table behind the
//! last read or comparison the pass makes of that task: the pass reads no
//! copy installed so, and answers without a ring that such a copy alone
//! holds, which is one the table copied closed before the pass first read
//! it. Nor does it read a ring that takes the file behind the pass's last
//! read of the ring's table, as the descriptor walk's documentation states
//! of a descriptor a table takes behind its read.
//!
//! A round lists the process table, reads the start tick of each listed
//! process, then reads the processes no earlier round listed on one
//! reader thread per [`PER_READER`] of them, up to the host's parallelism
//! and [`WALKERS`], the calling thread among them. Each reader takes the next listed
//! process and reads its tables in the order above, so a table of fewer
//! than twice [`PER_READER`] processes is read by the calling thread alone,
//! in listing order. A round ends once every reader has finished.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read};
use std::num::NonZero;
use std::ops::ControlFlow;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::panic;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;

use super::host::{CHUNK, Host};
use super::walk::{
    Directory, Listed, RECORDS, TASK_LINKS, Unanswered, WALKERS, closed, entry_guard,
    leader_start_tick, numbers_tasks_as_kcmp, settled, shares_leader_table, unlisted,
};

/// The text the link of a descriptor open on a ring reads as.
const RING: &str = "anon_inode:[io_uring]";
/// Reads of one ring's `fdinfo` before the pass fails. The kernel lists the
/// table only when it takes the ring's lock without waiting, so a read
/// beside a holder of that lock can show no table: a submission, or
/// another process's read of the record, a second bind's on the host
/// among them, for which the kernel holds the lock while it prints. A
/// reader of the pass's own round is no such holder: the readers of a
/// round read the records of rings one at a time, as [`Host::rings_of`]
/// states. A record can show no table with no holder of the lock as
/// well: from Linux 6.14 the kernel lists a table's filled slots alone,
/// so an idle ring whose registered files are empty slots alone, and
/// whose table of registered buffers holds no slot, prints a count above
/// zero with no slot line, which reads as [`Table::Short`] at every read
/// where the release does not read as one that prints the count only
/// under the lock, as [`Scan`] states.
const READS: usize = 8;
/// Interrupted reads in a row of one ring's `fdinfo`, with no byte read
/// between them, at which [`Reader::table`] returns the interrupt. A
/// signal can interrupt a read, and the read is made again. A longer run
/// is a read that does not run, as a policy that answers each read with
/// an interrupt gives it: reading on through it would hold the reading
/// for as long as the answer repeats. [`STALLS`](super::walk::STALLS) is
/// the same bound for the same event at the wait behind a closing pass.
const INTERRUPTS: usize = 8;
/// Passes over one task's descriptor table before the pass fails. Each
/// pass after the second follows one that showed a sign of a moved ring, as
/// [`Reader::files`] states.
const PASSES: usize = 16;
/// Runs of the pass's rounds over the process table. A ring that changes
/// tasks during one run is in a table the next one reads.
const LISTINGS: usize = 2;
/// Listings of one process's `task` directory, after the pass's first,
/// before the pass fails for want of an exact pair. A pair is exact when
/// both of its listings name every thread the process holds at the link
/// count between them: neither passes over one, each started in time for
/// the earlier listing to name it, and none exits before the later names
/// it. The bound outlasts a burst of starts and exits.
const TASK_LISTINGS: usize = 1024;
/// Listed processes per reader thread of a round.
const PER_READER: usize = 8;

impl Host {
    /// The name of every file a ring some task holds as a descriptor has
    /// registered that `matches` accepts, once each, in ascending order:
    /// the last path component of each slot `fdinfo` lists, an empty slot's
    /// placeholder included where the kernel prints one. The list can hold
    /// more than the names, as [`Scan`] states. The pass reads
    /// the kernel release from `sys/kernel/osrelease` once, for
    /// [`Scan`]; an unreadable or unparsable release, and a release of
    /// Linux 6.15 whose patch level does not read as above 0 or that names
    /// a release candidate, reads as one that prints the `UserFiles` count
    /// outside the ring's lock, as [`counts_under_lock`] states.
    ///
    /// The pass rests on `matches` accepting no name above [`CARRY`] less
    /// the 13 bytes of the suffix a kernel appends to an unlinked file's
    /// path, 4,083 bytes. A reader holds at most [`CARRY`] bytes of a
    /// slot's last path component as the kernel prints it, that suffix
    /// among them, and its scan hands over no name for a longer one, which
    /// a FUSE mount can hold. A file registered under such a name is
    /// passed over, as a file under any name that `matches` does not
    /// accept is, so a device's node under one is not reported. The bind's
    /// check asks for the names of devices, which are short.
    ///
    /// The readers call `matches` from their own threads, one reader of a
    /// round at a time, each for every name its
    /// scan hands over that it has not kept, and copy a name only when
    /// `matches` accepts it.
    /// Each reader keeps an accepted name once, so the pass holds at most
    /// one copy of each accepted name per reader and one in the result,
    /// beside each reader's scratch for a ring's record, at most
    /// [`SCRATCH`] bytes whatever the record's length, the length of a
    /// line of it and its count of slots. The kernel renders a record into
    /// a buffer of its own, and the reading's elapsed time grows with the
    /// table: the bound is on the binder's memory for the record and on
    /// neither of those two.
    ///
    /// With `closing` the pass answers only once the count of entered tasks
    /// stood from before a closing pass until
    /// [`ENTRY`](super::walk::ENTRY) after it, so such a pass lasts longer
    /// than that span. The names of a ring can still be missing from its
    /// answer when the ring sits only in the copy of a table that the host
    /// took for a task, the host enters or counts that task later than that
    /// span after the copy, and the table it was copied from closed the
    /// ring before the pass read that table. So can the names of a ring
    /// that sits only in the copy the host took for a task's `unshare`,
    /// when the task installs that copy behind the pass's last read or
    /// comparison of it and the table copied closed the ring before the
    /// pass first read it. The module documentation states both premises.
    /// Without `closing` the pass ends with its runs and makes no closing
    /// pass: its answer can lack a ring held only in the copy of a table
    /// whose task the host had yet to enter.
    ///
    /// # Errors
    ///
    /// A closing pass fails on a listing or a read as a round does. The
    /// pass makes no capability check, a reader thread of it that cannot
    /// start leaves its share to the others, and a reader's panic is
    /// resumed as the pass's own, so it returns neither
    /// [`Unanswered::Capability`] nor [`Unanswered::Walker`].
    ///
    /// - [`Unanswered::Listing`] when every round [`settled`] allows listed
    ///   a process no earlier round of its run had.
    /// - [`Unanswered::Threads`] when [`TASK_LISTINGS`] listings of one
    ///   process's `task` directory hold no exact pair, as [`threads`]
    ///   states.
    /// - [`Unanswered::Reads`] when [`READS`] reads of one ring's `fdinfo`
    ///   each read as [`Table::Short`] and the ring's number still reads as
    ///   a ring's behind them.
    /// - [`Unanswered::Passes`] when [`PASSES`] passes over one task's table
    ///   each showed a sign of a moved ring.
    /// - [`Unanswered::Moving`] when, with `closing`, the count of entered
    ///   tasks moved across every window [`closed`] allows.
    /// - [`Unanswered::Unread`] when `proc` cannot be listed, when a `task`
    ///   or `fd` directory, a descriptor's link or a ring's `fdinfo` cannot
    ///   be read while its task is [`present`], when a ring's `fdinfo`
    ///   reads as [`Table::Unread`], when a round lists a
    ///   process without a start tick under an ID an earlier round of its
    ///   run listed without one, or, with `closing`, when `proc`'s `stat`
    ///   shows no count of entered tasks or the host refuses the wait
    ///   behind a closing pass or interrupts it to the wait's bound.
    ///
    /// # Panics
    ///
    /// With the panic of a reader thread, once every reader of its round
    /// has finished, or of a thread that read start ticks for a listing.
    pub(crate) fn registered_through(
        &self,
        matches: impl Fn(&str) -> bool + Sync,
        closing: bool,
    ) -> Result<Vec<String>, Unanswered> {
        let kernel = Kernel::read(&self.proc);
        let mut names = BTreeSet::new();
        self.ring_runs(kernel, &matches, &mut names)?;
        if closing {
            let pass = || self.ring_closing(kernel, &matches, &mut names);
            let (count, wait) = entry_guard(&self.proc);
            closed(pass, count, wait)?;
        }
        Ok(names.into_iter().collect())
    }

    /// [`registered_through`](Self::registered_through) with its closing
    /// passes, and `None` where it has no answer.
    #[cfg(test)]
    pub(crate) fn registered(&self, matches: impl Fn(&str) -> bool + Sync) -> Option<Vec<String>> {
        self.registered_through(matches, true).ok()
    }

    /// The runs of a ring pass, without its closing passes: [`LISTINGS`]
    /// runs, each of them rounds of [`ring_round`](Self::ring_round) over a
    /// set of its own until [`settled`] ends them, so every run reads each
    /// process it lists. Adds to `names` what the rounds add.
    ///
    /// # Errors
    ///
    /// As [`Host::registered_through`] states for a failed round and for a
    /// run whose rounds each listed a new process.
    ///
    /// # Panics
    ///
    /// As [`ring_round`](Self::ring_round).
    pub(super) fn ring_runs(
        &self,
        kernel: Kernel,
        matches: &(impl Fn(&str) -> bool + Sync),
        names: &mut BTreeSet<String>,
    ) -> Result<(), Unanswered> {
        for _ in 0..LISTINGS {
            // The ring pass reads no ID cursor, so a run ends with its first
            // round that lists no new process.
            let round = |seen: &mut BTreeSet<Listed>| {
                #[cfg(test)]
                super::replay_control::act_ahead_of("ringRound");
                self.ring_round(kernel, matches, seen, names)
            };
            settled(round, || None)?;
        }
        Ok(())
    }

    /// Lists the process table once and adds to `names` the registered
    /// files that `matches` accepts from every ring of each process absent
    /// from `seen`, adding the process to `seen`, as [`unlisted`] states: a
    /// process under an ID `seen` holds with another start tick is absent
    /// from it. Those processes are read by one reader per [`PER_READER`]
    /// of them, at least one and at most the host's parallelism or
    /// [`WALKERS`], as [`rings_of`](Self::rings_of) states.
    ///
    /// # Errors
    ///
    /// As [`Host::registered_through`] states for a failed listing or read,
    /// and [`Unanswered::Unread`] before any ring is read when the listing
    /// did not identify every process.
    ///
    /// # Panics
    ///
    /// As [`rings_of`](Self::rings_of) and as [`unlisted`].
    pub(super) fn ring_round(
        &self,
        kernel: Kernel,
        matches: &(impl Fn(&str) -> bool + Sync),
        seen: &mut BTreeSet<Listed>,
        names: &mut BTreeSet<String>,
    ) -> Result<(), Unanswered> {
        let pids = self.processes()?;
        let (listed, identified) = unlisted(|pid| leader_start_tick(&self.proc, pid), pids, seen);
        if !identified {
            return Err(Unanswered::Unread);
        }
        let parallelism = thread::available_parallelism()
            .map_or(1, NonZero::get)
            .min(WALKERS);
        let readers = (listed.len() / PER_READER).clamp(1, parallelism);
        self.rings_of(kernel, matches, &listed, readers, names)
    }

    /// One closing pass of a ring pass, made by the calling thread alone: a
    /// thread started for the pass would move the count of entered tasks
    /// that [`closed`] reads on both sides of it. Lists the process table
    /// once and adds to `names` the registered files that `matches` accepts
    /// from every ring of every listed process, whichever round read the
    /// process before: the pass lists each process's threads again, and
    /// reads every table [`Reader::process`] names.
    ///
    /// # Errors
    ///
    /// As [`Host::registered_through`] states for a failed listing or read.
    pub(super) fn ring_closing(
        &self,
        kernel: Kernel,
        matches: &(impl Fn(&str) -> bool + Sync),
        names: &mut BTreeSet<String>,
    ) -> Result<(), Unanswered> {
        let listed = self.processes()?;
        self.rings_of(kernel, matches, &listed, 1, names)
    }

    /// The ID of every process one listing of the process table names, in
    /// listing order. A name of digits too long for a process ID names no
    /// process and is skipped.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] when the table cannot be listed.
    fn processes(&self) -> Result<Vec<u32>, Unanswered> {
        let mut pids = Vec::new();
        for process in fs::read_dir(&self.proc).map_err(|_| Unanswered::Unread)? {
            let name = process.map_err(|_| Unanswered::Unread)?.file_name();
            let pid = name.to_str().and_then(|pid| pid.parse::<u32>().ok());
            pids.extend(pid.filter(|_| numeric(&name)));
        }
        Ok(pids)
    }

    /// Adds to `names` the registered files that `matches` accepts from
    /// every ring of each process of `listed`, read by `readers` readers:
    /// the calling thread and the threads it starts, each taking the next
    /// of those processes until none is left or a read failed. A reader
    /// that cannot start leaves its share to the others.
    ///
    /// The readers read the records of rings one at a time: each holds one
    /// lock of this call across each read of a ring's record, a first read
    /// and a read made again alike. The kernel holds a ring's lock while it
    /// prints the ring's record, and two processes can hold one ring, so a
    /// reader that read the ring beside another reader's print of it would
    /// be shown no table, at each of its reads where the table is long. A
    /// call with one reader, as a closing pass makes, takes the lock
    /// uncontended and starts no thread for it. The lock holds no reader
    /// outside the call: another process that reads a ring's record, a
    /// second bind on the host among them, still shows a reader no table,
    /// and [`READS`] bounds the reads made again for it.
    ///
    /// A reader calls `matches` inside its read of a record, so `matches`
    /// runs under the lock. While it runs, no other reader of the call
    /// reads a ring's record: a `matches` that waits for another reader's
    /// read of a record waits for a reader that waits on it, and the time
    /// a `matches` takes is time that each other reader waits where it
    /// stands at a record. The lock is this call's own, so a reading of
    /// the rings that `matches` starts takes another lock and is held by
    /// no reader of this call.
    ///
    /// # Errors
    ///
    /// The cause a reader recorded first for a read that failed, as
    /// [`Host::registered_through`] states: where two readers fail, the
    /// one that records its cause first names it.
    ///
    /// # Panics
    ///
    /// With the panic of a reader thread, once every reader has finished.
    fn rings_of(
        &self,
        kernel: Kernel,
        matches: &(impl Fn(&str) -> bool + Sync),
        listed: &[u32],
        readers: usize,
        names: &mut BTreeSet<String>,
    ) -> Result<(), Unanswered> {
        let (next, failed) = (AtomicUsize::new(0), OnceLock::new());
        let turn = Mutex::new(());
        let read = || {
            let mut reader = Reader::new(kernel, matches, &turn);
            while failed.get().is_none() {
                let Some(&pid) = listed.get(next.fetch_add(1, Ordering::AcqRel)) else {
                    break;
                };
                let process = self.proc.join(pid.to_string());
                if let Err(cause) = reader.process(pid, &process) {
                    // The cause a reader recorded first stands.
                    let _ = failed.set(cause);
                }
            }
            reader.names
        };
        let mut found = thread::scope(|scope| {
            let started: Vec<_> = (1..readers)
                .filter_map(|_| thread::Builder::new().spawn_scoped(scope, read).ok())
                .collect();
            let mut found = read();
            for reader in started {
                let mut names = reader
                    .join()
                    .unwrap_or_else(|panic| panic::resume_unwind(panic));
                found.append(&mut names);
            }
            found
        });
        // A reader that met the failure of another stopped short, so the
        // names of a failed pass are dropped.
        match failed.into_inner() {
            Some(cause) => Err(cause),
            None => {
                names.append(&mut found);
                Ok(())
            }
        }
    }
}

/// Each reader thread tracks the registered files it discovers that
/// `matches` accepts, once each per round, and holds a buffer for reading
/// descriptor-table directory records. A reader that meets a ring also
/// holds, from then on, the piece of [`CHUNK`] bytes it reads a ring's
/// record through and the [`CARRY`] bytes a [`Scan`] keeps between pieces.
/// The readers of one round share `turn`, the lock a reader holds across
/// each read of a ring's record, as [`Host::rings_of`] states.
struct Reader<'m, M> {
    kernel: Kernel,
    matches: &'m M,
    turn: &'m Mutex<()>,
    names: BTreeSet<String>,
    records: Vec<u8>,
    chunk: Vec<u8>,
    carry: Vec<u8>,
}

impl<'m, M: Fn(&str) -> bool> Reader<'m, M> {
    /// A reader that has kept no name, with its buffer of directory
    /// records and no scratch for a ring's record yet, which reads a
    /// ring's record under `turn`.
    fn new(kernel: Kernel, matches: &'m M, turn: &'m Mutex<()>) -> Self {
        Self {
            kernel,
            matches,
            turn,
            names: BTreeSet::new(),
            records: vec![0u8; RECORDS],
            chunk: Vec::new(),
            carry: Vec::new(),
        }
    }

    /// Adds to the reader's names the registered files of every ring of the
    /// process `pid`, whose procfs directory is `process`: of the table
    /// under the process's ID, of the table of each of its other threads,
    /// and of the table under the process's ID again. With `kcmp` set, the
    /// table of a thread that `kcmp` reports on the table the process's ID
    /// names is left to the reads of that table.
    ///
    /// Each thread is read as a first listing of `task` names it. Threads
    /// that exit during that listing can make it pass over a thread that
    /// stays, so each thread [`threads`] names is read next unless the
    /// first listing read it. A thread the process holds throughout the
    /// call is among those names, so the call reads it.
    ///
    /// # Errors
    ///
    /// As [`Host::registered_through`] states for a failed read, for a
    /// table or a ring read past its bound and for want of an exact pair
    /// of listings.
    fn process(&mut self, pid: u32, process: &Path) -> Result<(), Unanswered> {
        self.files(process)?;
        let task = process.join("task");
        let mut read = HashSet::new();
        for tid in present(process, fs::read_dir(&task))?.into_iter().flatten() {
            let tid = present(process, tid)?.map(|tid| tid.file_name());
            if let Some(tid) = tid.filter(|tid| numeric(tid)) {
                self.thread(pid, process, &task, &tid)?;
                read.insert(tid);
            }
        }
        for tid in threads(process, &task)?.into_iter().flatten() {
            if !read.contains(&tid) {
                self.thread(pid, process, &task, &tid)?;
            }
        }
        self.files(process)
    }

    /// Reads the table of the thread `tid` of the process `pid`, whose
    /// `task` directory is `task`, unless `tid` is the process's ID or,
    /// with `kcmp` set, `kcmp` reports the thread on the table the
    /// process's ID names.
    ///
    /// # Errors
    ///
    /// As [`files`](Self::files).
    fn thread(
        &mut self,
        pid: u32,
        process: &Path,
        task: &Path,
        tid: &OsStr,
    ) -> Result<(), Unanswered> {
        let shared = Some(tid) == process.file_name()
            || self.kernel.kcmp
                && (tid.to_str())
                    .and_then(|tid| tid.parse().ok())
                    .is_some_and(|tid| shares_leader_table(pid, tid));
        if shared {
            return Ok(());
        }
        self.files(&task.join(tid))
    }

    /// Adds to the reader's names the registered files of every ring in the
    /// descriptor table of the task whose procfs directory is `task`.
    ///
    /// A process can move a ring to another number while a pass reads its
    /// table (`dup2` then `close`), away from the numbers the pass has yet
    /// to read. The table is therefore read at least twice, so a ring that
    /// moved during one pass alone is read by the other. The passes go on
    /// while one shows a sign of a move: a number whose link reads as
    /// vanished for the first time, or vanishes or names no ring any more
    /// for the first time behind a missing record; a number whose link
    /// vanishes or names no ring any more behind reads of its record that
    /// showed no table, at every pass that finds it so; a ring whose
    /// `fdinfo` is missing while its number's link still reads as a
    /// ring's; or rings at other numbers than the pass before found them
    /// at. A number whose link vanishes again at its first read, or
    /// vanishes or names no ring again behind a missing record, is no
    /// sign, so a process that opens and closes files at the same numbers
    /// throughout does not fail the pass. Behind reads that showed no
    /// table the number is a sign each time, whether its link vanished or
    /// names no ring, and does not join the numbers found vanished.
    /// A ring's
    /// missing `fdinfo` under a link that stands is a sign at every pass
    /// that meets it: the ring's table is unread there, so the passes go
    /// on until one reads it or finds the link gone, and a ring whose
    /// `fdinfo` stays missing through the passes fails the reading.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Passes`] when [`PASSES`] passes over the table each
    /// showed a sign of a moved ring, and as [`pass`](Self::pass) states
    /// for a table, a link or a ring's `fdinfo`.
    fn files(&mut self, task: &Path) -> Result<(), Unanswered> {
        let mut gone = HashSet::new();
        let mut before: Option<Vec<OsString>> = None;
        for _ in 0..PASSES {
            let Some(pass) = self.pass(task, &mut gone)? else {
                return Ok(());
            };
            let settled = !pass.moved && before.as_ref() == Some(&pass.rings);
            if settled {
                return Ok(());
            }
            before = Some(pass.rings);
        }
        Err(Unanswered::Passes)
    }

    /// Lists the descriptor table of the task whose procfs directory is
    /// `task` once, through one open of its `fd` directory, adds to the
    /// reader's names the registered files of every ring it lists, and adds
    /// to `gone` each number whose link had vanished, but for one whose
    /// link vanished behind reads of its record that showed no table. Each
    /// link is read as
    /// the listing returns its name, relative to the open directory. `None`
    /// when the table itself vanished.
    ///
    /// Where a ring's `fdinfo` is missing, or shows no table at each of its
    /// reads, as [`ring_names`](Self::ring_names) states, the pass reads the
    /// number's link again through the open table.
    ///
    /// A link that still reads as a ring's is a ring whose table the pass
    /// did not read. Behind a missing record the pass counts as moved
    /// whatever `gone` holds, so [`files`](Self::files) makes another.
    /// Behind reads that showed no table the pass fails on those reads: at
    /// each of them a holder outside the round held the ring's lock, or
    /// the record is that of an idle table the kernel prints as a count
    /// with no slot line, which no later read shows otherwise, as
    /// [`READS`] states.
    ///
    /// The second read tells what the number names then, and not whose
    /// record the reads opened: the record was opened by its path behind
    /// the first read of the link, so a number can name a ring again
    /// behind reads of the record of a file that held it meanwhile, and
    /// name none behind reads of the ring's own record that showed no
    /// table. The pass goes by what the link names then. A link that has
    /// vanished, or that names no ring, is taken for a ring that left the
    /// number. Behind a missing record the number joins `gone` and is a
    /// sign the first time it is found so, by the rule
    /// [`files`](Self::files) states for a number whose link vanished.
    /// Behind reads that showed no table the pass counts as moved at every
    /// pass that finds the number so, a vanished link as one that names no
    /// ring, and the number does not join `gone`: the pass saw a ring
    /// there and read no table of it. A ring that left its number so in
    /// every pass, for a number the listing had passed, and stood at a
    /// number again by the next listing would otherwise settle two passes
    /// that name the same numbers and be answered without; it ends the
    /// reading at its bound of passes, and a number that another file took
    /// once settles on the passes behind it. The ring the pass saw stays
    /// unread, under the limits the module's documentation states.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] for a table or a link that cannot be read
    /// while its task is [`present`], [`Unanswered::Reads`] for a ring
    /// whose `fdinfo` showed no table at every read and whose number still
    /// reads as a ring's, and as [`ring_names`](Self::ring_names) states
    /// for any other read of a ring's `fdinfo`. Behind
    /// a failed read the listing reads no further link, and the call
    /// returns that read's cause once the listing has ended.
    fn pass(
        &mut self,
        task: &Path,
        gone: &mut HashSet<OsString>,
    ) -> Result<Option<Pass>, Unanswered> {
        let opened = CString::new(task.join("fd").as_os_str().as_bytes())
            .map_err(io::Error::other)
            .and_then(|table| Directory::open(libc::AT_FDCWD, &table));
        let Some(table) = present(task, opened)? else {
            return Ok(None);
        };
        let mut pass = Pass {
            rings: Vec::new(),
            moved: false,
        };
        let mut failed = None;
        let mut records = std::mem::take(&mut self.records);
        let listed = table.rest(&mut records, |name| {
            if failed.is_some() {
                return;
            }
            let fd = OsStr::from_bytes(name.to_bytes());
            // A descriptor table lists numbers alone.
            if !numeric(fd) {
                return;
            }
            // Whether the number's link reads as a ring's. The buffer holds
            // twice a ring's text, so a longer text reads longer than a
            // ring's and differs from it.
            let ring = || {
                let mut target = [0u8; 2 * RING.len()];
                let ring = table
                    .link(name, &mut target)
                    .map(|length| &target[..length] == RING.as_bytes());
                present(task, ring)
            };
            match ring() {
                Err(cause) => failed = Some(cause),
                Ok(None) => pass.moved |= gone.insert(fd.to_owned()),
                Ok(Some(false)) => {}
                Ok(Some(true)) => match self.ring_names(task, &task.join("fdinfo").join(fd)) {
                    Ok(Some(())) => pass.rings.push(fd.to_owned()),
                    // The record is missing, or showed no table at every
                    // read. A link that still reads as a ring's is a ring
                    // this pass did not read, at each pass that finds it
                    // so: behind a missing record the passes go on, and
                    // behind reads that showed no table the reading fails
                    // on them. Any other link is a ring that left the
                    // number: a sign the first time the number is found so
                    // behind a missing record, and at every pass behind
                    // reads that showed no table, where the pass saw a
                    // ring and read no table of it.
                    unread @ (Ok(None) | Err(Unanswered::Reads)) => {
                        match (ring(), unread) {
                            (Err(cause), _) | (Ok(Some(true)), Err(cause)) => failed = Some(cause),
                            (Ok(Some(true)), Ok(_)) | (Ok(Some(false) | None), Err(_)) => {
                                pass.moved = true;
                            }
                            (Ok(Some(false) | None), Ok(_)) => {
                                pass.moved |= gone.insert(fd.to_owned());
                            }
                        }
                        pass.rings.push(fd.to_owned());
                    }
                    Err(cause) => failed = Some(cause),
                },
            }
        });
        self.records = records;
        if let Some(cause) = failed {
            return Err(cause);
        }
        if present(task, listed)?.is_none() {
            pass.moved = true;
        }
        pass.rings.sort_unstable();
        Ok(Some(pass))
    }

    /// Adds matching registered file names listed in the ring's `fdinfo` at
    /// `info`, copying names only when the reader has not kept them. `task`
    /// identifies the task's procfs directory. Returns `None` where the
    /// record is missing: its open or a read of it reports `ENOENT`, or
    /// the task itself has vanished. The record of a ring that left its
    /// number is missing so, and so can be a record whose descriptor
    /// stands, which [`pass`](Self::pass) tells apart by the number's link.
    ///
    /// The reader holds the round's lock across each read and lets it go
    /// between two, so no other reader of its round stands inside a read
    /// of a ring's record meanwhile, as [`Host::rings_of`] states. A read
    /// that shows no table then met a holder of the ring's lock outside
    /// the round, read a table the kernel lists short with no holder, as
    /// [`READS`] states, or read the record of a file that took the ring's
    /// number. The reads do not say which: [`pass`](Self::pass) goes by
    /// what the number's link names behind them.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] if the file is unreadable while the task is
    /// [`present`] or reads as [`Table::Unread`], and [`Unanswered::Reads`]
    /// if all [`READS`] reads show the table [`Table::Short`].
    fn ring_names(&mut self, task: &Path, info: &Path) -> Result<Option<()>, Unanswered> {
        let turn = self.turn;
        for _ in 0..READS {
            let read = {
                // The lock guards no value, so one that a reader's panic
                // poisoned is held as any other.
                let _held = turn.lock().unwrap_or_else(PoisonError::into_inner);
                self.table(info)
            };
            match present(task, read)? {
                None => return Ok(None),
                Some(Table::Whole) => return Ok(Some(())),
                Some(Table::Unread) => return Err(Unanswered::Unread),
                Some(Table::Short) => thread::yield_now(),
            }
        }
        Err(Unanswered::Reads)
    }

    /// Reads the ring's `fdinfo` at `info` once, through its end, and adds
    /// to the reader's names each slot's name that `matches` accepts and
    /// the reader has not kept. The record is opened as [`record`] states
    /// and read in pieces of [`CHUNK`] bytes, each handed to one [`Scan`],
    /// so the call holds the piece, the scan's carry and one name's text
    /// beside the names kept: at most [`SCRATCH`] bytes.
    ///
    /// A name that names the volume is never read as absent: the call
    /// answers [`Table::Whole`] or [`Table::Short`] only for a record read
    /// to its end. In such a record the scan hands over the name of every
    /// slot but one whose last path component, as printed, passes
    /// [`CARRY`] bytes, and that slot holds no name that `matches`
    /// accepts, on the premise that `matches` accepts no name above
    /// [`CARRY`] less the 13 bytes of [`DELETED`], as
    /// [`Host::registered_through`] states.
    ///
    /// # Errors
    ///
    /// The error of the open or of a read. A read the kernel interrupts is
    /// made again, up to [`INTERRUPTS`] interrupted reads in a row with no
    /// byte read between them, and the last of them is the call's error.
    fn table(&mut self, info: &Path) -> io::Result<Table> {
        let mut record = record(info)?;
        if self.chunk.is_empty() {
            self.chunk = vec![0; CHUNK];
            self.carry = Vec::with_capacity(CARRY);
        }
        debug_assert!(self.chunk.capacity() + 4 * self.carry.capacity() <= SCRATCH);
        let Self {
            kernel,
            matches,
            names,
            chunk,
            carry,
            ..
        } = self;
        let mut scan = Scan::new(kernel.counts_under_lock, carry);
        let mut keep = |name: &[u8]| {
            let name = text(name);
            if !names.contains(&*name) && matches(&name) {
                names.insert(name.into_owned());
            }
        };
        let mut interrupted = 0;
        loop {
            match record.read(chunk) {
                Ok(0) => return Ok(scan.end()),
                Ok(read) if scan.feed(&chunk[..read], &mut keep).is_break() => {
                    return Ok(Table::Unread);
                }
                Ok(_) => interrupted = 0,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    interrupted += 1;
                    if interrupted == INTERRUPTS {
                        return Err(error);
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

/// What one pass over a task's descriptor table saw.
struct Pass {
    /// The numbers whose link read as a ring's, in ascending order.
    rings: Vec<OsString>,
    /// Whether the pass showed a sign of a move beside its rings' numbers:
    /// a descriptor vanished, or a ring's `fdinfo` was missing and its
    /// number's link then vanished or named no ring, at a number no
    /// earlier pass found so; a ring's `fdinfo` showed no table at every
    /// read and its number's link then vanished or named no ring, at each
    /// pass that finds it so, since the pass saw that ring and read no
    /// table of it; a ring's `fdinfo` was missing while its number's link
    /// still read as a ring's; or the listing itself vanished.
    moved: bool,
}

/// The kernel facts [`Host::registered_through`] reads on entry, which every
/// [`Reader`] of its rounds shares.
#[derive(Clone, Copy)]
pub(super) struct Kernel {
    /// Whether [`numbers_tasks_as_kcmp`] holds for the host's `proc`.
    kcmp: bool,
    /// Whether the release `sys/kernel/osrelease` names reads as one that
    /// prints a ring's `UserFiles` count only under the ring's lock, as
    /// [`counts_under_lock`] states.
    counts_under_lock: bool,
}

impl Kernel {
    pub(super) fn read(proc: &Path) -> Self {
        Self {
            kcmp: numbers_tasks_as_kcmp(proc),
            counts_under_lock: Host::read(&proc.join("sys/kernel/osrelease"))
                .is_some_and(|release| counts_under_lock(&release)),
        }
    }
}

/// What a kernel that prints a registered file's path appends to the path
/// of a file whose opened name is gone, its space escaped.
const DELETED: &str = "\\040(deleted)";
/// What the line of a ring's `fdinfo` that counts its registered-file
/// table starts with.
const COUNT: &[u8] = b"UserFiles:";
/// Bytes of the count's line a [`Scan`] keeps behind [`COUNT`]. The kernel
/// prints a tab and a 32-bit count there, eleven bytes at most.
const COUNTED: usize = 32;
/// Bytes of a slot's text a [`Scan`] keeps between two pieces of a record:
/// one path component at a time, the text behind the last `/` the scan has
/// read of the slot's line, which at the line's end is the slot's name.
/// Where a file system holds a name to 255 bytes, the kernel prints a
/// component as at most 255 bytes, each as itself or as a four-byte
/// escape, and behind the last one the 13 bytes of [`DELETED`]: 1,033
/// bytes at most. A FUSE mount can hold a longer name, so a component can
/// pass the carry there. The scan reads past a component that passes it
/// and keeps no byte of it, ahead of the slot's last `/` and behind it: a
/// name is handed over whole or not at all, and for a last component
/// above the carry the scan hands over none, on the premise
/// [`Host::registered_through`] states.
pub(super) const CARRY: usize = 4096;
/// The most bytes one reader holds on the heap for a ring's record, beside
/// the names it keeps: the piece of [`CHUNK`] bytes it reads the record
/// through, the [`CARRY`] bytes of a slot's name, and that name as text,
/// which takes at most three bytes, a replacement character, for each byte
/// of a name outside UTF-8. The sum holds for any record: it grows neither
/// with the record's length nor with a line's nor with the count of slots.
pub(super) const SCRATCH: usize = CHUNK + CARRY + 3 * CARRY;

/// Opens the ring's `fdinfo` at `info` as [`Host::regular`] does: without
/// waiting, and only as a regular file by the descriptor's own type, which
/// procfs gives every `fdinfo` entry. A FIFO or a device at that path would
/// hold a read or never end one.
///
/// # Errors
///
/// As [`Host::regular`].
fn record(info: &Path) -> io::Result<File> {
    Host::regular(info)
}

/// `name` as text, each invalid sequence of its bytes as one replacement
/// character, a byte that starts no character being one such sequence, as
/// [`String::from_utf8_lossy`] reads it. A name is the
/// kernel's copy of a path component and can hold any bytes. The text of a
/// name outside UTF-8 is allocated once, at three bytes for each byte of
/// the name, the most the replacement takes.
fn text(name: &[u8]) -> Cow<'_, str> {
    if let Ok(text) = str::from_utf8(name) {
        return Cow::Borrowed(text);
    }
    let mut text = String::with_capacity(3 * name.len());
    for part in name.utf8_chunks() {
        text.push_str(part.valid());
        if !part.invalid().is_empty() {
            text.push(char::REPLACEMENT_CHARACTER);
        }
    }
    Cow::Owned(text)
}

/// What one read of a ring's `fdinfo`, through its end, showed of the
/// ring's registered-file table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Table {
    /// The record lists the table whole, and the scan handed over the name
    /// of every slot-shaped line behind the count whose last component is
    /// at most [`CARRY`] bytes, and no name for a longer one.
    Whole,
    /// The record is empty or ends at a line's end with no `UserFiles`
    /// count, or may list the table short: the count is above zero, no
    /// slot-shaped line follows it, and the release does not read as one
    /// of a kernel that prints the count only under the ring's lock, as
    /// [`counts_under_lock`] states. A later read can list the table
    /// whole. On a released 6.15.0, which prints the count under the lock
    /// while its release does not read so, each read of such a record
    /// shows the same.
    Short,
    /// The record cannot be read as a table: its count does not parse or
    /// passes [`COUNTED`] bytes, a slot's text is `/` or `/\040(deleted)` and
    /// no more, which shows no last component, or the record ends inside a
    /// line, ahead of the count or behind it: the kernel ends each line it
    /// prints, so such a record is a part of one, where a slot's name may
    /// be cut. No later read is owed.
    Unread,
}

/// Where a [`Scan`] stands in the line it reads.
#[derive(Clone, Copy)]
enum At {
    /// Ahead of the count, this many bytes into a line that reads as
    /// [`COUNT`] so far.
    Seek(usize),
    /// Ahead of the count, in a line that is not the count's.
    Passed,
    /// In the count's line, behind [`COUNT`]: the carry holds its text.
    Count,
    /// Behind the count, at the start of a line.
    Start,
    /// In the blank text that starts a line: the carry holds the bytes of
    /// a character that is not whole yet.
    Lead,
    /// In the digits that follow a line's blank text.
    Slot,
    /// Behind the colon that follows those digits.
    Colon,
    /// Behind the space that follows the colon, at the first byte of a
    /// slot's text.
    Text,
    /// In a slot's text that has shown a byte and no `/`: the carry holds
    /// the text so far.
    Bare,
    /// In a slot's text that began with `/` and holds no other: the carry
    /// holds what follows that `/`.
    Root,
    /// In a slot's text that held a `/`: the carry holds what follows its
    /// last `/` so far.
    Name,
    /// In a slot's text, in a path component that passed [`CARRY`] bytes:
    /// the carry is empty and takes no byte of the component.
    Long,
    /// In a line that is no slot's.
    Skip,
}

/// Reads a ring's `fdinfo` piece by piece and hands over the last path
/// component of every slot-shaped line it holds behind its `UserFiles`
/// count, where that component is at most [`CARRY`] bytes as the kernel
/// prints it. A slot-shaped line is blank text, digits, a colon and a
/// space, then the slot's text, which a line feed alone ends: a carriage
/// return ahead of it is a byte of the text. Where the text held a `/`,
/// as a kernel that prints paths prints a file, the scan hands the
/// component over without the [`DELETED`] suffix of an unlinked file,
/// which the ring still holds open. A text with no `/` is a name as it
/// stands, the suffix's text in it. The scan keeps no line: between two
/// pieces it holds its place in the line and, in the carry, the count's
/// text or the bytes of a slot's text behind its last `/`, all of them
/// where it holds none. A path component that passes [`CARRY`] bytes is
/// read past with none of its bytes kept: behind its `/` the scan takes
/// up the next component, and for a line that ends in it the scan hands
/// over no name and reads on, since it hands over a slot's last component
/// whole or not at all. Such a line is a slot-shaped line as any other.
///
/// A slot whose text is `/` and no more, or `/` and the [`DELETED`] suffix
/// and no more, shows no last component, and its file can be any, a
/// claimed device's node among them, as the module documentation states.
/// The scan calls such a slot a root, though its text proves none. It
/// tells a root by the bytes as the kernel printed them, ahead of the
/// strip a name takes. It hands over the empty name it reads behind the
/// `/` and keeps, to the end of the record, that it read a root: the
/// record then reads as [`Table::Unread`], whatever else it lists.
///
/// The kernel prints slot lines only when it takes the ring's lock without
/// waiting, and then prints every slot through Linux 6.13, an empty one as
/// `<none>`, and every filled slot by its full path from Linux 6.14. It
/// prints the slots of `UserBufs` under the same lock taken once, so one
/// slot-shaped line of either table after the count shows the file listing
/// whole. A table whose slots are all empty then shows only its count, and
/// from Linux 6.15 the kernel prints that count only under the lock.
/// `counted_under_lock` is what the reading takes from the kernel's
/// release text, as [`counts_under_lock`] states, and where it is set the
/// count alone shows the listing whole. A released 6.15.0 prints the count
/// under the lock while the field is false for it, since a candidate's
/// build can print the same release: there a count above zero with no
/// slot-shaped line behind it reads as [`Table::Short`]. A count of zero
/// is a whole, empty table on every release.
///
/// The kernel prints a registered name raw, so a name that holds a line
/// break can supply slot-shaped lines of its own and any line that would
/// end the table. No line therefore ends the read: each slot's own line
/// starts a line of the record, and the scan takes every such line to the
/// end of the record. The names handed over are the table's, but for a
/// last component above [`CARRY`] bytes, and can be more: the tail of a
/// name after a line break, and the length of each registered buffer,
/// which the kernel lists in the same shape under `UserBufs`.
struct Scan<'c> {
    at: At,
    counted_under_lock: bool,
    /// Whether the count reads zero, once its line has ended.
    empty: Option<bool>,
    /// Whether a slot-shaped line followed the count.
    listed: bool,
    /// Whether a slot's text was `/` and no more, or `/` and [`DELETED`]
    /// and no more, which shows no name.
    rooted: bool,
    carry: &'c mut Vec<u8>,
}

impl<'c> Scan<'c> {
    /// A scan at the start of a record, with `carry` to hold up to
    /// [`CARRY`] bytes between pieces.
    fn new(counted_under_lock: bool, carry: &'c mut Vec<u8>) -> Self {
        carry.clear();
        Self {
            at: At::Seek(0),
            counted_under_lock,
            empty: None,
            listed: false,
            rooted: false,
            carry,
        }
    }

    /// Reads the next `piece` of the record and hands `keep` the name of
    /// each slot-shaped line that ends in it, and no name for a line whose
    /// last component passed [`CARRY`] bytes. Breaks where the record reads
    /// as [`Table::Unread`] whatever follows, a root's line aside: the scan
    /// reads on behind it, and [`end`](Self::end) answers for it.
    fn feed(&mut self, piece: &[u8], mut keep: impl FnMut(&[u8])) -> ControlFlow<()> {
        for &byte in piece {
            let ends = byte == b'\n';
            self.at = match self.at {
                At::Seek(read) if COUNT.get(read) == Some(&byte) => {
                    if read + 1 == COUNT.len() {
                        At::Count
                    } else {
                        At::Seek(read + 1)
                    }
                }
                At::Seek(_) | At::Passed if ends => At::Seek(0),
                At::Seek(_) | At::Passed => At::Passed,
                At::Count if ends => {
                    let count = self.carry.strip_suffix(b"\r").unwrap_or(self.carry);
                    let count = str::from_utf8(count).ok();
                    let Some(count) = count.and_then(|count| count.trim().parse::<usize>().ok())
                    else {
                        return ControlFlow::Break(());
                    };
                    self.empty = Some(count == 0);
                    self.carry.clear();
                    At::Start
                }
                At::Count => self.carried(byte, COUNTED)?,
                At::Start | At::Lead => self.lead(byte),
                At::Slot if byte.is_ascii_digit() => At::Slot,
                At::Slot if byte == b':' => At::Colon,
                At::Colon if byte == b' ' => At::Text,
                At::Text if byte == b'/' => At::Root,
                At::Text | At::Bare | At::Root | At::Name if ends => {
                    // A root is told by the bytes as printed, ahead of
                    // the strip below: `/` and no more, or `/` and the
                    // mark and no more. The name behind its `/` is empty
                    // and names no file.
                    if matches!(self.at, At::Root)
                        && (self.carry.is_empty() || self.carry.as_slice() == DELETED.as_bytes())
                    {
                        self.rooted = true;
                    }
                    // The kernel appends the mark to a path, which holds a
                    // `/`: a text with none is a name as it stands.
                    let name = self.carry.as_slice();
                    let path = matches!(self.at, At::Root | At::Name);
                    let unlinked = name.strip_suffix(DELETED.as_bytes()).filter(|_| path);
                    keep(unlinked.unwrap_or(name));
                    self.carry.clear();
                    self.listed = true;
                    At::Start
                }
                At::Bare | At::Root | At::Name if byte == b'/' => {
                    self.carry.clear();
                    At::Name
                }
                At::Text | At::Bare | At::Root | At::Name => match self.carried(byte, CARRY) {
                    // A text that begins with another byte than `/` holds
                    // none from that byte on, until it shows one.
                    ControlFlow::Continue(At::Text) => At::Bare,
                    ControlFlow::Continue(at) => at,
                    // The component passes the carry. Behind a `/` it is
                    // no slot's name, so the scan drops what it holds of
                    // it and stores none of its later bytes.
                    ControlFlow::Break(()) => {
                        self.carry.clear();
                        At::Long
                    }
                },
                // A line that ends in such a component is a slot whose name
                // the scan holds no byte of, and a part of a name answers
                // no match: the scan hands over no name for it.
                At::Long if ends => {
                    self.listed = true;
                    At::Start
                }
                At::Long if byte == b'/' => At::Name,
                At::Long => At::Long,
                At::Slot | At::Colon | At::Skip if ends => At::Start,
                At::Slot | At::Colon | At::Skip => At::Skip,
            };
        }
        ControlFlow::Continue(())
    }

    /// Adds `byte` to the carry, which holds at most `room` bytes, and
    /// stays in place. Breaks where the carry is full.
    fn carried(&mut self, byte: u8, room: usize) -> ControlFlow<(), At> {
        if self.carry.len() == room {
            return ControlFlow::Break(());
        }
        self.carry.push(byte);
        ControlFlow::Continue(self.at)
    }

    /// The scan's place behind `byte` of a line that has shown blank text
    /// alone. Blank text is what [`str::trim_start`] removes, so a
    /// character of several bytes waits in the carry until it is whole.
    fn lead(&mut self, byte: u8) -> At {
        if byte.is_ascii() {
            let cut = !self.carry.is_empty();
            self.carry.clear();
            return match byte {
                b'\n' => At::Start,
                _ if cut => At::Skip,
                b'0'..=b'9' => At::Slot,
                _ if char::from(byte).is_whitespace() => At::Lead,
                _ => At::Skip,
            };
        }
        self.carry.push(byte);
        let blank = match str::from_utf8(self.carry) {
            Ok(character) => character.chars().all(char::is_whitespace),
            Err(short) if short.error_len().is_none() => return At::Lead,
            Err(_) => false,
        };
        self.carry.clear();
        if blank { At::Lead } else { At::Skip }
    }

    /// What the record showed, once its last piece is read.
    fn end(&self) -> Table {
        match (self.at, self.empty) {
            // A root's file may be the one a reading asks for, so a record
            // that holds a root reads as unread, whatever else it showed.
            _ if self.rooted => Table::Unread,
            // An empty record, and one that ends at a line's end ahead of
            // its count, show no table, as a busy ring's can. One that ends
            // inside a line there is a part of a record, as one cut behind
            // the count is.
            (At::Seek(0), _) => Table::Short,
            (At::Start, Some(empty)) if empty || self.counted_under_lock || self.listed => {
                Table::Whole
            }
            (At::Start, Some(_)) => Table::Short,
            _ => Table::Unread,
        }
    }
}

/// What [`registered_files`] read of a record: the names a [`Scan`] handed
/// over, or `None` where the record did not read as [`Table::Whole`].
#[cfg(test)]
#[derive(Debug)]
pub(super) struct Files(Option<Vec<String>>);

#[cfg(test)]
impl PartialEq<Option<Vec<&str>>> for Files {
    fn eq(&self, names: &Option<Vec<&str>>) -> bool {
        let read = self.0.as_ref();
        read.map(|read| read.iter().map(String::as_str).collect::<Vec<_>>()) == *names
    }
}

/// The names a [`Scan`] hands over for the record `info`, read one byte a
/// piece, so that every place of the record is the end of a piece once.
#[cfg(test)]
pub(super) fn registered_files(info: &str, counted_under_lock: bool) -> Files {
    let (mut carry, mut files) = (Vec::with_capacity(CARRY), Vec::new());
    let mut scan = Scan::new(counted_under_lock, &mut carry);
    let read = (info.as_bytes().chunks(1))
        .try_for_each(|piece| scan.feed(piece, |name| files.push(text(name).into_owned())));
    Files((read.is_continue() && scan.end() == Table::Whole).then_some(files))
}

/// Whether kernel `release` reads as one that prints a ring's `UserFiles`
/// count only under the ring's lock: a release of Linux 6.16 or later, or
/// a release of 6.15 whose patch level is above 0 and whose text names no
/// release candidate. The patch level of a release of 6.15 is the number
/// directly behind the `6.15.` its text starts with, which the kernel
/// calls the sublevel and prints with no leading zero: it reads as above
/// 0 where a digit from 1 to 9 starts it and the run of digits there
/// parses, as the first and second number do, to a number of at most
/// `u32::MAX`, 4294967295. Every other release answers `false`: one
/// before 6.15, one whose first or second number does not parse, and a
/// release of 6.15 whose text does not start with `6.15.` and a digit
/// from 1 to 9, whose run of digits there does not parse, or that names
/// a release candidate. On `false` a `UserFiles` count above zero with
/// no slot line behind it reads as a table listed short.
///
/// The first number of a release is the part of its text ahead of the
/// first dot, and it parses only where that part is ASCII digits and
/// nothing else. The second is the run of ASCII digits that starts the
/// part behind that dot, as the `16` of `6.16-rc1`. A text that holds
/// more ahead of its first dot, as a builder's `6-15-rc6.42-generic` for
/// a candidate of 6.15, therefore shows no first number and answers
/// `false`, where the digits that start it and the number behind the dot
/// would read as a release after 6.15.
///
/// A release candidate of a version can precede a change that the version
/// holds, and the reading holds no list of the candidates of 6.15 that
/// print the count under the lock. The sources of each candidate of 6.15
/// state patch level 0 (`SUBLEVEL = 0` in the kernel's Makefile), and a
/// build that keeps the kernel's own start of the release prints `6.15.0`
/// and behind it what its builder sets: the candidate's name, as in
/// `6.15.0-rc6` and in a distribution's `6.15.0-0.rc6`, or a text without
/// it, as in a distribution's `6.15.0-1-generic`, which a build of 6.15
/// itself can print as well. Every release that starts `6.15.0` therefore
/// answers `false`, whatever follows, a further digit included, and with
/// it 6.15 itself and a distribution's build of it that keeps patch level
/// 0: a count above zero with no slot line then reads as short, where
/// reading it as a whole, empty table would pass a table the kernel
/// listed short. Where such a kernel does print the count under the lock,
/// a ring whose record holds a count above zero and no slot line, as one
/// whose registered files are empty slots alone and whose table of
/// registered buffers holds no slot, refuses the reading while its record
/// stays so.
///
/// The gate judges the release text and nothing else; a builder who sets
/// the whole release is read by the text it prints.
///
/// A release of 6.15 of a patch level above 0 answers `false` as well
/// where its text names a candidate, at the same cost. A release names a
/// candidate where `rc` stands directly ahead of an ASCII digit anywhere
/// in its text, as in `6.15.3-rc1`, so a local version that holds those
/// letters ahead of such a digit reads as a candidate too. The sources of
/// 6.15.1 and of each later patch level hold what 6.15 holds, and the
/// text alone does not show that a build which names a candidate has such
/// sources, so the gate reads it as a candidate's at every patch level.
fn counts_under_lock(release: &str) -> bool {
    let number = |part: Option<&str>| -> Option<u32> {
        let part = part?;
        let digits = part.bytes().take_while(u8::is_ascii_digit).count();
        part[..digits].parse().ok()
    };
    let mut parts = release.split('.');
    let all_digits = |part: &&str| part.bytes().all(|byte| byte.is_ascii_digit());
    let major = number(parts.next().filter(all_digits));
    let minor = number(parts.next());
    let candidate = (release.as_bytes().windows(3))
        .any(|text| text.starts_with(b"rc") && text[2].is_ascii_digit());
    match major.zip(minor) {
        Some((6, 15)) => {
            let patched = (release.strip_prefix("6.15.")).is_some_and(|level| {
                matches!(level.as_bytes().first(), Some(b'1'..=b'9'))
                    && number(Some(level)).is_some()
            });
            !candidate && patched
        }
        Some(version) => version > (6, 15),
        None => false,
    }
}

/// `read`'s value, for a read under `task`, the procfs directory of a
/// process or thread. `None` in its place when what was read vanished: the
/// read failed with `ENOENT`, or it failed otherwise and `task` itself then
/// reports `ENOENT`, as after procfs answered `EACCES` or `ESRCH` for a
/// task released since the pass listed it.
///
/// # Errors
///
/// [`Unanswered::Unread`] for a failure while `task` is present.
fn present<T>(task: &Path, read: io::Result<T>) -> Result<Option<T>, Unanswered> {
    let vanished = |error: &io::Error| error.raw_os_error() == Some(libc::ENOENT);
    match read {
        Ok(value) => Ok(Some(value)),
        Err(error) if vanished(&error) => Ok(None),
        Err(_) if fs::metadata(task).is_err_and(|error| vanished(&error)) => Ok(None),
        Err(_) => Err(Unanswered::Unread),
    }
}

/// The names of the threads of the process whose procfs directory is
/// `process` and whose `task` directory is `task`, at one instant during
/// the call.
///
/// A link count of one task, read before any listing, names the thread
/// without one: a leader stays in its thread group until the group is
/// empty, and an exec gives the leader's ID to the thread that remains, so
/// the one task holds the process's ID.
///
/// Otherwise the directory is listed, its link count read, and the
/// directory listed again. The two listings are exact when the tasks both
/// name are [`TASK_LINKS`] fewer than that count. Each task both name is in
/// the process at the instant of the count, on the premise that no thread
/// takes the ID of another between two successive listings, and the count
/// leaves room for no other, so those tasks are the process's threads at
/// that instant. A listing that passed over a thread, a thread started
/// after the first listing, and one that exited before the second named it
/// each leave the tasks fewer than the count. The second listing then
/// stands as the first of the next pair. A file system that reports a link
/// count under [`TASK_LINKS`] for a directory, as one that reports 1 for
/// every directory does, gives no exact pair, so the call fails with
/// [`Unanswered::Threads`] for a `task` directory on it.
///
/// `None` when the directory vanished, as its process has.
///
/// # Errors
///
/// [`Unanswered::Unread`] when a read fails while `process` is
/// [`present`], and [`Unanswered::Threads`] when [`TASK_LISTINGS`]
/// listings hold no exact pair.
fn threads(process: &Path, task: &Path) -> Result<Option<BTreeSet<OsString>>, Unanswered> {
    let Some(links) = present(process, fs::metadata(task))? else {
        return Ok(None);
    };
    if holds(links.nlink(), 1) {
        let leader = process.file_name().map(OsString::from);
        return Ok(Some(leader.into_iter().collect()));
    }
    let mut counted: Option<(BTreeSet<OsString>, u64)> = None;
    for _ in 0..TASK_LISTINGS {
        let Some(listing) = present(process, fs::read_dir(task))? else {
            return Ok(None);
        };
        let mut tids = BTreeSet::new();
        for tid in listing {
            let tid = present(process, tid)?.map(|tid| tid.file_name());
            tids.extend(tid.filter(|tid| numeric(tid)));
        }
        if let Some((before, links)) = &counted
            && holds(*links, before.intersection(&tids).count())
        {
            tids.retain(|tid| before.contains(tid));
            return Ok(Some(tids));
        }
        let Some(links) = present(process, fs::metadata(task))? else {
            return Ok(None);
        };
        counted = Some((tids, links.nlink()));
    }
    Err(Unanswered::Threads)
}

/// Whether `links`, the link count of a procfs `task` directory, is that of
/// a directory with `tasks` tasks. The sum is taken in `u128`, which holds
/// a `usize` and an `nlink_t` of either width without loss.
fn holds(links: u64, tasks: usize) -> bool {
    u128::try_from(tasks).is_ok_and(|tasks| tasks + u128::from(TASK_LINKS) == u128::from(links))
}

/// Whether `name` is made only of ASCII digits, as a process or thread ID is.
fn numeric(name: &std::ffi::OsStr) -> bool {
    let name = name.as_encoded_bytes();
    !name.is_empty() && name.iter().all(u8::is_ascii_digit)
}

#[cfg(test)]
#[path = "rings_thread_listing_tests.rs"]
pub(super) mod thread_listing_tests;

#[cfg(test)]
#[path = "rings_record_tests.rs"]
mod record_tests;
