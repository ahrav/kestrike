//! The supervised side of a binder step: a child process connects a
//! [`Control`] to its supervisor's Unix socket, and every step of
//! [`checkpoint`](super::checkpoint), every driver write and every restoring
//! network command of the child's [`FakeKernel`](super::fixture::FakeKernel)
//! then stops twice.
//!
//! Before a step the child sends `ready` and waits for `execute`, whose
//! `accept` flag, when false, makes the step fail: a bind's driver write
//! returns `EIO`, and a preflight, second capture or group guard reads one
//! corrupted input, restored after the step. After the step the child sends `done`
//! with the step's result and waits for `advance`. A child waiting for
//! `advance` has completed the step and nothing after it, so a supervisor
//! that kills it there kills it between two steps. When the binder call
//! returns, the child sends `result` with the call's result.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::marker::PhantomData;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::fixture::{RELEASE, group_of};

/// The bind's driver writes; a refused one fails the write itself.
const WRITES: [&str; 3] = ["setOverride", "unbind", "vfioBind"];
/// The bind steps whose refusal rolls the moved devices back inside the
/// same call.
pub(super) const ROLLED_BACK: [&str; 4] = ["secondCapture", "setOverride", "unbind", "vfioBind"];

pub(super) const TEARDOWN_CASE: &str = "bind::replay_control::ahead_tests::a_spent_registration_dropped_while_the_thread_ends_leaves_the_thread_to_end";
pub(super) const TEARDOWN_BODY: &str = "the teardown body runs";

/// One report of a child: `ready` before a step, `done` after it, or
/// `result` when the binder call returns. `device` is the PCI address a
/// driver step names, the command line of a network step, or empty.
/// `result` is `ok` or `refused` for a step and the call's result for
/// `result`. `guards` maps each device whose group guard the child holds
/// open to the guard's descriptor, inode and device number.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Report {
    pub(super) kind: String,
    pub(super) phase: String,
    pub(super) device: String,
    pub(super) result: String,
    pub(super) guards: BTreeMap<String, (i32, u64, u64)>,
}

/// A supervisor's reply: `execute` before a step, with whether the step
/// may succeed, or `advance` after it.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Command {
    pub(super) verb: String,
    pub(super) accept: bool,
}

/// A child's connection to its supervisor. `mode` is the binder call the
/// child runs, `bind` or `release`, and becomes `rollback` once a step of
/// [`ROLLED_BACK`] is refused, which names the driver writes and network
/// commands that follow.
struct Control {
    stream: BufReader<UnixStream>,
    root: PathBuf,
    mode: String,
    phase: String,
    device: String,
    corrupted: Option<(PathBuf, Vec<u8>)>,
    refuse_write: bool,
    guards: BTreeMap<String, (i32, u64, u64)>,
}

