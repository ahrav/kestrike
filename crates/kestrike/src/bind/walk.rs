//! Identifies the node behind every open descriptor of every process, for
//! the in-use check of a namespace a bind claims.
//!
//! A walk opens and lists the descriptor table of each process's leader and
//! of each of its other threads, and identifies each descriptor with one
//! `statx`. If `statx` reports `ENOENT`, the walk opens the descriptor
//! number with `O_PATH` and calls `statx` on the file the open pins. Once
//! `statx` returns `ENOENT` for a pinned procfs directory, the walk reads
//! each later descriptor through that open `fd` directory with such an
//! open. A thread holds a
//! private table after
//! `unshare(CLONE_FILES)` or
//! a `clone` without `CLONE_FILES`, so the walk reads every thread's table
//! whatever the leader's holds, and reports each matching node once,
//! however many threads share its table. When `kcmp` resolves the process
//! table's IDs to the tasks it lists, a thread that `kcmp` reports sharing
//! its leader's table is read through the leader alone. The calling thread
//! lists the process table, reads the start tick of each listed process,
//! on several threads when the table is large, and queues the processes
//! for the walker threads, which start once the listing has queued them. A
//! walker reads a
//! table's first [`SHARE`] descriptors itself and queues the rest of a large
//! table in shares of that size for whichever walker is free, so one process
//! with thousands of descriptors spreads across the walkers. Each descriptor
//! is identified when a walker reads it, so the walk reports the descriptors
//! each table held while it was read.
//!
//! A process that starts after the listing passed its ID holds descriptors
//! no walker reads, and a child inherits its parent's at the fork, so a
//! parent that exits or closes a descriptor before a walker reads its table
//! would leave the descriptor unreported though some process held it
//! throughout. So the walk runs in rounds. Each round lists the process
//! table again and walks the processes no earlier round listed, and the
//! rounds end with the first round that lists no such process, which begins
//! after every earlier round's reads. The host can give a process the ID
//! of one that exited, so a listing tells processes apart by ID and the
//! clock tick the leader started in: a process under an ID an earlier
//! round listed with another start tick is one no round listed. A listing
//! reads that tick from the leader's `stat` entry whatever the leader's
//! state, so a process still shows it once it has exited and awaits its
//! parent, or once its leader has exited while its threads live. A process
//! whose tick a listing cannot read, as once the process is gone, counts
//! as one no round listed. Under an ID an earlier round listed without a
//! tick, nothing tells it from that round's process, so the listing fails
//! the walk. A descriptor that passes from parent to child by `fork` alone
//! through the rounds is then reported by them, or the walk fails, on the
//! premises this paragraph goes on to state: its holder when the rounds'
//! last listing begins was read in an earlier round, or the last listing
//! reaches it or a descendant holding the descriptor, while each child's
//! ID lies above its parent's. The kernel lists the process table in
//! ascending ID order and
//! takes each new ID from a cursor that returns to its lowest ID after its
//! highest, so a child that starts after the cursor turned back takes an
//! ID below its parent's, which a listing may have passed while the parent
//! exits before the listing reaches it. So the walk reads the last ID the
//! host gave before its first round and after each round, and a round that
//! lists no new process ends the rounds only when that ID fell across
//! neither that round nor the round before it, the two in which the last
//! listing's unread holder and its child can have started. A process table
//! that numbers tasks as another PID namespace does, or whose `loadavg`
//! cannot be read, shows no such ID, and the walk over it relies on a
//! child's ID lying above its parent's. Every walk relies on no process
//! taking, within it, the ID of one that started in its own clock tick, and
//! on no process choosing its child's ID. The host starts a task in steps:
//! it copies the parent's table for a task that will not share it, then
//! gives the task its ID, and only then enters it in the process table and
//! among its process's threads. Until that entry no listing names the
//! task, and until its ID no reading of the last ID shows it, while its
//! copy holds each descriptor the parent's table held when copied. The
//! rounds read no such copy. A task that stands between that copy and that
//! entry while a round's listing of the process table passes its ID, or
//! through a round's last listing of its process's threads, is in no
//! round, and it can hold a descriptor that the table it was copied from
//! closed before the round read that table. A process that stood so can
//! also have taken its ID before any reading of the last ID, and can
//! leave, once entered, before the next listing reaches it, with a child
//! whose ID that listing has passed. The closing passes, which the next
//! paragraph states, read the tables of such tasks, so the rounds'
//! premises here cover only the tasks the process table lists. A reading
//! of the last ID shows a
//! turn of the cursor only by standing below the reading before it, so
//! every walk also relies on a cursor that turned back between two readings
//! still standing below the earlier one at the later: a turn that carries
//! the cursor back to that reading or past it, which the IDs live tasks
//! hold shorten, reads as no turn. A walk whose every round up to
//! [`ROUNDS`] lists a new process or follows such a fall fails.
//!
//! Once the rounds have ended, the calling thread makes closing passes. A
//! pass lists the process table and walks each process no earlier listing
//! named. For every other process it lists the threads again and reads
//! each thread's table, but for a thread that `kcmp` places on the leader's
//! table while the first listed thread is one that started before the
//! walk. The pass also reads the table under the process's ID again,
//! unless the first listed thread is such a one and so is the first listed
//! thread that `kcmp` places on the leader's table, which may be that
//! same thread: a thread that no listing named may have taken that
//! ID by an exec, and the leader may have moved onto a table of its own.
//! A process the pass walks as one no earlier listing named, though an
//! earlier listing read it under another start tick or none, takes that
//! read too, behind the comparisons of its threads.
//! The host counts each task, a thread
//! included, as it enters the task in the process table, and `stat`
//! reports the count. The walk reads the count before a pass and again
//! [`ENTRY`] after the pass's last read, and ends with the first pass
//! whose two counts are equal, a quiet window. A pass starts no thread,
//! since each start
//! would move the count. Between equal counts the host entered no task, so
//! every task the process table holds at the later count was in it when
//! the pass began, and the pass listed it. A
//! task the host has yet to count then had its table copied after the
//! pass's last read, from the table of a task the pass listed, on the
//! premise every walk relies on here: the host enters a task in the
//! process table, and among its process's threads, and counts it, within
//! [`ENTRY`] of copying a table for it. So a descriptor that reaches a
//! table only as the host copies that table from another for a new task,
//! by `fork` or `clone`, and that some table holds from before the walk
//! until it ends, sits in a table the walk read while the descriptor was
//! there, whatever order the host gave its IDs in. A task that stands
//! between the copy of its table and its entry for longer than [`ENTRY`]
//! is read by no pass while it stands so, and the walk answers without a
//! descriptor held only in its copy. Between the two the host copies the
//! parent's address space for a task that will not share it, so the child
//! of a fork by a process with several gigabytes of memory in base pages
//! stands so: on one measured host, Linux 6.18 on aarch64, the fork of a
//! process with about 4 GiB entered its child 95 to 98 ms after the call,
//! and that of one with 8 GiB 147 to 183 ms after it. A task whose parent
//! waits for memory, or is kept off its processor, inside that call stands
//! so as well. The task that makes the copy is inside its fork until the
//! entry, so only another task on the table the copy was taken from can
//! close a descriptor there meanwhile: this limit bears on a descriptor
//! that a thread closes while another thread of its table forks. A
//! process table whose `stat` shows no count fails the walk, and so does a
//! host that enters a task in each of [`CLOSINGS`] windows in a row, a
//! window being one pass with the wait and the count behind it. A walk
//! whose walker failed has no answer whatever the count does: it ends
//! behind the round or the closing pass in which the walker failed, ahead
//! of any further round and of that pass's wait.
//!
//! A task that calls `unshare(CLONE_FILES)` moves onto a copy of its table,
//! and every other task on that table keeps it. The host takes the copy,
//! which holds each descriptor the table held then, before it installs it,
//! and the call enters no task, so no count shows it. A thread that moves
//! so compares as apart from its leader from then on, and the walk reads
//! its table. A leader that moves so brings the copy under the process's ID
//! while its other threads live, so a thread that started before the walk
//! then shows that no exec replaced the leader, and not which table the
//! process's ID names. Two tasks that both started before the walk and
//! share a table have shared it since before the walk: an `unshare` and an
//! exec each give their caller a table that no task alive then joins. So
//! the recheck of a closing pass reads the table under the process's ID
//! again unless the first listed thread started before the walk and, when
//! the pass compared the threads, `kcmp` placed that thread on the
//! leader's table, or placed there first a later listed thread that
//! started before the walk too, and over a process table whose IDs `kcmp`
//! does not resolve it reads that table again for every process. A round
//! makes no such read: it is left to the closing passes, which every walk
//! ahead of a driver move makes behind its rounds. A copy that a task
//! installs behind the read or the comparison that a round or a closing
//! pass makes of that task is met by those of the next closing pass,
//! whenever the host took the copy. The last closing pass has none behind
//! it. So every walk relies on no task installing a copy of its table
//! behind the last read or comparison the walk makes of that task: the
//! walk reads no copy installed so, and answers without a descriptor that
//! such a copy alone holds, which is one the table copied closed before
//! the walk first read it. For a leader whose first listed thread started
//! before the walk, the comparison the premise names is that of the first
//! listed thread `kcmp` placed on the leader's table: a pass compares the
//! threads in listing order and its recheck asks that thread alone, so a
//! copy the leader installs between that comparison and a later thread's,
//! in the last closing pass, is read by no pass either.
//!
//! An answer that lacks a node, from a walk that makes closing passes,
//! therefore shows this and no more. Every table of every task the host
//! had counted when the last pass began lacked the node when the walk read
//! it, or was the table of a thread that the walk compared with a table
//! it read, and the host counted no task from before that pass until
//! [`ENTRY`] after its last read. Three uses stand outside that. One is a descriptor held only
//! in a copy the host took for a new task that it counts later than
//! [`ENTRY`] after the copy. One is a descriptor held only in a copy that
//! a task's `unshare` installs behind the walk's last read or comparison
//! of that task, however short the call: the wait is no guard for it,
//! since no read follows the wait. One is a descriptor that a table takes
//! behind the walk's read of it in any other way: by a plain open, which
//! the kernel grants beside the exclusive claim that the check ends with,
//! or from another process that passes it. No read follows it. A bind
//! that moves the controller past such a use writes the controller's
//! address to the kernel driver's `unbind` file, and the kernel removes
//! the namespace's block device under the descriptor: the process keeps a
//! descriptor on a device that is gone, its later reads and writes through
//! it fail or return nothing, and nothing it writes reaches the volume,
//! which the owner of the controller on `vfio-pci` then holds alone. A
//! walk without closing passes, as a bind's early check makes it, shows
//! less: the tables of the tasks its listings named lacked the node when
//! the walk read them.
//!
//! A process's other threads are compared with its leader only once every
//! share of the leader's table is read, so a thread that leaves the table
//! afterward holds only descriptors the walk read there or opened later.
//! A non-leader thread that execs takes over the process's ID with its own
//! table once every other thread has exited. The walk skips a thread of the
//! first `task` listing by `kcmp` only when the first listed thread started
//! before the walk and is still present after the comparisons; otherwise it
//! reads every thread's table. The host can give a listed thread's ID,
//! once that thread is gone, to a thread started later, and a comparison
//! under that ID then says nothing of the table the listed thread used,
//! which a thread it started may still hold. A thread can also join its
//! process behind that listing, on a copy of the leader's table that the
//! host took before the walk read the table. The host gives a thread its
//! ID before the thread counts among its process's threads, so a last ID
//! that stands, after the comparisons, where it stood before the walk read
//! the leader's table rules out the first and not the second. So the
//! comparisons never stand alone: the walk lists the process's threads
//! again, as below, whatever the comparisons and the last ID given show.
//! A thread that joins behind the last listing a round makes of its
//! process's threads is read by a closing pass, which lists the threads of
//! every process again. Once every queued table of the process's
//! threads is read, the walk checks that first thread again, and reads the
//! table under the process's ID when the thread is gone or the process
//! showed none, since an exec may have replaced the leader whose table it
//! read. In a closing pass it reads that table once more too where the
//! comparisons placed that first thread on another table than the
//! leader's and the first listed thread they placed on the leader's is
//! not one from before the walk, since the leader may have moved onto a
//! table of its own. A
//! thread can start once the leader's table is read, on a table of its
//! own, and exec before the walk lists the process's threads, which
//! leaves one thread as before. The host gives a thread its ID before the
//! thread counts among its process's threads, so neither a thread count
//! nor a reading of the last ID given, taken before the leader's table is
//! read, rules such a thread out: a process without a witness thread is
//! read again under its ID whatever the two show. Until the cursor
//! returns to an earlier reading, a later reading equal to it rules out an
//! ID given between the two. Starts that cycle the cursor back to that
//! reading produce equal readings, and the IDs live tasks hold shorten the
//! cycle. The recheck relies on fewer starts between two readings than one
//! cycle takes to tell a listed thread from a later one. A walker reads
//! each table the recheck reads whole, without queuing shares of it, and
//! only then lists the process's threads again and reads the table of each
//! thread the earlier listings lacked, telling a thread under a departed
//! thread's ID apart by the clock tick it started in, until a listing names
//! no new thread:
//! a thread that starts another on its private table and exits before the
//! walk reads that table leaves it to a thread the first listing could not
//! name. When `kcmp` resolves the process table's IDs, the recheck compares
//! each such thread's table with the leader's and skips the read of a thread
//! that shares it, while a thread that started before the walk, or one
//! listed before the walk last read the table under the process's ID, is
//! still present after the comparisons. An exec ends every other thread
//! before it swaps the table under that ID, so that thread shows the
//! comparisons were with the leader whose table the walk has read, and the
//! reads of that table cover the threads that share it. A leader that has
//! moved onto a table of its own between that read and the comparisons is
//! met by the comparisons of the next closing pass. The recheck reads the
//! table of every other such thread. A process that keeps starting threads
//! through sixteen listings fails the walk.
//! Each thread found with a private table is queued for any walker. A share
//! of a multithreaded process's leader table is read through the `fd`
//! directory of one of its threads, which spreads the kernel's per-task
//! locks across the walkers, and kept only when `kcmp` then shows that
//! thread still uses the leader's table and the thread under that ID started
//! before the walk, so it is the thread whose directory was read; otherwise
//! the share is read through the leader.
//!
//! The kernel returns a `task` directory's listing over several reads and
//! resumes by count once a thread it stood on has exited, so a listing that
//! threads exit during can pass over a thread that stays. The walk keeps a
//! listing only when it names as many tasks as the directory's link count
//! reports both before and after it, lists the directory again otherwise,
//! and fails when no listing of a process agrees. A listing that as many
//! threads start during as exit can still agree and lack a thread.
//!
//! A descriptor is identified by the file its link resolves to, so every
//! name a process opened a device through identifies the same device. A
//! process or descriptor that vanishes during the walk reports `ENOENT` and
//! is skipped; any other failure to read a table or a descriptor fails the
//! walk. The stat of a process's `task` directory that precedes the read
//! of its leader's table can answer `ESRCH` for a process released during
//! the lookup, and the walk takes such an error as a vanished process only
//! when the process's directory then reports `ENOENT`. No other read under
//! a process's directory makes that second stat, so a read that fails the
//! walk on an error other than `ENOENT` fails it on such an error too.
//! Among those reads are the stats, the open and the listing of its `task`
//! directory when the walk lists its threads to queue their tables or to
//! recheck the process, and the open of the table under its ID.
//!
//! `statx` through a table reports `ENOENT` both for a number that holds no
//! descriptor and for a descriptor whose file's filesystem refuses its
//! attributes with that error. procfs refuses those of the `fd` directory
//! of a process that exited, and an open descriptor keeps that directory
//! after its process exits. A read that reports `ENOENT` therefore opens
//! the number with `O_PATH`. That open reports `ENOENT` while the number
//! holds no descriptor. A successful `O_PATH` open pins the descriptor's
//! file at the VFS layer. If `statx` succeeds on the pinned file, the read
//! reports that the descriptor vanished. If `statx` reports `ENOENT` on
//! the pinned file, the read checks that the file is a directory on
//! procfs: `fstatfs` reports the procfs type, and `.` resolves relative to
//! the pinned file, which the kernel allows only for a directory the
//! walker may search. Any other refusal fails the walk. The `ENOENT` that
//! led to that directory
//! can also come from a number that was empty at the first `statx` and took
//! the directory before the open, so the read reports the descriptor
//! vanished and marks the open `fd` directory it read through. Every later
//! read through that open directory opens the number with `O_PATH` first
//! and identifies the file that open pins, so the read observes its number
//! once: an empty number reports `ENOENT`, and the directory reads as a
//! present descriptor that is no device. Each other open of a table's `fd`
//! directory starts unmarked. Both files and directories of a `/proc/sys`
//! table the kernel unregistered, as after its network interface is
//! deleted, report `ENOENT` to `statx`. Resolving `.` returns `ENOTDIR`
//! for the file and `ENOENT` for the directory, so a descriptor on either
//! fails the walk while it stays open.
//!
//! A process can move a descriptor to a number the listing of its table did
//! not return, as `dup2` and a `close` of the old number do, or onto a
//! number that is open and already read, as `dup2` onto an open number
//! does. An `open` can then reuse the old number, so the read of that number
//! finds another file and nothing vanished. A table is therefore listed
//! again once every descriptor of its first listing is read, by the walker
//! that listed it or by the walkers of its queued shares, and every number
//! that listing returns is read again, read before or not. Whichever of
//! those reads ends last lists the table, so the listing and its reads
//! follow every read of the first listing. A descriptor that one such move
//! renumbers while its table is read was read at its old number before the
//! move, or sits at its new number for the whole second reading, and is
//! therefore reported. Each later listing reads the numbers no earlier one
//! returned, until a listing returns none, and a descriptor that vanishes
//! in the second reading or later makes the next listing read every number
//! again. A table that still returns unread numbers after [`RELISTS`]
//! listings fails the walk.
//!
//! The walkers are threads of the calling process, and each opens and
//! closes descriptors in that process's own table, at the numbers it frees,
//! for as long as it runs. A walker that read that table beside them would
//! find descriptors vanished in reading after reading. So a listing leaves
//! the calling process out of the walkers' queue, and the calling thread
//! walks it alone once the round's walkers have finished. A thread of it
//! that `kcmp` places on its leader's table, as each walker is, is read
//! through the leader whatever thread is listed first, and the process
//! takes no recheck. No pass therefore reads a table the leader of the
//! calling process installs, by `unshare(CLONE_FILES)`, behind the walk's
//! one read of the table under that process's ID: a walk over a table that
//! names the calling process relies on that leader installing none while
//! the walk runs. The calling thread lists the process table, waits for the
//! walkers and makes the closing passes itself, so a walk called on the
//! leader's thread keeps the leader from such a call. A process table that
//! numbers tasks as another PID namespace does names no calling process: a
//! process it lists under the calling process's number is another one,
//! which the walk reads as any other.
//!
//! A procfs mounted with `hidepid` lists no process its reader may not
//! trace and reports `ENOENT` for that process's entries, as for a process
//! that exited. A reader with `CAP_SYS_PTRACE` in the initial user
//! namespace may trace every process; a capability held in a child user
//! namespace confers no access to a process of an ancestor namespace that
//! holds capabilities there. The kernel keeps capabilities per thread, and
//! the thread that calls the walk lists the process table and starts the
//! threads that read start ticks and the walkers, which take its
//! credentials, so a walk called from a thread without that capability, or
//! by a process in another user namespace, fails, whatever the process's
//! other threads hold.

