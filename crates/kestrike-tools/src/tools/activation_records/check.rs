//! The rules a readable step record is held to against the runbook at one commit, and the line a
//! record that keeps them earns.
//!
//! [`check`] upholds two properties of a record that is handed over. No agent signs the marked
//! step: a signer passes only as a person the marked step's Action item names outside braces, so
//! at a runbook whose Action item names role slots alone every signer is refused; no step ahead
//! of the marked step carries a signature member; and the marked step is signed by no one while
//! a step ahead of it is not closed. Each step ahead of the marked step has its record: under
//! [`Mode::Strict`] every such step stands once, closed, with an evidence entry.
//!
//! The marked step's member stands under its key in both modes. A partial record never earns a
//! full pass: [`Mode::Partial`] returns [`Pass::Partial`] for every record it passes, and that
//! pass shows the member [`MARKED`] present, and unsigned while a step ahead is not closed. It
//! shows nothing of a member under another key, which the record's form does not name and
//! [`super::record::read`] does not read. A pass credits no signature: [`Pass::TwoPerson`] says
//! that the two signers' names are persons the Action item names, and nothing of who wrote them.

use std::fmt;

use super::operator::Operator;
use super::record::{MARKED, Marked, Record, Taken};
use super::runbook::{Runbook, Step, slot};

/// The path of the runbook a step record is taken against, from the tree's top.
pub const PATH: &str = "docs/runbooks/failover/RB-activation.md";

/// The five words a step's `result` reads, as a refusal lists them.
const RESULTS: &str = "holds, precondition-false, blocked, part and open";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The check of a full record: every step ahead of the marked step closed.
    Strict,
    /// The check of the steps a record holds so far, beside the marked step's member.
    Partial,
}

/// What a record that keeps the rules earns. `Display` writes the line the tool prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pass {
    /// The strict check passed and the marked step's member is unsigned.
    HandedOver,
    TwoPerson,
    /// Every step's member present passed, and so did the marked step's member, which is
    /// unsigned while `part` or `open` holds a step. Each list holds steps ahead of the marked
    /// step: `closed`, `part`, and `open`, which also holds each step with no member.
    Partial {
        closed: Vec<u64>,
        part: Vec<u64>,
        open: Vec<u64>,
    },
}

/// `listed` writes step numbers as a refusal and the partial line list them: `none` for no step.
fn listed(steps: &[u64]) -> String {
    match steps {
        [] => "none".to_owned(),
        steps => steps
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

impl fmt::Display for Pass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HandedOver => f.write_str("handed over"),
            Self::TwoPerson => f.write_str("two-person"),
            Self::Partial { closed, part, open } => write!(
                f,
                "partial: closed {}; in part {}; open {}",
                listed(closed),
                listed(part),
                listed(open)
            ),
        }
    }
}

/// How far a step ahead of the marked step has come.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Closed,
    Part,
    Open,
}

/// `taken` holds one member of `steps` to its step of the runbook and returns how far the step
/// has come, or `None` for a result outside the five words.
fn taken(member: &Taken, step: &Step<'_>, refusals: &mut Vec<String>) -> Option<State> {
    let result = member.result.as_str();
    let mut refuse = |reason: String| refusals.push(format!("step {} {reason}", step.number));
    if member.title != step.title {
        refuse(format!(
            "is titled `{}`, and the runbook titles it `{}`",
            member.title, step.title
        ));
    }
    if member.signed {
        refuse("carries a signature member, and no step ahead of the marked step is signed".into());
    }
    let unformed = |formed: &&bool| !**formed;
    let first = member.evidence.iter().position(|formed| !formed);
    match (first, member.evidence.iter().filter(unformed).count()) {
        (None, _) => {}
        (Some(first), 1) => refuse(format!(
            "holds evidence entry {}, neither a counted exercise run nor a ruled decision",
            first + 1
        )),
        // One line for the step, however many entries it holds: the refusals stay near the
        // record's own size.
        (Some(first), count) => refuse(format!(
            "holds {count} evidence entries that are neither a counted exercise run nor a ruled \
             decision, the first of them entry {}",
            first + 1
        )),
    }
    let state = match result {
        "holds" | "precondition-false" | "blocked" => State::Closed,
        "part" => State::Part,
        "open" => State::Open,
        _ => {
            refuse(format!("reads the result `{result}`, none of {RESULTS}"));
            return None;
        }
    };
    if matches!(
        (result, member.holds),
        ("holds", false) | ("precondition-false", true)
    ) {
        refuse(format!(
            "reads `{result}` beside a precondition that reads {}",
            member.holds
        ));
    }
    if state == State::Closed && member.evidence.is_empty() {
        refuse(format!("reads `{result}` and has no evidence entry"));
    }
    Some(state)
}

