use std::rc::Rc;

use super::super::cell::cap::Capped;
use super::relay::{Relayed, Sampled};
use super::replayed::Replayed;
use super::replayed_tests::{at, begun, counted, loaded, removal, suffix, two_fills};
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{
    Fault, Mode, QuiesceMode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, Unwind, sim,
};
use crate::storage::recovery::delta_tests::SESSION;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{
    BufferArena, CommandToken, Completion, CompletionSink, DeviceRange, DeviceStatus, Disk, Fenced,
    PoolKind, QuiesceStatus, RefusalReason, ReservationCommand, SubmitRefusal,
};

const BLOCK: u32 = 4096;

fn config(mode: Mode) -> SimConfig {
    SimConfig {
        seed: 7,
        capacity: 64 * u64::from(BLOCK),
        queue_depth: 4,
        max_transfer: BLOCK,
        form: StatusForm::Kernel,
        mode,
        script: SCRIPT,
    }
}

fn simulated() -> (SimDisk, SimControl) {
    sim(config(Mode::Direct))
}

fn relayed() -> (Relayed<SimDisk>, SimControl) {
    let (disk, control) = simulated();
    let capped = Capped::new(disk, 32 * u64::from(BLOCK))
        .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
    (Relayed::over(capped), control)
}

#[test]
fn a_ring_through_the_relay_the_sampling_wrapper_and_the_cap_polls_the_driver_s_pair() {
    use super::super::super::disk_tests::{Call, Kind, calls};
    use super::super::super::pairs_tests::{driver, limits_of, named_from, submit_at};
    let mut pages = vec![0u8; 4 * BLOCK as usize];
    let mut disk = driver("scripted:ring-relayed", limits_of(8, 10, 2), 2, &mut pages);
    assert_eq!(
        submit_at(&mut disk, Kind::Write, (0, 3), &mut pages),
        Ok(())
    );
    let cap = disk.geometry().capacity;
    let capped = Capped::new(disk, cap)
        .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
    let mut relayed = Relayed::over(capped);
    let mark = calls().len();
    assert_eq!(relayed.ring(), 1);
    assert_eq!(
        named_from(Call::Poll, mark),
        [0],
        "the driver polls the pair that took the write"
    );
}

#[test]
fn the_sampling_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    reports::<Sampled<SimDisk>>(|| {
        let (disk, control) = simulated();
        Subject::simulated(Sampled::new(disk), control)
    });
}

#[test]
fn the_relay_s_word_reads_the_loss_of_the_driver_it_samples() {
    reports::<Relayed<SimDisk>>(|| {
        let (disk, control) = relayed();
        Subject::simulated(disk, control)
    });
}

#[test]
#[should_panic(expected = "a word taken behind the fault misses the loss")]
fn a_relay_over_a_driver_whose_word_behind_the_fault_no_loss_sets_fails_the_loss_pairing() {
    use crate::storage::device::disk_contract_control_tests::{Broken, fresh_at_fault};
    reports::<Relayed<Broken>>(|| {
        let (disk, control) = fresh_at_fault();
        let cap = disk.geometry().capacity;
        let capped = Capped::new(disk, cap)
            .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
        Subject::simulated(Relayed::over(capped), control)
    });
}

fn pick(disk: &mut Relayed<SimDisk>) {
    let mut scratch = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut scratch, 1));
}

/// A relay over `disk` that hands `replayed` the reads of the journal.
fn tapped(
    (disk, control): (SimDisk, SimControl),
    replayed: Replayed,
) -> (Relayed<SimDisk>, SimControl, Rc<Replayed>) {
    let capped = Capped::new(disk, 32 * u64::from(BLOCK))
        .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
    let replayed = Rc::new(replayed);
    let relayed = Relayed::tapped(capped, None, Rc::clone(&replayed));
    (relayed, control, replayed)
}

/// A device that moves no byte of the memory of `arena`.
fn modeled(arena: &BufferArena<TestPlatform>) -> (SimDisk, SimControl) {
    let backing_len = arena.backing().extent();
    sim(config(Mode::Modeled { backing_len }))
}

