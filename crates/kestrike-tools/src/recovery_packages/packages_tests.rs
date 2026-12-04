use std::sync::LazyLock;

use super::{KINDS, MAX_REPEATS, check, credit, declares, gaps, string};
use crate::classes;
use crate::hardware_lane::MANIFEST;
use crate::heap::asked;
use crate::hit_gate::run_support::{as_object as members, as_object_mut as object_of, at_mut};
use crate::hit_gate::statistics::tests::member;
use crate::hit_gate::test_support::document;
use crate::json::{self, Object, Value};
use crate::python;
use crate::recovery_packages::filled::{CUSTODY, filled, open_filled};
use crate::recovery_packages::test_support::lines;
use crate::recovery_packages::{Injection, Kind, Refusal, measure, verdicts};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("packages_recorded.json")).expect("the recorded file is JSON")
});

const RECORD_AGAIN: &str = "the rows stand on their Rust cases: the library's lead sets `manifest_read` and \
                            each row the change alters from the tool's own output on the committed files, \
                            shown equal in that pull request";

const CONDITIONS: [(u64, &str); 23] = [
    (187, r"\Atop-level keys\z"),
    (189, r"\Ainterface keys\z"),
    (191, r"\Arepeats is a count from 1 to 64 or null\z"),
    (192, r"\Arun identity\z"),
    (193, r"\Areadiness and restoration\z"),
    (194, r"\Astop roster\z"),
    (
        196,
        r"\Awitness names \['retained', 'residual', 'persisted'\]\z",
    ),
    (
        198,
        r"\Alegs is null or the qualified authority and coverage words, neither the fixture authority nor the harness-built coverage\z",
    ),
    (
        203,
        r"\Athe credit interface is null: this judge binds no native class and credit interface\z",
    ),
    (204, r"\Aowner\z"),
    (205, r"\Aexcluded packages name their owners\z"),
    (207, r"\Apackages\z"),
    (211, r"\Apackage \S+ keys\z"),
    (212, r"\Apackage \S+ profile, role and case\z"),
    (217, r"\Apackage \S+ is also excluded\z"),
    (218, r"\Apackage \S+ injection .+\z"),
    (
        221,
        r"\Apackage \S+ labels its \S+ injection .+, not '[a-z-]+'\z",
    ),
    (
        223,
        r"\Apackage \S+ recovers by .+: a reset or kill recovers warm as same-host-restart, and cold replacement is the actual-volume-loss control\z",
    ),
    (
        227,
        r"\Apackage \S+ names no one-role, one-case profile running .+\z",
    ),
    (
        230,
        r"\Apackage \S+'s case declares no witness for one of its lines\z",
    ),
    (232, r"\Apackage \S+ persistence and proxy\z"),
    (
        234,
        r"\Apackage \S+ authority is null or an approver of its own injection\z",
    ),
    (237, r"\Apackage \S+ unrun legs\z"),
];

/// The lines at which `check` returns a fault for a member of another shape, each with the pattern of
/// the library's fault sentences there.
const FAULTS: [(u64, &str); 9] = [
    (186, r"\Athe manifest is no object: \S+\z"),
    (208, r"\Athe manifest\.(platforms|profiles) is missing\z"),
    (
        209,
        r"\Athe manifest\.platforms( is no object: \S+|\.[^.]+ is no object: \S+|\.[^.]+\.supported is missing)\z",
    ),
    (214, r"\Athe manifest\.profiles is no object: \S+\z"),
    (
        215,
        r"\Athe manifest\.profiles\.[^.]+(\.platforms)? is no object: \S+\z",
    ),
    (
        225,
        r"\Athe manifest\.profiles\.[^.]+\.roles is no object: \S+\z",
    ),
    (
        226,
        r"\Athe manifest\.profiles\.[^.]+\.roles\.[^.]+( is no object: \S+|\.cases cannot be iterated: .+|\.cases\[\d+\]( is no object: \S+|\.id is missing|\.id is no key: \S+))\z",
    ),
    (
        229,
        r"\Athe manifest\.profiles\.[^.]+\.roles\.[^.]+\.cases\[\d+\]\.witnesses is missing\z",
    ),
    (
        230,
        r"\Athe manifest\.profiles\.[^.]+\.roles\.[^.]+\.cases\[\d+\]\.witnesses( cannot be iterated: .+|\[\d+\] is no text: .+)\z",
    ),
];

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn texts(value: &Value) -> Vec<Text> {
    items(value).iter().map(|item| text(item).clone()).collect()
}

