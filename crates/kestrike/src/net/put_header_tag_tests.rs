//! These tests cover owner admission of PUT DATA frames between header-tag and frame-tag verification.

use super::datagram::{HEADER_LEN, PeerId};
use super::frame::{AUTHENTICATED_LEN, BODY_CRC_AT, Direction, Kind, Status};
use super::frame_tests::reseal;
use super::geometry::FRAGMENT_LEN;
use super::owner::{DropReason, HELD_PLACES, HOLD_VERDICTS};
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::put_tests::{Scene, cancel, error, ready_upload, ready_upload_from, request, scene};
use crate::storage::WorkBudget;

const BODY_AT: usize = HEADER_LEN + 16;

struct Held;

fn hold() -> Held {
    HELD_PLACES.with(|held| *held.borrow_mut() = Some(Vec::new()));
    Held
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD_PLACES.with(|held| *held.borrow_mut() = None);
    }
}

fn held() -> usize {
    HELD_PLACES.with(|held| held.borrow().as_ref().map_or(0, Vec::len))
}

fn dropped(scene: &Scene<'_, '_>, reason: DropReason) -> u64 {
    scene.owner.report().dropped_by[reason as usize]
}

fn writes(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.volume_report().writes_submitted
}

/// The lane records `DropReason::Declined` for a changed serial or key before the owner claims a place.
#[test]
fn an_altered_header_byte_claims_no_place_and_causes_no_command() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 61);
        let (at, serial) = ready_upload(&mut scene, &object);
        let _held = hold();
        let before = writes(&scene);
        for byte in 0..HEADER_LEN {
            let (header, body) = scene.fragment(at, serial, &object, 0);
            let mut datagram = scene.sealed(1, &header, &body, |_| {});
            datagram[byte] ^= 0x04;
            if !(160..164).contains(&byte) {
                reseal(&mut datagram);
            }
            let declined = dropped(&scene, DropReason::Declined);
            scene.nets[1].borrow_mut().inject(1, &datagram);
            scene.turns(2);
            assert_eq!(held(), 0, "header byte {byte} claimed a place");
            assert_eq!(scene.replies(1), [], "header byte {byte}");
            assert_eq!(writes(&scene), before, "header byte {byte}");
            assert_eq!(scene.live(), 1, "header byte {byte}");
            let lane = (72..80).contains(&byte) || (128..160).contains(&byte);
            assert_eq!(
                dropped(&scene, DropReason::Declined) - declined,
                u64::from(lane),
                "header byte {byte}: the lane refuses a changed serial or key"
            );
        }
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(2);
        assert_eq!(held(), 1, "the unaltered frame claims its place");
    });
}

/// While the fragment is pending, a frame with an authentic header and a modified body can claim its slot. On tag failure, the owner increments `DropReason::Unauthenticated` by one and leaves the reply and write counts unchanged. The authentic frame can still fill the slot, and the owner publishes the completed upload.
#[test]
fn a_changed_body_under_a_true_header_is_refused_alone_while_its_fragment_waits() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT_LEN as usize, 62);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(4);
        let acked: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(acked, [Kind::PutAck], "premise: fragment 0 is acknowledged");
        let before = writes(&scene);
        let (header, body) = scene.fragment(at, serial, &object, 1);
        let sent = scene.sealed(1, &header, &body, |_| {});
        let mut changed = sent.clone();
        changed[BODY_AT + 77] ^= 1;
        let unauthenticated = dropped(&scene, DropReason::Unauthenticated);
        scene.nets[1].borrow_mut().inject(1, &changed);
        scene.turns(20);
        assert_eq!(scene.replies(1), [], "no ACK, no error and no RESULT");
        assert_eq!(
            dropped(&scene, DropReason::Unauthenticated) - unauthenticated,
            1
        );
        assert_eq!(writes(&scene), before, "no command for the changed body");
        assert_eq!(scene.live(), 1, "the upload goes on");
        assert!(!scene.visible(5), "nothing is published");
        scene.nets[1].borrow_mut().inject(1, &sent);
        let (header, body) = scene.fragment(at, serial, &object, 2);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(20);
        let replies = scene.replies(1);
        let kinds: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert!(!kinds.contains(&Kind::PutError), "{kinds:?}");
        assert_eq!(scene.fetch(5), object);
    });
}

