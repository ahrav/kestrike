//! The comparison cases of authority, citation, columns and retention report campaigns through the
//! support's [`Comparison`] and [`run_report`] and check what reaches the receipt's ticket section,
//! its columns, its sizing and a retained receipt's keys.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};

use crate::heap::limited;
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded as padded_object};
use crate::hit_gate::{Counts, Refusal, schedule};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::binding::tests::COMMIT;
use crate::measurement_frame::campaign::campaign_id;
use crate::measurement_frame::edits_support::string as text;
use crate::measurement_frame::frame_support::{next_version, refused, written};
use crate::measurement_frame::measure_support::{noise, regressing, scored};
use crate::measurement_frame::records::{RecordKind, Records};
use crate::measurement_frame::records_support::{build, committed, object};
use crate::measurement_frame::report::comparison_support::{
    AA_DERIVED, BASE, Comparison, DRIFT_DERIVED, HORIZON, IDLE, PATCH, TARGET, WARM,
    assert_withheld, cited_receipt, entry, parsed as literal, passing_gate, run_report,
    scored_campaign, words_of,
};
use crate::measurement_frame::report_support::{
    CLAIMED, Campaign, Seams, at, at_mut, bound, held, manifest, only, pinned, supported, word,
};
use crate::measurement_frame::samples_support::samples_file;
use crate::measurement_frame::test_support::{items, members, padded_key};
use crate::measurement_frame::tracked_tree::{annotated, environ, output};
use crate::measurement_frame::vocabulary::{
    CLASSES, COLD, ENVELOPE, EVIDENCE, H, HEADER, LAST_TARGETLESS, PASS, RECORDS_PATH, REGRESSION,
    RETAINED, UNDECIDED, WARM_ONLY,
};
use crate::measurement_frame::{
    DECLARED, RESERVATION, Sources, aa_control, cited, hardware_gaps, identity_values, improvement,
    pin,
};
use crate::python::hexdigest;
use crate::text::Text;

/// The stack of the thread that reports a cited cell whose key nests 100,000 lists.
const NESTED_STACK: usize = 32 << 20;

type Valued = dyn Fn(&str, char, usize, usize) -> Value;

fn string(value: &Value) -> String {
    text(value).to_string()
}

fn strings(value: &Value) -> Vec<String> {
    items(value).iter().map(string).collect()
}

fn holds(found: &[String], sentence: &str) {
    assert!(
        found.iter().any(|reason| reason == sentence),
        "{sentence:?} stands in {found:?}"
    );
}

fn lacks(found: &[String], sentence: &str) {
    assert!(
        !found.iter().any(|reason| reason == sentence),
        "{sentence:?} is absent from {found:?}"
    );
}

fn number(
    value: fn(&str, char, usize, usize) -> f64,
) -> impl Fn(&str, char, usize, usize) -> Value {
    move |set, arm, i, slot| Value::Float(value(set, arm, i, slot))
}

fn list_mut(value: &mut Value) -> &mut Vec<Value> {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

fn warm_idle() -> String {
    format!("{WARM}/{IDLE}")
}

fn key(member: &str) -> String {
    format!("{WARM}/{IDLE}/{member}")
}

fn section(receipt: &Value) -> &Value {
    at(receipt, "comparison")
}

fn ticket_of(receipt: &Value) -> &Value {
    at(section(receipt), "ticket")
}

fn rto_of(section: &Value) -> &Value {
    entry(section, "rto", WARM, IDLE)
}

fn scored_default(value: &Valued) -> (Comparison, Records, Value) {
    scored_campaign(value, None, &[&warm_idle()])
}

fn blocks_mut(campaign: &mut Comparison) -> &mut Vec<Value> {
    list_mut(at_mut(&mut campaign.value, "blocks"))
}

fn outcomes_mut(campaign: &mut Comparison) -> Vec<&mut Object> {
    let mut found = Vec::new();
    for block in blocks_mut(campaign) {
        for position in list_mut(at_mut(block, "positions")) {
            found.push(object(at_mut(position, "outcomes")));
        }
    }
    found
}

fn safety(campaign: &mut Comparison) -> &mut Object {
    object(at_mut(&mut campaign.value, "safety"))
}

fn report(campaign: &mut Comparison, records: &Records, log: &Value) -> Value {
    run_report(campaign, records, log, None)
}

/// `report_held` is [`report`] with `held` in the place of the held read of the campaign's records
/// and the report's own result in the place of a panic.
fn report_held(
    campaign: &mut Comparison,
    log: &Value,
    held: impl FnMut(&Sources, &Text, &Text) -> Result<Option<Vec<u8>>, Refusal>,
) -> Result<Value, Refusal> {
    let seams = Seams::default().held(held).pair(passing_gate());
    campaign.report(log, &supported(), seams)
}

/// A held read that serves `files` at every commit and counts in `reads` each read of [`CLAIMED`].
fn counting(
    files: HashMap<Text, Vec<u8>>,
    reads: &Cell<u32>,
) -> impl FnMut(&Sources, &Text, &Text) -> Result<Option<Vec<u8>>, Refusal> + '_ {
    move |_, _, path| {
        if *path == CLAIMED {
            reads.set(reads.get() + 1);
        }
        Ok(files.get(path).cloned())
    }
}

fn reasons_of(value: &Value) -> Vec<String> {
    strings(at(value, "reasons"))
}

type ObjectEdit = fn(&mut Object);

fn undeclared_level(outcomes: &mut Object) {
    let retained = outcomes
        .get_mut(RETAINED)
        .expect("a warm position names the retained hit recovery");
    object(retained).insert("75", Value::Float(100.0));
}

fn held_capacity(outcomes: &mut Object) {
    outcomes.insert("held_capacity", Value::Float(100.0));
}

#[test]
fn a_warm_only_value_on_a_cold_arm_and_an_undeclared_level_are_campaign_reasons() {
    let frame = committed().0.get(RecordKind::Frame).document();
    let levels = items(at(at(at(frame, "fields"), RETAINED), "levels"));
    assert!(!levels.contains(&literal("75")), "{levels:?}");
    let cases: [(&str, &str, &str, ObjectEdit, &str); 3] = [
        (
            "an undeclared level",
            WARM,
            "revision",
            undeclared_level,
            "['retained_hit_recovery/75']",
        ),
        (
            "a warm-only member on the cold class",
            COLD,
            "revision",
            held_capacity,
            "['held_capacity']",
        ),
        (
            "a warm-only member in a class contrast",
            WARM,
            "class",
            held_capacity,
            "['held_capacity']",
        ),
    ];
    for (name, cls, contrast, edit, extra) in cases {
        let (records, log) = scored(None, &[&format!("{cls}/{IDLE}")]);
        let cited = (contrast == "revision").then_some(TARGET.as_str());
        let mut campaign = Comparison::with(&records, contrast, BASE, PATCH, cited);
        campaign.full(&number(regressing), cls);
        if cited.is_some() {
            campaign.cite(None);
        }
        let clean = report(&mut campaign, &records, &log);
        assert_eq!(reasons_of(section(&clean)), Vec::<String>::new(), "{name}");
        for outcomes in outcomes_mut(&mut campaign) {
            edit(outcomes);
        }
        let edited = report(&mut campaign, &records, &log);
        holds(
            &reasons_of(section(&edited)),
            &format!("block positions name {extra}, which no block contrast reads"),
        );
        if contrast == "revision" {
            assert_eq!(
                at(ticket_of(&clean), "verdict"),
                &word(REGRESSION),
                "{name}"
            );
            assert_eq!(
                at(ticket_of(&edited), "verdict"),
                &word(UNDECIDED),
                "{name}"
            );
        }
    }
}

