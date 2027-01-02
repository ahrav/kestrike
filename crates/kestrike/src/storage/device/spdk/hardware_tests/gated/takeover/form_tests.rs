use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::rc::Rc;

use super::super::super::cell::binding::{Binder, Host, OwnerLock};
use super::super::super::cell::commands::{LIFECYCLE, Var, own_euid, refusal};
use super::super::super::cell::exercise::{
    Exercise, OWNER_LOCK, SCAN_ENTRIES, composing, open_record, record_name, start_record,
    tenure_record,
};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::owner::{OpenRecord, Opened, Shape};
use super::super::super::cell::rules::{CLOCK_MARK, Clock, Composition};
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::clock::Provider;
use super::super::commands::{
    Records, ahead_of_launch, crash_alone, ebs, owner_under, served, start_under,
};
use super::super::commands_tests::{FIRST_BOOT, Lingering, based, custody};
use super::super::instants::{Armed, Given, Instant};
use super::super::owner_tests::shape;
use super::super::{check, crash, hold, successor};
use super::form::{Form, Taker, UNIT, lodged, matched, next, same, shortened};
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
pub(super) fn accepted(base: &Base) -> String {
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

/// Lays the start `ordinal` as an owner that enters it with the form `given` leaves it: the start record, the
/// record of the form and the tenure record.
pub(super) fn enters(base: &Base, ordinal: u64, given: Option<Form>) {
    started(base, ordinal, 1_000_000);
    lodged(base, ordinal, given).unwrap();
    lays(base, "tenure", ordinal, &tenure_record(base, ordinal));
}

fn started(base: &Base, ordinal: u64, micros: u64) {
    let start = start_record(base, ordinal, FIRST_BOOT, (micros, None, None), true);
    lays(base, "start", ordinal, &start);
}

fn lays(base: &Base, kind: &str, ordinal: u64, text: &str) {
    state::publish(&base.state, &record_name(kind, ordinal), text.as_bytes()).unwrap();
}

fn gone(base: &Base, kind: &str, ordinal: u64) {
    std::fs::remove_file(base.state.join(record_name(kind, ordinal))).unwrap();
}

/// What the rule answers for the start `ordinal`, the next one of `base`'s history, by the owner's reading and by the
/// start's, which have to agree.
fn admitted(base: &Base, ordinal: u64, given: Option<Form>) -> Result<(), String> {
    let (own, ahead) = (same(base, ordinal, given), next(base, given));
    assert_eq!(own, ahead, "the owner's reading and the start's");
    own
}

const FORMS: [Option<Form>; 4] = [
    None,
    Some(Form::Own),
    Some(Form::Foreign),
    Some(Form::Refused),
];

fn worded(form: Option<Form>) -> &'static str {
    form.map_or("no form", Form::word)
}

fn differs(before: u64, (first, second): (Option<Form>, Option<Form>)) -> String {
    format!(
        "KESTRIKE_CELL_TAKEOVER: start {before} of the cycle was given {}, and a start behind it takes the same: \
         it is given {}",
        worded(first),
        worded(second)
    )
}

