//! [`controls`] returns the reasons a campaign's controls withhold receipt credit: on success, one
//! reason per control in [`CONTROLS`] order.

use super::bound::{index, object};
use super::measure::Derived;
use super::records::evidence_problem;
use super::vocabulary::CONTROLS;
use crate::hit_gate::Refusal;
use crate::json::Value;
use crate::python::repr;
use crate::text::{Text, text};

/// On success, the first vector holds one reason per control in [`CONTROLS`] order, and the second
/// holds, in the same order, the reasons of the first whose control reports or derives its declared
/// outcome.
///
/// A control that `derived` names takes its outcome from there; an outcome of `None` reads
/// unreached, with that control's reasons joined by `; `. Every other control reads the campaign's
/// `controls` member: an absent or null entry reads unrun, and a non-null entry reads the problem
/// [`evidence_problem`] finds in its `evidence` ahead of any comparison of its `observed` outcome.
///
/// # Errors
///
/// [`controls`] faults if `campaign` is not an object, if it reads a non-object `controls` member,
/// if a non-null control it reads lacks `evidence`, if a control whose evidence resolves lacks
/// `observed`, or if [`evidence_problem`] faults while reading the evidence; a refused read of the
/// evidence is that control's reason.
pub(super) fn controls(
    campaign: &Value,
    derived: &Derived,
) -> Result<(Vec<Text>, Vec<Text>), Refusal> {
    let declared = object(campaign, "campaign")?.get("controls");
    let (mut reasons, mut unjudged) = (Vec::new(), Vec::new());
    for (name, expected) in CONTROLS {
        let expected_repr = repr(&Value::String(Text::from(expected)));
        if let Some((_, (observed, why))) = derived.iter().find(|(named, _)| *named == name) {
            match observed {
                None => reasons.push(text!(
                    "control ",
                    name,
                    " is unreached: ",
                    Text::join("; ", why)
                )),
                Some(observed) if *observed != expected => reasons.push(text!(
                    "control ",
                    name,
                    " derived ",
                    repr(&Value::String(Text::from(*observed))),
                    ", not its declared ",
                    &expected_repr
                )),
                Some(_) => {
                    let reason = text!(
                        "control ",
                        name,
                        " derived ",
                        &expected_repr,
                        " from values the campaign driver declares, which no judge on this \
                         revision derives from their evidence"
                    );
                    unjudged.push(reason.clone());
                    reasons.push(reason);
                }
            }
            continue;
        }
        let control = match declared {
            None => None,
            Some(declared) => object(declared, "campaign's controls")?.get(name),
        };
        let Some(control) = control.filter(|control| !matches!(control, Value::Null)) else {
            reasons.push(text!("control ", name, " is unrun"));
            continue;
        };
        let what = text!("control ", name, " evidence");
        if let Err(problem) = evidence_problem(index(control, "control", "evidence")?, &what)? {
            reasons.push(problem);
            continue;
        }
        let observed = index(control, "control", "observed")?;
        if !matches!(observed, Value::String(found) if *found == expected) {
            reasons.push(text!(
                "control ",
                name,
                " observed ",
                repr(observed),
                ", not its declared ",
                &expected_repr
            ));
        } else {
            let reason = text!(
                "control ",
                name,
                " reports ",
                &expected_repr,
                ", but no judge on this revision derives its outcome from its evidence"
            );
            unjudged.push(reason.clone());
            reasons.push(reason);
        }
    }
    Ok((reasons, unjudged))
}
