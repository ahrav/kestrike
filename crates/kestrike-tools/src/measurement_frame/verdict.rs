//! A revision contrast's bound verdict: the ticket section a merge decision reads, built from the
//! comparison's bound entries, the hit gate's result and the campaign artifact and cell the contrast
//! cites.
//!
//! [`cited`] reads one file, the receipt its target names, through one call of [`evidence_problem`].

use std::collections::BTreeSet;

use super::bound::{bound_entries, decide, fault, index, member_keys, object, ordered};
use super::campaign::{among, is_phase};
use super::cell::{admits_kind, member, unadmitted};
use super::columns::{admits_class, frame_term, identity_values, terms};
use super::records::evidence_problem;
use super::values::{digest, text};
use super::vocabulary::{
    CLASSES, ENVELOPE, EVIDENCE, H, NO_PATCH, PASS, PROVISIONAL, REGRESSION, TAIL, UNDECIDED,
    VERDICT_NAMES, string,
};
use crate::hit_gate::{Kind, Refusal, parse, positive, safety_gaps};
use crate::json::{Integer, Object, Value};
use crate::python::{equal, iterated, repr, str_of, truthy};
use crate::text::{Text, text};

/// The reason a revision contrast's caller passes among the `uncredited` reasons of
/// [`bound_verdict`] for a comparison whose block outcomes and calibration values the campaign
/// driver declared; there it withholds [`PASS`] and keeps a [`REGRESSION`].
pub const DECLARED: &str = "the block outcomes and calibration values are the campaign driver's \
                            declarations, which no judge on this revision derives from their evidence";

const NO_AUTHORITY: &str = "the policy names no campaign authority, so no budget or host-hour limit \
                            approves the campaign";

const NO_TARGET: &str = "the revision contrast cites no campaign artifact and cell";

const NO_RECEIPT: &str =
    "the target receipt is no measurement-frame receipt with a campaign SHA-256 and cells";

const MOVED: &str =
    "the hit gate judged another main revision than the baseline, so H takes no bound verdict";

const UNBOUNDED_TAIL: &str = "no judge on this revision bounds the request tail between the \
                              baseline and the candidate, the hit gate bounding hit latency alone";

const PROVISIONAL_BOUND: &str =
    "alpha or power is provisional, so a passing bound is discovery, not powered confirmation";

const NO_BOUND: &str = "no stratum holds a bound";

static NULL: Value = Value::Null;

/// The members a Python iteration over `value` gives; `of` names the value in the fault for a number,
/// a boolean or null.
fn items_of<'a>(value: &'a Value, of: &str) -> Result<std::borrow::Cow<'a, [Value]>, Refusal> {
    iterated(value).ok_or_else(|| {
        fault(text!(
            "the ",
            of,
            " is ",
            repr(value),
            ", which holds no members"
        ))
    })
}

/// A bound resource, which [`safety_gaps`] takes as a text; `of` names its place in the fault.
fn resource(value: &Value, of: &str) -> Result<Text, Refusal> {
    match value {
        Value::String(name) => Ok(name.clone()),
        _ => Err(fault(text!("the ", of, " ", repr(value), " is no text"))),
    }
}

fn is_word(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

fn listed<'a>(items: impl IntoIterator<Item = &'a Text>) -> String {
    repr(&Value::Array(
        items.into_iter().cloned().map(Value::String).collect(),
    ))
}

