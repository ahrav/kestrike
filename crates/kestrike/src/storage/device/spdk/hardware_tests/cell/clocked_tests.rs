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
        Record::selected(word, None)
            .unwrap()
            .map(|record| record.values())
    };
    let (nvme, ebs, hdd) = (of("nvme"), of("ebs"), of("hdd"));
    assert!(nvme.is_some() && ebs.is_some(), "{nvme:?} {ebs:?}");
    let joined = ebs.map(|ebs| Values {
        table_depth: 48,
        best_fit: false,
        hold_full: false,
        write_buffers: Some(96),
        kept_tails: false,
        shared_tails: true,
        kept_bytes: crate::storage::KeptBytes::NONE,
        ..ebs
    });
    assert_eq!(
        hdd, joined,
        "hdd holds the reads, the read buffers and the join of ebs at a table of 48, with 96 write buffers, \
         the order by place, the hold at two standing commands and the tables of shared pages"
    );
    assert_ne!(nvme, ebs);
    assert_eq!(of("made"), None);
    for word in ["nvme", "ebs", "hdd"] {
        let members = binding::selected(word, None).unwrap().expect(word);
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
    let product = Record::selected("ebs", None).unwrap();
    assert_eq!(selected(product.clone()), Some(true));
    let members = binding::selected("ebs", None).unwrap().unwrap();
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
        assert_eq!(binding::shape_of(kind, None), Ok(planned), "{word}");
        let members = binding::selected(word, None).unwrap();
        let members = members.expect("a kind of the product");
        assert_eq!(members, binding::members_of(&planned), "{word}");
    }
    let (_, nvme) = crate::host::plan::planned_shape("nvme");
    let counts = (nvme.table_depth, nvme.read_ops, nvme.read_commands);
    assert_eq!(counts, (192, 168, 168));
}

#[test]
fn a_measure_with_no_shape_record_keeps_the_tails_the_plan_keeps_for_its_kind() {
    use super::shape::Record;
    for (word, keeps) in [("nvme", true), ("ebs", true), ("hdd", false)] {
        let mut shape = plan().shape;
        shape.record = Record::selected(word, None).unwrap();
        let (_, storage, _) = shape.plan(false).unwrap();
        let volume = storage.volume();
        let places = if keeps { volume.slot_count } else { 0 };
        assert_eq!(
            (volume.kept_tails, volume.slot_count > 0),
            (places, true),
            "{word}: a place for each slot of a kind whose plan keeps tails"
        );
        let stated = shape.record.as_ref().map(|record| record.values().kept_tails);
        assert_eq!(stated, Some(keeps), "{word}");
    }
    let mut shape = plan().shape;
    let members = binding::selected("nvme", None).unwrap().expect("nvme");
    shape.record = Some(Record::parse(members.to_string().as_bytes()).unwrap());
    let kept = |shape: &super::owner::Shape| shape.plan(false).unwrap().1.volume().kept_tails;
    assert_eq!(kept(&shape), 0, "a shape record's file names no kept tails");
    shape.record = None;
    assert_eq!(kept(&shape), 0, "the rig's own bounds");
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
            part: shape.buffer_bytes,
        });
        Some(facts)
    }
    let compared = |word: &str, change: &dyn Fn(&mut Sim<'_>)| {
        let mut shape = plan().shape;
        shape.record = Record::selected(word, None).unwrap();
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
        "queue_pairs": 2, "table_depth": 192, "read_ops": 168, "read_commands": 168, "read_ahead": 1,
        "metadata_commands": 1, "write_commands": 23, "open_writes": 24, "write_join": 131_072,
        "buffer_bytes": 131_072, "read_buffers": 288, "write_buffers": 64, "maintenance_buffers": 16,
        "submit_burst": 192, "terminal_burst": 192, "validate_bytes": 1_048_576, "events": 338,
    });
    assert_eq!(product, stated);
}