fn index(value: &Value) -> usize {
    match value {
        Value::Integer(index) => index.to_string().parse().expect("an index"),
        other => panic!("an index, not {other:?}"),
    }
}

fn all_rows() -> &'static [Value] {
    items(member(&RECORDED, "rows"))
}

fn name(row: &Value) -> &Text {
    text(member(row, "name"))
}

fn field<'a>(row: &'a Value, key: &str) -> Option<&'a Value> {
    match row {
        Value::Object(row) => row.get(key),
        other => panic!("a row is an object, not {other:?}"),
    }
}

fn named_row(named: &str) -> &'static Value {
    all_rows()
        .iter()
        .find(|row| *name(row) == named)
        .unwrap_or_else(|| panic!("the row {named:?} is recorded"))
}

fn function(row: &Value) -> &str {
    text(member(row, "function"))
        .to_str()
        .expect("a function name")
}

fn list_of(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn step<'a>(value: &'a mut Value, key: &Value) -> &'a mut Value {
    match key {
        Value::String(key) => {
            let key = key.to_str().expect("a path key is UTF-8");
            object_of(value)
                .get_mut(key)
                .unwrap_or_else(|| panic!("the path holds {key}"))
        }
        index_ => &mut list_of(value)[index(index_)],
    }
}

/// `edited` applies the row's edits in order: `set` a member or element, `delete` one, `remove` the
/// first equal element of a list, `append` a value to a list, or `duplicate` an element of a list at its
/// end. An empty path names the whole document.
fn edited(mut document: Value, edits: &[Value]) -> Value {
    for edit in edits {
        let edit = items(edit);
        let (op, path) = (text(&edit[0]), items(&edit[1]));
        let Some((last, parents)) = path.split_last() else {
            assert!(*op == "set", "an edit of the whole document sets it");
            document = edit[2].clone();
            continue;
        };
        let mut parent = &mut document;
        for key in parents {
            parent = step(parent, key);
        }
        match op.to_str().expect("an edit names its operation") {
            "set" => match last {
                Value::String(key) => object_of(parent).insert(key.clone(), edit[2].clone()),
                at => list_of(parent)[index(at)] = edit[2].clone(),
            },
            "delete" => match last {
                Value::String(key) => {
                    let key = key.to_str().expect("a path key is UTF-8");
                    object_of(parent)
                        .remove(key)
                        .expect("a deleted member stands");
                }
                at => {
                    list_of(parent).remove(index(at));
                }
            },
            "remove" => {
                let list = list_of(step(parent, last));
                let at = list
                    .iter()
                    .position(|item| python::equal(item, &edit[2]))
                    .expect("a removed element stands");
                list.remove(at);
            }
            "append" => list_of(step(parent, last)).push(edit[2].clone()),
            "duplicate" => {
                let list = list_of(step(parent, last));
                let copy = list[index(&edit[2])].clone();
                list.push(copy);
            }
            other => panic!("{other} names no edit"),
        }
    }
    document
}

fn manifest(row: &Value) -> Value {
    let base = match text(member(row, "base")).to_str() {
        Some("committed") => document(),
        Some("filled") => filled(),
        other => panic!("{other:?} names no base"),
    };
    edited(base, items(member(row, "edits")))
}