/// An acknowledged fragment's datagram sent again with a changed body carries a sequence the replay window holds. The owner drops it at the session, ahead of any claim, and the upload publishes the bytes first sent.
#[test]
fn a_replayed_acknowledged_fragment_with_a_changed_body_changes_nothing() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 63);
        let (at, serial) = ready_upload(&mut scene, &object);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        let sent = scene.sealed(1, &header, &body, |_| {});
        scene.nets[1].borrow_mut().inject(1, &sent);
        scene.turns(4);
        let acked: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert_eq!(acked, [Kind::PutAck], "premise: fragment 0 is acknowledged");
        let mut replayed = sent.clone();
        replayed[BODY_AT + 9] ^= 0x80;
        let (session, before) = (dropped(&scene, DropReason::Session), writes(&scene));
        let _held = hold();
        scene.nets[1].borrow_mut().inject(1, &replayed);
        scene.turns(4);
        assert_eq!(dropped(&scene, DropReason::Session) - session, 1);
        assert_eq!(held(), 0, "the replay claims no place");
        assert_eq!(scene.replies(1), [], "and draws no reply");
        assert_eq!(writes(&scene), before);
        assert_eq!(scene.live(), 1);
        drop(_held);
        let (header, body) = scene.fragment(at, serial, &object, 1);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(20);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert_eq!(scene.fetch(5), object, "the bytes first sent");
    });
}

/// Claiming a fragment slot leaves the owner's reply and write counts unchanged. While the first frame's body check is pending, the owner authenticates the entire second frame for that slot, accepts it and acknowledges it once. The first frame's check then reports `Declined`. The owner acknowledges the next fragment once its body check succeeds.
#[test]
fn a_claimed_fragment_is_acknowledged_behind_its_body_s_check() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 64);
        let (at, serial) = ready_upload(&mut scene, &object);
        let held_checks = hold();
        let before = writes(&scene);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(4);
        assert_eq!(held(), 1, "the place is claimed");
        assert_eq!(scene.replies(1), [], "no ACK ahead of the check");
        assert_eq!(writes(&scene), before, "no command ahead of the check");
        let declined = dropped(&scene, DropReason::Declined);
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.turns(2);
        assert_eq!(held(), 1, "a second frame claims no place of its own");
        assert_eq!(dropped(&scene, DropReason::Declined) - declined, 0);
        let acks = |scene: &mut Scene<'_, '_>| -> Vec<_> {
            let replies = scene.replies(1);
            let acks = replies.iter().map(|reply| (reply.kind, reply.index));
            acks.collect()
        };
        assert_eq!(
            acks(&mut scene),
            [(Kind::PutAck, 1)],
            "the frame authenticated whole takes the place"
        );
        let now = scene.turn * 100;
        assert_eq!(
            scene.owner.settle_held(now),
            [Some(Err(DropReason::Declined))],
            "the first frame's check finds its place taken"
        );
        assert_eq!(scene.owner.settle_held(now), [], "one check a claim");
        let (header, body) = scene.fragment(at, serial, &object, 1);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(2);
        assert_eq!(held(), 1, "the next place is claimed");
        assert_eq!(acks(&mut scene), [], "no ACK ahead of the check");
        let now = scene.turn * 100;
        assert_eq!(scene.owner.settle_held(now), [Some(Ok(()))]);
        assert_eq!(scene.owner.settle_held(now), [], "one check a claim");
        drop(held_checks);
        scene.polls(2);
        assert_eq!(
            acks(&mut scene),
            [(Kind::PutAck, 2)],
            "the base moves behind the check"
        );
    });
}

