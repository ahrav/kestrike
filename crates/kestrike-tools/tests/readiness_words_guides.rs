#![cfg(target_os = "linux")]
//! Each case reads its document path, cuts and expected words from a hand row in
//! `readiness_words/tables/route-guides.json`.

use std::collections::BTreeSet;

use kestrike_tools::classes;
use kestrike_tools::json::Value;
use kestrike_tools::readiness;

use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, links, passages, sentences, table,
};

const STORE: &str = "the_committed_store_guide_sends_a_host_log_withdrawal_that_reads_clear_again_to_the_step_that_escalates_it";
const HOLD: &str = "the_committed_standby_capacity_guide_ends_the_warm_up_hold_for_a_run_that_admitted_a_hostless_directory";
const LABELS: &str =
    "the_committed_deploy_guide_sends_each_restart_label_to_the_procedure_of_the_request_it_ends";
const DEVICE: &str =
    "the_committed_device_guide_routes_a_lost_volume_that_stands_behind_a_retirement_request";
const FLIP: &str = "the_committed_ownership_guide_routes_a_foreign_enumeration_by_the_flip_request";
const SCHEMA: &str = "the_committed_deploy_guide_blocks_the_sealed_schema_count_and_the_return_of_a_host_outside_the_format_set";
const SILENT: &str = "the_committed_telemetry_guide_counts_a_host_with_no_report_advance_silent_and_blocks_the_sealed_gauge";
const NEED: &str = "the_committed_standby_capacity_guide_reads_the_fresh_need_count_as_sealed_and_over_every_read_shard";
const BRANCH: &str = "no_committed_runbook_states_what_a_branch_of_the_repository_does";
const RECORD: &str = "the_committed_guides_take_no_count_from_an_alarm_record_and_name_the_sealed_status_as_its_one_home";

/// `READ` lists `(case, label)` of each hand row the cases of this module read, in table order.
const READ: [(&str, &str); 18] = [
    (STORE, "withdrawal"),
    (HOLD, "closing"),
    (LABELS, "restarting-planned"),
    (LABELS, "restarting-transfer-refused"),
    (LABELS, "restarting-transfer-unknown"),
    (DEVICE, "retired"),
    (DEVICE, "lookahead"),
    (DEVICE, "anchors"),
    (FLIP, "flip-true"),
    (FLIP, "flip-false"),
    (FLIP, "other-withdrawal"),
    (SCHEMA, "rollback"),
    (SCHEMA, "returned"),
    (SILENT, "ending"),
    (NEED, "first"),
    (BRANCH, "sweep"),
    (RECORD, "fired"),
    (RECORD, "sweep"),
];

fn rows() -> Table {
    table("route-guides").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
}

/// `Words` holds a hand row's `words` value. Panic messages from its accessors identify the case and
/// label.
struct Words {
    name: String,
    words: Value,
}

impl Words {
    fn of(case: &str, label: &str) -> Self {
        let name = format!("hand row {label:?} of case {case}");
        let words = hand(&rows(), case, label)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .clone();
        Self { name, words }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        match &self.words {
            Value::Object(words) => words.get(key),
            _ => panic!("{}: the words are no object", self.name),
        }
    }

    fn value(&self, key: &str) -> &Value {
        self.get(key)
            .unwrap_or_else(|| panic!("{}: {key} is absent", self.name))
    }

    fn text(&self, key: &str) -> &str {
        text_of(self.value(key)).unwrap_or_else(|| panic!("{}: {key} is no text", self.name))
    }

    fn texts(&self, key: &str) -> Vec<&str> {
        match self.value(key) {
            Value::Array(items) => items.iter().map(text_of).collect(),
            _ => None,
        }
        .unwrap_or_else(|| panic!("{}: {key} is no list of texts", self.name))
    }

    fn document(&self, path: &str) -> String {
        document(path).unwrap_or_else(|error| panic!("{}: document {path}: {error}", self.name))
    }

    /// `cut_text` applies the cuts of the row's `region` to `text`; `path` names the document in the
    /// panic message.
    fn cut_text(&self, text: &str, path: &str) -> String {
        match cut(text, self.value("region")) {
            Ok(Region::Text(text)) => text,
            Ok(Region::Value(_)) => panic!("{}: document {path}: the region is no text", self.name),
            Err(error) => panic!("{}: document {path}: {error}", self.name),
        }
    }

