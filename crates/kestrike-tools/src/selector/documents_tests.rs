use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::selector::{cited_tests, serve};
use crate::text::Text;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn served_at(top: &Path, args: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(top, &args, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 streams");
    (code, text(out), text(err))
}

fn document(args: &[&str]) -> Value {
    let (code, out, err) = served_at(&top(), args);
    assert_eq!((code, err.as_str()), (0, ""), "{args:?}");
    assert!(
        out.ends_with('\n') && out.matches('\n').count() == 1,
        "{out:?}"
    );
    json::parse(out.trim_end()).expect("the document is JSON")
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("{key} stands")),
        other => panic!("{other:?} is no object"),
    }
}

fn copied(scratch: &Scratch) -> PathBuf {
    let made = scratch.0.join("top");
    for file in [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        let path = made.join(file);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::copy(top().join(file), path).expect("the file is copied");
    }
    made
}

fn relinked(top: &Path, name: &str) {
    let held = format!("{name}-held");
    fs::rename(top.join(name), top.join(&held)).expect("the directory is moved");
    symlink(&held, top.join(name)).expect("the link is made");
}

fn refusal(path: &Path, link: &Path) -> String {
    format!(
        "select-tests: unreadable input {}: {} is a symbolic link\n",
        path.display(),
        link.display()
    )
}

/// Matching the checkout's `inventory` output establishes a working baseline before `relinked`
/// introduces the symlink.
#[test]
fn a_linked_directory_of_the_catalog_or_of_the_inventory_is_refused() {
    for (directory, file) in [
        ("verification", "verification/obligations.json"),
        ("scripts", "scripts/test-inventory.json"),
    ] {
        let scratch = Scratch::new("selector-documents");
        let made = copied(&scratch);
        let whole = served_at(&made, &["inventory"]);
        assert_eq!((whole.0, whole.2.as_str()), (0, ""), "{directory}");
        assert_eq!(whole.1, served_at(&top(), &["inventory"]).1, "{directory}");
        relinked(&made, directory);
        let words = refusal(&made.join(file), &made.join(directory));
        for args in [
            &["inventory"][..],
            &["registry", "--today", "9999-01-01"],
            &["harness", "--module", "none"],
            &["samples"],
        ] {
            let (code, out, err) = served_at(&made, args);
            assert_eq!((code, out.as_str()), (2, ""), "{directory} {args:?}");
            assert_eq!(err, words, "{directory} {args:?}");
        }
        let reason = words
            .strip_prefix("select-tests: ")
            .and_then(|rest| rest.strip_suffix('\n'))
            .expect("the refusal's line");
        let absent = made.join("absent.txt");
        let absent = absent.to_str().expect("UTF-8");
        let judging = [
            "--cfg",
            "loom",
            "--module",
            "credit_model",
            "--list",
            absent,
            "--ignored",
            absent,
        ];
        let refused = |report: &Value| {
            assert_eq!(json::line(member(report, "code")), "2", "{directory}");
            let Value::String(found) = member(report, "reason") else {
                panic!("{report:?} holds no reason");
            };
            assert_eq!(found.to_str(), Some(reason), "{directory}");
        };
        let (code, out, err) = served_at(&made, &[&["listing"][..], &judging].concat());
        assert_eq!((code, err.as_str()), (2, words.as_str()), "{directory}");
        refused(&json::parse(out.trim_end()).expect("the report is JSON"));
        let run = [
            &["judged"][..],
            &judging,
            &["--output", absent, "--exit", "0"],
        ]
        .concat();
        let (code, out, err) = served_at(&made, &run);
        assert_eq!((code, err.as_str()), (0, ""), "{directory}");
        let judged = json::parse(out.trim_end()).expect("the document is JSON");
        refused(member(&judged, "report"));
    }
}

