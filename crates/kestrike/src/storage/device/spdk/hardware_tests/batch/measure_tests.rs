//! `measure` without a device: the refusals ahead of any act, the kind's gate, the record of a run that ran whole and of no other, the command's status, the command's text beside the cell's, and the cell's frame over the batch's bench.

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::super::cell::binding::{
    self, Binder, Check, Host, Manifest, OwnerLock, Record, Recorded, Resolved, Unbound, attached,
};
use super::super::cell::commands::own_euid;
use super::super::cell::device::{Bound, Sessions, no_iommu_allowed, state_of};
use super::super::cell::measure::{
    Claim, Device, Left, Reads, Steps, Stopped, Tenures, Untenured, begun, ebs, kind_gate,
    resealed, tenure_dir, tenures,
};
use super::super::cell::measure_tests::{filter_premise, on_low_cpus, unread_affinity};
use super::super::cell::owner::{Cpus, Cut, ENGINE_BUDGET, Opened, Refused};
use super::super::cell::record::{Binding, IDENTITY, RECORD, SAMPLES, identity};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::super::cell::tools::children_awaited;
use super::given::given;
use super::given_tests::{EBS, EBS_SHA256, Inputs, held_refusal, on_a_thread, pair};
use super::judged_tests::{self, opened};
use super::measure::{Closing, REFUSAL, admitted, bound, measured, probed, recorded, sealed};
use super::record;
use super::requests::{Hits, Row};
use super::run::{self, Bench};
use super::run_tests::{Entry, Scratch, Swapped, batch, entries};
use crate::bind::fixture::Live;
use crate::exact_child::{self, ExactChild};
use crate::native::Environment;
use crate::oracle::guard_tests::tokens;
use crate::storage::owner_fixture::TestPlatform;

/// The standing admission behind a count of its calls: the gate asks it once for each run that reaches the binder.
fn counted(made: &Cell<u32>) -> impl Fn(Binder) -> Result<Box<dyn Steps>, String> + '_ {
    move |binder| {
        made.set(made.get() + 1);
        ebs(binder)
    }
}

/// A missing variable, an unknown row, a refused count, the hits' word in another case, an unset admitted serial, the empty word in its place and a shape path that is relative exit 2 ahead of any act: `given` refuses each, the binder is never asked and the state directory is not made. An input that is the entry at a kept name of a state directory that stands exits 2 the same way, with that directory's one entry as it stood. Each row holds the refusal the command returned with its exit 2, by the reason the command said its usage text under: the name of the row's own variable. A command that took the row's inputs would be refused further on, as one that is not root, in other words. The case runs in a child of its own, since `measured` sets the process's dispositions of two signals. The parent sets the disposition of a child's end to the default ahead of the child, as the cell's cases with a child do, so a test executable that was started with that signal ignored still collects the child. The child runs the command through the cell's `on_low_cpus`, on a thread of the three lowest permitted CPUs below the driver's lcore bound, or of both where two qualify: the command reads its thread's CPUs ahead of its first variable, and returns a variable's refusal only behind a pair that the driver's lcore bound admits.
#[test]
fn a_missing_variable_and_an_unknown_row_exit_2_ahead_of_any_device_act() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::measure_tests::",
        "a_missing_variable_and_an_unknown_row_exit_2_ahead_of_any_device_act",
    );
    assert_eq!(children_awaited(), Ok(()));
    let refusals = || {
        let worded = |short: &str, value: &str, rule: &str| {
            Some(format!("KESTRIKE_CELL_{short}: {value}: {rule}"))
        };
        let unset = |short: &str| Some(format!("KESTRIKE_CELL_{short} is not set"));
        let refused = [
            (Inputs::new("ebs").without("ROW"), unset("ROW")),
            (Inputs::new("ebs").without("SEED"), unset("SEED")),
            (Inputs::new("ebs").without("FILLS"), unset("FILLS")),
            (Inputs::new("ebs").without("HITS"), unset("HITS")),
            (
                Inputs::new("ebs").without("ADMITTED_SERIAL"),
                unset("ADMITTED_SERIAL"),
            ),
            (
                Inputs::new("ebs").with("ADMITTED_SERIAL", ""),
                worded(
                    "ADMITTED_SERIAL",
                    "",
                    "the serial of the admitted volume, not empty",
                ),
            ),
            (Inputs::new("ebs").without("WORKLOAD"), unset("WORKLOAD")),
            (Inputs::new("ebs").without("STATE"), unset("STATE")),
            (
                Inputs::new("ebs").with("ROW", "load"),
                worded("ROW", "load", "fill or hit"),
            ),
            (
                Inputs::new("ebs").with("FILLS", "0"),
                Some("KESTRIKE_CELL_FILLS: 0: 1 to 16777216".to_owned()),
            ),
            (
                Inputs::new("ebs").with("HITS", "EACH"),
                worded("HITS", "EACH", "1 to 16777216, or the word each"),
            ),
            (
                Inputs::new("ebs").with("SHAPE", "shape.json"),
                worded("SHAPE", "shape.json", "an absolute path"),
            ),
        ];
        for (inputs, refusal) in refused {
            assert!(given(&inputs.var(), pair()).is_err(), "the inputs' refusal");
            let made = Cell::new(0);
            REFUSAL.set(None);
            assert_eq!(measured(&inputs.var(), &counted(&made)), 2);
            assert_eq!(REFUSAL.take(), refusal, "the refusal returned");
            assert_eq!(made.get(), 0, "the binder is not asked");
            assert!(!inputs.state().exists(), "the state directory is not made");
        }
        for short in ["WORKLOAD", "WC_MANIFEST"] {
            let inputs = Inputs::new("ebs");
            let file = inputs.dir().join("workload.json");
            std::fs::create_dir(inputs.state()).unwrap();
            let kept = inputs.state().join("cell-record");
            std::fs::hard_link(&file, &kept).unwrap();
            let inputs = inputs.with(short, &file);
            let made = Cell::new(0);
            REFUSAL.set(None);
            assert_eq!(measured(&inputs.var(), &counted(&made)), 2, "{short}");
            let route = "a path that leads to the file the input check opened, by no entry the state directory keeps";
            assert_eq!(
                REFUSAL.take(),
                worded(short, file.to_str().unwrap(), route),
                "{short}: the refusal returned"
            );
            assert_eq!(made.get(), 0, "{short}: the binder is not asked");
            let left: Vec<_> = std::fs::read_dir(inputs.state()).unwrap().collect();
            assert!(kept.exists() && left.len() == 1, "{short}: the entry stays");
        }
    };
    crate::exact_child::run(id, Duration::from_secs(60), || on_low_cpus(refusals));
}

/// A refused read of the thread's CPUs exits 2 ahead of the first variable. The case runs in a child of its own, as the case of a variable's refusal does. The child runs the command on a thread whose every read of its permitted CPUs fails, over variables that `given` takes whole: the command returns 2 under the read's own reason, asks for no variable and no binder, and the state directory is not made. A refusal of `startable` leaves by the same arm, whose place ahead of `given` the text case of the command holds. The read fails under the cell's affinity filter, so the parent holds the cell's premise ahead of the child: on a host that refuses a seccomp filter the case starts no child and reports as not run.
#[test]
fn a_refused_read_of_the_thread_s_cpus_exits_2_ahead_of_the_first_variable() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::measure_tests::",
        "a_refused_read_of_the_thread_s_cpus_exits_2_ahead_of_the_first_variable",
    );
    if !crate::exact_child::is_child(id)
        && let Err(premise) = filter_premise(Duration::from_secs(60))
    {
        eprintln!("skipped: {premise}");
        return;
    }
    assert_eq!(children_awaited(), Ok(()));
    let unread = || {
        let inputs = Inputs::new("ebs");
        let whole = given(&inputs.var(), pair()).map(drop);
        assert_eq!(whole, Ok(()), "premise: the inputs are whole");
        let answer = unread_affinity();
        assert_eq!(answer, Some(libc::EINVAL), "premise: the filter's answer");
        let (made, asked) = (Cell::new(0), Cell::new(0));
        let var = inputs.var();
        let counting = |name: &str| {
            asked.set(asked.get() + 1);
            var(name)
        };
        REFUSAL.set(None);
        assert_eq!(measured(&counting, &counted(&made)), 2);
        let reason = "recovery-cpus: the read of the thread's permitted CPUs: InvalidInput";
        assert_eq!(REFUSAL.take().as_deref(), Some(reason));
        assert_eq!(asked.get(), 0, "no variable is read");
        assert_eq!(made.get(), 0, "the binder is not asked");
        assert!(!inputs.state().exists(), "the state directory is not made");
    };
    crate::exact_child::run(id, Duration::from_secs(60), || on_a_thread(unread));
}

/// A workload file whose kind is not `ebs` is refused by the cell's gate under the cell's admission, with the gate's words and exit 2, and so is an ENI. The gate refuses the kind word that `given` read of each such file behind one call of the admission, admits `ebs`, and refuses an ENI with the admission unasked; `bound` returns the gate's status with nothing written.
#[test]
fn a_workload_of_another_kind_is_refused_by_the_standing_gate_with_nothing_written() {
    let gate = |inputs: &Inputs| {
        let given = given(&inputs.var(), pair()).unwrap();
        let (state, made) = (&given.base.state, Cell::new(0));
        let var = inputs.var();
        let gated = kind_gate(&var, Host::system(), state, &given.kind, &counted(&made));
        (given, gated.err(), made.get())
    };
    for word in ["nvme", "io2", "made"] {
        let inputs = Inputs::new(word);
        let (given, gated, asked) = gate(&inputs);
        assert_eq!((given.kind.as_str(), gated, asked), (word, Some(2), 1));
        let made = Cell::new(0);
        let status = bound(&inputs.var(), Host::system(), &given, &counted(&made));
        assert_eq!((status, made.get()), (2, 1), "{word}");
        assert!(
            !inputs.state().exists(),
            "{word}: the state directory is not made"
        );
        let words = format!("kind {word}: the measure command attaches ebs alone");
        assert_eq!(attached(word), Err(words));
    }
    assert_eq!(attached("ebs"), Ok(()));
    let (given, gated, asked) = gate(&Inputs::new("ebs"));
    assert_eq!((given.kind.as_str(), gated, asked), ("ebs", None, 1));
    let inputs = Inputs::new("ebs").with("ENI", "eni-0");
    let (given, gated, asked) = gate(&inputs);
    assert_eq!((gated, asked), (Some(2), 0), "an ENI");
    let made = Cell::new(0);
    let status = bound(&inputs.var(), Host::system(), &given, &counted(&made));
    assert_eq!((status, made.get()), (2, 0), "an ENI");
    assert!(!inputs.state().exists());
}

