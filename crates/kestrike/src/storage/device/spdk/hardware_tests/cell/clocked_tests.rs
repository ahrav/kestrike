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

type Opener = Box<dyn Fn(&dyn Fn() -> bool) -> Result<Box<dyn PhysicalClock>, String>>;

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
    Box::new(move |_| {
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
    assert!(Clocks::under(Provider::Segment, Box::new(|| false)).shipped());
    assert!(!Clocks::under(Provider::Scripted, Box::new(|| false)).shipped());
    let late = Clocks::under(Provider::Segment, Box::new(|| true));
    let cut = late.draw(1).expect_err("the command's limit ends the draw");
    assert_eq!(cut.what, "limit", "under hands the limit to the draw");
    assert!(Clocks::under(Provider::Scripted, Box::new(|| true)).draw(1).is_ok());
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
        Box::new(move |stopped| {
            opened.borrow_mut().push(now.get());
            let clock = binding::segment_at(&segment, &marker, stopped)?;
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
    let scripted = Clocks::scripted();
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

    let scripted = Clocks::scripted();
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
    use super::shape::{Record, Values};
    let of = |word: &str| {
        Record::selected(word)
            .unwrap()
            .map(|record| record.values())
    };
    let (nvme, ebs, hdd) = (of("nvme"), of("ebs"), of("hdd"));
    assert!(nvme.is_some() && ebs.is_some(), "{nvme:?} {ebs:?}");
    let joined = ebs.map(|ebs| Values {
        table_depth: 48,
        write_join: 262_144,
        write_buffers: Some(96),
        ..ebs
    });
    assert_eq!(
        hdd, joined,
        "hdd holds the reads and the read buffers of ebs at a table of 48, with 96 write buffers and \
         joined writes"
    );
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
        let clocks = Clocks::scripted();
        let ran = run_over(&plan, Some(&clocks), &now, &|_| ()).ran;
        assert_eq!(cut_of(&ran), None);
        clocks.selected()
    };
    let product = Record::selected("ebs").unwrap();
    assert_eq!(selected(product.clone()), Some(true));
    let members = binding::selected("ebs").unwrap();
    for (member, other) in [("read_commands", 9), ("read_ahead", 1), ("table_depth", 17)] {
        let mut changed = members.clone();
        changed[member] = other.into();
        let record = Record::parse(changed.to_string().as_bytes()).unwrap();
        assert_eq!(selected(Some(record)), Some(false), "{member}");
    }
    assert_eq!(selected(None), Some(false), "the rig's own bounds");
}

#[test]
fn a_measure_with_no_shape_record_holds_the_shape_of_the_plan_for_each_kind() {
    for word in ["ebs", "nvme", "hdd"] {
        let (kind, planned) = crate::host::plan::planned_shape(word);
        assert_eq!(binding::shape_of(kind), planned, "{word}");
        let members = binding::selected(word).expect("a kind of the product");
        assert_eq!(members, binding::members_of(&planned), "{word}");
    }
    let (_, nvme) = crate::host::plan::planned_shape("nvme");
    let counts = (nvme.table_depth, nvme.read_ops, nvme.read_commands);
    assert_eq!(counts, (96, 72, 72));
}

#[test]
fn a_run_on_the_product_s_shape_records_the_bounds_it_ran_under_and_the_plan_s_own_as_equal_objects() {
    use super::clocked::Clocked;
    use super::owner::CellRig;
    use super::shape::Record;
    use crate::storage::volume_fixture::{TICK, facts_for};
    use crate::storage::{AttachFacts, QueueGrant};
    fn facts_of(word: &str, capacity: u64) -> Option<AttachFacts> {
        let (kind, shape) = crate::host::plan::planned_shape(word);
        let mut facts = facts_for(capacity, shape.buffer_bytes);
        facts.kind = kind;
        facts.identify.grant(QueueGrant {
            entries: 128,
            commands: 96,
            pairs: crate::storage::AttachShape::queue_pairs(kind),
        });
        Some(facts)
    }
    let compared = |word: &str, change: &dyn Fn(&mut Sim<'_>)| {
        let mut shape = plan().shape;
        shape.record = Record::selected(word).unwrap();
        let arena = shape.cell_arena(TestPlatform::heap(4096));
        let storage = shape.storage(false).unwrap();
        let mut rig = Sim::shaped(&arena, &shape);
        rig.facts = Some(match word {
            "nvme" => |capacity| facts_of("nvme", capacity),
            "hdd" => |capacity| facts_of("hdd", capacity),
            _ => |capacity| facts_of("ebs", capacity),
        });
        change(&mut rig);
        let clocks = Clocks::scripted();
        let mut clocked = Clocked::over(&mut rig, &clocks);
        let authority = clocked.authority().unwrap();
        let volume = clocked.try_attach(&storage, authority).unwrap();
        super::owner::shut(&mut clocked, volume).unwrap();
        clocks.compared().expect("both objects")
    };
    for word in ["ebs", "nvme", "hdd"] {
        let (ran, product) = compared(word, &|_| ());
        assert_eq!(ran, product, "{word}");
        let (ran, product) = compared(word, &|rig| rig.bounded = false);
        assert_ne!(ran["open_writes"], product["open_writes"], "{word}");
        let (ran, product) = compared(word, &|rig| rig.tick.submit_burst = 1);
        assert_ne!(ran["submit_burst"], product["submit_burst"], "{word}");
    }
    let (ran, product) = compared("nvme", &|rig| rig.tick = TICK);
    assert_ne!(ran, product, "the poll of the harness");
    let stated = serde_json::json!({
        "queue_pairs": 2, "table_depth": 96, "read_ops": 72, "read_commands": 72, "read_ahead": 1,
        "metadata_commands": 1, "write_commands": 23, "open_writes": 24, "write_join": 0,
        "buffer_bytes": 131_072, "read_buffers": 256, "write_buffers": 64, "maintenance_buffers": 16,
        "submit_burst": 96, "terminal_burst": 96, "validate_bytes": 1_048_576, "events": 146,
    });
    assert_eq!(product, stated);
}

#[test]
fn an_attach_holds_the_product_s_shape_only_at_its_whole_table_and_the_pairs_its_kind_s_row_asks() {
    use super::shape::Record;
    use crate::storage::QueueGrant;
    use crate::storage::device::sim::{
        Mode, SCRIPT, SimConfig, StatusForm, media, sim_attached,
    };
    use crate::storage::volume_fixture::{MEDIA, facts_for};
    let admitted = |word: &str, queue_depth: u32, pairs: Option<u32>| {
        let mut shape = plan().shape;
        shape.record = Record::selected(word).unwrap();
        let values = shape.values();
        let config = SimConfig {
            seed: 7,
            capacity: MEDIA,
            queue_depth,
            max_transfer: values.buffer_bytes,
            form: StatusForm::Kernel,
            mode: Mode::Direct,
            script: SCRIPT,
        };
        let mut facts = facts_for(MEDIA, values.buffer_bytes);
        (facts.kind, _) = crate::host::plan::planned_shape(word);
        if let Some(pairs) = pairs {
            facts.identify.grant(QueueGrant { entries: 128, commands: 96, pairs });
        }
        let (disk, _control) = sim_attached(config, media(MEDIA), facts);
        let storage = shape.storage(false).unwrap();
        let arena = shape.arena(TestPlatform::heap(4096));
        binding::shape_admitted(&storage, &arena, &disk, values.table_depth)
    };
    for (word, queue_depth, pairs, held) in [
        ("nvme", 192, Some(2), true),
        ("nvme", 96, Some(2), true),
        ("nvme", 96, Some(1), false),
        ("nvme", 96, None, false),
        ("nvme", 48, Some(2), false),
        ("ebs", 24, Some(1), true),
        ("ebs", 24, None, true),
        ("hdd", 48, None, true),
        ("hdd", 24, None, false),
    ] {
        let read = admitted(word, queue_depth, pairs);
        assert_eq!(read, Some(held), "{word}: {queue_depth} commands, {pairs:?} pairs");
    }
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

#[test]
fn a_warm_load_refused_for_its_clock_reads_segment_untrusted_behind_a_trusted_fallback()
 {
    let plan = planned(200_000);
    let now = Rc::new(Cell::new(FIRST_US));
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let clocks = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let turned = Cell::new(false);
    let turn = |_: u64| {
        let scripts = scripts.borrow();
        if !turned.get() && scripts.len() >= 2 {
            scripts[1].queue(&[Reading::untrusted(Untrusted::Disrupted)]);
            turned.set(true);
        }
    };
    let ran = run_taped(&plan, WARM_TAPE, Some(&clocks), &now, &turn).ran;
    assert_eq!(cut_of(&ran), None);
    let restarted = &ran.opens[1];
    let stated = (restarted.open, restarted.fallback);
    assert_eq!(stated, (Opened::Cold, true), "{restarted:?}");
    assert_eq!(clocks.word(), "segment-untrusted");
    assert_eq!(clocks.cause().as_deref(), Some("Disrupted"));
    let notes = clocks.notes();
    assert!(notes.iter().all(|note| note.wait_us.is_some()), "{notes:?}");

    let scripts = Rc::new(RefCell::new(Vec::new()));
    let wide = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let widened = Cell::new(false);
    let widen = |_: u64| {
        let scripts = scripts.borrow();
        if !widened.get() && scripts.len() >= 2 {
            scripts[1].trusted(TEST_EARLIEST, TEST_EARLIEST + 20_000_000);
            widened.set(true);
        }
    };
    let ran = run_taped(&plan, WARM_TAPE, Some(&wide), &now, &widen).ran;
    assert_eq!(cut_of(&ran), None);
    let restarted = &ran.opens[1];
    let stated = (restarted.open, restarted.fallback);
    assert_eq!(stated, (Opened::Cold, true), "{restarted:?}");
    assert_eq!(wide.word(), "segment-untrusted");
    let cause = wide.cause().expect("the warm load's clock reason");
    assert!(cause.starts_with("warm load "), "{cause}");
}

#[test]
fn a_warm_load_refused_for_its_saved_state_under_an_untrusted_reading_marks_no_clock_failure() {
    use super::clocked::Clocked;
    use super::owner::{Storages, clean_stop, open, stop};
    let shape = planned(200_000).shape;
    let scratch = Scratch::new();
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &shape);
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let clocks = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    clocks.draw(1).unwrap();
    let file = {
        let mut rig = Clocked::over(&mut sim, &clocks);
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        clean_stop(&mut rig, tenure, &mut || Ok(())).unwrap()
    };
    let layout = shape.layout().unwrap();
    let unit = layout.prefix_unit(file.captured.named.slot, 0).unwrap() as usize;
    sim.media.borrow_mut()[unit * crate::storage::IO_UNIT + 64] ^= 0xFF;
    clocks.draw(1).unwrap();
    let warm = scripts.borrow().len() - 2;
    scripts.borrow()[warm].queue(&[Reading::untrusted(Untrusted::Disrupted)]);
    let mut rig = Clocked::over(&mut sim, &clocks);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
    let stated = (record.open, record.fallback, record.reason_code.as_str());
    assert_eq!(stated, (Opened::Cold, true, "Damage"), "{record:?}");
    let cause = clocks.cause();
    assert_eq!(cause.as_deref(), Some("unread"), "the load was refused for its saved state");
    stop(&mut rig, tenure.unwrap()).unwrap();
}

#[test]
fn a_draw_opens_no_reader_behind_the_command_s_limit_and_hands_each_opener_the_limit() {
    let opened = Rc::new(Cell::new(0_u32));
    let asked = Rc::new(Cell::new(0_u32));
    let open: Opener = {
        let opened = opened.clone();
        Box::new(move |stopped| {
            opened.set(opened.get() + 1);
            assert!(!stopped(), "the opener reads the command's limit");
            Ok(ScriptedClock::trusted())
        })
    };
    let late: Box<dyn Fn() -> bool> = {
        let asked = asked.clone();
        Box::new(move || {
            asked.set(asked.get() + 1);
            asked.get() > 4
        })
    };
    let clocks = Clocks::over(open, stepping_ticks()).until(late);
    let cut = clocks.draw(2).expect_err("the third reader stands behind the limit");
    assert_eq!((cut.what.as_str(), opened.get()), ("limit", 2));
    let whole = Clocks::over(scripted_openers(&Rc::default()), stepping_ticks());
    assert!(whole.draw(2).is_ok());
}

#[test]
fn the_input_check_takes_the_product_s_shape_and_the_workload_s_count_where_no_record_is_named() {
    use super::inputs_tests::{admitted, given};
    use super::measure::cell_checked;
    use super::measure_tests::on_low_cpus;
    use super::shape::Record;
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap().clone();
    let made = std::fs::read_to_string(&path).unwrap();
    let checked = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let read = checked(&[]).unwrap();
    assert_eq!(read.plan.shape.record, None, "a kind the product selects no shape for");
    assert_eq!(read.clock, Provider::Segment);
    assert_eq!(checked(&[("CLOCK", "scripted")]).unwrap().clock, Provider::Scripted);
    let asked = read.plan.shape.concurrency;

    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"ebs\"");
    assert_ne!(kinded, made);
    std::fs::write(&path, &kinded).unwrap();
    let read = checked(&[]).unwrap();
    let selected = Record::selected("ebs").unwrap().expect("the product's shape");
    let paced = super::measure::paced(selected.clone(), "ebs", Provider::Segment);
    assert!(paced.share().is_some(), "the plan's share");
    assert_eq!(read.plan.shape.record.as_ref(), Some(&paced));
    let scripted = checked(&[("CLOCK", "scripted")]).unwrap();
    assert_eq!(scripted.plan.shape.record.as_ref(), Some(&selected));
    assert_eq!(read.plan.shape.concurrency, asked, "the workload's own count");
    assert!(asked < selected.values().read_ops);
    assert_eq!(read.shape, None, "no file was read");
    let asking = format!("\"concurrency\":{asked}");
    let above = selected.values().read_ops + 1;
    let more = kinded.replace(&asking, &format!("\"concurrency\":{above}"));
    assert_ne!(more, kinded);
    std::fs::write(&path, more).unwrap();
    let refused = checked(&[]).err().expect("more in flight than the shape reads");
    let named = format!("read_ops {} is below rates.concurrency {above}", above - 1);
    assert!(refused.ends_with(&named), "{refused}");
}

#[test]
fn the_fills_word_is_a_count_in_the_concurrency_s_range_that_the_plan_carries_beside_a_shape() {
    use super::inputs_tests::{admitted, given};
    use super::measure::{
        Asked, FILLS_RULE, FILLS_SHAPED, SEALED_FILLS, cell_checked, fills_named,
    };
    use super::measure_tests::on_low_cpus;
    use super::shape::Record;
    let worded = |word: Option<&'static str>| {
        move |asked: &str| (asked == "KESTRIKE_CELL_FILLS_IN_FLIGHT").then_some(word?.into())
    };
    assert_eq!(fills_named(&worded(None)), Ok(None));
    for (word, count) in [("1", 1), ("32", 32), ("1024", 1024), ("0032", 32)] {
        let asked = Ok(Some(Asked::Count(count)));
        assert_eq!(fills_named(&worded(Some(word))), asked, "{word}");
    }
    assert_eq!(fills_named(&worded(Some("plan"))), Ok(Some(Asked::Plan)));
    for word in ["", "0", "1025", "+4", "4 ", "four", "-1", "4294967297", "Plan", "plan "] {
        let refused = format!("KESTRIKE_CELL_FILLS_IN_FLIGHT: {word}: {FILLS_RULE}");
        assert_eq!(fills_named(&worded(Some(word))), Err(refused), "{word:?}");
    }
    let range = format!("1 to {}", super::inputs::CONCURRENCY_MAX);
    assert!(FILLS_RULE.ends_with(&range), "{FILLS_RULE}");

    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap().clone();
    let made = std::fs::read_to_string(&path).unwrap();
    let checked = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let refusal = |changes: &[(&str, &str)]| checked(changes).err().expect("a refusal");
    let tuning = ("CLASS", "characterization");
    let named = |count: &str, rule: &str| format!("KESTRIKE_CELL_FILLS_IN_FLIGHT: {count}: {rule}");
    let targets = scratch.path().join("targets.json");
    std::fs::write(&targets, "{}").unwrap();
    let targets = ("TARGETS", targets.to_str().unwrap());
    let sealed = refusal(&[("CLASS", "candidate"), targets, ("FILLS_IN_FLIGHT", "6")]);
    assert_eq!(sealed, named("6", SEALED_FILLS), "candidate");
    for class in ["baseline", "noise"] {
        let sealed = refusal(&[("CLASS", class), ("FILLS_IN_FLIGHT", "6")]);
        assert_eq!(sealed, named("6", SEALED_FILLS), "{class}");
    }
    assert_eq!(
        refusal(&[tuning, ("FILLS_IN_FLIGHT", "6")]),
        named("6", FILLS_SHAPED),
        "a kind the product selects no shape for, and no record"
    );
    assert_eq!(checked(&[tuning]).unwrap().plan.fills, None);

    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"ebs\"");
    assert_ne!(kinded, made);
    std::fs::write(&path, &kinded).unwrap();
    let puts = binding::puts("ebs").expect("the host's plan of ebs");
    let reads = Record::selected("ebs").unwrap().unwrap().values().read_ops;
    assert!(puts >= 2 && puts < reads, "{puts} PUTs beside {reads} read operations");
    let unset = checked(&[tuning]).unwrap();
    let slots = unset.plan.shape.concurrency;
    assert!(slots <= puts, "premise: the fixture asks {slots} in flight");
    assert_eq!((unset.plan.fills, unset.plan.storing()), (None, unset.plan.shape.clone()));
    for count in [1, puts] {
        let word = count.to_string();
        let read = checked(&[tuning, ("FILLS_IN_FLIGHT", &word)]).unwrap();
        assert_eq!(read.plan.fills, Some(count));
        assert_eq!(read.plan.shape.concurrency, slots, "the workload's own count stands");
        let apart = unset.plan.shape.record.as_ref().map(|record| record.hitting(slots));
        assert_eq!(read.plan.shape.record, apart, "the gets stand at the file's count");
        assert_eq!(read.plan.storing().values().fills, Some(count), "{count}");
    }
    let gets = binding::gets("ebs").expect("the host's plan of ebs");
    let both = [tuning, ("GETS_IN_FLIGHT", "plan"), ("FILLS_IN_FLIGHT", "plan")];
    let planned = checked(&both).unwrap().plan;
    assert_eq!((planned.shape.values().gets, planned.fills), (Some(gets), Some(puts)));
    let hits = checked(&[tuning, ("GETS_IN_FLIGHT", "1")]).unwrap().plan;
    assert_eq!(
        (hits.shape.values().gets, hits.fills),
        (Some(1), None),
        "the fills stand at the count of load and refill"
    );
    let over = (reads + 1).to_string();
    let rule = format!("a count at or below the {reads} read operations of the run's shape");
    assert_eq!(
        refusal(&[tuning, ("GETS_IN_FLIGHT", &over)]),
        format!("KESTRIKE_CELL_GETS_IN_FLIGHT: {over}: {rule}")
    );
    let sealed = refusal(&[("CLASS", "noise"), ("GETS_IN_FLIGHT", "plan")]);
    let rule = super::measure::SEALED_GETS;
    assert_eq!(sealed, format!("KESTRIKE_CELL_GETS_IN_FLIGHT: plan: {rule}"));
    let above = (puts + 1).to_string();
    let rule = format!(
        "a count at or below the {puts} PUTs that the host's plan admits for the workload's kind"
    );
    assert_eq!(refusal(&[tuning, ("FILLS_IN_FLIGHT", &above)]), named(&above, &rule));

    let asking = format!("\"concurrency\":{slots}");
    let wide = kinded.replace(&asking, &format!("\"concurrency\":{reads}"));
    assert_ne!(wide, kinded);
    std::fs::write(&path, &wide).unwrap();
    let lesser = checked(&[tuning]).unwrap().plan;
    assert_eq!((lesser.shape.concurrency, lesser.fills), (reads, Some(puts)));
    let sealed = refusal(&[("CLASS", "baseline")]);
    assert!(
        sealed.ends_with("ReceiveBuffersBelowFills"),
        "a sealed class keeps the file's count, which the plan's write buffers do not hold: {sealed}"
    );

    use super::measure::fills_of;
    assert_eq!(fills_of(None, "characterization", 72, Some(23)), Ok(Some(23)));
    assert_eq!(fills_of(None, "characterization", 23, Some(23)), Ok(None));
    assert_eq!(fills_of(None, "characterization", 72, None), Ok(None), "a named record");
    assert_eq!(fills_of(None, "characterization", 72, Some(0)), Ok(None));
    for class in ["candidate", "baseline", "noise"] {
        assert_eq!(fills_of(None, class, 72, Some(23)), Ok(None), "{class}");
    }
    assert_eq!(fills_of(Some(23), "characterization", 8, Some(23)), Ok(Some(23)));
    assert_eq!(fills_of(Some(32), "characterization", 8, None), Ok(Some(32)));
    assert!(fills_of(Some(24), "characterization", 8, Some(23)).is_err());

    let shaped = scratch.path().join("shape.json");
    let members = binding::selected("ebs").unwrap().to_string();
    std::fs::write(&shaped, &members).unwrap();
    let shape = ("SHAPE", shaped.to_str().unwrap());
    let recorded = checked(&[tuning, shape]).unwrap().plan;
    assert_eq!(recorded.fills, None, "a named record keeps the file's count");
    let rule = super::measure::PLANNED;
    assert_eq!(
        refusal(&[tuning, shape, ("FILLS_IN_FLIGHT", "plan")]),
        format!("KESTRIKE_CELL_FILLS_IN_FLIGHT: plan: {rule}"),
        "a named record attaches no plan of the host"
    );
    let sealed = checked(&[("CLASS", "baseline"), shape]).unwrap().plan;
    assert_eq!((sealed.shape.concurrency, sealed.fills), (reads, None));
    let largest = recorded.shape.largest().unwrap();
    let staged = super::ops::STAGED_LIMIT;
    assert!(1023 * largest <= staged && 1024 * largest > staged, "{largest}");
    let over = refusal(&[tuning, shape, ("FILLS_IN_FLIGHT", "1024")]);
    let rule = format!(
        "a count whose fills of {largest} bytes stage at most the owner's bound of {staged} bytes together"
    );
    assert_eq!(over, named("1024", &rule));
}

