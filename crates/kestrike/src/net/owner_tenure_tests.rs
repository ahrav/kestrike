use super::*;
use crate::failover::identity::Exhid;
use crate::failover::records::{
    CreationSource, Layout, Lineage, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::serving::{Cause, Event, State, Token};
use crate::net::owner_tests::{ONE_REPLY_RING, PRINCIPALS, Whole};
use crate::net::owner_view::tenure_of;
use crate::net::ownership::{
    ActivatedEpoch, OwnershipBody, Shard, ShardGeneration, Tenure, Validity,
    VolumeState as WireState,
};
use crate::net::put_tests::{Scene, keep_answers, request, scene, scene_with};
use crate::storage::store::{Key as StoreKey, Read, sim::Shared};

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Owner<'_, 'a, '_, P, D, T> {
    pub(crate) fn put_peer_commands(&self, peer: PeerId) -> u32 {
        self.put.peer_commands(peer)
    }

    pub(crate) fn write_ends(&self) -> u64 {
        self.volume.write_ends()
    }

    pub(crate) fn read_count(&self) -> Option<crate::storage::ReadCount> {
        self.volume.read_count()
    }

    pub(crate) fn turn_rewrites_on(&mut self) {
        let mut budget = crate::storage::EngineBudget::unlimited();
        assert_eq!(self.volume.rewrite_in_place(true, &mut budget), Ok(true));
    }

    /// Reverses, in place, the order of the held INVALIDATEs on the coverage page of `key`, leaving every other held
    /// entry where it stands, and returns how many it reversed; 0 when no fencing is installed. The coverage keeps each
    /// entry as its hold merged it, so the next write of that page alone merges the page's entries in reversed order.
    pub(crate) fn reverse_held_on_page(&mut self, key: &[u8; 32]) -> usize {
        let Some(pages) = self.coverage.as_ref().map(|fencing| fencing.pages()) else {
            return 0;
        };
        self.held.reverse(page_of(key, pages))
    }
}

/// `tenure` two activated epochs higher, the next activation of its generation.
fn two_above(tenure: Tenure) -> Tenure {
    Tenure {
        epoch: ActivatedEpoch::new(tenure.epoch.get() + 2).unwrap(),
        ..tenure
    }
}

pub(crate) fn token(scene: &Scene<'_, '_>) -> Token {
    scene.owner.volume.serving_token().unwrap()
}

pub(crate) fn serve_at(scene: &mut Scene<'_, '_>, generation: u64, attempts: u32) {
    (scene.owner.volume).serve_tenure(crate::storage::session_at(generation, attempts));
    scene.owner.observe_authority(scene.turn * 100);
    scene.reopen(0);
}

fn inject_query(scene: &mut Scene<'_, '_>, kind: Kind, high: Option<Tenure>, authentic: bool) {
    inject_query_from(scene, 0, kind, high, authentic);
}

fn inject_query_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    kind: Kind,
    high: Option<Tenure>,
    authentic: bool,
) {
    let body = query_body(kind, token(scene).shard, high);
    let header = session_header(scene, peer, kind, body.len());
    inject_sealed_from(scene, peer, &header, &body, authentic);
}

/// The encoded body of a question of `kind` about `shard` that names `high` as the asker's highest tenure.
pub(crate) fn query_body(
    kind: Kind,
    shard: Shard,
    high: Option<Tenure>,
) -> [u8; OwnershipBody::FIXED_LEN] {
    let query = OwnershipBody {
        shard,
        volume: None,
        tenure: high,
        report_age_us: 0,
        responder: None,
        validity: Validity::new(0).unwrap(),
    };
    let mut body = [0; OwnershipBody::FIXED_LEN];
    query.encode(kind, &mut body).unwrap();
    body
}

/// The header uses `peer`'s session fields and records `len` as the body length in bytes.
pub(crate) fn session_header(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    kind: Kind,
    len: usize,
) -> Header {
    let base = scene.get(peer, 0, 0);
    Header {
        datagram_len: len as u32,
        principal: base.principal,
        key_epoch: base.key_epoch,
        owner_nonce: base.owner_nonce,
        client_nonce: base.client_nonce,
        sequence: base.sequence,
        epoch: base.epoch,
        ..super::super::serve::header(kind, 0, [0; 32])
    }
}

fn inject_sealed(scene: &mut Scene<'_, '_>, header: &Header, body: &[u8], authentic: bool) {
    inject_sealed_from(scene, 0, header, body, authentic);
}

fn inject_sealed_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    header: &Header,
    body: &[u8],
    authentic: bool,
) {
    let datagram = sealed(
        scene,
        peer,
        header,
        body,
        authentic,
        Direction::ClientToOwner,
    );
    scene.nets[peer].borrow_mut().inject(1, &datagram);
}

/// The datagram of `header` and `body` tagged under peer `peer`'s key for `direction`, its tag broken unless
/// `authentic`.
fn sealed(
    scene: &Scene<'_, '_>,
    peer: usize,
    header: &Header,
    body: &[u8],
    authentic: bool,
    direction: Direction,
) -> Vec<u8> {
    let mut encoded = [0; HEADER_LEN];
    encode(scene.owner.crc, header, [body, &[]], &mut encoded).unwrap();
    let mut digest = [0; 16];
    let input = scene.rings[peer]
        .mac_input(
            PeerId(0),
            &encoded,
            [body, &[]],
            (scene.owner.config.endpoint, direction),
            &mut digest,
        )
        .unwrap();
    let mut tag = scene.rings[peer].tag(PeerId(0), &input).unwrap();
    if !authentic {
        tag[0] ^= 1;
    }
    seal(&mut encoded, tag);
    scene.rings[peer].datagram(
        PeerId(0),
        (scene.owner.config.endpoint, direction),
        &encoded,
        body,
    )
}

fn controls(scene: &mut Scene<'_, '_>) -> Vec<Vec<u8>> {
    let mut replies = Vec::new();
    let crc = scene.owner.crc;
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        if parse(crc, bytes, false)
            .is_ok_and(|f| f.header().kind.is_ownership() || f.header().kind == Kind::Ready)
        {
            replies.push(bytes.to_vec());
            false
        } else {
            true
        }
    });
    replies
}

pub(crate) fn shard_at(token: Token, generation: u64, attempts: u32) -> ShardRecord {
    ShardRecord {
        shard: token.shard,
        generation: ShardGeneration::new(generation).unwrap(),
        attempts,
        ..crate::storage::store_tests::record()
    }
}

pub(crate) fn volume_record(name: &str, state: VolumeState) -> VolumeRecord {
    VolumeRecord {
        volume: VolumeId::new(name).unwrap(),
        state,
        source: CreationSource::Provisioned,
        lineage: Lineage::None,
        modification: None,
        layout: Layout {
            units: 64,
            slots: 3,
            slot_units: 2,
            entries: 41,
        },
        next: 0,
        forced: false,
        fence: 0,
        pairs: Vec::new(),
        events: Vec::new(),
        shard: None,
    }
}

pub(crate) fn observe(
    scene: &mut Scene<'_, '_>,
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
    exhid: Exhid,
) {
    let binding = shard.map(|record| (record.owner, exhid));
    observe_bound(scene, shard, volume, binding);
}

fn observe_bound(
    scene: &mut Scene<'_, '_>,
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
    binding: Option<(crate::failover::records::Host, Exhid)>,
) {
    let (shard_read, volume_read) = reads(shard, volume);
    scene.owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        binding,
        scene.turn * 100,
    );
}

fn reads(
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
) -> (Option<Read<ShardRecord>>, Option<Read<VolumeRecord>>) {
    let store = Shared::new();
    let mut client = crate::storage::store_tests::client(&store);
    let shard_read = shard.map(|record| client.create_shard(record).unwrap());
    let volume_read = volume.map(|record| {
        client
            .create(StoreKey::Volume(record.volume), record)
            .unwrap()
    });
    (shard_read, volume_read)
}

/// Direct observation updates the ownership view while preserving the authority's report.
fn observe_view(
    scene: &mut Scene<'_, '_>,
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
) -> Option<Cause> {
    let binding = shard.map(|record| (record.owner, token(scene).exhid));
    let (shard_read, volume_read) = reads(shard, volume);
    let now_us = scene.turn * 100;
    let owner = &mut scene.owner;
    owner.ownership_view.observe(
        owner.volume.tenure(),
        VolumeId::new("vol-0a").unwrap(),
        (shard_read.as_ref(), None),
        volume_read.as_ref(),
        binding,
        now_us,
    )
}

fn view_bits(scene: &Scene<'_, '_>) -> u8 {
    let token = token(scene);
    let owner = &scene.owner;
    let admitted = owner
        .volume
        .admit_authority(crate::failover::serving::Operation::Read, Some(token))
        .is_ok();
    owner
        .ownership_view
        .body(token, owner.volume.authority_report(), admitted)
        .validity
        .bits()
}

/// One observation in which the shard read names the own volume `vol-0a` active under the scene's tenure and the
/// own-volume read returns it Active.
pub(crate) fn install_view(scene: &mut Scene<'_, '_>) {
    let token = token(scene);
    install_view_at(scene, token);
}

fn install_view_at(scene: &mut Scene<'_, '_>, token: Token) {
    let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
    observe(
        scene,
        Some(record),
        Some(volume_record("vol-0a", VolumeState::Active)),
        token.exhid,
    );
}

/// A standalone owner observes, at `now_us`, the same shard and volume view that [`install_view_at`] supplies to a [`Scene`] under the owner's own serving token.
pub(crate) fn install_view_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    let token = owner.volume.serving_token().unwrap();
    let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
    let binding = (record.owner, token.exhid);
    let volume = volume_record("vol-0a", VolumeState::Active);
    let (shard_read, volume_read) = reads(Some(record), Some(volume));
    owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        Some(binding),
        now_us,
    );
}

pub(crate) fn install_retired_view_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    let token = owner.volume.serving_token().unwrap();
    let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
    let volume = volume_record("vol-0a", VolumeState::Retired);
    let (shard_read, volume_read) = reads(Some(record), Some(volume));
    owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        None,
        now_us,
    );
}

pub(crate) fn install_flipped_view_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    let token = owner.volume.serving_token().unwrap();
    let record = ShardRecord {
        owner: crate::failover::records::Host::new(99).unwrap(),
        active: VolumeId::new("vol-0b").unwrap(),
        spare: None,
        ..shard_at(token, token.generation.get() + 1, 0)
    };
    let volume = volume_record("vol-0a", VolumeState::Retired);
    let (shard_read, volume_read) = reads(Some(record), Some(volume));
    owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        None,
        now_us,
    );
}

pub(crate) fn install_returned_view_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    let token = owner.volume.serving_token().unwrap();
    let record = shard_at(token, token.generation.get(), token.epoch.get() / 2 + 2);
    let volume = volume_record("vol-0a", VolumeState::Active);
    let (shard_read, volume_read) = reads(Some(record), Some(volume));
    owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        None,
        now_us,
    );
}

pub(crate) fn install_deposed_view_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    let token = owner.volume.serving_token().unwrap();
    let record = ShardRecord {
        owner: crate::failover::records::Host::new(99).unwrap(),
        ..shard_at(token, token.generation.get(), token.epoch.get() / 2 + 1)
    };
    let volume = volume_record("vol-0a", VolumeState::Active);
    let (shard_read, volume_read) = reads(Some(record), Some(volume));
    owner.observe_shard_view(
        VolumeId::new("vol-0a").unwrap(),
        shard_read.as_ref(),
        None,
        volume_read.as_ref(),
        None,
        now_us,
    );
}

/// The owner clears every peer's active and pending sessions, then retires peer 0's requests at `now_us`.
pub(crate) fn drop_session_of<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now_us: u64,
) {
    owner.sessions.end_sessions();
    owner.retire_peer(PeerId(0), now_us, None);
}

/// What one Holder reply asserts: its validity bits, the volume it names with its state, and its tenure.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Holder {
    pub(crate) bits: u8,
    pub(crate) volume: Option<(String, WireState)>,
    pub(crate) tenure: Option<Tenure>,
}

fn holder(scene: &mut Scene<'_, '_>, queries: usize) -> Holder {
    scene.owner.sessions.end_sessions();
    for _ in 0..queries {
        inject_query(scene, Kind::WhoHolds, None, true);
    }
    scene.polls(1);
    scene.nets[0].borrow_mut().clear(1);
    scene.turns(2);
    let replies = controls(scene);
    assert_eq!(
        replies.len(),
        1,
        "one bootstrap-class answer per shard turn"
    );
    let frame = parse(scene.owner.crc, &replies[0], false).unwrap();
    assert_eq!(frame.header().kind, Kind::Holder);
    let body = OwnershipBody::decode(Kind::Holder, frame.raw_body()).unwrap();
    Holder {
        bits: body.validity.bits(),
        volume: body.volume.map(|v| (v.name.to_owned(), v.state)),
        tenure: body.tenure,
    }
}

fn withdrawn(scene: &Scene<'_, '_>) -> bool {
    scene.owner.authority_report().withdrawal.is_some()
}

fn pending<P: Platform, D: Disk, T>(owner: &Owner<'_, '_, '_, P, D, T>) -> u32 {
    for (at, slot) in owner.ownership.iter().enumerate() {
        assert_eq!(
            owner.ownership_queued[at / 64] >> (at % 64) & 1 == 1,
            slot.is_some(),
            "peer {at}'s queued bit matches its slot"
        );
    }
    let occupied = owner.ownership.iter().flatten().count() as u32;
    let bits: u32 = owner
        .ownership_queued
        .iter()
        .map(|word| word.count_ones())
        .sum();
    assert_eq!(bits, occupied, "bits past the last peer stay clear");
    assert_eq!(
        owner.ownership_waiting, occupied,
        "the waiting count equals the pending replies"
    );
    occupied
}

fn send_error(scene: &mut Scene<'_, '_>, token: Token, epoch: u64, request: u64) -> u64 {
    let owner = &mut scene.owner;
    let frame = Out {
        peer: PeerId(0),
        epoch,
        header: Header {
            status: Status::Missing as u16,
            ..super::super::serve::header(Kind::Error, request, [0; 32])
        },
        payload: [Payload::EMPTY, Payload::EMPTY],
        body_crc: 0,
        digest: None,
        resend: 0,
    };
    let sent = owner.report.sent;
    let mut sender = Sender {
        volume: &owner.volume,
        token: Some(token),
        crc: owner.crc,
        ring: &owner.ring,
        sessions: &mut owner.sessions,
        endpoint: owner.config.endpoint,
        transport: &mut owner.transport,
        headers: &mut owner.headers,
        exhausted: &mut owner.exhausted,
        report: &mut owner.report,
        denied: None,
    };
    sender.send(&mut Whole(std::iter::once(frame)));
    owner.report.sent - sent
}

fn ready_for(scene: &Scene<'_, '_>, tenure: Tenure) -> Bootstrap {
    let peer = PeerId(0);
    let active = scene.owner.sessions.active(peer).unwrap();
    let (owner_nonce, client_nonce) = scene.owner.sessions.nonces(peer).unwrap();
    Bootstrap {
        tenure: Some(tenure),
        peer,
        kind: Kind::Ready,
        owner_nonce,
        client_nonce,
        epoch: active.epoch,
        caps: active.caps,
        sequence: 1,
    }
}

#[test]
fn ready_and_frames_need_current_token() {
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let epoch = scene.owner.sessions.active(PeerId(0)).unwrap().epoch;
        assert_eq!(send_error(&mut scene, token, epoch, 1), 1);
        scene.owner.volume.serve_later_tenure();
        assert_eq!(
            send_error(&mut scene, token, epoch, 2),
            0,
            "the encoder requires the exact current token"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        let old = tenure_of(token(&scene));
        assert!(scene.owner.reply(ready_for(&scene, old)));
        scene.owner.volume.serve_later_tenure();
        let sent = scene.owner.report.sent;
        assert!(matches!(scene.owner.send_replies(0), ReplyRound::Left(..)));
        assert_eq!(scene.owner.report.sent, sent);
        assert_eq!(scene.owner.waiting, 0, "the READY slot is released");
        assert!(scene.owner.replies.iter().all(Option::is_none));
    });
    scene(&PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        let token = token(&scene);
        let ready = ready_for(&scene, tenure_of(token));
        assert!(scene.owner.reply(ready));
        assert!(matches!(scene.owner.send_replies(0), ReplyRound::Left(..)));
        scene.turns(2);
        let ready_bytes = controls(&mut scene);
        let frame = parse(scene.owner.crc, &ready_bytes[0], false).unwrap();
        assert_eq!(
            crate::net::ownership::ReadyBody::decode(frame.raw_body())
                .unwrap()
                .tenure,
            tenure_of(token)
        );
        assert!(scene.owner.reply(ready));
        (scene.owner.volume).authority_event(Event::Expire { now: 0 });
        let sent = scene.owner.report.sent;
        assert_eq!(scene.owner.send_replies(0), ReplyRound::Refused);
        assert_eq!(scene.owner.report.sent, sent);
        (scene.owner).authority_event(Event::Withdraw(Cause::Flipped), scene.turn * 100);
        assert!(scene.owner.sessions.active(peer).is_none());
        assert_eq!(scene.owner.waiting, 0);
    });
}