/// The grant a case makes itself: the plan's grant of `ebs` with the rates of a volume provisioned for 256,000 operations and 4,000 MiB a second, beside reservation limits whose Report deadline is `report_us`.
fn rated_ebs(report_us: u64) -> binding::Rated {
    use crate::storage::{HostGrant, ReservationLimits};
    let (kind, _) = crate::host::plan::planned_shape("ebs");
    let host = HostGrant {
        operations: Some(256_000),
        bytes: Some(4_194_304_000),
        ..HostGrant::planned(kind)
    };
    let limits = ReservationLimits::new(2, 2, report_us, report_us).unwrap();
    binding::Rated { host, limits }
}

/// The words of an admitted run over a workload of the kind `ebs`, with the two rates of a volume provisioned for 256,000 operations and 4,000 MiB a second.
fn rated_words(scratch: &Scratch) -> std::collections::HashMap<String, String> {
    use super::inputs_tests::{admitted, given};
    let whole = admitted(scratch);
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap().clone();
    let made = std::fs::read_to_string(&path).unwrap();
    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"ebs\"");
    assert_ne!(kinded, made);
    std::fs::write(&path, kinded).unwrap();
    let both = [("VOLUME_IOPS", "256000"), ("VOLUME_BYTES_PER_SEC", "4194304000")];
    given(&whole, &both)
}

/// The run of the product's shape for `ebs` under `rated`, or of `record` where one is given, judged under `judged`: what the run's record states as `shape_selected`, and its two objects `shape_run` and `shape_product`.
fn rated_run(
    record: Option<super::shape::Record>,
    judged: Option<binding::Rated>,
) -> (Option<bool>, Option<(serde_json::Value, serde_json::Value)>) {
    let mut plan = plan();
    plan.shape.record = record;
    let clocks = Clocks::scripted().rated(judged);
    let now = Rc::new(Cell::new(FIRST_US));
    let ran = run_over(&plan, Some(&clocks), &now, &|_| ()).ran;
    assert_eq!(cut_of(&ran), None);
    (clocks.selected(), clocks.compared())
}

/// At 16,000 commands/s, the 495,000 µs Report budget allows 7,920 commands, but the driver caps `table_depth` at 192. The 64 MiB read pool supports 128 concurrent GETs at 524,288 bytes per GET.
#[test]
fn rates_of_256_000_operations_and_4_194_304_000_bytes_run_a_table_of_192_with_128_reads_that_the_product_selects()
 {
    use super::shape::Record;
    let rated = rated_ebs(1_000_000);
    let record = Record::selected("ebs", Some(&rated)).unwrap();
    let values = record.as_ref().expect("the product's shape").values();
    let table = (values.table_depth, values.read_commands, values.read_ops);
    assert_eq!(table, (192, 128, 128));
    let read = (values.read_ahead, values.read_buffers, values.read_buffer_bytes);
    assert_eq!(read, (7, Some(1_024), Some(65_536)));
    assert_eq!(values.write_buffers, Some(109));
    let unrated = Record::selected("ebs", None).unwrap().unwrap().values();
    assert_eq!(unrated.table_depth, 16, "premise: the table of no rate");

    let (selected, compared) = rated_run(record.clone(), Some(rated));
    assert_eq!(selected, Some(true));
    let (ran, product) = compared.expect("both objects");
    assert_eq!(ran, product);
    let members = ["table_depth", "read_commands", "read_ops", "submit_burst"];
    let stated: Vec<_> = members.iter().map(|member| &product[*member]).collect();
    assert_eq!(stated, [192, 128, 128, 192]);
    assert_eq!(ran["open_writes"], 64, "32 PUTs of four commands each ask 128, and the 63 write slots and the metadata slot are 64");

    let (selected, compared) = rated_run(record, None);
    assert_eq!(selected, Some(false), "judged with no rate");
    let (ran, product) = compared.expect("both objects");
    assert_eq!((&ran["table_depth"], &product["table_depth"]), (&192.into(), &16.into()));
}

