//! The hardware cases' shared runner over the scripted stages: what its start leaves of the scripted network function where it ends, and where its thread parks. The runner calls the bring-up itself, so THE DIRECT CALLER'S RULE is the runner's to keep: its process ends only with the function shown stopped: its bus mastering cleared and read back, or read off with nothing written where no port shows its start to control the function, and, read behind either, no request of the function's own pending. That reading is no proof of the reset a port's stop asks of its card: behind a request to contain that the runner recorded on its start's thread, the process ends only where the host also shows the function under an IOMMU.

mod stage;

use std::sync::mpsc;

use super::super::dataplane_tests::BOOT;
use super::super::pci_tests::{command_at, function_files};
use super::*;
use crate::net::ena_hardware_tests::{Edges, HOST, Unexpected, stopped_or_held};

/// The notice a parked thread of the runner attempts, as the hold is given it.
const HELD_IN_REACH: &str = "the hardware case's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, its bus mastering off and no request of its own pending";

/// The notice a thread of the runner attempts ahead of parking behind a request to contain, with its function shown stopped on a host that does not show it under an IOMMU, as the hold is given it.
const HELD_UNRESET: &str = "the hardware case's network function may still reach memory: its supervisor was asked to contain, as a port asks whose stop gave no proof, the function's bus mastering off with no request of its own pending is no proof of its card's reset, and the host does not show the function under an IOMMU";

/// The scripted function's command register as the fixture makes it, live with bus mastering on.
const LIVE: u16 = 0x0406;

/// [`LIVE`] with bus-master enable, bit 2 of the register, cleared.
const QUIET: u16 = 0x0402;

/// What a body that unwinds panics with.
const UNWOUND: &str = "the body's check fails";

/// The ending of a start whose port's driver refuses its stop and whose body unwinds: the dropped port asks its supervisor to contain, behind a clear that reads back. [`RETURNED`] is that start with a body that returns, whose release is held at the port's stop, and [`PROVEN`] a start whose body unwinds over a port whose stop is proven.
const ASKED: Ending = (None, Some(Plant::Refuse(ReleaseStage::PortStop)), true);
const RETURNED: Ending = (None, ASKED.1, false);
const PROVEN: Ending = (None, None, true);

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
    /// The scripted host's IOMMU class lists a unit and the function stands in a group ([`under_a_unit`]): `Some(true)` where sysfs names that group's VFIO device, so the host shows the function under an IOMMU, and `Some(false)` where it names another group's alone, so the reading cannot be made. Unset, the class lists no unit.
    unit: Option<bool>,
    /// An earlier start ran on the row's thread and left it by its body's unwind behind a request to contain, on a host that shows the function under an IOMMU.
    ahead: bool,
}