#[test]
fn the_owner_s_ready_holds_zero_in_both_words_of_the_fragments_ahead() {
    scene(&PRINCIPALS, |mut scene| {
        let ready = ready_for(&scene, tenure_of(token(&scene)));
        assert!(scene.owner.reply(ready));
        assert!(matches!(scene.owner.send_replies(0), ReplyRound::Left(..)));
        scene.turns(2);
        let sent = controls(&mut scene);
        assert_eq!(sent.len(), 1, "premise: the READY alone left");
        assert_eq!(
            (sent[0][10], &sent[0][14..16], &sent[0][122..124]),
            (4, &[0, 0][..], &[0, 0][..]),
            "the kind byte and the two words"
        );
    });
}

fn in_flight(scene: &mut Scene<'_, '_>) -> (Header, Header) {
    let get = scene.get(0, request(0, 8), 44);
    scene.inject(0, &get);
    let begin = scene.frame(1, Kind::PutBegin, request(1, 3), 5, |header| {
        header.remaining_ms = 10_000;
        header.offset = 4;
    });
    scene.inject(1, &begin);
    for net in &scene.nets {
        net.borrow_mut().advance(scene.turn);
    }
    scene.owner.receive_batch(scene.turn * 100);
    assert_eq!(scene.owner.report.dropped, 0);
    (get, begin)
}

#[test]
fn tenure_change_ends_sessions() {
    scene(&PRINCIPALS, |mut scene| {
        let (get, begin) = in_flight(&mut scene);
        let sent = scene.owner.report.sent;
        scene.owner.send_batch(scene.turn * 100);
        assert!(scene.owner.report.sent >= sent + 2);
        assert!(scene.sent(0).iter().any(|h| h.request == get.request));
        assert!(scene.sent(1).iter().any(|h| h.request == begin.request));
    });
    scene(&PRINCIPALS, |mut scene| {
        let old = token(&scene);
        let (get, begin) = in_flight(&mut scene);
        let sent = scene.owner.report.sent;
        scene.owner.volume.serve_later_tenure();
        let new = token(&scene);
        assert_eq!(old.generation, new.generation, "a T6 rerun keeps g");
        assert!(new.epoch > old.epoch);
        scene.owner.send_batch(scene.turn * 100);
        assert_eq!(
            scene.owner.report.sent, sent,
            "old GET and PUT replies cannot use the successor token"
        );
        scene.owner.observe_authority(scene.turn * 100);
        assert_eq!(scene.owner.sessions.active(PeerId(0)), None);
        assert_eq!(scene.owner.sessions.active(PeerId(1)), None);
        assert_eq!(scene.owner.waiting, 0);
        scene.reopen(0);
        assert_eq!(scene.owner.sessions.tenure(PeerId(0)), Some(tenure_of(new)));
        scene.turns(4);
        assert!(scene.sent(0).iter().all(|h| h.request != get.request));
        assert!(scene.sent(1).iter().all(|h| h.request != begin.request));
        let new_epoch = scene.owner.sessions.active(PeerId(0)).unwrap().epoch;
        assert_ne!(new_epoch, get.epoch);
        assert_eq!(send_error(&mut scene, new, get.epoch, get.request), 0);
        assert_eq!(
            send_error(&mut scene, new, new_epoch, get.request),
            1,
            "only the old session stamp keeps the reply off the successor session"
        );
    });
}

#[test]
fn repeat_confirm_keeps_its_bound_tenure() {
    scene(&PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        let bound = scene.owner.sessions.tenure(peer).unwrap();
        let caps = scene.owner.sessions.active(peer).unwrap().caps.body();
        let confirm = |scene: &mut Scene<'_, '_>, sequence: u64| {
            let base = scene.get(0, 0, 0);
            let header = Header {
                principal: base.principal,
                key_epoch: base.key_epoch,
                owner_nonce: base.owner_nonce,
                client_nonce: base.client_nonce,
                epoch: base.epoch,
                sequence,
                datagram_len: caps.len() as u32,
                ..super::super::serve::header(Kind::Confirm, 0, [0; 32])
            };
            inject_sealed(scene, &header, &caps, true);
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(scene.turn * 100);
        };
        confirm(&mut scene, 100);
        assert_eq!(
            scene.owner.replies[0].and_then(|reply| reply.tenure),
            Some(bound),
            "a repeat CONFIRM under its tenure is answered"
        );
        scene.owner.replies[0] = None;
        scene.owner.waiting = 0;
        scene.owner.volume.serve_later_tenure();
        confirm(&mut scene, 101);
        assert!(scene.owner.replies[0].is_none());
        assert_eq!(scene.owner.sessions.tenure(peer), Some(bound));
    });
}

#[test]
fn holder_reply_from_shard_view() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let own = tenure_of(token(&scene));
        let answer = holder(&mut scene, 20);
        assert_eq!(answer.bits, Validity::ALL);
        assert_eq!(answer.volume, Some(("vol-0a".into(), WireState::Active)));
        assert_eq!(answer.tenure, Some(own));
    });
    for ((generation, attempts), foreign) in [
        ((2, 0), false),
        ((1, 5), false),
        ((2, 0), true),
        ((1, 5), true),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 2, 1);
            let token = token(&scene);
            let record = shard_at(token, generation, attempts);
            let exhid = if foreign {
                Exhid::new([55; 16]).unwrap()
            } else {
                token.exhid
            };
            observe(
                &mut scene,
                Some(record),
                Some(volume_record("vol-0a", VolumeState::Active)),
                exhid,
            );
            assert!(
                withdrawn(&scene),
                "a view below the tenure is a regression, whichever host it names"
            );
            let answer = holder(&mut scene, 1);
            assert_eq!(answer.bits, 0, "a stale view grants no authority");
            assert_ne!(answer.tenure, Some(tenure_of(token)));
        });
    }
    for above in [0, 1] {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 2, 1);
            let token = token(&scene);
            let record = ShardRecord {
                owner: crate::failover::records::Host::new(99).unwrap(),
                ..shard_at(token, 2, token.epoch.get() / 2 + above)
            };
            observe(
                &mut scene,
                Some(record),
                Some(volume_record("vol-0a", VolumeState::Active)),
                Exhid::new([55; 16]).unwrap(),
            );
            assert!(
                withdrawn(&scene),
                "another host at or above the tenure deposes it"
            );
            assert_eq!(holder(&mut scene, 1).bits, 0);
        });
    }
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let old = token(&scene);
        serve_at(&mut scene, 1, old.epoch.get() / 2);
        let new = token(&scene);
        let current = shard_at(new, 1, new.epoch.get() / 2);
        observe(
            &mut scene,
            Some(current),
            Some(volume_record("vol-0a", VolumeState::Active)),
            new.exhid,
        );
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "a view of the new tenure"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let old = token(&scene);
        serve_at(&mut scene, 1, old.epoch.get() / 2);
        let new = token(&scene);
        install_view_at(&mut scene, old);
        assert!(
            withdrawn(&scene),
            "the old tenure's record is a regression for the new tenure"
        );
        let answer = holder(&mut scene, 1);
        assert_eq!(
            answer.bits, 0,
            "a view of the replaced tenure grants no authority"
        );
        assert_ne!(answer.tenure, Some(tenure_of(new)));
    });
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let newer = shard_at(token, token.generation.get(), token.epoch.get() / 2 + 1);
        observe(
            &mut scene,
            Some(newer),
            Some(volume_record("vol-0a", VolumeState::Active)),
            token.exhid,
        );
        assert!(withdrawn(&scene));
        install_view(&mut scene);
        let answer = holder(&mut scene, 1);
        assert_eq!(answer.bits, 0);
        assert_eq!(
            answer.tenure.map(|tenure| tenure.epoch.get()),
            Some(token.epoch.get() + 2),
            "a regressed read leaves the newer record in the view"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        (scene.owner.volume).authority_event(Event::Expire { now: 0 });
        assert_eq!(holder(&mut scene, 1).bits, 0, "a lapsed Report");
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let exhid = token(&scene).exhid;
        observe(&mut scene, None, None, exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "a store outage after a current view is no evidence"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        let exhid = token(&scene).exhid;
        observe(&mut scene, None, None, exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            0,
            "a store outage before any view grants no authority"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        let active = volume_record("vol-0a", VolumeState::Active);
        observe(&mut scene, Some(record), None, token.exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            0,
            "a confirming shard read alone sets no view"
        );
        observe(&mut scene, None, Some(active.clone()), token.exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            0,
            "a confirming volume read alone sets no view"
        );
        observe(&mut scene, Some(record), Some(active), token.exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "both reads returned set the view"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let exhid = token(&scene).exhid;
        observe(
            &mut scene,
            None,
            Some(volume_record("vol-0a", VolumeState::Active)),
            exhid,
        );
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "a failed shard read alone leaves the view"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        observe(&mut scene, Some(record), None, token.exhid);
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "a failed volume read alone leaves the view"
        );
        observe(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0b", VolumeState::Active)),
            token.exhid,
        );
        assert_eq!(
            holder(&mut scene, 1).bits,
            0,
            "a read of another volume's record clears the view"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        observe(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0a", VolumeState::Fresh)),
            token.exhid,
        );
        assert_eq!(
            holder(&mut scene, 1).bits,
            Validity::ALL,
            "the shard record makes a Fresh own volume active"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        observe_bound(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0a", VolumeState::Active)),
            None,
        );
        let answer = holder(&mut scene, 1);
        assert_eq!(answer.bits, Validity::ALL, "the session names its own host");
        assert_eq!(answer.tenure, Some(tenure_of(token)));
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let mut flipped = shard_at(token, token.generation.get() + 1, 0);
        let (spare, host) = flipped.spare.take().unwrap();
        (flipped.active, flipped.owner) = (spare, host);
        let successor = Exhid::new([66; 16]).unwrap();
        observe(
            &mut scene,
            Some(flipped),
            Some(volume_record("vol-0a", VolumeState::Retired)),
            successor,
        );
        assert!(withdrawn(&scene));
        let answer = holder(&mut scene, 1);
        assert_eq!(answer.bits, 0);
        assert_eq!(answer.volume, Some(("vol-0a".into(), WireState::Retired)));
        let newer = answer.tenure.unwrap();
        assert!(newer.generation > token.generation);
        assert_eq!(newer.host, successor, "do not route: the newer owner");
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let successor = ShardRecord {
            active: VolumeId::new("vol-0b").unwrap(),
            spare: None,
            ..shard_at(token, token.generation.get() + 1, 1)
        };
        let attachment = Exhid::new([67; 16]).unwrap();
        observe(&mut scene, Some(successor), None, attachment);
        assert!(withdrawn(&scene));
        let newer = holder(&mut scene, 1).tenure.unwrap();
        assert_eq!(
            newer.host, attachment,
            "a same-host successor names its own attachment"
        );
        observe_bound(&mut scene, Some(successor), None, None);
        assert_eq!(
            holder(&mut scene, 1).tenure.map(|tenure| tenure.host),
            Some(attachment),
            "a repeated record keeps its binding"
        );
    });
}

#[test]
fn shard_view_judges_reads_against_the_session() {
    use crate::failover::records::Host;
    use crate::net::owner_view::OwnerView;
    let session = crate::storage::session_at(2, 1);
    let target = session.target();
    let at = |generation: u64, attempts: u32| ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        attempts,
        ..crate::storage::store_tests::record()
    };
    let own = at(target.generation.get(), target.attempts);
    let shard = |record: ShardRecord| {
        crate::storage::store_tests::client(&Shared::new())
            .create_shard(record)
            .unwrap()
    };
    let volume = |state: VolumeState| {
        crate::storage::store_tests::client(&Shared::new())
            .create(StoreKey::Volume(own.active), volume_record("vol-0a", state))
            .unwrap()
    };
    let active = volume(VolumeState::Active);
    let flipped = Some(Cause::Flipped);

    let mut view = OwnerView::default();
    let foreign = ShardRecord {
        shard: Shard::new(own.shard.get() + 1).unwrap(),
        ..at(9, 9)
    };
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(foreign)), None),
            None,
            None,
            0
        ),
        None
    );
    let later = at(target.generation.get() + 1, 0);
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(later)), None),
            Some(&active),
            None,
            0
        ),
        flipped,
        "another shard's record sets no watermark, and a flip deposes without a token"
    );

    let mut view = OwnerView::default();
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (None, None),
            Some(&volume(VolumeState::Retired)),
            None,
            0
        ),
        flipped,
        "a retired own volume deposes before any shard read"
    );

    let mut view = OwnerView::default();
    let elsewhere = ShardRecord {
        owner: crate::failover::records::Host::new(99).unwrap(),
        ..own
    };
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(elsewhere)), None),
            Some(&active),
            None,
            0
        ),
        flipped,
        "the session's tenure under another host deposes without a binding"
    );

    let mut view = OwnerView::default();
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(own)), None),
            Some(&active),
            None,
            0
        ),
        None
    );
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(at(target.generation.get(), 0))), None),
            Some(&volume(VolumeState::Retired)),
            None,
            0,
        ),
        flipped,
        "a retired own volume outranks a regressed shard read, so the machine records the later tenure"
    );
    assert_eq!(
        view.observe(&session, own.active, (None, None), None, None, 0),
        flipped,
        "a regressed shard read keeps the paired retirement"
    );

    let mut view = OwnerView::default();
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(own)), None),
            Some(&active),
            None,
            0
        ),
        None
    );
    let successor = ShardRecord {
        active: VolumeId::new("vol-0b").unwrap(),
        spare: None,
        ..later
    };
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(successor)), None),
            Some(&active),
            None,
            0
        ),
        flipped
    );
    assert_eq!(
        view.observe(&session, own.active, (None, None), None, None, 0),
        flipped,
        "a flip to another volume retires the own volume"
    );

    let mut view = OwnerView::default();
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(at(target.generation.get(), 0))), None),
            Some(&active),
            None,
            0
        ),
        Some(Cause::Regression),
        "a record below the session is a regression"
    );

    let mut view = OwnerView::default();
    let elsewhere = ShardRecord {
        active: VolumeId::new("vol-0b").unwrap(),
        spare: None,
        ..own
    };
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (Some(&shard(elsewhere)), None),
            Some(&active),
            None,
            0
        ),
        flipped,
        "the session's tenure naming another active volume deposes"
    );

    let mut view = OwnerView::default();
    let foreign = crate::storage::store_tests::client(&Shared::new())
        .create(
            StoreKey::Volume(VolumeId::new("vol-0f").unwrap()),
            volume_record("vol-0f", VolumeState::Retired),
        )
        .unwrap();
    assert_eq!(
        view.observe(&session, own.active, (None, None), Some(&foreign), None, 0),
        None,
        "another volume's record counts as unread"
    );
    assert_eq!(
        view.observe(
            &session,
            own.active,
            (None, None),
            Some(&volume(VolumeState::Retired)),
            None,
            0
        ),
        flipped
    );
}

#[test]
fn shard_view_reads_only_the_own_volume() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        observe(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0c", VolumeState::Retired)),
            token.exhid,
        );
        assert!(
            !withdrawn(&scene),
            "a predecessor's retirement deposes nothing"
        );
        let neighbor = ShardRecord {
            shard: Shard::new(token.shard.get() + 1).unwrap(),
            active: VolumeId::new("vol-0d").unwrap(),
            ..record
        };
        observe(
            &mut scene,
            Some(neighbor),
            Some(volume_record("vol-0d", VolumeState::Retired)),
            token.exhid,
        );
        assert!(
            !withdrawn(&scene),
            "a neighbor's retirement deposes nothing"
        );
        install_view(&mut scene);
        let answer = holder(&mut scene, 1);
        assert_eq!(answer.bits, Validity::ALL);
        assert_eq!(answer.volume, Some(("vol-0a".into(), WireState::Active)));
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        observe(
            &mut scene,
            Some(shard_at(
                token,
                token.generation.get(),
                token.epoch.get() / 2,
            )),
            Some(volume_record("vol-0a", VolumeState::Retired)),
            token.exhid,
        );
        assert!(withdrawn(&scene));
        serve_at(&mut scene, 2, 0);
        let token = self::token(&scene);
        let record = ShardRecord {
            active: VolumeId::new("vol-0b").unwrap(),
            spare: None,
            ..shard_at(token, 2, token.epoch.get() / 2)
        };
        observe(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0b", VolumeState::Active)),
            token.exhid,
        );
        assert!(withdrawn(&scene), "the attached volume stays retired");
        let answer = holder(&mut scene, 1);
        assert_eq!(answer.bits, 0);
        assert_eq!(
            answer.volume,
            Some(("vol-0a".into(), WireState::Retired)),
            "an owner's attached volume is fixed for its life"
        );
    });
}

#[test]
fn holder_age_tracks_serving_clock_at_encoding() {
    struct Clock;
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(20)
        }
    }
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        scene.owner.set_serving_clock(Box::new(Clock));
        inject_query(&mut scene, Kind::WhoHolds, None, true);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert_eq!(scene.owner.send_ownership(0), OwnershipSend::Spent(1));
        scene.nets[0].borrow_mut().advance(scene.turn + 4);
        let replies = controls(&mut scene);
        let frame = parse(scene.owner.crc, &replies[0], false).unwrap();
        let body = OwnershipBody::decode(Kind::Holder, frame.raw_body()).unwrap();
        assert_eq!(body.report_age_us, 20);
        assert_eq!(body.validity.bits(), Validity::ALL);
    });
}

