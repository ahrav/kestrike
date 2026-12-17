//! Each row checks the client's shard route after a displaced or stale owner replies with a Holder.
//!
//! Each row supplies successive shard and volume record reads to one production `Owner` through
//! `Owner::observe_shard_view` with `None` as the binding argument. The row sends that owner one WHO HOLDS
//! request, and the scene's production client merges the Holder from the link.
//!
//! Each row checks four rules. `L` denotes the owner's tenure in the final shard record:
//!
//! - LIVE-KEPT: a route that is Bound or Candidate at `L` before the reply equals the route after the reply.
//! - MONOTONE: the client preserves or increases the route's `(g, a)` and retains an established route.
//! - NO-DEPOSED: when the route holds a `(g, a)` above `D`'s, the table refuses a response under `D`.
//! - LIVE-BINDS: after the reply, a READY at `L` binds the route.

use std::collections::BTreeMap;

use super::client::route::tests::table;
use super::client::route::{Receiver, ShardRoutes};
use super::frame::{Kind, parse};
use super::owner_tenure_tests::{
    install_view, query_body, session_header, shard_at, token, volume_record,
};
use super::owner_tests::PRINCIPALS;
use super::owner_view::tenure_of;
use super::ownership::{ActivatedEpoch, OwnershipBody, Shard, Tenure};
use super::put_tests::{Scene, scene};
use crate::failover::identity::Exhid;
use crate::failover::records::{Host, ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::failover::route::{FrameKind, HighWater, HolderFrame};
use crate::failover::serving::Token;
use crate::storage::Crc32c;
use crate::storage::store::{Key as StoreKey, sim::Shared};

/// `OWN` identifies the replying owner's volume at tenure `D`.
const OWN: &str = "vol-0a";

/// `NEXT` identifies the volume a flip activates.
const NEXT: &str = "vol-0b";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum World {
    /// Another host took the volume over at the next attempt.
    TakenOver,
    /// The owner's host activated the next attempt under the attachment the replying process holds.
    SameAttachment,
    /// The owner's host activated the next attempt under a later attachment, which has its own host identifier.
    NewAttachment,
    /// The shard flipped to a volume on another host, whose owner activated its first attempt.
    FlipElsewhere,
    /// The shard flipped to a volume on the owner's own host, whose process activated its first attempt.
    FlipHome,
}

const WORLDS: [World; 5] = [
    World::TakenOver,
    World::SameAttachment,
    World::NewAttachment,
    World::FlipElsewhere,
    World::FlipHome,
];

impl World {
    fn flips(self) -> bool {
        matches!(self, Self::FlipElsewhere | Self::FlipHome)
    }

    /// The shard records of the history in order, the owner's own record first.
    fn records(self, token: Token) -> Vec<ShardRecord> {
        let (g, e) = (token.generation.get(), token.epoch.get() / 2);
        let own = shard_at(token, g, e);
        let other = Host::new(99).unwrap();
        let flipped = |owner: Host, attempts: u32| ShardRecord {
            active: VolumeId::new(NEXT).unwrap(),
            owner,
            spare: None,
            ..shard_at(token, g + 1, attempts)
        };
        match self {
            Self::TakenOver => vec![
                own,
                ShardRecord {
                    owner: other,
                    ..shard_at(token, g, e + 1)
                },
            ],
            Self::SameAttachment | Self::NewAttachment => vec![own, shard_at(token, g, e + 1)],
            Self::FlipElsewhere => vec![own, flipped(other, 0), flipped(other, 1)],
            Self::FlipHome => vec![own, flipped(own.owner, 0), flipped(own.owner, 1)],
        }
    }

    /// The tenure of the history's last record: its `(g, 2E)` under the host identifier of the attachment that
    /// activated it.
    fn live(self, token: Token) -> Tenure {
        let last = *self.records(token).last().unwrap();
        let host = match self {
            Self::SameAttachment => token.exhid,
            Self::TakenOver | Self::FlipElsewhere => Exhid::new([0x55; 16]).unwrap(),
            Self::FlipHome => Exhid::new([0x66; 16]).unwrap(),
            Self::NewAttachment => Exhid::new([0x77; 16]).unwrap(),
        };
        Tenure {
            generation: last.generation,
            epoch: ActivatedEpoch::new(2 * last.attempts).unwrap(),
            host,
        }
    }
}

/// One observation: the index of the shard record the shard read returned, and the state the own volume's read
/// returned. `None` is a read that returned no value.
type Step = (Option<usize>, Option<VolumeState>);

/// The observations a history offers at one step.
fn steps(world: World, records: usize) -> Vec<Step> {
    let mut volumes = vec![None, Some(VolumeState::Active)];
    if world.flips() {
        volumes.push(Some(VolumeState::Retired));
    }
    let shards = (0..records).map(Some).chain([None]);
    shards
        .flat_map(|shard| volumes.iter().map(move |volume| (shard, *volume)))
        .collect()
}

/// Every sequence of one to `length` observations.
fn sequences(world: World, records: usize, length: usize) -> Vec<Vec<Step>> {
    let alphabet = steps(world, records);
    let mut all = Vec::new();
    let mut layer: Vec<Vec<Step>> = vec![Vec::new()];
    for _ in 0..length {
        layer = layer
            .iter()
            .flat_map(|prefix| {
                alphabet.iter().map(move |step| {
                    let mut next = prefix.clone();
                    next.push(*step);
                    next
                })
            })
            .collect();
        all.extend(layer.iter().cloned());
    }
    all
}

fn observe(
    scene: &mut Scene<'_, '_>,
    shard: Option<ShardRecord>,
    volume: Option<VolumeRecord>,
    binding: Option<(Host, Exhid)>,
) {
    let store = Shared::new();
    let mut client = crate::storage::store_tests::client(&store);
    let shard_read = shard.map(|record| client.create_shard(record).unwrap());
    let volume_read = volume.map(|record| {
        client
            .create(StoreKey::Volume(record.volume), record)
            .unwrap()
    });
    scene.owner.observe_shard_view(
        VolumeId::new(OWN).unwrap(),
        shard_read.as_ref(),
        volume_read.as_ref(),
        binding,
        scene.turn * 100,
    );
}

/// Sends one authentic WHO HOLDS from peer 0 and returns the owner's Holder datagram, which stays on the link.
fn ask(scene: &mut Scene<'_, '_>, shard: Shard) -> Option<Vec<u8>> {
    let body = query_body(Kind::WhoHolds, shard, None);
    let header = session_header(scene, 0, Kind::WhoHolds, body.len());
    scene.inject_edited(0, &header, &body, |_| {});
    scene.polls(1);
    scene.nets[0].borrow_mut().clear(1);
    scene.turns(2);
    let crc = Crc32c::detect();
    let mut replies = Vec::new();
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        let holder =
            parse(crc, bytes, false).is_ok_and(|frame| frame.header().kind == Kind::Holder);
        if holder {
            replies.push(bytes.to_vec());
        }
        true
    });
    assert!(replies.len() <= 1, "one Holder answers one WHO HOLDS");
    replies.pop()
}

