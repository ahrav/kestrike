//! The measure case's own parts over the cell's simulated rig: the words it refuses ahead of the input check, the rows it prints and withholds for a run, and the record it states. The judge's lines are the tools' program's own: the cases run `measure-tape` and `span-judge`, by the words the case sends them, over the three samples files that a whole run's writer makes on the simulated rig ([`judging`]), and over the files of a run whose first span is cut. The program is the one the checkout's launcher builds, or the one `KESTRIKE_REPLAY_TOOLS` names, as a tree that holds other tools is handed the measured head's. The case's driver, its admission and its stand over a bound volume run on the cell alone.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::super::cell::binding::OwnerLock;
use super::super::cell::commands::lifecycle;
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::{Stopped, Untenured, clock_us};
use super::super::cell::ops::Class;
use super::super::cell::owner::{FORM, Shape};
use super::super::cell::phases::Plan;
use super::super::cell::record::{Ended, SAMPLES};
use super::super::cell::samples::FILE_LIMIT;
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tools::{Tools, sha256_of};
use super::super::io2::measure::AdmittedDir;
use super::ceiling::CEILINGS;
use super::judged::resulted;
use super::measure::{
    CAPTURE, CAPTURE_SAMPLES, Filed, Group, JOURNAL, Judged, LOAD_SAMPLES, Needed, RATE, Stated,
    TARGETED, TIMES, budgeted, cycle_held, entered, filed, finished, judge_form, judge_words,
    lines, published, recorded, reserved, roled, sealed_turned, staged_at, stale, taken,
    tenure_concluded, unsealed, words,
};
use super::run::{Boundary, Measured, Rows};
use super::run_tests::{FIRST_US, Hooked, TAPE, clocked, held, plan, played};
use super::tenure_form;
use super::tenure_tests::Dir;
use crate::bind::fixture::{output_quiet, tools};
use crate::storage::CpuSet;
use crate::storage::owner_fixture::TestPlatform;

/// The kind's word of the cases' lines and records.
pub(super) const KIND: &str = "made";

