//! The measure case's own parts over the cell's simulated rig: the words it refuses ahead of the input check, the rows it prints and withholds for a run, and the record it states. The judge is stood in for by the lines it prints, as the run's relay hands them on; the case's driver, its admission and its stand over a bound volume run on the cell alone.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::PathBuf;

use serde_json::{Value, json};

use super::super::cell::measure::{Stopped, Untenured};
use super::super::cell::owner::FORM;
use super::super::cell::record::Ended;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::ceiling::CEILINGS;
use super::measure::{
    CAPTURE, CAPTURE_SAMPLES, Group, JOURNAL, Judged, RATE, Stated, TARGETED, TIMES, UNREAD, id,
    lines, recorded, reserved, stale, tenure_concluded, words,
};
use super::run::{Measured, Rows};
use super::run_tests::{FIRST_US, Hooked, TAPE, clocked, held, plan, played};
use super::tenure_form;
use super::tenure_tests::Dir;
use crate::storage::owner_fixture::TestPlatform;

/// The kind's word of the cases' lines and records.
pub(super) const KIND: &str = "made";

/// The lines a judge prints for a samples file, as the run's relay hands them on: one of each of `measures`, in that order, under its row's id.
pub(super) fn judged(measures: &[&str], suffix: &str) -> Judged {
    let line = |measure: &&str| {
        let target = id(KIND, measure, suffix);
        format!("MEASURE {{\"target\": \"{target}\", \"value\": 0.5, \"low\": 0.5, \"high\": 0.5}}")
    };
    Some(Ok(measures.iter().map(line).collect()))
}

/// The two judge runs of a run whose files both judged, each with its lines in another order than the run prints them in.
pub(super) fn both() -> (Judged, Judged) {
    let first = judged(&[TIMES[1], RATE[0], TIMES[0]], JOURNAL);
    (first, judged(&[TIMES[1], TIMES[0]], CAPTURE))
}

/// The ids of the lines of `groups`, in the groups' order.
pub(super) fn printed(groups: &[Group; 3]) -> Vec<String> {
    let target = |line: &String| {
        let rest = line
            .strip_prefix("MEASURE {\"target\": \"")
            .expect("a line");
        rest.split_once('"').expect("a target").0.to_owned()
    };
    let lines = groups.iter().flat_map(|group| &group.lines);
    lines.map(target).collect()
}

/// The word that withholds each group of `groups`, in the groups' order: the span "journal", the span "journal-capture" and the load's rate.
fn withheld(groups: &[Group; 3]) -> [Option<&'static str>; 3] {
    [0, 1, 2].map(|group| groups[group].withheld)
}

/// The ids of `names`, the rows' names behind the kind's word.
fn ids(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| format!("{KIND}.{name}")).collect()
}

/// The cell's end of a run that its five phases did not make, as far as the case's record and its checker read it: the form, the run, the cycle and the kind, a cut, exit 1, and the marks of an end that is not clean as null.
pub(super) fn based() -> Ended {
    let record = json!({
        "form": FORM, "run": "made-run-1", "cycle": 1, "kind": KIND, "cut": "", "exit": 1,
        "measures": 0, "verdict": null, "judge": null, "teardown": null, "unstopped": null,
        "release": null, "limit": null,
    });
    Ended {
        exit: 1,
        measures: Vec::new(),
        record,
    }
}

/// The run's end that the case states for `ran` with a clean end and the judge runs `judges`.
pub(super) fn stated(ran: Option<&Measured>, judges: &(Judged, Judged)) -> Ended {
    let groups = lines(ran, KIND, true, (&judges.0, &judges.1));
    let digest = "0".repeat(64);
    let cut = ran.and_then(|ran| ran.cut.as_ref().map(|cut| cut.what.clone()));
    recorded(
        based(),
        Stated {
            ran,
            cut: cut.as_deref(),
            groups: &groups,
            digests: [Some(&digest), Some(&digest)],
            judged: (&judges.0, &judges.1),
            rate: 3,
            install_run: 64,
        },
    )
}

