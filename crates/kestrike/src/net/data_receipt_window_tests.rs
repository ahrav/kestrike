//! A request's window holds at most `window` fragments, received or handed out and not
//! yet released; a fragment is accepted only when its index lies at or above the receipt base and below the
//! cumulative grant, so the grant counts every slot the request can fill.
//!
//! Each test drives one GET of a `FetchCore` with DATA frames it builds, encodes
//! and parses itself, so each frame is one the codec admits, of an object with more fragments than the grant.
//! The owner in these tests sends what a production owner never does: a fragment at or above the cumulative
//! grant. Such a fragment is refused by `wants`, counted in `report().dropped`, never handed out by `take`,
//! and takes no data box of the pool, also when the window entry it maps to is empty because the application
//! took that entry's fragment and still holds its lease. After the application drops one lease and a `poll`
//! folds the release, the ACK carries a grant one higher and the fragment at the old grant is accepted. A
//! duplicate, a replay and a fragment below the base leave the grant of the next ACK unchanged.
//!
//! Each test reads the request through what the core shows: `wants`, `report`, `take`, the pool's count of data
//! boxes, and the base (`index`) and cumulative grant (`grant`) of the ACKs `poll` sends. The last test runs
//! whole transfers at four window widths against a model of the base and the grant; it is also the control
//! without the fault, since every fragment below the grant is accepted and the transfer ends `Complete`.

use crate::storage::{Crc32c, EngineBudget};

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{FetchConfig, FragmentLease, GAP_WAIT_US, Outcome, Releases};
use super::fetch_tests::{Fetcher, lease_of};
use super::frame::{Header, Kind, encode, parse};
use super::geometry::FRAGMENT_LEN;
use super::packet::{PacketPool, test_pool};
use super::requests::{RequestId, RequestTable};
use super::session::{Admitted, Caps};

/// The session's epoch, which every frame of the request carries.
const EPOCH: u64 = 3;

/// The byte that fills fragment `index`, different for neighbours and for fragments one window apart.
fn fill(index: u32) -> u8 {
    0x40 + index as u8
}

/// What one offered DATA frame did: whether `wants` took it, and how far `report().dropped` rose.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    wanted: bool,
    dropped: u64,
}

/// A fragment the core holds: `wants` took it and the drop count stands.
const HELD: Offer = Offer {
    wanted: true,
    dropped: 0,
};

/// A fragment the core refused: `wants` returned `None` and the drop count rose by one.
const DROPPED: Offer = Offer {
    wanted: false,
    dropped: 1,
};

/// One GET of an object of `count` whole fragments, started, under a window of `window` fragments.
struct World {
    client: Fetcher<'static>,
    pool: &'static PacketPool<'static>,
    crc: Crc32c,
    session: Admitted,
    id: RequestId,
    hit: Header,
    count: u32,
}

impl World {
    fn new(window: u32, count: u32) -> Self {
        assert!(
            count > window,
            "premise: the object has more fragments than the initial grant"
        );
        let crc = Crc32c::detect();
        let mut budget = EngineBudget::new(1 << 24);
        // Twice the window of data boxes and a control reserve: no fragment is refused for want of a box, so a
        // refusal in these tests is the window's.
        let pool: &'static PacketPool<'static> =
            Box::leak(Box::new(test_pool(2 * window + 8, 4).unwrap()));
        let releases: &'static Releases =
            Box::leak(Box::new(Releases::new(4, &mut budget).unwrap()));
        let config = FetchConfig {
            retry_us: 3_000,
            attempts: 50,
            window,
            boxes: 2 * window,
        };
        let mut client =
            Fetcher::new(config, RequestTable::new(4, 1, 4), releases, &mut budget).unwrap();
        let session = Admitted {
            peer: PeerId(0),
            epoch: EPOCH,
            caps: Caps { slots: 8, window },
        };
        let id = client
            .fetch(session, [7; 32], 0, 1 << 24, 0, 1_000_000)
            .expect("premise: the first request of an empty table starts");
        let mut get = None;
        client.poll(0, 4, |ask| {
            get = Some(ask.header);
            true
        });
        let get = get.expect("premise: a new request sends its GET");
        assert_eq!(get.kind, Kind::Get, "premise: the first frame is the GET");
        assert_eq!(
            get.grant, window,
            "premise: the GET carries the initial grant"
        );
        let hit = Header {
            kind: Kind::Data,
            allocation: 9,
            total: u64::from(count) * u64::from(FRAGMENT_LEN),
            metadata_len: 0,
            body_len: count * FRAGMENT_LEN,
            count,
            grant: 0,
            remaining_ms: 0,
            ..get
        };
        Self {
            client,
            pool,
            crc,
            session,
            id,
            hit,
            count,
        }
    }

