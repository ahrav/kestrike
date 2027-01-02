//! A PUT ACK is taken only at or below the upload's count of fragments, from fragment 0 upward and without a gap, that count as sent.
//!
//! A fragment counts as sent once the send closure of [`UploadCore::data`] has taken its DATA frame. [`UploadCore::unsent`], the report of a staged frame the transport left, takes that count back unless an earlier send of the fragment stood. The count stands on the upload, across the release of the slots a receipt passed and their reuse.
//!
//! Each case drives one upload core over a client namespace with no network. `ready_core` brings the upload to `Ready` under a grant above its fragment count, the case supplies fragments and stages them through `data`, and it reports a frame unsent where the transport is said to leave it. The count shows in the receipts the core takes: `receive` answers `false` for a PUT ACK whose index lies above it.
//!
//! The closure the cases give `data` takes every frame and stages none, and no report follows it unless the case makes one. That is what the client's send closure does for a DATA frame that fails to encode, so every receipt taken here is taken past such a frame: the count runs high there, never low. The last case follows such a frame, with no report and no reply of the owner behind it, to the end of the upload's resends and to its deadline.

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
use super::upload_tests::{SESSION, ready_core, reply};

const FRAGMENT: usize = FRAGMENT_LEN as usize;
/// The retry interval, the resend budget and the deadline of the upload `ready_core` builds, which took its READY at 30.
const RETRY_US: u64 = 1_000;
const ATTEMPTS: u64 = 3;
const DEADLINE_US: u64 = 1_000_000;
/// When the upload's first retry falls due.
const RETRY_AT_US: u64 = 30 + RETRY_US;
/// When a receipt arrives that no retry stands ahead of.
const RECEIPT_US: u64 = 100;

/// One upload in `Ready` with nothing supplied, the core and the namespace it runs over, and its object.
struct Run<'r, 'a> {
    core: UploadCore<'a>,
    requests: &'r mut ClientRequests<'a>,
    id: RequestId,
    object: Vec<u8>,
}

impl Run<'_, '_> {
    /// Supplies fragment `index` of the object, which the core admits.
    fn supply(&mut self, index: u32) {
        let at = index as usize * FRAGMENT;
        let bytes = &self.object[at..at + FRAGMENT];
        assert_eq!(
            self.core.supply(self.requests, self.id, index, bytes),
            Ok(FRAGMENT)
        );
    }

    /// Stages every due fragment through a send closure that takes each frame, and returns each one's fragment index and source slot.
    fn send(&mut self) -> Vec<(u32, u16)> {
        let mut taken = Vec::new();
        self.core.data(self.requests, 8, |_, header, slot, _| {
            taken.push((header.index, slot));
            true
        });
        taken
    }

    /// Whether the core takes, at `now_us`, the owner's PUT ACK of the upload whose receipt index is `index`. A receipt it takes raises the base and frees the slots below it.
    fn takes_receipt(&mut self, index: u32, now_us: u64) -> bool {
        let ack = reply(self.id, self.requests, Kind::PutAck, |ack| {
            (ack.index, ack.grant) = (index, ack.count);
        });
        self.core.receive(self.requests, SESSION, &ack, now_us)
    }
}

/// Plays `script` on an upload of `fragments` fragments, in `Ready`, over a core of `slots` source slots.
fn run(slots: u32, fragments: u32, script: impl FnOnce(&mut Run<'_, '_>)) {
    let shared = arena(slots);
    let mut budget = EngineBudget::new(1 << 20);
    let held = sources(&shared, slots, &mut budget).unwrap();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let mut requests =
        ClientRequests::new(RequestTable::new(4, 1, 4), &releases, &mut budget).unwrap();
    let (core, id) = ready_core(held, &mut requests, &mut budget, fragments * FRAGMENT_LEN);
    script(&mut Run {
        core,
        requests: &mut requests,
        id,
        object: payload(fragments as usize * FRAGMENT, 37),
    });
}