use std::collections::{BTreeSet, HashSet};
use std::ffi::{CStr, CString, c_int};
use std::fs;
use std::io;
use std::mem::{self, MaybeUninit};
use std::num::NonZero;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
#[cfg(not(all(test, loom)))]
use std::sync::Mutex;
#[cfg(not(all(test, loom)))]
use std::sync::OnceLock;
use std::sync::atomic::Ordering;
#[cfg(not(all(test, loom)))]
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::thread;
#[cfg(not(all(test, loom)))]
use std::thread::yield_now;
use std::time::Duration;

#[cfg(all(test, loom))]
use loom::sync::Mutex;
#[cfg(all(test, loom))]
use walk_model::{Flag as AtomicBool, Once as OnceLock, Word as AtomicUsize, idle as yield_now};

use super::host::{Host, STATUS_BYTES};
use super::joined_threads::joined;
use super::tool::{Word, raw};

#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod closing_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod early_id_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod exec_window_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod fd_move_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod id_order_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod late_join_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod leader_unshare_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod listing_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod refused_attributes_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod reused_id_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod task_change_tests;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod task_stat_tests;
#[cfg(all(test, loom))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod walk_model;
#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod walk_tests;

#[cfg(all(test, not(loom)))]
#[unit_test_attribute::left_out_of(failover_unit, storage_unit, sim_worker)]
mod tests;

/// The count of work not yet finished: [`AtomicUsize`] in a walk.
trait Count: Default + Sync {
    fn load(&self, order: Ordering) -> usize;
    fn fetch_add(&self, value: usize, order: Ordering) -> usize;
    fn fetch_sub(&self, value: usize, order: Ordering) -> usize;
}

impl Count for AtomicUsize {
    #[inline(always)]
    fn load(&self, order: Ordering) -> usize {
        Self::load(self, order)
    }

    #[inline(always)]
    fn fetch_add(&self, value: usize, order: Ordering) -> usize {
        Self::fetch_add(self, value, order)
    }

    #[inline(always)]
    fn fetch_sub(&self, value: usize, order: Ordering) -> usize {
        Self::fetch_sub(self, value, order)
    }
}

/// What a walk reads from the process table: each path is relative to its
/// root.
trait Os: Sync {
    /// An open directory: the process table, a descriptor table or a
    /// `task` directory.
    type Table: Send + Sync;
    /// The size and link count of `path`.
    fn status(&self, path: &CStr) -> io::Result<Status>;
    fn open(&self, path: &CStr) -> io::Result<Self::Table>;
    /// Calls `visit` with each entry name of `table` but `.` and `..`, with
    /// `records` as the read buffer.
    fn entries(
        &self,
        table: &Self::Table,
        records: &mut [u8],
        visit: impl FnMut(&CStr),
    ) -> io::Result<()>;
    /// The node descriptor `name` of `table` refers to.
    /// `Ok(None)` identifies a non-device file. [`Procfs`] returns
    /// `ENOENT` when `name` holds no descriptor, and when `statx` through
    /// `table` returns `ENOENT` and [`Node::pinned`] then returns `Ok`.
    fn node(&self, table: &Self::Table, name: &CStr) -> io::Result<Option<Node>>;
    /// Whether thread `tid` of `pid` uses its leader's descriptor table.
    fn shares_leader_table(&self, pid: u32, tid: u32) -> bool;
    /// The clock tick since boot thread `tid` of `pid` started in, while it
    /// is present.
    fn started(&self, pid: u32, tid: u32) -> Option<u64>;
    /// The clock tick since boot the leader of `pid` started in, while the
    /// process table holds the process, whatever the leader's state. A
    /// table whose tasks leave it when they exit reads the tick as
    /// [`Os::started`] does.
    fn leader_started(&self, pid: u32) -> Option<u64> {
        self.started(pid, pid)
    }
    /// The ID the host gave the task it started last, when the process
    /// table shows it and every task the table lists takes its ID from the
    /// same sequence. A thread that starts in any listed process changes
    /// it, unless a process with the privilege to set the sequence sets it
    /// back. Later starts can cycle the sequence back to that ID.
    fn last_task(&self) -> Option<u32>;
    /// The ID the process table lists the calling process under, when the
    /// table numbers tasks as the calling process's PID namespace does.
    fn own_process(&self) -> Option<u32> {
        None
    }
}

/// The size and link count `stat` reports for a path.
#[derive(Debug, Clone, Copy)]
struct Status {
    size: libc::off_t,
    links: libc::nlink_t,
}

/// The process table procfs mounts at `proc`, open as `root`.
struct Procfs<'p> {
    root: Directory,
    proc: &'p Path,
    /// Whether `proc` numbers tasks as this process's PID namespace does.
    /// `loadavg` reports the last ID of the reader's namespace, which every
    /// task `proc` lists then takes an ID from.
    own: bool,
}

impl Os for Procfs<'_> {
    type Table = ProcfsTable;

    fn status(&self, path: &CStr) -> io::Result<Status> {
        let stat = self.root.stat_of(path)?;
        Ok(Status {
            size: stat.st_size,
            links: stat.st_nlink,
        })
    }

    fn open(&self, path: &CStr) -> io::Result<ProcfsTable> {
        Ok(ProcfsTable {
            directory: Directory::open(self.root.as_raw_fd(), path)?,
            pins: AtomicBool::new(false),
        })
    }

    fn entries(
        &self,
        table: &ProcfsTable,
        records: &mut [u8],
        visit: impl FnMut(&CStr),
    ) -> io::Result<()> {
        table.directory.entries(records, visit)
    }

    fn node(&self, table: &ProcfsTable, name: &CStr) -> io::Result<Option<Node>> {
        Node::held(table, name)
    }

    fn shares_leader_table(&self, pid: u32, tid: u32) -> bool {
        shares_leader_table(pid, tid)
    }

    fn started(&self, pid: u32, tid: u32) -> Option<u64> {
        start_ticks(&task_stat(self.proc, pid, tid)?)
    }

    fn leader_started(&self, pid: u32) -> Option<u64> {
        leader_start_tick(self.proc, pid)
    }

    fn last_task(&self) -> Option<u32> {
        if !self.own {
            return None;
        }
        Host::read(&self.proc.join("loadavg")).and_then(|loadavg| last_task(&loadavg))
    }

    fn own_process(&self) -> Option<u32> {
        self.own.then(std::process::id)
    }
}

/// A directory [`Procfs`] opened: the process table, a descriptor table or
/// a `task` directory.
struct ProcfsTable {
    directory: Directory,
    /// [`Node::pinned`] sets `pins` when it verifies that a pinned file
    /// whose `statx` returned `ENOENT` is a procfs directory.
    /// [`Node::held`] then opens each number of this table before it
    /// identifies the file. A walker that reads `pins` as `false` calls
    /// `statx` through the table first. If that `statx` returns `ENOENT`,
    /// `held` returns that error when `pinned` succeeds and `pinned`'s
    /// error when it fails.
    pins: AtomicBool,
}

impl AsRawFd for ProcfsTable {
    fn as_raw_fd(&self) -> c_int {
        self.directory.as_raw_fd()
    }
}

/// Walker threads, fewer on a host with less parallelism.
pub(super) const WALKERS: usize = 32;
/// Descriptors of one table a walker reads before sharing the rest.
const SHARE: usize = 128;
/// Listings of one table, after its first, that may each leave a
/// descriptor to read before the walk fails. The first of them, and each
/// that follows a read that found a descriptor vanished, reads every number
/// it returns; any other reads the numbers no listing since the last such
/// full reading returned.
const RELISTS: usize = 16;
/// Bytes of directory records read per `getdents64` call from a descriptor table.
pub(super) const RECORDS: usize = 32 * 1024;
/// Bytes of process table records read per `getdents64` call, about 150
/// processes.
const LISTING: usize = 4 * 1024;
/// Listings of one process's threads the recheck makes while each names a
/// thread the ones before lacked, before the walk fails.
const THREAD_RELISTS: usize = 16;
/// Processes queued per lock of the process queue.
const BATCH: usize = 128;
/// Listed IDs per thread that reads their start ticks.
const PER_READER: usize = 16;
/// Listings of the process table one walk makes before it fails: each but
/// the last found a process no earlier one listed.
const ROUNDS: usize = 16;
/// Waited windows one walk, or one ring pass, spends on its closing passes
/// before it fails. A window is one closing pass, the wait of [`ENTRY`]
/// behind it and the count of entered tasks behind that. The reading ends
/// with the first window whose count equals the count before it, and fails
/// once this many windows in a row each showed a moved count. The bound
/// counts windows and reads no clock: the waits of 300 windows are 30 s,
/// and the passes' own time comes on top.
pub(super) const CLOSINGS: usize = 300;
/// The wait between a closing pass's last read and the count of entered
/// tasks that follows it. Every walk and every ring pass relies on the host
/// entering a task in the process table, and among its process's threads,
/// and counting it, within this span of copying a descriptor table for it.
pub(super) const ENTRY: Duration = Duration::from_millis(100);
/// A test creates [`PLANTED_ENTRY`] in its fixture's `proc` directory to
/// enable the closing pass's [`ENTRY`] wait.
#[cfg(test)]
pub(super) const PLANTED_ENTRY: &str = ".entry-wait";
/// Interrupts in a row, each of which leaves a wait no less than the span
/// it asked for, at which [`slept`] gives the wait up. The kernel reports
/// what a sleep's timer had left on its clock, so a signal that ends a
/// call before that clock has stepped leaves the span asked for, and a
/// short run of such answers can be the kernel's own. A longer run is a
/// span that does not fall, as a policy that answers each call with an
/// interrupt and writes the span back gives it: sleeping on through it
/// would hold a closing reading, behind the bind's published record, for
/// as long as the answer repeats.
pub(super) const STALLS: usize = 8;
/// Offsets of the record length and name in a `linux_dirent64` record.
const RECORD_LENGTH: usize = std::mem::offset_of!(libc::dirent64, d_reclen);
const RECORD_NAME: usize = std::mem::offset_of!(libc::dirent64, d_name);
/// Links of a procfs `task` directory beyond one per thread.
pub(super) const TASK_LINKS: libc::nlink_t = 2;
/// Listings of one `task` directory a walk makes before it fails for want
/// of one that agrees with the directory's link count.
const LISTINGS: usize = 64;
/// The `kcmp` type that compares two tasks' descriptor tables, from `linux/kcmp.h`.
const KCMP_FILES: c_int = 2;
/// The bit of `CAP_SYS_PTRACE` in a capability set, from `linux/capability.h`.
const CAP_SYS_PTRACE: u32 = 19;