/// A whole run prints its five rows in their order, under the ids that the journal's ceilings are printed under: the fill's and the hit's time of the span "journal", the same two of the span "journal-capture", and the fills' rate of the load, whatever order the judge printed its lines in. A judge's line of a measure that is no row of the run is not printed. Each line carries the io2 case's member, the run exits 0, and the record states five lines, no cut and each group as printed with its ids.
#[test]
fn a_whole_run_prints_its_five_rows_in_their_order_under_the_ceilings_ids() {
    let (ran, _) = played(&plan(), TAPE);
    let rows = [
        "fill-latency-p99-journal",
        "hit-latency-p99-journal",
        "fill-latency-p99-journal-capture",
        "hit-latency-p99-journal-capture",
        "fill-throughput-journal",
    ];
    let mut wide = both();
    if let Some(Ok(lines)) = &mut wide.0 {
        let other = judged(&["hit-latency-p50", "first-recovered-hit"], JOURNAL);
        lines.extend(other.and_then(Result::ok).unwrap_or_default());
    }
    let groups = lines(Some(&ran), KIND, true, (&wide.0, &wide.1));
    assert_eq!(printed(&groups), ids(&rows));
    assert_eq!(withheld(&groups), [None; 3]);
    let (mut named, mut ceilings) = (rows.to_vec(), Vec::new());
    ceilings.extend(CEILINGS.iter().map(|(id, _)| *id));
    named.sort_unstable();
    ceilings.sort_unstable();
    assert_eq!(named, ceilings, "the ids of the journal's ceilings");

    let ended = stated(Some(&ran), &wide);
    assert_eq!((ended.exit, ended.measures.len()), (0, 5));
    let membered = |line: &String| line.ends_with(", \"members\": {\"warm_install_run\": 64}}");
    assert!(ended.measures.iter().all(membered), "{:?}", ended.measures);
    let record = &ended.record;
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &Value::Null));
    assert_eq!(
        (&record["measures"], &record["verdict"]),
        (&json!(5), &Value::Null)
    );
    let run = &record["journal_run"];
    let row = |ids: &[String]| json!({"printed": true, "withheld": null, "targets": ids});
    let all = ids(&rows);
    assert_eq!(run["rows"]["journal"], row(&all[..2]));
    assert_eq!(run["rows"]["capture"], row(&all[2..4]));
    assert_eq!(run["rows"]["rate"], row(&all[4..]));
    let stretches = run["stretches"].as_array().expect("the stretches");
    let counts: Vec<[u64; 4]> = (stretches.iter())
        .map(|span| {
            ["completed", "hits", "fills", "records"].map(|name| span[name].as_u64().unwrap())
        })
        .collect();
    assert_eq!(counts, [[8, 0, 8, 8], [8, 4, 2, 2], [8, 4, 2, 2]]);
    let polls: u64 = stretches
        .iter()
        .map(|span| span["polls"].as_u64().unwrap())
        .sum();
    assert!(polls > 16 && json!(polls) != run["polls"] && run["polls"] == json!(ran.polls));
    assert_eq!(stretches[2]["released_us"], json!(0));
    let (flown, length) = (&stretches[2]["in_flight_us"], &stretches[2]["length_us"]);
    assert_eq!(flown.as_u64().map(|us| us + 250), length.as_u64());
    assert_eq!(
        (&run["cut_in"], &run["log_open"]),
        (&Value::Null, &json!(true))
    );
    assert_eq!(run["pass"]["intact"], json!(true));
}

