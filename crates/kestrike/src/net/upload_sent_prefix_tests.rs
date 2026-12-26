//! A PUT ACK is taken only at or below the upload's count of fragments, from fragment 0 upward and without a gap, that count as sent.
//!
//! A fragment counts as sent once the send closure of [`UploadCore::data`] has taken its DATA frame. [`UploadCore::unsent`], the report of a staged frame the transport left, takes that count back unless an earlier send of the fragment stood. The count stands on the upload, across the release of the slots a receipt passed and their reuse.
//!
//! Each case drives one upload core over a client namespace with no network. `ready_core` brings the upload to `Ready` under a grant above its fragment count, the case supplies fragments and stages them through `data`, and it reports a frame unsent where the transport is said to leave it. The count shows in the receipts the core takes: `receive` answers `false` for a PUT ACK whose index lies above it.
//!
//! The closure the cases give `data` takes every frame and stages none, and no report follows it unless the case makes one. That is what the client's send closure does for a DATA frame that fails to encode, so every receipt taken here is taken past such a frame: the count runs high there, never low. One case follows such a frame, with no report and no reply of the owner behind it, through its resends to the upload's deadline. The last cases follow an upload with no reply of the owner behind its sends to the retry that finds its resends spent under a deadline far behind it, where the count decides what the upload does: with every fragment counted as sent it sends nothing and waits for its deadline or a late receipt; one fragment short of its count, it asks with PUT CANCEL and gives back the slots it held.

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

    /// One turn of the upload at `now_us`: a tick, and a poll whose send takes every control frame. Returns the kinds of the frames sent, the upload's outcome, and how many source slots hold a fragment.
    fn turn(&mut self, now_us: u64) -> (Vec<Kind>, Option<UploadOutcome>, usize) {
        self.core.tick(self.requests, now_us);
        let mut kinds = Vec::new();
        self.core.poll(self.requests, now_us, 8, |_, header| {
            kinds.push(header.kind);
            true
        });
        let slots = self.core.slots().iter();
        let held = slots.filter(|slot| slot.piece().is_some()).count();
        (kinds, self.core.outcome(self.requests, self.id), held)
    }

    /// The turn at the upload's retry time `retry` intervals behind its first.
    fn retry(&mut self, retry: u64) -> (Vec<Kind>, Option<UploadOutcome>, usize) {
        self.turn(RETRY_AT_US + retry * RETRY_US)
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
        run.core.tick(run.requests, RETRY_AT_US);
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

/// The core's boundary for a DATA frame the client could not encode: the send closure takes the frame and stages none, and no report follows. With no reply of the owner behind it, the upload asks with its PREPARE at each retry of its budget, undecided. The case places the retry behind the last resend at the upload's deadline, which finds the upload `Unknown`, the outcome of an upload a send may have reached, and frees the fragment's slot. The frame the send took causes no definite failure.
#[test]
fn a_frame_taken_with_no_report_and_no_reply_behind_it_ends_unknown() {
    run(8, 1, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "the send takes the one frame");
        let first_us = DEADLINE_US - (ATTEMPTS + 1) * RETRY_US;
        let turns: Vec<_> = (0..=ATTEMPTS + 1)
            .map(|retry| run.turn(first_us + retry * RETRY_US))
            .collect();
        let mut expected = vec![(vec![Kind::PutPrepare], None, 1); ATTEMPTS as usize + 1];
        expected.push((vec![], Some(UploadOutcome::Unknown), 0));
        assert_eq!(
            turns, expected,
            "a PREPARE at each retry of its budget, undecided, then `Unknown` at its deadline"
        );
    });
}

/// The count one short of the fragment count: fragment 0 of two is sent and fragment 1 never is, with no reply of the owner. The retry behind the last resend finds an upload its owner cannot publish: it sends PUT CANCEL in the PREPARE's place, stays undecided, and gives back the slot of the fragment it held.
#[test]
fn an_upload_one_fragment_short_of_its_count_asks_with_a_cancel_and_gives_back_its_slot() {
    run(8, 2, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "fragment 0 is sent");
        for retry in 0..=ATTEMPTS {
            assert_eq!(run.retry(retry), (vec![Kind::PutPrepare], None, 1));
        }
        assert_eq!(
            run.retry(ATTEMPTS + 1),
            (vec![Kind::PutCancel], None, 0),
            "the retry behind the last resend"
        );
    });
}