#[test]
fn a_sealed_class_under_an_untrusted_provider_is_refused_ahead_of_its_judge() {
    use super::measure::clock_held;
    for class in ["candidate", "baseline", "noise"] {
        let refused = clock_held(class, "segment-untrusted", Some("Missing")).unwrap_err();
        let stated = format!("clock segment-untrusted (Missing): a run of the class {class} ");
        assert!(refused.starts_with(&stated), "{refused}");
        let unread = clock_held(class, "segment-untrusted", None).unwrap_err();
        assert!(unread.starts_with("clock segment-untrusted (unread): "), "{unread}");
        for clock in ["segment", "scripted"] {
            assert_eq!(clock_held(class, clock, None), Ok(()), "{class} {clock}");
        }
    }
    let tuning = clock_held("characterization", "segment-untrusted", Some("Missing"));
    assert_eq!(tuning, Ok(()));
    let source = include_str!("measure.rs");
    let judged = "        let judge = || {\n            clock_held(&inputs.class, clocks.word(), \
                  clocks.cause().as_deref())?;\n            if end == End::Saturation {";
    assert_eq!(source.matches(judged).count(), 1, "the judge's first line");
}

#[test]
fn a_provider_that_fails_to_open_cuts_the_draw_and_an_undrawn_attach_is_refused() {
    use super::clocked::{Clocked, UNDRAWN};
    use super::owner::CellRig;
    let failing: Opener = Box::new(|_| Err("the segment's descriptor".to_owned()));
    let clocks = Clocks::over(failing, stepping_ticks());
    let cut = clocks.draw(1).expect_err("the opener failed");
    assert_eq!(cut.what, "clock-provider: the segment's descriptor");

    let plan = plan();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let undrawn = Clocks::over(scripted_openers(&Rc::default()), stepping_ticks());
    let mut rig = Clocked::over(&mut sim, &undrawn);
    let storage = plan.shape.storage(false).unwrap();
    let authority = rig.authority().unwrap();
    let refused = rig.try_attach(&storage, authority).err().expect("no reader was drawn");
    assert_eq!(refused.code, "clock-provider");
    assert_eq!(refused.reason.as_deref(), Some(UNDRAWN));
    assert_eq!(undrawn.selected(), None, "no attach was judged");
}

