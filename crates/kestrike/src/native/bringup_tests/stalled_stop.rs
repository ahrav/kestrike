//! A stop of the port that does not return, in the bring-up's release: the release's watch asks the supervisor to contain while the stop stands in its driver, and the release gives nothing back, then or once the stop has returned.

use std::sync::mpsc;
use std::thread;

use super::*;

/// How long the case waits for the release to reach its port's stop and for the watch's asking. Only a wrong release reaches it: one that arms its watch behind the port's stop asks nothing while that stop stands in its driver, and the case fails here.
const BOUND: Duration = Duration::from_secs(20);

/// A served start hands its transport back, and its port's driver does not return from its stop: the scripted stage passes the teardown watchdog's deadline inside the driver's stop and keeps the stop there until the case lets it go. The case waits for the supervisor's asking, for [`BOUND`] at the most. With the stop still in its driver it reads that the supervisor was asked once, which only the watch can have done, since the port asks behind its driver's answer, and that the release stands where it stood: the script recorded the burst's hand-back, the caller's stop and the port's stop, no pool's release, and no registration was undone. It then lets the stop go. The stop proves itself behind the deadline, and the release is held at the first pool as expired, with the three stages ahead of it as ran: no pool is released, nothing is undone, the arena makes no unmap call and stays mapped, one watchdog was armed, and nothing asked a second time.
///
/// The case rejects a release that arms its teardown watchdog behind the port's stop, where nothing asks while the stop stands and the case ends at its bound, and one that arms it ahead of the stop and releases a pool behind the expiry.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_port_s_stop_that_does_not_return_is_contained_and_the_release_gives_nothing_back() {
    let (recorder, asked) = Recorder::gated();
    let supervisor = Arc::new(recorder);
    let (stands, stood) = mpsc::channel();
    let (let_go, gate) = mpsc::channel::<()>();
    let given = Arc::clone(&supervisor);
    let release = thread::spawn(move || {
        let mut process = Process::new();
        process.supervisor = given;
        let steps = Arc::clone(&process.script.counted);
        *process.script.in_stop.borrow_mut() = Some(Box::new(move || {
            // The stop stands in its driver from here until the case lets it go, or has gone.
            let _ = stands.send(Arc::clone(&steps));
            let _ = gate.recv();
        }));
        let (ended, log) = process.served(None, Some(Plant::StalledStop));
        ended.body.expect("the start reached its body");
        let mastering = process.stages.pci.command() & BUS_MASTER;
        let memory = (process.unmaps(), process.mapped());
        let armed = process.stages.armed;
        let stops = process.watched_stops();
        (
            ended.release,
            downs(&log),
            memory,
            (armed, stops),
            mastering,
        )
    });
    let steps = stood.recv_timeout(BOUND);
    let steps = steps.expect("the release reached its port's stop");
    let contained = asked.recv_timeout(BOUND);
    contained.expect("the watch asked the supervisor with the stop still in its driver");
    assert_eq!(supervisor.requests(), 1, "the watch asked once");
    let ahead = vec![
        ReleaseStage::PortBack,
        ReleaseStage::CallerStop,
        ReleaseStage::PortStop,
    ];
    let recorded = (UP.len(), ahead.len());
    assert_eq!(steps.read(), recorded, "no pool's release was called");
    assert_eq!(steps.undone(), 0, "no registration was undone");
    let_go.send(()).expect("the stop stands in its driver");
    let returned = release.join().expect("the release returned");
    let (release, called, memory, (armed, stops), mastering) = returned;
    assert_eq!(called, ahead, "no stage behind the port's stop is called");
    let held = Held {
        stage: ReleaseStage::ReceivePool,
        cause: Cause::Expired,
        ran: ahead,
    };
    assert_eq!(release, Err(held), "the release gives no pool back");
    assert_eq!(steps.undone(), 0, "no registration was undone");
    assert_eq!(memory, (0, 1), "no unmap call, and the arena stays mapped");
    assert_eq!(armed, 1, "one teardown watchdog");
    assert_eq!(
        stops,
        [
            StopCall::Back,
            StopCall::Caller,
            StopCall::Port,
            StopCall::Driver
        ],
        "each stop, the driver's among them, reads at its own call a watchdog armed"
    );
    let asked = supervisor.requests();
    assert_eq!(asked, 1, "the stop that proved itself asked nothing");
    assert_eq!(mastering, 0, "the port's stop cleared bus mastering");
}