/// On `Basis::Report` a claim takes its report on one serving-clock reading and its read admission on a second.
#[test]
fn a_report_basis_claim_reads_the_serving_clock_twice() {
    use std::cell::Cell;
    use std::rc::Rc;
    struct Counted(Rc<Cell<u32>>);
    impl crate::storage::ServingClock for Counted {
        fn now_us(&self) -> Option<u64> {
            self.0.set(self.0.get() + 1);
            Some(20)
        }
    }
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let calls = Rc::new(Cell::new(0));
        scene
            .owner
            .set_serving_clock(Box::new(Counted(Rc::clone(&calls))));
        assert_eq!(
            scene.owner.window_basis(),
            Some(crate::storage::Basis::Report),
            "premise: the scene's window rests on a Report"
        );
        assert_eq!(scene.owner.ownership_claim(), Some((Validity::ALL, 20)));
        assert_eq!(
            calls.get(),
            2,
            "one reading for the report, one for the admission"
        );
    });
}

#[test]
fn a_view_asserts_serving_without_a_report_age_only_on_the_record_basis() {
    use crate::storage::{AuthorityReport, Basis};
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let judged = scene.owner.volume.authority_report();
        assert_eq!(
            (judged.basis, judged.report_age_us.is_some()),
            (Some(Basis::Report), true),
            "premise: the scene's window rests on a Report"
        );
        let claim = |report: AuthorityReport, admitted: bool| {
            let body = scene.owner.ownership_view.body(token, report, admitted);
            (body.validity.bits(), body.report_age_us)
        };
        assert_eq!(
            claim(judged, true).0,
            Validity::ALL,
            "premise: the judged view asserts every bit"
        );
        let ageless = AuthorityReport {
            report_age_us: None,
            ..judged
        };
        assert_eq!(
            claim(ageless, true),
            (0, 0),
            "a Report-basis window with no Report age asserts no bit"
        );
        let record = AuthorityReport {
            basis: Some(Basis::Record),
            ..ageless
        };
        assert_eq!(
            claim(record, true),
            (Validity::SERVING | Validity::LIVE, 0),
            "a record-basis window that admits reads asserts SERVING and LIVE with REPORT clear"
        );
        assert_eq!(
            claim(record, false),
            (0, 0),
            "a record-basis window that admits no read asserts no bit"
        );
    });
}

/// `OwnerView::anchor` to another volume clears the earlier volume's judgments: the serving judgment, the
/// retirement flag and the own-volume read's state, layout and attach count. It keeps the accepted shard record and
/// the time its checkpoint was first read. An anchor to the view's own volume changes nothing.
#[test]
fn an_anchor_to_another_volume_clears_the_earlier_volume_s_judgments_and_keeps_the_shard_record() {
    let own = || VolumeId::new("vol-0a").unwrap();
    let other = || VolumeId::new("vol-0f").unwrap();
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        assert_eq!(
            view_bits(&scene),
            Validity::ALL,
            "premise: vol-0a is current"
        );
        let (shard, named_since) = {
            let before = scene.owner.ownership_view.recorded().expect("a bound view");
            assert_eq!(before.volume, own());
            assert!(
                before.state.is_some() && before.layout.is_some() && before.attaches.is_some(),
                "premise: the own volume's read is held"
            );
            (before.shard.copied(), before.named_since)
        };
        assert!(shard.is_some(), "premise: an accepted shard record");
        scene.owner.ownership_view.anchor(own());
        assert_eq!(
            view_bits(&scene),
            Validity::ALL,
            "an anchor to the own volume keeps the judgment"
        );
        scene.owner.ownership_view.anchor(other());
        assert_eq!(view_bits(&scene), 0, "the serving judgment is cleared");
        let after = scene.owner.ownership_view.recorded().expect("a bound view");
        assert_eq!(after.volume, other());
        assert_eq!(
            (after.state, after.layout.is_none(), after.attaches),
            (None, true, None),
            "the earlier volume's read is cleared"
        );
        assert_eq!(
            after.shard.copied(),
            shard,
            "the accepted shard record stays"
        );
        assert!(after.named_since == named_since);
        let token = token(&scene);
        let named = ShardRecord {
            active: other(),
            ..shard_at(token, token.generation.get(), token.epoch.get() / 2)
        };
        assert_eq!(observe_view(&mut scene, Some(named), None), None);
        assert_eq!(
            view_bits(&scene),
            0,
            "a shard read alone that names the new volume at the tenure finds no judgment to stand on"
        );
        let answered = volume_record("vol-0f", VolumeState::Active);
        assert_eq!(observe_view(&mut scene, Some(named), Some(answered)), None);
        assert_eq!(
            view_bits(&scene),
            Validity::ALL,
            "the judgment follows the first observation whose volume read answers"
        );
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let mut flipped = shard_at(token, token.generation.get() + 1, 0);
        let (spare, host) = flipped.spare.take().unwrap();
        (flipped.active, flipped.owner) = (spare, host);
        let retired = volume_record("vol-0a", VolumeState::Retired);
        observe(&mut scene, Some(flipped), Some(retired), token.exhid);
        let state = |scene: &Scene<'_, '_>| {
            let report = scene.owner.volume.authority_report();
            let body = scene.owner.ownership_view.body(token, report, false);
            body.volume
                .map(|volume| (volume.name.to_owned(), volume.state))
        };
        assert_eq!(
            state(&scene),
            Some(("vol-0a".into(), WireState::Retired)),
            "premise: the view holds its own volume retired"
        );
        scene.owner.ownership_view.anchor(other());
        assert_eq!(
            state(&scene),
            Some(("vol-0f".into(), WireState::Active)),
            "the retirement flag is the earlier volume's"
        );
    });
}

#[test]
fn wrong_owner_above_high_water() {
    let at = |generation: u64, epoch: u32, host: Exhid| Tenure {
        generation: ShardGeneration::new(generation).unwrap(),
        epoch: ActivatedEpoch::new(epoch).unwrap(),
        host,
    };
    let host = crate::storage::gate_fixture::own().exhid;
    for (high, authentic, answered) in [
        (Some(at(2, 100, host)), true, true),
        (Some(at(3, 4, host)), true, true),
        (None, true, true),
        (Some(at(3, 4, host)), false, false),
        (Some(at(3, 6, host)), true, false),
        (Some(at(3, 8, host)), true, false),
        (Some(at(4, 0, host)), true, false),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 3, 2);
            install_view(&mut scene);
            let own = tenure_of(token(&scene));
            assert_eq!((own.generation.get(), own.epoch.get()), (3, 6));
            inject_query(&mut scene, Kind::Probe, high, authentic);
            scene.turns(4);
            let replies = controls(&mut scene);
            assert_eq!(replies.len(), usize::from(answered), "{high:?} {authentic}");
            if let Some(bytes) = replies.first() {
                let frame = parse(scene.owner.crc, bytes, false).unwrap();
                assert_eq!(frame.header().kind, Kind::WrongOwner);
                scene.rings[0]
                    .authenticate(
                        &frame,
                        PeerId(0),
                        scene.owner.config.endpoint,
                        Direction::OwnerToClient,
                    )
                    .unwrap();
                let body = OwnershipBody::decode(Kind::WrongOwner, frame.raw_body()).unwrap();
                assert_eq!(body.tenure, Some(own));
            }
        });
    }
}

#[test]
fn a_probe_counts_under_the_check_that_refused_it() {
    let host = crate::storage::gate_fixture::own().exhid;
    let own = Tenure {
        generation: ShardGeneration::new(3).unwrap(),
        epoch: ActivatedEpoch::new(6).unwrap(),
        host,
    };
    // The last row names another shard and another session epoch: the shard
    // check runs first and names the reason.
    for (high, authentic, epoch, foreign, reason) in [
        (None, true, 0, false, None),
        (None, false, 0, false, Some(DropReason::Unauthenticated)),
        (None, true, 2, false, Some(DropReason::Session)),
        (Some(own), true, 0, false, Some(DropReason::Declined)),
        (None, true, 2, true, Some(DropReason::Declined)),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 3, 2);
            install_view(&mut scene);
            assert_eq!(tenure_of(token(&scene)), own, "premise: the owner's tenure");
            let shard = token(&scene).shard;
            let query = OwnershipBody {
                shard: if foreign {
                    Shard::new(shard.get() + 1).unwrap()
                } else {
                    shard
                },
                volume: None,
                tenure: high,
                report_age_us: 0,
                responder: None,
                validity: Validity::new(0).unwrap(),
            };
            let mut body = [0; OwnershipBody::FIXED_LEN];
            query.encode(Kind::Probe, &mut body).unwrap();
            let mut header = session_header(&mut scene, 0, Kind::Probe, body.len());
            header.epoch += epoch;
            let before = scene.owner.report();
            inject_sealed_from(&mut scene, 0, &header, &body, authentic);
            scene.polls(1);
            let after = scene.owner.report();
            assert_eq!(
                crate::net::attribution_tests::moved(&before, &after),
                [(reason, 1)],
                "{reason:?}"
            );
            assert_eq!(
                crate::net::attribution_tests::accounted(&after),
                None,
                "{reason:?}"
            );
        });
    }
}

/// The owner drops an authentic HELLO recast to version 2, 3 or 4 at parse and counts it under `DropReason::Version` alone. The peer's bootstrap state, the session report, the reply queue and the sent count stay unchanged. The version 4 HELLO then takes a pending handshake and queues its CHALLENGE.
#[test]
fn a_hello_of_another_version_counts_under_version_and_changes_no_session() {
    use crate::net::DropReason;
    scene(&PRINCIPALS, |mut scene| {
        let peer = PeerId(0);
        let hello = Header {
            owner_nonce: [0; 16],
            epoch: 0,
            sequence: 1 << 20,
            ..session_header(&mut scene, 0, Kind::Hello, crate::net::BOOTSTRAP_BODY_LEN)
        };
        let body = scene.owner.config.caps.body();
        let canonical = sealed(&scene, 0, &hello, &body, true, Direction::ClientToOwner);
        let view = scene.owner.sessions.view(peer);
        let sessions = scene.owner.sessions.report();
        let waiting = scene.owner.waiting;
        for other in [2u16, 3, 4] {
            let recast = crate::net::frame_tests::recast_to_version(
                &scene.rings[0],
                PeerId(0),
                scene.owner.config.endpoint,
                &canonical,
                Direction::ClientToOwner,
                other,
            );
            assert_eq!(
                parse(scene.owner.crc, &recast, false).err(),
                Some(crate::net::FrameError::Version { found: other })
            );
            let before = scene.owner.report;
            scene.nets[0].borrow_mut().inject(1, &recast);
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(scene.turn * 100);
            let after = scene.owner.report;
            assert_eq!(
                (after.received, after.dropped, after.sent),
                (before.received + 1, before.dropped + 1, before.sent),
                "the version {other} HELLO reaches the owner and is dropped"
            );
            let mut counted = before.dropped_by;
            counted[DropReason::Version as usize] += 1;
            assert_eq!(
                after.dropped_by, counted,
                "the version {other} HELLO counts under Version alone"
            );
            assert_eq!(scene.owner.sessions.view(peer), view);
            assert_eq!(scene.owner.sessions.report(), sessions);
            assert_eq!(scene.owner.waiting, waiting);
        }
        scene.nets[0].borrow_mut().inject(1, &canonical);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert_eq!(
            scene.owner.waiting,
            waiting + 1,
            "the version 5 HELLO's CHALLENGE is queued"
        );
        assert_ne!(scene.owner.sessions.view(peer).pending, view.pending);
        assert_eq!(scene.owner.report().other_version_frames(), 3);
    });
}

#[test]
fn the_frames_of_another_version_sum_the_lone_and_the_packed_drops_under_version() {
    let mut report = OwnerReport {
        dropped_by: [10, 20, 30, 3, 40, 50, 60, 70, 80, 90],
        packed_dropped_by: [0, 0, 0, 4, 5, 6, 7, 0, 0, 0],
        ..OwnerReport::default()
    };
    assert_eq!(crate::net::DropReason::Version as usize, 3);
    assert_eq!(report.other_version_frames(), 7);
    report.dropped_by[3] = u64::MAX;
    assert_eq!(report.other_version_frames(), u64::MAX);
}

/// For an authentic Heartbeat recast to version 2, 3, or 4, the client drops the frame at parse. Only the receiving poll reports `OtherVersion`, with the received version and the expected version 4. The shard route stays `Bound` to the session's tenure, and the session stays active. The version 4 Heartbeat moves the route to `Candidate` at the higher tenure.
#[test]
fn an_ownership_reply_of_another_version_is_reported_with_both_versions() {
    use crate::failover::route::HighWater;
    use crate::net::OtherVersion;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let above = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..two_above(own)
        };
        let reply = OwnershipBody {
            shard,
            volume: Some(crate::net::ownership::Volume {
                name: "vol-0123456789abcdef0",
                state: WireState::Active,
            }),
            tenure: Some(above),
            report_age_us: 0,
            responder: Some(own.host),
            validity: Validity::new(Validity::ALL).unwrap(),
        };
        let mut body = vec![0; reply.encoded_len()];
        reply.encode(Kind::Heartbeat, &mut body).unwrap();
        let mut header = session_header(&mut scene, 0, Kind::Heartbeat, body.len());
        header.sequence = scene.owner.sessions.next_sequence(PeerId(0)).unwrap();
        let canonical = sealed(&scene, 0, &header, &body, true, Direction::OwnerToClient);
        let active = scene.clients[0].session_epoch();
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(own))
        );
        for other in [2u16, 3, 4] {
            let recast = crate::net::frame_tests::recast_to_version(
                &scene.rings[0],
                PeerId(0),
                scene.owner.config.endpoint,
                &canonical,
                Direction::OwnerToClient,
                other,
            );
            assert_eq!(
                parse(scene.owner.crc, &recast, false).err(),
                Some(crate::net::FrameError::Version { found: other })
            );
            scene.nets[0].borrow_mut().inject(0, &recast);
            scene.nets[0].borrow_mut().advance(scene.turn);
            let report = scene.clients[0].poll(scene.turn * 100);
            assert_eq!((report.received, report.dropped), (1, 1));
            let named = OtherVersion {
                found: other,
                spoken: 5,
            };
            assert_eq!(report.other_version, Some(named));
            assert_eq!(
                named.to_string(),
                format!(
                    "received a frame of wire version {other}; this endpoint speaks wire version 5"
                )
            );
            assert_eq!(
                scene.clients[0].routes().route(shard),
                Some(HighWater::Bound(own)),
                "the version {other} reply leaves the route Bound"
            );
            assert_eq!(scene.clients[0].session_epoch(), active);
            let silent = scene.clients[0].poll(scene.turn * 100);
            assert_eq!((silent.received, silent.other_version), (0, None));
        }
        scene.nets[0].borrow_mut().inject(0, &canonical);
        scene.nets[0].borrow_mut().advance(scene.turn);
        let report = scene.clients[0].poll(scene.turn * 100);
        assert_eq!(report.other_version, None);
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Candidate(above)),
            "the version 5 reply raises the route"
        );
    });
}

/// An owner started before the fencing boundary holds no token; the crossing issues the token for the own host, and
/// the reply to the client's HELLO, sent before it, waits in the owner's reply queue.
#[test]
fn the_fencing_boundary_issues_the_own_token_with_the_hellos_reply_queued() {
    use crate::net::fetch::Releases;
    use crate::net::link::{Faults, network};
    use crate::storage::owner_fixture::{BUFFER, DEPTH, Device, TICK, arena, device_with, storage};
    let own = crate::storage::gate_fixture::own().exhid;
    let storage = storage(8);
    let buffers = arena(8);
    let receive = crate::net::owner_tests::pool();
    let client_pool = crate::net::owner_tests::pool();
    let releases = Releases::new(4, &mut crate::storage::EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 21, [Faults::default(); 2]);
    let (disk, control) = device_with(7, BUFFER);
    let volume = crate::storage::Volume::attach(
        &storage,
        &buffers,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture_pre_boundary(),
        DEPTH,
        TICK,
        &mut crate::storage::EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    assert!(
        volume.serving_token().is_none(),
        "no token before the boundary"
    );
    let (mut owner, control) = crate::net::put_tests::start_on(
        Device { volume, control },
        &storage,
        &receive,
        vec![owner_end],
        (crate::net::owner_tests::OWNER, &[]),
        crate::entropy::fixed_draws([77; 16]),
    )
    .unwrap();
    let mut client = crate::net::owner_tests::client(0, &client_pool, &releases, client_end);
    client.session(0);
    let bound = crate::failover::records::VolumeId::new("vol-0f").unwrap();
    owner.observe_shard_view(bound, None, None, None, None, 0);
    for turn in 0..80 {
        client.poll(turn * 100);
        net.borrow_mut().advance(turn);
        owner.poll(turn * 100);
        control.tick(64);
    }
    let token = owner
        .volume
        .serving_token()
        .expect("the crossing issues the token");
    assert_eq!(token.exhid, own);
    assert_eq!(owner.waiting, 1, "the HELLO's reply is queued");
    assert_eq!(owner.window_basis(), Some(crate::storage::Basis::Report));
    assert_ne!(owner.volume.tenure().active(), bound, "premise");
    assert_eq!(
        owner.ownership_view.recorded().map(|view| view.volume),
        Some(bound),
        "a Report-basis crossing keeps the volume the view's caller bound"
    );
}

/// What keeps the owner from answering a question of [`each_question_of_an_adjacent_pair_counts_once_under_its_own_reason`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flaw {
    /// Nothing: the owner answers it.
    Sound,
    /// Its magic changed after sealing, so the frame parse refuses it.
    Magic,
    /// It names the key epoch after the ring's, which the ring refuses before it computes a tag.
    KeyEpoch,
    /// Its tag is broken.
    Tag,
    /// It names the session epoch two above its peer's, which the session table refuses when it admits a PROBE.
    Session,
    /// The transport reports it as from no configured peer.
    Stranger,
    /// The transport reports it truncated.
    Truncated,
    /// The transport counts it and leaves its slot empty.
    Vacant,
}

