#![cfg(target_os = "linux")]
//! Each hand case reads its document path, cuts and expected words from a hand row in
//! `readiness_words/tables/route-guides.json`.

use std::collections::BTreeSet;

use kestrike_tools::classes;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::readiness;

use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, links, passages, sentences, table,
};

/// Each entry of `hand_cases!` gives `$case` once: the macro stores `stringify!($case)` in
/// `$constant`, lists `$constant` in `CASES` and generates the test `$case`, which runs `each_of`
/// on `$constant`.
macro_rules! hand_cases {
    ($($constant:ident = $case:ident;)*) => {
        $(const $constant: &str = stringify!($case);)*

        const CASES: &[&str] = &[$($constant),*];

        $(
            #[test]
            fn $case() {
                each_of($constant);
            }
        )*
    };
}

hand_cases! {
    STORE = the_committed_store_guide_sends_a_host_log_withdrawal_that_reads_clear_again_to_the_step_that_escalates_it;
    HOLD = the_committed_standby_capacity_guide_ends_the_warm_up_hold_for_a_run_that_admitted_a_hostless_directory;
    LABELS = the_committed_deploy_guide_sends_each_restart_label_to_the_procedure_of_the_request_it_ends;
    DEVICE = the_committed_device_guide_routes_a_lost_volume_that_stands_behind_a_retirement_request;
    FLIP = the_committed_ownership_guide_routes_a_foreign_enumeration_by_the_flip_request;
    ADMIT = the_committed_blocker_runbook_admits_a_foreign_enumeration_with_no_flip_request_to_step_w1;
    SCHEMA = the_committed_deploy_guide_blocks_the_sealed_schema_count_and_the_return_of_a_host_outside_the_format_set;
    SILENT = the_committed_telemetry_guide_counts_a_host_with_no_report_advance_silent_and_blocks_the_sealed_gauge;
    NEED = the_committed_standby_capacity_guide_reads_the_fresh_need_count_as_sealed_and_over_every_read_shard;
    BRANCH = no_committed_runbook_states_what_a_branch_of_the_repository_does;
    RECORD = the_committed_guides_take_no_count_from_an_alarm_record_and_name_the_sealed_status_as_its_one_home;
}

type Check = fn(&Words);

