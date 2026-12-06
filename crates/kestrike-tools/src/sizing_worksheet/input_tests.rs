use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{COUNTS, INPUT_KEYS, OPTIONAL, OPTIONAL_BY_KIND, UNITS, check_input};
use crate::hit_gate::Kind;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::replay::replay;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::{git, repository, sources, starts};
use crate::measurement_frame::{Sources, UNITS as FRAME_UNITS};
use crate::paths::tests::Scratch;
use crate::sizing_worksheet::{Constants, constant};
use crate::text::Text;

/// `checked` returns the document whose first member `recorded` names the commit of 40 hexadecimal
/// digits, the interpreter's release and the commands that recorded it, and an error otherwise.
fn checked(document: Value) -> Result<Object, String> {
    let Value::Object(document) = document else {
        return Err("the recorded document is no object".to_owned());
    };
    let recorded = match document.iter().next() {
        Some((first, Value::Object(recorded))) if *first == "recorded" => recorded.clone(),
        _ => Object::new(),
    };
    let commit = |value: &Value| {
        matches!(value, Value::String(commit) if commit.len() == 40
            && commit.to_str().is_some_and(|commit| commit.bytes().all(|byte| byte.is_ascii_hexdigit())))
    };
    let filled = |value: &Value| matches!(value, Value::String(text) if !text.is_empty());
    let commands = |value: &Value| matches!(value, Value::Array(commands) if !commands.is_empty() && commands.iter().all(filled));
    for (key, held) in [
        ("commit", recorded.get("commit").is_some_and(commit)),
        ("python", recorded.get("python").is_some_and(filled)),
        ("commands", recorded.get("commands").is_some_and(commands)),
    ] {
        if !held {
            return Err(format!(
                "the recorded document's first member names no {key}"
            ));
        }
    }
    Ok(document)
}

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("input_recorded.json"))
        .expect("the recorded document is JSON");
    checked(document).unwrap_or_else(|problem| panic!("{problem}"))
});

fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(DOCUMENT.get("rows").expect("the document holds its rows"))
        .iter()
        .map(members)
}

fn links() -> Vec<(&'static str, &'static str)> {
    items(DOCUMENT.get("links").expect("the document holds its links"))
        .iter()
        .map(|pair| match items(pair) {
            [link, target] => (word(link), word(target)),
            other => panic!("a link is a path and a target, not {other:?}"),
        })
        .collect()
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| word(row.get("name").expect("a row is named")) == name)
        .unwrap_or_else(|| panic!("the recorded rows hold {name}"))
}

/// `Call` holds the arguments after a row's edits. A row's `rename` overrides the input's `name`,
/// and a row without `counts` takes [`COUNTS`].
struct Call {
    name: Text,
    entry: Value,
    frame: Value,
    counts: Vec<String>,
}

fn call(row: &Object) -> Call {
    let input = members(
        members(
            DOCUMENT
                .get("inputs")
                .expect("the document holds its inputs"),
        )
        .get(word(row.get("input").expect("a row names its input")))
        .expect("the inputs hold the row's input"),
    );
    let name = row
        .get("rename")
        .unwrap_or_else(|| input.get("name").expect("an input is named"));
    let mut entry = input
        .get("entry")
        .expect("an input holds its entry")
        .clone();
    apply(
        &mut entry,
        row.get("entry").expect("a row holds its entry's edits"),
    );
    let mut frame = DOCUMENT
        .get("frame")
        .expect("the document holds the frame")
        .clone();
    if let Some(edits) = row.get("frame") {
        apply(&mut frame, edits);
    }
    let counts = match row.get("counts") {
        Some(counts) => items(counts)
            .iter()
            .map(|count| word(count).to_owned())
            .collect(),
        None => COUNTS.iter().map(|count| (*count).to_owned()).collect(),
    };
    Call {
        name: Text::from(word(name)),
        entry,
        frame,
        counts,
    }
}

/// `Planted` holds the recorded tree in a scratch repository and keeps the replaying lister's
/// stand-ins in a scratch directory of their own, with the recorded replies under `rust/`.
struct Planted {
    _tree: Scratch,
    _stand_ins: Scratch,
    root: PathBuf,
    cargo: PathBuf,
    log: PathBuf,
}