const LINES: [&str; 2] = [
    "BATCH {\"row\": \"hit\", \"seed\": 7, \"count\": 64, \"concurrency\": 8}",
    "WORK 0a1b2c3d",
];

/// The record of a run that ran whole holds the row, the seed, the two counts, the concurrency, the word, the reason code and the format version of the open ahead of the counted work, the two lines as printed, the shipped tick, the kind word and the SHA-256 of the workload file, and the shape the run was given, and no other member. A run with no shape record states the six values of the harness's default at its concurrency of 8, and no digest; a run with the record of the `ebs` members states that record's values and the SHA-256 of its file. A run whose record states `best_fit` or `hold_full` true states that flag among the values: each flag has a row of its own, whose file states that one, so a line that drops one true flag fails at that flag's row.
#[test]
fn the_record_of_a_whole_run_holds_the_stated_members() {
    /// The members of [`EBS`] and `best_fit` true as a shape file holds them, one line with no line feed, and the SHA-256 of those bytes as `sha256sum` gives it.
    const BEST_FIT: (&str, &str) = (
        r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1,"best_fit":true}"#,
        "73e20f1564ec513ee22d98a715e398792f8a448bba99978e78dd10a776a413c3",
    );
    /// The members of [`EBS`] and `hold_full` true, and the SHA-256 of those bytes, likewise.
    const HOLD_FULL: (&str, &str) = (
        r#"{"read_ops":8,"read_commands":8,"read_ahead":0,"buffer_bytes":262144,"table_depth":16,"metadata_commands":1,"hold_full":true}"#,
        "8308e67d86075746cb573a09161d74a5f596c112cc7b348cf9a25d494e40a206",
    );
    let state = std::path::Path::new("/var/lib/kestrike/batch");
    let default = serde_json::json!({
        "read_ops": 8,
        "read_commands": 4,
        "read_ahead": 0,
        "buffer_bytes": 16384,
        "table_depth": 8,
        "metadata_commands": 1,
    });
    let ebs = serde_json::json!({
        "read_ops": 8,
        "read_commands": 8,
        "read_ahead": 0,
        "buffer_bytes": 262144,
        "table_depth": 16,
        "metadata_commands": 1,
        "sha256": EBS_SHA256,
    });
    let best_fit = serde_json::json!({
        "read_ops": 8,
        "read_commands": 8,
        "read_ahead": 0,
        "buffer_bytes": 262144,
        "table_depth": 16,
        "metadata_commands": 1,
        "best_fit": true,
        "sha256": BEST_FIT.1,
    });
    let hold_full = serde_json::json!({
        "read_ops": 8,
        "read_commands": 8,
        "read_ahead": 0,
        "buffer_bytes": 262144,
        "table_depth": 16,
        "metadata_commands": 1,
        "hold_full": true,
        "sha256": HOLD_FULL.1,
    });
    let parsed = |file: &str| super::super::cell::shape::Record::parse(file.as_bytes()).unwrap();
    let (file, best, held) = (parsed(EBS), parsed(BEST_FIT.0), parsed(HOLD_FULL.0));
    for (row, open, named, shape) in [
        (Row::Hit, Opened::Warm, None, &default),
        (Row::Hit, Opened::Warm, Some(&file), &ebs),
        (Row::Fill, Opened::Cold, None, &default),
        (Row::Fill, Opened::Cold, Some(&file), &ebs),
        (Row::Hit, Opened::Warm, Some(&best), &best_fit),
        (Row::Fill, Opened::Cold, Some(&held), &hold_full),
    ] {
        let (batch, work) = judged_tests::lines(row);
        // The printed line is spelled as no rebuild from the batch's members spells it, so the record holds the line as printed.
        let printed = batch.replace(": ", ":").replace(", ", ",");
        assert_ne!(printed, batch, "premise: another spelling");
        let lines = [printed, work.to_owned()];
        let mut given = judged_tests::given(row, state);
        given.batch.shape.record = named.cloned();
        let open = opened(open);
        let closing = Closing {
            cut: None,
            open: Some(&open),
            first: None,
            lines: &lines,
            teardown: None,
            unreleased: None,
            late: false,
        };
        for shipped_tick in [false, true] {
            let line = sealed(&given, &closing, shipped_tick).unwrap();
            let record: Value = serde_json::from_str(line.strip_suffix('\n').unwrap()).unwrap();
            let expected = serde_json::json!({
                "row": row.word(),
                "seed": 7,
                "fills": 24,
                "hits": 64,
                "concurrency": 8,
                "open": open.open.word(),
                "reason_code": "Open",
                "format_version": crate::storage::recovery::BLOCK_VERSION,
                "batch": lines[0],
                "work": lines[1],
                "shipped_tick": shipped_tick,
                "workload": {"kind": "ebs", "sha256": "5".repeat(64)},
                "shape": shape,
            });
            assert_eq!(record, expected, "{row:?}");
        }
    }
}

/// The record of a whole run of row `hit` with a count of 64 hits of 24 fills, at seed 7 and concurrency 8, behind a warm open at the harness's default shape: the members in the order of their names with no space between them, the `BATCH` line as printed inside its string, and one line feed behind the object. `VERSION` stands in the place of the open's format version, the one number the case takes from the build. The line holds no member `hit_keys`.
const COUNTED: &str = concat!(
    r#"{"batch":"BATCH {\"row\": \"hit\", \"seed\": 7, \"count\": 64, \"concurrency\": 8}","#,
    r#""concurrency":8,"fills":24,"format_version":VERSION,"hits":64,"open":"warm","#,
    r#""reason_code":"Open","row":"hit","seed":7,"#,
    r#""shape":{"buffer_bytes":16384,"metadata_commands":1,"read_ahead":0,"read_commands":4,"read_ops":8,"table_depth":8},"#,
    r#""shipped_tick":false,"work":"WORK 0a1b2c3d","#,
    r#""workload":{"kind":"ebs","sha256":"5555555555555555555555555555555555555555555555555555555555555555"}}"#,
    "\n",
);

/// The line of a run with a count of hits is the stored line [`COUNTED`], byte for byte: a line that gains a member, loses one, or spells or places one otherwise fails here.
#[test]
fn the_record_of_a_run_with_a_count_of_hits_is_the_stored_line_byte_for_byte() {
    let given = judged_tests::given(Row::Hit, Path::new("/var/lib/kestrike/batch"));
    let line = record::line(&given, &opened(Opened::Warm), (LINES[0], LINES[1]), false);
    let version = crate::storage::recovery::BLOCK_VERSION.to_string();
    assert_eq!(line, COUNTED.replace("VERSION", &version));
}

/// The record of a whole run with the word `each` over 24 fills, at seed 7 and concurrency 8 and the harness's default shape, written out by hand as [`COUNTED`] is: its `BATCH` line states the 24 fills as the row's count, its `hits` are its `fills`, and the member `hit_keys` stands by its name between `format_version` and `hits`. `ROW`, `OPEN` and `VERSION` stand in the places of the row's word, of the open's word and of the open's format version.
const EACH: &str = concat!(
    r#"{"batch":"BATCH {\"row\": \"ROW\", \"seed\": 7, \"count\": 24, \"concurrency\": 8}","#,
    r#""concurrency":8,"fills":24,"format_version":VERSION,"hit_keys":"each","hits":24,"open":"OPEN","#,
    r#""reason_code":"Open","row":"ROW","seed":7,"#,
    r#""shape":{"buffer_bytes":16384,"metadata_commands":1,"read_ahead":0,"read_commands":4,"read_ops":8,"table_depth":8},"#,
    r#""shipped_tick":false,"work":"WORK 0a1b2c3d","#,
    r#""workload":{"kind":"ebs","sha256":"5555555555555555555555555555555555555555555555555555555555555555"}}"#,
    "\n",
);

/// The record of a run with the word `each` states the count of its fills as its hits and names the word in the member `hit_keys`, for either row: the line made of such a run's inputs and of the `BATCH` line it prints, which states the 24 fills, is the stored line [`EACH`], byte for byte. So a record that states another count as its hits, or that lacks the member, fails here.
#[test]
fn the_record_of_a_run_with_the_word_each_states_its_fills_as_its_hits_and_names_the_word() {
    let state = Path::new("/var/lib/kestrike/batch");
    let version = crate::storage::recovery::BLOCK_VERSION.to_string();
    for (row, open) in [(Row::Hit, Opened::Warm), (Row::Fill, Opened::Cold)] {
        let mut given = judged_tests::given(row, state);
        given.batch.hits = Hits::Each;
        let word = row.word();
        let printed = format!(
            "BATCH {{\"row\": \"{word}\", \"seed\": 7, \"count\": 24, \"concurrency\": 8}}"
        );
        let line = record::line(&given, &opened(open), (&printed, LINES[1]), false);
        let stored = (EACH.replace("ROW", word))
            .replace("OPEN", open.word())
            .replace("VERSION", &version);
        assert_eq!(line, stored, "{row:?}");
    }
}

