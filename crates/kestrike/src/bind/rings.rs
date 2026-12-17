//! Lists the files io_uring instances hold registered, for the in-use
//! check of a namespace a bind claims.
//!
//! A file registered with a ring stays open in the ring's registered-file
//! table after the process closes the descriptor it registered, and the ring
//! reads and writes it from there. The file then has no entry in any
//! descriptor table, so the descriptor walk does not report it. The ring
//! itself is a descriptor whose link reads [`RING`], and its `fdinfo` lists
//! the table under `UserFiles`: a count, then one line per slot, or per
//! filled slot on later kernels. The kernel prints each name raw, so
//! [`registered_files`] reads the listing without trusting any line to end
//! it.
//!
//! procfs names a registered file by the last component of the path it was
//! opened through, and through Linux 6.13 by nothing else; later kernels
//! print the whole path. The pass matches that last component on every
//! kernel, so it reports names, not nodes: a device registered through a
//! node under another name is not reported, and a file elsewhere whose name
//! is a device's is.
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

use std::collections::{BTreeSet, HashSet};
use std::ffi::{CString, OsStr, OsString};
use std::fs;
use std::io;
use std::num::NonZero;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::panic;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use super::host::Host;
use super::walk::{
    Directory, Listed, RECORDS, TASK_LINKS, Unanswered, WALKERS, closed, entry_guard,
    leader_start_tick, numbers_tasks_as_kcmp, settled, shares_leader_table, unlisted,
};

/// The text the link of a descriptor open on a ring reads as.
const RING: &str = "anon_inode:[io_uring]";
/// Reads of one ring's `fdinfo` before the pass fails. The kernel lists the
/// table only when it takes the ring's lock without waiting, so a read
/// beside a submission can print only the count.
const READS: usize = 8;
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
    /// more than the names, as [`registered_files`] states. The pass reads
    /// the kernel release from `sys/kernel/osrelease` once, for
    /// [`registered_files`]; an unreadable or unparsable release reads as
    /// one that prints the `UserFiles` count outside the ring's lock.
    ///
    /// The readers call `matches` concurrently, for each slot whose name
    /// they have not kept, and copy a name only when `matches` accepts it.
    /// Each reader keeps an accepted name once, so the pass holds at most
    /// one copy of each accepted name per reader and one in the result,
    /// beside the `fdinfo` text it reads and one slice per slot of that
    /// text.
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
    ///   each fail [`registered_files`].
    /// - [`Unanswered::Passes`] when [`PASSES`] passes over one task's table
    ///   each showed a sign of a moved ring.
    /// - [`Unanswered::Moving`] when, with `closing`, the count of entered
    ///   tasks moved across every window [`closed`] allows.
    /// - [`Unanswered::Unread`] when `proc` cannot be listed, when a `task`
    ///   or `fd` directory, a descriptor's link or a ring's `fdinfo` cannot
    ///   be read while its task is [`present`], when a round lists a
    ///   process without a start tick under an ID an earlier round of its
    ///   run listed without one, or, with `closing`, when `proc`'s `stat`
    ///   shows no count of entered tasks or the host refuses the wait
    ///   behind a closing pass.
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
            let round = |seen: &mut BTreeSet<Listed>| self.ring_round(kernel, matches, seen, names);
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
        let read = || {
            let mut reader = Reader {
                kernel,
                matches,
                names: BTreeSet::new(),
                records: vec![0u8; RECORDS],
            };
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
/// descriptor-table directory records.
struct Reader<'m, M> {
    kernel: Kernel,
    matches: &'m M,
    names: BTreeSet<String>,
    records: Vec<u8>,
}