fn planted() -> Planted {
    let files: Vec<(&str, &[u8])> =
        items(DOCUMENT.get("files").expect("the document holds its files"))
            .iter()
            .map(|pair| match items(pair) {
                [path, text] => (word(path), word(text).as_bytes()),
                other => panic!("a file is a path and a text, not {other:?}"),
            })
            .collect();
    let links = links();
    let paths: Vec<&str> = files
        .iter()
        .map(|(path, _)| *path)
        .chain(links.iter().map(|(link, _)| *link))
        .collect();
    for (at, path) in paths.iter().enumerate() {
        assert!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|part| matches!(part, Component::Normal(name) if name != ".git")),
            "a planted path is relative and of plain names, not {path:?}"
        );
        let same = |held: &&str| Path::new(held) == Path::new(path);
        assert!(
            !paths[..at].iter().any(same),
            "a planted path stands once, not {path:?}"
        );
        assert!(
            !paths
                .iter()
                .any(|held| !same(held) && Path::new(path).starts_with(held)),
            "a planted path stands below no planted file or link, not {path:?}"
        );
    }
    let tree = repository("input", &files);
    let root = tree.0.clone();
    for (link, target) in links {
        symlink(target, root.join(link)).expect("the link is made");
    }
    git(&root, &["add", "--all"]);
    let stand_ins = Scratch::new("input-lister");
    let cargo = replay(&stand_ins.0);
    let replies = stand_ins.0.join("rust");
    for (member, suffix) in [("replies", ""), ("refused", ".refused")] {
        for (digest, reply) in members(
            DOCUMENT
                .get(member)
                .expect("the document holds its replies"),
        )
        .iter()
        {
            let digest = digest.to_string();
            assert!(
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|byte| b"0123456789abcdef".contains(&byte)),
                "a reply stands under a SHA-256 digest, not {digest:?}"
            );
            fs::write(replies.join(format!("{digest}{suffix}")), word(reply))
                .expect("the reply is written");
        }
    }
    Planted {
        _tree: tree,
        _stand_ins: stand_ins,
        root,
        cargo,
        log: replies.join("listed.log"),
    }
}

impl Planted {
    fn sources(&self) -> Sources {
        sources(&self.root).with_cargo(self.cargo.clone().into())
    }

    fn relink(&self, target: &str) {
        for (link, _) in links() {
            self.relink_to(link, target);
        }
    }

    fn relink_to(&self, link: &str, target: &str) {
        let path = self.root.join(link);
        let held = fs::symlink_metadata(&path).expect("the link stands");
        assert!(held.is_symlink(), "{link} is a link");
        fs::remove_file(&path).expect("the link is removed");
        symlink(target, &path).expect("the link is made");
    }
}

/// `answer` returns the library's answer to `call` in the form the recorder writes the script's:
/// `null` for a passed input, and an object naming a refusal's sentence or a fault's, with `root`
/// written as `<root>`.
fn answer(root: &Path, sources: &mut Sources, constants: &mut Constants, call: &Call) -> Value {
    let counts: Vec<&str> = call.counts.iter().map(String::as_str).collect();
    let refusal = match check_input(
        &call.name,
        &call.entry,
        &call.frame,
        sources,
        constants,
        &counts,
    ) {
        Ok(()) => return Value::Null,
        Err(refusal) => refusal,
    };
    let root = Text::from_os(root.as_os_str());
    let shown = Value::String(refusal.sentence().replace(&root, &Text::from("<root>")));
    let mut answer = Object::new();
    match refusal.kind() {
        Kind::Refused => answer.insert("refused", shown),
        Kind::Fault => answer.insert("fault", shown),
    }
    Value::Object(answer)
}

/// `structural` holds for a call whose entry is an object of the kind `structural`, the one kind
/// whose rule reads the tree.
fn structural(call: &Call) -> bool {
    matches!(&call.entry, Value::Object(entry)
        if entry.get("kind") == Some(&Value::String(Text::from("structural"))))
}

