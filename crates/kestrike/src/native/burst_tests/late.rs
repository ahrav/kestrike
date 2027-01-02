//! EPISODE-DEADLINE over the mock port: a recovery stage that returns at the episode's deadline with the
//! expiry flag still clear ends the episode as an expiry, and a stage that returns one nanosecond short of
//! the deadline lets the episode run to its end.

use super::*;

struct Left {
    published: Option<bool>,
    report: super::super::burst::BurstReport,
    link: Link,
    poisoned: bool,
    stages: Vec<RecoveryStage>,
    /// The calls of the registration's recheck.
    rechecks: u32,
    /// The supervisor's requests when `reclaim` returned, and after the fixture's drop, by which point the worker has
    /// been joined.
    contained: [u32; 2],
}

fn episode(late: RecoveryStage, reading: Duration) -> Left {
    let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
    let published = Arc::new(Mutex::new(None));
    let crossing = {
        let (clock, published) = (clock.clone(), Arc::clone(&published));
        move || {
            clock.cross(RECOVERY_DEADLINE, reading);
            *published.lock().unwrap() = Some(clock.published());
        }
    };
    let rechecks = Arc::new(Mutex::new(0));
    let recheck: Box<dyn Fn() -> bool> = {
        let (crossing, rechecks) = (Mutex::new(Some(crossing.clone())), Arc::clone(&rechecks));
        Box::new(move || {
            *rechecks.lock().unwrap() += 1;
            if late == RecoveryStage::Recheck
                && let Some(crossing) = crossing.lock().unwrap().take()
            {
                crossing();
            }
            true
        })
    };
    let mut f = watched(mock::arena(), &clock, &containment, recheck);
    if late != RecoveryStage::Recheck {
        f.burst.port_mut().stall = Some((
            late,
            Box::new(move || {
                crossing();
                true
            }),
        ));
    }
    quarantine(&mut f);
    f.burst.reclaim();
    let contained = containment.count();
    let (report, link, poisoned) = (f.burst.report(), f.burst.link(), f.burst.poisoned());
    let stages = f.burst.port_mut().stages.clone();
    drop(f);
    Left {
        published: *published.lock().unwrap(),
        report,
        link,
        poisoned,
        stages,
        rechecks: *rechecks.lock().unwrap(),
        contained: [contained, containment.count()],
    }
}

/// The registration runs `RecoveryStage::Recheck`; the port records the other stages.
fn through(last: RecoveryStage) -> Vec<RecoveryStage> {
    let at = RECOVERY_STAGES.iter().position(|stage| *stage == last);
    RECOVERY_STAGES[..=at.unwrap()]
        .iter()
        .copied()
        .filter(|stage| *stage != RecoveryStage::Recheck)
        .collect()
}

/// When a stage returns at `RECOVERY_DEADLINE` with the expiry flag clear, the episode treats the return as
/// an expiry. A proven stop that returns there leaves the quarantined chain unreconciled.
#[test]
fn a_stage_that_returns_at_the_deadline_ahead_of_the_worker_ends_the_episode_contained() {
    for late in RECOVERY_STAGES {
        let left = episode(late, RECOVERY_DEADLINE);
        assert_eq!(
            left.published,
            Some(false),
            "{late:?}: the expiry flag is clear when the stage returns"
        );
        assert_eq!(
            left.report.episode,
            RecoveryEpisode {
                episode: 1,
                reached: Some(late),
                expired_at: Some(late),
                containment_requested: true,
                containment_verified: false,
                refused: false,
            },
            "{late:?}"
        );
        assert_eq!(left.stages, through(late), "{late:?}: no later stage began");
        assert_eq!(left.link, Link::Lost, "{late:?}");
        assert_eq!(left.report.recoveries, 0, "{late:?}");
        assert_eq!(left.report.restart_error, None, "{late:?}");
        assert_eq!(
            left.contained,
            [1, 1],
            "{late:?}: containment requested once, ahead of the reclaim's return"
        );
        let stop = late == RecoveryStage::Stop;
        assert_eq!(
            left.rechecks,
            u32::from(!stop),
            "{late:?}: the recheck runs once behind the stop, and not again behind the expiry"
        );
        assert_eq!(
            left.poisoned, stop,
            "{late:?}: a stop that returns at the deadline leaves the quarantine unreconciled"
        );
        assert_eq!(
            (
                left.report.quarantine_returned,
                left.report.quarantine_released
            ),
            (u64::from(!stop), 0),
            "{late:?}: the chain the mock device returned at a stop ahead of the deadline"
        );
    }
}

