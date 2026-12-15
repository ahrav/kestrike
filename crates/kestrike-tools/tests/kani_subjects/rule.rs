//! The module checks the subject list and parses Git's index listing from values the caller
//! hands in.
//!
//! [`faults`] returns one sentence for invalid JSON or an invalid shape. Otherwise it first
//! reports harness files missing as keys. It then visits members and keys in document order and,
//! for each key, reports a non-harness key, then each untracked row path, then a row containing
//! its own key. Finally, it reports when the input text differs from [`written`] applied to the
//! parsed value in its form: keys in [`order_key`] order, each row's paths once in code point
//! order, and `by_hand` only where it holds a row. [`faults`] compares harness and tracked file
//! names containing no `/` as `./<name>`.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use kestrike_tools::classes::{compiled, compiled_bytes};
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::text::Text;

pub const NO_JSON: &str = "the subject list is no JSON";
pub const SHAPE: &str = "the subject list is no object of `harnesses` and an optional `by_hand` \
                         mapping files to lists of files";
pub const FORM: &str = "the subject list is not its own value written in the form";
pub const STRAY: &str = "the index listing holds an entry of another form";

/// Three parts keep the attribute's path off every line of this file, which the census reads.
pub const PROOF: &str = concat!("kani", "::", "proof");

/// The group around `::` matches the same texts as a bare `::` and keeps this source line outside
/// both census patterns.
pub static HARNESS: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(r"#\[(cfg_attr\(kani, *)?kani(::)proof"));

static NAMED: LazyLock<regex::Regex> =
    LazyLock::new(|| compiled(concat!("kani[ \t]*", "::", "[ \t]*proof")));

/// `(?-u)` makes `\d` match `0` to `9` alone and lets a name take any byte but NUL.
static ENTRY: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    compiled_bytes(concat!(
        r"(?-u)(\d+) [0-9a-f]+ (\d)\t([^\x00]+)\x00  ctime: \d+:\d+\n  mtime: \d+:\d+\n",
        r"  dev: \d+\tino: \d+\n  uid: \d+\tgid: \d+\n  size: \d+\tflags: ([0-9a-f]+)\n",
    ))
});

