//! The survey-read bound limits outstanding zero writes. The verification survey starts after the final zero write completes.

use super::survey_depth::{
    FAILED, READS, Rig, SHARES, Start, attach_deep, device_of, ended, once, storage_reading,
};
use super::*;
use crate::bind::DeviceKind;
use crate::storage::volume::metadata::{BOOTSTRAP_COMMAND_BOUND_NS, survey_reads};
use crate::storage::volume::volume_tests::CHUNK;
use crate::storage::{AttachShape, DriverGrant, HostGrant};

const BOOTSTRAPPING: MetadataOutcome = MetadataOutcome::Bootstrapping;

/// `mark` plants same-shard blocks in `units` so the formatted start clears them.
fn mark(store: &Media, volume: &TestVolume<'_, '_>, units: std::ops::Range<u64>) {
    let (shard, own) = (volume.tenure().shard(), volume.tenure().get());
    let claimed = block(BlockWrite::Atomic, shard, own + (1 << 32));
    for unit in units {
        put(store, unit, &claimed);
    }
}

fn zeros() -> Vec<(Operation, u64, u32)> {
    let writes = runs(SMALL_AT, READS as u64, (4_096, 4_096)).into_iter();
    writes
        .map(|(at, len)| (Operation::Write, at, len))
        .collect()
}

fn hold_zeros(start: &mut Start<'_, '_, '_>, count: usize) {
    for _ in 0..256 {
        if start.round_of(Operation::Write, |_| true) == 0 && start.held.len() == count {
            return;
        }
    }
    panic!("the device held {} zero writes", start.held.len());
}

#[test]
fn a_start_that_clears_holds_as_many_zero_writes_at_the_device_as_its_kind_s_survey_holds_reads() {
    let rated = HostGrant {
        operations: Some(256_000),
        bytes: Some(4_194_304_000),
        free_slots: Some(200_000),
        clients: 2,
        ..HostGrant::planned(DeviceKind::Ebs)
    };
    let kinds = [
        (DeviceKind::Hdd, None, 9, 17),
        (DeviceKind::Ebs, None, 9, 17),
        (DeviceKind::Ebs, Some(rated), 16, 17),
        (DeviceKind::Nvme, None, 16, 33),
    ];
    for (kind, grant, bound, writes) in kinds {
        let case = format!("{kind:?}, stated {}", grant.is_some());
        let shape = match grant {
            Some(grant) => {
                let driver = DriverGrant::expected(kind, None);
                let derived = AttachShape::derive(Some(kind), &driver, CHUNK, &grant);
                derived.expect("the rates give a shape").shape
            }
            None => AttachShape::expected(kind, CHUNK),
        };
        let (buffers, len, depth) = (shape.maintenance(), shape.buffer_bytes, shape.table_depth);
        let shares = (shape.read_commands, shape.metadata_commands);
        assert_eq!(survey_reads(shares.0, shares.1, buffers), bound, "{case}");
        let store = used_media(1 << 24);
        let (storage, arena) = (
            storage_reading(PLAN, shares),
            arena_maintaining(buffers, len),
        );
        let (disk, control) = device_of(&store, len, depth);
        let mut volume = attach_deep(&storage, &arena, disk, (PLAN, depth));
        mark(&store, &volume, 213..1_240);
        let mut start = Start::formatted(&mut volume, &control);
        let (mut quiet, mut batches) = (0, Vec::new());
        for _ in 0..512 {
            if !start.running() {
                break;
            }
            let sent = start.round_of(Operation::Write, |_| true);
            quiet = if sent == 0 { quiet + 1 } else { 0 };
            if quiet == 3 && !start.held.is_empty() {
                batches.push(start.held.len() as u32);
                for token in start.held.clone() {
                    start.release(token);
                }
            }
        }
        start.finish();
        let mut expected = vec![bound; (writes / bound) as usize];
        expected.push(writes % bound);
        assert_eq!(batches, expected, "{case}: the waits of the whole clear");
        assert_eq!(volume.metadata_outcome(), BOOTSTRAPPING, "{case}");
        assert!(volume.zeroed() && volume.storage().is_closed(), "{case}");
        let cleared = &store.borrow()[213 * UNIT as usize..1_240 * UNIT as usize];
        assert!(cleared.iter().all(|&byte| byte == 0), "{case}");
    }
}