/// A tenure over the longer shape could place an object in the extents that another start's disk writes, so each
/// start takes the form of a start ahead of it that entered a tenure: with an accepted open, with a refused one,
/// with none, and where the open and the tenure record are lost and one other record of its owner stands, empty or
/// ending in a cut line. A rule that found the earlier start by its accepted open would admit every form in all but
/// the first of these. The fixture owner's hold record or a gated owner's record of its last status, beside its
/// start's tenure record and accepted open, changes no answer; nor does the latter beside a tenure record and no open
/// record, as an owner that was killed ahead of its open record leaves the two, or its staging name beside it. A start
/// that left its form's record alone, or the staging names of the hold and status records beside it, entered no tenure
/// and binds no later start.
#[test]
fn a_start_takes_the_form_of_each_start_that_entered_a_tenure_whatever_became_of_its_open() {
    let (empty, cut) = ("", "{\"form\":1,\"run\":\"made");
    let kept = ["accepted", "held", "told", "killed", "refused", "none"].map(|left| (left, empty));
    let lost = [
        "ready",
        "instant",
        "loaded",
        "successor",
        "returned",
        "gated",
        "status",
        "hold",
    ];
    let lost = lost.map(|kind| [(kind, empty), (kind, cut)]);
    for first in FORMS {
        for (left, entry) in kept.iter().chain(lost.as_flattened()) {
            let setup = owner_setup();
            let base = based(&setup.state);
            enters(&base, 1, first);
            match *left {
                "accepted" => lays(&base, "open", 1, &accepted(&base)),
                "held" => {
                    lays(&base, "open", 1, &accepted(&base));
                    lays(&base, "hold", 1, entry);
                }
                "told" => {
                    lays(&base, "open", 1, &accepted(&base));
                    lays(&base, "status", 1, entry);
                    std::fs::write(base.state.join("cell-status.1.tmp"), cut).unwrap();
                }
                "killed" => lays(&base, "status", 1, entry),
                "refused" => lays(&base, "open", 1, &open_record(&base, 1, &refusal("host"))),
                "none" => {}
                kind => {
                    lays(&base, kind, 1, entry);
                    gone(&base, "tenure", 1);
                }
            }
            for second in FORMS {
                let expected = match first == second {
                    true => Ok(()),
                    false => Err(differs(1, (first, second))),
                };
                assert_eq!(admitted(&base, 2, second), expected, "{left} {entry:?}");
            }
        }
        let setup = owner_setup();
        let base = based(&setup.state);
        started(&base, 1, 1_000_000);
        lodged(&base, 1, first).unwrap();
        for name in ["cell-hold.1.tmp", "cell-status.1.tmp"] {
            std::fs::write(base.state.join(name), cut).unwrap();
        }
        for second in FORMS {
            assert_eq!(
                admitted(&base, 2, second),
                Ok(()),
                "{first:?} entered no tenure"
            );
        }
    }
}

/// The form is held to every start ahead that entered a tenure, not to the newest one alone. With the newest form
/// record lost, the older one refuses a start of no form, and an armed start is refused by the start that reads as
/// one of no form. A record of the recording disk beside no form record is refused for either.
#[test]
fn a_history_whose_records_contradict_each_other_admits_no_start() {
    let own = Some(Form::Own);
    let laid = |forms: &[Option<Form>]| {
        let setup = owner_setup();
        let base = based(&setup.state);
        for (ordinal, form) in (1..).zip(forms) {
            enters(&base, ordinal, *form);
        }
        (setup, base)
    };
    let (_setup, base) = laid(&[own, own]);
    assert_eq!(admitted(&base, 3, own), Ok(()));
    gone(&base, "takeover", 2);
    assert_eq!(admitted(&base, 3, None), Err(differs(1, (own, None))));
    assert_eq!(admitted(&base, 3, own), Err(differs(2, (None, own))));

    let (_setup, base) = laid(&[None, own]);
    assert_eq!(admitted(&base, 3, own), Err(differs(1, (None, own))));

    for kind in ["pending", "fence", "overwrite", "readback", "late"] {
        let (_setup, base) = laid(&[None]);
        assert_eq!(admitted(&base, 2, None), Ok(()));
        lays(&base, kind, 1, "");
        let why = format!("cell-{kind}.1 stands with no cell-takeover.1 of its start");
        for given in [None, own] {
            assert_eq!(admitted(&base, 2, given), Err(why.clone()));
        }
    }
}

/// A command takes the form of the start it asks, by that start's ordinal: a start of another form that opens behind
/// the command's choice changes nothing of it. A start with no form record and a record of the recording disk is
/// refused for either word.
#[test]
fn a_command_takes_the_form_of_the_start_it_asks_and_not_of_the_last_one() {
    let setup = owner_setup();
    let base = based(&setup.state);
    let (own, foreign) = (Some(Form::Own), Some(Form::Foreign));
    enters(&base, 1, own);
    enters(&base, 2, foreign);
    let other = |start: u64, (first, second)| {
        let why = differs(start, (first, second));
        Err(why.replace("a start behind it", "a command of it"))
    };
    assert_eq!(matched(&base, 1, own), Ok(()));
    assert_eq!(matched(&base, 1, foreign), other(1, (own, foreign)));
    assert_eq!(matched(&base, 2, foreign), Ok(()));
    assert_eq!(matched(&base, 2, own), other(2, (foreign, own)));
    gone(&base, "takeover", 2);
    lays(&base, "pending", 2, "");
    let why = "cell-pending.2 stands with no cell-takeover.2 of its start";
    for given in [None, own, foreign] {
        assert_eq!(matched(&base, 2, given), Err(why.to_owned()));
    }
}