/// A condition that fails withholds the lines of its own group, and the run prints the others. A pass that an unrecorded membership change releases inside the capture span withholds that span's two lines as `released`, a pass in flight for a microsecond less than 95 percent of the span as `share`, and a poll of the span "journal" that read a pass in flight withholds that span's two lines as `flight`; each time the three other lines are printed and the run exits 0. A run that printed whatever its judge handed it would print five lines each time.
#[test]
fn a_condition_that_fails_withholds_its_own_group_and_the_run_prints_the_others() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let judges = both();
    let ended = |ran: &Measured| {
        let groups = lines(Some(ran), KIND, true, (&judges.0, &judges.1));
        let exit = stated(Some(ran), &judges).exit;
        (withheld(&groups), printed(&groups), exit)
    };
    let journal = ids(&["fill-latency-p99-journal", "hit-latency-p99-journal"]);
    let capture = ids(&[
        "fill-latency-p99-journal-capture",
        "hit-latency-p99-journal-capture",
    ]);
    let rate = ids(&["fill-throughput-journal"]);
    let beside_capture = [journal.clone(), rate.clone()].concat();

    let now = Cell::new(FIRST_US);
    let span = whole.capture.spanned("steady").expect("the span closed");
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: span.begin_us + (span.end_us - span.begin_us) / 2,
        window_us: 0,
        hook: Some(|storage, _| {
            let capture = tenure_form::membership(storage.pool());
            capture.unwrap().joined(false);
        }),
    };
    let released = clocked(&mut rig, &plan, TAPE, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let stood = ([None, Some("released"), None], beside_capture.clone(), 0);
    assert_eq!(ended(&released), stood);

    let (mut short, _) = played(&plan, TAPE);
    let length_us = short.closed[2].span.length_us;
    short.closed[2].span.flight.in_flight_us = (length_us * 95).div_ceil(100) - 1;
    let stood = ([None, Some("share"), None], beside_capture, 0);
    assert_eq!(ended(&short), stood);

    let (mut flown, _) = played(&plan, TAPE);
    flown.closed[1].span.flight.in_flight_us = 1;
    let beside_journal = [capture, rate].concat();
    assert_eq!(
        ended(&flown),
        ([Some("flight"), None, None], beside_journal, 0)
    );
    assert_eq!(ended(&whole).1.len(), 5, "premise: a whole run prints five");
}

/// A log that closes inside a span refuses the span's next fill, and the run withholds that span's lines and those of the span behind it, and nothing else. The capture mutex is poisoned a tenth of a second into a span, which closes the log; the span's first new key is then refused at its fill, and the cut names the span, the key and the outcome. In the span "journal" the run prints the load's rate alone, from the first samples file, which closes behind the cut span; in the span "journal-capture" it prints the first span's two lines and the rate. The run exits 0 both times, and its record states the cut, the stretch it fell in and each group's word.
#[test]
fn a_log_that_closes_inside_a_span_refuses_its_next_fill_and_withholds_that_span_alone() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let judges = both();
    let journal = ids(&["fill-latency-p99-journal", "hit-latency-p99-journal"]);
    let rate = ids(&["fill-throughput-journal"]);
    for (name, key) in [("journal", 8), ("journal-capture", 10)] {
        let under = name == "journal-capture";
        let file = if under {
            &whole.capture
        } else {
            &whole.journal
        };
        let span = file.spanned("steady").expect("the span closed");
        let now = Cell::new(FIRST_US);
        let mut rig = Hooked {
            sim: Sim::shaped(&arena, &plan.shape),
            now: &now,
            at_us: span.begin_us + 100_000,
            window_us: 0,
            hook: Some(|storage, _| {
                tenure_form::membership(storage.pool()).unwrap().poison();
            }),
        };
        let ran = clocked(&mut rig, &plan, TAPE, &now);
        assert!(rig.hook.is_none(), "premise: the hook ran");
        let cut = ran.cut.as_ref().map(|cut| cut.what.clone());
        let refused = format!("{name}: fill of key {key} refused");
        assert_eq!((cut, ran.cut_in), (Some(refused.clone()), Some(name)));
        let groups = lines(Some(&ran), KIND, true, (&judges.0, &judges.1));
        let (words, stood) = match under {
            true => (
                [None, Some("cut"), None],
                [journal.clone(), rate.clone()].concat(),
            ),
            false => ([Some("cut"), Some("unrun"), None], rate.clone()),
        };
        assert_eq!(
            (withheld(&groups), printed(&groups)),
            (words, stood),
            "{name}"
        );
        let ended = stated(Some(&ran), &judges);
        let run = &ended.record["journal_run"];
        assert_eq!((ended.exit, &ended.record["cut"]), (0, &json!(refused)));
        assert_eq!(
            (&run["cut_in"], &run["log_open"]),
            (&json!(name), &json!(true))
        );
        let word = if under { "capture" } else { "journal" };
        assert_eq!(run["rows"][word]["withheld"], json!("cut"), "{name}");
    }
}

