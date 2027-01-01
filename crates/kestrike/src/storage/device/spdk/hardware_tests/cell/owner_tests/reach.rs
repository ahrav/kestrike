super::super::binding::head_form! {
use super::*;

/// Over a device that states single reach, the owner's cold open enrolls the label through the soak store, reaches
/// `Live` behind a shard-record read, and its fills are acknowledged.
#[test]
fn a_single_reach_device_opens_cold_through_the_soak_s_composition_and_serves_fills() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::failover::records::{LabelState, Reach};
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.lock.directory().anchored().join("mappings")).unwrap();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    rig.reach = Some(super::super::sim::SingleReach {
        draw: Box::new(move || crate::soak::tenancy(lock, pair)),
        pair,
        reach: Reach::Instance,
        records: None,
        failed: None,
        closed: 0,
        turn: None,
    });
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open")
    );
    let records = rig.records().expect("the tenure's store handle");
    assert!(records.sent_at().is_some(), "a read opened the window");
    let label = records.enrolled().and_then(|read| read.value().label);
    assert_eq!(
        label.map(|label| label.state),
        Some(LabelState::Committed),
        "the open committed the label ahead of Live"
    );
    let stated = super::super::binding::label(rig.records().map(|records| &*records));
    assert_eq!(stated, "committed", "the word an open's record states");
    assert_eq!(super::super::binding::label(None), "shared");
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
}

fn single_reach<'a>(
    setup: &'a mut crate::bind::authority_tests::Setup,
    arena: &'a BufferArena<TestPlatform>,
    dir: &std::path::Path,
    superseded: bool,
) -> Sim<'a> {
    let mut mappings = setup.lock.mappings().unwrap();
    let recorded = mappings.nvme.take().unwrap();
    mappings.nvme = Some(crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..recorded
    });
    mappings.write(&setup.lock.directory().anchored().join("mappings")).unwrap();
    let mut rig = Sim::new(arena, shape().bytes);
    zero(&mut rig, dir, &shape()).unwrap();
    let pair = crate::storage::gate_fixture::own();
    let lock = &mut setup.lock;
    rig.reach = Some(super::super::sim::SingleReach {
        draw: Box::new(move || {
            let drawn = crate::soak::tenancy(lock, pair);
            if superseded {
                drop(crate::soak::tenancy(lock, pair));
            }
            drawn
        }),
        pair,
        reach: crate::failover::records::Reach::Instance,
        records: None,
        failed: None,
        closed: 0,
        turn: None,
    });
    rig
}

type Time = std::rc::Rc<std::cell::Cell<u64>>;

/// When `time.get() == 0`, `held` samples `volume.serving_now()` so the clock switch preserves serving time. Advancing `time` by the report period makes the tenancy's next shard read due independently of wall time.
fn held(volume: &mut RigVolume<'_, '_, Capped<SimDisk>>, time: &Time) {
    if time.get() == 0 {
        time.set(volume.serving_now());
        let clock = crate::storage::volume_fixture::ServingTime(std::rc::Rc::clone(time));
        volume.set_serving_clock(Box::new(clock));
    }
}

/// Advancing the held clock by `READ_DUE_US` makes the tenancy's next shard read due.
const READ_DUE_US: u64 = 1_000_000;

const OTHER_ROOT_READS: usize = crate::failover::records::ROOT_UNITS as usize - 2;

const _: () = assert!(OTHER_ROOT_READS == 6);

const SECOND_NOMINAL_READS: usize = 2;
const SECOND_SURVEY_READS: usize = 9;

/// The fixture makes a shard read due from poll `REOPENS - 1` of the warm wait, so poll `REOPENS` reopens the window.
const REOPENS: usize = 18 + 2 * OTHER_ROOT_READS;

/// `polls` counts polls where the volume's readiness differs from `Closed`, even while the record window is closed. `read` indicates whether a shard read followed window expiry.
struct Reopening {
    record: OpenRecord,
    polls: usize,
    closed_at: usize,
    held_in: Option<(bool, bool)>,
    read: bool,
    owner: bool,
    attached: bool,
}

impl Reopening {
    fn opened(&self) -> (Opened, &str, bool) {
        let record = &self.record;
        (record.open, record.reason_code.as_str(), record.fallback)
    }

    fn waited_closed(&self, waiting: crate::storage::Readiness) {
        assert!(
            self.closed_at < REOPENS - 1,
            "the window closed at poll {}",
            self.closed_at
        );
        assert_eq!(
            self.held_in,
            Some((true, false)),
            "the open waited at {waiting:?} under a closed window at poll {}",
            REOPENS - 1
        );
    }
}

/// The fixture gives the warm open a `POLLS`-poll budget. On the first `Loaded` poll, it begins replay if `waiting` is `Replaying`, then expires the record window.
fn reopening<const POLLS: usize>(
    waiting: crate::storage::Readiness,
    attach: &mut dyn owner::Attach,
) -> Reopening {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    let time = Time::default();
    let reads = std::rc::Rc::new(std::cell::Cell::new((0_usize, None, None, None)));
    let noted = std::rc::Rc::clone(&reads);
    let (mut steps, mut unclosed, mut closed, mut held_in) = (0, 0, None, None);
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        held(volume, &time);
        steps += 1;
        unclosed += usize::from(volume.readiness() != Readiness::Closed);
        if closed.is_none() && volume.readiness() == Readiness::Loaded {
            if waiting == Readiness::Replaying {
                let begun = super::super::binding::begin_replay(volume, Some(&mut *records));
                assert!(matches!(begun, Ok(Some(true))), "{begun:?}");
            }
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = Some((steps, records.sent_at()));
        }
        if steps == REOPENS - 1 {
            held_in = Some((volume.readiness() == waiting, volume.record_window_open()));
            time.set(time.get() + READ_DUE_US);
        }
        noted.set((unclosed, closed, records.sent_at(), held_in));
    }));
    let mut rig = Tight::<POLLS>::over(sim);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, attach);
    let (polls, closed, last_read, held_in) = reads.get();
    let (closed_at, read_ahead) = closed.expect("the load reached Loaded");
    let owner = state::read(scratch.path(), state::OWNER).unwrap().is_some();
    let attached = rig.sim.attached();
    if let Some(tenure) = tenure {
        clean_stop(&mut rig, tenure).unwrap();
    }
    Reopening {
        record,
        polls,
        closed_at,
        held_in,
        read: last_read != read_ahead,
        owner,
        attached,
    }
}

/// If the window expires while the warm open waits at `waiting`, a shard read on the final allowed poll reopens the window and the open returns `Opened::Warm`.
fn a_window_reopens_on_the_warm_wait_s_last_poll(waiting: crate::storage::Readiness) {
    let got = reopening::<REOPENS>(waiting, &mut || Ok(()));
    got.waited_closed(waiting);
    assert_eq!(
        got.polls, REOPENS,
        "the open made every poll of its patience"
    );
    assert!(got.read, "the last poll made a shard read");
    assert_eq!(got.opened(), (Opened::Warm, "Open", false), "{:?}", got.record);
}

#[test]
fn a_window_closed_at_loaded_that_reopens_on_the_warm_wait_s_last_poll_is_replayed() {
    a_window_reopens_on_the_warm_wait_s_last_poll(crate::storage::Readiness::Loaded);
}

#[test]
fn a_window_closed_at_replaying_that_reopens_on_the_warm_wait_s_last_poll_is_replayed() {
    a_window_reopens_on_the_warm_wait_s_last_poll(crate::storage::Readiness::Replaying);
}

const SHORT: usize = REOPENS - 4;

#[test]
fn a_caller_s_taken_turns_carry_a_replay_s_wait_past_the_rig_s_patience() {
    use crate::storage::Readiness;
    for waiting in [Readiness::Loaded, Readiness::Replaying] {
        let mut every = Turns {
            taken: REOPENS,
            then: Some(Turn::Over),
        };
        let taken = reopening::<SHORT>(waiting, &mut every);
        taken.waited_closed(waiting);
        assert_eq!(taken.opened(), (Opened::Warm, "Open", false), "{waiting:?}");
        assert_eq!((taken.polls, taken.read), (REOPENS, true), "{waiting:?}");

        let patient = reopening::<SHORT>(waiting, &mut || Ok(()));
        assert!(patient.closed_at < SHORT, "{waiting:?}");
        assert_eq!(
            patient.opened(),
            (Opened::Refused, "Replay", false),
            "{waiting:?}"
        );
        assert_eq!((patient.polls, patient.read), (SHORT, false), "{waiting:?}");
    }
}

#[test]
fn a_caller_s_over_or_cut_on_a_replay_turn_ends_the_wait_ahead_of_that_turn_s_poll() {
    use crate::storage::Readiness;
    for waiting in [Readiness::Loaded, Readiness::Replaying] {
        let mut granted = Turns {
            taken: REOPENS,
            then: Some(Turn::Over),
        };
        let warm = reopening::<{ 1 << 20 }>(waiting, &mut granted);
        warm.waited_closed(waiting);
        assert_eq!(warm.opened(), (Opened::Warm, "Open", false), "{waiting:?}");
        assert_eq!((warm.polls, warm.read), (REOPENS, true), "{waiting:?}");

        let ended = Cut::new("ended");
        let denials = [
            (Turn::Over, "Replay", None),
            (Turn::Cut(ended.clone()), "warm-wait", Some(ended)),
        ];
        for (then, code, cut) in denials {
            let at = format!("{then:?} at {waiting:?}");
            let taken = REOPENS - 1;
            let then = Some(then);
            let mut denied = Turns { taken, then };
            let got = reopening::<{ 1 << 20 }>(waiting, &mut denied);
            got.waited_closed(waiting);
            assert_eq!(got.opened(), (Opened::Refused, code, false), "{at}");
            assert_eq!(got.record.cut, cut, "{at}");
            assert_eq!((got.polls, got.read), (REOPENS - 1, false), "{at}");
            assert_eq!((got.owner, got.attached), (true, false), "{at}");
        }
    }
}