/// Fragment 1 is sent ahead of fragment 0, so the count stands at 0 behind the gap and a receipt of fragment 0 is refused with the upload's whole state unchanged, a standing resend count included, which a taken receipt clears. Once fragment 0 is sent the count passes both fragments together: a receipt of the two is taken and one of the third, which was never sent, is not.
#[test]
fn a_receipt_is_refused_until_every_fragment_below_its_index_was_sent() {
    run(8, 3, |run| {
        run.supply(1);
        assert_eq!(run.send().len(), 1, "fragment 1 is sent");
        UploadCore::seed_sends(run.requests, run.id, 1);
        let before = run.core.snapshot(run.requests, run.id);
        assert!(
            !run.takes_receipt(1, RECEIPT_US),
            "fragment 0 was never sent"
        );
        assert_eq!(
            run.core.snapshot(run.requests, run.id),
            before,
            "the refused receipt changed nothing of the upload"
        );
        run.supply(0);
        assert_eq!(run.send().len(), 1, "fragment 0 is sent");
        assert!(
            !run.takes_receipt(3, RECEIPT_US),
            "fragment 2 was never sent"
        );
        assert!(
            run.takes_receipt(2, RECEIPT_US),
            "fragments 0 and 1 were both sent"
        );
    });
}

/// The transport leaves the first send of fragment 0, and the report takes its count back, so its receipt is refused. The next send stands. The retry then sends the fragment again, the transport leaves that resend, and the report keeps the count of the send that stood, so the receipt is taken.
#[test]
fn a_first_send_left_unsent_takes_its_count_back_and_a_resend_left_unsent_keeps_it() {
    run(8, 1, |run| {
        run.supply(0);
        let first = run.send();
        let &[(0, slot)] = &first[..] else {
            panic!("the one fragment is staged: {first:?}");
        };
        run.core.unsent(run.requests, slot);
        assert!(
            !run.takes_receipt(1, RECEIPT_US),
            "the only send was left unsent"
        );
        assert_eq!(run.send(), [(0, slot)], "the unsent fragment goes again");
        run.core.tick(run.requests, RETRY_AT_US, &0);
        assert_eq!(run.send(), [(0, slot)], "the retry resends the fragment");
        run.core.unsent(run.requests, slot);
        assert!(run.takes_receipt(1, RETRY_AT_US), "the earlier send stood");
    });
}

/// A core of one source slot. The receipt of fragment 0 frees the slot and fragment 1 fills it again; neither moves the count, so a repeated receipt at the base is taken. The slot's mark starts over with its new fragment: fragment 1's first send, left unsent, counts for nothing, and its receipt is refused until a send stands.
#[test]
fn the_count_stands_across_the_release_and_the_reuse_of_a_slot() {
    run(1, 2, |run| {
        run.supply(0);
        let first = run.send();
        let &[(0, slot)] = &first[..] else {
            panic!("fragment 0 is staged: {first:?}");
        };
        assert!(run.takes_receipt(1, RECEIPT_US), "fragment 0 was sent");
        run.supply(1);
        assert!(
            run.takes_receipt(1, RECEIPT_US),
            "a repeated receipt at the base"
        );
        assert_eq!(run.send(), [(1, slot)], "the freed slot holds fragment 1");
        run.core.unsent(run.requests, slot);
        assert!(
            !run.takes_receipt(2, RECEIPT_US),
            "fragment 1's only send was left unsent"
        );
        assert_eq!(run.send(), [(1, slot)]);
        assert!(run.takes_receipt(2, RECEIPT_US), "fragment 1 was sent");
    });
}

/// The core's boundary for a DATA frame the client could not encode: the send closure takes the frame and stages none, and no report follows. With no reply of the owner behind it, the upload asks with its PREPARE through its resends and then ends `Unknown`, the outcome of an upload a send may have reached, which its deadline leaves standing. The frame the send took causes no definite failure.
#[test]
fn a_frame_taken_with_no_report_and_no_reply_behind_it_ends_unknown() {
    run(8, 1, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "the send takes the one frame");
        let outcomes: Vec<_> = (0..=ATTEMPTS + 1)
            .map(|retry| {
                let now = RETRY_AT_US + retry * RETRY_US;
                run.core.tick(run.requests, now, &0);
                run.core.poll(run.requests, now, 8, |_, _| true);
                run.core.outcome(run.requests, run.id)
            })
            .collect();
        let unknown = Some(UploadOutcome::Unknown);
        assert_eq!(
            outcomes,
            [None, None, None, None, unknown],
            "undecided through its resends, then `Unknown`"
        );
        run.core.tick(run.requests, DEADLINE_US, &0);
        assert_eq!(run.core.outcome(run.requests, run.id), unknown);
    });
}

