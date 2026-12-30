use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::late::{Kept, Late, Line, Plan, Reports, Run};
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{Mode, SCRIPT, SimConfig, SimControl, StatusForm, sim};
use crate::storage::gate_fixture::{self, Reserving};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    BufferArena, CommandToken, Completion, CompletionSink, DeviceRange, Disk, DmaRange, PoolKind,
    ReservationCommand,
};

const BLOCK: u32 = 4096;

struct Case {
    disk: Late<Reserving>,
    control: SimControl,
    now: Rc<Cell<Option<u64>>>,
    reports: Rc<RefCell<Reports>>,
    arena: &'static BufferArena<TestPlatform>,
}

fn case(plan: Plan) -> Case {
    let config = SimConfig {
        seed: 7,
        capacity: 64 * u64::from(BLOCK),
        queue_depth: 4,
        max_transfer: BLOCK,
        form: StatusForm::Kernel,
        mode: Mode::Direct,
        script: SCRIPT,
    };
    let (disk, control) = sim(config);
    let (disk, _) = gate_fixture::reserving(disk);
    let now = Rc::new(Cell::new(Some(0)));
    let clock = Rc::clone(&now);
    let reports = Rc::new(RefCell::new(Reports::new(
        plan,
        Box::new(move || clock.get()),
    )));
    Case {
        disk: Late::new(disk.with_medium_open(), Rc::clone(&reports)),
        control,
        now,
        reports,
        arena: Box::leak(Box::new(gate_fixture::arena())),
    }
}

impl Case {
    fn report(&mut self, token: u64, at: u64) {
        let buffer = self.arena.acquire(PoolKind::ReadResponse).unwrap();
        let kept = std::mem::ManuallyDrop::new(buffer);
        let memory = kept.range(BLOCK).unwrap();
        let bytes = gate_fixture::limits().report_bytes();
        let memory = DmaRange::new(memory.addr(), memory.offset(), bytes);
        self.now.set(Some(at));
        let report = ReservationCommand::Report { not_before: 0 };
        // SAFETY: `memory` must remain mapped while the submitted Report can access it.
        let submitted = unsafe {
            (self.disk).submit_reservation(CommandToken::from_raw(token), report, memory)
        };
        assert_eq!(submitted, Ok(()), "the double takes the Report");
    }

    fn picked(&mut self, at: Option<u64>) -> Vec<u64> {
        self.now.set(at);
        self.control.tick(64);
        let mut out = Vec::with_capacity(8);
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut out, 8));
        out.iter()
            .map(|done: &Completion| done.token.raw())
            .collect()
    }

    fn lines(&self) -> Vec<Line> {
        self.reports.borrow().lines().to_vec()
    }
}

fn line(number: u64, submitted: u64, release: Option<u64>, ended: u64, handed: u64) -> Line {
    Line {
        number,
        submitted_us: Some(submitted),
        release_us: release,
        ended_us: Some(ended),
        handed_us: Some(handed),
        handed: true,
    }
}

#[test]
fn the_delaying_wrapper_forwards_its_simulated_device_s_loss_and_word() {
    reports::<Late<Reserving>>(|| {
        let Case { disk, control, .. } = case(Plan::new(2, 300, Run::One).unwrap());
        Subject::simulated(disk, control)
    });
}

#[test]
fn the_plan_s_one_report_reaches_the_caller_at_its_release_reading_and_a_write_beside_it_in_its_own_pick()
 {
    let plan = Plan::new(2, 300, Run::One).unwrap();
    let mut case = case(plan);
    case.report(1, 1_000);
    assert_eq!(
        case.picked(Some(1_010)),
        [1],
        "the Report ahead of the plan's"
    );
    case.report(2, 1_100);
    let buffer = case.arena.acquire(PoolKind::ReadResponse).unwrap();
    let device = DeviceRange::new(0, BLOCK).unwrap();
    // SAFETY: `buffer` must hold one block and remain valid through write completion.
    let written = unsafe {
        (case.disk).submit_write(
            CommandToken::from_raw(9),
            device,
            buffer.range(BLOCK).unwrap(),
        )
    };
    assert_eq!(written, Ok(()));
    assert_eq!(case.picked(Some(1_150)), [9], "the write alone");
    drop(buffer);
    assert!(!case.disk.drained(), "a held completion stands");
    assert_eq!(case.picked(Some(1_399)), [0_u64; 0], "ahead of the release");
    assert_eq!(case.picked(Some(1_400)), [2], "at the release reading");
    case.report(3, 1_500);
    assert_eq!(
        case.picked(Some(1_510)),
        [3],
        "the Report behind the plan's"
    );
    let lines = [
        line(1, 1_000, None, 1_010, 1_010),
        line(2, 1_100, Some(1_400), 1_150, 1_400),
        line(3, 1_500, None, 1_510, 1_510),
    ];
    assert_eq!(case.lines(), lines);
}