/// The record of a whole run that read its fills back holds both opens and its four lines: it is the stored line [`EACH`] of row `fill` with the members `blank`, `read` and `read_open` in the places of their names, and no other change. A run with the word whose `READ` is unprinted has no record, and neither has a run with a count that printed the four lines.
#[test]
fn the_record_of_a_run_that_read_its_fills_back_names_both_opens_and_its_read_line() {
    let mut given = judged_tests::given(Row::Fill, Path::new("/var/lib/kestrike/batch"));
    given.batch.hits = Hits::Each;
    let printed = LINES[0].replace("hit", "fill").replace("64", "24");
    let read = "READ 89abcdef 278528 0 0";
    let lines = ["BLANK 24", &printed, LINES[1], read].map(str::to_owned);
    let (cold, warm) = (opened(Opened::Cold), opened(Opened::Warm));
    let whole = Closing {
        cut: None,
        open: Some(&warm),
        first: Some(&cold),
        lines: &lines,
        teardown: None,
        unreleased: None,
        late: false,
    };
    let version = crate::storage::recovery::BLOCK_VERSION.to_string();
    let members = format!(r#""read":"{read}","read_open":"warm","reason_code""#);
    let stored = (EACH.replace("ROW", "fill"))
        .replace("OPEN", "cold")
        .replace("VERSION", &version)
        .replace(r#""reason_code""#, &members)
        .replace(r#"8}","#, r#"8}","blank":"BLANK 24","#);
    assert_eq!(sealed(&given, &whole, false), Ok(stored));
    let unread = Closing {
        lines: &lines[..3],
        ..whole
    };
    let unprinted = || Err(vec!["cut: a line is unprinted".to_owned()]);
    assert_eq!(sealed(&given, &unread, false), unprinted());
    given.batch.hits = Hits::Drawn(64);
    assert_eq!(sealed(&given, &whole, false), unprinted(), "with a count");
}

/// A run that did not run whole has no record: a refusal ahead of the frame or a cut, an unprinted line, an open that gave no record, a failed teardown step, a refused release and a passed limit each leave the run's flaws in place of the record's line.
#[test]
fn a_run_that_did_not_run_whole_has_no_record() {
    let given = judged_tests::given(Row::Hit, std::path::Path::new("/var/lib/kestrike/batch"));
    let both = LINES.map(str::to_owned);
    let warm = opened(Opened::Warm);
    let sound = Closing {
        cut: None,
        open: Some(&warm),
        first: None,
        lines: &both,
        teardown: None,
        unreleased: None,
        late: false,
    };
    assert!(sealed(&given, &sound, false).is_ok());
    let unreleased = Some("no release behind an unproven driver stop");
    let flawed = [
        (
            Closing {
                cut: Some("the limit passed ahead of the bind"),
                open: None,
                lines: &[],
                ..sound
            },
            vec!["cut: the limit passed ahead of the bind"],
        ),
        (
            Closing {
                cut: Some("hit: get of key 3 miss"),
                lines: &both[..1],
                ..sound
            },
            vec!["cut: hit: get of key 3 miss"],
        ),
        (
            Closing {
                lines: &both[..1],
                ..sound
            },
            vec!["cut: a line is unprinted"],
        ),
        (
            Closing {
                open: None,
                ..sound
            },
            vec!["cut: no open ahead of the counted work"],
        ),
        (
            Closing {
                teardown: Some("the arena stayed held"),
                ..sound
            },
            vec!["teardown: the arena stayed held"],
        ),
        (
            Closing {
                unreleased,
                ..sound
            },
            vec!["release: no release behind an unproven driver stop"],
        ),
        (
            Closing {
                late: true,
                ..sound
            },
            vec!["the command passed its limit"],
        ),
        (
            Closing {
                cut: Some("hit: get of key 3 miss"),
                teardown: Some("a driver's stop is unproven"),
                unreleased,
                late: true,
                ..sound
            },
            vec![
                "cut: hit: get of key 3 miss",
                "teardown: a driver's stop is unproven",
                "release: no release behind an unproven driver stop",
                "the command passed its limit",
            ],
        ),
    ];
    for (closing, flaws) in flawed {
        let flaws: Vec<String> = flaws.into_iter().map(str::to_owned).collect();
        assert_eq!(sealed(&given, &closing, true), Err(flaws));
    }
}

/// The command's status is 0 exactly where the record is published: the line of a whole run is published at the record's name in the held state directory with status 0, and a flawed run, a state directory that is not held and a refused publication each give status 1 and publish nothing.
#[test]
fn the_status_is_0_exactly_where_the_record_is_published() {
    let scratch = Scratch::new();
    let (dir, name) = (scratch.path(), record::name("batch-7", 4));
    let line = "{\"row\": \"hit\"}\n".to_owned();
    let flawed = Err(vec!["cut: limit".to_owned()]);
    assert_eq!(recorded(Some(dir), &name, flawed), 1, "a flawed run");
    assert_eq!(recorded(None, &name, Ok(line.clone())), 1, "no held lock");
    assert_eq!(state::read(dir, &name).unwrap(), None, "nothing published");
    assert_eq!(recorded(Some(dir), &name, Ok(line.clone())), 0);
    assert_eq!(state::read(dir, &name).unwrap(), Some(line.clone()));
    let other = record::name("batch-7", 5);
    std::fs::create_dir(dir.join(&other)).unwrap();
    assert_eq!(recorded(Some(dir), &other, Ok(line)), 1, "a refused name");
    assert!(state::read(dir, &other).ok().flatten().is_none());
}

const STANDING: &str = include_str!("../cell/measure.rs");
const STANDING_BENCH: &str = include_str!("../cell/device.rs");
const OWN: &str = include_str!("measure.rs");

/// The text of one item of `source` from `from` to the line `end`, which closes its body, with space and comments dropped.
fn body(source: &str, from: &str, end: &str) -> String {
    let at = source.find(from).unwrap_or_else(|| panic!("{from}"));
    let text = &source[at..];
    tokens(&text[..text.find(end).expect("the body's end")]).concat()
}

/// The places of `calls` in `text`, each of which stands there, in rising order.
fn ordered(text: &str, calls: &[&str]) {
    let places: Vec<usize> = (calls.iter())
        .map(|call| text.find(call).unwrap_or_else(|| panic!("{call}")))
        .collect();
    assert!(
        places.windows(2).all(|pair| pair[0] < pair[1]),
        "{places:?}"
    );
}

/// Each stretch's rig is the rig the cell's bench gives the five phases: the body of the batch's `over` for the cell's bench is, token for token, the body of the cell's own `over`, from the guard of an unproven stop to the members the bench takes back, and the two differ in the runner they hand the rig to alone. The guard is the cell's own function, and it opens the draw as it opens the stretch; the draw, the admitted directory and the held path are the cell's sessions' own. The module holds no frame of its own: the command calls the cell's `tenures`.
#[test]
fn each_stretch_runs_over_the_rig_of_the_cell_s_bench() {
    let end = "\n    }\n";
    let over = "    fn over<C: FnMut() -> Option<u64>>(";
    let standing = body(STANDING_BENCH, over, end);
    assert!(standing.contains("(self.sessions.drawn,self.started)=(authorities,started);ended"));
    assert!(standing.contains("let(lock,authorities)=self.sessions.lent();letmutrig=Spdk{lock,"));
    assert!(standing.contains("->Result<(),Cut>{self.stopped()?;let(lock,authorities)="));
    assert_eq!(body(OWN, over, end), standing);
    assert_eq!(OWN.matches(over).count(), 1, "one bench of the module");
    let guard = "    pub(crate) fn stopped(&self) -> Result<(), Cut> {";
    assert_eq!(STANDING_BENCH.matches(guard).count(), 1, "the cell's guard");
    assert!(!OWN.contains("fn stopped("), "no guard of the module's own");
    let draw = "    fn draw(&mut self, opens: usize)";
    let drawn = body(OWN, draw, end);
    let cell =
        "fndraw(&mutself,opens:usize)->Result<(),Cut>{self.stopped()?;self.sessions.draw(opens)";
    assert_eq!(
        (drawn.as_str(), body(STANDING_BENCH, draw, end).as_str()),
        (cell, cell)
    );
    let admits = body(OWN, "    fn admits(&mut self, dir: &Path)", end);
    assert!(admits.ends_with("{self.sessions.admits(dir)"), "{admits}");
    let held = body(OWN, "    fn held(&mut self)", end);
    assert!(held.ends_with("{self.sessions.held()"), "{held}");
    assert!(OWN.contains("impl<'a> Bench<'a> for Bound<'a, '_> {"));
    for frame in ["fn tenures", "fn driven", "AbortOnUnwind", "Deferred"] {
        assert!(!OWN.contains(frame), "{frame}: the frame is the cell's");
    }
}

/// Behind a stretch that left a driver's stop unproven the cell's bench makes no further act for the batch: a run over it is cut by the guard ahead of its zeroing, with no open and no line, and a draw is refused with the queue as it stood. A draw that is refused for its count leaves no session of an earlier draw queued, as the cell's sessions leave none. The bench stands over an environment that makes no native call, a heap arena and the owner lock of a scratch directory. The batch's limit has passed: a stretch that the guard let through would be cut at its limit ahead of any call on its rig, so the case makes no native call where the guard fails, and reads that cut in the unproven one's place.
#[test]
fn the_cell_s_bench_behind_an_unproven_stop_refuses_every_stretch_and_draw() {
    let scratch = Scratch::new();
    let mut lock = OwnerLock::acquire(scratch.path()).unwrap();
    let mut batch = batch(Row::Hit, 7, (24, 64), 8);
    batch.limit_us = 0;
    let arena = batch.shape.arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let mut bench = Bound {
        sessions: Sessions::new(&mut lock),
        env: &env,
        arena: &arena,
        serial: String::new(),
        run: "batch-7".to_owned(),
        cycle: 4,
        bytes: batch.shape.bytes,
        depth: batch.shape.values().table_depth,
        tick: batch.shape.tick(),
        bounded: false,
        budget: ENGINE_BUDGET,
        unstopped: true,
        io: None,
        started: Vec::new(),
    };
    bench.sessions.drawn = VecDeque::from([Err(Refused::new("an earlier draw's"))]);
    let unproven = Cut::unproven("a driver's stop is unproven");
    let mut out = Vec::new();
    let ran = run::sent(&mut bench, scratch.path(), &batch, || Some(0), &mut out);
    assert_eq!(ran.cut.as_ref(), Some(&unproven));
    assert!(ran.opens.is_empty() && ran.lines.is_empty() && out.is_empty());
    assert_eq!(bench.draw(1), Err(unproven));
    let queued = bench.sessions.drawn.len();
    assert_eq!(queued, 1, "the guard stands ahead of the queue");
    bench.unstopped = false;
    assert_eq!(bench.draw(usize::MAX), Err(Cut::new("sessions")));
    assert!(
        bench.sessions.drawn.is_empty(),
        "no session of the earlier draw"
    );
}

/// The case holds the callback of SPDK's log ahead of every other act of `command`: `command` is the hold, the queued run, the hold's drop and the status, under one safety note, and the case alone calls it. `measured` reads the CPUs of its thread, and holds them to the driver's lcore bound, ahead of the inputs' check, which takes the pair into the shape, and ahead of `bound`, which hands the shape to the environment's start. Directly ahead of `bound` stands the gate of the cell's measure command: a caller that is not root, or that is not in the host's PID namespace, gets the usage text.
#[test]
fn the_command_holds_the_log_ahead_of_the_run() {
    let command = body(OWN, "\nfn command(", "\n}\n");
    let code =
        "{letheld=unsafe{HeldLog::begin()};letexit=queued(||measured(var,kind));drop(held);exit";
    assert!(command.ends_with(code), "{command}");
    let at = OWN.find("\nfn command(").unwrap();
    let lines: Vec<&str> = OWN[at..].lines().skip(2).take(2).collect();
    assert!(lines[0].starts_with("    // SAFETY: "), "{}", lines[0]);
    assert_eq!(lines[1], "    let held = unsafe { HeldLog::begin() };");
    assert_eq!(OWN.matches("unsafe").count(), 1);
    assert_eq!(
        OWN.matches("command(").count(),
        2,
        "the item and its one call"
    );
    let case = body(OWN, "\nfn measure() {", "\n}\n");
    let ended = "{entered();std::process::exit(command(&|name|std::env::var_os(name),&ebs));";
    assert!(case.ends_with(ended), "{case}");
    let measured = body(OWN, "\npub(super) fn measured(", "\n}\n");
    ordered(
        &measured,
        &[
            "limits_as_errors().and_then(|()|children_awaited())",
            "letpair=matchcpus().and_then(|pair|startable(&pair).map(|()|pair)){",
            "Ok(pair)=>pair,Err(reason)=>returnusage(&reason),};",
            "letgiven=matchgiven(var,pair){Ok(given)=>given,Err(reason)=>returnusage(&reason),};",
            concat!(
                "lethost=Host::system();ifown_euid()!=0||!host.in_initial_pid_namespace()",
                ".is_ok_and(|own|own){returnusage(\"\");}bound(var,host,&given,kind)",
            ),
        ],
    );
    let root = "usage(\"measure runs as root in the host's PID namespace\")";
    assert_eq!(OWN.matches(root).count(), 1, "{root}");
    assert!(
        measured.ends_with("bound(var,host,&given,kind)"),
        "{measured}"
    );
    assert_eq!(OWN.matches("bound(var, host, ").count(), 1, "one call");
}

/// The command binds as the cell's measure command does and ends as it does: the gate under the kind word of the workload file, the manifest's read, the state directory, the admission under the state directory's lifecycle lock, the checks ahead of the bind, the bind, the cell's frame over the standing frame's inputs, the release behind the close, the unwinding of a refused bind, the hold behind an unproven stop and the parting stand in both commands in one order. The batch makes that admission through its own `admitted`, whose probe holds the inputs to the locked directory ahead of the device's read, hands the cell's `admitted_alone` that probe, and returns the inputs' refusal in its own words and not behind the device's variable; the later check of the inputs stands in `bound` ahead of the retirement of an earlier run's record, so the module calls `held_inputs` at those two places. The device's read that `bound` hands that admission is `probed`, the cell's `device_of` with the serial the caller admitted, and the module imports no probe that compares nothing. Both keep the lifecycle lock until the tenure's run holds the owner lock, where the run's first act drops it, and drop it behind the conclusion where no tenure ran; both hand the frame the device and inode of the admitted directory, and both advance the store past the last session an open took, which the frame does for them. The record is published once, behind the release, from the line that `sealed` gives a whole run alone, and the command's status is the publication's. The command starts neither the tape, the tools image nor the judge. The compared text holds no literal, so the claim's refusal is also held as the source writes it: the state directory's variable and the words the command says under it stand there once. The claim is made once in `bound`, directly behind `begun` as in the cell's command, and its name stands there five times, in its statement, in the read of its device and inode for the frame and in the call of the cell's `resealed`, which returns the lock the record is published under: a second claim, a drop of the claim or a move of it changes a count. The module calls `resealed` once and acquires no owner lock itself. The counts read the source's tokens and observe no descriptor.
#[test]
fn the_command_binds_and_releases_in_the_standing_command_s_order() {
    let end = "\n}\n";
    let standing = body(STANDING, "\nunsafe fn measured(", end);
    let own = body(OWN, "\npub(super) fn bound(", end);
    let calls = [
        "kind_gate(var,host,",
        "Manifest::read(",
        "settled(",
        "letbegan=begun(&binding::held_state(&lock),&device,left);letclaim=matchClaim::of(&lock){",
        "matchbegan.and_then(|()|timely(&mutnow,limit_us,&device,lock))",
        "approved(&manifest,device.step)?",
        "bind(&device,manifest,&*binder,lock,clock,",
        "letof=Tenures{",
        "|{drop(cycle.take());letran=",
        "ran.opens.iter().filter_map(|open|open.session).max();",
        "tenures(&of,",
        "concluded(ran,",
        "release(&device.serial,Some(&binding),&*binder,||limit_us)",
        "};drop(cycle);",
        "mark_written(",
        "parted(sealing",
    ];
    ordered(&standing, &calls);
    ordered(&own, &calls);
    ordered(&standing, &["settled(", "admitted_alone(", "begun("]);
    let admission = "let(cycle,Admitted{device,lock,left})=matchadmitted(given,0,probed(given,&*binder)){Ok(admitted)=>admitted,Err(status)=>returnstatus,};";
    ordered(&own, &["settled(", admission, "begun("]);
    let probed = body(OWN, "\npub(super) fn probed<", end);
    let compared = "move|lock|device_of(&given.base,Some(&given.admitted_serial),binder,lock)";
    assert!(probed.ends_with(compared), "{probed}");
    assert_eq!(OWN.matches("device_of(").count(), 1, "one probe");
    let admitted = body(OWN, "\npub(super) fn admitted(", end);
    ordered(
        &admitted,
        &[
            "letprobe=|lock:&OwnerLock|{letheld=held_inputs(given,&binding::held_state(lock));",
            "held.inspect_err(|reason|refused.set(Some(reason.clone())))?;device(lock)};",
            "letadmitted=admitted_alone(&given.base,owner,probe);",
            "matchrefused.take(){Some(reason)=>Err(usage(&reason)),None=>admitted.map_err(|reason|usage(&reason)),}",
        ],
    );
    assert_eq!(OWN.matches("admitted_alone(").count(), 1, "one admission");
    assert_eq!(OWN.matches("= held_inputs(").count(), 2, "the two checks");
    let frame = "use super::super::cell::measure::{";
    let imported = body(OWN, frame, "\n};\n");
    assert!(
        imported.contains(",tenures,"),
        "the cell's frame: {imported}"
    );
    assert!(
        imported.contains(",device_of,") && !imported.contains(",device,"),
        "the probe that compares the serial alone: {imported}"
    );
    assert!(standing.contains("kind_gate(var,host,&inputs.state,&workload.kind,kind)"));
    assert!(own.contains("kind_gate(var,host,&given.base.state,&given.kind,kind)"));
    let of = "letof=Tenures{state:&base.state,admitted:claim.dir(),binding:&binding,shape:&batch.shape,scope:(&base.run,base.cycle),limit_us,boot:&device.boot,binder:&*binder,};";
    assert!(own.contains(of), "{own}");
    let stated = of
        .replace("&base.state", "&inputs.state")
        .replace("&batch.shape", "&plan.shape")
        .replace("(&base.run,base.cycle)", "(&inputs.run,inputs.cycle)")
        .replace("limit_us,boot", "limit_us:plan.limit_us,boot");
    assert!(standing.contains(&stated), "{stated}");
    assert!(own.contains("tenures(&of,&mutio,&mutcustody,run,last)"));
    assert!(standing.contains("tenures(&of,&mutprovenance.io,&mutcustody,run,last)"));
    for text in [&standing, &own] {
        for kept in [
            "letmutcycle=Some(cycle);",
            "drop(cycle.take());",
            "drop(cycle);",
        ] {
            assert_eq!(text.matches(kept).count(), 1, "{kept}");
        }
    }
    let unwound = "unwound(&device,standing,&*binder,limit_us)";
    assert_eq!(
        (
            standing.matches(unwound).count(),
            own.matches(unwound).count()
        ),
        (1, 1)
    );
    ordered(
        &own,
        &[
            admission,
            "ifletErr(reason)=held_inputs(given,&binding::held_state(&lock)){returnusage(&reason);}",
            "ifletErr(reason)=record::retired(&binding::held_state(&lock),&name){returnusage(",
            "letbegan=begun(",
            "letclaim=matchClaim::of(&lock){Ok(claim)=>claim,Err(error)=>{let(variable,kind)=(Reader::name(\"\"),error.kind());returnusage(&format!(\"\"));}};",
            "matchbegan.and_then(",
            "lines=ran.lines;",
            "opens:ran.opens,",
            "cut:ran.cut,",
            "concluded(ran,",
            "};drop(cycle);letsealing=resealed(&base.state,&claim,&mutcustody);",
            "letheld=sealing.as_ref().map(binding::held_state);",
            "cut:match&ran{Ok(ran)=>ran.cut.as_ref().map(|cut|cut.what.as_str()),Err(refused)=>Some(refused),},",
            "open:ran.as_ref().ok().and_then(|ran|ran.opens.last()),",
            "lines:&lines,",
            "teardown:teardown.as_deref(),",
            "unreleased:released.as_ref().err().map(String::as_str),",
            "late:!inside(clock_us(),limit_us),",
            "letshipped_tick=warm_cycle::install_run()==SHIPPED_INSTALL_RUN;",
            "letexit=recorded(held.as_deref(),&name,sealed(given,&closing,shipped_tick),);",
            "ifunproven{letsealed_in=held.as_deref().unwrap_or(&base.state);letstate=stopped_in(custody.as_ref(),sealed_in);",
            "mark_written(",
            "parted(sealing.or(custody),unstopped);exit",
        ],
    );
    let refused = "let (variable, kind) = (Reader::name(\"STATE\"), error.kind());";
    assert_eq!(OWN.matches(refused).count(), 1, "{refused}");
    let words = "\"{variable}: the directory the admission lock holds: {kind:?}\"";
    assert_eq!(OWN.matches(words).count(), 1, "{words}");
    assert_eq!(own.matches("Claim::of(").count(), 1, "one claim");
    assert_eq!(own.matches("claim").count(), 5, "the claim's uses: {own}");
    assert_eq!(OWN.matches("resealed(").count(), 1, "one publication lock");
    assert_eq!(
        OWN.matches("OwnerLock::acquire(").count(),
        0,
        "no lock by a name"
    );
    assert_eq!(OWN.matches("install_run()").count(), 1);
    let parting = "parted(sealing.or(custody),unstopped);";
    assert!(standing.contains(parting), "{standing}");
    assert!(own.ends_with(&format!("{parting}exit")), "{own}");
    let recorded = body(OWN, "\npub(super) fn recorded(", end);
    ordered(
        &recorded,
        &[
            "sealed.and_then(|line|",
            "Some(dir)=>record::published(dir,name,&line),",
            "None=>Err(",
            "i32::from(written.is_err())",
        ],
    );
    assert!(recorded.ends_with("i32::from(written.is_err())"));
    assert_eq!(OWN.matches("record::published(").count(), 1);
    assert_eq!(OWN.matches("recorded(").count(), 2, "the item and its call");
    assert_eq!(OWN.matches("state::publish(").count(), 0);
    for absent in ["taped(", "Tools", "judged(", "runnable("] {
        assert!(!own.contains(absent), "{absent}");
    }
}

/// The name of the claim mark, which the cell's admission removes where it stands abandoned as a file of one link.
const CLAIM_MARK: &str = "cell-identity.tmp";
const SERIAL: &str = "vol0123456789abcdef0";
const NODE: &str = "nvme9n1";

/// A read of the device that succeeds, for a case's admission: it counts its calls in `read` and gives a volume that holds the inputs' bytes, at the binding step `step`.
fn device_read(
    read: &Cell<u32>,
    step: Binding,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + '_ {
    move |_| {
        read.set(read.get() + 1);
        Ok(Device {
            serial: SERIAL.to_owned(),
            namespace: NODE.to_owned(),
            size: u64::MAX,
            step,
            bound: None,
            resolved: None,
            boot: BOOT.to_owned(),
        })
    }
}

/// A directory of mode 0700 at `dir`, as the admission asks of a state directory.
fn private_dir(dir: &Path) {
    std::fs::create_dir(dir).unwrap();
    std::fs::set_permissions(dir, PermissionsExt::from_mode(0o700)).unwrap();
}

/// What a case holds of one entry, read with no link followed: its device, its inode, its count of links and its bytes.
fn entry_of(path: &Path) -> (u64, u64, u64, Vec<u8>) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    let bytes = std::fs::read(path).unwrap();
    (meta.dev(), meta.ino(), meta.nlink(), bytes)
}

/// An input whose one name, by the time of the admission, is the claim mark's name in the directory the admission locks is refused inside the admission, ahead of the device's read, and keeps its entry. The fixture passes the first gate over an input at that name in a directory beside the state directory; that directory then takes the state path, ahead of the admission's lock. The command's admission, the cell's `admitted_alone` under the case's own user with a device's read that would succeed, ends with the command's status 2 under the input's variable, in the words of the inputs' check and not behind the device's variable; the device is not read; and the entry stands with its device, inode, one link and bytes. The rows hold the workload file and the manifest, each for the two roads on which the admission removes an abandoned mark: a fresh bind, with no identity record, and a standing identity record that matches the run's. An admission that left the check out would read the device, unlink the entry as an abandoned mark and return the admitted lock.
#[test]
fn an_input_at_the_claim_mark_s_name_in_the_locked_directory_is_refused_ahead_of_the_device_s_read()
{
    for (short, file) in [
        ("WORKLOAD", "workload.json"),
        ("WC_MANIFEST", "wc-manifest"),
    ] {
        for standing in [false, true] {
            let row = format!("{short}, a standing identity {standing}");
            let inputs = Inputs::new("ebs");
            let (state, taking) = (inputs.state(), inputs.dir().join("taking"));
            private_dir(&state);
            private_dir(&taking);
            let input = taking.join(CLAIM_MARK);
            std::fs::rename(inputs.dir().join(file), &input).unwrap();
            let inputs = inputs.with(short, &input);
            let given = given(&inputs.var(), pair()).expect("premise: the first gate passes");
            if standing {
                let line = identity(&given.base, SERIAL, NODE);
                std::fs::write(taking.join(IDENTITY), line).unwrap();
            }
            // The directory that holds the input takes the state path, behind the first gate and ahead of the admission's lock.
            std::fs::rename(&state, inputs.dir().join("aside")).unwrap();
            std::fs::rename(&taking, &state).unwrap();
            let mark = state.join(CLAIM_MARK);
            let stood = entry_of(&mark);
            assert_eq!(stood.2, 1, "{row}: premise: a file of one link");
            let read = Cell::new(0);
            let step = match standing {
                true => Binding::Reuse,
                false => Binding::Bind,
            };
            REFUSAL.set(None);
            let ended = admitted(&given, own_euid(), device_read(&read, step));
            assert_eq!(ended.err(), Some(2), "{row}: the command's status");
            let named = held_refusal(short, &input).err();
            assert_eq!(REFUSAL.take(), named, "{row}: the refusal");
            assert_eq!(read.get(), 0, "{row}: the device is not read");
            assert_eq!(entry_of(&mark), stood, "{row}: the entry stays");
        }
    }
}

/// The other side of the inputs' check inside the admission: an abandoned claim mark that is no input is still removed. The state directory holds a file of one link at the mark's name, and the inputs stand where the first gate read them. The command's admission passes, reads the device once, removes the mark and claims the directory for the run: the identity record holds the run's line.
#[test]
fn an_abandoned_claim_mark_that_is_no_input_is_still_removed_by_the_admission() {
    let inputs = Inputs::new("ebs");
    let state = inputs.state();
    private_dir(&state);
    std::fs::write(state.join(CLAIM_MARK), "a cut claim\n").unwrap();
    let given = given(&inputs.var(), pair()).expect("premise: the first gate passes");
    let read = Cell::new(0);
    REFUSAL.set(None);
    let ended = admitted(&given, own_euid(), device_read(&read, Binding::Bind));
    assert_eq!((ended.err(), REFUSAL.take()), (None, None), "the admission");
    assert_eq!(read.get(), 1, "the device is read once");
    let gone = std::fs::symlink_metadata(state.join(CLAIM_MARK)).map(drop);
    let gone = gone.map_err(|error| error.kind());
    assert_eq!(gone, Err(std::io::ErrorKind::NotFound), "the mark");
    let line = identity(&given.base, SERIAL, NODE);
    assert_eq!(state::read(&state, IDENTITY).unwrap(), Some(line));
}

/// The node of the one volume that [`noded`] shows.
const SHOWN: &str = "nvme1n1";

/// A host of the case's own under `root` that shows one EBS volume: the controller `nvme1` at the address 0000:00:1f.0 with the namespace [`SHOWN`] of 64 GiB, whose serial reads `serial` in the controller's attribute and under the node's name, each padded to 20 bytes as the kernel shows a serial. The tree holds what the cell's probe reads of a node that is yet to be bound and what the binder's resolution of the serial reads.
fn noded(root: &Path, serial: &str) -> Host {
    let host = Host::rooted(root, "i-0123456789abcdef0", BOOT);
    let written = |path: std::path::PathBuf, text: String| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let sys = host.sys();
    let pci = sys.join("bus/pci/devices/0000:00:1f.0");
    written(pci.join("vendor"), "0x1d0f\n".to_owned());
    written(pci.join("device"), "0x8061\n".to_owned());
    let class = sys.join("class/nvme/nvme1");
    written(class.join("serial"), format!("{serial:<20}\n"));
    let model = "Amazon Elastic Block Store";
    written(class.join("model"), format!("{model:<40}\n"));
    std::os::unix::fs::symlink(&pci, class.join("device")).unwrap();
    let namespace = class.join(SHOWN);
    written(namespace.join("nsid"), "1\n".to_owned());
    let sectors = (64u64 << 30) / 512;
    written(namespace.join("size"), format!("{sectors}\n"));
    let block = namespace.join("queue/logical_block_size");
    written(block, "512\n".to_owned());
    let node = sys.join("block").join(SHOWN).join("device/serial");
    written(node, format!("{serial:<20}\n"));
    host
}

/// What the command's admission left over a state directory of the case's own: its status where it was refused, the refusal it returned, the identity record, whether the three entries that an earlier run left stand as they stood, and the names of the directory's other entries.
struct Probed {
    refused: Option<i32>,
    refusal: Option<String>,
    identity: Option<String>,
    kept: bool,
    others: Vec<String>,
}

/// The inputs of a run on the node [`SHOWN`] whose caller admits `word`, over a state directory that stands.
fn naming(word: &str) -> Inputs {
    let inputs = Inputs::new("ebs").with("DEVICE", format!("/dev/{SHOWN}"));
    private_dir(&inputs.state());
    inputs.with("ADMITTED_SERIAL", word)
}

/// Makes the command's admission for `given`, by [`admitted`] over the probe [`probed`] as `bound` hands it, on a host whose node shows the serial `shown`. The state directory holds the record of an earlier run of the run and cycle and the cell's record and samples, which `bound` retires and removes behind an admission that passed.
fn admitted_over(inputs: &Inputs, given: &super::given::Given, shown: &str) -> Probed {
    let _quiet = binding::spawn_quiet();
    let state = inputs.state();
    let earlier = [
        record::name(&given.base.run, given.base.cycle),
        RECORD.to_owned(),
        SAMPLES.to_owned(),
    ];
    for name in &earlier {
        std::fs::write(state.join(name), "an earlier run\n").unwrap();
    }
    let entries =
        || -> Vec<_> { (earlier.iter().map(|name| entry_of(&state.join(name)))).collect() };
    let stood = entries();
    let host = noded(&inputs.dir().join("host"), shown);
    REFUSAL.set(None);
    let ended = admitted(given, own_euid(), probed(given, &host));
    let refused = ended.as_ref().err().copied();
    drop(ended);
    let mut others: Vec<String> = (std::fs::read_dir(&state).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| !earlier.contains(name) && !name.ends_with(".lock"))
        .collect();
    others.sort();
    Probed {
        refused,
        refusal: REFUSAL.take(),
        identity: state::read(&state, IDENTITY).unwrap(),
        kept: entries() == stood,
        others,
    }
}

/// A volume of another serial than the one the caller admitted is refused with nothing written, bound or retired. The node shows the serial `vol0123456789abcdef0`, and the caller admits another serial of the same form, or that serial with one space behind it. The command's admission ends with the command's status 2 in the cell's own words under the device's variable, which state the serial the node shows. The state directory holds no identity record and no claim mark, no mappings record of a bind, and beside its lock files no entry but the three an earlier run left, each with its device, inode, links and bytes: the retirement of that run's record and the removal of the cell's record and samples stand in `bound` behind an admission that passed. A probe that compares nothing passes both callers and claims the directory for the run.
#[test]
fn a_volume_of_another_serial_than_the_admitted_one_is_refused_with_nothing_written_bound_or_retired()
 {
    for word in ["vol0123456789abcdef2", "vol0123456789abcdef0 "] {
        let inputs = naming(word);
        let given = given(&inputs.var(), pair()).expect("premise: the first gate passes");
        assert_eq!(given.admitted_serial, word, "premise: the word as stated");
        let left = admitted_over(&inputs, &given, SERIAL);
        assert_eq!(left.refused, Some(2), "{word:?}: the command's status");
        let named = format!(
            "KESTRIKE_CELL_DEVICE: the volume's serial reads {SERIAL:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another"
        );
        assert_eq!(left.refusal, Some(named), "{word:?}: the cell's words");
        assert_eq!(left.identity, None, "{word:?}: no identity record");
        assert!(left.kept, "{word:?}: the earlier run's entries stand");
        let none: [&str; 0] = [];
        assert_eq!(left.others, none, "{word:?}: nothing written or bound");
    }
}

/// A volume of the serial the caller admitted passes the probe: the command's admission returns its lock with no refusal, and the identity record holds the run's line with that serial and the node. The admission retires nothing: the three entries of an earlier run stand for `bound`, which retires and removes them behind it. A comparison that refuses every serial would end this admission with the command's status 2.
#[test]
fn a_volume_of_the_admitted_serial_passes_the_probe_and_is_claimed_for_the_run() {
    let inputs = naming(SERIAL);
    let given = given(&inputs.var(), pair()).expect("premise: the first gate passes");
    let left = admitted_over(&inputs, &given, SERIAL);
    assert_eq!((left.refused, left.refusal), (None, None), "the admission");
    let line = identity(&given.base, SERIAL, SHOWN);
    assert_eq!(left.identity, Some(line), "the run's claim");
    assert!(left.kept, "the admission retires nothing");
    assert_eq!(left.others, [IDENTITY], "the identity record alone");
}

/// An unset admitted serial and the empty word are refused by the variable's name, ahead of the probe. Unset, the variable is refused as each needed variable is. The empty word is refused by a rule of its own and not left to the comparison, which would pass it: over a node whose serial reads empty, a run whose admitted serial is the empty word, which `given` hands out for no caller, passes the comparison and is refused by the step directly behind it, the resolution of that serial to its controller.
#[test]
fn an_unset_admitted_serial_and_the_empty_word_are_refused_by_the_variable_s_name() {
    let unset = given(&naming(SERIAL).without("ADMITTED_SERIAL").var(), pair());
    let named = "KESTRIKE_CELL_ADMITTED_SERIAL is not set".to_owned();
    assert_eq!(unset.err(), Some(named), "unset");
    let empty = given(&naming("").var(), pair());
    let named = "KESTRIKE_CELL_ADMITTED_SERIAL: : the serial of the admitted volume, not empty";
    assert_eq!(empty.err(), Some(named.to_owned()), "the empty word");
    let inputs = naming(SERIAL);
    let given = given(&inputs.var(), pair()).expect("premise: the first gate passes");
    let blank = super::given::Given {
        admitted_serial: String::new(),
        ..given
    };
    let left = admitted_over(&inputs, &blank, "");
    let behind = "KESTRIKE_CELL_DEVICE: the controller: VolumeId";
    assert_eq!(
        left.refusal.as_deref(),
        Some(behind),
        "premise: the comparison passes the empty word, and the resolution behind it refuses"
    );
}

/// Where the case's other directory takes the state directory's path: at no point; ahead of the tenure, as a move between the command's admission and its tenure would; within the binder's `bound`, ahead of its lock, as a move behind the frame's read of that path would; or behind that lock, as a move behind the binder's own check of the path would.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    Never,
    Ahead,
    Within,
    Behind,
}

/// A binder for a case of the cell's frame over the batch's bench. Its `bound` takes the owner lock at the path the frame hands it, by the acquisition the cell's binder makes, notes the device and inode of the directory that lock holds in `locked`, and lets the case's other directory take the state path at [`Taken::Within`] and [`Taken::Behind`]. The environment it returns makes no native call and holds one registration, so the frame's end of it makes none either and reads as unfinished.
struct Moving<'d> {
    host: Host,
    dirs: &'d Swapped,
    taken: Taken,
    locked: Cell<Option<(u64, u64)>>,
}

