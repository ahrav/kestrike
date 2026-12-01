//! The cases call `check_frame` and `check_term` on the rows of `recorded_frame.json` that edit the
//! frame alone, over the same scratch tree as the whole check's cases.

use super::{TERM_KEYS, check_frame, check_term};
use crate::json::Value;
use crate::measurement_frame::FIELD_KEYS;
use crate::measurement_frame::frame_support::{
    Tree, edited, expected, name, qualification, refused, rows,
};
use crate::measurement_frame::records::RecordKind;
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::{items, members};
use crate::text::Text;

fn frame() -> &'static Value {
    committed().0.get(RecordKind::Frame).document()
}

#[test]
fn each_condition_refuses_the_frame_alone() {
    let tree = Tree::committed(&[], &[]);
    let qualification = qualification();
    check_frame(&mut tree.sources(), frame(), &qualification)
        .unwrap_or_else(|refusal| panic!("the committed frame checks: {refusal}"));
    let mut sources = tree.sources();
    for row in rows("conditions").iter().chain(rows("parts")) {
        let mut document = frame().clone();
        edited(
            &mut document,
            members(row).get("frame").expect("a frame edit"),
        );
        let found = check_frame(&mut sources, &document, &qualification);
        assert_eq!(
            refused(found, &name(row)),
            expected(row, &qualification),
            "{}",
            name(row)
        );
    }
}

#[test]
fn each_condition_of_a_term_refuses_the_term_alone() {
    let tree = Tree::committed(&[], &[]);
    let qualification = qualification();
    let fields = members(members(frame()).get("fields").expect("the fields"));
    for (name, field) in fields.iter() {
        check_term(&mut tree.sources(), name, field, &FIELD_KEYS)
            .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    }
    let terms: Vec<&Value> = rows("conditions")
        .iter()
        .filter(|row| matches!(members(row).get("function"), Some(Value::String(f)) if *f == "check_term"))
        .collect();
    assert_eq!(terms.len(), 6);
    let mut sources = tree.sources();
    for row in terms {
        let edits = members(row).get("frame").expect("a frame edit");
        let path = items(&items(&items(edits)[0])[1]);
        let Value::String(term) = &path[1] else {
            panic!("a term's edit names the term");
        };
        let mut document = frame().clone();
        edited(&mut document, edits);
        let edited_term = members(members(&document).get("fields").expect("the fields"))
            .get_text(term)
            .expect("the edited term")
            .clone();
        let found = check_term(&mut sources, term, &edited_term, &FIELD_KEYS);
        assert_eq!(
            refused(found, &name(row)),
            expected(row, &qualification),
            "{}",
            name(row)
        );
    }
}

#[test]
fn a_stage_takes_the_term_keys_alone() {
    let tree = Tree::committed(&[], &[]);
    let stages = members(members(frame()).get("stages").expect("the stages"));
    let (name, stage) = stages.iter().next().expect("a stage");
    check_term(&mut tree.sources(), name, stage, &TERM_KEYS)
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    let mut directed = stage.clone();
    let Value::Object(members) = &mut directed else {
        panic!("a stage is an object");
    };
    members.insert("direction", Value::String(Text::from("lower")));
    let sentence = refused(
        check_term(&mut tree.sources(), name, &directed, &TERM_KEYS),
        "a stage with a direction",
    );
    assert_eq!(
        sentence,
        format!(
            "malformed measurement records: {name} has other keys than ['estimand', 'evidence', \
             'sources', 'unit'] or lacks one"
        )
    );
    let mut reversed = TERM_KEYS;
    reversed.reverse();
    let found = refused(
        check_term(&mut tree.sources(), name, &directed, &reversed),
        "the term keys in another order",
    );
    assert_eq!(found, sentence);
}

#[test]
fn a_frame_of_another_version_refuses_alone() {
    let tree = Tree::committed(&[], &[]);
    let qualification = qualification();
    let rows = rows("frame_only");
    assert_eq!(rows.len(), 2);
    for row in rows {
        let mut document = frame().clone();
        edited(
            &mut document,
            members(row).get("frame").expect("a frame edit"),
        );
        let found = check_frame(&mut tree.sources(), &document, &qualification);
        assert_eq!(
            refused(found, &name(row)),
            expected(row, &qualification),
            "{}",
            name(row)
        );
    }
}

#[test]
fn the_earlier_of_two_failing_conditions_refuses_the_frame() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    for row in rows("precedence") {
        let mut document = frame().clone();
        edited(
            &mut document,
            members(row).get("frame").expect("a frame edit"),
        );
        let found = check_frame(&mut sources, &document, &qualification);
        assert_eq!(
            refused(found, &name(row)),
            expected(row, &qualification),
            "{}",
            name(row)
        );
    }
}
