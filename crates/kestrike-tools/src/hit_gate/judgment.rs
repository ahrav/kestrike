//! [`judge`] produces the gate receipt of a hit-gate campaign; [`render`] returns the receipt as text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::admission::{Admitted, admit_using};
use super::binding::{got, object};
use super::cell::{member, section};
use super::parse::Decode;
use super::statistics::{fault, gathered, grow, room, shown};
use super::{
    Arm, Counts, ENVELOPE, Kind, Lane, ObligationIds, Position, RUN_FIELDS, Refusal, Run,
    campaign_id, campaign_seed, check, declared_cells, judge_cell, pacing, parse, revisions,
    safety_gaps, schedule, undeclared, worst,
};
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::text::{Text, text, try_text};

type Cell = (Text, Text, u64);

type Spot = (u64, u64, u64);

struct Campaign<'c> {
    object: &'c Object,
    id: &'c Text,
    runs: &'c [Value],
}

struct Placed<'r> {
    run: &'r Object,
    id: Text,
    spot: Spot,
}

struct Revisions<'c> {
    main: &'c Text,
    candidate: &'c Text,
    seed: u64,
}

type CellJudge<'j> = dyn Fn(&Cell, &[Placed<'_>], &Revisions<'_>) -> Result<Value, Refusal> + 'j;

struct Coordinates<'r> {
    run: &'r Object,
    workload: &'r Text,
    phase: &'r Text,
    permille: u64,
    block: u64,
    slot: u64,
    repeat: u64,
}

fn found(what: impl std::fmt::Display, value: &Value) -> Refusal {
    fault(format!("{what}: {}", shown(value)))
}

fn word(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn whole(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Integer(integer)) => integer.to_string().parse().ok(),
        _ => None,
    }
}

fn shaped(campaign: &Value) -> Result<Campaign<'_>, Refusal> {
    let refused = || {
        Refusal::refused(Text::from(
            "the campaign is not an object with a non-empty campaign id and a runs list",
        ))
    };
    let Value::Object(object) = campaign else {
        return Err(refused());
    };
    let Some(Value::String(id)) = object.get("campaign") else {
        return Err(refused());
    };
    let runs: &[Value] = match object.get("runs") {
        None => &[],
        Some(Value::Array(runs)) => runs,
        Some(_) => return Err(refused()),
    };
    if id.is_empty() {
        return Err(refused());
    }
    Ok(Campaign { object, id, runs })
}

fn coordinates(run: &Value) -> Option<Coordinates<'_>> {
    let Value::Object(run) = run else {
        return None;
    };
    let (Some(Value::String(workload)), Some(Value::String(phase))) =
        (run.get("workload"), run.get("phase"))
    else {
        return None;
    };
    let [permille, block, slot, repeat] =
        ["permille", "block", "slot", "repeat"].map(|key| whole(run.get(key)));
    let Some(Value::Array(receipts)) = run.get("receipts") else {
        return None;
    };
    let paths = receipts.iter().all(|path| matches!(path, Value::String(_)));
    let samples = matches!(run.get("samples"), None | Some(Value::String(_)));
    (paths && samples).then_some(())?;
    Some(Coordinates {
        run,
        workload,
        phase,
        permille: permille?,
        block: block?,
        slot: slot?,
        repeat: repeat?,
    })
}

const OPEN: u32 = '{' as u32;
const CLOSE: u32 = '}' as u32;

fn form(kind: &str, at: usize) -> Refusal {
    fault(format!(
        "qualification.interface.run_identity holds {kind} at code point {at}; a run's id formats the \
         fields {{campaign}}, {{workload}}, {{phase}}, {{permille}}, {{block}}, {{slot}} and {{repeat}} \
         and the doubled braces {{{{ and }}}}"
    ))
}

fn unformatted(field: &Text) -> &'static str {
    let mut scanned = field.code_points();
    while let Some(code) = scanned.next() {
        match char::from_u32(code) {
            Some('{') => return "a lone brace",
            Some('[') => {
                scanned.by_ref().find(|&inner| inner == u32::from(']'));
            }
            Some(':' | '!') => break,
            _ => {}
        }
    }
    let ends = |code: &u32| matches!(char::from_u32(*code), Some('!' | ':' | '.' | '['));
    let name = Text::from_code_points(field.code_points().take_while(|code| !ends(code)))
        .expect("the code points of a text");
    let decimal = |code: u32| {
        char::from_u32(code).and_then(python::digit_value).is_some()
            && !python::is_later_digit(code)
    };
    if name.code_points().all(decimal) {
        return "a positional field";
    }
    if !RUN_FIELDS.iter().any(|known| name == *known) {
        return "a field of another name";
    }
    match field.code_points().find(ends).and_then(char::from_u32) {
        Some('.') => "an attribute of a field",
        Some('[') => "an index of a field",
        Some('!') => "a conversion of a field",
        _ => "a format specification of a field",
    }
}