impl Reads for Moving<'_> {
    fn host(&self) -> &Host {
        &self.host
    }

    fn held(&self, _: &OwnerLock, _: (&str, &str)) -> Result<Option<(Recorded, bool)>, String> {
        Ok(None)
    }

    fn resolved(&self, _: &str) -> Result<Resolved, String> {
        Err("the case resolves no device".to_owned())
    }
}

impl Steps for Moving<'_> {
    fn attached(&self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn state_dir(&self) -> &Path {
        self.dirs.state.path()
    }

    fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
        unreachable!("the frame binds nothing")
    }

    fn bound(
        &self,
        state: &Path,
        _: &Recorded,
        _: &str,
        _: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        if self.taken == Taken::Within {
            self.dirs.swap();
        }
        let lock = OwnerLock::acquire(state).unwrap();
        self.locked.set(Some(state_of(&lock).unwrap()));
        if self.taken == Taken::Behind {
            self.dirs.swap();
        }
        let env = Environment::detached();
        env.registered();
        Ok((lock, env))
    }

    fn release(&self, _: &str, _: Option<&Recorded>, _: Left<'_>) -> Result<Recorded, String> {
        unreachable!("the frame releases nothing")
    }
}

/// The id of a boot, of this case's tenure, and of another boot, whose mark is a stale one.
const BOOT: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const EARLIER_BOOT: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const MARK: &str = "cell-unstopped";

