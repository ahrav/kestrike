//! A task that holds the only descriptor on a namespace before the process
//! table lists it keeps the namespace in use.
//!
//! The host copies a descriptor table for a new task that will not share
//! its parent's, and enters the task in the process table, or among its
//! process's threads, only later. Between the two no listing names the
//! task, and its copy holds each descriptor the table held when copied.
//! When the table it was copied from then closes a descriptor, the task
//! alone holds it, as a plain descriptor, beside which the kernel grants
//! the check's exclusive open of the namespace.
//!
//! Each history here starts with one process that holds the namespace
//! open. As the walk begins, the host has copied that process's table for
//! a task, and the process closes its descriptor, so the walk reads the
//! process's table without it. The host enters the task behind the walk's
//! second listing of the process table: as a process of its own in one
//! history, and as a thread of the first process, on a table of its own,
//! in the other. That listing names no new process and ends the walk's
//! rounds, and the first process's threads were last listed before it. In
//! a third history the host enters the process behind the walk's third
//! listing, the first closing pass's, so only the count of entered tasks,
//! which the host moves as it enters the process, shows that the pass
//! missed a task. In a fourth history no task holds the namespace, and the
//! host enters a task behind the listing of every closing pass of the
//! walk, so the count of entered tasks moves across each of the walk's 300
//! windows and the check has no answer.
//!
//! The namespace is in use at every instant of the first three histories,
//! so the walk's answer must hold its node and [`Host::check_unused`] must
//! refuse with `InUse`.
//!
//! The fixture's process table is a directory tree, so the tests script the
//! host's steps at the check's own reads. `uptime`, which the walk reads
//! once as it begins, and the first process's leader `stat`, which each
//! listing of the process table reads after it has read the table's
//! entries, are FIFOs: a read of one waits until [`played`]'s writer has
//! made that read's change.

use std::fs;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::binder::BindError;
use super::fixture::{Fixture, make_fifo, release};
use super::host::Host;
use super::identity::IdentityError;
use super::tool_tests::refuse;
use super::walk::{Node, PLANTED_ENTRY};
use crate::exact_child;

/// The process that holds the namespace open when the check begins.
pub(super) const HOLDER: u32 = 4242;
/// The ID of the task the host enters behind one of the walk's listings:
/// a process of its own, or a thread of [`HOLDER`].
pub(super) const ENTERED: u32 = 4243;
/// The fixture's uptime, 10,000 clock ticks, and a later tick, in which the
/// entered task starts.
pub(super) const UPTIME: &str = "100.00 400.00\n";
pub(super) const ENTERED_TICK: u64 = 10_001;
/// Bounds the fresh child of the history in which the host enters a task
/// in every window of the walk: one check that makes 300 closing passes
/// over a table of one process, with each wait answered at once.
const CHILD_DEADLINE: Duration = Duration::from_secs(60);

/// One change the host makes at a read of the check: the read of `path`
/// waits until `change` has run, and then reads `text`. Where `copied` is
/// set, the read has `text` ahead of `change` and ends behind it.
pub(super) struct Step<'s> {
    path: PathBuf,
    text: String,
    change: Box<dyn FnOnce() + Send + 's>,
    copied: bool,
}

impl<'s> Step<'s> {
    pub(super) fn at(path: &Path, text: &str, change: impl FnOnce() + Send + 's) -> Self {
        Self {
            path: path.to_owned(),
            text: text.to_owned(),
            change: Box::new(change),
            copied: false,
        }
    }

    /// A change the host makes behind its answer: the kernel has copied
    /// `text` to the read of `path` when `change` runs, and the read ends
    /// once it has run. `text` is at most a pipe's buffer.
    pub(super) fn behind(path: &Path, text: &str, change: impl FnOnce() + Send + 's) -> Self {
        Self {
            copied: true,
            ..Self::at(path, text, change)
        }
    }
}

