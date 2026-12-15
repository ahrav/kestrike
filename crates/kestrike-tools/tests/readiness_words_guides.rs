#![cfg(target_os = "linux")]
//! Each hand case reads its document path, cuts and expected words from a hand row in
//! `readiness_words/tables/route-guides.json`. A hand row with `step` reads the table of that step,
//! whose rows are the lines `  | N | shown | act |`, or the step's `field` without each line that
//! opens with two blanks and a bar, a table row or not.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::LazyLock;

use kestrike_tools::classes;
use kestrike_tools::json::{self, Integer, Object, Value};
use kestrike_tools::python;
use kestrike_tools::readiness;
use kestrike_tools::text;
use regex::Regex;

use crate::readiness_access::scans::{entries, field, index_path};
use crate::readiness_words::{
    Region, Table, cut, document, hand, hand_rows, links, passages, sentences, table, table_lines,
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
    DECIDES = the_committed_device_guide_decides_a_lost_volume_page_by_one_table_with_one_end;
    ESCALATES = the_committed_device_guide_escalates_a_volume_that_left_the_listing_while_the_decoder_is_blocked;
    CLASSES = the_committed_device_guide_table_takes_each_class_of_input_in_exactly_one_row;
    COUNT = the_committed_device_guide_reads_the_lost_count_from_the_sealed_status_alone;
    LOSS = the_committed_loss_guide_takes_a_lost_volume_to_the_device_guides_table;
}

type Check = fn(&Words);

/// `READ` lists each hand row the cases of this module read, in table order, with the check that
/// reads it.
const READ: [(&str, &str, Check); 36] = [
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
    (DECIDES, "numbers", numbered),
    (DECIDES, "end", ended),
    (DECIDES, "routes", routed),
    (DECIDES, "changes", changed),
    (DECIDES, "no end", unended),
    (DECIDES, "outside", outside),
    (ESCALATES, "rows", shown),
    (ESCALATES, "outside", outside),
    (CLASSES, "classes", classed),
    (CLASSES, "rows", shown),
    (CLASSES, "no count", unworded),
    (CLASSES, "grid", grid),
    (COUNT, "printed", without),
    (COUNT, "outside", outside),
    (LOSS, "anchors", anchors),
    (LOSS, "no end", unended),
];

fn rows() -> Table {
    table("route-guides").unwrap_or_else(|refused| panic!("{}", refused.join("\n")))
}

/// `Words` holds a hand row's `words` value. Panic messages from its accessors identify the case and
/// label.
struct Words {
    name: String,
    words: Value,
    source: Source,
}

/// Where the documents of a row and the entries of the runbook index come from.
#[derive(Clone)]
enum Source {
    /// Each path reads from the tree, and the entries are those [`entries`] reads from the tree.
    Tree,
    /// Every path reads as this text, and the entries are those of the tree.
    Page(String),
    Written(Rc<Written>),
}

/// A written tree: the text of each document by its path, the entries of its runbook index, and
/// the paths read from it, in order. A path with no text fails the read.
struct Written {
    pages: BTreeMap<String, String>,
    entries: Vec<Object>,
    read: RefCell<Vec<String>>,
}

