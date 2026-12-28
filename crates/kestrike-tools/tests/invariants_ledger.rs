//! Each ledger row identifies the assertion its mutant fails by its message. The test rejects `bounds` containing
//! `line ` or `lines ` immediately followed by an ASCII digit.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Value};

use crate::readiness_words::reading;

const LEDGER: &str = "verification/invariants/ledger.json";
const OPENS: &str = "Under the mutant the test fails at";
const BREAKS: &str = "Under the mutant the lane's control breaks";

fn cites_a_line(bounds: &str) -> bool {
    ["line ", "lines "].into_iter().any(|word| {
        let mut behind = bounds.split(word).skip(1);
        behind.any(|rest| rest.starts_with(|next: char| next.is_ascii_digit()))
    })
}

fn quoted_behind<'b>(bounds: &'b str, words: &str) -> Option<&'b str> {
    let (_, behind) = bounds.split_once(words)?;
    let (_, quoted) = behind.split_once('`')?;
    Some(quoted.split_once('`')?.0)
}

fn undefined(bounds: &str, path: &str, model: &str) -> Option<String> {
    if cites_a_line(bounds) {
        return Some("the bounds cite a line of a source file".to_owned());
    }
    let Some(name) = quoted_behind(bounds, BREAKS) else {
        return Some("the bounds name no invariant that the control breaks".to_owned());
    };
    let opens = match path.ends_with(".qnt") {
        true => format!("  val {name} ="),
        false => format!("{name} =="),
    };
    let defined = model.lines().filter(|line| line.starts_with(&opens));
    (defined.count() != 1).then(|| format!("{path} does not define the invariant `{name}` once"))
}

fn misplaced(bounds: &str, path: &str, source: &str) -> Option<String> {
    if cites_a_line(bounds) {
        return Some("the bounds cite a line of a source file".to_owned());
    }
    let Some(message) = quoted_behind(bounds, OPENS) else {
        return Some("the bounds name no message of the assertion".to_owned());
    };
    let outside = message.split('{').enumerate().map(|(at, piece)| match at {
        0 => piece,
        _ => piece.split_once('}').map_or("", |(_, behind)| behind),
    });
    let words: Vec<&str> = outside.filter(|piece| !piece.is_empty()).collect();
    let stands = |line: &str| {
        let mut rest = line;
        let mut found = |word: &&str| rest.split_once(*word).map(|(_, behind)| rest = behind);
        words.iter().all(|word| found(word).is_some())
    };
    let code = match reading(path, source.to_owned()) {
        Ok(code) => code,
        Err(refusal) => return Some(format!("{path} does not read as its code: {refusal}")),
    };
    let held = !words.is_empty() && code.lines().any(stands);
    (!held).then(|| format!("no line of {path} holds the message `{message}`"))
}

#[test]
fn each_row_of_the_invariants_ledger_names_a_message_of_its_test_file_and_cites_no_line() {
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
        let read = [&["id"][..], &["bounds"], &["statement", "path"]].map(|keys| text(row, keys));
        let [Some(id), Some(bounds), Some(path)] = read else {
            faults.push("a row lacks its id, its bounds or its statement's path".to_owned());
            continue;
        };
        let fault = match fs::read_to_string(top.join(&path)) {
            Ok(model) if path.ends_with(".tla") || path.ends_with(".qnt") => {
                undefined(&bounds, &path, &model)
            }
            Ok(source) => misplaced(&bounds, &path, &source),
            Err(error) => Some(format!("{path} does not read: {error}")),
        };
        faults.extend(fault.map(|fault| format!("{id}: {fault}")));
    }
    assert_eq!(
        (rows.is_empty(), faults),
        (false, Vec::<String>::new()),
        "(the ledger holds no row, each row whose bounds cite a line or name no message of its statement file)"
    );
}

#[test]
fn a_row_with_other_words_no_named_message_or_a_cited_line_is_reported() {
    const PATH: &str = "src/case_tests.rs";
    const SOURCE: &str = "fn case() {\n    let found = 1;\n    assert_eq!(found, 1, \"{at}: reads {found:?}\");\n    \
                          assert_eq!(\n        found,\n        1,\n        \"the count found\"\n    );\n}\n";
    const COMMENTED: &str = "fn case() {\n    // assert_eq!(found, 1, \"a line comment's count\");\n    /*\n    \
                             assert_eq!(found, 1, \"a block comment's count\");\n    */\n    \
                             assert_eq!(\n        found,\n        1,\n        // \"an inner comment's count\"\n        \
                             \"{found} in the live code\"\n    );\n    \
                             assert_eq!(found, 1, \"the last count\"); // \"a trailing comment's count\"\n}\n";
    let named =
        |words: &str| format!("One test. {OPENS} the assertion that prints `{words}`; rest.");
    let held = |bounds: String| misplaced(&bounds, PATH, SOURCE).is_none();
    assert_eq!(
        [
            held(named("{at}: reads {found:?}")),
            held(named("the count found")),
            held(named("{at}: read {found:?}")),
            held(named("{at}{found:?}")),
            held(format!("One test. {OPENS} the first assertion; the rest.")),
            held(named("the count found") + " It stood at line 3."),
        ],
        [true, true, false, false, false, false],
        "[the message as the file holds its format, a message with no format, other words, a format with no \
         constant word, no quoted message, a line cited by its number]"
    );
    let commented = |words: &str| misplaced(&named(words), PATH, COMMENTED).is_none();
    assert_eq!(
        [
            commented("a line comment's count"),
            commented("a block comment's count"),
            commented("an inner comment's count"),
            commented("a trailing comment's count"),
            commented("{found} in the live code"),
            commented("the last count"),
        ],
        [false, false, false, false, true, true],
        "[a message in a line comment, in a block comment, in a comment inside a live assertion, in a comment \
         behind one, the message of the live assertion that holds a comment, the message of the live assertion \
         ahead of one]: a reading of the lines as they stand, with their comments, credits the first four"
    );
}

#[test]
fn a_model_row_names_the_invariant_its_control_breaks_as_the_model_defines_it() {
    const MODEL: &str = "Held(r) == TRUE\nFresh == \\A r : Held(r)\n\\* Stale == FALSE\n";
    const QUINT: &str =
        "module m {\n  val Fresh = held.forall(r => r)\n  // val Stale = false\n}\n";
    let named = |name: &str| format!("One model. {BREAKS} `{name}`; the rest.");
    let held = |bounds: String| undefined(&bounds, "tla/Case.tla", MODEL).is_none();
    assert_eq!(
        [
            held(named("Fresh")),
            held(named("Stale")),
            held(named("Fresher")),
            held(format!("One model. {OPENS} `Fresh`.")),
            held(named("Fresh") + " It stands at line 2."),
        ],
        [true, false, false, false, false],
        "[a defined invariant, one in a comment, one the model lacks, a test's opening words, a cited line]"
    );
    let held = |name| undefined(&named(name), "quint/case.qnt", QUINT).is_none();
    assert_eq!(
        ["Fresh", "Stale", "held"].map(held),
        [true, false, false],
        "[a value of a Quint module, one in a comment, a name that no value has]"
    );
}
