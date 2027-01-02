//! The hardware cases' shared runner over the scripted stages: what its start leaves of the scripted network function where it ends, and where its thread parks. The runner calls the bring-up itself, so THE DIRECT CALLER'S RULE is the runner's to keep: its process ends only with the function shown stopped: its bus mastering cleared and read back, or read off with nothing written where no port shows its start to control the function, and, read behind either, no request of the function's own pending.

mod stage;

use std::sync::mpsc;

use super::super::dataplane_tests::BOOT;
use super::super::pci_tests::{command_at, function_files};
use super::*;
use crate::net::ena_hardware_tests::{Edges, Unexpected, stopped_or_held};

/// The notice a parked thread of the runner attempts, as the hold is given it.
const HELD_IN_REACH: &str = "the hardware case's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, its bus mastering off and no request of its own pending";

/// The scripted function's command register as the fixture makes it, live with bus mastering on.
const LIVE: u16 = 0x0406;

/// [`LIVE`] with bus-master enable, bit 2 of the register, cleared.
const QUIET: u16 = 0x0402;

/// What a body that unwinds panics with.
const UNWOUND: &str = "the body's check fails";

/// What a body that returns hands the runner beside its transport.
const SERVED: u8 = 7;

/// How one start of the runner ends: the stage that refuses, the fault its script plants, and whether its body unwinds.
type Ending = (Option<Stage>, Option<Plant>, bool);

/// One start of the shared runner over `process`'s scripted stages, under `supervisor`, which ends as `ending` says, with the scripted caller's stage or, where `alone`, with the unit stage, which brings no device: the body's value where the runner returned, and the panic's text where it unwound.
fn started(
    process: &mut Process,
    supervisor: Arc<dyn Supervisor>,
    (fail, plant, unwinds): Ending,
    alone: bool,
) -> Result<u8, String> {
    process.script.fail.set(fail);
    process.script.plant.set(plant);
    // THE START'S WORDS ADMIT THE HOST THE SCRIPT SHOWS: they allow a host with no IOMMU exactly where the scripted host stands in the physical-address posture, which the registration's stage holds them to.
    let dma = DmaPolicy {
        allow_no_iommu: process.script.physical.get(),
    };
    let config = DataplaneConfig { dma, ..config() };
    // The script keeps no mock over the start's arena behind the call, however the call ends.
    let stages = Uncached(&mut process.stages);
    let (inventory, platform) = (&process.inventory, TestPlatform::heap(4096));
    let mark = process.lock.as_ref();
    let ended = catch_unwind(AssertUnwindSafe(|| {
        if alone {
            return stopped_or_held(
                &mut *stages.0,
                &config,
                (inventory, mark),
                supervisor,
                platform,
                &mut (),
                |dataplane, _| {
                    assert!(!unwinds, "{UNWOUND}");
                    (Returned::Transport(dataplane.transport), SERVED)
                },
            );
        }
        stopped_or_held(
            &mut *stages.0,
            &config,
            (inventory, mark),
            supervisor,
            platform,
            &mut process.caller,
            |dataplane, _| {
                assert!(!unwinds, "{UNWOUND}");
                (Returned::Transport(dataplane.transport), SERVED)
            },
        )
    }));
    drop(stages);
    ended.map_err(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let literal = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
        text.or(literal).unwrap_or_default()
    })
}

/// What a start left: how often it asked its stages to show the scripted function stopped, its bus mastering off and no request of its own pending, and the function's command register, `None` where its `config` cannot be read.
type Remains = (usize, Option<u16>);

/// What `process`'s start left, as it reads now.
fn left(process: &Process) -> Remains {
    (
        process.script.counted.clears(),
        command_at(&process.function_dir()),
    )
}

/// The time a row's thread must tell of its start within.
const PROMPT: Duration = Duration::from_secs(30);

/// The time inside which a call that returned or unwound would have told so, for a row that holds that neither came behind a park.
const UNRETURNED: Duration = Duration::from_millis(200);

/// The time a case's child has for its rows.
const CHILD: Duration = Duration::from_secs(120);

/// What a row's thread tells of its start: that it parked, with the park's notice, or that the runner's call left the thread's frame, with how it ended and the acquisition and release steps its stages counted. Each ends with the asks for a stop and the function's command register as they stood there.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    Parked(String, usize, Option<u16>),
    Left(Result<u8, String>, (usize, usize), usize, Option<u16>),
}

/// What a row scripts of its function and of its supervisor. The default is the fixture's own: a command register that reads [`LIVE`] and takes its writes, under the script's recorder, which returns where it is asked to contain.
#[derive(Clone, Copy, Default)]
struct Scene {
    /// The command register the function reads from the environment's stage on, where the row sets one.
    register: Option<u16>,
    /// The access the runner claims to the function takes no write.
    unwritable: bool,
    /// The function's `config` refuses its open.
    unopenable: bool,
    /// The start runs under the hardware cases' own supervisor, [`Unexpected`].
    hardware: bool,
    /// The scripted host has no IOMMU and gives a physical address for every page, and the start's words allow such a host, as every role's configuration of the hardware runner does.
    physical: bool,
    /// The scripted card answers no reset, so a stop of its port shows none.
    deaf: bool,
}

/// The words of a row's message for its host's posture.
fn posture(physical: bool) -> &'static str {
    if physical {
        "on a host with no IOMMU that the start's words allow"
    } else {
        "under an IOMMU"
    }
}

