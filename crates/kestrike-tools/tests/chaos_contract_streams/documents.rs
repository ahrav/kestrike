//! The validator's JSON reader matches the frozen script's acceptance decisions and exact
//! diagnostics. Each row of `documents_recorded.json` holds one document as hexadecimal digits and
//! the output and exit status of `chaos/tools/validate_contract.py` (the commit the file names,
//! Python 3.9.25, `python3 -I -B` from a copy named `chaos-validate-contract`), at one of its
//! three whole-document reads: `ledger`, the document as the ledger; `frozen`, as the saved ledger
//! of `--frozen` beside this directory's `ledger.json`; `receipt`, as `receipts/run-1/row.json`
//! under `--receipts`.
//!
//! A row whose output holds the finding `probe-missing` holds the length and the SHA-256 of the
//! script's output with the validator's detail of that finding, which names the command of the
//! tool `probe-fence` where the script's names `scripts/probe_fence.py`.

use std::fs;
use std::process::{Command, Stdio};

use kestrike_tools::json::{Object, Value};
use kestrike_tools::tools::chaos_validate_contract::NAME;

use super::{BINARY, ENVIRONMENT, Inputs, checked, count, differences, finished, member, text};

const RECORDED: &str = include_str!("documents_recorded.json");
const DOCUMENTS: usize = 104;
const SITES: [&str; 3] = ["ledger", "frozen", "receipt"];

fn rows() -> Vec<Object> {
    let recorded = checked("documents_recorded.json", RECORDED);
    let Value::Array(rows) = member(&recorded, "rows") else {
        panic!("rows is no array");
    };
    let rows: Vec<Object> = rows
        .iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("{other:?} is no row"),
        })
        .collect();
    assert_eq!(rows.len(), DOCUMENTS * SITES.len());
    rows
}

fn bytes(digits: &str) -> Vec<u8> {
    let digit = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).expect("two digits");
    (0..digits.len()).step_by(2).map(digit).collect()
}

fn replayed(site: &str) {
    let scratch = Inputs::new();
    let receipt = scratch.path().join("receipts/run-1");
    fs::create_dir_all(&receipt).expect("the receipt directory is made");
    let mut failures = Vec::new();
    let of_site: Vec<Object> = rows()
        .into_iter()
        .filter(|row| text(member(row, "site")) == site)
        .collect();
    assert_eq!(of_site.len(), DOCUMENTS, "the rows of {site}");
    for row in of_site {
        let label = text(member(&row, "id"));
        let document = bytes(text(member(&row, "document")));
        fs::write(scratch.path().join("doc.json"), &document).expect("the document is written");
        fs::write(receipt.join("row.json"), &document).expect("the receipt is written");
        let Value::Array(args) = member(&row, "args") else {
            panic!("{label}: args is no array");
        };
        let child = Command::new(BINARY)
            .arg(scratch.path())
            .arg(NAME)
            .args(args.iter().map(text))
            .current_dir(scratch.path())
            .env_clear()
            .envs(ENVIRONMENT)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("{label}: the tool starts: {error}"));
        let (out, err, code) = finished(child, label);
        let differences = differences(&row, &out, &err, code);
        if !differences.is_empty() {
            failures.push(format!("{label}: {}", differences.join("; ")));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn the_rows_hold_a_refused_and_a_taken_document_at_each_site() {
    let rows = rows();
    for site in SITES {
        let exits = |exit: usize| {
            rows.iter()
                .filter(|row| text(member(row, "site")) == site)
                .filter(|row| count(member(row, "exit")) == exit)
                .count()
        };
        assert!(exits(1) > 0 && exits(2) > 0, "{site}");
    }
}

#[test]
fn the_ledger_s_read_takes_and_refuses_what_the_script_s_does() {
    replayed("ledger");
}

#[test]
fn the_saved_ledger_s_read_takes_and_refuses_what_the_script_s_does() {
    replayed("frozen");
}

#[test]
fn a_receipt_s_read_takes_and_refuses_what_the_script_s_does() {
    replayed("receipt");
}