    /// Encodes `header` over `body` as the owner's datagram and returns the bytes with the header `parse` admits.
    fn frame(&self, mut header: Header, body: &[u8]) -> (Vec<u8>, Header) {
        header.principal = 1;
        header.key_epoch = 1;
        header.owner_nonce = [0x0A; 16];
        header.client_nonce = [0x0C; 16];
        header.epoch = EPOCH;
        header.sequence = 1;
        header.datagram_len = body.len() as u32;
        let mut bytes = vec![0u8; HEADER_LEN];
        encode(
            self.crc,
            &header,
            [body, &[]],
            (&mut bytes[..]).try_into().unwrap(),
        )
        .expect("premise: the frame is canonical");
        bytes.extend_from_slice(body);
        let admitted = parse(self.crc, &bytes, false)
            .expect("premise: the codec admits the frame")
            .header();
        (bytes, admitted)
    }

    /// The header of [`frame`](Self::frame) alone.
    fn admitted(&self, header: Header, body: &[u8]) -> Header {
        self.frame(header, body).1
    }

    /// Offers DATA fragment `index` of the started manifest, full of [`fill`]`(index)`, as the client does: asked of `wants`, then given to `data`.
    fn offer(&mut self, index: u32) -> Offer {
        assert!(
            index < self.count,
            "premise: the fragment lies below the manifest's count"
        );
        let body = vec![fill(index); FRAGMENT_LEN as usize];
        let header = Header {
            kind: Kind::Data,
            index,
            offset: u64::from(index) * u64::from(FRAGMENT_LEN),
            ..self.hit
        };
        let (bytes, header) = self.frame(header, &body);
        assert_eq!(
            (header.kind, header.index),
            (Kind::Data, index),
            "premise: the admitted frame is DATA of the index"
        );
        let before = self.client.report().dropped;
        let wanted = self.client.wants(self.session, &header);
        let lease = lease_of(self.pool, &bytes);
        self.client.data(self.session, &header, lease, 0);
        Offer {
            wanted,
            dropped: self.client.report().dropped - before,
        }
    }

    /// The base and the cumulative grant of each ACK one `poll` sends; the request, whose manifest is bound, sends nothing else.
    fn acks(&mut self) -> Vec<(u32, u32)> {
        self.acks_at(0)
    }

    fn acks_at(&mut self, now_us: u64) -> Vec<(u32, u32)> {
        let mut acks = Vec::new();
        self.client.poll(now_us, 4, |ask| {
            assert_eq!(
                ask.header.kind,
                Kind::Ack,
                "a request whose manifest is bound sends ACKs"
            );
            acks.push((ask.header.index, ask.header.grant));
            true
        });
        acks
    }

    fn final_ack(&mut self) -> Vec<(u32, u32)> {
        assert_eq!(self.acks(), [], "the final ACK waits in the kept record");
        self.client.tick(GAP_WAIT_US);
        self.acks_at(GAP_WAIT_US)
    }

    /// The next fragment in order, checked to be fragment `index` with its own bytes.
    fn take(&mut self, index: u32) -> FragmentLease<'static> {
        let lease = self
            .client
            .take(self.id)
            .unwrap_or_else(|| panic!("fragment {index} is received and next in order"));
        assert_eq!(lease.index(), index, "fragments are handed out in order");
        assert!(
            lease.bytes().len() == FRAGMENT_LEN as usize
                && lease.bytes().iter().all(|&byte| byte == fill(index)),
            "fragment {index} is handed out with {} bytes, the first the fill of fragment {:?}",
            lease.bytes().len(),
            lease.bytes().first().map(|byte| byte.wrapping_sub(0x40))
        );
        lease
    }

    /// Data boxes of the pool the request's fragments hold, received or handed out and not yet released.
    fn boxes(&self) -> u32 {
        self.pool.report().data
    }
}

