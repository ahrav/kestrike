//! A core holds one checksum row and one digest row for each backing buffer a request may hold: `BUFFERS_PER_READ` plus the read commands its volume reads ahead.

use crate::net::datagram::{FRAME_OVERHEAD, HEADER_LEN};
use crate::net::frame::DATA_DIGEST_LEN;
use crate::net::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN};
use crate::net::owner_tests::{OWNER, TestOwner};
use crate::net::pace::{Pacer, Shaper};
use crate::net::requests::{RequestId, RequestTable};
use crate::net::serve_tests::{CONFIG, Core, get, payload, session};
use crate::net::served::Request;
use crate::storage::owner_fixture::{Device, arena, storage_reading_ahead_by};
use crate::storage::{EngineBudget, MAX_READ_AHEAD};

use super::rings_tests::{BATCH, Chunk, SLOTS, WINDOWS, built};
use super::{GetOutcome, Manifest, ServeConfig, ServeCore};

/// Each row holds one checksum per window and a 64-bit validity mask. When `windows < 64`, the mask covers all `windows + 1` fragments a chunk can touch, so the row also holds one digest and one body checksum per fragment. Each row holds one count byte for its body checksums.
fn row_bytes(windows: usize) -> usize {
    let fragments = if windows < 64 { windows + 1 } else { 0 };
    let fragment = DATA_DIGEST_LEN + size_of::<u32>();
    windows * size_of::<u32>() + fragments * fragment + size_of::<u64>() + size_of::<u8>()
}

/// A request at depth `ahead` holds at most `BUFFERS_PER_READ + ahead` buffers, and each takes one row.
fn rows(ahead: u8) -> usize {
    BUFFERS_PER_READ as usize + usize::from(ahead)
}

#[test]
fn a_core_holds_and_charges_a_row_for_each_buffer_its_depth_allows() {
    let (_, shallow) = built(0);
    for ahead in 0..=MAX_READ_AHEAD {
        let (core, charged) = built(ahead);
        let held = SLOTS as usize * rows(ahead);
        assert_eq!(
            (
                core.serve.window_crcs.len(),
                core.serve.digests.len(),
                core.serve.digest_valid.len(),
                core.serve.body_crcs.len(),
                core.serve.body_crcs_held.len(),
            ),
            (
                held * WINDOWS,
                held * (WINDOWS + 1),
                held,
                held * (WINDOWS + 1),
                held
            ),
            "{ahead} ahead: checksum entries, digest entries, validity words, body checksums and their counts"
        );
        assert_eq!(
            Some(charged),
            ServeCore::charge(&CONFIG, 2, SLOTS, BATCH, WINDOWS as u32, ahead),
            "{ahead} ahead: construction charges the named bytes"
        );
        assert_eq!(
            charged - shallow,
            SLOTS as usize * usize::from(ahead) * row_bytes(WINDOWS),
            "{ahead} ahead: one row for each slot and command ahead"
        );
    }
}

fn filled(core: &mut Core<Chunk>, slot: u16, mark: u32) -> RequestId {
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: 16 * FRAGMENT_LEN,
    };
    let GetOutcome::Read { id, .. } = core.get(session(64), &get(slot, 1, 64), 0) else {
        panic!("premise: the GET starts a read");
    };
    core.read_started(id);
    let (mut outstanding, mut next) = (1, 0);
    loop {
        while core.wants_grant(id) {
            core.granted(id);
            outstanding += 1;
        }
        if outstanding == 0 {
            return id;
        }
        let start = u64::from(next) * u64::from(FRAGMENT_LEN);
        let bytes: Chunk = payload(FRAGMENT_LEN as usize).into();
        assert!(
            core.chunk(
                id,
                manifest,
                start..start + u64::from(FRAGMENT_LEN),
                bytes,
                &[mark + next],
                0
            ),
            "premise: the core takes chunk {next}"
        );
        outstanding -= 1;
        next += 1;
    }
}

#[test]
fn a_request_that_fills_its_buffers_keeps_each_chunk_in_a_row_of_its_own() {
    for ahead in [0, 3, MAX_READ_AHEAD] {
        let (mut core, _) = built(ahead);
        let marks = [0xA5A5_0000u32, 0x5A5A_0000];
        let ids = [
            filled(&mut core, 0, marks[0]),
            filled(&mut core, 1, marks[1]),
        ];
        assert_ne!(
            ids[0].slot(),
            ids[1].slot(),
            "premise: the requests hold different table slots"
        );
        let block = rows(ahead) * WINDOWS;
        for (id, mark) in ids.into_iter().zip(marks) {
            assert_eq!(
                core.retained(id),
                rows(ahead),
                "{ahead} ahead: the request holds every buffer its depth allows"
            );
            let table = &core.serve.window_crcs[usize::from(id.slot()) * block..][..block];
            let mut firsts: Vec<u32> = table.chunks(WINDOWS).map(|row| row[0]).collect();
            firsts.sort_unstable();
            let chunks: Vec<u32> = (0..rows(ahead) as u32).map(|n| mark + n).collect();
            assert_eq!(
                firsts, chunks,
                "{ahead} ahead: each chunk's checksum in a row of the request"
            );
        }
    }
}