#[test]
fn a_cold_single_reach_open_whose_window_closes_at_loaded_goes_live_behind_the_next_read() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let (mut closed, mut waited) = (false, 0);
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&reads);
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        if !closed && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = true;
        } else if closed && waited < 3 {
            waited += 1;
            if waited == 3 {
                records.read(volume, 0).expect("a naming read");
                counted.set(counted.get() + 1);
            }
        }
    }));
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open"),
        "{first:?}"
    );
    assert_eq!(reads.get(), 1, "the open waited for the next read");
    assert!(!first.fallback);
    clean_stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_cold_single_reach_open_whose_window_closes_at_unformatted_formats_behind_the_next_read() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::MetadataOutcome;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let (mut closed, mut waited) = (false, 0);
    let reads = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&reads);
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        if !closed && volume.metadata_outcome() == MetadataOutcome::Unformatted {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            assert!(!volume.record_window_open(), "premise: the window closed");
            closed = true;
        } else if closed && waited < 3 {
            waited += 1;
            if waited == 3 {
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unformatted,
                    "premise: the format waits for the window"
                );
                records.read(volume, 0).expect("a naming read");
                counted.set(counted.get() + 1);
            }
        }
    }));
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open"),
        "{first:?}"
    );
    assert_eq!(reads.get(), 1, "the format waited for the next read");
    assert!(!first.fallback);
    clean_stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_cold_single_reach_open_whose_tenure_is_superseded_ends_with_the_withdrawal() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), true);
    let storages = Storages::default();
    let (first, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none(), "{first:?}");
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Refused, "Withdrawn { cause: Flipped }"),
        "{first:?}"
    );
}

#[test]
fn a_warm_single_reach_open_spends_one_wait_on_its_load_and_its_replay() {
    const POLLS: usize = 512;
    let (second, owner, (warm, teardown)) = outwaited_in_its_replay::<POLLS>(&mut || Ok(()));
    assert_eq!(
        (second.open, second.reason_code.as_str(), second.fallback),
        (Opened::Refused, "Replay", false),
        "the warm open's replay ran out with no cold fallback: {second:?}"
    );
    assert!(owner, "a verified warm load keeps its owner file");
    assert_eq!(
        warm, POLLS,
        "the load and the replay share one wait; the teardown stepped {teardown} times"
    );
}

/// With the replay window closed after load, `Turn::Over` has the same effect as exhausting the poll budget: the warm wait consumes one poll per granted turn, and the open returns `Opened::Refused` with reason `Replay` and `fallback == false`.
#[test]
fn a_warm_single_reach_open_whose_caller_ends_the_wait_in_its_replay_is_refused_as_replay() {
    const TAKEN: usize = 64;
    let mut turns = Turns {
        taken: TAKEN,
        then: Some(Turn::Over),
    };
    let (second, owner, (warm, _)) = outwaited_in_its_replay::<{ 1 << 20 }>(&mut turns);
    assert_eq!(
        (second.open, second.reason_code.as_str(), second.fallback),
        (Opened::Refused, "Replay", false),
        "{second:?}"
    );
    assert!(owner, "a verified warm load keeps its owner file");
    assert_eq!(warm, TAKEN);
}

fn outwaited_in_its_replay<const POLLS: usize>(
    attach: &mut dyn owner::Attach,
) -> (OpenRecord, bool, (usize, usize)) {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    let time = Time::default();
    let mut closed = false;
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        held(volume, &time);
        if !closed && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed = true;
        }
    }));
    let mut rig = Tight::<POLLS>::over(sim);
    let storages = Storages::default();
    let (second, tenure) = open(&mut rig, scratch.path(), &shape(), &storages, attach);
    assert!(tenure.is_none(), "{second:?}");
    let owner = state::read(scratch.path(), state::OWNER).unwrap().is_some();
    let seen = rig.seen.take();
    let ended = seen.iter().rposition(|seen| *seen == Seen::Latch).unwrap();
    let poll = |seen: &&Seen| matches!(seen, Seen::Poll { .. });
    let warm = seen[..ended].iter().filter(poll).count();
    let teardown = seen[ended..].iter().filter(poll).count();
    (second, owner, (warm, teardown))
}

fn failed_at_the_last_step<const POLLS: usize>() -> (OpenRecord, bool, bool) {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::storage::Readiness;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut sim, tenure).unwrap();
    let time = Time::default();
    let closed = std::rc::Rc::new(std::cell::Cell::new(false));
    let loaded = std::rc::Rc::clone(&closed);
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        held(volume, &time);
        if !closed.get() && volume.readiness() == Readiness::Loaded {
            let now = volume.serving_now();
            volume.authority_event(crate::failover::serving::Event::Expire { now });
            closed.set(true);
        }
    }));
    let mut rig = Tight::<POLLS> {
        fail_at: Some(POLLS),
        ..Tight::over(sim)
    };
    let storages = Storages::default();
    let (second, tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(tenure.is_none(), "{second:?}");
    let kept = state::read(scratch.path(), state::OWNER).unwrap().is_some();
    (second, kept, loaded.get())
}

#[test]
fn a_read_failure_at_the_warm_wait_s_last_step_refuses_the_open_with_that_failure() {
    let in_the_load = failed_at_the_last_step::<4>();
    let in_the_replay = failed_at_the_last_step::<512>();
    for (at, (second, kept, loaded)) in [(4, in_the_load), (512, in_the_replay)] {
        assert_eq!(loaded, at == 512, "the load ran {at} polls");
        assert!(
            !second.fallback,
            "the warm open read the failure of its last step: {second:?}"
        );
        assert_eq!(
            (second.open, second.reason_code.as_str()),
            (Opened::Refused, "Planted"),
            "{second:?}"
        );
        assert!(
            kept,
            "the warm open's terminal refusal keeps the owner file"
        );
    }
}

/// Writes a slot at the shard record file's offset zero whose digest holds and whose value does not decode as a
/// shard record, under a version above any the store wrote, so the store's next read of the shard is that value.
fn plant_undecodable_shard(state: &std::path::Path) {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::FileExt;
    let (version, value) = (1_u64 << 40, [0xff_u8; 7]);
    let len = value.len() as u32;
    let digest = Sha256::new()
        .chain_update(0_u64.to_be_bytes())
        .chain_update(version.to_be_bytes())
        .chain_update(len.to_be_bytes())
        .chain_update(value)
        .finalize();
    let mut slot = Vec::new();
    slot.extend_from_slice(&version.to_be_bytes());
    slot.extend_from_slice(&len.to_be_bytes());
    slot.extend_from_slice(&digest);
    slot.extend_from_slice(&value);
    let path = state.join(crate::soak::STORE_DIR).join("shard-1");
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.write_all_at(&slot, 0).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn a_shard_record_that_does_not_decode_ends_the_exercise_loop_with_the_store_s_refusal() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::failover::records::CodecError;
    use crate::storage::store::StoreError;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let state = setup.state.clone();
    let scratch = super::super::commands_tests::state_scratch();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let time = Time::default();
    let (clock, reads) = (std::rc::Rc::clone(&time), Time::default());
    let read = std::rc::Rc::clone(&reads);
    let mut last = None;
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, records| {
        held(volume, &clock);
        if last != records.sent_at() {
            last = records.sent_at();
            read.set(read.get() + 1);
        }
    }));
    let storages = Storages::default();
    let (first, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    plant_undecodable_shard(&state);
    let ahead = reads.get();
    time.set(time.get() + READ_DUE_US);
    let started = std::time::Instant::now();
    let served = super::super::exercise::serve(
        &mut rig,
        scratch.path(),
        (&shape(), 7),
        ("made-run-1", 1),
        tenure,
        || started.elapsed() > std::time::Duration::from_secs(10),
        (|| Some(0), || true, 60),
    );
    let cut = served.expect_err("a shard record that does not decode gave a clean stop");
    let refusal = crate::soak::SoakFailure::Records {
        class: crate::failover::report::StoreClass::Codec,
        error: StoreError::Codec(CodecError::Length),
    };
    assert_eq!(cut.what, format!("read-step {refusal:?}"));
    let made = reads.get() - ahead;
    assert_eq!(made, 1, "the serve loop made the refused read alone");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "the refusal ended the loop ahead of the stop request"
    );
}