enum Piece<'a> {
    Words(&'a str),
    Name(&'a Text),
}

fn sentence(pieces: &[Piece<'_>]) -> Text {
    let mut said = Text::new();
    for piece in pieces {
        match piece {
            Piece::Words(words) => said.push_str(words),
            Piece::Name(name) => said.push_text(name),
        }
    }
    said
}

/// A key and its row's paths in text order, repeats included.
type Row<'a> = (&'a Text, Vec<&'a Text>);

/// `tables` returns `None` unless `value` is an object holding `harnesses` and at most `by_hand`
/// beside it, each an object whose every value is a list of strings.
fn tables(value: &Value) -> Option<Vec<(&Text, Vec<Row<'_>>)>> {
    let Value::Object(list) = value else {
        return None;
    };
    list.get("harnesses")?;
    list.iter().map(table_member).collect()
}

fn table_member((name, table): &(Text, Value)) -> Option<(&Text, Vec<Row<'_>>)> {
    let Value::Object(table) = table else {
        return None;
    };
    if *name != "harnesses" && *name != "by_hand" {
        return None;
    }
    Some((
        name,
        table.iter().map(table_row).collect::<Option<Vec<_>>>()?,
    ))
}

fn table_row((key, row): &(Text, Value)) -> Option<Row<'_>> {
    let Value::Array(row) = row else {
        return None;
    };
    let paths = row.iter().map(|path| match path {
        Value::String(path) => Some(path),
        _ => None,
    });
    Some((key, paths.collect::<Option<Vec<_>>>()?))
}

fn placed(path: &Text) -> Text {
    if path.contains(&Text::from("/")) {
        return path.clone();
    }
    let mut placed = Text::from("./");
    placed.push_text(path);
    placed
}

fn order_key(key: &Text) -> Vec<u32> {
    let codes: Vec<u32> = key.code_points().collect();
    match codes.strip_prefix(&[u32::from(b'.'), u32::from(b'/')]) {
        Some(rest) => rest.to_vec(),
        None => codes,
    }
}

/// `in_form` orders the keys by [`order_key`], keeping the text's order among keys that share it,
/// and writes each row's paths once in code point order.
fn in_form(rows: &[Row<'_>]) -> Value {
    let mut ordered: Vec<&Row<'_>> = rows.iter().collect();
    ordered.sort_by_cached_key(|(key, _)| order_key(key));
    let mut table = Object::new();
    for (key, paths) in ordered {
        let paths: BTreeSet<&Text> = paths.iter().copied().collect();
        let paths = paths.into_iter().map(|path| Value::String(path.clone()));
        table.insert((*key).clone(), Value::Array(paths.collect()));
    }
    Value::Object(table)
}

/// `written` formats `value` as JSON with one space of indentation per level, non-ASCII code
/// points as escapes, and appends one line feed.
pub fn written(value: &Value) -> String {
    json::indented_in_order_by(value, 1) + "\n"
}

/// `faults` returns `[NO_JSON]` for invalid JSON, `[SHAPE]` for an invalid list shape, and
/// otherwise a vector of all detected faults, empty when the list passes.
pub fn faults(text: &str, harness_files: &BTreeSet<Text>, tracked: &BTreeSet<Text>) -> Vec<Text> {
    use Piece::{Name, Words};
    let Ok(value) = json::parse(text) else {
        return vec![Text::from(NO_JSON)];
    };
    let Some(members) = tables(&value) else {
        return vec![Text::from(SHAPE)];
    };
    let names: BTreeSet<Text> = harness_files.iter().map(placed).collect();
    let files: BTreeSet<Text> = tracked.iter().map(placed).collect();
    let table = |wanted: &str| {
        let found = members.iter().find(|(member, _)| **member == wanted);
        found.map(|(_, rows)| rows.as_slice())
    };
    let harnesses = table("harnesses").expect("`tables` admits no list without `harnesses`");
    let keys: BTreeSet<&Text> = harnesses.iter().map(|(key, _)| *key).collect();
    let mut found: Vec<Text> = names
        .iter()
        .filter(|name| !keys.contains(name))
        .map(|name| {
            sentence(&[
                Words("the harness file "),
                Name(name),
                Words(" is no key of the list"),
            ])
        })
        .collect();
    for (member, rows) in &members {
        for (key, paths) in rows {
            if !names.contains(*key) {
                found.push(sentence(&[
                    Words("the "),
                    Name(member),
                    Words(" key "),
                    Name(key),
                    Words(" is no harness file"),
                ]));
            }
            for path in paths.iter().filter(|path| !files.contains(**path)) {
                found.push(sentence(&[
                    Words("the "),
                    Name(member),
                    Words(" row of "),
                    Name(key),
                    Words(" names "),
                    Name(path),
                    Words(", no tracked file"),
                ]));
            }
            if paths.contains(key) {
                found.push(sentence(&[
                    Words("the "),
                    Name(member),
                    Words(" row of "),
                    Name(key),
                    Words(" holds its own key"),
                ]));
            }
        }
    }
    let mut form = Object::new();
    form.insert("harnesses", in_form(harnesses));
    if let Some(hand) = table("by_hand").filter(|rows| !rows.is_empty()) {
        form.insert("by_hand", in_form(hand));
    }
    if text != written(&Value::Object(form)) {
        found.push(Text::from(FORM));
    }
    found
}

/// How the census classifies a tracked `.rs` file's text.
#[derive(Debug, PartialEq, Eq)]
pub enum Reading {
    /// [`HARNESS`] matches the text, so the file is a harness file.
    Harness,
    /// [`NAMED`] matches the text and [`HARNESS`] does not, so the census refuses the file.
    Unread,
    /// Neither pattern matches the text.
    Plain,
}

/// Both patterns hold the literal `kani`, so a text without it reads as [`Reading::Plain`] before
/// either pattern runs.
pub fn reading(text: &str) -> Reading {
    if !text.contains("kani") {
        Reading::Plain
    } else if HARNESS.is_match(text) {
        Reading::Harness
    } else if NAMED.is_match(text) {
        Reading::Unread
    } else {
        Reading::Plain
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Entry {
    pub mode: Vec<u8>,
    /// The stage as the listing's one ASCII digit.
    pub stage: u8,
    pub name: Vec<u8>,
    /// Bit 29 of the record's flags, which `git add -N` sets on the entry it leaves.
    pub intent_to_add: bool,
}

/// `entries` reads `listing` as records of [`ENTRY`] that cover it from its first byte to its last.
///
/// # Errors
///
/// `entries` returns [`STRAY`] where a byte of `listing` stands outside every record.
pub fn entries(listing: &[u8]) -> Result<Vec<Entry>, &'static str> {
    let mut covered = 0;
    let mut found = Vec::new();
    for record in ENTRY.captures_iter(listing) {
        let (whole, [mode, stage, name, flags]) = record.extract();
        covered += whole.len();
        let nibble = flags
            .len()
            .checked_sub(8)
            .and_then(|at| char::from(flags[at]).to_digit(16));
        found.push(Entry {
            mode: mode.to_vec(),
            stage: stage[0],
            name: name.to_vec(),
            intent_to_add: nibble.is_some_and(|value| value & 0b10 != 0),
        });
    }
    if covered == listing.len() {
        Ok(found)
    } else {
        Err(STRAY)
    }
}

/// `RECORDED` stores the head under `recorded`. Each `rows` entry holds a name and either one
/// Python check call's arguments and returned sentences, with the file's bytes where the text was
/// read back from a file, or bytes and the list reader's refusal of them.
static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("faults_recorded.json")).expect("the recorded document is JSON")
});