#[test]
fn a_run_holds_each_report_until_its_length_or_the_run_s_end_and_passes_a_report_submitted_at_the_end()
 {
    let plan = Plan::new(2, 300, Run::Until(1_000)).unwrap();
    let mut case = case(plan);
    case.report(1, 1_000);
    assert_eq!(case.picked(Some(1_001)), [1]);
    case.report(2, 1_100);
    assert_eq!(case.picked(Some(1_399)), [0_u64; 0]);
    assert_eq!(case.picked(Some(1_400)), [2]);
    case.report(3, 1_950);
    assert_eq!(case.picked(Some(1_999)), [0_u64; 0]);
    assert_eq!(
        case.picked(Some(2_000)),
        [3],
        "the run's end counts from Report 1, and one counted from Report 2 is 2,100"
    );
    case.report(4, 2_000);
    assert_eq!(case.picked(Some(2_001)), [4], "submitted at the end");
    let lines = [
        line(1, 1_000, None, 1_001, 1_001),
        line(2, 1_100, Some(1_400), 1_399, 1_400),
        line(3, 1_950, Some(2_000), 1_999, 2_000),
        line(4, 2_000, None, 2_001, 2_001),
    ];
    assert_eq!(case.lines(), lines);
}

#[test]
fn a_pick_whose_clock_read_fails_delivers_the_held_completion() {
    let mut case = case(Plan::new(2, 300, Run::One).unwrap());
    case.report(1, 1_000);
    assert_eq!(case.picked(Some(1_001)), [1]);
    case.report(2, 1_100);
    assert_eq!(case.picked(Some(1_101)), [0_u64; 0]);
    assert_eq!(case.picked(None), [2]);
    let held = case.lines()[1];
    assert_eq!((held.handed, held.handed_us), (true, None));
}

#[test]
fn a_plan_s_word_is_three_numbers_or_two_and_the_word_one() {
    assert_eq!(
        Plan::parse("30,300000,one"),
        Plan::new(30, 300_000, Run::One)
    );
    assert_eq!(
        Plan::parse("30,300000,9500000"),
        Plan::new(30, 300_000, Run::Until(9_500_000))
    );
    for word in [
        "",
        "30",
        "30,300000",
        "30,300000,one,1",
        "+30,300000,one",
        "30, 300000,one",
        "30,3e5,one",
        "30,300000,ONE",
        "30,300000,",
        "1,300000,one",
        "30,0,one",
        "30,300000,0",
        "30,300000,18446744073709551616",
    ] {
        assert!(Plan::parse(word).is_err(), "{word:?}");
    }
    assert_eq!(
        Plan::new(1, 300_000, Run::One).unwrap_err(),
        "the first held Report is numbered 1, below 2: a run's end counts from the Report ahead of it"
    );
}

#[test]
fn an_armed_plan_counts_from_the_first_report_submitted_after_its_flag_is_set() {
    let plan = Plan::new(2, 300, Run::One).unwrap();
    let flag = Arc::new(AtomicBool::new(false));
    let mut case = case(plan);
    let clock = Rc::clone(&case.now);
    let kept = Kept::new((), plan, Box::new(move || clock.get())).armed_by(Arc::clone(&flag));
    assert_eq!(kept.lines(), []);
    case.reports = kept.reports();
    case.disk = Late::new(case.disk.into_inner(), kept.reports());
    for (token, at) in [(1, 1_000), (2, 1_100)] {
        case.report(token, at);
        assert_eq!(case.picked(Some(at + 1)), [token], "ahead of the flag");
    }
    flag.store(true, Ordering::Release);
    case.report(3, 1_200);
    assert_eq!(case.picked(Some(1_201)), [3], "the count's first Report");
    case.report(4, 1_300);
    assert_eq!(case.picked(Some(1_599)), [0_u64; 0]);
    assert_eq!(case.picked(Some(1_600)), [4], "the count's second Report");
    let release: Vec<_> = (case.lines().iter()).map(|line| line.release_us).collect();
    assert_eq!(release, [None, None, None, Some(1_600)]);
}

#[test]
fn the_wrapper_lists_each_stretch_of_5_ms_or_more_between_two_picks() {
    let mut case = case(Plan::new(2, 300, Run::One).unwrap());
    for at in [
        Some(100),
        Some(5_099),
        Some(10_099),
        None,
        Some(10_200),
        Some(80_000),
    ] {
        case.picked(at);
    }
    assert_eq!(
        case.reports.borrow().away(),
        [(5_099, 10_099), (10_200, 80_000)]
    );
}
