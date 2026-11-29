//! After every call, for every peer, `active + draining <= peer_cap`, and the sum over peers of
//! `active + draining` equals the live records. A draining request keeps its slot and its share until it is
//! released.
//!
//! Each test drives one `RequestTable` and a model of it side by side. The model is a list of the live requests
//! (handle, peer, draining, state); it decides what every call must return, and after every call the table's
//! census for each peer, its total census and a scan of its live slots are compared with the list.

use super::datagram::PeerId;
use super::requests::{PeerCensus, RequestCensus, RequestId, RequestPressure, RequestTable};

const PEERS: u16 = 3;
const PEER_CAP: u32 = 3;
/// Fewer slots than the three shares together, so the table's own pressure is reached too.
const SLOTS: u32 = 7;

/// One live request of the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Held {
    id: RequestId,
    peer: u16,
    draining: bool,
    state: u32,
}

/// The table under test beside the list of requests the model holds live.
struct Paired {
    table: RequestTable<u32>,
    held: Vec<Held>,
    calls: usize,
    next_state: u32,
}

impl Paired {
    fn new() -> Self {
        let table = RequestTable::new(SLOTS, PEERS, PEER_CAP);
        assert_eq!(
            (table.slots(), table.peers(), table.peer_cap()),
            (SLOTS, PEERS, PEER_CAP),
            "premise: the table's shape"
        );
        Self {
            table,
            held: Vec::new(),
            calls: 0,
            next_state: 100,
        }
    }

    /// The peer's census by the model.
    fn expected(&self, peer: u16) -> PeerCensus {
        let of_peer = self.held.iter().filter(|held| held.peer == peer);
        let draining = of_peer.clone().filter(|held| held.draining).count() as u32;
        PeerCensus {
            active: of_peer.count() as u32 - draining,
            draining,
        }
    }

    /// The check after one call: every peer's census, the share bound, the table's census and its live slots
    /// against the model.
    fn check(&mut self, call: &str) {
        self.calls += 1;
        let mut sum = 0;
        for peer in 0..PEERS {
            let census = self.table.peer_census(PeerId(peer));
            assert_eq!(
                census,
                self.expected(peer),
                "after {call}: peer {peer}'s census"
            );
            assert!(
                census.active + census.draining <= PEER_CAP,
                "after {call}: peer {peer} holds {census:?}, past its share of {PEER_CAP}"
            );
            sum += census.active + census.draining;
        }
        let draining = self.held.iter().filter(|held| held.draining).count() as u32;
        assert_eq!(
            self.table.census(),
            RequestCensus {
                active: self.held.len() as u32 - draining,
                draining,
                retired: 0,
            },
            "after {call}: the table's census"
        );
        let mut live: Vec<RequestId> = (0..self.table.high_water())
            .filter_map(|slot| self.table.live_id(slot))
            .collect();
        assert_eq!(
            sum as usize,
            live.len(),
            "after {call}: the shares sum to the live records"
        );
        let mut modelled: Vec<RequestId> = self.held.iter().map(|held| held.id).collect();
        live.sort_by_key(|id| id.wire());
        modelled.sort_by_key(|id| id.wire());
        assert_eq!(live, modelled, "after {call}: the live records");
        for held in &self.held {
            assert_eq!(
                (
                    self.table.peer(held.id),
                    self.table.draining(held.id),
                    self.table.get(held.id)
                ),
                (Some(PeerId(held.peer)), held.draining, Some(&held.state)),
                "after {call}: request {:?}",
                held.id
            );
        }
    }

    /// What the model says an admission for `peer` meets.
    fn pressure(&self, peer: u16) -> Option<RequestPressure> {
        let share = self.expected(peer);
        if share.active + share.draining >= PEER_CAP {
            Some(RequestPressure::Peer)
        } else if self.held.len() as u32 >= SLOTS {
            Some(RequestPressure::Table)
        } else {
            None
        }
    }

    /// One admission for `peer`, required to end as the model says. Returns the refusal, if any.
    fn admit(&mut self, peer: u16) -> Option<RequestPressure> {
        let state = self.next_state;
        self.next_state += 1;
        let expected = self.pressure(peer);
        assert_eq!(
            self.table.room(PeerId(peer)).err(),
            expected,
            "room for peer {peer} with {:?} of {PEER_CAP} held",
            self.expected(peer)
        );
        let refused = match self.table.admit(PeerId(peer), state) {
            Ok(id) => {
                assert!(
                    !self.held.iter().any(|held| held.id == id),
                    "admit for peer {peer} issued the live handle {id:?}"
                );
                self.held.push(Held {
                    id,
                    peer,
                    draining: false,
                    state,
                });
                None
            }
            Err((pressure, returned)) => {
                assert_eq!(returned, state, "a refusal returns the state it was given");
                Some(pressure)
            }
        };
        assert_eq!(
            refused,
            expected,
            "admit for peer {peer} with {:?} of {PEER_CAP} held",
            self.expected(peer)
        );
        self.check(&format!("admit for peer {peer}"));
        refused
    }

    /// Moves the model's request `at` to draining.
    fn drain(&mut self, at: usize) {
        let was_active = !self.held[at].draining;
        assert_eq!(
            self.table.begin_drain(self.held[at].id),
            was_active,
            "begin_drain"
        );
        self.held[at].draining = true;
        self.check(&format!("begin_drain of request {at}"));
    }

    /// Releases the model's request `at`, by `release` or by `discard`.
    fn release(&mut self, at: usize, discard: bool) {
        let held = self.held.remove(at);
        if discard {
            assert_eq!(
                self.table.discard(held.id),
                Some(PeerId(held.peer)),
                "discard"
            );
        } else {
            assert_eq!(self.table.release(held.id), Some(held.state), "release");
        }
        assert_eq!(
            self.table.get(held.id),
            None,
            "a released handle names nothing"
        );
        self.check(&format!("release of request {at}"));
    }