/// One start of the runner on a thread of its own, over a fresh scripted process whose function is `scene`, which ends as `ending` says: what the thread tells, first where it parks and then where the runner's call leaves its frame.
fn told(scene: Scene, ending: Ending) -> mpsc::Receiver<Told> {
    let (told, seen) = mpsc::channel();
    let start = std::thread::spawn(move || {
        let mut process = Process::new();
        process.script.function.set(scene.register);
        process.script.unwritable.set(scene.unwritable);
        process.script.unopenable.set(scene.unopenable);
        process.script.physical.set(scene.physical);
        process.script.card.resets.set(!scene.deaf);
        let (steps, function) = (Arc::clone(&process.script.counted), process.function_dir());
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let parked = Told::Parked(why.to_owned(), steps.clears(), command_at(&function));
            let _ = parks.send(parked);
        })));
        let supervisor: Arc<dyn Supervisor> = if scene.hardware {
            Arc::new(Unexpected)
        } else {
            process.supervisor.clone()
        };
        // A RETURN IS WITNESSED AS A RETURN: the call's outcome is bound and told, so a runner that returned or unwound behind its stop is seen as one.
        let ended = started(&mut process, supervisor, ending, false);
        let (clears, register) = left(&process);
        let steps = process.script.counted.read();
        let _ = told.send(Told::Left(ended, steps, clears, register));
    });
    // A parked thread stands for the life of its process.
    std::mem::forget(start);
    seen
}

/// What `seen`'s thread tells first, for a row whose runner's call leaves its frame: how the call ended, and the asks for a stop and the function's command register behind it.
///
/// # Panics
///
/// Where the thread tells a park, with the park's notice, and where it tells nothing inside [`PROMPT`].
fn gone(row: &str, seen: &mpsc::Receiver<Told>) -> (Result<u8, String>, Remains) {
    match seen.recv_timeout(PROMPT) {
        Ok(Told::Left(ended, _, clears, register)) => (ended, (clears, register)),
        told => panic!("{row}: the runner's call did not leave its frame: {told:?}"),
    }
}

const SHOWN: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_shows_its_function_stopped_ahead_of_its_panic",
);

/// A start of the runner that returns behind its environment's probe with no stop of a port proven gets one ask for the function's stop, which reads back, ahead of the runner's panic. Three rows rest on that ask for the register they leave, since no port of theirs started: a start refused at the registration, one refused at the caller's attach and one refused at the port's attach behind the driver's configure read bus mastering off by that clear alone, which their release makes at its port's stop stage under the runner's claim, with the function's reset behind it, and the runner makes no second time. One row holds the runner's own ask and not the register: a served start whose release holds at the header pool, behind the port's own stop. Its register reads bus mastering off with and without the runner's clear, so the count of asks is its one witness. The panic is the runner's own for these rows, with the start's error or the held release. Two controls take no ask: a start that served and whose release ran to its end returns the body's value behind the port's own proven stop, and a start refused at the arena, ahead of the environment, leaves the register as it stood, bus mastering on. A last start on each host unwinds ahead of its native initialization: its environment's stage unwinds at its entry, ahead of its taking of the reservation, over a register that reads bus mastering off. The runner asks once, by a read alone, since no port holds the function there, and its call leaves the thread with the stage's panic, as before. Each row's start runs on a thread of its own in a child of the case, which has [`CHILD`], 120 seconds, for its rows: the call's end is told inside [`PROMPT`], 30 seconds, and a park told in its place fails the row with the park's notice. A start whose body unwinds is no row of this case: it unwound behind its native initialization and parks, and the case of the held thread holds it. A start whose caller's stop refuses is no row of this case: its thread parks behind the device's line, and the stage case holds it ([`stage`]). Every row runs twice: under an IOMMU, with words that refuse a host with none, and on a host with no IOMMU, in the script's physical-address posture, with words that allow it. What the rows of one host left is compared as one table.
///
/// The case rejects a start that gets no stop where it ends. Under a release that makes none under the runner's claim and a runner that asks none, as one that panics ahead of its stop does, the first three rows read no ask and bus mastering on; under a runner that asks none, the fourth reads no ask over a register its port cleared. The first three rows reject a runner that asks again behind a release that asked: each then reads two asks. The controls reject a runner that asks at every end: the served start then reads one ask behind its port's own proven stop, and the start refused at the arena parks, since a stop writes nothing where no port shows the start to control the function, and the register reads bus mastering on. The last start rejects a runner that holds every start that unwinds: it then parks a start that never entered its native initialization and whose function reads stopped. The rows on a host with no IOMMU reject a runner that asks no stop where its words allow such a host.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_shows_its_function_stopped_ahead_of_its_panic() {
    run_in_scratch(SHOWN, CHILD, || {
        let behind_configure = Plant::Attach(PortError::Native("mtu", -libc::EINVAL));
        let held_pool = Plant::Refuse(ReleaseStage::HeaderPool);
        let asked = (1, Some(QUIET));
        let rows: [(&str, Ending, Result<u8, &str>, Remains); 6] = [
            (
                "refused at the registration",
                (Some(Stage::Registration), None, false),
                Err("the start failed at Registration("),
                asked,
            ),
            (
                "refused at the caller's attach",
                (Some(Stage::CallerAttach), None, false),
                Err("the start failed at CallerAttach("),
                asked,
            ),
            (
                "refused at the port's attach behind the driver's configure",
                (Some(Stage::PortAttach), Some(behind_configure), false),
                Err("the start failed at PortAttach("),
                asked,
            ),
            (
                "a release held at the header pool",
                (None, Some(held_pool), false),
                Err("the release held: "),
                asked,
            ),
            (
                "a served start",
                (None, None, false),
                Ok(SERVED),
                (0, Some(QUIET)),
            ),
            (
                "refused at the arena",
                (Some(Stage::Arena), None, false),
                Err("the start failed at Arena("),
                (0, Some(LIVE)),
            ),
        ];
        for physical in [false, true] {
            let host = Scene {
                physical,
                ..Scene::default()
            };
            let on = posture(physical);
            let left = rows.map(|(row, ending, how, _)| {
                let (ended, left) = gone(&format!("{row}, {on}"), &told(host, ending));
                let as_the_row_says = match (&ended, how) {
                    (Ok(value), Ok(served)) => *value == served,
                    (Err(panic), Err(text)) => panic.starts_with(text),
                    _ => false,
                };
                assert!(as_the_row_says, "{row}, {on}: the call ended {ended:?}");
                (row, left)
            });
            assert_eq!(
                left,
                rows.map(|(row, .., left)| (row, left)),
                "{on}: each row's asks for a stop and the register its start left"
            );
            // The unwind ahead of the initialization, which is let go as before.
            let quiet = Scene {
                register: Some(QUIET),
                ..host
            };
            let ahead = (None, Some(Plant::Unwinds(Stage::Environment)), false);
            let row = format!("an unwind at the environment's entry over a quiet register, {on}");
            assert_eq!(
                gone(&row, &told(quiet, ahead)),
                (
                    Err("the scripted Environment stage unwinds".to_owned()),
                    (1, Some(QUIET))
                ),
                "{row}: the stage's panic behind one ask, a read that shows bus mastering off"
            );
        }
    });
}