/// What the frame left of a tenure whose state directory's path another directory took: the frame's answer, whether it reached its run, the entries of the admitted directory and of the other one, each as it stood behind the admission and as it stands behind the frame, and the mark in the admitted directory.
struct Tenured {
    ended: Result<((), Stopped), Untenured>,
    ran: bool,
    admitted: (Vec<Entry>, Vec<Entry>),
    other: (Vec<Entry>, Vec<Entry>),
    mark: Option<String>,
}

/// The refusal of a shape whose buffer pools cannot be sized, in the words of the cell's shape.
const UNSIZED: &str = "concurrency: the buffer pools";

/// Runs the cell's frame, as the command calls it, over a [`Moving`] binder for the directory that `claim` admitted, whose numbers it takes from the claim as the command does. It returns the frame's answer, whether the frame reached its run and, where the binder took a lock, whether that lock held the admitted directory. The shape asks more requests in flight than the buffer pools can be sized for, so the shape's own sizing refuses it on every host, ahead of the arena's first mapping. A frame of this helper so ends at one of three places, each ahead of its run: at the frame's refusal of another directory than the admission's, where the other directory took the path at [`Taken::Ahead`] or [`Taken::Within`]; at the custody mark's refusal, where the admitted directory holds the mark of an unproven stop of this boot and the tenure is not an early one; and else at the arena's refusal of the shape's sizing, behind the custody mark.
fn framed(
    dirs: &Swapped,
    claim: &Claim,
    taken: Taken,
) -> (Result<((), Stopped), Untenured>, bool, Option<bool>) {
    let (recorded, _) = Record::sample().standing(Check::Current).unwrap();
    let mut shape = batch(Row::Hit, 7, (24, 64), 8).shape;
    shape.concurrency = u32::MAX;
    let unsized_pools = Err(UNSIZED.to_owned());
    assert_eq!(shape.pools().map(drop), unsized_pools, "premise: no sizing");
    let binder = Moving {
        host: Host::system(),
        dirs,
        taken,
        locked: Cell::new(None),
    };
    let of = Tenures {
        state: dirs.state.path(),
        admitted: claim.dir(),
        binding: &recorded,
        shape: &shape,
        scope: ("batch-7", 4),
        limit_us: u64::MAX,
        boot: BOOT,
        binder: &binder,
    };
    if taken == Taken::Ahead {
        dirs.swap();
    }
    let ran = Cell::new(false);
    let (mut io, mut custody) = (None, None);
    let run = |_: &mut Bound<'_, '_>| ran.set(true);
    let ended = tenures(&of, &mut io, &mut custody, run, |_: &()| None);
    assert!(custody.is_none(), "no driver started");
    let locked = binder.locked.get().map(|dir| dir == claim.dir());
    (ended, ran.get(), locked)
}