/// The relay hands the count the bytes of a read of the journal once its completion states the whole transfer. The
/// device is modeled and moves no byte of memory, so each row's buffer holds a block of two records from the start,
/// and a row that takes the bytes of a failed read, of a short one or of one that a stop ended counts them. Behind
/// the false stop the device still reports the read, with the buffer kept alive here. A quiesce that proves no stop
/// leaves the read's bytes to the count.
#[test]
fn the_relay_hands_the_count_the_bytes_of_a_whole_read_of_the_journal_alone() {
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    let (stopped, pending) = (QuiesceMode::FalseStopped, QuiesceMode::AllReturned);
    let rows = [
        ("a whole read", None, None, Some(2)),
        ("a failed read", Some(failed), None, None),
        ("a short read", Some(Fault::Short { units: 0 }), None, None),
        ("a read behind a stop", None, Some(stopped), None),
        (
            "a read behind a pending quiesce",
            None,
            Some(pending),
            Some(2),
        ),
    ];
    for (name, fault, quiesced, expected) in rows {
        let arena = crate::storage::gate_fixture::arena();
        let (mut disk, control, replayed) = tapped(modeled(&arena), begun());
        let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        buffer.bytes_mut()[..BLOCK as usize].copy_from_slice(&two_fills(SESSION, 0)[..]);
        let (token, memory) = (CommandToken::from_raw(1), buffer.range(BLOCK).unwrap());
        // SAFETY: The mutable view of `buffer` ended above, and the case forms no reference to its bytes until the pick below, inside which the relay reads them. The modeled device never accesses them. `buffer` outlives every call of the driver, and `token` is this driver's only command.
        unsafe { disk.submit_read(token, at(0), memory) }.unwrap();
        if let Some(fault) = fault {
            control.fault(token, fault);
        }
        if let Some(mode) = quiesced {
            control.set_quiesce(mode);
            let proven = disk.quiesce() == QuiesceStatus::Stopped;
            assert_eq!(proven, mode == stopped, "{name}");
        }
        control.tick(4);
        let mut picked = Vec::with_capacity(4);
        disk.pick_completions(&mut CompletionSink::new(&mut picked, 4));
        let tokens: Vec<_> = picked.iter().map(|done| done.token).collect();
        assert_eq!(tokens, [token], "premise: {name}: the read's completion");
        let record = loaded(0, &[suffix(SESSION, 0, 1, 1)]);
        assert_eq!(counted(&replayed, &record), expected, "{name}");
        drop(buffer);
    }
}

/// A refused read is never outstanding, and a failed one no longer behind its completion, so the caller has the buffer
/// of either back and can reuse its token. The first buffer holds a block of two records and the second zeros: a relay
/// that kept the first read would read its buffer at the second one's completion.
#[test]
fn the_relay_forgets_a_refused_read_and_a_failed_one_ahead_of_their_token_s_reuse() {
    for refused in [true, false] {
        let arena = crate::storage::gate_fixture::arena();
        let (mut disk, control, replayed) = tapped(modeled(&arena), begun());
        let [mut stale, mut fresh] = [0, 1].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
        stale.bytes_mut()[..BLOCK as usize].copy_from_slice(&two_fills(SESSION, 0)[..]);
        fresh.bytes_mut().fill(0);
        let token = CommandToken::from_raw(1);
        if refused {
            let (reason, code) = (RefusalReason::QueueFull, None);
            control.refuse_next(SubmitRefusal { reason, code });
        }
        // SAFETY: The view of `stale` ended above and the case forms no later one. The modeled device never accesses the bytes, and `stale` outlives every call of the driver.
        let first = unsafe { disk.submit_read(token, at(0), stale.range(BLOCK).unwrap()) };
        assert_eq!(first.is_err(), refused);
        if !refused {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            control.tick(4);
            pick(&mut disk);
        }
        // SAFETY: As above for `fresh`. The first command under `token` was refused, or its completion was picked.
        unsafe { disk.submit_read(token, at(0), fresh.range(BLOCK).unwrap()) }.unwrap();
        control.tick(4);
        pick(&mut disk);
        let record = loaded(0, &[suffix(SESSION, 0, 0, 1)]);
        assert_eq!(counted(&replayed, &record), Some(0), "refused {refused}");
        drop((stale, fresh));
    }
}

