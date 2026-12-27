//! Each row of the invariants ledger names the assertion its mutant fails at, by quoted source text or by its
//! message, with the line the assertion opens at. The test checks each row's assertion and opening line number
//! against the code of the mutant's file in the tree, read with each comment blanked.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Value};

use crate::readiness_words::reading;

const LEDGER: &str = "verification/invariants/ledger.json";
const OPENS: &str = "Under the mutant the test fails at the assertion";
const STOOD: &str = ", which stood at line ";
const CLOSES: &str = " when this row was last read";

fn misplaced(bounds: &str, path: &str, source: &str) -> Option<String> {
    let stated = bounds.split_once(OPENS).and_then(|(_, behind)| {
        let (named, behind) = behind.split_once(STOOD)?;
        let (line, _) = behind.split_once(CLOSES)?;
        Some((named, line.parse::<usize>().ok()?))
    });
    let Some((named, line)) = stated else {
        return Some("the bounds state no assertion with its line".to_owned());
    };
    let code = match reading(path, source.to_owned()) {
        Ok(code) => code,
        Err(refusal) => return Some(format!("{path} does not read as its code: {refusal}")),
    };
    let lines: Vec<&str> = code.lines().collect();
    let Some(first) = line.checked_sub(1).and_then(|at| lines.get(at)) else {
        return Some(format!("{path} holds no line {line}"));
    };
    let first = first.trim();
    let quoted =
        (named.strip_prefix(" `")).and_then(|rest| rest.strip_suffix(&format!("` of {path}")));
    let message = (named.strip_prefix(&format!(" of {path} whose message reads `")))
        .and_then(|rest| rest.strip_suffix('`'));
    match (quoted, message) {
        (Some(quoted), _) if first == quoted => None,
        (Some(quoted), _) => Some(format!(
            "line {line} of {path} reads `{first}` where the row quotes `{quoted}`"
        )),
        (None, Some(message)) => {
            let opens = first.starts_with("assert") && first.ends_with('(');
            let mut within = lines[line..].iter().take_while(|each| each.trim() != ");");
            let held = opens && within.any(|each| each.contains(message));
            (!held).then(|| {
                format!(
                    "no assertion that opens at line {line} of {path} holds the message `{message}`"
                )
            })
        }
        (None, None) => Some(format!(
            "the bounds name the assertion by neither its line nor its message:{named}"
        )),
    }
}

#[test]
fn each_row_of_the_invariants_ledger_states_the_line_its_assertion_opens_at() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ledger = fs::read_to_string(top.join(LEDGER)).expect("the ledger reads");
    let Ok(Value::Object(ledger)) = json::parse(&ledger) else {
        panic!("{LEDGER} is no JSON object");
    };
    let Some(Value::Array(rows)) = ledger.get("rows") else {
        panic!("{LEDGER} holds no rows");
    };
    let text = |row: &Value, keys: &[&str]| {
        let mut value = row;
        for key in keys {
            let Value::Object(members) = value else {
                return None;
            };
            value = members.get(key)?;
        }
        match value {
            Value::String(text) => text.to_str().map(str::to_owned),
            _ => None,
        }
    };
    let mut faults = Vec::new();
    for row in rows {
        let read = [&["id"][..], &["bounds"], &["mutant", "path"]].map(|keys| text(row, keys));
        let [Some(id), Some(bounds), Some(path)] = read else {
            faults.push("a row lacks its id, its bounds or its mutant's path".to_owned());
            continue;
        };
        let fault = match fs::read_to_string(top.join(&path)) {
            Ok(source) => misplaced(&bounds, &path, &source),
            Err(error) => Some(format!("{path} does not read: {error}")),
        };
        faults.extend(fault.map(|fault| format!("{id}: {fault}")));
    }
    assert_eq!(
        (rows.is_empty(), faults),
        (false, Vec::<String>::new()),
        "(the ledger holds no row, each row whose stated assertion does not stand at its stated line)"
    );
}

#[test]
fn a_row_whose_assertion_moved_or_reads_otherwise_is_reported() {
    const PATH: &str = "src/case_tests.rs";
    const SOURCE: &str = "fn case() {\n    let found = 1;\n    assert_eq!(found, 1, \"{found}\");\n    \
                          assert_eq!(\n        found,\n        1,\n        \"the count found\"\n    );\n}\n";
    const COMMENTED: &str = "fn case() {\n    let found = 1;\n    // assert_eq!(found, 1, \"{found}\");\n    /*\n    \
                             assert_eq!(found, 1, \"{found}\");\n    assert_eq!(\n        found,\n        1,\n        \
                             \"the count found\"\n    );\n    */\n    assert_eq!(\n        found,\n        1,\n        \
                             // \"the count found\"\n        \"{found}\"\n    );\n    \
                             assert_eq!(found, 1, \"{found}\"); // the count found\n}\n";
    let quoted = |words: &str, line: usize| {
        format!("One test. {OPENS} `{words}` of {PATH}{STOOD}{line}{CLOSES}; the rest.")
    };
    let message = |words: &str, line: usize| {
        format!(
            "One test. {OPENS} of {PATH} whose message reads `{words}`{STOOD}{line}{CLOSES}; the rest."
        )
    };
    let held = |bounds: String| misplaced(&bounds, PATH, SOURCE).is_none();
    let line = "assert_eq!(found, 1, \"{found}\");";
    assert_eq!(
        [
            held(quoted(line, 3)),
            held(quoted(line, 2)),
            held(quoted(line, 4)),
            held(quoted("assert_eq!(found, 2, \"{found}\");", 3)),
            held(message("the count found", 4)),
            held(message("the count found", 3)),
            held(message("the count found", 5)),
            held(message("another count", 4)),
            held(message("the count found", 10)),
            held(format!("One test. {OPENS} of {PATH} line 3; the rest.")),
        ],
        [
            true, false, false, false, true, false, false, false, false, false
        ],
        "[the quoted line at its line, one line above, one line below, other words at the line, the message of \
         the assertion that opens at its line, at the one-line assertion above it, at a line inside it, \
         another message, a line past the file's end, a line with no quotation and no message]"
    );
    let commented = |bounds: String| misplaced(&bounds, PATH, COMMENTED).is_none();
    assert_eq!(
        [
            commented(quoted("// assert_eq!(found, 1, \"{found}\");", 3)),
            commented(quoted(line, 5)),
            commented(message("the count found", 6)),
            commented(message("the count found", 12)),
            commented(quoted(line, 18)),
            commented(message("{found}", 12)),
        ],
        [false, false, false, false, true, true],
        "[a row that quotes a line comment whole, the assertion's words on a line of a block comment, the \
         message of an assertion inside that block comment, a message that a comment inside a live assertion \
         holds and its code does not, the code of a line that ends in a comment, the live assertion's own \
         message]: a reading of the lines as they stand, with their comments, credits the first four and \
         refuses the fifth"
    );
}
