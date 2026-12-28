//! The request's next retry time from its last progress: `retry_us` doubled once for each
//! retry since then, up to `RETRY_DOUBLINGS` times. With a retry interval R of 1,000 microseconds and eight
//! attempts on each end, a request without progress therefore retries after waits of R, 2R, 4R, 8R and 8R, and
//! the first retry after progress comes one R after that progress. On the owner a wait that the first send of
//! a frame opens counts from that send; the frames of these cases go out at 0.
//!
//! The tests read the retry times from behavior. Each run advances a clock in steps of 250 microseconds,
//! calls the core's `tick` and `poll` at every step as an event loop does, and records the steps at which the
//! core's retry counter rose: `ServeReport::retries` on the owner's transfer core (`serve_tests::Core`), and
//! `FetchReport::{get_retries, ack_retries}` on the client's fetch core (`fetch_tests::Fetcher`).
//!
//! - Owner, no progress: START and two DATA fragments are sent at 0 and never acknowledged. The retries come
//!   at 1,000, 3,000, 7,000, 15,000 and 23,000.
//! - Owner, progress: the same request retries at 1,000 and 3,000; an ACK at 4,500 advances the receipt base
//!   to 1; the next retries come at 5,500 and 7,500, not at 7,000.
//! - Client before START: a GET sent at 0 and never answered is resent at 1,000, 3,000, 7,000, 15,000, 23,000.
//! - Client after START: a START at 0 with no DATA after it has the ACK resent at the same five times.
//! - Client, progress: the GET is resent at 1,000 and 3,000; a START at 4,500 has the ACK resent at 5,500 and
//!   7,500; DATA fragment 0 at 8,000 advances the base and has the ACK resent at 9,000 and 11,000.
//!
//! The gap ACKs, the hole resends and the PUT resends are outside these tests: no ACK here carries a receipt
//! mask, and the one DATA fragment the client receives is the fragment at its base.
//!
//! Each run reads its result into plain values and lets its fixtures go before a test asserts, so a failure
//! ends in the test's own result line.

use crate::storage::{Crc32c, EngineBudget};

use super::fetch::{FetchConfig, Releases};
use super::fetch_tests::{Fetcher, SESSION, datagram, lease_of};
use super::frame::{Header, Kind};
use super::packet::test_pool;
use super::requests::RequestTable;
use super::serve::{GetOutcome, Manifest, ReadEnd, ServeConfig};
use super::serve_tests::{CONFIG, Core, ack, get, payload, session};
use super::served::Request;

type Chunk = Box<[u8]>;

/// The retry interval both ends are configured with, in microseconds.
const R: u64 = 1_000;

/// Retries each end allows before it ends a silent request: more than the five these tests watch.
const ATTEMPTS: u32 = 8;

/// The clock step of every run. It divides `R` and every event time, so each retry is seen at its own time.
const STEP: u64 = 250;

/// The waits between consecutive `times`, the first measured from `from`.
fn waits(from: u64, times: &[u64]) -> Vec<u64> {
    let mut last = from;
    times
        .iter()
        .map(|&at| {
            let wait = at - last;
            last = at;
            wait
        })
        .collect()
}

/// What one owner run showed.
#[derive(Debug)]
struct OwnerRun {
    /// The frames of the first poll, as kind and fragment index.
    first: Vec<(Kind, u32)>,
    /// The times at which `ServeReport::retries` rose.
    retries: Vec<u64>,
    /// Whether the request was still live at the end of the run.
    live: bool,
}

/// The frames the owner sends when polled at `now_us`, as kind and fragment index.
pub(super) fn owner_poll(core: &mut Core<Chunk>, now_us: u64) -> Vec<(Kind, u32)> {
    let mut sent = Vec::new();
    core.poll(now_us, 64, |frames| {
        frames
            .map(|out| sent.push((out.header.kind, out.header.index)))
            .count()
    });
    sent
}