/// Makes `host` list a unit in the kernel's IOMMU class and hold the scripted network function in a group, whose VFIO device it names by the group's plain name where `named`, and by another group's where not: the bind module then reads the function as under an IOMMU, and with no device named for its group it cannot make the reading.
fn under_a_unit(host: &Host, named: bool) {
    let (group, device) = ("kernel/iommu_groups/7", "class/vfio/7");
    let device = if named { device } else { "class/vfio/0" };
    let function = host.pci(ENI);
    for made in [
        &host.sys.join("class/iommu/dmar0"),
        &host.sys.join(group),
        &host.sys.join(device),
        &function,
    ] {
        std::fs::create_dir_all(made).unwrap();
    }
    std::fs::write(host.sys.join(device).join("dev"), "1:3\n").unwrap();
    std::os::unix::fs::symlink(host.sys.join(group), function.join("iommu_group")).unwrap();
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
        if scene.ahead {
            // The earlier start's own supervisor is asked, once, and its host contains the function, so its call leaves.
            let mut earlier = Process::new();
            under_a_unit(&earlier.stages.host.0, true);
            HOST.set(Some(earlier.stages.host.0.clone()));
            let asked = earlier.supervisor.clone();
            let ended = started(&mut earlier, asked.clone(), ASKED, false);
            assert_eq!((ended, asked.requests()), (Err(UNWOUND.to_owned()), 1));
        }
        let mut process = Process::new();
        process.script.function.set(scene.register);
        process.script.unwritable.set(scene.unwritable);
        process.script.unopenable.set(scene.unopenable);
        process.script.physical.set(scene.physical);
        if let Some(named) = scene.unit {
            under_a_unit(&process.stages.host.0, named);
        }
        // The runner on this thread reads the scripted host, where it reads a host at all.
        HOST.set(Some(process.stages.host.0.clone()));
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

/// A start of the runner that ends behind its environment's probe with no stop of a port proven gets one ask for the function's stop, which reads back, ahead of the runner's panic. Three rows rest on that ask for the register they leave, since no port of theirs started: a start refused at the registration, one refused at the caller's attach and one refused at the port's attach behind the driver's configure read bus mastering off by that clear alone, which their release makes at its port's stop stage under the runner's claim and the runner makes no second time. Two rows hold the runner's own ask and not the register: a served start whose release holds at the header pool, behind the port's own stop, and a start whose body unwinds, whose dropped port clears the register itself. Their register reads bus mastering off with and without the runner's clear, so the count of asks is their one witness. The panic is the runner's own for the first four rows, with the start's error or the held release, and the body's for the fifth. Two controls take no ask: a start that served and whose release ran to its end returns the body's value behind the port's own proven stop, and a start refused at the arena, ahead of the environment, leaves the register as it stood, bus mastering on. Each row's start runs on a thread of its own in a child of the case, which has [`CHILD`], 120 seconds, for its rows: the call's end is told inside [`PROMPT`], 30 seconds, and a park told in its place fails the row with the park's notice. A start whose caller's stop refuses is no row of this case: its thread parks behind the device's line, and the stage case holds it ([`stage`]).Every row runs twice: under an IOMMU, with words that refuse a host with none, and on a host with no IOMMU, in the script's physical-address posture, with words that allow it. What the rows of one host left is compared as one table.
///
/// The case rejects a start that gets no stop where it ends. Under a release that makes none under the runner's claim and a runner that asks none, as one that panics ahead of its stop does, the first three rows read no ask and bus mastering on; under a runner that asks none, the next two read no ask over a register their port cleared. The first three rows reject a runner that asks again behind a release that asked: each then reads two asks. The controls reject a runner that asks at every end: the served start then reads one ask behind its port's own proven stop, and the start refused at the arena parks, since a stop writes nothing where no port shows the start to control the function, and the register reads bus mastering on. The rows on a host with no IOMMU reject a runner that asks no stop where its words allow such a host.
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
        let rows: [(&str, Ending, Result<u8, &str>, Remains); 7] = [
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
                "a body that unwinds",
                (None, None, true),
                Err(UNWOUND),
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
        }
    });
}

const HELD: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_holds_its_thread_where_its_function_s_stop_is_not_shown",
);

/// A start of the runner whose function's stop is not shown parks its thread for good, behind one attempt at the stop, with the notice of a hardware case's function in reach, and the runner's call neither returns nor unwinds: a start refused at the port's attach over a function whose command register reads all zeroes; one refused at the caller's attach over that register; one refused at the registration whose claimed access takes no write, so the register stays as the probe left it; one refused at the environment's initialization, where no port shows the start to control the function, nothing is written and the register reads bus mastering on; one whose body unwinds over the all-zero register; and that last one under the hardware cases' own supervisor, which panics where the started port's drop asks it to contain while the body's panic unwinds. Each row's park is told inside [`PROMPT`], 30 seconds, and no return and no unwind of the runner's call is told inside [`UNRETURNED`], 200 milliseconds, behind it. Every row runs under an IOMMU and on a host with no IOMMU that the start's words allow, as the rows of [`the_runner_shows_its_function_stopped_ahead_of_its_panic`] do, and what the rows of one host told is compared as one table. A last start is refused at the port's attach with a stop of the function that unwinds wherever it is asked: the release's ask unwinds out of the bring-up, the runner's own ask unwinds as well, and the thread parks behind those two asks with the register as the probe left it.
///
/// The case rejects a runner that asks the stop and parks nowhere, whether it drops the stop's result or reads it and skips the hold: each row's call then leaves its thread behind one ask, with the start's error or the body's unwind, and its process ends with the function in reach. The last start rejects a runner that asks the stop bare behind a bring-up that unwound: the stop's panic then leaves the runner's call ahead of its hold, in the place of the bring-up's own. The row refused at the caller's attach rejects a reading that classes a caller's refusal with the refusals behind an attached port: that reading finds no stop of a port proven behind the release held at the port's stop and asks again, so the row reads two attempts at the stop. The last row rejects a port whose drop lets its supervisor's panic out: that second panic leaves a destructor inside the body's unwind and aborts the process ahead of the runner's reading of the function, and the case's child ends by the abort with no park told. The case first holds that supervisor to its panic, outside an unwind and on a thread that unwinds: under a supervisor that returns there, the last row passes over such a port as well. The rows on a host with no IOMMU reject a runner that skips its hold where its words allow such a host: its call then leaves the thread with the function in reach.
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
        let rows: [(&str, Scene, Ending, u16); 6] = [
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

const UNRESET: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_holds_its_thread_behind_a_containment_request_where_no_iommu_holds_its_function",
);

