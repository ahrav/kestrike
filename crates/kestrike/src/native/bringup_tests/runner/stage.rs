//! The shared runner over the scripted stages with a role's stage that bears a controller: what the runner's start leaves of that controller where it ends, and where its thread parks. The controller is the SPDK driver over its scripted native, so its stop is the driver's own: a disconnect, reads of the registers up to one that finds the controller disabled, and the stop proof. The rule the rows hold the runner to: its process ends only behind a proven stop of each function its start attached, the network function and the stage's controller, or its thread parks.

use std::cell::Cell;
use std::io::Read as _;
use std::os::fd::AsFd as _;

use super::*;
use crate::net::host_pair_tests::{lent, stage_stop};
use crate::storage::SpdkDisk;
use crate::storage::device::{Call, Scripted, calls, scripted_registers, scripted_silent};

/// The notice a thread of the runner attempts ahead of parking for a stage's device whose stop is not proven, as the hold is given it.
const HELD_UNSTOPPED: &str = "the device the hardware case's role attached beside its port may still reach memory: no stop of it is proven";

/// The second sentence of the notice a thread of the runner attempts where it parks for a stage's device behind a recorded request to contain, with the network function shown stopped, as the hold is given it.
const HELD_ASKED: &str = "the hardware case's network function may still reach memory: its supervisor was asked to contain, as a port asks whose stop gave no proof, the function's bus mastering off with no request of its own pending is no proof of its card's reset, and the host was not read for an IOMMU";

/// How the hold starts what it writes to standard error, ahead of its notice. A notice of two sentences starts its second line so itself.
const HELD_START: &str = "kestrike: ";

/// How the hold ends the last line of its notice on standard error.
const HELD_END: &str = "; custody stays held until the host is contained";

/// The line the hold writes to standard error behind its notice: what ends a custody, and that none of it proves the device contained.
const HELD_CLOSE: &str = "kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained";

/// The scripted controller's native calls at a stop that proves its disable, worked from the driver's contract: the disconnect that starts the disable, an admin poll and a read of the registers that finds the controller enabled and ready, as the stage scripts its first read, a second poll and read that finds CC.EN and CSTS.RDY clear, and the free of the qpair behind that proof.
const DISABLED: [Call; 6] = [
    Call::Disconnect,
    Call::Admin,
    Call::Registers,
    Call::Admin,
    Call::Registers,
    Call::Free,
];

/// What the stage's check panics with, where a row makes it unwind.
const CHECK_UNWOUND: &str = "the stage's check fails";

/// What the stage's attach panics with, where a row makes it unwind.
const ATTACH_UNWOUND: &str = "the stage's attach fails";

/// What the stage's stop panics with, where a row makes it unwind.
const STOP_UNWOUND: &str = "the stage's stop fails";

/// How a row's stage answers its attach.
#[derive(Clone, Copy)]
enum Attach {
    /// The controller attaches, leased from the registration, and the stage holds its driver.
    Held,
    /// The attach refuses with nothing attached and nothing leased.
    Refused,
    /// The attach refuses with its controller left attached and its lease counted, as an attach whose rollback's detach was refused leaves it. No driver stands.
    Kept,
    /// The attach unwinds with its controller attached and its lease counted: the driver drops undetached ahead of the panic, so the stage's place stays empty. No driver stands, and the unwind returns no release.
    Unwound,
}

/// How a row's stage answers its stop.
#[derive(Clone, Copy)]
enum Stop {
    /// The stage's own stop over the driver in its hands: the disable, then the proof.
    Own,
    /// The stop refuses, with no call of the driver.
    Refused,
    /// The stop unwinds, with no call of the driver.
    Unwound,
}

/// One start of the runner: the scripted stage that refuses, how the role's stage answers its attach and its stop, whether its check unwinds, whether the body unwinds, the command register the network function reads from the environment's stage on, where the row sets one, and whether the scripted host has no IOMMU, with words of the start that allow such a host.
#[derive(Clone, Copy)]
struct Row {
    fail: Option<Stage>,
    attach: Attach,
    check_unwinds: bool,
    body_unwinds: bool,
    stop: Stop,
    function: Option<u16>,
    physical: bool,
    /// The fault the scripted stages plant in the start, where the row sets one.
    plant: Option<Plant>,
    /// The process's allocator gives no memory from the answer of the runner's ask for the network function's stop to the park's hook: each allocation of every thread fails there.
    short: bool,
}