/// An end that is not clean withholds every line, and a judge run withholds what it touches. With the run's end not clean every group reads `end` and the run exits 1. A judge that refused the first samples file withholds the span "journal" and the rate as `judge` and leaves the capture span's lines; a judge that printed no line of the fill's time withholds the span "journal" as `lines` and leaves the rate; a file that no judge ran over reads `unjudged`; and a run that was refused ahead of its tenure reads `unrun` throughout, exits 1 and states its refusal as its cut.
#[test]
fn an_end_that_is_not_clean_and_a_judge_that_refuses_withhold_what_they_touch() {
    let (ran, _) = played(&plan(), TAPE);
    let (first, second) = both();
    let over = |ran: Option<&Measured>, clean: bool, first: &Judged, second: &Judged| {
        let groups = lines(ran, KIND, clean, (first, second));
        (withheld(&groups), printed(&groups).len())
    };
    assert_eq!(over(Some(&ran), true, &first, &second), ([None; 3], 5));
    assert_eq!(
        over(Some(&ran), false, &first, &second),
        ([Some("end"); 3], 0)
    );
    let refused: Judged = Some(Err("the judge refused the samples".to_owned()));
    let judge = [Some("judge"), None, Some("judge")];
    assert_eq!(over(Some(&ran), true, &refused, &second), (judge, 2));
    let short = judged(&[TIMES[1], RATE[0]], JOURNAL);
    let lined = [Some("lines"), None, None];
    assert_eq!(over(Some(&ran), true, &short, &second), (lined, 3));
    let unjudged = [None, Some("unjudged"), None];
    assert_eq!(over(Some(&ran), true, &first, &None), (unjudged, 3));
    assert_eq!(over(None, true, &first, &second), ([Some("unrun"); 3], 0));

    let groups = lines(None, KIND, true, (&None, &None));
    let unbound = Stated {
        ran: None,
        cut: Some("the limit passed ahead of the bind"),
        groups: &groups,
        digests: [None, None],
        judged: (&refused, &None),
        rate: 3,
        install_run: 64,
    };
    let ended = recorded(based(), unbound);
    let record = &ended.record;
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(record["cut"], json!("the limit passed ahead of the bind"));
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(record["judge"], json!("the judge refused the samples"));
    let run = &record["journal_run"];
    assert_eq!((&run["pass"], &run["polls"]), (&Value::Null, &Value::Null));
    assert_eq!(run["stretches"], json!([]));
    assert_eq!(run["rows"]["rate"]["withheld"], json!("unrun"));
}