/// The workload file of the run that the tools' program judges: eight objects of one class, 100 gets a second for eight seconds, half of them misses, so that each span holds near 400 hits and near 400 fills. The judge prints a 99th percentile with its confidence ranks from 368 rows on, and the golden tape's six steady rows give none.
const WORKLOAD: &str = r#"{
  "kind": "made",
  "inputs": [
    {"path": "crates/kestrike-tools/src/measure/bounds.rs", "sha256": "8888888888888888888888888888888888888888888888888888888888888888"},
    {"path": "crates/kestrike-tools/src/measure/fio.rs", "sha256": "9999999999999999999999999999999999999999999999999999999999999999"},
    {"path": "crates/kestrike-tools/src/measure/input.rs", "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
    {"path": "crates/kestrike-tools/src/measure/judge.rs", "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"},
    {"path": "crates/kestrike-tools/src/measure/mod.rs", "sha256": "1111111111111111111111111111111111111111111111111111111111111111"},
    {"path": "crates/kestrike-tools/src/measure/reader.rs", "sha256": "2222222222222222222222222222222222222222222222222222222222222222"},
    {"path": "crates/kestrike-tools/src/measure/samples.rs", "sha256": "7777777777777777777777777777777777777777777777777777777777777777"},
    {"path": "crates/kestrike-tools/src/measure/sha256.rs", "sha256": "3333333333333333333333333333333333333333333333333333333333333333"},
    {"path": "crates/kestrike-tools/src/measure/tape.rs", "sha256": "4444444444444444444444444444444444444444444444444444444444444444"},
    {"path": "crates/kestrike-tools/src/measure/targets.rs", "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"},
    {"path": "crates/kestrike-tools/src/measure/workload.rs", "sha256": "5555555555555555555555555555555555555555555555555555555555555555"},
    {"path": "crates/kestrike-tools/src/tools/measure_judge.rs", "sha256": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"},
    {"path": "crates/kestrike-tools/src/tools/measure_tape.rs", "sha256": "6666666666666666666666666666666666666666666666666666666666666666"}
  ],
  "sizes": {
    "object_bytes": [4096],
    "metadata_bytes": [64],
    "weights": [1],
    "large_object_bytes": 4096,
    "volume_gib": 1,
    "population_objects": 8,
    "keys": "uniform"
  },
  "rates": {
    "concurrency": 2,
    "requests_per_second": 100,
    "miss_share": 0.5,
    "raw_flush": false
  },
  "durations": {
    "steady_s": 8,
    "saturation_s": 1,
    "restart_span_s": 1,
    "refill_cap_s": 60
  },
  "seeds": [6]
}
"#;

/// The plan of [`WORKLOAD`], as the run's caller makes it of that file.
fn wide_plan() -> Plan {
    let shape = Shape {
        bytes: 64 << 20,
        keys: 1024,
        classes: vec![Class {
            metadata: 64,
            body: 4096,
        }],
        concurrency: 2,
        record: None,
        cpus: None,
    };
    let seconds = [8, 1, 1, 60];
    tenure_form::plan(
        shape,
        "made-run-1",
        (8, 100),
        seconds,
        (u64::MAX, FILE_LIMIT),
    )
}

/// Runs the tools' program with `words`, the tool's name first, to its end, and returns its exit code and what it printed on its standard output. The program is the launcher's build of this checkout's tools, or the binary that `KESTRIKE_REPLAY_TOOLS` names.
fn program(words: &[OsString]) -> (i32, String) {
    let tool = words[0].to_str().expect("a tool's name");
    let mut command = tools(tool);
    command.args(&words[1..]);
    let ended = output_quiet(&mut command).expect("the tools' program starts");
    let code = ended.status.code().expect("the tools' program exits");
    let printed = String::from_utf8(ended.stdout).expect("UTF-8");
    if code != 0 {
        eprintln!("{}", String::from_utf8_lossy(&ended.stderr));
    }
    (code, printed)
}

/// One whole run over the simulated rig with what the tools' program made of it: the directory that holds the workload file and the three samples files, the run, and the judge's exit code and output for each file, by the words the case sends it, in the order of the run's files.
pub(super) struct Judging {
    dir: Dir,
    pub(super) ran: Measured,
    pub(super) judged: [(i32, String); 3],
}

/// The names that the cases write a run's three samples files under, in the order of the run's files: the load's, the span "journal"'s and the span "journal-capture"'s.
const NAMES: [&str; 3] = ["load", "journal", "capture"];

/// The texts of the three samples files of `ran`, in that order.
fn texts(ran: &Measured) -> [&str; 3] {
    [ran.load.text(), ran.journal.text(), ran.capture.text()]
}

impl Judging {
    pub(super) fn workload(&self) -> PathBuf {
        self.dir.path().join("workload.json")
    }

    /// The three judge runs as the case takes them, in the order of the run's files.
    pub(super) fn judges(&self) -> [Judged; 3] {
        let named = [
            (&RATE[..], JOURNAL),
            (&TIMES[..], JOURNAL),
            (&TIMES[..], CAPTURE),
        ];
        [0, 1, 2].map(|file| {
            let (code, printed) = &self.judged[file];
            Some(taken((*code, printed), KIND, named[file]))
        })
    }

    /// The judge's run over the file `name` of the directory as a file that holds `filed`.
    fn judge(&self, name: &str, filed: Filed) -> (i32, String) {
        let samples = self.dir.path().join(name);
        program(&judge_words(&self.workload(), &samples, filed))
    }
}

/// Writes [`WORKLOAD`] into `dir` and returns the tape that `measure-tape` prints for that file and its seed.
fn taped(dir: &Dir) -> String {
    let workload = dir.path().join("workload.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    let taped = ["measure-tape", "tape", "--workload"].map(OsString::from);
    let seeded = ["--seed", "6"].map(OsString::from);
    let words = [&taped[..], &[workload.into_os_string()], &seeded[..]].concat();
    let (code, tape) = program(&words);
    assert_eq!(code, 0, "measure-tape");
    tape
}

/// Plays [`WORKLOAD`] over the simulated rig: the tape is the one `measure-tape` prints for the workload file and its seed, the run is the journal tenure's over that tape, the three samples files are the run's writer's, and each is judged apart by `measure-judge` with the words of [`judge_words`] for what the file holds.
pub(super) fn judging() -> Judging {
    let dir = Dir::new();
    let tape = taped(&dir);
    let (ran, _) = played(&wide_plan(), &tape);
    assert_eq!((&ran.cut, &ran.pass_cut), (&None, &None));
    for (name, text) in NAMES.iter().zip(texts(&ran)) {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    let mut judging = Judging {
        dir,
        ran,
        judged: [0, 1, 2].map(|_| (0, String::new())),
    };
    let held = filed(judging.ran.misses);
    judging.judged = [0, 1, 2].map(|file| judging.judge(NAMES[file], held[file]));
    judging
}

/// What `span-judge` printed for the three samples files of one whole run, which the cases that need a judge's lines share, and the reading at which that run's span "journal" began.
fn printed_by_the_judge() -> &'static ([String; 3], u64) {
    static PRINTED: OnceLock<([String; 3], u64)> = OnceLock::new();
    PRINTED.get_or_init(|| {
        let Judging { judged, ran, .. } = judging();
        let codes = judged.each_ref().map(|(code, _)| *code);
        assert_eq!(codes, [0; 3], "span-judge");
        let span = ran.journal.spanned("steady").expect("the span closed");
        (judged.map(|(_, printed)| printed), span.begin_us)
    })
}

/// The lines that the case takes of the judge's run over the samples file `file` of a whole run, by its place among the run's files: those of `measures`, each under its row's id with `suffix`, in the judge's order.
pub(super) fn judged(file: usize, measures: &[&str], suffix: &str) -> Judged {
    let (printed, _) = printed_by_the_judge();
    Some(taken((0, &printed[file]), KIND, (measures, suffix)))
}

/// The three judge runs of a run whose files each judged, as the case takes them, in the order of the run's files.
pub(super) fn all() -> [Judged; 3] {
    [
        judged(0, &RATE, JOURNAL),
        judged(1, &TIMES, JOURNAL),
        judged(2, &TIMES, CAPTURE),
    ]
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

/// The cell's end of a run that its five phases did not make, as far as the case's record and its checker read it: the form, the run, the cycle and the kind, a cut, exit 1, the marks of an end that is not clean as null, and the members that the cell states of its own five phases, which this run makes none of, as the cell states them for a run that made none.
pub(super) fn based() -> Ended {
    let record = json!({
        "form": FORM, "run": "made-run-1", "cycle": 1, "kind": KIND, "cut": "", "exit": 1,
        "measures": 0, "verdict": null, "judge": null, "teardown": null, "unstopped": null,
        "release": null, "limit": null, "samples_sha256": null,
        "opens": [], "gets_reported_from_draining": {"load": {"hit": 0, "other": 0}},
        "payload_writes": {"load": {"commands": 0, "members": 0}},
        "drive_seconds": {"load": []}, "restart_wait_us": null, "journal": "closed",
        "phases": [],
    });
    Ended {
        exit: 1,
        measures: Vec::new(),
        record,
    }
}

/// The run's end that the case states for `ran` with a clean end and the judge runs `judges`, in the order of the run's files, for a run of the golden tape's workload: three requests a second for two seconds over eight objects.
pub(super) fn stated(ran: Option<&Measured>, judges: &[Judged; 3]) -> Ended {
    stated_of(ran, judges, (3, 2, 8))
}

/// The rate, the steady seconds and the population of [`WORKLOAD`].
pub(super) const WIDE: (u64, u64, u64) = (100, 8, 8);

/// The run's end that the case states for `ran` with a clean end and the judge runs `judges`, in the order of the run's files, for a run of a workload of `rate` requests a second for `steady_s` seconds over `population` objects: the digests are those of the texts of the run's samples files whose stretch began, and the cell's own member of the digest of the file at its name states the same as the span "journal"'s.
pub(super) fn stated_of(
    ran: Option<&Measured>,
    judges: &[Judged; 3],
    (rate, steady_s, population): (u64, u64, u64),
) -> Ended {
    let groups = lines(ran, KIND, true, judges.each_ref());
    let begun = |text: &str| text.lines().nth(1).map(|_| sha256_of(text.as_bytes()));
    let digests = ran.map_or([None, None, None], |ran| texts(ran).map(begun));
    let digests = digests.each_ref().map(Option::as_deref);
    let cut = ran.and_then(|ran| ran.cut.as_ref().map(|cut| cut.what.clone()));
    let mut base = based();
    base.record["samples_sha256"] = json!(digests[1]);
    recorded(
        base,
        Stated {
            ran,
            cut: cut.as_deref(),
            groups: &groups,
            digests,
            judged: judges.each_ref(),
            rate,
            steady_s,
            population,
            install_run: 64,
        },
    )
}

/// The tools' judge takes each samples file of a whole run apart, and the run prints its five rows from the judge's own lines. The run is one over the simulated rig, its tape the one `measure-tape` prints, its three files the run's writer's, and the judge the tools' program, run with the words the case sends it: the first file as one that holds the load rows, the second as one that holds the steady rows with the tape's keys, the third as one that holds the steady rows with each miss key raised by the first span's count of misses. The three runs exit 0, each prints the lines of its own phase alone, and the case takes a line of each of its five rows from them and prints the five in its order.
///
/// `measure-judge samples`, the judge of a whole run's one file, refuses each file, as it did: each lacks the rows of the phases that it holds none of. By the roles the judge refuses each file that departs from the tape: the second file with the key of one hit turned to another loaded key, each of the first two files read as the other's, the second file read as one that holds the load as well, and the third file under a shift one above and one below its own and under none, and the second under the third's. Each of those runs exits 1 and prints no line. A case that sent the files to `measure-judge samples` would take no line of any file.
#[test]
fn the_tools_judge_takes_each_file_of_a_whole_run_and_refuses_each_that_departs_from_the_tape() {
    let judging = judging();
    let codes = judging.judged.each_ref().map(|(code, _)| *code);
    assert_eq!(codes, [0; 3], "each file judges");
    let [(_, load), (_, journal), (_, capture)] = &judging.judged;
    let misses = judging.ran.misses;
    assert!(misses >= 368, "{misses} misses give no 99th percentile");
    let judges = [
        Some(taken((0, load), KIND, (&RATE, JOURNAL))),
        Some(taken((0, journal), KIND, (&TIMES, JOURNAL))),
        Some(taken((0, capture), KIND, (&TIMES, CAPTURE))),
    ];
    let groups = lines(Some(&judging.ran), KIND, true, judges.each_ref());
    let rows = [
        "fill-latency-p99-journal",
        "hit-latency-p99-journal",
        "fill-latency-p99-journal-capture",
        "hit-latency-p99-journal-capture",
        "fill-throughput-journal",
    ];
    assert_eq!(printed(&groups), ids(&rows));
    assert_eq!(withheld(&groups), [None; 3]);
    // The judge printed the lines of each file's own phase alone: no line of the saturation, the restart or the refill, the rate from the load's file alone and no time from it.
    for printed in [load, journal, capture] {
        let other = [
            "hit-throughput",
            "first-recovered-hit",
            "origin-load",
            "refill-time",
        ];
        assert!(
            !other.iter().any(|name| printed.contains(name)),
            "{printed}"
        );
    }
    assert!(!journal.contains("fill-throughput"), "{journal}");
    assert!(!capture.contains("fill-throughput"), "{capture}");
    let rate = format!("MEASURE {{\"target\": \"{KIND}.fill-throughput\", ");
    assert!(
        load.lines().count() == 1 && load.starts_with(&rate),
        "{load}"
    );

    let held = filed(misses);
    let refused = |name: &str, filed: Option<Filed>| {
        let samples = judging.dir.path().join(name);
        let workload = judging.workload();
        let words = match filed {
            Some(filed) => judge_words(&workload, &samples, filed).to_vec(),
            None => {
                let whole = ["measure-judge", "samples", "--workload"].map(OsString::from);
                let paths = [
                    workload.into_os_string(),
                    "--samples".into(),
                    samples.into(),
                ];
                [&whole[..], &paths[..]].concat()
            }
        };
        assert_eq!(program(&words), (1, String::new()), "{name} as {filed:?}");
    };
    for name in NAMES {
        refused(name, None);
    }

    let steady = journal_steady(judging.ran.journal.text());
    let hit = steady.iter().find(|line| line.ends_with(",\"hit\"]"));
    let hit = hit.expect("a hit of the span");
    let mut fields: Vec<&str> = hit.split(',').collect();
    let turned = match fields[4] {
        "0" => "1",
        _ => "0",
    };
    fields[4] = turned;
    let text = judging
        .ran
        .journal
        .text()
        .replacen(hit, &fields.join(","), 1);
    assert_ne!(text, judging.ran.journal.text(), "premise: a key is turned");
    std::fs::write(judging.dir.path().join("turned"), text).unwrap();
    refused("turned", Some(held[1]));

    refused("load", Some(held[1]));
    refused("journal", Some(held[0]));
    let with_load = Filed {
        roles: "load,steady",
        shift: 0,
    };
    refused("journal", Some(with_load));
    refused("journal", Some(held[2]));
    for shift in [misses + 1, misses - 1, 0] {
        let shifted = Filed { shift, ..held[2] };
        refused("capture", Some(shifted));
    }
}

/// The rows of the phase `steady` in the samples text `samples`, each as its line.
fn journal_steady(samples: &str) -> Vec<&str> {
    let inside = (samples.lines())
        .skip_while(|line| !line.starts_with("{\"phase\":\"steady\",\"begin_us\":"))
        .skip(1)
        .take_while(|line| line.starts_with('['));
    inside.collect()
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
    let mut wide = all();
    if let Some(Ok(lines)) = &mut wide[1] {
        let other = judged(1, &["hit-latency-p50", "first-recovered-hit"], JOURNAL);
        lines.extend(other.and_then(Result::ok).unwrap_or_default());
    }
    let groups = lines(Some(&ran), KIND, true, wide.each_ref());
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
    let row = |ids: &[String], lines: &[String]| json!({"printed": true, "withheld": null, "targets": ids, "lines": lines});
    let (all, whole) = (ids(&rows), &ended.measures);
    assert_eq!(run["rows"]["journal"], row(&all[..2], &whole[..2]));
    assert_eq!(run["rows"]["capture"], row(&all[2..4], &whole[2..4]));
    assert_eq!(run["rows"]["rate"], row(&all[4..], &whole[4..]));
    let judged = json!({"load": true, "journal": true, "capture": true});
    assert_eq!(run["judged"], judged, "each file's judge ran");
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
    // The polls of the spans, of the pass's end, of the drain behind the run and of the check's read stand apart and sum to the tenure's count.
    let counted = &run["polls"];
    let of = |name: &str| counted[name].as_u64().unwrap_or_else(|| panic!("{name}"));
    assert!(polls > 16 && of("spans") == polls, "{counted}");
    assert_eq!(of("spans") + of("pass_end"), ran.polls);
    assert!(of("pass_end") > 0 && of("check_read") > 0, "{counted}");
    assert_eq!(of("all"), ran.polls + of("drain") + of("check_read"));
    assert_eq!(stretches[2]["released_us"], json!(0));
    let (flown, length) = (&stretches[2]["in_flight_us"], &stretches[2]["length_us"]);
    assert_eq!(flown.as_u64().map(|us| us + 250), length.as_u64());
    let words: Vec<[u64; 3]> = (stretches.iter())
        .map(|span| {
            ["polls_in_flight", "polls_released", "polls_unread"]
                .map(|name| span[name].as_u64().unwrap())
        })
        .collect();
    let under = stretches[2]["polls"].as_u64().unwrap() + 1;
    assert_eq!(words, [[0; 3], [0; 3], [under, 0, 0]]);
    let boundary: Vec<&Value> = (stretches.iter())
        .map(|span| &span["boundary_sealed"])
        .collect();
    assert_eq!(boundary, [&Value::Null, &Value::Null, &json!(1)]);
    // A boundary whose reading of the log failed is stated by its own word, and not as a stretch with no boundary.
    let mut unread = played(&plan(), TAPE).0;
    unread.closed[2].boundary_sealed = Boundary::Unread;
    let unread = stated(Some(&unread), &wide).record;
    let named = &unread["journal_run"]["stretches"][2]["boundary_sealed"];
    assert_eq!(named, &json!("unread"));
    assert!(stretches[0].get("sealed_unwritten_sampled_most").is_some());
    assert!(stretches[0].get("unwritten_most").is_none(), "the old name");
    let opening = &run["opening"];
    assert!(
        opening["leaves_out"]
            .as_str()
            .is_some_and(|text| text.contains("attach"))
    );
    let held = json!({
        "load": {"roles": "load", "shift": 0},
        "journal": {"roles": "steady", "shift": 0},
        "capture": {"roles": "steady", "shift": 2},
    });
    assert_eq!(run["samples_held"], held);
    let digests = texts(&ran).map(|text| sha256_of(text.as_bytes()));
    let [load, journal, capture] = &digests;
    let named = json!({"load": load, "journal": journal, "capture": capture});
    assert_eq!(run["samples_sha256"], named);
    assert_eq!(record["samples_sha256"], json!(journal), "the cell's name");
    // The record leaves out what the cell states of its own five phases, which this run makes none of.
    for unobserved in [
        "opens",
        "gets_reported_from_draining",
        "payload_writes",
        "drive_seconds",
        "restart_wait_us",
        "journal",
        "phases",
    ] {
        assert!(record.get(unobserved).is_none(), "{unobserved}");
        assert!(based().record.get(unobserved).is_some(), "premise");
    }
    assert_eq!(
        (&run["cut_in"], &run["log_open"]),
        (&Value::Null, &json!(true))
    );
    assert_eq!(run["pass"]["intact"], json!(true));
    let held = (&run["pass"]["proven"], &run["pass"]["stage_ended"]);
    assert_eq!(held, (&json!(true), &json!(true)));
    assert_eq!(run["pass"]["ended"], Value::Null);
}

/// A condition that fails withholds the lines of its own group, and the run prints the others. A pass that an unrecorded membership change releases inside the capture span withholds that span's two lines as `released`, a pass in flight for a microsecond less than 95 percent of the span as `share`, and a poll of the span "journal" that read a pass in flight withholds that span's two lines as `flight`; each time the three other lines are printed and the run exits 0. A run that printed whatever its judge handed it would print five lines each time.
#[test]
fn a_condition_that_fails_withholds_its_own_group_and_the_run_prints_the_others() {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (whole, _) = played(&plan, TAPE);
    let judges = all();
    let ended = |ran: &Measured| {
        let groups = lines(Some(ran), KIND, true, judges.each_ref());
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

/// A run whose first span is cut at an early fill prints the load's row from that run's own files, and exits 0. The run is one over the simulated rig, its tape the one `measure-tape` prints for the wide workload: the capture mutex is poisoned a tenth of a second into the span "journal", which closes the log, and the span's next new key is refused at its fill, so the run is cut in that span. The case publishes the run's files under an owner lock as the run does: the load's file whole with a sealed copy, the cut span's file as the cut found it, its phase open behind the refused fill, with no copy, and no file of the span that did not begin. The load's file holds no row of the cut span. The tools' program judges the load's sealed copy by its own role and prints the rate's line, and refuses the cut span's file; the run prints that one row, withholds the cut span as `cut` and the span behind it as `unrun`, and its record states exit 0, the cut, the stretch it fell in and the digests of the two files it published. A run that wrote the load and the first span into one file would hand the judge a file with a part of the span, which the judge refuses whole, and would print no row.
#[test]
fn a_first_span_cut_at_an_early_fill_leaves_the_load_s_row_to_the_run_s_own_files() {
    let dir = Dir::new();
    let tape = taped(&dir);
    let plan = wide_plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let (_, began_us) = printed_by_the_judge();
    let now = Cell::new(FIRST_US);
    let mut rig = Hooked {
        sim: Sim::shaped(&arena, &plan.shape),
        now: &now,
        at_us: began_us + 100_000,
        window_us: 0,
        hook: Some(|storage, _| {
            tenure_form::membership(storage.pool()).unwrap().poison();
        }),
    };
    let ran = clocked(&mut rig, &plan, &tape, &now);
    assert!(rig.hook.is_none(), "premise: the hook ran");
    let cut = ran.cut.as_ref().map_or("", |cut| cut.what.as_str());
    let early = cut.starts_with("journal: fill of key ") && cut.ends_with(" refused");
    assert!(early && ran.cut_in == Some("journal"), "{cut}");
    let sampled = journal_steady(ran.journal.text()).len();
    assert!((3..100).contains(&sampled), "an early fill: {sampled} rows");

    let state = Dir::new();
    let lock = OwnerLock::acquire(state.path()).expect("the owner lock");
    let named = [LOAD_SAMPLES, SAMPLES, CAPTURE_SAMPLES];
    let files = [&ran.load, &ran.journal, &ran.capture];
    let [load, journal, capture] = [0, 1, 2].map(|file| published(&lock, named[file], files[file]));
    let (load_digest, load_copy) = load.expect("the load's file");
    let load_copy = load_copy.expect("a sealed copy of a whole file");
    let (cut_digest, cut_copy) = journal.expect("the cut span's file");
    assert!(cut_copy.is_none(), "no judge reads a cut file");
    assert!(capture.is_none(), "a span that did not begin");
    let at = |name: &str| std::fs::read_to_string(state.path().join(name)).ok();
    assert_eq!(at(LOAD_SAMPLES).as_deref(), Some(ran.load.text()));
    assert_eq!(at(SAMPLES).as_deref(), Some(ran.journal.text()), "as cut");
    assert_eq!(at(CAPTURE_SAMPLES), None);
    let digests = [ran.load.text(), ran.journal.text()].map(|text| sha256_of(text.as_bytes()));
    assert_eq!([load_digest, cut_digest], digests);
    let last = ran.journal.text().lines().last().expect("a row");
    let refused_fill = last.contains(",\"fill\",") && last.ends_with(",\"refused\"]");
    assert!(refused_fill && !ran.journal.whole(), "{last}");
    assert!(ran.load.whole() && journal_steady(ran.load.text()).is_empty());

    let held = filed(ran.misses);
    let workload = dir.path().join("workload.json");
    let (code, rate) = program(&judge_words(&workload, &load_copy.path(), held[0]));
    assert_eq!(code, 0, "the load's file judges by its own role");
    let cut_file = state.path().join(SAMPLES);
    let refused = program(&judge_words(&workload, &cut_file, held[1]));
    assert_eq!(refused, (1, String::new()), "the cut span's file");
    let judges = [Some(taken((0, &rate), KIND, (&RATE, JOURNAL))), None, None];
    let groups = lines(Some(&ran), KIND, true, judges.each_ref());
    assert_eq!(withheld(&groups), [Some("cut"), Some("unrun"), None]);
    assert_eq!(printed(&groups), ids(&["fill-throughput-journal"]));

    let ended = stated(Some(&ran), &judges);
    assert_eq!((ended.exit, ended.measures.len()), (0, 1));
    let (record, run) = (&ended.record, &ended.record["journal_run"]);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(0), &json!(cut)));
    assert_eq!(
        (&run["cut_in"], &run["log_open"]),
        (&json!("journal"), &json!(true))
    );
    assert_eq!(run["rows"]["journal"]["withheld"], json!("cut"));
    assert_eq!(run["rows"]["rate"]["printed"], json!(true));
    let [load, journal] = &digests;
    let named = json!({"load": load, "journal": journal, "capture": null});
    assert_eq!(run["samples_sha256"], named);
}

/// An end that is not clean withholds every line, and a judge run withholds what it touches. With the run's end not clean every group reads `end` and the run exits 1. A judge that refused a samples file withholds the group of that file's stretch as `judge` and leaves the other two groups' lines; a judge that printed no line of the fill's time withholds the span "journal" as `lines` and leaves the rate; a file that no judge ran over reads `unjudged`; and a run that was refused ahead of its tenure reads `unrun` throughout, exits 1 and states its refusal as its cut.
#[test]
fn an_end_that_is_not_clean_and_a_judge_that_refuses_withhold_what_they_touch() {
    let (ran, _) = played(&plan(), TAPE);
    let [load, first, second] = all();
    let over = |ran: Option<&Measured>, clean: bool, first: &Judged, second: &Judged| {
        let groups = lines(ran, KIND, clean, [&load, first, second]);
        (withheld(&groups), printed(&groups).len())
    };
    assert_eq!(over(Some(&ran), true, &first, &second), ([None; 3], 5));
    assert_eq!(
        over(Some(&ran), false, &first, &second),
        ([Some("end"); 3], 0)
    );
    let refused: Judged = Some(Err("the judge refused the samples".to_owned()));
    let judge = [Some("judge"), None, None];
    assert_eq!(over(Some(&ran), true, &refused, &second), (judge, 3));
    let unrated = lines(Some(&ran), KIND, true, [&refused, &first, &second]);
    assert_eq!(withheld(&unrated), [None, None, Some("judge")]);
    let short = judged(1, &[TIMES[1]], JOURNAL);
    let lined = [Some("lines"), None, None];
    assert_eq!(over(Some(&ran), true, &short, &second), (lined, 3));
    let unjudged = [None, Some("unjudged"), None];
    assert_eq!(over(Some(&ran), true, &first, &None), (unjudged, 3));
    assert_eq!(over(None, true, &first, &second), ([Some("unrun"); 3], 0));

    let groups = lines(None, KIND, true, [&None; 3]);
    let unbound = Stated {
        ran: None,
        cut: Some("the limit passed ahead of the bind"),
        groups: &groups,
        digests: [None; 3],
        judged: [&None, &refused, &None],
        rate: 3,
        steady_s: 2,
        population: 8,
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

    // A run that no step cut and that printed no line states what withheld each group as its cut.
    let unjudged = stated(Some(&ran), &[refused.clone(), refused.clone(), refused]);
    let by_what = json!("no line: journal judge, capture judge, rate judge");
    assert_eq!((unjudged.exit, &unjudged.record["cut"]), (1, &by_what));
}

/// The lines of `out`, a run's standard output, that open with `tag`, each without its tag.
fn tagged_in<'o>(out: &'o str, tag: &str) -> Vec<&'o str> {
    let head = format!("{tag} ");
    out.lines()
        .filter_map(|line| line.strip_prefix(&head))
        .collect()
}

/// A seal that fails turns the record's groups ahead of the print. Under the owner lock the record of a whole run is published as the case stated it and the run prints its five lines and the record, with exit 0, and the checker reads the published record as `ok`. With no lock the seal's publication fails: the cell's seal amends the record to exit 1 with no measure, and the case turns each group to withheld by the seal with no id and states the seal as the record's cut, ahead of the print, so the run prints no line and a record that the checker reads as cut. A record that kept its groups as the run selected them would state five printed ids beside no line, and the checker would refuse it with no result.
#[test]
fn a_seal_that_fails_turns_the_record_s_groups_ahead_of_the_print() {
    let (ran, _) = played(&plan(), TAPE);
    let scratch = Dir::new();
    let given = run_words(scratch.path());
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = Inputs::read(&|name| given.get(name).cloned().map(Into::into)).unwrap();
    let ended_by = |locked: bool| {
        let (mut out, held) = (Vec::new(), Cell::new(false));
        let ended = stated(Some(&ran), &all());
        let exit = finished(&inputs, ended, locked, &mut out, || held.set(true));
        assert!(held.get(), "the hold runs behind the print");
        (exit, String::from_utf8(out).expect("text"))
    };

    let (exit, out) = ended_by(true);
    assert_eq!((exit, tagged_in(&out, "MEASURE").len()), (0, 5), "{out}");
    let printed = tagged_in(&out, "RECORD");
    let published = state::read(&state, "cell-record").unwrap();
    assert_eq!(published, Some(format!("{}\n", printed[0])));
    let ok = resulted(printed[0], ("made-run-1", 1), KIND).unwrap();
    assert_eq!(
        (&ok["ok"], &ok["reason_code"]),
        (&json!(true), &Value::Null)
    );

    let (exit, out) = ended_by(false);
    assert_eq!((exit, tagged_in(&out, "MEASURE").len()), (1, 0), "{out}");
    let printed = tagged_in(&out, "RECORD");
    let record: Value = serde_json::from_str(printed[0]).expect("a record");
    let turned = json!({"printed": false, "withheld": "seal", "targets": [], "lines": []});
    for group in ["journal", "capture", "rate"] {
        assert_eq!(record["journal_run"]["rows"][group], turned, "{group}");
    }
    assert_eq!(
        (&record["exit"], &record["measures"]),
        (&json!(1), &json!(0))
    );
    assert_eq!(record["unsynced"], json!("WouldBlock"));
    let cut = json!("seal: the record's publication: WouldBlock");
    assert_eq!(record["cut"], cut);
    let read = resulted(printed[0], ("made-run-1", 1), KIND).unwrap();
    assert_eq!(read["reason_code"], json!("judged:cut"));

    // The groups as the run selected them, beside the amended exit, are what the checker refuses.
    let mut kept = stated(Some(&ran), &all()).record;
    (kept["exit"], kept["measures"]) = (json!(1), json!(0));
    kept["unsynced"] = json!("WouldBlock");
    assert!(resulted(&kept.to_string(), ("made-run-1", 1), KIND).is_err());
    assert!(unsealed(&mut kept), "premise: a record whose seal failed");
    assert_eq!(kept["cut"], cut);
    let mut sealed = stated(Some(&ran), &all()).record;
    let stood = sealed.clone();
    assert!(!unsealed(&mut sealed) && sealed == stood, "a sealed record");
}

/// The groups turn inside the seal's one amendment, and no write of the record follows the seal. The first publication of a whole run's record renames its file in and fails at the directory's sync, the amended publication goes through, and a third publication would fail ahead of its rename and leave the file as it stands. The seal publishes twice and no third time: the record at the name is the amended one with each group turned to withheld by the seal and no id, it is byte for byte the record that the run prints, and the checker reads it as cut. Where the amended publication fails as well, ahead of its rename, the file stays as the first publication left it, and the run prints no row. A seal that turned the groups in a write of its own behind the amendment would meet the third publication's failure and leave the cell's amended record at the name, which states five printed ids beside no measure: the run would print a record that the disk does not hold, and the checker would refuse the disk's.
#[test]
fn the_groups_turn_inside_the_seal_s_one_amendment_and_no_write_follows_it() {
    let (ran, _) = played(&plan(), TAPE);
    let sealed_over = |amended: bool| {
        let (disk, calls) = (RefCell::new(Vec::new()), Cell::new(0));
        let unsynced = || std::io::Error::other("the directory's sync");
        let publish = |line: &[u8]| {
            calls.set(calls.get() + 1);
            let renamed = calls.get() == 1 || (calls.get() == 2 && amended);
            if renamed {
                *disk.borrow_mut() = line.to_vec();
            }
            let ended = match (calls.get(), renamed) {
                (1, _) => Err(unsynced()),
                (_, true) => Ok(()),
                (_, false) => Err(std::io::ErrorKind::PermissionDenied.into()),
            };
            (None, ended)
        };
        let ended = stated(Some(&ran), &all());
        let sealed = sealed_turned(ended, None, publish, |_| false, |_| ());
        let on_disk = String::from_utf8(disk.into_inner()).expect("text");
        (sealed, on_disk, calls.get())
    };

    let (sealed, on_disk, calls) = sealed_over(true);
    assert_eq!(calls, 2, "the seal's two publications and no third");
    assert_eq!((sealed.exit, sealed.measures.len()), (1, 0));
    assert_eq!(on_disk, format!("{}\n", sealed.record), "as printed");
    let record: Value = serde_json::from_str(&on_disk).expect("a record");
    let turned = json!({"printed": false, "withheld": "seal", "targets": [], "lines": []});
    for group in ["journal", "capture", "rate"] {
        assert_eq!(record["journal_run"]["rows"][group], turned, "{group}");
    }
    assert_eq!(
        (&record["exit"], &record["measures"], &record["unsynced"]),
        (&json!(1), &json!(0), &json!("Other"))
    );
    let read = resulted(&on_disk, ("made-run-1", 1), KIND).expect("the disk's record");
    assert_eq!(read["reason_code"], json!("judged:cut"));

    let (sealed, on_disk, calls) = sealed_over(false);
    assert_eq!(calls, 2, "no write behind a failed amendment");
    assert_eq!((sealed.exit, sealed.measures.len()), (1, 0), "no row");
    let whole = stated(Some(&ran), &all());
    assert_eq!(on_disk, format!("{}\n", whole.record), "as it stood");
    assert_eq!(sealed.record["journal_run"]["rows"]["rate"], turned);
}

/// The variables of the cell that the run refuses because its own tenure fixes what they choose, written out here and not taken from the case's list, so that a name dropped from that list is still asked of the case.
const REFUSED: [&str; 9] = [
    "KESTRIKE_CELL_OWNER",
    "KESTRIKE_CELL_COMPARE",
    "KESTRIKE_CELL_ENDS",
    "KESTRIKE_CELL_CLOCK",
    "KESTRIKE_CELL_FILLS_IN_FLIGHT",
    "KESTRIKE_CELL_GETS_IN_FLIGHT",
    "KESTRIKE_CELL_JOURNAL",
    "KESTRIKE_CELL_BODIES",
    "KESTRIKE_CELL_ARRIVAL_US",
];

/// The words that the run refuses are refused by their variables' names ahead of the cell's input check, and so ahead of every read of the state directory and every act on a device. A step gate is refused in the io2 case's words, ahead of a targets file under another class than `candidate`, ahead of each of the nine variables of the cell that choose what this run's own tenure fixes, the pace of a body's fragments among them, which is refused where it is set, whatever its value, ahead of an admitted serial of another form than the kind's: a value with a space, with an `=`, of no character or of 21. A serial of the kind's form is handed on, and an absent serial is handed on as none. Under the class `candidate` a targets file is no refusal, with or without one: the cell's input check asks for it there. Through every one of those reads nothing but the thirteen variables is asked for, and a run that the words refuse asks for none beside them through its whole entry: not for the workload, the state directory or the device. The entry takes those steps ahead of the kind's admission, of the guard of the state directory, of the staging names, of the rule of a state directory and the lifecycle lock, of its question to the tools program, of the cell's admission and of the bind, in that order of its text. It drops the lifecycle lock behind the tenure's conclusion, which holds the release, and behind the hand-back of a bind that did not finish. An entry that read its inputs first would have opened the step gate's descriptors and the workload ahead of the refusal.
#[test]
fn the_words_the_run_refuses_are_refused_ahead_of_the_input_check() {
    let asked = RefCell::new(Vec::new());
    let reader = |given: &[(&str, &str)]| {
        let given: Vec<(String, String)> = (given.iter())
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let asked = &asked;
        move |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            let named = given.iter().find(|(variable, _)| variable == name);
            named.map(|(_, value)| OsString::from(value))
        }
    };
    let over = |given: &[(&str, &str)]| words(&reader(given));
    let (step, targets, serial, class) = (
        "KESTRIKE_CELL_STEP",
        "KESTRIKE_CELL_TARGETS",
        "KESTRIKE_CELL_ADMITTED_SERIAL",
        "KESTRIKE_CELL_CLASS",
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
    for other in ["baseline", "noise", "characterization", "Candidate", ""] {
        let refused = over(&[(class, other), (targets, "/targets")]);
        assert_eq!(refused, Err(TARGETED.to_owned()), "the class {other:?}");
    }
    let candidate = [(class, "candidate"), (targets, "/targets")];
    assert_eq!(over(&candidate), Ok(None), "a candidate's targets file");
    assert_eq!(over(&candidate[..1]), Ok(None), "a candidate with none");
    for other in ["a b", "a=b", "", "123456789012345678901"] {
        let refused = over(&[(serial, other)]).expect_err(other);
        assert!(refused.contains("ADMITTED_SERIAL"), "{other:?}: {refused}");
    }
    for variable in REFUSED {
        for value in ["whole", "scripted", "plan", "250", ""] {
            let refused = over(&[(variable, value), (serial, "a b")]).expect_err(variable);
            let opens = format!("{variable}: this entry gives the variable no meaning");
            assert!(refused.starts_with(&opens), "{value:?}: {refused}");
        }
    }
    let read = || {
        let mut names = asked.take();
        names.sort_unstable();
        names.dedup();
        names
    };
    let mut thirteen: Vec<String> = (REFUSED.iter())
        .chain(&[serial, step, targets, class])
        .map(|name| (*name).to_owned())
        .collect();
    thirteen.sort_unstable();
    assert_eq!(read(), thirteen, "the variables read");

    // The whole entry ahead of the device asks for nothing more where a word refuses the run.
    for given in [
        &[(step, "3,4")][..],
        &[(targets, "/targets")],
        &[(REFUSED[8], "250")],
        &[(serial, "a b")],
    ] {
        assert!(entered(&reader(given)).is_err(), "{given:?}");
        let beside: Vec<String> = (read().into_iter())
            .filter(|name| !thirteen.contains(name))
            .collect();
        assert_eq!(beside, Vec::<String>::new(), "{given:?}");
    }

    let source = include_str!("measure.rs");
    let text_of = |opening: &str| {
        let behind = source.split(opening).nth(1);
        let behind = behind.unwrap_or_else(|| panic!("{opening}"));
        behind.split("\n}\n").next().expect("a body")
    };
    let ordered = |body: &str, order: &[&str]| {
        let at = |call: &&str| body.find(call).unwrap_or_else(|| panic!("{call}"));
        let places: Vec<usize> = order.iter().map(at).collect();
        assert!(places.is_sorted(), "{order:?} at {places:?}");
    };
    let ahead = [
        "words(var)",
        "checked(read)",
        "class_admitted(",
        "budgeted(",
        "reserved(&inputs.state, ",
        "reread(",
    ];
    ordered(text_of("\npub(super) fn entered("), &ahead);
    let entry = [
        "entered(var)",
        "admitted(var, ",
        "AdmittedDir::at(",
        "staged_at(",
        "state_rule(",
        "cycle_held(&guard)",
        "judge_form(",
        "admit(&through, ",
        "bind(&device, ",
        "tenure_concluded(",
        "unwound(&device, ",
        "drop(cycle);",
    ];
    ordered(text_of("\nfn measured("), &entry);
}

/// The tools binary that the cases' program runs: the one that `KESTRIKE_REPLAY_TOOLS` names, or the one that the checkout's launcher built under `target/tools` for the host's triple.
pub(super) fn tools_binary() -> PathBuf {
    if let Some(named) = std::env::var_os("KESTRIKE_REPLAY_TOOLS") {
        return std::path::absolute(named).expect("the named binary's path");
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tools");
    let triples = std::fs::read_dir(&built).expect("the launcher's build directory");
    let binary = |entry: std::io::Result<std::fs::DirEntry>| {
        let binary = entry.ok()?.path().join("debug/kestrike-tools");
        binary.is_file().then_some(binary)
    };
    let mut binaries: Vec<PathBuf> = triples.filter_map(binary).collect();
    assert_eq!(binaries.len(), 1, "one triple's build: {binaries:?}");
    std::fs::canonicalize(binaries.remove(0)).expect("the built binary's path")
}

/// A tools program that holds no tool `span-judge`, the judge of a file by its roles, is refused by its own answer, and the tools of the head that is measured pass. The run asks the program `span-judge --help` through the cell's tool runner, over a sealed image of the program, with the stage file in the state directory. The real program is asked once: its usage text names `--roles` and passes. A stand-in that knows no such tool is asked once: a copy of the shell as the tools program, which runs the checkout's top as a script that answers as the tools program of a head without the tool does, with one line on its error stream and exit 2. It is refused by the tools' variable, with the tool that it lacks. A program that exits 0 behind the usage text of `measure-judge`, which names no `--roles`, and one that prints nothing, are refused in the same words. A run that asked nothing would bind, run both spans and release, and find behind its release that its tools judge neither file.
#[test]
fn a_tools_program_without_the_judge_s_roles_is_refused_by_its_own_usage_text() {
    let scratch = Dir::new();
    let given = run_words(scratch.path());
    std::fs::create_dir(scratch.path().join("state")).unwrap();
    let inputs = Inputs::read(&|name| given.get(name).cloned().map(Into::into)).unwrap();
    let asked = |inputs: &Inputs, program: &Path| {
        let tools = Tools::pinned(program).expect("a tools program");
        let mut now = clock_us;
        let limit_us = clock_us().expect("the clock") + 60_000_000;
        judge_form((inputs, &tools), (&mut now, limit_us))
    };

    // The real program prints its lines of the judge by the words the cases send it; it is asked its usage text by the run's own call.
    let help = ["span-judge", "--help"].map(OsString::from);
    let (code, text) = program(&help);
    assert_eq!(roled((code, &text)), Ok(()), "the program's own answer");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let real = Inputs {
        top: std::fs::canonicalize(top).expect("the checkout's top"),
        ..inputs.clone()
    };
    assert_eq!(asked(&real, &tools_binary()), Ok(()), "the real program");

    let script = "echo 'kestrike-tools: no tool is named span-judge' >&2\nexit 2\n";
    std::fs::write(&inputs.top, script).unwrap();
    let refused = asked(&inputs, &inputs.tools).expect_err("a stand-in with no such tool");
    let opens = "KESTRIKE_CELL_TOOLS: the tools program lacks the tool span-judge with --roles";
    assert!(refused.starts_with(opens), "{refused}");
    assert!(!refused.contains('\n'), "one line: {refused}");
    let left: Vec<_> = std::fs::read_dir(&inputs.state).unwrap().collect();
    assert!(left.is_empty(), "the stage file is removed: {left:?}");

    assert_eq!(roled((2, &text)), Err(refused.clone()), "another exit");
    let whole =
        "usage: measure-judge samples --workload FILE --samples FILE [--targets FILE] [--gets]";
    assert_eq!(
        roled((0, whole)),
        Err(refused.clone()),
        "another usage text"
    );
    assert_eq!(roled((0, "")), Err(refused), "no text");
}

/// The workload file of the cases that run the cell's input check: the cell's own cases' workload, eight objects at three requests a second for two seconds.
const CELL_WORKLOAD: &str = r#"{"kind":"made","inputs":[],
"sizes":{"object_bytes":[4096,1048576],"metadata_bytes":[64,256],"weights":[0,1],"large_object_bytes":1048576,
"volume_gib":1,"population_objects":8,"keys":"uniform"},
"rates":{"concurrency":2,"requests_per_second":3,"miss_share":0.25,"raw_flush":false},
"durations":{"steady_s":2,"saturation_s":1,"restart_span_s":3,"refill_cap_s":60},"seeds":[6,5]}"#;

/// The variables of a baseline's run that the cell's input check takes, over `scratch`, a directory of the case's own: the workload file and a copy of the shell that the case owns, as the check's hold of a tools program asks, stand in it, and the state directory is a name in it.
fn run_words(scratch: &Path) -> HashMap<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let at = |name: &str| scratch.join(name).to_str().expect("UTF-8").to_owned();
    std::fs::write(scratch.join("workload.json"), CELL_WORKLOAD).unwrap();
    std::fs::copy("/bin/sh", scratch.join("sh")).unwrap();
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(scratch.join("sh"), mode).unwrap();
    let pairs = [
        ("RUN", "made-run-1".to_owned()),
        ("CYCLE", "1".to_owned()),
        ("DEVICE", "/dev/nvme1n1".to_owned()),
        ("BYTES", "1073741824".to_owned()),
        ("STATE", at("state")),
        ("LIMIT_S", "600".to_owned()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", at("workload.json")),
        ("SEED", "6".to_owned()),
        (
            "COMMIT",
            "0123456789abcdef0123456789abcdef01234567".to_owned(),
        ),
        ("TOOLS", at("sh")),
        ("TOP", at("script")),
        ("CLASS", "baseline".to_owned()),
    ];
    (pairs.into_iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), value))
        .collect()
}