impl Words {
    fn of(table: &Table, case: &str, label: &str) -> Self {
        let name = format!("hand row {label:?} of case {case}");
        let words = hand(table, case, label)
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .clone();
        Self {
            name,
            words,
            source: Source::Tree,
        }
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

    fn items(&self, key: &str) -> &[Value] {
        match self.value(key) {
            Value::Array(items) if !items.is_empty() => items,
            _ => panic!("{}: {key} is no nonempty list", self.name),
        }
    }

    fn document(&self, path: &str) -> String {
        match &self.source {
            Source::Tree => document(path)
                .unwrap_or_else(|error| panic!("{}: document {path}: {error}", self.name)),
            Source::Page(page) => page.clone(),
            Source::Written(tree) => {
                tree.read.borrow_mut().push(path.to_owned());
                tree.pages.get(path).cloned().unwrap_or_else(|| {
                    panic!(
                        "{}: document {path}: the written tree holds no text",
                        self.name
                    )
                })
            }
        }
    }

    /// `indexed` gives the distinct `file` of every entry of the runbook index, so two entries
    /// that share an `id` each give their file.
    fn indexed(&self) -> BTreeSet<String> {
        let listed = |entries: &[Object]| {
            entries
                .iter()
                .map(|entry| field(entry, "file").to_owned())
                .collect()
        };
        match &self.source {
            Source::Tree | Source::Page(_) => listed(&entries()),
            Source::Written(tree) => listed(&tree.entries),
        }
    }

    fn cut_text(&self, text: &str, path: &str, key: &str) -> String {
        self.cut_by(text, path, self.value(key))
    }

    fn cut_by(&self, text: &str, path: &str, cuts: &Value) -> String {
        match cut(text, cuts) {
            Ok(Region::Text(text)) => text,
            Ok(Region::Value(_)) => panic!("{}: document {path}: the region is no text", self.name),
            Err(error) => panic!("{}: document {path}: {error}", self.name),
        }
    }

    fn region(&self) -> String {
        let path = self.text("document");
        self.cut_text(&self.document(path), path, "region")
    }

    fn number(&self, key: &str) -> Integer {
        match self.value(key) {
            Value::Integer(number) => number.clone(),
            _ => panic!("{}: {key} is no integer", self.name),
        }
    }

    /// `part` returns the object under `key` as words of its own, named for failure messages by
    /// this row's name and `key`.
    fn part(&self, key: &str) -> Self {
        let part = Self {
            name: format!("{} {key}", self.name),
            words: self.value(key).clone(),
            source: self.source.clone(),
        };
        part.object();
        part
    }

    /// `parts` returns each object of the nonempty list under `key` as words of its own, named by
    /// this row's name, `key` and the object's place.
    fn parts(&self, key: &str) -> Vec<Self> {
        self.items(key)
            .iter()
            .enumerate()
            .map(|(at, item)| {
                let part = Self {
                    name: format!("{} {key} {at}", self.name),
                    words: item.clone(),
                    source: self.source.clone(),
                };
                part.object();
                part
            })
            .collect()
    }

    fn step(&self) -> String {
        let path = self.text("document");
        self.step_of(&self.document(path), path)
    }

    /// `step_of` returns the step `step` of `text`, the text of the document `path`, with its line
    /// breaks.
    fn step_of(&self, text: &str, path: &str) -> String {
        let step = self.text("step");
        written_step(text, step)
            .unwrap_or_else(|| panic!("{}: document {path}: no line opens step {step}", self.name))
            .to_owned()
    }

    /// `lines` returns the rows of the step's table and fails on a step with no table row, so a
    /// check over every row has a row to read.
    fn lines(&self) -> Vec<Line> {
        let lines = table_rows(&self.step());
        assert!(
            !lines.is_empty(),
            "{}: the step holds no table row",
            self.name
        );
        lines
    }

    /// `shown` maps each row's number to what the row shows; of two rows with one number the later
    /// stands.
    fn shown(&self) -> BTreeMap<Integer, String> {
        self.lines()
            .into_iter()
            .map(|line| (line.number, line.shown))
            .collect()
    }

    fn outside(&self) -> String {
        self.outside_of(&self.step())
    }

    fn outside_of(&self, step: &str) -> String {
        let field = self.text("field");
        outside_table(step, field)
            .unwrap_or_else(|| panic!("{}: the step holds no field {field}", self.name))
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
///
/// After reading `index` and before scanning the selected files, `swept` requires the cut's paths
/// to equal the set of files that the entries of the runbook index name ([`Words::indexed`]), and
/// `index` to equal the path [`index_path`] gives, so that the sweep reads exactly the files the
/// runbook index names. Where the two sets differ, the failure lists the paths the cut alone gives
/// and the paths the runbook index alone gives.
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
    let indexed = words.indexed();
    let (stray, unread): (Vec<&String>, Vec<&String>) = (
        files.difference(&indexed).collect(),
        indexed.difference(&files).collect(),
    );
    assert!(
        stray.is_empty() && unread.is_empty(),
        "{}: document {index}: the cut alone gives {stray:?} and the runbook index alone gives \
         {unread:?}",
        words.name
    );
    let path = index_path();
    assert!(
        index == path,
        "{}: index is {index:?}, and the runbook index is {path:?}",
        words.name
    );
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

/// A row of a step's table: its number, what it shows and what the operator does, each cell
/// stripped.
struct Line {
    number: Integer,
    shown: String,
    act: String,
}

/// A table row is a line `  | N | shown | act |`. `N` is a run of the decimal digits of Unicode
/// 13.0, the digits [`python::decimal`] reads; `shown` ends at the first ` | ` that leaves a closing
/// ` |` at the line's end behind it, and `act` is what stands between the two.
static TABLE_ROW: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(r"(?m)^  \| ([\d&&\p{age:13.0}]+) \| (.*?) \| (.*?) \|$"));

/// The word characters of a text pattern under Unicode 13.0, the tables of Python 3.9: a letter, a
/// number or `_`.
static WORDS: LazyLock<classes::Class> =
    LazyLock::new(|| classes::Class::new(r"[\p{L}\p{N}_&&\p{age:13.0}]"));

fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}

fn joined(text: &str) -> String {
    text::words(text).collect::<Vec<_>>().join(" ")
}

/// `written_step` returns step `step` of `text` with its line breaks: from the first line that
/// opens with `### Step {step}: ` to the next line that opens with `#`, or to the end of `text`.
fn written_step<'t>(text: &'t str, step: &str) -> Option<&'t str> {
    let mark = format!("### Step {step}: ");
    let start = line_starts(text).find(|&at| text[at..].starts_with(&mark))?;
    let from = start + mark.len();
    let end = text[from..]
        .find("\n#")
        .map_or(text.len(), |at| from + at + 1);
    Some(&text[start..end])
}

/// `table_rows` returns the table rows of `step` in order.
///
/// # Panics
///
/// `table_rows` panics on a row whose digits [`python::decimal`] refuses.
fn table_rows(step: &str) -> Vec<Line> {
    TABLE_ROW
        .captures_iter(step)
        .map(|found| {
            let cell = |at: usize| found.get(at).map_or("", |cell| cell.as_str());
            Line {
                number: python::decimal(cell(1))
                    .unwrap_or_else(|refused| panic!("a table row's number: {refused}")),
                shown: text::strip_str(cell(2)).to_owned(),
                act: text::strip_str(cell(3)).to_owned(),
            }
        })
        .collect()
}

/// `outside_table` returns the field `field` of `step` without the lines that open with `  |`, its
/// runs of white space as one blank. The field runs from behind the first `- **{field}:** ` at a
/// line's start to the next line that opens with `- **`, or to the end of `step`.
fn outside_table(step: &str, field: &str) -> Option<String> {
    let mark = format!("- **{field}:** ");
    let start = line_starts(step).find(|&at| step[at..].starts_with(&mark))? + mark.len();
    let end = step[start..]
        .find("\n- **")
        .map_or(step.len(), |at| start + at + 1);
    let kept: Vec<&str> = step[start..end]
        .split('\n')
        .filter(|line| !line.starts_with("  |"))
        .collect();
    Some(joined(&kept.join(" ")))
}

/// One alternative of a word pattern: the expression of its literal, and whether the alternative
/// asks a word edge behind the literal.
struct Word {
    literal: Regex,
    closed: bool,
}

/// `alternatives` reads `pattern`, alternatives joined by `|`, each a literal behind `\b` with `\b`
/// or `\w*` behind it. A `\w*` alternative accepts the literal as a word prefix because the
/// boundary check applies only at the start of the literal. With `fold`, a letter of a literal
/// matches in either case, and `i` also matches U+0130 and U+0131, which Python's `re.I` pairs with
/// it.
///
/// # Panics
///
/// `alternatives` panics on an alternative of another form and on a literal that holds an operator
/// of the expression syntax or does not open and end with a word character.
fn alternatives(pattern: &str, fold: bool) -> Vec<Word> {
    pattern
        .split('|')
        .map(|part| {
            let Some(rest) = part.strip_prefix(r"\b") else {
                panic!("the alternative {part:?} opens with no \\b");
            };
            let (literal, closed) = match (rest.strip_suffix(r"\b"), rest.strip_suffix(r"\w*")) {
                (Some(literal), _) => (literal, true),
                (None, Some(literal)) => (literal, false),
                (None, None) => panic!("the alternative {part:?} ends with no \\b and no \\w*"),
            };
            let edges = [literal.chars().next(), literal.chars().next_back()];
            assert!(
                regex::escape(literal) == literal
                    && edges
                        .iter()
                        .all(|edge| edge.is_some_and(|c| WORDS.contains(c))),
                "the alternative {part:?} holds no plain words"
            );
            let literal = if fold {
                format!("(?i){}", literal.replace(['i', 'I'], "[i\u{130}\u{131}]"))
            } else {
                literal.to_owned()
            };
            Word {
                literal: classes::compiled(&literal),
                closed,
            }
        })
        .collect()
}