impl<M: Fn(&str) -> bool> Reader<'_, M> {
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
    /// while one shows a sign of a move: a number that reads as vanished for
    /// the first time, or rings at other numbers than the pass before found
    /// them at. A number that vanishes again is no sign, so a process that
    /// opens and closes files at the same numbers throughout does not fail
    /// the pass.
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
    /// to `gone` each number whose link or ring `fdinfo` had vanished. Each
    /// link is read as the listing returns its name, relative to the open
    /// directory. `None` when the table itself vanished.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] for a table or a link that cannot be read
    /// while its task is [`present`], and as
    /// [`ring_names`](Self::ring_names) states for a ring's `fdinfo`. Behind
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
            // The buffer holds twice a ring's text, so a longer text
            // reads longer than a ring's and differs from it.
            let mut target = [0u8; 2 * RING.len()];
            let ring = table
                .link(name, &mut target)
                .map(|length| &target[..length] == RING.as_bytes());
            match present(task, ring) {
                Err(cause) => failed = Some(cause),
                Ok(None) => pass.moved |= gone.insert(fd.to_owned()),
                Ok(Some(false)) => {}
                Ok(Some(true)) => match self.ring_names(task, &task.join("fdinfo").join(fd)) {
                    Err(cause) => failed = Some(cause),
                    Ok(read) => {
                        if read.is_none() {
                            pass.moved |= gone.insert(fd.to_owned());
                        }
                        pass.rings.push(fd.to_owned());
                    }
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
    /// identifies the task's procfs directory. Returns `None` if the ring
    /// vanished.
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] if the file is unreadable while the task is
    /// [`present`], and [`Unanswered::Reads`] if all [`READS`] reads fail
    /// [`registered_files`].
    fn ring_names(&mut self, task: &Path, info: &Path) -> Result<Option<()>, Unanswered> {
        for _ in 0..READS {
            let Some(text) = present(task, fs::read(info))? else {
                return Ok(None);
            };
            // A name is the kernel's copy of a path component and can hold any
            // bytes.
            let text = String::from_utf8_lossy(&text);
            if let Some(files) = registered_files(&text, self.kernel.counts_under_lock) {
                for file in files {
                    if !self.names.contains(file) && (self.matches)(file) {
                        self.names.insert(file.to_owned());
                    }
                }
                return Ok(Some(()));
            }
            thread::yield_now();
        }
        Err(Unanswered::Reads)
    }
}

/// What one pass over a task's descriptor table saw.
struct Pass {
    /// The numbers whose link read as a ring's, in ascending order.
    rings: Vec<OsString>,
    /// Whether a descriptor vanished whose number no earlier pass found
    /// vanished.
    moved: bool,
}

/// The kernel facts [`Host::registered_through`] reads on entry, which every
/// [`Reader`] of its rounds shares.
#[derive(Clone, Copy)]
pub(super) struct Kernel {
    /// Whether [`numbers_tasks_as_kcmp`] holds for the host's `proc`.
    kcmp: bool,
    /// Whether the release `sys/kernel/osrelease` names prints a ring's
    /// `UserFiles` count only under the ring's lock, as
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
/// of a file with no link left, its space escaped.
const DELETED: &str = "\\040(deleted)";

/// The last path component of every slot-shaped line a ring's `fdinfo` text
/// holds after its `UserFiles` count, without the [`DELETED`] suffix of an
/// unlinked file, which the ring still holds open, or `None` when the text
/// has no
/// `UserFiles` count or may list the table short: the count is above zero,
/// no slot-shaped line follows it, and `counted_under_lock` is unset.
///
/// The kernel prints slot lines only when it takes the ring's lock without
/// waiting, and then prints every slot through Linux 6.13, an empty one as
/// `<none>`, and every filled slot by its full path from Linux 6.14. It
/// prints the slots of `UserBufs` under the same lock taken once, so one
/// slot-shaped line of either table after the count shows the file listing
/// whole. A table whose slots are all empty then shows only its count, and
/// from Linux 6.15 the kernel prints that count only under the lock, which
/// `counted_under_lock` states, so the count alone shows the listing whole.
///
/// The kernel prints a registered name raw, so a name that holds a line
/// break can supply slot-shaped lines of its own and any line that would
/// end the table. No line therefore ends the read: each slot's own line
/// starts a line of the text, and the read takes every such line to the
/// end of the text. The result is the table's names and can hold more: the
/// tail of a name after a line break, and the length of each registered
/// buffer, which the kernel lists in the same shape under `UserBufs`.
pub(super) fn registered_files(info: &str, counted_under_lock: bool) -> Option<Vec<&str>> {
    let mut lines = info.lines();
    let count: usize = lines
        .by_ref()
        .find_map(|line| line.strip_prefix("UserFiles:"))?
        .trim()
        .parse()
        .ok()?;
    let files: Vec<&str> = lines
        .filter_map(|line| {
            let (slot, file) = line.trim_start().split_once(": ")?;
            if slot.is_empty() || !slot.bytes().all(|digit| digit.is_ascii_digit()) {
                return None;
            }
            let name = file.rsplit('/').next().unwrap_or(file);
            Some(name.strip_suffix(DELETED).unwrap_or(name))
        })
        .collect();
    (count == 0 || counted_under_lock || !files.is_empty()).then_some(files)
}

/// Whether kernel `release` prints a ring's `UserFiles` count only under
/// the ring's lock. If either version number is unparseable, an empty table
/// with a nonzero `UserFiles` count is treated as a short read.
fn counts_under_lock(release: &str) -> bool {
    let number = |part: Option<&str>| -> Option<u32> {
        let part = part?;
        let digits = part.bytes().take_while(u8::is_ascii_digit).count();
        part[..digits].parse().ok()
    };
    let mut parts = release.split('.');
    let (major, minor) = (number(parts.next()), number(parts.next()));
    major.zip(minor).is_some_and(|version| version >= (6, 15))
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
mod thread_listing_tests;