const HELD: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_holds_its_thread_where_its_function_s_stop_is_not_shown",
);

/// A start of the runner whose function's stop is not shown parks its thread for good, behind one attempt at the stop, with the notice of a hardware case's function in reach, and the runner's call neither returns nor unwinds: a start refused at the port's attach over a function whose command register reads all zeroes; one refused at the caller's attach over that register; one refused at the registration whose claimed access takes no write, so the register stays as the probe left it; one refused at the environment's initialization, where no port shows the start to control the function, nothing is written and the register reads bus mastering on; one whose body unwinds over the all-zero register; and that last one under the hardware cases' own supervisor, which panics where the started port's drop asks it to contain while the body's panic unwinds. AN UNWOUND START SHOWS NO RESET: two more rows park behind a clear that reads back. A start whose body unwinds over the live register parks behind the runner's one ask, with bus mastering read off. A served start under the hardware cases' supervisor, over a card that answers no reset, has the scripted clock reach the teardown's deadline right behind the stamp of its release's begin: the release does not admit its caller's stop and holds there as expired, the started port stops as its drop stops it, its clear reads back and its reset is not shown, and the port asks the supervisor, whose panic leaves that drop and the bring-up's call. The runner's ask then reads the clear back once more, and the thread parks all the same. Each row's park is told inside [`PROMPT`], 30 seconds, and no return and no unwind of the runner's call is told inside [`UNRETURNED`], 200 milliseconds, behind it. Every row runs under an IOMMU and on a host with no IOMMU that the start's words allow, as the rows of [`the_runner_shows_its_function_stopped_ahead_of_its_panic`] do, and what the rows of one host told is compared as one table. A last start is refused at the port's attach with a stop of the function that unwinds wherever it is asked: the release's ask unwinds out of the bring-up, the runner's own ask unwinds as well, and the thread parks behind those two asks with the register as the probe left it.
///
/// The case rejects a runner that asks the stop and parks nowhere, whether it drops the stop's result or reads it and skips the hold: each row's call then leaves its thread behind one ask, with the start's error or the body's unwind, and its process ends with the function in reach. The two rows behind a clear that reads back reject a runner that takes that clear for the function's reset behind an unwind: the body's unwind then leaves the runner's call with the body's panic, and the unwind out of the expired gate's drop with the supervisor's, each over a function whose queues stand as its probe and its driver programmed them. The last start rejects a runner that asks the stop bare behind a bring-up that unwound: the stop's panic then leaves the runner's call ahead of its hold, in the place of the bring-up's own. The row refused at the caller's attach rejects a reading that classes a caller's refusal with the refusals behind an attached port: that reading finds no stop of a port proven behind the release held at the port's stop and asks again, so the row reads two attempts at the stop. The last row rejects a port whose drop lets its supervisor's panic out: that second panic leaves a destructor inside the body's unwind and aborts the process ahead of the runner's reading of the function, and the case's child ends by the abort with no park told. The case first holds that supervisor to its panic, outside an unwind and on a thread that unwinds: under a supervisor that returns there, the last row passes over such a port as well. The rows on a host with no IOMMU reject a runner that skips its hold where its words allow such a host: its call then leaves the thread with the function in reach.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_holds_its_thread_where_its_function_s_stop_is_not_shown() {
    run_in_scratch(HELD, CHILD, || {
        let asked = catch_unwind(|| Unexpected.contain());
        assert!(
            asked.is_err(),
            "outside an unwind, the hardware cases' supervisor panics where it is asked to contain"
        );
        /// Asks the hardware cases' supervisor to contain where it drops, and keeps whether the request panicked.
        struct Asks<'a>(&'a Cell<bool>);
        impl Drop for Asks<'_> {
            fn drop(&mut self) {
                self.0.set(catch_unwind(|| Unexpected.contain()).is_err());
            }
        }
        let panicked = Cell::new(false);
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _asks = Asks(&panicked);
            panic!("{UNWOUND}");
        }));
        assert!(
            unwound.is_err() && panicked.get(),
            "on a thread that unwinds, the hardware cases' supervisor panics where it is asked to contain"
        );
        let zeroed = Scene {
            register: Some(0),
            ..Scene::default()
        };
        let unwritable = Scene {
            unwritable: true,
            ..Scene::default()
        };
        let hardware = Scene {
            hardware: true,
            ..zeroed
        };
        // Under the hardware cases' supervisor, over a card that answers no reset.
        let deaf = Scene {
            hardware: true,
            deaf: true,
            ..Scene::default()
        };
        let rows: [(&str, Scene, Ending, u16); 8] = [
            (
                "refused at the port's attach over a register that reads all zeroes",
                zeroed,
                (Some(Stage::PortAttach), None, false),
                0,
            ),
            (
                "refused at the caller's attach over a register that reads all zeroes",
                zeroed,
                (Some(Stage::CallerAttach), None, false),
                0,
            ),
            (
                "refused at the registration with an access that takes no write",
                unwritable,
                (Some(Stage::Registration), None, false),
                LIVE,
            ),
            (
                "refused at the environment's initialization, with no port shown",
                Scene::default(),
                (Some(Stage::Environment), None, false),
                LIVE,
            ),
            (
                "a body that unwinds over a register that reads all zeroes",
                zeroed,
                (None, None, true),
                0,
            ),
            (
                "a body that unwinds over that register, under the hardware cases' supervisor",
                hardware,
                (None, None, true),
                0,
            ),
            (
                "a body that unwinds over a register whose clear reads back",
                Scene::default(),
                (None, None, true),
                QUIET,
            ),
            (
                "an unwind out of the drop of a started port behind an expired gate, over a card that answers no reset",
                deaf,
                (None, Some(Plant::CrossAtArm), false),
                QUIET,
            ),
        ];
        for physical in [false, true] {
            let on = posture(physical);
            let read = rows.map(|(row, scene, ending, _)| {
                let seen = told(Scene { physical, ..scene }, ending);
                let first = seen.recv_timeout(PROMPT);
                (row, first, seen.recv_timeout(UNRETURNED))
            });
            let parked = rows.map(|(row, .., register)| {
                let parked = Told::Parked(HELD_IN_REACH.to_owned(), 1, Some(register));
                (row, Ok(parked), Err(mpsc::RecvTimeoutError::Timeout))
            });
            assert_eq!(
                read, parked,
                "{on}: each row's thread parks behind one attempt at the stop, and the runner's \
                 call tells no end behind the park"
            );
        }
        let unwinds = (Some(Stage::PortAttach), Some(Plant::ClearUnwinds), false);
        let seen = told(Scene::default(), unwinds);
        let read = (seen.recv_timeout(PROMPT), seen.recv_timeout(UNRETURNED));
        let parked = Told::Parked(HELD_IN_REACH.to_owned(), 2, Some(LIVE));
        assert_eq!(
            read,
            (Ok(parked), Err(mpsc::RecvTimeoutError::Timeout)),
            "a stop of the function that unwinds at each ask: the thread parks behind the \
             runner's own ask, the second, and the runner's call tells no end behind the park"
        );
    });
}