/// The most signers of one record that [`signed`] refuses each by name.
const NAMED: usize = 8;

/// `signed` holds the marked step's member to the runbook's marked step and its names.
fn signed(
    member: &Marked,
    runbook: &Runbook<'_>,
    operator: Option<&Operator>,
    refusals: &mut Vec<String>,
) {
    let marked = runbook.marked;
    if member.step != marked {
        refusals.push(format!(
            "`{MARKED}` names step {}, and the runbook marks step {marked}",
            member.step
        ));
    }
    let unbraced = |name| slot(name).filter(|slot| runbook.slots.contains(slot));
    let handed = member.handed_to.iter().map(String::as_str);
    let mut handed: Vec<&str> = handed.map(|name| unbraced(name).unwrap_or(name)).collect();
    let mut slots = runbook.slots.clone();
    handed.sort_unstable();
    slots.sort_unstable();
    if handed != slots {
        refusals.push(format!(
            "step {marked} is handed to [{}], and its Action item names the role slots [{}]",
            handed.join(", "),
            slots.join(", ")
        ));
    }
    let signers = &member.signed_by;
    let unnamed = |signer: &&String| !operator.is_some_and(|file| file.holds(signer));
    let reason = match operator {
        Some(file) => format!(
            "is no person the operator file {} lists for a role slot of the step's Action item",
            file.path()
        ),
        None => "is no person: no operator file binds the step's role slots, and `--operator \
                 FILE` names one"
            .to_owned(),
    };
    for signer in signers.iter().filter(unnamed).take(NAMED) {
        refusals.push(format!("step {marked}: the signer `{signer}` {reason}"));
    }
    let unlisted = signers.iter().filter(unnamed).count();
    let more = unlisted.saturating_sub(NAMED);
    if more > 0 {
        refusals.push(format!(
            "step {marked}: {more} more signers are no such persons"
        ));
    }
    let two = matches!(signers.as_slice(), [one, other] if !one.eq_ignore_ascii_case(other));
    if !signers.is_empty() && !two {
        let listed = match signers.len() {
            count if count > NAMED => format!("{count} names"),
            _ => format!("[{}]", signers.join(", ")),
        };
        refusals.push(format!(
            "step {marked} is signed by {listed}, and two different persons sign it or none does"
        ));
    }
    let (Some(file), true, 0) = (operator, two, unlisted) else {
        return;
    };
    if runbook.slots.len() != 2 {
        refusals.push(format!(
            "step {marked}'s Action item names {} role slots, and two persons sign for two",
            runbook.slots.len()
        ));
        return;
    }
    // Two listed signers that differ fill both slots exactly when each slot's list holds one
    // of them.
    for slot in &runbook.slots {
        let list = file.list(slot);
        if !signers.iter().any(|signer| list.contains(signer)) {
            refusals.push(format!(
                "step {marked}: no signer is a person the operator file {} lists for the role \
                 slot `{slot}`",
                file.path()
            ));
        }
    }
}