/// Runs [`framed`] with the mark `held` in the state directory and the mark `other` in the directory that takes its path at `taken`. Each directory holds the lock file of an earlier run. Ahead of the frame the case takes the admission's lock on the state directory, claims that directory through it with the cell's [`Claim`], as the command does, and drops the lock, as the cell's bind does.
fn tenured(held: Option<&str>, other: Option<&str>, taken: Taken) -> Tenured {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let dirs = Swapped::new();
    for (dir, mark) in [(dirs.state.path(), held), (dirs.another(), other)] {
        if let Some(mark) = mark {
            std::fs::write(dir.join(MARK), mark).unwrap();
        }
        drop(OwnerLock::acquire(dir).unwrap());
    }
    let claim = claimed(&dirs);
    let (stood, made) = (entries(dirs.held()), entries(dirs.another()));
    let (ended, ran, _) = framed(&dirs, &claim, taken);
    Tenured {
        ended,
        ran,
        admitted: (stood, entries(dirs.held())),
        other: (made, entries(dirs.another())),
        mark: state::read(dirs.held(), MARK).unwrap(),
    }
}

/// The frame's custody mark stands in the directory the tenure's owner lock holds. Another private directory, furnished as a cell's, takes the state directory's path behind the binder's lock and ahead of the frame's admission, which passes it by its name. An early tenure then unlinks the stale mark of the held directory, installs its own there and removes it at its close, and the other directory keeps every entry and byte, its own stale mark among them. A tenure that is not early reads the mark of an unproven stop of this boot in the held directory and is refused under it, with the other directory unread. The case runs each tenure in a child of its own, which is given the variable that makes a tenure an early one: the frame reads it of the process.
#[test]
fn the_custody_mark_goes_by_the_held_directory_where_another_took_the_state_path() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::batch::measure_tests::",
        "the_custody_mark_goes_by_the_held_directory_where_another_took_the_state_path",
    );
    if !exact_child::is_child(id) {
        for early in ["1", "0"] {
            let child = ExactChild::spawn(id, &[("KESTRIKE_ALLOW_NO_IOMMU", OsStr::new(early))]);
            let outcome = child
                .unwrap()
                .finish(Instant::now() + Duration::from_secs(60));
            assert!(exact_child::credited(id, &outcome), "{early}: {outcome:?}");
        }
        return;
    }
    exact_child::report(&exact_child::entered(id));
    let unfinished = Err("the environment stayed unfinished".to_owned());
    let early = std::env::var("KESTRIKE_ALLOW_NO_IOMMU").as_deref() == Ok("1");
    assert_eq!(no_iommu_allowed(), early, "the mode the parent gave");
    if early {
        let found = tenured(Some(EARLIER_BOOT), Some(EARLIER_BOOT), Taken::Behind);
        assert_eq!(found.other.1, found.other.0, "the directory at the path");
        assert_eq!(found.mark, None, "the stale mark and the tenure's own");
        let refused = found.ended.unwrap_err();
        assert_eq!(refused.why(), format!("arena {UNSIZED}"), "{refused:?}");
        assert!(!refused.is_marked() && !found.ran, "{refused:?}");
    } else {
        let found = tenured(Some(BOOT), None, Taken::Behind);
        assert_eq!(found.other.1, found.other.0, "the directory at the path");
        assert_eq!(found.mark.as_deref(), Some(BOOT), "the mark stays");
        let unproven =
            "a driver's stop was unproven in this boot: reboot the host before the next bind";
        let marked = Untenured::marked(unproven.to_owned()).behind(unfinished);
        assert_eq!(found.ended, Err(marked));
        assert!(!found.ran, "no run behind a mark");
    }
}