const TURNED_AWAY: &str = concat!(
    "native::bringup_tests::runner::",
    "a_port_s_stop_that_the_deadline_turned_away_leaves_the_function_in_reach",
);

/// A port's stop that the teardown's deadline turned away leaves the function in reach, whatever a clear of its bus mastering would show. The start claims its function, attaches its port and is refused at the registration's verify, so the port is configured and holds no receive pool. In the first two rows the caller's stop is admitted and gives its proof late: the scripted clock passes the deadline inside it, with the expiry published under the first plant and with the worker left in its wait under the second. The release does not admit the port's stop and is held there as expired with the caller's stop alone as ran. In the four rows behind them the deadline has passed at the release's first gate, the caller's: under a clock that passes right behind the begin's stamp, and under one that reaches the deadline there with the worker left in its wait, for the start refused at its verify and for one refused at its port's attach, which attached no port. The release admits no stop, the caller's among them, and is held at the caller's stop as expired with nothing as ran. In every row the script is called for no stage behind the stages that ran, the card takes no stop of its driver and no reset, nothing is undone, the arena makes no unmap call and stays mapped, and the function's bus mastering reads as the probe left it, over a register that would take a clear and read it back. The reading of that start answers in reach and asks the function's stop no question: the stop would clear bus mastering and read the clear back, which resets nothing, and the card's event queue writes until its own reset. The runner then holds its thread on such starts under the hardware cases' own supervisor, which panics on the watchdog's thread, under an IOMMU and on a host with no IOMMU that the start's words allow: behind the gate of the port's stop the park is told with the notice of a function in reach, and behind the caller's gate, where the caller's device took no stop either, with both sentences, the device's and then the function's; each behind no ask and over the register as the probe left it, and no return and no unwind of the runner's call is told behind it.
///
/// The case rejects a reading that asks the function's stop behind a port's stop that was not admitted and takes its answer: the coordinator's rows then read one ask and a function out of reach, and the runner's call leaves its thread with the start's error, so a failed case unwinds and exits while the card can still write. The rows of the caller's gate reject a reading that holds the rule for the gate of the port's stop alone: it asks behind the caller's gate, the clear reads back, and the start is let go.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_port_s_stop_that_the_deadline_turned_away_leaves_the_function_in_reach() {
    use crate::native::in_reach;
    run_in_scratch(TURNED_AWAY, CHILD, || {
        let (caller, stop) = (ReleaseStage::CallerStop, ReleaseStage::PortStop);
        // The stage that refuses, the clock's plant, the stage the release is held at, and the stages that ran.
        let rows = [
            (Stage::Verify, Plant::Expire(stop), stop, vec![caller]),
            (Stage::Verify, Plant::Cross(stop), stop, vec![caller]),
            (Stage::Verify, Plant::DueAtArm, caller, vec![]),
            (Stage::Verify, Plant::CrossAtArm, caller, vec![]),
            (Stage::PortAttach, Plant::DueAtArm, caller, vec![]),
            (Stage::PortAttach, Plant::CrossAtArm, caller, vec![]),
        ];
        for (refuses, plant, at, ran) in rows {
            let plant = (refuses, plant);
            let mut process = Process::new();
            Stages::<TestPlatform>::claim(&mut process.stages, &process.inventory)
                .expect("the scripted function is claimed");
            let (ended, log) = process.served(Some(plant.0), Some(plant.1));
            let held = Held {
                stage: at,
                cause: Cause::Expired,
                ran: ran.clone(),
            };
            assert_eq!(ended.release, Err(held), "{plant:?}: the hold of the start");
            assert_eq!(downs(&log), ran, "{plant:?}: no stage behind the hold");
            let acts = process.script.card.acts();
            let released: Vec<Act> = ran.iter().map(|stage| Act::Release(*stage)).collect();
            assert_eq!(
                acts, released,
                "{plant:?}: a port with no receive pool takes no stop and no reset at its drop"
            );
            let asked = Cell::new(false);
            let reach = in_reach(
                ended.body.as_ref().err(),
                Some(&ended.release),
                false,
                || {
                    asked.set(true);
                    Stages::<TestPlatform>::stop_function(&mut process.stages)
                },
            );
            assert_eq!(
                (reach, asked.get(), process.script.counted.clears()),
                (true, false, 0),
                "{plant:?}: in reach, with the function's stop not asked"
            );
            assert_eq!(
                process.script.counted.undone(),
                0,
                "{plant:?}: nothing undone"
            );
            assert_eq!(
                (process.unmaps(), process.mapped()),
                (0, 1),
                "{plant:?}: no unmap call, and the arena mapped"
            );
            let mastering = process.stages.pci.command() & BUS_MASTER;
            assert_ne!(mastering, 0, "{plant:?}: the function as the probe left it");
            assert_eq!(
                process.supervisor.requests(),
                1,
                "{plant:?}: the watchdog asked"
            );
        }
        for physical in [false, true] {
            let on = posture(physical);
            let hardware = Scene {
                hardware: true,
                physical,
                ..Scene::default()
            };
            let ending = (Some(Stage::Verify), Some(Plant::Expire(stop)), false);
            let seen = told(hardware, ending);
            let read = (seen.recv_timeout(PROMPT), seen.recv_timeout(UNRETURNED));
            let parked = Told::Parked(HELD_IN_REACH.to_owned(), 0, Some(LIVE));
            assert_eq!(
                read,
                (Ok(parked), Err(mpsc::RecvTimeoutError::Timeout)),
                "{on}: behind the gate of the port's stop the runner parks behind no ask, and its call tells no end behind the park"
            );
            // The caller's gate, behind a port's attach that refused: neither the caller's device nor the function took a stop, and the park names both.
            let ending = (Some(Stage::PortAttach), Some(Plant::CrossAtArm), false);
            let seen = told(hardware, ending);
            let read = (seen.recv_timeout(PROMPT), seen.recv_timeout(UNRETURNED));
            let both = format!("{}\nkestrike: {HELD_IN_REACH}", stage::HELD_UNSTOPPED);
            let parked = Told::Parked(both, 0, Some(LIVE));
            assert_eq!(
                read,
                (Ok(parked), Err(mpsc::RecvTimeoutError::Timeout)),
                "{on}: behind the caller's gate the runner parks behind no ask, and its call tells no end behind the park"
            );
        }
    });
}