fn order(route: Option<HighWater>) -> Option<(u64, u32)> {
    route.map(|route| (route.generation().get(), route.epoch().get()))
}

fn above(route: Option<HighWater>, tenure: Tenure) -> bool {
    order(route).is_some_and(|held| held > (tenure.generation.get(), tenure.epoch.get()))
}

/// The route's state as one word of a row line.
fn word(route: Option<HighWater>, displaced: Tenure, live: Tenure) -> &'static str {
    let at = |tenure: Tenure| {
        if tenure == displaced {
            "D"
        } else if tenure == live {
            "L"
        } else if (tenure.generation, tenure.epoch) == (live.generation, live.epoch) {
            "L-other-host"
        } else {
            "other"
        }
    };
    match route {
        None => "none",
        Some(HighWater::Bound(tenure)) => match at(tenure) {
            "D" => "bound-D",
            "L" => "bound-L",
            "L-other-host" => "bound-L-other-host",
            _ => "bound-other",
        },
        Some(HighWater::Candidate(tenure)) => match at(tenure) {
            "D" => "candidate-D",
            "L" => "candidate-L",
            "L-other-host" => "candidate-L-other-host",
            _ => "candidate-other",
        },
        Some(HighWater::Dark { .. }) => "dark",
        Some(HighWater::Conflict { .. }) => "conflict",
    }
}