impl Flaw {
    /// How the transport reports the datagram, when the flaw is the transport's report of it.
    fn relabel(self) -> Option<crate::net::owner_tests::Relabel> {
        use crate::net::owner_tests::Relabel;
        match self {
            Self::Stranger => Some(Relabel::Stranger),
            Self::Truncated => Some(Relabel::Truncated),
            Self::Vacant => Some(Relabel::Vacant),
            Self::Sound | Self::Magic | Self::KeyEpoch | Self::Tag | Self::Session => None,
        }
    }
}

/// The datagram of a question of `kind` from `peer` about the owner's shard, with `flaw`, and the sequence it carries.
fn question(scene: &mut Scene<'_, '_>, peer: usize, kind: Kind, flaw: Flaw) -> (Vec<u8>, u64) {
    let body = query_body(kind, token(scene).shard, None);
    let mut header = session_header(scene, peer, kind, body.len());
    match flaw {
        Flaw::KeyEpoch => header.key_epoch += 1,
        Flaw::Session => header.epoch += 2,
        Flaw::Sound | Flaw::Magic | Flaw::Tag | Flaw::Stranger | Flaw::Truncated | Flaw::Vacant => {
        }
    }
    let mut datagram = sealed(
        scene,
        peer,
        &header,
        &body,
        flaw != Flaw::Tag,
        Direction::ClientToOwner,
    );
    if flaw == Flaw::Magic {
        datagram[0] ^= 1;
    }
    (datagram, header.sequence)
}

/// Two ownership questions adjacent in one receive batch each count once, as handled or under the reason of the
/// first check that question failed, and the owner queues an answer for exactly the peers whose question it
/// handled. Each row gives the two questions in batch order, the counters that moved, and whether peer 0 and
/// peer 1 hold a queued answer. A queued answer carries the sequence of its peer's earliest sound question, so
/// the owner answers the two in batch order. The rows cover a pair the owner answers, with a WHO HOLDS or a PROBE first; a
/// second question of a peer whose answer is already queued; a question of either position that fails the frame
/// parse, names a key epoch the ring refuses, or carries a broken tag, beside one the owner answers; two flawed
/// questions that fail different checks; a PROBE the session table refuses; two broken tags; a question of either
/// position that the transport reports as from no configured peer or as truncated; and a question followed by an
/// empty slot.
#[test]
fn each_question_of_an_adjacent_pair_counts_once_under_its_own_reason() {
    use Flaw::{KeyEpoch, Magic, Session, Sound, Stranger, Tag, Truncated, Vacant};
    use Kind::{Probe, WhoHolds};
    type Row = (
        [(usize, Kind, Flaw); 2],
        &'static [(Option<DropReason>, u64)],
        [bool; 2],
    );
    let rows: [Row; 17] = [
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Sound)],
            &[(None, 2)],
            [true, true],
        ),
        (
            [(0, Probe, Sound), (1, WhoHolds, Sound)],
            &[(None, 2)],
            [true, true],
        ),
        (
            [(0, WhoHolds, Sound), (0, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Declined), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Magic)],
            &[(None, 1), (Some(DropReason::Malformed), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, KeyEpoch)],
            &[(None, 1), (Some(DropReason::Unauthenticated), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Tag)],
            &[(None, 1), (Some(DropReason::Unauthenticated), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Magic), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Malformed), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, KeyEpoch), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Unauthenticated), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, Tag), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Unauthenticated), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, Magic), (1, WhoHolds, KeyEpoch)],
            &[
                (Some(DropReason::Malformed), 1),
                (Some(DropReason::Unauthenticated), 1),
            ],
            [false, false],
        ),
        (
            [(0, Probe, Session), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Session), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, Tag), (1, WhoHolds, Tag)],
            &[(Some(DropReason::Unauthenticated), 2)],
            [false, false],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Stranger)],
            &[(None, 1), (Some(DropReason::NoPeer), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Stranger), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::NoPeer), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Truncated)],
            &[(None, 1), (Some(DropReason::Truncated), 1)],
            [true, false],
        ),
        (
            [(0, WhoHolds, Truncated), (1, WhoHolds, Sound)],
            &[(None, 1), (Some(DropReason::Truncated), 1)],
            [false, true],
        ),
        (
            [(0, WhoHolds, Sound), (1, WhoHolds, Vacant)],
            &[(None, 1), (Some(DropReason::Vacant), 1)],
            [true, false],
        ),
    ];
    for (pair, moved, answered) in rows {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 3, 2);
            install_view(&mut scene);
            let before = scene.owner.report();
            let mut sequences = [0; 2];
            for (position, (peer, kind, flaw)) in pair.into_iter().enumerate() {
                let (datagram, sequence) = question(&mut scene, peer, kind, flaw);
                sequences[position] = sequence;
                scene.nets[peer].borrow_mut().inject(1, &datagram);
                if let Some(relabel) = flaw.relabel() {
                    crate::net::owner_tests::RELABEL
                        .with(|relabels| relabels.borrow_mut().push((position, relabel)));
                }
            }
            for net in &scene.nets {
                net.borrow_mut().advance(scene.turn);
            }
            scene.owner.receive_batch(scene.turn * 100);
            let after = scene.owner.report();
            assert_eq!(
                after.received - before.received,
                2,
                "premise: one batch holds both questions: {pair:?}"
            );
            assert_eq!(
                crate::net::attribution_tests::moved(&before, &after),
                moved,
                "{pair:?}"
            );
            assert_eq!(
                crate::net::attribution_tests::accounted(&after),
                None,
                "{pair:?}"
            );
            let earliest_sound = |peer: usize| {
                let asked = pair.iter().zip(sequences);
                asked
                    .filter(|((from, _, flaw), _)| *from == peer && *flaw == Sound)
                    .map(|(_, sequence)| sequence)
                    .next()
            };
            assert_eq!(
                [0, 1].map(|peer| scene.owner.ownership[peer].map(|(header, _)| header.sequence)),
                [0, 1].map(|peer| earliest_sound(peer).filter(|_| answered[peer])),
                "{pair:?}"
            );
        });
    }
}

#[test]
fn ownership_replies_wait_per_peer_in_rotation() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        inject_query_from(&mut scene, 0, Kind::WhoHolds, None, true);
        inject_query_from(&mut scene, 1, Kind::WhoHolds, None, true);
        for net in &scene.nets {
            net.borrow_mut().advance(scene.turn);
        }
        scene.owner.receive_batch(scene.turn * 100);
        assert!(
            scene.owner.ownership.iter().all(Option::is_some),
            "a second peer's query waits beside the first"
        );
        assert_eq!(pending(&scene.owner), 2);
        assert_eq!(scene.owner.send_ownership(0), OwnershipSend::Spent(1));
        assert!(
            scene.owner.ownership[0].is_none() && scene.owner.ownership[1].is_some(),
            "the reply at the cursor goes first"
        );
        assert_eq!(pending(&scene.owner), 1);
        assert_eq!(scene.owner.send_ownership(0), OwnershipSend::Spent(1));
        assert!(scene.owner.ownership.iter().all(Option::is_none));
        assert_eq!(pending(&scene.owner), 0);
        assert_eq!(scene.owner.send_ownership(0), OwnershipSend::Spent(0));
    });
}

#[test]
fn a_blocked_ownership_reply_stays_queued() {
    use crate::net::link::{LinkLimits, UNBOUNDED};
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        inject_query(&mut scene, Kind::WhoHolds, None, true);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert_eq!(pending(&scene.owner), 1);
        scene.nets[0].borrow_mut().set_limits(LinkLimits {
            copy_bytes: 0,
            ..UNBOUNDED
        });
        let sent = scene.owner.report.sent;
        assert_eq!(
            scene.owner.send_ownership(scene.turn * 100),
            OwnershipSend::Spent(1),
            "a reply the transport blocks costs its visit as a sent one does"
        );
        assert_eq!(scene.owner.report.sent, sent);
        assert_eq!(
            pending(&scene.owner),
            1,
            "a reply the transport blocks stays queued for the next turn"
        );
        scene.nets[0].borrow_mut().set_limits(UNBOUNDED);
        assert_eq!(
            scene.owner.send_ownership(scene.turn * 100),
            OwnershipSend::Spent(1)
        );
        assert_eq!(scene.owner.report.sent, sent + 1);
        assert_eq!(pending(&scene.owner), 0);
    });
}

#[test]
fn wrong_owner_sequence_exhaustion_retires_the_peer() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        inject_query(&mut scene, Kind::Probe, None, true);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert!(scene.owner.ownership[0].is_some());
        assert_eq!(scene.owner.waiting, 0);
        let own = tenure_of(token(&scene));
        scene.owner.replies[0] = Some(ready_for(&scene, own));
        scene.owner.waiting += 1;
        scene.owner.exhaust_sends(PeerId(0));
        assert_eq!(
            scene.owner.send_ownership(scene.turn * 100),
            OwnershipSend::Spent(0)
        );
        assert!(scene.owner.sessions.active(PeerId(0)).is_none());
        assert!(
            scene.owner.replies[0].is_none() && scene.owner.waiting == 0,
            "the exhausted session's peer retires"
        );
        assert_eq!(pending(&scene.owner), 0);
    });
}

/// What the receive step that took a HELLO of peer 1 left at the owner: the INVALIDATED answers the owner keeps, whether an ownership reply waits for the peer, whether the peer's session is active, and how far the step raised the peers the session table retired, the frames it refused as stale, and the datagrams the owner dropped for the session.
#[derive(Debug, PartialEq, Eq)]
struct BehindAHello {
    kept: usize,
    ownership: bool,
    active: bool,
    retired: u64,
    stale: u64,
    dropped: u64,
}

/// The owner has issued peer 1 its last epoch. The peer's client opens anew and the owner's receive step alone takes its HELLO, so no send stands between the HELLO and the reading: the HELLO as the client sent it, above its nonce's floor, or with `stale` under the sequence that floor already holds, which the session table refuses ahead of the epoch.
fn hello_at_a_spent_epoch(scene: &mut Scene<'_, '_>, stale: bool) -> BehindAHello {
    let peer = PeerId(1);
    let (now, crc) = (scene.turn * 100, scene.owner.crc);
    scene.clients[1].session(now);
    let _ = scene.clients[1].poll(now);
    // The client's HELLO, taken off the link with whatever else its poll sent.
    let mut hello = None;
    scene.nets[1].borrow_mut().retain(1, |bytes| {
        let frame = parse(crc, bytes, false).expect("a frame of the client");
        if frame.header().kind == Kind::Hello {
            hello = Some((frame.header(), frame.raw_body().to_vec()));
        }
        false
    });
    let (hello, body) = hello.expect("premise: the opening sends a HELLO");
    let (_, floor) = (scene.owner.sessions.view(peer).active_floor)
        .expect("premise: the active session's nonce holds a floor");
    assert!(
        hello.sequence > floor,
        "premise: the client's HELLO stands above the floor"
    );
    let header = Header {
        sequence: if stale { floor } else { hello.sequence },
        ..hello
    };
    scene.owner.sessions.set_counters(peer, u64::MAX, 0);
    let session = DropReason::Session as usize;
    let before = (
        scene.owner.session_report(),
        scene.owner.report().dropped_by[session],
    );
    scene.inject_edited(1, &header, &body, |_| {});
    scene.nets[1].borrow_mut().advance(scene.turn);
    scene.owner.receive_batch(now);
    let after = scene.owner.session_report();
    BehindAHello {
        kept: scene.owner.kept_invalidated().len(),
        ownership: scene.owner.ownership[1].is_some(),
        active: scene.owner.sessions.active(peer).is_some(),
        retired: after.retired_peers - before.0.retired_peers,
        stale: after.stale - before.0.stale,
        dropped: scene.owner.report().dropped_by[session] - before.1,
    }
}

/// At reply rings of one, peer 1 holds one INVALIDATED in its ring and two with the owner, and the HOLDER to its WHO HOLDS waits for it. [`hello_at_a_spent_epoch`] then takes the peer's HELLO.
fn behind_a_hello_at_a_spent_epoch(stale: bool) -> BehindAHello {
    let mut left = None;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let _covered = keep_answers(&mut scene, 3);
        inject_query_from(&mut scene, 1, Kind::WhoHolds, None, true);
        scene.nets[1].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert!(
            scene.owner.ownership[1].is_some(),
            "premise: the HOLDER waits for peer 1"
        );
        left = Some(hello_at_a_spent_epoch(&mut scene, stale));
    });
    left.expect("the scene ran")
}

/// A HELLO the session table refuses at an exhausted epoch retires its peer at the owner as a spent send sequence does. The session table retired the peer and ended its session, so nothing the owner holds for it can be sent: the INVALIDATED answers the owner kept for the peer's full ring and the ownership reply queued for it leave with it, and the frame counts as dropped for the session.
#[test]
fn a_hello_refused_at_an_exhausted_epoch_retires_its_peer_at_the_owner() {
    assert_eq!(
        behind_a_hello_at_a_spent_epoch(false),
        BehindAHello {
            kept: 0,
            ownership: false,
            active: false,
            retired: 1,
            stale: 0,
            dropped: 1,
        }
    );
}

/// The control of the case above: at the same spent epoch a HELLO the session table refuses as stale is a dropped frame alone. The table checks the sequence ahead of the epoch and retires no peer, the session stays active, and the two answers the owner keeps and the queued ownership reply stand.
#[test]
fn a_hello_refused_as_stale_at_a_spent_epoch_retires_nothing() {
    assert_eq!(
        behind_a_hello_at_a_spent_epoch(true),
        BehindAHello {
            kept: 2,
            ownership: true,
            active: true,
            retired: 0,
            stale: 1,
            dropped: 1,
        }
    );
}

/// A page write that ends across a HELLO refused at an exhausted epoch answers every asker but the retired peer, once. At reply rings of one, peers 0 and 1 each hold a wire INVALIDATE of one entry, taken in `order`, and the page write that carries the entry is in flight when peer 1's HELLO finds its epochs spent. Both pairs stand held behind the HELLO. With `retry` peer 0 then sends its INVALIDATE again under its session's next sequence, and the receive step alone takes it: the pair count stands. The write then completes: the entry is acknowledged once and no pair stays held, peer 1's ring stands empty, which it shows by taking an answer offered to it, and in the turns behind it peer 0 receives one INVALIDATED and peer 1 none.
fn a_page_write_ends_across_a_hello_refused_at_an_exhausted_epoch(order: [usize; 2], retry: bool) {
    use crate::net::owner_tests::key;
    use crate::net::put_tests::{fenced_coverage, versions};
    use crate::storage::page_coverage::Cover;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let invalidate = |scene: &mut Scene<'_, '_>, peer: usize| {
            let frame = scene.frame(peer, Kind::Invalidate, request(1, 1), 5, |header| {
                header.allocation = 3;
                header.offset = 5;
            });
            scene.inject(peer, &frame);
            frame
        };
        let mut asked = [None; 2];
        for peer in order {
            asked[peer] = Some(invalidate(&mut scene, peer));
            scene.turns(4);
        }
        let asked = asked.map(|frame| frame.expect("each peer asked"));
        let entry = (key(5), versions(3, 5));
        let write = scene.owner.cover_begin(None, 0).unwrap().expect("a write");
        assert_eq!(
            scene.owner.held_invalidations(),
            2,
            "premise: each peer holds the entry"
        );
        let left = hello_at_a_spent_epoch(&mut scene, false);
        assert_eq!(
            (left.retired, left.active),
            (1, false),
            "premise: the HELLO retires peer 1"
        );
        assert_eq!(
            scene.owner.held_invalidations(),
            2,
            "both pairs stand held behind the HELLO"
        );
        if retry {
            let again = invalidate(&mut scene, 0);
            assert!(
                again.sequence > asked[0].sequence,
                "premise: the retry bears a later sequence of peer 0's session"
            );
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.owner.receive_batch(scene.turn * 100);
            assert_eq!(
                scene.owner.held_invalidations(),
                2,
                "the retry joins peer 0's own pair"
            );
        }
        let mut acknowledged = Vec::new();
        let ended = (scene.owner).cover_end(write.run(&mut client), &mut acknowledged, 0);
        assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        assert_eq!(
            (acknowledged, scene.owner.held_invalidations()),
            (vec![entry], 0),
            "the write acknowledges the entry once and no pair stays held"
        );
        let again = crate::net::serve::Asker {
            peer: PeerId(1),
            epoch: asked[1].epoch,
            request: asked[1].request,
            sequence: asked[1].sequence,
        };
        assert!(
            scene.owner.serve.queue_invalidated(again, entry),
            "the retired peer's ring of one stands empty: it takes an answer"
        );
        scene.turns(4);
        let answers = [0, 1].map(|peer| {
            let sent = scene.sent(peer);
            let answers = sent.iter().filter(|frame| frame.kind == Kind::Invalidated);
            answers.map(|frame| frame.request).collect::<Vec<_>>()
        });
        assert_eq!(
            answers,
            [vec![asked[0].request], Vec::new()],
            "peer 0 receives one INVALIDATED of its request and the retired peer none"
        );
    });
}