/// `worded` returns whether a literal of `words` stands in `text` with no word character of Unicode
/// 13.0 ahead of it and, for a closed word, none behind it. After an edge check fails, `worded`
/// resumes one character after the match start to find overlapping occurrences.
fn worded(text: &str, words: &[Word]) -> bool {
    let edge = |beside: Option<char>| !beside.is_some_and(|c| WORDS.contains(c));
    words.iter().any(|word| {
        let mut at = 0;
        while let Some(found) = word.literal.find_at(text, at) {
            let (start, end) = (found.start(), found.end());
            if edge(text[..start].chars().next_back())
                && (!word.closed || edge(text[end..].chars().next()))
            {
                return true;
            }
            at = start + text[start..].chars().next().map_or(1, char::len_utf8);
        }
        false
    })
}

fn numbered(words: &Words) {
    words.only(&["document", "step", "last"]);
    let found: Vec<String> = words
        .lines()
        .iter()
        .map(|line| line.number.to_string())
        .collect();
    assert_eq!(
        found.len(),
        words.integer("last"),
        "{}: the table holds the rows {found:?}",
        words.name
    );
    let ordered = found
        .iter()
        .enumerate()
        .all(|(at, number)| *number == (at + 1).to_string());
    assert!(
        ordered,
        "{}: the rows {found:?} are not numbered from 1 in order",
        words.name
    );
}

/// `ended` checks that the rows whose act holds a word of `closing`, in either case, are `rows`,
/// and that the act of the table's last row is `act`.
fn ended(words: &Words) {
    words.only(&["document", "step", "closing", "rows", "act"]);
    let closing = alternatives(words.text("closing"), true);
    let lines = words.lines();
    let found: Vec<String> = lines
        .iter()
        .filter(|line| worded(&line.act, &closing))
        .map(|line| line.number.to_string())
        .collect();
    let asked: Vec<String> = words
        .items("rows")
        .iter()
        .map(|row| match row {
            Value::Integer(number) => number.to_string(),
            _ => panic!("{}: rows holds no integer", words.name),
        })
        .collect();
    assert_eq!(found, asked, "{}: the rows whose act closes", words.name);
    let last = lines.last().map(|line| line.act.as_str());
    assert_eq!(
        last,
        Some(words.text("act")),
        "{}: the last act",
        words.name
    );
}

/// `window` returns the `take` rows behind the first `skip` rows of `lines`, and fails where `take`
/// is 0 or the table ends ahead of the window's last row, so a check over a window reads every row
/// the words name.
fn window<'l>(words: &Words, lines: &'l [Line], skip: usize, take: usize) -> &'l [Line] {
    lines
        .get(skip..)
        .and_then(|rest| rest.get(..take))
        .filter(|rows| !rows.is_empty())
        .unwrap_or_else(|| {
            panic!(
                "{}: a table of {} rows holds no {take} rows behind its first {skip}",
                words.name,
                lines.len()
            )
        })
}

/// `routed` checks that the act of each of the first `first` rows holds a text of `in` or a link.
fn routed(words: &Words) {
    words.only(&["document", "step", "first", "in"]);
    let marks = words.texts("in");
    let lines = words.lines();
    let open: Vec<String> = window(words, &lines, 0, words.integer("first"))
        .iter()
        .filter(|line| held(&line.act, &marks).is_empty() && links(&line.act).is_empty())
        .map(|line| line.number.to_string())
        .collect();
    assert!(
        open.is_empty(),
        "{}: the acts of rows {open:?} hold none of {marks:?} and no link",
        words.name
    );
}

/// `changed` checks that the act of each of the `take` rows behind the first `skip` rows holds a
/// word of `words` and no link.
fn changed(words: &Words) {
    words.only(&["document", "step", "skip", "take", "words"]);
    let asked = alternatives(words.text("words"), false);
    let lines = words.lines();
    let other: Vec<String> = window(words, &lines, words.integer("skip"), words.integer("take"))
        .iter()
        .filter(|line| !worded(&line.act, &asked) || !links(&line.act).is_empty())
        .map(|line| line.number.to_string())
        .collect();
    assert!(
        other.is_empty(),
        "{}: the acts of rows {other:?} lack a word of {:?} or hold a link",
        words.name,
        words.text("words")
    );
}

/// `unended` checks that no place holds a word of `closing`, in either case. The places are each
/// stripped cell of the one decision row that leads with the id `cells`, each sentence of each
/// region of `regions`, and each sentence of the field `field` of step `step` outside its table;
/// the words must select at least one place, and `unended` reads the document once for all selected
/// places.
fn unended(words: &Words) {
    words.only(&["document", "step", "field", "closing", "cells", "regions"]);
    let closing = alternatives(words.text("closing"), true);
    let path = words.text("document");
    let text = words.document(path);
    let mut places = Vec::new();
    if words.get("cells").is_some() {
        let id = words.text("cells");
        let rows: Vec<&str> = table_lines(&text)
            .into_iter()
            .filter(|(found, _)| found == id)
            .map(|(_, line)| line)
            .collect();
        let [row] = rows[..] else {
            panic!(
                "{}: document {path}: {} decision rows lead with {id}",
                words.name,
                rows.len()
            );
        };
        let cells = text::strip_str(row).trim_matches('|').split('|');
        places.extend(cells.map(|cell| text::strip_str(cell).to_owned()));
    }
    if words.get("regions").is_some() {
        for cuts in words.items("regions") {
            places.extend(sentences(&words.cut_by(&text, path, cuts)));
        }
    }
    if words.get("field").is_some() {
        places.extend(sentences(&words.outside_of(&words.step_of(&text, path))));
    }
    assert!(
        !places.is_empty(),
        "{}: the words name no place",
        words.name
    );
    let closed: Vec<&String> = places
        .iter()
        .filter(|place| worded(place, &closing))
        .collect();
    assert!(
        closed.is_empty(),
        "{}: {closed:?} hold a closing word",
        words.name
    );
}