    fn region(&self) -> String {
        let path = self.text("document");
        self.cut_text(&self.document(path), path)
    }

    fn integer(&self, key: &str) -> usize {
        match self.value(key) {
            Value::Integer(n) => n.to_string().parse().ok(),
            _ => None,
        }
        .unwrap_or_else(|| panic!("{}: {key} is no integer", self.name))
    }

    fn selected(&self) -> Vec<String> {
        let link = self.get("link").map(|value| {
            pair(value).unwrap_or_else(|| panic!("{}: link is no pair of texts", self.name))
        });
        let mark = self.get("mark").map(|_| self.text("mark"));
        sentences(&self.region())
            .into_iter()
            .filter(|part| match (&link, mark) {
                (Some(link), _) => links(part).contains(link),
                (None, Some(mark)) => part.contains(mark),
                (None, None) => true,
            })
            .collect()
    }
}

fn text_of(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => text.to_str(),
        _ => None,
    }
}

fn pair(value: &Value) -> Option<(String, String)> {
    match value {
        Value::Array(items) => match &items[..] {
            [file, anchor] => Some((text_of(file)?.to_owned(), text_of(anchor)?.to_owned())),
            _ => None,
        },
        _ => None,
    }
}

fn linked(case: &str, label: &str) {
    let words = Words::of(case, label);
    let chosen = words.selected();
    if words.get("count").is_some() {
        let count = words.integer("count");
        assert_eq!(
            chosen.len(),
            count,
            "{}: the sentences {chosen:?}",
            words.name
        );
    }
    let joined = chosen.concat();
    for mark in words.texts("in") {
        assert!(
            joined.contains(mark),
            "{}: {mark:?} stands in none of {chosen:?}",
            words.name
        );
    }
}

fn sentence_links(case: &str, label: &str) {
    let words = Words::of(case, label);
    let found: Vec<Vec<(String, String)>> =
        words.selected().iter().map(|part| links(part)).collect();
    let asked: Option<Vec<Vec<(String, String)>>> = match words.value("links") {
        Value::Array(lists) => lists
            .iter()
            .map(|list| match list {
                Value::Array(pairs) => pairs.iter().map(pair).collect(),
                _ => None,
            })
            .collect(),
        _ => None,
    };
    let asked = asked.unwrap_or_else(|| panic!("{}: links is no list of pair lists", words.name));
    assert_eq!(found, asked, "{}", words.name);
}

fn unfollowed(text: &str, head: &str, tail: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(at, _)| at)
        .filter(|&at| text[at..].starts_with(head) && !text[at + head.len()..].starts_with(tail))
        .collect()
}

fn swept(words: &Words) -> usize {
    let index = words.text("index");
    let files: BTreeSet<String> = match cut(&words.document(index), words.value("files")) {
        Ok(Region::Value(Value::Array(items))) => items
            .iter()
            .map(|item| text_of(item).map(str::to_owned))
            .collect::<Option<_>>()
            .unwrap_or_else(|| panic!("{}: document {index}: a file is no text", words.name)),
        Ok(_) => panic!("{}: document {index}: the files are no list", words.name),
        Err(error) => panic!("{}: document {index}: {error}", words.name),
    };
    let mut found = Vec::new();
    for file in &files {
        let joined = words.cut_text(&words.document(file), file);
        let held = words
            .texts("out")
            .into_iter()
            .filter(|mark| joined.contains(mark));
        found.extend(held.map(|mark| format!("{file}: {mark:?}")));
    }
    assert!(found.is_empty(), "{}: {}", words.name, found.join("; "));
    files.len()
}

fn each_of(case: &str, check: fn(&str, &str)) {
    for (_, label) in READ.iter().filter(|(read, _)| *read == case) {
        check(case, label);
    }
}

#[test]
fn the_hand_rows_read_here_are_the_hand_rows_of_the_table() {
    assert_eq!(hand_rows(&rows()), READ);
}

#[test]
fn the_committed_store_guide_sends_a_host_log_withdrawal_that_reads_clear_again_to_the_step_that_escalates_it()
 {
    linked(STORE, "withdrawal");
}