/// `authority_gaps` returns the gaps [`safety_gaps`] gives over the campaign's `safety` and
/// `campaign` and the bound resources, then the budget and host hours the policy's campaign authority
/// leaves unapproved.
/// [`safety_gaps`] reads `deadline` in the one form `YYYY-MM-DDTHH:MM:SSZ`, seconds 00 to 59, and
/// gives `no budget or UTC deadline` for a deadline in another form or off the calendar.
///
/// The bound resources are each `instance` of the admitted hosts object `hosts`, each volume of the
/// campaign's `blocks` and each volume of its truthy `calibration`'s phases. A null
/// `campaign_authority` of `policy` adds the gap that names the missing campaign authority and ends
/// the gaps. Otherwise `budget_usd`
/// and then `host_hours` add a gap where the manifest's value, null where `safety` is no object or
/// lacks the key, fails [`positive`] or stands above the authority's.
///
/// The volumes are the campaign's own declarations, checked against the manifest alone. A caller
/// that judges a revision contrast places these gaps among the `validity` reasons of
/// [`bound_verdict`], where each withholds every verdict, a regression included.
///
/// # Errors
///
/// `authority_gaps` returns a fault when `campaign`, `policy`, `hosts`, a host, a block, a
/// calibration phase or the authority has the wrong type for a lookup or lacks its key, when `blocks`
/// or `volumes` is non-iterable, when a truthy `calibration` is no object, when an instance or a volume
/// is no text, or when `positive(stated)` holds and `ordered(limit, stated)` returns a fault.
pub fn authority_gaps(
    campaign: &Value,
    policy: &Value,
    hosts: &Value,
) -> Result<Vec<Text>, Refusal> {
    let fields = object(campaign, "campaign")?;
    let safety = fields.get("safety").unwrap_or(&NULL);
    let authority = index(policy, "policy", "campaign_authority")?;
    let mut bound = BTreeSet::new();
    for (_, host) in object(hosts, "admitted hosts")?.iter() {
        bound.insert(resource(
            index(host, "admitted host", "instance")?,
            "instance",
        )?);
    }
    let mut volumes = |of: &Value, place: &str| -> Result<(), Refusal> {
        for volume in items_of(index(of, place, "volumes")?, "volumes")?.iter() {
            bound.insert(resource(volume, "volume")?);
        }
        Ok(())
    };
    if let Some(blocks) = fields.get("blocks") {
        for block in items_of(blocks, "campaign's blocks")?.iter() {
            volumes(block, "block")?;
        }
    }
    if let Some(calibration) = fields.get("calibration").filter(|value| truthy(value)) {
        for (_, phase) in object(calibration, "calibration")?.iter() {
            volumes(phase, "calibration phase")?;
        }
    }
    let mut gaps = safety_gaps(safety, fields.get("campaign").unwrap_or(&NULL), &bound);
    if matches!(authority, Value::Null) {
        gaps.push(Text::from(NO_AUTHORITY));
        return Ok(gaps);
    }
    let manifest = match safety {
        Value::Object(safety) => Some(safety),
        _ => None,
    };
    for key in ["budget_usd", "host_hours"] {
        let stated = manifest.and_then(|safety| safety.get(key)).unwrap_or(&NULL);
        let limit = index(authority, "campaign authority", key)?;
        if !positive(stated) || ordered(limit, stated)? {
            gaps.push(text!(
                "the safety manifest's ",
                key,
                " ",
                repr(stated),
                " is not within the campaign authority's ",
                str_of(limit)
            ));
        }
    }
    Ok(gaps)
}

/// The term that a cell key names: the key's class, field and stratum, with the campaign and the
/// evidence word the key names.
pub(super) struct Term {
    /// The key's `campaign` value.
    campaign: Value,
    /// The key's `evidence` value.
    evidence: Value,
    /// The key's `class`, `field` and `stratum` in that order, as the key spells them.
    pub(super) words: [Text; 3],
}

/// `term` reads the term that the cell key `cell` names. It returns `Ok(None)` for a key whose
/// [`identity_values`] are empty, whose `class`, `field` or `stratum` is no [`text()`], or whose class
/// is none of [`CLASSES`]. The term's words, its campaign and its evidence word are the decoded
/// key's own values, moved out of it.
///
/// `term` is the test of the form of a key's class, field and stratum, and it carries the key's
/// `campaign` and `evidence` as the key holds them, with no test of either. A report applies
/// `term` to the cell of the campaign's own
/// target, with no file read, for what [`campaign_id`](super::campaign_id) takes from a target. An
/// id that takes its target, that of a campaign whose own policy pin stands above
/// `LAST_TARGETLESS`, uses the class, the field and the projected stratum of a key that names a
/// term, whether or not the citation resolves; a campaign at or below that version takes no word
/// of its target into its id. [`cited`] applies `term` to the cell its target names in the receipt
/// it read and gives a citation problem for a key with no term. A citation asks more of a key than
/// a term: [`cited`] tests the entry and the campaign of a key with one itself, and for a campaign
/// above that version it asks the frame the campaign is judged under. It refuses a key whose field
/// that frame defines neither as a stage nor as a field, a key whose class the frame excludes for
/// its field, where the row classes name the field without the class or the field is warm-only and
/// the class the cold one, and an entry whose kind, or a key whose evidence word, the frame's term
/// does not admit. `term` reads no frame, so none of those tests changes a term or an id.
/// Dropping the parsed
/// key recurses through its levels, as [`identity_values`] states.
///
/// # Errors
///
/// `term` returns the [`Refusal::unfit`] of [`identity_values`] unchanged for a key whose decode
/// fails a reservation; [`cited`] and a report return that refusal as their own error.
pub(super) fn term(cell: &Text) -> Result<Option<Term>, Refusal> {
    let mut named = identity_values(cell)?;
    let mut word = |name: &str| match named.remove(name).filter(text) {
        Some(Value::String(word)) => Some(word),
        _ => None,
    };
    let (Some(class), Some(field), Some(stratum)) = (word("class"), word("field"), word("stratum"))
    else {
        return Ok(None);
    };
    if !CLASSES.iter().any(|(known, _)| class == *known) {
        return Ok(None);
    }
    let campaign = named.remove("campaign").unwrap_or(Value::Null);
    let evidence = named.remove("evidence").unwrap_or(Value::Null);
    Ok(Some(Term {
        campaign,
        evidence,
        words: [class, field, stratum],
    }))
}