const CARD_NAMED: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_names_the_card_behind_a_release_held_at_the_caller_s_stop",
);

/// A PORT THE RELEASE DID NOT STOP SHOWS NO RESET, at the runner: a served start whose release returns held at the caller's stop parks its thread behind both sentences, the device's and then the network function's, whatever held the release there. In the first row the caller's stop refuses; in the second it gives a proof of another registration's lease, which the registration refuses; in the third it gives none and keeps its lease, which the release counts. Each release ran the burst's hand-back alone and dropped the started port it still held. The runner asks the function's stop once, its clear reads back, and the park names the card all the same, over a register that reads bus mastering off: that clear shows no reset, and the port's stop stage never ran. Every row runs under an IOMMU and on a host with no IOMMU that the start's words allow, and no return and no unwind of the runner's call is told behind a park.
///
/// The case rejects a runner that reads such a release by the clear's answer: its park then holds the device's sentence alone, and an operator who reads it takes the card for stopped. It rejects as well a reading that holds the rule for the caller's own refusal and not for a refused proof or a kept lease.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_names_the_card_behind_a_release_held_at_the_caller_s_stop() {
    run_in_scratch(CARD_NAMED, CHILD, || {
        let rows = [
            (
                "the caller's own refusal",
                Plant::Refuse(ReleaseStage::CallerStop),
            ),
            ("a proof that the registration refuses", Plant::ForeignProof),
            ("a lease that no proof retired", Plant::NoProof),
        ];
        let both = format!("{}\nkestrike: {HELD_IN_REACH}", stage::HELD_UNSTOPPED);
        for physical in [false, true] {
            let on = posture(physical);
            let host = Scene {
                physical,
                ..Scene::default()
            };
            let read = rows.map(|(row, plant)| {
                let seen = told(host, (None, Some(plant), false));
                let first = seen.recv_timeout(PROMPT);
                (row, first, seen.recv_timeout(UNRETURNED))
            });
            let parked = rows.map(|(row, _)| {
                let parked = Told::Parked(both.clone(), 1, Some(QUIET));
                (row, Ok(parked), Err(mpsc::RecvTimeoutError::Timeout))
            });
            assert_eq!(
                read, parked,
                "{on}: each row's thread parks behind both sentences and one ask, and the runner's call tells no end behind the park"
            );
        }
    });
}

