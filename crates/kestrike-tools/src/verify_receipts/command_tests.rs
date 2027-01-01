//! The second judgment starts a judge after every catalog record passes the shape rule, and
//! `receipt` and `credit` take the last of two modules.

use std::cell::OnceCell;
use std::ffi::OsString;
use std::fs::{self, File};
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rustix::fs::inotify;

use super::{Checkout, Rejudges, bounds, imported, request};
use crate::args::Parsed;
use crate::environ::{self, Environ};
use crate::heap::{self, refusals};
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
use crate::verify_receipts::test_support::{ROOM, fifo_at, no_room, unwaited, wide};
use crate::verify_receipts::unheld::LANE_SCRIPT;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn a_copy_below_another_repository_has_no_revision() {
    let repository = crate::paths::tests::Scratch::new("verify-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let environ = std::env::vars_os().collect();
    let fault = super::git_revision(&copy, &environ).expect_err("the copy has no commit");
    assert!(
        fault
            .to_string()
            .contains("returned non-zero exit status 128."),
        "{fault}"
    );
    assert!(super::git_revision(&repository.0, &environ).is_ok());
}

#[test]
fn an_inherited_git_directory_of_another_repository_gives_the_checkout_s_own_revision() {
    let own = Scratch::new("verify-own");
    crate::kani::top::tests::copy_below_a_repository(&own);
    let plain: Environ = std::env::vars_os().collect();
    let revision = super::git_revision(&own.0, &plain).expect("the checkout's commit");
    let other = checkout();
    let named = super::git_revision(&other, &plain).expect("the other repository's commit");
    assert_ne!(revision, named);
    let git = Command::new("git")
        .arg("-C")
        .arg(&other)
        .args([
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ])
        .output()
        .expect("git names the other repository");
    let printed = String::from_utf8(git.stdout).expect("the paths are UTF-8");
    let mut inherited = plain;
    for (name, path) in ["GIT_DIR", "GIT_COMMON_DIR"]
        .into_iter()
        .zip(printed.lines())
    {
        environ::set(&mut inherited, name, path.into());
    }
    assert_eq!(super::git_revision(&own.0, &inherited).ok(), Some(revision));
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
            committed: inventory.clone(),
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
    fs::write(&path, b"\xff\n").expect("the script is written");
    assert_eq!(
        read(&scratch.0),
        Err(format!(
            "UnicodeDecodeError: {shown}: invalid utf-8 sequence of 1 bytes from index 0"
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
/// sentence. The crash carries the mark of a refused reservation (`Fault::found_no_room`)
/// and the control's carries none; an import that builds its crash with no mark fails.
#[test]
fn an_imported_receipt_whose_parse_finds_no_room_is_the_crash_of_the_file_and_the_reservation() {
    let scratch = Scratch::new("verify-receipts-import-no-room");
    let receipt = |first: &str| format!(r#"{{"job": "loom", "samples": {}}}"#, wide(first, "0"));
    let path = scratch.0.join("receipt.json");
    let shown = path.display();
    let read = || {
        let read = imported(path.as_os_str());
        read.map(|(read, _)| matches!(read, Value::Object(_)))
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    fs::write(&path, receipt("0")).expect("the receipt is written");
    let fault = format!("Crash: unreadable {shown}: {}", no_room(&receipt("0")));
    let under = refusals(|| heap::limited(ROOM, read));
    assert_eq!(under, (Err((fault, true)), 1));
    assert_eq!(read(), Ok(true));

    fs::write(&path, receipt("nope")).expect("the receipt is written");
    let blamed = read();
    let opens = format!("Crash: unreadable {shown}: ");
    assert!(
        matches!(&blamed, Err((fault, false)) if fault.starts_with(&opens) && !fault.contains("fit in memory")),
        "{blamed:?}"
    );
    assert_eq!(refusals(|| heap::limited(ROOM, read)), (blamed, 0));
}

/// The open of an imported receipt takes no link: a link is refused in its own words with the bytes of
/// the file that it leads to unread, a name with no entry is the crash of an unreadable receipt, and
/// the control is that file under its own name. A look at the entry ahead of the open would give the
/// same words here, so the case does not show that none stands there.
#[test]
fn the_open_of_an_imported_receipt_takes_no_link() {
    let scratch = Scratch::new("verify-receipts-import-link");
    let [file, link, none] =
        ["receipt.json", "link.json", "none.json"].map(|name| scratch.0.join(name));
    fs::write(&file, "{}").expect("the receipt is written");
    std::os::unix::fs::symlink(&file, &link).expect("the link is made");
    let read = |path: &Path| {
        let read = imported(path.as_os_str()).map(|(_, digest)| digest);
        read.map_err(|refused| refused.to_string())
    };
    let refused = format!(
        "Refusal: the imported receipt '{}' is a symbolic link",
        link.display()
    );
    assert_eq!(read(&link), Err(refused));
    let absent = format!(
        "Crash: unreadable {0}: [Errno 2] No such file or directory: '{0}'",
        none.display()
    );
    assert_eq!(read(&none), Err(absent));
    // The SHA-256 digest of the two bytes `{}`.
    let digest = "44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a";
    assert_eq!(read(&file), Ok(digest.to_owned()));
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

/// `malformed_records` requests fewer than 4,096 bytes in total when it reports a record with a
/// 24 MB text `id`.
#[test]
fn a_failing_record_s_id_is_cut_where_it_stands_in_the_catalog() {
    const NEEDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
    let fuzz = [Text::from("fuzz")];
    let long = "\u{e9}".repeat(12_000_000);
    let catalog = |id: &str| {
        json::parse(&format!(r#"{{"records": [{{"id": {id}}}]}}"#)).expect("the case's catalog")
    };
    let named = |refusals: Vec<Refused>| {
        let [refused] = refusals.as_slice() else {
            panic!("one record gives one refusal");
        };
        let reason = json::line(&refused.reason);
        (refused.code, json::line(&refused.record), reason)
    };
    let cut = |more: usize| {
        format!(
            r#""{NEEDS}; the record is named by the first 256 characters of its id, which holds {more} more""#
        )
    };

    let text = catalog(&format!(r#""{long}""#));
    let (refusals, asked) = crate::heap::asked(|| super::malformed_records(&text, &fuzz));
    assert!(asked < 4096, "{asked} bytes asked for a text id");
    let shown = format!(r#""{}""#, "\\u00e9".repeat(256));
    assert_eq!(
        named(refusals.expect("the catalog holds records")),
        ("malformed-record", shown, cut(11_999_744))
    );

    let list = catalog(&format!(r#"["{long}"]"#));
    let refusals = crate::heap::limited(1 << 16, || super::malformed_records(&list, &fuzz));
    let shown = format!(r#""[\"{}\\u""#, "\\\\u00e9".repeat(42));
    assert_eq!(
        named(refusals.expect("the catalog holds records")),
        ("malformed-record", shown, cut(71_999_748))
    );
}

/// The reply lists the fuzz lane's refusal codes in the asserted order, each code once.
#[test]
fn a_lane_whose_refusals_pass_the_reply_s_bound_is_refused_by_its_own_codes() {
    use crate::verify_receipts::starts::REJUDGE;
    use crate::verify_receipts::test_support::{listed_bytes, replied};
    let bound = usize::try_from(REJUDGE.bytes()).expect("the bound is a length");
    let long: Vec<String> = (0..70)
        .map(|at| format!(r#""t{at}::{}""#, "n".repeat(1 << 20)))
        .collect();
    let many: Vec<String> = (0..250_000).map(|at| format!(r#""t::t{at}""#)).collect();
    let records = [
        (record("R1", "fuzz", &format!("[{}]", long.join(", "))), 70),
        (
            record(&"r".repeat(256), "fuzz", &format!("[{}]", many.join(", "))),
            250_000,
        ),
    ];
    for (record, tests) in records {
        let refusals = again(&format!("[{record}]"));
        let missing = refusals
            .iter()
            .filter(|refused| refused.code == "missing-result")
            .count();
        assert_eq!(missing, tests);
        let listed = listed_bytes(&refusals);
        assert!(listed > bound, "{listed} bytes of rows");
        let (reply, codes) = replied(&refusals);
        assert!(reply < 1 << 14, "a reply of {reply} bytes");
        let codes = codes.expect("the reply is a list of rows");
        assert_eq!(
            codes,
            [
                "unbound-input",
                "skipped",
                "missing-provenance",
                "zero-executions",
                "missing-result"
            ]
        );
    }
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

const PLANTED: &str = r#"{"qualified": {"fuzz": {"rows": []}}}"#;

/// `WAIT` bounds the role's run.
const WAIT: Duration = Duration::from_secs(120);

const MAPPED: &str = "/proc/self/statm";

#[test]
fn role_of_a_child_of_the_aggregate() {
    if started_again(STARTED).is_none() {
        return;
    }
    let directory = PathBuf::from(std::env::var_os(ROLE).expect("the role is given a directory"));
    let words = fs::read_to_string(directory.join("words")).expect("the words are read");
    let words: Vec<OsString> = words.lines().map(OsString::from).collect();
    let top = directory.join("top");
    let queue = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)
        .expect("the watch's queue is made");
    let watched = |path: &Path| {
        inotify::add_watch(&queue, path, inotify::WatchFlags::OPEN).expect("the watch is added")
    };
    let bound = watched(Path::new(MAPPED));
    let inventory = watched(&top.join(super::INVENTORY));
    let mut out = Vec::new();
    let code = super::child(&top, &words, &mut out);
    let mut records = [MaybeUninit::<u8>::uninit(); 4096];
    let mut reader = inotify::Reader::new(&queue, &mut records);
    let mut opens = Vec::new();
    loop {
        match reader.next() {
            Ok(record) if record.wd() == bound => opens.push("bound"),
            Ok(record) if record.wd() == inventory => opens.push("inventory"),
            Ok(record) => panic!("the queue holds a record of watch {}", record.wd()),
            Err(rustix::io::Errno::AGAIN) => break,
            Err(error) => panic!("the watch's queue reads: {error}"),
        }
    }
    fs::write(directory.join("opens"), opens.join(" ")).expect("the role writes the opens");
    let document = format!("exit {code}: {}", String::from_utf8_lossy(&out));
    fs::write(directory.join("document"), document).expect("the role writes the document");
}

/// `served` runs the role on `words` for a checkout whose one file is the inventory [`PLANTED`].
/// When `receipt` is `Some`, `served` writes its contents to `receipt.json` in the sibling
/// `evidence` directory, whose path replaces the word `EVIDENCE`. It returns the text of `opens`
/// and the text of `document`, with `SCRATCH` in place of the scratch directory's path.
fn served(evidence: &str, receipt: Option<&str>, words: &[&str]) -> (String, String) {
    let scratch = Scratch::new("verify-receipts-child");
    let inventory = scratch.0.join("top").join(super::INVENTORY);
    fs::create_dir_all(inventory.parent().expect("a directory")).expect("the directory is made");
    fs::write(&inventory, PLANTED).expect("the inventory is written");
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
    let output = crate::restart::bounded(command, WAIT);
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    start.expect_taken();
    let opens = fs::read_to_string(scratch.0.join("opens")).expect("the role recorded the opens");
    let document = fs::read_to_string(scratch.0.join("document")).expect("the role served");
    let shown = scratch.0.to_str().expect("the scratch path is text");
    (opens, document.replace(shown, "SCRATCH"))
}

#[test]
fn a_reading_child_opens_no_inventory_of_the_checkout() {
    let words = [READ, "EVIDENCE", "r1", "unselected", "classify"];
    let (opens, document) = served("evidence-x-77-2", None, &words);
    assert_eq!(opens, "bound", "the child opened the inventory");
    assert_eq!(document, "exit 0: {\"value\": {\"unread\": true}}\n");
}

#[test]
fn a_judging_child_reads_the_checkout_under_its_address_space_bound() {
    let receipt = r#"{"job": "fuzz", "module": null}"#;
    let digest = python::hexdigest(br#"{"job":"fuzz","module":null}"#);
    let words = [JUDGE, "EVIDENCE", "r1", "77", "2", digest.as_str()];
    let (opens, document) = served("evidence-fuzz-77-2", Some(receipt), &words);
    assert_eq!(opens, "bound inventory", "an open ahead of the bound");
    let refused = "exit 0: {\"value\": [{\"code\": \"unbound-input\", \"record\": null, \
                   \"reason\": \"the lane's evidence cannot be judged again: unreadable \
                   SCRATCH/top/verification/obligations.json: ";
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
    let returned = format!("{untold}# a comment\rLIBRARY_TREE_PEAK_MIB=4096\n");
    let bounds = declared("bounds-returned-tree", &returned).expect("a comment declares nothing");
    assert_eq!(bounds.tree_mib, None);
    let returned = format!("{LANE}# a comment\rLIBRARY_PEAK_MIB=1\n");
    let bounds = declared("bounds-returned-peak", &returned).expect("a comment assigns nothing");
    assert_eq!(bounds.peak_mib, 64u64.into());
    assert_eq!(crate::args::integer(&"64\r".into()), Ok(64u64.into()));
    for ended in ["\nLIBRARY_PEAK_MIB=64", "\nLIBRARY_TREE_PEAK_MIB=128"] {
        assert_eq!(LANE.matches(ended).count(), 1, "{ended}");
        let returned = LANE.replace(ended, &format!("{ended}\r"));
        let bounds = declared("bounds-returned-end", &returned)
            .unwrap_or_else(|fault| panic!("{ended}: {fault}"));
        let read = (bounds.peak_mib, bounds.tree_mib);
        assert_eq!(read, (64u64.into(), Some(128u64.into())), "{ended}");
    }
    let returned = LANE.replace("unit::one\n", "unit::one\r\n");
    assert_eq!(
        declared("bounds-returned-case", &returned).map(|_| ()),
        Err("AttributeError: scripts/rust-lane.sh declares no CONTRACT_CASE".to_owned())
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
fn a_mount_case_behind_a_carriage_return_in_a_comment_is_no_case_that_credit_asks_for() {
    let script = format!(
        "{LANE}# a comment\rMOUNT_CASE=other::case\nMOUNT_CASE=(\n  unit::one\n  unit::two\n)\n"
    );
    let bounds = declared("bounds-returned-mount", &script).expect("a comment assigns nothing");
    let gap = |name: &str, unheld: &str| {
        let scratch = Scratch::new(name);
        fs::write(scratch.0.join("unheld.txt"), unheld).expect("the output is written");
        let digest = python::hexdigest(unheld.as_bytes());
        let inputs = json::parse(&format!(r#"{{"unheld.txt": "{digest}"}}"#)).unwrap();
        super::listed_gap(&super::MOUNTED, &bounds.script, &scratch.0, &inputs)
            .expect("the inputs are an object")
            .map(|gap| gap.to_string())
    };
    let listed = "test unit::one ... ok\ntest unit::two ... ok\n";
    assert_eq!(gap("unheld-listed", listed), None);
    let other = gap("unheld-other", "test other::case ... ok\n").expect("a gap");
    assert!(
        other.ends_with("not the one passing run of unit::one and of unit::two outside the hold"),
        "{other}"
    );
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
            top: &top.0,
            checkout: OnceCell::from(Ok(Checkout {
                top: &top.0,
                quint: Runner::new(Starts::own(&top.0)),
                declaration: QuintDeclaration::new(&top.0),
                catalog: json::parse(r#"{"records": []}"#).unwrap(),
                committed: json::parse(inventory).unwrap(),
                inventory: json::parse(inventory).unwrap(),
                fuzz: vec![Text::from("fuzz")],
                qualified: Vec::new(),
            })),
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
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[@]=x\n"),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[@]+=x\n"),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[*]=x\n"),
        ("UNIT_TEST_PROCESSES", "UNIT_TEST_PROCESSES[*]+=x\n"),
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
    for list in ["MOUNT_CASE", "LAB_CASES"] {
        let twice = format!("{LANE}{list}=unit::one\n{list}=(\n  unit::two\n)\n");
        assert_eq!(
            declared("bounds-two-lists", &twice).map(|_| ()),
            Err(format!(
                "AttributeError: scripts/rust-lane.sh assigns {list} on 2 lines"
            ))
        );
    }
    let read = "# LIBRARY_TREE_PEAK_MIB=4096\nOTHER_LIBRARY_PEAK_MIB=1\n\
                echo \"$LIBRARY_PEAK_MIB=$CONTRACT_CASE\"\n\
                for process in \"${UNIT_TEST_PROCESSES[@]}\"; do seen[$process]=1; done\n\
                for process in \"${UNIT_TEST_PROCESSES[*]}\"; do seen[$process]=1; done\n";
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

/// A refused reservation in the credit of an imported receipt is the command's fault, and no
/// credit of the derived receipt in its place. The imported receipt binds an evidence file
/// that stands with spaces behind it up to twice the thread's limit and that the derivation
/// does not read, so the receipt differs from the derived one and the credit of the imported
/// receipt is the first read of that file. Under the limit its buffer is refused the one
/// reservation that would take it past the limit, room for one more chunk of 8,192 bytes, and
/// the judgment ends with that read's fault. With the limit lifted the same receipt is judged
/// and refused for differing from the derived one. A judgment that takes the fault as one of
/// the imported receipt credits the derived receipt in its place and ends with refusals.
#[test]
fn a_refused_reservation_in_the_credit_of_an_imported_receipt_is_the_command_s_fault() {
    use crate::environ::Environ;
    use crate::verify_receipts::receipt::COMMITTED;
    use crate::verify_receipts::test_support::{BUFFER_NO_ROOM, padded};

    let scratch = Scratch::new("verify-receipts-second-credit-no-room");
    let top = scratch.0.join("top");
    let inventory = r#"{"qualified": {"isa-x86-64": {"target": "isa", "rows": []}}}"#;
    for name in COMMITTED {
        let path = top.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = if name == super::INVENTORY {
            inventory
        } else {
            "committed\n"
        };
        fs::write(path, text).unwrap();
    }
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).unwrap();
    let wide = padded("kept");
    let extra = evidence.join("extra.txt");
    fs::write(&extra, &wide).unwrap();
    let receipt = scratch.0.join("receipt.json");
    let bound = format!(
        r#"{{"job": "isa-x86-64", "module": null, "inputs": {{"extra.txt": "{}"}}}}"#,
        python::hexdigest(wide.as_bytes())
    );
    fs::write(&receipt, bound).unwrap();
    let checkout = Checkout {
        top: &top,
        quint: Runner::new(Starts::own(&top)),
        declaration: QuintDeclaration::new(&top),
        catalog: json::parse(r#"{"records": []}"#).unwrap(),
        committed: json::parse(inventory).unwrap(),
        inventory: json::parse(inventory).unwrap(),
        fuzz: Vec::new(),
        qualified: vec![Text::from("isa-x86-64")],
    };
    let (job, revision, environ) = (Text::from("isa-x86-64"), Text::from("r1"), Environ::new());
    let credit = || {
        let imported = Some(receipt.as_os_str());
        let lane = ("credit", &job, None, evidence.as_path(), imported, true);
        let judged = super::judged(&checkout, lane, Vec::new(), &revision, &environ);
        let codes = |judged: super::Judged| -> Vec<&'static str> {
            judged.refusals.iter().map(|refused| refused.code).collect()
        };
        judged
            .map(codes)
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };

    let fault = format!("OSError: {}: {BUFFER_NO_ROOM}", extra.display());
    assert_eq!(
        refusals(|| heap::limited(ROOM, credit)),
        (Err((fault, true)), 1)
    );
    let codes = credit().expect("with room the imported receipt is judged");
    assert_eq!(codes.first(), Some(&"unbound-input"), "{codes:?}");
}