type Act = (u64, &'static str, Box<dyn FnOnce()>);

thread_local! {
    static CONTROL: RefCell<Option<Control>> = const { RefCell::new(None) };
    static ACT: RefCell<Option<Act>> = const { RefCell::new(None) };
    static REGISTRATIONS: Cell<u64> = const { Cell::new(0) };
}

/// The registration of one act on this thread. Dropping it cancels the
/// pending act only when that act's token matches `token`.
#[must_use = "dropping the registration cancels its act"]
pub(super) struct Ahead {
    token: u64,
    thread: PhantomData<*const ()>,
}

impl Drop for Ahead {
    fn drop(&mut self) {
        let cancelled =
            ACT.try_with(|act| act.borrow_mut().take_if(|(token, ..)| *token == self.token));
        drop(cancelled);
    }
}

/// Registers `act` for one execution on this thread before a step named
/// `phase`.
pub(super) fn ahead_of(phase: &'static str, act: impl FnOnce() + 'static) -> Ahead {
    assert!(
        ACT.with_borrow(Option::is_none),
        "a thread holds one act at a time"
    );
    let token = REGISTRATIONS.get();
    REGISTRATIONS.set(token.wrapping_add(1));
    ACT.set(Some((token, phase, Box::new(act))));
    Ahead {
        token,
        thread: PhantomData,
    }
}

pub(super) fn act_ahead_of(phase: &str) {
    let act = ACT.with_borrow_mut(|act| {
        act.take_if(|(_, named, _)| *named == phase)
            .map(|(.., act)| act)
    });
    // The act runs after the borrow of `ACT` ends, so it can register another act.
    if let Some(act) = act {
        act();
    }
}

impl Control {
    fn send(&mut self, kind: &str, result: &str) {
        // A guard closed since its step is no longer held.
        self.guards.retain(|_, (fd, inode, rdev)| {
            fs::metadata(format!("/proc/self/fd/{fd}"))
                .is_ok_and(|meta| meta.ino() == *inode && meta.rdev() == *rdev)
        });
        let report = Report {
            kind: kind.to_owned(),
            phase: self.phase.clone(),
            device: self.device.clone(),
            result: result.to_owned(),
            guards: self.guards.clone(),
        };
        let mut line = serde_json::to_string(&report).unwrap();
        line.push('\n');
        self.stream.get_mut().write_all(line.as_bytes()).unwrap();
    }

    fn receive(&mut self, verb: &str) -> Command {
        let mut line = String::new();
        let read = self.stream.read_line(&mut line).unwrap();
        assert!(read > 0, "the supervisor closed before its {verb}");
        let command: Command = serde_json::from_str(&line).unwrap();
        assert_eq!(command.verb, verb, "the supervisor's reply");
        command
    }
}

/// The address of the entry `socket` in the fixture tree open as `tree`. A
/// socket address holds a path shorter than 108 bytes, and the tree lies
/// under the temporary directory, whose path alone can be longer. The
/// supervisor and its child therefore each name the tree through a
/// descriptor of their own, and the address's length follows from the
/// descriptor's digits and `socket` wherever the tree lies.
pub(super) fn address(tree: &File, socket: &Path) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", tree.as_raw_fd())).join(socket)
}

/// Connects this thread to the supervisor listening at the entry `socket`
/// of the fixture tree `root`. `mode` is the binder call the thread runs.
pub(super) fn connect(root: PathBuf, socket: &Path, mode: &str) {
    let tree = File::open(&root).unwrap();
    let stream = UnixStream::connect(address(&tree, socket)).unwrap();
    CONTROL.set(Some(Control {
        stream: BufReader::new(stream),
        root,
        mode: mode.to_owned(),
        phase: String::new(),
        device: String::new(),
        corrupted: None,
        refuse_write: false,
        guards: BTreeMap::new(),
    }));
}

fn with<T>(run: impl FnOnce(&mut Control) -> T) -> Option<T> {
    CONTROL.with_borrow_mut(|control| control.as_mut().map(run))
}

/// Whether this thread connected a supervisor.
pub(super) fn connected() -> bool {
    with(|_| ()).is_some()
}

/// The connected thread's mode, or the empty string without a supervisor.
pub(super) fn mode() -> String {
    with(|control| control.mode.clone()).unwrap_or_default()
}

/// Stops before the step `phase` on `device` and arranges its refusal when
/// the supervisor does not accept it.
pub(super) fn before(phase: &str, device: &str) {
    act_ahead_of(phase);
    with(|control| {
        control.phase = phase.to_owned();
        control.device = device.to_owned();
        control.send("ready", "");
        if control.receive("execute").accept {
            return;
        }
        if WRITES.contains(&phase) {
            control.refuse_write = true;
            return;
        }
        let path = control.root.join(match phase {
            "bindPreflight" => format!("boot/config-{RELEASE}"),
            "secondCapture" => format!("sys/bus/pci/devices/{device}/vendor"),
            "groupGuard" => format!("sys/class/vfio/noiommu-{}/dev", group_of(device)),
            _ => panic!("the step {phase} takes no refusal"),
        });
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, "invalid\n").unwrap();
        control.corrupted = Some((path, bytes));
    });
}