/// `expected` returns the recorded `script` answer unless the row supplies `library`. When
/// `library` is present, `expected` requires a non-empty text in `differs` and asserts that the
/// JSON dumps of `library` and `script` differ. A `script` that raised requires `library`, and that
/// `library` is an object whose one member `fault` is a non-empty text.
fn expected(row: &Object) -> &Value {
    let script = row
        .get("script")
        .expect("each row holds the script's answer");
    let raised = matches!(script, Value::Object(raised) if raised.get("raises").is_some());
    match row.get("library") {
        None => {
            assert!(
                *script == Value::Null
                    || matches!(script, Value::Object(answer)
                        if answer.len() == 1 && answer.get("refused").is_some()),
                "a row without a library answer holds a script that passed or refused: {row:?}"
            );
            script
        }
        Some(library) => {
            assert!(
                matches!(row.get("differs"), Some(Value::String(named)) if !named.is_empty()),
                "a library answer names its difference"
            );
            assert_ne!(json::dump(library), json::dump(script), "{row:?}");
            assert!(
                !raised
                    || matches!(library, Value::Object(answer) if answer.len() == 1
                        && matches!(answer.get("fault"), Some(Value::String(fault)) if !fault.is_empty())),
                "a row whose script raises states a fault: {row:?}"
            );
            library
        }
    }
}

/// `cut` returns the JSON dump of `answer` when `upto` is `None` or `answer` is no object, and
/// otherwise the prefix of its `refused` sentence through the first `upto`.
fn cut(answer: &Value, upto: Option<&str>) -> String {
    let (Some(upto), Value::Object(refused)) = (upto, answer) else {
        return json::dump(answer);
    };
    let Some(Value::String(sentence)) = refused.get("refused") else {
        panic!("a row cut through upto is refused: {answer:?}");
    };
    let sentence = sentence.to_str().expect("a recorded text is UTF-8");
    let end = sentence
        .find(upto)
        .unwrap_or_else(|| panic!("{sentence:?} holds {upto:?}"));
    sentence[..end + upto.len()].to_owned()
}

/// `answers` asserts, for each row of `case`, that the library's answer equals [`expected`]
/// through [`cut`] with the row's `upto`, and returns the count of the case's rows. A case with a
/// structural row runs over the planted tree, and any other case over an empty scratch directory.
fn answers(case: &str) -> usize {
    let rows: Vec<&Object> = rows()
        .filter(|row| word(row.get("case").expect("a row names its case")) == case)
        .collect();
    assert!(!rows.is_empty(), "{case} holds a row");
    let planted = rows.iter().any(|row| structural(&call(row))).then(planted);
    let bare;
    let (root, mut sources) = match &planted {
        Some(planted) => (planted.root.as_path(), planted.sources()),
        None => {
            bare = Scratch::new("input-bare");
            (bare.0.as_path(), sources(&bare.0))
        }
    };
    let mut constants = Constants::new();
    for row in &rows {
        if row.get("keep") != Some(&Value::Bool(true)) {
            constants = Constants::new();
        }
        let moved = row.get("link").map(|target| {
            let planted = planted
                .as_ref()
                .expect("a row that moves the link reads the tree");
            planted.relink(word(target));
            planted
        });
        let upto = row.get("upto").map(word);
        assert!(
            upto.is_none()
                || matches!(row.get("differs"), Some(Value::String(named)) if !named.is_empty()),
            "a row cut through upto names its difference: {row:?}"
        );
        let found = answer(root, &mut sources, &mut constants, &call(row));
        if let Some(planted) = moved {
            for (link, target) in links() {
                planted.relink_to(link, target);
            }
        }
        assert_eq!(cut(&found, upto), cut(expected(row), upto), "{row:?}");
    }
    rows.len()
}

/// `differences` counts the top-level members in which the entries and the frames of two calls
/// differ, plus one for a differing name and one for differing count units. Two entries that are
/// not both objects add one where they differ.
fn differences(left: &Call, right: &Call) -> usize {
    let apart = |left: &Value, right: &Value| match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            let changed = left
                .iter()
                .filter(|(key, value)| right.get_text(key) != Some(value))
                .count();
            changed
                + right
                    .iter()
                    .filter(|(key, _)| left.get_text(key).is_none())
                    .count()
        }
        (left, right) => usize::from(left != right),
    };
    apart(&left.entry, &right.entry)
        + apart(&left.frame, &right.frame)
        + usize::from(left.name != right.name)
        + usize::from(left.counts != right.counts)
}

/// A control that passes and differs from `row` in one member shows that the row's refusal comes
/// from that member.
fn beside(row: &Object) -> &'static Object {
    let control = self::row(word(row.get("beside").expect("the row names its control")));
    assert_eq!(
        expected(control),
        &Value::Null,
        "the control passes: {control:?}"
    );
    assert_ne!(expected(row), &Value::Null, "the row refuses: {row:?}");
    assert_eq!(
        differences(&call(row), &call(control)),
        1,
        "{row:?} beside {control:?}"
    );
    control
}

