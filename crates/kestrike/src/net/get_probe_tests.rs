//! The GET probe of the client's fetch core, read from behavior: the times at which `FetchReport::get_probes` and `get_retries` rise, the earliest timer `deadline` names and the frames `poll` sends, under the fixtures' retry interval of 3,000 microseconds.
//!
//! A session's first START `r` microseconds behind its GET's admission gives a round-trip bound of `r + 4 * (r / 2)`, so 400 gives 1,200, 100 gives 300 and 1,000 gives 3,000; a second START after 400 behind the first leaves a smoothed round trip of 400 and a deviation of 150, a bound of 1,000.

use crate::storage::EngineBudget;

use super::fetch::{GAP_WAIT_US, Releases};
use super::fetch_tests::{Fetcher, SESSION, client, last_sent, start_for};
use super::frame::Kind;
use super::requests::RequestId;
use super::session::Admitted;

/// The retry interval of the fixtures' fetch configuration.
const RETRY_US: u64 = 3_000;

/// A client of four request slots whose receive boxes hold `live` requests at a time.
fn fetcher(releases: &Releases, live: u32) -> Fetcher<'_> {
    client(releases, 4, 8, 8 * live)
}

fn board() -> Releases {
    Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap()
}

/// Admits a GET under `session` at `now_us`.
fn admitted(client: &mut Fetcher<'_>, session: Admitted, now_us: u64) -> RequestId {
    client
        .fetch(session, [7; 32], 0, 1 << 20, now_us, 1_000_000)
        .unwrap()
}

/// The kinds of the frames `poll` sends at `now_us`.
fn sent(client: &mut Fetcher<'_>, now_us: u64) -> Vec<Kind> {
    let mut kinds = Vec::new();
    client.poll(now_us, 8, |ask| {
        kinds.push(ask.header.kind);
        true
    });
    client.check_timers();
    kinds
}

/// Ends request `id` at `now_us` and frees its slot.
fn ended(client: &mut Fetcher<'_>, id: RequestId, now_us: u64) {
    client.cancel(id);
    assert_eq!(sent(client, now_us), [Kind::Cancel]);
    assert!(client.close(id));
}

/// One GET under `session`, admitted at `now_us` and sent once, whose START arrives `round_trip_us` later; the request then ends.
fn answered(client: &mut Fetcher<'_>, session: Admitted, now_us: u64, round_trip_us: u64) {
    let id = admitted(client, session, now_us);
    let get = last_sent(client, now_us);
    assert_eq!(get.kind, Kind::Get);
    client.start(session, &start_for(&get, 8192), now_us + round_trip_us);
    ended(client, id, now_us + round_trip_us);
}

/// The probes and GET retries the core has counted.
fn counts(client: &Fetcher<'_>) -> (u64, u64) {
    let report = client.report();
    (report.get_probes, report.get_retries)
}

/// A session with no START behind it has no bound: its GET waits the retry interval and is resent inside the count.
#[test]
fn a_session_with_no_sample_sends_no_probe() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    admitted(&mut client, SESSION, 0);
    assert_eq!(sent(&mut client, 0), [Kind::Get]);
    assert_eq!(client.deadline(), Some(RETRY_US));
    client.tick(RETRY_US - 1);
    assert_eq!(counts(&client), (0, 0));
    client.tick(RETRY_US);
    assert_eq!(counts(&client), (0, 1));
}

/// Behind a round trip of 400 a GET admitted at 10,000 probes at 11,200: the same GET goes once more, and the retry count, the retry clock and the doubled wait behind the first retry stand where a request without a probe has them, at 13,000 and 19,000.
#[test]
fn a_get_unanswered_past_the_bound_is_sent_once_more_outside_the_retry_count() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 400);
    let at = 10_000;
    let id = admitted(&mut client, SESSION, at);
    let get = last_sent(&mut client, at);
    assert_eq!(client.deadline(), Some(at + 1_200));
    client.tick(at + 1_199);
    assert_eq!(counts(&client), (0, 0));
    assert_eq!(sent(&mut client, at + 1_199), []);
    client.tick(at + 1_200);
    assert_eq!(counts(&client), (1, 0));
    let probe = last_sent(&mut client, at + 1_200);
    assert_eq!(
        (probe.kind, probe.request, probe.key),
        (Kind::Get, get.request, get.key)
    );
    assert_eq!(client.core.attempts(&client.requests, id), Some(0));
    assert_eq!(client.deadline(), Some(at + RETRY_US));
    client.tick(at + RETRY_US - 1);
    assert_eq!(counts(&client), (1, 0));
    client.tick(at + RETRY_US);
    assert_eq!(counts(&client), (1, 1));
    assert_eq!(client.core.attempts(&client.requests, id), Some(1));
    assert_eq!(sent(&mut client, at + RETRY_US), [Kind::Get]);
    client.tick(at + 3 * RETRY_US - 1);
    assert_eq!(counts(&client), (1, 1));
    client.tick(at + 3 * RETRY_US);
    assert_eq!(counts(&client), (1, 2));
}

