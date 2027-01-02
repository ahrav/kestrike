//! The poll report's count of accepted datagrams, at each of the four places `Client::receive_batch` counts a datagram as dropped or not.
//!
//! Every case opens a session with the test owner over a simulated link whose client end can relabel the datagrams of one receive, queues datagrams toward the client with `Net::inject`, and polls once. The acceptable datagram is an ERROR of the standing session at the owner's next sequence for a request the client never made: the session table and the shard route admit it, the fetch core finds no request for it, and the client accepts it once. A second copy of it is a datagram the replay window refuses.
//!
//! A receive verifies datagrams two at a time, so a datagram is counted at one of four places: alone, as the first behind a partner that does not parse, and as the first and as the second of a verified pair. The first case reaches each place with a datagram the client accepts, the second gives a poll each class of datagram the client drops, and the third leaves a frame unsent. In every poll that leaves no frame unsent the accepted and the dropped datagrams sum to the received ones.

use super::*;

use super::super::client::PollReport;
use super::super::link::Net;

/// How the next receive of a [`Relabelled`] end reports one datagram of its batch.
#[derive(Debug, Clone, Copy)]
enum Label {
    /// As the link delivered it: from the owner, whole.
    Owner,
    /// From a peer that is not the owner.
    Stranger,
    /// Longer than its receive buffer.
    Truncated,
}

/// A simulated end whose next receive reports its datagrams as the shared labels say, by position.
struct Relabelled<'a> {
    end: LinkEnd<'a>,
    /// The labels of the next receive's datagrams; a datagram past the list keeps the link's report. Each receive empties the list.
    labels: Rc<RefCell<Vec<Label>>>,
}

impl<'a> Datagrams<'a> for Relabelled<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let got = self.end.receive(pool, into, meta)?;
        let labels = std::mem::take(&mut *self.labels.borrow_mut());
        for (meta, label) in meta.iter_mut().take(got).zip(labels) {
            match label {
                Label::Owner => {}
                Label::Stranger => meta.peer = Some(PeerId(1)),
                Label::Truncated => meta.truncated = true,
            }
        }
        Ok(got)
    }

    fn rx_ring(&self) -> u32 {
        self.end.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.end.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.end.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.end.send(batch)
    }
}

/// A client with an active session, its test owner and the link between them, with nothing in flight.
struct Scene<'m> {
    client: Client<'m, Relabelled<'m>>,
    owner: Owner,
    owner_end: LinkEnd<'m>,
    net: Rc<RefCell<Net<'m>>>,
    labels: Rc<RefCell<Vec<Label>>>,
    turn: u64,
}

impl<'m> Scene<'m> {
    fn active(pool: &'m PacketPool<'m>, releases: &'m Releases, seed: u64) -> Self {
        let (client_end, owner_end, net) = network(64, 8400, seed, [Faults::default(); 2]);
        let labels = Rc::new(RefCell::new(Vec::new()));
        let end = Relabelled {
            end: client_end,
            labels: labels.clone(),
        };
        let mut scene = Self {
            client: client(pool, releases, end),
            owner: Owner::new(vec![]),
            owner_end,
            net,
            labels,
            turn: 0,
        };
        scene.open();
        scene
    }

    fn now(&self) -> u64 {
        self.turn * 100
    }

    /// Opens a session beside the standing one, if any, and turns both ends until the client is active under a new epoch and nothing is in flight toward it.
    fn open(&mut self) {
        let before = self.client.session_epoch();
        self.client.session(self.now());
        let Self {
            client,
            owner,
            owner_end,
            net,
            turn,
            ..
        } = self;
        *turn = drive(client, owner, owner_end, net, *turn, 1_000, |client| {
            active(client) && client.session_epoch() != before
        });
        *turn = drive(client, owner, owner_end, net, *turn, 8, |_| false);
        assert!(
            active(&mut self.client) && self.client.session_epoch() != before,
            "premise: a new session is active"
        );
        assert_eq!(
            self.net.borrow().pending(0),
            0,
            "premise: nothing in flight"
        );
    }

    /// An ERROR of the standing session at the owner's next sequence, for a request the client never made.
    fn error(&mut self) -> Vec<u8> {
        let (owner_nonce, client_nonce) = self.owner.sessions.nonces(PeerId(0)).unwrap();
        let error = Header {
            kind: Kind::Error,
            principal: PRINCIPAL,
            key_epoch: 1,
            owner_nonce,
            client_nonce,
            sequence: self.owner.sessions.next_sequence(PeerId(0)).unwrap(),
            epoch: self.client.session_epoch().unwrap(),
            status: Status::Missing as u16,
            ..header(Kind::Error, 3 << 48 | 1, [9; 32])
        };
        let (crc, ring) = (self.owner.crc, &self.owner.ring);
        sealed_header(crc, ring, &error, [&[], &[]], Direction::OwnerToClient).to_vec()
    }

    /// Queues `datagrams` toward the client in order, each under its label, and polls once.
    fn poll_labelled(&mut self, datagrams: &[(&[u8], Label)]) -> PollReport {
        for (bytes, _) in datagrams {
            self.net.borrow_mut().inject(0, bytes);
        }
        *self.labels.borrow_mut() = datagrams.iter().map(|(_, label)| *label).collect();
        self.client.poll(self.now())
    }