#[test]
fn the_aws_safety_manifest_and_the_campaign_authority_bound_the_campaign() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let manifest = safety(&mut campaign);
    manifest.insert("budget_usd", literal("500"));
    manifest.insert("residue", literal(r#"["vol-1"]"#));
    manifest.insert("standing", literal(r#"["i-ref"]"#));
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(
        reasons_of(section(&receipt)),
        [
            "the admitted runs bind ['i-h1', 'vol-cal', 'vol-h1'], which the safety manifest lists \
             neither as creates nor as standing",
            "residue verification found ['vol-1']",
            "the safety manifest's budget_usd 500 is not within the campaign authority's 100",
        ]
    );
    assert_withheld(&receipt, "residue verification found ['vol-1']");
    let manifest = safety(&mut campaign);
    manifest.insert("budget_usd", literal("50"));
    manifest.insert("residue", literal("[]"));
    manifest.insert(
        "standing",
        literal(r#"["i-ref", "i-h1", "vol-h1", "vol-cal"]"#),
    );
    manifest.insert("preexisting", literal(r#"["vol-h1"]"#));
    let touched = "the campaign touched preexisting resources ['vol-h1']";
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(reasons_of(section(&receipt)), [touched]);
    assert_withheld(&receipt, touched);
    safety(&mut campaign).insert("preexisting", literal("[]"));
    let over = "the safety manifest's host_hours 11 is not within the campaign authority's 10";
    for (hours, expected) in [("10", Vec::new()), ("11", vec![over])] {
        safety(&mut campaign).insert("host_hours", literal(hours));
        let receipt = report(&mut campaign, &records, &log);
        assert_eq!(reasons_of(section(&receipt)), expected);
        if expected.is_empty() {
            assert_eq!(at(ticket_of(&receipt), "verdict"), &word(REGRESSION));
        } else {
            assert_withheld(&receipt, over);
        }
    }
    safety(&mut campaign).insert("host_hours", literal("10"));
    safety(&mut campaign).insert("budget_usd", literal("500"));
    let budget = "the safety manifest's budget_usd 500 is not within the campaign authority's 100";
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(reasons_of(section(&receipt)), [budget]);
    assert_withheld(&receipt, budget);
    safety(&mut campaign).insert("budget_usd", literal("50"));
    safety(&mut campaign)
        .remove("host_hours")
        .expect("the manifest names its host hours");
    let receipt = report(&mut campaign, &records, &log);
    let unstated =
        "the safety manifest's host_hours None is not within the campaign authority's 10";
    assert_eq!(reasons_of(section(&receipt)), [unstated]);
    assert_withheld(&receipt, unstated);
    object(&mut campaign.value)
        .remove("safety")
        .expect("the campaign holds a safety manifest");
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(section(&receipt)),
        "the campaign records no safety manifest",
    );
    assert_withheld(&receipt, "the campaign records no safety manifest");
}

fn target_mut(campaign: &mut Comparison) -> &mut Object {
    object(at_mut(&mut campaign.value, "target"))
}

fn uncited(receipt: &Value) -> (Value, Value) {
    let ticket = ticket_of(receipt);
    (at(ticket, "target").clone(), at(ticket, "verdict").clone())
}

type ValueEdit = Box<dyn Fn(&mut Value)>;

#[test]
fn a_revision_contrast_cites_a_resolving_artifact_and_cell() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let cited = campaign.cite(None);
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(at(ticket_of(&receipt), "verdict"), &word(REGRESSION));
    let mut expected = Object::new();
    expected.insert("campaign_sha256", word(&"e".repeat(64)));
    expected.insert("receipt_sha256", word(&hexdigest(&cited)));
    expected.insert("cell", word(&TARGET));
    expected.insert("class", word(WARM));
    expected.insert("field", word("rto"));
    expected.insert("stratum", word("recovery"));
    assert!(
        crate::python::equal(at(ticket_of(&receipt), "target"), &Value::Object(expected)),
        "{:?}",
        at(ticket_of(&receipt), "target")
    );
    let mut cells = Object::new();
    cells.insert(TARGET.as_str(), Value::Object(Object::new()));
    let mut base = Object::new();
    base.insert("envelope", ENVELOPE.clone());
    base.insert("campaign_sha256", word(&"e".repeat(64)));
    base.insert("cells", Value::Object(cells));
    let no_receipt = "the target receipt is no measurement-frame receipt with a campaign SHA-256 and \
                      cells";
    let other_cell = format!("the target receipt holds no cell {}", *TARGET);
    let cases: [(&str, ObjectEdit, &str); 4] = [
        (
            "a hit-gate receipt",
            |r| drop(r.remove("envelope")),
            no_receipt,
        ),
        (
            "no campaign digest",
            |r| drop(r.remove("campaign_sha256")),
            no_receipt,
        ),
        (
            "a non-hex campaign digest",
            |r| r.insert("campaign_sha256", word("campaign")),
            no_receipt,
        ),
        (
            "another cell",
            |r| r.insert("cells", literal(r#"{"other": {}}"#)),
            &other_cell,
        ),
    ];
    for (name, edit, reason) in cases {
        let mut held = base.clone();
        edit(&mut held);
        campaign.cite(Some(&Value::Object(held)));
        let receipt = report(&mut campaign, &records, &log);
        holds(&reasons_of(ticket_of(&receipt)), reason);
        assert_eq!(uncited(&receipt), (Value::Null, word(UNDECIDED)), "{name}");
    }
    let mut held = base;
    held.insert("cells", literal(r#"{"row": {}}"#));
    campaign.cite(Some(&Value::Object(held)));
    target_mut(&mut campaign).insert("cell", word("row"));
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(ticket_of(&receipt)),
        "the target cell row is no cell identity",
    );
    assert_eq!(uncited(&receipt), (Value::Null, word(UNDECIDED)));
    // A key that names no term adds nothing to the id, which is then the one the seven parts derive.
    let targetless = worked(&records, &[COMMIT, PATCH, BASE, PATCH]);
    holds(
        &reasons_of(&receipt),
        &format!("{ID_MISMATCH}{targetless}, the one its records and revision derive"),
    );
    let unread = campaign.file("cited.json", b"not json");
    let mut target = Object::new();
    target.insert("receipt", unread);
    target.insert("cell", word(&TARGET));
    object(&mut campaign.value).insert("target", Value::Object(target));
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(uncited(&receipt), (Value::Null, word(UNDECIDED)));
    let reference = target_mut(&mut campaign)
        .get_mut("receipt")
        .expect("the target names its receipt");
    object(reference).insert("sha256", word(&"0".repeat(64)));
    let receipt = report(&mut campaign, &records, &log);
    let reasons = reasons_of(ticket_of(&receipt));
    assert!(
        reasons
            .iter()
            .any(|reason| reason.contains("is not the file its SHA-256 names")),
        "{reasons:?}"
    );
    object(&mut campaign.value)
        .remove("target")
        .expect("the campaign cites a target");
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(ticket_of(&receipt)),
        "the revision contrast cites no campaign artifact and cell",
    );
    assert_eq!(at(ticket_of(&receipt), "verdict"), &word(UNDECIDED));
    // A campaign that names no target reads no registered target: over a commit that holds the
    // record and over one that holds none it gives that whole receipt, with no read of the record.
    // That rejects a read made for every campaign above the last targetless version, also one
    // whose result is dropped.
    let reads = Cell::new(0_u32);
    let served = [
        crate::measurement_frame::report_support::held(&records),
        pinned(&records),
    ];
    for files in served {
        let found = report_held(&mut campaign, &log, counting(files, &reads));
        assert!(
            found.as_ref() == Ok(&receipt),
            "the receipt of a campaign with no target stands whatever the commit registers"
        );
    }
    assert_eq!(reads.get(), 0, "a campaign with no target reads no record");
}

const ID_MISMATCH: &str = "the campaign id is not ";

/// `worked` is the campaign id of the pins of `records` followed by `rest`: `measure-` and the first
/// 16 hexadecimal digits of the SHA-256 of those parts joined by `/`. The cases take their expected
/// ids from it, so no expected id comes from `campaign_id` or from the support's own id.
fn worked(records: &Records, rest: &[&str]) -> String {
    let mut parts: Vec<String> = RecordKind::ALL
        .map(|kind| records.get(kind).sha256().to_string())
        .into();
    parts.extend(rest.iter().map(|part| (*part).to_owned()));
    format!("measure-{}", &hexdigest(parts.join("/").as_bytes())[..16])
}

/// `identified` writes `id` as the campaign's `campaign` member and as the value of its safety tag.
fn identified(campaign: &mut Value, id: &str) {
    object(campaign).insert("campaign", word(id));
    object(at_mut(at_mut(campaign, "safety"), "tag")).insert("value", word(id));
}

/// The reasons of `receipt` that name the campaign id.
fn id_reasons(receipt: &Value) -> Vec<String> {
    reasons_of(receipt)
        .into_iter()
        .filter(|reason| reason.starts_with(ID_MISMATCH))
        .collect()
}

/// Whether `reason` is the comparison's reason for a block off its seeded order, in that reason's
/// own form: the block named by its set, its index and its class and posture, then the order it
/// declares and the other order, which its id seeds.
fn off_order(reason: &str) -> bool {
    let Some((block, orders)) = reason.split_once(" runs ") else {
        return false;
    };
    let cell = format!(" of {WARM}/{IDLE}");
    let named = ["null", "pilot", "held-out"].iter().any(|set| {
        block
            .strip_prefix(set)
            .and_then(|rest| rest.strip_prefix(" block "))
            .and_then(|rest| rest.strip_suffix(cell.as_str()))
            .is_some_and(|index| {
                !index.is_empty() && index.bytes().all(|digit| digit.is_ascii_digit())
            })
    });
    named
        && matches!(
            orders,
            "ABBA, not its seeded order BAAB" | "BAAB, not its seeded order ABBA"
        )
}

/// What one report shows of a campaign's id, of the target its commit registers and of its blocks'
/// order: the receipt's reasons that name the campaign id, the receipt's reasons that open with
/// what the commit registers, whether a reason of the comparison names a block [`off_order`], the
/// ticket's verdict and its `merges` member as the ticket holds it, `None` where it holds none.
#[derive(Debug, PartialEq)]
struct Scheduling {
    arm: String,
    id_reasons: Vec<String>,
    registered: Vec<String>,
    off_order: bool,
    verdict: String,
    merges: Option<Value>,
}

impl Scheduling {
    fn of(arm: String, receipt: &Value) -> Self {
        let ticket = ticket_of(receipt);
        let registers = format!("commit {COMMIT} registers ");
        Self {
            arm,
            id_reasons: id_reasons(receipt),
            registered: reasons_of(receipt)
                .into_iter()
                .filter(|reason| reason.starts_with(&registers))
                .collect(),
            off_order: reasons_of(section(receipt))
                .iter()
                .any(|reason| off_order(reason)),
            verdict: string(at(ticket, "verdict")),
            merges: members(ticket).get("merges").cloned(),
        }
    }

    fn expected(
        arm: String,
        id_reasons: Vec<String>,
        registered: Vec<String>,
        off_order: bool,
        verdict: &str,
    ) -> Self {
        Self {
            arm,
            id_reasons,
            registered,
            off_order,
            verdict: verdict.to_owned(),
            merges: Some(Value::Bool(false)),
        }
    }
}

/// `relist` moves the campaign's whole blocks, inside their set, into the order `id` seeds for the
/// set's blocks of [`WARM`] and [`IDLE`]. No block's runs, arms, outcomes or evidence change.
///
/// # Panics
///
/// `relist` panics where a set holds another count of a pattern than `id` seeds for it.
fn relist(campaign: &mut Comparison, id: &str) {
    let mut left = std::mem::take(blocks_mut(campaign));
    let mut listed = Vec::with_capacity(left.len());
    let seed = Text::from(id);
    for set in ["null", "pilot", "held-out"] {
        let group = left.iter().filter(|block| *at(block, "set") == word(set));
        let counts = Counts {
            null_blocks: 0,
            blocks: u32::try_from(group.count()).expect("a set of few blocks"),
            repeats: 1,
        };
        let cell = [set, WARM, IDLE].map(Text::from);
        let plan = schedule(&seed, [&cell[0], &cell[1], &cell[2]], counts)
            .expect("the seed and the cell hold no lone surrogate");
        for slots in plan.as_chunks::<4>().0 {
            let order: String = slots.iter().map(|slot| slot.arm.name()).collect();
            let next = left
                .iter()
                .position(|block| {
                    *at(block, "set") == word(set) && *at(block, "order") == word(&order)
                })
                .expect("every id seeds a set the same count of each pattern");
            listed.push(left.remove(next));
        }
    }
    assert!(
        left.is_empty(),
        "every block stands in one of the three sets"
    );
    *blocks_mut(campaign) = listed;
}

/// The blocks of each arm stand in the order the scored campaign's id seeds, and each arm cites a
/// receipt that holds a judged entry for the cell it names, so every target resolves. The commit of
/// every arm registers the term of the scored cell, `warm-takeover/rto/all`, but for the last two
/// forms of a changed arm, whose commit registers the changed term.
///
/// The control arms keep the term: the scheduled cell, the same three words on another host, and a
/// stratum that is no phase in the place of another. Each reads the regression with no reason on the
/// id, the registered target or the order, and the two arms that name another cell cite a receipt
/// of other bytes. That rejects a judge that refuses every target, an id that hashes the receipt's
/// digest, the whole cell text or the raw stratum, and a comparison of the raw stratum with the
/// registered one.
///
/// The changed arms name another class, another field or a phase as the stratum: three terms whose
/// ids seed another order for these blocks, and none of them the term the commit registers. Each is
/// reported with the file's id left, where the receipt names the id the changed target derives, and
/// with the file's id and safety tag rewritten to that id, where no reason names the id. Both forms
/// hold a block off its seeded order, with the ticket undecided and `merges` false. That rejects an
/// id with no target, with one or two of the three words or with `all` for a phase, and a check of
/// the file's `campaign` member that seeds no order.
///
/// The third form of each changed arm moves the same blocks, inside their set, into the order the
/// changed id seeds: the listed order is the driver's declaration, so no reason names the id or a
/// block's order. In all three forms the receipt names the term the commit registers, which the
/// campaign does not name, and in the third that reason alone leaves the ticket undecided, with
/// `merges` false. That rejects a judge that reads no registered target, one that compares fewer
/// than the three words and one that reads `all` for a phase.
///
/// The fourth form is the second over a commit that registers the changed term: the id and the
/// tag rewritten, the blocks left as they were listed. No reason names the id or the registered
/// target, a block stands off its seeded order, and that reason alone leaves the ticket undecided.
/// That rejects a judge whose reason for a block off its order stays out of the ticket.
///
/// The fifth form is the third over a commit that registers the changed term. It reads the
/// regression of the blocks under the changed target with no reason on the id, the registered
/// target or the order: another term stands at a commit that registers it.
///
/// In every form the ticket's own reasons hold the registered term's reason and a block off its
/// order exactly where the receipt and the comparison hold them.
///
/// The last arm writes a target behind blocks that were scheduled with none: the campaign is built
/// to cite nothing, holds the seven-part id when its blocks are made, and then cites the scored
/// cell. The receipt names the ten-part id, a block stands off its seeded order and the ticket is
/// undecided.
#[test]
fn a_term_changed_or_added_behind_these_blocks_holds_them_off_the_order_its_id_seeds() {
    let renamed =
        |from: &str, to: &str| TARGET.replace(&format!("\"{from}\""), &format!("\"{to}\""));
    let citing = |cell: &str| {
        let (mut campaign, records, log) = scored_default(&number(regressing));
        let mut held = cited_receipt();
        let judged = at(at(&held, "cells"), &TARGET).clone();
        object(at_mut(&mut held, "cells")).insert(cell, judged);
        let cited = campaign.cite(Some(&held));
        target_mut(&mut campaign).insert("cell", word(cell));
        (campaign, records, log, cited)
    };
    let mismatch = |id: &str| format!("{ID_MISMATCH}{id}, the one its records and revision derive");
    let unnamed = format!(
        "commit {COMMIT} registers the target warm-takeover/rto/all, which the campaign does not \
         name"
    );
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    let controls = [
        ("the scheduled cell", TARGET.clone(), "recovery"),
        ("another host", renamed("h1", "h2"), "recovery"),
        (
            "another stratum that is no phase",
            renamed("recovery", "steady"),
            "steady",
        ),
    ];
    for (arm, cell, stratum) in controls {
        let (mut campaign, records, log, cited) = citing(&cell);
        let receipt = report(&mut campaign, &records, &log);
        let target = at(ticket_of(&receipt), "target");
        assert_eq!(
            (
                string(at(target, "receipt_sha256")),
                string(at(target, "cell")),
                string(at(target, "stratum")),
            ),
            (hexdigest(&cited), cell, stratum.to_owned()),
            "{arm}"
        );
        found.push(Scheduling::of(arm.to_owned(), &receipt));
        expected.push(Scheduling::expected(
            arm.to_owned(),
            Vec::new(),
            Vec::new(),
            false,
            REGRESSION,
        ));
    }
    let changed = [
        (
            "another class",
            renamed(WARM, "same-host-restart"),
            ["same-host-restart", "rto", "all"],
            r#"{"class": "same-host-restart", "field": "rto", "stratum": "all"}"#,
        ),
        (
            "another field",
            renamed("rto", "goodput"),
            [WARM, "goodput", "all"],
            r#"{"class": "warm-takeover", "field": "goodput", "stratum": "all"}"#,
        ),
        (
            "a phase as the stratum",
            renamed("recovery", "publish"),
            [WARM, "rto", "publish"],
            r#"{"class": "warm-takeover", "field": "rto", "stratum": "publish"}"#,
        ),
    ];
    // Each form of a changed arm: its name; whether the file's id and safety tag are rewritten to
    // the changed id, whether the whole blocks are relisted in the order that id seeds and whether
    // the commit registers the changed term; then what the report holds: a reason on the id, the
    // reason on the registered term, a block off its order, and the ticket's verdict.
    let forms = [
        (
            "the file's id left",
            [false, false, false],
            [true, true, true],
            UNDECIDED,
        ),
        (
            "the file's id and tag rewritten",
            [true, false, false],
            [false, true, true],
            UNDECIDED,
        ),
        (
            "the id and tag rewritten and the blocks relisted",
            [true, true, false],
            [false, true, false],
            UNDECIDED,
        ),
        (
            "the id and tag rewritten over a commit that registers the changed term",
            [true, false, true],
            [false, false, true],
            UNDECIDED,
        ),
        (
            "relisted over a commit that registers the changed term",
            [true, true, true],
            [false, false, false],
            REGRESSION,
        ),
    ];
    for (arm, cell, [class, field, stratum], record) in changed {
        for (form, [rewritten, relisted, registers], [id_named, term_named, off], verdict) in forms
        {
            let (mut campaign, records, log, _) = citing(&cell);
            let id = worked(
                &records,
                &[COMMIT, PATCH, BASE, PATCH, class, field, stratum],
            );
            if rewritten {
                identified(&mut campaign.value, &id);
            }
            if relisted {
                relist(&mut campaign, &id);
            }
            let mut files = held(&records);
            if registers {
                files.insert(Text::from(CLAIMED), record.as_bytes().to_vec());
            }
            let receipt = report_held(&mut campaign, &log, move |_, _, path| {
                Ok(files.get(path).cloned())
            })
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
            let name = format!("{arm}, {form}");
            assert_eq!(
                string(at(at(ticket_of(&receipt), "target"), "cell")),
                cell,
                "{name}"
            );
            // The ticket's own reasons hold what withholds its verdict: the registered term and
            // a block's order stand there exactly where the form expects them.
            let withheld = reasons_of(ticket_of(&receipt));
            assert_eq!(
                withheld.contains(&unnamed),
                term_named,
                "{name}: the registered term in the ticket's {withheld:?}"
            );
            assert_eq!(
                withheld.iter().any(|reason| off_order(reason)),
                off,
                "{name}: a block off its order in the ticket's {withheld:?}"
            );
            found.push(Scheduling::of(name.clone(), &receipt));
            expected.push(Scheduling::expected(
                name,
                if id_named {
                    vec![mismatch(&id)]
                } else {
                    Vec::new()
                },
                if term_named {
                    vec![unnamed.clone()]
                } else {
                    Vec::new()
                },
                off,
                verdict,
            ));
        }
    }
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::new(&records);
    campaign.full(&number(regressing), WARM);
    assert_eq!(
        string(at(&campaign.value, "campaign")),
        worked(&records, &[COMMIT, PATCH, BASE, PATCH]),
        "the blocks are scheduled under the id of no target"
    );
    campaign.cite(None);
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(
        string(at(at(ticket_of(&receipt), "target"), "cell")),
        *TARGET
    );
    let arm = "a target written behind blocks scheduled with none".to_owned();
    found.push(Scheduling::of(arm.clone(), &receipt));
    expected.push(Scheduling::expected(
        arm,
        vec![mismatch(&worked(
            &records,
            &[COMMIT, PATCH, BASE, PATCH, WARM, "rto", "all"],
        ))],
        Vec::new(),
        true,
        UNDECIDED,
    ));
    assert_eq!(found, expected);
}

/// What the registered target leaves open: a second commit can register another term, and the
/// blocks of the first then stand under it, without a hit gate of its own.
///
/// The held read answers by commit: the three records at both commits, the term of the scored cell
/// at [`COMMIT`] and `warm-takeover/goodput/all` at a second commit. The hit gate judged [`COMMIT`]
/// against [`BASE`]: the binding reads the campaign's gate file, which names that candidate, and
/// takes a passing receipt for it.
///
/// The regressing campaign of the scored cell at [`COMMIT`] holds no reason on what a commit
/// registers, that of a refused read among them: its ticket reads the regression of the blocks,
/// and `PASS` for H. That rejects a reader that answers the first commit with a refused read,
/// under which H still reads the gate's pass.
///
/// The same blocks are then reported at the second commit under the goodput cell, with the file's
/// id and safety tag rewritten to the id that commit and term derive and the whole blocks relisted
/// in the order it seeds. No reason of the receipt speaks of what a commit registers or names the
/// id, and no
/// block stands off its order: the ticket reads the regression of the blocks under the other term.
/// Its H is undecided and the gate's result names the other candidate, with `merges` false. That
/// rejects a judge that reads the record at the gate's candidate in the place of the campaign's
/// commit, which names the term of the scored cell, and a gate's pass credited to a commit the
/// gate did not judge.
#[test]
fn a_second_commit_that_registers_another_term_takes_the_blocks_without_a_gate_of_its_own() {
    use crate::hit_gate::run_support::{IDS, stand_in};
    use crate::measurement_frame::binding::hit_gate_by;
    use crate::measurement_frame::binding::tests::judged;
    use crate::measurement_frame::report_support::{GATE_JUDGE, REGISTERED, digest};
    const SECOND: &str = "dddddddddddddddddddddddddddddddddddddddd";
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let document = supported();
    let gate_file = format!(r#"{{"candidate": "{COMMIT}"}}"#);
    let reference = campaign.file("hit-gate.json", gate_file.as_bytes());
    campaign.fields().insert("hit_gate", reference);
    let mut passed = judged("pass", "i-h1", false, Some(Object::new()));
    object(&mut passed).insert("main", word(BASE));
    assert_eq!(at(&passed, "candidate"), &word(COMMIT));
    let judge = Text::from(GATE_JUDGE);
    let files = pinned(&records);
    let seams = || {
        Seams::default()
            .held(|_, commit, path| {
                let registered = if *commit == COMMIT {
                    REGISTERED
                } else if *commit == SECOND {
                    r#"{"class": "warm-takeover", "field": "goodput", "stratum": "all"}"#
                } else {
                    return Ok(None);
                };
                if *path == CLAIMED {
                    Ok(Some(registered.as_bytes().to_vec()))
                } else {
                    Ok(files.get(path).cloned())
                }
            })
            .binding(|reference, commit, hosts| {
                hit_gate_by(
                    reference,
                    commit,
                    hosts,
                    &document,
                    digest(),
                    &IDS,
                    &stand_in,
                    &judge,
                    &|_, _, _, gate, _, _, _| {
                        assert_eq!(
                            gate,
                            &literal(&gate_file),
                            "the gate judges the file that names its candidate"
                        );
                        Ok(passed.clone())
                    },
                )
            })
    };
    // The receipt's reasons on what a commit registers: those that open with the commit, and the
    // one of a refused read, which opens with the refusal's own sentence.
    let commit_reasons = |receipt: &Value| -> Vec<String> {
        reasons_of(receipt)
            .into_iter()
            .filter(|reason| {
                reason.starts_with("commit ")
                    || reason.ends_with(", so the registered target is unestablished")
            })
            .collect()
    };
    let h_of = |receipt: &Value| string(at(at(ticket_of(receipt), "members"), H));
    let receipt = campaign
        .report(&log, &document, seams())
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_eq!(commit_reasons(&receipt), Vec::<String>::new());
    assert_eq!(at(ticket_of(&receipt), "verdict"), &word(REGRESSION));
    assert_eq!(h_of(&receipt), PASS);
    object(at_mut(&mut campaign.value, "revision")).insert("commit", word(SECOND));
    let goodput = TARGET.replace(r#""rto""#, r#""goodput""#);
    let mut cited = cited_receipt();
    let entry = at(at(&cited, "cells"), &TARGET).clone();
    object(at_mut(&mut cited, "cells")).insert(goodput.as_str(), entry);
    campaign.cite(Some(&cited));
    target_mut(&mut campaign).insert("cell", word(&goodput));
    let id = worked(
        &records,
        &[SECOND, PATCH, BASE, PATCH, WARM, "goodput", "all"],
    );
    identified(&mut campaign.value, &id);
    relist(&mut campaign, &id);
    let receipt = campaign
        .report(&log, &document, seams())
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_eq!(
        string(at(at(ticket_of(&receipt), "target"), "cell")),
        goodput
    );
    assert_eq!(commit_reasons(&receipt), Vec::<String>::new());
    let arm = "the second commit".to_owned();
    assert_eq!(
        Scheduling::of(arm.clone(), &receipt),
        Scheduling::expected(arm, Vec::new(), Vec::new(), false, REGRESSION)
    );
    assert_eq!(h_of(&receipt), UNDECIDED);
    holds(
        &strings(at(at(&receipt, "hit_gate"), "reasons")),
        "the hit gate judged another candidate than the commit",
    );
}

#[test]
fn the_baseline_takes_its_place_in_the_campaign_id() {
    let records = &committed().0;
    let digests = RecordKind::ALL.map(|kind| Text::from(records.get(kind).sha256()));
    let other = "a".repeat(64);
    let joined = [
        digests
            .iter()
            .map(Text::to_string)
            .collect::<Vec<_>>()
            .join("/"),
        COMMIT.to_owned(),
        PATCH.to_owned(),
        BASE.to_owned(),
        other.clone(),
    ]
    .join("/");
    let id = campaign_id(
        [&digests[0], &digests[1], &digests[2]],
        &Text::from(COMMIT),
        &Text::from(PATCH),
        Some([&Text::from(BASE), &Text::from(other.as_str())]),
        None,
    )
    .expect("the id's parts are UTF-8");
    assert_eq!(
        id,
        Text::from(format!("measure-{}", &hexdigest(joined.as_bytes())[..16]))
    );
    let (mut campaign, records, log) = scored_default(&number(noise));
    let baseline = at_mut(&mut campaign.value, "baseline");
    object(baseline).insert("commit", word(&"d".repeat(40)));
    let reasons = reasons_of(&report(&mut campaign, &records, &log));
    assert!(
        reasons
            .iter()
            .any(|reason| reason.starts_with("the campaign id is not measure-")),
        "{reasons:?}"
    );
    let (mut campaign, records, log) = scored_default(&number(noise));
    let mismatch = "the campaign id is not ";
    let clean = reasons_of(&report(&mut campaign, &records, &log));
    assert!(
        !clean.iter().any(|reason| reason.starts_with(mismatch)),
        "{clean:?}"
    );
    object(at_mut(&mut campaign.value, "baseline")).insert("patch_sha256", word(&other));
    let pins = RecordKind::ALL.map(|kind| records.get(kind).sha256().to_string());
    let joined = [
        pins.join("/"),
        COMMIT.to_owned(),
        PATCH.to_owned(),
        BASE.to_owned(),
        other.clone(),
        WARM.to_owned(),
        "rto".to_owned(),
        "all".to_owned(),
    ]
    .join("/");
    let expected = format!("measure-{}", &hexdigest(joined.as_bytes())[..16]);
    holds(
        &reasons_of(&report(&mut campaign, &records, &log)),
        &format!("{mismatch}{expected}, the one its records and revision derive"),
    );
    // A campaign that names no target derives its id from the seven parts alone: with that id as the
    // file's and the tag's, no reason names the id.
    object(&mut campaign.value)
        .remove("target")
        .expect("the campaign cites a target");
    let targetless = worked(&records, &[COMMIT, PATCH, BASE, &other]);
    identified(&mut campaign.value, &targetless);
    let reasons = reasons_of(&report(&mut campaign, &records, &log));
    assert!(
        !reasons.iter().any(|reason| reason.starts_with(mismatch)),
        "{reasons:?}"
    );
}

/// `refused_with` reports `value` under `records`, `log` and the committed manifest with the held
/// read of `records` and a binding that panics, and asserts a refusal whose sentence holds
/// `message`.
fn refused_with(
    campaign: &mut Comparison,
    (records, log): (&Records, &Value),
    value: &Value,
    message: &str,
) {
    let seams = Seams::default()
        .holding(records)
        .binding(|_, _, _| panic!("the report refuses the campaign ahead of the hit gate"));
    let sentence = refused(
        campaign.report_value(records, log, value, manifest(), seams),
        message,
    );
    assert!(
        sentence.contains(message),
        "{message:?} stands in {sentence:?}"
    );
}

fn removed(value: &mut Value, keys: &[&str]) {
    for key in keys {
        object(value)
            .remove(key)
            .unwrap_or_else(|| panic!("the campaign holds {key}"));
    }
}

fn block_of(set: &str, posture: &str, volumes: &str) -> Value {
    literal(&format!(
        r#"{{"set": "{set}", "class": "{WARM}", "posture": "{posture}", "order": "ABBA",
            "hosts": ["h1"], "volumes": {volumes}, "positions": []}}"#
    ))
}

#[test]
fn contrast_keys_are_refused_outside_their_contrast() {
    let mut campaign = Comparison::new(&committed().0);
    let target = r#"{"receipt": {"path": "r", "sha256": "0000000000000000000000000000000000000000000000000000000000000000"}, "cell": "c"}"#;
    let types = "are off their types";
    let declares = "blocks, a calibration and a safety manifest belong to a campaign that declares a \
                    contrast";
    let cases: Vec<(&str, ValueEdit, &str)> = vec![
        (
            "a revision contrast without a baseline",
            Box::new(|v| removed(v, &["baseline"])),
            "a revision contrast names a baseline",
        ),
        (
            "a class contrast with a target",
            Box::new(|v| {
                removed(v, &["baseline"]);
                object(v).insert("contrast", word("class"));
                object(v).insert("target", literal(target));
            }),
            "a revision contrast names",
        ),
        (
            "blocks without a contrast",
            Box::new(|v| removed(v, &["contrast", "baseline", "safety", "calibration"])),
            declares,
        ),
        (
            "a safety manifest without a contrast",
            Box::new(|v| removed(v, &["contrast", "baseline", "blocks", "calibration"])),
            declares,
        ),
        (
            "an unknown contrast",
            Box::new(|v| object(v).insert("contrast", word("host"))),
            types,
        ),
        (
            "a block of an unknown set",
            Box::new(|v| list_mut(at_mut(v, "blocks")).push(block_of("confirm", IDLE, r#"["v"]"#))),
            types,
        ),
        (
            "a block of an unknown posture",
            Box::new(|v| list_mut(at_mut(v, "blocks")).push(block_of("null", "rest", r#"["v"]"#))),
            types,
        ),
        (
            "a block naming no volume",
            Box::new(|v| list_mut(at_mut(v, "blocks")).push(block_of("null", IDLE, "[]"))),
            types,
        ),
        (
            "a calibration naming no host",
            Box::new(|v| removed(at_mut(at_mut(v, "calibration"), "start"), &["host"])),
            types,
        ),
        (
            "a target naming no cell",
            Box::new(|v| {
                let mut named = literal(target);
                removed(&mut named, &["cell"]);
                object(v).insert("target", named);
            }),
            types,
        ),
    ];
    for (name, edit, message) in cases {
        let mut value = campaign.value.clone();
        edit(&mut value);
        assert_ne!(value, campaign.value, "{name} edits the campaign");
        let (records, log) = committed();
        refused_with(&mut campaign, (records, log), &value, message);
    }
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::new(&records);
    campaign.blocks("held-out", 1, &number(noise), "cold-host-loss", IDLE);
    holds(
        &reasons_of(section(&report(&mut campaign, &records, &log))),
        "held-out block 0 of cold-host-loss/idle names no class",
    );
}

fn hardware_label(receipt: &Value) -> &Value {
    at(at(at(receipt, "columns"), "hardware"), "label")
}

fn names(value: &Value) -> BTreeSet<String> {
    match value {
        Value::Object(members) => members.iter().map(|(name, _)| name.to_string()).collect(),
        Value::Array(items) => items.iter().map(string).collect(),
        other => panic!("an object or a list, not {other:?}"),
    }
}

fn order(value: &Value) -> Vec<String> {
    members(value)
        .iter()
        .map(|(name, _)| name.to_string())
        .collect()
}

fn recovery() -> (&'static str, Value) {
    ("stratum", word("recovery"))
}

#[test]
fn the_four_columns_label_hardware_and_store_and_list_every_required_row() {
    let (records, log) = committed();
    let mut campaign = Comparison::new(records);
    campaign.hit(None, &[]);
    campaign.cell("store_requests", "store", "h1", None, &[recovery()]);
    campaign.cell("cold_refill", "hardware", "h1", None, &[recovery()]);
    campaign.cell("rto", "hardware", "h1", None, &[recovery()]);
    let receipt = run_report(&mut campaign, records, log, Some(manifest()));
    let columns = at(&receipt, "columns");
    assert_eq!(order(columns), EVIDENCE);
    let label = |column: &str| at(at(columns, column), "label").clone();
    assert_eq!(
        label("hardware"),
        word("Inconclusive: platform row unsupported")
    );
    assert_eq!(
        label("store"),
        word("Conditional: no ST1 to ST8 store qualification is recorded")
    );
    assert_eq!(
        (label("model"), label("simulation")),
        (Value::Null, Value::Null)
    );
    assert_eq!(
        names(at(at(columns, "store"), "header")),
        BTreeSet::from(["c_page".to_owned()])
    );
    let simulated: BTreeSet<String> = members(&HEADER)
        .iter()
        .filter(|(_, kinds)| items(kinds).contains(&word("simulation")))
        .map(|(name, _)| name.to_string())
        .collect();
    assert_eq!(names(at(at(columns, "simulation"), "header")), simulated);
    let rows = at(at(columns, "hardware"), "rows");
    assert_eq!(order(rows), CLASSES.map(|(class, _)| class));
    let warm = members(at(rows, WARM));
    let cold = members(at(rows, COLD));
    assert_eq!(warm.get("hit_latency/idle"), Some(&word("inconclusive")));
    for stratum in ["publish", "takeover", "scan"] {
        for field in ["hit_latency", "device_read"] {
            assert_eq!(
                warm.get(&format!("{field}/{stratum}")),
                Some(&word("unrun")),
                "{field}/{stratum}"
            );
        }
    }
    assert_eq!(cold.get("cold_refill/recovery"), Some(&word("unrun")));
    assert_eq!(warm.get("cold_refill/recovery"), None);
    assert_eq!(warm.get("rto/recovery"), None);
    assert_eq!(warm.get("origin_excess/recovery"), Some(&word("unrun")));
    assert_eq!(warm.get("foreground_use/volume_iops"), Some(&word("unrun")));
    assert_eq!(warm.get("foreground_use/recovery"), None);
    let store = members(at(at(at(columns, "store"), "rows"), WARM));
    assert_eq!(
        store.iter().cloned().collect::<Vec<_>>(),
        [(Text::from("store_requests/recovery"), word("inconclusive"))]
    );
    let simulation = members(at(at(at(columns, "simulation"), "rows"), WARM));
    assert_eq!(simulation.get("cold_refill/recovery"), None);
    assert_eq!(
        simulation.get("origin_excess/recovery"),
        Some(&word("unrun"))
    );
    let sizing = at(&receipt, "sizing");
    let [sized] = items(at(sizing, "cells")) else {
        panic!("the sizing holds one cell: {sizing:?}");
    };
    assert_eq!(
        (
            at(sizing, "owner").clone(),
            identity_values(text(sized))
                .expect("the key's decode finds room")
                .get("field")
                .cloned()
        ),
        (word("shared-volume-sizing"), Some(word("store_requests")))
    );
    let receipt = run_report(&mut campaign, records, log, None);
    assert_eq!(hardware_label(&receipt), &Value::Null);
    let header = literal(r#"{"platform_row": "aarch64-r8gb-4xlarge-ebs"}"#);
    let data = samples_file(&[800; 4000], "hit", "request-weighted", 0, &[]);
    campaign.hit(Some(&data), &[("header", header)]);
    let receipt = run_report(&mut campaign, records, log, None);
    assert_eq!(
        hardware_label(&receipt),
        &word("Inconclusive: platform row unsupported")
    );
}

fn n_max(value: u64) -> (&'static str, Value) {
    let mut header = Object::new();
    header.insert("n_max", Value::Integer(value.into()));
    ("header", Value::Object(header))
}

fn repeats(receipt: &Value) -> Vec<String> {
    reasons_of(receipt)
        .into_iter()
        .filter(|reason| reason.ends_with("repeats a run identity"))
        .collect()
}

#[test]
fn cells_differing_only_in_their_n_max_column_keep_distinct_identities() {
    let (records, log) = committed();
    let mut campaign = Comparison::new(records);
    campaign.cell(
        "engine_charge",
        "hardware",
        "h1",
        Some(b"a\n"),
        &[recovery()],
    );
    campaign.cell(
        "engine_charge",
        "hardware",
        "h1",
        Some(b"a\n"),
        &[recovery(), n_max(2)],
    );
    campaign.cell("engine_charge", "model", "h1", Some(b"a\n"), &[recovery()]);
    let receipt = report(&mut campaign, records, log);
    let mut found: Vec<Value> = members(at(&receipt, "cells"))
        .iter()
        .map(|(key, _)| identity_values(key).expect("the key's decode finds room"))
        .filter(|values| values.get("evidence") == Some(&word("hardware")))
        .map(|values| {
            values
                .get("n_max")
                .cloned()
                .expect("an identity names n_max")
        })
        .collect();
    found.sort_by_key(json::line);
    assert_eq!(found, [literal("1"), literal("2")]);
    assert_eq!(repeats(&receipt), Vec::<String>::new());
    let mut repeated = Comparison::new(records);
    repeated.cell(
        "engine_charge",
        "hardware",
        "h1",
        Some(b"a\n"),
        &[recovery()],
    );
    repeated.cell(
        "engine_charge",
        "hardware",
        "h1",
        Some(b"a\n"),
        &[recovery(), n_max(1)],
    );
    assert_eq!(repeats(&report(&mut repeated, records, log)).len(), 1);
}

#[test]
fn a_per_millisecond_policy_unit_counts_as_clocked() {
    for (unit, held) in [
        ("requests/ms", 0),
        ("requests/min", 0),
        ("requests", HORIZON),
    ] {
        let edit = |policy: &mut Value| {
            let demand = object(at_mut(at_mut(policy, "outcomes"), "origin_demand"));
            demand.insert("unit", word(unit));
            let normalization = if unit == "requests" {
                Value::Null
            } else {
                word("per unit of the recovery window")
            };
            demand.insert("normalization", normalization);
        };
        let (records, log) = scored(Some(&edit), &[&warm_idle()]);
        let mut campaign = Comparison::new(&records);
        let hosts = list_mut(at_mut(&mut campaign.value, "hosts"));
        object(&mut hosts[1]).insert("clock", word("untrusted"));
        campaign.full(&number(noise), WARM);
        let receipt = report(&mut campaign, &records, &log);
        let found = at(
            at(
                entry(section(&receipt), "origin_demand", WARM, IDLE),
                "blocks",
            ),
            "held-out",
        );
        assert_eq!(found, &Value::Integer(u64::from(held).into()), "{unit}");
    }
}

#[test]
fn the_calibration_measures_one_volume_set_on_a_host_that_ran_a_block() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let unreached = "control calibration-drift is unreached: ";
    let calibration = at_mut(&mut campaign.value, "calibration");
    object(at_mut(calibration, "end")).insert("volumes", literal(r#"["vol-other"]"#));
    list_mut(safety(&mut campaign).get_mut("standing").expect("standing")).push(word("vol-other"));
    let receipt = report(&mut campaign, &records, &log);
    assert_withheld(
        &receipt,
        &format!(
            "{unreached}the calibration's start and end measured different volumes, so their \
             drift compares nothing"
        ),
    );
    let calibration = at_mut(&mut campaign.value, "calibration");
    object(at_mut(calibration, "end")).insert("volumes", literal(r#"["vol-cal"]"#));
    for phase in ["start", "end"] {
        object(at_mut(calibration, phase)).insert("host", word("ref"));
    }
    let receipt = report(&mut campaign, &records, &log);
    assert_withheld(
        &receipt,
        &format!(
            "{unreached}the calibration host ref ran no usable block, so its drift describes no \
             scored host"
        ),
    );
}

fn drift_derived(reasons: &[String]) -> bool {
    reasons
        .iter()
        .any(|reason| reason.starts_with("control calibration-drift derived"))
}

/// The drift control describes the hosts that ran usable blocks, so with none it derives nothing,
/// whether the campaign lists no block or every block it lists is missing.
#[test]
fn a_calibration_without_a_usable_block_leaves_the_drift_control_unreached() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let expected = "control calibration-drift is unreached: the campaign holds no usable block, so \
                    the calibration's drift describes no scored host";
    let clean = reasons_of(&report(&mut campaign, &records, &log));
    lacks(&clean, expected);
    assert!(drift_derived(&clean), "{clean:?}");
    let blocks = blocks_mut(&mut campaign).clone();
    let flipped: Vec<Value> = blocks
        .iter()
        .map(|block| {
            let mut block = block.clone();
            let reordered = if *at(&block, "order") == word("ABBA") {
                "BAAB"
            } else {
                "ABBA"
            };
            object(&mut block).insert("order", word(reordered));
            block
        })
        .collect();
    for (name, replaced) in [("no block", Vec::new()), ("every block missing", flipped)] {
        *blocks_mut(&mut campaign) = replaced;
        let reasons = reasons_of(&report(&mut campaign, &records, &log));
        holds(&reasons, expected);
        assert!(!drift_derived(&reasons), "{name}: {reasons:?}");
    }
}

fn calibration_values<'a>(campaign: &'a mut Comparison, phase: &str) -> &'a mut Object {
    let calibration = at_mut(&mut campaign.value, "calibration");
    object(at_mut(at_mut(calibration, phase), "values"))
}

fn terms(campaign: &mut Comparison) -> Vec<Text> {
    calibration_values(campaign, "start")
        .iter()
        .map(|(term, _)| term.clone())
        .collect()
}

fn set_term(campaign: &mut Comparison, phase: &str, term: &Text, key: &str, value: f64) {
    let values = calibration_values(campaign, phase);
    let named = values
        .get_mut(term.to_str().expect("a term is UTF-8"))
        .expect("the phase names the term");
    object(named).insert(key, Value::Float(value));
}

#[test]
fn the_calibration_drift_range_takes_the_start_interval() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let terms = terms(&mut campaign);
    for term in &terms {
        let start = calibration_values(&mut campaign, "start");
        start.insert(
            term.clone(),
            literal(r#"{"value": 100.0, "uncertainty": 10.0}"#),
        );
        let end = calibration_values(&mut campaign, "end");
        end.insert(
            term.clone(),
            literal(r#"{"value": 100.0, "uncertainty": 0.0}"#),
        );
    }
    let unreached = "control calibration-drift is unreached: the uncertainty of calibration terms";
    let joined =
        |campaign: &mut Comparison| reasons_of(&report(campaign, &records, &log)).join(" ");
    assert!(joined(&mut campaign).contains(unreached));
    for term in &terms {
        set_term(&mut campaign, "end", term, "value", 115.0);
    }
    assert!(joined(&mut campaign).contains(unreached));
    for term in &terms {
        set_term(&mut campaign, "end", term, "value", 126.0);
    }
    holds(
        &reasons_of(&report(&mut campaign, &records, &log)),
        "control calibration-drift derived 'drifted', not its declared 'stable'",
    );
    for term in &terms {
        set_term(&mut campaign, "start", term, "uncertainty", 100.0);
    }
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(at(section(&receipt), "calibration")),
        "calibration term volume_iops's start uncertainty reaches zero, so its drift is unbounded",
    );
}

fn warm_only_keys(section: &Value) -> Vec<String> {
    members(at(at(at(section, "bounds"), WARM), IDLE))
        .iter()
        .map(|(key, _)| key.to_string())
        .filter(|key| WARM_ONLY.contains(&key.split('/').next().unwrap_or_default()))
        .collect()
}

#[test]
fn a_class_contrast_bounds_no_warm_only_member_against_the_cold_arm() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::with(&records, "class", BASE, PATCH, None);
    campaign.full(&number(regressing), WARM);
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(warm_only_keys(section(&receipt)), Vec::<String>::new());
    assert!(
        members(at(at(at(section(&receipt), "bounds"), WARM), IDLE))
            .get("rto")
            .is_some()
    );
    let mut revision = Comparison::new(&records);
    revision.full(&number(regressing), WARM);
    let receipt = report(&mut revision, &records, &log);
    let mut found = warm_only_keys(section(&receipt));
    found.sort();
    assert_eq!(
        found,
        [
            "held_capacity",
            "retained_hit_recovery/50",
            "retained_hit_recovery/90",
            "retained_hit_recovery/99"
        ]
    );
}

fn first_of(campaign: &mut Comparison, set: &str) -> usize {
    blocks_mut(campaign)
        .iter()
        .position(|block| *at(block, "set") == word(set))
        .unwrap_or_else(|| panic!("the campaign holds a {set} block"))
}

fn first_outcomes(campaign: &mut Comparison, index: usize) -> &mut Object {
    let block = &mut blocks_mut(campaign)[index];
    object(at_mut(
        &mut list_mut(at_mut(block, "positions"))[0],
        "outcomes",
    ))
}

#[test]
fn a_null_or_pilot_block_missing_a_member_value_keeps_the_bound_from_deciding() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let null = first_of(&mut campaign, "null");
    let pilot = first_of(&mut campaign, "pilot");
    first_outcomes(&mut campaign, null)
        .remove("rto")
        .expect("the null position names rto");
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(ticket_of(&receipt)),
        &format!("control aa is unreached: the A/A bounds on ['{WARM}/{IDLE}/rto'] are unbounded"),
    );
    assert_eq!(
        at(at(ticket_of(&receipt), "members"), &key("rto")),
        &word(UNDECIDED)
    );
    assert_eq!(at(ticket_of(&receipt), "verdict"), &word(UNDECIDED));
    holds(
        &reasons_of(rto_of(section(&receipt))),
        &format!(
            "{} of the {HORIZON} usable null blocks hold a usable value",
            HORIZON - 1
        ),
    );
    first_outcomes(&mut campaign, null).insert("rto", Value::Float(100.0));
    first_outcomes(&mut campaign, pilot)
        .remove("rto")
        .expect("the pilot position names rto");
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(rto_of(section(&receipt))),
        "2 of the 3 usable pilot blocks hold a usable value",
    );
    assert_eq!(
        at(at(ticket_of(&receipt), "members"), &key("rto")),
        &word(UNDECIDED)
    );
}

fn noisy(kind: &str, arm: char, i: usize, slot: usize) -> f64 {
    let value = regressing(kind, arm, i, slot);
    if kind == "null" {
        value * (1.0 + 0.3 * (((i + slot) % 3) as f64 - 1.0))
    } else {
        value
    }
}

fn aa_of(bound: &str) -> Value {
    literal(&format!(
        r#"{{"{WARM}": {{"{IDLE}": {{"rto": {{"aa": {bound}, "tolerance": 0.1,
            "blocks": {{"held-out": 12}}}}}}}}}}"#
    ))
}

fn control(bounds: &Value) -> (Option<&'static str>, Vec<Text>) {
    aa_control(bounds).expect("the nested bounds read")
}

#[test]
fn a_wide_aa_bound_leaves_the_aa_control_unreached() {
    let (mut campaign, records, log) = scored_default(&number(noisy));
    let receipt = report(&mut campaign, &records, &log);
    let found: Vec<String> = reasons_of(&receipt)
        .into_iter()
        .filter(|reason| reason.starts_with("control aa"))
        .collect();
    let [reason] = &found[..] else {
        panic!("one reason of the aa control stands: {found:?}");
    };
    assert!(
        reason.contains("reach past their tolerance or hold none"),
        "{reason}"
    );
    assert_withheld(&receipt, reason);
    assert_eq!(control(&aa_of("[0.0, 0.05]")), (Some("null"), Vec::new()));
    for (bound, expected) in [
        ("[-0.05, 0.0]", "null"),
        ("[-0.05, -0.01]", "not-null"),
        ("[0.01, 0.05]", "not-null"),
    ] {
        assert_eq!(control(&aa_of(bound)).0, Some(expected), "{bound}");
    }
    assert_eq!(control(&aa_of("[-0.1, 0.1]")), (Some("null"), Vec::new()));
    let (derived, reasons) = control(&aa_of("[-0.1, 0.10000001]"));
    assert_eq!(derived, None);
    assert!(!reasons.is_empty());
}

fn cited_cell_reasons(
    campaign: &mut Comparison,
    records: &Records,
    log: &Value,
) -> (Vec<String>, (Value, Value), Vec<String>) {
    let receipt = report(campaign, records, log);
    (
        reasons_of(ticket_of(&receipt)),
        uncited(&receipt),
        id_reasons(&receipt),
    )
}

fn target_under(campaign: &Value) -> String {
    let Value::Array(mut values) = literal(&TARGET) else {
        panic!("the target key is a list");
    };
    values[0] = campaign.clone();
    json::line(&Value::Array(values))
}

/// A campaign whose policy pin stands above [`LAST_TARGETLESS`] cites a cell only as a judged entry
/// under a key that names the receipt's campaign as a nonempty text. Each row changes the support's
/// receipt, cites one cell of it and reads the row's reason in the ticket, beside a null target and
/// an undecided verdict.
///
/// The rows of [`Cited::Key`] cite the support's judged entry under [`TARGET`] with the row's first
/// value, in a receipt whose `campaign` is the row's second value or absent. A key whose campaign
/// is null, the number 7 or the empty text is no cell identity, whether the receipt's campaign is
/// absent, equal to it or another text. That rejects a comparison by equality alone, a refusal of a
/// null the receipt states that passes an absent one, a test for null alone, a test that takes any
/// text and a comparison made ahead of the text's test. No receipt reason of those rows opens with
/// the words of an id mismatch, which rejects a test of the campaign in the term that gives the id
/// its words. The row that keeps `TARGET`'s own first value against a receipt with no campaign
/// reads the comparison's sentence, which rejects a test of the receipt's campaign in the place of
/// the key's.
///
/// Behind the rows, one more citation holds the text `x` as the campaign of the key and of the
/// receipt and resolves under the regression of the blocks, which rejects a test of an id's form.
#[test]
fn a_cited_cell_must_be_a_judged_entry_of_the_receipts_campaign() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let nested = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let identity = literal(&format!(
        r#"["measure-{}", "{COMMIT}", "{PATCH}", "Graviton", ["{WARM}"], "rto", "recovery",
            "hardware", "h1", null, 1]"#,
        "0".repeat(16)
    ));
    let listed_key = json::line(&identity);
    let other = format!("measure-{}", "1".repeat(16));
    let named = word(&format!("measure-{}", "0".repeat(16)));
    let seven = Value::Integer(Integer::from(7_u64));
    let unnamed = |campaign: &Value| {
        format!(
            "the target cell {} is no cell identity",
            target_under(campaign)
        )
    };
    let (_, resolved, _) = cited_cell_reasons(&mut campaign, &records, &log);
    assert!(matches!(resolved.0, Value::Object(_)), "{resolved:?}");
    let rows = [
        (
            "an empty cell",
            Cited::Entry(TARGET.to_string(), "{}"),
            format!(
                "the target receipt holds no judged entry for cell {}",
                *TARGET
            ),
        ),
        (
            "another campaign",
            Cited::Campaign(other.clone()),
            format!(
                "the target cell names campaign measure-{}, not the receipt's {other}",
                "0".repeat(16)
            ),
        ),
        (
            "a list class",
            Cited::Entry(listed_key.clone(), r#"{"verdict": "inconclusive"}"#),
            format!("the target cell {listed_key} is no cell identity"),
        ),
        (
            "a deeply nested key",
            Cited::Nested(nested.clone()),
            format!("the target cell {nested} is no cell identity"),
        ),
        (
            "a null key campaign and no receipt campaign",
            Cited::Key(Value::Null, None),
            unnamed(&Value::Null),
        ),
        (
            "a null campaign on both sides",
            Cited::Key(Value::Null, Some(Value::Null)),
            unnamed(&Value::Null),
        ),
        (
            "the number 7 on both sides",
            Cited::Key(seven.clone(), Some(seven.clone())),
            unnamed(&seven),
        ),
        (
            "the empty text on both sides",
            Cited::Key(word(""), Some(word(""))),
            unnamed(&word("")),
        ),
        (
            "a null key campaign and a receipt that names a text",
            Cited::Key(Value::Null, Some(named.clone())),
            unnamed(&Value::Null),
        ),
        (
            "a text key campaign and no receipt campaign",
            Cited::Key(named, None),
            format!(
                "the target cell names campaign measure-{}, not the receipt's None",
                "0".repeat(16)
            ),
        ),
    ];
    for (name, cited, reason) in rows {
        let mut receipt = cited_receipt();
        let cell = match &cited {
            Cited::Campaign(campaign) => {
                object(&mut receipt).insert("campaign", word(campaign));
                TARGET.to_string()
            }
            Cited::Entry(cell, entry) => {
                object(at_mut(&mut receipt, "cells")).insert(cell.as_str(), literal(entry));
                cell.clone()
            }
            Cited::Nested(cell) => {
                let judged = literal(r#"{"verdict": "inconclusive"}"#);
                object(at_mut(&mut receipt, "cells")).insert(cell.as_str(), judged);
                cell.clone()
            }
            Cited::Key(first, held) => {
                let cell = target_under(first);
                let judged = at(at(&receipt, "cells"), &TARGET).clone();
                object(at_mut(&mut receipt, "cells")).insert(cell.as_str(), judged);
                match held {
                    Some(held) => object(&mut receipt).insert("campaign", held.clone()),
                    None => drop(object(&mut receipt).remove("campaign")),
                }
                cell
            }
        };
        campaign.cite(Some(&receipt));
        target_mut(&mut campaign).insert("cell", word(&cell));
        let (reasons, uncited, id) = if let Cited::Nested(_) = cited {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(NESTED_STACK)
                    .spawn_scoped(scope, || cited_cell_reasons(&mut campaign, &records, &log))
                    .expect("the thread of the nested key starts")
                    .join()
                    .expect("the report of the nested key returns")
            })
        } else {
            cited_cell_reasons(&mut campaign, &records, &log)
        };
        holds(&reasons, &reason);
        assert_eq!(uncited, (Value::Null, word(UNDECIDED)), "{name}");
        if let Cited::Key(..) = cited {
            assert_eq!(id, Vec::<String>::new(), "{name}");
        }
    }
    let cell = target_under(&word("x"));
    let mut receipt = cited_receipt();
    let judged = at(at(&receipt, "cells"), &TARGET).clone();
    object(at_mut(&mut receipt, "cells")).insert(cell.as_str(), judged);
    object(&mut receipt).insert("campaign", word("x"));
    campaign.cite(Some(&receipt));
    target_mut(&mut campaign).insert("cell", word(&cell));
    let (_, (target, verdict), id) = cited_cell_reasons(&mut campaign, &records, &log);
    let found = match &target {
        Value::Null => None,
        target => Some(string(at(target, "cell"))),
    };
    assert_eq!(
        (found, verdict, id),
        (Some(cell), word(REGRESSION), Vec::new()),
        "the text x on both sides"
    );
}

