//! The narrow turn held to the whole-table turn: A NARROW TURN STEPS WHAT MOVED of the driver's module.
//!
//! A history is a seeded run of one driver beside one owner: gets of a stored key, of keys the history's puts write and of absent keys, puts, invalidates and cancels under four waits, over a link that at times loses every datagram and an owner that at times takes no turn, with every terminal taken in the round that shows it; 300 rounds before its end the shard's route is withdrawn from the standing session. The history is run twice from the same seed, once as the driver runs it and once with every turn stepping the whole table, and the two runs must leave the same record: each round's returned time and counters, each terminal with its round, each refused submit and the link's delivery log. The controls plant three narrowings that skip what a narrow turn owes a step, and each must leave a record that differs from the whole table's for a seed of the same list.

use crate::net::driver::{Counters, OperationId, Request, Submit, Taken};
use crate::net::link::Delivery;
use crate::net::owner_tests::{key, payload};
use crate::storage::CacheVersion;
use crate::storage::seeded::SplitMix64;

use super::{Plant, SIZES, Scene, Sizes, plant, scene_sized, slot_zero};

/// Rounds of one history, 100 microseconds each.
const ROUNDS: u64 = 1_500;

/// The round ahead of which a history's route is withdrawn.
const WITHDRAWN: u64 = ROUNDS - 300;

/// The seeds of the histories.
const SEEDS: [u64; 6] = [0x4A01, 0x4A02, 0x4A03, 0x4A04, 0x4A05, 0x4A06];

/// What one history left.
#[derive(Debug, PartialEq)]
struct Left {
    /// Each round's returned time, and the driver's counters behind the round.
    rounds: Vec<(Option<u64>, Counters)>,
    /// Each terminal, and each handle that named no operation, with the number of the round behind which the take read it.
    taken: Vec<(u64, OperationId, Taken)>,
    /// The number of the round ahead of each submit the table refused.
    refused: Vec<u64>,
    deliveries: Vec<Delivery>,
    overflow: bool,
}

impl Left {
    /// Where this record first differs from `other`, by the part and the place in it; `None` for equal records.
    fn differs(&self, other: &Self) -> Option<String> {
        fn first<T: PartialEq + std::fmt::Debug>(part: &str, a: &[T], b: &[T]) -> Option<String> {
            let at = (a.iter().zip(b)).position(|(a, b)| a != b);
            let at = at.or((a.len() != b.len()).then_some(a.len().min(b.len())))?;
            let (a, b) = (format!("{:?}", a.get(at)), format!("{:?}", b.get(at)));
            let cut = |text: String| text.chars().take(600).collect::<String>();
            Some(format!("{part} {at}: {} against {}", cut(a), cut(b)))
        }
        first("round", &self.rounds, &other.rounds)
            .or_else(|| first("take", &self.taken, &other.taken))
            .or_else(|| first("refused submit", &self.refused, &other.refused))
            .or_else(|| first("delivery", &self.deliveries, &other.deliveries))
            .or_else(|| (self.overflow != other.overflow).then(|| "the log's overflow".into()))
    }
}

/// Submits `request` for `key` at the next round's time with a deadline `wait_us` later, and returns its handle unless the table refused it.
fn submitted(
    scene: &mut Scene<'_, '_>,
    key: [u8; 32],
    request: Request,
    bytes: &[u8],
    wait_us: u64,
) -> Option<OperationId> {
    let mut buffer = vec![0; (scene.limits.metadata_cap + scene.limits.body_cap) as usize];
    buffer[..bytes.len()].copy_from_slice(bytes);
    let now = scene.now();
    let submit = Submit {
        key,
        request,
        intended_us: now.saturating_sub(2),
        attempted_us: now.saturating_sub(1),
        deadline_us: now + wait_us,
        buffer: buffer.into(),
    };
    scene.driver.submit(submit, now).ok()
}

