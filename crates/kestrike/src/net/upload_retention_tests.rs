//! Retention of an upload's source slots against the receipt base.
//!
//! A client source slot's retransmission retention ends only once the attempt's receipt base
//! passed the slot's fragment, the client reported the attempt's result, `Unknown` included, or the slot's tenure
//! was cancelled; a receipt mask bit alone preserves retention.
//!
//! In the net scene a client uploads three fragments. Every DATA 0 is dropped on the link toward the owner while
//! DATA 1 and 2 arrive, so the owner's PUT ACKs stay at base 0 and their mask names fragments above the base.
//! After every turn the scenario reads which fragments the client's source slots hold, by their bytes: all three,
//! the fragment at the base included, while no ACK carried a base above 0. Once the link stops dropping, the
//! upload publishes, the key reads back the exact bytes and no slot holds a fragment. The second test runs the
//! same upload with no drop.

use crate::sim::round::Actor;
use crate::storage::Crc32c;

use super::adapters::{FRAGMENT, drive, upload};
use super::frame::{Kind, parse};
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::{Scene, scene};
use super::upload::UploadOutcome;

const FRAGMENTS: usize = 3;

/// The fragments of `object` that client 0's source slots hold, in index order, read by their bytes.
fn held(scene: &Scene<'_, '_>, object: &[u8]) -> Vec<usize> {
    let mut held: Vec<usize> = scene.clients[0]
        .sources()
        .iter()
        .filter(|slot| slot.piece().is_some())
        .map(|slot| {
            let Some(index) = object
                .chunks(FRAGMENT)
                .position(|fragment| fragment == slot.bytes())
            else {
                panic!("premise: a held slot carries one of the object's fragments")
            };
            index
        })
        .collect();
    held.sort_unstable();
    held
}

/// Starts the upload of a three-fragment object under key 6 and supplies every fragment.
fn supplied(scene: &mut Scene<'_, '_>, seed: u64) -> (super::requests::RequestId, Vec<u8>) {
    let object = payload(FRAGMENTS * FRAGMENT, seed);
    let fragments: Vec<&[u8]> = object.chunks(FRAGMENT).collect();
    assert!(
        fragments[0] != fragments[1]
            && fragments[1] != fragments[2]
            && fragments[0] != fragments[2],
        "premise: the three fragments differ, so a slot's bytes name its fragment"
    );
    let id = upload(scene, 6, &object, 30_000_000);
    for (index, fragment) in fragments.iter().enumerate() {
        let taken = scene.clients[0].supply(id, index as u32, fragment);
        assert!(taken.is_ok(), "premise: fragment {index} is supplied");
    }
    assert_eq!(
        held(scene, &object),
        [0, 1, 2],
        "premise: each supplied fragment sits in a source slot"
    );
    (id, object)
}

/// With DATA 0 dropped toward the owner, every ACK stays at base 0 and names fragments above it in its mask.
/// The base passed no fragment, so all three slots stay held through every turn, the fragment at the base and
/// the fragments the mask names alike. When the drop ends, the upload publishes and every slot is free.
#[test]
fn a_slot_at_the_receipt_base_and_slots_the_mask_names_stay_held() {
    scene(&PRINCIPALS, |mut scene| {
        let (id, object) = supplied(&mut scene, 48);
        let crc = Crc32c::detect();
        // The highest base an ACK toward the client carried, and the first turn that sent one at base 0 with
        // a mask.
        let mut base = 0;
        let mut masked_at = None;
        for turn in 0..20 {
            // DATA 0 leaves the link toward the owner right after the client's poll sends it, and the
            // owner's ACKs are read right after the poll that sends them, so neither end can take them first.
            scene.turn_then(
                &mut [(Actor::Client(0), &mut |clients, nets, now| {
                    let _ = clients[0].poll(now);
                    nets[0].borrow_mut().retain(1, |bytes| {
                        parse(crc, bytes, false).ok().is_none_or(|frame| {
                            let header = frame.header();
                            !(header.kind == Kind::PutData && header.index == 0)
                        })
                    });
                })],
                &mut |_, nets| {
                    nets[0].borrow_mut().retain(0, |bytes| {
                        if let Ok(frame) = parse(crc, bytes, false) {
                            let header = frame.header();
                            if header.kind == Kind::PutAck {
                                base = base.max(header.index);
                                if header.index == 0 && header.offset != 0 {
                                    masked_at.get_or_insert(turn);
                                }
                            }
                        }
                        true
                    });
                },
            );
            assert_eq!(
                base, 0,
                "premise: turn {turn}: no ACK carries a base above 0"
            );
            assert_eq!(
                scene.clients[0].put_outcome(id),
                None,
                "premise: turn {turn}: the upload is undecided"
            );
            assert_eq!(
                held(&scene, &object),
                [0, 1, 2],
                "retention ends only once the receipt base passed the fragment: turn {turn}, base 0, \
                 a masked ACK first sent at turn {masked_at:?}"
            );
        }
        let Some(masked_at) = masked_at else {
            panic!(
                "premise: the owner acknowledged at base 0 with a mask naming fragments above it"
            )
        };
        assert!(
            masked_at + 2 < 20,
            "premise: the client polled after the masked ACK reached it (sent at turn {masked_at})"
        );

        drive(&mut scene, 60);
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(UploadOutcome::Published)
        );
        assert_eq!(
            held(&scene, &object),
            [0usize; 0],
            "the reported result ends every slot's retention"
        );
        assert!(scene.clients[0].retire(id));
        assert_eq!(scene.fetch(6), object);
    });
}

/// The same upload with nothing dropped: it publishes, the key reads back the exact bytes and no slot holds a
/// fragment, so the held slots above come from the base that stayed at 0.
#[test]
fn the_same_upload_with_no_drop_publishes_and_frees_every_slot() {
    scene(&PRINCIPALS, |mut scene| {
        let (id, object) = supplied(&mut scene, 48);
        drive(&mut scene, 80);
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(UploadOutcome::Published)
        );
        assert_eq!(held(&scene, &object), [0usize; 0]);
        assert!(scene.clients[0].retire(id));
        assert_eq!(scene.fetch(6), object);
    });
}