/// A bound below the gap wait probes at the gap wait: behind a round trip of 100 the bound is 300, and the probe comes 500 microseconds behind the admission.
#[test]
fn the_probe_waits_at_least_the_gap_wait() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 100);
    let at = 10_000;
    admitted(&mut client, SESSION, at);
    assert_eq!(sent(&mut client, at), [Kind::Get]);
    assert_eq!(client.deadline(), Some(at + GAP_WAIT_US));
    client.tick(at + GAP_WAIT_US - 1);
    assert_eq!(counts(&client), (0, 0));
    client.tick(at + GAP_WAIT_US);
    assert_eq!(counts(&client), (1, 0));
}

/// A bound that reaches the retry interval arms no probe, and one microsecond below it arms one: a round trip of 1,000 gives 3,000 and the retry alone, a round trip of 999 gives 2,997 and a probe there.
#[test]
fn a_bound_at_the_retry_interval_leaves_the_get_to_its_retry() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 1_000);
    let at = 10_000;
    admitted(&mut client, SESSION, at);
    assert_eq!(sent(&mut client, at), [Kind::Get]);
    assert_eq!(client.deadline(), Some(at + RETRY_US));
    client.tick(at + RETRY_US);
    assert_eq!(counts(&client), (0, 1));

    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 999);
    admitted(&mut client, SESSION, at);
    assert_eq!(sent(&mut client, at), [Kind::Get]);
    assert_eq!(client.deadline(), Some(at + 2_997));
    client.tick(at + 2_997);
    assert_eq!(counts(&client), (1, 0));
}

/// A second START 400 behind its GET brings the bound from 1,200 to 1,000, and the next GET probes there.
#[test]
fn each_start_behind_one_get_moves_the_bound() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 400);
    answered(&mut client, SESSION, 5_000, 400);
    let at = 10_000;
    admitted(&mut client, SESSION, at);
    assert_eq!(sent(&mut client, at), [Kind::Get]);
    assert_eq!(client.deadline(), Some(at + 1_000));
    client.tick(at + 999);
    assert_eq!(counts(&client), (0, 0));
    client.tick(at + 1_000);
    assert_eq!(counts(&client), (1, 0));
}

/// A START behind a probe answers either GET and gives no sample: the bound stays at 1,200 for the next GET, where a sample of the 1,500 since the admission would move it to 2,237.
#[test]
fn a_start_behind_a_probe_gives_no_sample() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 400);
    let at = 10_000;
    let id = admitted(&mut client, SESSION, at);
    let get = last_sent(&mut client, at);
    client.tick(at + 1_200);
    assert_eq!(sent(&mut client, at + 1_200), [Kind::Get]);
    client.start(SESSION, &start_for(&get, 8192), at + 1_500);
    ended(&mut client, id, at + 1_500);
    let next = 20_000;
    admitted(&mut client, SESSION, next);
    assert_eq!(sent(&mut client, next), [Kind::Get]);
    assert_eq!(client.deadline(), Some(next + 1_200));
}

