//! The recorded document holds the block or the refusal the measurement-frame script gives for each
//! receipt, digest and head; the cases hold [`ticket`] to those bytes and sentences, and run it over
//! receipts the report writes.

use std::sync::LazyLock;
use std::thread;

use super::{bound_text, ticket};
use crate::hit_gate::{Kind, Refusal, render};
use crate::json::{self, Object, Value};
use crate::measurement_frame::binding::tests::COMMIT;
use crate::measurement_frame::edits_support::string as text_of;
use crate::measurement_frame::measure_support::noise;
use crate::measurement_frame::records_support::object;
use crate::measurement_frame::report::comparison_support::{
    IDLE, WARM, entry, run_report, scored_campaign,
};
use crate::measurement_frame::report_support::{at, at_mut, word};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::vocabulary::NO_PATCH;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("recorded_ticket.json")).expect("the recorded document is JSON")
});

const UNPRINTABLE: &str = "a value of the receipt holds a character that is not printable, which \
                           could add a line to the ticket block";

const CONTROL: &str = "a resolved target and a regression";

/// The nesting of the list that the small-stack case puts in two bound entries.
const DEEP: usize = 100_000;

/// The stack of the thread that builds and drops the receipt nested [`DEEP`] lists deep.
const BUILD_STACK: usize = 64 << 20;

/// The stack of the thread that calls [`ticket`] on that receipt.
const SMALL_STACK: usize = 128 << 10;

fn rows(section: &str) -> &'static [Value] {
    items(at(&RECORDED, section))
}

fn row(case: &str) -> &'static Value {
    rows("rows")
        .iter()
        .find(|row| *text_of(at(row, "case")) == case)
        .unwrap_or_else(|| panic!("the recorded document holds the row {case:?}"))
}

fn run(row: &Value) -> Result<Text, Refusal> {
    ticket(
        at(row, "receipt"),
        text_of(at(row, "receipt_sha256")),
        text_of(at(row, "head")),
    )
}

fn renders(case: &str) -> Text {
    let row = row(case);
    let block = run(row).unwrap_or_else(|refusal| panic!("{case:?} renders: {refusal:?}"));
    assert_eq!(&block, text_of(at(row, "block")), "{case:?}");
    block
}

/// `case` gives the recorded sentence as a refusal of the script's rules, where `control`, which
/// differs from `case` in the one property the refusal reads, renders.
fn refuses(case: &str, control: &str, sentence: &str) {
    renders(control);
    let row = row(case);
    assert_eq!(text_of(at(row, "refusal")), &sentence, "{case:?}");
    let refusal = run(row).expect_err(case);
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (Kind::Refused, &Text::from(sentence)),
        "{case:?}"
    );
}

#[test]
fn each_recorded_receipt_and_head_gives_the_scripts_block_or_sentence() {
    let mut counts = (0, 0);
    for row in rows("rows") {
        let case = text_of(at(row, "case"));
        let found = run(row);
        match (members(row).get("block"), members(row).get("refusal")) {
            (Some(block), None) => {
                assert_eq!(found.as_ref(), Ok(text_of(block)), "{case}");
                counts.0 += 1;
            }
            (None, Some(sentence)) => {
                let refusal = found.expect_err(&case.to_string());
                assert_eq!(refusal.kind(), Kind::Refused, "{case}");
                assert_eq!(refusal.sentence(), text_of(sentence), "{case}");
                counts.1 += 1;
            }
            other => panic!("{case} records a block or a refusal, not {other:?}"),
        }
    }
    assert_eq!(counts, (21, 64));
}

/// A member key that holds `|` writes its pipe into the row as it is, so the row holds one more
/// cell than the header.
#[test]
fn a_member_key_with_a_pipe_is_written_into_its_row_as_it_is() {
    let lines = renders("a member key with a pipe").splitlines();
    let row = Text::from("| x | PASS | no judge | | | INCONCLUSIVE |");
    assert!(lines.contains(&row), "{lines:?}");
}

fn nested() -> Value {
    let mut value = Value::Null;
    for _ in 0..DEEP {
        value = Value::Array(vec![value]);
    }
    value
}

