//! The second judgment starts a judge after every catalog record passes the shape rule, and
//! `receipt` and `credit` take the last of two modules.

use std::cell::OnceCell;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{CWD, FileType, Mode, mknodat};

use super::{Checkout, Rejudges, bounds, request};
use crate::args::Parsed;
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::restart::{Start, started_again};
use crate::verify_receipts::arguments::parse;
use crate::verify_receipts::children::{JUDGE, READ};
use crate::verify_receipts::credit::Refused;
use crate::verify_receipts::quint_cases::Runner;
use crate::verify_receipts::quint_declaration::QuintDeclaration;
use crate::verify_receipts::rejudge::{Expectation, LaneJudges, recredit};
use crate::verify_receipts::shared::READ_LIMIT;
use crate::verify_receipts::starts::Starts;
use crate::verify_receipts::test_support::{fifo_at, unwaited};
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
        top: &top,
        checkout: OnceCell::from(Ok(Checkout {
            top: &top,
            quint: Runner::new(Starts::own(&top)),
            declaration: QuintDeclaration::new(&top),
            catalog: json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap(),
            inventory: inventory.clone(),
            fuzz: vec![Text::from("fuzz")],
            qualified: Vec::new(),
        })),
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

/// A record whose `id` passes 256 characters fails the shape rule, so the second judgment names
/// it once, by its first 256 characters, and no refusal of credit carries the `id`. A record at
/// the bound is credited, and credit's refusal names it whole.
#[test]
fn the_second_judgment_refuses_a_record_whose_id_passes_256_characters_ahead_of_credit() {
    let cited = |id: &str| format!("[{}]", record(id, "fuzz", r#"["a::one"]"#));
    let at = "\u{e9}".repeat(256);
    let credited = second(&cited(&at));
    let missing = format!(
        "missing-result {}",
        json::line(&Value::String(at.as_str().into()))
    );
    assert!(credited.contains(&missing), "{credited:?}");

    let refusals = again(&cited(&"\u{e9}".repeat(12_000_000)));
    let reply: usize = refusals
        .iter()
        .map(|refused| json::line(&refused.row()).len())
        .sum();
    assert!(reply < 4096, "a reply of {reply} bytes");
    let named: Vec<(&str, &Value, &Value)> = refusals
        .iter()
        .map(|refused| (refused.code, &refused.record, &refused.reason))
        .collect();
    let text = |words: String| Value::String(Text::from(words));
    let reason = "id must hold at most 256 characters; the record is named by the first 256 \
                  characters of its id, which holds 11999744 more";
    assert_eq!(
        named,
        [("malformed-record", &text(at), &text(reason.to_owned()))]
    );
}

/// The judges read the checkout at their first judgment and keep that read: a checkout that
/// reads answers from its catalog, and a top that holds no checkout answers each judgment with
/// the fault of its one read.
#[test]
fn the_judges_read_the_checkout_at_their_first_judgment_and_keep_that_read() {
    let top = checkout();
    let judges = Rejudges::new(&top);
    assert!(judges.checkout.get().is_none());
    assert_eq!(judges.malformed_records(), Ok(Vec::new()));
    assert!(matches!(judges.checkout.get(), Some(Ok(_))));

    let bare = Scratch::new("verify-receipts-rejudges-bare");
    let judges = Rejudges::new(&bare.0);
    assert!(judges.checkout.get().is_none());
    let fault = judges
        .malformed_records()
        .expect_err("the top holds no inventory");
    assert!(
        fault.to_string().starts_with("Crash: unreadable "),
        "{fault}"
    );
    fs::create_dir(bare.0.join("scripts")).expect("the directory is made");
    fs::write(bare.0.join("scripts/test-inventory.json"), "{}").expect("the file is written");
    assert_eq!(judges.malformed_records(), Err(fault));
}

const STARTED: &str = "KESTRIKE_REJUDGE_CHILD_STARTED";
const ROLE: &str = "KESTRIKE_REJUDGE_CHILD_ROLE";

/// The inventory a case writes into the FIFO at the checkout's inventory path.
const FED: &str = r#"{"qualified": {"fuzz": {"rows": []}}}"#;

/// `WAIT` bounds the role's run and the feeder's loop.
const WAIT: Duration = Duration::from_secs(120);

/// The role serves the aggregate's child that the lines of `words` spell, for the checkout `top`,
/// both in the directory `ROLE` names. It writes its process id there ahead of the child's first
/// step, and the child's exit code and document behind its last.
#[test]
fn role_of_a_child_of_the_aggregate() {
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let id = std::process::id().to_string();
    fs::write(directory.join("pid"), id).expect("the role writes its id");
    let words = fs::read_to_string(directory.join("words")).expect("the words are read");
    let words: Vec<OsString> = words.lines().map(OsString::from).collect();
    let mut out = Vec::new();
    let code = super::child(&directory.join("top"), &words, &mut out);
    let document = format!("exit {code}: {}", String::from_utf8_lossy(&out));
    fs::write(directory.join("document"), document).expect("the role writes the document");
}

/// The soft limit of the address space that the `limits` file of a process states.
fn address_space(limits: &Path) -> String {
    let limits = fs::read_to_string(limits).expect("the limits are read");
    let line = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max address space"));
    let soft = line.and_then(|line| line.split_whitespace().next());
    soft.expect("the limits state the address space").to_owned()
}

/// `fed` offers the FIFO `inventory` a writer once each millisecond until `done` holds. The
/// kernel admits a writer that does not block only while a reader holds the FIFO open, so each
/// writer it admits shows an open by the role, whose id stands in `pid`. For the first writer of
/// each open that `fed` tells apart, it notes whether the role's address-space limit differs from
/// the limit of this process, which the role started with, and writes [`FED`].
fn fed(inventory: PathBuf, pid: PathBuf, done: Arc<AtomicBool>) -> thread::JoinHandle<Vec<bool>> {
    thread::spawn(move || {
        let own = address_space(Path::new("/proc/self/limits"));
        let ends = Instant::now() + WAIT;
        let mut bounded = Vec::new();
        let mut held = false;
        let mut writing = OpenOptions::new();
        writing.write(true).custom_flags(libc::O_NONBLOCK);
        while !done.load(Ordering::Relaxed) && Instant::now() < ends {
            match writing.open(&inventory) {
                Ok(mut end) if !held => {
                    let role = fs::read_to_string(&pid).expect("the role wrote its id");
                    let limits = PathBuf::from(format!("/proc/{role}/limits"));
                    bounded.push(address_space(&limits) != own);
                    end.write_all(FED.as_bytes())
                        .expect("the role holds the FIFO");
                    held = true;
                }
                Ok(_) => {}
                Err(_) => held = false,
            }
            thread::sleep(Duration::from_millis(1));
        }
        bounded
    })
}

/// `served` runs the role on `words` for a checkout whose inventory is a FIFO, with the evidence
/// directory `evidence` beside it holding `receipt` as its `receipt.json` where one is given.
/// `words` holds `EVIDENCE` for the directory's path. It returns what [`fed`] noted at each open
/// of the inventory, and the role's document.
fn served(evidence: &str, receipt: Option<&str>, words: &[&str]) -> (Vec<bool>, String) {
    let scratch = Scratch::new("verify-receipts-child");
    let inventory = scratch.0.join("top/scripts/test-inventory.json");
    fs::create_dir_all(inventory.parent().expect("a directory")).expect("the directory is made");
    let mode = Mode::from_raw_mode(0o600);
    mknodat(CWD, inventory.as_path(), FileType::Fifo, mode, 0).expect("the FIFO is made");
    let lane = scratch.0.join(evidence);
    fs::create_dir(&lane).expect("the evidence directory is made");
    if let Some(receipt) = receipt {
        fs::write(lane.join("receipt.json"), receipt).expect("the receipt is written");
    }
    let lane = lane.to_str().expect("the scratch path is text");
    let words: Vec<&str> = words
        .iter()
        .map(|word| if *word == "EVIDENCE" { lane } else { word })
        .collect();
    fs::write(scratch.0.join("words"), words.join("\n")).expect("the words are written");
    let mut command = Command::new(std::env::current_exe().expect("the test executable is named"));
    command
        .args([
            "--exact",
            "verify_receipts::command::tests::role_of_a_child_of_the_aggregate",
            "--test-threads=1",
        ])
        .env(ROLE, &scratch.0);
    let start = Start::of(&mut command, STARTED);
    let done = Arc::new(AtomicBool::new(false));
    let feeder = fed(inventory, scratch.0.join("pid"), Arc::clone(&done));
    let output = crate::restart::bounded(command, WAIT);
    done.store(true, Ordering::Relaxed);
    let bounded = feeder.join().expect("the feeder ends");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    start.expect_taken();
    let document = fs::read_to_string(scratch.0.join("document")).expect("the role served");
    (bounded, document)
}

#[test]
fn a_reading_child_opens_no_inventory_of_the_checkout() {
    let words = [READ, "EVIDENCE", "r1", "unselected", "classify"];
    let (opens, document) = served("evidence-x-77-2", None, &words);
    assert_eq!(opens, [false; 0], "the child opened the inventory");
    assert_eq!(document, "exit 0: {\"value\": {\"unread\": true}}\n");
}

/// A judging child opens the checkout's inventory under its address-space bound alone: at each
/// open the feeder tells apart, the child's limit differs from the limit it started with. The
/// lane's judge then reads the checkout, whose inventory is no regular file, and the child
/// answers with that read's fault as the lane's refusal.
#[test]
fn a_judging_child_reads_the_checkout_under_its_address_space_bound() {
    let receipt = r#"{"job": "fuzz", "module": null}"#;
    let digest = python::hexdigest(br#"{"job":"fuzz","module":null}"#);
    let words = [JUDGE, "EVIDENCE", "r1", "77", "2", digest.as_str()];
    let (opens, document) = served("evidence-fuzz-77-2", Some(receipt), &words);
    assert!(!opens.is_empty(), "the child opened no inventory");
    assert_eq!(opens, vec![true; opens.len()], "an open ahead of the bound");
    let refused = "exit 0: {\"value\": [{\"code\": \"unbound-input\", \"record\": null, \
                   \"reason\": \"the lane's evidence cannot be judged again: unreadable ";
    assert!(document.starts_with(refused), "{document}");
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
    ] {
        let fault = format!("AttributeError: scripts/rust-lane.sh assigns {name} on 2 lines");
        for script in [format!("{LANE}{second}"), format!("{second}{LANE}")] {
            let refused = declared("bounds-twice", &script).map(|_| ());
            assert_eq!(refused, Err(fault.clone()), "{script}");
        }
    }
    let commented = format!("{LANE}# LIBRARY_TREE_PEAK_MIB=4096\nOTHER_LIBRARY_PEAK_MIB=1\n");
    assert!(declared("bounds-comment", &commented).is_ok());
}

#[test]
fn a_process_list_in_another_form_than_single_quoted_patterns_is_a_fault() {
    let fault = "ValueError: scripts/rust-lane.sh lists UNIT_TEST_PROCESSES in another form than \
                 patterns in single quotes parted by white space";
    let listed = "('replay-[0-9a-f]+' 'other-[0-9a-f]+')";
    assert_eq!(LANE.matches(listed).count(), 1);
    for other in [
        "(\"replay-[0-9a-f]+\" \"other-[0-9a-f]+\")",
        "('replay-[0-9a-f]+' \"other-[0-9a-f]+\")",
        "('replay-[0-9a-f]+' other-[0-9a-f]+)",
        "('replay-[0-9a-f]+''other-[0-9a-f]+')",
        "(replay)",
    ] {
        let refused = declared("bounds-list", &LANE.replace(listed, other)).map(|_| ());
        assert_eq!(refused, Err(fault.to_owned()), "{other}");
    }
}