/// A form record names the start that wrote it by the digest of that start's own record. One that a wipe left, or
/// that another start wrote at the ordinal, states the form of no start that stands: neither the start behind it
/// nor the start that draws its ordinal takes the word from it.
#[test]
fn a_form_record_of_another_start_record_is_refused() {
    let setup = owner_setup();
    let base = based(&setup.state);
    enters(&base, 1, Some(Form::Own));
    let another = |ordinal: u64| {
        let name = record_name("takeover", ordinal);
        let why = "states another start record than the one that stands at its ordinal";
        Err(format!("{name} {why}"))
    };
    for given in FORMS {
        started(&base, 1, 2_000_000);
        assert_eq!(admitted(&base, 2, given), another(1), "{given:?}");
        started(&base, 1, 1_000_000);
        let expected = given == Some(Form::Own);
        assert_eq!(admitted(&base, 2, given).is_ok(), expected, "{given:?}");
    }
    // The wipe took every record of the start 1 but its form's.
    gone(&base, "tenure", 1);
    gone(&base, "start", 1);
    for given in FORMS {
        assert_eq!(next(&base, given), another(1), "{given:?}");
    }
}

/// The ordinal behind the last one that a start can have is none: a rule that kept the last one would compare the
/// next start with no start at all.
#[test]
fn no_start_stands_behind_the_last_ordinal() {
    let setup = owner_setup();
    let base = based(&setup.state);
    let own = Some(Form::Own);
    enters(&base, u64::MAX - 1, own);
    assert_eq!(next(&base, own), Ok(()));
    enters(&base, u64::MAX, own);
    for given in FORMS {
        let past = Err("the cycle's starts are past u64".to_owned());
        assert_eq!(next(&base, given), past);
    }
}

/// The record's line by hand, with the start record's digest from the file. An entry that stands at its name stays:
/// a start of the same form and the same start record takes it as its own, and each other start is refused, one that
/// was given no form among them.
#[test]
fn a_form_s_record_is_one_line_that_a_start_of_another_form_or_of_none_does_not_pass() {
    for form in FORMS {
        let setup = owner_setup();
        let base = based(&setup.state);
        started(&base, 1, 1_000_000);
        lodged(&base, 1, form).unwrap();
        let start = state::read(&base.state, "cell-start.1").unwrap().unwrap();
        let digest = sha256_of(start.as_bytes());
        let line = |word: &str| {
            format!(
                "{{\"form\":1,\"run\":\"{}\",\"cycle\":{},\"ordinal\":1,\"started\":\"{digest}\",\
                 \"takeover\":\"{word}\"}}\n",
                base.run, base.cycle
            )
        };
        let expected = form.map(|form| match form {
            Form::Own => line("self"),
            Form::Foreign => line("foreign"),
            Form::Refused => line("refused"),
        });
        let read = || state::read(&base.state, "cell-takeover.1").unwrap();
        assert_eq!(read(), expected);
        for again in FORMS {
            if form.is_none() {
                continue;
            }
            assert_eq!(lodged(&base, 1, again).is_ok(), form == again, "{again:?}");
            assert_eq!(same(&base, 1, again).is_ok(), form == again, "{again:?}");
            assert_eq!(read(), expected, "{again:?}");
        }
    }
    let setup = owner_setup();
    let base = based(&setup.state);
    started(&base, 1, 1_000_000);
    lays(&base, "takeover", 1, "{\"form\":1,\"run\":\"made");
    for form in FORMS {
        assert!(lodged(&base, 1, form).is_err(), "a cut record and {form:?}");
    }
}

/// A start and an owner that are given a word of no form end with 2 at their read of it: the word is the last
/// variable each reads. A command that read the word and ran on would read the exercise's variables behind it, which
/// are unset here and end it with 2 as well. The unit of a start gets the word only where it is set, and the
/// record's word is the variable's. A disk that one host reaches takes no form.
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
    let (reads, refused) = (RefCell::new(Vec::new()), worded("takeover"));
    let noted = |name: &str| {
        reads.borrow_mut().push(name.to_owned());
        refused(name)
    };
    let units = |_: &Base| -> Lingering { panic!("a refused word makes no units") };
    let started = start_under(&noted, caller, units, |_, _, _, _, _, _| 7);
    let start_read = reads.take();
    let owned = owner_under(&noted, caller, &ebs, &records);
    assert_eq!((started, owned), (2, 2));
    let expected = [
        "KESTRIKE_CELL_INSTANT",
        "KESTRIKE_CELL_POINT",
        "KESTRIKE_FIS_TIMEOUT_US",
        "KESTRIKE_CELL_ENDINGS",
        "KESTRIKE_CELL_CEILING",
        "KESTRIKE_CELL_TAKEOVER",
    ];
    assert_eq!(start_read, expected, "the start");
    assert_eq!(reads.take(), expected, "the owner");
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
        assert_eq!(serde_json::to_value(form).unwrap(), word);
        let alone = format!(
            "KESTRIKE_CELL_TAKEOVER: {word}: a takeover runs on the network-disk kind alone"
        );
        assert_eq!(crash_alone(&worded(word)), Err(alone));
    }
    assert_eq!(crash_alone(&worded("")), Ok(()));
}