/// A zeroing behind an enrolled tenure removes the rig's store, and the next open enrolls a label of its own in the store it makes, whether that store reads its own identity or repeats the removed store's.
#[test]
fn a_single_reach_rig_zeroes_behind_an_enrolled_tenure_and_the_next_open_enrolls_again() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::failover::records::LabelState;
    let _gated = crate::storage::gated();
    for repeats in [false, true] {
        let mut setup = crate::bind::authority_tests::Setup::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let state = setup.state.clone();
        let store = state.join(crate::soak::STORE_DIR);
        let mut rig = single_reach(&mut setup, &arena, &state, false);
        let label = |rig: &mut Sim<'_>| {
            let records = rig.records().expect("the tenure's store handle");
            let label = records.enrolled().and_then(|read| read.value().label);
            label.expect("the open enrolled a label")
        };
        let storages = Storages::default();
        let (first, tenure) = opened(&mut rig, &state, &storages);
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        let earlier = label(&mut rig);
        clean_stop(&mut rig, tenure).unwrap();
        let enrolled = identity_of(&store);
        let repeating = repeats.then(|| owner::Repeating::of(&enrolled));
        assert_eq!(zero(&mut rig, &state, &shape()), Ok(()), "{repeats}");
        assert!(!store.exists(), "the zeroing removed the rig's store");
        let storages = Storages::default();
        let (second, tenure) = opened(&mut rig, &state, &storages);
        drop(repeating);
        assert_eq!(
            (second.open, second.reason_code.as_str()),
            (Opened::Cold, "Open"),
            "{repeats}: {second:?}"
        );
        let fresh = label(&mut rig);
        assert_eq!(
            (earlier.state, fresh.state),
            (LabelState::Committed, LabelState::Committed)
        );
        assert_ne!(fresh.id, earlier.id, "{repeats}");
        clean_stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_damaged_warm_load_that_ends_on_the_wait_s_last_poll_takes_the_cold_fallback() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    const LOAD_POLLS: usize = 13 + 2 * OTHER_ROOT_READS;
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    drive(&mut sim, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut sim, tenure).unwrap();
    let layout = shape().layout().unwrap();
    let unit = layout.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    sim.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    let time = Time::default();
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| held(volume, &time)));
    let mut rig = Tight::<LOAD_POLLS>::over(sim);
    let storages = Storages::default();
    let (second, _tenure) = open(
        &mut rig,
        scratch.path(),
        &shape(),
        &storages,
        &mut || Ok(()),
    );
    assert!(
        second.fallback,
        "the damaged load takes the fallback: {second:?}"
    );
    assert_ne!(second.reason_code, "Replay", "{second:?}");
    let seen = rig.seen.take();
    let loaded = seen
        .iter()
        .position(|seen| *seen == Seen::Poll { loading: false });
    let polls = seen[..loaded.unwrap()].iter();
    let polls = polls.filter(|seen| matches!(seen, Seen::Poll { .. }));
    assert_eq!(
        polls.count() + 1,
        LOAD_POLLS,
        "the load ended on the last poll"
    );
}

/// Under `OwnerLock`, `held` rejects a mappings record with kind `nvme` and PCI ID `1d0f:cd01`, and `attachable`
/// refuses it with the code `mappings` before the soak store exists.
#[test]
fn the_device_rig_refuses_a_single_reach_mapping_at_its_admission_ahead_of_the_soak_store() {
    use super::super::binding::{Check, OwnerLock, held};
    use super::super::device::attachable;
    use super::super::measure_steps_tests::{freed, made_host};
    let _quiet = quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = super::super::binding::Record::sample();
    mappings.write(&scratch.held_at(&state));
    let (instance, boot) = mappings.pair();
    let host = made_host(&scratch.path().join("now"), instance, boot);
    let (ebs, _) = mappings.standing(Check::Current).unwrap();
    let path = super::super::binding::mappings_path(&scratch.held_at(&state));
    let mut single = crate::bind::Mappings::read_regular(&path).unwrap();
    single.nvme = single.nvme.map(|nvme| crate::bind::NvmeBinding {
        kind: crate::bind::DeviceKind::Nvme,
        pci: (0x1d0f, 0xcd01),
        serial: "AWS1F2E3D4C5B6A7980".into(),
        ..nvme
    });
    single.write(&path).unwrap();
    let lock =
        freed(|| OwnerLock::acquire(&state).map_err(|_| "the owner lock".to_owned())).unwrap();
    assert_eq!(
        held(&lock, (instance, boot)),
        Err("the mappings file records a device of another kind".to_owned())
    );
    drop(lock);
    let admitted = freed(|| match attachable(&host, &state, &ebs) {
        Ok(_) => Ok(None),
        Err(refused) if refused.code == "lock" => Err("the owner lock".to_owned()),
        Err(refused) => Ok(Some(refused.code)),
    });
    assert_eq!(admitted, Ok(Some("mappings".to_owned())));
    assert!(!state.join(crate::soak::STORE_DIR).exists());
}

type Sighted = (
    Option<crate::storage::recovery::FormatId>,
    Option<crate::failover::records::Label>,
);

/// `sighted_open` pairs the `OpenRecord` with the root format ID and enrolled label last observed by `turn`, if `turn` ran.
fn sighted_open(
    rig: &mut Sim<'_>,
    dir: &std::path::Path,
    sighted: &std::cell::Cell<Option<Sighted>>,
) -> (OpenRecord, Option<Sighted>) {
    sighted.set(None);
    let storages = Storages::default();
    let (record, tenure) = open(rig, dir, &shape(), &storages, &mut || Ok(()));
    if let Some(tenure) = tenure {
        clean_stop(rig, tenure).unwrap();
    }
    (record, sighted.take())
}

/// Refusing a pre-zeroing store on single reach preserves the label-root invariant even if the removal's second directory sync fails: warm opens after settlement and after recovery load roots whose format ID equals the replacement store's committed label ID. Behind the cut removal the refused store stands at the staging name, so the replacement differs from it in identity; behind a whole removal the replacement commits a label of its own whether it reads its own identity or repeats the removed store's.
#[test]
fn a_store_refused_behind_a_zeroing_leaves_the_label_of_a_later_take_with_the_roots_it_formatted() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use crate::failover::records::{LabelState, Reach};
    use std::collections::VecDeque;
    let _gated = crate::storage::gated();
    let sync = RecordStep::DirectorySync;
    for (cut, repeats) in [(true, false), (false, false), (false, true)] {
        let mut setup = crate::bind::authority_tests::Setup::new();
        let dir = setup.state.clone();
        let store = dir.join(crate::soak::STORE_DIR);
        let mut mappings = setup.lock.mappings().unwrap();
        let recorded = mappings.nvme.take().unwrap();
        mappings.nvme = Some(crate::bind::NvmeBinding {
            kind: crate::bind::DeviceKind::Nvme,
            pci: (0x1d0f, 0xcd01),
            serial: "AWS1F2E3D4C5B6A7980".into(),
            ..recorded
        });
        mappings.write(&setup.lock.directory().anchored().join("mappings")).unwrap();
        let arena = shape().arena(TestPlatform::heap(4096));
        let pair = crate::storage::gate_fixture::own();
        let lock = std::cell::RefCell::new(&mut setup.lock);
        let pending = std::cell::RefCell::new(VecDeque::new());
        let sighted = std::rc::Rc::new(std::cell::Cell::new(None));
        let noted = std::rc::Rc::clone(&sighted);
        let mut rig = Sim::new(&arena, shape().bytes);
        rig.reach = Some(super::super::sim::SingleReach {
            draw: Box::new(|| {
                let drawn = pending.borrow_mut().pop_front();
                let drawn =
                    drawn.unwrap_or_else(|| crate::soak::draw(&mut lock.borrow_mut(), pair));
                drawn.take(&lock.borrow()).unwrap()
            }),
            pair,
            reach: Reach::Instance,
            records: None,
            failed: None,
            closed: 0,
            turn: Some(Box::new(move |volume, records| {
                let label = records.enrolled().and_then(|read| read.value().label);
                noted.set(Some((volume.format_id(), label)));
            })),
        });
        assert_eq!(zero(&mut rig, &dir, &shape()), Ok(()));
        let (first, earlier) = sighted_open(&mut rig, &dir, &sighted);
        assert_eq!(first.open, Opened::Cold, "{first:?}");
        let (earlier_roots, Some(earlier)) = earlier.unwrap() else {
            panic!("the first open committed a label");
        };
        assert_eq!(earlier.state, LabelState::Committed);
        assert_eq!(earlier_roots, Some(earlier.id));
        let held = dir.join("held-store");
        std::fs::rename(&store, &held).unwrap();
        assert_eq!(zero(&mut rig, &dir, &shape()), Ok(()));
        std::fs::rename(&held, &store).unwrap();
        let refusing = identity_of(&store);

        let mut script = vec![(sync, Scripted::Pass); usize::from(cut)];
        script.extend(cut.then_some((sync, Scripted::Errno(libc::EIO))));
        let mut calls = 0;
        let draw = || {
            calls += 1;
            if calls == 1 {
                return VecDeque::from([Err(Refused::store(owner::RECORDS_REFUSED))]);
            }
            assert!(!store.exists() && !dir.join(owner::KEPT).exists());
            VecDeque::from([Ok(crate::soak::draw(&mut lock.borrow_mut(), pair))])
        };
        let behind = || owner::drawn_behind_zero(&dir, draw);
        let repeating = repeats.then(|| owner::Repeating::of(&refusing));
        let (drawn, _) = scripted(script, Box::new(|_| {}), behind);
        assert_eq!((drawn.is_err(), calls), (cut, if cut { 1 } else { 2 }));
        assert!(!store.exists(), "{cut}");
        pending
            .borrow_mut()
            .extend(drawn.into_iter().flatten().flatten());
        let (second, fresh) = sighted_open(&mut rig, &dir, &sighted);
        drop(repeating);
        assert_eq!(
            (second.open, second.reason_code.as_str()),
            (Opened::Cold, "Open"),
            "{cut} {repeats}: {second:?}"
        );
        let (fresh_roots, Some(fresh)) = fresh.unwrap() else {
            panic!("the second open committed a label");
        };
        assert_eq!(fresh.state, LabelState::Committed, "{cut}");
        assert_eq!(fresh_roots, Some(fresh.id), "{cut}");
        assert_ne!(fresh.id, earlier.id, "{cut} {repeats}");
        let created = identity_of(&store);
        if cut {
            assert_ne!(created, refusing, "the refused store stands staged");
        }

        type Step<'s> = (&'s str, &'s dyn Fn() -> Result<(), Cut>);
        let mut steps: [Step<'_>; 2] = [
            ("the settlement", &|| owner::settle_store(&dir, true)),
            ("the next start", &|| owner::recover_store(&dir)),
        ];
        if cut {
            steps.reverse();
        }
        for (step, run) in steps {
            assert_eq!(run(), Ok(()), "{step} {cut}");
            let (warm, read) = sighted_open(&mut rig, &dir, &sighted);
            assert_eq!(
                (warm.open, warm.reason_code.as_str(), warm.fallback),
                (Opened::Warm, "Open", false),
                "{step} {cut}: {warm:?}"
            );
            assert_eq!(read, Some((Some(fresh.id), Some(fresh))), "{step} {cut}");
            assert_eq!(identity_of(&store), created, "{step} {cut}");
        }
    }
}