#[test]
fn the_committed_standby_capacity_guide_ends_the_warm_up_hold_for_a_run_that_admitted_a_hostless_directory()
 {
    let words = Words::of(HOLD, "closing");
    let path = words.text("document");
    let found = passages(&words.document(path));
    let closing = found
        .last()
        .unwrap_or_else(|| panic!("{}: document {path} holds no passage", words.name));
    let behind = words.cut_text(closing, path);
    for mark in words.texts("in") {
        assert!(behind.contains(mark), "{}: {mark:?} is absent", words.name);
    }
    for mark in words.texts("out") {
        assert!(
            !closing.contains(mark),
            "{}: {mark:?} is present",
            words.name
        );
    }
}

#[test]
fn the_committed_deploy_guide_sends_each_restart_label_to_the_procedure_of_the_request_it_ends() {
    each_of(LABELS, sentence_links);
}

#[test]
fn the_committed_device_guide_routes_a_lost_volume_that_stands_behind_a_retirement_request() {
    sentence_links(DEVICE, "retired");
    let words = Words::of(DEVICE, "anchors");
    let anchors = readiness::anchors(&words.document(words.text("document")));
    for anchor in words.texts("anchors") {
        assert!(
            anchors.contains(anchor),
            "{}: {anchor:?} is absent",
            words.name
        );
    }
    let words = Words::of(DEVICE, "lookahead");
    let places = unfollowed(&words.region(), words.text("head"), words.text("tail"));
    assert_eq!(places, Vec::<usize>::new(), "{}", words.name);
}

#[test]
fn unfollowed_gives_each_place_of_the_head_that_the_tail_does_not_follow() {
    assert_eq!(
        unfollowed("x head, tail y", "head", ", tail"),
        Vec::<usize>::new()
    );
    assert_eq!(unfollowed("x head y", "head", ", tail"), [2]);
    assert_eq!(unfollowed("head, tail head.", "head", ", tail"), [11]);
}

#[test]
fn the_committed_ownership_guide_routes_a_foreign_enumeration_by_the_flip_request() {
    each_of(FLIP, sentence_links);
}

#[test]
fn the_committed_deploy_guide_blocks_the_sealed_schema_count_and_the_return_of_a_host_outside_the_format_set()
 {
    each_of(SCHEMA, linked);
}

#[test]
fn the_committed_telemetry_guide_counts_a_host_with_no_report_advance_silent_and_blocks_the_sealed_gauge()
 {
    let words = Words::of(SILENT, "ending");
    let ending = words.text("out_end");
    assert!(
        !words.region().ends_with(ending),
        "{}: the cell ends with {ending:?}",
        words.name
    );
}

#[test]
fn the_committed_standby_capacity_guide_reads_the_fresh_need_count_as_sealed_and_over_every_read_shard()
 {
    let words = Words::of(NEED, "first");
    let found = sentences(&words.region());
    let first = found
        .first()
        .unwrap_or_else(|| panic!("{}: the cell holds no sentence", words.name));
    for mark in words.texts("in") {
        assert!(
            first.contains(mark),
            "{}: {mark:?} is absent from {first:?}",
            words.name
        );
    }
}

#[test]
fn no_committed_runbook_states_what_a_branch_of_the_repository_does() {
    let words = Words::of(BRANCH, "sweep");
    let files = swept(&words);
    assert!(
        files > words.integer("above"),
        "{}: {files} files",
        words.name
    );
}

#[test]
fn the_committed_guides_take_no_count_from_an_alarm_record_and_name_the_sealed_status_as_its_one_home()
 {
    let words = Words::of(RECORD, "fired");
    let source = words.document(words.text("document"));
    let opening = regex::escape(words.text("opening"));
    let body = classes::compiled(&format!(r"(?ms)^{opening}\n(.*?)^\}}"));
    let field = regex::escape(words.text("field"));
    let field = classes::compiled(&format!(
        r"(?m)^{}*{field}({}+):",
        classes::SPACE,
        classes::WORD
    ));
    let body = body
        .captures(&source)
        .and_then(|found| found.get(1))
        .unwrap_or_else(|| panic!("{}: the struct is absent", words.name));
    let names: Vec<&str> = field
        .captures_iter(body.as_str())
        .filter_map(|found| found.get(1).map(|name| name.as_str()))
        .collect();
    assert_eq!(names, words.texts("names"), "{}", words.name);
    swept(&Words::of(RECORD, "sweep"));
}