/// `outside` reads the field `field` of step `step` outside its table and checks each rule the
/// words hold, one or more: the field holds every text of `in`; it starts with `starts`; behind the
/// first place of `behind`, the first places of the texts of `order` rise; and its sentences that
/// hold `mark` are `sentences`.
fn outside(words: &Words) {
    words.only(&[
        "document",
        "step",
        "field",
        "in",
        "starts",
        "behind",
        "order",
        "mark",
        "sentences",
    ]);
    let has = |key: &str| words.get(key).is_some();
    assert!(
        has("in") || has("starts") || has("order") || has("sentences"),
        "{}: the words hold no rule",
        words.name
    );
    let text = words.outside();
    if has("in") {
        let missing = absent(&text, &words.texts("in"));
        assert!(missing.is_empty(), "{}: {missing:?} are absent", words.name);
    }
    if has("starts") {
        let start = words.text("starts");
        assert!(
            text.starts_with(start),
            "{}: the field does not start with {start:?}",
            words.name
        );
    }
    if has("behind") || has("order") {
        let behind = words.text("behind");
        let Some((_, part)) = text.split_once(behind) else {
            panic!("{}: {behind:?} is absent", words.name);
        };
        let marks = words.texts("order");
        assert!(marks.len() > 1, "{}: order holds one text", words.name);
        let places: Vec<Option<usize>> = marks.iter().map(|mark| part.find(mark)).collect();
        assert!(
            places.iter().all(Option::is_some) && places.windows(2).all(|pair| pair[0] < pair[1]),
            "{}: behind {behind:?} the texts of order stand at {places:?}",
            words.name
        );
    }
    if has("mark") || has("sentences") {
        let mark = words.text("mark");
        let found: Vec<String> = sentences(&text)
            .into_iter()
            .filter(|part| part.contains(mark))
            .collect();
        assert_eq!(found, words.texts("sentences"), "{}", words.name);
    }
}

/// `shown` checks that the table row numbered `row` shows `shown`. Each entry must hold `row`,
/// `shown`, and `act`. `shown` reads every row's act and compares it only when the entry's `act` is
/// non-null.
fn shown(words: &Words) {
    words.only(&["document", "step", "rows"]);
    let table: BTreeMap<Integer, (String, String)> = words
        .lines()
        .into_iter()
        .map(|line| (line.number, (line.shown, line.act)))
        .collect();
    for entry in words.parts("rows") {
        entry.only(&["row", "shown", "act"]);
        let number = entry.number("row");
        let Some((shown, act)) = table.get(&number) else {
            panic!("{}: the table holds no row {number}", entry.name);
        };
        assert_eq!(
            shown,
            entry.text("shown"),
            "{}: what row {number} shows",
            entry.name
        );
        if entry.value("act") != &Value::Null {
            assert_eq!(
                act,
                entry.text("act"),
                "{}: the act of row {number}",
                entry.name
            );
        }
    }
}

/// `classed` checks each pair of `marks`, a text and a row's number: the rows that show the text
/// are that one row.
fn classed(words: &Words) {
    words.only(&["document", "step", "marks"]);
    let table = words.shown();
    for pair in words.items("marks") {
        let (mark, row) = match pair {
            Value::Array(items) => match &items[..] {
                [mark, Value::Integer(row)] => text_of(mark).map(|mark| (mark, row)),
                _ => None,
            },
            _ => None,
        }
        .filter(|(mark, _)| !mark.is_empty())
        .unwrap_or_else(|| panic!("{}: marks holds no pair of a text and a row", words.name));
        let showing: Vec<String> = table
            .iter()
            .filter(|(_, shown)| shown.contains(mark))
            .map(|(number, _)| number.to_string())
            .collect();
        assert_eq!(
            showing,
            [row.to_string()],
            "{}: the rows that show {mark:?}",
            words.name
        );
    }
}

/// `unworded` checks that no row of the table shows a word of `words`.
fn unworded(words: &Words) {
    words.only(&["document", "step", "words"]);
    let asked = alternatives(words.text("words"), false);
    let showing: Vec<String> = words
        .shown()
        .iter()
        .filter(|(_, shown)| worded(shown, &asked))
        .map(|(number, _)| number.to_string())
        .collect();
    assert!(
        showing.is_empty(),
        "{}: rows {showing:?} show a word of {:?}",
        words.name,
        words.text("words")
    );
}

/// A reading of a volume: its state and its status, or `None` for a volume the listing leaves out.
type Reading = Option<(String, String)>;

/// `landings` reads `lands`, an object of states that each hold an object of statuses with a row's
/// number, and returns each reading with its row and the states in the object's order. Every state
/// holds the same statuses in the same order, so the readings are a whole grid.
fn landings(lands: &Words) -> (Vec<(Reading, Integer)>, Vec<String>) {
    let (mut asked, mut states) = (Vec::new(), Vec::new());
    let mut statuses: Option<Vec<String>> = None;
    for (state, _) in lands.object().iter() {
        let state = state
            .to_str()
            .unwrap_or_else(|| panic!("{}: a state", lands.name));
        let of_state = lands.part(state);
        let mut listed = Vec::new();
        for (status, _) in of_state.object().iter() {
            let status = status
                .to_str()
                .unwrap_or_else(|| panic!("{}: a status", of_state.name));
            listed.push(status.to_owned());
            asked.push((
                Some((state.to_owned(), status.to_owned())),
                of_state.number(status),
            ));
        }
        let first = statuses.get_or_insert_with(|| listed.clone());
        assert_eq!(&listed, first, "{}: the statuses", of_state.name);
        states.push(state.to_owned());
    }
    assert!(!asked.is_empty(), "{}: lands holds no reading", lands.name);
    (asked, states)
}

