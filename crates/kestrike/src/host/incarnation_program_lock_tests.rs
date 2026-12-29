use super::standby::c_holder;
use super::*;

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
    assert_eq!(ran.lines.1, b"", "a granted lock writes no line");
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
    assert_eq!(String::from_utf8(ran.lines.1), Ok(line));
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