/// Serves one GET of a two-fragment object whose frames go out at 0, then steps the clock to `until_us`.
/// With `ack_at`, an ACK that moves the receipt base to fragment 1 arrives at that time; no other ACK arrives.
fn owner_run(until_us: u64, ack_at: Option<u64>) -> OwnerRun {
    let config = ServeConfig {
        retry_us: R,
        attempts: ATTEMPTS,
        ..CONFIG
    };
    let table = RequestTable::<Request<Chunk>>::new(4, 2, 2);
    let mut core = Core::new(config, table, 2, 128, 0, 4, &mut EngineBudget::new(1 << 20))
        .expect("the owner core fits its budget");
    let request = get(5, 0, 4);
    let GetOutcome::Read { id, .. } = core.get(session(4), &request, 0) else {
        panic!("premise: a new GET starts a read");
    };
    core.read_started(id);
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 2 * 8192,
    };
    core.chunk(id, manifest, 0..2 * 8192, payload(2 * 8192).into(), &[], 0);
    core.read_done(id, ReadEnd::Complete(manifest), 0);
    let first = owner_poll(&mut core, 0);
    let mut retries = Vec::new();
    let mut now = 0;
    while now < until_us {
        now += STEP;
        if ack_at == Some(now) {
            core.ack(session(4), &ack(&request, &manifest, 1, 5), now);
        }
        let before = core.report().retries;
        core.tick(now);
        owner_poll(&mut core, now);
        for _ in before..core.report().retries {
            retries.push(now);
        }
    }
    OwnerRun {
        first,
        retries,
        live: !core.is_ended(id),
    }
}

/// The owner's first poll sends START and both fragments, which is what the retries wait on.
fn assert_owner_sent(run: &OwnerRun) {
    assert_eq!(
        run.first,
        [(Kind::Start, 0), (Kind::Data, 0), (Kind::Data, 1)],
        "premise: the owner's first poll sends START and both DATA fragments"
    );
}

/// On the owner, a request whose START and fragments are never acknowledged retries after waits of R, 2R, 4R,
/// 8R and 8R: three doublings and no fourth.
#[test]
fn an_owner_without_progress_waits_r_2r_4r_8r_8r() {
    let run = owner_run(24_000, None);
    assert_owner_sent(&run);
    assert_eq!(
        waits(0, &run.retries),
        [R, 2 * R, 4 * R, 8 * R, 8 * R],
        "the owner's wait before each retry without progress is retry_us doubled once per retry since \
         the last progress, three doublings at most; retries seen at {:?}",
        run.retries
    );
    assert!(run.live, "five of eight attempts leave the request live");
}

/// On the owner, an ACK that advances the receipt base after two retries restores the wait: the next retry
/// comes one R after the ACK, and the one after it 2R later.
#[test]
fn an_owner_retries_one_interval_after_an_ack_advances_its_base() {
    let run = owner_run(8_000, Some(4_500));
    assert_owner_sent(&run);
    assert_eq!(
        run.retries,
        [1_000, 3_000, 5_500, 7_500],
        "after retries at R and 3R the wait is 4R, and progress at 4,500 restores it to R, then 2R"
    );
    assert!(run.live, "the request still owes fragment 1");
}

/// What one client run showed.
#[derive(Debug)]
struct ClientRun {
    /// The kind of the first frame the client sent.
    first: Kind,
    /// The times at which `FetchReport::get_retries` rose.
    get_retries: Vec<u64>,
    /// The times at which `FetchReport::ack_retries` rose.
    ack_retries: Vec<u64>,
    /// Whether the request was still undecided at the end of the run.
    live: bool,
}

/// The frames the client sends when polled at `now_us`.
fn client_poll(client: &mut Fetcher<'_>, now_us: u64) -> Vec<Header> {
    let mut sent = Vec::new();
    client.poll(now_us, 4, |ask| {
        sent.push(ask.header);
        true
    });
    sent
}