#[test]
fn a_page_write_that_ends_across_a_hello_refused_at_an_exhausted_epoch_answers_no_retired_peer() {
    a_page_write_ends_across_a_hello_refused_at_an_exhausted_epoch([0, 1], false);
}

/// The retiring peer asked first, so its pair, which the HELLO leaves under no asker, stands ahead of peer 0's in the held list when peer 0 asks again.
#[test]
fn an_asker_s_retry_behind_a_hello_refused_at_an_exhausted_epoch_is_answered_once() {
    a_page_write_ends_across_a_hello_refused_at_an_exhausted_epoch([1, 0], true);
}

#[test]
fn pending_ownership_replies_end_with_their_peer_or_tenure() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        inject_query(&mut scene, Kind::WhoHolds, None, true);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert!(scene.owner.ownership[0].is_some());
        scene.owner.retire_peer(PeerId(0), scene.turn * 100, None);
        assert!(
            scene.owner.ownership[0].is_none(),
            "retirement clears the peer's ownership reply"
        );
        assert_eq!(pending(&scene.owner), 0);
    });
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        inject_query(&mut scene, Kind::Probe, None, true);
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.owner.receive_batch(scene.turn * 100);
        assert!(scene.owner.ownership[0].is_some());
        let sent = scene.owner.report.sent;
        scene.owner.volume.serve_later_tenure();
        assert_eq!(
            scene.owner.send_ownership(scene.turn * 100),
            OwnershipSend::Spent(0)
        );
        assert_eq!(
            scene.owner.report.sent, sent,
            "a WrongOwner bound to a replaced tenure is not sent"
        );
        assert!(scene.owner.ownership[0].is_none());
        assert_eq!(pending(&scene.owner), 0);
    });
}

#[test]
fn ownership_and_bootstrap_replies_alternate_in_a_one_send_control_half() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        scene.owner.config.batch = 2;
        let own = tenure_of(token(&scene));
        scene.owner.replies[0] = Some(ready_for(&scene, own));
        scene.owner.waiting += 1;
        for turn in 0..2 {
            inject_query(&mut scene, Kind::WhoHolds, None, true);
            scene.nets[0].borrow_mut().advance(scene.turn + turn);
            scene.owner.receive_batch(scene.turn * 100);
            assert!(scene.owner.ownership[0].is_some());
            scene.owner.send_batch(scene.turn * 100);
        }
        assert!(
            scene.owner.replies[0].is_none(),
            "a refilled ownership slot leaves the bootstrap reply its turn"
        );
    });
}

fn inject_reply(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    kind: Kind,
    reply: OwnershipBody<'_>,
    authentic: bool,
) {
    let mut body = vec![0; reply.encoded_len()];
    reply.encode(kind, &mut body).unwrap();
    let mut header = session_header(scene, peer, kind, body.len());
    // The owner's next send sequence under the peer's session, so the client's replay window sees the frame once.
    if let Ok(sequence) = scene.owner.sessions.next_sequence(PeerId(peer as u16)) {
        header.sequence = sequence;
    }
    inject_reply_under(scene, peer, &header, &body, authentic);
}

/// Delivers an ownership reply of `header` and `body` to client `peer`.
fn inject_reply_under(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    header: &Header,
    body: &[u8],
    authentic: bool,
) {
    let datagram = sealed(
        scene,
        peer,
        header,
        body,
        authentic,
        Direction::OwnerToClient,
    );
    scene.nets[peer].borrow_mut().inject(0, &datagram);
    scene.turns(4);
}

#[test]
fn ownership_frames_move_the_client_route() {
    use super::super::client::GetRefused;
    use super::super::fetch::Outcome;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let reply = |tenure: Tenure, bits: u8| OwnershipBody {
            shard,
            volume: Some(crate::net::ownership::Volume {
                name: "vol-0123456789abcdef0",
                state: WireState::Active,
            }),
            tenure: Some(tenure),
            report_age_us: 0,
            responder: Some(own.host),
            validity: Validity::new(bits).unwrap(),
        };
        let serving = Validity::REPORT | Validity::SERVING | Validity::LIVE;
        let unrouted = |scene: &mut Scene<'_, '_>| {
            let now = scene.turn * 100;
            scene.clients[0].poll(now);
            let key = crate::net::owner_tests::key(9);
            scene.clients[0].get(key, 0, 1 << 20, now, 30_000_000)
        };
        assert_eq!(scene.read(0, 9, 0).0, Some(Outcome::Missing));
        inject_reply(&mut scene, 0, Kind::WrongOwner, reply(own, serving), true);
        assert_eq!(
            scene.read(0, 9, 0).0,
            Some(Outcome::Missing),
            "a WrongOwner at the high-water leaves the route"
        );
        inject_reply(
            &mut scene,
            0,
            Kind::Holder,
            reply(own, Validity::REPORT),
            true,
        );
        assert_eq!(
            scene.read(0, 9, 0).0,
            Some(Outcome::Missing),
            "an invalid-flag Holder names no session and keeps the binding"
        );
        inject_reply(
            &mut scene,
            0,
            Kind::WrongOwner,
            reply(own, Validity::REPORT),
            true,
        );
        assert_eq!(
            unrouted(&mut scene),
            Err(GetRefused::Unrouted),
            "an invalid-flag WrongOwner of the session withdraws its binding"
        );
        serve_at(&mut scene, 3, 3);
        let rerun = tenure_of(token(&scene));
        assert_eq!(
            scene.read(0, 9, 0).0,
            Some(Outcome::Missing),
            "READY at a higher tenure binds the route"
        );
        let above = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..two_above(rerun)
        };
        inject_reply(
            &mut scene,
            0,
            Kind::WrongOwner,
            reply(above, serving),
            false,
        );
        assert_eq!(
            scene.read(0, 9, 0).0,
            Some(Outcome::Missing),
            "an unauthenticated WrongOwner leaves the route"
        );
        inject_reply(&mut scene, 0, Kind::WrongOwner, reply(above, serving), true);
        assert_eq!(
            unrouted(&mut scene),
            Err(GetRefused::Unrouted),
            "a WrongOwner above the high-water redirects the shard"
        );
    });
}

#[test]
fn clients_share_one_high_water_and_withhold_requests() {
    use super::super::client::{GetRefused, PutRefused};
    use super::super::fetch::Outcome;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        scene.reopen(1);
        let own = tenure_of(token(&scene));
        for reader in [0, 1] {
            assert_eq!(scene.read(reader, 9, 0).0, Some(Outcome::Missing));
        }
        let now = scene.turn * 100;
        let in_flight = scene.clients[0]
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
            .unwrap();
        let other = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..own
        };
        assert!(
            !scene.clients[1]
                .routes()
                .admit(token(&scene).shard, other, || None),
            "another host's response at the session's (g, a) through the second client's table"
        );
        let now = scene.turn * 100;
        let client = &mut scene.clients[0];
        assert_eq!(
            client.get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000),
            Err(GetRefused::Unrouted),
            "the first client sees the Conflict the second raised"
        );
        assert_eq!(
            client.put(
                crate::net::owner_tests::key(6),
                crate::storage::CacheVersion(0),
                now,
                30_000_000
            ),
            Err(PutRefused::Unrouted)
        );
        assert_eq!(
            client.invalidate(crate::net::owner_tests::key(6), 0, 1),
            Err(PutRefused::Unrouted)
        );
        assert_eq!(client.refusals().unrouted, 1);
        client.poll(now);
        assert_eq!(
            client.outcome(in_flight),
            Some(Outcome::Failed(Status::SessionMismatch)),
            "the GET admitted before the Conflict ends unsent"
        );
        assert!(client.retire(in_flight));
        assert!(
            scene.nets[0].borrow().peek(1).is_none(),
            "Conflict sends zero requests"
        );
        serve_at(&mut scene, 3, 3);
        assert_eq!(
            scene.read(0, 9, 0).0,
            Some(Outcome::Missing),
            "a higher tenure clears the Conflict"
        );
    });
}

/// An INVALIDATE past the send sequence ends the session, so the session's GET ends `SessionMismatch` with it.
#[test]
fn an_invalidate_past_the_send_sequence_ends_the_sessions_gets() {
    use super::super::client::PutRefused;
    use super::super::fetch::Outcome;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        scene.reopen(1);
        let now = scene.turn * 100;
        let client = &mut scene.clients[0];
        let live = client
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
            .unwrap();
        client
            .sessions_mut()
            .set_send(crate::net::datagram::PeerId(0), u64::MAX);
        assert_eq!(
            client.invalidate(crate::net::owner_tests::key(6), 0, 1),
            Err(PutRefused::RequestPressure)
        );
        assert_eq!(
            client.outcome(live),
            Some(Outcome::Failed(Status::SessionMismatch)),
            "the spent sequence ends the session's GET"
        );
    });
}

#[test]
fn a_response_below_the_high_water_is_discarded_at_its_last_byte() {
    use super::super::fetch::Outcome;
    use crate::net::geometry::FRAGMENT_LEN;
    use crate::net::put_tests::upload_within;
    for fragments in [1, 6] {
        scene(&PRINCIPALS, |mut scene| {
            let object = crate::net::owner_tests::payload(fragments * FRAGMENT_LEN as usize, 7);
            let (at, serial) = upload_within(&mut scene, &object, 60_000);
            for index in 0..fragments as u32 {
                let (header, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(1, &header, &body, |_| {});
                scene.turns(2);
            }
            scene.turns(20);
            assert_eq!(
                scene.read(0, 5, 0),
                (Some(Outcome::Complete), object.clone())
            );
            let shard = token(&scene).shard;
            let above = two_above(tenure_of(token(&scene)));
            let id = scene.clients[0]
                .get(
                    crate::net::owner_tests::key(5),
                    0,
                    1 << 20,
                    scene.turn * 100,
                    30_000_000,
                )
                .unwrap();
            if fragments == 1 {
                scene.clients[0].poll(scene.turn * 100);
                scene.turns(20);
                assert!(scene.clients[0].routes().admit(shard, above, || None));
                let report = scene.clients[0].poll(scene.turn * 100);
                assert!(
                    report.unrouted >= 1,
                    "the route refuses the answer: {report:?}"
                );
                assert!(scene.clients[0].take(id).is_none());
                assert_eq!(
                    scene.clients[0].outcome(id),
                    Some(Outcome::Failed(Status::SessionMismatch)),
                    "the COMPLETE below the high-water decides nothing"
                );
                return;
            }
            let mut bytes = Vec::new();
            let mut raised = false;
            while scene.clients[0].outcome(id).is_none() {
                assert!(scene.turn < 10_000, "the GET ends");
                let now = scene.turn * 100;
                scene.clients[0].poll(now);
                scene.turns(1);
                while let Some(fragment) = scene.clients[0].take(id) {
                    bytes.extend_from_slice(fragment.bytes());
                }
                if !bytes.is_empty() && !raised {
                    assert!(
                        scene.clients[0].routes().admit(shard, above, || None),
                        "another session admits a response of a higher tenure"
                    );
                    raised = true;
                    scene.turns(20);
                    let report = scene.clients[0].poll(scene.turn * 100);
                    assert!(
                        report.unrouted >= 1,
                        "the route refuses the rest of the response: {report:?}"
                    );
                }
            }
            assert!(raised);
            assert!(bytes.len() < object.len(), "{} bytes surfaced", bytes.len());
            assert_eq!(
                scene.clients[0].outcome(id),
                Some(Outcome::Incomplete(Status::SessionMismatch))
            );
        });
    }
}

/// Client 0, bound at the owner's tenure, asks for the absent key 9, and the owner's answer, which alone decides the
/// GET, waits at the client's end of the link. With `raise`, another session's admission then binds the shard's route
/// two activated epochs above the session's tenure. Returns the GET and the report of the deciding poll, which
/// receives the answer.
fn answer_in_flight(
    scene: &mut Scene<'_, '_>,
    raise: bool,
) -> (RequestId, super::super::client::PollReport) {
    serve_at(scene, 3, 2);
    let shard = token(scene).shard;
    let above = two_above(tenure_of(token(scene)));
    let now = scene.turn * 100;
    let id = scene.clients[0]
        .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
        .unwrap();
    scene.clients[0].poll(now);
    scene.turns(20);
    assert_eq!(
        scene.clients[0].outcome(id),
        None,
        "premise: the GET is undecided while its answer is in flight"
    );
    if raise {
        assert!(scene.clients[0].routes().admit(shard, above, || None));
    }
    let report = scene.clients[0].poll(scene.turn * 100);
    assert!(
        report.received >= 1,
        "premise: the answer arrives in the deciding poll: {report:?}"
    );
    (id, report)
}

/// Client 0's refusals of a later `get`, `put` and `invalidate`, `None` for an admitted request; [`ended`] retires the GET.
fn later_requests(
    scene: &mut Scene<'_, '_>,
) -> (
    Option<super::super::client::GetRefused>,
    Option<super::super::client::PutRefused>,
    Option<super::super::client::PutRefused>,
) {
    use crate::net::owner_tests::key;
    let now = scene.turn * 100;
    let client = &mut scene.clients[0];
    let get = client.get(key(10), 0, 1 << 20, now, 30_000_000);
    let get = ended(get, client, now);
    let put = client.put(key(11), CacheVersion(4), now, 30_000_000).err();
    (get, put, client.invalidate(key(12), 3, 5).err())
}

/// A higher tenure that another session raised refuses the frames of a GET already answered and the session's later
/// requests, and a READY below the high-water binds a session the route refuses.
#[test]
fn routes_refuse_response_frames_and_ready_below_the_high_water() {
    use super::super::client::{GetRefused, PutRefused};
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        let (id, report) = answer_in_flight(&mut scene, true);
        let shard = token(&scene).shard;
        let above = two_above(tenure_of(token(&scene)));
        let key = crate::net::owner_tests::key(9);
        assert!(
            report.unrouted >= 1,
            "the route refuses the answer: {report:?}"
        );
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Failed(Status::SessionMismatch)),
            "the refused answer decides nothing"
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(above)),
            "a refused frame leaves the route"
        );
        assert!(scene.clients[0].retire(id));
        assert_eq!(
            later_requests(&mut scene),
            (
                Some(GetRefused::Unrouted),
                Some(PutRefused::Unrouted),
                Some(PutRefused::Unrouted)
            ),
            "the session is admitted only while the route is Bound to exactly its tenure"
        );
        scene.open(0);
        assert_eq!(
            scene.clients[0].state(),
            super::super::client::SessionState::Active
        );
        let now = scene.turn * 100;
        assert_eq!(
            scene.clients[0].get(key, 0, 1 << 20, now, 30_000_000),
            Err(GetRefused::Unrouted),
            "a READY below the high-water binds a session the route refuses"
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(above))
        );
    });
}

/// The control without the raise: the answer is read and ends the GET `Missing` with nothing unrouted, the route stays
/// Bound to the session's tenure, and the session admits a later `get`, `put` and `invalidate`.
#[test]
fn with_no_raise_the_answer_is_read_and_the_get_ends_missing() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        let (id, report) = answer_in_flight(&mut scene, false);
        let own = tenure_of(token(&scene));
        assert_eq!(report.unrouted, 0, "{report:?}");
        assert_eq!(scene.clients[0].outcome(id), Some(Outcome::Missing));
        assert_eq!(
            scene.clients[0].routes().route(token(&scene).shard),
            Some(HighWater::Bound(own))
        );
        assert!(scene.clients[0].retire(id));
        assert_eq!(later_requests(&mut scene), (None, None, None));
    });
}

/// A GET whose deadline has come times out before the turn's frames reach the route, and its late answer leaves the
/// route unchanged.
#[test]
fn an_expired_get_times_out_before_its_late_answer() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 1_000)
            .unwrap();
        scene.clients[0].poll(now);
        scene.turns(20);
        let report = scene.clients[0].poll(scene.turn * 100);
        assert!(
            report.received >= 1,
            "the answer arrives in the deciding poll"
        );
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Failed(Status::TimedOut))
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(own))
        );
    });
}