/// When a stage returns one nanosecond short of `RECOVERY_DEADLINE`, the episode runs every stage.
#[test]
fn a_stage_that_returns_a_nanosecond_short_of_the_deadline_leaves_the_episode_running() {
    for late in RECOVERY_STAGES {
        let left = episode(late, RECOVERY_DEADLINE - Duration::from_nanos(1));
        assert_eq!(left.published, Some(false), "{late:?}");
        assert_eq!(
            left.report.episode,
            RecoveryEpisode {
                episode: 1,
                reached: Some(RecoveryStage::Restart),
                ..RecoveryEpisode::default()
            },
            "{late:?}"
        );
        assert_eq!(left.stages, through(RecoveryStage::Restart), "{late:?}");
        assert_eq!(left.link, Link::Up, "{late:?}");
        assert_eq!(left.report.recoveries, 1, "{late:?}");
        assert_eq!((left.contained, left.rechecks), ([0, 0], 1), "{late:?}");
        assert!(!left.poisoned, "{late:?}: the proven stop reconciled");
        assert_eq!(
            (
                left.report.quarantine_returned,
                left.report.quarantine_released
            ),
            (1, 0),
            "{late:?}"
        );
    }
}

#[test]
fn the_scripted_clock_holds_a_woken_worker_in_its_wait_behind_a_crossing() {
    let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
    let mut watch = watch_on(&clock, &containment);
    assert!(watch.arm());
    clock.cross(RECOVERY_DEADLINE, RECOVERY_DEADLINE);
    clock.wake();
    assert!(!watch.expired(), "the woken worker published no expiry");
    assert_eq!(containment.count(), 0);
    assert!(watch.disarm(), "the owner's reading latches the expiry");
    assert_eq!(containment.count(), 1);
}

#[test]
fn a_hand_back_reads_the_deadline_an_unwound_stage_left_running_with_or_without_a_quarantine() {
    let short = RECOVERY_DEADLINE - Duration::from_nanos(1);
    let rows = [
        (RecoveryStage::Stop, short, false),
        (RecoveryStage::Stop, RECOVERY_DEADLINE, true),
        (RecoveryStage::Reset, short, false),
        (RecoveryStage::Reset, RECOVERY_DEADLINE, true),
    ];
    for (unwound, reading, expired) in rows {
        let case = format!("{unwound:?} unwound, {reading:?}");
        let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
        let mut f = watched(mock::arena(), &clock, &containment, Box::new(|| true));
        quarantine(&mut f);
        f.burst.port_mut().stall = Some((unwound, Box::new(|| panic!("the stage unwound"))));
        let reclaimed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.burst.reclaim()));
        assert!(reclaimed.is_err(), "{case}: the stage unwound");
        f.burst.port_mut().stall = None;
        let quarantined = unwound == RecoveryStage::Stop;
        assert_eq!(f.burst.poisoned(), quarantined, "{case}: the quarantine");
        clock.cross(RECOVERY_DEADLINE, reading);
        assert!(!clock.published(), "{case}: the expiry flag is clear");
        let stops = f.burst.port_mut().stops;
        let port = f.burst.into_port();
        assert_eq!(
            port.stops,
            stops + u32::from(quarantined && !expired),
            "{case}: the settling stop"
        );
        assert_eq!(containment.count(), u32::from(expired), "{case}");
    }
}

#[test]
fn a_deadline_reached_behind_the_last_stage_s_check_ends_the_episode_contained_at_its_disarm() {
    let short = RECOVERY_DEADLINE - Duration::from_nanos(1);
    for (reading, expired) in [(short, false), (RECOVERY_DEADLINE, true)] {
        let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
        let mut f = watched(mock::arena(), &clock, &containment, Box::new(|| true));
        let crossing = clock.clone();
        f.burst.port_mut().stall = Some((
            RecoveryStage::Restart,
            Box::new(move || {
                crossing.cross_behind(1, RECOVERY_DEADLINE, reading);
                true
            }),
        ));
        quarantine(&mut f);
        f.burst.reclaim();
        let report = f.burst.report();
        assert_eq!(
            report.episode,
            RecoveryEpisode {
                episode: 1,
                reached: Some(RecoveryStage::Restart),
                expired_at: expired.then_some(RecoveryStage::Restart),
                containment_requested: expired,
                ..RecoveryEpisode::default()
            },
            "{reading:?}"
        );
        let link = if expired { Link::Lost } else { Link::Up };
        assert_eq!(
            (f.burst.link(), report.recoveries),
            (link, u64::from(!expired)),
            "{reading:?}"
        );
        assert_eq!(containment.count(), u32::from(expired), "{reading:?}");
    }
}