/// Runs the history of `seed` and returns what it left.
fn history(seed: u64) -> Left {
    // One stored object of more fragments than the fetch window holds, so a get of it moves by grants.
    let stored = payload(40_000, seed);
    let published = [(key(1), 16, stored.as_slice())];
    // Three times the engine's request slots, so operations wait in their entries beside those in flight.
    let sizes = Sizes {
        entries: 12,
        ..SIZES
    };
    let mut left = None;
    scene_sized(seed, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        let mut draws = SplitMix64::new(seed ^ 0x00A1_1CE5);
        let mut out: Vec<OperationId> = Vec::new();
        let mut record = Left {
            rounds: Vec::new(),
            taken: Vec::new(),
            refused: Vec::new(),
            deliveries: Vec::new(),
            overflow: false,
        };
        for round in 0..ROUNDS {
            let draw = draws.next_u64();
            let wait_us = [300, 2_000, 20_000, 200_000][(draw >> 16) as usize % 4];
            let which = (draw >> 24) as u8;
            let asked = match draw % 8 {
                0 | 1 => Some((key(1), Request::Get, Vec::new())),
                // A key a put of this history may have published.
                2 => Some((key(20 + which % 2), Request::Get, Vec::new())),
                3 => Some((key(40 + which % 4), Request::Get, Vec::new())),
                4 => {
                    let low = u64::from(which % 3);
                    let invalidate = Request::Invalidate { low, high: low + 2 };
                    Some((key(20 + which % 2), invalidate, Vec::new()))
                }
                5 => {
                    let bytes = payload(5_000, draw);
                    let put = Request::Put {
                        version: CacheVersion(3 + u64::from(which % 5)),
                        metadata_len: 8,
                        body_len: bytes.len() as u32 - 8,
                        ttl_ms: 60_000,
                    };
                    Some((key(20 + which % 2), put, bytes))
                }
                6 => {
                    if !out.is_empty() {
                        let _ = scene.driver.cancel(out[which as usize % out.len()]);
                    }
                    None
                }
                _ => None,
            };
            if let Some((key, request, bytes)) = asked {
                match submitted(&mut scene, key, request, &bytes, wait_us) {
                    Some(id) => out.push(id),
                    None => record.refused.push(scene.turn),
                }
            }
            // The link loses everything, and the owner stands still, for a stretch now and then; each ends by a draw too.
            match ((draw >> 32) % 128, scene.lost, scene.silent) {
                (0, false, _) => scene.lost = true,
                (1, _, false) => scene.silent = true,
                (2..=9, true, _) => scene.lost = false,
                (10..=17, _, true) => scene.silent = false,
                _ => {}
            }
            // Near its end the history loses its route: the engine ends the standing session's requests in a poll that receives no frame of theirs, and the session stands.
            if round == WITHDRAWN {
                (scene.lost, scene.silent) = (false, false);
                scene.withdraw_route();
            }
            let next = scene.round();
            record.rounds.push((next, scene.driver.counters()));
            let turn = scene.turn;
            out.retain(|&id| match scene.driver.take(id) {
                Taken::Pending => true,
                taken => {
                    record.taken.push((turn, id, taken));
                    false
                }
            });
        }
        let net = scene.net.borrow();
        let (deliveries, overflow) = net.deliveries();
        (record.deliveries, record.overflow) = (deliveries.to_vec(), overflow);
        left = Some(record);
    });
    left.expect("the scene ran")
}

/// The history of `seed` with every turn stepping the whole table.
fn whole(seed: u64) -> Left {
    let _whole = plant(Plant::WholeTable);
    history(seed)
}

#[test]
fn a_history_leaves_under_narrow_turns_what_it_leaves_under_whole_table_turns() {
    for seed in SEEDS {
        let (narrow, whole) = (history(seed), whole(seed));
        assert_eq!(narrow.differs(&whole), None, "seed {seed:#x}");
        // The histories reach what the comparison is about: terminals of every kind of ending, and refused submits.
        assert!(
            whole.taken.len() > 300,
            "seed {seed:#x}: {}",
            whole.taken.len()
        );
    }
}

/// Whether a history under `planted` differs from the whole table's for a seed of the list.
fn caught(planted: Plant) -> bool {
    SEEDS.iter().any(|&seed| {
        let narrowed = {
            let _planted = plant(planted);
            history(seed)
        };
        narrowed.differs(&whole(seed)).is_some()
    })
}

#[test]
fn negative_control_a_narrow_turn_that_skips_the_gets_its_frames_named_leaves_another_record() {
    assert!(caught(Plant::NamedSkipped));
}

#[test]
fn negative_control_a_narrow_turn_that_skips_the_due_operations_leaves_another_record() {
    assert!(caught(Plant::DueSkipped));
}

#[test]
fn negative_control_a_turn_narrow_whatever_the_engine_decided_leaves_another_record() {
    assert!(caught(Plant::CountUnread));
}