    /// What a poll that receives `datagrams` as the link delivers them counts as received, accepted and dropped.
    fn counted(&mut self, datagrams: &[&[u8]]) -> Counts {
        let labelled: Vec<_> = (datagrams.iter().map(|bytes| (*bytes, Label::Owner))).collect();
        self.counted_labelled(&labelled)
    }

    /// [`counted`](Self::counted) with each datagram under its label.
    fn counted_labelled(&mut self, datagrams: &[(&[u8], Label)]) -> Counts {
        let report = self.poll_labelled(datagrams);
        assert_eq!(report.sent, 0, "premise: the poll had no frame to send");
        (report.received, report.accepted, report.dropped)
    }
}

/// What one poll counted as received, as accepted and as dropped.
type Counts = (u32, u32, u32);

/// Bytes that parse as no frame.
const UNPARSEABLE: [u8; 40] = [0xA5; 40];

/// Requires that the polls of `seen`, each named, counted what `expected` states, all rows compared at once, and that in each of them, a poll that left no frame unsent, the accepted and the dropped datagrams sum to the received ones.
fn judge(seen: &[(&str, Counts)], expected: &[(&str, Counts)]) {
    assert_eq!(
        seen, expected,
        "what each poll received, accepted and dropped"
    );
    for (poll, (received, accepted, dropped)) in seen {
        assert_eq!(accepted + dropped, *received, "{poll}");
    }
}

/// A datagram the client accepts counts once at each of the four places a receive counts one: alone, as the first behind a partner that does not parse, and as the first and as the second of a verified pair. A pair of two accepted datagrams counts 2, a pair with one refused counts the other alone in either position, and a refused datagram at any of the four places counts as dropped and not as accepted.
#[test]
fn a_poll_counts_each_datagram_it_did_not_drop_as_accepted_at_each_of_its_four_counts() {
    let (pool, releases) = (receive_pool(), releases());
    let mut scene = Scene::active(&pool, &releases, 21);
    let mut seen = Vec::new();
    let alone = scene.error();
    seen.push(("one datagram alone", scene.counted(&[&alone])));
    // `alone` is admitted from here on, so each further copy of it is one the replay window refuses.
    let fresh = scene.error();
    let first_only = scene.counted(&[&fresh, &alone]);
    seen.push(("a verified pair, the first alone accepted", first_only));
    let fresh = scene.error();
    let second_only = scene.counted(&[&alone, &fresh]);
    seen.push(("a verified pair, the second alone accepted", second_only));
    let (first, second) = (scene.error(), scene.error());
    let both = scene.counted(&[&first, &second]);
    seen.push(("a verified pair, both accepted", both));
    let fresh = scene.error();
    let lone_first = scene.counted(&[&fresh, &UNPARSEABLE]);
    seen.push(("a first behind a partner that does not parse", lone_first));
    let refused_first = scene.counted(&[&alone, &UNPARSEABLE]);
    seen.push(("a refused first behind such a partner", refused_first));
    let neither = scene.counted(&[&alone, &first]);
    seen.push(("a verified pair, both refused", neither));
    let (first, second, third) = (scene.error(), scene.error(), scene.error());
    let three = scene.counted(&[&first, &second, &third]);
    seen.push(("a verified pair and a third alone", three));
    judge(
        &seen,
        &[
            ("one datagram alone", (1, 1, 0)),
            ("a verified pair, the first alone accepted", (2, 1, 1)),
            ("a verified pair, the second alone accepted", (2, 1, 1)),
            ("a verified pair, both accepted", (2, 2, 0)),
            ("a first behind a partner that does not parse", (2, 1, 1)),
            ("a refused first behind such a partner", (2, 0, 2)),
            ("a verified pair, both refused", (2, 0, 2)),
            ("a verified pair and a third alone", (3, 3, 0)),
        ],
    );
    // The relabelled end gives each datagram the link handed the client's end, and so does a second one over that end's side.
    let drawn = scene.net.borrow().report(0).delivered;
    assert_eq!(scene.client.transport().rx_drawn(), drawn);
    let (end, labels) = (scene.client.transport().end.rejoin(), scene.labels.clone());
    rx_drawn_stands(&mut Relabelled { end, labels }, &pool, drawn);
}