macro_rules! cases {
    ($($(#[$doc:meta])* $case:ident = $rows:expr,)+) => {
        const CASES: &[&str] = &[$(stringify!($case)),+];
        $(
            $(#[$doc])*
            #[test]
            fn $case() {
                assert_eq!(answers(stringify!($case)), $rows);
            }
        )+
    };
}

cases! {
    a_frame_without_a_member_a_rule_reads_is_a_fault = 21,
    a_looked_up_array_or_object_is_a_fault = 20,
    a_moved_link_keeps_its_first_anchor = 3,
    /// A symbol whose name ends in U+0870, a letter that Unicode assigned after 13.0, is refused
    /// as no declaration beside the symbol of ASCII letters that the same file declares with the
    /// same value, which passes. The refusal writes U+0870 as itself.
    a_symbol_with_a_letter_assigned_after_unicode_13_is_refused_beside_an_ascii_symbol = 2,
    calibrated_rule_refuses_a_term_of_another_unit = 4,
    each_kind_passes = 10,
    envelope_rule_refuses_a_name_outside_the_envelope = 2,
    handoff_rule_refuses_an_empty_owner_or_draft = 4,
    measured_rules_refuse_alone_and_in_order = 54,
    owner_rule_takes_a_whole_count_or_a_finite_number = 27,
    rule_four_refuses_a_class_outside_the_frame = 6,
    /// A required key absent, an optional key of another kind, an entry that is no object, and a
    /// `kind` of `true`, `1`, `null` or an unknown text each give the first rule's sentence, which
    /// lists the six kinds in code point order.
    rule_one_refuses_each_kind_alone = 32,
    rule_three_refuses_a_mark_other_than_true = 10,
    /// A unit outside the twenty-six gives the second rule's sentence, which writes the unit as
    /// `repr` writes it: `5`, `2.5`, `True`, `None`, a text in double quotes where it holds a
    /// single quote alone, and a control character escaped.
    rule_two_refuses_a_unit_outside_the_set = 17,
    structural_rules_refuse_alone_and_in_order = 34,
    the_constant_is_read_and_placed_by_the_path_as_spelled = 2,
    the_four_common_rules_refuse_in_order = 8,
}

#[test]
fn every_recorded_row_belongs_to_a_case_of_this_file() {
    let mut named: Vec<&str> = rows()
        .map(|row| word(row.get("case").expect("a row names its case")))
        .collect();
    named.sort_unstable();
    named.dedup();
    assert_eq!(named, CASES);
}

/// `crate/src/now.rs` links to `a.rs`, which `lib.rs` declares as module `a`. The structural
/// check accepts 1; for 2, the refusal names `crate/src/now.rs` and reports the target's `SHIFT`
/// value of 1. `constant` judges a declaration's file at the link's own path, so it gives `SHIFT`
/// of `now.rs` no value and gives 1 for `a.rs`.
#[test]
fn a_structural_input_whose_own_path_is_a_link_takes_its_anchor_and_its_value_at_the_target() {
    let planted = planted();
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let mut asked = |value: u8| {
        let row = format!(
            r#"{{"input": "structural", "entry": [["set", ["path"], "crate/src/now.rs"],
            ["set", ["symbol"], "pub const SHIFT"], ["set", ["value"], {value}]]}}"#
        );
        let row = json::parse(&row).expect("the row is JSON");
        let call = call(members(&row));
        answer(&planted.root, &mut sources, &mut constants, &call)
    };
    assert_eq!(asked(1), Value::Null);
    let refused = asked(2);
    assert_eq!(
        word(members(&refused).get("refused").expect("a refusal")),
        "malformed sizing worksheet: structural input page records 2, but crate/src/now.rs \
         declares SHIFT as 1"
    );
    let mut value = |file: &str| {
        let path = Text::from_os(planted.root.join(file).as_os_str());
        constant(
            &mut sources,
            &mut Constants::new(),
            &path,
            &Text::from("SHIFT"),
        )
    };
    assert_eq!(value("crate/src/now.rs"), Ok(None));
    assert_eq!(value("crate/src/a.rs"), Ok(Some(1)));
}