/// `cited` resolves the cell that `target` cites in the receipt it names. `Ok(Ok(citation))` holds the
/// citation, an object of `campaign_sha256`, `receipt_sha256`, `cell`, `class`, `field` and `stratum`
/// in that order. `Ok(Err(problem))` reports the first citation problem.
///
/// `frame` states the citing campaign's mode. `Some` holds the frame the campaign is judged under,
/// for a campaign whose own policy pin names a version above `LAST_TARGETLESS`, and `None` stands
/// for every other campaign. The problems below that name `Some` are problems of such a campaign
/// alone, and with `None` `cited` reads no frame. `cited` takes the mode and the frame as its
/// caller gives them: a report derives both from the campaign's pin and the records it judges
/// under, and a direct caller passes a frame that the frame's check accepted. `cited` reads the
/// stages, the fields and `comparison.row_classes` from that one value, so the terms and the list
/// it asks are one frame's.
///
/// A citation shows that the receipt's bytes match the `sha256` in `target.receipt` and that the
/// receipt and the cell pass the checks below. `cited` takes `campaign_sha256` from the receipt and
/// checks its format with [`digest`]; the receipt is the one file `cited` reads, so that digest is
/// the receipt's own claim about its campaign. The receipt stands at its own word: an entry that
/// holds a listed verdict and a listed evidence kind passes the entry's test whoever wrote it, and
/// a key and a receipt that name one campaign text agree with each other and show no more of the
/// entry's origin. The tests of the frame show that the citing frame defines the key's field, does
/// not exclude the key's class for that field, and admits the key's evidence word and the entry's
/// kind. They show nothing of the key's other values, and they do not show that the receipt is
/// genuine.
///
/// The problems, in order: a null target; the problem [`evidence_problem`] gives for the target's
/// `receipt`; bytes [`parse()`] refuses; a receipt that is no object, whose `envelope` differs from
/// [`ENVELOPE`], whose `campaign_sha256` is no [`digest`] or whose `cells` is no object; a cell the
/// cells lack; a cell key whose [`identity_values`] are empty or whose `class`, `field` or `stratum`
/// is no [`text()`], or whose class is none of [`CLASSES`]; an entry that is no object, whose `verdict`
/// is none of [`VERDICT_NAMES`] or, with `Some`, whose `evidence` is none of [`EVIDENCE`]; with
/// `Some`, a key whose `campaign` is no [`text()`]; a key's `campaign` unequal to the
/// receipt's, null where the receipt holds none; and then, with `Some`, the four tests of the
/// frame: a key whose field the frame defines neither as a stage nor as a field; a key whose class
/// the frame excludes for its field: the list names the field without the class, or the field
/// is warm-only and the class is the cold one, whether or not the list names the field; an entry
/// whose kind the frame's term of that name does not admit; and last a key whose evidence word
/// that term does not admit. A target reads the sentence of the first check it fails.
/// [`parse()`] refuses a receipt nested past
/// [`crate::json::MAX_DEPTH`] levels or holding an integer of more than 4,300 digits
/// (`json::MAX_INTEGER_DIGITS`).
///
/// The test of a listed kind is one more condition beside the verdict's. It reads the entry's own
/// `evidence` member alone, and it follows what a report writes. For each cell it returns an entry for,
/// [`judge_cell`](super::judge_cell) writes `evidence` where it knows the cell's field, class and
/// kind and the field admits that kind, and `verdict` and `reasons` alone otherwise; where it
/// faults, the report ends with no entry. The campaign's problem
/// is reached only with `Some` and behind an entry that passes both tests: a key whose
/// `campaign` is no [`text()`], a nonempty text, then gets the problem of a key with no term, since
/// a report writes its campaign id, a nonempty text, into every key of its cells. The comparison
/// stands in both modes and reads a receipt with no `campaign` as naming null, so with `None` a
/// null in the key resolves against such a receipt.
///
/// The four tests of the frame stand behind the comparison of the campaigns. The first is
/// `frame_term` of `columns.rs` on the key's field: the frame's stage of that name, else its
/// field. A key whose field the frame defines as neither reads as no cell identity, the sentence
/// of a key with no term. The test asks the two tables alone, so a term with no row in the
/// frame's `comparison.cells` passes it.
///
/// The second is `admits_class` of `columns.rs` for a target, on the key's field and class and
/// on the frame's `comparison.row_classes`. It refuses a field that the list names without the
/// key's class, and a warm-only field under the cold class whether or not the list names it. A
/// report marks with a kind each entry it returns for a recognized cell whose field admits the
/// cell's kind, whatever the row classes say, so the list is held here. A field or a stage
/// outside the list passes it under every class but that cold pairing. Passing it shows that the
/// citing frame does not exclude the key's class for the key's field. It does not show that the
/// frame has a row for the field or holds a bound on it. The refused key reads as no cell
/// identity as well.
///
/// The third and the fourth are `admits_kind` of `cell.rs` on the term the first test found: the
/// question [`judge_cell`](super::judge_cell) asks before it marks an entry. The third asks it
/// of the entry's `evidence` and the fourth of the evidence word of the key. Each refusal reads
/// the sentence `judge_cell` gives a cell whose kind its field does not admit, with the key's
/// field and the value the test refused. No term admits a word that is no text, and the sentence
/// then holds the word as [`str_of`] writes it. The key's word and the entry's kind are each held
/// to the term and are not compared with each other, since a report writes one kind into both.
///
/// The frame is the citing campaign's, whatever frame the cited receipt was written under: the
/// receipt is the one file `cited` opens. A report under that frame finds a cell's term by the
/// same look-up and asks the same question of the cell's kind before it writes that kind into the
/// entry and the key, so the first, the third and the fourth test refuse no entry such a report
/// marked. An entry they refuse was written or edited by hand, or written under another frame
/// record.
///
/// The test of the form of the key's class, field and stratum is `term`, which a report applies to
/// the same text: a key that names a term is a key whose class, field and projected stratum
/// [`campaign_id`](super::campaign_id) takes for a campaign whose id holds its target, and those
/// three parts are all that the id takes from the target. A citation asks more than a term. The
/// tests of the entry, of the key's campaign and of the frame stand in `cited`, in that order, and
/// `term` reads no frame, so a key can give the id those parts and still draw a citation problem.
///
/// # Errors
///
/// `cited` returns a fault when a non-null `target` is not an object, a lookup of `receipt` or `cell`
/// finds the key missing, or the `cell` lookup yields a list or an object. `cited` propagates faults
/// from [`evidence_problem`] and [`parse()`]. With `Some`, further faults stand behind the
/// comparison of the campaigns, each at the test that reads the value. At the field's test: the
/// fault of `terms` of `columns.rs` for a frame that is no object or that holds no object of
/// `fields` or of `stages`. At the class's test: the fault of a frame with no `comparison`, or
/// with a comparison that is no object or holds no `row_classes`, and the fault of `admits_class`
/// for a list that is no object or that holds a number, a boolean or null for the key's field,
/// ahead of the cold class's refusal. At the kind's test: the fault of `admits_kind` for a term
/// that is no object or holds no `evidence`, or a number, a boolean or null there. A report
/// checks its frame before it judges and reads the same tables and the same list for its columns
/// ahead of the citation, so these faults reach a direct caller alone.
/// Where the decode of the cited cell's key fails a reservation, `cited` returns the
/// [`Refusal::unfit`] of `term` as its outer error, which ends the caller's report.
pub fn cited(target: &Value, frame: Option<&Value>) -> Result<Result<Object, Text>, Refusal> {
    if matches!(target, Value::Null) {
        return Ok(Err(Text::from(NO_TARGET)));
    }
    let reference = index(target, "target", "receipt")?;
    let data = match evidence_problem(reference, &Text::from("target receipt"))? {
        Ok(data) => data,
        Err(problem) => return Ok(Err(problem)),
    };
    let receipt = match parse(&data, &Text::from("the target receipt")) {
        Ok(receipt) => receipt,
        Err(refusal) if refusal.kind() == Kind::Refused => {
            return Ok(Err(refusal.sentence().clone()));
        }
        Err(refusal) => return Err(refusal),
    };
    let Value::Object(receipt) = receipt else {
        return Ok(Err(Text::from(NO_RECEIPT)));
    };
    let (Some(campaign_sha256), Some(Value::Object(cells))) =
        (receipt.get("campaign_sha256"), receipt.get("cells"))
    else {
        return Ok(Err(Text::from(NO_RECEIPT)));
    };
    if !equal(receipt.get("envelope").unwrap_or(&NULL), &ENVELOPE) || !digest(campaign_sha256) {
        return Ok(Err(Text::from(NO_RECEIPT)));
    }
    let cell = match index(target, "target", "cell")? {
        Value::String(cell) => cell,
        Value::Array(_) | Value::Object(_) => {
            return Err(fault(Text::from(
                "the target's cell is a list or an object, which no receipt's cells hold as a key",
            )));
        }
        other => {
            return Ok(Err(text!(
                "the target receipt holds no cell ",
                str_of(other)
            )));
        }
    };
    let Some(entry) = cells.get_text(cell) else {
        return Ok(Err(text!("the target receipt holds no cell ", cell)));
    };
    let unnamed = || text!("the target cell ", cell, " is no cell identity");
    let Some(named) = term(cell)? else {
        return Ok(Err(unnamed()));
    };
    let kind = match entry {
        Value::Object(entry) => entry.get("evidence"),
        _ => None,
    };
    let judged = matches!(entry, Value::Object(entry)
        if entry.get("verdict").is_some_and(|verdict| among(verdict, &VERDICT_NAMES))
            && (frame.is_none() || kind.is_some_and(|kind| among(kind, &EVIDENCE))));
    if !judged {
        return Ok(Err(text!(
            "the target receipt holds no judged entry for cell ",
            cell
        )));
    }
    if frame.is_some() && !text(&named.campaign) {
        return Ok(Err(unnamed()));
    }
    let campaign = receipt.get("campaign").unwrap_or(&NULL);
    if !equal(&named.campaign, campaign) {
        return Ok(Err(text!(
            "the target cell names campaign ",
            str_of(&named.campaign),
            ", not the receipt's ",
            str_of(campaign)
        )));
    }
    // With `Some`, a judged entry holds a kind of `EVIDENCE`, which is a text, so the pair
    // matches for every campaign above `LAST_TARGETLESS` that reaches this line and for no other.
    if let (Some(frame), Some(Value::String(kind))) = (frame, kind) {
        let [class, field, _] = &named.words;
        let (fields, stages) = terms(frame)?;
        let Some(term) = frame_term(stages, fields, field) else {
            return Ok(Err(unnamed()));
        };
        let comparison = member(frame, "comparison", "the frame")?;
        let only = member(comparison, "row_classes", "the comparison")?;
        if !admits_class(only, field, class, true)? {
            return Ok(Err(unnamed()));
        }
        if !admits_kind(term, kind, ["the term", "the term's evidence"])? {
            return Ok(Err(unadmitted(field, kind)));
        }
        let worded = match &named.evidence {
            Value::String(word) => admits_kind(term, word, ["the term", "the term's evidence"])?,
            _ => false,
        };
        if !worded {
            return Ok(Err(unadmitted(field, &str_of(&named.evidence))));
        }
    }
    let mut citation = Object::new();
    citation.insert("campaign_sha256", campaign_sha256.clone());
    citation.insert(
        "receipt_sha256",
        index(reference, "target receipt", "sha256")?.clone(),
    );
    citation.insert("cell", Value::String(cell.clone()));
    for (name, word) in ["class", "field", "stratum"].into_iter().zip(named.words) {
        citation.insert(name, Value::String(word));
    }
    Ok(Ok(citation))
}

