use std::collections::VecDeque;
use std::sync::atomic::Ordering;

use super::{
    Round, Stepping, UploadOutcome, classed_hdd, classed_serving, holding_mib, on_threads, opened,
    put, turning_key,
};
use crate::failover::records::delta_blocks;
use crate::host::serve::loop_tests::ROUND_US;
use crate::storage::IO_UNIT;
use crate::storage::device::Operation;
use crate::storage::device::sim::Captured;
use crate::storage::seeded::SplitMix64;
use crate::storage::volume_fixture::RateOf;

const KIB: u64 = 1 << 10;

const ST1_VOLUME: u64 = 12_800 << 30;

const HALF: u64 = 257_000_000;

const NINE_TENTHS: u64 = 462_000_000;

const BODIES: [(u64, usize); 4] = [(40, 8_192), (20, 15_743), (25, 241_011), (15, 8_076)];

const WARM_ROUNDS: u64 = 6_000;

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

/// What the clients of a tenure ask.
#[derive(Debug, Clone, Copy)]
struct Load {
    /// The share of the uploads in a hundred and the length, for each size.
    bodies: &'static [(u64, usize)],
    bytes_a_second: u64,
    /// The uploads begin once the volume is full, so each takes the room of evicted objects.
    full: bool,
    rounds: u64,
}

impl Load {
    /// The four sizes at `bytes_a_second` over a volume with free room, for 1.2 s.
    fn new(bytes_a_second: u64) -> Self {
        Self {
            bodies: &BODIES,
            bytes_a_second,
            full: false,
            rounds: 12_000,
        }
    }

    /// The mean length of an upload.
    fn mean(&self) -> u64 {
        let bytes = self.bodies.iter().map(|&(share, len)| share * len as u64);
        bytes.sum::<u64>() / 100
    }
}

#[derive(Debug, Default)]
struct Paced {
    published: usize,
    payload: Vec<u64>,
    out_at_short: Vec<usize>,
    operations: u64,
    outside: u64,
    /// The length of each journal write of the measured span.
    journal: Vec<u64>,
    /// The uploads that the clients were asked, the objects that the owner evicted in their time, and the uploads that were
    /// waiting for a place or on their way at the end.
    offered: u32,
    evicted: u64,
    left: usize,
}

fn drawn(stream: &mut SplitMix64, bodies: &[(u64, usize)]) -> usize {
    let mut drawn = stream.below(100);
    let body = bodies.iter().find(|&&(share, _)| {
        let within = drawn < share;
        drawn = drawn.saturating_sub(share);
        within
    });
    body.expect("the shares sum to 100").1
}