fn given(takeover: Option<Form>) -> Given {
    Given {
        takeover,
        ..Given::default()
    }
}

/// What a start is given that has the form `form` and holds at an outstanding payload write.
fn at_a_payload_write(form: Option<Form>) -> Given {
    Given {
        instant: Some(Instant::PayloadWrite),
        ..given(form)
    }
}

/// Runs `command` over a gate command's variables of which `word` is the takeover's and none other is set, and
/// returns its exit with the variables it read.
fn told(command: fn(Var<'_>) -> i32, word: &'static str) -> (i32, Vec<String>) {
    let reads = RefCell::new(Vec::new());
    let exit = command(&|name: &str| {
        reads.borrow_mut().push(name.to_owned());
        (name == "KESTRIKE_CELL_TAKEOVER").then(|| OsString::from(word))
    });
    (exit, reads.into_inner())
}

/// Each gated command of the exercise beside the start and the owner ends with 2 at a word of no form, ahead of its
/// read of any other variable, so it asks, signals, releases and publishes nothing. For the word of a form and for
/// an empty one each goes on to the exercise's own variables, which are unset here.
#[test]
fn each_command_of_the_exercise_ends_at_a_word_of_no_form_ahead_of_its_own_variables() {
    let commands: [fn(Var<'_>) -> i32; 5] = [
        crash::fill_command,
        crash::reuse_command,
        crash::kill_command,
        crash::check_command,
        check::check_command,
    ];
    for (at, command) in commands.into_iter().enumerate() {
        let read = vec!["KESTRIKE_CELL_TAKEOVER".to_owned()];
        assert_eq!(told(command, "selff"), (2, read), "command {at}");
        for word in ["", "self", "foreign", "refused"] {
            let (exit, read) = told(command, word);
            // The last one, the check behind no crash, judges no cycle of a takeover and refuses each form at the word.
            let refused = at == 4 && !word.is_empty();
            assert!(
                exit == 2 && (read.len() == 1) == refused,
                "command {at}, {word}: {read:?}"
            );
        }
    }
}

/// The commands of the second host refuse each word that gives none of their starts a mark: `self` and a word of none
/// at a start that takes the volume over, and every word at a restart. The word is then the last variable each reads,
/// behind the start's one reading of the values it passes to its unit: ahead of the takeover's five words, the launch,
/// the entry and the form's record. For `foreign` and `refused` the start and its owner go on to the words of a held
/// instant with their arm and to those five words, which are unset here, and an unset or empty word leaves each command as
/// it was.
#[test]
fn the_second_host_s_commands_refuse_a_word_with_no_mark_ahead_of_their_other_variables() {
    type Case = fn(Var<'_>) -> i32;
    let commands: [(Case, bool); 4] = [
        (successor::start_command, true),
        (successor::owner_command, true),
        (successor::restart_command, false),
        (successor::restart_owner_command, false),
    ];
    for (at, (command, takes)) in commands.into_iter().enumerate() {
        for word in ["self", "foreign", "refused", "selff"] {
            let (exit, read) = told(command, word);
            let at_word = read
                .iter()
                .position(|name| name == "KESTRIKE_CELL_TAKEOVER");
            let behind = &read[at_word.unwrap() + 1..];
            let goes_on = takes && matches!(word, "foreign" | "refused");
            assert_eq!((exit, behind.is_empty()), (2, !goes_on), "{at}, {word}");
            let arm = vec!["KESTRIKE_CELL_ARM".to_owned()];
            let words = [successor::Words::names(), Given::names(), arm].concat();
            let own = behind.iter().all(|name| words.contains(name));
            assert!(own, "command {at}, {word}: {behind:?}");
        }
        let (_, read) = told(command, "");
        let last = read.last().map(String::as_str);
        assert_ne!(last, Some("KESTRIKE_CELL_TAKEOVER"), "command {at}");
    }
}

/// The first tenure of a cycle is the lowest start that the listing named by an owner's record, also where that
/// record has left its name since: a lookup that asked for it again would find no earlier tenure and let a writes
/// record begin behind one. The record of a form alone names none.
#[test]
fn the_first_tenure_is_the_lowest_start_that_the_listing_named() {
    for kind in ["tenure", "open", "pending", "readback"] {
        let setup = owner_setup();
        let base = based(&setup.state);
        started(&base, 1, 1_000_000);
        lodged(&base, 1, Some(Form::Own)).unwrap();
        assert_eq!(hold::preceded(&base.state, &base, 2), Ok(None));
        lays(&base, kind, 1, &tenure_record(&base, 1));
        let listed = hold::tenures(&base.state, 2).unwrap();
        gone(&base, kind, 1);
        let lowest = hold::lowest(&base.state, &base, &listed);
        assert_eq!(lowest, Ok(Some(1)), "{kind}");
        assert_eq!(
            hold::preceded(&base.state, &base, 2),
            Ok(None),
            "{kind} gone at the listing"
        );
    }
}

/// Runs an owner of the start `ordinal` over a shape of `bytes`, or over the exercise's own. It returns the exit and
/// the count of the owner's custody steps, which a case without hardware ends ahead of the driver.
fn owner(
    cycle: &custody::Cycle,
    (ordinal, given): (u64, &Given),
    bytes: Option<u64>,
) -> (i32, usize) {
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let digest = sha256_of(custody::WORKLOAD);
    let (log, records) = (custody::Log::default(), cycle.records(&cycle.host.0));
    let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
    let binder = cycle.kind(&log)(binder, None).unwrap();
    let (_, shape) = exercise.loaded().unwrap();
    let bytes = bytes.unwrap_or(shape.bytes);
    let shape = Shape { bytes, ..shape };
    let start = (ordinal, ("vol0123456789abcdef", digest.as_str()), &shape);
    let (arms, clock) = (hold::Armed::Nothing, Provider::Scripted);
    let exit = served(&exercise, start, &*binder, (&records, given), arms, clock);
    let steps = log.borrow().len();
    (exit, steps)
}

/// Whether an entry stands at each of the names, in the cycle's state directory.
fn stand<const N: usize>(cycle: &custody::Cycle, names: [&str; N]) -> [bool; N] {
    names.map(|name| cycle.state.join(name).exists())
}

/// Behind an accepted start of another form, a start is refused ahead of its launch, and its owner ahead of its first
/// custody step and of each record of its own: the refused owner is given an instant, and leaves no armed record
/// that would judge a later owner of the ordinal. The row of the cycle's own form is the control: it lodges its
/// record and goes on to custody. A command that held the rule for an armed start alone would pass the row of none.
#[test]
fn a_start_of_another_form_is_refused_ahead_of_its_launch_and_its_owner_ahead_of_its_records() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::a_start_of_another_form_is_refused_ahead_of_its_launch_and_its_owner_ahead_of_its_records",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let own = Some(Form::Own);
            for (first, second) in [
                (None, own),
                (own, own),
                (own, None),
                (own, Some(Form::Foreign)),
            ] {
                let mut cycle = custody::Cycle::new();
                cycle.started(1);
                let exercise = Exercise::read(&cycle.var()).unwrap();
                let base = &exercise.base;
                lodged(base, 1, first).unwrap();
                lays(base, "tenure", 1, &tenure_record(base, 1));
                lays(base, "open", 1, &accepted(base));
                let digest = sha256_of(custody::WORKLOAD);
                let ahead = ahead_of_launch(&exercise, &digest, &given(second));
                cycle.started(2);
                if first == second {
                    assert_eq!(ahead, Ok(()));
                    let (exit, steps) = owner(&cycle, (2, &given(second)), None);
                    assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
                    let left = stand(&cycle, ["cell-takeover.2", "cell-tenure.2"]);
                    assert_eq!(left, [true, true]);
                    continue;
                }
                assert_eq!(ahead, Err(differs(1, (first, second))));
                let instant = at_a_payload_write(second);
                assert_eq!(owner(&cycle, (2, &instant), None), (2, 0), "{second:?}");
                let left = ["cell-armed.2", "cell-takeover.2", "cell-tenure.2"];
                assert_eq!(stand(&cycle, left), [false; 3], "{second:?}");
                let (exit, steps) = owner(&cycle, (2, &given(first)), None);
                assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
                assert_eq!(stand(&cycle, ["cell-armed.2"]), [false], "{second:?}");
            }
        },
    );
}