/// Heartbeat and ProbeReply raise the shard high-water to a higher tenure they name.
#[test]
fn heartbeat_and_probe_reply_raise_the_high_water() {
    use crate::failover::route::HighWater;
    for kind in [Kind::Heartbeat, Kind::ProbeReply] {
        scene(&PRINCIPALS, |mut scene| {
            serve_at(&mut scene, 3, 2);
            let own = tenure_of(token(&scene));
            let shard = token(&scene).shard;
            let above = Tenure {
                host: Exhid::new([0xA5; 16]).unwrap(),
                ..two_above(own)
            };
            let body = OwnershipBody {
                shard,
                volume: Some(crate::net::ownership::Volume {
                    name: "vol-0123456789abcdef0",
                    state: WireState::Active,
                }),
                tenure: Some(above),
                report_age_us: 0,
                responder: Some(own.host),
                validity: Validity::new(Validity::ALL).unwrap(),
            };
            let confirming = OwnershipBody {
                tenure: Some(own),
                ..body
            };
            inject_reply(&mut scene, 0, kind, confirming, true);
            let report = scene.clients[0].poll(scene.turn * 100);
            assert_eq!(
                (report.dropped, report.unrouted),
                (0, 0),
                "a frame confirming the bound tenure, {kind:?}"
            );
            assert_eq!(
                scene.clients[0].routes().route(shard),
                Some(HighWater::Bound(own)),
                "{kind:?}"
            );
            inject_reply(&mut scene, 0, kind, body, true);
            let report = scene.clients[0].poll(scene.turn * 100);
            assert_eq!(report.unrouted, 0, "{kind:?}");
            assert_eq!(
                scene.clients[0].routes().route(shard),
                Some(HighWater::Candidate(above)),
                "{kind:?}"
            );
        });
    }
}

/// The owner acknowledges client 0's INVALIDATE of versions 3 to 5 of the stored key 5, and the INVALIDATED waits,
/// undelivered, at the client's end of the link.
fn invalidated_in_flight(scene: &mut Scene<'_, '_>) {
    let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
    let (fencing, mut client) =
        crate::net::put_tests::fenced_coverage(&store, scene.owner.tenure());
    scene.owner.install_coverage(fencing).unwrap();
    let object = crate::net::owner_tests::payload(100, 2);
    let serial = crate::net::put_tests::ready_named(scene, request(1, 1), 5, &object);
    assert_eq!(
        crate::net::put_tests::finish_named(scene, request(1, 1), serial, 5, &object),
        None
    );
    scene.clients[0]
        .invalidate(crate::net::owner_tests::key(5), 3, 5)
        .unwrap();
    scene.turns(4);
    let mut acknowledged = Vec::new();
    scene
        .owner
        .cover_pending(&mut client, &mut acknowledged, 0)
        .unwrap();
    assert_eq!(
        acknowledged,
        [(
            crate::net::owner_tests::key(5),
            crate::net::put_tests::versions(3, 5)
        )]
    );
    scene.turns(4);
    assert_eq!(
        scene.clients[0].take_invalidated(),
        None,
        "the INVALIDATED waits for the deciding poll"
    );
}

/// A higher tenure that another session raised refuses the INVALIDATED of an acknowledged INVALIDATE.
#[test]
fn an_invalidated_below_the_shard_high_water_is_dropped() {
    scene(&PRINCIPALS, |mut scene| {
        invalidated_in_flight(&mut scene);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let above = two_above(own);
        assert!(scene.clients[0].routes().admit(shard, above, || None));
        let report = scene.clients[0].poll(scene.turn * 100);
        assert!(
            report.unrouted >= 1,
            "the route refuses the INVALIDATED: {report:?}"
        );
        assert_eq!(scene.clients[0].take_invalidated(), None);
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(crate::failover::route::HighWater::Bound(above)),
            "the refused frame leaves the route at the higher tenure"
        );
    });
}

/// The control without the raise: the poll delivers that one INVALIDATED with nothing unrouted, and the route stays
/// Bound to the session's tenure.
#[test]
fn with_no_raise_the_invalidated_is_delivered_once() {
    scene(&PRINCIPALS, |mut scene| {
        invalidated_in_flight(&mut scene);
        let report = scene.clients[0].poll(scene.turn * 100);
        assert_eq!(report.unrouted, 0, "{report:?}");
        let delivered: Vec<_> = std::iter::from_fn(|| scene.clients[0].take_invalidated())
            .map(|invalidated| (invalidated.key, invalidated.low, invalidated.high))
            .collect();
        assert_eq!(delivered, [(crate::net::owner_tests::key(5), 3, 5)]);
        assert_eq!(
            scene.clients[0].routes().route(token(&scene).shard),
            Some(crate::failover::route::HighWater::Bound(tenure_of(token(
                &scene
            ))))
        );
    });
}

/// A route raised above the session's tenure ends an in-flight upload and refuses the owner's reply to it.
#[test]
fn a_raised_route_ends_uploads_and_refuses_their_replies() {
    scene(&PRINCIPALS, |mut scene| {
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .put(
                crate::net::owner_tests::key(6),
                crate::storage::CacheVersion(0),
                now,
                30_000_000,
            )
            .unwrap();
        scene.clients[0].poll(now);
        let bytes = scene.nets[0]
            .borrow()
            .peek(1)
            .expect("the BEGIN toward the owner");
        let begin = crate::net::frame::parse(crate::storage::Crc32c::detect(), &bytes, false)
            .unwrap()
            .header();
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let above = two_above(own);
        assert!(scene.clients[0].routes().admit(shard, above, || None));
        scene.clients[0].poll(now);
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(crate::net::upload::UploadOutcome::Unknown),
            "the withheld upload ends"
        );
        scene.turns(4);
        let report = scene.clients[0].poll(scene.turn * 100);
        assert!(
            report.unrouted >= 1,
            "the route refuses the reply: {report:?}"
        );
        let (error, _) = crate::net::frame_tests::put_frame(Kind::PutError, &begin);
        let error = Header {
            sequence: 1 << 40,
            ..error
        };
        let datagram = sealed(&scene, 0, &error, &[], true, Direction::OwnerToClient);
        scene.nets[0].borrow_mut().inject(0, &datagram);
        scene.turns(1);
        let report = scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            report.unrouted, 1,
            "the route refuses the terminal PUT ERROR"
        );
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(crate::net::upload::UploadOutcome::Unknown),
            "a refused PUT ERROR settles nothing"
        );
    });
}

/// A READY at a higher tenure clears a withheld session, so the next raise ends that session's requests again.
#[test]
fn a_higher_ready_clears_withholding() {
    use super::super::fetch::Outcome;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let other = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..own
        };
        assert!(!scene.clients[1].routes().admit(shard, other, || None));
        scene.clients[0].poll(scene.turn * 100);
        serve_at(&mut scene, 3, 3);
        let rerun = tenure_of(token(&scene));
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
            .expect("the READY at a higher tenure clears withholding");
        scene.clients[0].poll(now);
        assert!(
            scene.clients[1]
                .routes()
                .admit(shard, two_above(rerun), || None)
        );
        scene.clients[0].poll(now);
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Failed(Status::SessionMismatch))
        );
    });
}

/// A retirement that names no tenure reaches a Conflict route through the receiving session's bound tenure.
#[test]
fn a_tenureless_retirement_uses_the_bound_tenure() {
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let other = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..own
        };
        assert!(!scene.clients[0].routes().admit(shard, other, || None));
        let retired = OwnershipBody {
            shard,
            volume: Some(crate::net::ownership::Volume {
                name: "vol-0123456789abcdef0",
                state: WireState::Retired,
            }),
            tenure: None,
            report_age_us: 0,
            responder: Some(own.host),
            validity: Validity::new(0).unwrap(),
        };
        inject_reply(&mut scene, 0, Kind::Holder, retired, true);
        scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Dark {
                generation: own.generation,
                epoch: own.epoch,
            })
        );
    });
}

#[test]
fn a_recovered_owner_rebinds_its_tenure_for_every_sharing_client() {
    use super::super::client::GetRefused;
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        for reader in [0, 1] {
            assert_eq!(scene.read(reader, 9, 0).0, Some(Outcome::Missing));
        }
        scene.reopen(0);
        inject_query(&mut scene, Kind::WhoHolds, None, true);
        scene.turns(4);
        let queued = queued_ownership(&mut scene);
        assert!(
            queued.contains(&(Kind::Holder, 0)),
            "the owner with no shard view answers with a Holder asserting nothing: {queued:?}"
        );
        let report = scene.clients[0].poll(scene.turn * 100);
        assert!(report.received > 0, "the Holder arrives: {report:?}");
        assert_eq!(report.unrouted, 0, "the owner's Holder merges: {report:?}");
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(own)),
            "the Holder of an owner with no shard view names no tenure, so it merges nothing and the binding stays"
        );
        inject_query(&mut scene, Kind::Probe, None, true);
        scene.turns(4);
        let now = scene.turn * 100;
        let report = scene.clients[0].poll(now);
        assert_eq!(
            report.unrouted, 0,
            "the owner's WrongOwner merges: {report:?}"
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Candidate(own)),
            "the WrongOwner of an owner with no shard view withdraws the binding"
        );
        scene.clients[1].poll(now);
        for client in [0, 1] {
            assert_eq!(
                scene.clients[client].get(
                    crate::net::owner_tests::key(9),
                    0,
                    1 << 20,
                    now,
                    30_000_000
                ),
                Err(GetRefused::Unrouted),
                "client {client} withholds its requests"
            );
        }
        install_view(&mut scene);
        scene.open(0);
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(own)),
            "the READY at the recovered tenure binds the route"
        );
        scene.refresh(0);
        assert_eq!(scene.read(0, 9, 0).0, Some(Outcome::Missing));
        scene.clients[1].poll(scene.turn * 100);
        assert_eq!(
            scene.read(1, 9, 0).0,
            Some(Outcome::Missing),
            "the sharing client resumes without a handshake"
        );
    });
}

/// An authenticated invalid-flag WrongOwner naming peer 0's session and tenure `own`, under the owner's next send
/// sequence of that session.
fn session_withdrawal(scene: &mut Scene<'_, '_>, own: Tenure) -> (Header, Vec<u8>) {
    peer_withdrawal(scene, 0, own)
}

/// [`session_withdrawal`] for client `peer`'s session.
fn peer_withdrawal(scene: &mut Scene<'_, '_>, peer: usize, own: Tenure) -> (Header, Vec<u8>) {
    let reply = OwnershipBody {
        shard: token(scene).shard,
        volume: Some(crate::net::ownership::Volume {
            name: "vol-0123456789abcdef0",
            state: WireState::Active,
        }),
        tenure: Some(own),
        report_age_us: 0,
        responder: Some(own.host),
        validity: Validity::new(Validity::REPORT).unwrap(),
    };
    let mut body = vec![0; reply.encoded_len()];
    reply.encode(Kind::WrongOwner, &mut body).unwrap();
    let mut header = session_header(scene, peer, Kind::WrongOwner, body.len());
    header.sequence = (scene.owner.sessions)
        .next_sequence(PeerId(peer as u16))
        .unwrap();
    (header, body)
}

/// The route after the owner seals a not-serving WrongOwner at sequence `n` of client 0's session, answers a GET
/// under later sequences, and the WrongOwner reaches the client after that answer.
fn overtaken_withdrawal(scene: &mut Scene<'_, '_>) -> Option<crate::failover::route::HighWater> {
    use super::super::fetch::Outcome;
    serve_at(scene, 3, 2);
    let own = tenure_of(token(scene));
    let (overtaken, body) = session_withdrawal(scene, own);
    assert_eq!(
        scene.read(0, 9, 0).0,
        Some(Outcome::Missing),
        "the client admits the owner's later answer first"
    );
    inject_reply_under(scene, 0, &overtaken, &body, true);
    scene.clients[0].poll(scene.turn * 100);
    scene.clients[0].routes().route(token(scene).shard)
}

/// WITHDRAWAL-NEEDS-SESSION over the wire. A not-serving WrongOwner that a later answer of its session overtook
/// keeps the binding. The session's newest one withdraws it. A copy delivered after its own session's response bound
/// the tenure again, a newer frame of a session whose binding admission another session's READY at the Bound tenure
/// followed, frames of an earlier session's nonces and epoch, and those frames at a client of another boot nonce keep
/// the binding, and a WrongOwner outside any session moves no session counter.
#[test]
fn a_copied_overtaken_or_earlier_session_withdrawal_keeps_the_binding() {
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        let overtaken = overtaken_withdrawal(&mut scene);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        assert_eq!(
            overtaken,
            Some(HighWater::Bound(own)),
            "an older not-serving frame that arrives after a later answer of its session"
        );
        let route = |scene: &mut Scene<'_, '_>| {
            scene.clients[0].poll(scene.turn * 100);
            scene.clients[0].routes().route(shard)
        };
        let (first, body) = session_withdrawal(&mut scene, own);
        let (before_rebind, _) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &first, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Candidate(own)),
            "the session's newest withdrawal"
        );
        use crate::net::client::route::Binder;
        let template = scene.get(0, 0, 0);
        let session = Binder::new(template.client_nonce, template.epoch);
        assert!(
            scene.clients[0].routes().admit(shard, own, || session),
            "a response of the copy's own session binds the tenure again"
        );
        inject_reply_under(&mut scene, 0, &first, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "a copy is no newer than itself, though its session made the latest binding admission"
        );
        assert!(
            (scene.clients[0].routes()).ready(shard, own, Binder::new([9; 16], 1)),
            "another session's READY at the Bound tenure is the latest binding admission"
        );
        inject_reply_under(&mut scene, 0, &before_rebind, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "a frame of a session whose binding admission another session's followed cannot undo that binding"
        );
        let (unseen, _) = session_withdrawal(&mut scene, own);
        scene.reopen(0);
        assert_eq!(route(&mut scene), Some(HighWater::Bound(own)));
        for (header, name) in [(first, "a copy"), (unseen, "an unseen frame")] {
            inject_reply_under(&mut scene, 0, &header, &body, true);
            assert_eq!(
                route(&mut scene),
                Some(HighWater::Bound(own)),
                "{name} of the earlier session's nonces and epoch"
            );
        }
        let mut rebooted = scene.spare.take().unwrap();
        std::mem::swap(&mut scene.clients[0], &mut rebooted);
        let counters = scene.clients[0].session_report();
        inject_reply_under(&mut scene, 0, &unseen, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Candidate(own)),
            "a WrongOwner before any session raises the route as a discovery hint"
        );
        assert_eq!(
            scene.clients[0].session_report(),
            counters,
            "and counts as no refused session frame"
        );
        scene.reopen(0);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "the rebooted client's READY binds its own table"
        );
        for header in [first, unseen] {
            inject_reply_under(&mut scene, 0, &header, &body, true);
            assert_eq!(
                route(&mut scene),
                Some(HighWater::Bound(own)),
                "a frame of the earlier boot's session"
            );
        }
        let (current, body) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &current, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Candidate(own)),
            "the rebooted client's own session withdraws"
        );
    });
}

/// WITHDRAWAL-NEEDS-SESSION across the sessions that share one route, while the route stays Bound. A sharing
/// client's READY is a binding admission: a not-serving frame the owner sealed for the first session before that
/// READY keeps the binding, and the sharing client, which never moved the route, withdraws with its own newest frame.
/// A client that reopens its session at the same tenure withdraws with the new session's newest frame. The session
/// whose READY another READY followed cannot withdraw; its client regains the withdrawal only through a new session.
#[test]
fn a_ready_on_a_bound_route_moves_the_withdrawal_to_its_session() {
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        serve_at(&mut scene, 3, 2);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let route = |scene: &mut Scene<'_, '_>| {
            for client in &mut scene.clients {
                client.poll(scene.turn * 100);
            }
            scene.clients[0].routes().route(shard)
        };
        assert_eq!(route(&mut scene), Some(HighWater::Bound(own)));
        let (older, body) = session_withdrawal(&mut scene, own);
        scene.reopen(1);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "the sharing client's READY leaves the route Bound"
        );
        inject_reply_under(&mut scene, 0, &older, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "a READY followed by an older not-serving frame of the first session"
        );
        let (current, _) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &current, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "the first session cannot order its frame after the sharing READY"
        );
        let (sharing, body) = peer_withdrawal(&mut scene, 1, own);
        inject_reply_under(&mut scene, 1, &sharing, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Candidate(own)),
            "the sharing client's newest frame withdraws the route it did not move"
        );
        scene.reopen(0);
        assert_eq!(route(&mut scene), Some(HighWater::Bound(own)));
        scene.reopen(0);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Bound(own)),
            "the client reopens its session on the Bound route"
        );
        let (reopened, body) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &reopened, &body, true);
        assert_eq!(
            route(&mut scene),
            Some(HighWater::Candidate(own)),
            "the reopened session's newest frame withdraws"
        );
    });
}

/// A response is a binding admission when it moves the route to Bound. A GET answer that reaches client 1 after client
/// 0's session withdrew the shared route binds it again under client 1's session: client 0's next withdrawal then
/// keeps the binding, and client 1's newest withdrawal takes it.
#[test]
fn a_response_that_rebinds_a_withdrawn_route_moves_the_withdrawal_to_its_session() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        for reader in [1, 0] {
            assert_eq!(scene.read(reader, 9, 0).0, Some(Outcome::Missing));
        }
        scene.reopen(0);
        let now = scene.turn * 100;
        let id = scene.clients[1]
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
            .unwrap();
        scene.clients[1].poll(now);
        scene.turns(4);
        assert_eq!(
            scene.clients[1].outcome(id),
            None,
            "the answer waits on the link"
        );
        let route = |scene: &mut Scene<'_, '_>, client: usize| {
            scene.clients[client].poll(scene.turn * 100);
            scene.clients[client].routes().route(shard)
        };
        let (withdrawal, body) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &withdrawal, &body, true);
        assert_eq!(
            route(&mut scene, 0),
            Some(HighWater::Candidate(own)),
            "client 0's session made the latest binding admission and withdraws"
        );
        assert_eq!(
            route(&mut scene, 1),
            Some(HighWater::Bound(own)),
            "client 1's answer binds the withdrawn route again"
        );
        assert_eq!(scene.clients[1].outcome(id), Some(Outcome::Missing));
        let (withdrawal, body) = session_withdrawal(&mut scene, own);
        inject_reply_under(&mut scene, 0, &withdrawal, &body, true);
        assert_eq!(
            route(&mut scene, 0),
            Some(HighWater::Bound(own)),
            "client 0's newest withdrawal keeps the binding client 1's answer made"
        );
        let (withdrawal, body) = peer_withdrawal(&mut scene, 1, own);
        inject_reply_under(&mut scene, 1, &withdrawal, &body, true);
        assert_eq!(
            route(&mut scene, 1),
            Some(HighWater::Candidate(own)),
            "client 1's newest withdrawal takes it"
        );
    });
}

