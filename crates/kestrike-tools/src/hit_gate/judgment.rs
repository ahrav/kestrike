//! [`judge`] produces the gate receipt of a hit-gate campaign; [`render`] returns the receipt as text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::admission::Admitted;
use super::cell::{member, section};
use super::statistics::{fault, grow, room, shown};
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
                let mut field = Text::new();
                let closed = loop {
                    match codes.next() {
                        None => break false,
                        Some((_, CLOSE)) => break true,
                        Some((_, next)) => {
                            field.push_code_point(next).expect("a code point of a text")
                        }
                    }
                };
                if !closed {
                    return Err(form("a lone brace", at));
                }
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
        other => Err(fault(format!(
            "the manifest is no object: {}",
            shown(other)
        ))),
    }
}

fn qualification(document: &Value) -> Result<(&Value, &Object), Refusal> {
    match manifest_qualification(document)? {
        value @ Value::Object(q) => Ok((value, q)),
        other => Err(fault(format!(
            "manifest.qualification is no object: {}",
            shown(other)
        ))),
    }
}

fn template(q: &Object) -> Result<&Text, Refusal> {
    let interface = section(q, "interface", "qualification")?;
    match member(interface, "run_identity", "qualification.interface")? {
        Value::String(template) => Ok(template),
        other => Err(fault(format!(
            "qualification.interface.run_identity is no text: {}",
            shown(other)
        ))),
    }
}

fn judged_object(value: &Value) -> Result<&Object, Refusal> {
    match value {
        Value::Object(result) => Ok(result),
        other => Err(fault(format!(
            "a cell's judgment is no object: {}",
            shown(other)
        ))),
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
    let mut found = Vec::new();
    for (key, name) in [("workloads", workload), ("phases", phase)] {
        let entry = section(q, key, "qualification")?
            .get_text(name)
            .ok_or_else(|| {
                fault(format!(
                    "qualification.{key} holds no entry of a cell's name"
                ))
            })?;
        let Value::Object(entry) = entry else {
            return Err(fault(format!(
                "an entry of qualification.{key} is no object: {}",
                shown(entry)
            )));
        };
        if let Some(reason) = entry.get("blocked").filter(|reason| python::truthy(reason)) {
            found.push(reason.clone());
        }
    }
    Ok(found)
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

fn gated<'c>(
    q: (&Value, &Object),
    campaign: &Campaign<'c>,
    main: &'c Value,
    candidate: &'c Value,
    seed: Option<u64>,
) -> Result<Result<Revisions<'c>, Text>, Refusal> {
    let (Value::String(main), Value::String(candidate), Some(seed)) = (main, candidate, seed)
    else {
        return Ok(Err(Text::from("no distinct main and candidate revisions")));
    };
    let id = campaign_id(seed);
    if *campaign.id != id.as_str() {
        return Ok(Err(text!(
            "the campaign id is not ",
            id,
            ", the one campaign of this manifest and revision pair"
        )));
    }
    if !undeclared(q.0)?.is_empty() {
        return Ok(Err(Text::from("no predeclared protocol")));
    }
    Ok(Ok(Revisions {
        main,
        candidate,
        seed,
    }))
}

struct Grouped<'r> {
    cells: Vec<(Cell, Vec<Placed<'r>>)>,
    reasons: Vec<Value>,
}