/// Of two owners of one start, the one that enters states the form of the tenure. An owner that finds the owner lock
/// held leaves no form record, so the owner with no form that then enters stands beside none, and the next start is
/// held to no form. The other way round, the record of the armed owner that entered refuses the owner with no form.
/// An owner that lodged its form ahead of the lock would leave `self` beside the tenure over the longer shape.
#[test]
fn the_owner_that_enters_a_start_is_the_one_that_states_its_form() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::the_owner_that_enters_a_start_is_the_one_that_states_its_form",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let (armed, unarmed) = (given(Some(Form::Own)), Given::default());
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let base = Exercise::read(&cycle.var()).unwrap().base;
            let entered = ["cell-takeover.1", "cell-tenure.1"];
            let lock = OwnerLock::acquire(&cycle.state).unwrap();
            assert_eq!(owner(&cycle, (1, &armed), None), (1, 0), "the lock is held");
            assert_eq!(stand(&cycle, entered), [false, false]);
            drop(lock);
            let (_, steps) = owner(&cycle, (1, &unarmed), None);
            assert!(steps > 0);
            assert_eq!(stand(&cycle, entered), [false, true]);
            assert_eq!(next(&base, None), Ok(()));
            let own = Some(Form::Own);
            assert_eq!(next(&base, own), Err(differs(1, (None, own))));

            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let dir = cycle.state.clone();
            let linked = Rc::new(Cell::new(false));
            let seen = Rc::clone(&linked);
            state::PLACING.set(Some(Box::new(move || {
                let held = OwnerLock::acquire(&dir).is_err();
                let ahead = !dir.join("cell-tenure.1").exists();
                assert!(held && ahead, "the lock held {held}, no tenure {ahead}");
                seen.set(true);
            })));
            let (_, steps) = owner(&cycle, (1, &armed), None);
            assert!(steps > 0 && linked.get(), "{steps} steps");
            assert_eq!(stand(&cycle, entered), [true, true]);
            assert_eq!(owner(&cycle, (1, &unarmed), None), (2, 0));
        },
    );
}