/// The selected columns and named members determine the block, so adding deep lists at `rto.aa`
/// and `unread` preserves the control's block.
#[test]
fn deep_data_in_bound_entries_the_block_does_not_read_renders_on_a_small_stack() {
    let control = row(CONTROL);
    let digest = text_of(at(control, "receipt_sha256"));
    let head = text_of(at(control, "head"));
    let block = thread::scope(|outer| {
        thread::Builder::new()
            .stack_size(BUILD_STACK)
            .spawn_scoped(outer, || {
                let mut receipt = at(control, "receipt").clone();
                let idle = at_mut(
                    at_mut(at_mut(at_mut(&mut receipt, "comparison"), "bounds"), WARM),
                    IDLE,
                );
                object(at_mut(idle, "rto")).insert("aa", nested());
                object(idle).insert("unread", nested());
                let block = thread::scope(|inner| {
                    thread::Builder::new()
                        .stack_size(SMALL_STACK)
                        .spawn_scoped(inner, || ticket(&receipt, digest, head))
                        .expect("the small-stack thread starts")
                        .join()
                        .expect("ticket returns on the small stack")
                });
                drop(receipt);
                block
            })
            .expect("the building thread starts")
            .join()
            .expect("the building thread returns")
    });
    assert_eq!(block.as_ref(), Ok(text_of(at(control, "block"))));
}

#[test]
fn the_merge_line_reads_the_verdict_and_not_the_merges_member() {
    let yes = "Merges as a performance change: yes";
    let no = "Merges as a performance change: no";
    let control = renders(CONTROL);
    assert!(control.splitlines().contains(&Text::from(no)), "{control}");
    for case in ["a pass of the control", "a pass with merges false"] {
        let passing = renders(case);
        assert!(passing.splitlines().contains(&Text::from(yes)), "{passing}");
    }
    let flagged = renders("merges set true under a regression");
    assert!(flagged.splitlines().contains(&Text::from(no)), "{flagged}");
}

#[test]
fn bound_text_writes_the_recorded_text_of_each_double_and_of_none() {
    assert_eq!(rows("bound_text").len(), 12);
    for row in rows("bound_text") {
        let value = match at(row, "value") {
            Value::Null => None,
            Value::Float(value) => Some(*value),
            other => panic!("a recorded double or null, not {other:?}"),
        };
        let absent = match at(row, "absent") {
            Value::Null => "unbounded".to_owned(),
            absent => text_of(absent).to_string(),
        };
        assert_eq!(
            bound_text(value, &absent),
            text_of(at(row, "text")).to_string(),
            "{value:?}"
        );
    }
}

#[test]
fn a_receipt_without_a_revision_contrasts_bound_verdict_is_refused() {
    for case in [
        "a receipt that is a list",
        "a receipt without a comparison",
        "a comparison that is no object",
        "a comparison without ticket",
        "a ticket that is no object",
        "a ticket without a verdict",
        "a verdict of pass in lower case",
        "a verdict that is a list",
    ] {
        refuses(
            case,
            CONTROL,
            "the receipt holds no revision contrast's bound verdict",
        );
    }
}

#[test]
fn a_head_that_is_no_40_hex_commit_is_refused() {
    for case in [
        "a head of 39 digits",
        "a head in upper case",
        "a head that is a ref",
        "a head with a line feed",
    ] {
        let head = text_of(at(row(case), "head"));
        let sentence = format!("gate head {} is no 40-hex commit", head.repr());
        refuses(case, CONTROL, &sentence);
    }
}

#[test]
fn a_comparison_without_a_measured_candidate_and_baseline_revision_is_refused() {
    for case in [
        "a comparison without a revision",
        "a baseline with a third key",
        "a baseline commit of 39 digits",
        "a candidate patch that is no digest",
    ] {
        refuses(
            case,
            CONTROL,
            "the receipt's comparison names no measured candidate and baseline revision",
        );
    }
}

#[test]
fn a_head_other_than_the_unpatched_candidate_is_refused() {
    for (case, head) in [
        ("a patched candidate", COMMIT.to_owned()),
        ("a head that is another commit of 40 digits", "a".repeat(40)),
    ] {
        let sentence = format!(
            "gate head {head} is not the unpatched candidate {COMMIT} the campaign measured"
        );
        refuses(case, CONTROL, &sentence);
    }
}