type Device = std::rc::Rc<std::cell::RefCell<Option<SimControl>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stepped {
    readiness: crate::storage::Readiness,
    writes: usize,
    outstanding: usize,
}

struct Served {
    served: Result<OwnerFile, Cut>,
    /// `steps` records the device and volume state after each rig step's poll.
    steps: Vec<Stepped>,
    /// `armed` is the length of `steps` at the first turn that starts with the fill's writes outstanding.
    armed: usize,
    reply: String,
    attached: bool,
    /// `clock` records `serve`'s clock-read counts at the start of the turn identified by `armed` and when `serve`
    /// returns.
    clock: (u32, u32),
}

/// When `fail` is true, the first turn that starts with the fill's writes outstanding makes the shard record
/// undecodable and advances the clock by `READ_DUE_US`.
fn served_under_a_fill(fail: bool) -> Served {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use std::io::{Read, Write};
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let state = setup.state.clone();
    let scratch = super::super::commands_tests::state_scratch();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = single_reach(&mut setup, &arena, scratch.path(), false);
    let device = Device::default();
    let watched = std::rc::Rc::clone(&device);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            *watched.borrow_mut() = Some(control.clone());
        }
    }));
    let time = Time::default();
    let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (clock, seen) = (std::rc::Rc::clone(&time), std::rc::Rc::clone(&steps));
    let stepped = std::rc::Rc::clone(&device);
    rig.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        held(volume, &clock);
        let control = stepped.borrow().clone().expect("an attached device");
        seen.borrow_mut().push(Stepped {
            readiness: volume.readiness(),
            writes: control.accepted(Operation::Write),
            outstanding: control.outstanding(),
        });
    }));
    let storages = Storages::default();
    let (first, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let line = super::super::channel::request_line(7, "made-run-1", 1, request(Op::Fill, 1));
    let socket = scratch.path().join(super::super::channel::SOCKET);
    let (mut client, mut armed, mut turns) = (None, None, 0);
    let readings = std::cell::Cell::new(0);
    let requested = || {
        let control = device.borrow().clone().expect("an attached device");
        let writes = control.accepted(Operation::Write);
        if client.is_none() {
            let mut stream = std::os::unix::net::UnixStream::connect(&socket).unwrap();
            stream.write_all(line.as_bytes()).unwrap();
            client = Some((stream, writes));
        }
        let sent = client.as_ref().map_or(0, |(_, sent)| *sent);
        if armed.is_none() && control.outstanding() > 0 && writes > sent {
            armed = Some((steps.borrow().len(), readings.get()));
            if fail {
                plant_undecodable_shard(&state);
                time.set(time.get() + READ_DUE_US);
            }
        }
        turns += usize::from(armed.is_some());
        turns > 64
    };
    let served = super::super::exercise::serve(
        &mut rig,
        scratch.path(),
        (&shape(), 7),
        ("made-run-1", 1),
        tenure,
        requested,
        (
            || {
                readings.set(readings.get() + 1);
                Some(0)
            },
            || true,
            60,
        ),
    );
    let (mut stream, _) = client.expect("the request was sent");
    let wait = std::time::Duration::from_secs(5);
    stream.set_read_timeout(Some(wait)).unwrap();
    let mut reply = String::new();
    stream
        .read_to_string(&mut reply)
        .expect("the owner's end of the stream closed");
    let (armed, read) =
        armed.expect("premise: the fill's writes were outstanding at a turn's start");
    Served {
        served,
        steps: steps.borrow().clone(),
        armed,
        reply,
        attached: rig.attached(),
        clock: (read, readings.get()),
    }
}

#[test]
fn a_read_step_failure_under_a_fill_s_outstanding_writes_closes_admission_and_settles_nothing() {
    use crate::failover::records::CodecError;
    use crate::storage::Readiness;
    use crate::storage::store::StoreError;
    let whole = served_under_a_fill(false);
    let at = whole.armed;
    assert!(
        whole.served.is_ok(),
        "premise: a run with no failure stops clean"
    );
    assert_eq!(
        whole.steps.len(),
        86 + SECOND_SURVEY_READS + 2 * OTHER_ROOT_READS + SECOND_NOMINAL_READS,
        "a run with no failure steps the rig as often as it did, its open included"
    );
    assert!(
        whole.steps[at + 1].writes > whole.steps[at].writes,
        "premise: with no failure the turn of step {at} submits the fill's next writes: {:?}",
        &whole.steps[at..at + 2]
    );
    assert!(
        whole.reply.contains("\"acked\""),
        "premise: with no failure the fill is answered: {}",
        whole.reply
    );

    let cut = served_under_a_fill(true);
    assert_eq!(
        cut.armed, at,
        "both runs reach the fill's first writes alike"
    );
    let refusal = crate::soak::SoakFailure::Records {
        class: crate::failover::report::StoreClass::Codec,
        error: StoreError::Codec(CodecError::Length),
    };
    let served = cut.served.expect_err("the read failure gave a clean stop");
    assert_eq!(served.what, format!("read-step {refusal:?}"));
    assert!(!served.unproven, "the stop quiesced the device");
    assert!(!cut.attached, "the driver is stopped");
    let (ahead, failing) = (cut.steps[at - 1], cut.steps[at]);
    assert_eq!(ahead.readiness, Readiness::Live, "premise: {ahead:?}");
    assert_eq!(
        failing.readiness,
        Readiness::Closed,
        "the failing step closed admission: {failing:?}"
    );
    assert_eq!(
        failing.writes, whole.steps[at].writes,
        "premise: the writes submitted ahead of the failing step: {failing:?}"
    );
    for (step, seen) in cut.steps.iter().enumerate().skip(at) {
        assert_eq!(
            seen.writes, failing.writes,
            "step {step} behind the failure submitted a write: {seen:?}"
        );
    }
    let last = cut.steps.last().unwrap();
    assert_eq!(
        last.outstanding, 0,
        "the writes submitted ahead of the failure came back: {last:?}"
    );
    assert_eq!(
        cut.reply, "",
        "the turn behind the failure settled the fill"
    );
    assert_eq!(
        cut.clock.1 - cut.clock.0,
        1,
        "the failing turn read the clock, which a turn reads ahead of its settlement"
    );
}

fn bound_lock(
    scratch: &super::super::device_tests::BuildScratch,
    (kind, pci, serial): (crate::bind::DeviceKind, (u16, u16), Option<&str>),
) -> OwnerLock {
    super::super::binding::Record::sample().write(&scratch.anchored());
    let path = super::super::binding::mappings_path(&scratch.anchored());
    let mut bound = crate::bind::Mappings::read_regular(&path).unwrap();
    bound.nvme = bound.nvme.map(|nvme| crate::bind::NvmeBinding {
        kind,
        pci,
        serial: serial.map_or_else(|| nvme.serial.clone(), str::to_owned),
        ..nvme
    });
    bound.write(&path).unwrap();
    OwnerLock::acquire(scratch.path()).unwrap()
}

fn single_reach_lock(scratch: &super::super::device_tests::BuildScratch) -> OwnerLock {
    let stated = Some("AWS1F2E3D4C5B6A7980");
    bound_lock(scratch, (crate::bind::DeviceKind::Nvme, (0x1d0f, 0xcd01), stated))
}

type Deferred = std::collections::VecDeque<Result<super::super::device::Queued, Refused>>;

/// `deferred_behind_an_orphan_marker` enrolls a store under `lock`, queues `count` deferred draws and then cuts the store's removal at the marker's unlink. It returns the draws and the removed store's identity, which the marker left in `dir` holds with no entry at the live name.
fn deferred_behind_an_orphan_marker(
    lock: &mut OwnerLock,
    dir: &std::path::Path,
    count: usize,
) -> (Deferred, String) {
    use super::super::device::{Sessions, authorities};
    let store = dir.join(crate::soak::STORE_DIR);
    let mut sessions = Sessions::new(lock);
    assert_eq!(sessions.draw(1), Ok(()));
    let enrolled = sessions.take();
    assert!(
        enrolled.iter().all(Result::is_ok),
        "premise: a take enrolls the store"
    );
    let removed = identity_of(&store);
    let queued = authorities(lock, count);
    assert!(
        queued.iter().all(Result::is_ok),
        "premise: the draws are queued"
    );
    let script = vec![(RecordStep::Unlink, Scripted::Errno(libc::EIO))];
    let (cut, _) = scripted(script, Box::new(|_| {}), || owner::remove_store(dir));
    assert_eq!(cut, Err(Cut::new("soak-store InputOutputError")));
    assert!(
        !store.exists() && !dir.join("soak-store.removed").exists(),
        "premise: the removal ended behind the staging directory's removal"
    );
    assert_eq!(
        state::read(dir, RETIRING).unwrap().as_ref(),
        Some(&removed),
        "premise: the marker names the removed store"
    );
    (queued, removed)
}