/// The table's state when the Holder arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Start {
    /// The scene's client holds the route Bound at `D`.
    BoundDisplaced,
    /// Another session of the application bound the route at `L`.
    BoundLive,
    /// An ownership frame raised the route to a Candidate at `L`.
    CandidateLive,
}

const STARTS: [Start; 3] = [
    Start::BoundDisplaced,
    Start::BoundLive,
    Start::CandidateLive,
];

/// One row's readings.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The Holder's validity bits, its volume state as the wire carries it, and its tenure.
    said: Option<(u8, Option<u8>, Option<Tenure>)>,
    before: Option<HighWater>,
    after: Option<HighWater>,
    /// A response under `D` is admitted after the reply.
    deposed_admitted: bool,
    /// A READY at `L` binds the route after the reply.
    live_binds: bool,
    /// The route after that READY.
    bound: Option<HighWater>,
    datagram: Option<Vec<u8>>,
}

/// Runs one row and returns its readings with `D` and `L`.
fn row(world: World, sequence: &[Step], start: Start) -> (Row, Tenure, Tenure) {
    row_with(world, sequence, start, false)
}

/// [`row`]; with `bound`, each observation passes the attachment's host identifier of the host its shard read names
/// owner.
fn row_with(world: World, sequence: &[Step], start: Start, bound: bool) -> (Row, Tenure, Tenure) {
    let mut out = None;
    scene(&PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let token = token(&scene);
        let (displaced, live) = (tenure_of(token), world.live(token));
        let shard = token.shard;
        let records = world.records(token);
        let routes = std::sync::Arc::clone(scene.clients[0].routes());
        assert_eq!(
            routes.route(shard),
            Some(HighWater::Bound(displaced)),
            "premise: the scene's client holds the route Bound at the owner's tenure"
        );
        for (read, state) in sequence {
            let shard_read = read.map(|at| records[at]);
            let volume_read = state.map(|state| volume_record(OWN, state));
            let binding = read.filter(|_| bound).map(|at| {
                let host = if at == 0 { token.exhid } else { live.host };
                (records[at].owner, host)
            });
            observe(&mut scene, shard_read, volume_read, binding);
        }
        match start {
            Start::BoundDisplaced => {}
            Start::BoundLive => assert!(routes.ready(shard, live, None), "premise: L binds"),
            Start::CandidateLive => {
                let frame = HolderFrame {
                    tenure: live,
                    kind: FrameKind::Candidate,
                };
                routes.observe(shard, frame);
            }
        }
        let before = routes.route(shard);
        let datagram = ask(&mut scene, shard);
        let said = datagram.as_ref().map(|bytes| {
            let frame = parse(Crc32c::detect(), bytes, false).unwrap();
            let body = OwnershipBody::decode(Kind::Holder, frame.raw_body()).unwrap();
            let state = body.volume.map(|volume| volume.state as u8);
            (body.validity.bits(), state, body.tenure)
        });
        scene.nets[0].borrow_mut().advance(scene.turn);
        scene.clients[0].poll(scene.turn * 100);
        let after = routes.route(shard);
        let deposed_admitted = routes.admit(shard, displaced, || None);
        let live_binds = routes.ready(shard, live, None);
        out = Some((
            Row {
                said,
                before,
                after,
                deposed_admitted,
                live_binds,
                bound: routes.route(shard),
                datagram,
            },
            displaced,
            live,
        ));
    });
    out.expect("the scene ran")
}

/// The Holder names `L`'s `(g, a)` under a host identifier other than `L`'s.
fn misnamed(row: &Row, live: Tenure) -> bool {
    let named = row.said.and_then(|(_, _, tenure)| tenure);
    named.is_some_and(|tenure| {
        (tenure.generation, tenure.epoch) == (live.generation, live.epoch)
            && tenure.host != live.host
    })
}