/// A start of the runner that ends behind a request to contain parks its thread for good where the host does not show its function under an IOMMU, though the function's stop is shown. In every row but the sixth the port's driver refuses its stop, over a command register that takes its writes: the port clears bus mastering, which reads back, and asks its supervisor to contain, and the runner's one ask for the function's stop then reads bus mastering off. Five rows park, each told inside [`PROMPT`] with the notice of a function shown stopped and not shown reset, behind that one ask, with no end of the runner's call told inside [`UNRETURNED`] behind it: a body that unwinds under the hardware cases' own supervisor, which panics in the dropped port's stop; one under the script's recorder, which returns; a body that returns under that recorder, whose release is held at the port's stop; a body that unwinds on a host whose reading cannot be made, which lists a unit and names no VFIO device for the function's group; and, as the eighth row, a body that returns on such a host. The three first stand on a host that lists no unit, which their words allow. Three rows leave, behind the one ask: by the body's unwind on a host that shows the function under an IOMMU; by the body's unwind on a host with no unit where the port's stop is proven and the one request on the thread is an earlier start's; and, where a body returns under the recorder on a host that shows the function under an IOMMU, by the runner's panic for the release held at the port's stop.
///
/// The first row rejects a runner that takes the clear's read-back for the stop the port asked and did not prove: its call leaves by the body's unwind. The second rejects a record that the hardware cases' supervisor keeps and the runner does not: under a supervisor that returns, the call leaves by the body's unwind. The third rejects a runner that reads the record behind an unwind alone: its call ends with the held release. The fourth rejects a runner that holds only where the host shows the function under none: its call leaves where the reading cannot be made. The fifth rejects a runner that holds behind every recorded request, and the sixth one that never sets its record back: each parks. The seventh rejects a runner that holds behind every request of a body that returns, whatever the host reads: its thread parks. The eighth rejects a runner that, behind a body that returns, holds only where the host's reading says that no IOMMU contains the function: its call ends with the held release where the reading cannot be made.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn the_runner_holds_its_thread_behind_a_containment_request_where_no_iommu_holds_its_function() {
    run_in_scratch(UNRESET, CHILD, || {
        // Each row: whether its supervisor is the hardware cases' own, what its host lists of a unit, whether an earlier start asked on its thread, its ending, and whether its thread parks.
        let rows = [
            ("the hardware supervisor", true, None, false, ASKED, true),
            ("a supervisor that returns", false, None, false, ASKED, true),
            ("a body that returns", false, None, false, RETURNED, true),
            ("an unreadable host", false, Some(false), false, ASKED, true),
            ("a containing host", true, Some(true), false, ASKED, false),
            ("an earlier request", false, None, true, PROVEN, false),
            ("a held release", false, Some(true), false, RETURNED, false),
            ("a return unread", false, Some(false), false, RETURNED, true),
        ];
        for (row, hardware, unit, ahead, ending, parks) in rows {
            let scene = Scene {
                hardware,
                physical: unit.is_none(),
                unit,
                ahead,
                ..Scene::default()
            };
            let seen = told(scene, ending);
            let first = seen.recv_timeout(PROMPT);
            let unreturned = seen.recv_timeout(UNRETURNED) == Err(mpsc::RecvTimeoutError::Timeout);
            let held = "the release held: ";
            let as_the_row_says = match &first {
                Ok(Told::Parked(why, 1, Some(QUIET))) => parks && unreturned && why == HELD_UNRESET,
                Ok(Told::Left(Err(text), _, 1, Some(QUIET))) if ending.2 => {
                    !parks && text == UNWOUND
                }
                Ok(Told::Left(Err(text), _, 1, Some(QUIET))) => !parks && text.starts_with(held),
                _ => false,
            };
            assert!(as_the_row_says, "{row}: {first:?}, unreturned {unreturned}");
        }
    });
}