/// Restores a corrupted input, reports the step's result and stops until
/// the supervisor advances.
pub(super) fn after(phase: &str, device: &str, ok: bool) {
    with(|control| {
        assert_eq!((&*control.phase, &*control.device), (phase, device));
        if let Some((path, bytes)) = control.corrupted.take() {
            fs::write(path, bytes).unwrap();
        }
        if !ok && ROLLED_BACK.contains(&phase) {
            control.mode = "rollback".to_owned();
        }
        control.send("done", if ok { "ok" } else { "refused" });
        control.receive("advance");
    });
}

/// Reports the binder call's result.
pub(super) fn returned(result: &str) {
    with(|control| control.send("result", result));
}

/// Notes the open group guard of `device`.
pub(super) fn guarded(device: &str, guard: &File) {
    with(|control| {
        let meta = guard.metadata().unwrap();
        let held = (guard.as_raw_fd(), meta.ino(), meta.rdev());
        control.guards.insert(device.to_owned(), held);
    });
}

/// Takes the refusal pending for the next driver write.
pub(super) fn write_refused() -> bool {
    with(|control| std::mem::take(&mut control.refuse_write)).unwrap_or(false)
}

/// Stops before the write of `value` to the driver control file `file` of
/// `device` and returns the step the thread's mode names the write, or
/// `None` without a supervisor.
pub(super) fn driver_before(device: &str, file: &str, value: &str) -> Option<&'static str> {
    let phase = match (mode().as_str(), file, value.trim()) {
        ("", ..) => return None,
        ("bind", "driver_override", _) => "setOverride",
        ("bind", "unbind", _) => "unbind",
        ("bind", "bind", _) => "vfioBind",
        ("release", "unbind", _) => "restoreUnbind",
        ("release", "bind", _) => "restoreBind",
        ("release", "driver_override", "") => "restoreOriginalOverride",
        ("release", "driver_override", _) => "restoreOverride",
        ("rollback", "unbind", _) => "rollbackUnbind",
        ("rollback", "bind", _) => "rollbackBind",
        ("rollback", "driver_override", "") => "rollbackOriginalOverride",
        ("rollback", "driver_override", _) => "rollbackOverride",
        (mode, ..) => panic!("a {mode} writes {file}"),
    };
    before(phase, device);
    Some(phase)
}

/// Whether the command line `line` is one of the listings a restore reads:
/// the tool's version ahead of a release's first driver write, the link
/// listing ahead of a replay's first command and behind its route
/// listings, and the two route listings of its route read, the routes by
/// a device word and every IPv4 route. Every
/// other line is a step: a command that writes, whatever word it carries,
/// as `ip route replace 10.0.2.0/24 proto show dev if6` carries `show` as a
/// protocol's name, and a listing a restore is not known to read, which the
/// replay's supervisor then refuses.
pub(super) fn lists(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(
        words[..],
        ["ip", "-V"]
            | ["ip", "-json", "-details", "link", "show"]
            | ["ip", "-4", "-o", "route", "show", "table", "all"]
            | ["ip", "-4", "-o", "route", "show", "table", "all", "dev", _]
    )
}

/// The step a release or a rollback runs the restoring command `line` as,
/// or `None` for a listing a restore reads ([`lists`]), which is no step of
/// the binder model: the read of the tool's version, the link listing
/// before a replay's first command and the
/// three listings of the route read between its addresses and its routes,
/// its two route listings and the link listing behind them.
/// `None` as well
/// for a command of a bind and for a command of an unconnected thread.
pub(super) fn network_phase(mode: &str, line: &str) -> Option<&'static str> {
    if !line.starts_with("ip ") || lists(line) {
        return None;
    }
    match mode {
        "release" => Some("networkBatch"),
        "rollback" => Some("rollbackNetworkBatch"),
        _ => None,
    }
}