/// Fetches one object whose GET goes out at 0, then steps the clock to `until_us`. With `start_at`, the START
/// of a four-fragment object arrives at that time; with `data_at`, its fragment 0 arrives at that time. No
/// other frame arrives and the application takes no fragment.
fn client_run(until_us: u64, start_at: Option<u64>, data_at: Option<u64>) -> ClientRun {
    let crc = Crc32c::detect();
    let pool = test_pool(8, 2).expect("a receive pool of eight boxes");
    let releases =
        Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("the releases fit their budget");
    let config = FetchConfig {
        retry_us: R,
        attempts: ATTEMPTS,
        window: 8,
        boxes: 64,
    };
    let mut client = Fetcher::new(
        config,
        RequestTable::new(4, 1, 4),
        &releases,
        &mut EngineBudget::new(1 << 24),
    )
    .expect("the client core fits its budget");
    let id = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, 1_000_000)
        .expect("premise: an idle client admits the fetch");
    let get = client_poll(&mut client, 0)
        .pop()
        .expect("premise: the fetch sends a frame at 0");
    let start = Header {
        kind: Kind::Start,
        allocation: 9,
        total: 4 * 8192,
        body_len: 4 * 8192,
        metadata_len: 0,
        count: 4,
        grant: 0,
        remaining_ms: 0,
        ..get
    };
    let mut get_retries = Vec::new();
    let mut ack_retries = Vec::new();
    let mut now = 0;
    loop {
        if start_at == Some(now) {
            client.start(SESSION, &start, now);
        }
        if data_at == Some(now) {
            let header = Header {
                kind: Kind::Data,
                index: 0,
                offset: 0,
                ..start
            };
            let bytes = datagram(crc, header, SESSION.epoch, 1, [&[0u8; 8192], &[]]);
            client.data(SESSION, &header, lease_of(&pool, &bytes), now);
        }
        let before = client.report();
        client.tick(now);
        client_poll(&mut client, now);
        let after = client.report();
        for _ in before.get_retries..after.get_retries {
            get_retries.push(now);
        }
        for _ in before.ack_retries..after.ack_retries {
            ack_retries.push(now);
        }
        if now >= until_us {
            break;
        }
        now += STEP;
    }
    ClientRun {
        first: get.kind,
        get_retries,
        ack_retries,
        live: client.outcome(id).is_none(),
    }
}

/// On the client, a GET that no START answers is resent after waits of R, 2R, 4R, 8R and 8R.
#[test]
fn a_client_before_start_waits_r_2r_4r_8r_8r() {
    let run = client_run(24_000, None, None);
    assert_eq!(
        run.first,
        Kind::Get,
        "premise: the fetch sends its GET at 0"
    );
    assert_eq!(
        waits(0, &run.get_retries),
        [R, 2 * R, 4 * R, 8 * R, 8 * R],
        "the client's wait before each GET retry without progress is retry_us doubled once per retry \
         since the last progress, three doublings at most; retries seen at {:?}",
        run.get_retries
    );
    assert_eq!(run.ack_retries, [0u64; 0], "no ACK retry before START");
    assert!(run.live, "five of eight attempts leave the request live");
}

/// On the client, a START at 0 that no DATA follows has its ACK resent after waits of R, 2R, 4R, 8R and 8R.
#[test]
fn a_client_after_start_waits_r_2r_4r_8r_8r() {
    let run = client_run(24_000, Some(0), None);
    assert_eq!(
        run.first,
        Kind::Get,
        "premise: the fetch sends its GET at 0"
    );
    assert_eq!(
        waits(0, &run.ack_retries),
        [R, 2 * R, 4 * R, 8 * R, 8 * R],
        "the client's wait before each ACK retry without progress is retry_us doubled once per retry \
         since the last progress, three doublings at most; retries seen at {:?}",
        run.ack_retries
    );
    assert_eq!(run.get_retries, [0u64; 0], "no GET retry after START");
    assert!(run.live, "five of eight attempts leave the request live");
}

/// On the client, a START after two GET retries and a DATA fragment that advances the base after two ACK
/// retries each restore the wait: the next retry comes one R after that progress, and the one after it 2R
/// later.
#[test]
fn a_client_retries_one_interval_after_start_and_after_data_advances_its_base() {
    let run = client_run(12_000, Some(4_500), Some(8_000));
    assert_eq!(
        run.first,
        Kind::Get,
        "premise: the fetch sends its GET at 0"
    );
    assert_eq!(
        (run.get_retries.as_slice(), run.ack_retries.as_slice()),
        (
            [1_000, 3_000].as_slice(),
            [5_500, 7_500, 9_000, 11_000].as_slice()
        ),
        "after GET retries at R and 3R the wait is 4R; START at 4,500 restores it to R, then 2R; DATA \
         fragment 0 at 8,000 advances the base and restores it to R, then 2R"
    );
    assert!(run.live, "the request still owes three fragments");
}