fn conflict_at(route: Option<HighWater>, tenure: Tenure) -> bool {
    route
        == Some(HighWater::Conflict {
            generation: tenure.generation,
            epoch: tenure.epoch,
        })
}

/// The sequence length each history is swept to.
fn length(world: World) -> usize {
    if world.flips() { 3 } else { 4 }
}

/// The history's records, read from a scene's token.
fn record_count(world: World) -> usize {
    let mut count = 0;
    scene(&PRINCIPALS, |scene| {
        count = world.records(token(&scene)).len()
    });
    count
}

#[test]
fn a_stale_owners_holder_leaves_a_route_at_the_live_tenure_except_under_a_new_attachment() {
    let mut lines: BTreeMap<String, u64> = BTreeMap::new();
    let (mut rows, mut broken) = (0_u64, 0_u64);
    for world in WORLDS {
        for sequence in sequences(world, record_count(world), length(world)) {
            for start in STARTS {
                let (row, displaced, live) = row(world, &sequence, start);
                rows += 1;
                let context = format!("{world:?} {sequence:?} {start:?}: {row:?}");
                assert!(order(row.after) >= order(row.before), "MONOTONE: {context}");
                assert!(
                    row.before.is_none() || row.after.is_some(),
                    "MONOTONE: {context}"
                );
                if above(row.after, displaced) {
                    assert!(!row.deposed_admitted, "NO-DEPOSED: {context}");
                }
                let stale_name = misnamed(&row, live);
                if stale_name {
                    broken += 1;
                    assert_eq!(world, World::NewAttachment, "{context}");
                    assert!(!row.live_binds, "{context}");
                    assert!(conflict_at(row.bound, live), "{context}");
                    if start == Start::BoundLive {
                        assert!(conflict_at(row.after, live), "{context}");
                    }
                } else {
                    if start != Start::BoundDisplaced {
                        assert_eq!(row.after, row.before, "LIVE-KEPT: {context}");
                    }
                    assert!(row.live_binds, "LIVE-BINDS: {context}");
                    assert_eq!(row.bound, Some(HighWater::Bound(live)), "{context}");
                }
                let said = match row.said {
                    None => "no-holder".to_owned(),
                    Some((bits, state, tenure)) => {
                        let names = match tenure {
                            None => "none",
                            Some(tenure) if tenure == displaced => "D",
                            Some(tenure) if tenure == live => "L",
                            Some(_) if stale_name => "L-under-own-host",
                            Some(_) => "other",
                        };
                        format!("bits={bits} volume={state:?} names={names}")
                    }
                };
                let line = format!(
                    "{world:?} {start:?} holder[{said}] {}->{} live-binds={}",
                    word(row.before, displaced, live),
                    word(row.after, displaced, live),
                    row.live_binds
                );
                *lines.entry(line).or_default() += 1;
            }
        }
    }
    for (line, count) in &lines {
        println!("ROW {count:>5} {line}");
    }
    println!("ROWS {rows} stale-name {broken}");
    assert!(broken > 0, "the new attachment's rows ran");
}

