//! The second judgment starts a judge after every catalog record passes the shape rule, and
//! `receipt` and `credit` take the last of two modules.

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use super::{Checkout, Rejudges, bounds, imported, request};
use crate::args::Parsed;
use crate::heap::{self, refusals};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::arguments::parse;
use crate::verify_receipts::credit::Refused;
use crate::verify_receipts::quint_cases::Runner;
use crate::verify_receipts::quint_declaration::QuintDeclaration;
use crate::verify_receipts::rejudge::{Expectation, recredit};
use crate::verify_receipts::shared::READ_LIMIT;
use crate::verify_receipts::starts::Starts;
use crate::verify_receipts::test_support::{ROOM, fifo_at, no_room, unwaited, wide};
use crate::verify_receipts::unheld::LANE_SCRIPT;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn record(id: &str, job: &str, tests: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "{job}", "tests": {tests}, "controls": [], "reference": "r"}}"#
    )
}

fn again(records: &str) -> Vec<Refused> {
    let top = checkout();
    let evidence = Scratch::new("verify-receipts-rejudges");
    let inventory = json::parse(r#"{"qualified": {"fuzz": {"rows": []}}}"#).unwrap();
    let judges = Rejudges {
        checkout: Ok(Checkout {
            top: &top,
            quint: Runner::new(Starts::own(&top)),
            declaration: QuintDeclaration::new(&top),
            catalog: json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap(),
            inventory: inventory.clone(),
            fuzz: vec![Text::from("fuzz")],
            qualified: Vec::new(),
        }),
        starts: Starts::own(&top),
    };
    let [revision, run, attempt] = ["r1", "77", "2"].map(Text::from);
    let expected = Expectation {
        top: &top,
        inventory: &inventory,
        revision: &revision,
        run: &run,
        attempt: &attempt,
    };
    let Value::Object(saved) = json::parse(r#"{"job": "fuzz", "module": null}"#).unwrap() else {
        panic!("no receipt");
    };
    recredit(&judges, &expected, &saved, &evidence.0).expect("the lane is judged again")
}

fn second(records: &str) -> Vec<String> {
    again(records)
        .iter()
        .map(|refused| format!("{} {}", refused.code, json::line(&refused.record)))
        .collect()
}

#[test]
fn the_second_judgment_holds_each_catalog_record_to_the_shape_rule_ahead_of_every_judge() {
    // The fuzz lane's record names no test and no control, which the rule admits for a fuzz
    // lane. The empty evidence derives a skipped run, so credit refuses the lane on its own.
    let fuzz = record("R1", "fuzz", "[]");
    let credit = second(&format!("[{fuzz}]"));
    assert!(credit.contains(&"skipped null".to_owned()), "{credit:?}");
    for refused in &credit {
        assert!(
            !refused.starts_with("malformed-record") && !refused.starts_with("uncovered-lane"),
            "{credit:?}"
        );
    }
    let tested = record("R3", "campaigns", r#"["a::one"]"#);
    assert_eq!(second(&format!("[{fuzz}, {tested}]")), credit);
    let bare = record("R2", "campaigns", "[]");
    assert_eq!(
        second(&format!("[{fuzz}, {bare}]")),
        [r#"malformed-record "R2""#]
    );
    assert_eq!(
        second(&format!(r#"[{fuzz}, "a text", {{"id": "R4"}}, {bare}]"#)),
        [
            "malformed-record 1",
            r#"malformed-record "R4""#,
            r#"malformed-record "R2""#
        ]
    );
    assert_eq!(
        second(r#"{"x": 1, "y": 2}"#),
        ["malformed-record 0", "malformed-record 1"]
    );
    // A `records` member that is no list, object or text cannot be read.
    assert_eq!(second("null"), ["unbound-input null"]);
}

#[test]
fn the_second_judgment_lists_a_hundred_malformed_records_and_counts_the_rest_in_one_refusal() {
    let places = |count: usize| -> Vec<String> {
        let listed = (0..count.min(100)).map(|place| format!("malformed-record {place}"));
        let rest = (count > 100).then(|| "malformed-record null".to_owned());
        listed.chain(rest).collect()
    };
    let rest = |refusals: &[Refused]| refusals.last().map(|last| json::line(&last.reason));
    let counted = |more: usize| {
        let words = "100 malformed records are listed; the catalog's shape rule fails";
        Some(format!(r#""{words} {more} more""#))
    };

    let refusals = again(&format!(r#""{}""#, "é".repeat(100_000)));
    assert_eq!(refusals.len(), 101);
    assert_eq!(
        second(&format!(r#""{}""#, "é".repeat(100_000))),
        places(100_000)
    );
    assert_eq!(rest(&refusals), counted(99_900));

    let items = |count: usize| format!("[{}]", vec![r#""an item""#; count].join(", "));
    let refusals = again(&items(101));
    assert_eq!(second(&items(101)), places(101));
    assert_eq!(rest(&refusals), counted(1));
    let refusals = again(&items(100));
    assert_eq!(second(&items(100)), places(100));
    assert_ne!(rest(&refusals), counted(0));
}

#[test]
fn the_second_judgment_names_a_failing_record_by_256_characters_of_its_id_at_most() {
    const NEEDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
    let text = |words: String| Value::String(Text::from(words));
    let cut = |more: usize| {
        let words = "the record is named by the first 256 characters of its id, which holds";
        text(format!("{NEEDS}; {words} {more} more"))
    };
    let judged = |id: &str| -> (Value, Value, usize) {
        let mut refusals = again(&format!(r#"[{{"id": {id}}}]"#));
        assert_eq!(refusals.len(), 1);
        let refused = refusals.remove(0);
        let reply = json::line(&refused.row()).len();
        (refused.record, refused.reason, reply)
    };
    let quoted = |count: usize| format!(r#""{}""#, "é".repeat(count));

    let (record, reason, reply) = judged(&quoted(12_000_000));
    assert!(reply < 4096, "a reply of {reply} bytes");
    assert_eq!(record, text("é".repeat(256)));
    assert_eq!(reason, cut(11_999_744));

    let (record, reason, _) = judged(&quoted(257));
    assert_eq!(record, text("é".repeat(256)));
    assert_eq!(reason, cut(1));
    let (record, reason, _) = judged(&quoted(256));
    assert_eq!(record, text("é".repeat(256)));
    assert_eq!(reason, text(NEEDS.to_owned()));

    let list = format!("[{}]", vec!["0"; 1000].join(", "));
    let line = json::line(&json::parse(&list).unwrap());
    let (record, reason, _) = judged(&list);
    assert_eq!(record, text(line.chars().take(256).collect()));
    assert_eq!(reason, cut(line.chars().count() - 256));
}

#[test]
fn the_lane_script_s_read_waits_for_no_writer_and_stops_at_the_read_limit() {
    let scratch = Scratch::new("verify-receipts-bounds");
    let path = scratch.0.join(LANE_SCRIPT);
    fs::create_dir(path.parent().expect("the script stands in a directory"))
        .expect("the directory is made");
    let read = |top: &Path| {
        let fault = bounds(top).map(drop);
        fault.map_err(|fault| fault.to_string())
    };
    let shown = path.display();
    fifo_at(&path);
    let top = scratch.0.clone();
    assert_eq!(
        unwaited(&path, move || read(&top)),
        Err(format!("ValueError: {shown}: it is no regular file"))
    );
    fs::remove_file(&path).expect("the FIFO is removed");
    let file = File::create_new(&path).expect("the script is new");
    let longest = usize::try_from(READ_LIMIT + 1).expect("the limit is a length");
    crate::fixtures::fits(longest).expect("RLIMIT_FSIZE admits a file one byte over the limit");
    file.set_len(READ_LIMIT + 1).expect("the script grows");
    assert_eq!(
        read(&scratch.0),
        Err(format!(
            "ValueError: {shown}: it holds more than {READ_LIMIT} bytes"
        ))
    );
}

/// `receipt` and `credit` take the last of two modules, and `admit` takes a line with two:
/// the reader keeps each occurrence of the option, which `row` reads to refuse a second.
#[test]
fn receipt_and_credit_take_the_last_of_two_modules_and_admit_a_line_with_two() {
    let read = |words: &[&str]| {
        let words: Vec<OsString> = words.iter().map(OsString::from).collect();
        match parse(&words) {
            Parsed::Run(values) => values,
            other => panic!("the reader refuses {words:?}: {other:?}"),
        }
    };
    let twice = ["--module", "a_model", "--module", "b_model"];
    for command in ["receipt", "credit"] {
        let lane = [command, "--job", "loom", "--evidence", "e"];
        let values = read(&[&lane[..], &twice].concat());
        let (_, _, module, ..) = request(&values).expect("the words are a lane's request");
        assert_eq!(module, Some(Text::from("b_model")), "{command}");
    }
    read(&[&["admit", "--job", "loom"], &twice[..]].concat());
}

/// The import of a saved receipt whose parse finds no room ends in the command's own crash of
/// an unreadable receipt, which names the file and the reservation: under the thread's limit
/// the parser is refused the one reservation of the receipt's wide array, and with the limit
/// lifted the same receipt is imported. The control is a receipt that is no JSON ahead of its
/// wide array, which is the crash of its own fault under the limit, on no refused request,
/// and without it. An import that parsed with the form that takes no refusal would end the
/// test executable at the refused reservation, through the allocation error handler, and one
/// that worded the refused reservation as a receipt that is no document would fail the
/// sentence.
#[test]
fn an_imported_receipt_whose_parse_finds_no_room_is_the_crash_of_the_file_and_the_reservation() {
    let scratch = Scratch::new("verify-receipts-import-no-room");
    let receipt = |first: &str| format!(r#"{{"job": "loom", "samples": {}}}"#, wide(first, "0"));
    let path = scratch.0.join("receipt.json");
    let shown = path.display();
    let read = || {
        let read = imported(path.as_os_str());
        read.map(|read| matches!(read, Value::Object(_)))
            .map_err(|fault| fault.to_string())
    };

    fs::write(&path, receipt("0")).expect("the receipt is written");
    let fault = format!("Crash: unreadable {shown}: {}", no_room(&receipt("0")));
    assert_eq!(refusals(|| heap::limited(ROOM, read)), (Err(fault), 1));
    assert_eq!(read(), Ok(true));

    fs::write(&path, receipt("nope")).expect("the receipt is written");
    let blamed = read();
    let opens = format!("Crash: unreadable {shown}: ");
    assert!(
        matches!(&blamed, Err(fault) if fault.starts_with(&opens) && !fault.contains("fit in memory")),
        "{blamed:?}"
    );
    assert_eq!(refusals(|| heap::limited(ROOM, read)), (blamed, 0));
}

const LANE: &str = "CONTRACT_CASE=unit::one\nLIBRARY_PEAK_MIB=64\nLIBRARY_TREE_PEAK_MIB=128\n\
                    UNIT_TEST_PROCESSES=('replay-[0-9a-f]+' 'other-[0-9a-f]+')\n";

fn declared(name: &str, script: &str) -> Result<super::Bounds, String> {
    let top = Scratch::new(name);
    std::fs::create_dir(top.0.join("scripts")).expect("the scripts directory is made");
    std::fs::write(top.0.join(super::LANE_SCRIPT), script).expect("the lane script is written");
    super::bounds(&top.0).map_err(|fault| format!("{}: {}", fault.class(), fault.reason()))
}

#[test]
fn the_lane_s_settings_are_read_where_each_stands_on_one_line() {
    let bounds = declared("bounds-once", LANE).expect("the script declares each setting once");
    assert_eq!(bounds.contract_case, "unit::one");
    assert_eq!(bounds.peak_mib, 64u64.into());
    assert_eq!(bounds.tree_mib, Some(128u64.into()));
    assert_eq!(bounds.processes, ["replay-[0-9a-f]+", "other-[0-9a-f]+"]);
    let untold = LANE.replace("LIBRARY_TREE_PEAK_MIB=128\n", "");
    let bounds = declared("bounds-no-tree", &untold).expect("the tree's bound may be absent");
    assert_eq!(bounds.tree_mib, None);
    let returned = format!("{untold}# a comment\rLIBRARY_TREE_PEAK_MIB=4096\n");
    let bounds = declared("bounds-returned-tree", &returned).expect("a comment declares nothing");
    assert_eq!(bounds.tree_mib, None);
    let returned = format!("{LANE}# a comment\rLIBRARY_PEAK_MIB=1\n");
    let bounds = declared("bounds-returned-peak", &returned).expect("a comment assigns nothing");
    assert_eq!(bounds.peak_mib, 64u64.into());
    let ended = LANE.replace("LIBRARY_PEAK_MIB=64\n", "LIBRARY_PEAK_MIB=64\r\n");
    assert_eq!(
        declared("bounds-returned-end", &ended).map(|_| ()),
        Err("AttributeError: scripts/rust-lane.sh declares no LIBRARY_PEAK_MIB".to_owned())
    );
    let listed = "('replay-[0-9a-f]+' 'other-[0-9a-f]+')";
    assert_eq!(LANE.matches(listed).count(), 1);
    for empty in ["()", "( )", "(\n)"] {
        let bounds = declared("bounds-empty", &LANE.replace(listed, empty))
            .unwrap_or_else(|fault| panic!("{empty:?}: {fault}"));
        assert!(bounds.processes.is_empty(), "{empty:?}");
    }
}

#[test]
fn a_fault_of_the_lane_s_settings_stops_the_credit_of_the_workspace_lane_alone() {
    use crate::verify_receipts::rejudge::LaneJudges;
    let inventory = r#"{"qualified": {"fuzz": {"rows": []}}}"#;
    let credit = |name: &str, script: &str, job: &str| {
        let top = Scratch::new(name);
        fs::create_dir(top.0.join("scripts")).expect("the scripts directory is made");
        fs::write(top.0.join(LANE_SCRIPT), script).expect("the lane script is written");
        fs::write(top.0.join(super::INVENTORY), inventory).expect("the inventory is written");
        let evidence = Scratch::new("verify-receipts-settings-evidence");
        let judges = Rejudges {
            checkout: Ok(Checkout {
                top: &top.0,
                quint: Runner::new(Starts::own(&top.0)),
                declaration: QuintDeclaration::new(&top.0),
                catalog: json::parse(r#"{"records": []}"#).unwrap(),
                inventory: json::parse(inventory).unwrap(),
                fuzz: vec![Text::from("fuzz")],
                qualified: Vec::new(),
            }),
            starts: Starts::own(&top.0),
        };
        let receipt = json::parse("{}").unwrap();
        judges
            .credit(&receipt, &Text::from(job), None, &"r1".into(), &evidence.0)
            .map(|refusals| {
                refusals
                    .iter()
                    .map(|refused| refused.code)
                    .collect::<Vec<_>>()
            })
            .map_err(|fault| fault.to_string())
    };
    let twice = format!("{LANE}LIBRARY_PEAK_MIB=1\n");
    let fault = "AttributeError: scripts/rust-lane.sh assigns LIBRARY_PEAK_MIB on 2 lines";
    assert_eq!(
        credit("settings-twice-workspace", &twice, "workspace"),
        Err(fault.to_owned())
    );
    let refused = credit("settings-once-workspace", LANE, "workspace");
    assert!(refused.is_ok_and(|codes| !codes.is_empty()), "{LANE}");
    let other = credit("settings-twice-fuzz", &twice, "fuzz");
    assert_eq!(other, credit("settings-once-fuzz", LANE, "fuzz"));
    assert!(other.is_ok_and(|codes| !codes.is_empty()));
}

#[test]
fn a_setting_assigned_on_two_lines_is_a_fault_in_either_order() {
    for (name, second) in [
        ("LIBRARY_TREE_PEAK_MIB", "LIBRARY_TREE_PEAK_MIB=4096\n"),
        (
            "LIBRARY_TREE_PEAK_MIB",
            "  LIBRARY_TREE_PEAK_MIB=$((1 << 20))\n",
        ),
        (
            "LIBRARY_TREE_PEAK_MIB",
            "export LIBRARY_TREE_PEAK_MIB=4096\n",
        ),
        (
            "LIBRARY_TREE_PEAK_MIB",
            "declare -r -i LIBRARY_TREE_PEAK_MIB=4096\n",
        ),
        ("LIBRARY_PEAK_MIB", "\tLIBRARY_PEAK_MIB+=0\n"),
        ("CONTRACT_CASE", "local CONTRACT_CASE=unit::two\n"),
        (
            "UNIT_TEST_PROCESSES",
            "UNIT_TEST_PROCESSES=('else-[0-9a-f]+')\n",
        ),
        (
            "LIBRARY_TREE_PEAK_MIB",
            "declare -r OTHER=1 LIBRARY_TREE_PEAK_MIB=4096\n",
        ),
        ("LIBRARY_PEAK_MIB", "true; LIBRARY_PEAK_MIB=1\n"),
        ("LIBRARY_PEAK_MIB", "true;LIBRARY_PEAK_MIB=1\n"),
        ("LIBRARY_PEAK_MIB", "[ -z \"$CI\" ] && LIBRARY_PEAK_MIB=1\n"),
        ("CONTRACT_CASE", "OTHER='a b' CONTRACT_CASE=unit::two\n"),
        (
            "UNIT_TEST_PROCESSES",
            "UNIT_TEST_PROCESSES[0]='else-[0-9a-f]+'\n",
        ),
        (
            "UNIT_TEST_PROCESSES",
            "UNIT_TEST_PROCESSES[${#UNIT_TEST_PROCESSES[@]}]+='else-[0-9a-f]+'\n",
        ),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[\"]\"]=x\n"),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[\"[\"]=x\n"),
        (
            "UNIT_TEST_PROCESSES",
            "UNIT_TEST_PROCESSES[${at[0]:-0}]=x\n",
        ),
        ("UNIT_TEST_PROCESSES", ": \"${UNIT_TEST_PROCESSES[5]=x}\"\n"),
        (
            "LIBRARY_PEAK_MIB",
            "echo \"$LIBRARY_PEAK_MIB\"; LIBRARY_PEAK_MIB=1\n",
        ),
    ] {
        let fault = format!("AttributeError: scripts/rust-lane.sh assigns {name} on 2 lines");
        for script in [format!("{LANE}{second}"), format!("{second}{LANE}")] {
            let refused = declared("bounds-twice", &script).map(|_| ());
            assert_eq!(refused, Err(fault.clone()), "{script}");
        }
    }
    let read = "# LIBRARY_TREE_PEAK_MIB=4096\nOTHER_LIBRARY_PEAK_MIB=1\n\
                echo \"$LIBRARY_PEAK_MIB=$CONTRACT_CASE\"\n\
                for process in \"${UNIT_TEST_PROCESSES[@]}\"; do seen[$process]=1; done\n";
    assert!(declared("bounds-comment", &format!("{LANE}{read}")).is_ok());
}

#[test]
fn a_process_list_in_another_form_than_single_quoted_patterns_is_a_fault() {
    let fault = "ValueError: scripts/rust-lane.sh lists UNIT_TEST_PROCESSES in another form than \
                 patterns in single quotes parted by spaces, tabs or line feeds";
    let listed = "('replay-[0-9a-f]+' 'other-[0-9a-f]+')";
    assert_eq!(LANE.matches(listed).count(), 1);
    for other in [
        "(\"replay-[0-9a-f]+\" \"other-[0-9a-f]+\")",
        "('replay-[0-9a-f]+' \"other-[0-9a-f]+\")",
        "('replay-[0-9a-f]+' other-[0-9a-f]+)",
        "('replay-[0-9a-f]+''other-[0-9a-f]+')",
        "(replay)",
        "('replay-[0-9a-f]+'\u{a0}'other-[0-9a-f]+')",
        "('replay-[0-9a-f]+'\r'other-[0-9a-f]+')",
        "('replay-[0-9a-f]+'\r\n'other-[0-9a-f]+')",
        "('replay-[0-9a-f]+'\u{b}'other-[0-9a-f]+')",
        "('replay-[0-9a-f]+' 'other-\r[0-9a-f]+')",
    ] {
        let refused = declared("bounds-list", &LANE.replace(listed, other)).map(|_| ());
        assert_eq!(refused, Err(fault.to_owned()), "{other:?}");
    }
    for parted in [
        "('replay-[0-9a-f]+'\t'other-[0-9a-f]+')",
        "(\n  'replay-[0-9a-f]+'\n  'other-[0-9a-f]+'\n)",
    ] {
        let bounds = declared("bounds-list", &LANE.replace(listed, parted))
            .unwrap_or_else(|fault| panic!("{parted:?}: {fault}"));
        assert_eq!(
            bounds.processes,
            ["replay-[0-9a-f]+", "other-[0-9a-f]+"],
            "{parted:?}"
        );
    }
}