/// What the script gave on the row: a value, a refusal's sentence, or the name of the class it raised.
enum Recorded<'a> {
    Value(&'a Value),
    Refusal(&'a Text),
    Raised(&'a Text),
}

fn recorded(row: &Value) -> Recorded<'_> {
    let Value::Object(expected) = member(row, "expected") else {
        panic!("{:?} records an object", name(row));
    };
    match (
        expected.get("value"),
        expected.get("refusal"),
        expected.get("raised"),
    ) {
        (Some(value), None, None) => Recorded::Value(value),
        (None, Some(sentence), None) => Recorded::Refusal(text(sentence)),
        (None, None, Some(class)) => Recorded::Raised(text(class)),
        _ => panic!("{:?} records one outcome", name(row)),
    }
}

/// `run` gives the library's outcome on a row of `check` or `gaps`.
fn run(row: &Value) -> Result<Vec<Text>, Refusal> {
    let document = manifest(row);
    match function(row) {
        "check" => check(&document),
        "gaps" => gaps(member(&document, "packages"), text(member(row, "package"))),
        other => panic!("{other} runs on no manifest"),
    }
}

fn listed(items_: Vec<Text>) -> Value {
    Value::Array(items_.into_iter().map(Value::String).collect())
}

/// `agrees` holds the library's outcome on `row` to the recorded one: the same list, a refusal of the
/// same sentence, or a fault where the script raised a class.
fn agrees(row: &Value, outcome: Result<Vec<Text>, Refusal>) {
    let named = name(row);
    match (recorded(row), outcome) {
        (Recorded::Value(value), Ok(found)) => assert_eq!(listed(found), *value, "{named:?}"),
        (Recorded::Refusal(sentence), Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{named:?}");
            assert_eq!(refusal.sentence(), sentence, "{named:?}");
        }
        (Recorded::Raised(class), Err(refusal)) => {
            assert_eq!(
                refusal.kind(),
                Kind::Fault,
                "{named:?} raised {class}: {refusal}"
            );
        }
        (_, outcome) => panic!("{named:?} gives {outcome:?}"),
    }
}

fn unassigned(row: &Value) -> bool {
    field(row, "stated").is_some()
}

fn passing() -> Object {
    let mut kinds = Object::new();
    for kind in KINDS {
        kinds.insert(kind, string("pass"));
    }
    kinds
}

const LABELS: [&str; 26] = [
    "a kill labeled power loss",
    "a kill labeled a reboot",
    "a controller reset labeled host loss",
    "a reset recovered by cold replacement",
    "a host-loss recovery",
    "an undeclared injection",
    "a case the profile does not run",
    "a profile the manifest lacks",
    "an unhashable profile",
    "an authority of another injection",
    "an authority that names no approver",
    "a package also excluded",
    "another run identity",
    "an empty stop roster",
    "a boolean repeat count",
    "a repeat count of zero",
    "a repeat count past 64",
    "a witness set without the residual line",
    "legs without coverage",
    "the fixture authority as a qualified leg",
    "harness coverage as a qualified leg",
    "a leg that is no word",
    "a list injection",
    "a credit interface the judge does not bind",
    "a package that is no object",
    "a package without its profile",
];

fn refused_as_recorded(named: &str) -> Refusal {
    let row = named_row(named);
    let refusal = check(&manifest(row)).expect_err(named);
    assert_eq!(refusal.kind(), Kind::Refused, "{named}");
    let Recorded::Refusal(sentence) = recorded(row) else {
        panic!("{named} is recorded as a refusal");
    };
    assert_eq!(refusal.sentence(), sentence, "{named}");
    refusal
}

#[test]
fn the_committed_packages_validate_and_list_what_keeps_them_uncredited() {
    let found = check(&document()).expect("the committed manifest passes");
    let listed_first = [
        "platform row x86_64-nitro-ebs is unsupported",
        "the package interface declares no repeat count",
        "package CR-1 declares no injection authority",
        "package PK-1 declares no injection authority",
        "package CR-1's profile cr1-controller-reset is pending on platform row x86_64-nitro-ebs",
        "package PK-1's profile pk1-process-kill is pending on platform row x86_64-nitro-ebs",
    ];
    let each = listed_first
        .into_iter()
        .map(Text::from)
        .chain(open_filled("CR-1"))
        .chain(open_filled("PK-1"));
    for item in each {
        assert!(found.contains(&item), "{item:?}");
    }
    let starts = |prefix: &str| {
        let prefix = Text::from(prefix);
        found.iter().any(|item| item.starts_with(&prefix))
    };
    assert!(starts(
        "the package interface declares no qualified authority and coverage legs"
    ));
    assert!(starts("package PK-1 leg reboot is unrun"));
    let unrun = Text::from("unrun");
    let mut once = Vec::new();
    for item in open_filled("CR-1").into_iter().chain(open_filled("PK-1")) {
        if !once.contains(&item) {
            once.push(item);
        }
    }
    let filled_items: Vec<Text> = check(&filled())
        .expect("the filled manifest passes")
        .into_iter()
        .filter(|item| !item.contains(&unrun))
        .collect();
    assert_eq!(filled_items, once);
}

#[test]
fn a_label_or_recovery_class_off_its_injection_is_refused() {
    for named in LABELS {
        refused_as_recorded(named);
    }
    assert_eq!(MAX_REPEATS, 64);
    for named in ["a repeat count of 1", "a repeat count of 64"] {
        let row = named_row(named);
        agrees(row, check(&manifest(row)));
    }
    let refusal = refused_as_recorded("a case without its residual witness");
    assert!(
        refusal
            .sentence()
            .contains(&Text::from("declares no witness")),
        "{refusal}"
    );
}

#[test]
fn credit_needs_every_kind_passing_with_no_open_item_or_reason() {
    let kinds = passing();
    assert!(credit(&[], &[], &kinds));
    assert!(!credit(&[Text::from("an open item")], &[], &kinds));
    assert!(!credit(&[], &[Text::from("a reason")], &kinds));
    assert!(!credit(&[], &[], &Object::new()));
    for kind in KINDS {
        for verdict in ["inconclusive", "fail Rule"] {
            let mut short = kinds.clone();
            short.insert(kind, string(verdict));
            assert!(!credit(&[], &[], &short), "{kind} {verdict}");
        }
    }
}

#[test]
fn new_each_row_of_check_and_gaps_gives_the_recorded_outcome() {
    let mut counts = [0_usize; 2];
    for row in all_rows() {
        let at = match function(row) {
            "check" => 0,
            "gaps" => 1,
            _ => continue,
        };
        if !unassigned(row) {
            agrees(row, run(row));
            counts[at] += 1;
        }
    }
    assert_eq!(counts, [190, 27]);
}

#[test]
fn new_each_row_of_credit_gives_the_recorded_verdict() {
    let mut count = 0;
    for row in all_rows().iter().filter(|row| function(row) == "credit") {
        let Value::Object(kinds) = member(row, "kinds") else {
            panic!("{:?} holds its kinds as an object", name(row));
        };
        let found = credit(
            &texts(member(row, "open")),
            &texts(member(row, "reasons")),
            kinds,
        );
        let Recorded::Value(Value::Bool(wanted)) = recorded(row) else {
            panic!("{:?} records a boolean", name(row));
        };
        assert_eq!(found, *wanted, "{:?}", name(row));
        count += 1;
    }
    assert_eq!(count, 26);
}

/// A row marked `stated` holds a text with U+0378, which the script's `repr` escapes as `\u0378` and
/// the library writes as the code point itself; the outcomes agree once the escape is read as the code
/// point.
#[test]
fn new_an_unassigned_code_point_is_written_as_it_is() {
    let (escape, point) = (Text::from(r"\u0378"), Text::from("\u{378}"));
    let mut count = 0;
    for row in all_rows().iter().filter(|row| unassigned(row)) {
        let named = name(row);
        match (recorded(row), run(row)) {
            (Recorded::Refusal(sentence), Err(refusal)) => {
                assert_eq!(refusal.kind(), Kind::Refused, "{named:?}");
                assert!(sentence.contains(&escape), "{named:?}");
                assert_ne!(refusal.sentence(), sentence, "{named:?}");
                assert_eq!(
                    *refusal.sentence(),
                    sentence.replace(&escape, &point),
                    "{named:?}"
                );
            }
            (Recorded::Value(value), Ok(found)) => {
                let wanted: Vec<Text> = texts(value)
                    .iter()
                    .map(|item| item.replace(&escape, &point))
                    .collect();
                assert_ne!(listed(found.clone()), *value, "{named:?}");
                assert_eq!(found, wanted, "{named:?}");
            }
            (_, outcome) => panic!("{named:?} gives {outcome:?}"),
        }
        count += 1;
    }
    assert_eq!(count, 6);
}

/// `one_edit_apart` is true where `row` and `control` share their base and differ in one input: one
/// edit replaced, one edit appended to `row`, or a different `package` field with identical edits.
fn one_edit_apart(row: &Value, control: &Value) -> bool {
    let (edits, base) = (items(member(row, "edits")), items(member(control, "edits")));
    let differing = edits.iter().zip(base).filter(|(a, b)| a != b).count();
    let renamed = field(row, "package") != field(control, "package");
    member(row, "base") == member(control, "base")
        && match edits.len().checked_sub(base.len()) {
            Some(0) => differing == usize::from(!renamed),
            Some(1) => differing == 0 && !renamed,
            _ => false,
        }
}

#[test]
fn new_each_row_that_fires_a_condition_differs_from_a_taken_control_in_one_edit() {
    let mut count = 0;
    for row in all_rows() {
        let Some(control) = field(row, "control") else {
            continue;
        };
        let control = named_row(text(control).to_str().expect("a row name"));
        let named = name(row);
        assert!(
            matches!(recorded(control), Recorded::Value(_)),
            "the control of {named:?} is taken"
        );
        assert!(
            !matches!(recorded(row), Recorded::Value(_)),
            "{named:?} refuses or faults"
        );
        assert!(one_edit_apart(row, control), "{named:?}");
        count += 1;
    }
    assert_eq!(count, 139);
}

fn condition(row: &Value) -> Option<u64> {
    field(row, "condition").map(|line| index(line) as u64)
}

#[test]
fn new_each_condition_and_each_fault_of_check_fires_alone_in_a_row() {
    let prefix = Text::from("malformed packages: ");
    let patterns: Vec<(u64, regex::Regex)> = CONDITIONS
        .iter()
        .map(|(line, pattern)| (*line, classes::compiled(pattern)))
        .collect();
    let faults: Vec<(u64, regex::Regex)> = FAULTS
        .iter()
        .map(|(line, pattern)| (*line, classes::compiled(pattern)))
        .collect();
    for row in all_rows().iter().filter(|row| function(row) == "check") {
        let (Some(line), named) = (condition(row), name(row)) else {
            continue;
        };
        match recorded(row) {
            Recorded::Refusal(sentence) => {
                let (_, pattern) = patterns
                    .iter()
                    .find(|(at, _)| *at == line)
                    .unwrap_or_else(|| panic!("{named:?} names the condition line {line}"));
                let message = sentence.to_str().and_then(|sentence| {
                    sentence.strip_prefix(prefix.to_str().expect("the prefix is UTF-8"))
                });
                assert!(
                    message.is_some_and(|message| pattern.is_match(message)),
                    "{named:?}: {sentence:?} is the message of line {line}"
                );
            }
            Recorded::Raised(_) => {
                let (_, pattern) = faults
                    .iter()
                    .find(|(at, _)| *at == line)
                    .unwrap_or_else(|| panic!("{named:?} names the fault line {line}"));
                let refusal = run(row).expect_err("a row the script raised on");
                assert_eq!(refusal.kind(), Kind::Fault, "{named:?}");
                let sentence = refusal
                    .sentence()
                    .to_str()
                    .expect("a fault's sentence is UTF-8");
                assert!(
                    pattern.is_match(sentence),
                    "{named:?}: {sentence:?} is a fault of line {line}"
                );
            }
            Recorded::Value(_) => panic!("{named:?} names a condition and is taken"),
        }
    }
    let alone = |line: u64, refused: bool| {
        all_rows().iter().any(|row| {
            function(row) == "check"
                && condition(row) == Some(line)
                && field(row, "control").is_some()
                && match recorded(row) {
                    Recorded::Refusal(_) => refused,
                    Recorded::Raised(_) => !refused,
                    Recorded::Value(_) => false,
                }
        })
    };
    for (line, _) in CONDITIONS {
        assert!(
            alone(line, true),
            "a row fires the condition of line {line} alone"
        );
    }
    for (line, _) in FAULTS {
        assert!(alone(line, false), "a row faults at line {line} alone");
    }
}

#[test]
fn new_of_two_defects_the_one_read_first_decides() {
    let mut count = 0;
    for row in all_rows() {
        let Some(first) = field(row, "first") else {
            continue;
        };
        let first = named_row(text(first).to_str().expect("a row name"));
        let named = name(row);
        assert_eq!(
            member(row, "expected"),
            member(first, "expected"),
            "{named:?}"
        );
        assert_eq!(condition(row), condition(first), "{named:?}");
        let second = field(row, "second").expect("a row of two defects names its second");
        let second = named_row(text(second).to_str().expect("a row name"));
        let joined: Vec<Value> = items(member(first, "edits"))
            .iter()
            .chain(items(member(second, "edits")))
            .cloned()
            .collect();
        assert_eq!(items(member(row, "edits")), joined, "{named:?}");
        assert!(
            !matches!(recorded(second), Recorded::Value(_)),
            "the second defect of {named:?} refuses or faults alone"
        );
        match (run(row), run(first), run(second)) {
            (Err(both), Err(alone), Err(other)) => {
                assert_eq!(both, alone, "{named:?}");
                assert_ne!(other, alone, "{named:?}");
            }
            (both, alone, other) => panic!("{named:?}: {both:?} beside {alone:?} and {other:?}"),
        }
        count += 1;
    }
    assert_eq!(count, 36);
}

#[test]
fn new_a_fault_names_the_path_of_the_member_it_read() {
    let path = "the manifest.profiles.cr1-controller-reset";
    let case = format!("{path}.roles.owner.cases[0]");
    for (named, sentence) in [
        (
            "a manifest that is no object",
            "the manifest is no object: list".to_owned(),
        ),
        ("no profiles", "the manifest.profiles is missing".to_owned()),
        (
            "no platforms",
            "the manifest.platforms is missing".to_owned(),
        ),
        (
            "two defects: no platforms, then no profiles",
            "the manifest.platforms is missing".to_owned(),
        ),
        (
            "a platform row without supported",
            "the manifest.platforms.x86_64-nitro-ebs.supported is missing".to_owned(),
        ),
        (
            "a truthy profile that is no object",
            format!("{path} is no object: str"),
        ),
        (
            "a profile whose platforms are null",
            format!("{path}.platforms is no object: None"),
        ),
        (
            "cases that are a number",
            format!("{path}.roles.owner.cases cannot be iterated: 5"),
        ),
        (
            "cases as a text",
            format!("{path}.roles.owner.cases[0] is no object: str"),
        ),
        (
            "cases as an object",
            format!("{path}.roles.owner.cases[0] is no object: str"),
        ),
        (
            "a case id that is an array",
            format!("{case}.id is no key: list"),
        ),
        (
            "a case without its witnesses",
            format!("{case}.witnesses is missing"),
        ),
        (
            "witnesses that are a number",
            format!("{case}.witnesses cannot be iterated: 5"),
        ),
        (
            "a non-text witness the retained scan reaches",
            format!("{case}.witnesses[3] is no text: 5"),
        ),
        (
            "a non-text witness the residual scan reaches",
            format!("{case}.witnesses[3] is no text: 5"),
        ),
        (
            "gaps: a package the object lacks",
            "the manifest.packages.packages.XX-1 is missing".to_owned(),
        ),
        (
            "gaps: no package list",
            "the manifest.packages.packages is missing".to_owned(),
        ),
        (
            "gaps: no interface",
            "the manifest.packages.interface is missing".to_owned(),
        ),
    ] {
        let refusal = run(named_row(named)).expect_err(named);
        assert_eq!(refusal.kind(), Kind::Fault, "{named}");
        assert_eq!(*refusal.sentence(), sentence.as_str(), "{named}");
    }
}

/// `named_profiles` returns the name of each profile that a package of the committed manifest runs.
fn named_profiles() -> Vec<Text> {
    let committed = document();
    let packages = members(member(member(&committed, "packages"), "packages"));
    let mut named: Vec<Text> = packages
        .iter()
        .map(|(_, package)| text(member(package, "profile")).clone())
        .collect();
    named.sort();
    named.dedup();
    named
}

/// `read_parts` returns the members of the manifest `document` that the recorded rows read: its
/// platforms, its packages and the profiles of [`named_profiles`].
fn read_parts(document: &Value) -> Value {
    let mut profiles = Object::new();
    for name in named_profiles() {
        let profile = members(member(document, "profiles")).get_text(&name);
        profiles.insert(
            name,
            profile.expect("the manifest holds the profile").clone(),
        );
    }
    let mut parts = Object::new();
    parts.insert("platforms", member(document, "platforms").clone());
    parts.insert("packages", member(document, "packages").clone());
    parts.insert("profiles", Value::Object(profiles));
    Value::Object(parts)
}

/// The digest covers the values the recorded rows read from the committed manifest, as JSON with
/// sorted keys. Changing a profile that no package names preserves the digest. Changing a covered
/// value requires a new recording. Each recorded outcome lists its open items in the corresponding
/// part's member order.
#[test]
fn new_the_recorded_file_names_the_manifest_it_was_recorded_over() {
    assert!(
        members(member(&document(), "profiles"))
            .get("absent")
            .is_none(),
        "the row of a profile the manifest lacks names the profile absent"
    );
    let recorded = member(&RECORDED, "recorded");
    let read = python::hexdigest(json::line_sorted(&read_parts(&document())).as_bytes());
    assert_eq!(
        *text(member(recorded, "manifest_read")),
        read.as_str(),
        "the platforms, the packages or a profile a package names changed in {MANIFEST}: \
         {RECORD_AGAIN}"
    );
    assert_eq!(text(member(recorded, "commit")).len(), 40);
    assert_eq!(*text(member(recorded, "python")), "3.9.25");
    let recorder = text(member(recorded, "recorder"));
    assert!(recorder.contains(&Text::from("packages_recorded.json")));
}

/// The rows of the base `filled` run on the test support's manifest, and the recorder ran them on the
/// self-test's. The recorded row holds the self-test's manifest in the parts the rows read; in every
/// other member the test support's manifest is the committed one.
#[test]
fn new_the_filled_manifest_is_the_self_tests_in_each_part_the_rows_read() {
    let row = named_row("filled: the parts of the self-test's filled manifest that the rows read");
    let Recorded::Value(parts) = recorded(row) else {
        panic!("the row records the parts");
    };
    let (filled, committed) = (filled(), document());
    assert_eq!(
        json::line_sorted(&read_parts(&filled)),
        json::line_sorted(parts)
    );
    assert_ne!(
        json::line_sorted(&read_parts(&committed)),
        json::line_sorted(parts)
    );
    assert_eq!(
        json::line(&unread(&filled)),
        json::line(&unread(&committed))
    );
}

fn unread(document: &Value) -> Value {
    let mut rest = document.clone();
    for key in ["platforms", "packages"] {
        *at_mut(&mut rest, key) = Value::Null;
    }
    let profiles = at_mut(&mut rest, "profiles");
    for name in named_profiles() {
        let name = name.to_str().expect("a profile's name is UTF-8");
        *at_mut(profiles, name) = Value::Null;
    }
    rest
}

#[test]
fn new_every_row_names_a_function_a_case_runs_and_no_name_twice() {
    let all = all_rows();
    let run_ = all
        .iter()
        .filter(|row| ["check", "gaps", "credit", "filled"].contains(&function(row)))
        .count();
    assert_eq!(run_, all.len());
    for (at, row) in all.iter().enumerate() {
        assert!(
            all[..at].iter().all(|earlier| name(earlier) != name(row)),
            "{:?} names one row",
            name(row)
        );
    }
}

#[test]
fn new_the_kinds_are_the_members_verdicts_gives_in_order() {
    let injection = Injection::ControllerDisable;
    let lines = lines(injection, "r1");
    let measured = measure(injection, &lines).expect("the example lines measure");
    let restoration = string("restored");
    let given = verdicts(injection, &lines, &measured, &restoration, &restoration);
    let names: Vec<Text> = given.iter().map(|(name, _)| name.clone()).collect();
    assert_eq!(names, KINDS.map(Text::from));
}

#[test]
fn new_every_list_of_gaps_ends_with_its_three_standing_items() {
    let native = Text::from("no native class and credit interface: ");
    let restoration = Text::from("binds no record of each repeat's restoration outcome");
    for row in all_rows().iter().filter(|row| function(row) == "gaps") {
        let Recorded::Value(value) = recorded(row) else {
            continue;
        };
        let found = texts(value);
        let named = name(row);
        let [.., restored, custody] = found.as_slice() else {
            panic!("{named:?} lists two items or more");
        };
        assert!(restored.contains(&restoration), "{named:?}");
        assert_eq!(*custody, CUSTODY, "{named:?}");
        let natives = found
            .iter()
            .filter(|item| item.starts_with(&native))
            .count();
        assert_eq!(natives, 1, "{named:?}");
    }
}

/// `written` is the path of an edit's member as a fault's sentence writes it: `the manifest`, then `.<key>`
/// for each key and `[<index>]` for each index.
fn written(path: &[Value]) -> String {
    let mut written = String::from("the manifest");
    for key in path {
        match key {
            Value::String(key) => written.push_str(&format!(".{key}")),
            at => written.push_str(&format!("[{}]", index(at))),
        }
    }
    written
}

#[test]
fn new_each_fault_names_the_member_its_last_edit_changed() {
    let mut count = 0;
    for row in all_rows() {
        let (Recorded::Raised(_), Some(_)) = (recorded(row), field(row, "control")) else {
            continue;
        };
        let named = name(row);
        let Some(edit) = items(member(row, "edits")).last() else {
            continue;
        };
        let path = written(items(&items(edit)[1]));
        let refusal = run(row).expect_err("a row the script raised on");
        let sentence = refusal
            .sentence()
            .to_str()
            .expect("a fault's sentence is UTF-8");
        assert!(
            sentence.starts_with(&format!("{path} "))
                || sentence.starts_with(&format!("{path}."))
                || sentence.starts_with(&format!("{path}[")),
            "{named:?}: {sentence} names {path}"
        );
        count += 1;
    }
    assert_eq!(count, 38);
}

#[test]
fn new_a_scan_of_witnesses_asks_no_memory_by_their_length() {
    const BOUND: usize = 4096;
    let long = Value::String(Text::from("x".repeat(1 << 16)));
    let mut keyed = Object::new();
    for at in 0..4096 {
        keyed.insert(format!("observe: key {at} ").as_str(), Value::Null);
    }
    let keyed = Value::Object(keyed);
    for (named, witnesses) in [("a long text", &long), ("an object of many keys", &keyed)] {
        let (declared, bytes) =
            asked(|| declares(witnesses, "the witnesses", Injection::ControllerDisable));
        assert_eq!(declared, Ok(false), "{named}");
        assert!(bytes < BOUND, "{named} asks {bytes} bytes");
        let (members, copied) = asked(|| python::iterated(witnesses).map(|members| members.len()));
        assert!(members.is_some_and(|members| members > 0), "{named}");
        assert!(
            copied >= BOUND,
            "{named}: a copy of its members asks {copied} bytes"
        );
    }
}