#[test]
fn a_run_cut_inside_its_first_phase_reads_segment_untrusted_and_a_refused_open_states_no_wait() {
    let mut plan = planned(200_000);
    plan.limit_us = FIRST_US + 40 * STEP_US;
    let now = Rc::new(Cell::new(FIRST_US));
    let scripts = Rc::new(RefCell::new(Vec::new()));
    let clocks = Clocks::over(scripted_openers(&scripts), stepping_ticks());
    let ran = run_taped(&plan, WARM_TAPE, Some(&clocks), &now, &|_| ()).ran;
    assert_eq!(cut_of(&ran), Some("limit"));
    assert!(ran.busy.is_empty(), "no phase closed: {:?}", ran.busy);
    assert_eq!(clocks.word(), "segment-untrusted");
    assert_eq!(clocks.cause().as_deref(), Some("unread"));

    let waited = Clocks::over(scripted_openers(&Rc::default()), stepping_ticks());
    waited.draw(1).unwrap();
    let plan = planned(200_000);
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let mut rig = super::clocked::Clocked::over(&mut sim, &waited);
    let storage = super::owner::CellRig::contracted(&rig, plan.shape.storage(false).unwrap());
    let authority = super::owner::CellRig::authority(&mut rig).unwrap();
    let volume = super::owner::CellRig::try_attach(&mut rig, &storage, authority);
    let Ok(volume) = volume else {
        panic!("the drawn reader attaches");
    };
    waited.noted(None);
    let notes = waited.notes();
    assert_eq!((notes.len(), notes[0].wait_us, notes[0].label), (1, None, None));
    crate::storage::warm_cycle::Rig::close(&mut rig, volume);
}