/// Runs `run` on a thread of its own that is held to the three lowest CPUs below the driver's bound on which the caller may run, as the cell's input check takes its CPU pair from such a set; the caller keeps its own mask.
fn on_low_cpus<T: Send>(run: impl FnOnce() -> T + Send) -> T {
    let bound = usize::try_from(spdk_sys::RTE_MAX_LCORE).unwrap();
    let permitted = CpuSet::current().unwrap();
    let low: Vec<usize> = (permitted.cpus().filter(|&cpu| cpu < bound))
        .take(3)
        .collect();
    assert!(low.len() >= 2, "premise: two CPUs below {bound}: {low:?}");
    let masked = move || {
        CpuSet::from_cpus(&low).unwrap().apply_current().unwrap();
        run()
    };
    std::thread::scope(|scope| match scope.spawn(masked).join() {
        Ok(ran) => ran,
        Err(panic) => std::panic::resume_unwind(panic),
    })
}

/// The variables of a run that the cell's input check takes, with the class and the targets file of `class`: a baseline's run names no targets file, and a candidate's names `targets`.
fn given_as(
    whole: &HashMap<String, String>,
    class: &str,
    targets: Option<&Path>,
) -> HashMap<String, String> {
    let mut given = whole.clone();
    given.insert("KESTRIKE_CELL_CLASS".to_owned(), class.to_owned());
    if let Some(targets) = targets {
        let path = targets.to_str().expect("UTF-8").to_owned();
        given.insert("KESTRIKE_CELL_TARGETS".to_owned(), path);
    }
    given
}

