//! The client drops two frames of its authenticated owner that its own sends rule out: a PUT ACK whose receipt index lies above the fragments it sent from fragment 0 upward without a gap, and a PUT RESULT that meets a prepared upload of one fragment or more.
//!
//! Every case opens a session with the test owner over a simulated link and brings one upload to `Prepared` under a body length of its own. The owner then sends sealed, canonical replies for the upload's request, key and serial under its prepared manifest. The session table and the shard route admit each one, so a reply the upload core refuses is the poll's one dropped datagram.
//!
//! - Each dropped frame leaves the upload's whole state as it was, so the caller's next supply and the owner's next conforming frame are taken.
//! - A PUT RESULT for a prepared upload of no fragment publishes with no READY.
//! - A fragment whose DATA frame led a failed transport call counts as sent: the send routine counts that frame as sent and lost, so the fragment stays counted and the owner's receipt of it is taken.

use super::*;

use super::super::client::PollReport;
use super::super::geometry::FRAGMENT_LEN;
use super::super::serve::manifest_header;
use super::super::upload::SupplyRefused;
use crate::storage::owner_fixture::{TestPlatform, arena};
use crate::storage::{BufferArena, PoolKind};

/// A client whose one upload stands in `Prepared` under an active session, with its test owner, the link between them and the send limits of the client's end.
struct Scene<'m> {
    client: Client<'m, Throttled<'m>>,
    owner: Owner,
    owner_end: LinkEnd<'m>,
    net: Rc<RefCell<Net<'m>>>,
    limits: Rc<Limits>,
    id: RequestId,
    /// The upload's manifest under the serial the owner's AUTHORITY named.
    prepared: Manifest,
    turn: u64,
}

impl<'m> Scene<'m> {
    /// An upload of a `body_len`-byte body with no metadata, prepared, over a client that holds four free source slots.
    fn prepared(
        pool: &'m PacketPool<'m>,
        releases: &'m Releases,
        shared: &'m BufferArena<TestPlatform>,
        body_len: u32,
    ) -> Self {
        let (client_end, mut owner_end, net) = network(64, 8400, 43, [Faults::default(); 2]);
        let (end, limits) = Throttled::new(client_end);
        let mut owner = Owner::new(vec![]);
        let memory = ClientMemory {
            receive: pool,
            releases,
            requests: RequestTable::new(8, 1, 8),
            sources: super::super::memory::sources(shared, 4, &mut EngineBudget::new(1 << 20))
                .unwrap(),
            routes: routes(),
        };
        let mut client = Client::initialize(
            CONFIG,
            memory,
            end,
            &keys(),
            1,
            &mut EngineBudget::new(1 << 24),
        )
        .unwrap();
        client.session(0);
        let turn = drive(
            &mut client,
            &mut owner,
            &mut owner_end,
            &net,
            0,
            1_000,
            active,
        );
        assert!(active(&mut client), "premise: the session is active");
        let id = client
            .put(KEY, CacheVersion(0), turn * 100, 1 << 40)
            .unwrap();
        let prepared = Manifest {
            allocation: PUT_SERIAL,
            metadata_len: 0,
            body_len,
        };
        let mut scene = Self {
            client,
            owner,
            owner_end,
            net,
            limits,
            id,
            prepared,
            turn,
        };
        // The first poll sends BEGIN; the poll behind the owner's AUTHORITY and the caller's prepare sends PREPARE.
        scene.poll();
        let wire = scene.client.put_wire(id).unwrap();
        let (authority, _) = put_frame(Kind::PutAuthority, &header(Kind::PutAuthority, wire, KEY));
        assert_eq!(scene.deliver(authority).dropped, 0, "premise: AUTHORITY");
        scene.client.prepare(id, 0, body_len, 60_000).unwrap();
        scene.poll();
        scene
    }

    /// Polls the client a turn later with nothing new in flight toward it.
    fn poll(&mut self) -> PollReport {
        self.turn += 1;
        self.net.borrow_mut().advance(self.turn);
        self.client.poll(self.turn * 100)
    }

    /// Seals `header` as the owner's next frame and polls the client a turn later, which receives it.
    fn deliver(&mut self, header: Header) -> PollReport {
        self.turn += 1;
        deliver(
            &mut self.client,
            &mut self.owner,
            &mut self.owner_end,
            &self.net,
            header,
            self.turn,
        )
    }

    /// The owner's `kind` reply for the upload under its prepared manifest, with the kind's own fields as `edit` sets them, received in a poll of its own.
    fn reply(&mut self, kind: Kind, edit: impl FnOnce(&mut Header)) -> PollReport {
        let wire = self.client.put_wire(self.id).unwrap();
        let mut reply = Header {
            status: 0,
            ..manifest_header(kind, wire, KEY, &self.prepared)
        };
        edit(&mut reply);
        self.deliver(reply)
    }