/// The same rates beside a shape record of the table of 16 read `shape_selected` false: the product selects the table of 192 for that volume. A check that derives without the rates reads true.
#[test]
fn the_same_rates_beside_a_shape_record_of_the_table_of_16_read_shape_selected_false() {
    use super::shape::Record;
    let of_16 = Record::selected("ebs", None).unwrap();
    assert_eq!(of_16.as_ref().map(|record| record.values().table_depth), Some(16));
    let (selected, _) = rated_run(of_16.clone(), Some(rated_ebs(1_000_000)));
    assert_eq!(selected, Some(false));
    let (selected, _) = rated_run(of_16, None);
    assert_eq!(selected, Some(true), "premise: with no rate the table of 16 is the product's");
}

/// A record that a file names keeps the harness's poll and buffers and no bound on its open writes, at stated rates as with none: the run is judged under the rated plan and reads `shape_selected` false, and the bound its record states is the one an attach leaves, the largest count. A run that took the rated plan's bound wherever a rate is stated would state that plan's count.
#[test]
fn a_named_shape_record_at_stated_rates_keeps_its_own_bounds_and_reads_shape_selected_false() {
    use super::shape::Record;
    let members = binding::selected("ebs", None).unwrap().expect("the product's shape");
    let named = Record::parse(members.to_string().as_bytes()).unwrap();
    let unbounded = serde_json::json!(u32::MAX);
    for judged in [Some(rated_ebs(1_000_000)), None] {
        let (selected, compared) = rated_run(Some(named.clone()), judged);
        let (ran, product) = compared.expect("both objects");
        assert_eq!(ran["open_writes"], unbounded, "{judged:?}");
        assert_ne!(product["open_writes"], unbounded, "{judged:?}");
        assert_eq!(selected.is_some_and(|selected| selected), judged.is_none(), "{judged:?}");
    }
}