/// `READ` lists each hand row the cases of this module read, in table order, with the check that
/// reads it.
const READ: [(&str, &str, Check); 20] = [
    (STORE, "withdrawal", linked),
    (HOLD, "closing", closing),
    (LABELS, "restarting-planned", sentence_links),
    (LABELS, "restarting-transfer-refused", sentence_links),
    (LABELS, "restarting-transfer-unknown", sentence_links),
    (DEVICE, "retired", sentence_links),
    (DEVICE, "exit-links", linking),
    (DEVICE, "lookahead", lookahead),
    (DEVICE, "anchors", anchors),
    (FLIP, "flip-true", sentence_links),
    (FLIP, "flip-false", sentence_links),
    (FLIP, "other-withdrawal", sentence_links),
    (ADMIT, "section-link", linking),
    (SCHEMA, "rollback", linked),
    (SCHEMA, "returned", linked),
    (SILENT, "ending", ending),
    (NEED, "first", first),
    (BRANCH, "sweep", branch),
    (RECORD, "fired", fired),
    (RECORD, "sweep", record_sweep),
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
    fn of(table: &Table, case: &str, label: &str) -> Self {
        let name = format!("hand row {label:?} of case {case}");
        let words = hand(table, case, label)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .clone();
        Self { name, words }
    }

    fn object(&self) -> &Object {
        match &self.words {
            Value::Object(words) => words,
            _ => panic!("{}: the words are no object", self.name),
        }
    }

    fn only(&self, keys: &[&str]) {
        for (key, _) in self.object().iter() {
            assert!(
                key.to_str().is_some_and(|key| keys.contains(&key)),
                "{}: the key {} is unknown to its check",
                self.name,
                key.repr()
            );
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        self.object().get(key)
    }

    fn value(&self, key: &str) -> &Value {
        self.get(key)
            .unwrap_or_else(|| panic!("{}: {key} is absent", self.name))
    }

    fn text(&self, key: &str) -> &str {
        text_of(self.value(key))
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| panic!("{}: {key} is no nonempty text", self.name))
    }

    fn texts(&self, key: &str) -> Vec<&str> {
        match self.value(key) {
            Value::Array(items) if !items.is_empty() => items
                .iter()
                .map(|item| text_of(item).filter(|text| !text.is_empty()))
                .collect(),
            _ => None,
        }
        .unwrap_or_else(|| panic!("{}: {key} is no nonempty list of nonempty texts", self.name))
    }

    fn integer(&self, key: &str) -> usize {
        match self.value(key) {
            Value::Integer(n) => n.to_string().parse().ok(),
            _ => None,
        }
        .unwrap_or_else(|| panic!("{}: {key} is no integer", self.name))
    }

    fn document(&self, path: &str) -> String {
        document(path).unwrap_or_else(|error| panic!("{}: document {path}: {error}", self.name))
    }

    fn cut_text(&self, text: &str, path: &str, key: &str) -> String {
        match cut(text, self.value(key)) {
            Ok(Region::Text(text)) => text,
            Ok(Region::Value(_)) => panic!("{}: document {path}: the region is no text", self.name),
            Err(error) => panic!("{}: document {path}: {error}", self.name),
        }
    }

    fn region(&self) -> String {
        let path = self.text("document");
        self.cut_text(&self.document(path), path, "region")
    }

    fn selected(&self) -> Vec<String> {
        let link = self.get("link").map(|value| {
            pair(value).unwrap_or_else(|| panic!("{}: link is no pair of texts", self.name))
        });
        let mark = self.get("mark").map(|_| self.text("mark"));
        sentences(&self.region())
            .into_iter()
            .filter(|part| {
                link.as_ref().is_none_or(|link| links(part).contains(link))
                    && mark.is_none_or(|mark| part.contains(mark))
            })
            .collect()
    }

    /// `named` gives the distinct file paths that the cut `files` takes from the index text `text`
    /// of the document `path`, and fails where the cut gives no path.
    fn named(&self, text: &str, path: &str) -> BTreeSet<String> {
        let files: BTreeSet<String> = match cut(text, self.value("files")) {
            Ok(Region::Value(Value::Array(items))) => items
                .iter()
                .map(|item| text_of(item).map(str::to_owned))
                .collect::<Option<_>>()
                .unwrap_or_else(|| panic!("{}: document {path}: a file is no text", self.name)),
            Ok(_) => panic!("{}: document {path}: the files are no list", self.name),
            Err(error) => panic!("{}: document {path}: {error}", self.name),
        };
        assert!(
            !files.is_empty(),
            "{}: document {path}: the index names no file",
            self.name
        );
        files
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

fn pairs(value: &Value) -> Option<Vec<(String, String)>> {
    match value {
        Value::Array(pairs) => pairs.iter().map(pair).collect(),
        _ => None,
    }
}

fn held<'a>(text: &str, marks: &[&'a str]) -> Vec<&'a str> {
    marks
        .iter()
        .copied()
        .filter(|mark| text.contains(mark))
        .collect()
}

fn absent<'a>(text: &str, marks: &[&'a str]) -> Vec<&'a str> {
    marks
        .iter()
        .copied()
        .filter(|mark| !text.contains(mark))
        .collect()
}

/// `linked` requires exactly one of `link` and `mark`, selects the sentences of `region` that link
/// the pair `link` or contain `mark`, checks their number against `count` when supplied, and checks
/// that the concatenated sentences contain every text in `in`.
fn linked(words: &Words) {
    words.only(&["document", "region", "link", "mark", "count", "in"]);
    assert!(
        words.get("link").is_some() != words.get("mark").is_some(),
        "{}: the words name neither or both of link and mark",
        words.name
    );
    let marks = words.texts("in");
    let count = words.get("count").map(|_| words.integer("count"));
    let chosen = words.selected();
    if let Some(count) = count {
        assert_eq!(
            chosen.len(),
            count,
            "{}: the sentences {chosen:?}",
            words.name
        );
    }
    let missing = absent(&chosen.concat(), &marks);
    assert!(
        missing.is_empty(),
        "{}: {missing:?} stand in none of {chosen:?}",
        words.name
    );
}

