use std::cell::Cell;
use std::ffi::OsString;

use super::super::super::cell::binding::{Binder, Host};
use super::super::super::cell::commands::own_euid;
use super::super::super::cell::exercise::{Exercise, composing, open_record, start_record};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{OpenRecord, Opened, Shape};
use super::super::super::cell::rules::Composition;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::clock::Provider;
use super::super::commands::{
    Records, ahead_of_launch, crash_alone, ebs, owner_under, served, start_under,
};
use super::super::commands_tests::{FIRST_BOOT, Lingering, based, custody};
use super::super::hold;
use super::super::instants::Given;
use super::super::owner_tests::shape;
use super::form::{Form, UNIT, lodged, matched, next, same, shortened};
use crate::bind::authority_tests::{Placement, owner_setup};

/// The words of the three forms are the ticks of the gate command's variable: an unset and an empty variable arm
/// nothing, and any other word is refused with the value and the three words.
#[test]
fn each_word_names_its_form_and_another_word_is_refused_with_the_three() {
    let read = |word: Option<&'static str>| {
        Form::read(&move |name: &str| {
            let set = word.filter(|_| name == "KESTRIKE_CELL_TAKEOVER");
            set.map(OsString::from)
        })
    };
    let read = |words: &[Option<&'static str>]| -> Vec<_> {
        words.iter().map(|word| read(*word)).collect()
    };
    assert_eq!(
        read(&[
            None,
            Some(""),
            Some("self"),
            Some("foreign"),
            Some("refused")
        ]),
        [
            Ok(None),
            Ok(None),
            Ok(Some(Form::Own)),
            Ok(Some(Form::Foreign)),
            Ok(Some(Form::Refused)),
        ]
    );
    for word in ["Self", "self ", "own", "1"] {
        let refused = format!("KESTRIKE_CELL_TAKEOVER: {word}: one of self, foreign, refused");
        assert_eq!(read(&[Some(word)]), [Err(refused)]);
    }
}

/// An armed shape ends four units below the owner's bytes, where the first named extent begins. The numbers are worked by hand for 64 MiB, 67,108,864 bytes.
#[test]
fn an_armed_shape_ends_four_units_below_the_owner_s_bytes() {
    assert_eq!(shape().bytes, 67_108_864);
    assert_eq!(UNIT, 4_096);
    let bytes = |given, bytes| {
        let shape = Shape { bytes, ..shape() };
        shortened(shape, given).map(|shape| shape.bytes)
    };
    assert_eq!(bytes(None, 67_108_864), Ok(67_108_864));
    for form in [Form::Own, Form::Foreign, Form::Refused] {
        assert_eq!(bytes(Some(form), 67_108_864), Ok(67_092_480), "{form:?}");
    }
    let full = "the takeover: the named extents fill the owner's bytes".to_owned();
    assert_eq!(bytes(Some(Form::Own), 16_384), Err(full.clone()));
    assert_eq!(bytes(Some(Form::Own), 4_096), Err(full));
}

/// The open record of an accepted start 1.
fn accepted(base: &Base) -> String {
    let opened = OpenRecord {
        open: Opened::Cold,
        reason_code: "opened fresh".to_owned(),
        reason: None,
        stop: None,
        generation: Some(1),
        session: Some((1 << 32) | 2),
        owner_file: false,
        fallback: false,
        unproven: false,
        cut: None,
    };
    let words = composing(Composition::Cache { named: None });
    let record = open_record(base, 1, &opened);
    drop(words);
    record
}

/// Every start of a cycle takes the word of the first accepted one: a tenure over the longer shape could place an
/// object in the extents that another start's disk writes. Each start but the first is held to it, whether the
/// earlier one was given a form or none.
#[test]
fn a_start_takes_the_form_of_the_accepted_start_it_stands_behind_or_is_refused() {
    let forms = [None, Some(Form::Own), Some(Form::Foreign)];
    for first in forms {
        let setup = owner_setup();
        let base = based(&setup.state);
        for form in forms {
            assert_eq!(next(&base, form), Ok(()), "a first start of {form:?}");
        }
        lodged(&base, 1, first).unwrap();
        assert_eq!(lodged(&base, 1, first), Ok(()), "the start's own record");
        let start = start_record(&base, 1, FIRST_BOOT, (1_000_000, None, None), true);
        state::publish(&base.state, "cell-start.1", start.as_bytes()).unwrap();
        state::publish(&base.state, "cell-open.1", accepted(&base).as_bytes()).unwrap();
        for second in forms {
            let held = [
                same(&base, 2, second),
                next(&base, second),
                matched(&base, second),
            ];
            if first == second {
                assert_eq!(held, [Ok(()), Ok(()), Ok(())], "{first:?} behind itself");
                continue;
            }
            let word = |form: Option<Form>| form.map_or("no form", Form::word);
            let why = |by: &str| {
                Err(format!(
                    "KESTRIKE_CELL_TAKEOVER: start 1 of the cycle was given {}, and {by} takes the same: it is \
                     given {}",
                    word(first),
                    word(second)
                ))
            };
            let start = why("a start behind it");
            assert_eq!(held, [start.clone(), start, why("a command of it")]);
        }
    }
}