/// The words that the run refuses are refused by their variables' names ahead of the cell's input check, and so ahead of every read of the state directory and every act on a device. A step gate is refused in the io2 case's words, ahead of a targets file, which is refused as a file this run gives no meaning, ahead of each of the eight variables of the cell that choose what this run's own tenure fixes, which is refused where it is set, whatever its value, ahead of an admitted serial of another form than the kind's: a value with a space, with an `=`, of no character or of 21. A serial of the kind's form is handed on, and an absent serial is handed on as none. Through every one of those reads nothing but the eleven variables is asked for. The entry reads the words ahead of the input check, ahead of the name it reserves in the state directory, of the kind's admission, of the guard of the state directory, of the cell's admission and of the bind, in that order of its text. An entry that read its inputs first would have opened the step gate's descriptors and the workload ahead of the refusal.
#[test]
fn the_words_the_run_refuses_are_refused_ahead_of_the_input_check() {
    let asked = RefCell::new(Vec::new());
    let over = |given: &[(&str, &str)]| {
        let var = |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            let named = given.iter().find(|(variable, _)| *variable == name);
            named.map(|(_, value)| OsString::from(value))
        };
        words(&var)
    };
    let (step, targets, serial) = (
        "KESTRIKE_CELL_STEP",
        "KESTRIKE_CELL_TARGETS",
        "KESTRIKE_CELL_ADMITTED_SERIAL",
    );
    assert_eq!(over(&[]), Ok(None));
    let admitted = "vol0123456789abcdef0";
    assert_eq!(over(&[(serial, admitted)]), Ok(Some(admitted.to_owned())));
    let gate = "KESTRIKE_CELL_STEP: this entry takes no step gate";
    let every = [(step, "3,4"), (targets, "/targets"), (serial, "a b")];
    assert_eq!(over(&every), Err(gate.to_owned()));
    assert_eq!(over(&every[1..]), Err(TARGETED.to_owned()));
    assert!(
        TARGETED.starts_with("KESTRIKE_CELL_TARGETS: "),
        "{TARGETED}"
    );
    for other in ["a b", "a=b", "", "123456789012345678901"] {
        let refused = over(&[(serial, other)]).expect_err(other);
        assert!(refused.contains("ADMITTED_SERIAL"), "{other:?}: {refused}");
    }
    for name in UNREAD {
        let variable = format!("KESTRIKE_CELL_{name}");
        for value in ["whole", "scripted", "plan", ""] {
            let refused = over(&[(variable.as_str(), value), (serial, "a b")]).expect_err(name);
            let opens = format!("{variable}: this entry gives the variable no meaning");
            assert!(refused.starts_with(&opens), "{value:?}: {refused}");
        }
    }
    let mut names = asked.into_inner();
    names.sort_unstable();
    names.dedup();
    let mut read: Vec<String> = (UNREAD.iter())
        .map(|name| format!("KESTRIKE_CELL_{name}"))
        .chain([serial, step, targets].map(str::to_owned))
        .collect();
    read.sort_unstable();
    assert_eq!(names, read, "the variables read");

    let source = include_str!("measure.rs");
    let entry = source.split("\nfn measured(").nth(1).expect("the entry");
    let at = |call: &str| entry.find(call).unwrap_or_else(|| panic!("{call}"));
    let order = [
        "words(var)",
        "checked(var)",
        "reserved(&inputs.state, ",
        "admitted(var, ",
        "AdmittedDir::at(",
        "admit(&through, ",
        "bind(&device, ",
    ];
    let places = order.map(at);
    assert!(places.is_sorted(), "{order:?} at {places:?}");
}

/// An input that stands at or below the name the run publishes its second samples file under, in the state directory, is refused by its variable: the name itself, the name with `.tmp` behind it, a path below it, and a link elsewhere that leads to it. The first samples file's name, a longer name that opens with the second's, and the second's name in another directory are no refusal, and a variable with no path is passed over. A run that took such an input would judge a file that its own publication replaces.
#[test]
fn an_input_at_the_second_samples_file_s_name_is_refused_by_its_variable() {
    let (state, elsewhere) = (Dir::new(), Dir::new());
    let at = |name: &str| state.path().join(name);
    let given = |path: PathBuf| {
        let inputs = [
            ("KESTRIKE_CELL_SHAPE", None),
            ("KESTRIKE_CELL_WORKLOAD", Some(&path)),
        ];
        reserved(state.path(), &inputs)
    };
    let workload = Some("KESTRIKE_CELL_WORKLOAD");
    assert_eq!(given(at(CAPTURE_SAMPLES)), workload);
    assert_eq!(given(at("cell-samples-capture.tmp")), workload);
    assert_eq!(given(at(CAPTURE_SAMPLES).join("below")), workload);
    assert_eq!(given(at("cell-samples")), None);
    assert_eq!(given(at("cell-samples-captured")), None);
    assert_eq!(given(elsewhere.path().join(CAPTURE_SAMPLES)), None);

    std::fs::write(at(CAPTURE_SAMPLES), b"a run's samples").unwrap();
    let link = elsewhere.path().join("a-link");
    std::os::unix::fs::symlink(at(CAPTURE_SAMPLES), &link).unwrap();
    assert_eq!(given(link.clone()), workload, "through a link");
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_file(at(CAPTURE_SAMPLES)).unwrap();
}