/// A fragment at the grant, and one above it, is dropped while the window is empty: it takes no entry, is never handed out and moves neither the base nor the grant. One dropped lease then admits exactly the fragment at the old grant.
#[test]
fn a_fragment_at_or_above_the_grant_is_dropped_until_a_release_raises_the_grant() {
    let mut world = World::new(2, 5);
    // The window is empty, so the entries fragments 2 and 3 map to (those of 0 and 1) are free.
    assert_eq!(world.offer(2), DROPPED, "fragment 2 lies at the grant of 2");
    assert_eq!(
        world.offer(3),
        DROPPED,
        "fragment 3 lies above the grant of 2"
    );
    assert!(
        world.client.take(world.id).is_none(),
        "a fragment at or above the grant is never handed out"
    );
    assert_eq!(world.boxes(), 0, "a dropped fragment holds no data box");
    assert_eq!(
        world.acks(),
        [],
        "a dropped fragment moves no base and no grant"
    );

    assert_eq!(world.offer(0), HELD);
    assert_eq!(world.offer(1), HELD);
    assert_eq!(
        world.acks(),
        [(2, 2)],
        "receipt moves the base, not the grant"
    );
    assert_eq!(world.offer(2), DROPPED, "the window is full");
    assert_eq!(world.boxes(), 2);

    let first = world.take(0);
    let second = world.take(1);
    assert!(world.client.take(world.id).is_none());
    assert_eq!(world.acks(), [], "taking a fragment is not a release");
    drop(first);
    assert_eq!(
        world.acks(),
        [(2, 3)],
        "one dropped lease adds one to the grant"
    );
    assert_eq!(world.offer(3), DROPPED, "fragment 3 lies at the grant of 3");
    assert_eq!(world.offer(2), HELD, "fragment 2 lies below the grant of 3");
    assert_eq!(world.acks(), [(3, 3)]);
    assert_eq!(world.boxes(), 2, "fragment 1's lease and fragment 2");
    let third = world.take(2);
    assert!(world.client.take(world.id).is_none());
    drop(second);
    drop(third);
    assert_eq!(world.acks(), [(3, 5)], "two dropped leases add two");
    assert_eq!(world.offer(4), HELD);
    assert_eq!(world.offer(3), HELD);
    assert_eq!(world.final_ack(), [(5, 5)]);
    drop(world.take(3));
    drop(world.take(4));
    assert_eq!(world.boxes(), 0);
}

/// A fragment at the grant is dropped also when its window entry is empty because the application took that entry's fragment and still holds the lease: the lease keeps its slot of the window until it is dropped.
#[test]
fn a_fragment_at_the_grant_is_dropped_while_a_held_lease_keeps_its_entry_empty() {
    let mut world = World::new(2, 5);
    assert_eq!(world.offer(0), HELD);
    assert_eq!(world.offer(1), HELD);
    assert_eq!(world.acks(), [(2, 2)]);
    // Fragment 0 leaves its entry, the one fragment 2 maps to; the application holds the lease.
    let first = world.take(0);
    assert_eq!(world.acks(), [], "taking a fragment is not a release");
    assert_eq!(
        world.offer(2),
        DROPPED,
        "fragment 2 lies at the grant of 2 while fragment 0's lease is held"
    );
    assert_eq!(
        world.boxes(),
        2,
        "the window of 2 holds fragment 0's lease and fragment 1, and no third fragment"
    );
    assert_eq!(
        world.acks(),
        [],
        "the dropped fragment moved no base and no grant"
    );
    let second = world.take(1);
    assert!(
        world.client.take(world.id).is_none(),
        "fragment 2 was dropped, so nothing follows fragment 1"
    );
    // The same with both entries empty under held leases, for the fragments one window above each.
    assert_eq!(world.offer(2), DROPPED);
    assert_eq!(world.offer(3), DROPPED);
    assert_eq!(world.boxes(), 2, "the two held leases fill the window");
    assert!(world.client.take(world.id).is_none());
    assert_eq!(world.acks(), []);

    drop(first);
    assert_eq!(
        world.acks(),
        [(2, 3)],
        "the release is folded by the next poll"
    );
    assert_eq!(world.offer(3), DROPPED, "fragment 3 lies at the grant of 3");
    assert_eq!(
        world.offer(2),
        HELD,
        "the fragment at the old grant is accepted"
    );
    assert_eq!(world.boxes(), 2);
    assert_eq!(world.acks(), [(3, 3)]);
    drop(world.take(2));
    drop(second);
}