/// A start and an owner that are given a word of no form end with 2 behind their read of it, ahead of the cell's
/// entry, and the unit of a start gets the word only where it is set. A disk that one host reaches takes no form.
#[test]
fn a_start_hands_its_unit_the_form_and_another_word_ends_it_and_the_owner_with_2() {
    let worded = |word: &'static str| {
        move |name: &str| (name == "KESTRIKE_CELL_TAKEOVER").then(|| OsString::from(word))
    };
    let host = Host::system();
    let caller = (own_euid(), (0, &host));
    let records = Records {
        host: &host.0,
        metadata: &Placement,
        successor: None,
    };
    let (reads, refused) = (Cell::new(0), worded("takeover"));
    let counted = |name: &str| {
        reads.set(reads.get() + u32::from(name == "KESTRIKE_CELL_TAKEOVER"));
        refused(name)
    };
    let units = |_: &Base| -> Lingering { panic!("a refused word makes no units") };
    assert_eq!(
        start_under(&counted, caller, units, |_, _, _, _, _, _| 7),
        2
    );
    assert_eq!(owner_under(&counted, caller, &ebs, &records), 2);
    assert_eq!(reads.get(), 2, "each reads the word once");
    let taking = |word| Given::default().taking(&worded(word));
    assert!(
        taking("takeover").is_err(),
        "another word is no unarmed start"
    );
    let taking = |word| taking(word).unwrap();
    let set = |word: &str| vec![("KESTRIKE_CELL_TAKEOVER".to_owned(), word.to_owned())];
    assert_eq!(taking("").passed(), []);
    for (word, form) in [
        ("self", Form::Own),
        ("foreign", Form::Foreign),
        ("refused", Form::Refused),
    ] {
        assert_eq!(taking(word).takeover, Some(form));
        assert_eq!(taking(word).passed(), set(word));
        let alone = format!(
            "KESTRIKE_CELL_TAKEOVER: {word}: a takeover runs on the network-disk kind alone"
        );
        assert_eq!(crash_alone(&worded(word)), Err(alone));
    }
    assert_eq!(crash_alone(&worded("")), Ok(()));
}

/// Behind an accepted start of no form, a start that is given one is refused ahead of its launch, and its owner
/// ahead of its first custody step and with no record of the form. An owner whose form the cycle takes lodges its
/// record ahead of that step. A command that skipped the rule at either place would run on.
#[test]
fn a_start_of_another_form_is_refused_ahead_of_its_launch_and_its_owner_ahead_of_its_custody() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::a_start_of_another_form_is_refused_ahead_of_its_launch_and_its_owner_ahead_of_its_custody",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let armed = Given {
                takeover: Some(Form::Own),
                ..Given::default()
            };
            for (first, exits) in [(None, true), (Some(Form::Own), false)] {
                let mut cycle = custody::Cycle::new();
                cycle.started(1);
                let exercise = Exercise::read(&cycle.var()).unwrap();
                let digest = sha256_of(custody::WORKLOAD);
                lodged(&exercise.base, 1, first).unwrap();
                state::publish(
                    &cycle.state,
                    "cell-open.1",
                    accepted(&exercise.base).as_bytes(),
                )
                .unwrap();
                let ahead = ahead_of_launch(&exercise, &digest, &armed);
                assert_eq!(ahead.is_err(), exits, "{first:?}: {ahead:?}");
                cycle.started(2);
                let (log, records) = (custody::Log::default(), cycle.records(&cycle.host.0));
                let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
                let binder = cycle.kind(&log)(binder, None).unwrap();
                let (_, shape) = exercise.loaded().unwrap();
                let loaded = ("vol0123456789abcdef", digest.as_str());
                let (arms, clock) = (hold::Armed::Nothing, Provider::Scripted);
                let start = (2, loaded, &shape);
                let exit = served(&exercise, start, &*binder, (&records, &armed), arms, clock);
                assert_eq!(exit == 2, exits, "{first:?}: exit {exit}");
                assert_eq!(
                    log.borrow().is_empty(),
                    exits,
                    "{first:?}: {:?}",
                    log.borrow()
                );
                let record = cycle.state.join("cell-takeover.2");
                assert_eq!(record.exists(), !exits, "{first:?}");
            }
        },
    );
}

/// The start's sizing and the owner's tenure each take the armed shape, held as text: no case without hardware
/// reads the device bytes that a tenure behind [`served`] runs over.
#[test]
fn the_sizing_and_the_tenure_run_over_the_shape_that_ends_below_the_named_extents() {
    let source = include_str!("../commands.rs");
    let body = |from: &str| {
        let (_, body) = source.split_once(from).unwrap();
        let text: String = body
            .split_once("\n}\n")
            .unwrap()
            .0
            .split_whitespace()
            .collect();
        text
    };
    let sized = "letshape=takeover::shortened(sizing::kinded(shape)?,crash.takeover)?;";
    assert_eq!(body("pub(crate) fn carried(").matches(sized).count(), 1);
    let kinded = "letkinded=sizing::kinded(shape.clone())\
                  .and_then(|kinded|takeover::shortened(kinded,crash.takeover));";
    assert_eq!(body("pub(crate) fn served(").matches(kinded).count(), 1);
    let lent = "letlent=crash.takeover.map_or(0,|_|takeover::EXTENTSasu32);\
                letbuffers=planned.pool(PoolKind::ReceiveWrite).count;\
                fills_held(buffers.saturating_sub(lent),&storage)";
    assert_eq!(body("pub(crate) fn carried(").matches(lent).count(), 1);
    let spare = "letspare=crash.takeover.map_or(0,|_|takeover::EXTENTSasu16);\
                 arming.map(|arming|(Direct::sparing(limits,spare),limits,arming))";
    let tenure = body("\nfn tenure(");
    let bounds = [spare, "bound:base.bytes,", ",bytes:base.bytes,"];
    assert_eq!(bounds.map(|held| tenure.matches(held).count()), [1; 3]);
}