/// `reader_verdicts` derives the verdicts of [`H`] and [`TAIL`] from the hit gate's result `h`, an
/// object of `verdict` and, where a gate was judged, `gate` with the gate receipt's `main`, and returns
/// them with their reasons.
///
/// The reasons are a non-null `gate.main` unequal to the baseline's `commit`, then a `patch_sha256`
/// other than [`NO_PATCH`] of the baseline and of the candidate. With a non-null `gate.main` and no
/// reason, a missing, list-valued or object-valued `verdict` returns a fault, `pass` gives [`H`]
/// [`PASS`] and `fail` gives [`H`] [`REGRESSION`]. Every other successful call gives [`H`]
/// [`UNDECIDED`], and an [`UNDECIDED`] [`H`] with no reason adds the reason that names `verdict`.
/// [`TAIL`] is [`UNDECIDED`], and the reason that the hit gate bounds hit latency alone comes last.
/// `h` is the first value [`super::hit_gate`] returns, including its binding's demotions; a
/// demotion applied after that call affects only the report.
///
/// # Errors
///
/// `reader_verdicts` returns a fault when `h`, a present `gate` or either revision is not an object,
/// when a revision lacks `patch_sha256`, when a non-null `gate.main` meets a baseline without
/// `commit`, and when `h` lacks the `verdict` that [`H`] or its reason reads, or holds a list or an
/// object there while `gate.main` is non-null and no reason stands.
pub fn reader_verdicts(
    h: &Value,
    baseline: &Value,
    candidate: &Value,
) -> Result<(Object, Vec<Text>), Refusal> {
    let gate = match object(h, "hit gate's result")?.get("gate") {
        Some(gate) => object(gate, "hit gate's gate")?.get("main"),
        None => None,
    };
    let main = gate.filter(|main| !matches!(main, Value::Null));
    let mut reasons = Vec::new();
    if let Some(main) = main
        && !equal(main, index(baseline, "baseline", "commit")?)
    {
        reasons.push(Text::from(MOVED));
    }
    for (role, revision) in [("baseline", baseline), ("candidate", candidate)] {
        if !is_word(index(revision, role, "patch_sha256")?, NO_PATCH) {
            reasons.push(text!(
                "the ",
                role,
                " is patched and the hit gate builds only an unmodified tree, so H takes no bound \
                 verdict"
            ));
        }
    }
    let hit = if main.is_some() && reasons.is_empty() {
        match index(h, "hit gate's result", "verdict")? {
            Value::Array(_) | Value::Object(_) => {
                return Err(fault(Text::from(
                    "the hit gate's verdict is a list or an object, which names no bound verdict",
                )));
            }
            verdict if is_word(verdict, "pass") => PASS,
            verdict if is_word(verdict, "fail") => REGRESSION,
            _ => UNDECIDED,
        }
    } else {
        UNDECIDED
    };
    if hit == UNDECIDED && reasons.is_empty() {
        let verdict = index(h, "hit gate's result", "verdict")?;
        reasons.push(text!(
            "the hit gate reads ",
            str_of(verdict),
            ", so H holds no decided bound"
        ));
    }
    reasons.push(Text::from(UNBOUNDED_TAIL));
    let mut readers = Object::new();
    readers.insert(H, string(hit));
    readers.insert(TAIL, string(UNDECIDED));
    Ok((readers, reasons))
}

