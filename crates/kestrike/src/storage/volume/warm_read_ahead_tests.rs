use std::collections::BTreeSet;

use super::super::super::helpers::OUTPUT_PER_BYTE;
use super::super::super::report::WarmReport;
use super::*;
use crate::storage::PoolKind;
use crate::storage::device::DeviceStatus;
use crate::storage::device::sim::{Fault, SimConfig};
use crate::storage::volume_fixture::pools_maintained;

#[derive(Debug, Clone, Copy)]
struct Reads {
    windows: usize,
    buffers: u32,
    reversed: bool,
    failing: Option<u64>,
}

const ONE_BY_ONE: Reads = Reads {
    windows: 2,
    buffers: 1,
    reversed: false,
    failing: None,
};

const AHEAD: Reads = Reads {
    buffers: 12,
    reversed: true,
    ..ONE_BY_ONE
};

#[derive(Debug, PartialEq, Eq)]
struct Loaded {
    outcome: MetadataOutcome,
    warm: WarmReport,
    reads: BTreeSet<(u64, u32)>,
    served: Vec<u16>,
}

fn opened<R>(
    (store, named, suffix): (&Media, NamedCheckpoint, Suffix),
    how: Reads,
    run: impl for<'s> FnOnce(
        &'s Storage<TestPlatform>,
        &mut TestVolume<'s, '_>,
        &SimControl,
        &dyn Fn() -> u32,
    ) -> R,
) -> R {
    let storage = wide(|limits| {
        limits.input_bytes = how.windows * IO_UNIT;
        limits.output_bytes = how.windows * IO_UNIT * OUTPUT_PER_BYTE;
    });
    let heap = TestPlatform::heap(4096);
    let buffers = pools_maintained(heap, (4, BUFFER), (9, BUFFER), (how.buffers, 4096), 2);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let record = manifest(named, 0, &[suffix], authority.session.generation().get());
    let source = WarmSource::new(&record, WIDE_LAYOUT, &authority.session, &fenced(&[]));
    authority.warm = source.map(Box::new);
    let config = SimConfig {
        queue_depth: 24,
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(store), facts(BUFFER));
    PARK.with(|park| park.set(true));
    let mut volume = attached(&storage, &buffers, disk, authority, 24);
    let free = || buffers.report(PoolKind::Maintenance).free;
    let ran = run(&storage, &mut volume, &control, &free);
    PARK.with(|park| park.set(false));
    ran
}

fn loaded(tenure: (&Media, NamedCheckpoint, Suffix), how: Reads) -> (Loaded, usize) {
    opened(tenure, how, |storage, volume, control, _| {
        ended(storage, volume, control, how)
    })
}