/// The acquisition stages between the port's attach and the port's start, in the start's order: an unwind in one of them drops a port that attached, holds its lease and took no receive pool.
const BEHIND_THE_ATTACH: [Stage; 7] = [
    Stage::Map,
    Stage::Verify,
    Stage::CallerCheck,
    Stage::View,
    Stage::HeaderPool,
    Stage::PayloadPool,
    Stage::ReceivePool,
];

/// What the thread of a start whose scripted stage unwound tells: the notice of its park, or how the runner's call left its frame and whether the scripted card still writes there.
#[derive(Debug, PartialEq, Eq)]
enum Unwound {
    Parked(String),
    Left(Result<u8, String>, bool),
}

/// One start of the runner on a thread of its own, over a fresh scripted process, whose scripted `stage` unwinds. Where `unposted`, the port takes no receive pool at its attach, as a native port takes none ahead of its start. Where `deaf`, the card shows no reset. The host has no IOMMU and the start's words allow it, but where `contained`: the host then shows the function under an IOMMU.
fn unwound(stage: Stage, unposted: bool, deaf: bool, contained: bool) -> mpsc::Receiver<Unwound> {
    let (told, seen) = mpsc::channel();
    let start = std::thread::spawn(move || {
        let mut process = Process::new();
        process.script.unposted.set(unposted);
        process.script.card.resets.set(!deaf);
        process.script.physical.set(!contained);
        if contained {
            under_a_unit(&process.stages.host.0, true);
        }
        HOST.set(Some(process.stages.host.0.clone()));
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parks.send(Unwound::Parked(why.to_owned()));
        })));
        let supervisor = process.supervisor.clone();
        let ending = (None, Some(Plant::Unwinds(stage)), false);
        let ended = started(&mut process, supervisor, ending, false);
        let _ = told.send(Unwound::Left(ended, process.script.card.writes()));
    });
    // A parked thread stands for the life of its process.
    std::mem::forget(start);
    seen
}

const UNSTARTED: &str = concat!(
    "native::bringup_tests::runner::",
    "a_port_that_attached_and_never_started_stops_itself_inside_the_runner_s_unwind",
);

/// An unwind between the port's attach and the port's start drops a port that holds its lease and took no receive pool, and that port stops itself inside the unwind, by its own stop with its card's reset behind it, as a started port does. Each of the seven stages there unwinds twice, on a host with no IOMMU that the start's words allow. Over a card that resets, the stop is proven: the runner's call leaves by the stage's own panic, and the card writes no more. Over a card that shows no reset, the stop gives no proof and the port asks its supervisor, which the runner records: its one ask for the function's stop reads bus mastering off, which is no proof of the card's reset, and its thread parks for good with the notice of a function shown stopped and not shown reset, with no end of the runner's call told inside [`UNRETURNED`] behind the park.
///
/// The case rejects a port whose drop stops nothing where no start gave it a receive pool: the runner then reads bus mastering off, finds no request on its record and resumes the unwind, so its process is free to end over a card that still writes, on a host whose IOMMU holds it to nothing.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_port_that_attached_and_never_started_stops_itself_inside_the_runner_s_unwind() {
    run_in_scratch(UNSTARTED, CHILD, || {
        let told = BEHIND_THE_ATTACH.map(|stage| {
            // One start behind the other: the second begins once the first has told its end.
            let reset = unwound(stage, true, false, false).recv_timeout(PROMPT);
            let deaf = unwound(stage, true, true, false);
            let first = deaf.recv_timeout(PROMPT);
            (stage, reset, first, deaf.recv_timeout(UNRETURNED))
        });
        let ruled = BEHIND_THE_ATTACH.map(|stage| {
            let panic = format!("the scripted {stage:?} stage unwinds");
            (
                stage,
                Ok(Unwound::Left(Err(panic), false)),
                Ok(Unwound::Parked(HELD_UNRESET.to_owned())),
                Err(mpsc::RecvTimeoutError::Timeout),
            )
        });
        assert_eq!(
            told, ruled,
            "each stage: over a card that resets, the stage's panic with the card silent; over \
             one that shows no reset, the park's notice and no end of the call behind it"
        );
    });
}