/// A served start under an IOMMU over a stage that attaches its controller and proves its stop: each row changes what it scripts otherwise.
const SERVED_ROW: Row = Row {
    fail: None,
    attach: Attach::Held,
    check_unwinds: false,
    body_unwinds: false,
    stop: Stop::Own,
    function: None,
    physical: false,
    plant: None,
    short: false,
};

/// A role's stage that bears a controller: the SPDK driver over its scripted native at `address`, attached beside the port and stopped by the owner's stage's own stop.
struct Bearing {
    address: String,
    row: Row,
    disk: Option<SpdkDisk<'static, Scripted>>,
    /// How often the stage's stop was asked, by a release or by the runner.
    asked: Rc<Cell<u32>>,
}

impl CallerStage<TestPlatform> for Bearing {
    type Error = String;

    /// The stage stands for an owner's, which brings its volume's controller beside the port.
    fn brings_device(&self) -> bool {
        true
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), String> {
        if let Attach::Refused = self.row.attach {
            return Err("the attach refused".to_owned());
        }
        let disk = scripted_silent(&self.address, registration, 0);
        // The first read of the registers finds the controller enabled and ready, so a stop that proves reads them twice.
        scripted_registers(false);
        if let Attach::Kept = self.row.attach {
            // The driver drops undetached: its controller stays attached and its lease counted, with no driver to stop it.
            drop(disk);
            return Err("the attach refused and kept its controller".to_owned());
        }
        if let Attach::Unwound = self.row.attach {
            // The driver drops undetached, as under `Kept`, and the attach then unwinds: the stage's place holds no driver where the runner asks its stop.
            drop(disk);
            panic!("{ATTACH_UNWOUND}");
        }
        self.disk = Some(disk);
        Ok(())
    }