/// A receipt that crosses a give-up's CANCEL leaves the CANCEL's ladder as it stood. Fragment 0 of two is sent and no reply comes, so the retry behind the last resend sends PUT CANCEL; the owner's receipt of fragment 0 arrives half an interval later and is taken. The CANCEL leaves again at each of the three intervals behind the give-up, where a receipt that moved the CANCEL's retry time would shift them by half an interval, and the upload ends `Unknown` one ladder behind the give-up.
#[test]
fn a_receipt_that_crosses_a_give_up_s_cancel_leaves_its_ladder() {
    run(8, 2, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "fragment 0 is sent");
        for retry in 0..=ATTEMPTS {
            run.retry(retry);
        }
        let give_up = ATTEMPTS + 1;
        assert_eq!(run.retry(give_up), (vec![Kind::PutCancel], None, 0));
        let crossing_us = RETRY_AT_US + give_up * RETRY_US + RETRY_US / 2;
        assert!(run.takes_receipt(1, crossing_us), "fragment 0 was sent");
        assert_eq!(
            (
                UploadCore::sends(run.requests, run.id),
                run.core.wake(run.requests)
            ),
            (
                Some(1),
                (false, Some(RETRY_AT_US + (give_up + 1) * RETRY_US))
            ),
            "the CANCEL's count of sends, and no frame due ahead of its next retry"
        );
        let ladder: Vec<_> = (1..=ATTEMPTS + 1)
            .map(|behind| run.retry(give_up + behind))
            .collect();
        let mut expected = vec![(vec![Kind::PutCancel], None, 0); ATTEMPTS as usize];
        expected.push((vec![], Some(UploadOutcome::Unknown), 0));
        assert_eq!(ladder, expected);
    });
}

/// An upload that waits has no fragment due, and a later receipt marks what it names. Both fragments of the upload are sent and held. Each retry marks the PREPARE and both fragments due, and the case's polls take the PREPARE alone, as a send batch with room for one frame does, so the fragments are still due at the retry that finds the resends spent. There the upload waits: the core names no frame due and its deadline as its next time, a send with room for DATA takes nothing, and both slots stay held. A receipt at base 0 whose mask names fragment 1 as received then makes fragment 0 due, and the next send takes that fragment alone.
#[test]
fn an_upload_that_waits_has_no_fragment_due() {
    run(8, 2, |run| {
        run.supply(0);
        run.supply(1);
        assert_eq!(run.send().len(), 2, "both fragments are sent");
        for retry in 0..=ATTEMPTS {
            assert_eq!(run.retry(retry), (vec![Kind::PutPrepare], None, 2));
        }
        assert_eq!(
            run.retry(ATTEMPTS + 1),
            (vec![], None, 2),
            "the upload waits behind its spent resends"
        );
        assert_eq!(
            run.core.wake(run.requests),
            (false, Some(DEADLINE_US)),
            "no frame is due, and the deadline is the core's next time"
        );
        assert!(run.send().is_empty(), "a send with room for DATA");
        let slots = run.core.slots().iter();
        assert_eq!(slots.filter(|slot| slot.piece().is_some()).count(), 2);
        let holed = reply(run.id, run.requests, Kind::PutAck, |ack| {
            (ack.index, ack.grant, ack.offset) = (0, 2, 1);
        });
        let late_us = RETRY_AT_US + (ATTEMPTS + 2) * RETRY_US;
        assert!(run.core.receive(run.requests, SESSION, &holed, late_us));
        let resent: Vec<u32> = run.send().iter().map(|sent| sent.0).collect();
        assert_eq!(resent, [0], "the hole at the base, and nothing else");
    });
}

/// An upload that waits takes a late receipt as any upload does. The receipt of its one fragment arrives at the retry that found its resends spent and gives back the fragment's slot, and the upload asks for its RESULT again one interval on.
#[test]
fn a_late_receipt_starts_the_resends_of_an_upload_that_waits_again() {
    run(8, 1, |run| {
        run.supply(0);
        assert_eq!(run.send().len(), 1, "the one fragment is sent");
        for retry in 0..=ATTEMPTS {
            run.retry(retry);
        }
        assert_eq!(
            run.retry(ATTEMPTS + 1),
            (vec![], None, 1),
            "premise: the upload waits behind its spent resends"
        );
        let spent_us = RETRY_AT_US + (ATTEMPTS + 1) * RETRY_US;
        assert!(run.takes_receipt(1, spent_us), "the one fragment was sent");
        assert_eq!(
            run.retry(ATTEMPTS + 2),
            (vec![Kind::PutPrepare], None, 0),
            "one interval behind the receipt"
        );
    });
}