/// A duplicate of a held fragment above the base is dropped and queues no ACK. A replay of a taken fragment and a fragment below the base are dropped, and the ACK each one queues carries the grant unchanged.
#[test]
fn a_duplicate_a_replay_and_a_fragment_below_the_base_leave_the_grant_unchanged() {
    let mut world = World::new(4, 9);
    assert_eq!(world.offer(1), HELD, "out of order, above the base");
    assert_eq!(
        world.offer(1),
        DROPPED,
        "a duplicate of the held fragment 1"
    );
    assert!(
        world.client.take(world.id).is_none(),
        "fragment 0 is still owed"
    );
    assert_eq!(world.acks(), [], "a duplicate above the base queues no ACK");
    assert_eq!(world.offer(0), HELD);
    assert_eq!(world.acks(), [(2, 4)]);
    for below in [0, 1, 0] {
        assert_eq!(
            world.offer(below),
            DROPPED,
            "fragment {below} lies below the base"
        );
        assert_eq!(
            world.acks(),
            [(2, 4)],
            "a resend below the base queues the ACK again, with the same grant"
        );
    }
    assert_eq!(world.offer(4), DROPPED, "fragment 4 lies at the grant of 4");
    assert_eq!(world.offer(2), HELD);
    assert_eq!(world.offer(3), HELD);
    assert_eq!(world.acks(), [(4, 4)]);
    let leases: Vec<_> = (0..4).map(|index| world.take(index)).collect();
    assert_eq!(world.acks(), [], "taking a fragment is not a release");
    for replay in 0..4 {
        assert_eq!(
            world.offer(replay),
            DROPPED,
            "a replay of fragment {replay} while four leases fill the window"
        );
    }
    assert_eq!(
        world.offer(4),
        DROPPED,
        "fragment 4 lies at the grant of 4 while four leases fill the window"
    );
    assert_eq!(
        world.boxes(),
        4,
        "the four held leases, and no replayed fragment"
    );
    assert!(world.client.take(world.id).is_none());
    assert_eq!(world.acks(), [(4, 4)], "replays add no grant");

    let mut leases = leases.into_iter();
    drop(leases.next());
    assert_eq!(world.acks(), [(4, 5)]);
    assert_eq!(world.offer(4), HELD, "the fragment at the old grant");
    assert_eq!(world.offer(4), DROPPED, "its replay, below the base now");
    assert_eq!(world.acks(), [(5, 5)]);
    assert_eq!(world.boxes(), 4);
    drop(leases);
    assert_eq!(
        world.acks(),
        [(5, 8)],
        "three more dropped leases add three"
    );
    drop(world.take(4));
}

/// Whole transfers at windows of 1, 2, 3 and 8 against a model of the base and the grant: before each fragment below the grant is delivered, every fragment from the grant to one window above it is offered and dropped; the grant every ACK carries is the initial window plus the leases dropped; a receipt waits only while that grant holds the last fragment and fewer than half the window stand unacknowledged; the pool never holds more than `window` data boxes; and each fragment is handed out once, in order, with its own bytes, to a `Complete` outcome.
#[test]
fn the_grant_is_the_window_plus_the_dropped_leases_through_a_whole_transfer() {
    for window in [1, 2, 3, 8] {
        let count = 3 * window + 2;
        let mut world = World::new(window, count);
        // The model: fragments below `base` are received, `grant` is the window plus the leases dropped.
        let (mut base, mut grant) = (0, window);
        // The base and the grant of the last ACK sent.
        let (mut acked, mut advertised) = (0, window);
        let mut held = std::collections::VecDeque::new();
        while base < count {
            for beyond in grant..(grant + window).min(count) {
                assert_eq!(
                    world.offer(beyond),
                    DROPPED,
                    "window {window}: fragment {beyond} lies at or above the grant of {grant}"
                );
            }
            assert!(
                world.boxes() <= window,
                "window {window}: at most {window} boxes"
            );
            assert_eq!(world.acks(), [], "window {window}: drops move nothing");
            if base < grant {
                assert_eq!(
                    world.offer(base),
                    HELD,
                    "window {window}: fragment {base} lies below the grant of {grant}"
                );
                held.push_back(world.take(base));
                base += 1;
                let receipt = if base == count {
                    world.final_ack()
                } else {
                    world.acks()
                };
                // An owner with credit for every fragment is told of half a window at a time.
                let waits =
                    advertised >= count && base < count && base - acked < (window / 2).max(1);
                let expected = if waits { vec![] } else { vec![(base, grant)] };
                assert_eq!(receipt, expected, "window {window}: receipt");
                if !waits {
                    (acked, advertised) = (base, grant);
                }
            } else {
                assert_eq!(
                    held.len() as u32,
                    window,
                    "window {window}: the grant is spent while {window} leases are held"
                );
                assert!(world.client.take(world.id).is_none());
                // The application releases its oldest lease, or all of them every third time.
                let releasing = if base % 3 == 0 { held.len() } else { 1 };
                held.drain(..releasing).for_each(drop);
                grant += releasing as u32;
                assert_eq!(
                    world.acks(),
                    [(base, grant)],
                    "window {window}: {releasing} dropped leases add {releasing} to the grant"
                );
                (acked, advertised) = (base, grant);
            }
            assert!(
                world.boxes() <= window,
                "window {window}: at most {window} boxes"
            );
        }
        assert_eq!(
            world.client.outcome(world.id),
            Some(Outcome::Complete),
            "window {window}: every fragment arrived below the grant"
        );
        drop(held);
        assert_eq!(
            world.boxes(),
            0,
            "window {window}: every lease returned its box"
        );
    }
}