fn ended<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut TestVolume<'s, '_>,
    control: &SimControl,
    how: Reads,
) -> (Loaded, usize) {
    let (mut out, mut seen, mut most, mut failed) = (Vec::new(), 0, 0, false);
    for _ in 0..20_000u32 {
        if !volume.readiness().initializing() {
            break;
        }
        super::super::tests::tick(volume, control);
        let submitted = slot_submitted(control);
        for &(token, start) in &submitted[seen..] {
            if how.failing == Some(start) && !std::mem::replace(&mut failed, true) {
                control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
            control.hold(token);
            out.push(token);
        }
        most = most.max(out.len());
        if submitted.len() == seen && !out.is_empty() {
            let at = if how.reversed { out.len() - 1 } else { 0 };
            control.release(out.remove(at));
        }
        seen = submitted.len();
    }
    let (outcome, warm) = (volume.metadata_outcome(), volume.recovery_report().warm);
    let reads = prefix_reads(control).into_iter().collect();
    let mut served = Vec::new();
    if outcome == MetadataOutcome::Open {
        live(storage, volume);
        let mut reader = storage.register().unwrap();
        served.extend(
            (1..=WIDE as u16)
                .filter(|n| read_or_miss(&mut reader, volume, control, &wide_key(*n)).is_some()),
        );
    }
    let loaded = Loaded {
        outcome,
        warm,
        reads,
        served,
    };
    (loaded, most)
}

#[test]
fn a_load_whose_reads_end_newest_first_over_two_windows_is_the_load_of_one_read_at_a_time() {
    const AT: u64 = 9;
    for (damage, behind) in [
        ("none", None),
        ("a cut log", Some(0)),
        ("a torn block", Some(0xEE)),
    ] {
        let (store, named, mut suffix, _) = wide_tenure();
        if damage != "none" {
            suffix.certified = AT;
        }
        let unit = |lsn: u64| block_start(&WIDE_LAYOUT, lsn);
        let bytes = match damage {
            "a torn block" => unit(AT) + IO_UNIT / 2..unit(AT) + IO_UNIT,
            _ => unit(AT)..unit(WIDE_BLOCKS - 1) + IO_UNIT,
        };
        if let Some(byte) = behind {
            store.borrow_mut()[bytes].fill(byte);
        }
        let tenure = (&store, named, suffix);
        let (one, most) = loaded(tenure, ONE_BY_ONE);
        assert_eq!(most, 1, "{damage}: premise");
        let removed = match damage {
            "none" => WIDE_BLOCKS as usize,
            _ => AT as usize,
        };
        match damage {
            "a torn block" => assert_ne!(one.outcome, MetadataOutcome::Open, "{one:?}"),
            _ => assert_eq!(one.served.len(), WIDE - removed, "{damage}: {one:?}"),
        }
        let (ahead, most) = loaded(tenure, AHEAD);
        assert_eq!(
            most, 12,
            "{damage}: the reads out at once over twelve buffers"
        );
        assert_eq!(ahead, one, "{damage}");
    }
}

#[test]
fn a_load_in_which_one_read_fails_among_the_reads_out_is_the_load_in_which_it_fails_alone() {
    let (store, named, suffix, _) = wide_tenure();
    let tenure = (&store, named, suffix);
    let (whole, _) = loaded(tenure, ONE_BY_ONE);
    assert_eq!(whole.outcome, MetadataOutcome::Open, "premise");
    for &(start, _) in &whole.reads {
        let failing = Some(start);
        let (one, _) = loaded(
            tenure,
            Reads {
                failing,
                ..ONE_BY_ONE
            },
        );
        assert_ne!(one, whole, "premise: the read at {start} failed");
        for reversed in [false, true] {
            let how = Reads {
                failing,
                reversed,
                ..AHEAD
            };
            assert_eq!(loaded(tenure, how).0, one, "the read at {start}: {how:?}");
        }
    }
}

#[test]
fn a_stop_with_reads_out_keeps_the_buffer_of_each_until_its_own_end() {
    use crate::failover::serving::{Cause, Event};
    let (store, named, suffix, _) = wide_tenure();
    let tenure = (&store, named, suffix);
    for cut in [Cut::Close, Cut::Gone, Cut::Withdraw] {
        for landed in [0, 5] {
            opened(tenure, AHEAD, |storage, volume, control, free| {
                let (mut out, mut seen) = (Vec::new(), 0);
                for _ in 0..64 {
                    super::super::tests::tick(volume, control);
                    for &(token, _) in &slot_submitted(control)[seen..] {
                        control.hold(token);
                        out.push(token);
                    }
                    seen = out.len();
                }
                assert_eq!(free(), 0, "premise: each buffer is under a read");
                for token in out.split_off(12 - landed) {
                    control.release(token);
                }
                super::super::tests::tick(volume, control);
                assert_eq!(free(), 0, "{cut:?}: a landed read keeps its buffer");
                match cut {
                    Cut::Close => _ = volume.close(),
                    Cut::Gone => control.set_gone(),
                    _ => _ = volume.authority_event(Event::Withdraw(Cause::Planned)),
                }
                for token in std::iter::once(None).chain(out.drain(..).rev().map(Some)) {
                    if let Some(token) = token {
                        control.release(token);
                    }
                    for _ in 0..4 {
                        super::super::tests::tick(volume, control);
                    }
                    let ended = 12 - control.outstanding() as u32;
                    let waits = cut == Cut::Withdraw;
                    let least = if waits { 0 } else { ended };
                    assert!(
                        (least..=ended).contains(&free()),
                        "{cut:?}, {landed} landed: {ended} reads ended and {} buffers are free",
                        free()
                    );
                }
                assert_eq!((free(), resident(storage)), (12, 0), "{cut:?}");
            });
        }
    }
}

#[test]
fn a_helper_that_fails_with_reads_landed_ends_the_load_and_the_next_start_loads_the_same_record() {
    use super::super::super::helpers;
    use crate::storage::recovery::checkpoint as slot;
    let (store, named, suffix, _) = wide_tenure();
    let tenure = (&store, named, suffix);
    let before = store.borrow().clone();
    let (whole, _) = loaded(tenure, AHEAD);
    assert_eq!(whole.outcome, MetadataOutcome::Open, "premise");
    for (failure, plant) in [
        ("a helper's panic", &helpers::PANIC),
        ("a window job's panic", &slot::WINDOW_PANIC),
        ("a destination job's panic", &slot::PANIC),
        ("a replay job's panic", &slot::REPLAY_PANIC),
        ("a window's refused chunks", &slot::CHUNKS_REFUSED),
        ("a destination's refused room", &slot::ROOM_REFUSED),
    ] {
        for reversed in [false, true] {
            let how = Reads { reversed, ..AHEAD };
            plant.set(true);
            let (failed, most, free, outstanding) =
                opened(tenure, how, |storage, volume, control, free| {
                    let (failed, most) = ended(storage, volume, control, how);
                    (failed, most, free(), control.outstanding())
                });
            plant.set(false);
            assert_eq!(most, 12, "premise: {failure} with twelve reads out");
            assert_eq!(
                (failed.outcome, failed.warm.installed),
                (MetadataOutcome::MetadataFailed, 0),
                "{failure}, {how:?}"
            );
            assert_eq!((free, outstanding), (12, 0), "{failure}, {how:?}");
            assert!(store.borrow()[..] == before[..], "{failure}: the media");
            assert_eq!(loaded(tenure, how).0, whole, "the start behind {failure}");
        }
    }
}

#[test]
fn the_two_halves_of_a_settle_are_out_at_once_under_the_charge_of_one_guard() {
    use super::super::super::helpers::Output;
    use crate::storage::recovery::checkpoint::Done;
    let (store, named, suffix, _) = wide_tenure();
    let halves = opened(
        (&store, named, suffix),
        ONE_BY_ONE,
        |_, volume, control, _| {
            let mut halves = Vec::new();
            for _ in 0..20_000 {
                if !volume.readiness().initializing() {
                    break;
                }
                control.tick(64);
                let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                let reading = volume.metadata.reading.as_mut();
                let guard = reading.map(|reading| reading.reader.decode().guard_bytes());
                let helpers = volume.metadata.helpers.as_mut();
                let Some((guard, helpers)) = guard.zip(helpers) else {
                    volume.release_parked();
                    continue;
                };
                let (live, held) = helpers.held();
                let ran = helpers.parked().map(|(ran, _)| ran.iter());
                let kinds = ran
                    .into_iter()
                    .flatten()
                    .filter_map(|(_, _, output)| match output {
                        Ok(Output::Slot(Done::Lists(_))) => Some("lists"),
                        Ok(Output::Slot(Done::Replay(_))) => Some("rest"),
                        _ => None,
                    });
                let kinds: Vec<_> = kinds.collect();
                if !kinds.is_empty() {
                    let windows = (live as usize - kinds.len()) * IO_UNIT;
                    halves.push((kinds, held.input - windows == guard));
                }
                volume.release_parked();
            }
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            halves
        },
    );
    assert_eq!(halves, [(vec!["lists", "rest"], true)]);
}