#[test]
fn a_catalog_operand_is_walked_from_the_top_where_it_lies_below_it_and_from_the_root_otherwise() {
    let scratch = Scratch::new("selector-documents");
    let made = copied(&scratch);
    let whole = served_at(&made, &["inventory"]);
    assert_eq!((whole.0, whole.2.as_str()), (0, ""));
    let outside = scratch.0.join("outside");
    fs::create_dir(&outside).expect("the directory is made");
    fs::copy(
        made.join("verification/obligations.json"),
        outside.join("catalog.json"),
    )
    .expect("the catalog is copied");
    symlink("outside", scratch.0.join("alias")).expect("the link is made");
    symlink("verification", made.join("alias")).expect("the link is made");
    let served = |catalog: &Path| {
        let operand = catalog.to_str().expect("UTF-8");
        served_at(&made, &["inventory", "--catalog", operand])
    };
    for direct in [
        outside.join("catalog.json"),
        made.join("verification/obligations.json"),
    ] {
        assert_eq!(served(&direct), whole, "{direct:?}");
    }
    for (linked, link) in [
        (
            scratch.0.join("alias/catalog.json"),
            scratch.0.join("alias"),
        ),
        (made.join("alias/obligations.json"), made.join("alias")),
    ] {
        let (code, out, err) = served(&linked);
        assert_eq!((code, out.as_str()), (2, ""), "{linked:?}");
        assert_eq!(err, refusal(&linked, &link), "{linked:?}");
    }
    let reached = scratch.0.join("reached");
    symlink("top", &reached).expect("the link is made");
    assert_eq!(served_at(&reached, &["inventory"]), whole);
    let below = reached.join("verification/obligations.json");
    let operand = below.to_str().expect("UTF-8");
    let through = served_at(&reached, &["inventory", "--catalog", operand]);
    assert_eq!(through, whole);
    let (code, out, err) = served(&below);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(err, refusal(&below, &reached));
}

#[test]
fn the_inventory_document_is_the_declared_inventory_with_its_ignores() {
    let inventory = document(&["inventory"]);
    let Value::String(baseline) = member(&inventory, "baseline") else {
        panic!("a baseline");
    };
    assert_eq!(baseline.len(), 40);
    assert!(matches!(
        member(member(&inventory, "miri"), "ignored"),
        Value::Array(_)
    ));
}