/// The Holder of a row merged by `ShardRoutes::reply` into a table that starts with no route, a Candidate at `D`, a
/// Dark of `D`'s generation or a Conflict at `D`'s `(g, a)`, as an unbound receiver and as a session bound at `D`.
#[test]
fn a_stale_owners_holder_raises_no_table_state_below_its_own_and_lets_the_live_tenure_bind() {
    let mut lines: BTreeMap<String, u64> = BTreeMap::new();
    let mut rows = 0_u64;
    for world in WORLDS {
        for sequence in sequences(world, record_count(world), 2) {
            let (row, displaced, live) = row(world, &sequence, Start::BoundDisplaced);
            let Some(datagram) = &row.datagram else {
                continue;
            };
            let frame = parse(Crc32c::detect(), datagram, false).unwrap();
            let body = OwnershipBody::decode(Kind::Holder, frame.raw_body()).unwrap();
            let shard = body.shard;
            let frames = |kind| HolderFrame {
                tenure: displaced,
                kind,
            };
            let other = Tenure {
                host: Exhid::new([0x33; 16]).unwrap(),
                ..displaced
            };
            let seeds: [(&str, Vec<HolderFrame>); 4] = [
                ("none", Vec::new()),
                ("candidate-D", vec![frames(FrameKind::Candidate)]),
                ("dark", vec![frames(FrameKind::Retired)]),
                (
                    "conflict",
                    vec![
                        frames(FrameKind::Candidate),
                        HolderFrame {
                            tenure: other,
                            kind: FrameKind::Candidate,
                        },
                    ],
                ),
            ];
            for (name, seed) in &seeds {
                for bound in [false, true] {
                    let routes: ShardRoutes = table(2);
                    for frame in seed {
                        routes.observe(shard, *frame);
                    }
                    let before = routes.route(shard);
                    let receiver = if bound {
                        Receiver::Bound(displaced)
                    } else {
                        Receiver::Unbound
                    };
                    routes
                        .reply(&body, receiver)
                        .expect("the table holds the shard");
                    let after = routes.route(shard);
                    rows += 1;
                    let context = format!("{world:?} {sequence:?} {name} bound={bound}: {row:?}");
                    assert!(order(after) >= order(before), "MONOTONE: {context}");
                    assert!(before.is_none() || after.is_some(), "MONOTONE: {context}");
                    if above(after, displaced) {
                        assert!(
                            !routes.admit(shard, displaced, || None),
                            "NO-DEPOSED: {context}"
                        );
                    }
                    let binds = routes.ready(shard, live, None);
                    let same_generation = live.generation == displaced.generation;
                    let expected = !misnamed(&row, live) && !(same_generation && *name == "dark");
                    assert_eq!(binds, expected, "LIVE-BINDS: {context}");
                    let line = format!(
                        "{world:?} {name} bound={bound} {}->{} live-binds={binds}",
                        word(before, displaced, live),
                        word(after, displaced, live)
                    );
                    *lines.entry(line).or_default() += 1;
                }
            }
        }
    }
    for (line, count) in &lines {
        println!("DIRECT {count:>5} {line}");
    }
    println!("DIRECT-ROWS {rows}");
}

/// The rows of sequences of one or two observations in which each observation passes the binding of the host its
/// shard read names owner. The Holder of an owner that read a record of another host then names that host's tenure.
#[test]
fn a_holder_built_with_the_owners_binding_names_the_live_tenure_of_another_host() {
    let mut lines: BTreeMap<String, u64> = BTreeMap::new();
    let mut rows = 0_u64;
    for world in WORLDS {
        for sequence in sequences(world, record_count(world), 2) {
            for start in STARTS {
                let (row, displaced, live) = row_with(world, &sequence, start, true);
                rows += 1;
                let context = format!("{world:?} {sequence:?} {start:?}: {row:?}");
                assert!(order(row.after) >= order(row.before), "MONOTONE: {context}");
                if above(row.after, displaced) {
                    assert!(!row.deposed_admitted, "NO-DEPOSED: {context}");
                }
                let stale_name = misnamed(&row, live);
                assert!(!stale_name || world == World::NewAttachment, "{context}");
                if !stale_name {
                    if start != Start::BoundDisplaced {
                        assert_eq!(row.after, row.before, "LIVE-KEPT: {context}");
                    }
                    assert!(row.live_binds, "LIVE-BINDS: {context}");
                }
                let names = match row.said.and_then(|(_, _, tenure)| tenure) {
                    None => "none",
                    Some(tenure) if tenure == displaced => "D",
                    Some(tenure) if tenure == live => "L",
                    Some(_) if stale_name => "L-under-own-host",
                    Some(_) => "other",
                };
                let line = format!(
                    "{world:?} {start:?} names={names} {}->{} live-binds={}",
                    word(row.before, displaced, live),
                    word(row.after, displaced, live),
                    row.live_binds
                );
                *lines.entry(line).or_default() += 1;
            }
        }
    }
    for (line, count) in &lines {
        println!("BOUND {count:>5} {line}");
    }
    println!("BOUND-ROWS {rows}");
}