fn owner_serve_charge(ahead: u8) -> (usize, usize, usize) {
    let storage = storage_reading_ahead_by(8, ahead);
    let buffers = arena(OWNER.request_slots * (BUFFERS_PER_READ + u32::from(ahead)));
    let Device { volume, .. } = Device::new(&storage, &buffers);
    let shape = volume.read_shape();
    assert_eq!(
        shape.read_ahead, ahead,
        "premise: the volume reads {ahead} ahead"
    );
    let charges = TestOwner::charges(&OWNER, &volume, 1).expect("the charges fit a usize");
    (
        charges.serve,
        OWNER.request_slots as usize,
        shape.read_windows as usize,
    )
}

#[test]
fn an_owners_serve_charge_adds_a_row_per_slot_for_each_command_its_volume_reads_ahead() {
    let (shallow, slots, windows) = owner_serve_charge(0);
    for ahead in [1, MAX_READ_AHEAD] {
        let (charge, same_slots, same_windows) = owner_serve_charge(ahead);
        assert_eq!(
            (same_slots, same_windows),
            (slots, windows),
            "premise: the volumes differ in read-ahead alone"
        );
        assert_eq!(
            charge.checked_sub(shallow),
            Some(slots * usize::from(ahead) * row_bytes(windows)),
            "{ahead} ahead over {slots} slots and {windows} windows"
        );
    }
}

/// A body's run spends what its frames would one by one: a token of its peer and, of the egress, its bytes for each frame that leaves, none for one that a prefix leaves out, and it stops at the frame whose token or bytes are not there. The expected buckets are fresh ones charged frame by frame.
#[test]
fn a_run_charges_the_pacer_and_the_shaper_for_the_frames_that_leave_and_stops_at_the_refused_one() {
    const COUNT: u32 = 20;
    let now = Shaper::CONTROL_US;
    let body = COUNT * FRAGMENT_LEN - 100;
    let manifest = Manifest {
        allocation: 7,
        metadata_len: 0,
        body_len: body,
    };
    for shaped in [false, true] {
        for tokens in 1..=u64::from(COUNT) + 1 {
            for sent in [0, 1, 7, 8, 9, 13, usize::MAX] {
                let config = ServeConfig {
                    burst: tokens,
                    ..CONFIG
                };
                let table = RequestTable::<Request<Chunk>>::new(SLOTS, 2, 2);
                let mut budget = EngineBudget::new(1 << 20);
                let mut core = Core::new(config, table, 2, BATCH, now, 32, &mut budget).unwrap();
                let mut shaper = Shaper::new(now);
                if shaped {
                    // The count of a second step rises, which shapes the core at the floor under a full bucket.
                    for (step, exceeded) in [(now, 0), (now, 1)] {
                        core.control(step, Some(exceeded));
                        shaper.control(step, Some(exceeded));
                    }
                }
                let mut pacer = Pacer::new(config.rate_per_sec, tokens, now);
                let GetOutcome::Read { id, .. } = core.get(session(64), &get(1, 1, 64), now) else {
                    panic!("premise: the GET starts a read");
                };
                core.read_started(id);
                let bytes: Chunk = payload(body as usize).into();
                assert!(core.chunk(id, manifest, 0..u64::from(body), bytes, &[], now));
                let wire = |index: u32| {
                    let len = (body - index * FRAGMENT_LEN).min(FRAGMENT_LEN);
                    (FRAME_OVERHEAD + HEADER_LEN) as u64 + u64::from(len)
                };
                let mut staged = 0;
                let taken = core.poll(now, BATCH as usize, |frames| {
                    staged = frames.count();
                    staged.min(sent)
                });
                let admitted = (0..COUNT).take_while(|index| {
                    let admitted = pacer.ready(now) && shaper.take(now, wire(*index));
                    if admitted {
                        pacer.spend();
                    }
                    admitted
                });
                let admitted = admitted.count();
                let case = format!("shaped {shaped}, {tokens} tokens, {sent} sent");
                assert_eq!((staged, taken), (admitted, admitted.min(sent)), "{case}");
                assert_eq!(
                    admitted < COUNT as usize,
                    shaped || tokens < u64::from(COUNT),
                    "{case}"
                );
                for index in taken..admitted {
                    pacer.refund();
                    shaper.refund(wire(index as u32));
                }
                assert_eq!(core.serve.pacers[0], pacer, "{case}");
                assert_eq!(core.serve.shaper, shaper, "{case}");
                core.check_indexes();
                // A bucket full again admits the rest from the first fragment that did not leave.
                let later = now + Shaper::CONTROL_US;
                let mut next = None;
                core.poll(later, BATCH as usize, |frames| {
                    next = frames.next().map(|frame| frame.header.index);
                    0
                });
                assert_eq!(
                    next,
                    (taken < COUNT as usize).then_some(taken as u32),
                    "{case}"
                );
            }
        }
    }
}
