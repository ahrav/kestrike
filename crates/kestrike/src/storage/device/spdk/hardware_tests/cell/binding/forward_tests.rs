//! The cases read the capped driver's forwards over the simulated disk: the single-reach statement on the driver, the latched loss, the loss word and the drain word on the driver and through a command table over it, the latched loss at a joined checkpoint run's success in the cell's clean stop, and a write list at the cap and past it.
//! Over the scripted SPDK driver, the drain-word case checks poll dispatch and the reaping poll's entry count.

use super::super::cap::Capped;
use super::super::ops::{Op, Outcome};
use super::super::owner::{Opened, Shape, Storages, open, stop};
use super::super::owner_tests::{KEYS, Scratch, all, clean_stop, drive, scripted, shape};
use super::super::shape::Record;
use super::super::sim::Sim;
use super::super::state;
use super::{RecordStep, Scripted};
use crate::storage::device::sim::Captured;
use crate::storage::device::spdk::disk::SpdkDisk;
use crate::storage::device::spdk::disk_tests::{self, Call, SCRIPT, calls, limits};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::{arena, attached, config_for};
use crate::storage::{
    Classification, CommandTable, CommandToken, CompletionSink, DeviceRange, Disk, EngineBudget,
    IO_UNIT, LossWord, Operation, PollReport, PoolKind, RefusalReason, Terminal, gate_fixture,
};

const UNIT: u64 = IO_UNIT as u64;

#[test]
fn the_capped_driver_returns_the_single_reach_statement_of_the_inner_driver() {
    let (disk, control) = attached(config_for(7));
    let cap = disk.geometry().capacity - IO_UNIT as u64;
    let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    assert!(capped.single_reach().is_none());
    control.state_single_reach(
        gate_fixture::own(),
        crate::failover::records::Reach::Instance,
    );
    let reach = capped.single_reach().map(|reach| reach.own());
    assert_eq!(reach, Some(gate_fixture::own()));
}