/// A read of the journal that is still outstanding behind a pick that staged another read's completion hands the
/// count its bytes at its own completion, in a later pick. The device is modeled, so each buffer holds its block from
/// the start: two fills, and the removal that continues them. A relay that forgot its outstanding reads at a staged
/// pick would leave the second block unseen, and the count would state no figure.
#[test]
fn a_read_that_completes_in_a_later_pick_than_another_hands_the_count_its_bytes_there() {
    let arena = crate::storage::gate_fixture::arena();
    let (mut disk, control, replayed) = tapped(modeled(&arena), begun());
    let blocks = [two_fills(SESSION, 0), removal(SESSION, 1)];
    let mut buffers = [0, 1].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    let tokens = [1, 2].map(CommandToken::from_raw);
    for ((buffer, block), (token, lsn)) in
        (buffers.iter_mut().zip(&blocks)).zip(tokens.iter().zip(0..))
    {
        buffer.bytes_mut()[..BLOCK as usize].copy_from_slice(&block[..]);
        // SAFETY: The mutable view of `buffer` ended above, and the case forms no reference to its bytes until the picks below, inside which the relay reads them. The modeled device never accesses them. The buffers outlive every call of the driver, and each token names one command.
        unsafe { disk.submit_read(*token, at(lsn), buffer.range(BLOCK).unwrap()) }.unwrap();
    }
    for token in tokens {
        control.post(token);
        let mut picked = Vec::with_capacity(2);
        disk.pick_completions(&mut CompletionSink::new(&mut picked, 2));
        let picked: Vec<_> = picked.iter().map(|done| done.token).collect();
        assert_eq!(picked, [token], "premise: one completion a pick");
    }
    let record = loaded(0, &[suffix(SESSION, 0, 2, 2)]);
    assert_eq!(counted(&replayed, &record), Some(3));
    drop(buffers);
}

/// A pick of the inner driver that unwinds behind its pushes has made each pushed completion's one report. The relay
/// stages the pick's completions while a read of the journal is outstanding or a cut's ring is armed, and its caller
/// still finds in its sink what the driver pushed there, in order and each with its status; a later pick delivers the
/// one the sink had no room for, once. The bytes of the first read went unseen, so the count states no figure from
/// the block that an earlier read of the same unit gave it.
#[test]
fn a_pick_that_unwinds_beside_a_read_of_the_journal_leaves_what_it_pushed_in_the_caller_s_sink() {
    for (ringed, tracked) in [(false, true), (true, true), (true, false)] {
        let name = format!("ringed {ringed}, tracked {tracked}");
        let setup = crate::bind::authority_tests::owner_setup();
        if ringed {
            let text = r#"{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","fills":7,"rated":{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32},"ring":{"end_fulls":null,"tell":null}}"#;
            std::fs::write(setup.state.join(super::cut::ARMING), text).unwrap();
        }
        let arming = super::cut::armed_in(&setup.state, 1, &("r".to_owned(), 3)).unwrap();
        assert_eq!(arming.is_some(), ringed);
        let begun = if tracked {
            begun()
        } else {
            Replayed::default()
        };
        begun.read(at(0), &two_fills(SESSION, 0)[..]);
        let (mut disk, control, replayed) = tapped(simulated(), begun);
        let arena = crate::storage::gate_fixture::arena();
        let buffers = [0, 1, 2].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
        let tokens = [1, 2, 3].map(CommandToken::from_raw);
        for ((token, buffer), lsn) in tokens.iter().zip(&buffers).zip(0..) {
            // SAFETY: The simulated device writes each buffer only during driver and control calls on this thread. The buffers outlive the picks of their completions below, and the case forms no reference to their bytes.
            unsafe { disk.submit_read(*token, at(lsn), buffer.range(BLOCK).unwrap()) }.unwrap();
            if lsn == 1 {
                control.fault(*token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
            control.post(*token);
        }
        let mut poll = |unwinds: bool| {
            control.unwind_next(unwinds.then_some(Unwind::Pushed));
            let mut picked = Vec::with_capacity(2);
            let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                disk.pick_completions(&mut CompletionSink::new(&mut picked, 2));
            }));
            (polled.is_err(), picked)
        };
        let done = |at: usize, result| Completion {
            token: tokens[at],
            status: DeviceStatus::Kernel(result),
        };
        assert_eq!(
            poll(true),
            (true, vec![done(0, 4096), done(1, -5)]),
            "{name}"
        );
        assert_eq!(poll(false), (false, vec![done(2, 4096)]), "{name}");
        let record = loaded(0, &[suffix(SESSION, 0, 1, 1)]);
        assert_eq!(counted(&replayed, &record), None, "{name}");
        if ringed {
            let ring = std::fs::read(setup.state.join("cell-cut-ring.1")).unwrap();
            let stated = super::cut::ring::Stated::read(&ring).unwrap();
            let open: Vec<u16> = (stated.entries.iter())
                .map(|(_, held)| held.reads)
                .collect();
            assert_eq!(
                open,
                [1, 0],
                "{name}: the ring states the pick that unwound, with the third read open, and the pick behind it, with none"
            );
        }
        drop(buffers);
    }
}