/// A deferred draw makes the store at its take. Behind a removal that ended at its marker's unlink, `Sessions::take` removes the marker ahead of the first take's store, so both takes give their sessions though the store repeats the removed store's identity, and the store stands with no marker.
#[test]
fn a_deferred_take_removes_a_marker_that_names_no_directory_ahead_of_the_store_it_makes() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use super::super::device::Sessions;
    let scratch = super::super::device_tests::BuildScratch::new();
    let dir = scratch.path();
    let mut lock = single_reach_lock(&scratch);
    let store = dir.join(crate::soak::STORE_DIR);
    let (queued, removed) = deferred_behind_an_orphan_marker(&mut lock, dir, 2);
    let mut sessions = Sessions::new(&mut lock);
    sessions.drawn = queued;

    let repeating = owner::Repeating::of(&removed);
    let taken: Vec<Option<Refused>> = (sessions.take().into_iter())
        .map(Result::err)
        .collect();
    drop(repeating);
    assert_eq!(taken, [None, None]);
    assert!(store.exists(), "the takes made no store");
    assert_eq!(state::read(dir, RETIRING).unwrap(), None);
}

/// The device rig's `authority` takes a deferred draw as `Sessions::take` does. Behind a removal that ended at its marker's unlink, a take whose removal of the marker fails is refused as `store` with the marker standing, no store made and no records installed. The next takes remove the marker ahead of the store, give their sessions and install the store's records.
#[test]
fn the_device_rig_s_deferred_take_removes_a_marker_that_names_no_directory_or_makes_no_store() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let plan = super::super::phases_tests::plan();
    let scratch = super::super::device_tests::BuildScratch::new();
    let dir = scratch.path();
    let mut lock = single_reach_lock(&scratch);
    let store = dir.join(crate::soak::STORE_DIR);
    let (queued, removed) = deferred_behind_an_orphan_marker(&mut lock, dir, 3);
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let own = crate::storage::gate_fixture::own();
    let mut rig = super::super::device_tests::rig_under(&lock, &env, &arena, &plan, own, queued);

    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let (refused, reached) = scripted(vec![sync], Box::new(|_| {}), || rig.authority().err());
    assert_eq!(refused, Some(Refused::new("store")));
    let ahead = [(RecordStep::DirectoryOpen, None), (sync.0, Some(sync.1))];
    assert_eq!(reached, ahead, "the take's steps through the failed sync");
    assert!(!store.exists() && rig.records.is_none());
    assert_eq!(state::read(dir, RETIRING).unwrap().as_ref(), Some(&removed));

    for taken in 0..2 {
        assert_eq!(rig.authority().err(), None, "{taken}");
        assert!(store.exists() && rig.records.is_some(), "{taken}");
        assert_eq!(state::read(dir, RETIRING).unwrap(), None, "{taken}");
    }
    assert!(rig.authorities.is_empty());
}

#[test]
fn a_deferred_draw_is_not_taken_from_a_store_whose_removal_ended_behind_its_marker() {
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    use super::super::device::Sessions;
    let scratch = super::super::device_tests::BuildScratch::new();
    let dir = scratch.path();
    let mut lock = single_reach_lock(&scratch);
    let store = dir.join(crate::soak::STORE_DIR);
    let mut sessions = Sessions::new(&mut lock);
    let refusals = |sessions: &mut Sessions<'_>| -> Vec<Option<Refused>> {
        sessions.take().into_iter().map(Result::err).collect()
    };
    assert_eq!(sessions.draw(1), Ok(()));
    assert!(
        !store.exists(),
        "premise: a single-reach draw leaves the store to its take"
    );
    assert_eq!(
        refusals(&mut sessions),
        [None, None],
        "premise: a take enrolls the store"
    );
    assert_eq!(sessions.draw(1), Ok(()));
    let script = vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))];
    let (cut, _) = scripted(script, Box::new(|_| {}), || owner::remove_store(dir));
    assert_eq!(cut, Err(Cut::new("soak-store InputOutputError")));
    assert_eq!(
        state::read(dir, RETIRING).unwrap(),
        Some(identity_of(&store)),
        "premise: the removal ended with its marker naming the live store"
    );
    let records = || {
        let names = std::fs::read_dir(&store).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().path()).collect();
        names.sort();
        let read = |path: std::path::PathBuf| (std::fs::read(&path).unwrap(), path);
        names.into_iter().map(read).collect::<Vec<_>>()
    };
    let before = records();
    let refused = Some(Refused::new("store"));
    assert_eq!(refusals(&mut sessions), [refused.clone(), refused]);
    assert_eq!(records(), before, "a take wrote the marked store");
}

/// While the soak store answers each due shard-record read as unavailable, the record window stays closed and no read renews it. The rig counts those reads and fails its read step at the soak's bound of consecutive closed reads, so the exercise owner's serving loop ends with that failure inside a few turns, well ahead of the stop the case would request, and with the driver stopped.
#[test]
fn a_store_unavailable_for_the_closed_read_bound_ends_the_owner_s_serving_loop() {
    use std::os::unix::fs::PermissionsExt;
    const REQUESTED_AT: usize = 256;
    let _assumed = crate::storage::device::assume_supplies(crate::bind::DeviceKind::Nvme);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let shard = setup.state.join(crate::soak::STORE_DIR).join("shard-1");
    let scratch = super::super::commands_tests::state_scratch();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut sim = single_reach(&mut setup, &arena, scratch.path(), false);
    let storages = Storages::default();
    let (first, tenure) = opened(&mut sim, scratch.path(), &storages);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o644)).unwrap();
    let time = Time::default();
    sim.reach.as_mut().unwrap().turn = Some(Box::new(move |volume, _| {
        held(volume, &time);
        time.set(time.get() + READ_DUE_US);
    }));
    let turns = std::cell::Cell::new(0);
    let requested = || {
        turns.set(turns.get() + 1);
        turns.get() > REQUESTED_AT
    };
    let served = super::super::exercise::serve(
        &mut sim,
        scratch.path(),
        (&shape(), SEED),
        (super::super::sim::RUN, super::super::sim::CYCLE),
        tenure,
        requested,
        (|| Some(0), || true, 60),
    );
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o600)).unwrap();
    let cut = served.expect_err("the serving loop ran to the requested stop");
    let bound = crate::soak::CLOSED_READS;
    let reads = format!(" reads: {bound}, ");
    let unrenewed = cut.what.starts_with("read-step Unrenewed ") && cut.what.contains(&reads);
    assert!(unrenewed, "{cut:?}");
    assert!(turns.get() < 32, "the loop ended at turn {}", turns.get());
    assert!(!sim.attached(), "the driver is stopped");
}

#[test]
fn a_publish_whose_look_and_directory_sync_both_fail_does_not_read_as_an_installed_file_left_unsynced()
 {
    let mut seen = Vec::new();
    for interrupted in [0, crate::bind::OPEN_RETRIES + 1] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        state::publish(&scratch.anchored(), "record", b"one\n").unwrap();
        let observe = Box::new(move |step| {
            if step == RecordStep::Rename {
                crate::bind::INTERRUPTED.set(interrupted);
            }
        });
        let failed = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        let (published, reached) = scripted(vec![failed], observe, || {
            state::publish(dir, "record", b"two\n")
        });
        let left = crate::bind::INTERRUPTED.replace(0);
        let refused = published.expect_err("the scripted sync fails");
        assert_eq!(reached.last(), Some(&(failed.0, Some(failed.1))));
        seen.push((
            interrupted,
            left,
            refused.kind(),
            super::super::binding::installed_unsynced(&refused),
            state::read(dir, "record").unwrap(),
        ));
    }
    let eio = std::io::Error::from_raw_os_error(libc::EIO).kind();
    let two = Some("two\n".to_owned());
    assert_eq!(
        seen,
        [
            (0, 0, eio, true, two.clone()),
            (crate::bind::OPEN_RETRIES + 1, 0, eio, false, two),
        ],
        "(the opens interrupted behind the rename; those left unused; the sync's error kind; whether the \
         cause reads as an installed file left unsynced; the record)"
    );
}

type Stated = Option<(crate::bind::DeviceKind, crate::storage::device::ReadShare)>;

