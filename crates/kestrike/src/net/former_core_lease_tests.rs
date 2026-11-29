//! The board counts releases of leases for request `id` issued under `core` and marks the
//! slot until the fetch core's `poll` next visits it. A lease release for a closed request or an earlier
//! `core` frees one orphan.
//!
//! Every run builds a fetch core over a one-slot release board, hands the application fragment 0 of its
//! request and drops the core with that lease held. A second core over the same board then admits a
//! request, which sits on the same slot with the same handle generation (recorded as a premise), and
//! receives its START. The runs differ in the lease that is dropped next.
//!
//! - `the_drop_of_an_earlier_cores_lease_frees_one_orphan_and_credits_nothing`: the earlier core's lease is
//!   dropped. The second core's reserved boxes fall by one, and every frame it sends afterwards carries the
//!   grant its request was admitted with.
//! - `with_the_earlier_lease_still_held_the_same_frames_are_sent`: the control. The same steps with the
//!   earlier core's lease held to the end: the reserved boxes stay, and the frames sent are, kind for kind
//!   and grant for grant, those of the run that dropped it.
//! - `the_drop_of_the_cores_own_lease_raises_its_requests_grant_by_one`: the control. The second core's own
//!   request is handed fragment 0 and that lease is dropped: the next ACK's grant is one higher and the
//!   reserved boxes stay, so the board's count and the grant read here do move for a release of the live core.
//! - `a_third_core_is_refused_while_the_second_lives`: in each run a third core over the board is refused
//!   `BoardInUse` while the second lives.
//!
//! The expected numbers come from the inputs: a request reserves its initial grant, the lesser of the
//! core's window and the session's (1 here for the second core), and each lease held from a closed request
//! reserves one box more. Each run decides what it saw into a value, lets its fixtures go, and the test
//! asserts afterwards.

use crate::storage::{Crc32c, EngineBudget};

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{FetchConfig, FetchCoreError, Releases};
use super::fetch_tests::{Fetcher, client, lease_of};
use super::frame::{Header, Kind, encode};
use super::requests::RequestTable;
use super::session::{Admitted, Caps};

/// The session the first core's request runs under: a window above the core's own.
const WIDE: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 8,
        window: 8,
    },
};

/// The session the second core's request runs under: a window of one fragment, so its initial grant is 1.
const NARROW: Admitted = Admitted {
    caps: Caps {
        slots: 8,
        window: 1,
    },
    ..WIDE
};

/// The second request's initial grant: the lesser of the core's window, 2, and `NARROW`'s, 1.
const INITIAL: u32 = 1;

/// The retry interval of the cores `client` builds.
const RETRY_US: u64 = 3_000;

/// Which lease a run drops while the second core's request is live.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dropped {
    /// The lease the first core handed out.
    Earlier,
    /// None: the first core's lease is held until the second core is gone.
    Neither,
    /// A lease the second core handed out for its own request.
    Own,
}

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// Slot and handle generation of the first core's request and of the second core's.
    ids: ((u16, u64), (u16, u64)),
    /// The second core's reserved boxes once it attached, with the earlier lease held and no request.
    attached: u32,
    /// Its reserved boxes once its request was admitted.
    admitted: u32,
    /// Kind and grant of each frame the second core sent before the run's drop.
    before: Vec<(Kind, u32)>,
    /// Its reserved boxes right after the run's drop.
    after_drop: u32,
    /// Kind and grant of each frame it sent after the run's drop: one poll at once, then one after a retry
    /// interval.
    after: Vec<(Kind, u32)>,
    /// Whether a third core over the board was refused `BoardInUse` while the second lived.
    third_refused: bool,
}

/// A START for `get`'s request naming a body of four fragments under allocation 9.
fn start_for(get: &Header) -> Header {
    let total = 4 * 8192;
    Header {
        kind: Kind::Start,
        allocation: 9,
        total,
        body_len: total as u32,
        metadata_len: 0,
        count: 4,
        grant: 0,
        remaining_ms: 0,
        ..*get
    }
}

