super::binding::head_form! {
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::binding;
use super::clocked::{Clocks, Provider};
use super::owner::Opened;
use super::owner_tests::Scratch;
use super::phases::{End, Plan, Ran, gated_pooled};
use super::phases_tests::{FIRST_US, TAPE, WARM_TAPE, plan, planned};
use super::sim::Sim;
use super::tape::Tape;
use crate::storage::PhysicalClock;
use crate::storage::portable::scripted::{ClockScript, ScriptedClock, TEST_EARLIEST};
use crate::storage::portable::{Reading, Untrusted};
use crate::storage::test_platform::TestPlatform;

const STEP_US: u64 = 250;
const FIRST_TICK_NS: u64 = 5_000_000_000;
const TICK_NS: u64 = 1_000;

type Opener = Box<dyn Fn() -> Result<Box<dyn PhysicalClock>, String>>;

struct Run {
    ran: Ran,
    polls: Vec<(u64, Option<u64>)>,
}

fn stepping_ticks() -> Box<dyn Fn() -> Option<u64>> {
    let tick = Cell::new(FIRST_TICK_NS);
    Box::new(move || {
        tick.set(tick.get() + TICK_NS);
        Some(tick.get())
    })
}

fn run_over(plan: &Plan, clocks: Option<&Clocks>, now: &Rc<Cell<u64>>, at: &dyn Fn(u64)) -> Run {
    run_taped(plan, TAPE, clocks, now, at)
}

fn run_taped(
    plan: &Plan,
    tape: &str,
    clocks: Option<&Clocks>,
    now: &Rc<Cell<u64>>,
    at: &dyn Fn(u64),
) -> Run {
    let (scratch, tape) = (Scratch::new(), Tape::parse(tape).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    rig.polls = Some(Vec::new());
    now.set(FIRST_US);
    let clock = || {
        now.set(now.get() + STEP_US);
        at(now.get());
        Some(now.get())
    };
    let taken = (None, End::Refill, clocks);
    let ran = gated_pooled(&mut rig, scratch.path(), plan, &tape, clock, None, taken);
    let polls = rig.polls.take().unwrap();
    Run { ran, polls }
}

fn strip(mut members: serde_json::Value) -> serde_json::Value {
    if members["write_join"] == 0 {
        members.as_object_mut().unwrap().remove("write_join");
    }
    members
}

fn cut_of(ran: &Ran) -> Option<&str> {
    ran.cut.as_ref().map(|cut| cut.what.as_str())
}

fn span(ran: &Ran, phase: &str) -> (u64, u64) {
    let span = ran.samples.spanned(phase).expect("the phase closed");
    (span.begin_us, span.end_us)
}

fn scripted_openers(scripts: &Rc<RefCell<Vec<ClockScript>>>) -> Opener {
    let scripts = scripts.clone();
    Box::new(move || {
        let (clock, script) = ScriptedClock::with_script();
        script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
        scripts.borrow_mut().push(script);
        Ok(clock)
    })
}

#[test]
fn an_unset_clock_word_names_the_shipped_provider_and_a_word_outside_the_two_is_refused() {
    let named = |word: Option<&'static str>| {
        Provider::named(&|name| {
            assert_eq!(name, "KESTRIKE_CELL_CLOCK");
            word.map(Into::into)
        })
    };
    assert_eq!(named(None), Ok(Provider::Segment));
    assert_eq!(named(Some("segment")), Ok(Provider::Segment));
    assert_eq!(named(Some("scripted")), Ok(Provider::Scripted));
    for word in ["shipped", "", "Segment", "scripted "] {
        let refused = named(Some(word)).expect_err(word);
        assert!(refused.starts_with("KESTRIKE_CELL_CLOCK: "), "{refused}");
        assert!(refused.ends_with(": segment or scripted"), "{refused}");
    }
    assert!(Clocks::under(Provider::Segment).shipped());
    assert!(!Clocks::under(Provider::Scripted).shipped());
}

#[test]
fn a_run_under_a_provider_with_no_clock_files_ends_whole_and_reads_segment_untrusted() {
    let plan = planned(200_000);
    let files = Scratch::new();
    let (segment, marker) = (files.path().join("shm0"), files.path().join("vmclock0"));
    let now = Rc::new(Cell::new(FIRST_US));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let open: Opener = {
        let (now, opened) = (now.clone(), opened.clone());
        Box::new(move || {
            opened.borrow_mut().push(now.get());
            let clock = binding::segment_at(&segment, &marker)?;
            Ok(Box::new(clock) as Box<dyn PhysicalClock>)
        })
    };
    let clocks = Clocks::over(open, stepping_ticks());
    let Run { ran, .. } = run_taped(&plan, WARM_TAPE, Some(&clocks), &now, &|_| ());
    assert_eq!(cut_of(&ran), None);
    assert_eq!(clocks.word(), "segment-untrusted");
    assert_eq!(clocks.cause().as_deref(), Some("Missing"));
    let notes = clocks.notes();
    assert_eq!((ran.opens.len(), notes.len()), (3, 3));
    for note in &notes {
        assert!(note.wait_us.is_some(), "{note:?}");
        assert_eq!(note.label, Some("shared"));
    }
    let opened = opened.borrow();
    let (load, _) = span(&ran, "load");
    let (_, restart) = span(&ran, "restart");
    let (refill, _) = span(&ran, "refill");
    assert_eq!(opened.len(), 6, "two readers an open: {opened:?}");
    assert!(opened[..4].iter().all(|&at| at < load), "{opened:?} {load}");
    let behind = |&at: &u64| restart < at && at < refill;
    assert!(
        opened[4..].iter().all(behind),
        "{opened:?} {restart} {refill}"
    );
    let restarted = &ran.opens[1];
    let stated = (restarted.open, restarted.reason_code.as_str());
    assert_eq!(stated, (Opened::Cold, "Installed"));
    assert!(restarted.fallback);
    let scripted = Clocks::under(Provider::Scripted);
    let warm = run_taped(&plan, WARM_TAPE, Some(&scripted), &now, &|_| ()).ran;
    let restarted = &warm.opens[1];
    let stated = (restarted.open, restarted.reason_code.as_str());
    assert_eq!(
        stated,
        (Opened::Warm, "Open"),
        "the same run under scripted"
    );
}

#[test]
fn a_trusted_provider_reads_segment_and_one_that_turns_untrusted_behind_the_steady_phase_does_not()
{
    let plan = planned(200_000);
    let now = Rc::new(Cell::new(FIRST_US));
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let trusted = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let whole = run_taped(&plan, WARM_TAPE, Some(&trusted), &now, &|_| ()).ran;
    assert_eq!(cut_of(&whole), None);
    assert_eq!((trusted.word(), trusted.cause()), ("segment", None));
    assert_eq!(whole.opens[1].open, Opened::Warm, "{:?}", whole.opens[1]);
    let (_, steady) = span(&whole, "steady");

    let scripts = Rc::new(RefCell::new(Vec::new()));
    let turned = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let turn = |at: u64| {
        if at > steady {
            for script in scripts.borrow_mut().drain(..) {
                script.queue(&[Reading::untrusted(Untrusted::Disrupted)]);
            }
        }
    };
    let cut = run_taped(&plan, WARM_TAPE, Some(&turned), &now, &turn).ran;
    assert_eq!(cut_of(&cut), None);
    assert_eq!(turned.word(), "segment-untrusted");
    assert_eq!(turned.cause().as_deref(), Some("Disrupted"));
}

#[test]
fn under_the_shipped_provider_the_storage_s_tick_and_the_poll_s_time_rise_and_under_scripted_both_stand()
 {
    let plan = plan();
    let now = Rc::new(Cell::new(FIRST_US));
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let clocks = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let Run { ran, polls } = run_over(&plan, Some(&clocks), &now, &|_| ());
    assert_eq!(cut_of(&ran), None);
    assert!(polls.len() > 100, "{}", polls.len());
    for pair in polls.windows(2) {
        let ((ahead_us, ahead), (behind_us, behind)) = (pair[0], pair[1]);
        assert!(ahead_us < behind_us, "{pair:?}");
        assert!(ahead < behind, "{pair:?}");
    }
    for (poll_us, tick) in &polls {
        assert_eq!(Some(*poll_us), tick.map(|tick| tick / 1_000));
        assert!(tick.unwrap() > FIRST_TICK_NS);
    }

    let scripted = Clocks::under(Provider::Scripted);
    let stood = run_over(&plan, Some(&scripted), &now, &|_| ());
    assert_eq!(cut_of(&stood.ran), None);
    assert_eq!((scripted.word(), scripted.cause()), ("scripted", None));
    assert!(stood.polls.iter().all(|&poll| poll == (0, Some(1))));
    assert!(scripted.notes().iter().all(|note| note.wait_us.is_none()));
    let bare = run_over(&plan, None, &now, &|_| ());
    assert_eq!(bare.ran.samples.text(), stood.ran.samples.text());
    assert_eq!(bare.polls, stood.polls);
    let commands = |ran: &Ran| (ran.written.clone(), ran.drained.clone());
    assert_eq!(commands(&bare.ran), commands(&stood.ran));
}

#[test]
fn with_no_shape_record_a_measure_attaches_the_product_s_shape_for_its_kind() {
    use super::shape::Record;
    let of = |word: &str| {
        Record::selected(word)
            .unwrap()
            .map(|record| record.values())
    };
    let (nvme, ebs, hdd) = (of("nvme"), of("ebs"), of("hdd"));
    assert!(nvme.is_some() && ebs.is_some(), "{nvme:?} {ebs:?}");
    assert_eq!(ebs, hdd, "one shape for the two kinds of one transfer");
    assert_ne!(nvme, ebs);
    assert_eq!(of("made"), None);
    for word in ["nvme", "ebs", "hdd"] {
        let members = binding::selected(word).expect(word);
        let parsed = Record::parse(members.to_string().as_bytes()).unwrap();
        assert_eq!(serde_json::json!(parsed.values()), strip(members), "{word}");
    }

    let now = Rc::new(Cell::new(FIRST_US));
    let selected = |record: Option<Record>| {
        let mut plan = plan();
        plan.shape.record = record;
        let clocks = Clocks::under(Provider::Scripted);
        let ran = run_over(&plan, Some(&clocks), &now, &|_| ()).ran;
        assert_eq!(cut_of(&ran), None);
        clocks.selected()
    };
    let product = Record::selected("ebs").unwrap();
    assert_eq!(selected(product.clone()), Some(true));
    let members = serde_json::json!(product.unwrap().values());
    for (member, other) in [("read_commands", 9), ("read_ahead", 1), ("table_depth", 17)] {
        let mut changed = members.clone();
        changed[member] = other.into();
        let record = Record::parse(changed.to_string().as_bytes()).unwrap();
        assert_eq!(selected(Some(record)), Some(false), "{member}");
    }
    assert_eq!(selected(None), Some(false), "the rig's own bounds");
}

#[test]
fn the_bounds_the_usage_text_states_as_a_record_are_the_rig_s_earlier_default() {
    use super::shape::{Record, Values};
    let text = super::inputs::USAGE;
    let stated = "read_ops the larger of rates.concurrency and\n2, read_commands 4, read_ahead 0, \
                  buffer_bytes 16384, table_depth 8 and metadata_commands 1";
    assert!(text.contains(stated), "the usage text states the bounds");
    for concurrency in [1, 2, 8] {
        let record = serde_json::json!({
            "read_ops": concurrency.max(2),
            "read_commands": 4,
            "read_ahead": 0,
            "buffer_bytes": 16384,
            "table_depth": 8,
            "metadata_commands": 1,
        });
        let parsed = Record::parse(record.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.values(), Values::absent(concurrency));
    }
}
}
