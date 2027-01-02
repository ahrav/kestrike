use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use super::{
    Round, Stepping, UploadOutcome, classed_hdd, classed_serving, holding_mib, on_threads, opened,
    put, turning_key,
};
use crate::host::serve::loop_tests::ROUND_US;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::Captured;
use crate::storage::device::{CommandToken, Operation};
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::RateOf;

const KIB: u64 = 1 << 10;

const ST1_VOLUME: u64 = 12_800 << 30;

const HALF: u64 = 257_000_000;

const NINE_TENTHS: u64 = 462_000_000;

const BODIES: [(u64, usize); 4] = [(40, 8_192), (20, 15_743), (25, 241_011), (15, 8_076)];

const WARM_ROUNDS: u64 = 6_000;

const ROUNDS: u64 = 12_000;

/// A command of any size can start an operation. A command of at least 32 KiB joins the preceding operation if it starts at that operation's end and brings the total to at most 1 MiB.
#[derive(Default)]
struct Operations {
    count: u64,
    end: Option<u64>,
    bytes: u64,
}

impl Operations {
    fn takes(&mut self, start: u64, len: u64) {
        let joins = self.end == Some(start) && len >= 32 * KIB && self.bytes + len <= 1_024 * KIB;
        self.count += u64::from(!joins);
        self.bytes = if joins { self.bytes + len } else { len };
        self.end = Some(start + len);
    }
}

#[test]
fn adjoining_commands_share_an_operation_up_to_1_mib_and_a_short_one_or_a_visit_elsewhere_ends_it()
{
    let counted = |commands: &[(u64, u64)]| {
        let mut operations = Operations::default();
        for &(start, len) in commands {
            operations.takes(start * KIB, len * KIB);
        }
        operations.count
    };
    let run = |len: u64, count: u64| (0..count).map(|at| (at * len, len)).collect::<Vec<_>>();
    assert_eq!(counted(&run(256, 8)), 2);
    assert_eq!(counted(&run(240, 8)), 2);
    assert_eq!(counted(&run(240, 9)), 3);
    assert_eq!(counted(&run(28, 4)), 4);
    assert_eq!(counted(&[(0, 256), (256, 256), (9_000, 4), (512, 256)]), 3);
}

#[derive(Debug, Default)]
struct Paced {
    published: usize,
    payload: Vec<u64>,
    out_at_short: Vec<usize>,
    operations: u64,
    outside: u64,
}