enum Cited {
    Campaign(String),
    Entry(String, &'static str),
    Nested(String),
    Key(Value, Option<Value>),
}

fn no_judged_entry(cell: &str) -> String {
    format!("the target receipt holds no judged entry for cell {cell}")
}

fn no_cell_identity(cell: &str) -> String {
    format!("the target cell {cell} is no cell identity")
}

fn kind_unadmitted(field: &str, kind: &str) -> String {
    format!("field {field} admits no {kind} evidence; a column credits only its own kind")
}

/// The reasons of `reasons` that have the form of a citation problem on a cell: a sentence on the
/// target cell, which is the identity's or the campaign's, the sentence of an entry that is not
/// judged, and the sentence of a kind its field does not admit, whatever cell, field or kind each
/// names. A case that compares this list with one sentence holds the ticket to that sentence and
/// to none of the others.
fn citation_problems(reasons: &[String]) -> Vec<String> {
    reasons
        .iter()
        .filter(|reason| {
            reason.starts_with("the target cell ")
                || reason.starts_with("the target receipt holds no judged entry for cell ")
                || (reason.starts_with("field ")
                    && reason.ends_with(" evidence; a column credits only its own kind"))
        })
        .cloned()
        .collect()
}

/// A revision contrast of `records` built to cite `cell`, over the regressing blocks of
/// [`Comparison::full`] on [`WARM`].
fn citing(records: &Records, cell: &str) -> Comparison {
    let mut campaign = Comparison::with(records, "revision", BASE, PATCH, Some(cell));
    campaign.full(&number(regressing), WARM);
    campaign
}

/// Under a policy pin above [`LAST_TARGETLESS`], a target whose key and receipt pass the other
/// checks resolves on an entry that holds a listed verdict and a listed evidence kind, and on no
/// other entry of the same receipt. Such an entry resolves only where the frame the campaign is
/// judged under defines the key's field, as a field or as a stage, and its term of that name
/// admits the entry's kind and the evidence word of the key.
///
/// One report holds four cells of class [`WARM`]: `bind_rate` with hardware evidence, a field no
/// frame term names; `rto` with simulation evidence, a kind the frame's `rto` does not admit; `rto`
/// with hardware evidence; and `origin_demand` with simulation evidence, which that field admits.
/// All four entries read `inconclusive`, and the third is the entry the support's
/// [`cited_receipt`] holds. A campaign built for each key over regressing blocks then cites that key
/// in the whole receipt.
///
/// The first two targets are null: the ticket is undecided and names the entry as not judged. The
/// last two resolve, and the ticket reads the regression of the blocks. That rejects a test of the
/// entry's verdict alone, under which all four resolve; one that excludes `inconclusive`, which
/// refuses the last two; one of the key's evidence word, which the first two pass; one of the key's
/// field against the frame's fields, which the second passes; and one for `hardware` alone, which
/// refuses the fourth.
///
/// The entry's own kind decides beside its verdict. Each further row writes one entry of a verdict
/// and a kind, and no other member, under a key of that receipt. Under the third key, whose field
/// `rto` admits `hardware` alone, an entry of the kind `hardware` resolves with each of the four
/// listed verdicts; an entry of an unlisted kind or of the verdict `unrun` is not judged; and an
/// entry of the kind `model`, `simulation` or `store` with a listed verdict is refused with the
/// sentence of a kind its field does not admit. Under the first key, an entry of a listed verdict
/// and kind is refused as no cell identity, since the frame defines no `bind_rate`. Under the
/// second key, whose evidence word `simulation` the frame's `rto` does not admit, an entry of the
/// kind `hardware` is refused with that sentence for the key's word. Under the fourth key, of
/// `origin_demand` with the word `simulation`, an entry of the kind `hardware` resolves, as an
/// entry of the kind `simulation` does: the term admits both, and the key's word and the entry's
/// kind are each held to the frame's term and are not compared with each other. A key of `rto`
/// whose evidence word is a null, over an entry of the kind `hardware`, is refused with the same
/// sentence, which writes the word as `None`: no term admits a word that is no text. That rejects
/// a test of the entry's whole member set, a kind test that takes any text, a kind test that
/// replaces the verdict's, a test that takes `inconclusive` alone, a citation that asks the frame
/// for none of the key's field, the entry's kind and the key's evidence word, and a comparison of
/// the entry's kind with the key's evidence word. Of the forms [`citation_problems`] reads, each
/// row holds the ticket to one sentence and no other, or to none where the target resolves.
///
/// Two of the rows the frame refuses, the `bind_rate` key and the `model` entry under the `rto`
/// key, are cited again in a copy of their receipt that names another campaign. The ticket reads
/// the sentence of the campaign's comparison and neither sentence of the frame, so both tests of
/// the frame stand behind that comparison. Each of the six rows the frame refuses is cited once
/// more by a fresh campaign of records whose policy states version 6, and resolves under the
/// regression of the blocks, so the frame's tests belong to a later pin.
///
/// Each citing campaign names the term of its own key, `warm-takeover`, the key's field and `idle`,
/// and its commit registers that term, so the citation alone decides each outcome. A campaign
/// pinned at 6 reads no registered target.
#[test]
fn a_target_resolves_on_an_entry_of_a_listed_verdict_and_evidence_kind_alone() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let whole = |version: u64| Value::Integer(Integer::from(version));
    let sixth = |policy: &mut Value| {
        object(policy).insert("version", whole(6));
    };
    let (six, six_log) = scored(Some(&sixth), &[&warm_idle()]);
    let (files, six_files) = (held(&records), held(&six));
    let registered = |field: &str| match field {
        "bind_rate" => r#"{"class": "warm-takeover", "field": "bind_rate", "stratum": "idle"}"#,
        "rto" => r#"{"class": "warm-takeover", "field": "rto", "stratum": "idle"}"#,
        "origin_demand" => {
            r#"{"class": "warm-takeover", "field": "origin_demand", "stratum": "idle"}"#
        }
        other => panic!("no arm cites a cell of the field {other}"),
    };
    let mut judged = Comparison::new(&records);
    let pairs = [
        ("bind_rate", "hardware", false),
        ("rto", "simulation", false),
        ("rto", "hardware", true),
        ("origin_demand", "simulation", true),
    ];
    for (field, kind, _) in pairs {
        judged.cell(field, kind, "h1", None, &[]);
    }
    let held = report(&mut judged, &records, &log);
    let cells = members(at(&held, "cells"));
    let part = |key: &Text, name: &str| {
        string(
            identity_values(key)
                .expect("the key's decode finds room")
                .get(name)
                .expect("a cell key holds every identity value"),
        )
    };
    let mut keys = HashMap::new();
    for (key, entry) in cells.iter() {
        assert_eq!(at(entry, "verdict"), &word("inconclusive"), "{key}");
        keys.insert((part(key, "field"), part(key, "evidence")), key.to_string());
    }
    let listed: BTreeSet<(String, String)> = pairs
        .iter()
        .map(|(field, kind, _)| ((*field).to_owned(), (*kind).to_owned()))
        .collect();
    assert_eq!(keys.keys().cloned().collect::<BTreeSet<_>>(), listed);
    assert_eq!(
        cells.len(),
        pairs.len(),
        "each cell has an entry of its own"
    );
    let key_of = |field: &str, kind: &str| keys[&(field.to_owned(), kind.to_owned())].clone();
    assert_eq!(
        json::line(at(at(&held, "cells"), &key_of("rto", "hardware"))),
        json::line(at(at(&cited_receipt(), "cells"), &TARGET)),
        "the support's judged entry is the one a report writes"
    );
    // What one citation gives: the cell of the ticket's target, `None` for a null target, the
    // ticket's verdict and its citation problems. `files` are the held files of the records the
    // campaign was built from, and `log` their log.
    let outcome = |campaign: &mut Comparison,
                   (files, log): (&HashMap<Text, Vec<u8>>, &Value),
                   cited: &Value,
                   cell: &str,
                   field: &str| {
        campaign.cite(Some(cited));
        target_mut(campaign).insert("cell", word(cell));
        let mut files = files.clone();
        files.insert(Text::from(CLAIMED), registered(field).as_bytes().to_vec());
        let receipt = report_held(campaign, log, move |_, _, path| {
            Ok(files.get(path).cloned())
        })
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
        let (target, verdict) = uncited(&receipt);
        let target = match &target {
            Value::Null => None,
            target => Some(string(at(target, "cell"))),
        };
        let problems = citation_problems(&reasons_of(ticket_of(&receipt)));
        (target, string(&verdict), problems)
    };
    let resolved = |cell: &str| (Some(cell.to_owned()), REGRESSION.to_owned(), Vec::new());
    let refused = |problem: String| (None, UNDECIDED.to_owned(), vec![problem]);
    let own = (&files, &log);
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (field, kind, resolves) in pairs {
        let cell = key_of(field, kind);
        let name = format!("the report's entry for {field} with {kind} evidence");
        found.push((
            name.clone(),
            outcome(&mut citing(&records, &cell), own, &held, &cell, field),
        ));
        expected.push((
            name,
            if resolves {
                resolved(&cell)
            } else {
                refused(no_judged_entry(&cell))
            },
        ));
    }
    let of_kind = |kind: &str| format!(r#"{{"evidence": "{kind}", "verdict": "inconclusive"}}"#);
    let judged = of_kind("hardware");
    // The report's receipt with `entry` as the whole entry of `cell`.
    let marked = |cell: &str, entry: &str| {
        let mut copy = held.clone();
        object(at_mut(&mut copy, "cells")).insert(cell, literal(entry));
        copy
    };
    let bind = key_of("bind_rate", "hardware");
    let simulated = key_of("rto", "simulation");
    let demanded = key_of("origin_demand", "simulation");
    // The `rto` key of the report with a null in the place of its evidence word.
    let unworded = key_of("rto", "hardware").replace(r#""hardware""#, "null");
    let simulation = of_kind("simulation");
    let rows = [
        (
            &bind,
            "bind_rate",
            "hardware",
            &judged,
            Some(no_cell_identity(&bind)),
        ),
        (
            &simulated,
            "rto",
            "simulation",
            &judged,
            Some(kind_unadmitted("rto", "simulation")),
        ),
        (&demanded, "origin_demand", "simulation", &judged, None),
        (&demanded, "origin_demand", "simulation", &simulation, None),
        (
            &unworded,
            "rto",
            "null",
            &judged,
            Some(kind_unadmitted("rto", "None")),
        ),
    ];
    for (cell, field, kind, entry, problem) in rows {
        let name = format!("{entry} under the key of {field} with {kind} evidence");
        let copy = marked(cell, entry);
        found.push((
            name.clone(),
            outcome(&mut citing(&records, cell), own, &copy, cell, field),
        ));
        expected.push((name, problem.map_or_else(|| resolved(cell), refused)));
    }
    let cell = key_of("rto", "hardware");
    let mut campaign = citing(&records, &cell);
    let unjudged = Some(no_judged_entry(&cell));
    let unadmitted = |kind: &str| Some(kind_unadmitted("rto", kind));
    let entries = [
        (of_kind("model"), unadmitted("model")),
        (of_kind("simulation"), unadmitted("simulation")),
        (judged.clone(), None),
        (of_kind("store"), unadmitted("store")),
        (
            r#"{"evidence": "hardware", "verdict": "pass"}"#.to_owned(),
            None,
        ),
        (
            r#"{"evidence": "hardware", "verdict": "fail"}"#.to_owned(),
            None,
        ),
        (
            r#"{"evidence": "hardware", "verdict": "handoff"}"#.to_owned(),
            None,
        ),
        (of_kind("bench"), unjudged.clone()),
        (
            r#"{"evidence": "hardware", "verdict": "unrun"}"#.to_owned(),
            unjudged,
        ),
    ];
    for (entry, problem) in entries {
        let copy = marked(&cell, &entry);
        found.push((
            entry.clone(),
            outcome(&mut campaign, own, &copy, &cell, "rto"),
        ));
        expected.push((entry, problem.map_or_else(|| resolved(&cell), refused)));
    }
    assert_eq!(found, expected);
    // The rows the frame refuses: the key, its field, the key's evidence word and the entry under
    // the key.
    let unframed = [
        (&bind, "bind_rate", "hardware", judged.clone()),
        (&cell, "rto", "hardware", of_kind("model")),
        (&cell, "rto", "hardware", of_kind("simulation")),
        (&cell, "rto", "hardware", of_kind("store")),
        (&simulated, "rto", "simulation", judged.clone()),
        (&unworded, "rto", "null", judged.clone()),
    ];
    let other = format!("measure-{}", "1".repeat(16));
    for (cell, field, kind, entry) in &unframed[..2] {
        let arm = format!(
            "{entry} under the key of {field} with {kind} evidence, in a receipt of another campaign"
        );
        // The key is a JSON list whose first value is its campaign.
        let named = string(&items(&literal(cell))[0]);
        let mismatch = format!("the target cell names campaign {named}, not the receipt's {other}");
        let mut copy = marked(cell, entry);
        object(&mut copy).insert("campaign", word(&other));
        assert_eq!(
            outcome(&mut citing(&records, cell), own, &copy, cell, field),
            refused(mismatch),
            "{arm}"
        );
    }
    for (cell, field, kind, entry) in &unframed {
        let arm = format!(
            "{entry} under the key of {field} with {kind} evidence, cited under a pin of 6"
        );
        let mut earlier = citing(&six, cell);
        assert_eq!(
            at(at(&earlier.value, "policy"), "version"),
            &whole(6),
            "{arm}: the campaign's pin"
        );
        let copy = marked(cell, entry);
        assert_eq!(
            outcome(&mut earlier, (&six_files, &six_log), &copy, cell, field),
            resolved(cell),
            "{arm}"
        );
    }
}

/// A target that the frame refuses still gives the campaign's id its term. A campaign built and
/// scheduled for [`TARGET`] cites, in a copy of the support's receipt, a key of the field
/// `bind_rate` and the stratum `idle` over an entry of a listed verdict and kind. Its file's id
/// and safety tag are rewritten to the id that [`worked`] gives for `warm-takeover`, `bind_rate`
/// and `idle`, its whole blocks are relisted in the order that id seeds, and its commit registers
/// that term.
///
/// The target is null, and of the forms [`citation_problems`] reads the ticket holds the identity
/// sentence alone:
/// the frame defines no `bind_rate`. No reason names the campaign's id, what the commit holds or
/// registers, or a block's order: the key names a term, so the id takes its class, field and
/// stratum though the citation refuses it. That rejects a look-up of the frame's terms inside
/// `term`, and a report that drops a refused target's words on the way to the id. The campaign is
/// built for another key since [`Comparison::with`] takes its own id through `term`.
#[test]
fn a_target_the_frame_does_not_define_still_gives_the_campaign_id_its_term() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let cell = TARGET
        .replace(r#""rto""#, r#""bind_rate""#)
        .replace(r#""recovery""#, r#""idle""#);
    let mut marked = cited_receipt();
    object(at_mut(&mut marked, "cells")).insert(
        cell.as_str(),
        literal(r#"{"evidence": "hardware", "verdict": "inconclusive"}"#),
    );
    campaign.cite(Some(&marked));
    target_mut(&mut campaign).insert("cell", word(&cell));
    let id = worked(
        &records,
        &[COMMIT, PATCH, BASE, PATCH, WARM, "bind_rate", IDLE],
    );
    identified(&mut campaign.value, &id);
    relist(&mut campaign, &id);
    let mut files = held(&records);
    files.insert(
        Text::from(CLAIMED),
        br#"{"class": "warm-takeover", "field": "bind_rate", "stratum": "idle"}"#.to_vec(),
    );
    let receipt = report_held(&mut campaign, &log, move |_, _, path| {
        Ok(files.get(path).cloned())
    })
    .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    let arm = "the bind_rate key".to_owned();
    assert_eq!(
        Scheduling::of(arm.clone(), &receipt),
        Scheduling::expected(arm, Vec::new(), Vec::new(), false, UNDECIDED)
    );
    let on_commit: Vec<String> = reasons_of(&receipt)
        .into_iter()
        .filter(|reason| reason.starts_with("commit "))
        .collect();
    assert_eq!(on_commit, Vec::<String>::new());
    let ticket = ticket_of(&receipt);
    assert_eq!(
        (at(ticket, "target"), citation_problems(&reasons_of(ticket))),
        (&Value::Null, vec![no_cell_identity(&cell)])
    );
}

/// `ticket_citing` cites `cell` of `receipt` in `campaign`, as [`Comparison::cite`] takes a
/// receipt, reports the campaign and returns what the ticket of that report holds: whether the
/// `cell` text of the ticket's target is `cell`, with `None` for a null target, then the bound
/// verdict and the reasons. The campaign is judged under the records it was built from; `records`
/// are those records, for the held reads, and `log` their log. Where `record` is `Some`, the held
/// read serves it as the target the campaign's commit registers, in the place of the support's
/// own record. It requires the `rto` member of
/// the campaign's blocks to regress and the campaign's report to hold no reason that opens with
/// the words of an id mismatch, [`ID_MISMATCH`], and names `row` where either fails.
fn ticket_citing(
    campaign: &mut Comparison,
    receipt: &Value,
    cell: &str,
    (records, log): (&Records, &Value),
    row: &str,
    record: Option<&str>,
) -> (Option<bool>, String, Vec<String>) {
    campaign.cite(Some(receipt));
    target_mut(campaign).insert("cell", word(cell));
    let judged = match record {
        Some(record) => {
            let mut files = held(records);
            files.insert(Text::from(CLAIMED), record.as_bytes().to_vec());
            report_held(campaign, log, move |_, _, path| {
                Ok(files.get(path).cloned())
            })
            .unwrap_or_else(|refusal| panic!("{row}: the campaign reports: {refusal}"))
        }
        None => report(campaign, records, log),
    };
    let ticket = ticket_of(&judged);
    assert_eq!(
        string(at(at(ticket, "members"), "warm-takeover/idle/rto")),
        "UNACCEPTABLE_REGRESSION",
        "{row}: the rto member of the blocks"
    );
    assert_eq!(
        id_reasons(&judged),
        Vec::<String>::new(),
        "{row}: the reasons on the campaign's id"
    );
    let target = match at(ticket, "target") {
        Value::Null => None,
        target => Some(string(at(target, "cell")) == cell),
    };
    (target, string(at(ticket, "verdict")), reasons_of(ticket))
}

/// Under a policy pin above [`LAST_TARGETLESS`], a target whose key, entry and campaign pass the
/// other checks resolves only where the citing frame does not exclude the key's class for the
/// key's field: the frame's row classes do not name the field without the class, and the field is
/// no warm-only one under the cold class.
///
/// One report writes the cells, each with hardware evidence at the stratum `recovery`, and every
/// entry holds the kind `hardware` and the verdict `inconclusive`. A campaign built for each key
/// over regressing blocks then cites that key in the whole receipt. The rows exercise the frame's
/// `comparison.row_classes` for the field it lists under each class and for a field and a stage it
/// does not list, and the warm-only fields under the cold class and under a warm class. A refused
/// target is null: the
/// ticket is undecided and names the key as no cell identity. A resolved target names the cell
/// the campaign cited, and the ticket reads the regression of the blocks.
///
/// Each refused key is cited twice more. In a copy of the receipt that names another campaign the
/// ticket reads the sentence of the campaign's comparison and not the identity's, so the class's
/// test stands behind that comparison. Under records whose policy states version 6, a fresh
/// campaign resolves the same key in the original receipt, so the test belongs to a later pin.
///
/// One more citation holds the side of the receipt's writer. A report under those records of
/// version 6 writes a `cold_refill` cell of the class `warm-takeover`, and a campaign pinned at 7
/// that cites that receipt's key reads a null target and the identity sentence, so the test reads
/// a receipt whatever policy it was written under.
///
/// Two last citations change the kind of one entry of the first receipt. The entry under the
/// `detection` key of `warm-takeover`, a stage that admits `hardware` alone, is cited with the
/// kind `simulation`: the target is null and the ticket holds the sentence of a kind the field
/// does not admit, alone of the forms [`citation_problems`] reads, so a stage's kinds are asked
/// as a field's are. The entry under the `cold_refill` key of `warm-takeover`, a class the frame
/// excludes for that field, is cited with the kind `model`, which `cold_refill` does not admit:
/// the ticket holds the identity sentence, alone of those forms, so the class is asked ahead of
/// the kind.
///
/// The commit of each campaign pinned at 7 registers the term of the key it cites, the row's
/// class, its field and `all`, also in the rows that are refused, so the citation alone decides
/// each of those outcomes. A campaign pinned at 6 reads no registered target.
#[test]
fn a_target_resolves_under_a_class_the_frame_measures_its_field_with_alone() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut judged = Comparison::new(&records);
    // The field or stage, the class, whether a target under a pin above 6 resolves there, and
    // the record that registers the row's term.
    let rows = [
        (
            "cold_refill",
            "warm-takeover",
            false,
            r#"{"class": "warm-takeover", "field": "cold_refill", "stratum": "all"}"#,
        ),
        (
            "cold_refill",
            "same-host-restart",
            false,
            r#"{"class": "same-host-restart", "field": "cold_refill", "stratum": "all"}"#,
        ),
        (
            "cold_refill",
            "volume-loss-control",
            true,
            r#"{"class": "volume-loss-control", "field": "cold_refill", "stratum": "all"}"#,
        ),
        (
            "rto",
            "volume-loss-control",
            true,
            r#"{"class": "volume-loss-control", "field": "rto", "stratum": "all"}"#,
        ),
        (
            "detection",
            "warm-takeover",
            true,
            r#"{"class": "warm-takeover", "field": "detection", "stratum": "all"}"#,
        ),
        (
            "retained_hit_recovery",
            "volume-loss-control",
            false,
            r#"{"class": "volume-loss-control", "field": "retained_hit_recovery", "stratum": "all"}"#,
        ),
        (
            "held_capacity",
            "volume-loss-control",
            false,
            r#"{"class": "volume-loss-control", "field": "held_capacity", "stratum": "all"}"#,
        ),
        (
            "retained_hit_recovery",
            "warm-takeover",
            true,
            r#"{"class": "warm-takeover", "field": "retained_hit_recovery", "stratum": "all"}"#,
        ),
        (
            "held_capacity",
            "same-host-restart",
            true,
            r#"{"class": "same-host-restart", "field": "held_capacity", "stratum": "all"}"#,
        ),
    ];
    for (field, class, _, _) in rows {
        let placed = [("class", word(class)), ("stratum", word("recovery"))];
        judged.cell(field, "hardware", "h1", None, &placed);
    }
    let held = report(&mut judged, &records, &log);
    let cells = members(at(&held, "cells"));
    assert_eq!(cells.len(), rows.len(), "each cell has an entry of its own");
    let mut keys = HashMap::new();
    for (key, entry) in cells.iter() {
        let key = key.to_string();
        assert_eq!(
            (at(entry, "evidence"), at(entry, "verdict")),
            (&word("hardware"), &word("inconclusive")),
            "{key}"
        );
        let [class, field, stratum] = words_of(&key).map(|part| part.to_string());
        keys.insert((class, field, stratum), key);
    }
    assert_eq!(keys.len(), rows.len(), "each key names a term of its own");
    let version = |campaign: &Comparison| at(at(&campaign.value, "policy"), "version").clone();
    let whole = |version: u64| Value::Integer(Integer::from(version));
    let sixth = |policy: &mut Value| {
        object(policy).insert("version", whole(6));
    };
    let (six, six_log) = scored(Some(&sixth), &[&warm_idle()]);
    let other = format!("measure-{}", "1".repeat(16));
    let (mut found, mut expected, mut refused) = (Vec::new(), Vec::new(), Vec::new());
    for (field, class, resolves, record) in rows {
        let row = format!("{field} under {class}");
        let triple = (class.to_owned(), field.to_owned(), "recovery".to_owned());
        let cell = keys
            .get(&triple)
            .unwrap_or_else(|| panic!("{row}: the report wrote no such key"))
            .clone();
        let unnamed = format!("the target cell {cell} is no cell identity");
        let mut campaign = citing(&records, &cell);
        assert_eq!(version(&campaign), whole(7), "{row}: the campaign's pin");
        let (target, verdict, reasons) = ticket_citing(
            &mut campaign,
            &held,
            &cell,
            (&records, &log),
            &row,
            Some(record),
        );
        found.push((row.clone(), target, verdict, reasons.contains(&unnamed)));
        expected.push(if resolves {
            let verdict = "UNACCEPTABLE_REGRESSION".to_owned();
            (row, Some(true), verdict, false)
        } else {
            refused.push((row.clone(), cell, unnamed, campaign, record));
            (row, None, "INCONCLUSIVE".to_owned(), true)
        });
    }
    assert_eq!(found, expected);
    for (row, cell, unnamed, mut campaign, record) in refused {
        let arm = format!("{row}, in a receipt of another campaign");
        // The key is a JSON list whose first value is its campaign.
        let own = string(&items(&literal(&cell))[0]);
        let mismatch = format!("the target cell names campaign {own}, not the receipt's {other}");
        let mut copy = held.clone();
        object(&mut copy).insert("campaign", word(&other));
        let (target, verdict, reasons) = ticket_citing(
            &mut campaign,
            &copy,
            &cell,
            (&records, &log),
            &arm,
            Some(record),
        );
        assert_eq!(
            (
                target,
                verdict.as_str(),
                reasons.contains(&mismatch),
                reasons.contains(&unnamed)
            ),
            (None, "INCONCLUSIVE", true, false),
            "{arm}"
        );
        let arm = format!("{row}, cited under a pin of 6");
        let mut earlier = citing(&six, &cell);
        assert_eq!(version(&earlier), whole(6), "{arm}: the campaign's pin");
        let (target, verdict, reasons) =
            ticket_citing(&mut earlier, &held, &cell, (&six, &six_log), &arm, None);
        assert_eq!(
            (target, verdict.as_str(), reasons.contains(&unnamed)),
            (Some(true), "UNACCEPTABLE_REGRESSION", false),
            "{arm}"
        );
    }
    let arm = "cold_refill under warm-takeover, in a receipt written under version 6";
    let mut writer = Comparison::new(&six);
    let placed = [
        ("class", word("warm-takeover")),
        ("stratum", word("recovery")),
    ];
    writer.cell("cold_refill", "hardware", "h1", None, &placed);
    let written = report(&mut writer, &six, &six_log);
    assert_eq!(
        at(at(&written, "policy"), "version"),
        &whole(6),
        "{arm}: the receipt's own pin"
    );
    let mut written_keys = members(at(&written, "cells"))
        .iter()
        .map(|(key, _)| key.to_string());
    let (Some(cell), None) = (written_keys.next(), written_keys.next()) else {
        panic!("{arm}: the receipt holds one cell");
    };
    let unnamed = format!("the target cell {cell} is no cell identity");
    let mut campaign = citing(&records, &cell);
    assert_eq!(version(&campaign), whole(7), "{arm}: the campaign's pin");
    let (target, verdict, reasons) = ticket_citing(
        &mut campaign,
        &written,
        &cell,
        (&records, &log),
        arm,
        Some(r#"{"class": "warm-takeover", "field": "cold_refill", "stratum": "all"}"#),
    );
    assert_eq!(
        (target, verdict.as_str(), reasons.contains(&unnamed)),
        (None, "INCONCLUSIVE", true),
        "{arm}"
    );
    // The key and the registering record of a row, and the report's receipt with the kind of
    // one entry changed.
    let row_of = |field: &str, class: &str| {
        let (.., record) = rows
            .iter()
            .find(|(named, under, ..)| (*named, *under) == (field, class))
            .unwrap_or_else(|| panic!("the rows hold {field} under {class}"));
        let triple = (class.to_owned(), field.to_owned(), "recovery".to_owned());
        (keys[&triple].clone(), *record)
    };
    let of_kind = |cell: &str, kind: &str| {
        let mut copy = held.clone();
        object(at_mut(at_mut(&mut copy, "cells"), cell)).insert("evidence", word(kind));
        copy
    };
    let arms = [
        (
            "detection under warm-takeover, over an entry of the kind simulation",
            row_of("detection", "warm-takeover"),
            "simulation",
            kind_unadmitted("detection", "simulation"),
        ),
        (
            "cold_refill under warm-takeover, over an entry of the kind model",
            row_of("cold_refill", "warm-takeover"),
            "model",
            no_cell_identity(&row_of("cold_refill", "warm-takeover").0),
        ),
    ];
    for (arm, (cell, record), kind, problem) in arms {
        let (target, verdict, reasons) = ticket_citing(
            &mut citing(&records, &cell),
            &of_kind(&cell, kind),
            &cell,
            (&records, &log),
            arm,
            Some(record),
        );
        assert_eq!(
            (target, verdict.as_str(), citation_problems(&reasons)),
            (None, "INCONCLUSIVE", vec![problem]),
            "{arm}"
        );
    }
}

/// Above [`LAST_TARGETLESS`], the frame that decides whether a target's field is defined, and
/// which kinds its term admits, is the one [`cited`] is given: the frame the citing campaign is
/// judged under. No other frame decides: not the one the cited receipt was written under, and
/// not the committed record. The cited receipt's own policy version decides nothing either.
///
/// One report under the committed frame, and under records whose policy states version 6, writes
/// four cells of class [`WARM`]: `rto` and the stage `detection` with hardware evidence,
/// `origin_demand` with simulation evidence, and `bind_rate`, whose entry holds no kind. The
/// receipt states version 6 as its policy. Each row cites one cell of that receipt, or of a copy
/// that changes one entry, in two direct calls of [`cited`]: under the committed frame and under
/// a copy of it with one edit. The target, and so the bytes cited, is the same in both calls.
///
/// The `origin_demand` entry resolves under the committed frame, whose term admits `simulation`,
/// and reads the sentence of a kind its field does not admit where the term is cut to `hardware`.
/// Under the same key an entry of the kind `hardware` resolves under the committed frame, whose
/// term admits both kinds, and reads that sentence for the key's evidence word `simulation` where
/// the term is cut to `hardware`. The `rto` entry resolves under the committed frame and is no
/// cell identity where the fields hold no `rto`. An entry of the kind `hardware` under the
/// `bind_rate` key is no cell identity under the committed frame and resolves where the fields
/// hold a `bind_rate` that admits `hardware`. That rejects a test that reads the frame the cited
/// receipt names or that receipt's columns, one that reads the committed record, one that holds a
/// table of its own, and one that goes by the policy version of the cited receipt in the place of
/// the citing campaign's.
///
/// The last edit gives the frame a field `detection` that admits `simulation` beside the stage
/// `detection`, which admits `hardware`. Under either frame the report's `detection` entry
/// resolves, and the same entry with the kind `simulation` reads the sentence of a kind its
/// field does not admit: for a name both tables hold, the stage's kinds decide. That rejects a
/// look-up that reads the fields first.
#[test]
fn a_target_is_held_to_the_terms_of_the_frame_the_campaign_is_judged_under() {
    let whole = |version: u64| Value::Integer(Integer::from(version));
    let sixth = |policy: &mut Value| {
        object(policy).insert("version", whole(6));
    };
    let (records, log) = scored(Some(&sixth), &[&warm_idle()]);
    let mut judged = Comparison::new(&records);
    let listed = [
        ("rto", "hardware"),
        ("detection", "hardware"),
        ("origin_demand", "simulation"),
        ("bind_rate", "hardware"),
    ];
    for (field, kind) in listed {
        judged.cell(field, kind, "h1", None, &[]);
    }
    let held = report(&mut judged, &records, &log);
    assert_eq!(
        at(at(&held, "policy"), "version"),
        &whole(6),
        "the policy version the cited receipt states"
    );
    let mut keys = HashMap::new();
    for (key, entry) in members(at(&held, "cells")).iter() {
        let field = string(
            identity_values(key)
                .expect("the key's decode finds room")
                .get("field")
                .expect("a cell key holds every identity value"),
        );
        let kind = members(entry).get("evidence").cloned();
        keys.insert(field, (key.to_string(), kind));
    }
    let marked: Vec<(&str, Option<Value>)> = listed
        .iter()
        .map(|(field, _)| (*field, keys[*field].1.clone()))
        .collect();
    assert_eq!(
        marked,
        [
            ("rto", Some(word("hardware"))),
            ("detection", Some(word("hardware"))),
            ("origin_demand", Some(word("simulation"))),
            ("bind_rate", None),
        ],
        "the kind a report under the committed frame writes into each entry"
    );
    let key_of = |field: &str| keys[field].0.clone();
    // The target that cites `cell` in the receipt, written to the file `name`.
    let target_of = |name: &str, receipt: &Value, cell: &str| {
        let mut target = Object::new();
        let data = json::line(receipt).into_bytes();
        target.insert("receipt", judged.file(name, &data));
        target.insert("cell", word(cell));
        Value::Object(target)
    };
    let mut bound = held.clone();
    object(at_mut(&mut bound, "cells")).insert(
        key_of("bind_rate").as_str(),
        literal(r#"{"evidence": "hardware", "verdict": "inconclusive"}"#),
    );
    let mut simulated = held.clone();
    object(at_mut(
        at_mut(&mut simulated, "cells"),
        &key_of("detection"),
    ))
    .insert("evidence", word("simulation"));
    let mut worded = held.clone();
    object(at_mut(
        at_mut(&mut worded, "cells"),
        &key_of("origin_demand"),
    ))
    .insert("evidence", word("hardware"));
    let committed = records.get(RecordKind::Frame).document();
    let edited = |edit: &dyn Fn(&mut Object)| {
        let mut frame = committed.clone();
        edit(object(at_mut(&mut frame, "fields")));
        frame
    };
    let hardware_alone = literal(r#"["hardware"]"#);
    let narrowed = edited(&|fields| {
        object(fields.get_mut("origin_demand").expect("the frame's field"))
            .insert("evidence", hardware_alone.clone());
    });
    let without = edited(&|fields| {
        drop(fields.remove("rto").expect("the frame's field"));
    });
    let widened = edited(&|fields| {
        let term = fields.get("rto").expect("the frame's field").clone();
        assert_eq!(at(&term, "evidence"), &hardware_alone);
        fields.insert("bind_rate", term);
    });
    let doubled = edited(&|fields| {
        let mut term = fields
            .get("origin_demand")
            .expect("the frame's field")
            .clone();
        object(&mut term).insert("evidence", literal(r#"["simulation"]"#));
        fields.insert("detection", term);
    });
    assert_eq!(
        at(at(at(committed, "stages"), "detection"), "evidence"),
        &hardware_alone,
        "the committed stage admits hardware alone"
    );
    let resolves = |field: &str| -> Result<String, String> { Ok(key_of(field)) };
    let unnamed = |field: &str| -> Result<String, String> { Err(no_cell_identity(&key_of(field))) };
    let unadmitted =
        |field: &str, kind: &str| -> Result<String, String> { Err(kind_unadmitted(field, kind)) };
    // The cell's field, the receipt, then the edited frame with the outcome under the
    // committed frame and the outcome under the edited one.
    let rows = [
        (
            "origin_demand",
            &held,
            ("origin_demand cut to hardware", &narrowed),
            resolves("origin_demand"),
            unadmitted("origin_demand", "simulation"),
        ),
        (
            "origin_demand",
            &worded,
            ("origin_demand cut to hardware", &narrowed),
            resolves("origin_demand"),
            unadmitted("origin_demand", "simulation"),
        ),
        (
            "rto",
            &held,
            ("rto taken out of the fields", &without),
            resolves("rto"),
            unnamed("rto"),
        ),
        (
            "bind_rate",
            &bound,
            ("bind_rate added as a field that admits hardware", &widened),
            unnamed("bind_rate"),
            resolves("bind_rate"),
        ),
        (
            "detection",
            &held,
            (
                "detection added as a field that admits simulation",
                &doubled,
            ),
            resolves("detection"),
            resolves("detection"),
        ),
        (
            "detection",
            &simulated,
            (
                "detection added as a field that admits simulation",
                &doubled,
            ),
            unadmitted("detection", "simulation"),
            unadmitted("detection", "simulation"),
        ),
    ];
    let outcome = |target: &Value, frame: &Value| {
        cited(target, Some(frame))
            .unwrap_or_else(|refusal| panic!("the citation is judged: {refusal}"))
            .map(|citation| string(citation.get("cell").expect("a citation names its cell")))
            .map_err(|problem| problem.to_string())
    };
    for (index, (field, receipt, (edit, frame), under_committed, under_edited)) in
        rows.into_iter().enumerate()
    {
        let target = target_of(&format!("cited-{index}.json"), receipt, &key_of(field));
        let kind = at(at(at(receipt, "cells"), &key_of(field)), "evidence");
        let row = format!("the {field} key over an entry of the kind {}", string(kind));
        assert_eq!(
            outcome(&target, committed),
            under_committed,
            "{row}, under the committed frame"
        );
        assert_eq!(outcome(&target, frame), under_edited, "{row}, with {edit}");
    }
}

fn cited_target(cls: &str, field: &str, stratum: &str) -> Value {
    let mut target = Object::new();
    target.insert("class", word(cls));
    target.insert("field", word(field));
    target.insert("stratum", word(stratum));
    Value::Object(target)
}

fn high_mut<'a>(bounds: &'a mut Value, member: &str) -> &'a mut Value {
    let entry = at_mut(at_mut(at_mut(bounds, WARM), IDLE), member);
    &mut list_mut(at_mut(entry, "bound"))[1]
}

fn improved(bounds: &Value, target: &Value) -> Vec<String> {
    improvement(bounds, target)
        .expect("the bounds and the target read")
        .iter()
        .map(Text::to_string)
        .collect()
}

fn improving(set: &str, arm: char, i: usize, slot: usize) -> f64 {
    let value = noise(set, arm, i, slot);
    if set == "held-out" && arm == 'B' {
        value * 0.5
    } else {
        value
    }
}

#[test]
fn the_target_improvement_reads_its_own_class_field_and_posture() {
    let unimproved = format!(
        "the target's rto on {WARM} holds no upper bound below zero, so the candidate shows no \
         measured improvement"
    );
    let (mut faster, records, log) = scored_default(&number(improving));
    let receipt = report(&mut faster, &records, &log);
    assert!(
        matches!(at(ticket_of(&receipt), "target"), Value::Object(_)),
        "{receipt:?}"
    );
    lacks(&reasons_of(ticket_of(&receipt)), &unimproved);
    let (mut campaign, records, log) = scored_default(&number(noise));
    let receipt = report(&mut campaign, &records, &log);
    holds(&reasons_of(ticket_of(&receipt)), &unimproved);
    let mut bounds = at(section(&receipt), "bounds").clone();
    *high_mut(&mut bounds, "rto") = Value::Float(-0.01);
    let target = || cited_target(WARM, "rto", "recovery");
    assert_eq!(improved(&bounds, &target()), Vec::<String>::new());
    for (cited, reason) in [
        (
            cited_target("same-host-restart", "rto", "recovery"),
            "no bound covers the target's rto on same-host-restart/recovery, so no improvement is \
             measured"
                .to_owned(),
        ),
        (
            cited_target(WARM, "store_requests", "recovery"),
            format!(
                "no bound covers the target's store_requests on {WARM}/recovery, so no improvement \
                 is measured"
            ),
        ),
        (
            cited_target(WARM, "rto", "publish"),
            format!(
                "no bound covers the target's rto on {WARM}/publish, so no improvement is measured"
            ),
        ),
    ] {
        assert_eq!(improved(&bounds, &cited), [reason]);
    }
    assert_eq!(
        improved(&bounds, &cited_target(WARM, "rto", IDLE)),
        Vec::<String>::new()
    );
    *high_mut(&mut bounds, "rto") = Value::Float(0.0);
    assert_eq!(improved(&bounds, &target()).len(), 1);
    assert_eq!(improved(&bounds, &cited_target(WARM, "rto", IDLE)).len(), 1);
    *high_mut(&mut bounds, &format!("{RETAINED}/50")) = Value::Float(-0.01);
    assert_eq!(
        improved(&bounds, &cited_target(WARM, RETAINED, "recovery")).len(),
        1
    );
    for level in [90, 99] {
        *high_mut(&mut bounds, &format!("{RETAINED}/{level}")) = Value::Float(-0.01);
    }
    assert_eq!(
        improved(&bounds, &cited_target(WARM, RETAINED, "recovery")),
        Vec::<String>::new()
    );
}

#[test]
fn each_validity_source_alone_withholds_a_regression() {
    let reserved = |policy: &mut Value| {
        object(policy).insert("foreground_reservation", Value::Null);
    };
    let (mut campaign, records, log) =
        scored_campaign(&number(regressing), Some(&reserved), &[&warm_idle()]);
    assert_withheld(&report(&mut campaign, &records, &log), RESERVATION);
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let pilot = first_of(&mut campaign, "pilot");
    let position = &mut list_mut(at_mut(&mut blocks_mut(&mut campaign)[pilot], "positions"))[0];
    object(at_mut(position, "evidence")).insert("sha256", word(&"0".repeat(64)));
    let receipt = report(&mut campaign, &records, &log);
    let found: Vec<String> = reasons_of(section(&receipt))
        .into_iter()
        .filter(|reason| reason.starts_with("pilot block 0"))
        .collect();
    let [reason] = &found[..] else {
        panic!("one reason names pilot block 0: {found:?}");
    };
    assert_withheld(&receipt, reason);
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let version = json::line(at(at(&campaign.value, "policy"), "version"));
    let registered = format!(
        "commit {COMMIT} does not hold policy version {version}, so nothing shows it preceded the \
         runs"
    );
    lacks(
        &reasons_of(ticket_of(&report(&mut campaign, &records, &log))),
        &registered,
    );
    let mut files: HashMap<Text, Vec<u8>> = held(&records);
    files
        .remove(&Text::from(format!("{RECORDS_PATH}/policy.json")))
        .expect("the held read serves the policy record");
    let seams = Seams::default()
        .held(move |_, _, path| Ok(files.get(path).cloned()))
        .pair(passing_gate());
    let receipt = campaign
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_withheld(&receipt, &registered);
}

/// A campaign whose id takes its target stands only where its commit registers the target's term.
/// Each row reports the regressing scored campaign, whose target names `warm-takeover/rto/all`,
/// over a held read that answers for the record of the registered target as the row states. The
/// receipt holds the row's reason, the ticket holds it too and is undecided while rto still bounds
/// as a regression, the hit gate's result holds the report's sentence for an unestablished
/// registration, and the report read the record once, at the campaign's commit.
///
/// A commit with no record and a refused read each withhold the verdict, which rejects absence or
/// a failed read taken as nothing to check. A record off its form registers no target: bytes that
/// are no JSON, a list, a missing member, a fourth member, a member that is no text, an empty
/// text, a stratum that is neither a phase nor `all`, and a repeated member whose last value
/// names the campaign's field. That rejects a failed parse taken as nothing to check, a reader
/// that keeps the last of two repeated members and a reader that projects the record's stratum
/// as it projects the key's. A record of an unknown class, of another field or of a phase is a
/// record of another term, which the reason names as the record spells it.
///
/// The controls: the registered term with its members in another order and a line feed behind
/// them reads the regression with no reason on the commit and no such sentence of the gate, which
/// rejects a comparison of bytes; and a read that faults ends the report with that fault.
///
/// The campaign then gains one hit-latency cell whose samples a run of the gate binds. Over the
/// registered term the cell holds that run and its summary, and over a commit with no record it
/// holds neither. With the gate's sentence, that rejects a reason that stands in the receipt and
/// the ticket and is kept out of what demotes the gate and unbinds its samples.
#[test]
fn a_commit_that_does_not_register_the_target_s_term_withholds_a_regression() {
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let files = pinned(&records);
    let malformed = format!(
        "commit {COMMIT} holds a verification/measurement/claimed-improvement.json that is not \
         one object of a class, a field and a stratum, so it registers no target"
    );
    let another = |term: &str| {
        format!("commit {COMMIT} registers the target {term}, which the campaign does not name")
    };
    type Answer = Result<Option<&'static str>, Refusal>;
    let rows: Vec<(&str, Answer, String)> = vec![
        (
            "no record",
            Ok(None),
            format!(
                "commit {COMMIT} holds no verification/measurement/claimed-improvement.json, so \
                 it registers no target"
            ),
        ),
        (
            "a refused read",
            Err(Refusal::refused(Text::from("the read refuses"))),
            "the read refuses, so the registered target is unestablished".to_owned(),
        ),
        (
            "bytes that are no JSON",
            Ok(Some("not json")),
            malformed.clone(),
        ),
        ("a list", Ok(Some("[]")), malformed.clone()),
        (
            "no stratum",
            Ok(Some(r#"{"class": "warm-takeover", "field": "rto"}"#)),
            malformed.clone(),
        ),
        (
            "a fourth member",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": "rto", "stratum": "all", "receipt": "r"}"#,
            )),
            malformed.clone(),
        ),
        (
            "a field that is no text",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": 7, "stratum": "all"}"#,
            )),
            malformed.clone(),
        ),
        (
            "an empty class",
            Ok(Some(r#"{"class": "", "field": "rto", "stratum": "all"}"#)),
            malformed.clone(),
        ),
        (
            "a stratum that is neither a phase nor all",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": "rto", "stratum": "recovery"}"#,
            )),
            malformed.clone(),
        ),
        (
            "a repeated field whose last value is the campaign's",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": "goodput", "field": "rto", "stratum": "all"}"#,
            )),
            malformed,
        ),
        (
            "an unknown class",
            Ok(Some(
                r#"{"class": "unknown", "field": "rto", "stratum": "all"}"#,
            )),
            another("unknown/rto/all"),
        ),
        (
            "another field",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": "goodput", "stratum": "all"}"#,
            )),
            another("warm-takeover/goodput/all"),
        ),
        (
            "a phase as the stratum",
            Ok(Some(
                r#"{"class": "warm-takeover", "field": "rto", "stratum": "publish"}"#,
            )),
            another("warm-takeover/rto/publish"),
        ),
    ];
    // The held read of one report: `answer` for the record of the registered target, which it
    // counts and holds to the campaign's commit, and the three records at any other path.
    let reads = Cell::new(0_u32);
    let answering = |answer: &Answer| {
        let answer = answer.clone();
        let (files, reads) = (&files, &reads);
        move |_: &Sources, commit: &Text, path: &Text| {
            if *path != "verification/measurement/claimed-improvement.json" {
                return Ok(files.get(path).cloned());
            }
            assert!(
                *commit == COMMIT,
                "the record is read at the campaign's commit"
            );
            reads.set(reads.get() + 1);
            answer
                .clone()
                .map(|bytes| bytes.map(|bytes| bytes.as_bytes().to_vec()))
        }
    };
    let demoted = "the campaign's registration or id is unestablished, so the hit gate's samples \
                   bind nothing and its verdict decides nothing";
    let gate_reasons = |receipt: &Value| strings(at(at(receipt, "hit_gate"), "reasons"));
    for (name, answer, reason) in &rows {
        reads.set(0);
        let receipt = report_held(&mut campaign, &log, answering(answer))
            .unwrap_or_else(|refusal| panic!("{name}: the campaign reports: {refusal}"));
        assert_eq!(reads.get(), 1, "{name}: one read of the record");
        holds(&reasons_of(&receipt), reason);
        assert_withheld(&receipt, reason);
        holds(&gate_reasons(&receipt), demoted);
    }
    reads.set(0);
    let reordered = "{\"stratum\": \"all\", \"field\": \"rto\", \"class\": \"warm-takeover\"}\n";
    let receipt = report_held(&mut campaign, &log, answering(&Ok(Some(reordered))))
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_eq!(reads.get(), 1, "one read of the record");
    let named: Vec<String> = reasons_of(&receipt)
        .into_iter()
        .filter(|reason| reason.starts_with("commit "))
        .collect();
    assert_eq!(named, Vec::<String>::new());
    assert_eq!(at(ticket_of(&receipt), "verdict"), &word(REGRESSION));
    lacks(&gate_reasons(&receipt), demoted);
    let fault = Refusal::fault(Text::from("the read faults"));
    let ended = report_held(&mut campaign, &log, answering(&Err(fault.clone())));
    assert!(
        ended == Err(fault),
        "a fault of the record's read is the report's own"
    );
    let cell = campaign.hit(None, &[]);
    let registered = r#"{"class": "warm-takeover", "field": "rto", "stratum": "all"}"#;
    for (answer, binds) in [(Ok(Some(registered)), true), (Ok(None), false)] {
        let seams = Seams::default().held(answering(&answer)).pair(bound(&cell));
        let receipt = campaign
            .report(&log, &supported(), seams)
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
        for key in ["run", "summary"] {
            assert_eq!(
                members(only(&receipt)).get(key).is_some(),
                binds,
                "{key} of the bound cell where the commit's record reads {answer:?}"
            );
        }
    }
}

