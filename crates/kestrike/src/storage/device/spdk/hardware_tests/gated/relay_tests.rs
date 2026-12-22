use super::super::cell::cap::Capped;
use super::relay::{Relayed, Sampled};
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{
    Mode, SCRIPT, SimConfig, SimControl, SimDisk, StatusForm, Unwind, sim,
};
use crate::storage::{CompletionSink, Disk};

const BLOCK: u32 = 4096;

fn simulated() -> (SimDisk, SimControl) {
    sim(SimConfig {
        seed: 7,
        capacity: 64 * u64::from(BLOCK),
        queue_depth: 4,
        max_transfer: BLOCK,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    })
}

fn relayed() -> (Relayed<SimDisk>, SimControl) {
    let (disk, control) = simulated();
    let capped = Capped::new(disk, 32 * u64::from(BLOCK))
        .unwrap_or_else(|(refusal, _)| panic!("the cap fits the device: {refusal:?}"));
    (Relayed::over(capped), control)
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

#[unit_fixture]
fn pick(disk: &mut Relayed<SimDisk>) {
    let mut scratch = Vec::with_capacity(1);
    disk.pick_completions(&mut CompletionSink::new(&mut scratch, 1));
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
    control.unwind_next(Some(Unwind::LossQuery));
    let asked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| disk.lost()));
    assert_eq!(
        (asked.ok(), control.gone()),
        (Some(true), false),
        "the relay contains the unwound query and reads it as a loss on a live device"
    );
    pick(&mut disk);
    assert!(
        disk.lost(),
        "a later sample that reads no loss keeps the loss the relay recorded"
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