const REFUSED: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_refuses_a_function_it_cannot_claim_ahead_of_every_stage",
);

/// A runner whose recorded function's `config` refuses its open panics where it claims the function, ahead of its bring-up, with the claim's refusal: no stage is called and no stop is asked. The start runs on a thread of its own in a child of the case, as the rows of [`the_runner_shows_its_function_stopped_ahead_of_its_panic`] do, and a park told in the refusal's place fails the case with the park's notice. The child plants the default action of `SIGXFSZ` first, the one under which a write at the file size limit ends a process, and reads the action as ignore behind the refusal: the runner sets the write signals ignored ahead of its claim, so ahead of every stage and every write a case makes with its function live.
///
/// The case rejects a runner that opens the function only where its start ends: it probes first, and then holds its host for a refusal that stood ahead of the probe. Its last reading rejects a runner that leaves the write signals as it found them: under the hardware lane a case's write at its output file's size limit then ends the process with the function's bus mastering on, ahead of the runner's stop and of its hold.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_refuses_a_function_it_cannot_claim_ahead_of_every_stage() {
    run_in_scratch(REFUSED, CHILD, || {
        // SAFETY: `SIG_DFL` selects the kernel's default action for `SIGXFSZ` alone.
        let planted = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_DFL) };
        assert_ne!(planted, libc::SIG_ERR, "SIGXFSZ accepts the default action");
        let unopenable = Scene {
            unopenable: true,
            ..Scene::default()
        };
        let seen = told(unopenable, (None, None, false));
        let claim = "the claim of the network function refused: Port(Pci(NotFound))";
        let refused = Told::Left(Err(claim.to_owned()), (0, 0), 0, None);
        assert_eq!(
            seen.recv_timeout(PROMPT),
            Ok(refused),
            "no stage is called and no stop is asked"
        );
        // SAFETY: sets the action of `SIGXFSZ` alone and returns the one it replaces.
        let found = unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        assert_eq!(
            found,
            libc::SIG_IGN,
            "the runner set SIGXFSZ ignored ahead of its claim"
        );
    });
}

const OWNER: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_claims_the_network_function_alone_over_an_owner_s_inventory",
);

/// What a start of the runner over an owner's inventory left: how the call ended; its asks for the network function's stop, with that function's command register; the controller's command register; and whether the release called the stop of the allowed functions.
type Owned = (Result<u8, String>, Remains, Option<u16>, bool);

/// One start of the runner on a thread of its own, over a fresh scripted process whose inventory is an owner's: it records the volume's controller beside the port, and the scripted host shows that controller on `vfio-pci` with its bus mastering on. The start hands the scripted caller's stage, and the script then holds the environment's list to the controller ahead of the interface; where `alone`, it hands the unit stage, which brings no device, and the script holds that list to the interface alone. The thread tells what the start left where the runner's call leaves its frame, and the park's notice where the runner parks.
fn owned(ending: Ending, alone: bool) -> mpsc::Receiver<Result<Owned, String>> {
    let (told, seen) = mpsc::channel();
    let start = std::thread::spawn(move || {
        let mut process = Process::new();
        let inventory = mappings(true);
        let recorded = inventory.nvme.as_ref();
        let bdf = &recorded
            .expect("an owner's inventory records the volume")
            .bdf;
        let controller = process.stages.host.0.pci(bdf);
        bound(&process.stages.host.0, bdf, VFIO);
        function_files(&controller, LIVE, Some(false));
        process.script.volume.set(!alone);
        process.inventory = inventory;
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parks.send(Err(why.to_owned()));
        })));
        let supervisor = process.supervisor.clone();
        let ended = started(&mut process, supervisor, ending, alone);
        let allowed = process.script.allowed.get();
        let _ = told.send(Ok((
            ended,
            left(&process),
            command_at(&controller),
            allowed,
        )));
    });
    // A parked thread stands for the life of its process.
    std::mem::forget(start);
    seen
}