/// What the entry's steps ahead of the device give for `given`: the class that the cell's input check read, the digest of the sealed copy of a targets file, and whether the checked inputs name such a copy; or what refused the run.
fn entered_with(given: &HashMap<String, String>) -> Result<(String, Option<String>, bool), String> {
    on_low_cpus(|| {
        let entered = entered(&|name| given.get(name).cloned().map(Into::into))?;
        let inputs = &entered.checked.inputs;
        let sealed = inputs.targets.is_some();
        Ok((inputs.class.clone(), entered.targets_sha256, sealed))
    })
}

/// The words of a candidate's run and those of a baseline's each pass the entry's steps ahead of the device: the words it refuses, the cell's own input check, the class, the limit and the reserved name. The candidate names a targets file, which the cell's check asks for under that class: the entry hands it on, and the check seals a copy whose digest the entry keeps for `RECORD`. The baseline names none and keeps no digest. A candidate with no targets file is refused by the cell's check under the variable's name, and a baseline or a noise run that names one by the entry's own words, so neither class runs with the other's words. An entry that refused the variable under every class, as the cell's check asks for it under one, would start no run of the class `candidate`.
#[test]
fn a_candidate_s_words_and_a_baseline_s_each_pass_the_entry_ahead_of_the_device() {
    let scratch = Dir::new();
    let whole = run_words(scratch.path());
    let targets = scratch.path().join("targets.json");
    std::fs::write(&targets, b"a candidate's targets").unwrap();
    let digest = sha256_of(b"a candidate's targets");

    let baseline = entered_with(&given_as(&whole, "baseline", None));
    assert_eq!(baseline, Ok(("baseline".to_owned(), None, false)));
    let candidate = entered_with(&given_as(&whole, "candidate", Some(&targets)));
    assert_eq!(candidate, Ok(("candidate".to_owned(), Some(digest), true)));

    let unset = entered_with(&given_as(&whole, "candidate", None));
    let unset = unset.expect_err("a candidate with no targets file");
    assert!(unset.starts_with("KESTRIKE_CELL_TARGETS"), "{unset}");
    assert_ne!(unset, TARGETED, "the cell's check refuses it");
    for class in ["baseline", "noise"] {
        let named = entered_with(&given_as(&whole, class, Some(&targets)));
        assert_eq!(named, Err(TARGETED.to_owned()), "{class}");
    }
}