fn grouped<'r>(q: &Object, campaign: &Campaign<'r>) -> Result<Grouped<'r>, Refusal> {
    let mut cells: Vec<(Cell, Vec<Placed<'r>>)> = Vec::new();
    let mut index: HashMap<Cell, usize> = HashMap::new();
    let mut seen: HashSet<Text> = HashSet::new();
    let mut reasons = Vec::new();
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
        if seen.contains(&id) {
            grow(&mut reasons, 1, "the campaign's reasons")?;
            reasons.push(Value::String(text!(
                "run ",
                id,
                " repeats an identity; a stopped repeat is missing, never retried"
            )));
        } else {
            seen.insert(id.clone());
        }
        let cell = (place.workload.clone(), place.phase.clone(), place.permille);
        let placed = Placed {
            run: place.run,
            id,
            spot: (place.block, place.slot, place.repeat),
        };
        let slot = match index.get(&cell) {
            Some(&slot) => slot,
            None => {
                index.try_reserve(1).map_err(unfit)?;
                grow(&mut cells, 1, "the campaign's cells")?;
                index.insert(cell.clone(), cells.len());
                cells.push((cell, Vec::new()));
                cells.len() - 1
            }
        };
        let runs = &mut cells[slot].1;
        grow(runs, 1, "the runs of a cell")?;
        runs.push(placed);
    }
    Ok(Grouped { cells, reasons })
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
    let mut verdicts = Vec::new();
    if !open.is_empty() {
        verdicts.push(word("inconclusive"));
    }
    receipt.insert(
        "open",
        Value::Array(open.into_iter().map(Value::String).collect()),
    );
    receipt.insert("cells", Value::Object(Object::new()));
    let mut reasons = Vec::new();
    let gate = gated((q_value, q), campaign, main, candidate, seed)?;
    if let Err(blocker) = &gate {
        reasons.push(Value::String(blocker.clone()));
        verdicts.push(word("inconclusive"));
    }
    let Grouped {
        cells: groups,
        reasons: repeats,
    } = grouped(q, campaign)?;
    grow(&mut verdicts, repeats.len(), "the campaign's verdicts")?;
    verdicts.extend(repeats.iter().map(|_| word("inconclusive")));
    grow(&mut reasons, repeats.len(), "the campaign's reasons")?;
    reasons.extend(repeats);
    let declared = declared_cells(q_value)?;
    let publish = member(
        section(q, "pacing", "qualification")?,
        "phase",
        "qualification.pacing",
    )?;
    let index: HashMap<&Cell, usize> = groups
        .iter()
        .enumerate()
        .map(|(at, (cell, _))| (cell, at))
        .collect();
    let outside = groups
        .iter()
        .map(|(cell, _)| cell)
        .filter(|cell| !declared.contains(cell));
    let mut cells = Object::new();
    for cell in declared.iter().chain(outside) {
        let in_manifest = declared.contains(cell);
        let runs: &[Placed<'_>] = index.get(cell).map_or(&[], |&at| &groups[at].1);
        let result = if !in_manifest {
            Value::Object(unjudged(vec![word("the cell is outside the manifest")]))
        } else {
            let blocked = blocked(q, cell)?;
            if !blocked.is_empty() {
                Value::Object(unjudged(blocked))
            } else if runs.is_empty() {
                Value::Object(unjudged(vec![word("no runs of the declared cell")]))
            } else {
                match &gate {
                    Err(blocker) => Value::Object(unjudged(vec![Value::String(blocker.clone())])),
                    Ok(pair) => cell_judge(cell, runs, pair)?,
                }
            }
        };
        let counted = !in_manifest || !python::equal(&Value::String(cell.1.clone()), publish);
        let verdict = if counted {
            Some(verdict_of(&result)?.clone())
        } else {
            None
        };
        cells.insert(cell_key(cell), result);
        verdicts.extend(verdict);
    }
    let mut identities = Vec::new();
    for (name, result) in cells.iter() {
        if let Some(identity) = judged_object(result)?.get("identity") {
            identities.push((name, json::line_sorted(identity)));
        }
    }
    if let Some((first, written)) = identities.first() {
        let others: Vec<Value> = identities
            .iter()
            .filter(|(_, other)| other != written)
            .map(|(name, _)| Value::String((*name).clone()))
            .collect();
        if !others.is_empty() {
            reasons.push(Value::String(text!(
                "cells ",
                python::repr(&Value::Array(others)),
                " ran on another host, volume, PCI functions, ENI address, toolchain or dependency set \
                 than ",
                *first
            )));
            verdicts.push(word("inconclusive"));
        }
    }
    let bound = bound_of(&cells)?;
    let gaps = safety_gaps(
        campaign.object.get("safety").unwrap_or(&NULL),
        &Value::String(campaign.id.clone()),
        &bound,
    );
    if !gaps.is_empty() {
        reasons.extend(gaps.into_iter().map(Value::String));
        verdicts.push(word("inconclusive"));
    }
    let selection = paced(q, publish, &cells)?;
    verdicts.push(verdict_of(&selection)?.clone());
    receipt.insert("cells", Value::Object(cells));
    receipt.insert("reasons", Value::Array(reasons));
    receipt.insert("pacing", selection);
    let recovery = member(
        section(q, "recovery", "qualification")?,
        "blocked",
        "qualification.recovery",
    )?;
    receipt.insert("recovery", Value::Object(unjudged(vec![recovery.clone()])));
    verdicts.push(word("inconclusive"));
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
        verdicts.push(word("handoff"));
    }
    receipt.insert("verdict", word(worst(&verdicts)));
    Ok(Value::Object(receipt))
}