#[test]
fn the_capped_driver_and_its_table_read_the_loss_the_inner_driver_latches() {
    let (disk, control) = attached(config_for(7));
    let cap = disk.geometry().capacity - IO_UNIT as u64;
    let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let held = |word: &Option<LossWord>| word.as_ref().map(LossWord::is_lost);
    let word = capped.loss_word();
    assert_eq!(
        (capped.lost(), held(&word)),
        (false, Some(false)),
        "the capped driver over a present device"
    );
    let arena = arena();
    let mut table = CommandTable::new(capped, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let relayed = table.loss_word();
    assert_eq!(
        (table.lost(), held(&relayed), table.recorded_loss()),
        (false, Some(false), false),
        "the table over a present device"
    );
    control.set_gone();
    let saved = (held(&word), held(&relayed));
    let fresh = held(&table.loss_word());
    assert_eq!(
        (saved, fresh, table.lost()),
        ((Some(true), Some(true)), Some(true), true),
        "both saved words, a fresh word and the table behind the latch"
    );
    assert!(
        !table.recorded_loss(),
        "premise: no call of the table has recorded the loss yet"
    );
    let mut out = Vec::with_capacity(1);
    let report = table.poll(&mut out);
    assert_eq!(
        (report.limit, report.delivered, out.len()),
        (1, 0, 0),
        "premise: the poll ran its pick and delivered nothing"
    );
    assert!(
        table.recorded_loss(),
        "the poll's query of the driver's loss"
    );
    let lent = table.disk_mut().map(|capped| capped.lost());
    assert_eq!(lent, Some(true), "the capped driver behind the latch");
}

#[test]
fn the_capped_driver_and_its_table_read_the_drain_word_of_the_inner_driver_s_latest_pick() {
    let (disk, control) = attached(config_for(7));
    let cap = disk.geometry().capacity - IO_UNIT as u64;
    let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let unpicked = capped.drained();
    let mut picked = Vec::with_capacity(1);
    capped.pick_completions(&mut CompletionSink::new(&mut picked, 1));
    assert_eq!(
        (unpicked, picked.len(), capped.drained()),
        (false, 0, true),
        "the capped driver ahead of a pick and behind an empty one"
    );
    let arena = arena();
    let mut table = CommandTable::new(capped, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    for block in 0..2 {
        let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
        let device = DeviceRange::new(block * IO_UNIT as u64, IO_UNIT as u32).unwrap();
        let accepted = table.submit_write(buffer, device);
        assert!(accepted.is_ok(), "premise: the table accepts write {block}");
    }
    control.tick(64);
    assert_eq!(
        control.deliverable(),
        2,
        "premise: both completions are open"
    );
    let report = |delivered, drained| PollReport {
        delivered,
        stale: 0,
        limit: 1,
        drained,
    };
    let mut out = Vec::with_capacity(1);
    let full = table.poll(&mut out);
    assert_eq!(full, report(1, false), "one open completion stays behind");
    out.clear();
    let last = table.poll(&mut out);
    assert_eq!(last, report(1, true), "the pick takes the last one");
    out.clear();
    let empty = table.poll(&mut out);
    assert_eq!(empty, report(0, true), "an empty pick of an idle device");

    // The scripted layer retries the older of two finished reads inside the first poll, so that poll takes two
    // entries and ends one read.
    SCRIPT.take();
    let mut disk = SpdkDisk::<disk_tests::Scripted>::scripted("scripted:capped-picks", limits(8));
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(IO_UNIT as u32).unwrap());
    drop(probe);
    let cap = disk.geometry().capacity - IO_UNIT as u64;
    let capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
    let mut table = CommandTable::new(capped, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    let [older, newer] = [0, 1].map(|block| {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let device = DeviceRange::new(block * IO_UNIT as u64, IO_UNIT as u32).unwrap();
        let accepted = table.submit_read(buffer, device);
        accepted.expect("premise: the table accepts the read")
    });
    SCRIPT.with_borrow_mut(|script| script.retries.push_back(1));
    let before = calls().len();
    let polls = || -> Vec<Call> {
        let made = calls();
        let since = made[before..].iter().copied();
        since
            .filter(|call| matches!(call, Call::Poll | Call::Reap))
            .collect()
    };
    fn handed(out: &mut Vec<Terminal<'_>>) -> Vec<CommandToken> {
        out.drain(..).map(|ended| ended.token()).collect()
    }
    let report = |delivered| PollReport {
        delivered,
        stale: 0,
        limit: 4,
        drained: true,
    };
    let mut out = Vec::with_capacity(4);
    let (reaped, taken) = table.poll_arrived(&mut out);
    assert_eq!(
        (polls(), taken, reaped, handed(&mut out)),
        (vec![Call::Reap], 2, report(1), vec![newer]),
        "the table's reaping poll: (the driver's polls, the entries its pick took, the report, the reads handed over)"
    );
    let (reaped, taken) = table.poll_arrived(&mut out);
    assert_eq!(
        (polls(), taken, reaped, handed(&mut out)),
        (vec![Call::Reap; 2], 0, report(0), vec![]),
        "a second reaping poll, with the retried read written and unrung"
    );
    let rung = table.poll(&mut out);
    assert_eq!(
        (polls(), rung, handed(&mut out)),
        (vec![Call::Reap, Call::Reap, Call::Poll], report(0), vec![]),
        "the table's ordinary poll reaches the driver's ordinary poll, which rings the retried read"
    );
    let last = table.poll(&mut out);
    assert_eq!(
        (polls(), last, handed(&mut out)),
        (
            vec![Call::Reap, Call::Reap, Call::Poll, Call::Poll],
            report(1),
            vec![older]
        ),
        "the next ordinary poll hands over the read the first one rang"
    );
    let rings = SCRIPT.with_borrow(|script| script.rings.clone());
    assert_eq!(
        rings,
        [1, 0],
        "the retried reads each ordinary poll's ring released"
    );
}

#[test]
fn a_clean_stop_whose_last_run_lands_in_the_pick_that_latches_the_loss_leaves_no_owner_file() {
    let text = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1,"write_join":16384}"#;
    let record = Record::parse(text.as_bytes()).unwrap();
    let shape = Shape {
        record: Some(record),
        ..shape()
    };
    let scratch = Scratch::new();
    let dir = scratch.path();
    let arena = shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape.bytes);
    let storages = Storages::default();
    let (first, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let mut tenure = tenure.unwrap();
    let filled = drive(&mut rig, dir, &mut tenure, &all(Op::Fill));
    assert_eq!(filled, vec![Outcome::Acked; KEYS as usize]);
    let run = tenure.volume().checkpoint_run() * IO_UNIT as u32;
    assert_eq!(run, 16384, "premise: the run of the record's join");
    let control = rig.control().unwrap().clone();
    control.clear_capture();
    control.latch_gone_at_pick();
    let renames = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (seen, fresh) = (renames.clone(), dir.to_path_buf());
    let observe = move |step| {
        if step == RecordStep::Rename {
            let staged = [state::OWNER, state::SCOPE].map(|name| state::staged(&fresh, name));
            seen.borrow_mut().push(staged);
        }
    };
    let refused = vec![(RecordStep::Rename, Scripted::Errno(libc::EACCES)); 4];
    let (stopped, _) = scripted(refused, Box::new(observe), || clean_stop(&mut rig, tenure));
    assert_eq!(
        renames.take(),
        Vec::<[bool; 2]>::new(),
        "a rename of the stop, with the staging files of the owner file and its scope in the fresh directory"
    );
    let prefix = shape.layout().unwrap().units * IO_UNIT as u64;
    let capture = control.capture();
    let mut writes = capture
        .events
        .iter()
        .enumerate()
        .filter_map(|(at, event)| match event {
            Captured::Submitted {
                token,
                operation: Operation::Write,
                device,
                ..
            } if device.start() < prefix => Some((at, *token, device.byte_len())),
            _ => None,
        });
    let (submitted, token, len) = writes.next().expect("the stop's checkpoint-unit write");
    assert_eq!(writes.next(), None, "premise: the stop submits one write");
    assert_eq!(
        len,
        2 * IO_UNIT as u32,
        "the stage's count unit and its one data unit, below the run of {run} bytes"
    );
    let delivered = capture
        .events
        .iter()
        .enumerate()
        .find_map(|(at, event)| match event {
            Captured::Delivered { token: of, status } if *of == token => Some((at, *status)),
            _ => None,
        });
    let (delivered, status) = delivered.expect("premise: the device delivers the write");
    assert_eq!(
        status.classify(len),
        Classification::Success,
        "premise: the device delivers the write's success"
    );
    assert!(control.gone(), "premise: that pick latches the loss");
    assert_eq!(
        (submitted < delivered, control.lost_at()),
        (true, Some(delivered + 1)),
        "the device was present behind the write's submit and latched its loss in the pick that delivered it"
    );
    assert_eq!(
        state::read(dir, state::OWNER).unwrap(),
        None,
        "a run whose success lands with the device lost publishes no owner file"
    );
    assert_eq!(state::read(dir, state::SCOPE).unwrap(), None);
    let cut = stopped.unwrap_err();
    let failed = format!(
        "checkpoint-unit Some(Failed {{ slot: 0, unit: 0, count: {} }})",
        len / IO_UNIT as u32
    );
    assert_eq!(cut.what, failed);
    let storages = Storages::default();
    let (second, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
    assert_eq!(second.open, Opened::Cold, "{second:?}");
    stop(&mut rig, tenure.unwrap()).unwrap();
}

/// One of the two simulated fixtures a write list is forwarded over: the simulated disk as it attaches, or the gate double over that disk with its medium open.
#[derive(Clone, Copy)]
enum Over {
    Disk,
    Gate,
}

/// The case of a write list at the cap, over the fixture `over` names. The helper makes the simulated disk and that disk's own control itself and takes no disk from its caller, so the control it reads is the one of the disk it submits to. It picks the accepted write behind the device's work, while both buffers live as the case filled them, so the device holds no command over the buffers when they drop. It returns the gate double's registry, where it made one.
fn a_list_lands_at_the_cap_and_none_past_it(over: Over) -> Option<gate_fixture::Control> {
    fn landed<D: Disk>(disk: D, control: &crate::storage::device::sim::SimControl) {
        let cap = disk.geometry().capacity - UNIT;
        let mut capped = Capped::new(disk, cap).map_err(|(error, _)| error).unwrap();
        let arena = arena();
        let filled = |byte: u8| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut().fill(byte);
            buffer
        };
        let (first, second) = (filled(0xA1), filled(0xB2));
        let unit = |buffer: &crate::storage::Buffer<'_>| buffer.range(UNIT as u32).unwrap();
        let pieces = [unit(&first), unit(&second)];
        let mut submit = |raw: u64, start: u64| {
            let device = DeviceRange::new(start, 2 * UNIT as u32).unwrap();
            let token = CommandToken::from_raw(raw);
            // SAFETY: The simulated device accesses `first` and `second` only during driver and control calls on this thread. Both buffers remain live and unchanged during those calls.
            let refused = unsafe { capped.submit_write_list(token, device, &pieces) };
            refused.map_err(|refusal| refusal.reason)
        };
        assert_eq!(submit(1, cap - UNIT), Err(RefusalReason::InvalidRange));
        assert_eq!(control.accepted(Operation::Write), 0);
        assert_eq!(submit(2, cap - 2 * UNIT), Ok(()));
        assert_eq!(control.accepted(Operation::Write), 1);
        control.tick(64);
        let expected = [[0xA1; IO_UNIT], [0xB2; IO_UNIT]].concat();
        assert!(
            control.device((cap - 2 * UNIT) as usize, 2 * IO_UNIT) == expected,
            "the device holds the first piece, then the second"
        );
        let mut picked = Vec::with_capacity(2);
        capped.pick_completions(&mut CompletionSink::new(&mut picked, 2));
        let ended: Vec<(CommandToken, Classification)> = (picked.iter())
            .map(|done| (done.token, done.status.classify(2 * UNIT as u32)))
            .collect();
        assert_eq!(
            ended,
            [(CommandToken::from_raw(2), Classification::Success)],
            "the pick takes the one write the cap passed on, and its success"
        );
        let kept = |buffer: &crate::storage::Buffer<'_>, byte: u8| {
            buffer.bytes().iter().all(|&held| held == byte)
        };
        assert!(
            kept(&first, 0xA1) && kept(&second, 0xB2),
            "both buffers hold what the case filled them with behind the pick"
        );
    }
    let (disk, control) = attached(config_for(7));
    match over {
        Over::Disk => {
            landed(disk, &control);
            None
        }
        Over::Gate => {
            let (disk, registry) = gate_fixture::reserving(disk);
            landed(disk.with_medium_open(), &control);
            Some(registry)
        }
    }
}

#[test]
fn the_wrapper_forwards_a_write_list_that_ends_at_the_cap_and_refuses_one_past_it() {
    let registry = a_list_lands_at_the_cap_and_none_past_it(Over::Disk);
    assert!(registry.is_none(), "the plain disk makes no gate double");
}

#[test]
fn the_gate_double_forwards_a_write_list_to_an_open_medium_and_counts_it_once() {
    let registry = a_list_lands_at_the_cap_and_none_past_it(Over::Gate);
    let registry = registry.expect("the gate double's registry");
    assert_eq!(
        registry.borrow().medium,
        1,
        "the double counts the one list the cap passed on"
    );
}