/// A poll accepts nothing of an empty receive, and nothing of a datagram of a class the client drops, which it still counts as received: another peer's, a truncated one, one that does not parse, one whose tag fails, a copy the replay window refuses and a frame of an earlier session. The datagram relabelled, truncated and forged is one the client accepts as the owner sent it, and a frame of the standing session is accepted where one of the session before it is not.
#[test]
fn a_poll_accepts_nothing_of_an_empty_receive_or_of_a_datagram_the_client_drops() {
    let (pool, releases) = (receive_pool(), releases());
    let mut scene = Scene::active(&pool, &releases, 22);
    let mut seen = vec![("an empty receive", scene.counted(&[]))];
    let fresh = scene.error();
    let strangers = scene.counted_labelled(&[(&fresh, Label::Stranger)]);
    seen.push(("another peer's", strangers));
    let truncated = scene.counted_labelled(&[(&fresh, Label::Truncated)]);
    seen.push(("a truncated one", truncated));
    seen.push(("one that does not parse", scene.counted(&[&UNPARSEABLE])));
    let mut forged = fresh.clone();
    forged[HEADER_LEN - 1] ^= 1;
    let parses = parse(Crc32c::detect(), &forged, false).is_ok();
    seen.push(("one whose tag fails", scene.counted(&[&forged])));
    seen.push((
        "the same datagram as the owner sent it",
        scene.counted(&[&fresh]),
    ));
    seen.push(("a copy the replay window refuses", scene.counted(&[&fresh])));
    // A frame of the standing session, kept back until a later session stands.
    let earlier = scene.error();
    scene.open();
    seen.push(("a frame of an earlier session", scene.counted(&[&earlier])));
    let standing = scene.error();
    seen.push((
        "a frame of the standing session",
        scene.counted(&[&standing]),
    ));
    assert!(
        parses,
        "premise: the frame with one tag bit changed still parses"
    );
    judge(
        &seen,
        &[
            ("an empty receive", (0, 0, 0)),
            ("another peer's", (1, 0, 1)),
            ("a truncated one", (1, 0, 1)),
            ("one that does not parse", (1, 0, 1)),
            ("one whose tag fails", (1, 0, 1)),
            ("the same datagram as the owner sent it", (1, 1, 0)),
            ("a copy the replay window refuses", (1, 0, 1)),
            ("a frame of an earlier session", (1, 0, 1)),
            ("a frame of the standing session", (1, 1, 0)),
        ],
    );
}

/// A frame left unsent counts as dropped and not as accepted: the poll whose BEGIN finds the send sequence spent counts one dropped beside nothing received, and beside one datagram it received and accepted, where the accepted and the dropped then pass the received by that frame.
#[test]
fn a_frame_left_unsent_counts_as_dropped_and_leaves_the_accepted_count() {
    for datagram in [false, true] {
        let (pool, releases) = (receive_pool(), releases());
        let mut scene = Scene::active(&pool, &releases, 23);
        let fresh = scene.error();
        let now = scene.now();
        let put = (scene.client)
            .put([2; 32], CacheVersion(0), now, 1_000_000)
            .unwrap();
        scene.client.sessions_mut().set_send(PeerId(0), u64::MAX);
        let report = if datagram {
            scene.poll_labelled(&[(&fresh, Label::Owner)])
        } else {
            scene.poll_labelled(&[])
        };
        let arrived = u32::from(datagram);
        assert_eq!(
            (
                report.received,
                report.accepted,
                report.dropped,
                report.sent
            ),
            (arrived, arrived, 1, 0),
            "the BEGIN past the sequence, beside {arrived} accepted: {report:?}"
        );
        assert_eq!(
            scene.client.put_outcome(put),
            Some(UploadOutcome::NotStarted)
        );
    }
}

#[test]
fn a_poll_names_the_last_owner_datagram_of_another_version_at_either_place_of_a_pair() {
    let (pool, releases) = (receive_pool(), releases());
    let mut scene = Scene::active(&pool, &releases, 23);
    let versioned = |bytes: Vec<u8>, version: u16| {
        let mut bytes = bytes;
        bytes[8..10].copy_from_slice(&version.to_be_bytes());
        bytes
    };
    let third = versioned(scene.error(), 3);
    let whole = scene.error();
    let fourth = versioned(scene.error(), 4);
    let second = versioned(scene.error(), 2);
    for bytes in [&third, &fourth, &second] {
        let found = u16::from_be_bytes([bytes[8], bytes[9]]);
        assert_eq!(
            parse(Crc32c::detect(), bytes, false).err(),
            Some(super::super::frame::FrameError::Version { found }),
            "premise: the datagram fails for its version"
        );
    }
    let report = scene.poll_labelled(&[
        (&third, Label::Owner),
        (&whole, Label::Owner),
        (&fourth, Label::Owner),
        (&second, Label::Stranger),
    ]);
    assert_eq!(
        (report.received, report.accepted, report.dropped),
        (4, 1, 3),
        "one poll receives all four and accepts the version 5 frame"
    );
    assert_eq!(
        report.other_version,
        Some(super::super::frame::OtherVersion {
            found: 4,
            spoken: 5
        }),
        "the owner's last such datagram, the partner of the accepted frame, and no stranger's"
    );
    for at in 0..2 {
        let (other, good) = (versioned(scene.error(), 3), scene.error());
        let mut pair = [(&good[..], Label::Owner); 2];
        pair[at].0 = &other;
        let report = scene.poll_labelled(&pair);
        assert_eq!(
            (
                report.received,
                report.accepted,
                report.dropped,
                report.other_version.map(|version| version.found)
            ),
            (2, 1, 1, Some(3)),
            "the one datagram of another version at place {at} of its pair"
        );
    }
    assert_eq!(scene.poll_labelled(&[]).other_version, None);
}