/// A limit below what the run needs by its own plan is refused ahead of the device, by the limit's variable, with each part of the need. The parts of the kind's run, 1,000 requests a second for 300 seconds: 180 seconds for the opening's wait at its bound, 299.999 seconds to the last due row of each span, and 30 seconds for the pass's end, 809.998 seconds in all, so 809 seconds are refused and 810 pass, and 500 seconds, which the cell's own check of the limit takes, are refused. The entry holds its own run to the same rule: the cases' workload, three requests a second for two seconds, needs 213,333,332 microseconds, so a limit of 213 seconds is refused and one of 214 passes. A run under a limit below its need works for the time it is given and loses its rows to the limit in its second span.
#[test]
fn a_limit_below_what_the_run_needs_by_its_plan_is_refused_ahead_of_the_device() {
    let kind = Plan {
        rate: 1000,
        steady_s: 300,
        ..plan()
    };
    let needed = Needed::of(&kind).expect("the kind's parts");
    let parts = Needed {
        opening_us: 180_000_000,
        spans_us: [299_999_000; 2],
        pass_end_us: 30_000_000,
    };
    assert_eq!((needed, needed.sum_us()), (parts, Some(809_998_000)));
    assert_eq!(budgeted(810, &kind), Ok(()));
    for short in [809, 500, 1] {
        let refused = budgeted(short, &kind).expect_err("a short limit");
        let opens = format!("KESTRIKE_CELL_LIMIT_S: {short} s are fewer than the 809998000 us");
        assert!(refused.starts_with(&opens), "{refused}");
        for part in [
            "180000000 us for the opening",
            "299999000 us and 299999000 us",
            "30000000 us for the pass's end",
        ] {
            assert!(refused.contains(part), "{part}: {refused}");
        }
    }

    let scratch = Dir::new();
    let whole = run_words(scratch.path());
    let limited = |limit_s: &str| {
        let mut given = whole.clone();
        given.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), limit_s.to_owned());
        entered_with(&given).map(|(class, ..)| class)
    };
    assert_eq!(limited("214"), Ok("baseline".to_owned()));
    let refused = limited("213").expect_err("a short limit");
    let opens = "KESTRIKE_CELL_LIMIT_S: 213 s are fewer than the 213333332 us";
    assert!(refused.starts_with(opens), "{refused}");
}