/// `sentence_links` checks that the pairs `links` gives for each sentence of `region` containing
/// `mark`, or for every sentence when `mark` is absent, equal the lists of pairs in `links`, in
/// order.
fn sentence_links(words: &Words) {
    words.only(&["document", "region", "mark", "links"]);
    let asked: Option<Vec<Vec<(String, String)>>> = match words.value("links") {
        Value::Array(lists) if !lists.is_empty() => lists.iter().map(pairs).collect(),
        _ => None,
    };
    let asked =
        asked.unwrap_or_else(|| panic!("{}: links is no nonempty list of pair lists", words.name));
    let found: Vec<Vec<(String, String)>> =
        words.selected().iter().map(|part| links(part)).collect();
    assert_eq!(found, asked, "{}", words.name);
}

fn unlinked(text: &str, asked: &[(String, String)]) -> Vec<(String, String)> {
    let found = links(text);
    asked
        .iter()
        .filter(|pair| !found.contains(pair))
        .cloned()
        .collect()
}

/// `linking` checks that the pairs `links` gives for the whole `region` contain every pair in
/// `pairs`.
fn linking(words: &Words) {
    words.only(&["document", "region", "pairs"]);
    let asked = pairs(words.value("pairs"))
        .filter(|asked| !asked.is_empty())
        .unwrap_or_else(|| panic!("{}: pairs is no nonempty list of pairs", words.name));
    let missing = unlinked(&words.region(), &asked);
    assert!(
        missing.is_empty(),
        "{}: the region links none of {missing:?}",
        words.name
    );
}

/// `closing` reads the last passage of `document`, checks that its part behind the cuts of `behind`
/// contains every text in `in`, and checks that the whole passage contains no text in `out`.
fn closing(words: &Words) {
    words.only(&["document", "behind", "in", "out"]);
    let marks = words.texts("in");
    let excluded = words.texts("out");
    let path = words.text("document");
    let found = passages(&words.document(path));
    let closing = found
        .last()
        .unwrap_or_else(|| panic!("{}: document {path} holds no passage", words.name));
    let missing = absent(&words.cut_text(closing, path, "behind"), &marks);
    assert!(missing.is_empty(), "{}: {missing:?} are absent", words.name);
    let present = held(closing, &excluded);
    assert!(
        present.is_empty(),
        "{}: {present:?} stand in the passage",
        words.name
    );
}

fn unfollowed(text: &str, head: &str, tail: &str) -> Vec<usize> {
    text.char_indices()
        .map(|(at, _)| at)
        .filter(|&at| text[at..].starts_with(head) && !text[at + head.len()..].starts_with(tail))
        .collect()
}

/// `lookahead` checks that `tail` directly follows each place of `head` in `region`.
fn lookahead(words: &Words) {
    words.only(&["document", "region", "head", "tail"]);
    let places = unfollowed(&words.region(), words.text("head"), words.text("tail"));
    assert_eq!(places, Vec::<usize>::new(), "{}", words.name);
}

/// `anchors` checks that the heading anchors of `document` contain every text in `anchors`.
fn anchors(words: &Words) {
    words.only(&["document", "anchors"]);
    let asked = words.texts("anchors");
    let anchors = readiness::anchors(&words.document(words.text("document")));
    let missing: Vec<&str> = asked
        .into_iter()
        .filter(|anchor| !anchors.contains(*anchor))
        .collect();
    assert!(missing.is_empty(), "{}: {missing:?} are absent", words.name);
}

fn ending(words: &Words) {
    words.only(&["document", "region", "out_end"]);
    let ending = words.text("out_end");
    assert!(
        !words.region().ends_with(ending),
        "{}: the cell ends with {ending:?}",
        words.name
    );
}

/// `first` checks that the first sentence of `region` contains every text in `in`.
fn first(words: &Words) {
    words.only(&["document", "region", "in"]);
    let marks = words.texts("in");
    let found = sentences(&words.region());
    let first = found
        .first()
        .unwrap_or_else(|| panic!("{}: the cell holds no sentence", words.name));
    let missing = absent(first, &marks);
    assert!(
        missing.is_empty(),
        "{}: {missing:?} are absent from {first:?}",
        words.name
    );
}