/// `improvement` gives the reason the cited `target`'s member shows no measured improvement, or none.
///
/// A null `target` gives none. The postures are the members of `bounds` under the target's `class`;
/// where the target's `stratum` is one of [`PHASES`], the one posture it names, or none where the
/// postures lack it. The rows are the posture entries whose key, up to its first `/`, is the target's
/// `field`. No row gives the reason that no bound covers the field; a row whose upper bound is null or
/// not below 0 gives the reason that no upper bound is below zero.
///
/// # Errors
///
/// `improvement` returns a fault when `bounds`, `target`, the class's postures, a posture or a
/// matched row is not an object where the function reads its members; when `target` lacks `class`,
/// `stratum` or `field`, or a matched row lacks `bound`; when the class is a list or an object; when
/// the stratum is one of [`PHASES`] and the postures are a number, a boolean or null; and when a
/// matched row's `bound` lacks a second side or its non-null second side cannot be compared with 0.
/// `improvement` reads `bound` through the first matched row whose upper bound is null or at least
/// zero.
///
/// [`PHASES`]: crate::hit_gate::PHASES
pub fn improvement(bounds: &Value, target: &Value) -> Result<Vec<Text>, Refusal> {
    if matches!(target, Value::Null) {
        return Ok(Vec::new());
    }
    let bounds = object(bounds, "bounds")?;
    let class = index(target, "target", "class")?;
    let postures = match class {
        Value::String(class) => bounds.get_text(class),
        Value::Array(_) | Value::Object(_) => {
            return Err(fault(Text::from(
                "the target's class is a list or an object, which no bounds hold as a key",
            )));
        }
        _ => None,
    };
    let empty = Value::Object(Object::new());
    let postures = postures.unwrap_or(&empty);
    let stratum = index(target, "target", "stratum")?;
    let held: Vec<&Value> = match stratum {
        Value::String(phase) if is_phase(phase) => {
            if holds(postures, phase)? {
                object(postures, "class's postures")?
                    .get_text(phase)
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            }
        }
        _ => object(postures, "class's postures")?
            .iter()
            .map(|(_, posture)| posture)
            .collect(),
    };
    // `improvement` reads `field` at the first key comparison or before reporting no rows, so a
    // posture that is no object and stands ahead of every key faults before a missing `field`.
    let mut field = None;
    let mut rows = Vec::new();
    for posture in held {
        for (key, entry) in object(posture, "posture's entries")?.iter() {
            let wanted = match field {
                Some(wanted) => wanted,
                None => *field.insert(index(target, "target", "field")?),
            };
            let named = matches!(wanted, Value::String(name)
                if key.code_points().take_while(|&code| code != 0x2f).eq(name.code_points()));
            if named {
                rows.push(entry);
            }
        }
    }
    let field = match field {
        Some(field) => field,
        None => index(target, "target", "field")?,
    };
    if rows.is_empty() {
        return Ok(vec![text!(
            "no bound covers the target's ",
            str_of(field),
            " on ",
            str_of(class),
            "/",
            str_of(stratum),
            ", so no improvement is measured"
        )]);
    }
    let zero = Value::Integer(Integer::from(0_u64));
    for entry in rows {
        let high = match index(entry, "bound entry", "bound")? {
            Value::Array(sides) if sides.len() >= 2 => &sides[1],
            other => {
                return Err(fault(text!(
                    "the bound ",
                    repr(other),
                    " holds no upper side"
                )));
            }
        };
        if matches!(high, Value::Null) || !ordered(high, &zero)? {
            return Ok(vec![text!(
                "the target's ",
                str_of(field),
                " on ",
                str_of(class),
                " holds no upper bound below zero, so the candidate shows no measured improvement"
            )]);
        }
    }
    Ok(Vec::new())
}

