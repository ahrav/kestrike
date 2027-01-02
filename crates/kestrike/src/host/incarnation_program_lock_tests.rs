use super::standby::c_holder;
use super::*;

fn lock_lines(sink: Vec<u8>) -> String {
    let text = String::from_utf8(sink).expect("the sink's lines are text");
    let lines = text.split_inclusive('\n');
    lines
        .filter(|line| !line.starts_with("line=connect-wait "))
        .collect()
}

#[test]
fn a_restart_locks_the_program_s_pages_once_behind_the_arena_s_build_and_ahead_of_its_first_turn() {
    let (world, link) = (World::warm(false), Link::default());
    let ran = incarnation(&world, &link, Drive::plain());
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    assert_eq!(ran.locks, (1, 1, true));
    assert_eq!(lock_lines(ran.lines.1), "", "a granted lock writes no line");
}

#[test]
fn a_standby_locks_the_program_s_pages_once_ahead_of_its_wait() {
    let (world, link) = (World::standby(), Link::default());
    let drive = Drive {
        holder: c_holder(),
        window_us: STATUS_US,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a standby's wait ends");
    assert_eq!(ending.exit, Exit::Stopped);
    assert_eq!(ran.events, ["park", "park", "told"]);
    assert_eq!(ran.locks, (1, 1, true));
    assert_eq!(ran.lines.1, b"", "a granted lock writes no line");
}

#[test]
fn a_refused_lock_writes_one_line_with_its_code_and_the_tenure_serves_to_its_stop() {
    let (world, link) = (World::warm(false), Link::default());
    let drive = Drive {
        unlocked: Some(OsCode(libc::ENOMEM)),
        ..Drive::plain()
    };
    let (shard, started) = (inputs().shard().get(), run(2));
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let line = format!(
        "line=program-unlocked shard={shard} volume=vol-0123456789abcdef0 pid={} incarnation={} step=lock \
         errno=12 locked=0 unlocked=unread memlock_soft=unread memlock_hard=unread\n",
        started.0,
        started.1.get()
    );
    assert_eq!(lock_lines(ran.lines.1), line);
    assert!(
        matches!(ending.open, Opening::Warm(..)),
        "{:?}",
        ending.open
    );
    assert_eq!(
        (ending.exit, ending.stopped),
        (Exit::Stopped, Stopped::Custody(Ok(())))
    );
    assert_eq!(ran.events, ["told", "turn", "stop", "lane"]);
    assert_eq!(ran.locks, (1, 1, true), "one try and no second");
}

#[test]
fn each_start_states_the_wait_of_its_connect_and_the_wait_passes_two_seconds_four_starts_ahead_of_the_first_refusal()
 {
    let started = |connect_us: u64| {
        let (world, link) = (World::warm(false), Link::default());
        let drive = Drive {
            connect_us,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let line = String::from_utf8(ran.lines.1).expect("the sink's lines are text");
        (ending.open, ran.status, line)
    };
    let (shard, run) = (inputs().shard().get(), run(2));
    let stated = |waited: u64| {
        format!(
            "line=connect-wait shard={shard} volume=vol-0123456789abcdef0 pid={} incarnation={} wait_s={}.{:06}\n",
            run.0,
            run.1.get(),
            waited / 1_000_000,
            waited % 1_000_000
        )
    };
    let (open, status, line) = started(118_000);
    assert!(matches!(open, Opening::Warm(..)), "{open:?}");
    let sound = status.connect_us().expect("an answered connect");
    assert!((118_000..118_100).contains(&sound), "{sound}");
    assert_eq!(line, stated(sound));
    let mut waits = Vec::new();
    let mut connect_us = 90_000;
    while connect_us < ADMIN_LIMIT_US {
        let (open, status, line) = started(connect_us);
        assert!(matches!(open, Opening::Warm(..)), "{open:?}");
        let waited = status.connect_us().expect("an answered connect");
        assert!(
            (connect_us..connect_us + 100).contains(&waited),
            "{waited} behind a connect of {connect_us}"
        );
        assert_eq!(line, stated(waited));
        waits.push(waited);
        connect_us *= 2;
    }
    let (open, status, line) = started(connect_us);
    assert!(matches!(open, Opening::Refused(_)), "{open:?}");
    assert_eq!(
        status.recovery(0).check,
        Some(crate::failover::report::RecoveryCheck::HostId)
    );
    assert_eq!((status.connect_us(), line.as_str()), (None, ""));
    let above: Vec<usize> = (0..waits.len())
        .filter(|at| waits[*at] > 2_000_000)
        .collect();
    assert_eq!((waits.len(), above.as_slice()), (9, &[5, 6, 7, 8][..]));
}

#[test]
fn a_standby_s_wait_writes_no_wait_of_the_connect_that_an_earlier_attempt_of_the_status_kept() {
    let (world, link) = (World::standby(), Link::default());
    let mut recovery = RecoveryStatus::NO_ATTEMPT;
    recovery.start(RecoveryKind::Restart, 0);
    recovery.connected(118_000);
    recovery.complete();
    let drive = Drive {
        holder: c_holder(),
        window_us: STATUS_US,
        recovery,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    assert_eq!(ran.status.connect_us(), Some(118_000));
    assert_eq!(ran.lines.1, b"");
}

#[test]
fn a_slow_connect_fires_its_ticket_from_the_sixth_doubled_start_and_the_tenth_start_is_the_first_refused()
 {
    use crate::failover::report::VolumeEntry;
    use crate::failover::report::alarm_tests::{entry_rows, fired_on_entries};
    let (ids, _) = entry_rows();
    let rows = |connect_us: u64| {
        let (world, link) = (World::warm(false), Link::default());
        let drive = Drive {
            connect_us,
            entered: true,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        assert!(
            ran.ending
                .is_some_and(|ending| ending.unpublished.is_none())
        );
        let first = link.status.take();
        let last = link.status.take().or(first).expect("a published status");
        let entry = VolumeEntry {
            phase: Some(last.phase),
            ended: last.ended,
            ..last.entry.expect("the last status holds an entry")
        };
        ids.iter()
            .filter(|id| fired_on_entries(id, &[entry]) > 0)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(118_000), [""; 0]);
    let doubled: Vec<Vec<String>> = (0..10).map(|start| rows(90_000 << start)).collect();
    let quiet = Vec::<String>::new();
    let slow = vec!["connect-slow".to_owned()];
    let refused = vec!["hold-device".to_owned()];
    let mut expected = vec![quiet; 5];
    expected.extend(vec![slow; 4]);
    expected.push(refused);
    assert_eq!(doubled, expected);
}
