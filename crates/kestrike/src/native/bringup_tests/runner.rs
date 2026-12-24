//! The hardware cases' shared runner over the scripted stages: what its start leaves of the scripted network function where it ends, and where its thread parks. The runner calls the bring-up itself, so THE DIRECT CALLER'S RULE is the runner's to keep: its process ends only with the function's bus mastering cleared and read back.

use std::sync::mpsc;

use super::super::pci_tests::command_at;
use super::*;
use crate::net::ena_hardware_tests::stopped_or_held;

/// The notice a parked thread of the runner attempts, as the hold is given it.
const HELD_IN_REACH: &str = "the hardware case's network function may still reach memory: no stop of its port is proven, and its bus mastering is not shown off";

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

/// One start of the shared runner over `process`'s scripted stages, which ends as `ending` says: the body's value where the runner returned, and the panic's text where it unwound.
fn started(process: &mut Process, (fail, plant, unwinds): Ending) -> Result<u8, String> {
    process.script.fail.set(fail);
    process.script.plant.set(plant);
    // The script keeps no mock over the start's arena behind the call, however the call ends.
    let stages = Uncached(&mut process.stages);
    let ended = catch_unwind(AssertUnwindSafe(|| {
        stopped_or_held(
            &mut *stages.0,
            &config(),
            &process.inventory,
            process.supervisor.clone(),
            TestPlatform::heap(4096),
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

/// How often `process`'s start asked its stages to show the scripted function's bus mastering off, and the function's command register as it reads now.
fn left(process: &Process) -> (usize, u16) {
    (
        process.script.counted.clears(),
        process.stages.pci.command(),
    )
}

/// A start of the runner that ends behind its environment's probe with no stop of a port proven has its function's bus mastering off where the runner's panic leaves the call, by one clear of the runner's own that read back: a start refused at the registration, one refused at the port's attach behind the driver's configure, a served start whose release holds at the header pool, ahead of the undo, and a start whose body unwinds. The panic is the runner's own for the first three, with the start's error or the held release, and the body's for the fourth. Two controls take no clear: a start that served and whose release ran to its end returns the body's value behind the port's own proven stop, and a start refused at the arena, ahead of the environment, leaves the register as it stood.
///
/// The case rejects a runner that panics ahead of its stop: the register then reads bus mastering on where the panic leaves the call, with no clear made. The controls reject a runner that clears at every end.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_runner_shows_its_function_stopped_ahead_of_its_panic() {
    let behind_configure = Plant::Attach(PortError::Native("mtu", -libc::EINVAL));
    let held_pool = Plant::Refuse(ReleaseStage::HeaderPool);
    let rows: [(&str, Ending, &str); 4] = [
        (
            "refused at the registration",
            (Some(Stage::Registration), None, false),
            "the start failed at Registration(",
        ),
        (
            "refused at the port's attach behind the driver's configure",
            (Some(Stage::PortAttach), Some(behind_configure), false),
            "the start failed at PortAttach(",
        ),
        (
            "a release held at the header pool",
            (None, Some(held_pool), false),
            "the release held: ",
        ),
        ("a body that unwinds", (None, None, true), UNWOUND),
    ];
    for (row, ending, text) in rows {
        let mut process = Process::new();
        let ended = started(&mut process, ending);
        let left = left(&process);
        let panic = ended.expect_err(row);
        assert!(panic.starts_with(text), "{row}: the panic reads: {panic}");
        assert_eq!(
            left,
            (1, QUIET),
            "{row}: one clear of the runner's own, read back, ahead of its panic"
        );
    }
    let mut process = Process::new();
    let served = started(&mut process, (None, None, false));
    assert_eq!(
        served,
        Ok(SERVED),
        "a served start returns its body's value"
    );
    assert_eq!(
        left(&process),
        (0, QUIET),
        "the port's own proven stop takes no clear of the runner's"
    );
    let mut process = Process::new();
    let refused = started(&mut process, (Some(Stage::Arena), None, false));
    let panic = refused.expect_err("a refused arena fails the start");
    assert!(panic.starts_with("the start failed at Arena("), "{panic}");
    assert_eq!(
        left(&process),
        (0, LIVE),
        "a start that ended ahead of its environment takes no clear"
    );
}

const HELD: &str = concat!(
    "native::bringup_tests::runner::",
    "the_runner_holds_its_thread_where_its_function_s_stop_is_not_shown",
);

/// The time a row's park must be told within.
const PROMPT: Duration = Duration::from_secs(30);

/// The time inside which a call that returned or unwound would have told so, for a row that holds that neither came behind a park.
const UNRETURNED: Duration = Duration::from_millis(200);

/// What a row's thread tells of its start: that it parked, with the park's notice, the asks for a stop and the function's command register as they stood there, or that the runner's call left the thread's frame, with how.
#[derive(Debug, PartialEq, Eq)]
enum Told {
    Parked(String, usize, Option<u16>),
    Left(Result<u8, String>),
}

/// How a row scripts its function: the command register it reads from the environment's stage on, where the row sets one, and whether the access the runner claims to it takes no write.
type Function = (Option<u16>, bool);

/// One start of the runner on a thread of its own, over a fresh scripted process whose function is `function`, which ends as `ending` says: what the thread tells, first where it parks and then where the runner's call leaves its frame.
fn told((register, unwritable): Function, ending: Ending) -> mpsc::Receiver<Told> {
    let (told, seen) = mpsc::channel();
    let start = std::thread::spawn(move || {
        let mut process = Process::new();
        process.script.function.set(register);
        process.script.unwritable.set(unwritable);
        let (steps, function) = (Arc::clone(&process.script.counted), process.function_dir());
        let parks = told.clone();
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let parked = Told::Parked(why.to_owned(), steps.clears(), command_at(&function));
            let _ = parks.send(parked);
        })));
        // A RETURN IS WITNESSED AS A RETURN: the call's outcome is bound and told, so a runner that returned or unwound behind its stop is seen as one.
        let ended = started(&mut process, ending);
        let _ = told.send(Told::Left(ended));
    });
    // A parked thread stands for the life of its process.
    std::mem::forget(start);
    seen
}