    fn check(
        &mut self,
        _: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<(), String> {
        assert!(!self.row.check_unwinds, "{CHECK_UNWOUND}");
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, String> {
        self.asked.set(self.asked.get() + 1);
        match self.row.stop {
            Stop::Own => stage_stop(self.disk.as_mut()),
            Stop::Refused => Err("the stop refused".to_owned()),
            Stop::Unwound => panic!("{STOP_UNWOUND}"),
        }
    }

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), String> {
        let disk = self.disk.take().ok_or("no controller is attached")?;
        disk.detach(undone).map_err(|disk| {
            self.disk = Some(disk);
            "the controller stayed attached".to_owned()
        })
    }
}

/// What stood of a row's two functions where its start left the runner's call or parked.
#[derive(Debug, PartialEq, Eq)]
struct Stood {
    /// How often the stage's stop was asked.
    asked: u32,
    /// The scripted controller's native calls from its attach on.
    calls: Vec<Call>,
    /// How often the runner asked its stages to show the network function stopped, its bus mastering off and no request of its own pending, and the function's command register.
    function: (usize, Option<u16>),
}

/// How a row's start ended on its thread: parked for good, with the notice the hold was given, or left the runner's call, with the body's value or the panic's text.
#[derive(Debug, PartialEq, Eq)]
enum End {
    Parked(String),
    Left(Result<u8, String>),
}

/// What a row's thread tells, once: how its start ended and what stood of its two functions there.
type Word = (End, Stood);

/// One start of the runner as `row` scripts it, on a thread of its own over a fresh scripted process, with the scripted controller at an address of the row's own, `at`: the process's attached set keeps the address of a controller a row leaves attached. The thread tells where it parks, from the hold's own hook, or where the runner's call leaves its frame; this waits for that word inside [`PROMPT`](super::PROMPT), joins a thread that left and leaves a parked one standing, and hands the channel back with the word.
fn launched(at: usize, row: Row) -> (Word, mpsc::Receiver<Word>) {
    let (tell, told) = mpsc::channel::<Word>();
    let start = std::thread::spawn(move || {
        let mut process = Process::new();
        process.script.fail.set(row.fail);
        process.script.function.set(row.function);
        process.script.physical.set(row.physical);
        process.script.plant.set(row.plant);
        if row.short {
            #[cfg(debug_assertions)]
            {
                let refuses: Box<dyn FnMut()> = Box::new(|| crate::instrument::refuse_every(true));
                *process.script.at_answered_stop.borrow_mut() = Some(refuses);
            }
        }
        // THE START'S WORDS ADMIT THE HOST THE SCRIPT SHOWS, as the words of the runner's other rows do.
        let dma = DmaPolicy {
            allow_no_iommu: row.physical,
        };
        let config = DataplaneConfig { dma, ..config() };
        let asked = Rc::new(Cell::new(0));
        let mut stage = Bearing {
            address: format!("scripted:runner-stage-{at}"),
            row,
            disk: None,
            asked: Rc::clone(&asked),
        };
        let (steps, function) = (Arc::clone(&process.script.counted), process.function_dir());
        let stood = move || Stood {
            asked: asked.get(),
            calls: calls(),
            function: (steps.clears(), command_at(&function)),
        };
        let (parks, parked) = (tell.clone(), stood.clone());
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            // A row whose allocator gave no memory gets it back here, ahead of the hook's own allocations.
            #[cfg(debug_assertions)]
            crate::instrument::refuse_every(false);
            let _ = parks.send((End::Parked(why.to_owned()), parked()));
        })));
        // The script keeps no mock over the start's arena behind the call, however the call ends.
        let stages = Uncached(&mut process.stages);
        let ended = catch_unwind(AssertUnwindSafe(|| {
            stopped_or_held(
                &mut *stages.0,
                &config,
                (&process.inventory, process.lock.as_ref()),
                process.supervisor.clone(),
                TestPlatform::heap(4096),
                &mut stage,
                |dataplane, stage: &mut Bearing| {
                    // As the owner's body: its volume holds the stage's driver as a lent one, and its checks stand over it.
                    let disk = lent(&mut stage.disk).expect("the stage attached it");
                    assert!(!row.body_unwinds, "{UNWOUND}");
                    drop(disk);
                    (Returned::Transport(dataplane.transport), SERVED)
                },
            )
        }));
        drop(stages);
        let ended = ended.map_err(|panic| {
            let text = panic.downcast_ref::<String>().cloned();
            let literal = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
            text.or(literal).unwrap_or_default()
        });
        // A RETURN IS WITNESSED AS A RETURN: the call's outcome is bound and told, so a runner that returned or unwound behind its stops is seen as one.
        let _ = tell.send((End::Left(ended), stood()));
    });
    let word = (told.recv_timeout(PROMPT))
        .expect("the start leaves the runner's call or parks inside the bound");
    match word.0 {
        End::Left(_) => start.join().expect("a start that left ends its thread"),
        // A parked thread stands for the life of its process.
        End::Parked(_) => std::mem::forget(start),
    }
    (word, told)
}

/// [`launched`] with the process's error stream on a pipe for the start's time: what the row's thread told, and each line the start wrote to standard error that starts as a hold's line does. A park writes its notice there ahead of its hook, so a row that parked has its lines in the pipe where its word is read, and a row that left has none. The channel is read once more behind the pipe's end: a row whose word was its park has told no leave.
fn observed(at: usize, row: Row) -> (Word, Vec<String>) {
    let (mut read, write) = std::io::pipe().expect("a pipe");
    let started = crate::exact_child::on_standard_error(write.as_fd(), || launched(at, row));
    drop(write);
    let mut written = String::new();
    (read.read_to_string(&mut written)).expect("the error stream's bytes are read");
    let (word, told) = started.expect("the row's start is told");
    if let End::Parked(_) = word.0 {
        let left = told.try_recv();
        assert!(left.is_err(), "a parked start left its call: {left:?}");
    }
    let holds = written.lines().filter(|line| line.starts_with(HELD_START));
    (word, holds.map(str::to_owned).collect())
}

/// How a row's start must end: by a panic out of the runner's call whose text starts so, or parked behind a notice of these sentences, in this order, one for each function in reach.
#[derive(Debug, Clone, Copy)]
enum Ends {
    Leaves(&'static str),
    Parks(&'static [&'static str]),
}