#[test]
fn the_comparison_states_that_its_values_are_declarations() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::with(&records, "class", BASE, PATCH, None);
    campaign.full(&number(noise), WARM);
    let receipt = report(&mut campaign, &records, &log);
    assert_eq!(at(section(&receipt), "declared"), &word(DECLARED));
    let withheld = strings(at(at(&receipt, "ranking"), "withheld"));
    holds(&withheld, AA_DERIVED);
    holds(&withheld, DRIFT_DERIVED);
}

#[test]
fn the_hardware_column_label_stays_for_a_null_unknown_or_off_type_platform_row() {
    let (records, log) = committed();
    for row in [
        "null",
        r#""riscv-ebs""#,
        r#"["x86_64-nitro-ebs"]"#,
        r#"{"row": 1}"#,
    ] {
        let mut campaign = Comparison::new(records);
        object(at_mut(&mut campaign.value, "header")).insert("platform_row", literal(row));
        let receipt = report(&mut campaign, records, log);
        assert_eq!(
            hardware_label(&receipt),
            &word("Inconclusive: platform row unsupported"),
            "{row}"
        );
    }
    let mut header = at(&Comparison::new(records).value, "header").clone();
    object(&mut header).insert("platform_row", word("riscv-ebs"));
    let gaps = hardware_gaps(&header, at(&supported(), "platforms")).expect("the header reads");
    assert_eq!(
        gaps,
        [Text::from(
            "platform row 'riscv-ebs' is not in the manifest, so no block bound decides"
        )]
    );
}