/// An INVALIDATE of the upload's key lands between a fragment's claim and its body's check. The check passes, and the upload still ends `Contended` with no RESULT, as an INVALIDATE ends an upload whose fragments are all checked.
#[test]
fn an_invalidate_between_the_claim_and_the_check_still_ends_the_upload() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 65);
        let (at, serial) = ready_upload(&mut scene, &object);
        let held_checks = hold();
        for index in 0..2 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
        }
        scene.polls(2);
        assert_eq!(held(), 2, "both places are claimed");
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(5), 4, &mut budget).unwrap();
        let now = scene.turn * 100;
        scene.owner.settle_held(now);
        drop(held_checks);
        scene.turns(20);
        let replies = scene.replies(1);
        let errors: Vec<_> = replies.iter().filter_map(error).collect();
        assert_eq!(errors, [Status::Contended], "{replies:?}");
        assert!(replies.iter().all(|reply| reply.kind != Kind::PutResult));
        assert_eq!(scene.live(), 0);
        assert!(!scene.visible(5), "the INVALIDATE wins");
    });
}

/// A PUT CANCEL lands between a fragment's claim and its body's check. The upload ends, and the check that follows finds no place: no ACK, no RESULT and no write.
#[test]
fn a_cancel_between_the_claim_and_the_check_leaves_the_check_nothing() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT_LEN as usize, 66);
        let (at, serial) = ready_upload(&mut scene, &object);
        let held_checks = hold();
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(2);
        assert_eq!(held(), 1);
        let before = writes(&scene);
        let cancel = scene.frame(1, Kind::PutCancel, at, 5, super::put_tests::cancel(serial));
        scene.inject(1, &cancel);
        scene.turns(4);
        let now = scene.turn * 100;
        assert_eq!(
            scene.owner.settle_held(now),
            [Some(Err(DropReason::Declined))],
            "the place ended with its upload"
        );
        drop(held_checks);
        scene.turns(20);
        let replies = scene.replies(1);
        assert!(
            replies
                .iter()
                .all(|reply| !matches!(reply.kind, Kind::PutAck | Kind::PutResult)),
            "{replies:?}"
        );
        assert_eq!(writes(&scene), before);
        assert_eq!(scene.live(), 0);
        assert!(!scene.visible(5));
    });
}

/// A re-key asked between a fragment's claim and its body's check is refused `Busy`, since the upload is a live request. The keys stay, and the check passes under the key that sealed the frame.
#[test]
fn a_rekey_between_the_claim_and_the_check_is_refused_while_the_upload_lives() {
    use super::auth::KeyEntry;
    use super::owner::OwnerRekeyError;
    use super::session::RekeyError;
    const NEXT: [[u8; 32]; 2] = [[0x7A; 32], [0x7B; 32]];
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(FRAGMENT_LEN as usize, 67);
        let (at, serial) = ready_upload(&mut scene, &object);
        let held_checks = hold();
        let (header, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(1, &header, &body, |_| {});
        scene.polls(2);
        assert_eq!(held(), 1);
        let entries = [0, 1].map(|peer| KeyEntry {
            principal: PRINCIPALS[peer],
            key: &NEXT[peer],
        });
        let now = scene.turn * 100;
        let epoch = scene.owner.key_epoch();
        assert!(matches!(
            scene.owner.rekey(&entries, epoch + 1, now),
            Err(OwnerRekeyError::Rekey(RekeyError::Busy { .. }))
        ));
        assert_eq!(scene.owner.key_epoch(), epoch, "the keys stay");
        assert_eq!(scene.owner.settle_held(now), [Some(Ok(()))]);
        drop(held_checks);
        scene.turns(20);
        let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
        assert!(kinds.contains(&Kind::PutResult), "{kinds:?}");
        assert_eq!(scene.fetch(5), object);
    });
}

struct VerdictsHeld;

fn hold_verdicts() -> VerdictsHeld {
    HOLD_VERDICTS.set(true);
    VerdictsHeld
}

impl Drop for VerdictsHeld {
    fn drop(&mut self) {
        HOLD_VERDICTS.set(false);
    }
}