const STATED: [(&str, &str); 43] = [
    (
        "a calibration term that is a text",
        "a frame member of another type than the frame's check admits (370)",
    ),
    ("a constant past 128 bits", "the constant's 128 bits (351)"),
    (
        "a frame that is a list",
        "a frame member of another type than the frame's check admits (356)",
    ),
    (
        "a frame without fields breaks before the class",
        "a fault's sentence (356)",
    ),
    (
        "a list among the input's evidence before one of the term's",
        "a fault's sentence (362)",
    ),
    (
        "a list field breaks before the unit",
        "a fault's sentence (356)",
    ),
    (
        "a list term breaks before the unit",
        "a fault's sentence (369)",
    ),
    (
        "a stage term that is a list",
        "a frame member of another type than the frame's check admits (357)",
    ),
    (
        "a symbol with a letter assigned after Unicode 13.0",
        "a code point Unicode 13.0 leaves unassigned is written as itself by `Text::repr` (347)",
    ),
    (
        "a symbol with an unassigned code point",
        "a code point Unicode 13.0 leaves unassigned is written as itself by `Text::repr` (347)",
    ),
    (
        "a term without a unit breaks before an empty stratum",
        "a fault's sentence (357)",
    ),
    (
        "a term's evidence member a list",
        "a fault's sentence (362)",
    ),
    (
        "a term's evidence member a list, the input naming none",
        "a fault's sentence (362)",
    ),
    (
        "a term's evidence member an object",
        "a fault's sentence (362)",
    ),
    (
        "a term's evidence that is a text",
        "a frame member of another type than the frame's check admits (360)",
    ),
    (
        "an envelope that is a text",
        "a frame member of another type than the frame's check admits (354)",
    ),
    ("an evidence member a list", "a fault's sentence (362)"),
    ("an evidence member an object", "a fault's sentence (362)"),
    (
        "an outside kind beside a list among the input's evidence",
        "a fault's sentence (362)",
    ),
    (
        "an outside kind over a list among the term's evidence",
        "a fault's sentence (362)",
    ),
    (
        "an unassigned code point in a unit",
        "a code point Unicode 13.0 leaves unassigned is written as itself by `Text::repr` (339)",
    ),
    (
        "calibrated without the frame's calibration",
        "a fault's sentence (369)",
    ),
    (
        "calibrated without the frame's calibration.volume_bandwidth.unit",
        "a fault's sentence (370)",
    ),
    ("class a list", "a fault's sentence (342)"),
    ("class an object", "a fault's sentence (342)"),
    (
        "envelope without the frame's envelope",
        "a fault's sentence (354)",
    ),
    ("field a list", "a fault's sentence (356)"),
    ("field an object", "a fault's sentence (356)"),
    ("kind a list", "a fault's sentence (337)"),
    ("kind an object", "a fault's sentence (337)"),
    (
        "measured without the frame's comparison",
        "a fault's sentence (358)",
    ),
    (
        "measured without the frame's comparison.row_classes",
        "a fault's sentence (358)",
    ),
    (
        "measured without the frame's fields",
        "a fault's sentence (356)",
    ),
    (
        "measured without the frame's stages",
        "a fault's sentence (356)",
    ),
    (
        "measured without the frame's stages.detection.evidence",
        "a fault's sentence (360)",
    ),
    (
        "measured without the frame's stages.detection.unit",
        "a fault's sentence (357)",
    ),
    (
        "row classes of null for the field",
        "a frame member of another type than the frame's check admits (358)",
    ),
    (
        "row classes that are a list",
        "a frame member of another type than the frame's check admits (358)",
    ),
    (
        "row classes that are a text",
        "a frame member of another type than the frame's check admits (358)",
    ),
    ("term a list", "a fault's sentence (369)"),
    ("term an object", "a fault's sentence (369)"),
    ("unit a list", "a fault's sentence (339)"),
    ("unit an object", "a fault's sentence (339)"),
];