#[test]
fn a_patched_baseline_renders_its_patch_beside_the_unpatched_candidate() {
    let lines = renders("a patched baseline").splitlines();
    let patch = "a".repeat(64);
    for line in [
        format!("Candidate: {COMMIT} patch {NO_PATCH}"),
        format!("Baseline: {} patch {patch}", "b".repeat(40)),
    ] {
        assert!(
            lines.contains(&Text::from(line.as_str())),
            "{line} in {lines:?}"
        );
    }
}

/// Line feeds delimit the block's lines, so a line feed, a carriage return or a line or
/// paragraph separator in a value would end its line; a space in the same place renders.
#[test]
fn an_unprintable_character_in_a_reason_a_requalification_item_or_the_cell_is_refused() {
    for place in [
        "the reason",
        "the requalification",
        "the cell",
        "the frozen item",
        "the member key",
        "the bounded member key",
        "the bounded member verdict",
        "the unbounded member verdict",
        "the campaign digest",
        "the target receipt digest",
    ] {
        for kind in ["a line feed", "a carriage return", "U+2028"] {
            refuses(
                &format!("{kind} in {place}"),
                &format!("a space in {place}"),
                UNPRINTABLE,
            );
        }
    }
    for kind in [
        "a control character",
        "a line separator",
        "a paragraph separator",
        "a lone surrogate",
        "a format character",
        "a no-break space",
        "a private-use character",
    ] {
        refuses(
            &format!("{kind} in a reason"),
            "a space in a reason",
            UNPRINTABLE,
        );
    }
    refuses("an unprintable receipt digest", CONTROL, UNPRINTABLE);
    refuses(
        "a line feed in the receipt digest",
        "a space in the receipt digest",
        UNPRINTABLE,
    );
}

#[test]
fn the_refusals_are_tried_in_the_scripts_order() {
    let patched =
        format!("gate head {COMMIT} is not the unpatched candidate {COMMIT} the campaign measured");
    for (case, sentence) in [
        (
            "a verdict refused ahead of the head",
            "the receipt holds no revision contrast's bound verdict",
        ),
        (
            "a head refused ahead of a bad revision",
            "gate head 'HEAD' is no 40-hex commit",
        ),
        (
            "a bad revision refused ahead of another candidate",
            "the receipt's comparison names no measured candidate and baseline revision",
        ),
        (
            "a head refused ahead of a baseline with a third key",
            "gate head 'HEAD' is no 40-hex commit",
        ),
        (
            "a baseline with a third key refused ahead of another head",
            "the receipt's comparison names no measured candidate and baseline revision",
        ),
        (
            "an unprintable value refused behind a patched candidate",
            &patched,
        ),
        (
            "a patched candidate refused ahead of an integer bound",
            &patched,
        ),
    ] {
        refuses(case, CONTROL, sentence);
    }
}

/// The library's printable test refuses each code point Unicode 13.0 assigns to a control,
/// format, private-use, surrogate or separator category, the space excepted, so it renders U+0378,
/// which that release leaves unassigned and the script refuses.
#[test]
fn a_code_point_unassigned_in_unicode_13_is_rendered() {
    let row = at(&RECORDED, "unassigned");
    assert_eq!(text_of(at(row, "script_refusal")), &UNPRINTABLE);
    let block = run(row).expect("a reason with U+0378 renders");
    let assigned = text_of(at(row, "assigned_block"));
    let expected = assigned.replace(&Text::from("x\u{377}y"), &Text::from("x\u{378}y"));
    assert_ne!(&expected, assigned);
    assert_eq!(block, expected);
}

/// `Text::repr` writes a code point that Unicode 13.0 leaves unassigned as it is, where the
/// script writes its escape.
#[test]
fn a_head_with_a_code_point_unassigned_in_unicode_13_is_refused_with_it_unescaped() {
    let row = at(&RECORDED, "unassigned_head");
    let digits = &COMMIT[..39];
    assert_eq!(
        text_of(at(row, "script_refusal")),
        &format!("gate head '{digits}\\u0378' is no 40-hex commit").as_str()
    );
    let refusal = run(row).expect_err("a head with U+0378 is refused");
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (
            Kind::Refused,
            &Text::from(format!("gate head '{digits}\u{378}' is no 40-hex commit").as_str())
        )
    );
}