/// Runs `check` beside a writer that makes each of `steps` at the check's
/// next read of that step's path, in order, and returns the check's result
/// with the number of steps made. Before a step's read ends, its path
/// holds what the next read of it finds: the FIFO of the next step when
/// that step names the same path, and otherwise a plain file of the step's
/// text. A step whose read the check never makes stays unmade.
pub(super) fn played<R>(steps: Vec<Step<'_>>, check: impl FnOnce() -> R) -> (R, usize) {
    let staged = |path: &Path| {
        let mut name = path.file_name().unwrap().to_owned();
        name.push(".staged");
        path.with_file_name(name)
    };
    let paths: Vec<PathBuf> = steps.iter().map(|step| step.path.clone()).collect();
    make_fifo(&paths[0]);
    let ended = AtomicBool::new(false);
    thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut made = 0;
            let mut steps = steps.into_iter().peekable();
            while let Some(step) = steps.next() {
                let opened = fs::OpenOptions::new().write(true).open(&step.path);
                let Ok(mut sink) = opened else { break };
                if ended.load(Ordering::SeqCst) {
                    break;
                }
                if step.copied {
                    let _sent = sink.write_all(step.text.as_bytes());
                }
                (step.change)();
                let next = steps.peek().map(|next| next.path.clone());
                let stage = staged(&step.path);
                if next.as_ref() == Some(&step.path) {
                    make_fifo(&stage);
                } else {
                    fs::write(&stage, &step.text).unwrap();
                }
                fs::rename(&stage, &step.path).unwrap();
                if let Some(next) = next.filter(|next| *next != step.path) {
                    make_fifo(&next);
                }
                if !step.copied {
                    let _sent = sink.write_all(step.text.as_bytes());
                }
                made += 1;
            }
            made
        });
        let checked = panic::catch_unwind(AssertUnwindSafe(check));
        // A step still waiting for its read opens here and stays unmade.
        ended.store(true, Ordering::SeqCst);
        let _readers: Vec<_> = paths.iter().filter_map(|path| release(path)).collect();
        let made = writer.join().unwrap();
        match checked {
            Ok(checked) => (checked, made),
            Err(raised) => panic::resume_unwind(raised),
        }
    })
}

/// How the host enters the task that holds the copied table.
#[derive(Clone, Copy)]
pub(super) enum Entry {
    /// As a process under [`ENTERED`].
    Process,
    /// As thread [`ENTERED`] of [`HOLDER`], on a table of its own.
    Thread,
}

/// What one check of the history returned, with the premise it ran on.
struct Checked<R> {
    result: R,
    /// What a check answers once the history has ended.
    after: Result<(), IdentityError>,
}

/// A fixture whose namespace `nvme1n1` the process [`HOLDER`] holds open,
/// with the namespace's node.
fn held() -> (Fixture, PathBuf) {
    let fixture = Fixture::new(4096);
    let node = fixture.host.dev.join("nvme1n1");
    fixture.open(HOLDER, &node);
    (fixture, node)
}

/// Runs `check` over the history: [`HOLDER`] holds the namespace until the
/// walk begins, and closes its descriptor there, once the host has copied
/// its table for the task. The host enters the task, as `entry` states,
/// behind the walk's listing number `behind` of the process table, and
/// counts it among the tasks entered since boot.
///
/// # Panics
///
/// When the check ended with a step of the history unmade. That step's
/// FIFO then stands at its path with no writer, and the check that follows
/// the history would wait at its read of that path without end.
fn history<R>(entry: Entry, behind: usize, check: impl FnOnce(&Fixture, &Path) -> R) -> Checked<R> {
    let (fixture, node) = held();
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the process's descriptor alone is found"
    );
    let table = fixture.host.proc.join(format!("{HOLDER}/fd"));
    assert_eq!(fs::read_link(table.join("3")).unwrap(), node, "premise");
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let mut steps = vec![Step::at(&fixture.host.proc.join("uptime"), UPTIME, || {
        fs::remove_file(table.join("3")).unwrap();
    })];
    steps.extend((1..behind).map(|_| Step::at(&stat, &started, || ())));
    steps.push(Step::at(&stat, &started, || {
        match entry {
            Entry::Process => {
                fixture.thread_started(ENTERED, ENTERED, ENTERED_TICK);
                fixture.open(ENTERED, &node);
            }
            Entry::Thread => {
                fixture.thread_started(HOLDER, ENTERED, ENTERED_TICK);
                fixture.open_on_thread(HOLDER, ENTERED, &node);
            }
        }
        fixture.file("proc/stat", "processes 2\n");
    }));
    let count = steps.len();
    let (result, made) = played(steps, || check(&fixture, &node));
    assert_eq!(
        made, count,
        "premise: the walk listed the process table as often as the history holds, and the \
         host entered the task behind the last of those listings"
    );
    let after = fixture.host.check_unused("nvme1n1").map(drop);
    Checked { result, after }
}

