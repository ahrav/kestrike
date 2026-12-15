//! The cases read the capped driver's forwards over the simulated disk: the single-reach statement on the driver, and the latched loss, the loss word and the drain word on the driver and through a command table over it.

use super::super::cap::Capped;
use crate::storage::volume_fixture::{arena, attached, config_for};
use crate::storage::{
    CommandTable, CompletionSink, DeviceRange, Disk, EngineBudget, IO_UNIT, LossWord, PollReport,
    PoolKind, gate_fixture,
};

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
}