#[test]
fn the_relay_forwards_a_write_list_to_its_driver_and_samples_the_loss_once_behind_it() {
    let wide = SimConfig {
        max_transfer: 2 * BLOCK,
        ..config(Mode::Direct)
    };
    let (disk, control) = sim(wide);
    let capped = Capped::new(disk, 32 * u64::from(BLOCK))
        .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
    let mut disk = Relayed::over(capped);
    let arena = crate::storage::gate_fixture::arena();
    let filled = |byte: u8| {
        let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        buffer.bytes_mut().fill(byte);
        buffer
    };
    let (first, second) = (filled(0xA1), filled(0xB2));
    let pieces = [first.range(BLOCK).unwrap(), second.range(BLOCK).unwrap()];
    let device = DeviceRange::new(u64::from(BLOCK), 2 * BLOCK).unwrap();
    let queries = control.loss_queries();
    // SAFETY: The simulated device accesses `first` and `second` only during driver and control calls on this thread. Both buffers remain live and unchanged during those calls.
    let submitted = unsafe { disk.submit_write_list(CommandToken::from_raw(1), device, &pieces) };
    assert_eq!(
        (submitted, control.loss_queries() - queries),
        (Ok(()), 1),
        "the simulated device took the list, and the call sampled the loss once"
    );
    control.tick(64);
    pick(&mut disk);
    let expected = [[0xA1; BLOCK as usize], [0xB2; BLOCK as usize]].concat();
    assert!(
        control.device(BLOCK as usize, 2 * BLOCK as usize) == expected,
        "the device holds the first piece, then the second"
    );
}

#[test]
fn the_relay_returns_its_driver_s_drained_answer_and_samples_the_loss_at_the_read() {
    for unwinds in [false, true] {
        let (mut disk, control) = relayed();
        assert!(
            !disk.drained(),
            "unwinds {unwinds}: ahead of any pick the relay reads the driver's false answer"
        );
        pick(&mut disk);
        let queries = control.loss_queries();
        if unwinds {
            control.unwind_next(Some(Unwind::LossQuery));
        }
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| disk.drained()));
        assert_eq!(
            (read.ok(), control.loss_queries() - queries, control.gone()),
            (Some(true), 1, false),
            "unwinds {unwinds}: behind an empty pick of an idle device the relay reads the driver's true answer, and the read samples the loss once"
        );
        assert_eq!(
            disk.lost(),
            unwinds,
            "unwinds {unwinds}: the relay keeps the loss that the read's sample recorded"
        );
    }
}

#[test]
fn the_relay_reads_a_loss_the_inner_driver_latched_between_its_calls() {
    for gone in [true, false] {
        let (disk, control) = relayed();
        assert!(!disk.lost(), "premise: the device is present");
        let queries = control.loss_queries();
        if gone {
            control.set_gone();
        }
        assert_eq!(
            (disk.lost(), control.loss_queries() - queries),
            (gone, 1),
            "gone {gone}: the relay's loss query asks the inner driver once, with no driver call behind the latch"
        );
    }
}

#[test]
fn the_relay_reads_a_loss_query_that_unwinds_as_a_loss_and_keeps_it() {
    let (mut disk, control) = relayed();
    let earlier = disk.loss_word().expect("the inner driver's loss handle");
    control.unwind_next(Some(Unwind::LossQuery));
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| disk.lost()));
    assert_eq!(
        (asked.ok(), control.gone()),
        (Some(true), false),
        "the relay contains the unwound query and reads it as a loss on a live device"
    );
    let word = disk.loss_word().expect("the relay's loss handle");
    assert_eq!(
        (word.is_lost(), earlier.is_lost()),
        (true, false),
        "a handle taken behind the unwound query reads the relay's loss, and one taken ahead of it reads the inner driver's latch alone"
    );
    pick(&mut disk);
    let kept = disk.loss_word().is_some_and(|word| word.is_lost());
    assert!(
        disk.lost() && kept,
        "a later sample that reads no loss keeps the loss the relay recorded, and so does its loss handle"
    );
}

#[test]
fn a_sample_behind_a_driver_call_keeps_a_loss_an_earlier_sample_recorded() {
    let (mut disk, control) = relayed();
    control.unwind_next(Some(Unwind::LossQuery));
    pick(&mut disk);
    let queries = control.loss_queries();
    pick(&mut disk);
    assert_eq!(
        (control.loss_queries() - queries, control.gone()),
        (1, false),
        "premise: the second pick's sample asked a live device, behind the first pick's unwound sample"
    );
    assert!(
        disk.lost(),
        "the loss the first sample recorded stands behind a sample that reads none"
    );
}