fn restart_commands(
    rig: &mut Sim<'_>,
    dir: &std::path::Path,
    row: &str,
) -> (Vec<(Operation, u64, u32)>, &'static str, Stated) {
    use crate::failover::records::LabelState;
    let storages = Storages::default();
    let (first, mut tenure) = opened(rig, dir, &storages);
    let cold = (first.open, first.reason_code.as_str(), first.fallback);
    assert_eq!(cold, (Opened::Cold, "Open", false), "{row}");
    let acked = drive(rig, dir, &mut tenure, &all(Op::Fill));
    assert_eq!(acked, [Outcome::Acked; KEYS as usize], "{row}");
    let file = clean_stop(rig, tenure).unwrap();
    let named = file.captured.named;
    let captured = (named.slot, named.units, file.captured.entries);
    let held = "the clean stop names slot 0 with its header unit and the one unit of its entries";
    assert_eq!(captured, (0, 2, KEYS as usize), "{row}: {held}");

    let storages = Storages::default();
    let (record, tenure) = opened(rig, dir, &storages);
    let warm = (record.open, record.reason_code.as_str(), record.fallback);
    assert_eq!(warm, (Opened::Warm, "Open", false), "{row}");
    let enrolled = rig.records().and_then(|records| records.enrolled());
    if let Some(label) = enrolled.and_then(|read| read.value().label) {
        let roots = Some(u128::from_be_bytes(label.id.bytes()));
        let compared = "the committed label holds the format ID of the owner file";
        assert_eq!((label.state, roots), (LabelState::Committed, file.format), "{row}: {compared}");
    }
    let label = super::super::binding::label(rig.records().map(|records| &*records));
    let facts = tenure.volume().attach_facts();
    let stated = facts.map(|facts| (facts.kind, facts.read_share));
    let commands = submitted(rig);
    stop(rig, tenure).unwrap();
    (commands, label, stated)
}

#[test]
fn a_warm_restart_of_each_kind_reads_the_blocks_its_binding_s_form_names_and_writes_nothing() {
    use crate::bind::DeviceKind::{Ebs, Hdd, Nvme};
    use crate::failover::records::{FIRST_SLOT_UNIT, ROOT_UNITS, Reach, UNIT_ENTRIES};
    use crate::storage::AttachFacts;
    use crate::storage::device::{BlockWrite, ReadShare};
    use crate::storage::volume_fixture::{OfKind, OneBlock};
    const _: () = assert!(crate::storage::IO_UNIT == 4096 && KEYS <= UNIT_ENTRIES);
    const _: () = assert!(ROOT_UNITS * 4096 == 32_768 && FIRST_SLOT_UNIT * 4096 == 36_864);
    let read = |start: u64, len: u32| (Operation::Read, start, len);
    let root_slots = [read(0, 4096), read(4096, 4096)];
    let other_root_blocks = [8192, 12_288, 16_384, 20_480, 24_576, 28_672];
    let other_root_blocks = other_root_blocks.map(|start| read(start, 4096));
    let named_slot = read(36_864, 8192);
    let three = [&root_slots[..], &[named_slot]].concat();
    let labelled_atomic = [
        &root_slots[..],
        &other_root_blocks,
        &other_root_blocks,
        &[named_slot],
    ]
    .concat();
    let why = "the two root slots, then, on an atomic area under a label of single reach, each other \
               block of the root area once for a root of another layout and once more because its \
               first read held no valid root, then the named slot's header unit and entry unit";

    let stated = Some("AWS1F2E3D4C5B6A7980");
    let (ebs, local, direct) = ((0x1d0f, 0x8061), (0x1d0f, 0xcd01), (0x1d0f, 0xcd02));
    let rows = [
        ("ebs", Ebs, ebs, None, Reach::Shared, false),
        ("nvme", Nvme, local, stated, Reach::Instance, false),
        ("nvme, sealed", Nvme, local, stated, Reach::Instance, true),
        ("hdd on the EBS controller", Hdd, ebs, None, Reach::Attached, false),
        ("hdd on the EBS controller, sealed", Hdd, ebs, None, Reach::Attached, true),
        ("hdd attached directly", Hdd, direct, stated, Reach::Instance, false),
        ("hdd attached directly, sealed", Hdd, direct, stated, Reach::Instance, true),
    ];
    for (row, kind, pci, serial, reach, sealed) in rows {
        assert_eq!(crate::bind::identity_reach(kind, pci), reach, "{row}");
        let single = reach != Reach::Shared;
        let _assumed = single.then(|| crate::storage::device::assume_supplies(kind));
        let _gated = single.then(crate::storage::gated);
        let _facts = sealed.then(|| OneBlock::hold(BlockWrite::Sealed));
        let (share, states): (_, fn(&mut AttachFacts)) = match kind {
            Ebs => (ReadShare::Lent, |facts| {
                (facts.kind, facts.read_share) = (Ebs, ReadShare::Lent)
            }),
            Nvme => (ReadShare::Kept, |facts| {
                (facts.kind, facts.read_share) = (Nvme, ReadShare::Kept)
            }),
            Hdd => (ReadShare::Kept, |facts| {
                (facts.kind, facts.read_share) = (Hdd, ReadShare::Kept)
            }),
        };
        assert_eq!(crate::storage::AttachShape::facts(kind).read_share, share, "{row}");
        let _kind = OfKind::hold(states);
        let scratch = super::super::device_tests::BuildScratch::new();
        let dir = scratch.path();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        zero(&mut rig, dir, &shape()).unwrap();
        let mut lock = bound_lock(&scratch, (kind, pci, serial));
        let pair = crate::storage::gate_fixture::own();
        match single {
            false => rig.drawn = Some(super::super::device::taken_authorities(&mut lock, 2)),
            true => {
                rig.reach = Some(super::super::sim::SingleReach {
                    draw: Box::new(move || crate::soak::tenancy(&mut lock.0, pair)),
                    pair,
                    reach,
                    records: None,
                    failed: None,
                    closed: 0,
                    turn: None,
                });
            }
        }
        let (commands, label, stated) = restart_commands(&mut rig, dir, row);
        let device = "the restart's device states the row's kind and that kind's read share";
        assert_eq!(stated, Some((kind, share)), "{row}: {device}");
        let (compared, restart) = match (single, sealed) {
            (false, _) => ("shared", &three),
            (true, true) => ("committed", &three),
            (true, false) => ("committed", &labelled_atomic),
        };
        assert_eq!(label, compared, "{row}");
        let writes = commands.iter().filter(|command| command.0 == Operation::Write);
        assert_eq!(writes.count(), 0, "{row}: a warm restart writes nothing");
        assert_eq!(&commands, restart, "{row}: {why}");
    }
}

impl super::super::device_tests::BuildScratch {
    /// `ruled` is the crate's rule of a scratch base over `build`, for the running user.
    pub(crate) fn ruled(build: &std::path::Path) -> Result<std::path::PathBuf, std::path::PathBuf> {
        crate::scratch::checked(build, super::super::commands_tests::euid())
    }

    /// `ruled_root` makes the root of `new` by the rule's `verdict` on `build`, the test executable's directory: in
    /// that directory, at the path that the rule returns, where the rule admits it. Where the rule refuses it,
    /// whatever level the refusal names, the root stands under the crate's checked base on a disk, and where no
    /// root can be made there, as in a base that the user cannot write to, under the crate's checked fallback in
    /// the home directory, on a disk as well. So a root stands beside the executable only where a walk of the rule
    /// admits that directory, and a refusal of `/` or of the user ID, which holds for every base, leaves no base.
    ///
    /// # Panics
    ///
    /// `ruled_root` panics as `made` does in an admitted directory. Where no other base takes the root it panics
    /// with the refusal of `build` and of each base it tried. Where it made the root under another base and `held`
    /// refuses that root, it panics with the refusal and tries no further base.
    pub(crate) fn ruled_root(
        build: &std::path::Path,
        verdict: Result<std::path::PathBuf, std::path::PathBuf>,
    ) -> Self {
        use super::super::commands_tests::{euid, made};
        const PREFIX: &str = "cell-store";
        let level = match verdict {
            Ok(checked) => return Self::made(&checked, PREFIX),
            Err(level) => level,
        };
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        let based = |temporary: &std::path::Path| {
            let base = crate::scratch::select(temporary, home.as_deref(), euid())?;
            made(|| crate::bind::fixture::disk_base(base))
        };
        let rooted = |base: std::path::PathBuf| made(|| crate::scratch::own_dir(&base, PREFIX, 0o700));
        // The rule refused `build`, so the selection, which walks it again, goes to its fallback in the home directory.
        let fallback = |unmade: String| {
            let root = based(build).and_then(rooted);
            root.map_err(|why| format!("{unmade}; {why}"))
        };
        let root = based(&std::env::temp_dir()).and_then(|base| rooted(base).or_else(fallback));
        let root = root.unwrap_or_else(|why| {
            let (build, level) = (build.display(), level.display());
            panic!("no base takes a build scratch: {build} refused at {level}; {why}")
        });
        let held = Self::held(root, &super::super::owner::mount_root, euid());
        held.unwrap_or_else(|why| panic!("{why}"))
    }
}

/// `Linked` holds a link of the test executable in a directory `build` of its own, so that a child started from it
/// has that directory as its executable's. Where the file system refuses the link it holds a copy.
struct Linked {
    own: super::super::device_tests::BuildScratch,
    build: std::path::PathBuf,
    program: std::path::PathBuf,
}

impl Linked {
    const PROGRAM: &str = "KESTRIKE_CELL_CASE_LINKED_PROGRAM";
    const ROOT: &str = "root beside ";

    fn new() -> Self {
        let own = super::super::device_tests::BuildScratch::new();
        let build = own.path().join("build");
        private(&build);
        let (executable, program) = (std::env::current_exe().unwrap(), build.join("kestrike"));
        if std::fs::hard_link(&executable, &program).is_err() {
            // A child that started during the copy would hold it open for writing, and its start would fail.
            let _quiet = super::super::binding::spawn_quiet();
            std::fs::copy(&executable, &program).expect("a copy of the test executable");
        }
        Self { own, build, program }
    }