/// Python's `phase in container`: a key of an object, a member of a list or a substring of a text; a
/// fault for a number, a boolean or null.
fn holds(container: &Value, phase: &Text) -> Result<bool, Refusal> {
    match container {
        Value::Object(members) => Ok(members.get_text(phase).is_some()),
        Value::Array(items) => Ok(items
            .iter()
            .any(|item| matches!(item, Value::String(item) if item == phase))),
        Value::String(text) => Ok(text.contains(phase)),
        other => Err(fault(text!(
            "the postures ",
            repr(other),
            " hold no members"
        ))),
    }
}

/// `bound_verdict` returns a revision contrast's ticket section.
///
/// `section` is the comparison section, of `baseline`, `revision`, `bounds` and `contrast`; `h` the
/// first value [`super::hit_gate`] returns, including its binding's demotions, before the caller
/// applies the report's demotions, since `validity` holds each fault that withholds a regression;
/// `uncredited` the reasons that withhold [`PASS`] and keep a
/// [`REGRESSION`]. `target` holds the citation [`cited`] gave, or null where it gave a problem, which
/// the caller then places in `validity`. For `validity` and `uncredited`, `bound_verdict` follows
/// Python's iteration: a list by its items, an object by its keys, a text by its code points.
///
/// The verdict is [`UNDECIDED`] with a truthy `validity` or a class and posture whose keys differ
/// from [`member_keys`], else [`REGRESSION`] where a member regresses, else [`PASS`] where nothing is
/// withheld and every member passes, else [`UNDECIDED`]; `merges` is true for [`PASS`] alone. The
/// tail reader is [`UNDECIDED`], so `bound_verdict` returns [`REGRESSION`] or [`UNDECIDED`].
///
/// # Errors
///
/// A fault when `section` lacks `baseline`, `revision` or `bounds`, or lacks `contrast` beside a
/// nonempty `bounds`; each fault of [`reader_verdicts`], [`bound_entries`], [`decide`],
/// [`member_keys`] and [`improvement`]; a fault when `validity` or `uncredited` is a number, a
/// boolean or null; when `statistics` lacks a statistic or its `status` up to the first status other
/// than `accepted`; and when `frame` lacks `comparison`, its `requalification` or its `frozen`, or,
/// beside a nonempty `bounds`, `fields`.
pub fn bound_verdict(
    section: &Value,
    h: &Value,
    validity: &Value,
    uncredited: &Value,
    statistics: &Value,
    frame: &Value,
    target: &Value,
) -> Result<Object, Refusal> {
    let readers = reader_verdicts(
        h,
        index(section, "section", "baseline")?,
        index(section, "section", "revision")?,
    )?;
    bound_verdict_by(
        section, &readers, validity, uncredited, statistics, frame, target,
    )
}