/// `grid` checks that each reading of a volume lands in one row of the table, the row `lands`
/// gives for its state and status, and a volume the listing leaves out in the row of `unlisted`
/// alone. Every reading a row takes must be one of these.
///
/// A row takes the readings of each match of `clause` in what it shows, every state of the match's
/// first group with every status of its second, each name a match of `code`. A row that shows the
/// `mark` of `any state` takes every state in `lands` paired with every status in
/// `any state.statuses`, and a row that shows the `mark` of `unlisted` takes the volume the listing
/// leaves out.
fn grid(words: &Words) {
    words.only(&[
        "document",
        "step",
        "clause",
        "code",
        "any state",
        "unlisted",
        "lands",
    ]);
    let (clause, code) = (
        classes::compiled(words.text("clause")),
        classes::compiled(words.text("code")),
    );
    assert_eq!(
        (clause.captures_len(), code.captures_len()),
        (3, 2),
        "{}: clause holds two groups and code one",
        words.name
    );
    let (any, unlisted, lands) = (
        words.part("any state"),
        words.part("unlisted"),
        words.part("lands"),
    );
    any.only(&["mark", "statuses"]);
    unlisted.only(&["mark", "row"]);
    let (mut asked, states) = landings(&lands);
    asked.push((None, unlisted.number("row")));
    let named = |held: &str| -> Vec<String> {
        code.captures_iter(held)
            .filter_map(|found| found.get(1))
            .map(|name| name.as_str().to_owned())
            .collect()
    };
    let mut takes: BTreeMap<Integer, BTreeSet<Reading>> = BTreeMap::new();
    for (number, shown) in words.shown() {
        let mut readings = BTreeSet::new();
        for found in clause.captures_iter(&shown) {
            let group = |at: usize| found.get(at).map_or("", |group| group.as_str());
            let statuses = named(group(2));
            for state in named(group(1)) {
                for status in &statuses {
                    readings.insert(Some((state.clone(), status.clone())));
                }
            }
        }
        if shown.contains(any.text("mark")) {
            for state in &states {
                for status in any.texts("statuses") {
                    readings.insert(Some((state.clone(), status.to_owned())));
                }
            }
        }
        if shown.contains(unlisted.text("mark")) {
            readings.insert(None);
        }
        takes.insert(number, readings);
    }
    for (reading, row) in &asked {
        let taking: Vec<String> = takes
            .iter()
            .filter(|(_, readings)| readings.contains(reading))
            .map(|(number, _)| number.to_string())
            .collect();
        assert_eq!(
            taking,
            [row.to_string()],
            "{}: the rows that take {reading:?}",
            words.name
        );
    }
    let stray: Vec<&Reading> = takes
        .values()
        .flatten()
        .filter(|reading| !asked.iter().any(|(known, _)| known == *reading))
        .collect();
    assert!(
        stray.is_empty(),
        "{}: the rows take {stray:?}, which lands does not hold",
        words.name
    );
}

/// `without` checks that `region`, with the first place of `without` taken out, holds no text of
/// `out`.
fn without(words: &Words) {
    words.only(&["document", "region", "without", "out"]);
    let taken = words.text("without");
    let rest = words.region().replacen(taken, "", 1);
    let present = held(&rest, &words.texts("out"));
    assert!(
        present.is_empty(),
        "{}: {present:?} stand outside the first {taken:?}",
        words.name
    );
}

/// `KEYS` lists the hand rows whose check takes its rules from the keys the words hold, each with
/// the keys it holds. `each_of` refuses such a row with another key set, so a rule that leaves a
/// row fails its case.
const KEYS: [(&str, &str, &[&str]); 5] = [
    (
        DECIDES,
        "no end",
        &["document", "step", "field", "closing", "cells", "regions"],
    ),
    (
        DECIDES,
        "outside",
        &[
            "document", "step", "field", "in", "behind", "order", "starts",
        ],
    ),
    (
        ESCALATES,
        "outside",
        &["document", "step", "field", "in", "mark", "sentences"],
    ),
    (COUNT, "outside", &["document", "step", "field", "in"]),
    (LOSS, "no end", &["document", "closing", "regions"]),
];

fn each_of(case: &str) {
    let table = rows();
    let read: Vec<_> = READ.iter().filter(|(read, _, _)| *read == case).collect();
    assert!(!read.is_empty(), "no hand row of case {case} is read");
    for (_, label, check) in read {
        let words = Words::of(&table, case, label);
        if let Some((_, _, keys)) = KEYS
            .iter()
            .find(|(of, named, _)| (*of, *named) == (case, *label))
        {
            keyed(&words, keys);
        }
        check(&words);
    }
}

fn keyed(words: &Words, keys: &[&str]) {
    let held: BTreeSet<&str> = words
        .object()
        .iter()
        .filter_map(|(key, _)| key.to_str())
        .collect();
    let asked: BTreeSet<&str> = keys.iter().copied().collect();
    assert_eq!(held, asked, "{}: the keys", words.name);
}

fn written(words: &str) -> Words {
    Words {
        name: "the written words".to_owned(),
        words: json::parse(words).expect("the written words parse"),
        source: Source::Tree,
    }
}

/// `over` returns the written `words` with `page` as the text of every document they name.
fn over(words: &str, page: &str) -> Words {
    Words {
        source: Source::Page(page.to_owned()),
        ..written(words)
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

const MARK: &str = "a written mark";

fn filed(id: &str, file: &str) -> Object {
    let mut entry = Object::new();
    entry.insert("id", Value::String(id.into()));
    entry.insert("file", Value::String(file.into()));
    entry
}

fn index_page(lists: &[(&str, &[Object])]) -> String {
    let mut index = Object::new();
    for (name, entries) in lists {
        let entries = entries.iter().cloned().map(Value::Object).collect();
        index.insert(*name, Value::Array(entries));
    }
    json::dump(&Value::Object(index))
}

/// `sweeping` returns the words of a sweep over a written tree. The entries of the tree's runbook
/// index are two that share the id `x` and name `a.md` and `b.md`. The page of the runbook index
/// lists them under `entries` and lists the two files and `c.md` under `more`. The page
/// `later.json` lists the later entry alone under `entries`, and the page `same.json` lists both.
/// The words read the list `list` of the page `index`, and `second` is the text of `b.md`.
///
/// The tree gives the sweep its documents and the entries of its runbook index, so the cases
/// below compare the file paths from `index[list]` with those from the runbook entries, check the
/// `index` path and scan each file over written texts. Tests using the committed table read from
/// the checkout: the row's `index` path through [`document`] and the runbook index through
/// [`entries`].
fn sweeping(index: &str, list: &str, second: &str) -> Words {
    let entries = vec![filed("x", "a.md"), filed("x", "b.md")];
    let mut more = entries.clone();
    more.push(filed("y", "c.md"));
    let pages = BTreeMap::from([
        (
            index_path(),
            index_page(&[("entries", &entries), ("more", &more)]),
        ),
        (
            "later.json".to_owned(),
            index_page(&[("entries", &entries[1..])]),
        ),
        ("same.json".to_owned(), index_page(&[("entries", &entries)])),
        ("a.md".to_owned(), "the first\nrunbook".to_owned()),
        ("b.md".to_owned(), second.to_owned()),
    ]);
    let words = format!(
        r#"{{"index": {index:?}, "files": [{{"member": [{list:?}, "*", "file"]}}],
        "region": [{{"flat": true}}], "out": [{MARK:?}]}}"#
    );
    Words {
        source: Source::Written(Rc::new(Written {
            pages,
            entries,
            read: RefCell::default(),
        })),
        ..written(&words)
    }
}