    /// The model's index of a request of `peer` that is draining, or active.
    fn one_of(&self, peer: u16, draining: bool) -> usize {
        self.held
            .iter()
            .position(|held| held.peer == peer && held.draining == draining)
            .expect("premise: the peer holds such a request")
    }
}

/// A peer whose share is full is refused as `Peer` while one, two and all three of its requests drain, and is
/// admitted again only after a release; another peer is admitted throughout.
#[test]
fn a_full_share_refuses_its_peer_however_many_requests_drain_until_one_is_released() {
    let mut paired = Paired::new();
    for _ in 0..PEER_CAP {
        assert_eq!(paired.admit(0), None);
    }
    assert_eq!(paired.admit(0), Some(RequestPressure::Peer), "three active");
    for draining in 1..=PEER_CAP {
        let at = paired.one_of(0, false);
        paired.drain(at);
        assert_eq!(
            paired.table.peer_census(PeerId(0)),
            PeerCensus {
                active: PEER_CAP - draining,
                draining
            },
            "premise: {draining} of peer 0's requests drain"
        );
        assert_eq!(
            paired.admit(0),
            Some(RequestPressure::Peer),
            "{draining} of three draining"
        );
        // The control: a peer with room is admitted in the same table state, and gives the slot back.
        assert_eq!(
            paired.admit(1),
            None,
            "peer 1 beside {draining} draining of peer 0"
        );
        let at = paired.one_of(1, false);
        paired.release(at, draining % 2 == 0);
    }

    // One draining request released: exactly one admission fits, and the next is refused again.
    let at = paired.one_of(0, true);
    paired.release(at, false);
    assert_eq!(paired.admit(0), None, "after one release");
    assert_eq!(
        paired.admit(0),
        Some(RequestPressure::Peer),
        "two draining, one active"
    );

    // A second begin_drain of a draining request changes nothing.
    let at = paired.one_of(0, true);
    paired.drain(at);
    assert_eq!(paired.admit(0), Some(RequestPressure::Peer));

    // Every request of peer 0 released: its whole share is free again.
    while paired.held.iter().any(|held| held.peer == 0) {
        let at = paired.one_of(
            0,
            paired
                .held
                .iter()
                .any(|held| held.peer == 0 && held.draining),
        );
        paired.release(at, true);
    }
    for _ in 0..PEER_CAP {
        assert_eq!(paired.admit(0), None);
    }
    assert_eq!(paired.admit(0), Some(RequestPressure::Peer));
}

/// With two shares full and one request more, the seven slots are all live: the third peer is refused as
/// `Table` while it has share left, and a full peer is still refused as `Peer`, draining or not.
#[test]
fn table_pressure_and_peer_pressure_are_told_apart_with_draining_requests() {
    let mut paired = Paired::new();
    for peer in [0, 1] {
        for _ in 0..PEER_CAP {
            assert_eq!(paired.admit(peer), None);
        }
    }
    assert_eq!(paired.admit(2), None);
    for at in 0..paired.held.len() {
        paired.drain(at);
    }
    assert_eq!(paired.admit(2), Some(RequestPressure::Table));
    assert_eq!(paired.admit(0), Some(RequestPressure::Peer));
    assert_eq!(paired.admit(1), Some(RequestPressure::Peer));

    // A release by peer 0 frees a slot for peer 2 and a share for peer 0, one admission between them.
    let at = paired.one_of(0, true);
    paired.release(at, false);
    assert_eq!(paired.admit(2), None);
    assert_eq!(paired.admit(0), Some(RequestPressure::Table));
    assert_eq!(paired.admit(1), Some(RequestPressure::Peer));
}

/// SplitMix64, the test's own source of a fixed history.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Three fixed seeds of 4000 calls each: admissions, drains and releases for three peers, every call compared
/// with the model. Each history must meet a full share made only of draining requests and both refusals.
#[test]
fn seeded_histories_keep_every_share_and_the_total_after_every_call() {
    for seed in [1u64, 0xD5A1_0128, 0x5EED_0003] {
        let mut rng = seed;
        let mut paired = Paired::new();
        let (mut peer_refusals, mut table_refusals, mut all_draining_refusals) = (0, 0, 0);
        for _ in 0..4000 {
            let draw = next(&mut rng);
            let (kind, pick) = (draw % 10, (draw >> 8) as usize);
            match kind {
                0..=4 => {
                    let peer = (pick % usize::from(PEERS)) as u16;
                    let share = paired.expected(peer);
                    match paired.admit(peer) {
                        Some(RequestPressure::Peer) => {
                            peer_refusals += 1;
                            all_draining_refusals += usize::from(share.draining == PEER_CAP);
                        }
                        Some(RequestPressure::Table) => table_refusals += 1,
                        None => {}
                    }
                }
                5..=7 if !paired.held.is_empty() => paired.drain(pick % paired.held.len()),
                8..=9 if !paired.held.is_empty() => {
                    paired.release(pick % paired.held.len(), draw >> 40 & 1 == 1);
                }
                _ => {}
            }
        }
        assert!(
            peer_refusals > 0 && table_refusals > 0 && all_draining_refusals > 0,
            "premise, seed {seed:#x}: {peer_refusals} peer refusals, {table_refusals} table refusals, \
             {all_draining_refusals} refusals of a peer whose whole share was draining"
        );
        assert!(
            paired.calls >= 3000,
            "premise, seed {seed:#x}: {} calls checked",
            paired.calls
        );
    }
}