#[test]
fn a_receipt_of_an_upload_its_resends_ended_draws_its_put_cancel_at_and_above_the_sent_count() {
    run(8, 2, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "fragment 0 is sent");
        let mut now = RETRY_AT_US;
        while run.core.outcome(run.requests, run.id).is_none() {
            assert!(now < DEADLINE_US, "the resends end the upload");
            run.core.tick(run.requests, now, &0);
            run.core.poll(run.requests, now, 8, |_, _| true);
            now += RETRY_US;
        }
        assert_eq!(
            run.core.outcome(run.requests, run.id),
            Some(UploadOutcome::Unknown)
        );
        let wire = run.requests.upload(run.id).unwrap().wire();
        let before = run.core.snapshot(run.requests, run.id);
        assert_eq!(run.requests.take_left(), None, "no PUT CANCEL is due yet");
        for index in [1, 2] {
            assert!(
                !run.takes_receipt(index, now),
                "the ended upload takes no receipt, index {index}"
            );
            assert_eq!(
                run.requests.take_left().map(|left| left.wire),
                Some(wire),
                "a receipt of index {index} draws the ended upload's PUT CANCEL"
            );
            assert_eq!(
                run.requests.take_left(),
                None,
                "one receipt, one PUT CANCEL"
            );
        }
        assert_eq!(
            run.core.snapshot(run.requests, run.id),
            before,
            "the receipts changed nothing of the ended upload"
        );
    });
}

/// A staged fragment that no call took leaves its upload as it stood ahead of the staging: the fragment's count of sends, its due mark, the upload's count of fragments sent and its cursor. Each row reads the upload, stages the fragment, reports it unsent, and reads the upload again.
///
/// - The fragment's first send.
/// - Its second send, at the upload's retry, behind a first send that stood.
/// - A send at a full count: the fragment went out at each of 255 retries, each answered by a receipt below it, which restarts the upload's resends.
///
/// The case rejects a report that takes back a first send alone, which leaves the second send's count at two; and one that takes one send off a count that the staging found full and did not raise.
#[test]
fn a_staged_fragment_that_no_call_took_leaves_the_upload_as_it_stood_ahead_of_the_staging() {
    run(8, 1, |run| {
        run.supply(0);
        let unsent_leaves = |run: &mut Run<'_, '_>, row: &str| {
            let before = run.core.snapshot(run.requests, run.id);
            let staged = run.send();
            let &[(0, slot)] = &staged[..] else {
                panic!("{row}: the one fragment is staged: {staged:?}");
            };
            run.core.unsent(run.requests, slot);
            assert_eq!(
                run.core.snapshot(run.requests, run.id),
                before,
                "{row}: the upload behind the staging that no call took"
            );
            slot
        };
        let slot = unsent_leaves(run, "the first send");
        assert_eq!(run.send(), [(0, slot)], "the first send stands");
        // Each retry stages the upload's PREPARE and makes the fragment due again.
        let mut now = RETRY_AT_US;
        let mut retry = |run: &mut Run<'_, '_>| {
            run.core.tick(run.requests, now, &0);
            run.core.poll(run.requests, now, 8, |_, _| true);
            now += RETRY_US;
            now - RETRY_US
        };
        retry(run);
        unsent_leaves(run, "the second send");
        assert_eq!(run.send(), [(0, slot)], "the second send stands");
        for _ in 2..u8::MAX {
            let at = retry(run);
            assert!(run.takes_receipt(0, at), "a receipt below the fragment");
            assert_eq!(run.send(), [(0, slot)]);
        }
        assert_eq!(
            run.core.slots()[usize::from(slot)].resends(),
            u8::MAX - 1,
            "premise: the fragment's count is full"
        );
        let at = retry(run);
        assert!(run.takes_receipt(0, at));
        unsent_leaves(run, "a send at a full count");
        assert_eq!(run.send(), [(0, slot)], "the fragment goes again");
        assert_eq!(
            run.core.slots()[usize::from(slot)].resends(),
            u8::MAX - 1,
            "and the transport is told of 254 earlier sends, as behind any send at a full count"
        );
    });
}
