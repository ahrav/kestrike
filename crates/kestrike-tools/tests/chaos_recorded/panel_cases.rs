//! The case files under `panel_cases/judge-<n>/` record runs of the frozen judge
//! `chaos/judges/core/validity.py` under `prlimit --as` on the tree of the stored run
//! `cluster-stale-read`, each listed with its SHA-256 in that directory's `SHA256SUMS`. The replay
//! starts the built tool on the same tree, with the case's `LC_ALL` and limit, and compares its
//! streams, exit status and receipt with the case's recorded result.
//!
//! A judge-1 case holds its limit under `address_space.kib`, its environment under `env` and its
//! result under `result`; a judge-2 case holds them under `address_space_KiB`, `environment` and
//! the first entry of `runs`; a judge-3 case under `start.address_space`, `env` and its top level.
//! A receipt's `run.judged` is the recorder's wall clock, so the replay compares that one line
//! against the tool's own time.

use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::text::Text;
use sha2::{Digest, Sha256};

use super::judges::now;
use super::limits::differences;
use super::support::{array, document, object, text_of};

/// The recorded file whose row `TEMPLATE` gives each case's tool, base, splice and arguments.
const NAME: &str = "judges_limit_command_recorded.json";

const TEMPLATE: &str =
    "cluster-stale-read.ks-cluster-link-faults.0001-sound.lc_all-c.address-space-32000";

type Planting = (&'static str, u32, u64);

/// Each entry pairs a case file with an optional planting: the document under the stored run's
/// directory, the integer and the count, at the front of that document's object under `filler`.
const CASES: [(&str, Option<Planting>); 23] = [
    (
        "judge-1/case-c3-decision-memoryerror-receipt.json",
        Some(("findings.json", 7, 60_000_000)),
    ),
    (
        "judge-1/case-large-list-284000-c.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    (
        "judge-1/case-large-list-480000-c.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    ("judge-1/case-limit-256000-archive.json", None),
    ("judge-1/case-limit-258000-archive.json", None),
    ("judge-1/case-limit-284000-c.json", None),
    ("judge-1/case-limit-38000-c.json", None),
    ("judge-2/case-c3-decision-32000.json", None),
    (
        "judge-2/case-large-list-284000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    (
        "judge-2/case-large-list-292000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    (
        "judge-2/case-large-list-380000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    (
        "judge-2/case-large-list-480000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    ("judge-2/case-limit-256000.json", None),
    ("judge-2/case-limit-258000.json", None),
    ("judge-2/case-limit-284000.json", None),
    ("judge-2/case-limit-38000.json", None),
    (
        "judge-3/case-c3-decision-memoryerror.json",
        Some(("sweep-status.json", 1000, 10_000_001)),
    ),
    (
        "judge-3/case-large-list-284000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    (
        "judge-3/case-large-list-480000.json",
        Some(("run.json", 7, 20_000_000)),
    ),
    ("judge-3/case-limit-256000.json", None),
    ("judge-3/case-limit-258000.json", None),
    ("judge-3/case-limit-284000.json", None),
    ("judge-3/case-limit-38000.json", None),
];

const NAMED: [(&str, &str); 8] = [
    (
        "judge-1/case-large-list-480000-c.json",
        "the tool exhausts where the script completes",
    ),
    (
        "judge-2/case-large-list-480000.json",
        "the tool exhausts where the script completes",
    ),
    (
        "judge-3/case-large-list-480000.json",
        "the tool exhausts where the script completes",
    ),
    (
        "judge-2/case-large-list-292000.json",
        "the tool faults at the decision where the script exhausts in its read",
    ),
    (
        "judge-2/case-large-list-380000.json",
        "the tool faults at the decision where the script exhausts in its read",
    ),
    (
        "judge-1/case-limit-258000-archive.json",
        "the script faults behind the ledger's row where the tool faults ahead of it",
    ),
    (
        "judge-2/case-limit-258000.json",
        "the script faults behind the ledger's row where the tool faults ahead of it",
    ),
    (
        "judge-3/case-limit-258000.json",
        "the script faults behind the ledger's row where the tool faults ahead of it",
    ),
];

fn directory() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/chaos_recorded/panel_cases"
    ))
}

fn integer(number: u64) -> Value {
    Value::Integer(Integer::from_digits(false, &number.to_string()).expect("a whole number"))
}

fn member<'a>(holder: &'a Object, path: &[&str]) -> &'a Value {
    let (last, inner) = path.split_last().expect("a path names a member");
    let mut at = holder;
    for key in inner {
        at = at
            .get(key)
            .and_then(object)
            .unwrap_or_else(|| panic!("{key} is an object"));
    }
    at.get(last)
        .unwrap_or_else(|| panic!("the case holds {path:?}"))
}

