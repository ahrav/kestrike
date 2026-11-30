//! [`judge`] produces the gate receipt of a hit-gate campaign; [`render`] returns the receipt as text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::admission::Admitted;
use super::cell::{member, section};
use super::statistics::{fault, gathered, grow, room, shown};
use super::{
    Arm, Counts, ENVELOPE, Kind, Lane, ObligationIds, Position, RUN_FIELDS, Refusal, Run, admit,
    campaign_id, campaign_seed, check, declared_cells, judge_cell, pacing, revisions, safety_gaps,
    schedule, undeclared, worst,
};
use crate::json::{self, Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

static NULL: Value = Value::Null;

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
    let ends = |code: &u32| matches!(char::from_u32(*code), Some('!' | ':' | '.' | '['));
    let name = Text::from_code_points(field.code_points().take_while(|code| !ends(code)))
        .expect("the code points of a text");
    if name.code_points().all(|code| (0x30..=0x39).contains(&code)) {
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
    let value = |field: &Text| -> Option<Text> {
        let number = |value: u64| Some(Text::from(value.to_string()));
        match field.to_str()? {
            "campaign" => Some(campaign.clone()),
            "workload" => Some(at.workload.clone()),
            "phase" => Some(at.phase.clone()),
            "permille" => number(at.permille),
            "block" => number(at.block),
            "slot" => number(at.slot),
            "repeat" => number(at.repeat),
            _ => None,
        }
    };
    let mut id = Text::new();
    let mut codes = template.code_points().enumerate().peekable();
    while let Some((at, code)) = codes.next() {
        let doubled =
            matches!(code, OPEN | CLOSE) && codes.next_if(|&(_, next)| next == code).is_some();
        match code {
            OPEN | CLOSE if doubled => id.push_code_point(code).expect("a brace is a code point"),
            CLOSE => return Err(form("a lone brace", at)),
            OPEN => {
                let field = closed_field(&mut codes).ok_or_else(|| form("a lone brace", at))?;
                let found = value(&field).ok_or_else(|| form(unformatted(&field), at))?;
                id.push_text(&found);
            }
            _ => id.push_code_point(code).expect("a code point of a text"),
        }
    }
    Ok(id)
}

fn manifest_qualification(document: &Value) -> Result<&Value, Refusal> {
    match document {
        Value::Object(document) => member(document, "qualification", "manifest"),
        other => Err(found("the manifest is no object", other)),
    }
}

fn qualification(document: &Value) -> Result<(&Value, &Object), Refusal> {
    match manifest_qualification(document)? {
        value @ Value::Object(q) => Ok((value, q)),
        other => Err(found("manifest.qualification is no object", other)),
    }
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

fn judged_object(value: &Value) -> Result<&Object, Refusal> {
    match value {
        Value::Object(result) => Ok(result),
        other => Err(found("a cell's judgment is no object", other)),
    }
}

fn verdict_of(value: &Value) -> Result<&Value, Refusal> {
    member(judged_object(value)?, "verdict", "a cell's judgment")
}

fn unjudged(reasons: Vec<Value>) -> Object {
    let mut result = Object::new();
    result.insert("verdict", word("inconclusive"));
    result.insert("reasons", Value::Array(reasons));
    result
}

fn reason(refusal: &Refusal) -> Value {
    Value::String(match refusal.kind() {
        Kind::Refused => text!("Refusal: ", refusal.sentence()),
        Kind::Fault => refusal.sentence().clone(),
    })
}

fn cell_key((workload, phase, share): &Cell) -> Text {
    Text::join("/", [workload, phase, &Text::from(share.to_string())])
}

fn blocked(q: &Object, (workload, phase, _): &Cell) -> Result<Vec<Value>, Refusal> {
    let mut reasons = Vec::new();
    for (key, name) in [("workloads", workload), ("phases", phase)] {
        let entry = section(q, key, "qualification")?
            .get_text(name)
            .ok_or_else(|| {
                fault(format!(
                    "qualification.{key} holds no entry of a cell's name"
                ))
            })?;
        let Value::Object(entry) = entry else {
            return Err(found(
                format_args!("an entry of qualification.{key} is no object"),
                entry,
            ));
        };
        if let Some(reason) = entry.get("blocked").filter(|reason| python::truthy(reason)) {
            reasons.push(reason.clone());
        }
    }
    Ok(reasons)
}

pub fn judge(
    document: &Value,
    digest: &Text,
    ids: &ObligationIds,
    campaign: &Value,
    lane: &Lane<'_>,
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    let campaign = shaped(campaign)?;
    manifest_qualification(document)?;
    let open = check(document, ids)?;
    let cells = |cell: &Cell, runs: &[Placed<'_>], pair: &Revisions<'_>| {
        judge_runs(lane, document, digest, cell, runs, pair)
    };
    judged(
        document,
        digest,
        &campaign,
        open,
        &cells,
        campaign_sha256,
        judge_sha256,
    )
}

pub fn render(receipt: &Value) -> String {
    let mut text = json::indented_by_nonfinite(receipt, 1);
    text.push('\n');
    text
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
            grow(&mut self.verdicts, 1, "the campaign's verdicts")?;
        }
        self.verdicts.push(verdict);
        Ok(())
    }

    fn inconclusive(&mut self, reasons: Vec<Value>) -> Result<(), Refusal> {
        if self.reasons.capacity() - self.reasons.len() < reasons.len() {
            grow(&mut self.reasons, reasons.len(), "the campaign's reasons")?;
        }
        self.reasons.extend(reasons);
        self.verdict(word("inconclusive"))
    }
}

struct Groups<'r> {
    cells: Vec<(Cell, Vec<Placed<'r>>)>,
    index: HashMap<Cell, usize>,
}

impl Groups<'_> {
    fn runs(&self, cell: &Cell) -> &[Placed<'_>] {
        self.index.get(cell).map_or(&[], |&at| &self.cells[at].1)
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
    let unfit = |_| fault("the campaign's run ids do not fit in memory".to_owned());
    seen.try_reserve(campaign.runs.len()).map_err(unfit)?;
    for (at, run) in campaign.runs.iter().enumerate() {
        let Some(place) = coordinates(run) else {
            return Err(Refusal::refused(text!(
                "campaign run ",
                at,
                " has malformed coordinates"
            )));
        };
        let id = run_identity(template(q)?, campaign.id, &place)?;
        if !seen.insert(id.clone()) {
            tally.inconclusive(vec![Value::String(text!(
                "run ",
                id,
                " repeats an identity; a stopped repeat is missing, never retried"
            ))])?;
        }
        let cell = (place.workload.clone(), place.phase.clone(), place.permille);
        let placed = Placed {
            run: place.run,
            id,
            spot: (place.block, place.slot, place.repeat),
        };
        let slot = match groups.index.get(&cell) {
            Some(&slot) => slot,
            None => {
                groups.index.try_reserve(1).map_err(unfit)?;
                grow(&mut groups.cells, 1, "the campaign's cells")?;
                groups.index.insert(cell.clone(), groups.cells.len());
                groups.cells.push((cell, Vec::new()));
                groups.cells.len() - 1
            }
        };
        let runs = &mut groups.cells[slot].1;
        grow(runs, 1, "the runs of a cell")?;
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
    let blocked = blocked(q, cell)?;
    let reasons = if !blocked.is_empty() {
        blocked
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
    let mut identities = Vec::new();
    for (name, result) in cells.iter() {
        if let Some(identity) = judged_object(result)?.get("identity") {
            identities.push((name, json::line_sorted(identity)));
        }
    }
    let Some((first, written)) = identities.first() else {
        return Ok(None);
    };
    let others: Vec<Value> = identities
        .iter()
        .filter(|(_, other)| other != written)
        .map(|(name, _)| Value::String((*name).clone()))
        .collect();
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
    open: Vec<Text>,
    cell_judge: &CellJudge<'_>,
    campaign_sha256: Option<&Text>,
    judge_sha256: &Text,
) -> Result<Value, Refusal> {
    let (q_value, q) = qualification(document)?;
    let main = campaign.object.get("main").unwrap_or(&NULL);
    let candidate = campaign.object.get("candidate").unwrap_or(&NULL);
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
        campaign_sha256.map_or(Value::Null, |digest| Value::String(digest.clone())),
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
    if !open.is_empty() {
        tally.verdict(word("inconclusive"))?;
    }
    receipt.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    receipt.insert("cells", Value::Object(Object::new()));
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
        .filter(|cell| !declared.contains(cell));
    let judged_cells = declared.len() + groups.cells.len();
    grow(
        &mut tally.verdicts,
        judged_cells + 5,
        "the campaign's verdicts",
    )?;
    grow(&mut tally.reasons, 1, "the campaign's reasons")?;
    let mut cells = Object::new();
    for cell in declared.iter().chain(outside) {
        let in_manifest = declared.contains(cell);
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
        cells.insert(cell_key(cell), result);
        if let Some(verdict) = verdict {
            tally.verdict(verdict)?;
        }
    }
    if let Some(reason) = identities_reason(&cells)? {
        tally.inconclusive(vec![reason])?;
    }
    let bound = bound_of(&cells)?;
    let gaps = safety_gaps(
        campaign.object.get("safety").unwrap_or(&NULL),
        &Value::String(campaign.id.clone()),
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
        let Some(ids) = judged_object(result)?.get("bound") else {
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
        let mut found = Vec::new();
        for (workload, _) in workloads.iter() {
            let key = cell_key(&(workload.clone(), publish.clone(), share));
            let result = cells.get_text(&key).ok_or_else(|| {
                fault("the receipt holds no cell of a workload at a share of the ladder".to_owned())
            })?;
            found.push(verdict_of(result)?.clone());
        }
        verdicts.insert(share, worst(&found));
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
        .and_then(|count| u32::try_from(count).ok())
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

fn judge_runs(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    cell: &Cell,
    runs: &[Placed<'_>],
    pair: &Revisions<'_>,
) -> Result<Value, Refusal> {
    let (q_value, q) = qualification(document)?;
    let protocol = section(q, "protocol", "qualification")?;
    let seed = Text::from(pair.seed.to_string());
    let share = Text::from(cell.2.to_string());
    let key = [&seed, &cell.0, &cell.1, &share];
    let surrogate = || {
        fault(
            "the schedule's key of a cell holds a lone surrogate, which has no UTF-8 form"
                .to_owned(),
        )
    };
    if Text::join("/", key).to_str().is_none() {
        return Err(surrogate());
    }
    let counts = Counts {
        null_blocks: count(protocol, "null_blocks")?,
        blocks: count(protocol, "blocks")?,
        repeats: count(protocol, "repeats")?,
    };
    let expected = schedule(&seed, [&cell.0, &cell.1, &share], counts).ok_or_else(surrogate)?;
    let mut spots: Vec<(Spot, usize)> = Vec::new();
    room(&mut spots, runs.len(), "the runs of a cell")?;
    spots.extend(runs.iter().enumerate().map(|(at, run)| (run.spot, at)));
    spots.sort_unstable();
    spots.dedup_by(|later, kept| {
        let same = later.0 == kept.0;
        if same {
            kept.1 = later.1;
        }
        same
    });
    if spots.len() != expected.len() || runs.len() != expected.len() {
        return Ok(unscheduled());
    }
    let mut order: Vec<(&Position, &Placed<'_>)> = Vec::new();
    room(&mut order, expected.len(), "the runs of a cell")?;
    for position in &expected {
        match spots.binary_search_by_key(&spot(position), |&(found, _)| found) {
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
    };
    let mut bound = BTreeSet::new();
    let outcome = admitted(&judging, cell, &order, &mut bound);
    let mut result = match outcome {
        Ok(judged) => {
            let Value::Object(mut result) = judged.result else {
                return Err(found("a cell's judgment is no object", &judged.result));
            };
            result.insert("runs", judged.evidence);
            result.insert("identity", judged.identity);
            result
        }
        Err(refusal) => unjudged(vec![reason(&refusal)]),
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

fn bind(
    entry: &Admitted,
    role: &Value,
    place: usize,
    bound: &mut BTreeSet<Text>,
) -> Result<(), Refusal> {
    let path = format!("the role at place {place} of qualification.interface.roles");
    let Some(identity) = entry.identity_of(role) else {
        return Err(fault(format!(
            "the receipts of an admitted run hold no section of {path}"
        )));
    };
    let Value::Object(identity) = identity else {
        return Err(found(
            format_args!("the identity entry of {path} is no object"),
            identity,
        ));
    };
    let instance = member(identity, "instance", "the identity entry")?;
    let volumes = member(identity, "volumes", "the identity entry")?;
    let Some(volumes) = python::iterated(volumes) else {
        return Err(found(
            format_args!("the identity entry of {path} holds volumes that cannot be iterated"),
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
                    format_args!("the identity entry of {path} holds hardware that is no text"),
                    other,
                ));
            }
        }
    }
    Ok(())
}

fn distinct<T: Ord>(mut values: Vec<T>) -> usize {
    values.sort_unstable();
    values.dedup();
    values.len()
}

struct Taken<'a> {
    entry: Admitted,
    position: &'a Position,
    revision: &'a Text,
    id: &'a Text,
}

struct Judged {
    result: Value,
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
        ..
    } = *judging;
    let mut taken: Vec<Taken<'_>> = Vec::new();
    room(&mut taken, order.len(), "the admitted runs of a cell")?;
    let mut previous = word("none");
    for &(position, run) in order {
        let revision = if position.null || position.arm == Arm::A {
            pair.main
        } else {
            pair.candidate
        };
        let entry = admit(
            lane, document, digest, run.run, &run.id, revision, pair.seed,
        )?;
        let interface = section(q, "interface", "qualification")?;
        let roles = member(interface, "roles", "qualification.interface")?;
        let Some(roles) = python::iterated(roles) else {
            return Err(found(
                "qualification.interface.roles cannot be iterated",
                roles,
            ));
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
    room(&mut evidence, taken.len(), "the evidence of a cell")?;
    for run in &taken {
        let mut entry = Object::new();
        entry.insert("id", Value::String(run.id.clone()));
        entry.insert("samples_sha256", Value::String(run.entry.file().clone()));
        evidence.push(Value::Object(entry));
    }
    let identity = held_alike(&taken, pair)?;
    let mut runs = Vec::new();
    room(&mut runs, taken.len(), "the admitted runs of a cell")?;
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
    Ok(Judged {
        result: judge_cell(judging.q_value, &cell.0, &runs)?,
        evidence: Value::Array(evidence),
        identity: Value::Object(identity),
    })
}

fn held_alike(taken: &[Taken<'_>], pair: &Revisions<'_>) -> Result<Object, Refusal> {
    let lines = gathered(
        || taken.iter().map(|run| run.entry.lines()),
        "the sample lines of a cell",
    )?;
    if distinct(lines) != taken.len() {
        return Err(Refusal::refused(Text::from(
            "two runs hold the same sample lines",
        )));
    }
    let mut identities = Vec::new();
    room(&mut identities, taken.len(), "the identities of a cell")?;
    let mut first = None;
    for run in taken {
        let identity = identity_object(&run.entry)?;
        identities.push(json::line_sorted(&Value::Object(identity.clone())));
        first.get_or_insert(identity);
    }
    if distinct(identities) != 1 {
        return Err(Refusal::refused(Text::from(
            "the runs differ in host, volume, PCI functions, ENI address or toolchain",
        )));
    }
    let mut built = Object::new();
    for (name, revision) in [("main", pair.main), ("candidate", pair.candidate)] {
        let of = |run: &&Taken<'_>| run.revision == revision;
        let sets = gathered(
            || {
                taken
                    .iter()
                    .filter(of)
                    .map(|run| json::line(run.entry.dependencies()))
            },
            "the dependency sets of a cell",
        )?;
        let mut sets = sets;
        sets.sort_unstable();
        sets.dedup();
        let [set] = &sets[..] else {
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
    let plans = gathered(
        || taken.iter().map(|run| run.entry.plan()),
        "the plans of a cell",
    )?;
    if distinct(plans) != 1 {
        return Err(Refusal::refused(Text::from(
            "the runs differ in client slots or source",
        )));
    }
    let mut identity = first.unwrap_or_default();
    identity.insert("dependencies", Value::Object(built));
    Ok(identity)
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
