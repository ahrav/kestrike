//! A case declaration becomes a run only after its lengths, scheduler and property agree.

use super::Settings;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes;
use crate::json::{Integer, MAX_INTEGER_DIGITS};
use crate::python;
use crate::text::Text;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Command {
    #[default]
    Tlc,
    Typecheck,
    Replay,
    Simulate,
}

impl Command {
    /// Case records, listings and refusals use this spelling for the command.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Tlc => "tlc",
            Self::Typecheck => "typecheck",
            Self::Replay => "replay",
            Self::Simulate => "simulate",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Expected {
    #[default]
    Ok,
    Violation,
}

/// A state count can have one more digit than the action bound it includes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Depth(String);

impl Depth {
    pub(super) fn after(bound: &Integer) -> Self {
        Integer::sum([bound, &Integer::from(1u64)]).map_or_else(
            || Self(format!("1{}", "0".repeat(MAX_INTEGER_DIGITS))),
            Self::from,
        )
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<Integer> for Depth {
    fn from(states: Integer) -> Self {
        Self(states.to_string())
    }
}

/// The fields of a declaration, editable until construction of a [`Case`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CaseFields {
    pub name: String,
    pub command: Command,
    pub settings: Settings,
    pub invariant: Option<String>,
    pub temporal: Option<String>,
    /// Definitions appended to the instance module.
    pub extra: String,
    pub expected: Expected,
    /// Requires a loop in the violating trace.
    pub lasso: bool,
    pub family: String,
    pub recipe: Vec<String>,
    /// Model edits in application order, each a (target, replacement) pair.
    pub mutations: Vec<(String, String)>,
    pub step: Option<String>,
    /// Exact length of a violating trace in states, including the initial state.
    pub trace: Option<Integer>,
    /// Required state count for a passing check.
    pub depth: Option<Depth>,
    /// A violating trace must contain strictly more than this many states.
    pub after: Option<Integer>,
    /// Time budget in seconds for this case.
    pub deadline: Option<Integer>,
}

impl CaseFields {
    /// A passing session declaration needs a named property to become a TLC case.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            command: Command::default(),
            settings: Settings::default(),
            invariant: None,
            temporal: None,
            extra: String::new(),
            expected: Expected::default(),
            lasso: false,
            family: "session".into(),
            recipe: Vec::new(),
            mutations: Vec::new(),
            step: None,
            trace: None,
            depth: None,
            after: None,
            deadline: None,
        }
    }

    /// The temporal property that TLC checks. An empty name counts as unset, and a case of another command
    /// checks none.
    pub fn temporal(&self) -> Option<&str> {
        let named = self.temporal.as_deref().filter(|name| !name.is_empty());
        named.filter(|_| self.command == Command::Tlc)
    }

    /// Holds for a TLC case with a temporal property, which the runner gives a `java` of its own ahead on the `PATH`.
    pub fn checks_temporal(&self) -> bool {
        self.temporal().is_some()
    }
}

/// One validated run, identified by its family and name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Case(CaseFields);

static PROPERTY: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A{}+\z", *python::WORD)));
static UNASSIGNED: LazyLock<Regex> = LazyLock::new(|| classes::compiled(r"[\p{Cn}\P{age:13.0}]"));

pub(super) fn property_repr(prop: &str) -> String {
    UNASSIGNED
        .replace_all(&Text::from(prop).repr(), |m: &regex::Captures<'_>| {
            let code = u32::from(
                m[0].chars()
                    .next()
                    .expect("the class matches one code point"),
            );
            if code <= 0xffff {
                format!("\\u{code:04x}")
            } else {
                format!("\\U{code:08x}")
            }
        })
        .into_owned()
}

impl Case {
    pub fn fields(&self) -> &CaseFields {
        &self.0
    }
}

/// Validation reports the first conflict in this order: depth on a violation, trace or after on
/// a pass, a step beside a recipe or on a session case, two properties, an invalid TLC property,
/// a recipe on a session case, then a property of another command whose every comma item is
/// exactly `true` or `false`. Validation treats a zero count as present. Empty steps, properties
/// and recipes count as unset during validation and retain their values in the resulting case.
impl TryFrom<CaseFields> for Case {
    type Error = Refusal;

    fn try_from(f: CaseFields) -> Result<Self, Refusal> {
        let refuse = |reason: &str| Refusal(format!("{}: {reason}", f.name));
        if f.depth.is_some() && f.expected != Expected::Ok {
            return Err(refuse("a depth applies only to a passing check"));
        }
        if (f.trace.is_some() || f.after.is_some()) && f.expected != Expected::Violation {
            return Err(refuse("a trace length applies only to a violation"));
        }
        if !f.step.as_deref().unwrap_or_default().is_empty()
            && (!f.recipe.is_empty() || f.family == "session")
        {
            return Err(refuse(
                "a step applies only to a family case without a recipe",
            ));
        }
        let invariant = f.invariant.as_deref().unwrap_or_default();
        let temporal = f.temporal.as_deref().unwrap_or_default();
        if !invariant.is_empty() && !temporal.is_empty() {
            return Err(refuse(
                "a case checks one property, an invariant or a temporal property",
            ));
        }
        let prop = if invariant.is_empty() {
            temporal
        } else {
            invariant
        };
        let literal = |item: &str| matches!(item, "true" | "false");
        if f.command == Command::Tlc && (!PROPERTY.is_match(prop) || literal(prop)) {
            return Err(refuse(&format!(
                "a tlc case names one property, a model definition, as its invariant or temporal property, not {}",
                property_repr(prop)
            )));
        }
        if !f.recipe.is_empty() && f.family == "session" {
            return Err(refuse(
                "a recipe applies only to a family case, whose command steps under it",
            ));
        }
        if f.command != Command::Tlc && prop.split(',').all(literal) {
            return Err(refuse(&format!(
                "the property {} of a {} case holds only Boolean literals, no model definition",
                property_repr(prop),
                f.command.name()
            )));
        }
        Ok(Self(f))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refusal(pub(super) String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}