#[test]
fn one_pilot_block_and_an_oversized_block_are_named() {
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut campaign = Comparison::with(&records, "revision", BASE, PATCH, Some(&TARGET));
    campaign.blocks("null", HORIZON, &number(noise), WARM, IDLE);
    campaign.blocks("pilot", 1, &number(noise), WARM, IDLE);
    campaign.blocks("held-out", HORIZON, &number(regressing), WARM, IDLE);
    campaign.cite(None);
    let receipt = report(&mut campaign, &records, &log);
    holds(
        &reasons_of(rto_of(section(&receipt))),
        "fewer than two exact pilot contrasts size the floor",
    );
    assert_eq!(
        at(at(ticket_of(&receipt), "members"), &key("rto")),
        &word(UNDECIDED)
    );
    let mut oversized = campaign.value.clone();
    let first = &mut list_mut(at_mut(&mut oversized, "blocks"))[0];
    let positions = list_mut(at_mut(first, "positions"));
    positions.push(positions[0].clone());
    refused_with(
        &mut campaign,
        (&records, &log),
        &oversized,
        "are off their types",
    );
}

const RETAINED_ABSENT: [&str; 8] = [
    "hosts",
    "hit_gate",
    "cells",
    "outcomes",
    "columns",
    "ranking",
    "sizing",
    "comparison",
];