/// The runner over an owner's inventory, which records the volume's controller beside the port. The runner's claim is the network function's alone: it claims over the inventory with no controller recorded, which the stages' claim takes, and it starts over the inventory whole, so the environment's stage is given both functions. A served start returns its body's value behind its port's stop. A start refused at its registration ends with that refusal, behind the one ask for the network function's stop, which reads back, and which the release makes at its port's stop stage, ahead of the environment's finish and the arena's release: the refused start's release reads the port's stop, the environment's finish and the arena's release. Under the runner's claim that stage speaks of the network function alone and the release makes no stop of the functions the environment was allowed: the script's stop of the allowed functions is called for neither start. The controller's command register reads as it stood, bus mastering on: neither the runner nor the release writes it, and it is left to its caller's stage.
///
/// The case rejects a runner that claims over its start's whole inventory: the stages' claim refuses an inventory that records a storage controller, and each start then ends at the refused claim, ahead of every stage. It rejects a runner that starts over the inventory it claimed with: the environment's stage is then given a list without the controller, which the script refuses. It rejects a release that runs its stop of the allowed functions under a claim: that stop is then called. And it rejects a release that makes no stop under a claim: the refused start's release then names no port's stop.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_claims_the_network_function_alone_over_an_owner_s_inventory() {
    run_in_scratch(OWNER, CHILD, || {
        let released = "Ok(ReleaseReport { stages: [PortStop, EnvironmentFinish, ArenaRelease] })";
        let refusal = planted(Stage::Registration);
        let refused = format!("the start failed at {refusal:?}: {released}");
        let rows: [(&str, Ending, Result<u8, String>, Remains); 2] = [
            (
                "a served start",
                (None, None, false),
                Ok(SERVED),
                (0, Some(QUIET)),
            ),
            (
                "refused at the registration",
                (Some(Stage::Registration), None, false),
                Err(refused),
                (1, Some(QUIET)),
            ),
        ];
        for (row, ending, ended, network) in rows {
            let told = owned(ending, false).recv_timeout(PROMPT);
            let left: Owned = (ended, network, Some(LIVE), false);
            assert_eq!(told, Ok(Ok(left)), "{row}");
        }
    });
}

const EDGED: &str = concat!(
    "native::bringup_tests::runner::",
    "the_page_edge_wrapper_hands_the_bring_up_its_role_s_refused_claim_ahead_of_every_stage",
);

/// The runner through the page-edge wrapper, as the hardware cases' roles start it, with a stage that claims its controller, as an owner's stage does, over an owner's inventory. Another device took the recorded address: the PCI pair that the host of the stage's claim shows there is not the recorded one. The stage's claim refuses, and the wrapper hands the bring-up that refusal: the runner's call ends with the start's error of a refused claim and a release of no stage. No stage of the script ran, so the environment's stage was given no address; no stop of the network function is asked, and its command register reads as the fixture made it; nothing was reserved; and the stage holds no claim. With the recorded pair at the address the same start passes its claim and ends where the script refuses it, at the registration, behind the one ask for the network function's stop, which reads back, and the stage holds its claim: the first start's refusal is the pair's and not the scene's. Through the wrapper that second start's stage also hears of the arena's and the environment's stages, each behind its completion and in that order, and gets its one call between the finish and the arena's release, which tells it of no view. Each start runs on the child's own thread, over a fresh scripted process.
///
/// The case rejects a wrapper that keeps the trait's default claim, which claims nothing: the first start then runs the arena's and the environment's stages and ends with the registration's refusal in the claim's place, and the second start's stage holds no claim. It rejects a wrapper that asks the stage's claim and drops its refusal, and one that asks the stage's claim at its attach, behind the arena, the environment and the registration: under each the first start ends with the registration's refusal. It rejects a wrapper that keeps the trait's default of `completed` or of `ahead_of_arena_release`: the second start's stage then hears of no completed stage or gets no call ahead of the arena's release.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_page_edge_wrapper_hands_the_bring_up_its_role_s_refused_claim_ahead_of_every_stage() {
    run_in_scratch(EDGED, CHILD, || {
        let inventory = mappings(true);
        let recorded = inventory.nvme.clone();
        let nvme = recorded.expect("an owner's inventory records the volume");
        // One start through the wrapper over a fresh process, whose stage claims its controller on a host of its own, which shows `pair` at the recorded address: the panic's text where the runner's call unwound, and the process as the start left it, with the host its stage claims on. The script refuses the registration, so a start that passes its claim ends ahead of the page-edge check.
        let edged = |pair: (u16, u16)| {
            let mut process = Process::new();
            let controller = process.stages.host.0.pci(&nvme.bdf);
            bound(&process.stages.host.0, &nvme.bdf, VFIO);
            function_files(&controller, LIVE, Some(false));
            process.script.volume.set(true);
            process.inventory = inventory.clone();
            let owner = crate::bind::authority_tests::Setup::new();
            let function = owner.host().pci(&nvme.bdf);
            std::fs::write(function.join("vendor"), format!("{:#06x}\n", pair.0)).unwrap();
            std::fs::write(function.join("device"), format!("{:#06x}\n", pair.1)).unwrap();
            process.caller.claiming = Some((owner.host().clone(), nvme.clone()));
            process.script.fail.set(Some(Stage::Registration));
            let supervisor: Arc<dyn Supervisor> = process.supervisor.clone();
            // The script keeps no mock over the start's arena behind the call, however the call ends.
            let stages = Uncached(&mut process.stages);
            let ended = catch_unwind(AssertUnwindSafe(|| {
                stopped_or_held(
                    &mut *stages.0,
                    &config(),
                    (&process.inventory, None),
                    supervisor,
                    TestPlatform::heap(4096),
                    &mut Edges(&mut process.caller),
                    |dataplane, _| (Returned::Transport(dataplane.transport), SERVED),
                )
            }));
            drop(stages);
            let ended = ended.map_err(|panic| panic.downcast_ref::<String>().cloned());
            (ended, process, owner)
        };
        let (ended, process, _owner) = edged((nvme.pci.0, nvme.pci.1 ^ 0x0100));
        let claim: StartError<Refused> = StartError::CallerClaim(Refused);
        let refused = format!("the start failed at {claim:?}: Ok(ReleaseReport {{ stages: [] }})");
        assert_eq!(
            ended,
            Err(Some(refused)),
            "another pair at the recorded address: the call ends with the claim's refusal"
        );
        assert_eq!(process.script.counted.read(), (0, 0), "no stage ran");
        assert_eq!(
            left(&process),
            (0, Some(LIVE)),
            "no stop is asked, and the function reads as the fixture made it"
        );
        assert!(!process.latched(), "the start reserved nothing");
        assert!(process.caller.claimed.is_none(), "the stage holds no claim");
        let (ended, process, _owner) = edged(nvme.pci);
        let released = "Ok(ReleaseReport { stages: [PortStop, EnvironmentFinish, ArenaRelease] })";
        let refusal = planted(Stage::Registration);
        let refused = format!("the start failed at {refusal:?}: {released}");
        assert_eq!(
            ended,
            Err(Some(refused)),
            "the recorded pair: the call ends with the registration's refusal"
        );
        assert_eq!(
            left(&process),
            (1, Some(QUIET)),
            "the one ask for the function's stop reads back"
        );
        assert!(
            process.caller.claimed.is_some(),
            "the stage holds its claim"
        );
        assert_eq!(
            process.script.reached.take(),
            [Stage::Arena, Stage::Environment],
            "the stage hears of each stage that completed, in the start's order"
        );
        assert_eq!(
            process.script.arena_next.take(),
            [false],
            "the stage's one call ahead of the arena's release, told of no view"
        );
    });
}