/// The premise of every history here that [`history`] has not asserted: a
/// check that begins once the task is listed finds the task's descriptor.
fn premises<R>(checked: &Checked<R>) {
    assert_eq!(
        checked.after,
        Err(IdentityError::InUse("nvme1n1".into())),
        "premise: the entered task holds the namespace open"
    );
}

/// The walk's answer for the namespace's node over the history in which
/// the host enters the task behind the walk's second listing.
fn walked(entry: Entry) -> Checked<(Option<Vec<Node>>, Node)> {
    history(entry, 2, |fixture, node| {
        let node = Host::node(node).unwrap();
        (fixture.host.opened(|found| found == node), node)
    })
}

/// The check's answer over the history in which the host enters the task
/// behind listing number `behind` of the walk.
fn checked(entry: Entry, behind: usize) -> Checked<Result<(), IdentityError>> {
    history(entry, behind, |fixture, _| {
        fixture.host.check_unused("nvme1n1").map(drop)
    })
}

#[test]
fn the_walk_reports_a_node_held_only_by_a_process_entered_behind_its_second_listing() {
    let walked = walked(Entry::Process);
    premises(&walked);
    let (answer, node) = walked.result;
    assert_eq!(
        answer,
        Some(vec![node]),
        "the walk answered without the node a task held throughout"
    );
}

#[test]
fn a_namespace_held_only_by_a_process_entered_behind_the_walk_s_second_listing_is_in_use() {
    let checked = checked(Entry::Process, 2);
    premises(&checked);
    assert_eq!(
        checked.result,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace in use at every instant of the check was admitted"
    );
}

#[test]
fn the_walk_reports_a_node_held_only_by_a_thread_entered_behind_its_second_listing() {
    let walked = walked(Entry::Thread);
    premises(&walked);
    let (answer, node) = walked.result;
    assert_eq!(
        answer,
        Some(vec![node]),
        "the walk answered without the node a task held throughout"
    );
}

#[test]
fn a_namespace_held_only_by_a_thread_entered_behind_the_walk_s_second_listing_is_in_use() {
    let checked = checked(Entry::Thread, 2);
    premises(&checked);
    assert_eq!(
        checked.result,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// The walk's second listing ends its rounds without the process, and the
/// first closing pass lists the process table before the host enters the
/// process. The count of entered tasks that follows that pass has moved, so
/// the walk makes a second pass, which lists the process and reads its
/// table.
#[test]
fn a_namespace_held_only_by_a_process_entered_behind_a_closing_pass_s_listing_is_in_use() {
    let checked = checked(Entry::Process, 3);
    premises(&checked);
    assert_eq!(
        checked.result,
        Err(IdentityError::InUse("nvme1n1".into())),
        "a namespace in use at every instant of the check was admitted"
    );
}

/// The walk ends only on two equal counts of the tasks the host has
/// entered. A process table whose `stat` cannot be read shows no count, so
/// the walk over it has no answer and the check cannot show the namespace
/// unused. The check's first reading of the processes is a ring reading,
/// which ends on the same count, so the check refuses under that reading's
/// label for a failed read.
#[test]
fn a_walk_over_a_process_table_that_shows_no_count_of_entered_tasks_has_no_answer() {
    let fixture = Fixture::new(4096);
    assert_eq!(
        fixture.host.opened(|_| true),
        Some(Vec::new()),
        "premise: the walk answers while the table shows the count"
    );
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise"
    );
    fs::remove_file(fixture.host.proc.join("stat")).unwrap();
    assert_eq!(fixture.host.opened(|_| true), None);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Err(IdentityError::Unverifiable("rings-unread"))
    );
}