/// `restated` returns `datagram` with another body checksum in its header, under a header checksum, a frame tag and a header tag made over the changed header.
fn restated(scene: &Scene<'_, '_>, datagram: &[u8]) -> Vec<u8> {
    let mut bytes = datagram.to_vec();
    bytes[BODY_CRC_AT] ^= 0x40;
    reseal(&mut bytes);
    let ring = &scene.rings[1];
    let to_owner = (OWNER.endpoint, Direction::ClientToOwner);
    let mut head: [u8; HEADER_LEN] = bytes[..HEADER_LEN].try_into().unwrap();
    let body = &bytes[BODY_AT..];
    let mut digest = [0; 16];
    let input = ring
        .mac_input(PeerId(0), &head, [body, &[]], to_owner, &mut digest)
        .unwrap();
    let tag = ring.tag(PeerId(0), &input).unwrap();
    head[AUTHENTICATED_LEN..].copy_from_slice(&tag);
    ring.datagram(PeerId(0), to_owner, &head, body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Whole,
    Changed,
    Restated,
}

/// The owner's checker has eight places, the window's four for each of two uploads. Each ended upload here leaves four checks out: its four fragments are claimed with every verdict held, and a PUT CANCEL ends it. Behind two ended uploads no place is free, and the checker refuses the first fragment of the next upload, which the owner then checks in the hand-over. A whole frame is acknowledged while the eight verdicts are out, and the upload publishes its object. A frame with a changed body is counted `Unauthenticated` and refused alone: the genuine frame takes its place. A frame that states another body checksum under its own tags ends the upload `IntegrityError`. Behind one ended upload four places are free: the checker takes the frame, and no ACK comes ahead of its verdict. An owner that dropped a frame its checker refused would acknowledge none while a verdict is out.
#[test]
fn a_fragment_the_full_checker_refuses_is_checked_in_its_hand_over() {
    let rows = [
        (1, Sent::Whole),
        (2, Sent::Whole),
        (2, Sent::Changed),
        (2, Sent::Restated),
    ];
    for (ended, sent) in rows {
        scene(&PRINCIPALS, |mut scene| {
            let case = format!("{ended} uploads ended, {sent:?}");
            let held = hold_verdicts();
            for generation in 1..=ended {
                let object = payload(4 * FRAGMENT_LEN as usize, 70 + generation);
                let at = request(1, generation);
                let serial = ready_upload_from(&mut scene, 1, at, 5, &object);
                for index in 0..4 {
                    let (header, body) = scene.fragment_from(1, at, serial, 5, &object, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                    scene.turns(2);
                }
                let ends = scene.frame(1, Kind::PutCancel, at, 5, cancel(serial));
                scene.inject(1, &ends);
                scene.turns(4);
                let replies = scene.replies(1);
                let answers: Vec<_> = replies.iter().map(|reply| reply.kind).collect();
                assert_eq!(
                    (answers, replies.iter().find_map(error)),
                    (vec![Kind::PutError], Some(Status::Cancelled)),
                    "{case}: premise: no verdict came, and the cancel ends the upload"
                );
            }
            let object = payload(2 * FRAGMENT_LEN as usize, 75);
            let at = request(1, ended + 1);
            let serial = ready_upload_from(&mut scene, 1, at, 5, &object);
            let (header, body) = scene.fragment_from(1, at, serial, 5, &object, 0);
            let whole = scene.sealed(1, &header, &body, |_| {});
            let frame = match sent {
                Sent::Whole => whole.clone(),
                Sent::Changed => {
                    let mut changed = whole.clone();
                    changed[BODY_AT + 77] ^= 1;
                    changed
                }
                Sent::Restated => restated(&scene, &whole),
            };
            let unauthenticated = dropped(&scene, DropReason::Unauthenticated);
            scene.nets[1].borrow_mut().inject(1, &frame);
            scene.turns(4);
            let replies = scene.replies(1);
            let acks: Vec<_> = (replies.iter())
                .filter(|reply| reply.kind == Kind::PutAck)
                .map(|reply| reply.index)
                .collect();
            let errors: Vec<_> = replies.iter().filter_map(error).collect();
            let refused = dropped(&scene, DropReason::Unauthenticated) - unauthenticated;
            let expected = match (ended, sent) {
                (1, _) => (vec![], vec![], 0, 1),
                (_, Sent::Whole) => (vec![1], vec![], 0, 1),
                (_, Sent::Changed) => (vec![], vec![], 1, 1),
                (_, Sent::Restated) => (vec![], vec![Status::IntegrityError], 0, 0),
            };
            assert_eq!((acks, errors, refused, scene.live()), expected, "{case}");
            drop(held);
            if sent == Sent::Restated {
                assert!(!scene.visible(5), "{case}: nothing is published");
                return;
            }
            if sent == Sent::Changed {
                scene.nets[1].borrow_mut().inject(1, &whole);
            }
            let (header, body) = scene.fragment_from(1, at, serial, 5, &object, 1);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(20);
            let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
            assert!(kinds.contains(&Kind::PutResult), "{case}: {kinds:?}");
            assert_eq!(scene.fetch(5), object, "{case}");
        });
    }
}

/// Four fragments' verdicts come back in one turn, and the one at `place` is of a frame that fails its whole check. A run's first fragment is settled whole and those behind it against its header, so each place gives the counts of a lone verdict: a changed body and a sequence sent twice are refused alone, once each, and the genuine frame then publishes the upload; a body checksum restated under true tags ends the upload.
#[test]
fn a_frame_refused_inside_a_run_of_verdicts_counts_as_a_lone_one_does() {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Fails {
        Changed,
        Repeated,
        Restated,
    }
    for fails in [Fails::Changed, Fails::Repeated, Fails::Restated] {
        for place in 0..4 {
            scene(&PRINCIPALS, |mut scene| {
                let case = format!("{fails:?} at place {place}");
                let object = payload(4 * FRAGMENT_LEN as usize, 90 + place as u64);
                let (at, serial) = ready_upload(&mut scene, &object);
                let mut frames: Vec<_> = (0..4)
                    .map(|index| scene.fragment(at, serial, &object, index))
                    .collect();
                let whole = scene.sealed(1, &frames[place].0, &frames[place].1, |_| {});
                let twin = (place + 3) % 4;
                if fails == Fails::Repeated {
                    // The fragment settled first holds the sequence, so the later of the two is the repeated one.
                    frames[place].0.sequence = frames[twin].0.sequence;
                }
                let held = hold_verdicts();
                for (index, (header, body)) in frames.iter().enumerate() {
                    let mut datagram = scene.sealed(1, header, body, |_| {});
                    match fails {
                        Fails::Changed if index == place => datagram[BODY_AT + 77] ^= 1,
                        Fails::Restated if index == place => datagram = restated(&scene, &datagram),
                        _ => {}
                    }
                    scene.nets[1].borrow_mut().inject(1, &datagram);
                    scene.turns(2);
                }
                let counted = |scene: &Scene<'_, '_>| {
                    [
                        DropReason::Unauthenticated,
                        DropReason::Session,
                        DropReason::Body,
                    ]
                    .map(|reason| dropped(scene, reason))
                };
                let before = counted(&scene);
                assert_eq!(scene.live(), 1, "{case}: premise: every verdict is out");
                drop(held);
                scene.turns(6);
                let after = counted(&scene);
                let counts: [u64; 3] = std::array::from_fn(|at| after[at] - before[at]);
                let errors: Vec<_> = scene.replies(1).iter().filter_map(error).collect();
                let expected = match fails {
                    Fails::Changed => ([1, 0, 0], vec![]),
                    Fails::Repeated => ([0, 1, 0], vec![]),
                    Fails::Restated => ([0, 0, 1], vec![Status::IntegrityError]),
                };
                assert_eq!((counts, errors), expected, "{case}");
                if fails == Fails::Restated {
                    scene.turns(20);
                    assert!(!scene.visible(5), "{case}: nothing is published");
                    return;
                }
                assert!(!scene.visible(5), "{case}: a fragment is missing");
                let missing = match (fails, place) {
                    // Fragment 3 comes back behind fragment 0, which then holds the sequence.
                    (Fails::Repeated, 0) => scene.sealed(1, &frames[3].0, &frames[3].1, |bytes| {
                        bytes[64..72].copy_from_slice(&whole[64..72]);
                        reseal(bytes);
                    }),
                    _ => whole,
                };
                scene.nets[1].borrow_mut().inject(1, &missing);
                scene.turns(20);
                let kinds: Vec<_> = scene.replies(1).iter().map(|reply| reply.kind).collect();
                assert!(kinds.contains(&Kind::PutResult), "{case}: {kinds:?}");
                assert_eq!(scene.fetch(5), object, "{case}");
            });
        }
    }
}