/// A receipt the report writes holds a list of texts for each list the block prints, a text for
/// each verdict and target member and a double or null for each bound side and tolerance; another
/// type is a fault, where the script prints the value or raises.
#[test]
fn a_receipt_outside_the_shape_the_report_writes_is_a_fault() {
    renders(CONTROL);
    let rto = "'warm-takeover/idle/rto'";
    let expected = [
        (
            "an integer bound",
            format!("the bound value 1 of {rto} is no double"),
        ),
        (
            "an integer tolerance",
            format!("the bound value 1 of {rto} is no double"),
        ),
        (
            "a member verdict that is no text",
            "the member verdict 1 is no text".to_owned(),
        ),
        (
            "a reason that is no text",
            "the reason 1 is no text".to_owned(),
        ),
        (
            "reasons that are null",
            "the reasons None is no list".to_owned(),
        ),
        (
            "reasons that are a text",
            "the reasons 'ab' is no list".to_owned(),
        ),
        (
            "a requalification item that is no text",
            "the requalification item None is no text".to_owned(),
        ),
        (
            "a target cell that is no text",
            "the target's cell 1 is no text".to_owned(),
        ),
        (
            "a ticket without members",
            "the ticket holds no members".to_owned(),
        ),
        (
            "a comparison without bounds",
            "the comparison holds no bounds".to_owned(),
        ),
        (
            "a bound of one side",
            format!("the bound of {rto} holds no side 1"),
        ),
        (
            "a bound that is a text",
            format!("the bound 'ab' of {rto} is no list"),
        ),
        (
            "a tolerance that is a text",
            format!("the bound value 't' of {rto} is no double"),
        ),
        (
            "a frozen item that is no text",
            "the frozen item 1 is no text".to_owned(),
        ),
        (
            "a target campaign digest that is no text",
            "the target's campaign_sha256 None is no text".to_owned(),
        ),
        (
            "a ticket without a target and a comparison without bounds",
            "the ticket holds no target".to_owned(),
        ),
        (
            "a comparison without bounds and a ticket without members",
            "the comparison holds no bounds".to_owned(),
        ),
        (
            "a low side and a tolerance that are texts",
            format!("the bound value 'x' of {rto} is no double"),
        ),
        (
            "a member verdict that is no text and a high side that is a text",
            format!("the bound value 'x' of {rto} is no double"),
        ),
        (
            "a requalification and frozen rules that are null",
            "the requalification None is no list".to_owned(),
        ),
        (
            "a requalification that is a text",
            "the requalification 'ab' is no list".to_owned(),
        ),
        (
            "frozen rules that are an object",
            "the frozen rules {'k': 1} is no list".to_owned(),
        ),
        (
            "a bound side that is a boolean",
            format!("the bound value True of {rto} is no double"),
        ),
        (
            "a tolerance that is a boolean",
            format!("the bound value False of {rto} is no double"),
        ),
        (
            "a ticket without reasons",
            "the ticket holds no reasons".to_owned(),
        ),
        (
            "a ticket without requalification",
            "the ticket holds no requalification".to_owned(),
        ),
        (
            "a ticket without frozen rules",
            "the ticket holds no frozen".to_owned(),
        ),
        (
            "a bound entry without its bound",
            "the bound entry holds no bound".to_owned(),
        ),
        (
            "a bound entry without its tolerance",
            "the bound entry holds no tolerance".to_owned(),
        ),
        (
            "a target without its cell",
            "the target holds no cell".to_owned(),
        ),
        (
            "a target without its campaign digest",
            "the target holds no campaign_sha256".to_owned(),
        ),
        (
            "a target without its receipt digest",
            "the target holds no receipt_sha256".to_owned(),
        ),
    ];
    let shapes = rows("shapes");
    assert_eq!(shapes.len(), expected.len());
    for (row, (case, sentence)) in shapes.iter().zip(expected) {
        assert_eq!(text_of(at(row, "case")), &case);
        let script = members(row);
        assert!(
            script.get("script_block").is_some() != script.get("script_error").is_some(),
            "{case}: the script printed a block or raised"
        );
        let refusal = run(row).expect_err(case);
        assert_eq!(
            (refusal.kind(), refusal.sentence()),
            (Kind::Fault, &Text::from(sentence)),
            "{case}"
        );
    }
}

