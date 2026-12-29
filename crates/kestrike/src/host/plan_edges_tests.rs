//! Under the `nvme` plan, reads and writes for the same record share command boundaries.

use std::sync::atomic::Ordering;

use super::{
    Captured, DeviceKind, Fetched, Round, Upload, Volume, configured, created, first_generation,
    fresh_tests, get, media, nvme_facts, planned_on, put, shared_table, single,
    single_reach_tenure_on, turning_key, volume_record,
};
use crate::failover::records::{Reach, VolumeRecord};
use crate::host::Exit;
use crate::host::config::Config;
use crate::net::owner_tests::OWNER;
use crate::net::{RequestId, UploadOutcome};
use crate::storage::{IO_UNIT, Operation};

const DRIVE: u64 = 1 << 27;

type Spans = Vec<(u64, u64)>;

#[derive(Debug, Default)]
struct Commands {
    rounds: [Vec<u64>; 2],
    writes: Spans,
    reads: Spans,
}

fn put_and_got(lengths: &[usize]) -> Vec<Commands> {
    let config = Config {
        endpoint: OWNER.endpoint,
        volume_bytes: DRIVE,
        object_bytes: 253_888,
        keys_max: 64,
        ..configured()
    };
    let plan = planned_on(&config, DeviceKind::Nvme).expect("the configuration plans");
    let record = VolumeRecord {
        layout: plan.layout(),
        ..volume_record()
    };
    let shard = first_generation(single(fresh_tests::shard_record(0), Reach::Instance));
    let volume = Volume {
        store: created(shard, |shared| fresh_tests::store(shared, record)),
        media: media(config.volume_bytes),
        registry: shared_table(Vec::new()),
    };
    let payload = plan.layout().units * IO_UNIT as u64;
    let object: Vec<u8> = (0..253_888_u32).map(|at| (at % 251) as u8).collect();
    let mut seen: Vec<Commands> = lengths.iter().map(|_| Commands::default()).collect();
    let (mut at, mut lane) = (0_u64, 0);
    let mut upload: (Upload, Option<UploadOutcome>) = (None, None);
    let mut fetch: Option<(RequestId, Vec<u8>)> = None;
    let script = &mut |round: &mut Round<'_, '_>| {
        at += 1;
        if lane == lengths.len() {
            return;
        }
        let capture = round.control.capture();
        assert!(!capture.overflow, "premise: the capture holds every event");
        for event in &capture.events {
            if let Captured::Submitted {
                operation, device, ..
            } = event
                && device.start() >= payload
            {
                let span = (device.start(), device.end());
                let commands = &mut seen[lane];
                match operation {
                    Operation::Write => {
                        commands.rounds[0].push(at);
                        commands.writes.push(span);
                    }
                    Operation::Read => {
                        commands.rounds[1].push(at);
                        commands.reads.push(span);
                    }
                }
            }
        }
        round.control.clear_capture();
        let bytes = &object[..lengths[lane]];
        let key = turning_key(lane as u32 + 1);
        let client = &mut round.clients[0];
        if upload.1.is_none() {
            upload.1 = put(client, &mut upload.0, (key, 0), bytes, round.now).0;
            return;
        }
        let Some(got) = get(client, &mut fetch, key, round.now) else {
            return;
        };
        let len = bytes.len();
        assert_eq!(upload.1, Some(UploadOutcome::Published), "{len} bytes");
        assert!(got == (Fetched::Complete, bytes.to_vec()), "{len} bytes");
        upload = (None, None);
        lane += 1;
        if lane == lengths.len() {
            round.stop.store(true, Ordering::Relaxed);
        }
    };
    let device = (DeviceKind::Nvme, nvme_facts(config.volume_bytes));
    let exit = single_reach_tenure_on(device, &plan, config.volume_bytes, &volume, script);
    assert_eq!(exit, Exit::Stopped);
    for commands in &mut seen {
        let first = commands.writes.iter().map(|span| span.0).min();
        let first = first.expect("premise: the object was written");
        for spans in [&mut commands.writes, &mut commands.reads] {
            spans
                .iter_mut()
                .for_each(|span| *span = (span.0 - first, span.1 - first));
            spans.sort_unstable();
        }
    }
    seen
}

#[test]
fn a_record_s_reads_begin_and_end_where_its_writes_do_or_at_its_end_and_each_leaves_in_one_round() {
    const CUT: u64 = 131_072;
    type Row = (usize, &'static [(u64, u64)], &'static [(u64, u64)]);
    let rows: [Row; 10] = [
        (1_000, &[(0, 4_096)], &[(0, 4_096)]),
        (4_096, &[(0, 8_192)], &[(0, 4_096)]),
        (8_076, &[(0, 8_192)], &[(0, 8_192)]),
        (16_384, &[(0, 20_480)], &[(0, 16_384)]),
        (65_536, &[(0, 69_632)], &[(0, 66_048)]),
        (130_896, &[(0, CUT)], &[(0, CUT)]),
        (
            130_897,
            &[(0, CUT), (CUT, 135_168)],
            &[(0, CUT), (CUT, 131_584)],
        ),
        (
            131_072,
            &[(0, CUT), (CUT, 135_168)],
            &[(0, CUT), (CUT, 131_584)],
        ),
        (
            241_432,
            &[(0, CUT), (CUT, 241_664)],
            &[(0, CUT), (CUT, 241_664)],
        ),
        (
            253_888,
            &[(0, CUT), (CUT, 258_048)],
            &[(0, CUT), (CUT, 254_464)],
        ),
    ];
    let lengths = rows.map(|row| row.0);
    for (commands, (len, writes, reads)) in put_and_got(&lengths).iter().zip(rows) {
        assert_eq!(commands.writes, writes, "the writes of {len} bytes");
        assert_eq!(commands.reads, reads, "the reads of {len} bytes");
        for rounds in &commands.rounds {
            assert!(
                rounds.iter().all(|round| *round == rounds[0]),
                "{len} bytes: {rounds:?}"
            );
        }
    }
}
