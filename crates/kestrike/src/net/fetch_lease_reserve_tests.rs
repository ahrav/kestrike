//! Fragment leases the application holds past their fetch core.
//!
//! Fragment leases borrow the caller's pool and board, so
//! they stay valid after poll, timeout, cancel and close and return to their original pool when dropped; leases
//! outliving the core stay reserved and grant later requests nothing. These tests check the last clause.
//!
//! A lease the application holds keeps one receive box out of the pool. A fetch core admits a GET only while
//! its reserved boxes leave room for the GET's initial grant, so a successor core that forgot the leases of the
//! core before it would promise the owner boxes the application still holds.
//!
//! The scenario: a first core over a release board takes a GET, receives `HELD` fragments and hands them to the
//! application. The core and its request namespace are dropped while the application holds the leases. A
//! second core is built over the same board and a new request table, with `BOXES` receive boxes and an initial
//! grant of `WINDOW`, chosen so that the grant fits in `BOXES` and does not fit in `BOXES - HELD`.
//!
//! The counterpart runs the same steps, except that the application drops its leases before the first core is
//! dropped: nothing outlives the core, and the second core starts with nothing reserved.
//!
//! Each test records what it sees at every step into a value and asserts after the cores and leases are gone,
//! so a failure ends in the test's own result line.

use super::fetch::{FetchPressure, FragmentLease, Releases};
use super::fetch_tests::{Fetcher, SESSION, client, deliver, last_sent, start_for};
use super::frame::{Header, Kind};
use super::packet::{PacketPool, test_pool};
use super::requests::RequestId;
use crate::storage::{Crc32c, EngineBudget};

/// Receive boxes of each core.
const BOXES: u32 = 6;
/// The window of each core, and so the initial grant of each GET.
const WINDOW: u32 = 4;
/// Leases the application holds from the first core.
const HELD: u32 = 3;
/// Bytes of one fragment's payload.
const FRAGMENT: u32 = 8192;
/// Fragments of the object each GET reads: more than the initial grant, so a raised grant still names a
/// fragment of the object.
const FRAGMENTS: u32 = 8;

// The initial grant fits a core with nothing else reserved, and does not fit beside the held leases until
// one of them is dropped.
const _: () = assert!(WINDOW <= BOXES && WINDOW > BOXES - HELD && WINDOW <= BOXES - (HELD - 1));

/// A fresh core of one request slot over `releases`.
fn core<'p>(releases: &'p Releases) -> Fetcher<'p> {
    client(releases, 1, WINDOW, BOXES)
}

fn get(core: &mut Fetcher<'_>) -> Result<RequestId, FetchPressure> {
    core.fetch(SESSION, [7; 32], 0, 1 << 20, 0, 1_000_000)
}

/// Every frame `core` sends when polled: its kind, its base index and the grant it carries.
fn sent(core: &mut Fetcher<'_>) -> Vec<(Kind, u32, u32)> {
    let mut frames = Vec::new();
    core.poll(0, 4, |ask| {
        frames.push((ask.header.kind, ask.header.index, ask.header.grant));
        true
    });
    frames
}

/// Sends `core`'s GET and answers it with the START of an object of `FRAGMENTS` fragments, which is returned.
fn started(core: &mut Fetcher<'_>) -> Header {
    let get = last_sent(core, 0);
    let start = start_for(&get, u64::from(FRAGMENTS * FRAGMENT));
    core.start(SESSION, &start, 0);
    start
}

/// The first core's part: a GET that receives `HELD` fragments, each handed to the application. Returns the
/// leases the application holds, fewer than `HELD` when the core handed out fewer.
fn hand_out<'p>(core: &mut Fetcher<'p>, pool: &'p PacketPool<'_>) -> Vec<FragmentLease<'p>> {
    let id = get(core).expect("the first core admits its GET");
    let start = started(core);
    for index in 0..HELD {
        deliver(core, pool, Crc32c::detect(), SESSION, &start, index);
    }
    (0..HELD).filter_map(|_| core.take(id)).collect()
}

/// What the second core showed.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// Leases the application held when the first core was dropped.
    outliving: usize,
    /// `reserved()` of the second core before any request.
    reserved_at_start: u32,
    /// The first GET of the second core, whose initial grant is `WINDOW`.
    first_get: Result<(), FetchPressure>,
    /// `reserved()` after that GET's answer.
    reserved_after_first_get: u32,
    /// The GET repeated after one outliving lease was dropped, when the first was refused.
    get_after_one_drop: Option<Result<(), FetchPressure>>,
    /// `reserved()` once the second core's GET is live.
    reserved_with_get: u32,
    /// The frames the second core sent once its GET started and the application held one fragment of it.
    before_old_drops: Vec<(Kind, u32, u32)>,
    /// The frames it sent after the application dropped every remaining lease of the first core and the
    /// request's next fragment arrived.
    after_old_drops: Vec<(Kind, u32, u32)>,
    /// `reserved()` after those drops.
    reserved_after_old_drops: u32,
    /// The frames it sent after the application dropped the second core's own lease and the request's next
    /// fragment arrived.
    after_own_drop: Vec<(Kind, u32, u32)>,
}