#[test]
fn a_loss_handle_taken_from_the_relay_before_a_device_loss_reads_it_and_reads_none_with_no_loss() {
    for gone in [true, false] {
        let (mut disk, control) = relayed();
        let Some(word) = disk.loss_word() else {
            panic!("gone {gone}: the relay hands out the inner driver's loss handle");
        };
        assert!(!word.is_lost(), "premise: the device is present");
        if gone {
            control.set_gone();
        }
        pick(&mut disk);
        let later = disk.loss_word().is_some_and(|word| word.is_lost());
        assert_eq!(
            (word.is_lost(), later, disk.lost()),
            (gone, gone, gone),
            "gone {gone}: the handle taken before the event, a handle taken behind it and the relay's loss query read the inner driver's latch"
        );
    }
}

#[test]
fn a_table_over_the_relay_records_a_sample_s_unwound_query_behind_a_later_sample_that_reads_none() {
    use crate::storage::{CommandTable, EngineBudget};
    for unwinds in [true, false] {
        let (disk, control) = relayed();
        let arena = crate::storage::gate_fixture::arena();
        let mut table = CommandTable::new(disk, &arena, 3, &mut EngineBudget::new(1 << 20))
            .map_err(|(error, _)| error)
            .unwrap();
        if unwinds {
            control.unwind_next(Some(Unwind::LossQuery));
        }
        let queries = control.loss_queries();
        let mut out = Vec::with_capacity(4);
        table.poll(&mut out);
        assert_eq!(
            (control.loss_queries() - queries, control.gone()),
            (3, false),
            "premise: unwinds {unwinds}: the pick's sample, the drain read's sample and the table's own query each asked a live device"
        );
        assert_eq!(
            table.recorded_loss(),
            unwinds,
            "unwinds {unwinds}: the table records the loss the pick's sample read from its unwound query"
        );
    }
}

#[test]
fn each_sampled_call_of_the_relay_keeps_the_loss_its_one_sample_reads() {
    use crate::storage::gate_fixture;
    #[derive(Debug, Clone, Copy)]
    enum Call {
        Geometry,
        Read,
        Write,
        Reservation,
        Admission,
        Service,
        Quiesce,
    }
    let arena = gate_fixture::arena();
    let modeled = Mode::Modeled {
        backing_len: arena.backing().extent(),
    };
    for call in [
        Call::Geometry,
        Call::Read,
        Call::Write,
        Call::Reservation,
        Call::Admission,
        Call::Service,
        Call::Quiesce,
    ] {
        for unwinds in [true, false] {
            let (disk, control) = sim(config(modeled));
            let (disk, registry) = gate_fixture::reserving(disk);
            let capped = Capped::new(disk.with_medium_open(), 32 * u64::from(BLOCK))
                .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
            let mut disk = Relayed::over(capped);
            let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
            let memory = buffer.range(BLOCK).unwrap();
            let (token, device) = (
                CommandToken::from_raw(1),
                DeviceRange::new(0, BLOCK).unwrap(),
            );
            let report = ReservationCommand::Report { not_before: 0 };
            let report_memory = crate::storage::DmaRange::new(
                memory.addr(),
                memory.offset(),
                gate_fixture::limits().report_bytes(),
            );
            if unwinds {
                control.unwind_next(Some(Unwind::LossQuery));
            }
            let queries = control.loss_queries();
            let submitted = match call {
                Call::Geometry => {
                    let _ = disk.geometry();
                    None
                }
                // SAFETY: the modeled device never accesses `memory`, `buffer` outlives the proven stop below, and `token` is this driver's only command.
                Call::Read => Some(unsafe { disk.submit_read(token, device, memory) }),
                // SAFETY: the modeled device never accesses `memory`, `buffer` outlives the proven stop below, and `token` is this driver's only command.
                Call::Write => Some(unsafe { disk.submit_write(token, device, memory) }),
                // SAFETY: `report_memory` spans the Report length of the driver's limits inside `buffer`, which outlives the proven stop below; the reserving driver writes a Report's bytes only at a pick, and the test makes none; `token` is this driver's only command.
                Call::Reservation => {
                    Some(unsafe { disk.submit_reservation(token, report, report_memory) })
                }
                Call::Admission => {
                    disk.admit_medium(&Fenced::assumed());
                    None
                }
                Call::Service => {
                    disk.service();
                    None
                }
                Call::Quiesce => {
                    let _ = disk.quiesce();
                    None
                }
            };
            let logged: &[ReservationCommand] = if matches!(call, Call::Reservation) {
                &[report]
            } else {
                &[]
            };
            assert_eq!(
                (
                    submitted,
                    registry.borrow().log.as_slice(),
                    control.loss_queries() - queries,
                    control.gone()
                ),
                (
                    matches!(call, Call::Read | Call::Write | Call::Reservation).then_some(Ok(())),
                    logged,
                    1,
                    false
                ),
                "premise: {call:?}, unwinds {unwinds}: the driver accepted a submit, logged an accepted Report, and the call's one sample asked a live device"
            );
            assert_eq!(
                disk.lost(),
                unwinds,
                "{call:?}: the relay keeps the loss the call's sample read from its unwound query, and reads none without it"
            );
            control.set_quiesce(QuiesceMode::Reset);
            assert_eq!(disk.quiesce(), QuiesceStatus::Stopped, "{call:?}");
            drop(buffer);
        }
    }
}

