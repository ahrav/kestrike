//! An identical ACK preserves the request's progress state, so it leaves the backoff in place.
//!
//! The test runs on the owner's transfer core alone. A GET of three fragments is started, its fragments are
//! sent, and the client's first ACK names base 1 and grant 5: fragments 1 and 2 stay unacknowledged, so the
//! request waits on receipt. With a retry interval R of 1000 us and three attempts, the core retries at 1000 and
//! 3000 us, and its wait after the second retry is 4R, until 7000 us. At 4500 us, partway through that wait, the
//! core takes one more ACK:
//!
//! - `Repeated`: the ACK is equal to the last accepted one (base 1, grant 5, START acknowledged). No retry comes
//!   one R later, at 5500 us; the third retry comes at 7000 us, the backed-off time counted from the second
//!   retry; and the retries run out at 15000 us, where the request ends with one ERROR `TimedOut`, well before
//!   its deadline of 100000 us.
//! - `Advanced`: the ACK names base 2 at the same instant. That is receipt progress, so the wait is one
//!   interval again: the next retry comes at 5500 us, and the budget of three attempts starts over, with
//!   retries at 7500 and 11500 us and the end at 19500 us.
//!
//! The core is ticked and polled every 100 us; a retry is a tick or poll after which the core's retry counter is
//! higher. Each run returns what it saw and its core is dropped before anything is asserted.

use crate::storage::EngineBudget;

use super::frame::{Kind, Status};
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};

type Chunk = Box<[u8]>;

/// The retry interval of the fixture's configuration, in microseconds.
const R_US: u64 = 1_000;
/// The time step of the test's ticks and polls.
const STEP_US: u64 = 100;
/// When the ACK under test arrives: 1500 us into the 4000 us wait that follows the second retry.
const ACK_US: u64 = 4_500;
/// The deadline of a GET received at time 0 with `remaining_ms` of 100.
const DEADLINE_US: u64 = 100_000;
/// The window of the session and the GET's initial grant.
const WINDOW: u32 = 4;
/// The grant of the first ACK, which the ACK under test repeats.
const GRANT: u32 = 5;

/// The ACK the core takes at `ACK_US`.
#[derive(Clone, Copy)]
enum Late {
    /// Base 1 and grant 5 again: equal to the last accepted ACK.
    Repeated,
    /// Base 2: one more fragment received.
    Advanced,
}

/// What one run showed.
#[derive(Debug, Default, PartialEq, Eq)]
struct Seen {
    /// The GET was admitted as a new read.
    admitted: bool,
    /// The core's retry and stale-ACK counters just before the ACK under test, and whether the request had
    /// ended by then.
    before_ack: (u64, u64, bool),
    /// The stale ACKs the core counted over the whole run: an ACK it counts stale is one it did not accept.
    stale_acks: u64,
    /// Each time, in microseconds, at which a tick and poll raised the core's retry counter.
    retried_at: Vec<u64>,
    /// The first time at which the request read as ended.
    ended_at: Option<u64>,
    /// Each ERROR frame the core sent, as the time of its poll and its status.
    errors: Vec<(u64, u16)>,
}

/// The frames `core` sends when polled at `now_us`, as each one's kind and status.
fn poll(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u16)> {
    let mut sent = Vec::new();
    core.poll(now_us, 64, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.status)))
            .count()
    });
    sent
}

/// Starts a GET of three fragments, acknowledges its first fragment at time 0, then ticks and polls the core
/// every `STEP_US` until `until_us`, handing it `late` at `ACK_US`.
fn run(late: Late, until_us: u64) -> Seen {
    let mut seen = Seen::default();
    let mut core: Core<Chunk> = Core::new(
        CONFIG,
        RequestTable::new(4, 2, 2),
        2,
        128,
        0,
        4,
        &mut EngineBudget::new(1 << 20),
    )
    .unwrap();
    let request = get(1, 0, WINDOW);
    let GetOutcome::Read { id, .. } = core.get(session(WINDOW), &request, 0) else {
        return seen;
    };
    seen.admitted = true;
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 3 * 8192,
    };
    core.chunk(id, manifest, 0..3 * 8192, payload(3 * 8192).into(), &[], 0);
    poll(&mut core, 0);
    core.ack(session(WINDOW), &ack(&request, &manifest, 1, GRANT), 0);
    let mut now = STEP_US;
    while now <= until_us {
        if now == ACK_US {
            let report = core.report();
            seen.before_ack = (report.retries, report.stale_acks, core.is_ended(id));
            let header = match late {
                Late::Repeated => ack(&request, &manifest, 1, GRANT),
                Late::Advanced => ack(&request, &manifest, 2, GRANT),
            };
            core.ack(session(WINDOW), &header, now);
        }
        let before = core.report().retries;
        core.tick(now);
        let sent = poll(&mut core, now);
        if core.report().retries > before {
            seen.retried_at.push(now);
        }
        seen.errors.extend(
            sent.iter()
                .filter(|(kind, _)| *kind == Kind::Error)
                .map(|&(_, status)| (now, status)),
        );
        if seen.ended_at.is_none() && core.is_ended(id) {
            seen.ended_at = Some(now);
        }
        now += STEP_US;
    }
    seen.stale_acks = core.report().stale_acks;
    seen
}

/// What a run shows when the retries after the second come at `later` and the request ends, with its one ERROR
/// `TimedOut`, at `ended_us`.
fn expected(later: &[u64], ended_us: u64) -> Seen {
    let mut retried_at = vec![R_US, 3 * R_US];
    retried_at.extend_from_slice(later);
    Seen {
        admitted: true,
        before_ack: (2, 0, false),
        stale_acks: 0,
        retried_at,
        ended_at: Some(ended_us),
        errors: vec![(ended_us, Status::TimedOut as u16)],
    }
}

/// An ACK equal to the last accepted one, taken 1500 us into the 4R wait that follows the second retry,
/// leaves the backoff in place. No retry comes one R after it, the third retry comes 4R after the second, and
/// the three attempts still run out 8R after the third, where the request ends with one ERROR `TimedOut` before
/// its deadline. The same steps with an ACK that advances the base at that instant restore the one-interval
/// wait and the retry budget.
#[test]
fn an_identical_ack_leaves_the_backoff_and_an_advancing_ack_restores_the_interval() {
    let repeated = run(Late::Repeated, 20_000);
    let advanced = run(Late::Advanced, 20_000);

    assert_eq!(
        (repeated.admitted, repeated.before_ack, repeated.stale_acks),
        (true, (2, 0, false), 0),
        "premise: the request retried twice without progress before the repeated ACK, and the core accepted \
         every ACK"
    );
    assert!(
        !repeated.retried_at.contains(&(ACK_US + R_US)),
        "an identical ACK leaves the backoff in place, so no retry comes one interval after it: retries \
         at {:?}",
        repeated.retried_at
    );
    assert_eq!(
        repeated,
        expected(&[7 * R_US], 15 * R_US),
        "after the identical ACK the third retry comes 4R after the second and the attempts run out \
         8R later with one ERROR TimedOut"
    );
    assert!(
        repeated.ended_at.is_some_and(|ended| ended < DEADLINE_US),
        "the retries run out before the request's deadline"
    );

    assert_eq!(
        advanced,
        expected(
            &[ACK_US + R_US, ACK_US + 3 * R_US, ACK_US + 7 * R_US],
            ACK_US + 15 * R_US
        ),
        "an ACK that advances the base at the same instant restores the one-interval wait and the retry budget"
    );
}