#[test]
fn the_registry_document_keys_each_gap_by_its_row() {
    let registry = document(&["registry", "--today", "9999-01-01"]);
    let Value::Array(rows) = member(&registry, "rows") else {
        panic!("the rows");
    };
    assert!(!rows.is_empty());
    let Value::Array(gaps) = member(&registry, "policy_gaps") else {
        panic!("the gaps");
    };
    let quarantined = rows
        .iter()
        .filter(|row| matches!(member(row, "class"), Value::String(class) if *class == "flaky-quarantine"))
        .count();
    assert_eq!(
        gaps.len(),
        quarantined,
        "every quarantine row has expired by 9999"
    );
    for gap in gaps {
        for key in ["cfg", "target", "id", "gap"] {
            assert!(matches!(member(gap, key), Value::String(_)), "{key}");
        }
    }
    let (code, out, err) = served_at(&top(), &["registry", "--today", "9999-1-1"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: unexpected ValueError: Invalid isoformat string: '9999-1-1'\n"
    );
}

#[test]
fn the_summaries_document_holds_each_target_s_counts_and_names() {
    let scratch = Scratch::new("selector-documents");
    let run = scratch.0.join("run.txt");
    let text = concat!(
        "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123abcd)\n",
        "test a::one ... ok\n",
        "test a::two ... ignored\n",
        "test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    );
    fs::write(&run, text).expect("the run is written");
    let output = run.to_str().expect("UTF-8");
    let summaries = document(&["summaries", "--output", output]);
    let target = member(&summaries, "kestrike");
    assert_eq!(
        json::line(target),
        r#"{"lines": 1, "passed": 1, "failed": 0, "ignored": 1, "filtered": 0, "ok": ["a::one"], "FAILED": [], "ignored_names": ["a::two"]}"#
    );
    fs::write(&run, "test result: nonsense\n").expect("the run is written");
    let (code, out, err) = served_at(&top(), &["summaries", "--output", output]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: malformed summary in <listing>: 'test result: nonsense'\n"
    );
}

#[test]
fn the_harness_document_names_a_lane_s_harness_and_refuses_another_lane() {
    let inventory = document(&["inventory"]);
    let Value::Object(lanes) = member(&inventory, "qualified") else {
        panic!("the qualified map");
    };
    let mut kinds = Vec::new();
    for (name, lane) in lanes.iter() {
        let Value::Object(lane) = lane else { continue };
        if lane.get("target").is_none() {
            continue;
        }
        let harness = document(&["harness", "--module", name.to_str().expect("UTF-8")]);
        kinds.push(json::line(member(&harness, "harness")));
    }
    assert!(kinds.iter().any(|kind| kind == "\"libtest\""), "{kinds:?}");
    for (lane, kind) in [
        ("campaigns", "custom"),
        ("search", "libtest"),
        ("isa-x86-64", "libtest"),
    ] {
        let harness = document(&["harness", "--module", lane]);
        assert_eq!(
            member(&harness, "harness"),
            &Value::String(kind.into()),
            "{lane}"
        );
    }
    assert!(
        kinds
            .iter()
            .all(|kind| kind == "\"libtest\"" || kind == "\"custom\""),
        "{kinds:?}"
    );
    let (code, out, err) = served_at(&top(), &["harness", "--module", "nowhere"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_eq!(
        err,
        "select-tests: the qualified cfg needs --module naming a test lane; 'nowhere' is not one\n"
    );
}

#[test]
fn the_judged_document_exits_0_whatever_the_report_s_code() {
    let scratch = Scratch::new("selector-judged");
    let absent = scratch.0.join("absent.txt");
    let absent = absent.to_str().expect("UTF-8");
    let (code, out, err) = served_at(
        &top(),
        &[
            "judged",
            "--cfg",
            "loom",
            "--module",
            "credit_model",
            "--list",
            absent,
            "--ignored",
            absent,
            "--output",
            absent,
            "--exit",
            "0",
        ],
    );
    assert_eq!((code, err.as_str()), (0, ""));
    let judged = json::parse(out.trim_end()).expect("JSON");
    assert_eq!(json::line(member(member(&judged, "report"), "code")), "2");
    assert_eq!(member(&judged, "summaries"), &Value::Null);
}

/// `required` reads the printed inventory `out` once and returns the tests it requires of the
/// `kestrike` target of the `kestrike` crate.
fn required(out: &str) -> BTreeSet<String> {
    let inventory = json::parse(out.trim_end()).expect("the inventory is JSON");
    let mut held = &inventory;
    for key in ["ordinary", "kestrike", "required", "kestrike", "tests"] {
        held = member(held, key);
    }
    let Value::Array(tests) = held else {
        panic!("{held:?} is no list of tests");
    };
    tests
        .iter()
        .filter_map(|name| match name {
            Value::String(name) => name.to_str().map(str::to_owned),
            _ => None,
        })
        .collect()
}

/// The alternate catalog differs from the default in three places. It cites a probe in the place
/// of one test that the default's inventory requires and one record alone cites. It names a
/// second probe as the `test` of one control of which the same holds. And it lacks one record
/// whose every cited test the default's inventory requires and no other record cites. An
/// inventory made from both catalogs together, the operand's records laid over the default's,
/// would still require the replaced test and the tests of the dropped record; one that took its
/// controls from the default would require the replaced control's test and not the second probe.
/// On the last of the operand's three paths the default catalog under the top is no JSON, so a
/// selector that read it beside the operand's would refuse there. Each printed inventory is read
/// once.
#[test]
fn a_catalog_operand_supplies_the_controls_of_the_inventory_it_prints() {
    let scratch = Scratch::new("selector-documents");
    let made = copied(&scratch);
    let probe = "catalog_fixture::only_here";
    let default = served_at(&made, &["inventory"]);
    assert_eq!((default.0, default.2.as_str()), (0, ""));
    let wanted = required(&default.1);
    let held =
        fs::read_to_string(made.join("verification/obligations.json")).expect("the catalog reads");
    let mut alternate = json::parse(&held).expect("the catalog is JSON");
    let records = match &mut alternate {
        Value::Object(catalog) => match catalog.get_mut("records") {
            Some(Value::Array(records)) => records,
            other => panic!("{other:?} is no list of records"),
        },
        other => panic!("{other:?} is no object"),
    };
    let all: Vec<Text> = records.iter().flat_map(cited_tests).collect();
    let alone = |name: &Text| all.iter().filter(|cited| *cited == name).count() == 1;
    let replaced = records
        .iter_mut()
        .filter_map(|record| match record {
            Value::Object(record)
                if matches!(record.get("job"), Some(Value::String(job)) if *job == "workspace") =>
            {
                match record.get_mut("tests") {
                    Some(Value::Array(tests)) => Some(tests),
                    _ => None,
                }
            }
            _ => None,
        })
        .flatten()
        .find_map(|test| match test {
            Value::String(name) if alone(name) && wanted.contains(&name.to_string()) => {
                Some(std::mem::replace(name, probe.into()).to_string())
            }
            _ => None,
        })
        .expect("a workspace record cites a required test that no other record cites");
    let workspace = |record: &Value| {
        matches!(record, Value::Object(record)
            if matches!(record.get("job"), Some(Value::String(job)) if *job == "workspace"))
    };
    let control = "catalog_fixture::control_only_here";
    let controlled = records
        .iter_mut()
        .filter(|record| workspace(record))
        .filter_map(|record| match record {
            Value::Object(record) => match record.get_mut("controls") {
                Some(Value::Array(controls)) => Some(controls),
                _ => None,
            },
            _ => None,
        })
        .flatten()
        .find_map(|held| match held {
            Value::Object(held) => match held.get_mut("test") {
                Some(Value::String(name)) if alone(name) && wanted.contains(&name.to_string()) => {
                    Some(std::mem::replace(name, control.into()).to_string())
                }
                _ => None,
            },
            _ => None,
        })
        .expect("a workspace record holds a control whose required test no other record cites");
    // The two edited records cite a probe, which the default's inventory does not require, so the
    // record that goes is a third one.
    let gone = records
        .iter()
        .position(|record| {
            let names = cited_tests(record);
            workspace(record)
                && !names.is_empty()
                && names
                    .iter()
                    .all(|name| alone(name) && wanted.contains(&name.to_string()))
        })
        .expect("a workspace record cites only required tests that no other record cites");
    let dropped: Vec<String> = cited_tests(&records.remove(gone))
        .iter()
        .map(ToString::to_string)
        .collect();
    let alternate = json::line(&alternate);
    let reached = scratch.0.join("reached");
    symlink("top", &reached).expect("the link is made");
    assert!(!wanted.contains(probe) && wanted.contains(&replaced));
    assert!(!wanted.contains(control) && wanted.contains(&controlled));
    assert!(!dropped.is_empty() && dropped.iter().all(|name| wanted.contains(name)));
    for (path, (top, catalog)) in [
        (&made, scratch.0.join("alternate.json")),
        (&made, made.join("verification/alternate.json")),
        (&reached, reached.join("verification/alternate.json")),
    ]
    .into_iter()
    .enumerate()
    {
        if path == 2 {
            // The default catalog is no JSON on the last path: an operand's inventory reads
            // the operand's catalog alone.
            fs::write(made.join("verification/obligations.json"), "{")
                .expect("the default catalog is written");
        }
        fs::write(&catalog, &alternate).expect("the catalog is written");
        let operand = catalog.to_str().expect("UTF-8");
        let (code, out, err) = served_at(top, &["inventory", "--catalog", operand]);
        assert_eq!((code, err.as_str()), (0, ""), "{operand}");
        let held = required(&out);
        assert!(
            held.contains(probe) && !held.contains(&replaced),
            "{operand}"
        );
        assert!(
            held.contains(control) && !held.contains(&controlled),
            "{operand}: the output holds the operand's control and not the default's"
        );
        let kept: Vec<&String> = dropped.iter().filter(|name| held.contains(*name)).collect();
        assert!(
            kept.is_empty(),
            "{operand}: the output holds {kept:?} of the dropped record"
        );
    }
}

#[test]
fn a_catalog_operand_spelled_with_a_trailing_separator_is_refused_as_no_directory() {
    let scratch = Scratch::new("selector-documents");
    let made = copied(&scratch);
    let whole = served_at(&made, &["inventory"]);
    assert_eq!((whole.0, whole.2.as_str()), (0, ""));
    let below = made.join("verification/obligations.json");
    let outside = scratch.0.join("catalog.json");
    fs::copy(&below, &outside).expect("the catalog is copied");
    let served = |operand: &str| served_at(&made, &["inventory", "--catalog", operand]);
    let no_directory = std::io::Error::from_raw_os_error(libc::ENOTDIR);
    for catalog in [&below, &outside] {
        let plain = catalog.to_str().expect("UTF-8");
        assert_eq!(served(plain), whole, "{plain}");
        for suffix in ["/", "/."] {
            let operand = format!("{plain}{suffix}");
            let words = format!("select-tests: unreadable input {operand}: {no_directory}\n");
            assert_eq!(served(&operand), (2, String::new(), words), "{operand}");
        }
    }
    let interior = made.join("verification/./obligations.json");
    assert_eq!(served(interior.to_str().expect("UTF-8")), whole);
}

#[test]
fn a_catalog_operand_that_is_a_fifo_is_refused_as_no_regular_file_inside_ten_seconds() {
    use rustix::fs::{CWD, FileType, Mode, mknodat};

    let scratch = Scratch::new("selector-documents");
    let made = copied(&scratch);
    let pipe = scratch.0.join("pipe.json");
    mknodat(CWD, &pipe, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("the FIFO is made");
    let operand = pipe.to_str().expect("UTF-8").to_owned();
    let words = format!("select-tests: unreadable input {operand}: not a regular file\n");
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(served_at(&made, &["inventory", "--catalog", &operand]));
    });
    let served = receiver
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the command ends with no writer at the FIFO");
    assert_eq!(served, (2, String::new(), words));
}
