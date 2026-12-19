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
    contained: u32,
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
    let recheck: Box<dyn Fn() -> bool> = {
        let crossing = Mutex::new(Some(crossing.clone()));
        Box::new(move || {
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
    let (report, link, poisoned) = (f.burst.report(), f.burst.link(), f.burst.poisoned());
    let stages = f.burst.port_mut().stages.clone();
    drop(f);
    Left {
        published: *published.lock().unwrap(),
        report,
        link,
        poisoned,
        stages,
        contained: containment.count(),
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
        assert_eq!(left.contained, 1, "{late:?}: containment requested once");
        let stop = late == RecoveryStage::Stop;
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
        assert_eq!(left.contained, 0, "{late:?}");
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
fn a_wake_behind_the_crossing_leaves_the_expiry_to_the_owner_s_reading() {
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