#[test]
fn only_the_stated_rows_answer_otherwise_than_the_script() {
    let mut stated: Vec<(&str, &str)> = rows()
        .filter(|row| row.get("library").is_some())
        .map(|row| {
            (
                word(row.get("name").expect("a row is named")),
                word(
                    row.get("differs")
                        .expect("a stated row names its difference"),
                ),
            )
        })
        .collect();
    stated.sort_unstable();
    assert_eq!(stated, STATED);
    let cut: Vec<(&str, &str, &str)> = rows()
        .filter_map(|row| {
            let upto = row.get("upto")?;
            Some((
                word(row.get("name").expect("a row is named")),
                word(upto),
                word(row.get("differs").expect("a cut row names its difference")),
            ))
        })
        .collect();
    assert_eq!(
        cut,
        [(
            "path absent",
            "does not resolve: ",
            "the system's text behind `does not resolve: ` (347), the measurement frame's resolution"
        )]
    );
}

#[test]
fn a_row_of_an_unassigned_code_point_differs_from_the_script_in_its_escape_alone() {
    let spelled = "a code point Unicode 13.0 leaves unassigned is written as itself";
    let sentence = |answer: &Value| {
        word(members(answer).get("refused").expect("the row is refused")).to_owned()
    };
    let mut held = 0;
    for row in rows().filter(|row| {
        row.get("differs")
            .is_some_and(|named| word(named).starts_with(spelled))
    }) {
        let script = sentence(row.get("script").expect("the script's answer"));
        let escaped = [("\\u0378", "\u{378}"), ("\\u0870", "\u{870}")]
            .into_iter()
            .find(|(escape, _)| script.contains(escape));
        let (escape, code_point) = escaped.unwrap_or_else(|| panic!("{script} holds an escape"));
        assert_eq!(sentence(expected(row)), script.replace(escape, code_point));
        held += 1;
    }
    assert_eq!(held, 3);
}

#[test]
fn the_count_of_differences_sees_two_members_in_the_entry_and_in_the_frame() {
    let entry = call(row("keys break before the unit"));
    assert_eq!(differences(&entry, &call(row("handoff passes"))), 2);
    let frame = call(row("a null stage hides a field of its name"));
    assert_eq!(differences(&frame, &call(row("measured passes"))), 2);
    assert_eq!(differences(&frame, &frame), 0);
}

#[test]
fn every_row_that_names_a_control_differs_from_it_in_one_member() {
    let named: Vec<&Object> = rows().filter(|row| row.get("beside").is_some()).collect();
    for row in &named {
        beside(row);
    }
    assert!(named.len() > 100, "the rows name their controls");
}

/// Each pair holds a fragment of one rule's refusal and the name of the row that breaks that rule
/// alone beside a passing control.
const ALONE: [(&str, &str); 14] = [
    (
        " is no ['calibrated', 'envelope', 'handoff', 'measured', 'owner', 'structural'] input",
        "structural without path",
    ),
    (" is not one of ['attachments',", "an unknown unit"),
    (
        " marks store or persisted with other than true",
        "store false",
    ),
    (" names no frame class", "an unknown class"),
    (" has no positive value, path or symbol", "value 0"),
    (
        "structural input page: crate/src/lib.rs declares no 'pub const MISSING'",
        "symbol undeclared",
    ),
    (
        " records 4097, but crate/src/lib.rs declares PAGE as 4096",
        "value one above",
    ),
    (
        " is no key of the frame's envelope",
        "an envelope name outside",
    ),
    (
        " is no frame field of its unit, class and stratum",
        "a class outside the field's row classes",
    ),
    (
        " admits evidence kinds outside its field's",
        "evidence outside the term's",
    ),
    (
        " holds `at` keys outside the frame header of its evidence kinds",
        "an at key without the evidence kind",
    ),
    (" is no C2 term of its unit", "a term of another unit"),
    (" names no owner or draft", "a draft empty"),
    (
        " names no owner or holds a value that is no finite non-negative number",
        "a count of -1",
    ),
];

#[test]
fn each_of_the_fourteen_rules_fires_alone_beside_a_control() {
    let planted = planted();
    let mut sources = planted.sources();
    for (sentence, name) in ALONE {
        let row = row(name);
        let control = beside(row);
        let found = answer(
            &planted.root,
            &mut sources,
            &mut Constants::new(),
            &call(row),
        );
        let Value::Object(refused) = &found else {
            panic!("{name} is refused, not {found:?}");
        };
        let said = word(refused.get("refused").expect("the row is refused"));
        assert!(said.contains(sentence), "{name}: {said:?}");
        for (other, _) in ALONE.iter().filter(|(other, _)| *other != sentence) {
            assert!(!said.contains(other), "{name} breaks one rule: {said:?}");
        }
        assert_eq!(
            answer(
                &planted.root,
                &mut sources,
                &mut Constants::new(),
                &call(control)
            ),
            Value::Null,
            "{name}"
        );
    }
}

