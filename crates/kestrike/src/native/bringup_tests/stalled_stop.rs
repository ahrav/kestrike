//! A stop of the port that does not return, in the bring-up's release: the release's watch asks the supervisor to contain while the stop stands in its driver, and the release gives nothing back, then or once the stop has returned. The stop is the release's own stage in the first case, and in the second the stop by which a port that a refused caller's stop left running stops in its drop.
//!
//! Each case runs in a child of its own under [`CHILD`], so a release that never returns ends with its child and fails its case.

use std::sync::mpsc;
use std::thread;
use std::time::Instant;

use super::*;

/// How long a case waits, in all, for the release to reach the stalled stop and then for the watch's asking. A release that holds no running watch over that stop asks nothing while the stop stands in its driver, and its case fails here. A right release fails here as well on a host that holds its threads back this long.
const BOUND: Duration = Duration::from_secs(20);

/// How long a case's child may run.
const CHILD: Duration = Duration::from_secs(120);

/// What a release left whose port's driver stood in its stop until the case let it go.
struct Left {
    release: Release<Refused>,
    /// The release stages the script was called for.
    called: Vec<ReleaseStage>,
    /// The registrations undone.
    undone: usize,
    /// The arena's unmap calls and its mappings that stand.
    memory: (usize, usize),
    /// How often the start asked for a teardown watchdog.
    armed: u32,
    stops: Vec<(StopCall, Watched)>,
    /// The scripted function's bus mastering bit.
    mastering: u16,
    /// How often the supervisor was asked.
    asked: u32,
}

/// One served start under `plant`, on a thread of its own, whose port's scripted driver stays in its stop until this call lets it go. With the stop still in its driver, inside one wait of [`BOUND`], the call reads that the supervisor was asked once; that the script recorded every acquisition and, of the release, the stages `ahead` alone; that no registration was undone; and that the arena made no unmap call and stays mapped, from the platform's log, which the scripted driver hands across ahead of its hold. It then lets the one stop go and closes the gate behind it, so a second stop of the driver finds no permission and fails the release's thread, and returns what the release left.
fn stood_in_its_driver(plant: Plant, ahead: &[ReleaseStage]) -> Left {
    let supervisor = Arc::new(Recorder::new());
    let (stands, stood) = mpsc::channel();
    let (let_go, gate) = mpsc::channel::<()>();
    let given = Arc::clone(&supervisor);
    let release = thread::spawn(move || {
        let mut process = Process::new();
        process.supervisor = given;
        let script = Rc::clone(&process.script);
        *process.script.in_stop.borrow_mut() = Some(Box::new(move |_: &Script| {
            // The stop stands in its driver from here until the case lets it go.
            let memory = script.memory.borrow().clone();
            let memory = memory.expect("the start mapped its arena");
            let _ = stands.send((Arc::clone(&script.counted), memory));
            gate.recv()
                .expect("the case lets one stop of the driver go");
        }));
        let (ended, log) = process.served(None, Some(plant));
        ended.body.expect("the start reached its body");
        Left {
            release: ended.release,
            called: downs(&log),
            undone: process.script.counted.undone(),
            memory: (process.unmaps(), process.mapped()),
            armed: process.stages.armed,
            stops: process.script.stops.borrow().clone(),
            mastering: process.stages.pci.command() & BUS_MASTER,
            asked: process.supervisor.requests(),
        }
    });
    let until = Instant::now() + BOUND;
    let (steps, memory) = stood
        .recv_timeout(BOUND)
        .expect("the release reached the stalled stop");
    // The recorder counts its requests and wakes no waiter, so the call looks at the count once a millisecond until the supervisor was asked or the bound has passed.
    while supervisor.requests() == 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(1));
    }
    assert!(
        supervisor.requests() > 0,
        "the watch asked the supervisor with the stop still in its driver"
    );
    assert_eq!(supervisor.requests(), 1, "the watch asked once");
    let recorded = (UP.len(), ahead.len());
    assert_eq!(steps.read(), recorded, "no stage behind the stop");
    assert_eq!(steps.undone(), 0, "no registration was undone");
    let mapped = (memory.calls(Op::Unmap).len(), memory.live());
    assert_eq!(mapped, (0, 1), "no unmap call with the stop in its driver");
    let_go.send(()).expect("the stop stands in its driver");
    drop(let_go);
    release.join().expect("the release returned")
}

const STAGE: &str = concat!(
    "native::bringup_tests::stalled_stop::",
    "a_port_s_stop_that_does_not_return_is_contained_and_the_release_gives_nothing_back",
);