/// The frame's refusal of a tenure whose lock holds another directory than the admission's, in the cell's words.
fn frame_refusal() -> String {
    "state-directory: the tenure's owner lock holds another directory than the admitted one"
        .to_owned()
}

/// The frame holds its tenure to the directory that the command's admission lock held, whose numbers the command hands it. Another private directory, furnished as a cell's, takes the state directory's path between the admission, whose lock the cell's bind drops, and the tenure. The frame reads at that path another directory than the admitted one and refuses the tenure in the cell's words ahead of its lock, with no environment started: it reaches no custody mark and no run, and every entry of both directories stands as it stood behind the admission. The directory of this case already has its lock file, with the mode an acquisition gives it, and holds no staging record, so an acquisition would change none of its entries: the expected refusal, which carries no environment's end, is what tells the refusal ahead of the lock from one behind it here. With no such move the frame passes the check and ends at its shape's sizing, ahead of its run.
#[test]
fn a_tenure_whose_state_path_another_directory_took_behind_the_admission_is_refused_ahead_of_its_lock()
 {
    let found = tenured(None, None, Taken::Ahead);
    assert_eq!(found.ended, Err(Untenured::refused(frame_refusal())));
    assert!(!found.ran, "no run in the other directory");
    assert_eq!(found.other.1, found.other.0, "the directory at the path");
    assert_eq!(found.admitted.1, found.admitted.0, "the admitted directory");
    let found = tenured(None, None, Taken::Never);
    let refused = found.ended.unwrap_err();
    assert_eq!(refused.why(), format!("arena {UNSIZED}"), "{refused:?}");
    assert_eq!(found.other.1, found.other.0, "the other directory");
}

/// The two checks that hold a tenure's lock to the claim, with a run over the simulated rig between them: the frame's, which is the cell's `tenure_dir`, and the publication's, which is the cell's `resealed`. The case takes the admission's lock, makes the cell's [`Claim`] through it and drops the lock, as the command does. It takes the tenure's lock itself, by the state path's name, so that the lock can hold another directory; the frame takes it through a descriptor of the admitted one. Where the other directory took the state path between the two locks, the frame's check refuses in the cell's words, `resealed` gives no lock and leaves the tenure's in custody, and no run is sent. Every entry of both directories then stands as it stood: each already had its lock file and no staging record, so the lock that the case takes changes none. With no move both checks pass: the frame's state path is the directory the lock holds, the run over the simulated rig in that directory is whole, and behind it `resealed` gives the tenure's lock.
#[test]
fn a_run_behind_the_admission_is_whole_in_the_admitted_directory_and_cut_where_another_took_its_path()
 {
    let batch = batch(Row::Hit, 7, (6, 8), 2);
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    for swapped in [false, true] {
        let dirs = Swapped::new();
        for dir in [dirs.state.path(), dirs.another()] {
            drop(OwnerLock::acquire(dir).unwrap());
        }
        let admission = OwnerLock::acquire(dirs.state.path()).unwrap();
        let claim = Claim::of(&admission).unwrap();
        drop(admission);
        let stood = (entries(dirs.held()), entries(dirs.another()));
        if swapped {
            dirs.swap();
        }
        let lock = OwnerLock::acquire(dirs.state.path()).unwrap();
        let tenure = binding::held_state(&lock);
        let held = tenure_dir(&lock, dirs.state.path(), claim.dir());
        let mut custody = Some(lock);
        if swapped {
            assert_eq!(held, Err(frame_refusal()));
            let sealing = resealed(dirs.state.path(), &claim, &mut custody);
            assert!(sealing.is_none(), "no record in the other directory");
            assert!(custody.is_some(), "the tenure's lock stays in custody");
            let stands = (entries(dirs.held()), entries(dirs.another()));
            assert_eq!(stands, stood, "every entry of both directories");
            continue;
        }
        assert_eq!(held.as_ref(), Ok(&tenure));
        let arena = batch.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &batch.shape);
        let mut now = 0u64;
        let clock = move || {
            now += 1;
            Some(now)
        };
        let mut out = Vec::new();
        let ran = run::sent(&mut sim, dirs.state.path(), &batch, clock, &mut out);
        assert_eq!(ran.cut, None, "the run in the admitted directory");
        assert_eq!(ran.lines.len(), 2, "{:?}", ran.lines);
        let sealing = resealed(dirs.state.path(), &claim, &mut custody);
        let sealed = sealing.as_ref().map(binding::held_state);
        assert_eq!(sealed, Some(tenure), "the claim stands behind the run");
        assert!(custody.is_none(), "the publication holds the tenure's lock");
    }
}

/// The name of the owner lock's file in a state directory, and of a staging record that the lock's acquisition sweeps.
const LOCK: &str = "bind.lock";
const STAGED: &str = "mappings.tmp";

/// A file of the case's own at `path`, with `mode` and no byte, made by no lock's acquisition.
fn planted(path: &Path, mode: u32) {
    std::fs::write(path, "").unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
}

/// The [`Claim`] of the state directory of `dirs`, made through the admission's lock, which is dropped behind it, as the release leaves the command.
fn claimed(dirs: &Swapped) -> Claim {
    let admission = OwnerLock::acquire(dirs.state.path()).unwrap();
    let claim = Claim::of(&admission).unwrap();
    drop(admission);
    claim
}

/// A tenure of an admitted directory whose state path another directory takes at `taken`: the frame's refusal and, where the binder took a lock, whether that lock held the admitted directory. The other directory holds what a cell's holds between two runs and one file of the case's own, `name` with `mode`; the case takes no lock of it. Behind the frame each entry of both directories stands by name, inode, mode and bytes, and none stands beside them.
fn untouched(taken: Taken, (name, mode): (&str, u32)) -> (Untenured, Option<bool>) {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let dirs = Swapped::new();
    planted(&dirs.another().join(name), mode);
    let made = entries(dirs.another());
    let locks = made.iter().filter(|entry| entry.0 == Path::new(LOCK));
    assert_eq!(locks.count(), usize::from(name == LOCK), "premise: no lock");
    let claim = claimed(&dirs);
    let stood = entries(dirs.held());
    let (ended, ran, locked) = framed(&dirs, &claim, taken);
    assert_eq!(entries(dirs.another()), made, "the directory at the path");
    assert_eq!(entries(dirs.held()), stood, "the admitted directory");
    assert!(!ran, "no run");
    (ended.unwrap_err(), locked)
}