/// An entry that stands at the staging name of one of the run's four published files refuses the run ahead of its admission, by that name, and stays: the load's samples file's, the first span's, the second span's and the record's, whether the entry is a file with bytes, an empty file, a directory or a link. A directory with none of them, and entries at the files' own names, which the run retires or replaces, refuse nothing. The cell's publication refuses a staging name that links another file than the one it wrote, so a run that began beside such an entry would work through both spans and publish no file at that name.
#[test]
fn an_entry_at_a_staging_name_of_the_run_s_files_refuses_the_run_and_stays() {
    let state = Dir::new();
    assert_eq!(staged_at(state.path()), None);
    for name in [
        "cell-samples-load",
        "cell-samples",
        "cell-samples-capture",
        "cell-record",
    ] {
        std::fs::write(state.path().join(name), b"an earlier run's").unwrap();
    }
    assert_eq!(staged_at(state.path()), None, "the files' own names");
    for name in [
        "cell-samples-load.tmp",
        "cell-samples.tmp",
        "cell-samples-capture.tmp",
        "cell-record.tmp",
    ] {
        let at = state.path().join(name);
        let stood = Some(name.to_owned());
        std::fs::write(&at, b"another writer's").unwrap();
        assert_eq!(staged_at(state.path()), stood, "a file with bytes");
        assert_eq!(std::fs::read(&at).unwrap(), b"another writer's", "it stays");
        std::fs::write(&at, b"").unwrap();
        assert_eq!(staged_at(state.path()), stood, "an empty file");
        std::fs::remove_file(&at).unwrap();
        std::fs::create_dir(&at).unwrap();
        assert_eq!(staged_at(state.path()), stood, "a directory");
        std::fs::remove_dir(&at).unwrap();
        std::os::unix::fs::symlink("nowhere", &at).unwrap();
        assert_eq!(staged_at(state.path()), stood, "a link that leads nowhere");
        std::fs::remove_file(&at).unwrap();
        assert_eq!(staged_at(state.path()), None, "{name} removed");
    }
}