#[cfg(test)]
mod ahead_tests {
    use std::cell::{Cell, RefCell};
    use std::panic::{self, AssertUnwindSafe};
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::{ahead_of, before};

    struct Witness(Arc<AtomicBool>);

    impl Drop for Witness {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    fn counted(runs: &Rc<Cell<usize>>) -> impl FnOnce() + 'static {
        let runs = Rc::clone(runs);
        move || runs.set(runs.get() + 1)
    }

    #[test]
    fn dropping_a_spent_registration_keeps_the_next_act_pending() {
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let spent = ahead_of("aheadStep", counted(&first));
        before("otherStep", "");
        let unmatched = first.get();
        before("aheadStep", "");
        let pending = ahead_of("aheadStep", counted(&second));
        drop(spent);
        let behind_the_drop = (first.get(), second.get());
        before("aheadStep", "");
        before("aheadStep", "");
        drop(pending);
        assert_eq!(
            (unmatched, behind_the_drop, (first.get(), second.get())),
            (0, (1, 0), (1, 1))
        );
    }

    #[test]
    fn a_spent_registration_dropped_while_the_thread_ends_leaves_the_thread_to_end() {
        let id = super::TEARDOWN_CASE;
        crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
            crate::exact_child::report(super::TEARDOWN_BODY);
            let dropped = Arc::new(AtomicBool::new(false));
            let (witness, read) = (Witness(Arc::clone(&dropped)), Arc::clone(&dropped));
            let ended = std::thread::spawn(move || {
                let runs = Rc::new(Cell::new(0));
                let spent = ahead_of("aheadStep", counted(&runs));
                before("aheadStep", "");
                std::mem::forget(ahead_of("laterStep", move || {
                    drop((spent, witness));
                    panic!("the pending act runs");
                }));
                (runs.get(), read.load(Ordering::SeqCst))
            })
            .join();
            assert_eq!(
                (ended.ok(), dropped.load(Ordering::SeqCst)),
                (Some((1, false)), true),
                "((the spent act's runs, the pending act dropped behind its registration) from a thread that ended, the pending act dropped behind the join)"
            );
        });
    }

    #[test]
    fn a_registered_act_runs_once_ahead_of_its_step_s_call() {
        let order = Rc::new(RefCell::new(Vec::new()));
        let acted = Rc::clone(&order);
        let pending = ahead_of("aheadStep", move || acted.borrow_mut().push("act"));
        let step = |phase| {
            crate::bind::checkpoint::step(phase, "", || {
                order.borrow_mut().push(phase);
                Ok::<(), ()>(())
            })
        };
        let stepped = [step("otherStep"), step("aheadStep"), step("aheadStep")];
        drop(pending);
        assert_eq!(
            (stepped, order.take()),
            (
                [Ok(()); 3],
                vec!["otherStep", "act", "aheadStep", "aheadStep"]
            ),
            "(each step's result, the order of the act and the steps' calls)"
        );
    }

    #[test]
    fn dropping_a_pending_registration_cancels_its_act() {
        let runs = Rc::new(Cell::new(0));
        drop(ahead_of("aheadStep", counted(&runs)));
        before("aheadStep", "");
        assert_eq!(runs.get(), 0);
    }

    #[test]
    fn a_refused_second_registration_keeps_the_first_act_pending() {
        let (first, second) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let pending = ahead_of("aheadStep", counted(&first));
        let refused = panic::catch_unwind(AssertUnwindSafe(|| {
            drop(ahead_of("aheadStep", counted(&second)));
        }));
        let behind_the_refusal = (first.get(), second.get());
        before("aheadStep", "");
        drop(pending);
        assert!(refused.is_err(), "a second pending registration panics");
        assert_eq!(
            (behind_the_refusal, (first.get(), second.get())),
            ((0, 0), (1, 0))
        );
    }
}