/// A request's first retry gives the estimate the time since its admission, and the START behind that retry gives it nothing. Of two GETs admitted with no bound, the first is answered after 400 and the second is resent at 3,000 and answered at 3,100: the estimate holds 400 and then 3,000, a smoothed round trip of 725 and a deviation of 800. Two more round trips of 400 bring it to 684 and 681.25, then to 648 and 582, a bound of 648 + 2,328, and the next GET probes 2,976 behind its admission. An estimate without the retry's sample would probe at 850, and one that also took the 3,100 would hold a bound of 4,573 and arm no probe.
#[test]
fn a_first_retry_gives_its_wait_as_a_sample_and_the_start_behind_it_none() {
    let releases = board();
    let mut client = fetcher(&releases, 2);
    let first = admitted(&mut client, SESSION, 0);
    let first_get = last_sent(&mut client, 0);
    let second = admitted(&mut client, SESSION, 0);
    let second_get = last_sent(&mut client, 0);
    client.start(SESSION, &start_for(&first_get, 8192), 400);
    ended(&mut client, first, 400);
    client.tick(RETRY_US);
    assert_eq!(counts(&client), (0, 1));
    assert_eq!(sent(&mut client, RETRY_US), [Kind::Get]);
    client.start(SESSION, &start_for(&second_get, 8192), 3_100);
    ended(&mut client, second, 3_100);
    answered(&mut client, SESSION, 5_000, 400);
    answered(&mut client, SESSION, 6_000, 400);
    assert_eq!(
        counts(&client),
        (0, 1),
        "a bound above 3,000 armed no probe"
    );
    let next = 20_000;
    admitted(&mut client, SESSION, next);
    assert_eq!(sent(&mut client, next), [Kind::Get]);
    assert_eq!(client.deadline(), Some(next + 2_976));
}

/// A client that next ticks at the retry's time finds the probe and the retry due together: one GET goes, inside the count, and the request has no probe left.
#[test]
fn a_probe_due_with_a_retry_sends_one_get_inside_the_count() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 400);
    let at = 10_000;
    let id = admitted(&mut client, SESSION, at);
    assert_eq!(sent(&mut client, at), [Kind::Get]);
    client.tick(at + RETRY_US);
    assert_eq!(counts(&client), (0, 1));
    assert_eq!(client.core.attempts(&client.requests, id), Some(1));
    assert_eq!(sent(&mut client, at + RETRY_US), [Kind::Get]);
    assert_eq!(client.deadline(), Some(at + 3 * RETRY_US));
}

/// A probe whose time comes while the first GET still waits for `poll` sends nothing: the GET leaves once, and the START behind it gives no sample, since its time since the admission holds the wait for `poll`. The next GET probes 1,200 behind its admission, where a sample of 1,300 would move the bound to 2,012.
#[test]
fn a_probe_whose_get_has_not_left_sends_nothing() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    answered(&mut client, SESSION, 0, 400);
    let at = 10_000;
    let id = admitted(&mut client, SESSION, at);
    client.tick(at + 1_200);
    assert_eq!(counts(&client), (0, 0));
    let get = last_sent(&mut client, at + 1_200);
    assert_eq!(get.kind, Kind::Get);
    assert_eq!(sent(&mut client, at + 1_200), []);
    client.tick(at + RETRY_US - 1);
    assert_eq!(counts(&client), (0, 0));
    client.start(SESSION, &start_for(&get, 8192), at + 1_300);
    ended(&mut client, id, at + 1_300);
    let next = 20_000;
    admitted(&mut client, SESSION, next);
    assert_eq!(sent(&mut client, next), [Kind::Get]);
    assert_eq!(client.deadline(), Some(next + 1_200));
}

/// The bound belongs to the session epoch of its samples: a GET under the next epoch has none and waits the retry interval, and once that epoch has a sample of its own the earlier epoch has no bound either.
#[test]
fn a_session_of_another_epoch_reads_no_bound_of_this_one() {
    let releases = board();
    let mut client = fetcher(&releases, 1);
    let later = Admitted {
        epoch: SESSION.epoch + 1,
        ..SESSION
    };
    answered(&mut client, SESSION, 0, 400);
    let id = admitted(&mut client, later, 10_000);
    assert_eq!(sent(&mut client, 10_000), [Kind::Get]);
    assert_eq!(client.deadline(), Some(10_000 + RETRY_US));
    ended(&mut client, id, 10_000);
    answered(&mut client, later, 20_000, 400);
    let id = admitted(&mut client, SESSION, 30_000);
    assert_eq!(sent(&mut client, 30_000), [Kind::Get]);
    assert_eq!(client.deadline(), Some(30_000 + RETRY_US));
    ended(&mut client, id, 30_000);
    admitted(&mut client, later, 40_000);
    assert_eq!(sent(&mut client, 40_000), [Kind::Get]);
    assert_eq!(client.deadline(), Some(40_000 + 1_200));
}