/// `bound_verdict_by` builds the section [`bound_verdict`] returns from `readers`, the verdicts of
/// [`H`] and [`TAIL`] with their reasons. `bound_verdict_by` accepts caller-supplied verdicts,
/// including [`PASS`] for both [`H`] and [`TAIL`].
///
/// `members` holds [`decide`] of each entry of [`bound_entries`] of the section's `bounds`, then the
/// readers. `incomplete` holds a reason for each class and posture whose keys, sorted, differ from
/// [`member_keys`] of the class, sorted. `withheld` holds `uncredited`, then [`improvement`], then
/// [`PROVISIONAL_BOUND`] unless each statistic of [`PROVISIONAL`] has the status `accepted`, then
/// [`NO_BOUND`] for empty bounds. The verdict is [`UNDECIDED`] with a truthy `validity` or any
/// `incomplete` reason, else [`REGRESSION`] where a member is [`REGRESSION`], else [`PASS`] where
/// `withheld` is empty and every member is [`PASS`], else [`UNDECIDED`]. The section holds `target`,
/// `verdict`, `merges`, `members`, the frame's `comparison.requalification` and `comparison.frozen`,
/// and `reasons`: `validity`, `incomplete`, the readers' reasons and `withheld`, in that order.
///
/// # Errors
///
/// A fault when `section` lacks `bounds`, or `contrast` beside a nonempty `bounds`; each fault of
/// [`bound_entries`], [`decide`], [`member_keys`] and [`improvement`]; a fault when `validity` or
/// `uncredited` is a number, a boolean or null, when the scan of [`PROVISIONAL`] meets a missing
/// statistic or `status` before a status other than `accepted`, when `frame` lacks `comparison`,
/// `comparison.requalification` or `comparison.frozen`, or when `bounds` is nonempty and `frame`
/// lacks `fields`; and a fault when a member's verdict is a list or an object as every member's
/// verdict is tested for [`PASS`].
pub(super) fn bound_verdict_by(
    section: &Value,
    readers: &(Object, Vec<Text>),
    validity: &Value,
    uncredited: &Value,
    statistics: &Value,
    frame: &Value,
    target: &Value,
) -> Result<Object, Refusal> {
    let bounds = index(section, "section", "bounds")?;
    let mut members = Object::new();
    for (key, entry) in bound_entries(bounds)?.iter() {
        members.insert(key.clone(), string(decide(entry)?));
    }
    for (key, verdict) in readers.0.iter() {
        members.insert(key.clone(), verdict.clone());
    }
    let incomplete = incomplete(section, bounds, frame)?;
    let accepted = accepted(statistics)?;
    let mut withheld: Vec<Value> = items_of(uncredited, "uncredited reasons")?.into_owned();
    withheld.extend(improvement(bounds, target)?.into_iter().map(Value::String));
    if !accepted {
        withheld.push(string(PROVISIONAL_BOUND));
    }
    if !truthy(bounds) {
        withheld.push(string(NO_BOUND));
    }
    let verdict = if truthy(validity) || !incomplete.is_empty() {
        UNDECIDED
    } else if members
        .iter()
        .any(|(_, verdict)| is_word(verdict, REGRESSION))
    {
        REGRESSION
    } else if withheld.is_empty() && every_pass(&members)? {
        PASS
    } else {
        UNDECIDED
    };
    let comparison = index(frame, "frame", "comparison")?;
    let mut out = Object::new();
    out.insert("target", target.clone());
    out.insert("verdict", string(verdict));
    out.insert("merges", Value::Bool(verdict == PASS));
    out.insert("members", Value::Object(members));
    for key in ["requalification", "frozen"] {
        out.insert(key, index(comparison, "frame's comparison", key)?.clone());
    }
    let mut reasons = items_of(validity, "validity reasons")?.into_owned();
    reasons.extend(incomplete.into_iter().map(Value::String));
    reasons.extend(readers.1.iter().cloned().map(Value::String));
    reasons.extend(withheld);
    out.insert("reasons", Value::Array(reasons));
    Ok(out)
}