/// The DATA header of fragment 0 of `start`'s manifest and its datagram, the body full of zero bytes.
fn fragment_zero(crc: Crc32c, start: &Header) -> Option<(Header, Vec<u8>)> {
    let body = vec![0u8; 8192];
    let header = Header {
        kind: Kind::Data,
        index: 0,
        offset: 0,
        ..*start
    };
    let wire = Header {
        principal: 1,
        key_epoch: 1,
        owner_nonce: [0x0A; 16],
        client_nonce: [0x0C; 16],
        epoch: 3,
        sequence: 1,
        datagram_len: body.len() as u32,
        ..header
    };
    let mut encoded = [0u8; HEADER_LEN];
    encode(crc, &wire, [&body, &[]], &mut encoded).ok()?;
    let mut bytes = encoded.to_vec();
    bytes.extend_from_slice(&body);
    Some((header, bytes))
}

/// Polls `core` at `now_us` and appends the kind and grant of each frame it sends to `frames`.
fn sent(core: &mut Fetcher<'_>, now_us: u64, frames: &mut Vec<(Kind, u32)>) -> Option<Header> {
    let mut last = None;
    core.poll(now_us, 4, |ask| {
        frames.push((ask.header.kind, ask.header.grant));
        last = Some(ask.header);
        true
    });
    last
}

/// One run; an error names the premise that failed to form.
fn run(dropped: Dropped) -> Result<Seen, &'static str> {
    let crc = Crc32c::detect();
    let pool = super::packet::test_pool(8, 2).map_err(|_| "a packet pool")?;
    let releases =
        Releases::new(1, &mut EngineBudget::new(1 << 20)).map_err(|_| "a release board")?;

    // The first core hands out fragment 0 of its request and goes with the lease held.
    let mut first = client(&releases, 1, 2, 2);
    let old = first
        .fetch(WIDE, [7; 32], 0, 1 << 20, 0, 1_000_000)
        .map_err(|_| "the first core admits a request")?;
    let get = sent(&mut first, 0, &mut Vec::new()).ok_or("the first core sends its GET")?;
    let start = start_for(&get);
    first.start(WIDE, &start, 0);
    let (header, bytes) = fragment_zero(crc, &start).ok_or("a canonical DATA frame")?;
    first.data(WIDE, &header, lease_of(&pool, &bytes), 0);
    let mut earlier = Some(
        first
            .take(old)
            .ok_or("the first core hands out fragment 0")?,
    );
    drop(first);

    // The second core over the same board.
    let mut second = client(&releases, 1, 2, 2);
    let attached = second.reserved();
    let Ok(new) = second.fetch(NARROW, [7; 32], 0, 1 << 20, 0, 1_000_000) else {
        drop(second);
        return Err("the second core admits a request beside the held lease");
    };
    let admitted = second.reserved();
    let mut before = Vec::new();
    let Some(get) = sent(&mut second, 0, &mut before) else {
        drop(second);
        return Err("the second core sends its GET");
    };
    let start = start_for(&get);
    second.start(NARROW, &start, 0);
    let mut own = None;
    if dropped == Dropped::Own {
        let Some((header, bytes)) = fragment_zero(crc, &start) else {
            drop(second);
            return Err("a canonical DATA frame");
        };
        second.data(NARROW, &header, lease_of(&pool, &bytes), 0);
        own = second.take(new);
        if own.is_none() {
            drop(second);
            return Err("the second core hands out fragment 0 of its own request");
        }
    }
    sent(&mut second, 0, &mut before);

    // The run's drop, then every frame the second core sends: at once, and after a retry interval.
    match dropped {
        Dropped::Earlier => drop(earlier.take()),
        Dropped::Neither => {}
        Dropped::Own => drop(own.take()),
    }
    let after_drop = second.reserved();
    let mut after = Vec::new();
    sent(&mut second, 0, &mut after);
    second.tick(RETRY_US);
    sent(&mut second, RETRY_US, &mut after);

    let third = Fetcher::new(
        FetchConfig {
            retry_us: RETRY_US,
            attempts: 50,
            window: 1,
            boxes: 2,
        },
        RequestTable::new(1, 1, 1),
        &releases,
        &mut EngineBudget::new(1 << 20),
    );
    let third_refused = matches!(third, Err(FetchCoreError::BoardInUse));
    drop(third);
    drop(second);
    drop(earlier);
    Ok(Seen {
        ids: (
            (old.slot(), old.generation()),
            (new.slot(), new.generation()),
        ),
        attached,
        admitted,
        before,
        after_drop,
        after,
        third_refused,
    })
}