    /// In a child that `started` runs on case `id`, `told` makes a root through `BuildScratch::new` and reports the
    /// count of the entries beside the child's executable, with the root standing, and the root's parent. It
    /// returns whether this process is such a child.
    fn told(id: &str) -> bool {
        use crate::exact_child::{entered, is_child, report};
        if !is_child(id) {
            return false;
        }
        report(&entered(id));
        let scratch = super::super::device_tests::BuildScratch::new();
        let executable = std::env::current_exe().unwrap();
        let beside = std::fs::read_dir(executable.parent().unwrap()).unwrap().count();
        report(&Self::root(beside, scratch.path().parent().unwrap()));
        true
    }

    /// `root` is the report of `told` for a root under `under` with `beside` entries beside the executable.
    fn root(beside: usize, under: &std::path::Path) -> String {
        format!("{}{beside} entries, under {under:?}", Self::ROOT)
    }

    /// `started` runs case `id` in a child of the link with `env` added to its environment, and returns the report
    /// of its `told`, or the child's whole end where it made none.
    fn started(&self, id: &str, env: &[(&str, &std::ffi::OsStr)]) -> Result<String, String> {
        use crate::exact_child::Outcome;
        // `spawn_under` puts the path of this process's executable ahead of the child's words.
        let leading = ["-c", "shift; exec \"$KESTRIKE_CELL_CASE_LINKED_PROGRAM\" \"$@\"", "sh"];
        let mut env = env.to_vec();
        env.push((Self::PROGRAM, self.program.as_os_str()));
        let env = super::super::tools_tests::child_env(env.as_slice());
        let child =
            crate::exact_child::ExactChild::spawn_under("sh", &leading, id, env.as_slice());
        let child = child.unwrap_or_else(|error| panic!("spawn {id} from the link: {error}"));
        let wait = super::super::tools_tests::CHILD_WAIT;
        let outcome = child.finish(std::time::Instant::now() + wait);
        let root = match &outcome {
            Outcome::Completed { reports } => reports.iter().find(|line| line.starts_with(Self::ROOT)),
            _ => None,
        };
        root.cloned().ok_or_else(|| format!("{outcome:?}"))
    }
}

fn moded(dir: &std::path::Path, mode: u32) {
    let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
    std::fs::set_permissions(dir, mode).unwrap();
}

/// `BuildScratch::new` makes its root in a child whose executable's directory the case controls. Where the rule
/// admits the directory, the root stands in it. Where its group can write it, the root stands under the checked
/// base on a disk and the directory holds the executable alone. In a child that is lent a root, the root stands
/// under the lent path as given, here one that the rule refuses. Where the rule refuses every base, the child ends
/// in the selection's refusal. So the case rejects a fixture that takes the executable's directory unread or for
/// want of a base, one that takes that directory in the place of a lent root and one that asks the rule about a
/// lent root.
#[test]
fn a_build_scratch_stands_beside_the_executable_by_the_rule_alone_and_under_a_lent_root_as_given() {
    use super::super::binding_tests::LENT;
    use super::super::device_tests::BuildScratch;
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::owner_tests::reach::",
        "a_build_scratch_stands_beside_the_executable_by_the_rule_alone_and_under_a_lent_root_as_given",
    );
    if Linked::told(ID) {
        return;
    }
    assert_eq!(super::super::tools::children_awaited(), Ok(()));
    let linked = Linked::new();
    let lent = linked.own.path().join("lent");
    private(&lent);
    moded(&lent, 0o770);
    BuildScratch::ruled(&lent).expect_err("premise: the rule refuses the lent directory");
    let closed = BuildScratch::ruled(&linked.build);
    let closed = closed.expect("premise: the rule admits the directory closed to its group");
    let other = crate::bind::fixture::disk_temp_base();
    let given: &[(&str, &std::ffi::OsStr)] = &[(LENT, lent.as_os_str())];
    let rows = [
        (0o700, &[][..], 2, &closed),
        (0o770, &[], 1, &other),
        (0o700, given, 1, &lent),
        (0o770, given, 1, &lent),
    ];
    for (mode, env, beside, under) in rows {
        moded(&linked.build, mode);
        let stood = Ok(Linked::root(beside, under));
        assert_eq!(linked.started(ID, env), stood, "mode {mode:o}, {env:?}");
    }
    let selection = crate::scratch::select(&lent, None, super::super::commands_tests::euid());
    let selection = selection.expect_err("premise: the selection refuses every base");
    let env = [("TMPDIR", lent.as_os_str()), ("HOME", "relative".as_ref())];
    let ended = linked.started(ID, &env).expect_err("with no base the child makes no root");
    assert!(ended.contains(&selection), "the refusal of every base: {ended}");
}

/// `BuildScratch::new` makes its root in a child whose executable's directory its group can write and whose
/// temporary directory the rule admits and its user cannot write to. The root stands under the fallback in the
/// child's home directory. Where the user cannot write to the fallback either, the child fails with one line that
/// names the executable's directory and each base that was tried. So the case rejects a fixture that stops at the
/// first base it cannot write to and one whose refusal leaves a base out.
#[test]
fn a_build_scratch_goes_on_to_the_home_fallback_where_no_root_can_be_made_at_the_checked_base() {
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::owner_tests::reach::",
        "a_build_scratch_goes_on_to_the_home_fallback_where_no_root_can_be_made_at_the_checked_base",
    );
    if Linked::told(ID) {
        return;
    }
    assert_eq!(super::super::tools::children_awaited(), Ok(()));
    let linked = Linked::new();
    moded(&linked.build, 0o770);
    let own = Scratch::new();
    let (temporary, home) = (own.path().join("temporary"), own.path().join("home"));
    private(&temporary);
    private(&home);
    moded(&temporary, 0o500);
    let owner = super::super::commands_tests::euid();
    let temporary = crate::scratch::checked(&temporary, owner);
    let temporary = temporary.expect("premise: the rule admits the temporary directory");
    if std::fs::create_dir(temporary.join("probe")).is_ok() {
        eprintln!("skipped: a base without room for a root: its user makes entries at mode 0500");
        return;
    }
    let env = [("TMPDIR", temporary.as_os_str()), ("HOME", home.as_os_str())];
    let fallback = std::fs::canonicalize(&home).unwrap().join(crate::scratch::HOME_BASE);
    let stood = Ok(Linked::root(1, &fallback));
    assert_eq!(linked.started(ID, &env), stood, "a temporary directory of mode 0500");

    moded(&fallback, 0o500);
    let refused = linked.started(ID, &env).expect_err("no base takes the root");
    let build = linked.build.display();
    let unmade = |base: &std::path::Path| format!("; create {}/cell-store-", base.display());
    let refusal = format!("no base takes a build scratch: {build} refused at {build}");
    let mut rest = refused.as_str();
    for part in [refusal, unmade(&temporary), unmade(&fallback)] {
        let at = rest.find(&part).unwrap_or_else(|| panic!("{part:?} is not named: {refused}"));
        rest = &rest[at + part.len()..];
    }
}

/// The rule refuses the executable's directory at a level it names: `/` by a reader that fails at the first level,
/// the file of the overflow user ID for an owner that the ID aliases, and the directory itself where its group can
/// write it. Each refusal sends the root to the checked base on a disk and leaves the directory without an entry.
/// So the case rejects a fixture that keeps the directory for a refusal of every base.
#[test]
fn a_refusal_at_any_level_keeps_a_build_scratch_out_of_the_executable_s_directory() {
    use super::super::device_tests::BuildScratch;
    use crate::scratch::{OVERFLOW_UID, checked, checked_on, mount_of, overflow_text};
    let own = Scratch::new();
    let (build, open) = (own.path().join("build"), own.path().join("open"));
    private(&build);
    private(&open);
    moded(&open, 0o770);
    BuildScratch::ruled(&build).expect("premise: the rule admits the directory closed to its group");
    let overflow = overflow_text(OVERFLOW_UID.as_ref());
    let overflow = overflow.and_then(|text| text.trim_end().parse::<u32>().ok());
    let overflow = overflow.expect("premise: the kernel's overflow user ID reads");
    let unread = |_: std::os::fd::BorrowedFd<'_>| Err(std::io::Error::other("scripted"));
    let owner = super::super::commands_tests::euid();
    let rows = [
        (&build, checked_on(&build, owner, &unread, &mount_of), "/".as_ref()),
        (&build, checked(&build, overflow), OVERFLOW_UID.as_ref()),
        (&open, BuildScratch::ruled(&open), open.as_path()),
    ];
    for (dir, verdict, level) in rows {
        let canonical = match level == dir.as_path() {
            true => std::fs::canonicalize(level).unwrap(),
            false => level.to_owned(),
        };
        assert_eq!(verdict, Err(canonical), "premise: the level that the rule refuses");
        let scratch = BuildScratch::ruled_root(dir, verdict);
        let under = scratch.path().parent().unwrap();
        let other = crate::bind::fixture::disk_temp_base();
        assert_eq!(under, other, "{}: the checked base on a disk", level.display());
        let entries = std::fs::read_dir(dir).unwrap().count();
        assert_eq!(entries, 0, "{}: the directory's entries", level.display());
    }
}