/// `check` holds `record` to `runbook` under `mode`.
///
/// # Errors
///
/// `check` returns one sentence for each rule the record breaks, each naming its step or its
/// signer: first those of the member `runbook`, then those of each step ahead of the marked step
/// in the runbook's order, then each member of `steps` that names no step ahead, then those of
/// the marked step's member, the last of them the one for a member that is signed while a step
/// ahead is absent or reads `part` or `open`. A step that stands more than once in `steps` gets
/// the one sentence that counts it, and none of its members is held further; a step's evidence
/// entries with no form get one sentence between them, and the signers that are no persons one
/// each up to [`NAMED`] and one for the rest.
pub fn check(
    record: &Record,
    runbook: &Runbook<'_>,
    operator: Option<&Operator>,
    mode: Mode,
) -> Result<Pass, Vec<String>> {
    let strict = mode == Mode::Strict;
    let marked = runbook.marked;
    let mut refusals = Vec::new();
    for (member, found, held) in [
        ("path", record.path.clone(), PATH.to_owned()),
        (
            "revision",
            record.revision.to_string(),
            runbook.revision.to_string(),
        ),
        (
            "marked_step",
            record.marked_step.to_string(),
            marked.to_string(),
        ),
    ] {
        if found != held {
            refusals.push(format!(
                "the record's runbook has the {member} `{found}`, and the runbook that marks step \
                 {marked} has `{held}`"
            ));
        }
    }
    let (mut closed, mut part, mut open) = (Vec::new(), Vec::new(), Vec::new());
    let mut blocked = Vec::new();
    for step in runbook.ahead() {
        let number = step.number;
        let mut members = record.steps.iter().filter(|member| member.step == number);
        let (state, reads) = match (members.next(), members.count()) {
            (None, _) => (State::Open, "is absent".to_owned()),
            (Some(member), 0) => match taken(member, step, &mut refusals) {
                Some(state) => {
                    if member.result == "blocked" {
                        blocked.push(number);
                    }
                    (state, format!("reads `{}`", member.result))
                }
                None => continue,
            },
            (Some(_), more) => {
                refusals.push(format!(
                    "step {number} stands {} times in `steps`",
                    more + 1
                ));
                continue;
            }
        };
        match state {
            State::Closed => closed.push(number),
            State::Part => part.push(number),
            State::Open => open.push(number),
        }
        if strict && state != State::Closed {
            refusals.push(format!(
                "step {number} {reads}, and the strict check takes each step ahead of step \
                 {marked} closed"
            ));
        }
    }
    for member in &record.steps {
        if !runbook
            .ahead()
            .iter()
            .any(|step| step.number == member.step)
        {
            refusals.push(format!(
                "step {} is no step ahead of the marked step {marked}",
                member.step
            ));
        }
    }
    // The marked step's member stands under its key in both modes, so a partial pass shows it
    // present.
    let is_signed = match &record.marked {
        Some(member) => {
            signed(member, runbook, operator, &mut refusals);
            // The two persons decide behind the steps ahead: a signature beside a step that is
            // not closed is refused in both modes, so a partial pass shows the member unsigned
            // while a step ahead is in part or open.
            let mut unclosed: Vec<u64> = part.iter().chain(&open).copied().collect();
            unclosed.sort_unstable();
            if !member.signed_by.is_empty() && !unclosed.is_empty() {
                refusals.push(format!(
                    "step {marked} is signed while steps ahead of it are not closed: {}",
                    listed(&unclosed)
                ));
            }
            // The runbook permits a signature on the marked step only after every earlier
            // step clears `blocked`.
            if !member.signed_by.is_empty() && !blocked.is_empty() {
                refusals.push(format!(
                    "step {marked} is signed while steps ahead of it read `blocked`: {}",
                    listed(&blocked)
                ));
            }
            !member.signed_by.is_empty()
        }
        None => {
            refusals.push(format!(
                "the record holds no member `{MARKED}` for the marked step {marked}"
            ));
            false
        }
    };
    if !refusals.is_empty() {
        return Err(refusals);
    }
    Ok(match mode {
        Mode::Partial => Pass::Partial { closed, part, open },
        Mode::Strict if is_signed => Pass::TwoPerson,
        Mode::Strict => Pass::HandedOver,
    })
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