/// An owner that cannot leave its form's record, or finds another form's at its name, enters no tenure: no tenure
/// record, no custody step, and the entry stays. An owner that lodged its form behind its tenure record would leave
/// that record in the first row, and one that lodged its instant ahead of its form would leave the armed record.
#[test]
fn an_owner_whose_form_is_not_on_record_enters_no_tenure() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::an_owner_whose_form_is_not_on_record_enters_no_tenure",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let armed = at_a_payload_write(Some(Form::Own));
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let staging = cycle.state.join("cell-takeover.1.tmp");
            std::fs::write(&staging, b"another writer's").unwrap();
            assert_eq!(owner(&cycle, (1, &armed), None), (1, 0));
            assert_eq!(
                stand(&cycle, ["cell-takeover.1", "cell-armed.1", "cell-tenure.1"]),
                [false; 3]
            );
            std::fs::remove_file(staging).unwrap();
            let base = Exercise::read(&cycle.var()).unwrap().base;
            lodged(&base, 1, Some(Form::Foreign)).unwrap();
            let read = || state::read(&cycle.state, "cell-takeover.1").unwrap();
            let standing = read();
            for given in [&armed, &Given::default()] {
                assert_eq!(owner(&cycle, (1, given), None), (2, 0));
                assert_eq!(stand(&cycle, ["cell-tenure.1"]), [false]);
                assert_eq!(read(), standing);
            }
        },
    );
}