/// At `RECOVERY_DEADLINE`, `disarm` reports expiry even when the expiry flag is clear.
#[test]
fn a_disarm_at_the_deadline_ahead_of_the_worker_reports_the_expiry_and_contains_once() {
    let short = RECOVERY_DEADLINE - Duration::from_nanos(1);
    for (reading, expired) in [(short, false), (RECOVERY_DEADLINE, true)] {
        let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
        let mut watch = watch_on(&clock, &containment);
        assert!(watch.arm(), "{reading:?}");
        assert!(!watch.due(), "{reading:?}: the clock stands at the arm");
        clock.cross(RECOVERY_DEADLINE, reading);
        assert!(!watch.expired(), "{reading:?}: the expiry flag is clear");
        assert_eq!(watch.disarm(), expired, "{reading:?}");
        assert_eq!(containment.count(), u32::from(expired), "{reading:?}");
        assert_eq!(watch.arm(), !expired, "{reading:?}: the next arm");
        drop(watch);
        assert_eq!(containment.count(), u32::from(expired), "{reading:?}");
    }
}

/// How long the opener of [`Gated`] waits for the reclaim's return before it opens the gate. No event marks an owner
/// that waits in its join, so on a sound tree this bound is what ends the opener's wait, and its length decides no
/// verdict there.
const OPENS: Duration = Duration::from_millis(100);

/// The gates of [`Gated`], under one lock.
#[derive(Default)]
struct Gates {
    /// The containments that the watchdog asked for.
    requests: u32,
    /// The containment may return.
    open: bool,
    /// A containment returned.
    contained: bool,
    /// The reclaim returned.
    reclaimed: bool,
}

/// A supervisor whose containment counts its request and then stays inside `contain` until its gate opens, or for
/// twenty seconds.
#[derive(Default)]
struct Gated {
    gates: Mutex<Gates>,
    turned: Condvar,
}

impl Supervisor for Gated {
    fn contain(&self) {
        let mut gates = self.gates.lock().unwrap();
        gates.requests += 1;
        self.turned.notify_all();
        let shut = |gates: &mut Gates| !gates.open;
        let (mut gates, _) = (self.turned)
            .wait_timeout_while(gates, Duration::from_secs(20), shut)
            .unwrap();
        gates.contained = true;
    }
}

/// The reclaim of an episode that expired returns behind the containment's return, so its disarm joined the
/// watchdog's worker, however early the worker asked to contain and with the fixture still alive. The worker waits
/// inside `contain` for the gate. An opener thread waits for the containment's request or the reclaim's return, then
/// for the reclaim's return, at most [`OPENS`], and opens the gate. The owner reads under the gates' lock, as the
/// reclaim returns, whether the containment returned. A reclaim that joined the worker returned behind the opener's
/// bound and the containment's return, in every schedule. A disarm that wakes the worker and returns without joining
/// it returns the reclaim while the containment waits at the gate, which the owner reads before its word ends the
/// opener's wait.
#[test]
fn a_reclaim_that_ends_an_expired_episode_returns_behind_the_containment_s_return() {
    let (clock, containment) = (StallClock::default(), Arc::new(Gated::default()));
    let mut f = watched(mock::arena(), &clock, &containment, Box::new(|| true));
    let crossing = clock.clone();
    f.burst.port_mut().stall = Some((
        RecoveryStage::Stop,
        Box::new(move || {
            crossing.cross(RECOVERY_DEADLINE, RECOVERY_DEADLINE);
            true
        }),
    ));
    quarantine(&mut f);
    let opener = {
        let containment = Arc::clone(&containment);
        std::thread::spawn(move || {
            let gates = containment.gates.lock().unwrap();
            let idle = |gates: &mut Gates| gates.requests == 0 && !gates.reclaimed;
            let gates = containment.turned.wait_while(gates, idle).unwrap();
            let running = |gates: &mut Gates| !gates.reclaimed;
            let (mut gates, _) = (containment.turned)
                .wait_timeout_while(gates, OPENS, running)
                .unwrap();
            gates.open = true;
            drop(gates);
            containment.turned.notify_all();
        })
    };
    f.burst.reclaim();
    let (contained, requests) = {
        let mut gates = containment.gates.lock().unwrap();
        gates.reclaimed = true;
        (gates.contained, gates.requests)
    };
    containment.turned.notify_all();
    opener.join().expect("the opener ends");
    assert!(
        contained,
        "the containment had returned when the reclaim returned"
    );
    assert_eq!(requests, 1, "one containment");
    assert_eq!(
        f.burst.report().episode.expired_at,
        Some(RecoveryStage::Stop)
    );
}
