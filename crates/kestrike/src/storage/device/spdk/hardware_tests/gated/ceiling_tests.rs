//! The word of the capture ceiling: what it admits, what the start's record states under it, and its refusals.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;

use super::super::cell::binding::{Binder, Host};
use super::super::cell::commands::{Owner, own_euid};
use super::super::cell::exercise::USAGE;
use super::super::cell::owner::Opened;
use super::commands::{Cased, ceiling, owner_under, start_under};
use super::commands_tests::Lingering;
use super::commands_tests::custody::{Cycle, Log};
use super::hold::Armed;
use super::instant_tests::heard;
use super::instants::Given;
use super::owner_tests::{Doubled, Run, record, rig, shape, tenured_by};
use crate::bind::authority_tests::owner_setup;
use crate::storage::owner_fixture::TestPlatform;

/// The variables of a command: the ceiling's word, and the point of a kill.
fn worded(
    word: Option<&'static str>,
    point: Option<&'static str>,
) -> impl Fn(&str) -> Option<OsString> {
    move |name| {
        let set = match name {
            "KESTRIKE_CELL_CEILING" => word,
            "KESTRIKE_CELL_POINT" => point,
            _ => None,
        };
        set.map(OsString::from)
    }
}

fn read(word: Option<&'static str>, point: Option<&'static str>) -> Result<Given, String> {
    let var = worded(word, point);
    Given::read(&var)?.recording(&var)
}

/// Each start reads the word for its own tenure: with the word unset its record states the ceiling of 1 ms that a
/// gated tenure has with no word, and under `plan` the 60 seconds of the plan's documentation.
///
/// A restart under `plan` that opens warm behind a served tenure waits for no such ceiling before it listens. Its
/// journal opens behind the 64 blocks its predecessor reserved, which shortens the journal's bound past the margin,
/// so the duties start its first pass at its open. The turn clock advances by 1 ms at each reading, and the first
/// Publish stands under one second of it.
#[test]
fn the_word_unset_leaves_the_start_record_s_ceiling_as_it_was_and_a_restart_under_plan_listens_at_once()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let turns = Cell::new(1_000_000_u64);
    let ticks = || {
        turns.set(turns.get() + 1_000_000);
        Some(turns.get())
    };
    let mut start = |ordinal: u64, word: Option<&'static str>| {
        let begun = turns.get() / 1_000;
        let given = read(word, None).unwrap();
        let run = Run {
            ceiling_ns: ceiling(Armed::Nothing, given.ceiling_ns, 160),
            ticks_ns: &ticks,
            ..Run::of(ordinal)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        assert_ne!(tenured.open, Opened::Refused, "{tenured:?}");
        let start = record(&setup, &format!("cell-gated.{ordinal}"));
        let published = start["first_publish"]["turn_us"].as_u64().unwrap();
        (start["ceiling_ns"].clone(), published - begun)
    };
    assert_eq!(start(1, None).0, 1_000_000);
    let (planned, waited_us) = start(2, Some("plan"));
    assert_eq!(planned, 60_000_000_000_u64);
    assert!(waited_us < 1_000_000, "{waited_us} us behind its start");
}

/// A start hands its owner's unit the word only where its own words set it, and the unit unsets the name otherwise.
#[test]
fn the_word_plan_reaches_the_unit_of_its_own_start_alone() {
    let cycle = Cycle::new();
    let passed = |word| {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let owner = Cased(binder, read(word, None).unwrap());
        let unset = owner.read_names();
        assert!(unset.contains(&"KESTRIKE_CELL_CEILING".to_owned()));
        owner.passed()
    };
    let set = ("KESTRIKE_CELL_CEILING".to_owned(), "plan".to_owned());
    assert_eq!((passed(None), passed(Some("plan"))), (vec![], vec![set]));
}

/// The start and the owner each end with 2 ahead of a launch and of a custody step, and each tells the word's one
/// refusal with the usage text: for a value other than `plan`, an empty one included, and for `plan` beside either
/// point at a checkpoint's write. Beside every other point the word is admitted.
#[test]
fn another_word_and_the_word_beside_a_checkpoint_s_point_refuse_the_start_with_the_usage_text() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::ceiling_tests::another_word_and_the_word_beside_a_checkpoint_s_point_refuse_the_start_with_the_usage_text",
        std::time::Duration::from_secs(120),
        || {
            let cycle = Cycle::new();
            let host = Host::system();
            let caller = (own_euid(), (0, &host));
            let records = cycle.records(&cycle.host.0);
            let unknown = "KESTRIKE_CELL_CEILING: it admits plan";
            let beside = |point: &str| {
                format!(
                    "KESTRIKE_CELL_CEILING: it admits no word beside {point} of KESTRIKE_CELL_POINT"
                )
            };
            let rows = [
                (Some(""), None, unknown.to_owned()),
                (Some("Plan"), None, unknown.to_owned()),
                (Some("60000000000"), None, unknown.to_owned()),
                (
                    Some("60000000000"),
                    Some("checkpoint-write"),
                    unknown.to_owned(),
                ),
                (
                    Some("plan"),
                    Some("checkpoint-write"),
                    beside("checkpoint-write"),
                ),
                (
                    Some("plan"),
                    Some("checkpoint-landed"),
                    beside("checkpoint-landed"),
                ),
            ];
            for (word, point, why) in rows {
                let given = worded(word, point);
                let launched = Cell::new(0);
                let units = |_: &_| -> Lingering { panic!("a refused word makes no units") };
                let (started, told) = heard(|| {
                    start_under(&given, caller, units, |_, _, _, _, _, _| {
                        launched.set(launched.get() + 1);
                        7
                    })
                });
                let refusal = format!("cell: {why}\n{USAGE}\ncell: refused with 2: {why}\n");
                assert_eq!(
                    (started, launched.get()),
                    (Some(2), 0),
                    "{word:?} {point:?}"
                );
                assert_eq!(told, refusal, "the start: {word:?} {point:?}");
                let log: Log = RefCell::default().into();
                let (owned, told) =
                    heard(|| owner_under(&given, caller, &cycle.kind(&log), &records));
                assert_eq!(
                    (owned, told),
                    (Some(2), refusal),
                    "the owner: {word:?} {point:?}"
                );
                assert!(
                    log.borrow().is_empty(),
                    "{word:?} {point:?}: no custody step"
                );
            }
        },
    );
    for point in super::instant::Instant::POINTS.map(super::instant::Instant::name) {
        let admitted = read(Some("plan"), Some(point)).is_ok();
        assert_eq!(admitted, !point.starts_with("checkpoint"), "{point}");
    }
}