/// The run holds the cell's lifecycle lock of its guarded state directory from its take to the drop of what the take returned. While it is held, the cell's own take by the directory's name, which a start, fill, check, stop or measure of the cell makes, is refused as one that would block, and a second take through the guard is refused with the io2 case's word of a busy directory, by the state's variable. Behind the drop the cell's take passes. A take that opened the lock file and locked nothing would leave the cell's commands free to adopt the binding that the run can still release.
#[test]
fn the_run_s_lifecycle_lock_holds_out_the_cell_s_commands_until_it_is_dropped() {
    let state = Dir::new();
    let guard = AdmittedDir::at(state.path()).expect("the run's guard");
    let busy =
        |taken: std::io::Result<std::fs::File>| taken.map(drop).map_err(|error| error.kind());
    let cycle = cycle_held(&guard).expect("a directory that no command holds");
    assert_eq!(
        busy(lifecycle(state.path())),
        Err(std::io::ErrorKind::WouldBlock),
        "a command of the cell"
    );
    let again = cycle_held(&guard).map(drop);
    assert_eq!(
        again,
        Err("KESTRIKE_CELL_STATE: another start, fill, check, stop or measure of this state directory runs".to_owned())
    );
    drop(cycle);
    assert_eq!(busy(lifecycle(state.path())), Ok(()), "behind the drop");
    // A lock that a command of the cell holds refuses the run in the same words.
    let command = lifecycle(state.path()).expect("a command's take");
    assert_eq!(cycle_held(&guard).map(drop), again);
    drop(command);
    assert_eq!(cycle_held(&guard).map(drop), Ok(()));
}