fn closed_field(codes: &mut impl Iterator<Item = (usize, u32)>) -> Option<Text> {
    let mut field = Text::new();
    for (_, code) in codes {
        if code == CLOSE {
            return Some(field);
        }
        field.push_code_point(code).expect("a code point of a text");
    }
    None
}

fn run_identity(template: &Text, campaign: &Text, at: &Coordinates<'_>) -> Result<Text, Refusal> {
    let mut id = Text::new();
    let mut codes = template.code_points().enumerate().peekable();
    while let Some((index, code)) = codes.next() {
        let doubled =
            matches!(code, OPEN | CLOSE) && codes.next_if(|&(_, next)| next == code).is_some();
        match code {
            OPEN | CLOSE if doubled => id.push_code_point(code).expect("a brace is a code point"),
            CLOSE => return Err(form("a lone brace", index)),
            OPEN => {
                let field = closed_field(&mut codes).ok_or_else(|| form("a lone brace", index))?;
                match field.to_str() {
                    Some("campaign") => id.push_text(campaign),
                    Some("workload") => id.push_text(at.workload),
                    Some("phase") => id.push_text(at.phase),
                    Some("permille") => id.push_str(&at.permille.to_string()),
                    Some("block") => id.push_str(&at.block.to_string()),
                    Some("slot") => id.push_str(&at.slot.to_string()),
                    Some("repeat") => id.push_str(&at.repeat.to_string()),
                    _ => return Err(form(unformatted(&field), index)),
                }
            }
            _ => id.push_code_point(code).expect("a code point of a text"),
        }
    }
    Ok(id)
}

#[cfg(test)]
pub(super) fn formatted_id(
    template: &Text,
    campaign: &Text,
    (workload, phase, permille): &Cell,
    [block, slot, repeat]: [u64; 3],
) -> Result<Text, Refusal> {
    let run = Object::new();
    let at = Coordinates {
        run: &run,
        workload,
        phase,
        permille: *permille,
        block,
        slot,
        repeat,
    };
    run_identity(template, campaign, &at)
}

fn manifest_qualification(document: &Value) -> Result<&Value, Refusal> {
    member(
        object(document, "the manifest")?,
        "qualification",
        "manifest",
    )
}

fn qualification(document: &Value) -> Result<(&Value, &Object), Refusal> {
    let value = manifest_qualification(document)?;
    Ok((value, object(value, "manifest.qualification")?))
}

fn template(q: &Object) -> Result<&Text, Refusal> {
    let interface = section(q, "interface", "qualification")?;
    match member(interface, "run_identity", "qualification.interface")? {
        Value::String(template) => Ok(template),
        other => Err(found(
            "qualification.interface.run_identity is no text",
            other,
        )),
    }
}

fn verdict_of(value: &Value) -> Result<&Value, Refusal> {
    member(
        object(value, "a cell's judgment")?,
        "verdict",
        "a cell's judgment",
    )
}

fn unjudged(reasons: Vec<Value>) -> Object {
    let mut result = Object::new();
    result.insert("verdict", word("inconclusive"));
    result.insert("reasons", Value::Array(reasons));
    result
}

/// The words a receipt holds for [`Refusal::unfit`].
const UNFIT_REASON: &str = "MemoryError: ";

/// For [`Kind::Refused`], the receipt uses `Refusal: ` followed by the sentence. It uses
/// `MemoryError: ` for [`Refusal::unfit`], which `room` and `grow` return for a reservation the
/// allocator refuses, and the sentence alone for every other fault. A catch that writes the marked
/// fault into a receipt takes these words from [`unfit_reason`], whose request can fail.
pub(crate) fn reason(refusal: &Refusal) -> Value {
    Value::String(match refusal.kind() {
        Kind::Refused => text!("Refusal: ", refusal.sentence()),
        Kind::Fault if refusal.is_unfit() => Text::from(UNFIT_REASON),
        Kind::Fault => refusal.sentence().clone(),
    })
}