pub fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        other => panic!("an object, not {other:?}"),
    }
}

pub fn string<'a>(value: &'a Value, key: &str) -> &'a Text {
    match member(value, key) {
        Some(Value::String(text)) => text,
        other => panic!("{key} is a string, not {other:?}"),
    }
}

pub fn strings(value: &Value, key: &str) -> Vec<Text> {
    match member(value, key) {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => panic!("{key} holds strings, not {other:?}"),
            })
            .collect(),
        other => panic!("{key} is a list, not {other:?}"),
    }
}

pub fn head() -> &'static Value {
    member(&RECORDED, "recorded").expect("the document has a head")
}

pub fn rows() -> &'static [Value] {
    match member(&RECORDED, "rows") {
        Some(Value::Array(rows)) => rows,
        other => panic!("rows is a list, not {other:?}"),
    }
}

/// `utf8` panics if `text` holds a lone surrogate.
pub fn utf8(text: &Text) -> &str {
    text.to_str().expect("a recorded text is UTF-8")
}

fn nested(depth: usize) -> String {
    "[".repeat(depth) + &"]".repeat(depth)
}

/// At the recorded nesting edge, the recorder's interpreter refuses the text as no JSON, and
/// [`json::parse`] reads it up to [`json::MAX_DEPTH`], so [`faults`] gives the shape's sentence.
const BAND: &str = "nesting at the band's lower edge";

/// The repeated `harnesses` member's first value nests at the recorded edge, which the recorder's
/// interpreter refuses as no JSON; [`json::parse`] keeps the last value, `{}`, so [`faults`]
/// judges that value and gives the form's sentence.
const HIDDEN: &str = "nesting at the band's lower edge under a repeated member";