/// A campaign whose own policy pin stands at or below [`LAST_TARGETLESS`] derives its id from seven
/// parts though it names a target, whatever the target's key holds, so it reads `retained` under a
/// later policy and is judged under its own. That rejects a derivation that takes the target under
/// every policy version, and one that reads the version of the records' policy where the campaign's
/// own pin decides.
///
/// The commit of every report holds no record of a registered target, and no report reads one:
/// each expectation stands over that commit. That rejects a registered target required under every
/// policy version, or from the last targetless version on.
#[test]
fn a_campaign_under_the_first_versions_is_retained_and_not_rejudged() {
    let (records, log) = committed();
    assert!(
        matches!(
            at(records.get(RecordKind::Policy).document(), "version"),
            Value::Integer(version) if *version <= Integer::from(LAST_TARGETLESS)
        ),
        "when policy advances, build this legacy case from separate earlier records and log; do \
         not raise the constant"
    );
    let mut campaign = Comparison::new(records);
    campaign.cite(None);
    identified(
        &mut campaign.value,
        &worked(records, &[COMMIT, PATCH, BASE, PATCH]),
    );
    let value = campaign.value.clone();
    // The same campaign under a target key whose field holds a lone surrogate, which no id hashes.
    let unhashable = TARGET.replace(r#""rto""#, r#""\ud800""#);
    let mut surrogate = value.clone();
    object(at_mut(&mut surrogate, "target")).insert("cell", word(&unhashable));
    let calls = Cell::new(0_u32);
    let reads = Cell::new(0_u32);
    let gate = passing_gate();
    let seams = || {
        Seams::default()
            .held(counting(pinned(records), &reads))
            .binding(|_, _, _| {
                calls.set(calls.get() + 1);
                Ok(gate.clone())
            })
    };
    for (relogged, relog) in [
        build(None, None, Some(&next_version), true),
        build(
            Some(&next_version),
            Some(&next_version),
            Some(&next_version),
            true,
        ),
    ] {
        for value in [&value, &surrogate] {
            let receipt = campaign
                .report_value(&relogged, &relog, value, manifest(), seams())
                .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
            assert_eq!(calls.get(), 0, "the retained campaign reaches no hit gate");
            assert_eq!(at(&receipt, "verdict"), &word("retained"));
            for key in RETAINED_ABSENT {
                assert!(
                    members(&receipt).get(key).is_none(),
                    "{key} stands in {receipt:?}"
                );
            }
        }
    }
    let judged = campaign
        .report_value(records, log, &value, manifest(), seams())
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_ne!(at(&judged, "verdict"), &word("retained"));
    assert!(calls.get() > 0, "the judged campaign reaches the hit gate");
    for key in RETAINED_ABSENT {
        assert!(
            members(&judged).get(key).is_some(),
            "{key} stands in the judged receipt"
        );
    }
    assert_eq!(id_reasons(&judged), Vec::<String>::new());
    let judged = campaign
        .report_value(records, log, &surrogate, manifest(), seams())
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_eq!(id_reasons(&judged), Vec::<String>::new());
    holds(
        &reasons_of(ticket_of(&judged)),
        &format!("the target receipt holds no cell {unhashable}"),
    );
    assert_eq!(
        reads.get(),
        0,
        "a campaign under the last targetless version reads no registered target"
    );
}

/// A campaign keeps the id of its own policy version under a later policy: one registered under a
/// version above [`LAST_TARGETLESS`] reads `retained` with the ten-part id while its target's
/// receipt is absent, over a commit that registers its target's term, `warm-takeover/rto/all`.
/// With the target's field changed and the scheduled id kept, it reads `inconclusive` with two
/// reasons: the one that names the id the changed field derives, then the one that names the term
/// the commit registers. That rejects a derivation that takes the target only while the campaign's
/// policy is the records'.
///
/// Three more campaigns each read `inconclusive` with one reason alone, so none of them is
/// retained. For the changed field under the id and the safety tag it derives, the reason names
/// the registered term, which rejects a registration held against the id alone. The first campaign
/// over a commit that holds no record names the missing record, which rejects a reason that a
/// ticket alone carries, since this receipt holds none. For a target whose key `row` names no
/// term, under the seven-part id that such a key derives, the reason names the registered term as
/// well, which rejects a check that passes over a key with no term.
///
/// The decode of the target's key stands ahead of the `retained` return. Under the limit the plain
/// campaign reads `retained`, so the limit alone refuses nothing of this report, and the campaign
/// whose key is padded past the limit returns the marked refusal. With room the padded key names
/// the same term: under the one campaign digest that the support supplies to every call, its
/// receipt equals the plain one. That rejects a refusal raised only behind the return for another
/// policy, and a failed reservation read as a key with no term, which reads `inconclusive` with a
/// reason on the id.
///
/// The read and the parse of the registered target stand ahead of that return as well. A record
/// that repeats a member of U+007F, three eighths of the limit long, parses in requests under the
/// limit, and the printed form of that member would take one above it: under the limit the campaign
/// reads `inconclusive` with the one reason of a record off its form. That rejects a reader that
/// words the repeated member it then drops, which ends the process there. A record padded so that
/// its parse asks for one reservation above the limit returns the marked refusal and no receipt
/// under the limit, and with room, where it holds a fourth member, the reason of a record off its
/// form. That rejects a failed reservation of the parse read as a record off its form.
#[test]
fn a_retained_campaign_keeps_the_target_in_the_id_of_its_own_policy_version() {
    let twice = |policy: &mut Value| {
        next_version(policy);
        next_version(policy);
    };
    let (own, mut log) = build(None, None, Some(&next_version), true);
    let (later, _) = build(None, None, Some(&twice), true);
    let Value::Array(entries) = at_mut(&mut log, RecordKind::Policy.name()) else {
        panic!("the log lists the policy versions");
    };
    entries.push(pin(&later, RecordKind::Policy).expect("a built record holds its version"));
    let mut campaign = Comparison::with(&own, "revision", BASE, PATCH, Some(&TARGET));
    let absent = campaign.dir().join("absent.json");
    let mut reference = Object::new();
    reference.insert(
        "path",
        word(absent.to_str().expect("a scratch path is UTF-8")),
    );
    reference.insert("sha256", word(&"0".repeat(64)));
    let mut target = Object::new();
    target.insert("receipt", Value::Object(reference));
    target.insert("cell", word(&TARGET));
    object(&mut campaign.value).insert("target", Value::Object(target));
    identified(
        &mut campaign.value,
        &worked(&own, &[COMMIT, PATCH, BASE, PATCH, WARM, "rto", "all"]),
    );
    let value = campaign.value.clone();
    let mut reported = |value: &Value| {
        let seams = Seams::default()
            .holding(&own)
            .binding(|_, _, _| panic!("a campaign under an earlier policy reaches no hit gate"));
        campaign
            .report_value(&later, &log, value, manifest(), seams)
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"))
    };
    assert_eq!(at(&reported(&value), "verdict"), &word("retained"));
    let mut renamed = value.clone();
    let goodput = TARGET.replace(r#""rto""#, r#""goodput""#);
    object(at_mut(&mut renamed, "target")).insert("cell", word(&goodput));
    let receipt = reported(&renamed);
    assert_eq!(at(&receipt, "verdict"), &word("inconclusive"));
    let changed = worked(&own, &[COMMIT, PATCH, BASE, PATCH, WARM, "goodput", "all"]);
    let unnamed = format!(
        "commit {COMMIT} registers the target warm-takeover/rto/all, which the campaign does not \
         name"
    );
    assert_eq!(
        reasons_of(&receipt),
        [
            format!("{ID_MISMATCH}{changed}, the one its records and revision derive"),
            unnamed.clone()
        ]
    );
    let mut rewritten = renamed.clone();
    identified(&mut rewritten, &changed);
    let mut unkeyed = value.clone();
    object(at_mut(&mut unkeyed, "target")).insert("cell", word("row"));
    identified(&mut unkeyed, &worked(&own, &[COMMIT, PATCH, BASE, PATCH]));
    for (arm, value) in [
        ("the changed field under its own id", &rewritten),
        ("a key that names no term", &unkeyed),
    ] {
        let receipt = reported(value);
        assert_eq!(
            (string(at(&receipt, "verdict")), reasons_of(&receipt)),
            ("inconclusive".to_owned(), vec![unnamed.clone()]),
            "{arm}"
        );
    }
    let files = pinned(&own);
    let seams = Seams::default()
        .held(move |_, _, path| Ok(files.get(path).cloned()))
        .binding(|_, _, _| panic!("a campaign under an earlier policy reaches no hit gate"));
    let receipt = campaign
        .report_value(&later, &log, &value, manifest(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    assert_eq!(
        (string(at(&receipt, "verdict")), reasons_of(&receipt)),
        (
            "inconclusive".to_owned(),
            vec![format!(
                "commit {COMMIT} holds no verification/measurement/claimed-improvement.json, so \
                 it registers no target"
            )]
        ),
        "no record at the commit"
    );
    let mut padded = value.clone();
    object(at_mut(&mut padded, "target")).insert("cell", word(&padded_key(&TARGET)));
    let seams = || {
        Seams::default()
            .holding(&own)
            .binding(|_, _, _| panic!("a campaign under an earlier policy reaches no hit gate"))
    };
    let (fitting, unfit, roomy) = (seams(), seams(), seams());
    let plain = limited(UNFIT_LIMIT, || {
        campaign.report_value(&later, &log, &value, manifest(), fitting)
    });
    let Ok(plain) = plain else {
        panic!("the plain campaign is reported under the limit");
    };
    assert_eq!(at(&plain, "verdict"), &word("retained"));
    let unfit = limited(UNFIT_LIMIT, || {
        campaign.report_value(&later, &log, &padded, manifest(), unfit)
    });
    match unfit {
        Err(refusal) => assert!(
            refusal == Refusal::unfit(),
            "the refusal is the marked fault with no sentence"
        ),
        Ok(_) => panic!("a receipt where the decode of the target's key finds no room"),
    }
    let roomy = campaign.report_value(&later, &log, &padded, manifest(), roomy);
    assert!(
        roomy.as_ref() == Ok(&plain),
        "with room the padded key gives the plain campaign's retained receipt"
    );
    let off_form = format!(
        "commit {COMMIT} holds a verification/measurement/claimed-improvement.json that is not \
         one object of a class, a field and a stratum, so it registers no target"
    );
    let serving = |record: Vec<u8>| {
        let mut files = pinned(&own);
        files.insert(Text::from(CLAIMED), record);
        Seams::default()
            .held(move |_, _, path| Ok(files.get(path).cloned()))
            .binding(|_, _, _| panic!("a campaign under an earlier policy reaches no hit gate"))
    };
    let withheld = |found: Result<Value, Refusal>, arm: &str| {
        let receipt =
            found.unwrap_or_else(|refusal| panic!("{arm}: the campaign reports: {refusal}"));
        assert_eq!(
            (string(at(&receipt, "verdict")), reasons_of(&receipt)),
            ("inconclusive".to_owned(), vec![off_form.clone()]),
            "{arm}"
        );
    };
    let member = "\u{7f}".repeat(UNFIT_LIMIT * 3 / 8);
    let repeating = serving(format!(r#"{{"{member}": 0, "{member}": 0}}"#).into_bytes());
    let found = limited(UNFIT_LIMIT, || {
        campaign.report_value(&later, &log, &value, manifest(), repeating)
    });
    withheld(
        found,
        "a repeated member of three eighths of the limit, under the limit",
    );
    let record = padded_object(
        r#"{"class": "warm-takeover", "field": "rto", "stratum": "all"}"#,
        "pad",
    )
    .into_bytes();
    let (tight, roomy) = (serving(record.clone()), serving(record));
    let found = limited(UNFIT_LIMIT, || {
        campaign.report_value(&later, &log, &value, manifest(), tight)
    });
    assert!(
        found == Err(Refusal::unfit()),
        "a record whose parse finds no room ends the report with the marked fault"
    );
    let found = campaign.report_value(&later, &log, &value, manifest(), roomy);
    withheld(found, "the padded record with room");
}

/// A campaign reads `retained` only where the policy record at its commit states the version its pin
/// names. Each arm pins a log entry whose version the held record does not state, with the log's
/// versions in a row and its last entry the loaded record's pin, each held blob under its pinned
/// digest and the file's id the one its pin derives: a pin of 7 over a record that states 6, a pin of
/// 5 over a record that states 7, and a pin of 7 over a record that states none. Each reads
/// `inconclusive` with that one reason. That rejects a judge that takes the pin's label alone. The
/// retention case holds the control, a held record that states its pin's version.
#[test]
fn a_pin_whose_version_the_held_policy_record_does_not_state_is_not_retained() {
    let (six, six_log) = policy_at(6);
    let (seven, _) = policy_at(7);
    let (eight, _) = policy_at(8);
    let digest = |records: &Records| records.get(RecordKind::Policy).sha256().to_owned();
    let entry = |version: u64, sha256: &str| {
        let mut entry = Object::new();
        entry.insert("version", Value::Integer(Integer::from(version)));
        entry.insert("sha256", word(sha256));
        Value::Object(entry)
    };
    let policies = |log: &mut Value, edit: &dyn Fn(&mut Vec<Value>)| {
        edit(list_mut(at_mut(log, RecordKind::Policy.name())));
    };
    let mut unversioned = six.get(RecordKind::Policy).document().clone();
    object(&mut unversioned)
        .remove("version")
        .expect("the policy states its version");
    let unversioned = json::dump(&unversioned).into_bytes();
    let frame_and_statistics =
        [RecordKind::Frame, RecordKind::Statistics].map(|kind| six.get(kind).sha256().to_owned());
    let ten_parts = [COMMIT, PATCH, BASE, PATCH, WARM, "rto", "all"];
    // A log that names version 7 over the digest `sha256` ahead of the loaded version 8.
    let later_log = |sha256: &str| {
        let mut log = six_log.clone();
        policies(&mut log, &|entries| {
            entries.push(entry(7, sha256));
            entries
                .push(pin(&eight, RecordKind::Policy).expect("a built record holds its version"));
        });
        log
    };
    // A log that names version 5 over the digest of the record that states 7, under version 6.
    let mut earlier_log = six_log.clone();
    policies(&mut earlier_log, &|entries| {
        entries[4] = entry(5, &digest(&seven));
    });
    let unversioned_id = {
        let mut parts = frame_and_statistics.to_vec();
        parts.push(hexdigest(&unversioned));
        parts.extend(ten_parts.iter().map(|part| (*part).to_owned()));
        format!("measure-{}", &hexdigest(parts.join("/").as_bytes())[..16])
    };
    // Each arm: the records the campaign is built under, the held policy bytes where they are not
    // those records', the pin, the file's id, the loaded records with their log, and what the held
    // record states.
    type Arm<'a> = (
        &'a Records,
        Option<&'a [u8]>,
        Value,
        String,
        &'a Records,
        Value,
        &'a str,
    );
    let arms: [Arm<'_>; 3] = [
        (
            &six,
            None,
            entry(7, &digest(&six)),
            worked(&six, &ten_parts),
            &eight,
            later_log(&digest(&six)),
            "version 6, not version 7",
        ),
        (
            &seven,
            None,
            entry(5, &digest(&seven)),
            worked(&seven, &[COMMIT, PATCH, BASE, PATCH]),
            &six,
            earlier_log,
            "version 7, not version 5",
        ),
        (
            &six,
            Some(&unversioned),
            entry(7, &hexdigest(&unversioned)),
            unversioned_id,
            &eight,
            later_log(&hexdigest(&unversioned)),
            "no version, not version 7",
        ),
    ];
    for (built, bytes, pinned, id, loaded, log, states) in arms {
        let mut campaign = Comparison::new(built);
        campaign.cite(None);
        object(&mut campaign.value).insert("policy", pinned);
        identified(&mut campaign.value, &id);
        let mut files = held(built);
        if let Some(bytes) = bytes {
            files.insert(
                Text::from(format!("{RECORDS_PATH}/policy.json")),
                bytes.to_vec(),
            );
        }
        let again = files.clone();
        let seams = Seams::default()
            .held(move |_, _, path| Ok(files.get(path).cloned()))
            .binding(|_, _, _| panic!("a campaign under another policy reaches no hit gate"));
        let value = campaign.value.clone();
        let receipt = campaign
            .report_value(loaded, &log, &value, manifest(), seams)
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
        let version = format!(
            "commit {COMMIT} holds a policy record that states {states}, so nothing shows it \
             preceded the runs"
        );
        assert_eq!(
            (string(at(&receipt, "verdict")), reasons_of(&receipt)),
            ("inconclusive".to_owned(), vec![version.clone()]),
            "{states}"
        );
        // The same report under a check that refuses the baseline: its reason stands ahead of the
        // held policy version's, which rejects a baseline's reason listed behind that read.
        let seams = Seams::default()
            .held(move |_, _, path| Ok(again.get(path).cloned()))
            .own(|_, _| Err(Refusal::refused(Text::from("the check refuses"))))
            .binding(|_, _, _| panic!("a campaign under another policy reaches no hit gate"));
        let receipt = campaign
            .report_value(loaded, &log, &value, manifest(), seams)
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
        assert_eq!(
            (string(at(&receipt, "verdict")), reasons_of(&receipt)),
            (
                "inconclusive".to_owned(),
                vec![
                    "the check refuses, so the campaign's baseline is unestablished".to_owned(),
                    version
                ]
            ),
            "{states}"
        );
    }
}

/// The committed frame and statistics under a policy of `version`, with the log [`build`] gives
/// them: the committed entries of a lower version, then the built policy's pin.
fn policy_at(version: u64) -> (Records, Value) {
    let edit = move |policy: &mut Value| {
        object(policy).insert("version", Value::Integer(Integer::from(version)));
    };
    build(None, None, Some(&edit), true)
}

/// The id takes the target under every policy pin above [`LAST_TARGETLESS`] and under none at or
/// below it, and so does a citation take its further conditions. The case holds four of them:
/// that the entry hold a listed evidence kind, that the key name a campaign as a nonempty text,
/// that the judging frame define the key's field, and that the frame's term admit the entry's
/// kind. A campaign whose own pin is 5 derives the seven-part id though it cites a target, and
/// one whose own pin is 8 the ten-part id: each is
/// judged under its own records, resolves its target and holds no reason on its id. That rejects a
/// derivation that takes the target at version 7 alone, and one that leaves it out at version 6
/// alone.
///
/// Each campaign then cites one more receipt, which names no campaign and holds, under [`TARGET`]
/// with a null campaign, an entry of a verdict alone. Neither id draws a reason. Under the pin of 5
/// the target resolves on that key. Under the pin of 8 the target is null and the ticket names the
/// entry as unjudged. That rejects either of the first two conditions under every version, a call
/// that passes a fixed answer, a gate at version 7 alone, and a test of the key's campaign ahead of
/// the entry's, which would name the key in the entry's place.
///
/// Each campaign's first report is made again over a commit that holds no record of a registered
/// target. Under the pin of 5 the whole receipt stands and the record is not read; under the pin
/// of 8 the receipt names the missing record. That rejects a registered target required under
/// every version, and one required at version 7 alone.
///
/// Each campaign last cites two cells of one more receipt: a key of the field `bind_rate`, which
/// the frame defines neither as a field nor as a stage, over an entry of a listed verdict and
/// kind, and [`TARGET`] over an entry of the kind `model`, which the frame's `rto` does not admit.
/// Under the pin of 5 both targets resolve, and neither receipt holds a reason on the id. Under the
/// pin of 8 both are null, and of the forms [`citation_problems`] reads the ticket holds one
/// sentence for each: the first key is no cell identity, and the second entry is of a kind its
/// field does not admit. That rejects a test of the frame's terms under every version,
/// one that leaves version 6 alone out, and one at version 7 alone. Under the pin of 8 the
/// campaign's file holds the id of [`TARGET`]'s term, so the receipt that cites the `bind_rate` key
/// names the id that [`worked`] gives for `warm-takeover`, `bind_rate` and `all`, and the receipt
/// that cites [`TARGET`] holds no reason on the id. That rejects a report that makes no comparison
/// of the id where the frame lacks the target's field.
#[test]
fn the_id_and_the_citation_take_the_target_s_rules_above_the_last_targetless_version_alone() {
    let (five, five_log) = policy_at(5);
    let (_, mut eight_log) = policy_at(7);
    let (eight, _) = policy_at(8);
    let Value::Array(entries) = at_mut(&mut eight_log, RecordKind::Policy.name()) else {
        panic!("the log lists the policy versions");
    };
    entries.push(pin(&eight, RecordKind::Policy).expect("a built record holds its version"));
    let seven_parts = [COMMIT, PATCH, BASE, PATCH];
    let ten_parts = [COMMIT, PATCH, BASE, PATCH, WARM, "rto", "all"];
    let arms: [(u64, &Records, &Value, &[&str], bool); 2] = [
        (5, &five, &five_log, &seven_parts, true),
        (8, &eight, &eight_log, &ten_parts, false),
    ];
    let unnamed = target_under(&Value::Null);
    for (version, records, log, parts, resolves) in arms {
        let mut campaign = Comparison::with(records, "revision", BASE, PATCH, Some(&TARGET));
        assert_eq!(
            at(at(&campaign.value, "policy"), "version"),
            &Value::Integer(Integer::from(version)),
            "the campaign's own policy pin"
        );
        campaign.cite(None);
        identified(&mut campaign.value, &worked(records, parts));
        let receipt = report(&mut campaign, records, log);
        assert_eq!(
            id_reasons(&receipt),
            Vec::<String>::new(),
            "a policy pin of {version}"
        );
        assert_eq!(
            string(at(at(ticket_of(&receipt), "target"), "cell")),
            *TARGET,
            "a policy pin of {version}"
        );
        let reads = Cell::new(0_u32);
        let bare = report_held(&mut campaign, log, counting(pinned(records), &reads));
        if version == 5 {
            assert!(
                bare.as_ref() == Ok(&receipt),
                "a policy pin of 5 gives one receipt whatever the commit registers"
            );
            assert_eq!(reads.get(), 0, "a policy pin of 5 reads no record");
        } else {
            let bare = bare.unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
            holds(
                &reasons_of(&bare),
                &format!(
                    "commit {COMMIT} holds no verification/measurement/claimed-improvement.json, \
                     so it registers no target"
                ),
            );
            assert_eq!(
                reads.get(),
                1,
                "a policy pin of {version} reads the record once"
            );
        }
        let mut bare = cited_receipt();
        let entry = literal(r#"{"verdict": "inconclusive"}"#);
        object(at_mut(&mut bare, "cells")).insert(unnamed.as_str(), entry);
        drop(object(&mut bare).remove("campaign"));
        campaign.cite(Some(&bare));
        target_mut(&mut campaign).insert("cell", word(&unnamed));
        let receipt = report(&mut campaign, records, log);
        assert_eq!(
            id_reasons(&receipt),
            Vec::<String>::new(),
            "a policy pin of {version}"
        );
        let ticket = ticket_of(&receipt);
        let cell = match at(ticket, "target") {
            Value::Null => None,
            target => Some(string(at(target, "cell"))),
        };
        assert_eq!(
            cell,
            resolves.then(|| unnamed.clone()),
            "a policy pin of {version}"
        );
        if !resolves {
            holds(&reasons_of(ticket), &no_judged_entry(&unnamed));
        }
        let unframed = TARGET.replace(r#""rto""#, r#""bind_rate""#);
        let mut marked = cited_receipt();
        let cells = object(at_mut(&mut marked, "cells"));
        cells.insert(
            unframed.as_str(),
            literal(r#"{"evidence": "hardware", "verdict": "inconclusive"}"#),
        );
        cells.insert(
            TARGET.as_str(),
            literal(r#"{"evidence": "model", "verdict": "inconclusive"}"#),
        );
        // The id that the `bind_rate` key derives: its stratum `recovery` is no phase.
        let renamed = worked(
            records,
            &[COMMIT, PATCH, BASE, PATCH, WARM, "bind_rate", "all"],
        );
        let misnamed = format!("{ID_MISMATCH}{renamed}, the one its records and revision derive");
        let rows = [
            (
                unframed.clone(),
                no_cell_identity(&unframed),
                vec![misnamed],
            ),
            (TARGET.clone(), kind_unadmitted("rto", "model"), Vec::new()),
        ];
        for (cell, problem, on_id) in rows {
            campaign.cite(Some(&marked));
            target_mut(&mut campaign).insert("cell", word(&cell));
            let receipt = report(&mut campaign, records, log);
            let ticket = ticket_of(&receipt);
            let found = match at(ticket, "target") {
                Value::Null => None,
                target => Some(string(at(target, "cell"))),
            };
            let expected = if resolves {
                (Some(cell.clone()), Vec::new(), Vec::new())
            } else {
                (None, vec![problem], on_id)
            };
            assert_eq!(
                (
                    found,
                    citation_problems(&reasons_of(ticket)),
                    id_reasons(&receipt)
                ),
                expected,
                "a policy pin of {version}: {cell}"
            );
        }
    }
}

/// The ids of a campaign's tree, as Git gives them: `first` holds the campaign's records at their
/// pinned paths and `second`, its child, holds the record that registers `warm-takeover/rto/all`
/// as well. `tag` is an annotated tag of `second`, and `absent` is forty digits that name no
/// object of the tree.
struct History {
    first: String,
    second: String,
    tag: String,
    absent: String,
}

impl History {
    /// `of` commits the records of `campaign`, then the record of the registered target, and tags
    /// the second commit as `tagged`. `cat-file -e` fails for the absent id.
    fn of(campaign: &Campaign) -> Self {
        use crate::measurement_frame::report_support::REGISTERED;
        let first = campaign.commit_records();
        written(&campaign.root().join(CLAIMED), REGISTERED.as_bytes());
        let second = campaign.commit();
        assert_ne!(first, second);
        let root = campaign.root();
        let tag = annotated(root, "tagged", &second, &second);
        let absent = "f".repeat(40);
        let missing = output(root, &environ(), &["cat-file", "-e", &absent]);
        assert!(
            !missing.status.success(),
            "the tree holds no object {absent}"
        );
        Self {
            first,
            second,
            tag,
            absent,
        }
    }

    /// The reason of a read at the revision `id`, which Git resolves to the second commit, behind
    /// `tail`.
    fn peeled(&self, id: &str, tail: &str) -> String {
        format!(
            "revision '{id}' is the id of no commit: it resolves to commit {}{tail}",
            self.second
        )
    }
}

const RECORDS_TAIL: &str = ", so nothing shows the records preceded the runs";

const BASELINE_TAIL: &str = ", so the campaign's baseline is unestablished";

const TARGET_TAIL: &str = ", so the registered target is unestablished";

/// `armed` writes `candidate` and `baseline` as the commits of the campaign's revision and of its
/// baseline.
fn armed(campaign: &mut Value, candidate: &str, baseline: &str) {
    object(at_mut(campaign, "revision")).insert("commit", word(candidate));
    object(at_mut(campaign, "baseline")).insert("commit", word(baseline));
}

/// A record at a campaign's revision is credited, and a revision contrast's ticket decided, only
/// where the campaign's `revision.commit` and its `baseline.commit` each resolve to themselves as
/// a commit. The regressing scored campaign is
/// reported through the public `report` over its own tree, whose second commit holds its records
/// and registers its target's term; each row names its two arms by the ids of that tree, with the
/// file's campaign id, its safety tag and the order of its blocks those that the row's ids derive.
///
/// The control names the second commit under its parent: its reasons are the six standing
/// sentences of the campaign's controls, which the case writes out, so no reason names a commit
/// id; the gate's result holds no demotion for an unestablished registration or id, and the
/// ticket reads the regression. That rejects a check
/// that refuses a commit's own id, at the revision or at the baseline, and a report that rewords
/// a standing reason.
///
/// An annotated tag of the second commit, a second tag of it and a tag of the tag each resolve to
/// that commit and are refused as the candidate and as the baseline. Each row's reasons open the
/// receipt's in the order of the registration, the baseline and the registered target, and the
/// standing reasons follow them, as the case writes them; the ticket's reasons open with them, the ticket is undecided
/// while rto still bounds as a regression, and the gate's result holds the report's sentence for
/// an unestablished campaign. That rejects an id admitted by its spelling, a check of the revision
/// alone, a baseline's reason that the receipt holds and the ticket lacks, and a reason that leaves
/// the gate's result as it was. The comparison names both arms as the file writes them.
///
/// One tag as both arms draws the three reasons and no reason for one build run as both arms,
/// while the second commit as both arms draws that reason alone: two arms name one build only
/// once each is a commit's own id. A baseline the tree lacks draws the sentence of an id that
/// names no commit, with the baseline's tail.
///
/// The last report names two tags of one commit under the campaign id of the control: the reason
/// on the campaign id stands behind the baseline's and ahead of the registered target's.
#[test]
fn a_tag_s_id_as_either_arm_withholds_the_bound_verdict_over_a_real_repository() {
    use crate::hit_gate::run_support::stand_in;
    const ONE_BUILD: &str = "the baseline is the campaign's own revision, so both arms run one \
                             build and no bound is a revision effect";
    const DEMOTED: &str = "the campaign's registration or id is unestablished, so the hit gate's \
                           samples bind nothing and its verdict decides nothing";
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let ids = History::of(&campaign);
    let twin = annotated(campaign.root(), "twin", &ids.second, &ids.second);
    let nested = annotated(campaign.root(), "nested", &ids.tag, &ids.second);
    assert_ne!(ids.tag, twin);
    let document = supported();
    let (first, second) = (ids.first.as_str(), ids.second.as_str());
    let (tag, twin, nested) = (ids.tag.as_str(), twin.as_str(), nested.as_str());
    let absent = ids.absent.as_str();
    let derived = |candidate: &str, baseline: &str| {
        worked(
            &records,
            &[candidate, PATCH, baseline, PATCH, WARM, "rto", "all"],
        )
    };
    let mut reported = |name: &str, candidate: &str, baseline: &str, declared: &str| {
        armed(&mut campaign.value, candidate, baseline);
        identified(&mut campaign.value, declared);
        relist(&mut campaign, &derived(candidate, baseline));
        let receipt = campaign
            .published(&log, &document, &stand_in)
            .unwrap_or_else(|refusal| panic!("{name}: the campaign reports: {refusal}"));
        let arms = section(&receipt);
        assert_eq!(
            (
                at(at(arms, "revision"), "commit"),
                at(at(arms, "baseline"), "commit")
            ),
            (&word(candidate), &word(baseline)),
            "{name}: the comparison names both arms as the file writes them"
        );
        receipt
    };
    let gate_reasons = |receipt: &Value| strings(at(at(receipt, "hit_gate"), "reasons"));
    let control = reported(
        "a commit under its parent",
        second,
        first,
        &derived(second, first),
    );
    // The reasons that stand behind each row's own are the control rules' sentences for the six
    // controls of the campaign, written out here in the receipt's order: a list read from the
    // control's receipt would change with the rows where a report rewords one.
    let standing: Vec<String> = [
        "control aa derived 'null' from values the campaign driver declares, which no judge on \
         this revision derives from their evidence",
        "control always-miss reports 'retention-fails', but no judge on this revision derives \
         its outcome from its evidence",
        "control leaked-capacity reports 'plateau-fails', but no judge on this revision derives \
         its outcome from its evidence",
        "control foreground-hog reports 'hit-gate-fails', but no judge on this revision derives \
         its outcome from its evidence",
        "control advertised-rate reports 'uncredited', but no judge on this revision derives its \
         outcome from its evidence",
        "control calibration-drift derived 'stable' from values the campaign driver declares, \
         which no judge on this revision derives from their evidence",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(
        reasons_of(&control),
        standing,
        "the control's reasons are the standing ones, in the receipt's order"
    );
    assert!(
        !standing
            .iter()
            .any(|reason| reason.starts_with("revision ")),
        "{standing:?}"
    );
    assert_eq!(at(ticket_of(&control), "verdict"), &word(REGRESSION));
    lacks(&gate_reasons(&control), DEMOTED);
    lacks(&reasons_of(section(&control)), ONE_BUILD);
    let records_at = |id: &str| ids.peeled(id, RECORDS_TAIL);
    let baseline_at = |id: &str| ids.peeled(id, BASELINE_TAIL);
    let target_at = |id: &str| ids.peeled(id, TARGET_TAIL);
    let rows: [(&str, &str, &str, Vec<String>, bool); 8] = [
        (
            "a tag as the candidate",
            tag,
            second,
            vec![records_at(tag), target_at(tag)],
            false,
        ),
        (
            "a tag as the baseline",
            second,
            tag,
            vec![baseline_at(tag)],
            false,
        ),
        (
            "a tag of a tag as the baseline",
            second,
            nested,
            vec![baseline_at(nested)],
            false,
        ),
        (
            "two tags of one commit",
            twin,
            tag,
            vec![records_at(twin), baseline_at(tag), target_at(twin)],
            false,
        ),
        (
            "a tag of a tag as the candidate",
            nested,
            first,
            vec![records_at(nested), target_at(nested)],
            false,
        ),
        (
            "one tag as both arms",
            tag,
            tag,
            vec![records_at(tag), baseline_at(tag), target_at(tag)],
            false,
        ),
        ("one commit as both arms", second, second, Vec::new(), true),
        (
            "a baseline the tree lacks",
            second,
            absent,
            vec![format!(
                "revision '{absent}' names no commit of this repository{BASELINE_TAIL}"
            )],
            false,
        ),
    ];
    for (name, candidate, baseline, expected, one_build) in &rows {
        let receipt = reported(name, candidate, baseline, &derived(candidate, baseline));
        let whole: Vec<String> = expected.iter().chain(&standing).cloned().collect();
        assert_eq!(reasons_of(&receipt), whole, "{name}");
        let withheld = expected
            .iter()
            .map(String::as_str)
            .chain(one_build.then_some(ONE_BUILD));
        for reason in withheld {
            assert_withheld(&receipt, reason);
        }
        let ticket = reasons_of(ticket_of(&receipt));
        assert_eq!(
            ticket[..expected.len()],
            expected[..],
            "{name}: the ticket's reasons open with the receipt's"
        );
        assert_eq!(
            gate_reasons(&receipt)
                .iter()
                .any(|reason| reason == DEMOTED),
            !expected.is_empty(),
            "{name}: the gate's result is demoted where a reason names an id"
        );
        assert_eq!(
            reasons_of(section(&receipt))
                .iter()
                .any(|reason| reason == ONE_BUILD),
            *one_build,
            "{name}: the reason for one build run as both arms"
        );
    }
    let receipt = reported(
        "two tags under another id",
        twin,
        tag,
        &derived(second, first),
    );
    let expected = [
        records_at(twin),
        baseline_at(tag),
        format!(
            "{ID_MISMATCH}{}, the one its records and revision derive",
            derived(twin, tag)
        ),
        target_at(twin),
    ];
    assert_eq!(reasons_of(&receipt)[..expected.len()], expected[..]);
    assert_eq!(
        reasons_of(ticket_of(&receipt))[..expected.len()],
        expected[..]
    );
}

/// A campaign under an earlier policy reads `retained` only where its revision and its baseline
/// are each a commit's own id. Each arm reports a revision contrast through the public `report`
/// over its own tree, whose commits hold the records the campaign pins, under later records and
/// their log: one campaign pinned at the committed policy, whose id leaves the target out, and one
/// pinned one version above the last targetless version that names a target, over a second commit
/// that registers the target's term.
///
/// The second commit under its parent reads `retained`, which rejects a check that refuses a
/// commit's own id. An annotated tag of the second commit as the revision reads `inconclusive`
/// with the registration's reason alone, and above the last targetless version with the registered
/// target's reason behind it; the same tag as the baseline reads `inconclusive` with the
/// baseline's reason alone. That rejects a check made only where the campaign is judged under the
/// records' policy, and one that holds the revision and leaves the baseline unread.
#[test]
fn a_tag_s_id_as_either_arm_of_an_earlier_policy_s_campaign_is_not_retained() {
    use crate::hit_gate::run_support::stand_in;
    let (committed_records, _) = committed();
    assert!(
        matches!(
            at(committed_records.get(RecordKind::Policy).document(), "version"),
            Value::Integer(version) if *version <= Integer::from(LAST_TARGETLESS)
        ),
        "when policy advances, build the targetless arm from separate earlier records and log; \
         do not raise the constant"
    );
    let (relogged, relog) = build(None, None, Some(&next_version), true);
    let twice = |policy: &mut Value| {
        next_version(policy);
        next_version(policy);
    };
    let (own, mut log) = build(None, None, Some(&next_version), true);
    let (later, _) = build(None, None, Some(&twice), true);
    let Value::Array(entries) = at_mut(&mut log, RecordKind::Policy.name()) else {
        panic!("the log lists the policy versions");
    };
    entries.push(pin(&later, RecordKind::Policy).expect("a built record holds its version"));
    let mut targeted = Comparison::with(&own, "revision", BASE, PATCH, Some(&TARGET));
    targeted.cite(None);
    let arms = [
        (
            "a pin at the committed policy",
            Comparison::new(committed_records),
            relogged,
            relog,
            false,
        ),
        (
            "a pin above the last targetless version",
            targeted,
            later,
            log,
            true,
        ),
    ];
    for (arm, mut campaign, later, log, targeted) in arms {
        let pinned = campaign.records.clone();
        let ids = History::of(&campaign);
        campaign.records = later;
        let mut reported = |candidate: &str, baseline: &str| {
            armed(&mut campaign.value, candidate, baseline);
            let mut parts = vec![candidate, PATCH, baseline, PATCH];
            if targeted {
                parts.extend([WARM, "rto", "all"]);
            }
            identified(&mut campaign.value, &worked(&pinned, &parts));
            let receipt = campaign
                .published(&log, manifest(), &stand_in)
                .unwrap_or_else(|refusal| panic!("{arm}: the campaign reports: {refusal}"));
            (string(at(&receipt, "verdict")), reasons_of(&receipt))
        };
        let (verdict, reasons) = reported(&ids.second, &ids.first);
        assert_eq!(verdict, "retained", "{arm}: {reasons:?}");
        let mut at_revision = vec![ids.peeled(&ids.tag, RECORDS_TAIL)];
        if targeted {
            at_revision.push(ids.peeled(&ids.tag, TARGET_TAIL));
        }
        assert_eq!(
            reported(&ids.tag, &ids.first),
            ("inconclusive".to_owned(), at_revision),
            "{arm}: a tag as the revision"
        );
        assert_eq!(
            reported(&ids.second, &ids.tag),
            (
                "inconclusive".to_owned(),
                vec![ids.peeled(&ids.tag, BASELINE_TAIL)]
            ),
            "{arm}: a tag as the baseline"
        );
    }
}

/// The report asks the check of the baseline's commit once, for the baseline alone, and takes its
/// answer three ways. A refusal is a reason of the receipt with the baseline's tail, which the
/// ticket holds and which leaves it undecided, while the ticket's hit-latency member reads the
/// passing gate's own verdict and the gate's result in the receipt reads `inconclusive`: that
/// rejects a ticket that reads the gate's result as the report demoted it for the refusal, and a
/// demotion that adds its reason and leaves the gate's verdict. A fault ends the report as that fault, which
/// rejects a fault read as a pass and a fault read as a reason. A class contrast and a campaign
/// with no contrast, which name no baseline, never ask, and neither does a campaign that names a
/// baseline and no policy, which reads `exploratory`: that rejects a check made ahead of that
/// return.
///
/// The check stands under every loaded policy: a revision contrast pinned and judged under records
/// at the last targetless version draws the baseline's reason in the receipt and in the ticket
/// from a refusing check. That rejects a check made only under a policy whose campaign id takes
/// the target.
///
/// A hit-latency cell bound by the gate's run holds its run and its summary where the check passes
/// and neither where it refuses, with the held records, the campaign id and the registered target
/// the same in both reports. That rejects a baseline's reason that the receipt and the ticket hold
/// and that leaves the gate's samples bound.
///
/// Two equal written arms draw the reason for one build run as both arms by the baseline's check
/// alone. With the check passing and one pinned record missing at the commit, the comparison
/// holds that reason and the receipt the registration's; with the check refusing over the held
/// records the comparison holds none. That rejects a flag taken from the registration, or from
/// the whole list of reasons.
#[test]
fn the_baseline_s_check_is_asked_once_and_its_fault_is_the_report_s_own() {
    const ONE_BUILD: &str = "the baseline is the campaign's own revision, so both arms run one \
                             build and no bound is a revision effect";
    let (mut campaign, records, log) = scored_default(&number(regressing));
    let asked = std::cell::RefCell::new(Vec::new());
    let answering = |answer: Result<(), Refusal>| {
        let asked = &asked;
        move |_: &Sources, id: &Text| {
            asked.borrow_mut().push(id.to_string());
            answer.clone()
        }
    };
    let refusal = Refusal::refused(Text::from("the check refuses"));
    let reason = "the check refuses, so the campaign's baseline is unestablished";
    {
        let mut reported = |answer: Result<(), Refusal>| {
            asked.borrow_mut().clear();
            let seams = Seams::default()
                .holding(&records)
                .own(answering(answer))
                .pair(passing_gate());
            let found = campaign.report(&log, &supported(), seams);
            assert_eq!(*asked.borrow(), [BASE], "one check, of the baseline's id");
            found
        };
        let passed = reported(Ok(())).unwrap_or_else(|refusal| panic!("it reports: {refusal}"));
        assert_eq!(at(ticket_of(&passed), "verdict"), &word(REGRESSION));
        let refused = reported(Err(refusal.clone()))
            .unwrap_or_else(|refusal| panic!("it reports: {refusal}"));
        assert_eq!(reasons_of(&refused)[0], reason);
        assert_withheld(&refused, reason);
        assert_eq!(
            at(at(ticket_of(&refused), "members"), H),
            &word(PASS),
            "the ticket holds the passing gate's own verdict beside the baseline's reason"
        );
        assert_eq!(
            at(at(&refused, "hit_gate"), "verdict"),
            &word("inconclusive"),
            "the receipt holds the gate's result as the baseline's refusal demotes it"
        );
        let fault = Refusal::fault(Text::from("the check faults"));
        assert!(
            reported(Err(fault.clone())) == Err(fault),
            "a fault of the baseline's check is the report's own"
        );
    }
    let cell = campaign.hit(None, &[]);
    for (answer, binds) in [(Ok(()), true), (Err(refusal.clone()), false)] {
        let seams = Seams::default()
            .holding(&records)
            .own(answering(answer))
            .pair(bound(&cell));
        let receipt = campaign
            .report(&log, &supported(), seams)
            .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
        assert_eq!(
            reasons_of(&receipt).iter().any(|found| found == reason),
            !binds,
            "the baseline's reason alone tells the two reports apart"
        );
        for key in ["run", "summary"] {
            assert_eq!(
                members(only(&receipt)).get(key).is_some(),
                binds,
                "{key} of the bound cell where the baseline's check passes: {binds}"
            );
        }
    }
    let revision = at(&campaign.value, "revision").clone();
    object(&mut campaign.value).insert("baseline", revision);
    let mut files = held(&records);
    files
        .remove(&Text::from(format!("{RECORDS_PATH}/policy.json")))
        .expect("the held read serves the policy record");
    let seams = Seams::default()
        .held(move |_, _, path| Ok(files.get(path).cloned()))
        .own(answering(Ok(())))
        .pair(passing_gate());
    let receipt = campaign
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    let version = json::line(at(at(&campaign.value, "policy"), "version"));
    holds(
        &reasons_of(&receipt),
        &format!(
            "commit {COMMIT} does not hold policy version {version}, so nothing shows it \
             preceded the runs"
        ),
    );
    holds(&reasons_of(section(&receipt)), ONE_BUILD);
    let seams = Seams::default()
        .holding(&records)
        .own(answering(Err(refusal.clone())))
        .pair(passing_gate());
    let receipt = campaign
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign reports: {refusal}"));
    lacks(&reasons_of(section(&receipt)), ONE_BUILD);
    holds(&reasons_of(ticket_of(&receipt)), reason);
    let (six, six_log) = policy_at(LAST_TARGETLESS);
    let mut legacy = Comparison::new(&six);
    let seams = Seams::default()
        .holding(&six)
        .own(answering(Err(refusal)))
        .pair(passing_gate());
    let receipt = legacy
        .report(&six_log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign under version 6 reports: {refusal}"));
    holds(&reasons_of(&receipt), reason);
    holds(&reasons_of(ticket_of(&receipt)), reason);
    let mut unpolicied = legacy.value.clone();
    object(&mut unpolicied)
        .remove("policy")
        .expect("the campaign names a policy");
    assert!(members(&unpolicied).get("baseline").is_some());
    let seams = Seams::default()
        .holding(&six)
        .own(|_, id| panic!("a campaign with no policy asks no check, not one of {id}"))
        .pair(passing_gate());
    let receipt = legacy
        .report_value(&six, &six_log, &unpolicied, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign with no policy reports: {refusal}"));
    assert_eq!(at(&receipt, "verdict"), &word("exploratory"));
    let (records, log) = scored(None, &[&warm_idle()]);
    let mut class = Comparison::with(&records, "class", BASE, PATCH, None);
    class.full(&number(noise), WARM);
    let seams = Seams::default()
        .holding(&records)
        .own(|_, id| panic!("a campaign with no baseline asks no check, not one of {id}"))
        .pair(passing_gate());
    class
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the class contrast reports: {refusal}"));
    let mut plain = Campaign::new(&records);
    let seams = Seams::default()
        .holding(&records)
        .own(|_, id| panic!("a campaign with no baseline asks no check, not one of {id}"))
        .pair(passing_gate());
    plain
        .report(&log, &supported(), seams)
        .unwrap_or_else(|refusal| panic!("the campaign with no contrast reports: {refusal}"));
}