/// A served start hands its transport back, and its port's driver does not return from its stop: the scripted stage passes the teardown watchdog's deadline inside the driver's stop and keeps the stop there until the case lets it go. With the stop still in its driver, as [`stood_in_its_driver`] reads it, the supervisor was asked once, which only the watch can have done, since the port asks behind its driver's answer; the script recorded the burst's hand-back, the caller's stop and the port's stop, and no pool's release; no registration was undone; and the arena made no unmap call and stays mapped. The case then lets the stop go. The stop proves itself behind the deadline, and the release is held at the first pool as expired, with the three stages ahead of it as ran: no pool is released, nothing is undone, the arena makes no unmap call and stays mapped, one watchdog was asked for, each stop read its deadline running at its own call, the driver's among them, and nothing asked a second time.
///
/// The case rejects a release that arms its teardown watchdog behind the port's stop, where nothing asks while the stop stands and the case ends at its bound, and one that arms it ahead of the stop and releases a pool behind the expiry.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_port_s_stop_that_does_not_return_is_contained_and_the_release_gives_nothing_back() {
    run_in_scratch(STAGE, CHILD, || {
        let ahead = vec![
            ReleaseStage::PortBack,
            ReleaseStage::CallerStop,
            ReleaseStage::PortStop,
        ];
        let left = stood_in_its_driver(Plant::StalledStop, &ahead);
        assert_eq!(left.called, ahead, "no stage behind the port's stop");
        let held = Held {
            stage: ReleaseStage::ReceivePool,
            cause: Cause::Expired,
            ran: ahead,
        };
        assert_eq!(left.release, Err(held), "the release gives no pool back");
        assert_eq!(left.undone, 0, "no registration was undone");
        assert_eq!(left.memory, (0, 1), "no unmap call, and the arena mapped");
        assert_eq!(left.armed, 1, "one teardown watchdog");
        let stops = [
            StopCall::Back,
            StopCall::Caller,
            StopCall::Port,
            StopCall::Driver,
        ];
        assert_eq!(
            left.stops,
            stops.map(|stop| (stop, Watched::Running)),
            "each stop, the driver's among them, reads its deadline running"
        );
        assert_eq!(left.asked, 1, "the stop that proved itself asked nothing");
        assert_eq!(left.mastering, 0, "the port's stop cleared bus mastering");
    });
}

const DROP: &str = concat!(
    "native::bringup_tests::stalled_stop::",
    "a_port_s_drop_behind_a_refused_caller_s_stop_stands_under_the_release_s_watch",
);

/// The watch of a release stands over the drop of a port that a refusal left running. A served start hands its transport back and its caller's stop refuses, with the deadline's time left. The release ends there, and the started port stops as its drop stops it: the scripted driver passes the teardown watchdog's deadline inside that stop and stays in it until the case lets it go. With the stop still in its driver, as [`stood_in_its_driver`] reads it, the supervisor was asked once, by the watch, and the script recorded the hand-back and the caller's stop and nothing behind them. Once the stop has returned, the release is held at the caller's stop with the caller's own cause and the hand-back as ran; the hand-back, the caller's stop and the driver each read the deadline running at its own call; nothing was undone or unmapped; and nothing asked a second time, since the drop's stop proved itself.
///
/// The case rejects a release that makes the final checkpoint of its watch where the caller's stop refuses, ahead of the port's drop: the driver then reads a deadline that ended, nothing asks while the stop stands in its driver, and the case ends at its bound.
#[cfg_attr(
    miri,
    ignore = "reads the overflow user ID for its scratch base, which Miri's isolation refuses"
)]
#[test]
fn a_port_s_drop_behind_a_refused_caller_s_stop_stands_under_the_release_s_watch() {
    run_in_scratch(DROP, CHILD, || {
        let back = ReleaseStage::PortBack;
        let stop = ReleaseStage::CallerStop;
        let left = stood_in_its_driver(Plant::StalledDrop, &[back, stop]);
        assert_eq!(left.called, [back, stop], "no stage behind the refusal");
        let held = Held {
            stage: stop,
            cause: Cause::Caller(Refused),
            ran: vec![back],
        };
        assert_eq!(left.release, Err(held), "the caller's own cause");
        assert_eq!(left.undone, 0, "no registration was undone");
        assert_eq!(left.memory, (0, 1), "no unmap call, and the arena mapped");
        assert_eq!(left.armed, 1, "one teardown watchdog");
        let stops = [StopCall::Back, StopCall::Caller, StopCall::Driver];
        assert_eq!(
            left.stops,
            stops.map(|stop| (stop, Watched::Running)),
            "each stop, the drop's among them, reads its deadline running"
        );
        assert_eq!(left.asked, 1, "the drop's stop proved itself");
        assert_eq!(left.mastering, 0, "the drop's stop cleared bus mastering");
    });
}
