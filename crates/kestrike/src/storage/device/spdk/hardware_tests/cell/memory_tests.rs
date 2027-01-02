super::binding::head_form! {
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::memory::{Far, Memory, Rings};
use crate::net::owner_tests::packet_arena;
use crate::net::{
    DatagramError, Datagrams, HEADER_LEN, HEADER_TAG_LEN, Outgoing, PacketPool, Payload, PeerId,
    Received,
};
use crate::storage::owner_fixture::arena;
use crate::storage::{IO_UNIT, PoolKind};

fn inline<'b>(peer: u16, header: &'b [u8], piece: &'b [u8]) -> Outgoing<'b, 'static> {
    Outgoing {
        peer: PeerId(peer),
        header,
        payload: [Payload::Inline(piece), Payload::EMPTY],
    }
}

#[test]
fn a_peer_waits_for_a_posted_buffer_and_hands_datagrams_over_in_any_order() {
    let packets = packet_arena(8, 16384);
    let pool = PacketPool::new(&packets, PoolKind::PacketReceive, 6).expect("a receive pool");
    let rings = Rings::new(4, 4);
    let mut owner = Memory::over(Arc::clone(&rings));
    let [_, mut port] = Far::over(rings).ports;
    let (mut into, mut meta) = ([const { None }; 4], [Received::default(); 4]);
    assert!(port.enter().expect("open rings").acquire().is_none());
    assert_eq!(owner.receive(&pool, &mut into, &mut meta), Ok(0));
    let mut inside = port.enter().expect("open rings");
    let mut first = inside.acquire().expect("the first of two buffers");
    let mut second = inside.acquire().expect("the second of two buffers");
    assert!(inside.acquire().is_none());
    assert!(inside.write(&mut first, 0, b"first"));
    let room = second.room();
    assert!(!inside.write(&mut second, room, b"x"));
    assert!(inside.write(&mut second, 3, b"ond") && inside.write(&mut second, 0, b"sec"));
    inside.hand(second, 6);
    inside.hand(first, 5);
    drop(inside);
    assert_eq!(owner.receive(&pool, &mut into, &mut meta), Ok(2));
    let taken: Vec<_> = into.iter().flatten().map(|lease| lease.bytes()).collect();
    assert_eq!(taken, [&b"second"[..], b"first"]);
    for (bytes, meta) in taken.iter().zip(&meta) {
        assert_eq!((meta.peer, meta.truncated), (Some(PeerId(1)), false));
        let body = bytes.as_ptr() as usize + HEADER_LEN + HEADER_TAG_LEN;
        assert!(body.is_multiple_of(IO_UNIT));
    }
    assert_eq!(owner.rx_drawn(), 2);
    assert!(port.enter().expect("open rings").acquire().is_some());
}

/// Ends the watcher's loop where a check of its case fails.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[test]
fn a_watched_datagram_leaves_at_its_instant_and_a_prompt_one_passes_it() {
    let packets = packet_arena(8, 16384);
    let pool = PacketPool::new(&packets, PoolKind::PacketReceive, 6).expect("a receive pool");
    let rings = Rings::new(4, 4);
    let mut owner = Memory::over(Arc::clone(&rings));
    let mut far = Far::over(rings);
    let watcher = far.watcher(4);
    let [mut port, _] = far.ports;
    let (now, over) = (AtomicU64::new(50), AtomicBool::new(false));
    let mut taken = || {
        let (mut into, mut meta) = ([const { None }; 4], [Received::default(); 4]);
        let count = owner
            .receive(&pool, &mut into, &mut meta)
            .expect("open rings");
        let leases = into.iter().flatten().take(count);
        leases
            .map(|lease| lease.bytes().to_vec())
            .collect::<Vec<_>>()
    };
    assert!(taken().is_empty());
    std::thread::scope(|scope| {
        let _over = Over(&over);
        let (clock, stopped) = (&now, &over);
        scope.spawn(move || {
            let clock = || Some(clock.load(Ordering::SeqCst));
            watcher.run(clock, || stopped.load(Ordering::SeqCst));
        });
        let mut waited = || {
            let until = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let bytes = taken();
                if !bytes.is_empty() || std::time::Instant::now() > until {
                    return bytes;
                }
                std::thread::yield_now();
            }
        };
        let mut inside = port.enter().expect("open rings");
        let mut timed = inside.acquire().expect("the first of two buffers");
        let mut prompt = inside.acquire().expect("the second of two buffers");
        assert!(inside.write(&mut timed, 0, b"stale") && inside.write(&mut prompt, 0, b"prompt"));
        let stands = timed.window(5);
        inside.hand_at(timed, b"timed", 100, &[3]);
        inside.hand(prompt, 6);
        drop(inside);
        assert_eq!(waited(), [b"prompt"]);
        assert_eq!((port.left(3), port.wrote(3)), (0, 0));
        // The watcher's clock reads 50 and the frame's instant is 100, so the buffer holds the bytes written before the frame was laid.
        assert_eq!(stands.bytes(), b"stale");
        now.store(100, Ordering::SeqCst);
        assert_eq!(waited(), [b"timed"]);
        assert_eq!((port.left(3), port.wrote(3)), (100, 100));
        port.unmark(3);
        assert_eq!((port.left(3), port.wrote(3)), (0, 0));
        let mut inside = port.enter().expect("open rings");
        let mut fragment = inside.acquire().expect("a buffer posted again");
        assert!(inside.write(&mut fragment, 0, b"dataand its body"));
        let stands = fragment.window(16);
        inside.hand_fragment_at(fragment, (b"head", 16), 200, 3);
        drop(inside);
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(stands.bytes(), b"dataand its body");
        assert_eq!(port.fragment_left(3), 0);
        now.store(200, Ordering::SeqCst);
        assert_eq!(waited(), [b"headand its body"]);
        let marks = (port.left(3), port.wrote(3), port.fragment_left(3));
        assert_eq!(marks, (0, 0, 200));
        port.unmark(3);
        assert_eq!(port.fragment_left(3), 0);
    });
}