/// `unfit_reason` is the text that [`reason`] gives for [`Refusal::unfit`], built by a request
/// that can fail.
///
/// # Errors
///
/// `unfit_reason` returns [`Refusal::unfit`] where the text finds no room.
pub(crate) fn unfit_reason() -> Result<Text, Refusal> {
    try_text!(UNFIT_REASON).map_err(|_| Refusal::unfit())
}

/// `unjudged_of` is the entry of a cell whose judgment ended in `refusal`: an `inconclusive`
/// verdict with the refusal's [`reason`] as its one reason.
///
/// # Errors
///
/// For [`Refusal::unfit`] the entry is built by requests that can fail, and one that finds no room
/// returns the marked fault in the entry's place.
fn unjudged_of(refusal: &Refusal) -> Result<Object, Refusal> {
    if !refusal.is_unfit() {
        return Ok(unjudged(vec![reason(refusal)]));
    }
    let unfit = |_| Refusal::unfit();
    let verdict = try_text!("verdict").map_err(unfit)?;
    let reasons = try_text!("reasons").map_err(unfit)?;
    let inconclusive = try_text!("inconclusive").map_err(unfit)?;
    let words = unfit_reason()?;
    let mut list = Vec::new();
    list.try_reserve_exact(1).map_err(unfit)?;
    list.push(Value::String(words));
    let mut result = Object::new();
    result.try_insert(verdict, Value::String(inconclusive))?;
    result.try_insert(reasons, Value::Array(list))?;
    Ok(result)
}

fn cell_key(workload: &Text, phase: &Text, share: u64) -> Text {
    Text::join("/", [workload, phase, &Text::from(share.to_string())])
}

fn blocked(q: &Object, (workload, phase, _): &Cell) -> Result<Vec<Value>, Refusal> {
    let mut blockers = Vec::new();
    for (key, name) in [("workloads", workload), ("phases", phase)] {
        let entry = section(q, key, "qualification")?
            .get_text(name)
            .ok_or_else(|| {
                fault(format!(
                    "qualification.{key} holds no entry of a cell's name"
                ))
            })?;
        let entry = match entry {
            Value::Object(entry) => entry,
            other => object(other, &format!("an entry of qualification.{key}"))?,
        };
        if let Some(blocker) = entry
            .get("blocked")
            .filter(|blocker| python::truthy(blocker))
        {
            blockers.push(blocker.clone());
        }
    }
    Ok(blockers)
}

/// `document` and `campaign` must satisfy the JSON reader's nesting limit of [`json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `judge` returns the refusal, of either kind, of the campaign's shape, of the manifest's
/// qualification and of the manifest's check against `ids`. A refusal or a fault inside a cell's
/// judgment is that cell's `inconclusive` entry and no error of `judge`, with two exceptions:
/// `judge` returns [`Refusal::unfit`] where the entry for that fault finds no room, and the faults
/// that a cell's judgment returns ahead of its catch, of the manifest's qualification and of its
/// own lists.
pub fn judge(
    document: &Value,
    digest: &Text,
    ids: &ObligationIds,
    campaign: &Value,
    lane: &Lane<'_>,
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    judge_using(
        document,
        digest,
        ids,
        campaign,
        (lane, parse),
        campaign_sha256,
        judge_sha256,
    )
}

pub(super) fn judge_using(
    document: &Value,
    digest: &Text,
    ids: &ObligationIds,
    campaign: &Value,
    (lane, decode): (&Lane<'_>, Decode),
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    let campaign = shaped(campaign)?;
    manifest_qualification(document)?;
    let open_items = check(document, ids)?;
    let cells = |cell: &Cell, runs: &[Placed<'_>], pair: &Revisions<'_>| {
        judge_runs(lane, document, digest, cell, runs, pair, decode)
    };
    judged(
        document,
        digest,
        &campaign,
        open_items,
        &cells,
        campaign_sha256,
        judge_sha256,
    )
}

/// Returns `receipt` as JSON text with sorted keys, indented by one space, with a non-finite float
/// written as `NaN`, `Infinity` or `-Infinity`, and a final line feed.
///
/// # Errors
///
/// [`Refusal::unfit`] where a reservation for the text fails.
pub fn render(receipt: &Value) -> Result<String, Refusal> {
    let mut text = json::try_indented_by_nonfinite(receipt, 1)?;
    text.try_reserve(1).map_err(|_| Refusal::unfit())?;
    text.push('\n');
    Ok(text)
}

enum Gate<'c> {
    Open(Revisions<'c>),
    Blocked(Text),
}

fn gated<'c>(
    q_value: &Value,
    campaign: &Campaign<'c>,
    main: &'c Value,
    candidate: &'c Value,
    seed: Option<u64>,
) -> Result<Gate<'c>, Refusal> {
    let (Value::String(main), Value::String(candidate), Some(seed)) = (main, candidate, seed)
    else {
        return Ok(Gate::Blocked(Text::from(
            "no distinct main and candidate revisions",
        )));
    };
    let id = campaign_id(seed);
    if *campaign.id != id.as_str() {
        return Ok(Gate::Blocked(text!(
            "the campaign id is not ",
            id,
            ", the one campaign of this manifest and revision pair"
        )));
    }
    if !undeclared(q_value)?.is_empty() {
        return Ok(Gate::Blocked(Text::from("no predeclared protocol")));
    }
    Ok(Gate::Open(Revisions {
        main,
        candidate,
        seed,
    }))
}