/// Each refusal below differs from this sweep in one input: the page the words name for the
/// index, the list the cut reads, and the text of one file.
#[test]
fn a_sweep_reads_the_file_of_every_entry_of_the_runbook_index() {
    let words = sweeping(&index_path(), "entries", "the second\nrunbook");
    assert_eq!(swept(&words), 2);
    let Source::Written(tree) = &words.source else {
        panic!("the words read no written tree");
    };
    assert_eq!(*tree.read.borrow(), [&index_path(), "a.md", "b.md"]);
}

/// Both entries use ID `x`, so comparing IDs alone would miss the omission of `a.md`.
#[test]
#[should_panic(
    expected = "document later.json: the cut alone gives [] and the runbook index alone gives [\"a.md\"]"
)]
fn a_sweep_refuses_an_index_that_lacks_a_file_of_the_runbook_index() {
    record_sweep(&sweeping("later.json", "entries", "the second\nrunbook"));
}

#[test]
#[should_panic(expected = ": the cut alone gives [\"c.md\"] and the runbook index alone gives []")]
fn a_sweep_refuses_a_member_path_that_names_another_list_of_the_index() {
    record_sweep(&sweeping(&index_path(), "more", "the second\nrunbook"));
}

#[test]
#[should_panic(expected = "the written words: index is \"same.json\", and the runbook index is \"")]
fn a_sweep_refuses_an_index_at_another_path_that_names_the_files_of_the_runbook_index() {
    record_sweep(&sweeping("same.json", "entries", "the second\nrunbook"));
}

#[test]
#[should_panic(expected = "the written words: b.md: \"a written mark\"")]
fn a_sweep_fails_on_the_one_file_whose_joined_text_holds_a_mark() {
    record_sweep(&sweeping(&index_path(), "entries", "a written\nmark"));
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

const PAGE: &str = "# A guide\n\nsee ### Step G1: in prose\n### Step G1: Read\n\n- **Action:** act.\n\
- **Deviation:** first\n  line.\n\n  | Row | Shows | Does |\n  | --- | --- | --- |\n\
\x20 | 1 | a | b |  c | d |\n  | 2 |  two  |  | \n  | 2 |  two  |  |\n  | \u{663} | x | y | z |\n\
\x20 | 4 | no close | here\n | 5 | one blank | lead |\n  | 6 | e | f |\n\n  last  words.\n\
- **Evidence:** none.\n  | 7 | behind | the field |\n#### Deeper\n  | 8 | under | a heading |\n\
### Step G2: Next\n- **Deviation:** other.\n";

/// The expected step, rows and field are those of three patterns over the same texts under
/// `python3 -I` (Python 3.9.25): `^### Step G1: .*?(?=^#|\Z)` with `re.M | re.S`;
/// `^  \| (\d+) \| (.*?) \| (.*?) \|$` with `re.M`, the number by `int` and each cell stripped; and
/// `^- \*\*Deviation:\*\* (.*?)(?=^- \*\*|\Z)` with `re.M | re.S`, its group without the lines that
/// open with `  |`, split at white space and joined by one blank.
#[test]
fn a_step_its_table_and_its_field_outside_the_table_read_as_the_patterns_read_them() {
    let step = written_step(PAGE, "G1").expect("the page holds step G1");
    assert!(
        step.starts_with("### Step G1: Read\n\n- **Action:**"),
        "{step:?}"
    );
    assert!(step.ends_with("  | 7 | behind | the field |\n"), "{step:?}");
    let rows: Vec<(String, String, String)> = table_rows(step)
        .into_iter()
        .map(|line| (line.number.to_string(), line.shown, line.act))
        .collect();
    let asked = [
        ("1", "a", "b |  c | d"),
        ("2", "two", ""),
        ("3", "x", "y | z"),
        ("6", "e", "f"),
        ("7", "behind", "the field"),
    ];
    assert_eq!(
        rows,
        asked.map(|(number, shown, act)| (number.to_owned(), shown.to_owned(), act.to_owned()))
    );
    assert_eq!(
        outside_table(step, "Deviation").as_deref(),
        Some("first line. | 5 | one blank | lead | last words.")
    );
    let last = "### Step G1: Only\n- **Deviation:** to the end\n  | 1 | a | b |\n  of the text";
    assert_eq!(written_step(last, "G1"), Some(last));
    assert_eq!(
        outside_table(last, "Deviation").as_deref(),
        Some("to the end of the text")
    );
    assert_eq!(written_step("no step here\n", "G1"), None);
    assert_eq!(outside_table(step, "Timeout"), None);
    let later = "  | 1 | a | b |\n  | \u{1e4f1}\u{1e4f2} | c | d |\n  | 1\u{11f52} | e | f |\n\
\x20 | \u{663} | g | h |\n";
    let numbers: Vec<String> = table_rows(later)
        .iter()
        .map(|line| line.number.to_string())
        .collect();
    assert_eq!(numbers, ["1", "3"]);
}

/// The expected values are `bool(re.search(pattern, text, flags))` under `python3 -I` (Python
/// 3.9.25, Unicode 13.0) for the same patterns and texts, with `re.I` for the first pattern. U+1C89
/// and U+1E4F3 are a letter and a digit that Unicode assigned after 13.0, so a word edge stands
/// beside each. In `xon on on`, the second `on on` starts inside the first; only the second
/// satisfies both word boundaries.
#[test]
fn a_word_matches_between_word_edges_and_a_folded_word_in_either_case() {
    let folded = alternatives(
        r"\bhalted\b|\bturn back\b|\bsettl\w*|\bkept\b|\bsift\b",
        true,
    );
    for (text, asked) in [
        ("It HALTED.", true),
        ("Settling it", true),
        ("unsettled", false),
        ("turn  back", false),
        ("kepts", false),
        ("unkept", false),
        ("\u{17f}ift", true),
        ("\u{17f}IFT now", true),
        ("turn\u{a0}back", false),
        ("is_kept", false),
        ("kept2", false),
        ("2kept", false),
        ("\u{e9}kept", false),
        ("kept\u{301}", true),
        ("\u{b2}sift", false),
        ("settl", true),
        ("the page is kept.", true),
        ("Turn back!", true),
        ("s\u{131}ft", true),
        ("S\u{130}FT", true),
        ("kept\u{1c89}", true),
        ("\u{1e4f3}kept", true),
        ("\u{1c89}halted", true),
        ("settl\u{1c89}", true),
        ("xsettl", false),
        ("\u{1c89}kept\u{1c89}", true),
        ("\u{1e4f3}halted\u{1e4f3}", true),
        ("\u{1c89}settl", true),
    ] {
        assert_eq!(worded(text, &folded), asked, "{text:?}");
    }
    let exact = alternatives(r"\bleaves T\b|\bplace in T\b", false);
    for (text, asked) in [
        ("The volume leaves T: go", true),
        ("leaves t", false),
        ("leaves Tx", false),
        ("takes that volume's place in T.", true),
        ("unleaves T", false),
        ("place in T\u{b2}", false),
        ("place in T\u{1e4f3}", true),
        ("ababa leaves T", true),
    ] {
        assert_eq!(worded(text, &exact), asked, "{text:?}");
    }
    let one = alternatives(r"\btally\b", false);
    for (text, asked) in [
        ("the lost tally leaves it", true),
        ("tallys", false),
        ("atally", false),
        ("Tally", false),
        ("tally.", true),
        ("tally\u{1e4f3}", true),
        ("\u{1e4f3}tally\u{1e4f3}", true),
        ("\u{1c89}tally\u{1c89}", true),
    ] {
        assert_eq!(worded(text, &one), asked, "{text:?}");
    }
    let lapped = alternatives(r"\bon on\b", false);
    for (text, asked) in [("xon on on", true), ("xon on onx", false), ("on on", true)] {
        assert_eq!(worded(text, &lapped), asked, "{text:?}");
    }
}

#[test]
fn the_three_hand_rows_of_closing_words_hold_one_pattern() {
    let table = rows();
    let end = Words::of(&table, DECIDES, "end");
    for (case, label) in [(DECIDES, "no end"), (LOSS, "no end")] {
        let other = Words::of(&table, case, label);
        assert_eq!(other.text("closing"), end.text("closing"), "{}", other.name);
    }
}

const TABLE: &str = "### Step T: A table\n- **Deviation:** before the table.\n\
\x20 | 1 | in state `a` with a status of `x` | Wait; lone loss. |\n\
\x20 | 2 | in state `b` with a status of `x` | The volume leaves S. |\n\
\x20 | 3 | any unread | List again. |\n\
\x20 | 4 | gone | It is ended. |\n  Behind the table. One more.\n";

const GRID: &str = r#"{"document": "a.md", "step": "T",
    "clause": "in state ((?:`[a-z-]+`(?:, | or )?)+) with a status of ((?:`[a-z-]+`(?:, | or )?)+)",
    "code": "`([a-z-]+)`",
    "any state": {"mark": "any unread", "statuses": ["y"]},
    "unlisted": {"mark": "gone", "row": 4},
    "lands": {"a": {"x": 1, "y": 3}, "b": {"x": 2, "y": 3}}}"#;