/// The notice the rule has the hold given for `sentences`, and the lines the rule has on standard error for it: each sentence on a line of its own behind the hold's start, the hold's ending behind the last, and the hold's closing line behind them.
fn parked(sentences: &[&str]) -> (String, Vec<String>) {
    let notice = sentences.join(&format!("\n{HELD_START}"));
    let mut lines: Vec<String> = (sentences.iter())
        .map(|sentence| format!("{HELD_START}{sentence}"))
        .collect();
    if let Some(last) = lines.last_mut() {
        last.push_str(HELD_END);
    }
    lines.push(HELD_CLOSE.to_owned());
    (notice, lines)
}

/// One row of the case: its name, what it scripts, how the rule has its start end, how often the rule has the stage's stop asked with the native calls it has the scripted controller take, and the command register the rule leaves the network function with.
type Ruled<'c> = (&'static str, Row, Ends, (u32, &'c [Call]), Option<u16>);

const ENDS: &str = concat!(
    "native::bringup_tests::runner::stage::",
    "the_runner_s_start_ends_behind_its_stage_s_proven_stop_or_parks",
);

/// A start of the runner whose role's stage attached a controller ends its call only behind that controller's proven stop, and parks its thread where no stop of it is proven. Each row's expectation is the rule's: which functions the start attached, and what must stand of each where the start ends. Each row's start runs on a thread of its own in a child of the case, which has [`CHILD`], 120 seconds, for its rows, and tells its end inside [`PROMPT`], 30 seconds. Every row runs under an IOMMU, with words that refuse a host with none, and on a host with no IOMMU that the start's words allow, and every row is read before any is judged.
///
/// Four rows leave by a panic, with the network function's register at 0x0402 behind one clear of the runner's and no hold's line on standard error. A body that unwinds with the driver lent to it, as the owner's body holds it, and a stage's check that unwinds each leave by their own panic behind one ask of the stage's stop, which disabled the controller ([`DISABLED`]). A start refused at the port's attach leaves by the runner's panic behind the release's ask, with the controller disabled and detached and no second ask. A start refused at the stage's attach with nothing attached leaves with no ask and no call of a controller.
///
/// Ten rows park, told by the hold's hook and by the hold's lines on standard error, with no leave told. Four park behind the notice of a stage's device, with the network function still cleared once and no call of the controller's disable: a served start whose stage refuses its stop, whose release holds at the caller's stop; a body that unwinds over a stage that refuses its stop; a stage's attach that refuses and keeps its controller, whose release holds at the undo with the lease counted; and a body that unwinds over a stage whose stop unwinds. The fifth parks behind the network function's notice, over a register that reads all zeroes, with the controller disabled first. The sixth has neither stop shown, a stage that refuses its stop over that register: it parks once, behind both sentences, the device's and then the function's, each on a line of its own. The seventh has the stage's stop refused and the function's stop shown behind a recorded request to contain: its body unwinds over a port whose driver refuses its stop, so the dropped port asks its supervisor behind a clear that reads back. It parks behind two sentences as well, the device's and then the function's own for that end, which names the request and says that the host was not read: the hold is owed for the device whatever the host shows. The eighth parks behind the device's notice as the first four do: a stage's attach that attaches its controller, drops the driver undetached and unwinds. The unwind returns no release, and the runner's one ask finds the stage's place empty, where the stage's stop refuses. The ninth parks behind the device's notice as well: a start refused at the port's attach over a stage that refuses its stop. Its release holds at the caller's stop, ahead of its port's stop stage, so the release asked nothing of the network function and the one clear that reads its bus mastering off is the runner's own. The tenth pins a stated limit: a stage's attach that refuses and keeps its controller, over a network function whose stop is not shown, parks behind the function's sentence alone, with the stage's stop not asked and the function's one clear, the release's own, over a register that reads all zeroes. Its release is held at the port's stop, ahead of its count of the stage's leases, so it shows nothing of the lease the attach kept.
///
/// The case rejects a runner that reads the port alone, under which the first row leaves with no disconnect of its controller; one that asks the stage's stop behind an unwind and drops its refusal; one that reads a returned start by a refused stop alone and misses the kept lease; one that lets an unwinding stop out of its call; one that parks for one function with the other never asked; one whose park names one function where two are in reach, behind which an operator who reads the line takes the other for stopped; a stage's stop that takes its proof with no disable; a stage's stop that answers that it holds no device where its place is empty, under which the start whose attach unwound leaves by the attach's panic with its controller attached; and a lending that keeps the driver where the body unwinds. The ninth parking row rejects a runner that ends a start whose caller's stop refused: under a reading of a returned start that leaves a release held at the caller's stop out, that start leaves by the runner's panic, as a start refused at the port's attach does, with its controller's stop unproven. It rejects as well a reading that takes a release held ahead of its port's stop stage for one that asked the network function's stop: the row then reads no clear and bus mastering on. The ninth parking row rejects a runner that names the device for every start held at the port's stop: its park then holds both sentences.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_s_start_ends_behind_its_stage_s_proven_stop_or_parks() {
    run_in_scratch(ENDS, CHILD, || {
        let unwinds = Row {
            body_unwinds: true,
            ..SERVED_ROW
        };
        let detached = [&DISABLED[..], &[Call::Detach]].concat();
        let refused = Row {
            stop: Stop::Refused,
            ..SERVED_ROW
        };
        let rows: [Ruled<'_>; 14] = [
            (
                "a body that unwinds with the driver lent to it",
                unwinds,
                Ends::Leaves(UNWOUND),
                (1, &DISABLED),
                Some(QUIET),
            ),
            (
                "a stage's check that unwinds",
                Row {
                    check_unwinds: true,
                    ..SERVED_ROW
                },
                Ends::Leaves(CHECK_UNWOUND),
                (1, &DISABLED),
                Some(QUIET),
            ),
            (
                "refused at the port's attach",
                Row {
                    fail: Some(Stage::PortAttach),
                    ..SERVED_ROW
                },
                Ends::Leaves("the start failed at PortAttach("),
                (1, &detached),
                Some(QUIET),
            ),
            (
                "refused at the stage's attach with nothing attached",
                Row {
                    attach: Attach::Refused,
                    ..SERVED_ROW
                },
                Ends::Leaves("the start failed at CallerAttach("),
                (0, &[]),
                Some(QUIET),
            ),
            (
                "a served start whose stage refuses its stop",
                refused,
                Ends::Parks(&[HELD_UNSTOPPED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "a body that unwinds over a stage that refuses its stop",
                Row {
                    body_unwinds: true,
                    ..refused
                },
                Ends::Parks(&[HELD_UNSTOPPED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "a stage's attach that refuses and keeps its controller",
                Row {
                    attach: Attach::Kept,
                    ..SERVED_ROW
                },
                Ends::Parks(&[HELD_UNSTOPPED]),
                (0, &[]),
                Some(QUIET),
            ),
            (
                "a body that unwinds over a stage whose stop unwinds",
                Row {
                    stop: Stop::Unwound,
                    ..unwinds
                },
                Ends::Parks(&[HELD_UNSTOPPED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "a body that unwinds over a network function whose stop is not shown",
                Row {
                    function: Some(0),
                    ..unwinds
                },
                Ends::Parks(&[HELD_IN_REACH]),
                (1, &DISABLED),
                Some(0),
            ),
            (
                "a body that unwinds over a stage that refuses its stop and a network function whose stop is not shown",
                Row {
                    body_unwinds: true,
                    function: Some(0),
                    ..refused
                },
                Ends::Parks(&[HELD_UNSTOPPED, HELD_IN_REACH]),
                (1, &[]),
                Some(0),
            ),
            (
                "a body that unwinds over a stage that refuses its stop and a port whose stop gave no proof",
                Row {
                    body_unwinds: true,
                    plant: Some(Plant::Refuse(ReleaseStage::PortStop)),
                    ..refused
                },
                Ends::Parks(&[HELD_UNSTOPPED, HELD_ASKED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "a stage's attach that attaches its controller, drops the driver undetached and unwinds",
                Row {
                    attach: Attach::Unwound,
                    ..SERVED_ROW
                },
                Ends::Parks(&[HELD_UNSTOPPED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "refused at the port's attach over a stage that refuses its stop",
                Row {
                    fail: Some(Stage::PortAttach),
                    ..refused
                },
                Ends::Parks(&[HELD_UNSTOPPED]),
                (1, &[]),
                Some(QUIET),
            ),
            (
                "a stage's attach that refuses and keeps its controller over a network function whose stop is not shown",
                Row {
                    attach: Attach::Kept,
                    function: Some(0),
                    ..SERVED_ROW
                },
                Ends::Parks(&[HELD_IN_REACH]),
                (0, &[]),
                Some(0),
            ),
        ];
        // Every row is read before any is judged, so a tree that breaks the rule shows each row it breaks.
        let mut broken = Vec::new();
        for physical in [false, true] {
            let on = posture(physical);
            for (at, (name, row, ends, (asked, calls), register)) in rows.into_iter().enumerate() {
                let at = at + usize::from(physical) * rows.len();
                let ((ended, stood), holds) = observed(at, Row { physical, ..row });
                let (as_ruled, lines) = match (&ended, ends) {
                    (End::Left(Err(panic)), Ends::Leaves(text)) => {
                        (panic.starts_with(text), Vec::new())
                    }
                    (End::Parked(notice), Ends::Parks(sentences)) => {
                        let (ruled, lines) = parked(sentences);
                        (*notice == ruled, lines)
                    }
                    _ => (false, Vec::new()),
                };
                let rule = Stood {
                    asked,
                    calls: calls.to_vec(),
                    function: (1, register),
                };
                if !as_ruled || holds != lines || stood != rule {
                    broken.push(format!(
                        "{name}, {on}: the start ended {ended:?} where the rule says {ends:?}, \
                         with {stood:?} where the rule says {rule:?}, and wrote the hold's lines \
                         {holds:?}"
                    ));
                }
            }
        }
        assert!(
            broken.is_empty(),
            "rows that break the rule:\n{}",
            broken.join("\n")
        );
    });
}

#[cfg(all(debug_assertions, not(loom)))]
const SHORT: &str = concat!(
    "native::bringup_tests::runner::stage::",
    "the_runner_parks_where_no_memory_is_given_behind_its_stops",
);

/// A start of the runner whose stage's device is unstopped parks also where the process's allocator gives no memory behind the runner's two stops. In a child of the case's own, the test allocator refuses every allocation of every thread from the answer of the runner's ask for the network function's stop to the park's hook. The hold is owed for the device there, whatever else is read, so the runner reaches the park with no allocation between: a refused allocation ends a Rust process, and here it would end one whose device may still reach memory. Two rows, under an IOMMU and on a host with no IOMMU that the start's words allow. In the first neither stop is shown, a body that unwinds over a stage that refuses its stop and a network function whose register reads all zeroes: the park's notice holds the device's sentence and the function's. In the second the function's stop is shown behind a recorded request to contain, a body that unwinds over that stage and a port whose driver refuses its stop: the notice holds the device's sentence and the function's own for that end, and the host is not read. Each row's park is told by the hold's hook and by the hold's lines on standard error.
///
/// The case rejects a runner that builds its notice of two sentences where the hold is owed, and one that reads the host there for a hold it owes already: each meets the refusal, which aborts the child.
#[cfg(all(debug_assertions, not(loom)))]
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_parks_where_no_memory_is_given_behind_its_stops() {
    run_in_scratch(SHORT, CHILD, || {
        let refused = Row {
            stop: Stop::Refused,
            body_unwinds: true,
            short: true,
            ..SERVED_ROW
        };
        let rows: [(&str, Row, &[&str]); 2] = [
            (
                "neither stop shown",
                Row {
                    function: Some(0),
                    ..refused
                },
                &[HELD_UNSTOPPED, HELD_IN_REACH],
            ),
            (
                "the function's stop shown behind a recorded request",
                Row {
                    plant: Some(Plant::Refuse(ReleaseStage::PortStop)),
                    ..refused
                },
                &[HELD_UNSTOPPED, HELD_ASKED],
            ),
        ];
        for physical in [false, true] {
            let on = posture(physical);
            for (at, (name, row, sentences)) in rows.into_iter().enumerate() {
                let at = at + usize::from(physical) * rows.len();
                let ((ended, _), holds) = observed(at, Row { physical, ..row });
                let (notice, lines) = parked(sentences);
                assert_eq!(
                    (ended, holds),
                    (End::Parked(notice), lines),
                    "{name}, {on}: the park's notice and the hold's lines on standard error"
                );
            }
        }
    });
}