/// The check of the history in which no task holds the namespace and the
/// host enters a task behind the listing of each closing pass of the walk.
/// The walk reads `uptime` once as it begins, which places the history's
/// steps behind the first ring reading, and lists the process table twice
/// in its rounds. Each closing pass lists it once more, and the host moves
/// its count of entered tasks behind that listing, 300 times. Returns the
/// line the tool prints for the check's refusal.
///
/// A filter answers each sleep of the calling thread with success and runs
/// none, so the wait behind a closing pass returns at once and the 300
/// windows take no time by the clock.
///
/// # Panics
///
/// When a premise fails: the check over the same table does not admit the
/// namespace while the count stands, or the check ended with a step of the
/// history unmade, as a walk that waited fewer than 300 windows leaves it.
fn checked_while_a_task_enters_in_every_window_of_the_walk() -> Result<(), String> {
    refuse(libc::SYS_clock_nanosleep, 0);
    refuse(libc::SYS_nanosleep, 0);
    let fixture = Fixture::new(4096);
    fixture.file(&format!("proc/{PLANTED_ENTRY}"), "");
    fixture.process(HOLDER);
    assert_eq!(
        fixture.host.check_unused("nvme1n1").map(drop),
        Ok(()),
        "premise: the check admits the namespace while the count of entered tasks stands"
    );
    let stat = (fixture.host.proc).join(format!("{HOLDER}/task/{HOLDER}/stat"));
    let started = fs::read_to_string(&stat).unwrap();
    let mut steps = vec![Step::at(&fixture.host.proc.join("uptime"), UPTIME, || ())];
    steps.extend((0..2).map(|_| Step::at(&stat, &started, || ())));
    let fixture = &fixture;
    steps.extend((1..=300u32).map(|window| {
        Step::at(&stat, &started, move || {
            fixture.file("proc/stat", &format!("processes {}\n", 1 + window));
        })
    }));
    let count = steps.len();
    let (checked, made) = played(steps, || fixture.host.check_unused("nvme1n1").map(drop));
    assert_eq!(
        made, count,
        "premise: the walk made its two rounds and 300 closing passes, and the host entered a \
         task behind the listing of each closing pass"
    );
    checked.map_err(|refusal| format!("kestrike-bind: {}", BindError::Identity(refusal)))
}

/// A host that enters a task in every window of the walk leaves the check
/// without an answer: the walk's own closing passes spend their 300
/// windows, the walk returns that cause through `Host::opened_through`,
/// and the check refuses under the walk's moving label, in the line the
/// tool prints. A walk that answered once its windows ran out on a moved
/// count would admit the namespace here, as the check does over the same
/// table while the count stands.
#[test]
fn a_check_over_a_host_that_enters_a_task_in_every_window_of_the_walk_refuses_as_moving() {
    exact_child::run(
        "bind::entering_task_tests::a_check_over_a_host_that_enters_a_task_in_every_window_of_the_walk_refuses_as_moving",
        CHILD_DEADLINE,
        || {
            assert_eq!(
                checked_while_a_task_enters_in_every_window_of_the_walk(),
                Err("kestrike-bind: identity: unverifiable what=processes-moving".to_owned()),
                "the check answered on a count that moved across every window of the walk, or \
                 refused under another label"
            );
        },
    );
}

/// A check that ends before it has made every read of the history leaves
/// the next step's FIFO at its path with no writer, and a later read of
/// that path would wait without end. The history fails at its premise
/// before any such read.
#[test]
#[should_panic(
    expected = "premise: the walk listed the process table as often as the history holds"
)]
fn a_history_whose_check_ends_before_its_last_step_fails_at_its_premise() {
    history(Entry::Process, 2, |_, _| ());
}

#[test]
fn a_check_that_panics_beside_a_step_it_never_read_ends_the_play_with_its_panic() {
    let fixture = Fixture::new(4096);
    let unread = fixture.root.join("unread");
    let (sent, ended) = mpsc::channel();
    let play = thread::spawn(move || {
        let steps = vec![Step::at(&unread, "text\n", || ())];
        let raised = panic::catch_unwind(AssertUnwindSafe(|| {
            played(steps, || panic!("the check's panic"));
        }));
        let message = raised
            .err()
            .and_then(|raised| raised.downcast_ref::<&str>().copied());
        let _ = sent.send(message);
    });
    let message = ended
        .recv_timeout(CHILD_DEADLINE)
        .expect("the play ends with its check, and holds no thread behind a read that never came");
    play.join().unwrap();
    assert_eq!(message, Some("the check's panic"));
}