const CLOSING: &str =
    r#"{"document": "a.md", "step": "T", "field": "Deviation", "closing": "\\bended\\b"}"#;

const ENDED: &str = r#"{"document": "a.md", "step": "T", "closing": "\\bended\\b", "rows": [4],
    "act": "It is ended."}"#;

const CHANGED: &str =
    r#"{"document": "a.md", "step": "T", "skip": 1, "take": 1, "words": "\\bleaves S\\b"}"#;

const WITHOUT: &str = r#"{"document": "a.md", "region": [], "without": "lost,", "out": ["lost"]}"#;

fn tabled(rest: &str) -> String {
    format!(r#"{{"document": "a.md", "step": "T", {rest}}}"#)
}

#[test]
fn the_checks_of_a_steps_table_pass_over_a_written_table() {
    numbered(&over(&tabled(r#""last": 4"#), TABLE));
    ended(&over(ENDED, TABLE));
    routed(&over(&tabled(r#""first": 1, "in": ["lone loss"]"#), TABLE));
    changed(&over(CHANGED, TABLE));
    unended(&over(CLOSING, TABLE));
    outside(&over(
        &tabled(r#""field": "Deviation", "behind": "before", "order": ["Behind", "One more"]"#),
        TABLE,
    ));
    shown(&over(
        &tabled(r#""rows": [{"row": 4, "shown": "gone", "act": "It is ended."}]"#),
        TABLE,
    ));
    classed(&over(&tabled(r#""marks": [["`a`", 1]]"#), TABLE));
    unworded(&over(&tabled(r#""words": "\\bcount\\b""#), TABLE));
    grid(&over(GRID, TABLE));
    without(&over(WITHOUT, "a lost, b"));
    unended(&over(CELLS, DECISION));
    unended(&over(
        REGIONS,
        &TABLE.replace("It is ended.", "It is over."),
    ));
    shown(&over(
        &tabled(r#""rows": [{"row": 4, "shown": "gone", "act": null}]"#),
        &TABLE.replace("It is ended.", "It is over."),
    ));
    outside(&over(
        &tabled(r#""field": "Deviation", "starts": "before the""#),
        TABLE,
    ));
    outside(&over(
        &tabled(
            r#""field": "Deviation", "mark": "table",
            "sentences": ["before the table.", "Behind the table."]"#,
        ),
        TABLE,
    ));
    keyed(&written(CLOSING), &["document", "step", "field", "closing"]);
}

const DECISION: &str = "| `alarm-a` |  | It means this. | Read that. | Do it. |\n";

const CELLS: &str = r#"{"document": "a.md", "closing": "\\bended\\b", "cells": "alarm-a"}"#;

const REGIONS: &str = r#"{"document": "a.md", "closing": "\\bended\\b",
    "regions": [[{"step": "T", "field": "Deviation"}]]}"#;

#[test]
#[should_panic(expected = "[\"ended\"] hold a closing word")]
fn unended_refuses_a_closing_word_in_a_cell_of_the_decision_row() {
    unended(&over(CELLS, &DECISION.replace("|  |", "| ended |")));
}

#[test]
#[should_panic(expected = "0 decision rows lead with alarm-a")]
fn unended_refuses_a_document_with_no_decision_row_of_the_id() {
    unended(&over(CELLS, TABLE));
}

#[test]
#[should_panic(expected = "hold a closing word")]
fn unended_refuses_a_closing_word_in_a_region() {
    unended(&over(REGIONS, TABLE));
}

#[test]
#[should_panic(expected = "the written words: the keys")]
fn a_row_that_lost_a_rule_is_refused_by_its_keys() {
    keyed(
        &written(r#"{"document": "a.md", "step": "T", "closing": "a"}"#),
        &["document", "step", "field", "closing"],
    );
}

#[test]
#[should_panic(expected = "the rows [\"1\", \"3\", \"2\", \"4\"] are not numbered from 1 in order")]
fn numbered_refuses_the_right_numbers_in_another_order() {
    let page = TABLE
        .replace("| 2 |", "| 9 |")
        .replace("| 3 |", "| 2 |")
        .replace("| 9 |", "| 3 |");
    numbered(&over(&tabled(r#""last": 4"#), &page));
}

#[test]
#[should_panic(expected = "the table holds the rows [\"1\", \"2\", \"3\", \"4\"]")]
fn numbered_refuses_a_last_number_beyond_the_table_by_its_count() {
    numbered(&over(&tabled(r#""last": 1000000000000"#), TABLE));
}

#[test]
#[should_panic(expected = "the table holds the rows [\"1\", \"3\", \"4\"]")]
fn numbered_misses_a_row_whose_number_holds_a_digit_assigned_after_unicode_13() {
    numbered(&over(
        &tabled(r#""last": 4"#),
        &TABLE.replace("| 2 |", "| \u{11f52} |"),
    ));
}

#[test]
#[should_panic(expected = "a table of 4 rows holds no 0 rows behind its first 0")]
fn routed_refuses_a_window_of_no_row() {
    routed(&over(&tabled(r#""first": 0, "in": ["lone loss"]"#), TABLE));
}

#[test]
#[should_panic(expected = "a table of 4 rows holds no 5 rows behind its first 0")]
fn routed_refuses_a_window_longer_than_the_table() {
    let routes = TABLE.replace("| The volume", "| lone loss");
    routed(&over(
        &tabled(r#""first": 5, "in": ["lone loss", "."]"#),
        &routes,
    ));
}

#[test]
#[should_panic(expected = "a table of 4 rows holds no 0 rows behind its first 1")]
fn changed_refuses_a_window_of_no_row() {
    changed(&over(
        &CHANGED.replace(r#""take": 1"#, r#""take": 0"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "a table of 4 rows holds no 1 rows behind its first 4")]
fn changed_refuses_a_window_behind_the_last_row() {
    changed(&over(
        &CHANGED.replace(r#""skip": 1"#, r#""skip": 4"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "the acts of rows [\"1\"] lack a word")]
fn changed_refuses_an_act_without_the_word() {
    changed(&over(
        &CHANGED.replace(r#""skip": 1"#, r#""skip": 0"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "the last act")]
fn ended_refuses_another_last_act() {
    ended(&over(&ENDED.replace("It is ended.", "It ended."), TABLE));
}

#[test]
#[should_panic(expected = "the field does not start with \"the table\"")]
fn outside_refuses_a_start_that_stands_later_in_the_field() {
    outside(&over(
        &tabled(r#""field": "Deviation", "starts": "the table""#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "left: [\"before the table.\", \"Behind the table.\"]")]
fn outside_refuses_other_sentences_than_those_that_hold_the_mark() {
    outside(&over(
        &tabled(r#""field": "Deviation", "mark": "table", "sentences": ["before the table."]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "the act of row 4")]
fn shown_refuses_a_row_with_another_act() {
    shown(&over(
        &tabled(r#""rows": [{"row": 4, "shown": "gone", "act": "It is over."}]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "act is absent")]
fn shown_refuses_an_entry_with_no_act() {
    shown(&over(
        &tabled(r#""rows": [{"row": 4, "shown": "gone"}]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "the rows that take Some((\"a\", \"x\"))")]
fn grid_refuses_a_reading_that_two_rows_take() {
    grid(&over(
        GRID,
        &TABLE.replace("in state `b` with", "in state `a` or `b` with"),
    ));
}

#[test]
#[should_panic(expected = "the rows take [Some((\"c\", \"x\"))], which lands does not hold")]
fn grid_refuses_a_reading_its_lands_do_not_hold() {
    grid(&over(
        GRID,
        &TABLE.replace("in state `b` with", "in state `b` or `c` with"),
    ));
}

#[test]
#[should_panic(expected = "the rows that show \"with a status of\"")]
fn classed_refuses_a_text_that_two_rows_show() {
    classed(&over(
        &tabled(r#""marks": [["with a status of", 1]]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "[\"The page ended.\"] hold a closing word")]
fn unended_refuses_a_closing_word_outside_the_table() {
    unended(&over(
        CLOSING,
        &TABLE.replace("Behind the table.", "The page ended."),
    ));
}

#[test]
#[should_panic(expected = "the words name no place")]
fn unended_refuses_words_that_name_no_place() {
    unended(&over(&tabled(r#""closing": "\\bended\\b""#), TABLE));
}

#[test]
#[should_panic(expected = "the rows whose act closes")]
fn ended_refuses_a_second_row_whose_act_closes() {
    ended(&over(ENDED, &TABLE.replace("List again.", "It ended too.")));
}

#[test]
#[should_panic(expected = "the acts of rows [\"2\"] hold none")]
fn routed_refuses_an_act_with_no_mark_and_no_link() {
    routed(&over(&tabled(r#""first": 2, "in": ["lone loss"]"#), TABLE));
}

#[test]
#[should_panic(expected = "the acts of rows [\"2\"] lack a word")]
fn changed_refuses_an_act_that_holds_a_link() {
    changed(&over(
        CHANGED,
        &TABLE.replace("leaves S.", "leaves S by [a](a.md#b)."),
    ));
}

#[test]
#[should_panic(expected = "behind \"before\" the texts of order stand at")]
fn outside_refuses_texts_of_order_whose_places_fall() {
    outside(&over(
        &tabled(r#""field": "Deviation", "behind": "before", "order": ["One more", "Behind"]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "[\"table\"] are absent")]
fn outside_refuses_a_text_that_stands_in_the_table_alone() {
    let page = TABLE.replace("the table.", "it.").replace("gone", "table");
    outside(&over(
        &tabled(r#""field": "Deviation", "in": ["table"]"#),
        &page,
    ));
}

#[test]
#[should_panic(expected = "what row 4 shows")]
fn shown_refuses_a_row_that_shows_another_text() {
    shown(&over(
        &tabled(r#""rows": [{"row": 4, "shown": "here", "act": null}]"#),
        TABLE,
    ));
}

#[test]
#[should_panic(expected = "[\"lost\"] stand outside the first \"lost,\"")]
fn without_refuses_a_second_place_of_the_text_taken_out() {
    without(&over(WITHOUT, "a lost, b lost,"));
}

#[test]
#[should_panic(expected = "rows [\"3\"] show a word")]
fn unworded_refuses_a_row_that_shows_the_word() {
    unworded(&over(&tabled(r#""words": "\\bunread\\b""#), TABLE));
}