const ALONE: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_starts_a_stage_that_brings_no_device_over_the_record_with_no_controller",
);

/// The runner with the unit stage, which brings no device, over an owner's inventory, which records the volume's controller beside the port. The runner starts such a stage over the record with no controller, the one its claim is made over: the start is served, and the scripted environment's stage, which this case holds to the interface alone, is given no address of the controller. The network function reads stopped behind the port's own stop, with no ask of the runner's. The controller's command register reads as it stood, bus mastering on, and the release calls no stop of the allowed functions.
///
/// The case rejects a runner that hands a stage that brings no device the whole record: the bring-up refuses that start for its role, ahead of every stage, and the runner's call ends with that refusal in the served value's place.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_starts_a_stage_that_brings_no_device_over_the_record_with_no_controller() {
    run_in_scratch(ALONE, CHILD, || {
        let told = owned((None, None, false), true).recv_timeout(PROMPT);
        let left: Owned = (Ok(SERVED), (0, Some(QUIET)), Some(LIVE), false);
        assert_eq!(told, Ok(Ok(left)));
    });
}

const MARKED: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_s_start_keeps_the_boot_mark_under_the_lock_it_is_given",
);

#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_s_start_keeps_the_boot_mark_under_the_lock_it_is_given() {
    run_in_scratch(MARKED, CHILD, || {
        let base = crate::bind::fixture::disk_temp_base();
        let state = crate::scratch::own_dir(&base, "runner-mark", 0o700);
        let mark = || std::fs::read(state.join("cell-unstopped")).ok();
        let start = |lock: OwnerLock, ending: Ending, register: Option<u16>| {
            let mut process = Process::new();
            process.lock = Some(lock);
            process.script.function.set(register);
            let supervisor: Arc<dyn Supervisor> = process.supervisor.clone();
            let ended = started(&mut process, supervisor, ending, false);
            let lock = process.lock.take().expect("the start's lock");
            (ended, process.script.counted.read(), lock)
        };
        let lock = OwnerLock::acquire(&state).expect("the case's own directory locks");
        let (ended, _, lock) = start(lock, (None, None, false), None);
        assert_eq!((ended, mark()), (Ok(SERVED), None), "a served start");
        // An unwind that the runner lets go: the environment's stage unwinds at its entry, ahead of its taking of the reservation, over a register that reads bus mastering off. The mark was laid ahead of the arena.
        let ahead = (None, Some(Plant::Unwinds(Stage::Environment)), false);
        let (ended, _, lock) = start(lock, ahead, Some(QUIET));
        let unwound = "the scripted Environment stage unwinds".to_owned();
        assert_eq!(ended, Err(unwound));
        let laid = Some(BOOT.as_bytes().to_vec());
        assert_eq!(mark(), laid, "an unwound start leaves the mark");
        let (ended, steps, _lock) = start(lock, (None, None, false), None);
        let refused = ended.expect_err("the mark refuses the next start");
        let named = refused.starts_with("the start failed at BootMark(");
        assert!(named, "{refused}");
        assert_eq!(steps, (0, 0), "no stage is called");
        assert_eq!(mark(), laid, "the refused start leaves the mark");
        // A body that unwinds stands behind its start's native initialization: the runner parks its thread, and the mark stands under the lock that the parked thread keeps.
        let other = crate::scratch::own_dir(&base, "runner-mark-held", 0o700);
        let (told, parked) = mpsc::channel();
        let under = other.clone();
        let held = std::thread::spawn(move || {
            crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
                let _ = told.send(why.to_owned());
            })));
            let mut process = Process::new();
            let lock = OwnerLock::acquire(&under).expect("the row's own directory locks");
            process.lock = Some(lock);
            let supervisor: Arc<dyn Supervisor> = process.supervisor.clone();
            let _ = started(&mut process, supervisor, (None, None, true), false);
        });
        // A parked thread stands for the life of its process.
        std::mem::forget(held);
        assert_eq!(
            parked.recv_timeout(PROMPT),
            Ok(HELD_IN_REACH.to_owned()),
            "a body that unwinds parks its thread"
        );
        let mark = std::fs::read(other.join("cell-unstopped")).ok();
        assert_eq!(mark, laid, "an unwound body leaves the mark");
        let _ = std::fs::remove_dir_all(&state);
    });
}