#[derive(Default)]
struct Tally {
    reasons: Vec<Value>,
    verdicts: Vec<Value>,
}

impl Tally {
    fn verdict(&mut self, verdict: Value) -> Result<(), Refusal> {
        if self.verdicts.len() == self.verdicts.capacity() {
            grow(&mut self.verdicts, 1)?;
        }
        self.verdicts.push(verdict);
        Ok(())
    }

    fn inconclusive(&mut self, reasons: Vec<Value>) -> Result<(), Refusal> {
        if self.reasons.capacity() - self.reasons.len() < reasons.len() {
            grow(&mut self.reasons, reasons.len())?;
        }
        self.reasons.extend(reasons);
        self.verdict(word("inconclusive"))
    }
}

struct Groups<'r> {
    cells: Vec<(Cell, Vec<Placed<'r>>)>,
    index: HashMap<(&'r Text, &'r Text, u64), usize>,
}

impl Groups<'_> {
    fn runs(&self, (workload, phase, share): &Cell) -> &[Placed<'_>] {
        self.index
            .get(&(workload, phase, *share))
            .map_or(&[], |&at| &self.cells[at].1)
    }
}

fn grouped<'r>(
    q: &Object,
    campaign: &Campaign<'r>,
    tally: &mut Tally,
) -> Result<Groups<'r>, Refusal> {
    let mut groups = Groups {
        cells: Vec::new(),
        index: HashMap::new(),
    };
    let mut seen: HashSet<Text> = HashSet::new();
    let unfit = |_| Refusal::unfit();
    seen.try_reserve(campaign.runs.len()).map_err(unfit)?;
    let mut formatted = None;
    for (at, run) in campaign.runs.iter().enumerate() {
        let Some(place) = coordinates(run) else {
            return Err(Refusal::refused(text!(
                "campaign run ",
                at,
                " has malformed coordinates"
            )));
        };
        let format = match formatted {
            Some(format) => format,
            None => *formatted.insert(template(q)?),
        };
        let id = run_identity(format, campaign.id, &place)?;
        if seen.contains(&id) {
            tally.inconclusive(vec![Value::String(text!(
                "run ",
                id,
                " repeats an identity; a stopped repeat is missing, never retried"
            ))])?;
        } else {
            seen.insert(id.clone());
        }
        let placed = Placed {
            run: place.run,
            id,
            spot: (place.block, place.slot, place.repeat),
        };
        let probe = (place.workload, place.phase, place.permille);
        let slot = match groups.index.get(&probe) {
            Some(&slot) => slot,
            None => {
                groups.index.try_reserve(1).map_err(unfit)?;
                grow(&mut groups.cells, 1)?;
                groups.index.insert(probe, groups.cells.len());
                let cell = (place.workload.clone(), place.phase.clone(), place.permille);
                groups.cells.push((cell, Vec::new()));
                groups.cells.len() - 1
            }
        };
        let runs = &mut groups.cells[slot].1;
        grow(runs, 1)?;
        runs.push(placed);
    }
    Ok(groups)
}

