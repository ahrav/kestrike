//! An upload's retry interval counts from the send that starts its wait for a receipt.
//!
//! `ready_core` processes READY at 30 µs, setting the retry time to 1,030 µs.

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::arena;

use super::client_namespace::ClientRequests;
use super::fetch::Releases;
use super::frame::Kind;
use super::geometry::FRAGMENT_LEN;
use super::memory::sources;
use super::owner_tests::payload;
use super::requests::{RequestId, RequestTable};
use super::upload::{UploadCore, UploadOutcome};
use super::upload_tests::ready_core;

const FRAGMENT: usize = FRAGMENT_LEN as usize;
const RETRY_US: u64 = 1_000;
const ATTEMPTS: u64 = 3;
const DEADLINE_US: u64 = 1_000_000;
/// The retry time the READY at 30 sets.
const READY_RETRY_US: u64 = 30 + RETRY_US;
/// The first send occurs 100 µs before [`READY_RETRY_US`].
const LATE_US: u64 = READY_RETRY_US - 100;

struct Run<'r, 'a> {
    core: UploadCore<'a>,
    requests: &'r mut ClientRequests<'a>,
    id: RequestId,
    object: Vec<u8>,
}

impl Run<'_, '_> {
    fn supply(&mut self, index: u32) {
        let at = index as usize * FRAGMENT;
        let bytes = &self.object[at..at + FRAGMENT];
        assert_eq!(
            self.core.supply(self.requests, self.id, index, bytes),
            Ok(FRAGMENT)
        );
    }

    fn send(&mut self, now_us: u64) -> Vec<u32> {
        let mut indexes = Vec::new();
        self.core.data(self.requests, now_us, 8, |_, header, _, _| {
            indexes.push(header.index);
            true
        });
        indexes
    }

    fn turn(&mut self, now_us: u64) -> (Vec<Kind>, Vec<u32>) {
        self.core.tick(self.requests, now_us, &0);
        let mut kinds = Vec::new();
        self.core.poll(self.requests, now_us, 8, |_, header| {
            kinds.push(header.kind);
            true
        });
        (kinds, self.send(now_us))
    }

    fn outcome(&self) -> Option<UploadOutcome> {
        self.core.outcome(self.requests, self.id)
    }
}

fn run(fragments: u32, script: impl FnOnce(&mut Run<'_, '_>)) {
    let shared = arena(4);
    let mut budget = EngineBudget::new(1 << 20);
    let held = sources(&shared, 4, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let (core, id) = ready_core(held, &mut requests, &mut budget, fragments * FRAGMENT_LEN);
    script(&mut Run {
        core,
        requests: &mut requests,
        id,
        object: payload(fragments as usize * FRAGMENT, 53),
    });
}

/// Sending fragment 0 at 930 µs starts its 1,000 µs retry interval. If its receipt is still pending at 1,930 µs, the uploader resends PREPARE and fragment 0.
#[test]
fn a_fragment_first_sent_ahead_of_the_retry_time_goes_again_one_interval_behind_its_send() {
    run(1, |run| {
        run.supply(0);
        assert_eq!(run.turn(LATE_US), (vec![], vec![0]), "the first send");
        assert_eq!(
            run.turn(READY_RETRY_US),
            (vec![], vec![]),
            "the READY's retry time, 100 behind the send"
        );
        assert_eq!(
            run.turn(LATE_US + RETRY_US - 1),
            (vec![], vec![]),
            "one short of an interval behind the send"
        );
        assert_eq!(
            run.turn(LATE_US + RETRY_US),
            (vec![Kind::PutPrepare], vec![0]),
            "one interval behind the send"
        );
    });
}

/// While fragment 0 awaits its receipt, sending fragment 1 at 930 µs preserves the retry time set by fragment 0's send at 30 µs. At 1,030 µs, the uploader resends PREPARE and both fragments.
#[test]
fn a_first_send_behind_a_fragment_that_awaits_its_receipt_keeps_the_retry_time() {
    run(2, |run| {
        run.supply(0);
        assert_eq!(run.turn(30), (vec![], vec![0]), "fragment 0 is sent");
        run.supply(1);
        assert_eq!(run.turn(LATE_US), (vec![], vec![1]), "fragment 1 is sent");
        assert_eq!(
            run.turn(READY_RETRY_US),
            (vec![Kind::PutPrepare], vec![0, 1]),
            "one interval behind fragment 0's send"
        );
    });
}

/// A first send at 930 µs keeps the resend count: with the count at its limit, the upload ends `Unknown` at the moved retry time, 1,930 µs.
#[test]
fn a_first_send_keeps_the_resend_count() {
    run(1, |run| {
        UploadCore::seed_sends(run.requests, run.id, ATTEMPTS + 1);
        run.supply(0);
        assert_eq!(run.turn(LATE_US), (vec![], vec![0]), "the first send");
        assert_eq!(run.turn(LATE_US + RETRY_US - 1), (vec![], vec![]));
        assert_eq!(run.outcome(), None, "undecided ahead of the retry time");
        assert_eq!(run.turn(LATE_US + RETRY_US), (vec![], vec![]));
        assert_eq!(
            run.outcome(),
            Some(UploadOutcome::Unknown),
            "the count read at the retry time ends the upload"
        );
    });
}

/// A first send at 999,500 µs keeps the deadline at 1,000,000 µs, where the upload ends `Unknown`.
#[test]
fn a_first_send_keeps_the_deadline() {
    run(1, |run| {
        run.supply(0);
        assert_eq!(run.send(DEADLINE_US - 500), [0], "the first send");
        assert_eq!(run.turn(DEADLINE_US - 1), (vec![], vec![]));
        assert_eq!(run.outcome(), None, "undecided ahead of the deadline");
        run.turn(DEADLINE_US);
        assert_eq!(
            run.outcome(),
            Some(UploadOutcome::Unknown),
            "the deadline ends the upload"
        );
    });
}