/// An input that stands at or below a name the run publishes a samples file of its own under, in the state directory, is refused by its variable: the capture span's name and the load's, each name itself, the name with `.tmp` behind it, a path below it, and a link elsewhere that leads to it. The name of the first span's file, which the cell's own check reserves, a longer name that opens with one of the two, and one of the two in another directory are no refusal, and a variable with no path is passed over. A run that took such an input would judge a file that its own publication replaces.
#[test]
fn an_input_at_a_samples_file_s_name_of_the_run_s_own_is_refused_by_its_variable() {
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
    assert_eq!(given(at(LOAD_SAMPLES)), workload);
    assert_eq!(given(at("cell-samples-load.tmp")), workload);
    assert_eq!(given(at(LOAD_SAMPLES).join("below")), workload);
    assert_eq!(given(at("cell-samples")), None);
    assert_eq!(given(at("cell-samples-captured")), None);
    assert_eq!(given(at("cell-samples-loaded")), None);
    assert_eq!(given(elsewhere.path().join(CAPTURE_SAMPLES)), None);
    assert_eq!(given(elsewhere.path().join(LOAD_SAMPLES)), None);

    for name in [CAPTURE_SAMPLES, LOAD_SAMPLES] {
        std::fs::write(at(name), b"a run's samples").unwrap();
        let link = elsewhere.path().join("a-link");
        std::os::unix::fs::symlink(at(name), &link).unwrap();
        assert_eq!(given(link.clone()), workload, "through a link");
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_file(at(name)).unwrap();
    }
}

/// The load's and the second span's samples file that an earlier run left in the state directory are removed ahead of the run, so a run that publishes none leaves none of another run's to be read as its own. No entry at either name is no refusal. An entry there that is no regular file, a directory here, is another writer's: it refuses the run and stays, and the earlier run's file at the other name stays with it.
#[test]
fn an_earlier_run_s_own_samples_files_are_removed_and_another_entry_refuses_the_run() {
    let state = Dir::new();
    assert_eq!(stale(state.path()), Ok(()), "no entry");
    for name in [LOAD_SAMPLES, CAPTURE_SAMPLES] {
        state::publish(state.path(), name, b"an earlier run's samples").unwrap();
    }
    assert_eq!(stale(state.path()), Ok(()));
    let stands = |name: &str| state.path().join(name).exists();
    assert!(!stands(LOAD_SAMPLES) && !stands(CAPTURE_SAMPLES), "removed");
    let name = state.path().join(CAPTURE_SAMPLES);
    state::publish(state.path(), LOAD_SAMPLES, b"an earlier run's samples").unwrap();
    std::fs::create_dir(&name).unwrap();
    let refused = format!("{CAPTURE_SAMPLES}: no regular file");
    assert_eq!(stale(state.path()), Err(refused));
    assert!(name.is_dir(), "another writer's entry stays");
    assert!(stands(LOAD_SAMPLES), "nothing is removed beside it");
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