/// The gated owner has its entry count the records that its step leaves, one for a form and one for an instant. An
/// owner with both needs room for 15 names of the directory, one with a single record for 14, and one with none for the
/// 13 of every owner. With one name less it ends with 1 ahead of its custody and leaves no record of its own, so the
/// start is not spent. An owner that counted too few would enter there and be refused behind its attach.
#[test]
fn an_owner_enters_only_with_room_for_the_records_that_its_step_leaves() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::an_owner_enters_only_with_room_for_the_records_that_its_step_leaves",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let rows = [
                (at_a_payload_write(Some(Form::Own)), 15),
                (at_a_payload_write(None), 14),
                (given(Some(Form::Own)), 14),
                (Given::default(), 13),
            ];
            for (given, needs) in rows {
                let mut cycle = custody::Cycle::new();
                cycle.started(1);
                let entries = || {
                    let names = std::fs::read_dir(&cycle.state).unwrap();
                    let names = names.map(|entry| entry.unwrap().file_name());
                    let locks = [LIFECYCLE, OWNER_LOCK];
                    names
                        .filter(|name| locks.iter().all(|lock| name != lock))
                        .count()
                };
                for filler in entries()..SCAN_ENTRIES - needs + 1 {
                    std::fs::File::create_new(cycle.state.join(format!("other.{filler}"))).unwrap();
                }
                let left = ["cell-takeover.1", "cell-armed.1", "cell-tenure.1"];
                assert_eq!(owner(&cycle, (1, &given), None), (1, 0), "{given:?}");
                assert_eq!(stand(&cycle, left), [false; 3], "{given:?}");
                std::fs::remove_file(cycle.state.join(format!("other.{}", SCAN_ENTRIES - needs)))
                    .unwrap();
                assert_eq!(entries(), SCAN_ENTRIES - needs, "{given:?}");
                let (exit, steps) = owner(&cycle, (1, &given), None);
                assert!(
                    exit != 2 && steps > 0,
                    "{given:?}: exit {exit}, {steps} steps"
                );
                let stood = [given.takeover.is_some(), given.instant.is_some(), true];
                assert_eq!(stand(&cycle, left), stood, "{given:?}");
            }
        },
    );
}

/// An owner that is refused on its clock leaves no record of its instant: the armed record would judge a later owner
/// of the start by an instant that no tenure was given. The mark of the measurement's clock stands, and the owner
/// serves the scripted one. With the mark gone the same owner lodges its record and goes on to custody. An owner
/// that lodged its instant ahead of its clock's check would leave the record in the first row.
#[test]
fn an_owner_refused_on_its_clock_leaves_no_record_of_its_instant() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::an_owner_refused_on_its_clock_leaves_no_record_of_its_instant",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let armed = at_a_payload_write(None);
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            state::publish(&cycle.state, CLOCK_MARK, Clock::mark().as_bytes()).unwrap();
            let left = ["cell-armed.1", "cell-tenure.1"];
            assert_eq!(owner(&cycle, (1, &armed), None), (2, 0));
            assert_eq!(stand(&cycle, left), [false; 2]);
            std::fs::remove_file(cycle.state.join(CLOCK_MARK)).unwrap();
            let (exit, steps) = owner(&cycle, (1, &armed), None);
            assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
            assert_eq!(stand(&cycle, left), [true; 2]);
        },
    );
}

/// An owner that finds the owner lock held leaves no record of its instant, so the owner with no instant that then
/// enters the start stands beside none. An owner that lodged its instant ahead of the lock would leave a record that
/// refuses the other, or that states a hold for a tenure that was given none.
#[test]
fn an_owner_that_loses_the_owner_lock_leaves_no_record_of_its_instant() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::an_owner_that_loses_the_owner_lock_leaves_no_record_of_its_instant",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let left = ["cell-armed.1", "cell-tenure.1"];
            let lock = OwnerLock::acquire(&cycle.state).unwrap();
            let armed = at_a_payload_write(None);
            assert_eq!(owner(&cycle, (1, &armed), None), (1, 0), "the lock is held");
            assert_eq!(stand(&cycle, left), [false; 2]);
            drop(lock);
            let (exit, steps) = owner(&cycle, (1, &Given::default()), None);
            assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
            assert_eq!(stand(&cycle, left), [false, true]);
        },
    );
}

/// An owner of a start with no instant is refused where a record of one stands for its start, and so is an owner of
/// another instant: exit 2, no custody step, no tenure, and the entry stays. The owner of the record's own instant
/// goes on. The writer that both the entry and the start call refuses the first two as well: one that returned ahead
/// of its look where no instant is given would pass a record that came behind the owner's look.
#[test]
fn a_start_with_no_instant_is_refused_beside_a_standing_record_of_one() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::a_start_with_no_instant_is_refused_beside_a_standing_record_of_one",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let base = Exercise::read(&cycle.var()).unwrap().base;
            let own = at_a_payload_write(None);
            let lodged = |given: &Given| Armed::lodged(&base.state, &base, 1, given);
            assert_eq!(lodged(&own), Ok(()));
            let read = || state::read(&cycle.state, "cell-armed.1").unwrap();
            let standing = read();
            let other = Given {
                instant: Some(Instant::SuffixWrite),
                ..own
            };
            for refused in [&Given::default(), &other] {
                assert_eq!(owner(&cycle, (1, refused), None), (2, 0), "{refused:?}");
                assert_eq!(stand(&cycle, ["cell-tenure.1"]), [false], "{refused:?}");
                assert!(lodged(refused).is_err(), "{refused:?}");
                assert_eq!(read(), standing, "{refused:?}");
            }
            let (exit, steps) = owner(&cycle, (1, &own), None);
            assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
        },
    );
}