    /// The receipt of every fragment of a one-fragment upload.
    fn full_receipt(&mut self) -> PollReport {
        self.reply(Kind::PutAck, |reply| {
            reply.index = 1;
            reply.grant = 1;
        })
    }

    /// The upload's receipt base.
    fn base(&self) -> Option<u32> {
        self.client.put_receipt(self.id).map(|(_, base, _)| base)
    }

    fn supply(&mut self, bytes: &[u8]) -> Result<usize, SupplyRefused> {
        self.client.supply(self.id, 0, bytes)
    }
}

const FRAGMENT: usize = FRAGMENT_LEN as usize;

/// The owner receipts the one fragment of a ready upload that has a free source slot and was supplied nothing. No send of the client could have delivered that fragment, so the receipt is one dropped frame, the upload's whole state stays, its base at zero among it, and the caller's supply of fragment 0 is admitted.
#[test]
fn a_full_receipt_with_no_fragment_sent_is_dropped_and_fragment_zero_is_still_admitted() {
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let mut scene = Scene::prepared(&pool, &releases, &shared, FRAGMENT_LEN);
    let ready = scene.reply(Kind::PutReady, |reply| reply.grant = 1);
    assert_eq!(ready.dropped, 0, "premise: READY");
    let before = scene.client.upload_snapshot(scene.id);

    let receipt = scene.full_receipt();

    assert_eq!(
        (receipt.accepted, receipt.dropped),
        (0, 1),
        "the receipt is one dropped frame"
    );
    assert_eq!(
        scene.client.upload_snapshot(scene.id),
        before,
        "the refused receipt changed nothing of the upload"
    );
    assert_eq!(scene.base(), Some(0));
    assert_eq!(scene.supply(&object(FRAGMENT, 3)), Ok(FRAGMENT));
}

/// The owner sends the RESULT of a prepared upload of one byte, whose one fragment the client cannot have sent ahead of READY. The RESULT is one dropped frame, the upload's whole state stays with its outcome undecided, and the READY that follows still admits the fragment.
#[test]
fn a_result_for_a_prepared_one_byte_upload_is_dropped_and_a_later_ready_admits_its_fragment() {
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let mut scene = Scene::prepared(&pool, &releases, &shared, 1);
    let before = scene.client.upload_snapshot(scene.id);

    let result = scene.reply(Kind::PutResult, |_| {});

    assert_eq!(
        (result.accepted, result.dropped),
        (0, 1),
        "the RESULT is one dropped frame"
    );
    assert_eq!(
        scene.client.upload_snapshot(scene.id),
        before,
        "the refused RESULT changed nothing of the upload"
    );
    assert_eq!(scene.client.put_outcome(scene.id), None);
    let ready = scene.reply(Kind::PutReady, |reply| reply.grant = 1);
    assert_eq!(ready.dropped, 0, "the READY is taken");
    assert_eq!(scene.supply(&[0x5A]), Ok(1));
}

/// The control of the refused RESULT: an upload of no byte has no fragment to send, so the RESULT that matches it in `Prepared` is taken and publishes with no READY.
#[test]
fn a_result_for_a_prepared_upload_of_no_fragment_publishes_with_no_ready() {
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let mut scene = Scene::prepared(&pool, &releases, &shared, 0);

    let result = scene.reply(Kind::PutResult, |_| {});

    assert_eq!((result.accepted, result.dropped), (1, 0));
    assert_eq!(
        scene.client.put_outcome(scene.id),
        Some(UploadOutcome::Published)
    );
}

/// The transport fails the call that the upload's one DATA frame leads. The send routine counts that frame as sent and lost and returns it to the upload core in no report, so the fragment counts as sent, and the receipt an owner sends for it is taken.
#[test]
fn a_fragment_whose_frame_led_a_failed_transport_call_counts_as_sent() {
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let mut scene = Scene::prepared(&pool, &releases, &shared, FRAGMENT_LEN);
    let ready = scene.reply(Kind::PutReady, |reply| reply.grant = 1);
    assert_eq!(ready.dropped, 0, "premise: READY");
    assert_eq!(scene.supply(&object(FRAGMENT, 5)), Ok(FRAGMENT));
    scene.limits.fail_next.set(true);
    let lost = scene.poll();
    assert_eq!(
        (lost.sent, lost.failed, lost.blocked),
        (0, Some(Some(libc::EIO)), false),
        "premise: the transport failed the poll's one call"
    );
    assert_eq!(
        scene.limits.offered.borrow().last(),
        Some(&vec![HEADER_LEN + 16 + FRAGMENT]),
        "premise: the failed call carried the DATA frame alone"
    );

    let receipt = scene.full_receipt();

    assert_eq!((receipt.accepted, receipt.dropped), (1, 0));
    assert_eq!(scene.base(), Some(1));
}