/// Why a descriptor walk, or a ring pass, has no answer. The in-use check
/// prints one label for each cause of each reading, and a cause a reading
/// cannot give prints as that reading's [`Unread`](Self::Unread).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unanswered {
    /// The count of entered tasks moved across each of the [`CLOSINGS`]
    /// windows [`closed`] waits.
    Moving,
    /// Each of the [`ROUNDS`] listings of the process table [`settled`]
    /// allows found a process no earlier one listed or, in a walk,
    /// followed within two rounds a fall of the last task ID.
    Listing,
    /// The listings of one process's threads reached their bound. A walk:
    /// none of [`LISTINGS`] listings agreed with the thread count, or each
    /// of [`THREAD_RELISTS`] listings of a recheck named a new thread. A
    /// ring pass: its listings held no exact pair.
    Threads,
    /// Each of [`RELISTS`] listings of one descriptor table returned a
    /// number the walk had yet to read.
    Descriptors,
    /// Each read a ring pass allows of one ring's `fdinfo` showed no whole
    /// listing of the ring's table: no count, in a record that is empty or
    /// ends at a line's end, or a count above zero with no slot line where
    /// the kernel's release reads as one that prints the count outside the
    /// ring's lock.
    Reads,
    /// Each pass a ring pass allows over one task's descriptor table showed
    /// a sign of a moved ring.
    Passes,
    /// The thread that called the walk shows no `CAP_SYS_PTRACE` in its
    /// effective set, or this process shows no place in the initial user
    /// namespace: it lacks either, or the file that states it is
    /// unreadable or malformed.
    Capability,
    /// A walker thread could not start, or panicked.
    Walker,
    /// Any other read failed or returned malformed data, the count of
    /// entered tasks among them, a listing found a process without a
    /// start tick under an ID an earlier listing found without one, a
    /// ring's record held a slot that the kernel prints as a root, `/` or
    /// `/\040(deleted)` and no more, which shows no name, or the
    /// wait behind a closing pass failed, as [`slept`] states: the host
    /// refused it, or interrupted it to its bound with no fall of the span
    /// left.
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Node {
    /// A block or character device node by its device number, so every
    /// node for one device is the same `Node`.
    Device { block: bool, major: u32, minor: u32 },
    /// Any other file by its filesystem and inode.
    File { major: u32, minor: u32, inode: u64 },
}

impl Node {
    /// Identifies `path`, relative to the directory `at` unless absolute,
    /// following symbolic links, including a descriptor's link in procfs.
    /// `Ok(None)` when the file is no device and its filesystem withholds
    /// its inode from this process.
    ///
    /// # Errors
    ///
    /// The `statx` error, or [`Node::of`]'s when the file's filesystem
    /// withholds its type.
    fn at(at: RawFd, path: &CStr) -> io::Result<Option<Self>> {
        Self::at_with(at, path, 0)
    }

    /// Identifies `path` as [`at`](Self::at) does, with `flags` added to
    /// the `statx` flags. With `AT_EMPTY_PATH` in `flags` and an empty
    /// `path`, `at_with` identifies the open file `at` itself.
    ///
    /// # Errors
    ///
    /// As [`at`](Self::at).
    fn at_with(at: RawFd, path: &CStr, flags: c_int) -> io::Result<Option<Self>> {
        let mut found = MaybeUninit::<libc::statx>::uninit();
        // With an empty request mask, a filesystem that withholds attributes
        // from this process answers with their bits clear in `stx_mask`.
        // `AT_STATX_DONT_SYNC` asks a network filesystem for its cached
        // attributes.
        // SAFETY: `path` is NUL-terminated and `found` is writable for one `statx` record.
        let result = unsafe {
            libc::statx(
                at,
                path.as_ptr(),
                flags | libc::AT_STATX_DONT_SYNC | libc::AT_NO_AUTOMOUNT,
                0,
                found.as_mut_ptr(),
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a zero result means the kernel filled the whole record.
        Self::of(&unsafe { found.assume_init() })
    }

    /// Identifies the file that descriptor `name` of the descriptor table
    /// `table` refers to, as [`at`](Self::at) does. `statx` through the
    /// table answers `ENOENT` both for a number that holds no descriptor
    /// and for a descriptor whose file's `statx` returns `ENOENT`, as an
    /// exited process's `fd` directory does. After `statx` returns
    /// `ENOENT`, `held` calls [`pinned`](Self::pinned). An `Ok` result of
    /// `pinned` preserves the `ENOENT`: at the `statx` the number was empty
    /// or held a file the `statx` cannot tell from an empty number. An
    /// `Err` result supplies the returned error. While `table`'s `pins` is
    /// set, `held` returns what `pinned` reads for every number.
    ///
    /// # Errors
    ///
    /// `held` propagates errors from [`pinned`](Self::pinned), and every
    /// error from [`at`](Self::at) but `ENOENT`.
    fn held(table: &ProcfsTable, name: &CStr) -> io::Result<Option<Self>> {
        if table.pins.load(Ordering::Acquire) {
            return Self::pinned(table, name);
        }
        match Self::at(table.as_raw_fd(), name) {
            Err(absent) if absent.raw_os_error() == Some(libc::ENOENT) => {
                Self::pinned(table, name).and(Err(absent))
            }
            identified => identified,
        }
    }

    /// Opens descriptor `name` of the descriptor table `table` with
    /// `O_PATH` and identifies the opened file. The open succeeds only
    /// while the number holds a descriptor, and it opens the file the
    /// number holds at that instant. `pinned` returns `Ok(None)` and sets
    /// `table`'s `pins` when the opened file's `statx` returns `ENOENT`
    /// and [`procfs_directory`] returns `true` for the file.
    ///
    /// # Errors
    ///
    /// - `ENOENT` when the `O_PATH` open reports it.
    /// - `Unsupported` when the opened file answers `statx` with `ENOENT`
    ///   and [`procfs_directory`] returns `false` for it: the file could
    ///   be a device.
    /// - Any other error of the open or of [`at_with`](Self::at_with) on
    ///   the opened file.
    #[cold]
    fn pinned(table: &ProcfsTable, name: &CStr) -> io::Result<Option<Self>> {
        // SAFETY: `name` is NUL-terminated and `table` is an open directory.
        let pinned = unsafe {
            libc::openat(
                table.as_raw_fd(),
                name.as_ptr(),
                libc::O_PATH | libc::O_CLOEXEC,
            )
        };
        if pinned < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a nonnegative result is a descriptor this process now owns.
        let pinned = unsafe { OwnedFd::from_raw_fd(pinned) };
        match Self::at_with(pinned.as_raw_fd(), c"", libc::AT_EMPTY_PATH) {
            Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {
                if !procfs_directory(&pinned) {
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "the file's filesystem refused its attributes",
                    ));
                }
                table.pins.store(true, Ordering::Release);
                Ok(None)
            }
            identified => identified,
        }
    }

    /// The node the `statx` record `found` identifies. `Ok(None)` when the
    /// record states a non-device file's type and withholds its inode: the
    /// file is known to be no device.
    ///
    /// # Errors
    ///
    /// `Unsupported` when the record withholds the file's type. The file
    /// may then be any device, so a walk that reads it fails.
    fn of(found: &libc::statx) -> io::Result<Option<Self>> {
        if found.stx_mask & libc::STATX_TYPE == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "statx withheld the file's type",
            ));
        }
        let kind = libc::mode_t::from(found.stx_mode) & libc::S_IFMT;
        Ok(if kind == libc::S_IFBLK || kind == libc::S_IFCHR {
            Some(Self::Device {
                block: kind == libc::S_IFBLK,
                major: found.stx_rdev_major,
                minor: found.stx_rdev_minor,
            })
        } else {
            (found.stx_mask & libc::STATX_INO != 0).then_some(Self::File {
                major: found.stx_dev_major,
                minor: found.stx_dev_minor,
                inode: found.stx_ino,
            })
        })
    }
}