fn incomplete(section: &Value, bounds: &Value, frame: &Value) -> Result<Vec<Text>, Refusal> {
    let mut incomplete = Vec::new();
    for (class, postures) in object(bounds, "bounds")?.iter() {
        let contrast = index(section, "section", "contrast")?;
        let mut keys = member_keys(frame, &Value::String(class.clone()), contrast)?;
        keys.sort();
        for (posture, rows) in object(postures, "class's postures")?.iter() {
            let mut held: Vec<&Text> = object(rows, "posture's entries")?
                .iter()
                .map(|(key, _)| key)
                .collect();
            held.sort();
            if !held.iter().copied().eq(keys.iter()) {
                incomplete.push(text!(
                    class,
                    "/",
                    posture,
                    " holds bounds on ",
                    listed(held),
                    ", not on ",
                    listed(&keys)
                ));
            }
        }
    }
    Ok(incomplete)
}

fn accepted(statistics: &Value) -> Result<bool, Refusal> {
    for (name, _) in object(&PROVISIONAL, "provisional statistics")?.iter() {
        let statistic = index(statistics, "statistics", &name.to_string())?;
        if !is_word(index(statistic, "statistic", "status")?, "accepted") {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `members` is nonempty and each of its verdicts is [`PASS`]; a fault where a verdict is a
/// list or an object, which a set of verdicts cannot hold.
fn every_pass(members: &Object) -> Result<bool, Refusal> {
    if members
        .iter()
        .any(|(_, verdict)| matches!(verdict, Value::Array(_) | Value::Object(_)))
    {
        return Err(fault(Text::from(
            "a member's verdict is a list or an object, which a set of verdicts cannot hold",
        )));
    }
    Ok(!members.is_empty() && members.iter().all(|(_, verdict)| is_word(verdict, PASS)))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
mod tests;