/// For text rows other than [`BAND`] and [`HIDDEN`], the test requires [`faults`] to return the recorded
/// sentences, whole and in order, and counts 39 rows of planted lists.
#[test]
fn each_departure_of_the_subject_list_from_its_form_or_the_tree_is_a_fault() {
    let base = string(&rows()[0], "text");
    assert_eq!(rows().len(), 61);
    let names: BTreeSet<&Text> = rows().iter().map(|row| string(row, "name")).collect();
    assert_eq!(names.len(), rows().len(), "each row has a name of its own");
    for nesting in [BAND, HIDDEN, "nesting one level below the band"] {
        assert!(names.contains(&Text::from(nesting)), "{nesting:?}");
    }
    let edge = match member(head(), "nesting_edge") {
        Some(Value::Integer(edge)) => edge.to_string(),
        other => panic!("nesting_edge is an integer, not {other:?}"),
    };
    let edge: usize = edge.parse().expect("a depth");
    assert!((1..=json::MAX_DEPTH).contains(&edge), "{edge}");
    let mut planted = 0;
    for row in rows().iter().filter(|row| member(row, "bytes").is_none()) {
        let name = string(row, "name");
        let text = utf8(string(row, "text"));
        let harness: BTreeSet<Text> = strings(row, "harness_files").into_iter().collect();
        let tracked: BTreeSet<Text> = strings(row, "tracked").into_iter().collect();
        let mut expected = strings(row, "faults");
        if *name == BAND {
            assert_eq!(expected, [NO_JSON], "{name:?}");
            expected = vec![Text::from(SHAPE)];
            assert_eq!(text, nested(edge), "{name:?}");
        }
        if *name == "nesting one level below the band" {
            assert_eq!(text, nested(edge - 1), "{name:?}");
        }
        if *name == HIDDEN {
            assert_eq!(expected, [NO_JSON], "{name:?}");
            expected = vec![Text::from(FORM)];
            let hidden = format!(r#"{{"harnesses": {}, "harnesses": {{}}}}"#, nested(edge));
            assert_eq!(text, hidden, "{name:?}");
        }
        assert_eq!(faults(text, &harness, &tracked), expected, "{name:?}");
        let words = name.to_str().expect("a row's name is UTF-8");
        if !["beyond ", "nesting ", "the base list", "an empty list"]
            .iter()
            .any(|prefix| words.starts_with(prefix))
        {
            assert_ne!(string(row, "text"), base, "{name:?} plants nothing");
            planted += 1;
        }
    }
    assert_eq!(planted, 39);
    let none = BTreeSet::new();
    assert_eq!(faults(&nested(json::MAX_DEPTH), &none, &none), [SHAPE]);
    assert_eq!(
        faults(&nested(json::MAX_DEPTH + 1), &none, &none),
        [NO_JSON]
    );
}

#[test]
fn the_faults_follow_the_text_s_order_of_members_keys_and_paths() {
    let text =
        r#"{"by_hand": {"./b.rs": ["x"]}, "harnesses": {"./z.rs": ["q", "p"], "./a.rs": []}}"#;
    let harness: BTreeSet<Text> = ["y.rs", "c.rs"].into_iter().map(Text::from).collect();
    let expected = [
        "the harness file ./c.rs is no key of the list",
        "the harness file ./y.rs is no key of the list",
        "the by_hand key ./b.rs is no harness file",
        "the by_hand row of ./b.rs names x, no tracked file",
        "the harnesses key ./z.rs is no harness file",
        "the harnesses row of ./z.rs names q, no tracked file",
        "the harnesses row of ./z.rs names p, no tracked file",
        "the harnesses key ./a.rs is no harness file",
        FORM,
    ];
    assert_eq!(faults(text, &harness, &BTreeSet::new()), expected);
}

#[test]
fn a_text_reads_as_a_harness_a_refused_name_or_plain() {
    for (text, read) in [
        (format!("#[{PROOF}]\n"), Reading::Harness),
        (format!("#[cfg_attr(kani,  {PROOF})]\n"), Reading::Harness),
        (format!("// {PROOF}\n"), Reading::Unread),
        (format!("#[cfg_attr(kani,\t{PROOF})]\n"), Reading::Unread),
        (format!("kani\n{}proof\n", "::"), Reading::Plain),
        ("fn proof() {}\n".to_owned(), Reading::Plain),
    ] {
        assert_eq!(reading(&text), read, "{text:?}");
    }
}

fn record(mode: &str, stage: &str, name: &str, flags: &str) -> Vec<u8> {
    format!(
        "{mode} 0a {stage}\t{name}\0  ctime: 0:0\n  mtime: 0:0\n  dev: 0\tino: 0\n  uid: 0\tgid: 0\n  \
         size: 0\tflags: {flags}\n"
    )
    .into_bytes()
}

/// Bit 29 is the second bit of the eighth hexadecimal digit from the right, so a field of fewer
/// digits never sets it and other bits of that digit leave it clear.
#[test]
fn the_index_listing_reads_each_record_and_its_intent_to_add_bit() {
    for (flags, intent_to_add) in [
        ("3000", false),
        ("10000000", false),
        ("40004000", false),
        ("c0004000", false),
        ("20004000", true),
        ("60004000", true),
        ("a0004000", true),
        ("120004000", true),
    ] {
        let found = entries(&record("100755", "2", "d/x.rs", flags));
        let expected = Entry {
            mode: b"100755".to_vec(),
            stage: b'2',
            name: b"d/x.rs".to_vec(),
            intent_to_add,
        };
        assert_eq!(found, Ok(vec![expected]), "{flags}");
    }
    assert_eq!(entries(b""), Ok(Vec::new()));
    let one = record("100644", "0", "a", "0");
    let two = [&one[..], &one[..]].concat();
    assert_eq!(entries(&two).map(|found| found.len()), Ok(2));
    let stray = [&one[..], b"stray\n", &one[..]].concat();
    assert_eq!(entries(&stray), Err(STRAY));
}