#[test]
fn a_draw_whose_last_opener_returned_behind_the_limit_is_cut() {
    let passed = Rc::new(Cell::new(false));
    let open: Opener = {
        let passed = passed.clone();
        Box::new(move |_| {
            passed.set(true);
            Ok(ScriptedClock::trusted())
        })
    };
    let late: Box<dyn Fn() -> bool> = {
        let passed = passed.clone();
        Box::new(move || passed.get())
    };
    let clocks = Clocks::over(open, stepping_ticks()).until(late);
    let cut = clocks.draw(1).expect_err("the limit passed inside the first opening");
    assert_eq!(cut.what, "limit");
}

#[test]
fn under_the_shipped_clock_a_measure_s_storage_takes_the_recovery_share_of_its_kind_s_plan() {
    use super::measure::paced;
    use super::owner::Shape;
    use super::shape::Record;
    let fixture = crate::storage::test_volume_with(1 << 20, 64, 4).recovery.io;
    let stored = |record: Record| {
        let shape = Shape {
            record: Some(record),
            ..super::owner_tests::shape()
        };
        let stated = shape.recovery_share().unwrap();
        let storage = shape.storage(false).unwrap_or_else(|why| panic!("{why}"));
        (stated, storage.recovery.io)
    };
    for word in ["ebs", "nvme", "hdd"] {
        let product = binding::stored_share(word).expect(word);
        assert_ne!(product, fixture, "{word}: the plan's share and the fixture's");
        assert_eq!(binding::share(word), Some(product), "{word}");
        let record = Record::selected(word).unwrap().expect(word);
        assert_eq!(record.share(), None, "{word}: a selected record");
        let shipped = paced(record.clone(), word, Provider::Segment);
        assert_eq!(stored(shipped), (product, product), "{word}: the shipped clock");
        let scripted = paced(record.clone(), word, Provider::Scripted);
        assert_eq!(stored(scripted), (fixture, fixture), "{word}: the scripted clock");
        assert_eq!(stored(record), (fixture, fixture), "{word}: no share");
    }
    assert_eq!(binding::share("made"), None);
    assert_eq!(binding::stored_share("made"), None);
    let unkinded = Record::selected("ebs").unwrap().expect("ebs");
    assert_eq!(paced(unkinded, "made", Provider::Segment).share(), None);
}