fn paced(seed: u64, answer_us: u64, load: Load) -> Paced {
    let _rate = RateOf::hold(ST1_VOLUME);
    let classed = classed_hdd();
    let layout = classed.2.layout();
    let payload_from = layout.units * IO_UNIT as u64;
    let journal_from = payload_from - delta_blocks(&layout) * IO_UNIT as u64;
    let places = classed.2.owner.put.peer_puts as usize;
    let (bodies, bytes_a_second) = (load.bodies, load.bytes_a_second);
    let body = vec![0x5A_u8; 241_011];
    let (mut evicted, mut full) = (0_u64, !load.full);
    let mut stream = SplitMix64::new(seed);
    let mut uploads = vec![vec![(None, 0_u32, 0_usize); places]; 2];
    let mut waiting = [VecDeque::new(), VecDeque::new()];
    let mut ends = VecDeque::new();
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
        if rounds == load.rounds {
            return;
        }
        (classed.3).blank_behind(&classed.2.layout(), round.now);
        if !full {
            full = round.storage.maintain_totals().evicted >= 256;
            round.control.clear_capture();
            round.control.tick(64);
            for (waiting, uploads) in waiting.iter_mut().zip(&uploads) {
                let under_way = uploads.iter().filter(|(upload, ..)| upload.is_some());
                if waiting.is_empty() && !full && under_way.count() < 4 {
                    waiting.push_back((arrived, drawn(&mut stream, bodies)));
                    arrived += 1;
                }
            }
        } else {
            rounds += 1;
        }
        let now = rounds * ROUND_US;
        round.control.set_capture_bound(1 << 16);
        if rounds == 1 {
            round.pace.set(u64::MAX);
            round.control.tick(64);
            round.control.clear_capture();
            paced = Paced::default();
            (paced.offered, evicted) = (arrived, round.storage.maintain_totals().evicted);
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in capture.events.iter() {
            let Captured::Submitted {
                token,
                operation,
                device,
                ..
            } = event
            else {
                continue;
            };
            let (start, len) = (device.start(), u64::from(device.byte_len()));
            free = free.max(now) + 456 * len / (256 * KIB) + if start == head { 10 } else { 310 };
            head = start + len;
            let payload = *operation == Operation::Write && start >= payload_from;
            if (WARM_ROUNDS..load.rounds).contains(&rounds) && *operation == Operation::Write {
                operations.takes(start, len);
                if (journal_from..payload_from).contains(&start) {
                    paced.journal.push(len);
                }
                match start < payload_from {
                    true => paced.outside += 1,
                    false if len < 252 * KIB => {
                        let out = ends.iter().filter(|&&(_, payload, _)| payload).count();
                        paced.out_at_short.push(out);
                    }
                    false => {}
                }
                paced.payload.extend(payload.then_some(len));
            }
            ends.push_back((free + answer_us, payload, *token));
        }
        round.control.clear_capture();
        while let Some((_, _, token)) = ends.pop_front_if(|(end, _, _)| *end <= now) {
            round.control.post(token);
        }
        while full && due_ns <= now * 1_000 {
            waiting[arrived as usize % 2].push_back((arrived, drawn(&mut stream, bodies)));
            arrived += 1;
            due_ns += stream.below(2 * load.mean() * 1_000_000_000 / bytes_a_second);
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
        if rounds == load.rounds {
            round.pace.set(1);
            round.stop.store(true, Ordering::Relaxed);
            paced.offered = arrived - paced.offered;
            paced.evicted = round.storage.maintain_totals().evicted - evicted;
            let under_way = uploads
                .iter()
                .flatten()
                .filter(|(upload, ..)| upload.is_some());
            paced.left = under_way.count() + waiting.iter().map(VecDeque::len).sum::<usize>();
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
        "{} uploads of {} offered for {} evicted objects with {} on their way at the end, {commands} commands of {} KiB in \
         the mean, {} short, {} operations for {} whole ones, {} writes outside the payload, {} of them journal blocks",
        paced.published,
        paced.offered,
        paced.evicted,
        paced.left,
        bytes / commands / KIB,
        paced.out_at_short.len(),
        paced.operations,
        bytes.div_ceil(1_024 * KIB),
        paced.outside,
        paced.journal.len()
    )
}

#[test]
#[ignore = "beside one journal block a command a rotating disk does not carry uploads at nine tenths of its volume's rate: in a run of this case uploads end refused where the disk answers in 2 ms"]
fn an_hdd_owner_at_nine_tenths_of_its_rate_fills_its_commands_and_sends_a_short_one_behind_no_write_alone()
 {
    on_threads([(7, 1_300), (11, 2_000)], |(seed, answer_us)| {
        let _memory = holding_mib(350);
        let paced = paced(seed, answer_us, Load::new(NINE_TENTHS));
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

const SMALL: [(u64, usize); 1] = [(100, 3_000)];

/// Holds each upload of `load` to its publication over a volume that is full, on a disk that answers in 1.3 and in 2 ms and
/// takes 0.31 ms more for each move to another place. Every upload takes the room of evicted objects, the journal sends
/// one block a command, and the uploads on their way at the end are fewer than the clients' places.
fn takes_each_upload(bodies: &'static [(u64, usize)], fills_a_second: u64) {
    on_threads([(7, 1_300), (11, 2_000)], |(seed, answer_us)| {
        let _memory = holding_mib(350);
        let mut load = Load {
            bodies,
            bytes_a_second: 0,
            full: true,
            rounds: 30_000,
        };
        load.bytes_a_second = fills_a_second * load.mean();
        let paced = paced(seed, answer_us, load);
        let stated = format!("seed {seed}, {answer_us} us: {}", stated(&paced));
        println!("{stated}");
        let offered = u64::from(paced.offered);
        assert!(offered >= 29 * fills_a_second / 10, "premise: {stated}");
        assert!(
            paced.evicted * 100 >= offered * 97,
            "premise, an eviction an upload: {stated}"
        );
        assert!(
            paced.published + paced.left >= offered as usize && paced.left < 64,
            "{stated}"
        );
        assert!(
            paced.journal.len() > 200 && paced.journal.iter().all(|&len| len == IO_UNIT as u64),
            "{stated}"
        );
    });
}

#[test]
fn an_hdd_owner_takes_2_832_uploads_a_second_of_the_four_sizes_each_over_evicted_objects_and_refuses_none()
 {
    takes_each_upload(&BODIES, 2_832);
}

#[test]
fn an_hdd_owner_takes_4_500_uploads_a_second_of_the_four_sizes_each_over_evicted_objects_and_refuses_none()
 {
    takes_each_upload(&BODIES, 4_500);
}

#[test]
fn an_hdd_owner_takes_7_150_small_uploads_a_second_each_over_an_evicted_object_and_refuses_none() {
    takes_each_upload(&SMALL, 7_150);
}

#[test]
fn an_hdd_owner_at_half_of_its_rate_sends_a_short_command_beside_one_write_and_beside_no_second_one()
 {
    on_threads([(7, 1_300), (11, 2_000)], |(seed, answer_us)| {
        let _memory = holding_mib(290);
        let paced = paced(seed, answer_us, Load::new(HALF));
        let stated = format!("seed {seed}, {answer_us} us: {}", stated(&paced));
        println!("{stated}");
        assert!(paced.published > 3_000, "{stated}");
        let beside = |out| paced.out_at_short.iter().filter(|&&at| at == out).count();
        assert_eq!(
            beside(0) + beside(1),
            paced.out_at_short.len(),
            "{stated}: {:?}",
            paced.out_at_short
        );
        assert!(beside(1) > 100, "{stated}: {} beside one", beside(1));
    });
}