/// A directory that takes the state path between the admission and the tenure gains no lock file and loses no staging record. It holds no `bind.lock` and an empty `mappings.tmp`, which an acquisition of its owner lock would sweep: the control in `a_directory_that_took_the_state_path_behind_the_release_gains_no_lock_file_and_keeps_its_staging_record` holds that premise. The frame reads at the state path another directory than the admitted one and refuses the tenure in the cell's words, with no lock taken and no environment started. A frame that let its binder take the lock by the state path's name and compared behind it would refuse in the same words, with `bind.lock` made in that directory and the staging record swept.
#[test]
fn a_directory_that_took_the_state_path_ahead_of_the_tenure_gains_no_lock_file_and_keeps_its_staging_record()
 {
    let refused = untouched(Taken::Ahead, (STAGED, 0o600));
    assert_eq!(refused, (Untenured::refused(frame_refusal()), None));
}

/// A directory that takes the state path between the admission and the tenure and holds a lock file keeps that file with its inode and its mode, 0644. A frame that let its binder take the lock by the state path's name would tighten the mode to 0600 ahead of its refusal.
#[test]
fn a_lock_file_of_a_directory_that_took_the_state_path_ahead_of_the_tenure_keeps_its_mode() {
    let refused = untouched(Taken::Ahead, (LOCK, 0o644));
    assert_eq!(refused, (Untenured::refused(frame_refusal()), None));
}

/// A directory that takes the state path behind the frame's read of it, ahead of the binder's lock, stands untouched as well: the binder's lock is taken in the admitted directory, and the frame refuses the tenure behind the environment's end, since the state path no longer names the directory the lock holds. A frame that compared ahead and then handed its binder the state path's name would make `bind.lock` in the other directory and sweep its staging record.
#[test]
fn a_directory_that_takes_the_state_path_behind_the_tenure_s_comparison_gains_no_lock_file_and_keeps_its_staging_record()
 {
    let moved = "state-directory: the owner lock holds another".to_owned();
    let unfinished = Err("the environment stayed unfinished".to_owned());
    let refused = Untenured::refused(moved).behind(unfinished);
    let held = Some(true);
    assert_eq!(untouched(Taken::Within, (STAGED, 0o600)), (refused, held));
}

/// The command's publication by the steps `bound` takes behind the release: the lock that the cell's `resealed` gives for `claim`, the one in `custody` or, with none, one it takes itself; the directory that lock holds; and the publication of a whole run's line there. It returns the command's status and the record that stands in the admitted directory.
fn published(
    dirs: &Swapped,
    claim: &Claim,
    mut custody: Option<OwnerLock>,
) -> (i32, Option<String>) {
    let sealing = resealed(dirs.state.path(), claim, &mut custody);
    let held = sealing.as_ref().map(binding::held_state);
    let name = record::name("batch-7", 4);
    let line = "{\"row\": \"hit\"}\n".to_owned();
    let exit = recorded(held.as_deref(), &name, Ok(line));
    (exit, state::read(dirs.held(), &name).unwrap())
}

/// A directory that takes the state path behind the release and ahead of the publication's lock gains no lock file and loses no staging record, and no record is published. The replacement holds no `bind.lock` and one staging record that the owner lock's acquisition would sweep, an empty `mappings.tmp` of the case's own user with one link; the case takes no lock of it. The publication takes its lock through the claim's descriptor, so it opens the claimed directory's lock file, reads that the state path names another directory and publishes nothing: every entry of the replacement stands by name, inode, mode and bytes, with no `bind.lock` beside them, and the admitted directory holds no record. A publication that took its lock by the state path's name would make `bind.lock` in the replacement and sweep the staging record ahead of its check. The premise that such a record is swept is held in a directory of its own, whose lock the case takes. With no replacement the same steps publish the record in the state directory with status 0.
#[test]
fn a_directory_that_took_the_state_path_behind_the_release_gains_no_lock_file_and_keeps_its_staging_record()
 {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let control = Scratch::new();
    planted(&control.path().join(STAGED), 0o600);
    drop(OwnerLock::acquire(control.path()).unwrap());
    let swept = !control.path().join(STAGED).exists() && control.path().join(LOCK).exists();
    assert!(
        swept,
        "premise: an acquisition makes the lock file and sweeps"
    );
    let dirs = Swapped::new();
    planted(&dirs.another().join(STAGED), 0o600);
    let stood = entries(dirs.another());
    let locked = stood.iter().any(|entry| entry.0 == Path::new(LOCK));
    assert!(!locked, "premise: the replacement holds no lock file");
    let claim = claimed(&dirs);
    dirs.swap();
    let unpublished = published(&dirs, &claim, None);
    assert_eq!(unpublished, (1, None), "no record is published");
    assert_eq!(entries(dirs.another()), stood, "the replacement's entries");
    let whole = Swapped::new();
    let line = Some("{\"row\": \"hit\"}\n".to_owned());
    let claim = claimed(&whole);
    assert_eq!(published(&whole, &claim, None), (0, line), "no replacement");
}

/// A directory that takes the state path behind the release and holds a lock file keeps that file's mode. The replacement's `bind.lock` is a file of the case's own with mode 0644, made by no acquisition; an acquisition of the owner lock by the state path's name would tighten it to 0600 ahead of the publication's check. The publication takes its lock through the claim's descriptor: no record is published, and every entry of the replacement stands as it stood, the lock file with its mode.
#[test]
fn a_lock_file_of_a_directory_that_took_the_state_path_behind_the_release_keeps_its_mode() {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let dirs = Swapped::new();
    planted(&dirs.another().join(LOCK), 0o644);
    let stood = entries(dirs.another());
    let claim = claimed(&dirs);
    dirs.swap();
    let unpublished = published(&dirs, &claim, None);
    assert_eq!(unpublished, (1, None), "no record is published");
    assert_eq!(entries(dirs.another()), stood, "the replacement's entries");
    let mode = std::fs::metadata(dirs.another().join(LOCK)).unwrap().mode();
    assert_eq!(mode & 0o7777, 0o644, "the lock file's mode");
}

/// A record is published only where each of the claim's four names holds what the claim captured, with the tenure's lock in custody and with none alike. The claim captures a file at `cell-identity` and no entry at the three other names. With nothing changed behind it the record is published with status 0. Each further row lets another writer rename a file to one of the four names behind the claim: over `cell-identity` a file of the same bytes, which differs in its inode alone, and at `cell-identity.tmp`, `cell-record` and `cell-samples` a new entry. In each the command's status is 1 and no record stands. A publication that held the lock's directory to the claim's and left the four names out would publish in all eight.
#[test]
fn a_record_is_published_only_where_the_entries_at_the_claim_s_names_stand_as_claimed() {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let line = Some("{\"row\": \"hit\"}\n".to_owned());
    let names = [IDENTITY, CLAIM_MARK, RECORD, SAMPLES];
    let mut wrong = Vec::new();
    for custody in [false, true] {
        for changed in std::iter::once(None).chain(names.map(Some)) {
            let dirs = Swapped::new();
            let dir = dirs.state.path();
            std::fs::write(dir.join(IDENTITY), "a run's identity\n").unwrap();
            let claim = claimed(&dirs);
            let tenure = custody.then(|| OwnerLock::acquire(dir).unwrap());
            if let Some(name) = changed {
                let staged = dir.join("another-writer");
                std::fs::write(&staged, "a run's identity\n").unwrap();
                std::fs::rename(&staged, dir.join(name)).unwrap();
            }
            let expected = match changed {
                None => (0, line.clone()),
                Some(_) => (1, None),
            };
            let found = published(&dirs, &claim, tenure);
            if found != expected {
                wrong.push((custody, changed, found));
            }
        }
    }
    assert!(wrong.is_empty(), "custody, changed, found: {wrong:#?}");
}

/// A whole run publishes its record where an earlier record and earlier samples of the cell, and an earlier batch record of the same run and cycle, stood at its start. The case takes the command's steps in the command's order: the admission's lock, the retirement of the earlier batch record, the cell's `begun`, which removes `cell-record` and `cell-samples`, the [`Claim`], the lock's drop and the publication, with the tenure's lock in custody and with none. The record holds the run's line, with status 0. The control makes the claim ahead of `begun`: that claim captured the two entries that `begun` then removes, so the same run publishes nothing.
#[test]
fn a_whole_run_publishes_where_an_earlier_record_and_earlier_samples_stood_at_its_start() {
    // The case takes the lock of one directory more than once: no child of this process starts meanwhile and keeps a lock's descriptor past its drop.
    let _live = Live::enter();
    let line = Some("{\"row\": \"hit\"}\n".to_owned());
    let name = record::name("batch-7", 4);
    for custody in [false, true] {
        for behind in [true, false] {
            let row = format!("custody {custody}, the claim behind `begun` {behind}");
            let dirs = Swapped::new();
            let dir = dirs.state.path();
            for earlier in [RECORD, SAMPLES, &name] {
                std::fs::write(dir.join(earlier), "an earlier run's\n").unwrap();
            }
            let admission = OwnerLock::acquire(dir).unwrap();
            let held = binding::held_state(&admission);
            let device = device_read(&Cell::new(0), Binding::Bind)(&admission).unwrap();
            let ahead = (!behind).then(|| Claim::of(&admission).unwrap());
            assert_eq!(record::retired(&held, &name), Ok(()), "{row}");
            assert_eq!(begun(&held, &device, None), Ok(()), "{row}");
            let claim = ahead.unwrap_or_else(|| Claim::of(&admission).unwrap());
            drop(admission);
            let tenure = custody.then(|| OwnerLock::acquire(dir).unwrap());
            let expected = match behind {
                true => (0, line.clone()),
                false => (1, None),
            };
            assert_eq!(published(&dirs, &claim, tenure), expected, "{row}");
        }
    }
}