#[test]
fn a_checkpoint_over_the_simulated_device_takes_the_time_its_bytes_ask_of_the_share_and_less_under_a_share_that_never_binds()
 {
    use super::clocked::Clocked;
    use super::ops::{Class, Op, Outcome, Request};
    use super::owner::{Shape, Storages, clean_stop, open, zero};
    use super::shape::Record;
    use crate::storage::HostShare;
    const KEYS: u64 = 2000;
    const TURN_NS: u64 = 1_000_000;
    let members = r#"{"read_ops":2,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":8,"metadata_commands":1}"#;
    let record = Record::parse(members.as_bytes()).unwrap();
    let tight = HostShare {
        bytes: 32_768,
        interval: 1_000_000,
        owners: 1,
    };
    let classes = vec![Class {
        metadata: 64,
        body: 4096,
    }];
    let spent = |share: Option<HostShare>| {
        let shape = Shape {
            keys: KEYS,
            classes: classes.clone(),
            record: Some(record.clone().shared(share)),
            ..super::owner_tests::shape()
        };
        let scratch = Scratch::new();
        let dir = scratch.path();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &shape);
        zero(&mut rig, dir, &shape, &mut || Ok(())).unwrap();
        let storages = Storages::default();
        let (opened, tenure) = open(&mut rig, dir, &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{opened:?}"));
        let fill = |key| Request {
            op: Op::Fill,
            key,
            version: 1,
            class: 0,
        };
        let fills: Vec<Request> = (0..KEYS).map(fill).collect();
        let filled = (6, classes.as_slice());
        let outcomes = super::owner_tests::drive_with(&mut rig, dir, &mut tenure, filled, &fills);
        assert!(outcomes.iter().all(|outcome| *outcome == Outcome::Acked));
        let tick = Rc::new(Cell::new(FIRST_TICK_NS));
        let ticks = {
            let tick = tick.clone();
            Box::new(move || {
                tick.set(tick.get() + TURN_NS);
                Some(tick.get())
            })
        };
        let unopened: Opener = Box::new(|_| Err("this rig attaches under no provider".to_owned()));
        let clocks = Clocks::over(unopened, ticks);
        let began = tick.get();
        let mut clocked = Clocked::over(&mut rig, &clocks);
        let file = clean_stop(&mut clocked, tenure, &mut || Ok(()));
        let file = file.unwrap_or_else(|cut| panic!("{cut:?}"));
        (u64::from(file.captured.named.units), (tick.get() - began) / 1_000)
    };
    let (units, paced_us) = spent(Some(tight));
    let (same, free_us) = spent(None);
    assert_eq!(units, same, "one checkpoint under both shares");
    let bytes = units * 4096;
    assert!(bytes >= 4 * tight.bytes, "{units} units");
    let asked_us = (bytes - tight.bytes) * tight.interval / tight.bytes;
    assert!(
        paced_us >= asked_us,
        "{units} units took {paced_us} us under the share, which asks {asked_us}"
    );
    assert!(
        free_us < asked_us,
        "{units} units took {free_us} us under the fixture's share, which never binds"
    );
}
}