/// The second samples file that an earlier run left in the state directory is removed ahead of the run, so a run that publishes none leaves none of another run's to be read as its own. No entry at the name is no refusal. An entry there that is no regular file, a directory here, is another writer's: it refuses the run and stays.
#[test]
fn an_earlier_run_s_second_samples_file_is_removed_and_another_entry_refuses_the_run() {
    let state = Dir::new();
    let name = state.path().join(CAPTURE_SAMPLES);
    assert_eq!(stale(state.path()), Ok(()), "no entry");
    state::publish(state.path(), CAPTURE_SAMPLES, b"an earlier run's samples").unwrap();
    assert_eq!(stale(state.path()), Ok(()));
    assert!(!name.exists(), "the file is removed");
    std::fs::create_dir(&name).unwrap();
    let refused = format!("{CAPTURE_SAMPLES}: no regular file");
    assert_eq!(stale(state.path()), Err(refused));
    assert!(name.is_dir(), "another writer's entry stays");
    std::fs::remove_dir(&name).unwrap();
}

/// A tenure's stop decides the release as the cell's conclusion decides it for its own run's value. A clean stop releases the device; a teardown step that failed behind a proven stop releases it and is stated; an unproven stop releases nothing, is stated, and leaves the run to write the stop mark. The run's value is kept through each. A tenure that was refused is concluded by the cell's own function: a plain refusal releases the device, and one that marks an unproven stop does not.
#[test]
fn a_tenure_s_stop_decides_the_release_as_the_cell_s_conclusion_does() {
    let (ran, _) = played(&plan(), TAPE);
    let calls = Cell::new(0);
    let release = || {
        calls.set(calls.get() + 1);
        Ok("released".to_owned())
    };
    let what = || "a teardown step".to_owned();
    let mut left = Some(ran);
    let mut over = |stopped: Stopped| {
        let ran = left.take().expect("a run's value");
        let concluded = tenure_concluded(Ok((ran, stopped)), release);
        let stood = (
            concluded.released.clone(),
            concluded.teardown.clone(),
            (concluded.unstopped, concluded.unproven),
        );
        left = concluded.ran.ok();
        assert!(left.is_some(), "the run's value is kept");
        stood
    };
    let released = Ok("released".to_owned());
    assert_eq!(
        over(Stopped::Clean),
        (released.clone(), None, (false, false))
    );
    let unfinished = over(Stopped::Unfinished(what()));
    assert_eq!(unfinished, (released, Some(what()), (false, false)));
    assert_eq!(calls.get(), 2, "both stops release the device");
    let unproven = over(Stopped::Unproven(what()));
    let kept = Err("no release behind an unproven driver stop".to_owned());
    assert_eq!(unproven, (kept, Some(what()), (true, true)));
    assert_eq!(calls.get(), 2, "an unproven stop releases nothing");

    let refused = Untenured::refused("the limit passed".to_owned());
    let concluded = tenure_concluded(Err(refused), release);
    assert_eq!(concluded.ran.err(), Some("the limit passed".to_owned()));
    assert_eq!((concluded.unstopped, calls.get()), (false, 3));
    let marked = Untenured::marked("a driver's stop is unproven".to_owned());
    let concluded = tenure_concluded(Err(marked), release);
    assert_eq!((concluded.unstopped, calls.get()), (true, 3));
}