/// Returns `true` when `fstatfs` reports the procfs type for `file` and
/// `.` opens relative to `file`, which the kernel permits for a directory
/// the caller may search. 9P2000.L reports the type its server sends, so a
/// device node can report the procfs type. Resolving `.` relative to
/// `file` checks that the kernel treats the open file as a directory,
/// independently of the filesystem type the server reports.
fn procfs_directory(file: &OwnedFd) -> bool {
    let mut found = MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `file` is open and `found` is writable for one `statfs` record.
    let result = unsafe { libc::fstatfs(file.as_raw_fd(), found.as_mut_ptr()) };
    // SAFETY: every `statfs` field accepts every integer bit pattern. Zeroing initializes every
    // field, and `f_type` stays `0` until `fstatfs` overwrites it.
    if result != 0 || unsafe { found.assume_init() }.f_type != libc::PROC_SUPER_MAGIC {
        return false;
    }
    // SAFETY: the path is NUL-terminated and `file` is open.
    let directory = unsafe {
        libc::openat(
            file.as_raw_fd(),
            c".".as_ptr(),
            libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if directory < 0 {
        return false;
    }
    // SAFETY: a nonnegative result is a descriptor this process now owns.
    drop(unsafe { OwnedFd::from_raw_fd(directory) });
    true
}

impl Host {
    /// The node `path` refers to, or `None` when it cannot be identified.
    pub(crate) fn node(path: &Path) -> Option<Node> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        Node::at(libc::AT_FDCWD, &path).ok().flatten()
    }

    /// Every node that `matches` and that some open descriptor refers to,
    /// once each, in ascending order.
    ///
    /// Each numeric entry of `proc` is one process. The walkers call
    /// `matches` concurrently. The walk reads the table of each process's
    /// leader and of each of its other threads, so it finds a descriptor held
    /// only in a thread's private table, as after `unshare(CLONE_FILES)`, or
    /// held by the threads of a process whose leader exited. A thread that
    /// `kcmp` reports sharing its leader's table is read through the leader
    /// alone when `proc` numbers tasks as this process's PID namespace does.
    ///
    /// The walk reads the tables of the tasks `proc` lists. A task the host
    /// is still starting holds a copy of its parent's table before any
    /// listing names it. So once the walk's rounds have ended, the calling
    /// thread makes closing passes: each lists `proc` and every process's
    /// threads again and reads the table of each task that no earlier
    /// listing named, and the walk answers only once the count of entered
    /// tasks that `proc`'s `stat` reports stood from before a pass until
    /// [`ENTRY`] after it. Such a walk therefore lasts longer than
    /// [`ENTRY`]. A node open only in the copy of a table that the host
    /// took for a task can still be missing from the answer when the host
    /// enters or counts that task later than [`ENTRY`] after the copy, and
    /// the table it was copied from closed the node before the walk read
    /// that table. So can a node open only in the copy the host took for a
    /// task's `unshare`, when the task installs that copy behind the walk's
    /// last read or comparison of it and the table copied closed the node
    /// before the walk first read it. The module documentation states both
    /// premises.
    ///
    /// Without `closing` the walk ends with its rounds and makes no closing
    /// pass: its answer holds the nodes of the tables `proc` listed, and can
    /// lack one held only in the copy of a table whose task the host had
    /// yet to enter.
    ///
    /// Each round joins the walkers it started, so every walker thread has
    /// exited before the calling thread reads on behind the round, and
    /// before the walk returns.
    ///
    /// # Errors
    ///
    /// Where a walker failed, the walk returns the cause the walkers'
    /// shared result took first, the cause of the first walker to record
    /// a failure there, whatever its rounds or its closing passes return.
    /// It returns that cause behind the round or the closing pass in which
    /// the walker failed: it makes no further round, and behind a closing
    /// pass it returns ahead of that pass's wait and waits for no window.
    ///
    /// - [`Unanswered::Capability`] when the calling thread lacks
    ///   `CAP_SYS_PTRACE` or this process runs outside the initial user
    ///   namespace, so `proc` may hide processes from it and the walkers it
    ///   starts, or when `proc` does not show either: its `self/ns/user`
    ///   cannot be read, or its `thread-self/status` cannot be read or
    ///   holds no well-formed `CapEff` line.
    /// - [`Unanswered::Listing`] when each of [`ROUNDS`] listings finds a
    ///   process no earlier one listed or follows, within two rounds, a
    ///   fall of the last task ID `proc` reports.
    /// - [`Unanswered::Threads`] when none of [`LISTINGS`] listings of a
    ///   process's threads agrees with its thread count, or each of
    ///   [`THREAD_RELISTS`] listings a recheck makes of them names a new
    ///   thread.
    /// - [`Unanswered::Descriptors`] when a table keeps returning unread
    ///   descriptor numbers through [`RELISTS`] listings.
    /// - [`Unanswered::Walker`] when a walker thread fails to spawn or a
    ///   walker panics.
    /// - [`Unanswered::Moving`] when, with `closing`, the count of entered
    ///   tasks moved across each of [`CLOSINGS`] windows, each a closing
    ///   pass with the wait and the count behind it.
    /// - [`Unanswered::Unread`] when `proc` cannot be opened, a listing read
    ///   fails or yields a malformed record, a table or descriptor cannot
    ///   be read for a reason other than its process or descriptor
    ///   vanishing, a listing finds a process without a start tick under an
    ///   ID an earlier listing found without one, or, with `closing`,
    ///   `proc`'s `stat` shows no count of entered tasks or the host
    ///   refuses the wait behind a closing pass.
    ///
    /// # Panics
    ///
    /// With the panic of a thread that read start ticks for a listing, or
    /// with a panic that a walker thread's walk did not catch, once every
    /// walker of its round has exited.
    pub(crate) fn opened_through(
        &self,
        matches: impl Fn(Node) -> bool + Sync,
        closing: bool,
    ) -> Result<Vec<Node>, Unanswered> {
        if !traces_every_process(&self.proc) {
            return Err(Unanswered::Capability);
        }
        let root = CString::new(self.proc.as_os_str().as_bytes())
            .ok()
            .and_then(|path| Directory::open(libc::AT_FDCWD, &path).ok())
            .ok_or(Unanswered::Unread)?;
        let kcmp = numbers_tasks_as_kcmp(&self.proc);
        let os = Procfs {
            root,
            proc: &self.proc,
            own: kcmp,
        };
        // Linux 6.2 and later report a descriptor table's entry count as the
        // size of its `fd` directory. This process holds `root` open, so a
        // zero size for its own table identifies an older kernel, and every
        // table is then read.
        let reports_count =
            fs::metadata(self.proc.join("self/fd")).is_ok_and(|meta| meta.len() > 0);
        let begun = boot_ticks(&self.proc);
        let walkers = thread::available_parallelism()
            .map_or(1, NonZero::get)
            .min(WALKERS);
        let facts = Facts {
            reports_count,
            kcmp,
            begun,
            walkers,
        };
        let found = Mutex::new(Ok(Vec::new()));
        let round = |seen: &mut BTreeSet<Listed>| {
            #[cfg(test)]
            super::replay_control::act_ahead_of("walkRound");
            // A listing reads on from where the directory's last one ended,
            // so each round lists through a descriptor of its own.
            let table = os.open(c".").map_err(|_| Unanswered::Unread)?;
            let queue = Queue::<ProcfsTable>::default();
            let walk = || {
                // SAFETY: `unshare` takes no memory arguments. On success,
                // `CLONE_FS` gives this thread a private `fs_struct` and lock.
                unsafe { libc::unshare(libc::CLONE_FS) };
                Walker::new(&os, &queue, &matches, facts).walk(&found);
            };
            // The listing queues its processes once it has read every
            // start tick, so the walkers start after it, in a round that
            // queued a process.
            let own = os.own_process();
            let walked = |seen: &BTreeSet<Listed>| {
                own.is_some_and(|own| seen.range((own, None)..=(own, Some(u64::MAX))).count() > 0)
            };
            let before = walked(seen);
            let listed = queue.list(&os, &table, seen);
            if queue.queued.load(Ordering::Acquire) != 0 {
                thread::scope(|scope| {
                    // The handles stand in this frame, one slot a walker.
                    let mut started = [const { None }; WALKERS];
                    for walker in &mut started[..walkers] {
                        *walker = thread::Builder::new().spawn_scoped(scope, walk).ok();
                        if walker.is_none() {
                            keep(&found, Err(Unanswered::Walker));
                        }
                    }
                    // Each walker is joined before its handle goes, so the
                    // round ends once the kernel has ended every walker
                    // thread: a handle that drops unjoined detaches a walker
                    // that may be exiting. The calling thread has no share
                    // of a round's work.
                    joined(&mut started[..walkers], || ());
                    // The join left every slot empty, so the array goes
                    // without a look at each of its slots.
                    mem::forget(started);
                });
            }
            // The walkers open and close descriptors in this process's own
            // table, at the numbers they free, for as long as they run. The
            // listing leaves this process out of their queue, and the
            // calling thread walks it here, once they have finished.
            if let Some(own) = own.filter(|_| !before && walked(seen)) {
                let alone = Queue::<ProcfsTable>::default();
                alone.push(&alone.processes, &mut vec![own], true);
                alone.listed.store(true, Ordering::Release);
                let facts = Facts {
                    walkers: 1,
                    ..facts
                };
                Walker::new(&os, &alone, &matches, facts).walk(&found);
            }
            listed
        };
        let guard = closing.then(|| entry_guard(&self.proc));
        let walked = ended(&os, &matches, facts, &found, round, guard);
        answer(found, walked)
    }

    /// [`opened_through`](Self::opened_through) with its closing passes,
    /// and `None` where it has no answer.
    #[cfg(test)]
    pub(crate) fn opened(&self, matches: impl Fn(Node) -> bool + Sync) -> Option<Vec<Node>> {
        self.opened_through(matches, true).ok()
    }
}

/// A listed process: its ID and the clock tick its leader started in, or
/// `None` when the listing could not read that tick. An entry without a
/// tick names no one process: it records that a listing found a process it
/// could not identify under the ID.
pub(super) type Listed = (u32, Option<u64>);

/// Runs rounds of one walk, or of one ring pass, until a round adds no
/// process to those the rounds before it listed and the host's ID cursor
/// turned back across neither that round nor the one before it. Each
/// `round` lists the process table, adding each process it takes up to the
/// set it is given, and returns once every read of those processes has
/// finished. It fails with the cause of its listing where that failed,
/// and a ring pass's round with the cause of a read that failed.
/// `last` reads the ID the host gave the task it started last; it is read
/// before the first round and after each round, and a reading below the
/// latest one before it shows that the cursor turned back in a round
/// between them. A reading at or above that one shows no turn only on the
/// module's premise that a cursor which turned back still stands below the
/// earlier reading. A failed reading shows nothing, so rounds that can read
/// no ID end with the first round that lists no new process.
///
/// A process the last listing passed over while its parent exited unread
/// took an ID below its parent's, and that parent, which no earlier round
/// listed, entered the process table after the listing before had passed
/// its ID. Where the parent also took its ID after that listing began,
/// both IDs lie between readings of the last two rounds: without a turn of
/// the cursor between the two IDs the child's lies above its parent's, and
/// the listing reaches it. A parent that stood between the copy of its
/// table and its entry in the process table while that listing passed its
/// ID can have taken the ID before any reading, and the rounds then end
/// with its child unread. A task the host has not entered in the process
/// table is in no round's set, and the rounds read no table it holds. A
/// walk and a ring pass each follow their rounds with the closing passes
/// [`closed`] states, which read the tables of both.
///
/// # Errors
///
/// The cause of the first round that failed, and [`Unanswered::Listing`]
/// when none of [`ROUNDS`] rounds ended them.
pub(super) fn settled<P: Ord>(
    round: impl FnMut(&mut BTreeSet<P>) -> Result<(), Unanswered>,
    last: impl Fn() -> Option<u32>,
) -> Result<(), Unanswered> {
    rounds(&mut BTreeSet::new(), round, last)
}

/// Runs the rounds [`settled`] states over `seen`, which holds every
/// process the rounds took up once they end.
fn rounds<P: Ord>(
    seen: &mut BTreeSet<P>,
    mut round: impl FnMut(&mut BTreeSet<P>) -> Result<(), Unanswered>,
    last: impl Fn() -> Option<u32>,
) -> Result<(), Unanswered> {
    let mut mark = last();
    // Rounds, up to this one, since a reading of the last ID fell.
    let mut ordered = 0;
    for _ in 0..ROUNDS {
        let before = seen.len();
        round(seen)?;
        let now = last();
        let fell = mark.zip(now).is_some_and(|(mark, now)| now < mark);
        ordered = if fell { 0 } else { ordered + 1 };
        mark = now.or(mark);
        if seen.len() == before && ordered >= 2 {
            return Ok(());
        }
    }
    Err(Unanswered::Listing)
}

/// Ends a walk whose rounds have ended, or fails it. Each closing `pass`
/// lists the process table and every listed process's threads, reads each
/// table the walk has yet to read, and fails with the cause of a listing
/// of its own that failed or of a walker that failed in it. `count` reads the
/// tasks the host has entered
/// in the process table since boot, and `wait` waits [`ENTRY`]. `closed`
/// counts, runs a pass, waits and counts again, and ends the walk with the
/// first pass whose two counts are equal; the later count of a pass that
/// does not end the walk is the earlier count of the next. A ring pass
/// ends its rounds through `closed` too, with a `pass` that reads the
/// table of every listed task again and fails with the cause of a listing
/// or a read that failed; the paragraph below
/// then holds of the ring pass, with a ring as the descriptor.
///
/// Between equal counts the host entered no task. Every task the process
/// table holds at the later count was therefore in it before the pass
/// began, and the pass's listings name it: a round or the pass read its
/// table, or `kcmp` placed it on a table one of them read. A task the host
/// has yet to count at the later count had a table copied for it, on the
/// premise [`ENTRY`] states, less than [`ENTRY`] before that count, so
/// after the pass's last read: the host copied that table from the table
/// of a task the pass named, which the walk had read by then. A
/// descriptor that reaches a table only as the host copies that table from
/// another for a new task is therefore, while some table holds it from
/// before the walk until the later count, in a table the walk read while
/// it was there.
///
/// # Errors
///
/// [`Unanswered::Unread`] at once for a count that cannot be read, and for
/// a wait that failed, ahead of the count behind it; the cause of a failed
/// pass at once, ahead of its wait, which for a walk's pass is also the
/// cause of a walker that failed in that pass, as [`ended`] states; and
/// [`Unanswered::Moving`] when the count moved across each of
/// [`CLOSINGS`] windows, each one pass with the wait and the count behind
/// it.
pub(super) fn closed(
    mut pass: impl FnMut() -> Result<(), Unanswered>,
    count: impl Fn() -> Option<u64>,
    mut wait: impl FnMut() -> io::Result<()>,
) -> Result<(), Unanswered> {
    let mut entered = count().ok_or(Unanswered::Unread)?;
    for _ in 0..CLOSINGS {
        pass()?;
        // A wait that failed was no window: the reading has no later count
        // to compare, and fails ahead of taking one.
        wait().map_err(|_| Unanswered::Unread)?;
        let now = count().ok_or(Unanswered::Unread)?;
        if now == entered {
            return Ok(());
        }
        entered = now;
    }
    Err(Unanswered::Moving)
}

/// The count and the wait [`closed`] takes over the process table at
/// `proc`, for a walk and for a ring pass alike: the tasks the host has
/// entered in its process table since boot, as `proc`'s `stat` counts
/// them, whatever PID namespace `proc` numbers tasks in, and a sleep of
/// [`ENTRY`] as [`slept`] makes it, which fails where the host refuses
/// the sleep or interrupts it to the bound [`slept`] states.
///
/// In a test build the wait sleeps where `proc` is `/proc` or holds
/// [`PLANTED_ENTRY`] when the guard is made, and returns at once over every
/// other `proc`.
pub(super) fn entry_guard(
    proc: &Path,
) -> (impl Fn() -> Option<u64>, impl FnMut() -> io::Result<()>) {
    let count = || Host::read(&proc.join("stat")).and_then(|stat| entered(&stat));
    #[cfg(test)]
    let sleeps = proc == Path::new("/proc") || proc.join(PLANTED_ENTRY).exists();
    (count, move || {
        #[cfg(test)]
        if !sleeps {
            return Ok(());
        }
        slept(ENTRY)
    })
}

/// Sleeps `span` in `nanosleep(2)`, called directly, and sleeps on through
/// what a signal left of it, so a wait that returns lasted `span` where
/// the kernel ran each call and reported what it left. The standard
/// library's sleep panics on an error answer of its system call, as a
/// host's system call policy can give one, and a panic here would pass
/// the caller's refusal by. The sleep reads no clock: the kernel reports
/// what an interrupted sleep left. A sleep the kernel ran and a signal
/// interrupted leaves a span above zero, so an interrupt that reports
/// nothing left is no sleep's answer, as a policy that answers the call
/// with `EINTR` and runs no sleep gives it. The wait fails there:
/// sleeping on through that answer would return with no span waited, or
/// turn without end where the answer repeats. A return of zero is taken
/// as the kernel's completed sleep, and a span reported left that is below
/// the span asked for as the kernel's: a policy that answers the call with
/// success and runs no sleep, or that writes a lower span than the sleep
/// left, is one this wait cannot tell from the kernel without a clock.
///
/// The span the wait asks for never rises: behind an interrupt the next
/// call asks for the smaller of the span left and the span just asked
/// for. An interrupt whose span left is not below the span asked for
/// shows no time slept, and the wait counts such interrupts in a row, an
/// interrupt whose span fell setting the count back. At [`STALLS`] of
/// them the wait fails with the interrupt, where sleeping on would keep
/// one window's wait alive for as long as the span stands. So the wait
/// makes at most [`STALLS`] calls for each span it asks for, and each
/// span it asks for is below the one before it.
///
/// Neither the bound of a closing reading ([`CLOSINGS`]) nor this wait
/// reads a clock: the bound counts windows, and the wait takes its span
/// from the kernel's sleep alone. `tool::idle`, which holds an interval
/// against the monotonic clock in `poll`, is therefore not this wait.
/// `idle` serves `Kernel::settle` on a host, whose waits are measured on
/// that clock by the trait's own word (`Kernel::now`): a run waits there
/// for an instant on it (`finish_at`). A closing reading has no instant
/// and no deadline to measure.
///
/// Where a host's policy answers the sleep's call with an error, or
/// interrupts it to the bound above, this wait fails and the reading
/// fails as [`Unanswered::Unread`], whose label is `rings-unread` for a
/// ring pass and `processes-unread` for a walk. The bind, which has moved
/// no device by then, removes its record and refuses under that label;
/// where the removal fails it answers with that failure in the label's
/// place. Either is a refusal, and never a bind behind a reading that had
/// no answer. `idle` waits on under a policy that refuses the sleep: it
/// repeats a `poll` that answers with an interrupt until its interval has
/// passed on the clock, and fails under a policy that answers `poll` with
/// any other error.
///
/// # Errors
///
/// The error of a `nanosleep` that failed for a reason other than a
/// signal, the interrupt of a `nanosleep` that reported nothing left, the
/// last of [`STALLS`] interrupts in a row that each left no less than the
/// span asked for, and `InvalidInput` for a `span` whose seconds the call
/// cannot hold.
pub(super) fn slept(span: Duration) -> io::Result<()> {
    let mut request = libc::timespec {
        tv_sec: libc::time_t::try_from(span.as_secs()).map_err(|_| io::ErrorKind::InvalidInput)?,
        tv_nsec: libc::c_long::from(span.subsec_nanos()),
    };
    let mut stalled = 0;
    loop {
        let mut left = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `request` and `left` are valid `timespec` values that
        // outlive the call, which reads the first and may write the second.
        if unsafe { libc::nanosleep(&raw const request, &raw mut left) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        let unslept = left.tv_sec == 0 && left.tv_nsec == 0;
        if error.kind() != io::ErrorKind::Interrupted || unslept {
            return Err(error);
        }
        if (left.tv_sec, left.tv_nsec) < (request.tv_sec, request.tv_nsec) {
            request = left;
            stalled = 0;
        } else {
            stalled += 1;
            if stalled == STALLS {
                return Err(error);
            }
        }
    }
}

/// Runs one walk over `os` to its end: the rounds [`settled`] states, each
/// made by `round`, and then, with a `guard`, the closing passes [`closed`]
/// states, each made by [`closing`] over the processes the rounds took up,
/// with the guard's count and wait as [`closed`] takes them. Without a
/// guard the walk ends with its rounds.
///
/// A walk whose walker failed has no answer whatever its later rounds
/// list and whatever the count of entered tasks then does, so each round
/// and each closing pass ends by reading `found`, and the round or the
/// pass in which a walker failed fails with its cause: the walk makes no
/// further round, returns ahead of that pass's wait and makes no further
/// pass.
///
/// # Errors
///
/// As [`settled`] for the rounds and, with a guard, as [`closed`] for the
/// closing passes behind them, where a closing pass fails as [`closing`]
/// states and a round or a closing pass, behind a walker that failed in
/// it, as [`unfailed`] states.
fn ended<O: Os, M: Fn(Node) -> bool>(
    os: &O,
    matches: &M,
    facts: Facts,
    found: &Found,
    mut round: impl FnMut(&mut BTreeSet<Listed>) -> Result<(), Unanswered>,
    guard: Option<(impl Fn() -> Option<u64>, impl FnMut() -> io::Result<()>)>,
) -> Result<(), Unanswered> {
    let mut seen = BTreeSet::new();
    let alone = Facts {
        walkers: 1,
        ..facts
    };
    let joined = |seen: &mut BTreeSet<Listed>| {
        round(seen)?;
        unfailed(found)
    };
    rounds(&mut seen, joined, || os.last_task())?;
    let Some((count, wait)) = guard else {
        return Ok(());
    };
    closed(
        || {
            closing(os, matches, alone, &mut seen, found)?;
            unfailed(found)
        },
        count,
        wait,
    )
}

/// One closing pass of a walk over `os`, made by the calling thread alone:
/// a thread started for the pass would move the count of entered tasks
/// that [`closed`] reads on both sides of it. Lists the process table and
/// reads the start tick of each listed process. A process `seen` lacks is
/// added to it and walked as a round walks it, and then rechecked as the
/// pass rechecks the others: the listing takes a process the rounds read
/// for one it lacks where it reads another start tick for it, or none.
/// Each other listed process
/// takes its threads' step again, as [`Walker::threads`] and
/// [`Walker::recheck`] state it: the pass lists the process's threads and
/// reads the table of each one, but for a thread that `kcmp` places on the
/// leader's table while the first listed thread is one that started before
/// the walk. Unless the first listed thread is such a one, and so is the
/// first listed thread that `kcmp` places on the leader's table, the pass
/// reads the table under the
/// process's ID again, since a thread that no listing of the walk named
/// may have taken that ID by an exec, and the leader may have moved onto a
/// table of its own. Adds the nodes the
/// pass found to `found`, or leaves there the cause its walker failed
/// with.
///
/// # Errors
///
/// [`Unanswered::Unread`] when the process table cannot be opened, or when
/// the listing did not read every entry or identify every process, as
/// [`unlisted`] states.
fn closing<O: Os, M: Fn(Node) -> bool>(
    os: &O,
    matches: &M,
    facts: Facts,
    seen: &mut BTreeSet<Listed>,
    found: &Found,
) -> Result<(), Unanswered> {
    let table = os.open(c".").map_err(|_| Unanswered::Unread)?;
    let last = os.last_task();
    let mut pids = Vec::new();
    let mut records = vec![0u8; LISTING];
    let listed = os.entries(&table, &mut records, |name| pids.extend(decimal(name)));
    // `unlisted` shares these reads among threads it starts, and each start
    // would move the count.
    let ticks = pids.iter().map(|&pid| os.leader_started(pid)).collect();
    let (mut new, identified) = taken(pids.clone(), ticks, seen);
    let mut known: Vec<Arc<Leader>> = pids
        .into_iter()
        .filter(|pid| !new.contains(pid))
        .map(|pid| {
            Arc::new(Leader {
                pid,
                last,
                unread: AtomicUsize::new(0),
                listed: OnceLock::new(),
                sharer: 0.into(),
            })
        })
        .collect();
    let queue = Queue::<O::Table>::default();
    queue.push(&queue.processes, &mut new, true);
    queue.push(&queue.threads, &mut known, true);
    queue.listed.store(true, Ordering::Release);
    let mut walker = Walker::new(os, &queue, matches, facts);
    walker.closing = true;
    walker.walk(found);
    (listed.is_ok() && identified)
        .then_some(())
        .ok_or(Unanswered::Unread)
}

/// Adds each of `pids`, the processes one listing of a process table
/// found, to `seen` with the clock tick its leader started in, which `tick`
/// reads as [`started`] states. Returns the IDs of the processes `seen`
/// lacked, in listing order, and whether the listing identified every
/// process: it found none without a start tick under an ID `seen` held
/// without one.
///
/// A process under an ID `seen` holds with another start tick is one `seen`
/// lacks: the host gave it the ID of a process that exited. A process
/// without a start tick under an ID `seen` holds without one may be the
/// process that entry was listed for or one the host gave its ID since,
/// which no round has read. The listing cannot tell which, so its round
/// fails.
///
/// # Panics
///
/// As [`started`].
pub(super) fn unlisted(
    tick: impl Fn(u32) -> Option<u64> + Sync,
    pids: Vec<u32>,
    seen: &mut BTreeSet<Listed>,
) -> (Vec<u32>, bool) {
    let ticks = started(&tick, &pids);
    taken(pids, ticks, seen)
}

/// Adds each of `pids` to `seen` with its entry of `ticks`, the clock tick
/// read for its leader, and returns what [`unlisted`] states.
fn taken(pids: Vec<u32>, ticks: Vec<Option<u64>>, seen: &mut BTreeSet<Listed>) -> (Vec<u32>, bool) {
    let mut identified = true;
    let new = pids
        .into_iter()
        .zip(ticks)
        .filter(|&listed| {
            let new = seen.insert(listed);
            identified &= new || listed.1.is_some();
            new
        })
        .map(|listed| listed.0)
        .collect();
    (new, identified)
}

/// The clock tick the leader of each of `pids` started in, in their order,
/// or `None` where it cannot be read: one call of `tick`, which reads a
/// `stat` entry, each. The reads are shared by one thread per
/// [`PER_READER`] IDs, at least one and at most the host's parallelism or
/// [`WALKERS`], the calling thread among them, so fewer than twice
/// [`PER_READER`] IDs are read by the calling thread alone, in order. A
/// thread that cannot start leaves its IDs to the calling thread.
///
/// # Panics
///
/// With the panic of a thread that read a share.
fn started(tick: &(impl Fn(u32) -> Option<u64> + Sync), pids: &[u32]) -> Vec<Option<u64>> {
    let read = |pids: &[u32]| -> Vec<Option<u64>> { pids.iter().map(|&pid| tick(pid)).collect() };
    let readers = (pids.len() / PER_READER).min(WALKERS);
    if readers < 2 {
        return read(pids);
    }
    let readers = readers.min(thread::available_parallelism().map_or(1, NonZero::get));
    let mut shares = pids.chunks(pids.len().div_ceil(readers));
    let own = shares.next().unwrap_or_default();
    thread::scope(|scope| {
        let others: Vec<_> = shares
            .map(|share| {
                let reader = thread::Builder::new().spawn_scoped(scope, move || read(share));
                (share, reader)
            })
            .collect();
        let mut ticks = read(own);
        for (share, reader) in others {
            ticks.extend(match reader {
                Ok(reader) => reader
                    .join()
                    .unwrap_or_else(|panic| panic::resume_unwind(panic)),
                Err(_) => read(share),
            });
        }
        ticks
    })
}

/// What the walkers of one walk have found: every node they kept, once
/// each in ascending order, or the cause of the first walker that failed
/// or could not start.
type Found = Mutex<Result<Vec<Node>, Unanswered>>;

/// The walk's answer once every walker has finished: every node the walkers
/// kept, once each, in ascending order.
///
/// # Errors
///
/// The cause `found` holds for the first walker that failed or could not
/// start, and [`Unanswered::Walker`] for a `found` that a panic left
/// poisoned, each whatever `walked` holds; otherwise the cause `walked`
/// holds for a listing that failed, rounds that did not settle or closing
/// passes that did not end the walk.
fn answer(found: Found, walked: Result<(), Unanswered>) -> Result<Vec<Node>, Unanswered> {
    let mut found = found.into_inner().unwrap_or(Err(Unanswered::Walker))?;
    walked?;
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// Adds a walker's result to `found`, or leaves there the cause of the
/// first walker that failed. `found` holds each node once, in ascending
/// order: a closing pass reads again the tables an earlier pass read, so
/// a node that every pass finds would otherwise be kept once for each
/// read of each of up to [`CLOSINGS`] passes.
fn keep(found: &Found, walked: Result<Vec<Node>, Unanswered>) {
    if let Ok(mut found) = found.lock() {
        match (found.as_mut(), walked) {
            (Ok(found), Ok(walked)) => {
                for node in walked {
                    if let Err(place) = found.binary_search(&node) {
                        found.insert(place, node);
                    }
                }
            }
            (Ok(_), Err(cause)) => *found = Err(cause),
            (Err(_), _) => {}
        }
    }
}

/// Reads `found` for a walker that failed, and passes while every walker
/// that has added its result there read on.
///
/// # Errors
///
/// The cause `found` holds for the first walker that failed or could not
/// start, and [`Unanswered::Walker`] for a `found` that a panic left
/// poisoned, as [`answer`] returns them.
fn unfailed(found: &Found) -> Result<(), Unanswered> {
    match found.lock() {
        Ok(found) => found.as_ref().map(|_| ()).map_err(|cause| *cause),
        Err(_) => Err(Unanswered::Walker),
    }
}

/// The work the walkers share: processes the listing has found, shares of
/// large descriptor tables, processes whose counted reads are done and whose
/// next step is due, and threads whose own tables are due.
struct Queue<T, C = AtomicUsize> {
    processes: Lane<u32>,
    shares: Lane<Share<T>>,
    /// Processes whose leader's table every share of has been read, due
    /// for their threads, or whose threads' tables are all read, due for
    /// the leader's recheck.
    threads: Lane<Arc<Leader>>,
    /// Threads, by thread ID and process, whose own tables are due.
    tables: Lane<(u32, Arc<Leader>)>,
    /// Items held by the four queues, so an idle walker locks none of them
    /// while all are empty.
    queued: AtomicUsize,
    /// Work not yet finished: each process until its other threads' tables
    /// are read and its leader rechecked, each thread table and each share.
    /// Work is counted before it is queued, and the work that queues it
    /// finishes after, so the count reaches zero only once every listed
    /// process is walked.
    pending: C,
    /// Set once every process is counted and queued.
    listed: AtomicBool,
    /// Set when a walker panicked, which fails the walk.
    aborted: AtomicBool,
}

impl<T, C: Default> Default for Queue<T, C> {
    fn default() -> Self {
        Self {
            processes: Lane::default(),
            shares: Lane::default(),
            threads: Lane::default(),
            tables: Lane::default(),
            queued: AtomicUsize::new(0),
            pending: C::default(),
            listed: AtomicBool::new(false),
            aborted: AtomicBool::new(false),
        }
    }
}

/// One kind of queued work, with its length readable without the lock.
/// The alignment gives each lane cache lines of its own, apart from the
/// other lanes and the queue's counts.
#[repr(align(128))]
struct Lane<T> {
    items: Mutex<Vec<T>>,
    len: AtomicUsize,
}

impl<T> Default for Lane<T> {
    fn default() -> Self {
        Self {
            items: Mutex::new(Vec::new()),
            len: AtomicUsize::new(0),
        }
    }
}

impl<T, C: Count> Queue<T, C> {
    /// Lists the processes of `root`, the process table, and queues those
    /// `seen` lacks on the process lane in batches, adding each to `seen`,
    /// then marks the listing ended. A process under an ID `seen` holds
    /// with another start tick is one `seen` lacks: the host gave it the ID
    /// of a process that exited. The calling process, where
    /// [`Os::own_process`] names it, is added to `seen` and left off the
    /// lane, for the caller to walk once the walkers have finished. The
    /// start ticks of the listed IDs are read once the listing ends, by
    /// [`unlisted`].
    ///
    /// # Errors
    ///
    /// [`Unanswered::Unread`] when the listing did not read every entry or
    /// identify every process, as [`unlisted`] states.
    ///
    /// # Panics
    ///
    /// As [`unlisted`].
    fn list<O: Os<Table = T>>(
        &self,
        os: &O,
        root: &T,
        seen: &mut BTreeSet<Listed>,
    ) -> Result<(), Unanswered> {
        let mut pids = Vec::new();
        let mut records = vec![0u8; LISTING];
        let listed = os.entries(root, &mut records, |name| pids.extend(decimal(name)));
        let (new, identified) = unlisted(|pid| os.leader_started(pid), pids, seen);
        let mut batch = Vec::with_capacity(BATCH);
        let own = os.own_process();
        for pid in new {
            if Some(pid) != own {
                batch.push(pid);
                if batch.len() == BATCH {
                    self.push(&self.processes, &mut batch, true);
                }
            }
        }
        self.push(&self.processes, &mut batch, true);
        self.listed.store(true, Ordering::Release);
        (listed.is_ok() && identified)
            .then_some(())
            .ok_or(Unanswered::Unread)
    }

    /// Queues `items` on `lane`, counting each as pending when `work` is set.
    fn push<U>(&self, lane: &Lane<U>, items: &mut Vec<U>, work: bool) {
        let count = items.len();
        if work {
            self.pending.fetch_add(count, Ordering::AcqRel);
        }
        if let Ok(mut queued) = lane.items.lock() {
            queued.append(items);
            lane.len.fetch_add(count, Ordering::AcqRel);
        }
        self.queued.fetch_add(count, Ordering::AcqRel);
    }

    /// Takes the last item queued on `lane`.
    fn pop<U>(&self, lane: &Lane<U>) -> Option<U> {
        if lane.len.load(Ordering::Acquire) == 0 {
            return None;
        }
        let item = {
            let mut queued = lane.items.lock().ok()?;
            let item = queued.pop()?;
            lane.len.fetch_sub(1, Ordering::AcqRel);
            item
        };
        self.queued.fetch_sub(1, Ordering::AcqRel);
        Some(item)
    }

    /// Counts one piece of work finished.
    fn finish(&self) {
        self.pending.fetch_sub(1, Ordering::AcqRel);
    }

    /// Queues `names` of `table` for any walker, counting the share as
    /// unread in `listing`, and in `leader` when the table is a leader's.
    fn share(
        &self,
        (table, listing): (&Arc<T>, &Arc<FirstListing>),
        names: &mut Vec<CString>,
        leader: Option<&Arc<Leader>>,
        via: Option<u32>,
    ) {
        if let Some(leader) = leader {
            leader.unread.fetch_add(1, Ordering::AcqRel);
        }
        listing.unread.fetch_add(1, Ordering::AcqRel);
        let share = Share {
            table: Arc::clone(table),
            names: std::mem::take(names),
            listing: Arc::clone(listing),
            leader: leader.cloned(),
            via,
        };
        self.push(&self.shares, &mut vec![share], true);
    }

    /// Whether every process is listed and all work is finished, or a
    /// walker panicked.
    fn drained(&self) -> bool {
        self.aborted.load(Ordering::Acquire)
            || self.listed.load(Ordering::Acquire) && self.pending.load(Ordering::Acquire) == 0
    }
}

/// Up to [`SHARE`] descriptors of one table, to be read by any walker.
struct Share<T> {
    table: Arc<T>,
    names: Vec<CString>,
    /// The reads of the table's first listing, which the last of them ends.
    listing: Arc<FirstListing>,
    /// The process whose leader's or thread's table holds these descriptors.
    leader: Option<Arc<Leader>>,
    /// A thread of that process, whose own `fd` directory the share is read
    /// through first.
    via: Option<u32>,
}

/// The reads of one table's first listing: the listing walker's own and one
/// per queued share. The read that ends last lists the table again.
struct FirstListing {
    /// Reads not yet ended: one per queued share, plus one until the listing
    /// walker has read its own descriptors.
    unread: AtomicUsize,
}

/// A process whose tables are being read: first its leader's, then its
/// other threads' own tables, then the leader's again when an exec may
/// have replaced the leader. A closing pass takes up a process that an
/// earlier listing named at its threads.
struct Leader {
    pid: u32,
    /// The ID the host gave the task it started last, when it could be
    /// read: read before the leader's table, or, for a process a closing
    /// pass takes up at its threads, before that pass listed the process
    /// table.
    last: Option<u32>,
    /// Reads of the current step not yet done: shares of the leader's table,
    /// plus one while the walker that took the process lists it; then its
    /// threads' own tables and their shares.
    unread: AtomicUsize,
    /// Set once the threads are compared: the threads other than the leader
    /// that the `task` directory listed then. The recheck reads the table
    /// under `pid` again when the first listed thread is gone. For each
    /// thread a later listing adds, it reads the thread's table, or skips
    /// the read when `kcmp` reports that thread on the leader's table under
    /// the rule [`Walker::recheck`] states.
    listed: OnceLock<Vec<u32>>,
    /// The first listed thread that `kcmp` placed on the leader's table
    /// when the threads were compared, or zero, which no task has for its
    /// ID, where it placed none. Stored before `listed` is set and loaded
    /// only behind a read of the set cell, which orders each load behind
    /// the store, so the ID is a `std` atomic under the loom model too and
    /// adds no step to its schedules. The recheck of a closing pass reads
    /// the table under `pid` once more while the first listed thread
    /// remains, unless this thread is that one or another that started
    /// before the walk.
    sharer: std::sync::atomic::AtomicU32,
}

/// What every walker of one walk knows about the host and the walk.
#[derive(Debug, Clone, Copy)]
struct Facts {
    /// Whether the kernel reports a table's entry count as its directory size.
    reports_count: bool,
    /// Whether `kcmp` resolves the process table's IDs to the tasks it lists.
    kcmp: bool,
    /// The clock tick since boot at which the walk began, rounded down.
    begun: Option<u64>,
    /// Walker threads of the walk. After listing a table, a walker reads
    /// queued shares itself while the queue holds more than this many.
    walkers: usize,
}

struct Walker<'w, M, O: Os, C> {
    os: &'w O,
    queue: &'w Queue<O::Table, C>,
    matches: &'w M,
    facts: Facts,
    records: Vec<u8>,
    found: Vec<Node>,
    /// The cause of the first failure among this walker's reads: a table or
    /// descriptor that failed with an error other than `ENOENT`, or a bound
    /// on listing a table or a process's threads again that was reached.
    failed: Option<Unanswered>,
    /// Whether a descriptor read since this was last cleared had vanished.
    vanished: bool,
    /// Whether this walker makes a closing pass: its rechecks then read
    /// the table under a process's ID once more where no thread from
    /// before the walk shows which table that ID names, for a process it
    /// takes up at its leader's table as for one it takes up at its
    /// threads.
    closing: bool,
}

impl<'w, M: Fn(Node) -> bool, O: Os, C: Count> Walker<'w, M, O, C> {
    fn new(os: &'w O, queue: &'w Queue<O::Table, C>, matches: &'w M, facts: Facts) -> Self {
        Self {
            os,
            queue,
            matches,
            facts,
            records: vec![0u8; RECORDS],
            found: Vec::new(),
            failed: None,
            vanished: false,
            closing: false,
        }
    }

    /// Runs this walker and adds its result to `found`, or leaves its cause
    /// there when it failed: [`Unanswered::Walker`] for a panic. A walker
    /// that panicked leaves its work unfinished,
    /// so it sets the queue aborted and the others stop instead of waiting
    /// for it.
    fn walk(self, found: &Found) {
        let queue = self.queue;
        let walked = panic::catch_unwind(AssertUnwindSafe(|| self.run()));
        if walked.is_err() {
            queue.aborted.store(true, Ordering::Release);
        }
        keep(found, walked.unwrap_or(Err(Unanswered::Walker)));
    }

    /// Reads queued shares, then the threads of processes whose leader's
    /// table is read, then threads' own tables, before taking new processes,
    /// until all work is finished. Fails with the cause of its first read
    /// that failed.
    fn run(mut self) -> Result<Vec<Node>, Unanswered> {
        loop {
            if self.queue.queued.load(Ordering::Acquire) == 0 {
                if self.queue.drained() {
                    return self.failed.map_or(Ok(self.found), Err);
                }
                yield_now();
                continue;
            }
            if self.read_share(true) {
                continue;
            }
            if let Some(leader) = self.queue.pop(&self.queue.threads) {
                self.next(&leader);
                continue;
            }
            if let Some((tid, leader)) = self.queue.pop(&self.queue.tables) {
                self.descriptors(&format!("{}/task/{tid}/fd", leader.pid), Some(&leader));
                self.read_of(&leader, true);
                self.queue.finish();
                continue;
            }
            if let Some(pid) = self.queue.pop(&self.queue.processes) {
                self.process(pid);
            } else {
                // Another walker took the item the count still holds.
                yield_now();
            }
        }
    }

    /// Reads the descriptor table of `pid`'s leader. Once every share of it
    /// is read, the walker that read the last one reads `pid`'s other
    /// threads, and `pid` stays pending until they are compared, every
    /// private table among them is read, and the leader is rechecked.
    fn process(&mut self, pid: u32) {
        let last = self.os.last_task();
        self.stat_tasks(pid);
        let leader = Arc::new(Leader {
            pid,
            last,
            unread: AtomicUsize::new(1),
            listed: OnceLock::new(),
            sharer: 0.into(),
        });
        self.descriptors(&format!("{pid}/fd"), Some(&leader));
        self.read_of(&leader, true);
    }

    /// Counts one read of `leader`'s current step done. When it was the
    /// last, takes the process's next step now if `now` is set, and
    /// otherwise queues it for any walker.
    fn read_of(&mut self, leader: &Arc<Leader>, now: bool) {
        if leader.unread.fetch_sub(1, Ordering::AcqRel) != 1 {
            return;
        }
        if now {
            self.next(leader);
        } else {
            let mut due = vec![Arc::clone(leader)];
            self.queue.push(&self.queue.threads, &mut due, false);
        }
    }

    /// Takes `leader`'s next step: its threads once its leader's table is
    /// read, or the recheck once their tables are read, which finishes the
    /// process.
    fn next(&mut self, leader: &Arc<Leader>) {
        if leader.listed.get().is_some() {
            self.recheck(leader);
            self.queue.finish();
        } else {
            self.threads(leader);
        }
    }

    /// Queues the table of every thread of `leader`'s process but the
    /// leader, when the process has more than one thread, and rechecks and
    /// finishes the process when none is queued. With `kcmp` set, a thread
    /// that `kcmp` reports sharing the leader's table is skipped: every
    /// descriptor of that table was read before the comparison, so the walk
    /// reports the descriptors it held then.
    ///
    /// A comparison names a thread by its ID, which the host can give to a
    /// thread started after the listing once the listed thread is gone. The
    /// listed thread may have used a table of its own and left it to a
    /// thread it started. A thread can also join behind the listing, on a
    /// copy of the leader's table that the host took before the walk read
    /// the table, under an ID the host gave before the walk noted the last
    /// ID given: the host gives a thread its ID before the thread counts
    /// among its process's threads. A last ID that stands where the walk
    /// noted it rules out the first and not the second. So a process with
    /// no table queued is rechecked here whatever that ID shows, and the
    /// recheck lists its threads again. It reads the table of each thread
    /// it cannot tell is a listed one, or skips a thread that `kcmp`
    /// reports on the leader's table under the rule [`Walker::recheck`]
    /// states. A thread left a table of its own compares as different from
    /// the leader, so the recheck reads that table.
    fn threads(&mut self, leader: &Arc<Leader>) {
        let pid = leader.pid;
        let (tids, failure) = self.tids(pid);
        if let Some(cause) = failure {
            self.fail(cause);
        }
        let shared: Vec<bool> = tids
            .iter()
            .map(|tid| self.facts.kcmp && self.os.shares_leader_table(pid, *tid))
            .collect();
        // An exec swaps a process's leader only after every other thread is
        // gone, so a thread that started before the walk and is still listed
        // after every comparison proves all comparisons used the leader whose
        // table the walk read. An exec in the calling process, which
        // `Os::own_process` names, ends the walk before it returns, and the
        // walker threads of that process share its leader's table. A leader
        // that moved onto a table of its own since that read shares it only
        // with threads it started later, and the recheck of a closing
        // pass, which follows these comparisons, then finds that the first
        // listed thread they placed on the leader's table, if any, started
        // in the walk, and reads the table under the process's ID.
        let witness = tids.first().copied();
        let unchanged = Some(pid) == self.os.own_process()
            || witness.is_some_and(|tid| self.predates_walk(pid, tid));
        let sharer = tids
            .iter()
            .zip(&shared)
            .find_map(|(tid, shared)| shared.then_some(*tid));
        leader.sharer.store(sharer.unwrap_or(0), Ordering::Release);
        let own: Vec<u32> = tids
            .iter()
            .zip(shared)
            .filter(|(_, shared)| !(unchanged && *shared))
            .map(|(tid, _)| *tid)
            .collect();
        let _ = leader.listed.set(tids);
        if own.is_empty() {
            // No table is queued, and the recheck still lists the threads
            // again: a thread can join behind the listing above under an ID
            // the host gave before the walk noted the last ID given.
            self.recheck(leader);
            self.queue.finish();
            return;
        }
        leader.unread.store(own.len(), Ordering::Release);
        let mut own: Vec<(u32, Arc<Leader>)> = own
            .into_iter()
            .map(|tid| (tid, Arc::clone(leader)))
            .collect();
        self.queue.push(&self.queue.tables, &mut own, true);
    }

    /// Reads the table under `leader`'s process ID again, unless its witness
    /// thread remains. A thread that execs after the comparisons takes over
    /// the process's ID with its own table, and its former ID vanishes
    /// before or while the walk reads the table there. A process that
    /// showed one thread at every count is read again too: the host gives a
    /// thread its ID before the thread counts among its process's threads,
    /// so a thread can join on a table of its own after a count that lacks
    /// it, under an ID given before any reading of the last ID, and exec
    /// before the threads are listed.
    ///
    /// A witness that remains shows that no exec replaced the leader, and
    /// not which table the process's ID names: a leader that moves onto a
    /// table of its own by `unshare(CLONE_FILES)` leaves every earlier
    /// thread on the table it left. Two tasks that both started before the
    /// walk and share a table have shared it since before the walk, since
    /// an `unshare` and an exec each give their caller a table no task
    /// alive then joins. So a thread from before the walk that the
    /// comparisons of [`Walker::threads`] placed on the leader's table
    /// shows that the process's ID named one table at every read the walk
    /// made under it up to those comparisons: its start tick, read behind
    /// them, shows that the thread compared is the one from before the
    /// walk. The recheck asks the first listed thread they placed there:
    /// the witness, or a later listed thread, whose start tick it then
    /// reads. It reads that thread's answer alone: a copy the leader
    /// installs between its comparison and a later thread's is left to the
    /// next closing pass, or, in the last one, to the premise the module
    /// documentation states. Where they placed no thread there, or that
    /// thread started in the walk, the recheck of a closing pass reads the
    /// table under the process's ID once more. A process the pass took up
    /// at its leader's table takes that read as well: the read that began
    /// it preceded the comparisons. A round's recheck leaves that read to
    /// the closing passes, each of which compares the threads again: a
    /// table the leader installed ahead of a round's comparisons is
    /// installed ahead of theirs. Without [`Facts::kcmp`] the comparisons
    /// place no thread, so every process with a witness takes that read in
    /// each closing pass. The recheck makes no comparison for it.
    ///
    /// Then lists the process's threads again and reads the table of each
    /// thread no earlier listing named, until a listing names no new one. A
    /// thread on a private table that starts another thread after the first
    /// listing and exits hands its table to a thread that listing lacks, and
    /// its own table reads `ENOENT`. The host can give a departed thread's
    /// ID to a thread started later, so a listed ID counts as a thread an
    /// earlier listing named only while the walk can tell it is that
    /// thread: for the first listing, while its thread started before the
    /// walk; for a relisting, while its thread started in the clock tick
    /// that relisting read for it; and for either, while the host has
    /// started no task since that listing, by the last task ID it gave. A
    /// start tick that cannot be read, as once a thread is gone, matches no
    /// tick. A thread that takes a departed thread's ID in the tick that
    /// thread started in is not told apart from it. After
    /// [`THREAD_RELISTS`] listings that each named a new thread, the walk
    /// fails. The calling process, where [`Os::own_process`] names it, is
    /// not listed again: its walker threads share its leader's table. The
    /// table under its ID is not read again either, on the premise the
    /// module documentation states: its leader installs no table of its own
    /// while the walk runs. A process that a table of another PID namespace
    /// lists under the calling process's number is rechecked as any other.
    /// Until the cursor cycles back to the ID read after a listing, a
    /// matching ID rules out a task start between the two readings.
    ///
    /// Exec terminates the process's other threads. Each process-ID table
    /// read follows a thread listing whose (thread ID, start tick) pairs
    /// serve as witnesses. Before any such read, the witness set contains
    /// only the witness thread, if one exists. A listing with no new thread
    /// ends the recheck if a listed thread predates the walk or every
    /// witness appears with its recorded start tick. Otherwise, the walk
    /// repeats the process-ID table read and thread listing; the listing
    /// counts toward [`THREAD_RELISTS`]. Threads created after a
    /// witness-free read share or copy the table read at that point. If a
    /// witness exits and no thread predating the walk remains, the check
    /// requires one additional listing and process-ID table read.
    ///
    /// With [`Facts::kcmp`] set, the recheck uses `kcmp` to compare each
    /// newly listed thread's table with the leader's, and skips the read of
    /// a thread that shares it while one witness, or one listed thread that
    /// predates the walk, has its recorded start tick after the
    /// comparisons. That thread shows that the comparisons were with the
    /// leader whose table a read the walk made under the process's ID
    /// covered, and the read covers the threads that share the table. A
    /// leader that has moved onto a table of its own since that read is met
    /// by the comparisons of the next closing pass. The recheck reads the
    /// table of every other newly listed thread. The next listing rechecks
    /// the thread ID regardless of the `kcmp` result.
    fn recheck(&mut self, leader: &Leader) {
        let pid = leader.pid;
        if Some(pid) == self.os.own_process() {
            return;
        }
        let listed = leader.listed.get().cloned().unwrap_or_default();
        let witness = listed
            .first()
            .filter(|_| self.facts.begun.is_some())
            .and_then(|&tid| Some((tid, self.os.started(pid, tid)?)))
            .filter(|&(_, tick)| self.before_walk(tick));
        // The witness's start tick, read behind the comparisons of
        // `Walker::threads`, shows that the thread they compared is the one
        // from before the walk. Where they placed neither it nor, ahead of
        // every thread that started in the walk, another thread from before
        // the walk on the leader's table, the leader may have moved onto a
        // table of its own, and a closing pass reads the table under the
        // process's ID once more. A round leaves that read to the closing
        // passes: a table installed ahead of a round's comparisons is
        // installed ahead of theirs.
        if self.closing
            && let Some((first, _)) = witness
            && !self.shown(leader, first)
        {
            self.descriptors(&format!("{pid}/fd"), None);
        }
        let mut reread = witness.is_none();
        let mut before: Vec<(u32, u64)> = witness.into_iter().collect();
        // Each thread a relisting named, with the clock tick read for it
        // and the last task ID read after that listing, each when read.
        let mut relisted: Vec<(u32, Option<u64>, Option<u32>)> = Vec::new();
        for _ in 0..THREAD_RELISTS {
            let (tids, failure) = self.tids(pid);
            if let Some(cause) = failure {
                self.fail(cause);
            }
            let ticks: Vec<(u32, Option<u64>)> = tids
                .into_iter()
                .map(|tid| (tid, self.os.started(pid, tid)))
                .collect();
            let mut now = None;
            let mut started = Vec::new();
            for &(tid, since) in &ticks {
                if listed.contains(&tid) && since.is_some_and(|tick| self.before_walk(tick)) {
                    continue;
                }
                if since.is_some()
                    && relisted
                        .iter()
                        .any(|named| (named.0, named.1) == (tid, since))
                {
                    continue;
                }
                let now = *now.get_or_insert_with(|| self.os.last_task());
                let quiet = |last: Option<u32>| last.is_some() && last == now;
                if listed.contains(&tid) && quiet(leader.last)
                    || relisted
                        .iter()
                        .any(|named| named.0 == tid && quiet(named.2))
                {
                    continue;
                }
                started.push((tid, since, now));
            }
            if started.is_empty() && !reread && self.unexeced(&before, &ticks) {
                return;
            }
            // A successful comparison establishes table sharing only at the
            // instant of the comparison. An exec ends the process's other
            // threads before it swaps the table under the process's ID. A
            // witness of the last read under that ID that is present after
            // the comparisons therefore shows that they were with the leader
            // whose table that read covered, and a thread that started
            // before the walk shows it of the leader's first read. A leader
            // that has moved onto a table of its own since is met by the
            // comparisons of the next closing pass.
            let witnesses: Vec<(u32, u64)> = ticks
                .iter()
                .filter_map(|&(tid, tick)| Some((tid, tick?)))
                .filter(|&(_, tick)| self.before_walk(tick))
                .chain(before.iter().copied())
                .collect();
            let compared = self.facts.kcmp && !witnesses.is_empty();
            let shared: Vec<bool> = started
                .iter()
                .map(|&(tid, _, _)| compared && self.os.shares_leader_table(pid, tid))
                .collect();
            let unchanged = shared.contains(&true)
                && witnesses
                    .iter()
                    .any(|&(tid, tick)| self.os.started(pid, tid) == Some(tick));
            for (&(tid, _, _), shared) in started.iter().zip(shared) {
                if !(unchanged && shared) {
                    self.descriptors(&format!("{pid}/task/{tid}/fd"), None);
                }
            }
            if reread || started.is_empty() {
                before = ticks
                    .iter()
                    .filter_map(|&(tid, tick)| Some((tid, tick?)))
                    .collect();
                self.descriptors(&format!("{pid}/fd"), None);
            }
            reread = false;
            relisted.append(&mut started);
        }
        self.fail(Unanswered::Threads);
    }

    /// Whether a thread from before the walk shows which table the ID of
    /// `leader`'s process names: the comparisons of [`Walker::threads`]
    /// placed a thread on the leader's table, and that thread is `witness`,
    /// which the caller found present with a start tick before the walk,
    /// or is present now with such a tick. Either tick is read behind the
    /// comparisons, so the thread they compared is the one from before the
    /// walk.
    fn shown(&self, leader: &Leader, witness: u32) -> bool {
        match leader.sharer.load(Ordering::Acquire) {
            0 => false,
            tid => tid == witness || self.predates_walk(leader.pid, tid),
        }
    }

    fn unexeced(&self, before: &[(u32, u64)], ticks: &[(u32, Option<u64>)]) -> bool {
        ticks
            .iter()
            .any(|&(_, tick)| tick.is_some_and(|tick| self.before_walk(tick)))
            || before
                .iter()
                .all(|&(tid, tick)| ticks.contains(&(tid, Some(tick))))
    }

    /// Stats `pid`'s `task` directory, through which the walk lists the
    /// process's threads, before the read of its leader's table. The stat's
    /// result selects no read: the walk goes on to read the leader's table
    /// and to list the threads whatever the stat reported. The stat guards
    /// the walk's answer against a `task` directory it cannot stat: while
    /// the process is present, a failure other than `ENOENT` fails the
    /// walk, even one that has passed by the time the walk lists the
    /// threads, so the walk answers only when it could stat the `task`
    /// directory of every process present. The process vanished when its
    /// own directory then reports `ENOENT`, whatever error the stat
    /// reported, and that error is dropped: procfs answers `ESRCH` for a
    /// path under the directory of a process released during the lookup.
    /// No later lookup under that directory makes this second stat.
    fn stat_tasks(&mut self, pid: u32) {
        let Ok(task) = CString::new(format!("{pid}/task")) else {
            return;
        };
        if let Err(error) = self.os.status(&task)
            && !self.released(pid)
        {
            self.note(&error);
        }
    }

    /// Whether the host has released `pid`: its directory reports `ENOENT`.
    fn released(&self, pid: u32) -> bool {
        CString::new(pid.to_string()).is_ok_and(|process| {
            self.os
                .status(&process)
                .is_err_and(|error| error.raw_os_error() == Some(libc::ENOENT))
        })
    }

    /// Whether thread `tid` of `pid` is present and started in a clock tick
    /// before the one the walk began in, which proves it started before the
    /// walk.
    fn predates_walk(&self, pid: u32, tid: u32) -> bool {
        self.facts.begun.is_some()
            && self
                .os
                .started(pid, tid)
                .is_some_and(|started| self.before_walk(started))
    }

    fn before_walk(&self, started: u64) -> bool {
        self.facts.begun.is_some_and(|begun| started < begun)
    }

    /// The IDs of `pid`'s threads other than its leader, empty when it has
    /// one thread, and beside them the cause a failure to stat or list
    /// `<pid>/task` fails the walk with: none where nothing failed or the
    /// error is the `ENOENT` of a process that vanished.
    ///
    /// The kernel resumes a listing by count once a thread it stood on has
    /// exited, and so passes over a thread that stays when threads exit
    /// during the listing. A listing is kept only when it names as many tasks
    /// as the directory's link count reports both before and after it, which
    /// no listing a single exit shortened does. The directory is listed
    /// again otherwise, up to [`LISTINGS`] times, and the cause is then
    /// [`Unanswered::Threads`].
    fn tids(&mut self, pid: u32) -> (Vec<u32>, Option<Unanswered>) {
        let Ok(task) = CString::new(format!("{pid}/task")) else {
            return (Vec::new(), None);
        };
        let mut links = match self.os.status(&task) {
            Ok(task) => task.links,
            Err(error) => return (Vec::new(), cause_of(&error)),
        };
        for _ in 0..LISTINGS {
            if links <= TASK_LINKS + 1 {
                return (Vec::new(), None);
            }
            let threads = match self.os.open(&task) {
                Ok(threads) => threads,
                Err(error) => return (Vec::new(), cause_of(&error)),
            };
            let mut tids = Vec::new();
            let mut tasks: libc::nlink_t = 0;
            let mut records = std::mem::take(&mut self.records);
            let listed = self.os.entries(&threads, &mut records, |name| {
                if let Some(tid) = decimal(name) {
                    tasks += 1;
                    tids.extend((tid != pid).then_some(tid));
                }
            });
            self.records = records;
            if let Err(error) = listed {
                return (tids, cause_of(&error));
            }
            let after = match self.os.status(&task) {
                Ok(task) => task.links,
                Err(error) => return (tids, cause_of(&error)),
            };
            if after == links && tasks + TASK_LINKS == links {
                return (tids, None);
            }
            links = after;
            yield_now();
        }
        (Vec::new(), Some(Unanswered::Threads))
    }

    /// Reads one queued share, and reports whether the queue held one. When
    /// it was the last share of a leader's table, reads that process's other
    /// threads now if `now` is set, and otherwise queues them.
    fn read_share(&mut self, now: bool) -> bool {
        let Some(share) = self.queue.pop(&self.queue.shares) else {
            return false;
        };
        let through = match (&share.leader, share.via) {
            (Some(leader), Some(tid)) => self.read_through(leader.pid, tid, &share.names),
            _ => false,
        };
        if !through {
            for name in &share.names {
                self.read(&share.table, name);
            }
        }
        self.listed(&share.table, &share.listing);
        if let Some(leader) = &share.leader {
            self.read_of(leader, now);
        }
        self.queue.finish();
        true
    }

    /// Queues all but the first [`SHARE`] descriptors of the table at `path`
    /// in the process table, reads those first ones, then reads queued
    /// shares while the queue holds more than one per walker. Without a
    /// `leader` to count its shares, as when the recheck reads a table, it
    /// reads every descriptor of the table itself, so the recheck lists the
    /// process's threads again only once the table is read. A queued share
    /// keeps its table open, so the open tables stay within about three per
    /// walker however many threads a process has: the queued shares', the
    /// `task` directory each walker lists threads from, and the one table
    /// each lists or reads a share of. With `reports_count` set, a table of
    /// size zero is skipped unopened. Once this walker and the walkers of the
    /// queued shares have read every descriptor of the first listing, the
    /// table is listed again for numbers the first listing did not return.
    fn descriptors(&mut self, path: &str, leader: Option<&Arc<Leader>>) {
        let Ok(path) = CString::new(path) else {
            return;
        };
        let mut size = 0;
        if self.facts.reports_count {
            match self.os.status(&path) {
                Ok(table) if table.size == 0 => return,
                Ok(table) => size = usize::try_from(table.size).unwrap_or(0),
                Err(_) => {}
            }
        }
        // The threads a leader table's shares are read through. Listing them
        // is an optimization alone, so a failure leaves the shares to the
        // leader's directory. A thread's own table is read through its own
        // directory.
        let mut via = Vec::new();
        if self.facts.kcmp
            && size > SHARE
            && let Some(leader) = leader
            && leader.listed.get().is_none()
        {
            via = self.tids(leader.pid).0;
        }
        let mut shares = 0;
        let descriptors = match self.os.open(&path) {
            Ok(descriptors) => Arc::new(descriptors),
            Err(error) => return self.note(&error),
        };
        let mut own: Vec<CString> = Vec::new();
        let mut rest: Vec<CString> = Vec::new();
        let listing = Arc::new(FirstListing {
            unread: AtomicUsize::new(1),
        });
        let mut records = std::mem::take(&mut self.records);
        let listed = self.os.entries(&descriptors, &mut records, |name| {
            if decimal(name).is_none() {
                return;
            }
            if own.len() < SHARE || leader.is_none() {
                own.push(name.to_owned());
                return;
            }
            rest.push(name.to_owned());
            if rest.len() == SHARE {
                let through = (!via.is_empty()).then(|| via[shares % via.len()]);
                self.queue
                    .share((&descriptors, &listing), &mut rest, leader, through);
                shares += 1;
            }
        });
        self.records = records;
        if let Err(error) = listed {
            self.note(&error);
        }
        if !rest.is_empty() {
            let through = (!via.is_empty()).then(|| via[shares % via.len()]);
            self.queue
                .share((&descriptors, &listing), &mut rest, leader, through);
        }
        for name in &own {
            self.read(&descriptors, name);
        }
        self.listed(&descriptors, &listing);
        drop(descriptors);
        while self.queue.shares.len.load(Ordering::Acquire) > self.facts.walkers {
            if !self.read_share(false) {
                break;
            }
        }
    }

    /// Reads `names` of `pid`'s leader's table through the `fd` directory of
    /// its thread `tid`, and keeps the result only when `kcmp` then reports
    /// that `tid` uses the leader's table and `tid` still names a thread
    /// that started before the walk. A thread that leaves its leader's
    /// table never uses it again, so the result is the leader's table's.
    /// The start time ties the comparison to the thread whose directory was
    /// read: the directory of a thread that exited answers `ENOENT` for
    /// every name, and a thread that took its ID since then started during
    /// the walk. Reports whether the result was kept.
    fn read_through(&mut self, pid: u32, tid: u32, names: &[CString]) -> bool {
        let Ok(path) = CString::new(format!("{pid}/task/{tid}/fd")) else {
            return false;
        };
        let Ok(table) = self.os.open(&path) else {
            return false;
        };
        let (found, failed) = (self.found.len(), self.failed);
        for name in names {
            self.read(&table, name);
        }
        let kept = self.os.shares_leader_table(pid, tid) && self.predates_walk(pid, tid);
        if !kept {
            self.found.truncate(found);
            self.failed = failed;
        }
        kept
    }

    /// Ends one read of `table`'s first listing, and when it was the last,
    /// lists the table again and reads every number that listing returns.
    fn listed(&mut self, table: &O::Table, listing: &FirstListing) {
        if listing.unread.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.relist(table);
        }
    }

    /// Lists `table` again and reads every descriptor that listing returns,
    /// then lists it again and reads each descriptor whose number no
    /// earlier listing returned, until a listing returns no such number.
    /// Each listing follows every read this walker made of the listings
    /// before it, so a descriptor the process moved to a new number before
    /// the last listing is read under that number. A descriptor that a read
    /// here finds vanished may sit at a number already read, which then
    /// held another file, so the next listing reads every number it returns
    /// again. Fails the walk when [`RELISTS`] listings each returned an
    /// unread number.
    fn relist(&mut self, table: &O::Table) {
        let mut records = std::mem::take(&mut self.records);
        let mut settled = false;
        let mut seen = HashSet::new();
        let mut moved = false;
        for _ in 0..RELISTS {
            if std::mem::take(&mut moved) {
                seen.clear();
            }
            let mut unread: Vec<CString> = Vec::new();
            let listed = self.os.entries(table, &mut records, |name| {
                if decimal(name).is_some_and(|fd| seen.insert(fd)) {
                    unread.push(name.to_owned());
                }
            });
            if let Err(error) = listed {
                self.note(&error);
            }
            if unread.is_empty() {
                settled = true;
                break;
            }
            for name in &unread {
                self.vanished = false;
                self.read(table, name);
                moved |= self.vanished;
            }
        }
        self.records = records;
        if !settled {
            self.fail(Unanswered::Descriptors);
        }
    }

    /// Keeps the node of descriptor `name` in `table` when it matches, and
    /// records a descriptor that vanished.
    fn read(&mut self, table: &O::Table, name: &CStr) {
        match self.os.node(table, name) {
            Ok(Some(node)) if (self.matches)(node) => self.found.push(node),
            Ok(_) => {}
            Err(error) => {
                self.vanished |= error.raw_os_error() == Some(libc::ENOENT);
                self.note(&error);
            }
        }
    }

    /// Fails the walk for any error but `ENOENT`, which a process or
    /// descriptor that vanished during the walk reports.
    fn note(&mut self, error: &io::Error) {
        if let Some(cause) = cause_of(error) {
            self.fail(cause);
        }
    }

    /// Fails the walk with `cause`, unless an earlier failure of this
    /// walker gave it one.
    fn fail(&mut self, cause: Unanswered) {
        self.failed.get_or_insert(cause);
    }
}

/// The cause a failed read gives a walk: [`Unanswered::Unread`], and none
/// for `ENOENT`, which a process or descriptor that vanished during the
/// walk reports.
fn cause_of(error: &io::Error) -> Option<Unanswered> {
    (error.raw_os_error() != Some(libc::ENOENT)).then_some(Unanswered::Unread)
}

/// An open directory, read through its descriptor.
pub(super) struct Directory(OwnedFd);

impl From<fs::File> for Directory {
    fn from(directory: fs::File) -> Self {
        Self(OwnedFd::from(directory))
    }
}

impl Directory {
    /// Opens `path`, relative to the directory `at` unless absolute.
    pub(super) fn open(at: RawFd, path: &CStr) -> io::Result<Self> {
        // SAFETY: `path` is NUL-terminated and `at` is an open directory or `AT_FDCWD`.
        let fd = unsafe {
            libc::openat(
                at,
                path.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a nonnegative result is a descriptor this process now owns.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// The status the kernel reports for `path` relative to this directory,
    /// or the error when it cannot be read.
    pub(super) fn stat_of(&self, path: &CStr) -> io::Result<libc::stat> {
        self.stat_with(path, 0)
    }

    /// Like [`stat_of`](Self::stat_of), except that a symbolic link at
    /// `path` reports its own status.
    pub(super) fn entry_stat_of(&self, path: &CStr) -> io::Result<libc::stat> {
        self.stat_with(path, libc::AT_SYMLINK_NOFOLLOW)
    }

    fn stat_with(&self, path: &CStr, flags: c_int) -> io::Result<libc::stat> {
        let mut stat = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `path` is NUL-terminated and `stat` is writable for one `stat` record.
        let result =
            unsafe { libc::fstatat(self.as_raw_fd(), path.as_ptr(), stat.as_mut_ptr(), flags) };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a zero result means the kernel filled the whole record.
        Ok(unsafe { stat.assume_init() })
    }

    /// `status` can read the directory's metadata even when the caller
    /// lacks search permission on the directory. Looking up `.` through
    /// [`stat_of`](Self::stat_of) requires that permission.
    pub(super) fn status(&self) -> io::Result<libc::stat> {
        let mut stat = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `stat` is writable for one `stat` record.
        if unsafe { libc::fstat(self.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a zero result means the kernel filled the whole record.
        Ok(unsafe { stat.assume_init() })
    }

    /// The length of the text the symbolic link `name` of this directory
    /// holds, and that text in `target` up to `target`'s length: a longer
    /// text fills `target` and reports `target`'s length.
    ///
    /// # Errors
    ///
    /// The `readlinkat` error.
    pub(super) fn link(&self, name: &CStr, target: &mut [u8]) -> io::Result<usize> {
        // SAFETY: `name` is NUL-terminated and `target` is writable for its
        // length, which bounds what the kernel writes.
        let length = unsafe {
            libc::readlinkat(
                self.as_raw_fd(),
                name.as_ptr(),
                target.as_mut_ptr().cast(),
                target.len(),
            )
        };
        usize::try_from(length).map_err(|_| io::Error::last_os_error())
    }

    /// Calls `visit` with each entry name except `.` and `..`, in the order
    /// the kernel lists them, from the directory's first entry until the
    /// listing ends, so a second call lists the directory again. A failed
    /// seek or read returns its error and a malformed record `InvalidData`.
    /// If `records.len()` exceeds `c_int::MAX`, `entries` returns an error
    /// after the seek and before any read.
    fn entries(&self, records: &mut [u8], visit: impl FnMut(&CStr)) -> io::Result<()> {
        // SAFETY: `lseek` takes no memory arguments.
        if unsafe { libc::lseek(self.as_raw_fd(), 0, libc::SEEK_SET) } < 0 {
            return Err(io::Error::last_os_error());
        }
        self.rest(records, visit)
    }

    /// Calls `visit` with each entry name except `.` and `..`, in the order
    /// the kernel lists them, from where the directory's last read ended
    /// until the listing ends: every entry of a directory just opened. A
    /// failed read returns its error and a malformed record `InvalidData`.
    /// If `records.len()` exceeds `c_int::MAX`, `rest` returns an error
    /// before reading.
    pub(super) fn rest(&self, records: &mut [u8], mut visit: impl FnMut(&CStr)) -> io::Result<()> {
        let malformed = || io::Error::from(io::ErrorKind::InvalidData);
        let capacity = read_count(records.len())?;
        loop {
            let address = records.as_mut_ptr().expose_provenance() as Word;
            // SAFETY: `getdents64` takes the descriptor, which the borrow of
            // `self` keeps open, and the capacity by value. It writes into
            // at most `capacity` bytes at `address`, the start of `records`,
            // and `capacity` equals `records.len()`. The exclusive borrow
            // keeps `records` writable across the call, and `getdents64`
            // accesses `records` only during the call. The returned count
            // of bytes holds whole `linux_dirent64` records. When the
            // read returns entries, the next read on the same open file
            // description resumes after the last returned entry.
            let filled = unsafe {
                raw(
                    libc::SYS_getdents64,
                    [Word::from(self.as_raw_fd()), address, capacity, 0, 0, 0],
                )
            };
            let Ok(filled) = usize::try_from(filled) else {
                return Err(io::Error::last_os_error());
            };
            if filled == 0 {
                return Ok(());
            }
            let mut record = 0;
            while record < filled {
                let rest = &records[record..filled];
                let length = rest
                    .get(RECORD_LENGTH..RECORD_LENGTH + 2)
                    .map(|bytes| usize::from(u16::from_ne_bytes([bytes[0], bytes[1]])))
                    .filter(|length| *length > RECORD_NAME)
                    .ok_or_else(malformed)?;
                let name = rest
                    .get(RECORD_NAME..length)
                    .and_then(|name| CStr::from_bytes_until_nul(name).ok())
                    .ok_or_else(malformed)?;
                if name != c"." && name != c".." {
                    visit(name);
                }
                record += length;
            }
        }
    }
}

impl AsRawFd for Directory {
    fn as_raw_fd(&self) -> c_int {
        self.0.as_raw_fd()
    }
}

/// The count word of a `getdents64` read into `length` bytes. Linux keeps
/// its remaining count in a signed `int`, so when `length` exceeds
/// `c_int::MAX`, `read_count` returns an error.
fn read_count(length: usize) -> io::Result<Word> {
    c_int::try_from(length)
        .map(Word::from)
        .map_err(io::Error::other)
}

/// Whether `proc` numbers tasks as this process's PID namespace does, so
/// `kcmp` resolves its process and thread IDs to the tasks it lists. procfs
/// lists a task's thread-group ID (`NStgid`) in each PID namespace from the
/// mount's down to the task's own, so a single entry equal to this process's
/// ID identifies this process's namespace.
pub(super) fn numbers_tasks_as_kcmp(proc: &Path) -> bool {
    let own = std::process::id().to_string();
    Host::bytes_of(&proc.join("self/status"), STATUS_BYTES).is_some_and(|status| {
        Host::status_field(&status, "NStgid:")
            .is_some_and(|ids| ids.split_whitespace().eq([own.as_str()]))
    })
}

/// Whether `proc` places this process in the initial user namespace and its
/// `thread-self/status` reports `CAP_SYS_PTRACE` in the calling thread's
/// effective set (`CapEff`, in hexadecimal). `self/status` reports the set
/// of the process's first thread, which another thread can differ from. The
/// kernel gives the initial namespace's `ns/user` file the fixed inode
/// `PROC_USER_INIT_INO`; every other user namespace has an ordinary one, and
/// `CapEff` counts only in the reader's own namespace. An unreadable
/// namespace file or a missing or malformed line reports `false`. The
/// in-use check asks this ahead of its first ring reading, and each walk
/// asks it again of the thread that calls it.
pub(super) fn traces_every_process(proc: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const PROC_USER_INIT_INO: u64 = 0xEFFF_FFFD;
    let initial =
        fs::metadata(proc.join("self/ns/user")).is_ok_and(|meta| meta.ino() == PROC_USER_INIT_INO);
    initial
        && Host::bytes_of(&proc.join("thread-self/status"), STATUS_BYTES).is_some_and(|status| {
            Host::status_field(&status, "CapEff:")
                .and_then(|set| u64::from_str_radix(set.trim(), 16).ok())
                .is_some_and(|set| set & (1 << CAP_SYS_PTRACE) != 0)
        })
}

/// Converts the uptime `proc`'s `uptime` reports to whole boot-clock ticks
/// at the kernel's tick rate, as [`uptime_ticks`] does, or `None` when the
/// file is unreadable or not UTF-8, or when [`uptime_ticks`] refuses its
/// text or the tick rate. procfs counts a task's start time in the same
/// ticks on the same clock.
pub(crate) fn boot_ticks(proc: &Path) -> Option<u64> {
    let uptime = Host::read(&proc.join("uptime"))?;
    // SAFETY: `sysconf` reads a constant and has no memory arguments.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    uptime_ticks(&uptime, hz)
}

/// The boot-clock ticks at `hz` ticks a second of the uptime whose first
/// field `uptime` holds as `<seconds>.<hundredths>`: ASCII digits, a dot and
/// exactly two ASCII digits. The result is `floor((seconds * 100 +
/// hundredths) * hz / 100)`, or `None` for other text, a tick rate below
/// one, or a seconds value, `seconds * 100`, its sum with the hundredths or
/// that sum times `hz` past `u64::MAX`.
pub(crate) fn uptime_ticks(uptime: &str, hz: libc::c_long) -> Option<u64> {
    let field = uptime.trim_start();
    let bytes = field.as_bytes();
    let dot = bytes.iter().position(|byte| !byte.is_ascii_digit())?;
    let (seconds, rest) = bytes.split_at(dot);
    // The field ends after the second hundredths digit, at the text's end
    // or a whitespace character.
    let [b'.', tens @ b'0'..=b'9', ones @ b'0'..=b'9', ..] = *rest else {
        return None;
    };
    if seconds.is_empty()
        || !field[dot + 3..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    {
        return None;
    }
    let hz = u64::try_from(hz).ok().filter(|&hz| hz > 0)?;
    let seconds = seconds.iter().try_fold(0u64, |seconds, &digit| {
        seconds
            .checked_mul(10)?
            .checked_add(u64::from(digit - b'0'))
    })?;
    let hundredths = u64::from(tens - b'0') * 10 + u64::from(ones - b'0');
    let centiseconds = seconds.checked_mul(100)?.checked_add(hundredths)?;
    Some(centiseconds.checked_mul(hz)? / 100)
}

/// The last task ID given, from the text of `loadavg`: the fifth field.
fn last_task(loadavg: &str) -> Option<u32> {
    loadavg.split_whitespace().nth(4)?.parse().ok()
}

/// The tasks entered in the process table since boot, from the text of
/// `stat`: the number on its `processes` line. The kernel adds one to it
/// as it enters a task, a thread included, under the lock that makes the
/// task visible to a listing.
pub(super) fn entered(stat: &str) -> Option<u64> {
    let count = stat
        .lines()
        .find_map(|line| line.strip_prefix("processes "))?;
    count.trim().parse().ok()
}

/// The `stat` entry of thread `tid` of `pid` under the process table at
/// `proc`, or `None` when it cannot be read. The entry is read as bytes:
/// the command name can lie outside UTF-8, and the fields after it do not.
/// Each run of bytes outside UTF-8 reads as replacement characters.
fn task_stat(proc: &Path, pid: u32, tid: u32) -> Option<String> {
    let mut stat = Vec::new();
    Host::stream(&proc.join(format!("{pid}/task/{tid}/stat")), |bytes| {
        stat.extend_from_slice(bytes);
    })?;
    let lossy =
        |error: std::string::FromUtf8Error| String::from_utf8_lossy(error.as_bytes()).into_owned();
    Some(String::from_utf8(stat).unwrap_or_else(lossy))
}

/// The clock tick since boot the leader of `pid` started in, from the
/// leader's `stat` entry under the process table at `proc`, whatever the
/// leader's state; `None` when the entry cannot be read.
pub(super) fn leader_start_tick(proc: &Path, pid: u32) -> Option<u64> {
    start_tick_field(&task_stat(proc, pid, pid)?)
}

/// Returns the task's start time in clock ticks since boot from its `stat`
/// line, whatever the task's state: field 22 overall, the 20th field after
/// the command name, which ends at the line's last `)` and can hold spaces.
/// An exec by another thread of the process leaves the leader's start time
/// to the thread that takes the leader's ID.
fn start_tick_field(stat: &str) -> Option<u64> {
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    fields.nth(19)?.parse().ok()
}

/// Returns the start time [`start_tick_field`] reads from the task's
/// `stat` line while the task has not exited. A task that has exited,
/// in state `Z` or `X`, reports `None`: between an exec's ID swap and its
/// release of the old leader, the exec'ing thread's former ID names that
/// leader, a zombie until the exec marks it dead. A zombie thread that
/// awaits its tracer reports `None` too, and the walk then reads every
/// table of its process.
fn start_ticks(stat: &str) -> Option<u64> {
    let state = stat.rsplit_once(')')?.1.split_whitespace().next()?;
    if matches!(state, "X" | "Z") {
        return None;
    }
    start_tick_field(stat)
}

/// Whether thread `tid` of process `pid` uses its leader's descriptor table,
/// as `kcmp` reports. A failed comparison, as for an exited thread or a
/// kernel built without `kcmp`, reports `false`, so the thread's table is
/// read.
pub(super) fn shares_leader_table(pid: u32, tid: u32) -> bool {
    // SAFETY: `kcmp` takes each argument by value: the two task IDs, the
    // type `KCMP_FILES` and two zero indexes, which that type leaves unread.
    // With `KCMP_FILES`, `kcmp` returns zero exactly when the two tasks
    // share a file descriptor table.
    let order = unsafe {
        raw(
            libc::SYS_kcmp,
            [
                Word::from(pid),
                Word::from(tid),
                Word::from(KCMP_FILES),
                0,
                0,
                0,
            ],
        )
    };
    order == 0
}

/// The value of a name made only of decimal digits that fits a `u32`.
fn decimal(name: &CStr) -> Option<u32> {
    let digits = name.to_bytes();
    (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
        .then(|| std::str::from_utf8(digits).ok()?.parse().ok())
        .flatten()
}