const UNSTARTED_TWIN: &str = concat!(
    "native::bringup_tests::runner::",
    "an_unwind_behind_an_unstarted_port_ends_as_one_behind_a_started_port_does",
);

/// The right twin of [`a_port_that_attached_and_never_started_stops_itself_inside_the_runner_s_unwind`], over a card that shows no reset. On a host that shows the function under an IOMMU the same seven unwinds leave the runner's call by the stage's own panic, with the card still writing: the host's IOMMU holds the card to the process's memory, so an exit is safe there whatever the port's drop asked. And an unwind behind the port's start, at the stations' stage, over a port that holds its receive pool, parks on a host with no IOMMU with the notice of a function shown stopped and not shown reset: the started port's drop asks its supervisor, and the unstarted port's rows above are held to the same end.
///
/// The case rejects a runner that holds behind every unwind whatever its host shows, and a port whose drop asks nothing where its stop gave no proof.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn an_unwind_behind_an_unstarted_port_ends_as_one_behind_a_started_port_does() {
    run_in_scratch(UNSTARTED_TWIN, CHILD, || {
        let told = BEHIND_THE_ATTACH.map(|stage| {
            let seen = unwound(stage, true, true, true);
            (stage, seen.recv_timeout(PROMPT))
        });
        let ruled = BEHIND_THE_ATTACH.map(|stage| {
            let panic = format!("the scripted {stage:?} stage unwinds");
            (stage, Ok(Unwound::Left(Err(panic), true)))
        });
        assert_eq!(
            told, ruled,
            "under an IOMMU each stage's unwind leaves the call with the card still writing"
        );
        let started = unwound(Stage::Stations, false, true, false);
        let read = (
            started.recv_timeout(PROMPT),
            started.recv_timeout(UNRETURNED),
        );
        let parked = Ok(Unwound::Parked(HELD_UNRESET.to_owned()));
        assert_eq!(
            read,
            (parked, Err(mpsc::RecvTimeoutError::Timeout)),
            "behind the port's start, on a host with no IOMMU, the thread parks"
        );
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
        let start = |lock: OwnerLock, ending: Ending| {
            let mut process = Process::new();
            process.lock = Some(lock);
            let supervisor: Arc<dyn Supervisor> = process.supervisor.clone();
            let ended = started(&mut process, supervisor, ending, false);
            let lock = process.lock.take().expect("the start's lock");
            (ended, process.script.counted.read(), lock)
        };
        let lock = OwnerLock::acquire(&state).expect("the case's own directory locks");
        let (ended, _, lock) = start(lock, (None, None, false));
        assert_eq!((ended, mark()), (Ok(SERVED), None), "a served start");
        let (ended, _, lock) = start(lock, (None, None, true));
        assert_eq!(ended, Err(UNWOUND.to_owned()));
        let laid = Some(BOOT.as_bytes().to_vec());
        assert_eq!(mark(), laid, "an unwound body leaves the mark");
        let (ended, steps, _lock) = start(lock, (None, None, false));
        let refused = ended.expect_err("the mark refuses the next start");
        let named = refused.starts_with("the start failed at BootMark(");
        assert!(named, "{refused}");
        assert_eq!(steps, (0, 0), "no stage is called");
        assert_eq!(mark(), laid, "the refused start leaves the mark");
        let _ = std::fs::remove_dir_all(&state);
    });
}