/// `swept` reads file paths from `index` using `files`, fails if `index` names no file or any
/// file's `region` contains a text in `out`, and returns the number of distinct files. It first
/// requires `files` to be one `member` cut whose path is a key, `"*"` and a key, and `region` to be
/// the one cut `flat`, so that the sweep reads every element's path and each whole file joined.
fn swept(words: &Words) -> usize {
    assert!(
        every_element(words.value("files")),
        "{}: files is no member cut over every element",
        words.name
    );
    assert_eq!(
        words.value("region"),
        &json::parse(r#"[{"flat": true}]"#).expect("the cut flat parses"),
        "{}: region is no flat cut of the whole file",
        words.name
    );
    let marks = words.texts("out");
    let index = words.text("index");
    let files = words.named(&words.document(index), index);
    let mut found = Vec::new();
    for file in &files {
        let joined = words.cut_text(&words.document(file), file, "region");
        found.extend(
            held(&joined, &marks)
                .into_iter()
                .map(|mark| format!("{file}: {mark:?}")),
        );
    }
    assert!(found.is_empty(), "{}: {}", words.name, found.join("; "));
    files.len()
}

fn every_element(files: &Value) -> bool {
    let Value::Array(cuts) = files else {
        return false;
    };
    let [Value::Object(cut)] = &cuts[..] else {
        return false;
    };
    let Some(Value::Array(path)) = cut.get("member") else {
        return false;
    };
    cut.len() == 1
        && matches!(
            &path[..],
            [Value::String(_), Value::String(every), Value::String(_)] if every.to_str() == Some("*")
        )
}

/// `branch` sweeps the index and checks that it names more distinct files than `above`.
fn branch(words: &Words) {
    words.only(&["index", "files", "region", "out", "above"]);
    let files = swept(words);
    assert!(
        files > words.integer("above"),
        "{}: {files} files",
        words.name
    );
}

fn record_sweep(words: &Words) {
    words.only(&["index", "files", "region", "out"]);
    swept(words);
}

/// `fired` checks that the names of the fields opening with `field`, in the block of `document` from
/// the line `opening` to the next line opening with `}`, equal `names`.
fn fired(words: &Words) {
    words.only(&["document", "opening", "field", "names"]);
    let asked = words.texts("names");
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
    assert_eq!(names, asked, "{}", words.name);
}

fn each_of(case: &str) {
    let table = rows();
    let read: Vec<_> = READ.iter().filter(|(read, _, _)| *read == case).collect();
    assert!(!read.is_empty(), "no hand row of case {case} is read");
    for (_, label, check) in read {
        check(&Words::of(&table, case, label));
    }
}

fn written(words: &str) -> Words {
    Words {
        name: "the written words".to_owned(),
        words: json::parse(words).expect("the written words parse"),
    }
}

#[test]
fn the_hand_rows_read_here_are_the_hand_rows_of_the_table() {
    let read: Vec<(&str, &str)> = READ
        .iter()
        .map(|(case, label, _)| (*case, *label))
        .collect();
    assert_eq!(hand_rows(&rows()), read);
    let cases: BTreeSet<&str> = READ.iter().map(|(case, _, _)| *case).collect();
    assert_eq!(cases, CASES.iter().copied().collect::<BTreeSet<_>>());
}

#[test]
fn the_two_sweeps_read_the_same_index_files_and_region() {
    let table = rows();
    let [branch, record] = [BRANCH, RECORD].map(|case| Words::of(&table, case, "sweep"));
    for key in ["index", "files", "region"] {
        assert_eq!(branch.value(key), record.value(key), "the sweeps' {key}");
    }
}

#[test]
fn unfollowed_gives_each_place_of_the_head_that_the_tail_does_not_follow() {
    assert_eq!(
        unfollowed("x head, tail y", "head", ", tail"),
        Vec::<usize>::new()
    );
    assert_eq!(unfollowed("x head y", "head", ", tail"), [2]);
    assert_eq!(unfollowed("head, tail head.", "head", ", tail"), [11]);
    assert_eq!(unfollowed("head head, tail", "head", ", tail"), [0]);
}

#[test]
fn held_gives_each_mark_of_a_text_the_sweeps_cut_joins() {
    let table = rows();
    for case in [BRANCH, RECORD] {
        let words = Words::of(&table, case, "sweep");
        let joined = |text: &str| words.cut_text(text, "a written text", "region");
        assert_eq!(held(&joined("a mark b"), &["mark", "gone"]), ["mark"]);
        assert_eq!(
            held(&joined("a two\nwords b"), &["two words"]),
            ["two words"]
        );
        assert_eq!(held(&joined("a b"), &["mark"]), Vec::<&str>::new());
    }
}

#[test]
fn absent_gives_every_mark_a_text_lacks() {
    assert_eq!(absent("a mark b", &["mark", "one", "two"]), ["one", "two"]);
    assert_eq!(absent("a mark b", &["mark"]), Vec::<&str>::new());
}

#[test]
fn unlinked_gives_a_pair_whose_link_text_stands_inside_another_link() {
    let table = rows();
    for (case, label) in [(DEVICE, "exit-links"), (ADMIT, "section-link")] {
        let words = Words::of(&table, case, label);
        let asked = pairs(words.value("pairs")).expect("the row's pairs are pairs");
        let region = words.region();
        assert_eq!(unlinked(&region, &asked), [], "{}", words.name);
        for (file, anchor) in &asked {
            let mark = format!("]({file}#{anchor})");
            let inside = region.replace(&mark, &format!("](a.md#b{mark}"));
            assert!(inside.contains(&mark), "{}: {mark}", words.name);
            assert_eq!(
                unlinked(&inside, &asked),
                [(file.clone(), anchor.clone())],
                "{}",
                words.name
            );
        }
    }
}

#[test]
#[should_panic(expected = "document a written index: the index names no file")]
fn a_sweep_refuses_an_index_that_names_no_file() {
    let words = Words::of(&rows(), RECORD, "sweep");
    assert_eq!(
        words.named(r#"{"entries": [{"file": "a.md"}]}"#, "a written index"),
        BTreeSet::from(["a.md".to_owned()])
    );
    words.named(r#"{"entries": []}"#, "a written index");
}

#[test]
#[should_panic(expected = "the written words: pairs is no nonempty list of pairs")]
fn linking_refuses_an_empty_list_of_pairs() {
    linking(&written(
        r#"{"document": "a.md", "region": [], "pairs": []}"#,
    ));
}

#[test]
#[should_panic(expected = "the written words: files is no member cut over every element")]
fn a_sweep_refuses_a_files_cut_of_one_element() {
    record_sweep(&written(
        r#"{"index": "a.json", "files": [{"member": ["a", 0, "b"]}], "region": [{"flat": true}], "out": ["a"]}"#,
    ));
}

#[test]
#[should_panic(expected = "the written words: region is no flat cut of the whole file")]
fn a_sweep_refuses_a_region_other_than_the_whole_file_joined() {
    record_sweep(&written(
        r#"{"index": "a.json", "files": [{"member": ["a", "*", "b"]}], "region": [], "out": ["a"]}"#,
    ));
}

#[test]
#[should_panic(expected = "the written words: the key 'tally' is unknown to its check")]
fn a_check_refuses_a_key_it_does_not_read() {
    linked(&written(
        r#"{"document": "a.md", "region": [], "mark": "a", "in": ["a"], "tally": 1}"#,
    ));
}

#[test]
#[should_panic(expected = "the written words: the words name neither or both of link and mark")]
fn linked_refuses_a_link_beside_a_mark() {
    linked(&written(
        r#"{"document": "a.md", "region": [], "link": ["a.md", "b"], "mark": "a", "in": ["a"]}"#,
    ));
}

#[test]
#[should_panic(expected = "the written words: in is no nonempty list of nonempty texts")]
fn linked_refuses_an_empty_list_of_marks() {
    linked(&written(
        r#"{"document": "a.md", "region": [], "mark": "a", "in": []}"#,
    ));
}