/// A READY whose offset field names a first fragment 120 bytes short cuts the upload there. The upload of 16,384 bytes then has three fragments of 8,072, 8,192 and 120 bytes: the client refuses a whole 8,192-byte fragment 0, takes the 8,072-byte one, and its DATA frame carries the 120 in the high 16 bits of its offset field under the count 3.
#[test]
fn a_ready_that_names_a_short_first_fragment_cuts_the_upload_there() {
    const SHORT: usize = 120;
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let mut scene = Scene::prepared(&pool, &releases, &shared, 2 * FRAGMENT_LEN);
    let ready = scene.reply(Kind::PutReady, |reply| {
        reply.grant = 1;
        reply.offset = SHORT as u64;
        reply.count = 3;
    });
    assert_eq!(ready.dropped, 0, "the READY of the cut is taken");
    assert_eq!(
        scene.client.put_first(scene.id),
        Some((FRAGMENT - SHORT) as u32)
    );
    assert_eq!(
        scene.supply(&object(FRAGMENT, 7)),
        Err(SupplyRefused::Length),
        "a whole fragment is no fragment of this cut"
    );
    let first = object(FRAGMENT - SHORT, 7);
    assert_eq!(scene.supply(&first), Ok(FRAGMENT - SHORT));
    take_toward(&scene.net, 1);
    assert_eq!(scene.poll().sent, 1);
    let sent = take_toward(&scene.net, 1);
    let frame = parse(Crc32c::detect(), &sent[0], false).expect("a canonical PUT DATA frame");
    let header = frame.header();
    assert_eq!(
        (header.kind, header.index, header.count, header.datagram_len),
        (Kind::PutData, 0, 3, (FRAGMENT - SHORT) as u32)
    );
    assert_eq!(header.offset, (SHORT as u64) << 48, "the cut and offset 0");
    assert_eq!(frame.raw_body(), &first[..]);
}

/// Every source buffer holds `0xFF` in each byte before the client takes it. Under a READY that cuts an upload of 16,384 bytes 120 bytes short, the first fragment's datagram is 8,400 bytes: the header, the header tag, 120 zero bytes and the 8,072 bytes supplied. The second fragment's datagram carries its 8,192 bytes right behind the header tag. A client that sent its buffer's first 120 bytes as they stood would send `0xFF` there.
#[test]
fn the_first_fragment_of_a_cut_upload_carries_zeros_for_the_bytes_it_is_short() {
    const SHORT: usize = 120;
    let (pool, releases, shared) = (receive_pool(), releases(), arena(4));
    let acquired = || shared.acquire(PoolKind::ReadResponse).ok();
    let mut buffers: Vec<_> = std::iter::from_fn(acquired).collect();
    assert!(
        buffers.len() >= 4,
        "premise: the client's four source buffers"
    );
    for buffer in &mut buffers {
        buffer.bytes_mut().fill(0xFF);
    }
    drop(buffers);
    let again = shared.acquire(PoolKind::ReadResponse).unwrap();
    assert!(
        again.bytes().iter().all(|byte| *byte == 0xFF),
        "premise: a buffer comes back from the pool as it was left"
    );
    drop(again);
    let mut scene = Scene::prepared(&pool, &releases, &shared, 2 * FRAGMENT_LEN);
    let ready = scene.reply(Kind::PutReady, |reply| {
        reply.grant = 2;
        reply.offset = SHORT as u64;
        reply.count = 3;
    });
    assert_eq!(ready.dropped, 0, "premise: the READY of the cut");
    let (first, second) = (object(FRAGMENT - SHORT, 7), object(FRAGMENT, 8));
    assert_eq!(scene.supply(&first), Ok(FRAGMENT - SHORT));
    assert_eq!(scene.client.supply(scene.id, 1, &second), Ok(FRAGMENT));
    take_toward(&scene.net, 1);
    assert_eq!(scene.poll().sent, 2);
    let sent = take_toward(&scene.net, 1);
    assert_eq!(
        (sent[0].len(), sent[1].len()),
        (208 + SHORT + FRAGMENT - SHORT, 208 + FRAGMENT)
    );
    assert_eq!(sent[0][208..208 + SHORT], [0; SHORT], "the pad");
    assert_eq!(sent[0][208 + SHORT..], first[..]);
    assert_eq!(sent[1][208..], second[..]);
    for datagram in &sent {
        let frame = parse(Crc32c::detect(), datagram, false).expect("a canonical PUT DATA frame");
        assert!(frame.check_body(Crc32c::detect()).is_ok());
    }
}