fn paced(seed: u64, answer_us: u64, bytes_a_second: u64) -> Paced {
    let _rate = RateOf::hold(ST1_VOLUME);
    let classed = classed_hdd();
    let payload_from = classed.2.layout().units * IO_UNIT as u64;
    let places = classed.2.owner.put.peer_puts as usize;
    let mean: u64 = BODIES
        .iter()
        .map(|&(share, len)| share * len as u64)
        .sum::<u64>()
        / 100;
    let body = vec![0x5A_u8; 241_011];
    let mut stream = SplitMix64::new(seed);
    let mut uploads = vec![vec![(None, 0_u32, 0_usize); places]; 2];
    let mut waiting = [VecDeque::new(), VecDeque::new()];
    let mut ends = VecDeque::<u64>::new();
    // The payload writes whose completion the owner has yet to take. A tick ends a pending command that the device draws, so `ends` holds times alone.
    let mut out = Vec::<CommandToken>::new();
    let (mut free, mut head) = (0_u64, 0_u64);
    let (mut rounds, mut due_ns, mut arrived) = (0_u64, 0_u64, 0_u32);
    let mut paced = Paced::default();
    let mut operations = Operations::default();
    let mut open = false;
    let script = &mut |round: &mut Round<'_, '_>| {
        if !open {
            let log = round.storage.with_suffix(|log| log.is_open());
            open = opened(&classed.3) && log.unwrap_or(false);
            return;
        }
        if rounds == ROUNDS {
            return;
        }
        rounds += 1;
        (classed.3).blank_behind(&classed.2.layout(), round.now);
        let now = rounds * ROUND_US;
        round.control.set_capture_bound(1 << 16);
        if rounds == 1 {
            round.pace.set(u64::MAX);
            round.control.tick(64);
            round.control.clear_capture();
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in capture.events.iter() {
            let (token, operation, device) = match event {
                Captured::Submitted {
                    token,
                    operation,
                    device,
                    ..
                } => (token, operation, device),
                Captured::Delivered { token, .. } => {
                    out.retain(|at| at != token);
                    continue;
                }
            };
            let (start, len) = (device.start(), u64::from(device.byte_len()));
            free = free.max(now) + 456 * len / (256 * KIB) + if start == head { 10 } else { 310 };
            head = start + len;
            let payload = *operation == Operation::Write && start >= payload_from;
            if (WARM_ROUNDS..ROUNDS).contains(&rounds) && *operation == Operation::Write {
                operations.takes(start, len);
                match start < payload_from {
                    true => paced.outside += 1,
                    false if len < 252 * KIB => paced.out_at_short.push(out.len()),
                    false => {}
                }
                paced.payload.extend(payload.then_some(len));
            }
            out.extend(payload.then_some(*token));
            ends.push_back(free + answer_us);
        }
        round.control.clear_capture();
        while ends.front().is_some_and(|&end| end <= now) {
            ends.pop_front();
            round.control.tick(1);
        }
        while due_ns <= now * 1_000 {
            let mut drawn = stream.below(100);
            let body = BODIES.iter().find(|&&(share, _)| {
                let within = drawn < share;
                drawn = drawn.saturating_sub(share);
                within
            });
            let &(_, len) = body.expect("the shares sum to 100");
            waiting[arrived as usize % 2].push_back((arrived, len));
            arrived += 1;
            due_ns += stream.below(2 * mean * 1_000_000_000 / bytes_a_second);
        }
        for (peer, client) in round.clients.iter_mut().enumerate() {
            for (upload, key, len) in uploads[peer].iter_mut() {
                if upload.is_none() {
                    let Some(next) = waiting[peer].pop_front() else {
                        continue;
                    };
                    (*key, *len) = next;
                }
                let named = (turning_key(*key), 0);
                let outcome =
                    (0..8).find_map(|_| put(client, upload, named, &body[..*len], round.now).0);
                match outcome {
                    None => continue,
                    Some(UploadOutcome::Published) => paced.published += 1,
                    Some(other) => panic!("the upload of key {key} ended {other:?}"),
                }
            }
        }
        if rounds == ROUNDS {
            round.pace.set(1);
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let stepping = Stepping {
        store_us: 4_000,
        ..super::LAB
    };
    classed_serving(&classed, Some(stepping), script);
    paced.operations = operations.count;
    paced
}

fn stated(paced: &Paced) -> String {
    let bytes: u64 = paced.payload.iter().sum();
    let commands = paced.payload.len() as u64;
    format!(
        "{} uploads, {commands} commands of {} KiB in the mean, {} short, {} operations for {} whole ones, {} \
         writes outside the payload",
        paced.published,
        bytes / commands / KIB,
        paced.out_at_short.len(),
        paced.operations,
        bytes.div_ceil(1_024 * KIB),
        paced.outside
    )
}

#[test]
fn an_hdd_owner_at_nine_tenths_of_its_rate_fills_its_commands_and_sends_a_short_one_behind_no_write_alone()
 {
    on_threads([(7, 1_300), (11, 2_000)], |(seed, answer_us)| {
        let _memory = holding_mib(350);
        let paced = paced(seed, answer_us, NINE_TENTHS);
        let stated = format!("seed {seed}, {answer_us} us: {}", stated(&paced));
        println!("{stated}");
        let bytes: u64 = paced.payload.iter().sum();
        let (commands, whole) = (paced.payload.len() as u64, bytes.div_ceil(1_024 * KIB));
        assert!(paced.published > 6_000, "{stated}");
        assert!(bytes >= 252 * KIB * commands, "{stated}");
        assert!(
            paced.out_at_short.iter().all(|&out| out == 0),
            "{stated}: {:?}",
            paced.out_at_short
        );
        assert!(paced.operations * 100 <= whole * 108, "{stated}");
    });
}

#[test]
fn an_hdd_owner_at_half_of_its_rate_sends_short_commands_beside_up_to_three_writes_and_beside_no_fourth_one()
 {
    on_threads([(7, 1_300), (11, 2_000)], |(seed, answer_us)| {
        let _memory = holding_mib(290);
        let paced = paced(seed, answer_us, HALF);
        let stated = format!("seed {seed}, {answer_us} us: {}", stated(&paced));
        let beside = [0, 1, 2, 3].map(|out| {
            let at = paced.out_at_short.iter().filter(|&&at| at == out);
            at.count()
        });
        let stated = format!("{stated}; beside none to three writes: {beside:?}");
        println!("{stated}");
        assert!(paced.published > 3_000, "{stated}");
        assert_eq!(
            beside.iter().sum::<usize>(),
            paced.out_at_short.len(),
            "{stated}: {:?}",
            paced.out_at_short
        );
        assert!(beside[2] + beside[3] > 100, "{stated}");
    });
}
