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
    /// The strict check passed, and `signed_by` holds two different names that the Action item
    /// names as persons. The names match; who wrote them the check does not show.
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
    // Each entry with no form, by its number from 1 and with what keeps it from both forms.
    let mut unformed = member
        .evidence
        .iter()
        .zip(1_usize..)
        .filter_map(|(lacks, entry)| Some((entry, lacks.as_deref()?)));
    match (unformed.next(), unformed.count()) {
        (None, _) => {}
        (Some((entry, lacks)), 0) => refuse(format!(
            "holds evidence entry {entry}, neither a counted exercise run nor a ruled decision: \
             {lacks}"
        )),
        // One line for the step, however many entries it holds: the refusals stay near the
        // record's own size. The line says what the first of them lacks.
        (Some((entry, lacks)), more) => refuse(format!(
            "holds {} evidence entries that are neither a counted exercise run nor a ruled \
             decision, the first of them entry {entry}: {lacks}",
            more + 1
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
fn signed(member: &Marked, runbook: &Runbook<'_>, refusals: &mut Vec<String>) {
    let marked = runbook.marked;
    if member.step != marked {
        refusals.push(format!(
            "`{MARKED}` names step {}, and the runbook marks step {marked}",
            member.step
        ));
    }
    // A role slot's name stands with or without its braces. A person the Action item names is
    // no role slot, so `handed_to` holds none.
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
    let unnamed = |signer: &&String| !runbook.persons.contains(&signer.as_str());
    for signer in signers.iter().filter(unnamed).take(NAMED) {
        refusals.push(format!(
            "step {marked}: the signer `{signer}` is no person the step's Action item names \
             outside braces"
        ));
    }
    let more = signers.iter().filter(unnamed).count().saturating_sub(NAMED);
    if more > 0 {
        refusals.push(format!(
            "step {marked}: {more} more signers are no persons the step's Action item names \
             outside braces"
        ));
    }
    // The runbook's persons are no two spellings of one handle, so two signers that differ and
    // are each one of them are two persons.
    let two = matches!(signers.as_slice(), [one, other] if one != other);
    if !signers.is_empty() && !two {
        let listed = match signers.len() {
            count if count > NAMED => format!("{count} names"),
            _ => format!("[{}]", signers.join(", ")),
        };
        refusals.push(format!(
            "step {marked} is signed by {listed}, and two different persons sign it or none does"
        ));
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
/// entries with no form get one sentence between them, which says what the first of them
/// lacks, and the signers that are no persons one each up to [`NAMED`] and one for the rest.
pub fn check(record: &Record, runbook: &Runbook<'_>, mode: Mode) -> Result<Pass, Vec<String>> {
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
    for step in runbook.ahead() {
        let number = step.number;
        let mut members = record.steps.iter().filter(|member| member.step == number);
        let (state, reads) = match (members.next(), members.count()) {
            (None, _) => (State::Open, "is absent".to_owned()),
            (Some(member), 0) => match taken(member, step, &mut refusals) {
                Some(state) => (state, format!("reads `{}`", member.result)),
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
            signed(member, runbook, &mut refusals);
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
    // No refusal stands, so the marked step's member is present, and a `signed_by` that holds a
    // name holds two different persons of the Action item behind steps that are each closed.
    Ok(match mode {
        Mode::Partial => Pass::Partial { closed, part, open },
        Mode::Strict if is_signed => Pass::TwoPerson,
        Mode::Strict => Pass::HandedOver,
    })
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