/// A start of the runner whose function's stop is not shown parks its thread for good, behind one attempt at the stop, with the notice of a hardware case's function in reach, and the runner's call neither returns nor unwinds: a start refused at the port's attach over a function whose command register reads all zeroes; one refused at the registration whose claimed access takes no write, so the register stays as the probe left it; one refused at the environment's initialization, where no port shows the start to control the function, nothing is written and the register reads bus mastering on; and one whose body unwinds over the all-zero register. Each row's park is told inside [`PROMPT`], 30 seconds, and no return and no unwind of the runner's call is told inside [`UNRETURNED`], 200 milliseconds, behind it.
///
/// The case rejects a runner that calls the stop and does not read its result, and one that reads it and skips the hold: each then panics with the start's error, or resumes the body's unwind, and its process ends with the function in reach.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_runner_holds_its_thread_where_its_function_s_stop_is_not_shown() {
    run_in_scratch(HELD, Duration::from_secs(120), || {
        let rows: [(&str, Function, Ending, u16); 4] = [
            (
                "refused at the port's attach over a register that reads all zeroes",
                (Some(0), false),
                (Some(Stage::PortAttach), None, false),
                0,
            ),
            (
                "refused at the registration with an access that takes no write",
                (None, true),
                (Some(Stage::Registration), None, false),
                LIVE,
            ),
            (
                "refused at the environment's initialization, with no port shown",
                (None, false),
                (Some(Stage::Environment), None, false),
                LIVE,
            ),
            (
                "a body that unwinds over a register that reads all zeroes",
                (Some(0), false),
                (None, None, true),
                0,
            ),
        ];
        for (row, function, ending, register) in rows {
            let seen = told(function, ending);
            let parked = Told::Parked(HELD_IN_REACH.to_owned(), 1, Some(register));
            assert_eq!(
                seen.recv_timeout(PROMPT),
                Ok(parked),
                "{row}: the thread parks behind one attempt at the stop"
            );
            assert_eq!(
                seen.recv_timeout(UNRETURNED),
                Err(mpsc::RecvTimeoutError::Timeout),
                "{row}: the runner's call left its thread behind the park"
            );
        }
    });
}

/// A runner whose recorded function's `config` refuses its open panics where it claims the function, ahead of its bring-up, with the claim's refusal: no stage is called and no stop is asked.
///
/// The case rejects a runner that opens the function only where its start ends: it probes first, and then holds its host for a refusal that stood ahead of the probe.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn the_runner_refuses_a_function_it_cannot_claim_ahead_of_every_stage() {
    let mut process = Process::new();
    process.script.unopenable.set(true);
    let refused = started(&mut process, (None, None, false));
    let panic = refused.expect_err("the claim refuses");
    let claim = "the claim of the network function refused: Port(Pci(NotFound))";
    assert_eq!(panic, claim);
    let steps = &process.script.counted;
    assert_eq!(
        (steps.read(), steps.clears()),
        ((0, 0), 0),
        "no stage is called and no stop is asked"
    );
}