/// `recorded` gives the case's limit in kibibytes, its `LC_ALL` and the object that holds its
/// `stdout`, `stderr`, `exit` and `written`, read by the form of the judge that `file` names.
fn recorded<'a>(file: &str, case: &'a Object) -> (u64, &'a Value, &'a Object) {
    let (limit, environment, result) = if file.starts_with("judge-1/") {
        let result = object(member(case, &["result"])).expect("the result is an object");
        (
            member(case, &["address_space", "kib"]),
            ["env", "LC_ALL"],
            result,
        )
    } else if file.starts_with("judge-2/") {
        let runs = array(member(case, &["runs"])).expect("the runs are a list");
        let first = runs.first().and_then(object).expect("a case holds a run");
        (
            member(case, &["address_space_KiB"]),
            ["environment", "LC_ALL"],
            first,
        )
    } else {
        let limit = member(case, &["start", "address_space"]);
        (limit, ["env", "LC_ALL"], case)
    };
    let limit = match limit {
        Value::Integer(limit) => limit.to_string().parse().expect("a limit in kibibytes"),
        other => panic!("{file}: the limit is {other:?}"),
    };
    (limit, member(case, &environment), result)
}

/// `masked` gives a recorded receipt's text with the value of its `judged` line as `<time>`.
fn masked(text: &str) -> String {
    let lead = "    \"judged\": \"";
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        match line.strip_prefix(lead) {
            Some(rest) if rest.ends_with("\",\n") => {
                out.push_str(&format!("{lead}<time>\",\n"));
            }
            _ => out.push_str(line),
        }
    }
    out
}

/// `row` gives the template row with the case's id, `LC_ALL`, limit, planting and result.
fn row(template: &Object, file: &str, planting: Option<Planting>) -> Object {
    let text = fs::read_to_string(directory().join(file)).expect("the case reads");
    let Ok(Value::Object(case)) = json::parse_unique(&text) else {
        panic!("{file} is a JSON object");
    };
    let (limit, locale, result) = recorded(file, &case);
    let mut row = template.clone();
    row.insert("id", Value::String(Text::from(file)));
    let mut env = Object::new();
    env.insert("LC_ALL", locale.clone());
    row.insert("env", Value::Object(env));
    let mut start = Object::new();
    start.insert("address_space", integer(limit));
    if let Some((name, value, count)) = planting {
        let mut grown = Object::new();
        let path = format!("chaos/runs/cluster-stale-read/{name}");
        grown.insert("path", Value::String(Text::from(path)));
        grown.insert("member", Value::String(Text::from("filler")));
        grown.insert("value", integer(u64::from(value)));
        grown.insert("count", integer(count));
        start.insert("integers", Value::Object(grown));
    }
    row.insert("start", Value::Object(start));
    for key in ["stdout", "stderr", "exit"] {
        row.insert(key, member(result, &[key]).clone());
    }
    let mut written = Vec::new();
    for entry in array(member(result, &["written"])).expect("the written files are a list") {
        let entry = object(entry).expect("a written file is an object");
        let mut kept = Object::new();
        kept.insert("path", member(entry, &["path"]).clone());
        let text = masked(text_of(entry, "text"));
        kept.insert("text", Value::String(Text::from(text)));
        written.push(Value::Object(kept));
    }
    row.insert("written", Value::Array(written));
    row
}

/// `listed` checks that each judge's `SHA256SUMS` names exactly that judge's files of [`CASES`]
/// with the SHA-256 of each file's bytes.
fn listed() {
    for judge in ["judge-1", "judge-2", "judge-3"] {
        let sums = fs::read_to_string(directory().join(judge).join("SHA256SUMS"))
            .expect("the digests read");
        let mut named: Vec<String> = Vec::new();
        for line in sums.lines() {
            let (digest, name) = line.split_once("  ").expect("a digest line");
            let bytes = fs::read(directory().join(judge).join(name)).expect("a case reads");
            let held: String = Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(held, digest, "{judge}/{name}");
            named.push(format!("{judge}/{name}"));
        }
        let mut owed: Vec<String> = CASES
            .iter()
            .map(|(file, _)| (*file).to_owned())
            .filter(|file| file.starts_with(&format!("{judge}/")))
            .collect();
        named.sort();
        owed.sort();
        assert_eq!(named, owed, "{judge}");
    }
}

#[test]
fn each_judge_s_recorded_case_gives_the_script_s_result_through_the_built_tool() {
    listed();
    let (document, _) = document(NAME);
    let template = document
        .rows()
        .find(|row| text_of(row, "id") == TEMPLATE)
        .expect("the template row stands");
    let since = now();
    let mut faults = Vec::new();
    for (file, planting) in CASES {
        let row = row(template, file, planting);
        let found = differences(&document, &row, &since);
        let named = NAMED.iter().find(|(named, _)| *named == file);
        match (found.is_empty(), named) {
            (true, _) => println!("{file}: equal"),
            (false, Some((_, class))) => {
                println!("divergence, {class}: {file}: {}", found.join("; "));
            }
            (false, None) => faults.push(format!("{file}: {}", found.join("; "))),
        }
    }
    assert!(
        faults.is_empty(),
        "{} cases differ\n{}",
        faults.len(),
        faults.join("\n")
    );
}