impl Scratch {
    /// `selected` makes the directory under the base that the crate's selection returns for `temp`, `home` and
    /// the calling thread's effective user.
    ///
    /// # Panics
    ///
    /// `selected` panics with the selection's refusal: the crate's rule admits neither candidate, the rule
    /// refuses `temp` and `home` names no absolute fallback, or the selection refuses the effective user by its
    /// reading of the kernel's overflow user ID. It panics as `under` does where the directory cannot be made
    /// or held under the selected base.
    pub(super) fn selected(temp: &std::path::Path, home: Option<&std::path::Path>) -> Self {
        match crate::scratch::select(temp, home, super::super::commands_tests::euid()) {
            Ok(base) => Self::under(&super::super::binding::scratch_base(base)),
            Err(refusal) => panic!("{refusal}"),
        }
    }
}

/// The crate's rule refuses a directory of mode 0777 at its own level on every host: its group and others can
/// write it, and it is not sticky. It refuses a private directory below a directory of that mode on the way to
/// it. With an absolute home whose fallback the rule admits, the selection makes the fallback under it, so
/// `selected` makes its root there for either refused directory, and so do `Scratch::new` and the simulator
/// that `Sim::shaped` builds in a child whose temporary directory is the first of them; with no home the
/// selection refuses, and `selected` panics with that refusal, as `Scratch::new` does, called alone and by the
/// simulator, in a child whose home is relative. Each child's reports are compared whole, so a child that
/// reports a root beside a refusal fails the case. Throughout, the first refused directory holds no entry and
/// keeps its pinned modification time, which an entry made there and removed would move.
#[test]
fn the_fixture_makes_no_entry_in_a_refused_temporary_directory_and_takes_the_home_fallback_or_panics_with_the_refusal() {
    use std::os::unix::fs::PermissionsExt;
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::owner_tests::reach::",
        "the_fixture_makes_no_entry_in_a_refused_temporary_directory_and_takes_the_home_fallback_or_panics_with_the_refusal",
    );
    const UNDER: &str = "root under ";
    const REFUSED: &str = "refused ";
    fn base_of(root: &std::path::Path) -> std::path::PathBuf {
        std::fs::canonicalize(root.parent().unwrap()).unwrap()
    }
    if crate::exact_child::is_child(ID) {
        crate::exact_child::report(&crate::exact_child::entered(ID));
        let fixture = || base_of(Scratch::new().path());
        let simulator = || {
            let arena = shape().arena(TestPlatform::heap(4096));
            let simulated = Sim::shaped(&arena, &shape());
            base_of(simulated.device_path.parent().unwrap())
        };
        let builds: [fn() -> std::path::PathBuf; 2] = [fixture, simulator];
        for build in builds {
            let told = match std::panic::catch_unwind(build) {
                Ok(under) => format!("{UNDER}{under:?}"),
                Err(refusal) => format!("{REFUSED}{:?}", refusal.downcast_ref::<String>()),
            };
            crate::exact_child::report(&told);
        }
        return;
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let home = home.filter(|home| home.is_absolute());
    let home = home.expect("premise: HOME names an absolute directory");
    let owner = super::super::commands_tests::euid();
    let own = Scratch::new();
    let refused = own.path().join("refused");
    std::fs::create_dir(&refused).unwrap();
    std::fs::set_permissions(&refused, std::fs::Permissions::from_mode(0o777)).unwrap();
    let pinned = std::time::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    let held = std::fs::File::open(&refused).unwrap();
    held.set_modified(pinned)
        .expect("premise: the case sets its directory's time");
    let open = own.path().join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
    let below = open.join("private");
    private(&below);
    crate::scratch::select(&refused, Some(&home), owner)
        .expect("premise: the rule admits the fallback under HOME");
    let fallback = std::fs::canonicalize(home.join(crate::scratch::HOME_BASE)).unwrap();
    let refusal = crate::scratch::select(&refused, None, owner)
        .expect_err("premise: with no home the selection refuses the directory");
    crate::scratch::select(&below, None, owner)
        .expect_err("premise: the selection refuses a private directory below one that others can write");

    for temp in [&refused, &below] {
        let scratch = Scratch::selected(temp, Some(&home));
        assert_eq!(
            base_of(scratch.path()),
            fallback,
            "the root's parent directory is the home fallback: {}",
            temp.display()
        );
    }
    let text = refused.as_os_str();
    let told = |env: &[(&str, &std::ffi::OsStr)]| {
        let told = super::super::tools_tests::told_by_a_child_this_process_reaps(ID, env);
        let made = |line: &String| line.starts_with(UNDER) || line.starts_with(REFUSED);
        told.into_iter().filter(made).collect::<Vec<_>>()
    };
    assert_eq!(
        told(&[("TMPDIR", text)]),
        vec![format!("{UNDER}{fallback:?}"); 2],
        "a child's `Scratch::new` and its simulator make their roots under the home fallback"
    );
    assert_eq!(
        told(&[("TMPDIR", text), ("HOME", "relative".as_ref())]),
        vec![format!("{REFUSED}{:?}", Some(&refusal)); 2],
        "with no absolute home a child's `Scratch::new` panics with the selection's refusal, under its simulator too"
    );
    let ended = std::panic::catch_unwind(|| drop(Scratch::selected(&refused, None)));
    let ended = ended.expect_err("with no fallback the fixture panics");
    assert_eq!(
        ended.downcast_ref::<String>(),
        Some(&refusal),
        "the panic carries the selection's refusal"
    );
    let entries: Vec<_> = std::fs::read_dir(&refused).unwrap().collect();
    assert!(
        entries.is_empty(),
        "the refused directory holds {entries:?}"
    );
    if cfg!(kestrike_tsan) {
        return;
    }
    assert_eq!(
        held.metadata().unwrap().modified().unwrap(),
        pinned,
        "an entry was made in the refused directory and removed"
    );
}

/// Fills 256 keys over and over, each fill at its key's next version, in one tenure. With `single`, the device states ahead of the journal's opening that one host reaches it.
fn replaced_in_one_tenure(
    fills: u64,
    single: bool,
) -> (u64, Option<String>, super::super::journal::Counts) {
    use super::super::binding::Journal;
    use super::super::clocked::Clocked;
    use super::super::journal_tests::{SEED, clocks_stepping, fill, planned_shape};
    use super::super::ops::{Local, Ops, Outcome};
    use super::super::owner::{Storages, open, stop};
    const HELD: u64 = 256;
    let shape = planned_shape(2 * HELD);
    let mut setup = crate::bind::authority_tests::Setup::new();
    let nvme = crate::bind::DeviceKind::Nvme;
    let _assumed = single.then(|| crate::storage::device::assume_supplies(nvme));
    let _gated = single.then(crate::storage::gated);
    if single {
        let mut mappings = setup.lock.mappings().unwrap();
        let recorded = mappings.nvme.take().unwrap();
        mappings.nvme = Some(crate::bind::NvmeBinding {
            kind: nvme,
            pci: (0x1d0f, 0xcd01),
            serial: "AWS1F2E3D4C5B6A7980".into(),
            ..recorded
        });
        let file = setup.lock.directory().anchored().join("mappings");
        mappings.write(&file).unwrap();
    }
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    zero(&mut sim, scratch.path(), &shape).unwrap();
    if single {
        let pair = crate::storage::gate_fixture::own();
        let lock = &mut setup.lock;
        sim.reach = Some(super::super::sim::SingleReach {
            draw: Box::new(move || crate::soak::tenancy(lock, pair)),
            pair,
            reach: crate::failover::records::Reach::Instance,
            records: None,
            failed: None,
            closed: 0,
            turn: None,
        });
    }
    let (_, clocks) = clocks_stepping(64);
    clocks.draw(1).unwrap();
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let layout = shape.admitted().unwrap();
    let (volume, _) = tenure.parts();
    let mut journal = Journal::begun(&mut rig, volume, (layout, None), &mut || Ok(())).unwrap();
    let mut ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
    ops.journal = Some(&mut journal);
    ops.again = true;
    let (mut acked, mut turns, mut ended) = (0, 0u64, Vec::new());
    'load: while acked < fills {
        let request = fill(acked % HELD, 1 + acked / HELD);
        if ops.start(acked, request).is_some() {
            break;
        }
        while ended.is_empty() {
            ops.step(&mut ended);
            turns += 1;
            if (ended.is_empty() && ops.ended().is_some()) || turns > 8_000_000 {
                break 'load;
            }
        }
        match ended.pop() {
            Some((_, Outcome::Acked)) => acked += 1,
            _ => break,
        }
    }
    let ended = ops.ended();
    drop(ops);
    let counts = journal.counts();
    stop(&mut rig, tenure).unwrap();
    (acked, ended, counts)
}

/// The tenure reuses its four journal slots to sustain more than four publications and acknowledge all `FILLS`.
#[test]
fn a_tenure_turns_its_slots_and_its_region_on_a_device_of_single_reach_and_on_one_of_shared_reach() {
    const FILLS: u64 = 200_000;
    let (acked, ended, counts) = replaced_in_one_tenure(FILLS, true);
    assert_eq!((acked, ended.as_deref()), (FILLS, None), "{counts:?}");
    assert!(counts.publications > 4, "{counts:?}");
    assert_eq!((counts.quarantined, counts.refusals.full), (0, 0), "{counts:?}");

    let (acked, ended, counts) = replaced_in_one_tenure(FILLS, false);
    assert_eq!((acked, ended.as_deref()), (FILLS, None), "{counts:?}");
    assert!(counts.publications > 4, "{counts:?}");
}
}