/// Runs both cores in turn over one release board. With `outlive` the application holds the first core's
/// leases past the core; without it the application drops them first.
fn run(outlive: bool) -> Seen {
    let pool = test_pool(8, 2).expect("a packet pool of eight boxes");
    let releases = Releases::new(1, &mut EngineBudget::new(1 << 20)).expect("a board of one slot");

    let mut first = core(&releases);
    let mut old = hand_out(&mut first, &pool);
    if !outlive {
        old.clear();
    }
    let outliving = old.len();
    drop(first);

    let mut second = core(&releases);
    let reserved_at_start = second.reserved();
    let mut id = get(&mut second);
    let first_get = id.map(|_| ());
    let reserved_after_first_get = second.reserved();
    let mut get_after_one_drop = None;
    if id.is_err() {
        drop(old.pop());
        id = get(&mut second);
        get_after_one_drop = Some(id.map(|_| ()));
    }
    let reserved_with_get = second.reserved();

    let (mut before_old_drops, mut after_old_drops, mut after_own_drop) =
        (Vec::new(), Vec::new(), Vec::new());
    let mut reserved_after_old_drops = second.reserved();
    if let Ok(id) = id {
        let crc = Crc32c::detect();
        let start = started(&mut second);
        deliver(&mut second, &pool, crc, SESSION, &start, 0);
        let own = second.take(id);
        before_old_drops = sent(&mut second);
        // A release raises the grant the next ACK carries, so each drop is followed by a fragment's receipt.
        old.clear();
        deliver(&mut second, &pool, crc, SESSION, &start, 1);
        after_old_drops = sent(&mut second);
        reserved_after_old_drops = second.reserved();
        drop(own);
        deliver(&mut second, &pool, crc, SESSION, &start, 2);
        after_own_drop = sent(&mut second);
    }
    drop(second);
    Seen {
        outliving,
        reserved_at_start,
        first_get,
        reserved_after_first_get,
        get_after_one_drop,
        reserved_with_get,
        before_old_drops,
        after_old_drops,
        reserved_after_old_drops,
        after_own_drop,
    }
}

/// The highest grant among `frames`.
fn highest_grant(frames: &[(Kind, u32, u32)]) -> Option<u32> {
    frames.iter().map(|&(_, _, grant)| grant).max()
}

/// The leases that outlive the first core stay reserved in the second. It reports them reserved,
/// refuses `Receive` a GET whose initial grant does not fit beside them, admits that GET once one of them is
/// dropped, and the drop of the others raises no grant of its live request.
#[test]
fn leases_outliving_their_core_stay_reserved_against_the_next_cores_gets() {
    let seen = run(true);

    assert_eq!(
        seen.outliving, HELD as usize,
        "premise: the application held {HELD} leases when the first core was dropped: {seen:?}"
    );
    assert_eq!(
        seen.reserved_at_start, HELD,
        "leases outliving the core stay reserved in the next core: {seen:?}"
    );
    assert_eq!(
        (seen.first_get, seen.reserved_after_first_get),
        (Err(FetchPressure::Receive), HELD),
        "a GET whose initial grant does not fit beside the outliving leases is refused: {seen:?}"
    );
    assert_eq!(
        (seen.get_after_one_drop, seen.reserved_with_get),
        (Some(Ok(())), HELD - 1 + WINDOW),
        "the GET is admitted once a dropped lease leaves room for its initial grant: {seen:?}"
    );
    assert_eq!(
        highest_grant(&seen.before_old_drops),
        Some(WINDOW),
        "premise: the live request advertised its initial grant before the old leases dropped: {seen:?}"
    );
    assert_eq!(
        highest_grant(&seen.after_old_drops),
        Some(WINDOW),
        "the drop of an earlier core's leases grants a later request nothing: {seen:?}"
    );
    assert_eq!(
        seen.reserved_after_old_drops, WINDOW,
        "every dropped lease of the earlier core frees its reserved box: {seen:?}"
    );
    assert_eq!(
        highest_grant(&seen.after_own_drop),
        Some(WINDOW + 1),
        "premise: a raised grant is visible: the drop of the request's own lease raised it by one: {seen:?}"
    );
}

/// The counterpart without the fault: the application drops its leases before the first core is dropped, so
/// nothing outlives the core. The second core starts with nothing reserved and admits the same GET at once.
#[test]
fn leases_dropped_before_their_core_leave_the_next_core_nothing_reserved() {
    let seen = run(false);

    assert_eq!(
        seen,
        Seen {
            outliving: 0,
            reserved_at_start: 0,
            first_get: Ok(()),
            reserved_after_first_get: WINDOW,
            get_after_one_drop: None,
            reserved_with_get: WINDOW,
            before_old_drops: seen.before_old_drops.clone(),
            after_old_drops: seen.after_old_drops.clone(),
            reserved_after_old_drops: WINDOW,
            after_own_drop: seen.after_own_drop.clone(),
        },
        "with no lease outliving its core the next core reserves only its own request's grant"
    );
    assert_eq!(
        (
            highest_grant(&seen.before_old_drops),
            highest_grant(&seen.after_old_drops),
            highest_grant(&seen.after_own_drop),
        ),
        (Some(WINDOW), Some(WINDOW), Some(WINDOW + 1)),
        "the request's grant rises only with the drop of its own lease: {seen:?}"
    );
}