/// Negative control for WITHDRAWAL-NEEDS-SESSION. The plant makes the client count every WrongOwner as its session's
/// newest frame. The withdrawal that a later answer overtook then unbinds the serving tenure, which is the
/// `Bound` assertion of `a_copied_overtaken_or_earlier_session_withdrawal_keeps_the_binding` failing.
#[test]
fn negative_control_an_unordered_withdrawal_unbinds_a_serving_tenure() {
    use super::super::client::UNORDERED_WITHDRAWALS;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        UNORDERED_WITHDRAWALS.set(true);
        let overtaken = overtaken_withdrawal(&mut scene);
        UNORDERED_WITHDRAWALS.set(false);
        let own = tenure_of(token(&scene));
        assert_eq!(
            overtaken,
            Some(HighWater::Candidate(own)),
            "a withdrawal its session overtook unbinds a serving tenure"
        );
    });
}

/// A successor that retained the volume takes the shard record at the same generation. The deposed owner withdraws on
/// observing it, requests no flip then or after a later Report trigger, and answers WhoHolds with the volume still
/// active and the successor's tenure. The client ends the deposed tenure's undecided GET at that route, keeps the
/// generation lit, and binds the successor's READY.
#[test]
fn a_same_generation_successor_deposes_without_a_retirement_frame_or_a_flip() {
    use super::super::fetch::Outcome;
    use crate::failover::evidence::NotSole;
    use crate::failover::route::HighWater;
    use crate::failover::serving::ReportTrigger;
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let old = token(&scene);
        let shard = old.shard;
        assert_eq!(scene.read(0, 9, 0).0, Some(Outcome::Missing));
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .get(crate::net::owner_tests::key(9), 0, 1 << 20, now, 30_000_000)
            .unwrap();
        let attachment = Exhid::new([0xA5; 16]).unwrap();
        let record = ShardRecord {
            owner: crate::failover::records::Host::new(99).unwrap(),
            ..shard_at(old, old.generation.get(), old.epoch.get() / 2 + 1)
        };
        observe(
            &mut scene,
            Some(record),
            Some(volume_record("vol-0a", VolumeState::Active)),
            attachment,
        );
        let report = scene.owner.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(Cause::Flipped), None)
        );
        let trigger = ReportTrigger::new(NotSole::ForeignHolder).unwrap();
        let now = scene.turn * 100;
        (scene.owner).authority_event(Event::Withdraw(Cause::Report(trigger)), now);
        let report = scene.owner.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip),
            (Some(Cause::Flipped), None),
            "the successor's reservation requests no flip of the stale tenure"
        );
        let successor = Tenure {
            generation: old.generation,
            epoch: ActivatedEpoch::new(old.epoch.get() + 2).unwrap(),
            host: attachment,
        };
        inject_query(&mut scene, Kind::WhoHolds, None, true);
        scene.turns(4);
        scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Candidate(successor)),
            "the deposed owner names the active volume's successor and retires nothing"
        );
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Failed(Status::SessionMismatch)),
            "the deposed tenure's GET ends undecided"
        );
        assert!(
            (scene.clients[0].routes()).ready(
                shard,
                successor,
                crate::net::client::route::Binder::new([0xA5; 16], 1)
            ),
            "the successor's READY binds at the shared generation"
        );
    });
}

/// A page write of the deposed tenure that reaches the store after the successor fenced the page fails its
/// condition. The owner withdraws in that call, drops the reply it had buffered, ends its sessions, acknowledges no
/// held INVALIDATE, and requests no flip then or after a later Report trigger.
#[test]
fn a_page_write_across_a_successor_fence_withdraws_in_that_call_without_a_flip() {
    use crate::failover::evidence::NotSole;
    use crate::failover::serving::ReportTrigger;
    use crate::net::put_tests::fenced_coverage;
    use crate::storage::WorkBudget;
    use crate::storage::page_coverage::{Fencing, Interval, Progress, Withdraw};
    use crate::storage::store_tests::{client, record_under, seeded_under};
    scene(&PRINCIPALS, |mut scene| {
        let store = seeded_under(scene.owner.tenure());
        let (fencing, mut tenure) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let mut budget = WorkBudget::new(1 << 12);
        let versions = Interval::new(
            crate::storage::CacheVersion(1),
            crate::storage::CacheVersion(1),
        )
        .unwrap();
        (scene.owner)
            .invalidate_interval(&crate::net::owner_tests::key(1), versions, 4, &mut budget)
            .unwrap();
        let next = crate::storage::next_session();
        assert_eq!(
            next.generation(),
            scene.owner.tenure().generation(),
            "the successor shares the generation"
        );
        let record = record_under(&next);
        let mut successor = Fencing::new(&record, &next, 4).unwrap();
        let mut other = client(&store);
        for at in 0..record.pages.get() {
            assert!((0..8).any(|_| successor.fence(&mut other, at) == Ok(Progress::Done)));
        }
        let own = tenure_of(token(&scene));
        let ready = ready_for(&scene, own);
        assert!(scene.owner.reply(ready));
        assert_eq!(scene.owner.waiting, 1, "a reply waits for the next send");
        let sent = scene.owner.report.sent;
        let mut acknowledged = Vec::new();
        let now = scene.turn * 100;
        let withdrawn = (scene.owner).cover_pending(&mut tenure, &mut acknowledged, now);
        assert!(
            matches!(withdrawn, Err(Withdraw::NewerFence { .. })),
            "{withdrawn:?}"
        );
        assert!(acknowledged.is_empty());
        assert_eq!(scene.owner.waiting, 0, "the buffered reply is dropped");
        assert_eq!(scene.owner.session_epoch(PeerId(0)), None);
        let trigger = ReportTrigger::new(NotSole::ForeignHolder).unwrap();
        (scene.owner).authority_event(Event::Withdraw(Cause::Report(trigger)), now);
        let report = scene.owner.authority_report();
        assert!(
            matches!(report.withdrawal, Some(Cause::NewerFence { .. })) && report.flip.is_none(),
            "{report:?}"
        );
        scene.polls(4);
        assert_eq!(
            scene.owner.report.sent, sent,
            "PR-TEN-4: nothing follows the observation"
        );
    });
}

/// A response of the deposed tenure is in flight when the client's route rises to the same-generation successor:
/// the deposed owner's own frame names the successor while fragments of its answer are still arriving. The client
/// refuses every later frame of that response, its last included, ends the GET `SessionMismatch` with fewer bytes
/// than the object, and holds the successor's candidate route with the generation lit.
#[test]
fn a_deposed_tenures_response_in_flight_at_the_route_upgrade_is_refused_to_its_end() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    use crate::net::geometry::FRAGMENT_LEN;
    use crate::net::put_tests::upload_within;
    scene(&PRINCIPALS, |mut scene| {
        let object = crate::net::owner_tests::payload(6 * FRAGMENT_LEN as usize, 7);
        let (at, serial) = upload_within(&mut scene, &object, 60_000);
        for index in 0..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(2);
        }
        scene.turns(20);
        let old = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let successor = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..two_above(old)
        };
        let deposed = OwnershipBody {
            shard,
            volume: Some(crate::net::ownership::Volume {
                name: "vol-0123456789abcdef0",
                state: WireState::Active,
            }),
            tenure: Some(successor),
            report_age_us: 0,
            responder: Some(old.host),
            validity: Validity::new(0).unwrap(),
        };
        let id = scene.clients[0]
            .get(
                crate::net::owner_tests::key(5),
                0,
                1 << 20,
                scene.turn * 100,
                30_000_000,
            )
            .unwrap();
        let mut bytes = Vec::new();
        let mut refused = 0;
        let mut upgraded = false;
        while scene.clients[0].outcome(id).is_none() {
            assert!(scene.turn < 10_000, "the GET ends");
            let report = scene.clients[0].poll(scene.turn * 100);
            refused += u32::from(upgraded) * report.unrouted;
            scene.turns(1);
            while let Some(fragment) = scene.clients[0].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            if !bytes.is_empty() && !upgraded {
                inject_reply(&mut scene, 0, Kind::Holder, deposed, true);
                upgraded = true;
            }
        }
        assert!(upgraded, "the route rose while the response was in flight");
        assert!(
            refused >= 1,
            "the route refuses the response frames that arrive after the upgrade"
        );
        assert!(bytes.len() < object.len(), "{} bytes surfaced", bytes.len());
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Incomplete(Status::SessionMismatch))
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Candidate(successor)),
            "the generation stays lit for the successor"
        );
    });
}

/// A read that returned a value beside a store outage still judges the view: another volume's record or another
/// shard's record clears it, though the outage lost the other read, and neither withdraws the tenure.
#[test]
fn a_returned_read_that_contradicts_the_view_clears_it_beside_an_outage() {
    for foreign_volume in [true, false] {
        scene(&PRINCIPALS, |mut scene| {
            install_view(&mut scene);
            assert_eq!(holder(&mut scene, 1).bits, Validity::ALL);
            let token = token(&scene);
            if foreign_volume {
                let other = volume_record("vol-0b", VolumeState::Active);
                observe(&mut scene, None, Some(other), token.exhid);
            } else {
                let other = ShardRecord {
                    shard: Shard::new(token.shard.get() + 1).unwrap(),
                    ..shard_at(token, token.generation.get(), token.epoch.get() / 2)
                };
                observe(&mut scene, Some(other), None, token.exhid);
            }
            assert!(!withdrawn(&scene), "foreign volume {foreign_volume}");
            assert_eq!(
                holder(&mut scene, 1).bits,
                0,
                "foreign volume {foreign_volume}: the returned read clears the view"
            );
        });
    }
}

/// An accepted shard read that names another volume active contradicts the serving judgment and clears it whatever
/// the volume read returned (obligation `tenure-bound-owner-sessions`; the doc on `OwnerView::fresh`). The read
/// deposes the tenure, so the stale judgment shows only after a same-process tenure replacement: the next tenure's
/// shard read alone, with the volume read lost, then asserts no validity bit.
#[test]
fn a_shard_read_naming_another_active_volume_clears_the_judgment_without_a_volume_read() {
    for volume_returned in [true, false] {
        scene(&PRINCIPALS, |mut scene| {
            install_view(&mut scene);
            let old = token(&scene);
            let elsewhere = ShardRecord {
                active: VolumeId::new("vol-0b").unwrap(),
                spare: None,
                ..shard_at(old, old.generation.get(), old.epoch.get() / 2)
            };
            observe(
                &mut scene,
                Some(elsewhere),
                volume_returned.then(|| volume_record("vol-0a", VolumeState::Active)),
                old.exhid,
            );
            assert!(
                withdrawn(&scene),
                "the session's tenure under another volume deposes"
            );
            serve_at(&mut scene, old.generation.get() + 1, 0);
            let new = token(&scene);
            observe(
                &mut scene,
                Some(shard_at(new, new.generation.get(), new.epoch.get() / 2)),
                None,
                new.exhid,
            );
            assert_eq!(
                holder(&mut scene, 1).bits,
                0,
                "volume read returned in the contradicting observation: {volume_returned}"
            );
        });
    }
}

#[test]
fn a_shard_read_alone_naming_the_own_volume_again_grants_no_bit_after_a_contradicting_read() {
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let serving = token(&scene);
        let own = shard_at(serving, serving.generation.get(), serving.epoch.get() / 2);
        let elsewhere = ShardRecord {
            active: VolumeId::new("vol-0b").unwrap(),
            spare: None,
            ..own
        };
        assert_eq!(view_bits(&scene), Validity::ALL);
        assert_eq!(
            observe_view(&mut scene, Some(elsewhere), None),
            Some(Cause::Flipped)
        );
        assert_eq!(view_bits(&scene), 0, "the record names another volume");
        assert_eq!(observe_view(&mut scene, Some(own), None), None);
        assert!(!withdrawn(&scene), "the authority's report is preserved");
        assert_eq!(
            view_bits(&scene),
            0,
            "the shard read alone names the own volume again"
        );
        let active = volume_record("vol-0a", VolumeState::Active);
        assert_eq!(observe_view(&mut scene, Some(own), Some(active)), None);
        assert_eq!(view_bits(&scene), Validity::ALL, "both reads returned");
    });
}

/// `Validity::LIVE` asserts that the last observation in which both reads returned a value named the reply's tenure
/// (obligation `tenure-bound-owner-sessions`). The view is fresh under the serving tenure, the storage tenure is
/// replaced in the same process by the generation's next activation, and one shard read names that activation over
/// the own volume while the volume read returns no value, before or after the replacement. No observation in which
/// both reads returned named the new tenure, so its Holder answer asserts no validity bit. The observation of the
/// new tenure in which both reads return is the sibling, and it restores every bit.
#[test]
fn a_shard_read_alone_naming_the_next_activation_grants_no_bit_to_the_new_tenure() {
    let mut answers = Vec::new();
    for read_first in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            install_view(&mut scene);
            let old = token(&scene);
            assert_eq!(holder(&mut scene, 1).bits, Validity::ALL);
            let attempts = old.epoch.get() / 2;
            let next = shard_at(old, old.generation.get(), attempts + 1);
            let (alone, both) = bits_across_a_replacement(&mut scene, next, read_first);
            answers.push((read_first, alone, both));
        });
    }
    assert_eq!(
        answers,
        [(false, 0, Validity::ALL), (true, 0, Validity::ALL)],
        "(read first, bits after the shard read alone, bits after both reads)"
    );
}

fn bits_across_a_replacement(
    scene: &mut Scene<'_, '_>,
    next: ShardRecord,
    read_first: bool,
) -> (u8, u8) {
    let old = token(scene);
    if read_first {
        observe(scene, Some(next), None, old.exhid);
    }
    serve_at(scene, next.generation.get(), next.attempts - 1);
    let new = token(scene);
    assert_eq!(
        (new.generation, new.epoch.get() / 2),
        (next.generation, next.attempts)
    );
    if !read_first {
        assert_eq!(holder(scene, 1).bits, 0, "the old tenure's view");
        observe(scene, Some(next), None, new.exhid);
    }
    let alone = holder(scene, 1);
    assert_eq!(alone.tenure, Some(tenure_of(new)));
    let active = volume_record("vol-0a", VolumeState::Active);
    observe(scene, Some(next), Some(active), new.exhid);
    (alone.bits, holder(scene, 1).bits)
}

#[test]
fn a_shard_read_alone_grants_no_bit_where_both_reads_named_another_generation_or_owner() {
    let mut answers = Vec::new();
    for part in ["generation", "owner"] {
        for read_first in [false, true] {
            scene(&PRINCIPALS, |mut scene| {
                install_view(&mut scene);
                let old = token(&scene);
                let (generation, attempts) = (old.generation.get(), old.epoch.get() / 2);
                let next = if part == "generation" {
                    shard_at(old, generation + 1, attempts)
                } else {
                    let next = shard_at(old, generation, attempts + 1);
                    let other = ShardRecord {
                        owner: crate::failover::records::Host::new(99).unwrap(),
                        ..next
                    };
                    let active = volume_record("vol-0a", VolumeState::Active);
                    let exhid = Exhid::new([0xA5; 16]).unwrap();
                    observe(&mut scene, Some(other), Some(active), exhid);
                    next
                };
                let (alone, both) = bits_across_a_replacement(&mut scene, next, read_first);
                answers.push((part, read_first, alone, both));
            });
        }
    }
    assert_eq!(
        answers,
        [
            ("generation", false, 0, Validity::ALL),
            ("generation", true, 0, Validity::ALL),
            ("owner", false, 0, Validity::ALL),
            ("owner", true, 0, Validity::ALL),
        ],
        "(part, read first, bits after the shard read alone, bits after both reads)"
    );
}

/// The ownership frames queued toward client 0, as kind and validity bits, left queued for the client.
fn queued_ownership(scene: &mut Scene<'_, '_>) -> Vec<(Kind, u8)> {
    let crc = scene.owner.crc;
    let mut queued = Vec::new();
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        if let Ok(frame) = parse(crc, bytes, false) {
            let kind = frame.header().kind;
            if let Ok(body) = OwnershipBody::decode(kind, frame.raw_body()) {
                queued.push((kind, body.validity.bits()));
            }
        }
        true
    });
    queued
}