#[test]
fn a_send_past_the_ring_is_kept_by_the_owner_and_a_read_piece_returns_at_the_next_reclaim() {
    let buffers = arena(1);
    let rings = Rings::new(2, 2);
    let mut owner = Memory::over(Arc::clone(&rings));
    let [mut port, _] = Far::over(rings).ports;
    let mut buffer = buffers.acquire(PoolKind::ReadResponse).expect("a buffer");
    buffer.bytes_mut()[..4].copy_from_slice(b"body");
    let source = buffer.source(0..4).expect("a range of the buffer");
    let three = [inline(0, b"three", b"")];
    let batch = [
        Outgoing {
            peer: PeerId(0),
            header: b"head",
            payload: [Payload::Inline(b"tag"), Payload::Retained(source)],
        },
        inline(0, b"two", b""),
        three[0],
    ];
    assert_eq!(owner.send(&batch), Ok(2));
    drop(buffer);
    let joined = |pieces: [&[u8]; 3]| pieces.concat();
    let mut take = || port.enter().expect("open rings").take(joined);
    owner.reclaim();
    assert!(buffers.acquire(PoolKind::ReadResponse).is_err());
    assert_eq!(take().as_deref(), Some(&b"headtagbody"[..]));
    assert!(buffers.acquire(PoolKind::ReadResponse).is_err());
    owner.reclaim();
    assert!(buffers.acquire(PoolKind::ReadResponse).is_ok());
    assert_eq!(owner.send(&three), Ok(1));
    assert_eq!(take().as_deref(), Some(&b"two"[..]));
    assert_eq!(take().as_deref(), Some(&b"three"[..]));
    assert_eq!(take(), None);
}

#[test]
fn a_stop_waits_for_the_port_inside_and_closes_it_to_the_next_call() {
    let packets = packet_arena(8, 16384);
    let pool = PacketPool::new(&packets, PoolKind::PacketReceive, 6).expect("a receive pool");
    let rings = Rings::new(4, 4);
    let mut owner = Memory::over(Arc::clone(&rings));
    let [mut port, _] = Far::over(Arc::clone(&rings)).ports;
    let (entered, left) = (AtomicBool::new(false), AtomicBool::new(false));
    let (mut into, mut meta) = ([const { None }; 1], [Received::default(); 1]);
    assert_eq!(owner.receive(&pool, &mut into, &mut meta), Ok(0));
    std::thread::scope(|scope| {
        let peer = scope.spawn(|| {
            let mut inside = port.enter().expect("open rings");
            let mut posted = inside.acquire().expect("a posted buffer");
            entered.store(true, Ordering::SeqCst);
            while !rings.closed() {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(20));
            assert!(inside.write(&mut posted, 0, b"late"));
            left.store(true, Ordering::SeqCst);
        });
        while !entered.load(Ordering::SeqCst) && !peer.is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(owner.stop(), Ok(()));
        assert!(left.load(Ordering::SeqCst));
    });
    assert_eq!(port.enter().map(drop), Err(DatagramError::Closed));
    assert_eq!(pool.report().free, 8);
}

/// The peer reads the count without pause, so a count raised inside a batch reaches it within 2,000 batches.
#[test]
fn a_batch_raises_the_count_of_sent_datagrams_once() {
    const BATCH: usize = 30;
    const BATCHES: u64 = 2_000;
    let rings = Rings::new(2, 64);
    let mut owner = Memory::over(Arc::clone(&rings));
    let [mut port, _] = Far::over(rings).ports;
    let batch = [inline(0, b"head", b"piece"); BATCH];
    let read = AtomicU64::new(0);
    std::thread::scope(|scope| {
        let peer = scope.spawn(|| {
            for batch in 1..=BATCHES {
                let before = (batch - 1) * BATCH as u64;
                let seen = loop {
                    match port.sent() {
                        sent if sent == before => std::hint::spin_loop(),
                        sent => break sent,
                    }
                };
                assert_eq!(seen, before + BATCH as u64, "a part of batch {batch}");
                for _ in 0..BATCH {
                    let taken = port.enter().expect("open rings").take(|_| ());
                    assert!(taken.is_some());
                }
                read.store(batch, Ordering::Release);
            }
        });
        for sent in 1..=BATCHES {
            assert_eq!(owner.send(&batch), Ok(BATCH));
            while read.load(Ordering::Acquire) < sent && !peer.is_finished() {
                std::hint::spin_loop();
            }
            owner.reclaim();
        }
    });
}
}