/// Under a Report deadline of 10 us the same rates end 0 commands in half the deadline less a Report's own service, under the 16 of the kind's table, and the selection the input check makes is refused in the plan's words with both numbers. A check that leaves the Report's share out derives the table of 192.
#[test]
fn the_same_rates_under_a_report_deadline_of_10_us_are_refused_with_the_bound_0_and_the_table_of_16()
 {
    use super::measure::{Granted, checked_over};
    use super::measure_tests::on_low_cpus;
    use super::shape::{Arena, Record};
    let late = rated_ebs(10);
    let words = "the rate stated of the volume ends 0 commands in half the Report deadline of 10 \
                 microseconds less the 5000 of a Report's own service, under the 16 commands of the \
                 kind's table";
    for refused in [
        Record::selected("ebs", Some(&late)).map(drop),
        binding::selected("ebs", Some(&late)).map(drop),
        binding::tick("ebs", Some(&late)).map(drop),
        binding::buffers("ebs", Some(&late)).map(drop),
    ] {
        let refused = refused.expect_err("a table no Report returns behind");
        assert!(refused.contains(words), "{refused}");
        assert!(refused.contains("volume_iops, volume_bytes_per_sec, report_deadline_us"), "{refused}");
    }
    let scratch = Scratch::new();
    let stated = rated_words(&scratch);
    let var = |name: &str| stated.get(name).cloned().map(Into::into);
    let under_10_us: Granted = |kind, rates, _| {
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        binding::granted_by(kind, rates, limits, crate::host::plan::Plan::of)
    };
    let checked = on_low_cpus(|| checked_over(&var, Arena::Cell, binding::patch_sets(), under_10_us));
    let refused = checked.err().expect("the input check refuses the table");
    assert!(refused.contains(words), "{refused}");
    assert!(!scratch.path().join("state").exists());
    let in_time = rated_ebs(34_000);
    let table = |rated| Record::selected("ebs", Some(rated)).unwrap().unwrap().values().table_depth;
    assert_eq!(table(&in_time), 192, "192 commands in the 12,000 us half of 34,000 us leaves");
    assert_eq!(table(&rated_ebs(33_999)), 191, "one command fewer under 33,999 us");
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
        shape.record = Record::selected(word, None).unwrap();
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
            facts.identify.grant(QueueGrant { entries: 128, commands: 96, pairs, part: 131_072 });
        }
        let (disk, _control) = sim_attached(config, media(MEDIA), facts);
        let storage = shape.storage(false).unwrap();
        let arena = shape.arena(TestPlatform::heap(4096));
        binding::shape_admitted(&storage, &arena, &disk, values.table_depth, None)
    };
    for (word, queue_depth, pairs, held) in [
        ("nvme", 192, Some(2), true),
        ("nvme", 96, Some(2), false),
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

/// A stated rate takes the answer of an owner's start on the kind. Where the start refuses the rate, the cell refuses it in the start's words behind the two variables' names, and the input check does so ahead of the state directory; where the start plans it, the cell holds the plan's grant of the two rates. A kind the product plans no start for takes no rate, and a run that states none holds no grant. A cell that asked the shape's rule alone would take a rate that no owner of the build starts from.
#[test]
fn a_stated_rate_takes_the_answer_of_an_owner_s_start_ahead_of_the_state_directory_and_none_is_no_rate()
 {
    use super::inputs_tests::{admitted, given};
    use super::measure::cell_checked;
    use super::measure_tests::on_low_cpus;
    let names = "KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC";
    let rates = (256_000, 4_194_304_000);
    let limits = binding::bounded_limits();
    let start = |word: &str| {
        let refusal = crate::host::plan::start_refusal(word, rates);
        refusal.map(|refusal| format!("{names}: {refusal}"))
    };
    for word in ["ebs", "nvme", "hdd"] {
        let granted = binding::granted(word, Some(rates), limits);
        assert_eq!(granted.as_ref().err(), start(word).as_ref(), "{word}");
        let stated = (granted.ok().flatten()).map(|rated| (rated.host.operations, rated.host.bytes));
        let planned = (Some(rates.0), Some(rates.1));
        assert!(stated.is_none_or(|stated| stated == planned), "{word}: {stated:?}");
    }
    let unplanned = format!("{names}: the product plans no start for the kind made");
    assert_eq!(binding::granted("made", Some(rates), limits), Err(unplanned.clone()));
    assert_eq!(binding::granted("ebs", None, limits), Ok(None), "no rate is assumed");
    assert_eq!(binding::granted("made", None, limits), Ok(None));

    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    let path = whole.get("KESTRIKE_CELL_WORKLOAD").unwrap().clone();
    let checked = |changes: &[(&str, &str)]| {
        let changed = given(&whole, changes);
        on_low_cpus(|| cell_checked(&|name| changed.get(name).cloned().map(Into::into)))
    };
    let both = [("VOLUME_IOPS", "256000"), ("VOLUME_BYTES_PER_SEC", "4194304000")];
    assert_eq!(checked(&both).err(), Some(unplanned), "the workload's kind is made");
    let made = std::fs::read_to_string(&path).unwrap();
    let kinded = made.replace("\"kind\":\"made\"", "\"kind\":\"ebs\"");
    assert_ne!(kinded, made);
    std::fs::write(&path, &kinded).unwrap();
    let read = checked(&both);
    assert_eq!(read.as_ref().err(), start("ebs").as_ref());
    assert!(read.is_ok_and(|read| read.rated.is_some()) || start("ebs").is_some());
    let unset = checked(&[]).unwrap();
    assert_eq!((unset.rated, unset.inputs.volume_rates), (None, None));
    assert!(!scratch.path().join("state").exists());
}

#[test]
fn the_two_words_reach_an_attach_of_192_commands_and_128_reads_through_the_input_check() {
    use super::clocked::Clocked;
    use super::inputs_tests::given;
    use super::measure::{Granted, checked_over};
    use super::measure_tests::on_low_cpus;
    use super::owner::CellRig;
    use super::shape::Arena;
    use crate::storage::volume_fixture::facts_for;
    use crate::storage::{AttachFacts, AttachShape, QueueGrant, ReportShare};
    let scratch = Scratch::new();
    let stated = rated_words(&scratch);
    let var = |name: &str| stated.get(name).cloned().map(Into::into);
    let planning: Granted = |kind, rates, limits| {
        binding::granted_by(kind, rates, limits, crate::host::plan::Plan::of)
    };
    let sets = binding::patch_sets();
    let read = on_low_cpus(|| checked_over(&var, Arena::Cell, sets, planning));
    let read = read.unwrap_or_else(|refused| panic!("{refused}"));
    assert!(!scratch.path().join("state").exists());
    let rated = read.rated.expect("the plan's grant");
    let rates = (rated.host.operations, rated.host.bytes);
    assert_eq!(rates, (Some(256_000), Some(4_194_304_000)));
    let report = ReportShare::of(rated.limits);
    assert_eq!((report.commands, report.deadline_us), (2, 1_000_000), "the bounded draw's");
    let unrated = binding::puts("ebs", None).unwrap().expect("the plan of no rate");
    assert_eq!(binding::puts("ebs", Some(&rated)), Ok(Some(32)), "the rule's most PUTs");
    assert!(unrated < 32, "premise: {unrated} PUTs with no rate");
    let filling = |count: u32| {
        let word = count.to_string();
        let tuned = given(&stated, &[("CLASS", "characterization"), ("FILLS_IN_FLIGHT", &word)]);
        let var = |name: &str| tuned.get(name).cloned().map(Into::into);
        on_low_cpus(|| checked_over(&var, Arena::Cell, sets, planning)).map(|read| read.plan.fills)
    };
    assert_eq!(filling(unrated + 1), Ok(Some(unrated + 1)), "a count inside the rated plan's PUTs");
    assert_eq!(filling(32), Ok(Some(32)), "the rated plan's last PUT");
    let named = "KESTRIKE_CELL_FILLS_IN_FLIGHT: 33: a count at or below the 32 PUTs that the host's \
                 plan admits for the workload's kind";
    assert_eq!(filling(33), Err(named.to_owned()), "the 33rd fill of the rated run");
    assert!(!scratch.path().join("state").exists());

    fn granting(capacity: u64) -> Option<AttachFacts> {
        let (kind, _) = crate::host::plan::planned_shape("ebs");
        let mut facts = facts_for(capacity, 262_144);
        facts.kind = kind;
        let pairs = AttachShape::queue_pairs(kind);
        facts.identify.grant(QueueGrant { entries: 256, commands: 192, pairs, part: 262_144 });
        Some(facts)
    }
    let shape = read.plan.shape;
    let arena = shape.cell_arena(TestPlatform::heap(4096));
    let storage = shape.storage(false).unwrap();
    let mut rig = Sim::shaped(&arena, &shape);
    rig.facts = Some(granting);
    let clocks = Clocks::scripted().rated(Some(rated));
    let mut clocked = Clocked::over(&mut rig, &clocks);
    let authority = clocked.authority().unwrap();
    let volume = clocked.try_attach(&storage, authority).unwrap();
    super::owner::shut(&mut clocked, volume).unwrap();
    assert_eq!(clocks.selected(), Some(true));
    let (ran, product) = clocks.compared().expect("both objects");
    assert_eq!(ran, product);
    let members = ["table_depth", "read_commands", "read_ops"];
    let stated: Vec<_> = members.iter().map(|member| &ran[*member]).collect();
    assert_eq!(stated, [192, 128, 128]);
    assert_eq!(ran["write_commands"], 63, "the simulated device holds no reservation command back");

    // The same shape over a driver that holds two reservation commands back under the bounded draw's limits, as a live owner's driver does.
    use crate::storage::device::sim::{SimConfig, sim_attached};
    use crate::storage::volume_fixture::config_for;
    use crate::storage::{Disk, EngineBudget, PoolKind, Refusal, ServingAuthority, Volume, gate_fixture};
    let capacity = rig.media.borrow().len() as u64;
    let config = SimConfig {
        capacity,
        max_transfer: arena.config().pool(PoolKind::ReceiveWrite).buffer_len,
        queue_depth: 192,
        ..config_for(7)
    };
    let facts = granting(capacity).expect("the driver's grant");
    let (disk, control) = sim_attached(config, Rc::clone(&rig.media), facts);
    let disk = gate_fixture::reserving(disk).0.with_limits(rated.limits);
    let roomy = super::owner::Shape { keys: 128, ..shape };
    let storage = roomy.storage(false).unwrap();
    assert_eq!(disk.reservation_limits(), Some(rated.limits));
    let held = binding::shape_admitted(&storage, &arena, &disk, 192, Some(&rated));
    assert_eq!(held, Some(true), "the product's shape over the reserving driver");
    let session = crate::storage::recovery::session_at(1, 1);
    let authority = ServingAuthority::fixture_limits_under(rated.limits, session);
    let planner = rig.planner();
    let clock = ScriptedClock::trusted();
    let mut budget = EngineBudget::new(planner.budget);
    let attempt = std::sync::atomic::AtomicU64::new(1 << 2);
    let attached = Volume::attach(&storage, &arena, disk, clock, authority, 192, planner.tick, &mut budget);
    let mut volume = attached.map_err(|(error, _)| error).expect("the attach over the reserving driver");
    binding::bounded(&mut volume, None);
    binding::rebounded(&mut volume, &rated);
    let (ran, product) = binding::compared(&mut volume, Some(&rated)).expect("both objects");
    assert_eq!(ran, product);
    let members = ["table_depth", "read_commands", "metadata_commands", "write_commands"];
    let stated: Vec<_> = members.iter().map(|member| &ran[*member]).collect();
    assert_eq!(stated, [192, 128, 1, 61], "192 less one metadata, two reservation and 128 read commands");

    // The bound on open writes admits 62 commands, the write share and the metadata slot, and refuses the 63rd with 130 slots free.
    let turn = |volume: &mut Volume<'_, '_, _, _>| gate_fixture::ticks(volume, &control, 1);
    crate::storage::volume_fixture::open_stepping(&mut volume, |turns| turns < 4096, turn);
    assert_eq!((&ran["open_writes"], volume.write_room()), (&62.into(), 62));
    let serial = crate::storage::fill::FillSerial::new(1).unwrap();
    let body = (0..262_144_usize).find(|&body| storage.record.layout(0, body as u32).record_units() == 1);
    let body = body.expect("a body of one unit");
    let mut reserved = Vec::new();
    let mut open = Vec::new();
    for write in 0..63 {
        let mut work = crate::storage::WorkBudget::new(1 << 20);
        let reservation = storage.reserve(Some(0), Some(body), &mut work).expect("an extent");
        let locator = reservation.locator();
        let set = volume.begin_fill(reservation.id(), locator, locator.len_units(), &attempt, serial);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("a free write buffer");
        let written = volume.write_at(set.expect("a set"), buffer, 0).map_err(|(_, refusal)| refusal);
        open.push((written, volume.write_room()));
        reserved.push(reservation);
        if write < 62 {
            let apart = storage.reserve(Some(0), Some(body), &mut work).expect("an extent");
            reserved.push(apart);
        }
    }
    let admitted: Vec<_> = (0..62).rev().map(|room| (Ok(()), room)).collect();
    assert_eq!(open[..62], admitted[..], "62 open writes");
    assert_eq!(open[62], (Err(Refusal::TableFull { abandoned: 0 }), 0), "write 63");
    volume.flush_writes();
    assert_eq!(volume.table_report().free_slots, 130, "the bound refuses, with the table's slots free");
}

/// A device whose driver grants 96 commands to a run whose rated table asks 192 is refused at both places the usage text names: the run's first zeroing cuts it as `table DepthExceedsDevice` with no open entry, and an open's attach is refused with the variant `Table`. A cell that lowered its table to the grant, as a shipped owner does, would run to its end.
#[test]
fn a_grant_of_96_commands_under_the_rated_table_of_192_is_refused_at_the_first_zeroing_and_at_an_open() {
    use super::clocked::Clocked;
    use super::owner::CellRig;
    use super::shape::Record;
    let rated = rated_ebs(1_000_000);
    let mut plan = plan();
    plan.shape.record = Record::selected("ebs", Some(&rated)).unwrap();
    let (scratch, tape) = (Scratch::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    assert_eq!(rig.planner().table_depth, 192, "premise: the rated table");
    rig.grant = Some(96);
    let now = Cell::new(FIRST_US);
    let clock = || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    };
    let clocks = Clocks::scripted().rated(Some(rated));
    let taken = (None, End::Refill, Some(&clocks));
    let ran = gated_pooled(&mut rig, scratch.path(), &plan, &tape, clock, None, taken);
    let cut = "table DepthExceedsDevice { depth: 192, queue_depth: 96 }";
    assert_eq!(cut_of(&ran), Some(cut), "the first zeroing");
    assert!(ran.opens.is_empty(), "no open entry: {:?}", ran.opens.len());
    assert_eq!(clocks.selected(), None, "no attach was judged");

    let storage = plan.shape.storage(false).unwrap();
    let mut clocked = Clocked::over(&mut rig, &clocks);
    let authority = clocked.authority().unwrap();
    let refused = clocked.try_attach(&storage, authority).err().expect("an open's attach is refused");
    assert_eq!(refused.code, "Table");
    rig.grant = Some(192);
    let ran = gated_pooled(&mut rig, scratch.path(), &plan, &tape, clock, None, taken);
    assert_eq!(cut_of(&ran), None, "premise: a grant of the whole table runs");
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
    let selected = Record::selected("ebs", None).unwrap();
    let selected = selected.expect("the product's shape");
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
    let puts = binding::puts("ebs", None).unwrap().expect("the host's plan of ebs");
    let reads = Record::selected("ebs", None).unwrap().unwrap().values().read_ops;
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
    let gets = binding::gets("ebs", None).unwrap().expect("the host's plan of ebs");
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
    let sealed = checked(&[("CLASS", "baseline")]).unwrap().plan;
    assert_eq!(
        (sealed.fills, sealed.shape.values().write_buffers),
        (None, Some(reads + 1)),
        "a sealed class keeps the file's count, and the record of no rate holds a receive buffer for each of those fills and one more"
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
    let members = binding::selected("ebs", None).unwrap().unwrap().to_string();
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

/// `candidate`, `baseline`, and `noise` require a trusted clock reading before the load; `characterization` skips that check. After a trusted pre-load reading, a `candidate` run completes with status `segment-untrusted` and cause `Missing` when its segment readers report `Missing`.
#[test]
fn a_sealed_class_ends_on_an_untrusted_reading_ahead_of_the_load_and_characterization_runs_on() {
    use super::measure::clock_ahead;
    let files = Scratch::new();
    let (segment, marker) = (files.path().join("shm0"), files.path().join("vmclock0"));
    let opened = Rc::new(Cell::new(0u32));
    let absent = |first_trusted: bool| -> Opener {
        let (opened, segment, marker) = (opened.clone(), segment.clone(), marker.clone());
        let own = Cell::new(0u32);
        Box::new(move |stopped| {
            opened.set(opened.get() + 1);
            own.set(own.get() + 1);
            if first_trusted && own.get() == 1 {
                return Ok(ScriptedClock::trusted());
            }
            let clock = binding::segment_at(&segment, &marker, stopped)?;
            Ok(Box::new(clock) as Box<dyn PhysicalClock>)
        })
    };
    for class in ["candidate", "baseline", "noise"] {
        let clocks = Clocks::over(absent(false), stepping_ticks());
        let refused = clock_ahead(class, &clocks).unwrap_err();
        let named = "KESTRIKE_CELL_CLOCK: segment: a provider whose reading ahead of the load is trusted, ";
        assert!(refused.starts_with(named), "{refused}");
        assert!(refused.contains(&format!("a run of the class {class} ")), "{refused}");
        assert!(refused.ends_with(": the reader gave Missing"), "{refused}");
    }
    assert_eq!(opened.get(), 3, "each call opens one reader");
    let unopened: Opener = Box::new(|_| Err("the segment's descriptor".to_owned()));
    let refused = clock_ahead("noise", &Clocks::over(unopened, stepping_ticks())).unwrap_err();
    assert!(refused.ends_with(": the reader gave the segment's descriptor"), "{refused}");

    let tuning = Clocks::over(absent(false), stepping_ticks());
    assert_eq!(clock_ahead("characterization", &tuning), Ok(()));
    assert_eq!(opened.get(), 3, "the class characterization takes no reading ahead");
    assert_eq!(clock_ahead("candidate", &Clocks::scripted()), Ok(()), "the scripted clock");

    let clocks = Clocks::over(absent(true), stepping_ticks());
    assert_eq!(clock_ahead("candidate", &clocks), Ok(()), "a trusted reading ahead");
    let now = Rc::new(Cell::new(FIRST_US));
    let Run { ran, .. } = run_taped(&planned(200_000), WARM_TAPE, Some(&clocks), &now, &|_| ());
    let later = (cut_of(&ran), clocks.word(), clocks.cause());
    assert_eq!(later, (None, "segment-untrusted", Some("Missing".to_owned())));

    let source = include_str!("measure.rs");
    let ahead = "    let manifest = Manifest::read(&inputs.wc_manifest, 0);\n    if let Err(reason) = clock_ahead(&inputs.class, &clocks) {\n        return usage(&reason);\n    }\n    if let Err(reason) = settled(&inputs.state, 0) {";
    assert_eq!(source.matches(ahead).count(), 1, "the reading stands ahead of the command's first read of its state directory, its lock and its bind");
    assert_eq!(source.matches("clock_ahead(").count(), 2, "one call beside the function");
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
        let record = Record::selected(word, None).unwrap().expect(word);
        assert_eq!(record.share(), None, "{word}: a selected record");
        let shipped = paced(record.clone(), word, Provider::Segment);
        assert_eq!(stored(shipped), (product, product), "{word}: the shipped clock");
        let scripted = paced(record.clone(), word, Provider::Scripted);
        assert_eq!(stored(scripted), (fixture, fixture), "{word}: the scripted clock");
        assert_eq!(stored(record), (fixture, fixture), "{word}: no share");
    }
    assert_eq!(binding::share("made"), None);
    assert_eq!(binding::stored_share("made"), None);
    let unkinded = Record::selected("ebs", None).unwrap().expect("ebs");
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

/// A cell that lays every kind's payload in the fixture's one part reads 1 for `nvme` here.
#[test]
fn a_run_under_the_plan_s_shape_lays_its_payload_in_the_parts_of_its_kind() {
    use super::shape::Record;
    for (word, parts) in [("nvme", 8), ("ebs", 1), ("hdd", 1)] {
        let mut shape = plan().shape;
        shape.record = Record::selected(word, None).unwrap();
        assert!(shape.record.is_some(), "premise: the host plans {word}");
        let (_, config, _) = shape.plan(false).unwrap();
        assert_eq!(config.volume().payload_parts, parts, "{word}");
    }
    let (_, config, _) = plan().shape.plan(false).unwrap();
    assert_eq!(config.volume().payload_parts, 1, "no shape record");
}