fn cell_result(
    q: &Object,
    cell: &Cell,
    runs: &[Placed<'_>],
    gate: &Gate<'_>,
    cell_judge: &CellJudge<'_>,
) -> Result<Value, Refusal> {
    let blockers = blocked(q, cell)?;
    let reasons = if !blockers.is_empty() {
        blockers
    } else if runs.is_empty() {
        vec![word("no runs of the declared cell")]
    } else {
        match gate {
            Gate::Blocked(blocker) => vec![Value::String(blocker.clone())],
            Gate::Open(pair) => return cell_judge(cell, runs, pair),
        }
    };
    Ok(Value::Object(unjudged(reasons)))
}

fn identities_reason(cells: &Object) -> Result<Option<Value>, Refusal> {
    let mut first: Option<(&Text, String)> = None;
    let mut others = Vec::new();
    for (name, result) in cells.iter() {
        let Some(identity) = object(result, "a cell's judgment")?.get("identity") else {
            continue;
        };
        let written = json::line_sorted(identity);
        match &first {
            None => first = Some((name, written)),
            Some((_, seen)) if *seen != written => {
                grow(&mut others, 1)?;
                others.push(Value::String(name.clone()));
            }
            Some(_) => {}
        }
    }
    let Some((first, _)) = first else {
        return Ok(None);
    };
    Ok((!others.is_empty()).then(|| {
        Value::String(text!(
            "cells ",
            python::repr(&Value::Array(others)),
            " ran on another host, volume, PCI functions, ENI address, toolchain or dependency set \
             than ",
            *first
        ))
    }))
}

fn judged(
    document: &Value,
    digest: &Text,
    campaign: &Campaign<'_>,
    open_items: Vec<Text>,
    cell_judge: &CellJudge<'_>,
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    let (q_value, q) = qualification(document)?;
    let main = got(campaign.object, "main");
    let candidate = got(campaign.object, "candidate");
    let seed = match (main, candidate) {
        (Value::String(m), Value::String(c)) if revisions(main, candidate) => {
            Some(campaign_seed(digest, m, c).ok_or_else(|| {
                fault(
                    "the manifest's digest, main or candidate holds a lone surrogate, which has no \
                     UTF-8 form"
                        .to_owned(),
                )
            })?)
        }
        _ => None,
    };
    let mut receipt = Object::new();
    receipt.insert("envelope", ENVELOPE.clone());
    receipt.insert("manifest_sha256", Value::String(digest.clone()));
    receipt.insert(
        "campaign_sha256",
        campaign_sha256.map_or(Value::Null, |sha256| Value::String(sha256.clone())),
    );
    receipt.insert("judge_sha256", Value::String(judge_sha256.clone()));
    receipt.insert("campaign", Value::String(campaign.id.clone()));
    receipt.insert("main", main.clone());
    receipt.insert("candidate", candidate.clone());
    receipt.insert(
        "seed",
        seed.map_or(Value::Null, |seed| Value::Integer(Integer::from(seed))),
    );
    let mut tally = Tally::default();
    if !open_items.is_empty() {
        tally.verdict(word("inconclusive"))?;
    }
    receipt.insert(
        "open",
        Value::Array(open_items.into_iter().map(Value::String).collect()),
    );
    let gate = gated(q_value, campaign, main, candidate, seed)?;
    if let Gate::Blocked(blocker) = &gate {
        tally.inconclusive(vec![Value::String(blocker.clone())])?;
    }
    let groups = grouped(q, campaign, &mut tally)?;
    let declared = declared_cells(q_value)?;
    let publish = member(
        section(q, "pacing", "qualification")?,
        "phase",
        "qualification.pacing",
    )?;
    let outside = groups
        .cells
        .iter()
        .map(|(cell, _)| cell)
        .filter(|cell| !declared.contains(cell))
        .map(|cell| (cell, false));
    let mut cells = Object::new();
    for (cell, in_manifest) in declared.iter().map(|cell| (cell, true)).chain(outside) {
        let result = if in_manifest {
            cell_result(q, cell, groups.runs(cell), &gate, cell_judge)?
        } else {
            Value::Object(unjudged(vec![word("the cell is outside the manifest")]))
        };
        let publishing = matches!(publish, Value::String(publish) if *publish == cell.1);
        let verdict = if !in_manifest || !publishing {
            Some(verdict_of(&result)?.clone())
        } else {
            None
        };
        cells.insert(cell_key(&cell.0, &cell.1, cell.2), result);
        if let Some(verdict) = verdict {
            tally.verdict(verdict)?;
        }
    }
    if let Some(identities) = identities_reason(&cells)? {
        tally.inconclusive(vec![identities])?;
    }
    let bound = bound_of(&cells)?;
    let gaps = safety_gaps(
        got(campaign.object, "safety"),
        got(campaign.object, "campaign"),
        &bound,
    );
    if !gaps.is_empty() {
        tally.inconclusive(gaps.into_iter().map(Value::String).collect())?;
    }
    let selection = paced(q, publish, &cells)?;
    tally.verdict(verdict_of(&selection)?.clone())?;
    receipt.insert("cells", Value::Object(cells));
    receipt.insert("reasons", Value::Array(std::mem::take(&mut tally.reasons)));
    receipt.insert("pacing", selection);
    let recovery = member(
        section(q, "recovery", "qualification")?,
        "blocked",
        "qualification.recovery",
    )?;
    receipt.insert("recovery", Value::Object(unjudged(vec![recovery.clone()])));
    tally.verdict(word("inconclusive"))?;
    let preservation = section(q, "preservation", "qualification")?;
    let path = "qualification.preservation";
    if !python::truthy(member(preservation, "qualified", path)?) {
        let mut handoff = Object::new();
        handoff.insert(
            "obligation",
            member(preservation, "obligation", path)?.clone(),
        );
        handoff.insert("reason", member(preservation, "handoff", path)?.clone());
        receipt.insert("handoff", Value::Object(handoff));
        tally.verdict(word("handoff"))?;
    }
    receipt.insert("verdict", word(worst(&tally.verdicts)));
    Ok(Value::Object(receipt))
}

fn bound_of(cells: &Object) -> Result<BTreeSet<Text>, Refusal> {
    let mut bound = BTreeSet::new();
    for (_, result) in cells.iter() {
        let Some(ids) = object(result, "a cell's judgment")?.get("bound") else {
            continue;
        };
        let Some(ids) = python::iterated(ids) else {
            return Err(found("a cell's bound hardware cannot be iterated", ids));
        };
        for id in ids.iter() {
            match id {
                Value::String(id) => {
                    bound.insert(id.clone());
                }
                other => {
                    return Err(found(
                        "a cell's bound hardware holds an id that is no text",
                        other,
                    ));
                }
            }
        }
    }
    Ok(bound)
}

fn paced(q: &Object, publish: &Value, cells: &Object) -> Result<Value, Refusal> {
    let path = "qualification.pacing";
    let ladder = member(
        section(q, "pacing", "qualification")?,
        "ladder_permille",
        path,
    )?;
    let Value::Array(ladder) = ladder else {
        return Err(found(
            "qualification.pacing.ladder_permille is no list",
            ladder,
        ));
    };
    let Value::String(publish) = publish else {
        return Err(found("qualification.pacing.phase is no text", publish));
    };
    let workloads = section(q, "workloads", "qualification")?;
    let mut shares = Vec::new();
    let mut verdicts = BTreeMap::new();
    for share in ladder {
        let Some(share) = whole(Some(share)) else {
            return Err(fault(format!(
                "qualification.pacing.ladder_permille holds a share that is no integer from 0 to {}: {}",
                u64::MAX,
                shown(share)
            )));
        };
        let mut at_share = Vec::new();
        for (workload, _) in workloads.iter() {
            let key = cell_key(workload, publish, share);
            let result = cells.get_text(&key).ok_or_else(|| {
                fault("the receipt holds no cell of a workload at a share of the ladder".to_owned())
            })?;
            at_share.push(verdict_of(result)?.clone());
        }
        verdicts.insert(share, worst(&at_share));
        shares.push(share);
    }
    pacing(&shares, &verdicts).ok_or_else(|| {
        fault(
            "qualification.pacing.ladder_permille is empty, so no publish share is selected"
                .to_owned(),
        )
    })
}

fn count(protocol: &Object, key: &str) -> Result<u32, Refusal> {
    let value = member(protocol, key, "qualification.protocol")?;
    whole(Some(value))
        .and_then(|number| u32::try_from(number).ok())
        .ok_or_else(|| {
            fault(format!(
                "qualification.protocol.{key} is no count from 0 to {}: {}",
                u32::MAX,
                shown(value)
            ))
        })
}

fn spot(position: &Position) -> Spot {
    (
        position.block,
        u64::from(position.slot),
        u64::from(position.repeat),
    )
}

fn unscheduled() -> Value {
    Value::Object(unjudged(vec![word(
        "the runs are not exactly the cell's schedule",
    )]))
}

/// `judge_runs` judges one cell over the runs the campaign gives it. A refusal or a fault that
/// the admission of the scheduled runs and the judgment behind it return becomes the cell's
/// `inconclusive` entry, with that refusal's reason.
///
/// # Errors
///
/// `judge_runs` returns the faults of the manifest's qualification and of its own lists, and
/// [`Refusal::unfit`] where the entry of a marked fault finds no room.
fn judge_runs(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    cell: &Cell,
    runs: &[Placed<'_>],
    pair: &Revisions<'_>,
    decode: Decode,
) -> Result<Value, Refusal> {
    let (q_value, q) = qualification(document)?;
    let protocol = section(q, "protocol", "qualification")?;
    let seed = Text::from(pair.seed.to_string());
    let share = Text::from(cell.2.to_string());
    let key = [&seed, &cell.0, &cell.1, &share];
    if key.iter().any(|part| part.to_str().is_none()) {
        return Err(fault(
            "the schedule's key of a cell holds a lone surrogate, which has no UTF-8 form"
                .to_owned(),
        ));
    }
    let counts = Counts {
        null_blocks: count(protocol, "null_blocks")?,
        blocks: count(protocol, "blocks")?,
        repeats: count(protocol, "repeats")?,
    };
    let expected = schedule(&seed, [&cell.0, &cell.1, &share], counts)
        .expect("each part of the schedule's key is UTF-8");
    if runs.len() != expected.len() {
        return Ok(unscheduled());
    }
    let mut spots: Vec<(Spot, usize)> = Vec::new();
    room(&mut spots, runs.len())?;
    spots.extend(runs.iter().enumerate().map(|(at, run)| (run.spot, at)));
    spots.sort_unstable();
    if spots
        .windows(2)
        .any(|adjacent| adjacent[0].0 == adjacent[1].0)
    {
        return Ok(unscheduled());
    }
    let mut order: Vec<(&Position, &Placed<'_>)> = Vec::new();
    room(&mut order, expected.len())?;
    for position in &expected {
        match spots.binary_search_by_key(&spot(position), |&(stored, _)| stored) {
            Ok(at) => order.push((position, &runs[spots[at].1])),
            Err(_) => return Ok(unscheduled()),
        }
    }
    let judging = Judging {
        lane,
        document,
        digest,
        q_value,
        q,
        pair,
        decode,
    };
    let mut bound = BTreeSet::new();
    let outcome = admitted(&judging, cell, &order, &mut bound);
    let mut result = match outcome {
        Ok(admitted) => {
            let mut result = admitted.result;
            result.insert("runs", admitted.evidence);
            result.insert("identity", admitted.identity);
            result
        }
        Err(refusal) => unjudged_of(&refusal)?,
    };
    result.insert(
        "bound",
        Value::Array(bound.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(result))
}

fn identity_object(entry: &Admitted) -> Result<Object, Refusal> {
    let mut identity = Object::new();
    for (key, value) in entry.identity() {
        let Value::String(key) = key else {
            return Err(found(
                "an admitted run's identity holds a role key that is no text",
                key,
            ));
        };
        identity.insert(key.clone(), value.clone());
    }
    Ok(identity)
}

fn roles_of(q: &Object) -> Result<std::borrow::Cow<'_, [Value]>, Refusal> {
    let interface = section(q, "interface", "qualification")?;
    let roles = member(interface, "roles", "qualification.interface")?;
    python::iterated(roles)
        .ok_or_else(|| found("qualification.interface.roles cannot be iterated", roles))
}

/// `bind` inserts each nonempty text of the role's `instance` and `volumes` into `bound`, skips
/// falsy values and faults on any other. For a manifest that `check` took, the entry `bind` finds
/// for a role is the hardware `admit` wrote for that role's receipts.
fn bind(
    entry: &Admitted,
    role: &Value,
    place: usize,
    bound: &mut BTreeSet<Text>,
) -> Result<(), Refusal> {
    let path = || format!("the role at place {place} of qualification.interface.roles");
    let Some(identity) = entry.identity_of(role) else {
        return Err(fault(format!(
            "the receipts of an admitted run hold no section of {}",
            path()
        )));
    };
    let identity = match identity {
        Value::Object(identity) => identity,
        other => object(other, &format!("the identity entry of {}", path()))?,
    };
    let instance = member(identity, "instance", "the identity entry")?;
    let volumes = member(identity, "volumes", "the identity entry")?;
    let Some(volumes) = python::iterated(volumes) else {
        return Err(found(
            format_args!(
                "the identity entry of {} holds volumes that cannot be iterated",
                path()
            ),
            volumes,
        ));
    };
    for id in std::iter::once(instance).chain(volumes.iter()) {
        match id {
            Value::String(id) if !id.is_empty() => {
                bound.insert(id.clone());
            }
            other if !python::truthy(other) => {}
            other => {
                return Err(found(
                    format_args!(
                        "the identity entry of {} holds hardware that is no text",
                        path()
                    ),
                    other,
                ));
            }
        }
    }
    Ok(())
}

struct Taken<'a> {
    entry: Admitted,
    position: &'a Position,
    revision: &'a Text,
    id: &'a Text,
}

struct Judged {
    result: Object,
    evidence: Value,
    identity: Value,
}

struct Judging<'j> {
    lane: &'j Lane<'j>,
    document: &'j Value,
    digest: &'j Text,
    q_value: &'j Value,
    q: &'j Object,
    pair: &'j Revisions<'j>,
    decode: Decode,
}

fn admitted(
    judging: &Judging<'_>,
    cell: &Cell,
    order: &[(&Position, &Placed<'_>)],
    bound: &mut BTreeSet<Text>,
) -> Result<Judged, Refusal> {
    let Judging {
        lane,
        document,
        digest,
        q,
        pair,
        decode,
        ..
    } = *judging;
    let mut taken: Vec<Taken<'_>> = Vec::new();
    room(&mut taken, order.len())?;
    let mut previous = word("none");
    let mut interface_roles = None;
    for &(position, run) in order {
        let revision = if position.null || position.arm == Arm::A {
            pair.main
        } else {
            pair.candidate
        };
        let entry = admit_using(
            lane,
            document,
            digest,
            run.run,
            &run.id,
            (revision, pair.seed),
            decode,
        )?;
        let roles = match &interface_roles {
            Some(roles) => roles,
            None => interface_roles.insert(roles_of(q)?),
        };
        for (place, role) in roles.iter().enumerate() {
            bind(&entry, role, place, bound)?;
        }
        if !python::equal(entry.previous(), &previous) {
            return Err(Refusal::refused(text!(
                "run ",
                run.id,
                " names ",
                python::str_of(entry.previous()),
                " as its predecessor, not ",
                python::str_of(&previous),
                ": the runs did not run in schedule order, A/A null first"
            )));
        }
        previous = Value::String(entry.file().clone());
        taken.push(Taken {
            entry,
            position,
            revision,
            id: &run.id,
        });
    }
    let mut evidence = Vec::new();
    room(&mut evidence, taken.len())?;
    for run in &taken {
        let mut entry = Object::new();
        entry.insert("id", Value::String(run.id.clone()));
        entry.insert("samples_sha256", Value::String(run.entry.file().clone()));
        evidence.push(Value::Object(entry));
    }
    let identity = held_alike(&taken, pair)?;
    let mut runs = Vec::new();
    room(&mut runs, taken.len())?;
    for run in taken {
        let source = run.entry.source();
        runs.push(Run {
            id: run.id.clone(),
            block: run.position.block,
            slot: u64::from(run.position.slot),
            arm: run.position.arm,
            null: run.position.null,
            samples: run.entry.into_samples(),
            source,
        });
    }
    let result = judge_cell(judging.q_value, &cell.0, &runs)?;
    let Value::Object(result) = result else {
        return Err(found("a cell's judgment is no object", &result));
    };
    Ok(Judged {
        result,
        evidence: Value::Array(evidence),
        identity: Value::Object(identity),
    })
}

fn single<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

fn held_alike(taken: &[Taken<'_>], pair: &Revisions<'_>) -> Result<Object, Refusal> {
    let mut lines = gathered(|| taken.iter().map(|run| run.entry.lines()))?;
    lines.sort_unstable();
    lines.dedup();
    if lines.len() != taken.len() {
        return Err(Refusal::refused(Text::from(
            "two runs hold the same sample lines",
        )));
    }
    drop(lines);
    let mut first = None;
    let mut agree = true;
    for run in taken {
        let identity = Value::Object(identity_object(&run.entry)?);
        let written = json::line_sorted(&identity);
        match &first {
            Some((_, seen)) => agree &= *seen == written,
            None => first = Some((identity, written)),
        }
    }
    let (true, Some((Value::Object(mut identity), _))) = (agree, first) else {
        return Err(Refusal::refused(Text::from(
            "the runs differ in host, volume, PCI functions, ENI address or toolchain",
        )));
    };
    let mut built = Object::new();
    for (name, revision) in [("main", pair.main), ("candidate", pair.candidate)] {
        let of_revision = taken.iter().filter(|run| run.revision == revision);
        let Some(set) = single(of_revision.map(|run| json::line(run.entry.dependencies()))) else {
            return Err(Refusal::refused(text!(
                "the runs of revision ",
                revision,
                " built different dependencies"
            )));
        };
        built.insert(
            name,
            Value::String(Text::from(python::hexdigest(set.as_bytes()))),
        );
    }
    if single(taken.iter().map(|run| run.entry.plan())).is_none() {
        return Err(Refusal::refused(Text::from(
            "the runs differ in client slots or source",
        )));
    }
    identity.insert("dependencies", Value::Object(built));
    Ok(identity)
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