/// An armed sampling wrapper hands on what its driver pushed ahead of an unwind, and it stays armed: the completion
/// reaches the caller's sink, and the ring states that pick and the pick behind it. A wrapper that let go of its
/// buffer and its ring at the unwind would lose the completion and sample no later pick.
#[test]
fn an_armed_relay_hands_on_what_its_driver_pushed_ahead_of_an_unwind_and_samples_the_next_pick() {
    use super::cut::{self, ring::Stated};
    let setup = crate::bind::authority_tests::owner_setup();
    let rated = r#"{"queue":48,"operations":16000,"bytes":4194304000,"gets":160,"puts":32}"#;
    let text = format!(
        r#"{{"listen":"127.0.0.1:0","peer":"127.0.0.1:9","fills":7,"rated":{rated},"ring":{{"end_fulls":null,"tell":null}}}}"#
    );
    std::fs::write(setup.state.join(cut::ARMING), text).unwrap();
    let armed = cut::armed_in(&setup.state, 1, &("r".to_owned(), 3)).unwrap();
    assert!(armed.is_some(), "premise: the thread holds an arming");
    let (mut disk, control) = relayed();
    let arena = crate::storage::gate_fixture::arena();
    let buffers = [1, 2].map(|_| arena.acquire(PoolKind::ReadResponse).unwrap());
    let write = |disk: &mut Relayed<SimDisk>, token: u64| {
        let device = DeviceRange::new(token * u64::from(BLOCK), BLOCK).unwrap();
        let memory = buffers[token as usize - 1].range(BLOCK).unwrap();
        // SAFETY: The case holds both buffers past the pick that hands on their writes, gives each to one write, and
        // names each write by a token of its own. The simulated device reads a write's memory at a tick on this thread
        // alone.
        let submitted = unsafe { disk.submit_write(CommandToken::from_raw(token), device, memory) };
        assert_eq!(
            submitted,
            Ok(()),
            "the simulated device takes write {token}"
        );
    };
    let mut sink = Vec::with_capacity(8);
    let mut picked = |disk: &mut Relayed<SimDisk>| {
        let pick = || disk.pick_completions(&mut CompletionSink::new(&mut sink, 8));
        let returned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(pick)).is_ok();
        let tokens: Vec<u64> = sink.iter().map(|done| done.token.raw()).collect();
        (returned, tokens)
    };
    write(&mut disk, 1);
    control.tick(64);
    control.unwind_next(Some(Unwind::Pushed));
    assert_eq!(
        picked(&mut disk),
        (false, vec![1]),
        "the pick that unwinds hands on the completion its driver pushed ahead of the unwind"
    );
    write(&mut disk, 2);
    assert_eq!(
        picked(&mut disk),
        (true, vec![1]),
        "the next pick returns and hands on nothing"
    );
    control.tick(64);
    assert_eq!(
        picked(&mut disk),
        (true, vec![1, 2]),
        "write 2 ends ahead of its buffer's drop"
    );
    let ring = std::fs::read(setup.state.join("cell-cut-ring.1")).unwrap();
    let open: Vec<u16> = (Stated::read(&ring).unwrap().entries.iter())
        .map(|(_, held)| held.writes)
        .collect();
    assert_eq!(
        open,
        [0, 1, 0],
        "the ring states the pick that unwound, with its write ended, the next pick, with the write behind it open, and the pick that ended it"
    );
}