/// An owner cuts the named extents off the shape it is handed: a shape that they fill ends an armed owner with 2 ahead
/// of its custody, and an owner with no form goes on over it.
#[test]
fn an_armed_owner_cuts_the_named_extents_off_the_shape_it_is_handed() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::takeover::form_tests::an_armed_owner_cuts_the_named_extents_off_the_shape_it_is_handed",
        std::time::Duration::from_secs(120),
        || {
            custody::refuse_hugepages();
            let mut cycle = custody::Cycle::new();
            cycle.started(1);
            let filled = Some(16_384);
            let armed = given(Some(Form::Own));
            assert_eq!(owner(&cycle, (1, &armed), filled), (2, 0));
            let (exit, steps) = owner(&cycle, (1, &Given::default()), filled);
            assert!(exit != 2 && steps > 0, "exit {exit}, {steps} steps");
        },
    );
}

/// The start's sizing and the owner's tenure each take the armed shape, the disk of the tenure takes the form of its
/// start, and the rig of the tenure keeps the owner's byte bound, under which the named extents lie. Held as text: no
/// case without hardware reads the device bytes that a tenure behind [`served`] runs over.
#[test]
fn the_tenure_runs_over_the_shorter_shape_under_the_owner_s_own_byte_bound() {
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
    let sized = "let(shape,cut)=super::cut::shaped(&base.state,\
                 takeover::shortened(sizing::kinded(shape)?,crash.takeover)?,)?;";
    assert_eq!(body("pub(crate) fn carried(").matches(sized).count(), 1);
    let served = body("pub(crate) fn served(");
    let kinded = "letkinded=sizing::kinded(shape.clone())\
                  .and_then(|kinded|takeover::shortened(kinded,crash.takeover))\
                  .and_then(|kinded|super::cut::shaped(state,kinded));";
    let lent = "letlent=crash.takeover.map_or(0,|_|takeover::EXTENTSasu32);\
                letbuffers=planned.pool(PoolKind::ReceiveWrite).count;\
                fills_held(buffers.saturating_sub(lent),&storage)";
    assert_eq!(body("pub(crate) fn carried(").matches(lent).count(), 1);
    let handed = ["letshape=&kinded;", "(shape,pattern),"];
    assert_eq!(served.matches(kinded).count(), 1);
    assert_eq!(handed.map(|held| served.matches(held).count()), [1; 2]);
    let tenure = body("\nfn tenure(");
    let spare = "letspare=crash.takeover.map_or(0,|_|takeover::EXTENTSasu16);\
                 arming.map(|arming|(Direct::sparing(limits,spare),limits,arming))";
    let bounds = [
        spare,
        "takeover::Armed{former:records.successor.is_none(),form,",
        "ends:shape.bytes,",
        ",bytes:base.bytes,",
        ",bytes:shape.bytes",
    ];
    assert_eq!(
        bounds.map(|held| tenure.matches(held).count()),
        [1, 1, 1, 1, 0],
        "the disk's form and the rig's cap"
    );
}

/// Each form of today may have its taking start open cold, so no record of one is asked more than it was, and the forms of
/// a made mark alone take the volume over on the second host. A form that answers neither question, as one that is added
/// later does until its own change names it, is refused a cold open and no other: a rule that held such a form to nothing
/// would pass the cold open of its taking start unasked.
#[test]
fn each_form_of_today_may_open_cold_and_a_form_that_is_not_named_opens_warm() {
    let today = [Form::Own, Form::Foreign, Form::Refused].map(Form::taker);
    let taker = |second: bool, cold: bool| Taker { second, cold };
    assert_eq!(
        today,
        [taker(false, true), taker(true, true), taker(true, true)]
    );
    for open in [Opened::Cold, Opened::Warm, Opened::Refused] {
        for named in today {
            assert_eq!(named.warm(2, open), Ok(()), "{named:?} {open:?}");
        }
        for second in [false, true] {
            let refused = taker(second, false).warm(2, open).is_err();
            assert_eq!(refused, open == Opened::Cold, "{second} {open:?}");
        }
    }
}