/// The run's observations once every premise formed and held: the second request sits on the earlier
/// lease's slot with the same handle generation, the held lease reserved one box, and the request its
/// initial grant beside it.
fn observed(dropped: Dropped) -> Seen {
    let seen = match run(dropped) {
        Ok(seen) => seen,
        Err(premise) => panic!("premise failed to form: {premise}"),
    };
    assert_eq!(
        seen.ids.0, seen.ids.1,
        "premise: the second core's request has the earlier lease's slot and handle generation: {seen:?}"
    );
    assert_eq!(
        (seen.attached, seen.admitted),
        (1, 1 + INITIAL),
        "premise: the held lease reserves one box and the request its initial grant: {seen:?}"
    );
    assert_eq!(
        seen.before.first(),
        Some(&(Kind::Get, INITIAL)),
        "premise: the second request's GET carries its initial grant: {seen:?}"
    );
    assert!(
        !seen.after.is_empty(),
        "premise: the second core sends a frame after the drop: {seen:?}"
    );
    seen
}

#[test]
fn the_drop_of_an_earlier_cores_lease_frees_one_orphan_and_credits_nothing() {
    let seen = observed(Dropped::Earlier);
    assert_eq!(
        seen.after_drop,
        seen.admitted - 1,
        "a release for an earlier core frees one orphan: {seen:?}"
    );
    assert!(
        seen.after.iter().all(|&(_, grant)| grant == INITIAL),
        "a release for an earlier core is not counted for the live core's request: {seen:?}"
    );
}

#[test]
fn with_the_earlier_lease_still_held_the_same_frames_are_sent() {
    let held = observed(Dropped::Neither);
    assert_eq!(
        held.after_drop, held.admitted,
        "a held lease stays reserved: {held:?}"
    );
    assert!(
        held.after.iter().all(|&(_, grant)| grant == INITIAL),
        "no release, no grant: {held:?}"
    );
    let dropped = observed(Dropped::Earlier);
    assert_eq!(
        (&dropped.before, &dropped.after),
        (&held.before, &held.after),
        "the frames after the earlier lease's drop are the frames sent without it"
    );
}

#[test]
fn the_drop_of_the_cores_own_lease_raises_its_requests_grant_by_one() {
    let seen = observed(Dropped::Own);
    assert_eq!(
        seen.after_drop, seen.admitted,
        "the earlier lease is still held and stays reserved: {seen:?}"
    );
    assert!(
        seen.before.iter().all(|&(_, grant)| grant == INITIAL),
        "before its lease is released the request's grant is its initial one: {seen:?}"
    );
    assert_eq!(
        seen.after.last().map(|&(kind, grant)| (kind, grant)),
        Some((Kind::Ack, INITIAL + 1)),
        "the board counts a release of the live core's lease for its request: {seen:?}"
    );
}

#[test]
fn a_third_core_is_refused_while_the_second_lives() {
    for dropped in [Dropped::Earlier, Dropped::Neither, Dropped::Own] {
        let seen = observed(dropped);
        assert!(
            seen.third_refused,
            "a live core holds the board: {dropped:?} {seen:?}"
        );
    }
}