fn bound_of(cells: &Object) -> Result<BTreeSet<Text>, Refusal> {
    let mut bound = BTreeSet::new();
    for (_, result) in cells.iter() {
        let Some(ids) = judged_object(result)?.get("bound") else {
            continue;
        };
        let Some(ids) = python::iterated(ids) else {
            return Err(fault(format!(
                "a cell's bound hardware cannot be iterated: {}",
                shown(ids)
            )));
        };
        for id in ids.iter() {
            match id {
                Value::String(id) => {
                    bound.insert(id.clone());
                }
                other => {
                    return Err(fault(format!(
                        "a cell's bound hardware holds an id that is no text: {}",
                        shown(other)
                    )));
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
        return Err(fault(format!(
            "qualification.pacing.ladder_permille is no list: {}",
            shown(ladder)
        )));
    };
    let Value::String(publish) = publish else {
        return Err(fault(format!(
            "qualification.pacing.phase is no text: {}",
            shown(publish)
        )));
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

fn judge_runs(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    cell: &Cell,
    runs: &[Placed<'_>],
    pair: &Revisions<'_>,
) -> Result<Value, Refusal> {
    let (q_value, q) = qualification(document)?;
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
    let protocol = section(q, "protocol", "qualification")?;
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
    spots.dedup_by(|later, earlier| {
        let same = later.0 == earlier.0;
        if same {
            earlier.1 = later.1;
        }
        same
    });
    let scheduled = spots.len() == expected.len()
        && spots
            .iter()
            .zip(&expected)
            .all(|((found, _), position)| *found == spot(position));
    if !scheduled || runs.len() != expected.len() {
        return Ok(Value::Object(unjudged(vec![word(
            "the runs are not exactly the cell's schedule",
        )])));
    }
    let mut bound = BTreeSet::new();
    let mut order: Vec<(&Position, &Placed<'_>)> = Vec::new();
    room(&mut order, expected.len(), "the runs of a cell")?;
    order.extend(
        expected
            .iter()
            .zip(&spots)
            .map(|(position, &(_, at))| (position, &runs[at])),
    );
    let judging = Judging {
        lane,
        document,
        digest,
        q_value,
        q,
        pair,
    };
    let outcome = admitted(&judging, cell, &order, &mut bound);
    let ids = Value::Array(bound.into_iter().map(Value::String).collect());
    let result = match outcome {
        Ok((Value::Object(mut result), evidence, identity)) => {
            result.insert("runs", evidence);
            result.insert("identity", identity);
            result
        }
        Ok((other, _, _)) => {
            return Err(fault(format!(
                "a cell's judgment is no object: {}",
                shown(&other)
            )));
        }
        Err(refusal) => unjudged(vec![reason(&refusal)]),
    };
    let mut result = result;
    result.insert("bound", ids);
    Ok(Value::Object(result))
}

fn identity_object(entry: &Admitted) -> Result<Object, Refusal> {
    let mut identity = Object::new();
    for (key, value) in entry.identity() {
        let Value::String(key) = key else {
            return Err(fault(format!(
                "an admitted run's identity holds a role key that is no text: {}",
                shown(key)
            )));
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
        return Err(fault(format!(
            "the identity entry of {path} is no object: {}",
            shown(identity)
        )));
    };
    let instance = member(identity, "instance", "the identity entry")?;
    let volumes = member(identity, "volumes", "the identity entry")?;
    let Some(volumes) = python::iterated(volumes) else {
        return Err(fault(format!(
            "the identity entry of {path} holds volumes that cannot be iterated: {}",
            shown(volumes)
        )));
    };
    let mut ids = Vec::new();
    for id in std::iter::once(instance).chain(volumes.iter()) {
        match id {
            Value::String(id) if !id.is_empty() => ids.push(id.clone()),
            other if !python::truthy(other) => {}
            other => {
                return Err(fault(format!(
                    "the identity entry of {path} holds hardware that is no text: {}",
                    shown(other)
                )));
            }
        }
    }
    bound.extend(ids);
    Ok(())
}

fn distinct<T: Ord>(mut values: Vec<T>) -> usize {
    values.sort_unstable();
    values.dedup();
    values.len()
}

type Taken<'a> = (Admitted, &'a Position, &'a Text, &'a Text);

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
) -> Result<(Value, Value, Value), Refusal> {
    let Judging {
        lane,
        document,
        digest,
        q_value,
        q,
        pair,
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
            return Err(fault(format!(
                "qualification.interface.roles cannot be iterated: {}",
                shown(roles)
            )));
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
        taken.push((entry, position, revision, &run.id));
    }
    let mut evidence = Vec::new();
    room(&mut evidence, taken.len(), "the evidence of a cell")?;
    for (entry, _, _, id) in &taken {
        let mut run = Object::new();
        run.insert("id", Value::String((*id).clone()));
        run.insert("samples_sha256", Value::String(entry.file().clone()));
        evidence.push(Value::Object(run));
    }
    let mut lines = Vec::new();
    room(&mut lines, taken.len(), "the sample lines of a cell")?;
    lines.extend(taken.iter().map(|(entry, ..)| entry.lines()));
    if distinct(lines) != taken.len() {
        return Err(Refusal::refused(Text::from(
            "two runs hold the same sample lines",
        )));
    }
    let mut identities = Vec::new();
    room(&mut identities, taken.len(), "the identities of a cell")?;
    let mut first = None;
    for (entry, ..) in &taken {
        let identity = identity_object(entry)?;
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
        let mut sets = Vec::new();
        room(&mut sets, taken.len(), "the dependency sets of a cell")?;
        sets.extend(
            taken
                .iter()
                .filter(|(_, _, of, _)| *of == revision)
                .map(|(entry, ..)| json::line(entry.dependencies())),
        );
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
    let mut plans = Vec::new();
    room(&mut plans, taken.len(), "the plans of a cell")?;
    plans.extend(taken.iter().map(|(entry, ..)| entry.plan()));
    if distinct(plans) != 1 {
        return Err(Refusal::refused(Text::from(
            "the runs differ in client slots or source",
        )));
    }
    let mut identity = first.unwrap_or_default();
    identity.insert("dependencies", Value::Object(built));
    let mut runs = Vec::new();
    room(&mut runs, taken.len(), "the admitted runs of a cell")?;
    for (entry, position, _, id) in taken {
        let source = entry.source();
        runs.push(Run {
            id: id.clone(),
            block: position.block,
            slot: u64::from(position.slot),
            arm: position.arm,
            null: position.null,
            samples: entry.into_samples(),
            source,
        });
    }
    let result = judge_cell(q_value, &cell.0, &runs)?;
    Ok((result, Value::Array(evidence), Value::Object(identity)))
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