fn reported() -> Value {
    let value = |set: &str, arm, i, slot| Value::Float(noise(set, arm, i, slot));
    let (mut campaign, records, log) = scored_campaign(&value, None, &[&format!("{WARM}/{IDLE}")]);
    let receipt = run_report(&mut campaign, &records, &log, None);
    json::parse(&render(&receipt).expect("the text fits")).expect("the rendered receipt is JSON")
}

fn block(receipt: &Value) -> Vec<String> {
    ticket(receipt, &Text::from("0".repeat(64)), &Text::from(COMMIT))
        .unwrap_or_else(|refusal| panic!("the reported receipt renders: {refusal:?}"))
        .splitlines()
        .iter()
        .map(Text::to_string)
        .collect()
}

fn ticket_mut(receipt: &mut Value) -> &mut Object {
    object(at_mut(at_mut(receipt, "comparison"), "ticket"))
}

fn rto_tolerance(lines: &[String]) -> &str {
    let start = format!("| {WARM}/{IDLE}/rto | ");
    let line = lines
        .iter()
        .find(|line| line.starts_with(&start))
        .unwrap_or_else(|| panic!("a row of rto stands in {lines:?}"));
    line.split('|')
        .nth(4)
        .unwrap_or_else(|| panic!("{line} holds a tolerance column"))
        .trim()
}

#[test]
fn a_reported_receipt_renders_merges_as_no_under_a_true_merges_and_each_tolerance() {
    let receipt = reported();
    let mut flagged = receipt.clone();
    ticket_mut(&mut flagged).insert("merges", Value::Bool(true));
    let lines = block(&flagged);
    assert!(
        lines.contains(&"Merges as a performance change: no".to_owned()),
        "{lines:?}"
    );
    let lines = block(&receipt);
    let tolerance = match at(
        entry(at(&receipt, "comparison"), "rto", WARM, IDLE),
        "tolerance",
    ) {
        Value::Float(tolerance) => *tolerance,
        other => panic!("rto's tolerance is a double, not {other:?}"),
    };
    assert_eq!(
        rto_tolerance(&lines),
        bound_text(Some(tolerance), "unscored")
    );
    let mut unscored = receipt.clone();
    let rto_entry = at_mut(
        at_mut(
            at_mut(at_mut(at_mut(&mut unscored, "comparison"), "bounds"), WARM),
            IDLE,
        ),
        "rto",
    );
    object(rto_entry).insert("tolerance", Value::Null);
    let lines = block(&unscored);
    assert_eq!(rto_tolerance(&lines), "unscored");
}

#[test]
fn a_reported_receipt_is_refused_for_each_property_that_would_forge_a_line() {
    let receipt = reported();
    assert!(!block(&receipt).is_empty());
    let mut forged = receipt.clone();
    match ticket_mut(&mut forged).get_mut("reasons") {
        Some(Value::Array(reasons)) => {
            reasons.push(word(&format!("x\nGate head: {}", "a".repeat(40))));
        }
        other => panic!("the ticket's reasons are a list, not {other:?}"),
    }
    let mut patched = receipt.clone();
    let revision = at_mut(at_mut(&mut patched, "comparison"), "revision");
    object(revision).insert("patch_sha256", word(&"a".repeat(64)));
    let mut unnamed = receipt.clone();
    object(at_mut(&mut unnamed, "comparison"))
        .remove("revision")
        .expect("the comparison names a revision");
    let mut untold = receipt.clone();
    object(at_mut(&mut untold, "comparison"))
        .remove("ticket")
        .expect("the comparison holds a ticket");
    let class = json::parse(r#"{"comparison": {"contrast": "class"}}"#).expect("JSON");
    for (bad, head, message) in [
        (&receipt, "HEAD", "is no 40-hex commit"),
        (&class, COMMIT, "holds no revision contrast"),
        (&untold, COMMIT, "holds no revision contrast"),
        (&forged, COMMIT, "is not printable"),
        (&patched, COMMIT, "is not the unpatched candidate"),
        (
            &unnamed,
            COMMIT,
            "names no measured candidate and baseline revision",
        ),
    ] {
        let refusal =
            ticket(bad, &Text::from("0".repeat(64)), &Text::from(head)).expect_err(message);
        assert_eq!(refusal.kind(), Kind::Refused, "{message}");
        assert!(
            refusal.sentence().contains(&Text::from(message)),
            "{message:?} stands in {:?}",
            refusal.sentence()
        );
    }
}