/// WITHHOLD-IS-AVAILABILITY over the wire: a failed store read leaves the owner's view current, so under a one-sided
/// store partition the withhold alone clears the serving and liveness bits. The PROBE answer before the withhold
/// asserts both and keeps the route Bound; the answer after it clears both and withdraws the route.
#[test]
fn a_withheld_owner_clears_serving_and_liveness_and_its_probe_answer_withdraws_the_route() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    use crate::failover::withhold::{M_US, W_US};
    struct Clock(std::rc::Rc<std::cell::Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    let asserted = Validity::SERVING | Validity::LIVE;
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        assert_eq!(scene.read(0, 9, 0).0, Some(Outcome::Missing));
        scene.reopen(0);
        let time = std::rc::Rc::new(std::cell::Cell::new(0));
        (scene.owner).set_serving_clock(Box::new(Clock(std::rc::Rc::clone(&time))));
        let now = scene.turn * 100;
        (scene.owner).authority_event(Event::Refresh { at: 0 }, now);
        observe(&mut scene, None, None, own.host);
        (scene.owner).authority_event(Event::ReadFailed { sent_at: 1 }, now);
        time.set(W_US + 1);
        for withheld in [false, true] {
            if withheld {
                let now = scene.turn * 100;
                let peer = Event::Peer {
                    read_at: Some(M_US + 2),
                };
                (scene.owner).authority_event(peer, now);
            }
            let report = scene.owner.authority_report();
            assert_eq!(
                (report.state, report.withdrawal, report.withheld),
                (State::Serving, None, withheld)
            );
            inject_query(&mut scene, Kind::Probe, None, true);
            scene.turns(4);
            let queued = queued_ownership(&mut scene);
            let bits = queued
                .iter()
                .find(|(kind, _)| *kind == Kind::WrongOwner)
                .map(|&(_, bits)| bits & asserted);
            let expected = if withheld { 0 } else { asserted };
            assert_eq!(bits, Some(expected), "withheld {withheld}: {queued:?}");
            let report = scene.clients[0].poll(scene.turn * 100);
            assert!(report.received > 0, "withheld {withheld}: {report:?}");
            assert_eq!(report.unrouted, 0, "withheld {withheld}: {report:?}");
            let expected = if withheld {
                HighWater::Candidate(own)
            } else {
                HighWater::Bound(own)
            };
            assert_eq!(
                scene.clients[0].routes().route(shard),
                Some(expected),
                "withheld {withheld}"
            );
        }
    });
}

#[test]
fn a_complete_that_arrives_after_the_route_upgrade_is_refused() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    use crate::net::geometry::FRAGMENT_LEN;
    use crate::net::put_tests::upload_within;
    scene(&PRINCIPALS, |mut scene| {
        let object = crate::net::owner_tests::payload(6 * FRAGMENT_LEN as usize, 7);
        let (at, serial) = upload_within(&mut scene, &object, 60_000);
        for index in 0..6 {
            let (header, body) = scene.fragment(at, serial, &object, index);
            scene.inject_edited(1, &header, &body, |_| {});
            scene.turns(2);
        }
        scene.turns(20);
        let old = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        let id = scene.clients[0]
            .get(
                crate::net::owner_tests::key(5),
                0,
                1 << 20,
                scene.turn * 100,
                30_000_000,
            )
            .unwrap();
        let crc = scene.owner.crc;
        let mut last = None;
        let mut bytes = Vec::new();
        while last.is_none() {
            assert!(scene.turn < 10_000, "the owner sends the last fragment");
            scene.clients[0].poll(scene.turn * 100);
            scene.turns(1);
            while let Some(fragment) = scene.clients[0].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
            scene.nets[0].borrow_mut().retain(0, |datagram| {
                let held = parse(crc, datagram, false).is_ok_and(|frame| {
                    let header = frame.header();
                    header.kind == Kind::Data && header.index + 1 == header.count
                });
                if held {
                    last = Some(datagram.to_vec());
                }
                !held
            });
        }
        for _ in 0..8 {
            scene.nets[0].borrow_mut().advance(scene.turn);
            scene.clients[0].poll(scene.turn * 100);
            while let Some(fragment) = scene.clients[0].take(id) {
                bytes.extend_from_slice(fragment.bytes());
            }
        }
        assert_eq!(
            scene.clients[0].outcome(id),
            None,
            "the GET waits on its last fragment"
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Bound(old))
        );
        assert_eq!(
            bytes,
            object[..5 * FRAGMENT_LEN as usize],
            "every DATA frame ahead of the last arrived under the bound route"
        );
        let successor = Tenure {
            host: Exhid::new([0xA5; 16]).unwrap(),
            ..two_above(old)
        };
        let deposed = OwnershipBody {
            shard,
            volume: Some(crate::net::ownership::Volume {
                name: "vol-0123456789abcdef0",
                state: WireState::Active,
            }),
            tenure: Some(successor),
            report_age_us: 0,
            responder: Some(old.host),
            validity: Validity::new(0).unwrap(),
        };
        let mut body = vec![0; deposed.encoded_len()];
        deposed.encode(Kind::Holder, &mut body).unwrap();
        let mut header = session_header(&mut scene, 0, Kind::Holder, body.len());
        header.sequence = scene.owner.sessions.next_sequence(PeerId(0)).unwrap();
        let holder = sealed(&scene, 0, &header, &body, true, Direction::OwnerToClient);
        {
            let mut link = scene.nets[0].borrow_mut();
            link.inject(0, &holder);
            link.inject(0, &last.unwrap());
            link.advance(scene.turn + 4);
        }
        let report = scene.clients[0].poll(scene.turn * 100);
        assert_eq!(
            report.unrouted, 1,
            "the route refuses the held DATA frame: {report:?}"
        );
        assert_eq!(
            scene.clients[0].outcome(id),
            Some(Outcome::Incomplete(Status::SessionMismatch))
        );
        assert_eq!(
            scene.clients[0].routes().route(shard),
            Some(HighWater::Candidate(successor))
        );
    });
}

/// A store outage after a current shard view is no deposition and no withdrawal. Reads that return no value and a
/// failed-read mark leave the tenure Serving with no flip request, the reply buffered before them is sent, and the
/// owner's Holder and its WrongOwner on the session still assert serving, so the client's route stays Bound.
#[test]
fn a_store_outage_keeps_the_tenure_serving_and_its_route_bound() {
    use super::super::fetch::Outcome;
    use crate::failover::route::HighWater;
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let own = tenure_of(token(&scene));
        let shard = token(&scene).shard;
        assert_eq!(scene.read(0, 9, 0).0, Some(Outcome::Missing));
        // Client 0's READY is the route's latest binding admission, so a not-serving answer to its PROBE would
        // withdraw the route.
        scene.reopen(0);
        let ready = ready_for(&scene, own);
        assert!(scene.owner.reply(ready));
        let sent = scene.owner.report.sent;
        for _ in 0..2 {
            observe(&mut scene, None, None, own.host);
            let now = scene.turn * 100;
            (scene.owner).authority_event(Event::ReadFailed { sent_at: now }, now);
        }
        let report = scene.owner.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Serving, None, None)
        );
        assert_eq!(scene.owner.waiting, 1, "the reply stays buffered");
        scene.polls(1);
        assert!(
            scene.owner.report.sent > sent,
            "the outage withholds no reply"
        );
        for (kind, answer) in [
            (Kind::WhoHolds, Kind::Holder),
            (Kind::Probe, Kind::WrongOwner),
        ] {
            inject_query(&mut scene, kind, None, true);
            scene.turns(4);
            let queued = queued_ownership(&mut scene);
            assert!(
                queued.contains(&(answer, Validity::ALL)),
                "{kind:?}: the owner answers with a {answer:?} asserting serving: {queued:?}"
            );
            let report = scene.clients[0].poll(scene.turn * 100);
            assert!(report.received > 0, "{kind:?}: {report:?}");
            assert_eq!(report.unrouted, 0, "{kind:?}: {report:?}");
            assert_eq!(
                scene.clients[0].routes().route(shard),
                Some(HighWater::Bound(own)),
                "the answer to {kind:?} during the outage keeps the binding"
            );
        }
    });
}

/// The refusal of a GET its client was asked for, `None` for an admitted one, which the client cancels, polls once so
/// that its CANCEL leaves, and retires ahead of the caller's next request, so the two take one wire slot in turn.
fn ended<'m>(
    get: Result<RequestId, super::super::client::GetRefused>,
    client: &mut crate::net::client::Client<'m, crate::net::link::LinkEnd<'m>>,
    now: u64,
) -> Option<super::super::client::GetRefused> {
    let id = match get {
        Ok(id) => id,
        Err(refused) => return Some(refused),
    };
    client.cancel(id);
    client.poll(now);
    assert!(client.retire(id), "the cancelled GET retires");
    None
}

#[test]
fn an_owner_answers_a_frame_of_another_version_and_its_answer_ends_no_opening() {
    use crate::net::frame_reference::VERSION;
    use crate::net::{OtherVersion, SessionState};
    for other in [VERSION - 1, VERSION + 1] {
        scene(&PRINCIPALS, |mut scene| {
            let recast = |bytes: &[u8], version: u16| {
                let mut out = bytes.to_vec();
                out[8..10].copy_from_slice(&version.to_be_bytes());
                out
            };
            let named = Some(OtherVersion {
                found: other,
                spoken: VERSION,
            });
            let to_owner = |scene: &mut Scene<'_, '_>, bytes: &[u8]| {
                scene.nets[0].borrow_mut().clear(0);
                scene.nets[0].borrow_mut().clear(1);
                scene.nets[0].borrow_mut().inject(1, bytes);
                scene.nets[0].borrow_mut().advance(scene.turn);
                scene.owner.poll(scene.turn * 100);
                let answers = scene.nets[0].borrow().pending(0);
                (answers, scene.nets[0].borrow().peek(0))
            };
            let to_client = |scene: &mut Scene<'_, '_>, bytes: &[u8]| {
                scene.nets[0].borrow_mut().clear(0);
                scene.nets[0].borrow_mut().inject(0, bytes);
                scene.nets[0].borrow_mut().advance(scene.turn);
                scene.clients[0].poll(scene.turn * 100)
            };
            // A purge on the active session meets an owner of the other version.
            scene.nets[0].borrow_mut().clear(1);
            let request = scene.clients[0]
                .invalidate(crate::net::owner_tests::key(5), 3, 5)
                .unwrap();
            let purge = scene.nets[0].borrow().peek(1).expect("the INVALIDATE");
            let mut answer = [0u8; 192];
            answer[..8].copy_from_slice(b"IMGNET01");
            answer[8..10].copy_from_slice(&VERSION.to_be_bytes());
            answer[12..14].copy_from_slice(&[0x00, 0xC0]);
            answer[40..56].copy_from_slice(&purge[40..56]);
            answer[56..64].copy_from_slice(&request.to_be_bytes());
            let before = scene.owner.report;
            let drawn = to_owner(&mut scene, &recast(&purge, other));
            assert_eq!(drawn, (1, Some(answer.to_vec())), "version {other}");
            let after = scene.owner.report;
            assert_eq!(
                (
                    after.other_version_frames() - before.other_version_frames(),
                    after.dropped - before.dropped,
                    after.sent - before.sent
                ),
                (1, 1, 1)
            );
            let report = to_client(&mut scene, &recast(&answer, other));
            assert_eq!(report.other_version, named);
            assert_eq!(scene.clients[0].take_invalidated(), None);
            assert_eq!(scene.clients[0].state(), SessionState::Active);
            // One answer a peer in 100 ms.
            scene.turn += 999;
            assert_eq!(to_owner(&mut scene, &recast(&purge, other)), (0, None));
            scene.turn += 1;
            let drawn = to_owner(&mut scene, &recast(&purge, other));
            assert_eq!(drawn, (1, Some(answer.to_vec())));
            // An answer is answered by nothing.
            scene.turn += 1_000;
            assert_eq!(to_owner(&mut scene, &recast(&answer, other)), (0, None));
            // An opening meets an owner of the other version.
            scene.turn += 1_000;
            scene.nets[0].borrow_mut().clear(1);
            scene.clients[0].session(scene.turn * 100);
            let _ = scene.clients[0].poll(scene.turn * 100);
            let mut hello = None;
            scene.nets[0].borrow_mut().retain(1, |bytes| {
                if bytes[10] == 1 {
                    hello = Some(bytes.to_vec());
                }
                false
            });
            let hello = hello.expect("the HELLO");
            assert_eq!(
                (hello[10], scene.clients[0].state()),
                (1, SessionState::Opening)
            );
            let (answers, answer) = to_owner(&mut scene, &recast(&hello, other));
            let answer = answer.expect("the owner's answer to the HELLO");
            assert_eq!(answers, 1);
            assert_eq!(
                (&answer[40..56], &answer[56..64]),
                (&hello[40..56], &[0; 8][..])
            );
            let mut stray = recast(&answer, other);
            stray[40] ^= 1;
            let report = to_client(&mut scene, &stray);
            assert_eq!(report.other_version, named);
            assert_eq!(
                scene.clients[0].state(),
                SessionState::Opening,
                "another nonce"
            );
            let report = to_client(&mut scene, &recast(&hello, other));
            assert_eq!(report.other_version, named);
            assert_eq!(
                scene.clients[0].state(),
                SessionState::Opening,
                "a tagged frame"
            );
            let report = to_client(&mut scene, &recast(&answer, other));
            assert_eq!(report.other_version, named);
            assert_eq!(
                (scene.clients[0].state(), scene.clients[0].bootstrap_sent()),
                (SessionState::Opening, 1),
                "an untagged header that repeats the nonce"
            );
            // The untagged header that repeats the nonce arrives two datagrams after the owner's CHALLENGE.
            let (answers, _) = to_owner(&mut scene, &hello);
            assert_eq!(answers, 1, "premise: the CHALLENGE");
            for behind in [&stray, &recast(&answer, other)] {
                scene.nets[0].borrow_mut().inject(0, behind);
            }
            scene.nets[0].borrow_mut().advance(scene.turn);
            let report = scene.clients[0].poll(scene.turn * 100);
            assert_eq!((report.accepted, report.other_version), (1, named));
            assert_eq!(
                (scene.clients[0].state(), scene.clients[0].bootstrap_sent()),
                (SessionState::Opening, 1),
                "the CONFIRM left"
            );
            let confirm = scene.nets[0].borrow().peek(1).expect("the CONFIRM");
            assert_eq!(to_owner(&mut scene, &confirm).0, 1, "premise: the READY");
            scene.nets[0].borrow_mut().advance(scene.turn);
            let _ = scene.clients[0].poll(scene.turn * 100);
            assert_eq!(scene.clients[0].state(), SessionState::Active);
        });
    }
}

/// The view of a range that follows the volume's leading shard. The volume's record names that shard, so the body
/// states the tenure live only behind a view that held its record at the tenure the range was followed under. A view
/// that lacks a record leaves the judgment as it stood, unless the volume's record beside it names a third shard,
/// which deposes as it deposes one owner of a whole volume.
#[test]
fn a_follower_s_body_states_its_tenure_by_the_leading_shard_s_record() {
    let _split = crate::host::plan::SplitVolumes::admitted();
    use crate::failover::flip::Followee;
    use crate::failover::identity::Split;
    use crate::failover::poll::Led;
    use crate::failover::records::Follow;
    scene(&PRINCIPALS, |mut scene| {
        let token = token(&scene);
        let leading = Shard::new(token.shard.get() + 1).unwrap();
        let ranged = |record: ShardRecord, index, under| ShardRecord {
            spare: None,
            follow: Some(Follow {
                leader: leading,
                range: Split::new(2, index).unwrap(),
                under,
            }),
            ..record
        };
        let record = shard_at(token, token.generation.get(), token.epoch.get() / 2);
        let own = ranged(record, 1, 4);
        let at = |attempts| {
            let leader = ShardRecord {
                shard: leading,
                attempts,
                ..record
            };
            ranged(leader, 0, 0)
        };
        let named = |shard| VolumeRecord {
            shard: Some(shard),
            ..volume_record("vol-0a", VolumeState::Active)
        };
        let followee = Followee::of(&own).unwrap();
        let mut view = |own: Option<ShardRecord>, leader: Option<ShardRecord>, volume| {
            let (shard_read, volume_read) = reads(own, Some(volume));
            let leader = leader.as_ref();
            let led = Led { followee, leader };
            let owner = &mut scene.owner;
            let cause = owner.ownership_view.observe(
                owner.volume.tenure(),
                VolumeId::new("vol-0a").unwrap(),
                (shard_read.as_ref(), Some(led)),
                volume_read.as_ref(),
                Some((record.owner, token.exhid)),
                0,
            );
            (cause, view_bits(&scene))
        };
        let live = (None, Validity::ALL);
        let steps = [
            (
                "no leader's record yet",
                Some(own),
                None,
                leading,
                (None, 0),
            ),
            ("the whole view", Some(own), Some(at(4)), leading, live),
            ("the leader's record unread", Some(own), None, leading, live),
            ("the own record unread", None, Some(at(4)), leading, live),
            ("both unread", None, None, leading, live),
            (
                "a later leading tenure",
                Some(own),
                Some(at(5)),
                leading,
                (None, 0),
            ),
            (
                "the whole view again",
                Some(own),
                Some(at(4)),
                leading,
                live,
            ),
            (
                "a third shard's name",
                None,
                None,
                Shard::new(99).unwrap(),
                (Some(Cause::Flipped), 0),
            ),
        ];
        for (name, own, leader, shard, seen) in steps {
            assert_eq!(view(own, leader, named(shard)), seen, "{name}");
        }
    });
}