#[test]
fn a_structural_row_passes_over_the_planted_tree_and_not_over_a_bare_directory() {
    let call = call(row("structural passes"));
    assert!(structural(&call));
    let planted = planted();
    assert_eq!(
        answer(
            &planted.root,
            &mut planted.sources(),
            &mut Constants::new(),
            &call
        ),
        Value::Null
    );
    let bare = Scratch::new("input-bare");
    assert_ne!(
        answer(&bare.0, &mut sources(&bare.0), &mut Constants::new(), &call),
        Value::Null
    );
    for kind in ["envelope", "measured", "calibrated", "handoff", "owner"] {
        let call = self::call(row(&format!("{kind} passes")));
        assert!(!structural(&call), "{kind}");
        assert_eq!(
            answer(&bare.0, &mut sources(&bare.0), &mut Constants::new(), &call),
            Value::Null,
            "{kind}"
        );
    }
}

#[test]
fn a_value_refused_ahead_of_the_anchor_lists_no_source_beside_its_control() {
    let planted = planted();
    let mut sources = planted.sources();
    let row = row("value 0");
    let control = beside(row);
    assert_ne!(
        answer(
            &planted.root,
            &mut sources,
            &mut Constants::new(),
            &call(row)
        ),
        Value::Null
    );
    assert_eq!(
        starts(&planted.log).len(),
        0,
        "the refused value lists no source"
    );
    assert_eq!(
        answer(
            &planted.root,
            &mut sources,
            &mut Constants::new(),
            &call(control)
        ),
        Value::Null
    );
    assert_eq!(
        starts(&planted.log).len(),
        1,
        "the control lists its source once"
    );
}

#[test]
fn the_sets_are_the_scripts_and_the_units_join_the_frame_and_the_counts() {
    let sets = members(
        DOCUMENT
            .get("sets")
            .expect("the document holds the script's sets"),
    );
    let set = |name: &str| -> Vec<&str> {
        items(sets.get(name).expect("the document holds the set"))
            .iter()
            .map(word)
            .collect()
    };
    let table = |name: &str| -> Vec<(String, Vec<&str>)> {
        members(sets.get(name).expect("the document holds the table"))
            .iter()
            .map(|(kind, keys)| (kind.to_string(), items(keys).iter().map(word).collect()))
            .collect()
    };
    let rust = |rows: &[(&str, &[&'static str])]| -> Vec<(String, Vec<&'static str>)> {
        rows.iter()
            .map(|(kind, keys)| ((*kind).to_owned(), keys.to_vec()))
            .collect()
    };
    assert_eq!(set("COUNTS"), COUNTS);
    assert_eq!(set("UNITS"), *UNITS);
    assert_eq!(set("OPTIONAL"), OPTIONAL);
    assert_eq!(table("INPUT_KEYS"), rust(&INPUT_KEYS));
    assert_eq!(table("OPTIONAL_BY_KIND"), rust(&OPTIONAL_BY_KIND));
    assert!(UNITS.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(UNITS.len(), 26);
    for unit in
        FRAME_UNITS
            .iter()
            .chain(&COUNTS)
            .chain(&["extents/object", "mutations/s", "requests/s"])
    {
        assert!(UNITS.contains(unit), "{unit}");
    }
}

#[test]
fn a_document_without_its_recorder_is_refused_beside_the_recorded_one() {
    let recorded = json::parse_unique(include_str!("input_recorded.json")).expect("JSON");
    assert!(checked(recorded.clone()).is_ok());
    let Value::Object(mut document) = recorded else {
        panic!("the recorded document is an object");
    };
    for key in ["commit", "python", "commands"] {
        let mut stripped = document.clone();
        let Some(Value::Object(fields)) = stripped.get_mut("recorded") else {
            panic!("the document records its recorder");
        };
        fields.remove(key);
        assert_eq!(
            checked(Value::Object(stripped)),
            Err(format!(
                "the recorded document's first member names no {key}"
            ))
        );
    }
    document.remove("recorded");
    assert!(checked(Value::Object(document)).is_err());
}
