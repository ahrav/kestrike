//! What the runner states of a case it runs under a step, as the member `stepped` of
//! `quint-check cases --fields`: the step it passes to the checker, the turns that step scripts
//! ahead of the action behind them, and what the search under it starts from, reads and
//! declares. Four sites state it, each from its own generator or command: the loss family's
//! `rooted` wrapper, the tenure family's reclaim wrapper, the command the detect and route
//! families share, and the join family's projections. No site reads a model's text, and none
//! takes a step by its name alone: a wrapper's site and the join's state a case that their own
//! generator holds, the turns from the root whose wrapper the case's text opens with or from
//! the case's row, and the shared command's a case that defines nothing of its own. A case of
//! any other site states nothing, so a reader that counts a case under a step by this member
//! counts none of them; what a reader makes of a case that names no step is the reader's own.

use super::{Case, CaseFields, Command, Depth, detect_route, join, loss, tenure};
use crate::json::{Integer, Object, Text, Value};

#[cfg(test)]
#[path = "stepped_tests.rs"]
mod tests;

/// What one site states of one case.
#[derive(Debug, PartialEq)]
pub(super) struct Stepped {
    /// The step the runner passes to the checker, also where the case names none.
    pub(super) step: String,
    /// The turns that step scripts ahead of `action`, each as the runner writes its action.
    pub(super) turns: Vec<String>,
    /// The action that runs at every turn behind the scripted ones.
    pub(super) action: String,
    /// Whether the search starts at the model's own `init`, and at no start the case defines.
    pub(super) model_init: bool,
    /// Whether the runner rewrites a definition of a source that the case's `mutations` do not
    /// name, as a reduction of a join row does. A family that writes its model pruned to the
    /// definitions the case reaches rewrites none.
    pub(super) reduced: bool,
}

impl Stepped {
    /// `of` is what the site of the family of `case` states of it, and `None` for a case that
    /// is no search, for a search under no step and for a case of a site that states nothing.
    pub(super) fn of(case: &Case) -> Option<Self> {
        let f = case.fields();
        if !matches!(f.command, Command::Tlc | Command::Simulate) {
            return None;
        }
        match f.family.as_str() {
            "detect" | "route" => detect_route::stepped(case),
            "join" => join::stepped(case),
            "loss" => loss::stepped(case),
            "tenure" => tenure::stepped(case),
            _ => None,
        }
    }

    /// `member` writes what a site states of `case` as the listing's member: `step`, `turns`
    /// with their `count`, `action`, `model_init`, `reduced` and `pinned`, which is [`pinned`]
    /// of the case's own fields.
    pub(super) fn member(&self, case: &Case) -> Value {
        let text = |text: &str| Value::String(Text::from(text));
        let mut stated = Object::new();
        stated.insert("step", text(&self.step));
        stated.insert(
            "turns",
            Value::Array(self.turns.iter().map(|turn| text(turn)).collect()),
        );
        stated.insert("count", Value::Integer(Integer::from(self.turns.len())));
        stated.insert("action", text(&self.action));
        stated.insert("model_init", Value::Bool(self.model_init));
        stated.insert("reduced", Value::Bool(self.reduced));
        stated.insert("pinned", Value::Bool(pinned(case.fields())));
        Value::Object(stated)
    }
}

/// `pinned` holds where `f` declares the depth of a passing search as its own `BOUND` and one
/// more: the states on a path of as many actions as the bound admits, its first state among
/// them, which is no count of the states the search visits. The lane refuses a passing check
/// that reached another depth than its case declares. The bound is the setting the case
/// itself holds, written in ASCII digits alone: a case that takes its family's default bound, or
/// that spells its bound with a sign, a space or an underscore, is not pinned.
fn pinned(f: &CaseFields) -> bool {
    let bound = f
        .settings
        .entries()
        .iter()
        .find(|(name, _)| name == "BOUND");
    let bound = bound.and_then(|(_, digits)| Integer::from_digits(false, digits));
    bound.is_some_and(|bound| f.depth == Some(Depth::after(&bound)))
}