#[test]
fn zero_writes_that_end_in_reverse_order_hold_the_verification_survey_behind_the_last_end() {
    for (share, bound) in SHARES {
        let rig = Rig::over(used_media(1 << 22), (share, 16));
        assert_eq!(rig.bound, bound, "premise");
        let (mut volume, control) = rig.attach();
        mark(&rig.store, &volume, 15..40);
        let mut start = Start::formatted(&mut volume, &control);
        let mut left = READS;
        while left > 0 {
            let batch = left.min(bound);
            hold_zeros(&mut start, batch);
            for token in start.held.clone().into_iter().rev() {
                start.release(token);
            }
            left -= batch;
        }
        let writes = start.surveys.clone();
        start.finish();
        let sent = start.sent();
        assert_eq!(
            sent,
            [once(), zeros(), once()].concat(),
            "a share of {share}"
        );
        let last = writes.iter().map(|&token| ended(&control, token)).max();
        let verifies = accepted(&control)[start.probes + 2 * READS].0;
        let begins = super::super::bootstrap_tests::positions(&control, verifies).0;
        assert!(last < Some(begins), "a share of {share}: the second survey");
        ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, BOOTSTRAPPING));
        assert_eq!(opened(&rig.store).0, 1, "one start more opens the volume");
    }
}

#[test]
fn a_zero_write_that_fails_among_others_goes_again_over_its_own_range_and_ends_the_start_past_its_retries()
 {
    const FAILS: usize = 3;
    let at = SMALL_AT + FAILS as u64 * UNIT;
    for (failures, outcome) in [(1, BOOTSTRAPPING), (3, MetadataOutcome::MetadataFailed)] {
        let rig = Rig::over(used_media(1 << 22), (1, 16));
        let (mut volume, control) = rig.attach();
        mark(&rig.store, &volume, 15..40);
        let mut start = Start::formatted(&mut volume, &control);
        hold_zeros(&mut start, rig.bound);
        let mut failing = start.held[FAILS];
        for _ in 0..failures {
            control.fault(failing, Fault::Status(FAILED));
            start.release(failing);
            start.round_of(Operation::Write, |_| true);
            failing = *start.surveys.last().expect("a zero write");
        }
        let ends = outcome == MetadataOutcome::MetadataFailed;
        assert_eq!(
            start.held.len(),
            rig.bound - usize::from(ends),
            "{failures}"
        );
        for token in start.held.clone() {
            start.release(token);
        }
        start.finish();
        let writes = written(&control);
        let tries = writes.iter().filter(|write| write.0 == at).count();
        assert_eq!(tries, failures + usize::from(!ends), "{failures}");
        let once_each = writes.iter().filter(|write| write.0 != at).count();
        let others = if ends { rig.bound } else { READS } - 1;
        assert_eq!(once_each, others, "{failures}: each other range once");
        ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, outcome));
        let zeroed = unit_of(&rig.store, 15 + FAILS as u64);
        assert_eq!(zeroed.iter().all(|&byte| byte == 0), !ends, "{failures}");
    }
}

#[test]
fn a_power_cut_with_zero_writes_out_leaves_a_volume_that_later_starts_clear_and_open() {
    let landed: [(&str, &[usize]); 4] = [
        ("none", &[]),
        ("the last", &[8]),
        ("all but the first", &[1, 2, 3, 4, 5, 6, 7, 8]),
        ("every second", &[1, 3, 5, 7]),
    ];
    for (case, landed) in landed {
        let lands = |at: usize| landed.contains(&at);
        let rig = Rig::over(used_media(1 << 22), (1, 16));
        let (mut volume, control) = rig.attach();
        mark(&rig.store, &volume, 15..40);
        let mut start = Start::formatted(&mut volume, &control);
        hold_zeros(&mut start, rig.bound);
        for (at, token) in start.held.clone().into_iter().enumerate() {
            if lands(at) {
                control.release(token);
            }
        }
        control.tick(64);
        let zero = |unit| unit_of(&rig.store, unit).iter().all(|&byte| byte == 0);
        let found: Vec<bool> = (15..15 + rig.bound as u64).map(zero).collect();
        let expected: Vec<bool> = (0..rig.bound).map(lands).collect();
        assert_eq!(found, expected, "{case}: premise: the writes that landed");
        assert_eq!(generations(&rig.store), [None; 2], "{case}: a root");
        drop(volume);
        assert_eq!(
            opened(&rig.store).0,
            2,
            "{case}: one start clears, one opens"
        );
        holds_zeros_in(&rig.store, 15 * 4_096..40 * 4_096);
    }
}

#[test]
fn a_device_lost_with_zero_writes_out_ends_the_start_and_their_later_ends_bring_no_command() {
    let rig = Rig::over(used_media(1 << 22), (1, 16));
    let (mut volume, control) = rig.attach();
    mark(&rig.store, &volume, 15..40);
    let mut start = Start::formatted(&mut volume, &control);
    hold_zeros(&mut start, rig.bound);
    control.set_gone();
    start.release(start.held[0]);
    for _ in 0..4 {
        start.round_of(Operation::Write, |_| true);
    }
    assert_eq!(
        start.held.len(),
        rig.bound - 1,
        "zero writes are out at the loss"
    );
    assert!(start.volume.is_lost() && start.volume.storage().is_closed());
    for token in start.held.clone() {
        start.release(token);
    }
    start.finish();
    assert_eq!(start.sent(), [&once()[..], &zeros()[..rig.bound]].concat());
    assert_eq!(volume.metadata_outcome(), BOOTSTRAPPING);
    assert_eq!(generations(&rig.store), [None; 2]);
}

