//! The dictionary column of record generations, over codes and names the cases lay out themselves: what a slot
//! reads behind a name, a clear and a refusal, and what threads that name one session at once leave.

use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};

use super::{Generations, SESSION_NAMES, session_names};

/// Sessions of one shard generation, as a tenure's attaches number them.
const FIRST: u64 = (7 << 32) | 2;
const SECOND: u64 = (7 << 32) | 4;
const THIRD: u64 = (7 << 32) | 6;

fn codes(slots: usize) -> Vec<AtomicU16> {
    (0..slots).map(|_| AtomicU16::new(0)).collect()
}

fn names(count: usize) -> Vec<AtomicU64> {
    (0..count).map(|_| AtomicU64::new(0)).collect()
}

fn held(names: &[AtomicU64]) -> Vec<u64> {
    (names.iter())
        .map(|name| name.load(Ordering::Relaxed))
        .collect()
}

/// Four slots under two sessions read the session each was bound under, a slot never bound reads zero, and a
/// cleared slot reads zero while the other slot of its session keeps it. The first session named takes code 1 and
/// the second code 2, each session held once. A column that stored a slot's session under the code of the session
/// named last, or that cleared a name with its slot, fails here.
#[test]
fn a_slot_reads_the_session_its_bind_named_and_zero_once_cleared() {
    let (codes, names) = (codes(4), names(4));
    let column = Generations::over(&codes, &names);
    let mut last = 0;
    for (slot, session) in [(0, FIRST), (1, SECOND), (3, FIRST)] {
        let code = column.name(session, &mut last).unwrap();
        column.set(slot, code);
    }
    let read = |column: &Generations<'_>| [0, 1, 2, 3].map(|slot| column.session(slot));
    assert_eq!(read(&column), [FIRST, SECOND, 0, FIRST]);
    assert_eq!(held(&names), [0, FIRST, SECOND, 0]);
    assert_eq!(held_codes(&codes), [1, 2, 0, 1]);
    column.set(0, 0);
    assert_eq!(read(&column), [0, SECOND, 0, FIRST]);
    assert_eq!(held(&names), [0, FIRST, SECOND, 0]);
}

fn held_codes(codes: &[AtomicU16]) -> Vec<u16> {
    (codes.iter())
        .map(|code| code.load(Ordering::Relaxed))
        .collect()
}

/// The absent session, zero, is code 0 from any memo and takes no name: a session named behind it takes name 1. A
/// scan that let zero win a free name would hand that name's code to the absent session, and the slot would read
/// the session that took the name later.
#[test]
fn the_absent_session_is_code_zero_and_takes_no_name() {
    let (codes, names) = (codes(2), names(3));
    let column = Generations::over(&codes, &names);
    let mut last = 0;
    assert_eq!(column.name(0, &mut last), Some(0));
    assert_eq!(column.name(FIRST, &mut last), Some(1));
    assert_eq!(column.name(0, &mut last), Some(0));
    column.set(0, 0);
    assert_eq!(column.name(SECOND, &mut last), Some(2));
    assert_eq!(column.session(0), 0);
    assert_eq!(held(&names), [0, FIRST, SECOND]);
}

/// Three names hold two sessions beside the absent one. A third session is refused and leaves the names as they
/// were, and each named session is still named by its code, from a memo that names another session and from none.
#[test]
fn a_session_past_the_last_name_is_refused_and_the_names_keep_their_sessions() {
    let (codes, names) = (codes(1), names(3));
    let column = Generations::over(&codes, &names);
    let mut last = 0;
    assert_eq!(column.name(FIRST, &mut last), Some(1));
    assert_eq!(column.name(SECOND, &mut last), Some(2));
    assert_eq!(column.name(THIRD, &mut last), None);
    assert_eq!(last, 2, "a refusal leaves the memo");
    assert_eq!(held(&names), [0, FIRST, SECOND]);
    assert_eq!(column.name(FIRST, &mut last), Some(1));
    assert_eq!(column.name(SECOND, &mut 0), Some(2));
}

/// Eight threads name the same 64 sessions at once, each from a start of its own, over 64 free names. Each
/// session is held by one name, and every code a thread was given names the session it asked for. Two threads
/// that each took a name for one session would leave a later session none.
#[test]
fn threads_that_name_the_same_sessions_at_once_leave_each_under_one_code() {
    const SESSIONS: u64 = 64;
    let (codes, names) = (codes(1), names(SESSIONS as usize + 1));
    let column = Generations::over(&codes, &names);
    let named: Vec<Vec<(u64, u16)>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8_u64)
            .map(|thread| {
                scope.spawn(move || {
                    let mut last = 0;
                    (0..SESSIONS)
                        .map(|at| {
                            let session = (7 << 32) | (2 * (1 + (at + 8 * thread) % SESSIONS));
                            let code = column.name(session, &mut last);
                            (session, code.expect("a name for each session"))
                        })
                        .collect()
                })
            })
            .collect();
        (workers.into_iter())
            .map(|worker| worker.join().unwrap())
            .collect()
    });
    let mut sessions = held(&names[1..]);
    sessions.sort_unstable();
    let expected: Vec<u64> = (1..=SESSIONS)
        .map(|epoch| (7 << 32) | (2 * epoch))
        .collect();
    assert_eq!(sessions, expected);
    for (session, code) in named.into_iter().flatten() {
        assert_eq!(names[usize::from(code)].load(Ordering::Relaxed), session);
    }
}

/// A storage holds two names more than its slots, up to the cap: 2 for no slot, 12 for 10, and 4,096 from 4,094
/// slots on.
#[test]
fn a_storage_holds_two_names_more_than_its_slots_up_to_the_cap() {
    assert_eq!(SESSION_NAMES, 4096);
    let sized = [0, 10, 4093, 4094, 4095, 1 << 21, usize::MAX].map(session_names);
    assert_eq!(sized, [2, 12, 4095, 4096, 4096, 4096, 4096]);
}