#[test]
fn zero_writes_of_the_last_wait_that_end_one_at_a_time_hold_the_verification_survey_behind_the_last_end()
 {
    for reversed in [false, true] {
        let rig = Rig::over(used_media(1 << 22), (1, 16));
        let (mut volume, control) = rig.attach();
        mark(&rig.store, &volume, 15..40);
        let mut start = Start::formatted(&mut volume, &control);
        let mut left = READS;
        while left > rig.bound {
            hold_zeros(&mut start, rig.bound);
            for token in start.held.clone() {
                start.release(token);
            }
            left -= rig.bound;
        }
        hold_zeros(&mut start, left);
        let mut last = start.held.clone();
        if reversed {
            last.reverse();
        }
        for token in last {
            start.release(token);
            start.round_of(Operation::Write, |_| true);
            let sent = start.sent();
            let reads = sent.iter().filter(|command| command.0 == Operation::Read);
            assert!(
                start.held.is_empty() || reads.count() == READS,
                "reversed {reversed}: a read of the second survey beside {} zero writes",
                start.held.len()
            );
        }
        start.finish();
        let sent = start.sent();
        assert_eq!(
            sent,
            [once(), zeros(), once()].concat(),
            "reversed {reversed}"
        );
        ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, BOOTSTRAPPING));
        assert!(volume.zeroed(), "reversed {reversed}");
    }
}

#[test]
fn two_zero_writes_that_fail_beside_each_other_each_go_again_within_their_own_retries() {
    let rig = Rig::over(used_media(1 << 22), (1, 16));
    let (mut volume, control) = rig.attach();
    mark(&rig.store, &volume, 15..40);
    let mut start = Start::formatted(&mut volume, &control);
    hold_zeros(&mut start, rig.bound);
    let (twice, single) = (start.held[3], start.held[5]);
    let fail = |start: &mut Start<'_, '_, '_>, token: CommandToken| {
        control.fault(token, Fault::Status(FAILED));
        start.release(token);
        start.round_of(Operation::Write, |_| true);
        *start.surveys.last().expect("a zero write")
    };
    let again = fail(&mut start, twice);
    fail(&mut start, single);
    fail(&mut start, again);
    for token in start.held.clone() {
        start.release(token);
    }
    start.finish();
    let writes = written(&control);
    let tries = |unit: u64| writes.iter().filter(|write| write.0 == unit * UNIT).count();
    assert_eq!(
        (tries(18), tries(20), writes.len()),
        (3, 2, READS + 3),
        "two failures of one zero write and one of another, each written again over its own range"
    );
    ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, BOOTSTRAPPING));
    assert!(volume.zeroed());
    let zero = |unit| unit_of(&rig.store, unit).iter().all(|&byte| byte == 0);
    assert!(zero(18) && zero(20));
}

#[test]
fn a_zero_write_that_is_never_answered_among_others_ends_the_start_held_past_the_command_bound_and_later_starts_clear_and_open()
 {
    const T0: u64 = 7_000_000_000;
    const UNANSWERED: usize = 4;
    let rig = Rig::over(used_media(1 << 22), (1, 16));
    let (mut volume, control) = rig.attach();
    mark(&rig.store, &volume, 15..40);
    volume.storage().platform.ticks(&[Some(T0)]);
    let mut start = Start::formatted(&mut volume, &control);
    hold_zeros(&mut start, rig.bound);
    control.fault(start.held[UNANSWERED], Fault::DropCommand);
    for token in start.held.clone() {
        start.release(token);
    }
    for _ in 0..64 {
        start.round_of(Operation::Write, |_| false);
    }
    assert!(
        start.running() && written(&control).len() == READS,
        "premise: every zero write went out and the start waits for the one that the device dropped"
    );
    let storage = start.volume.storage();
    storage
        .platform
        .ticks(&[Some(T0 + BOOTSTRAP_COMMAND_BOUND_NS + 1)]);
    for _ in 0..4 {
        start.round_of(Operation::Write, |_| false);
    }
    assert!(!start.running(), "the start ends past the command bound");
    ended_ahead_of_its_roots(&mut volume, &control, (&rig.store, BOOTSTRAPPING));
    assert!(!volume.zeroed());
    let left = unit_of(&rig.store, 15 + UNANSWERED as u64);
    assert!(
        left.iter().any(|&byte| byte != 0),
        "premise: the unanswered write moved no byte"
    );
    drop(volume);
    assert_eq!(
        opened(&rig.store).0,
        2,
        "one start clears the unit that is left, one opens"
    );
    holds_zeros_in(&rig.store, 15 * 4_096..40 * 4_096);
}
