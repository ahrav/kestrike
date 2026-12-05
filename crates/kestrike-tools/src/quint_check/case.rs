//! [`Case`] specifies one Quint run and its expected outcome. [`Case::new`] checks the runner's six refusal
//! conditions in order and returns the first matching error.
//!
//! Following Python truthiness, [`Case::new`] treats nonempty strings and lists as set. [`Case::new`]
//! treats any `Some` count as set, including `depth: Some(0)`.

use std::sync::LazyLock;

use regex::Regex;

use super::{Error, Pairs, refused};
use crate::python::WORD;
use crate::text::Text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Typecheck,
    Replay,
    Simulate,
    Tlc,
}

impl Command {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Typecheck => "typecheck",
            Self::Replay => "replay",
            Self::Simulate => "simulate",
            Self::Tlc => "tlc",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expected {
    Ok,
    Violation,
}

impl Expected {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Violation => "violation",
        }
    }
}

/// `Fields` preserves the Quint case record's field order and defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fields {
    pub name: String,
    pub command: Command,
    pub settings: Pairs,
    pub invariant: Option<String>,
    pub temporal: Option<String>,
    pub extra: String,
    pub expected: Expected,
    pub lasso: bool,
    pub family: String,
    pub recipe: Vec<String>,
    pub mutations: Pairs,
    pub step: Option<String>,
    pub trace: Option<usize>,
    pub depth: Option<usize>,
    pub after: Option<usize>,
    pub deadline: Option<u64>,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: Command::Tlc,
            settings: Pairs::new(),
            invariant: None,
            temporal: None,
            extra: String::new(),
            expected: Expected::Ok,
            lasso: false,
            family: "session".to_owned(),
            recipe: Vec::new(),
            mutations: Pairs::new(),
            step: None,
            trace: None,
            depth: None,
            after: None,
            deadline: None,
        }
    }
}

impl Fields {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case(Fields);

/// `PROPERTY.is_match(text)` implements Python's `re.fullmatch(r"\w+", text)` test.
static PROPERTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"\A{}+\z", *WORD)).expect("the pattern compiles"));

pub(crate) fn set(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|text| !text.is_empty())
}

impl Case {
    /// # Errors
    ///
    /// `Case::new` returns [`Error::Refused`] with the message for the first matching refusal condition.
    pub fn new(fields: Fields) -> Result<Self, Error> {
        let name = &fields.name;
        let session = fields.family == "session";
        if fields.depth.is_some() && fields.expected != Expected::Ok {
            return Err(refused(format!(
                "{name}: a depth applies only to a passing check"
            )));
        }
        if (fields.trace.is_some() || fields.after.is_some())
            && fields.expected != Expected::Violation
        {
            return Err(refused(format!(
                "{name}: a trace length applies only to a violation"
            )));
        }
        if set(fields.step.as_ref()).is_some() && (!fields.recipe.is_empty() || session) {
            return Err(refused(format!(
                "{name}: a step applies only to a family case without a recipe"
            )));
        }
        let invariant = set(fields.invariant.as_ref());
        let temporal = set(fields.temporal.as_ref());
        if invariant.is_some() && temporal.is_some() {
            return Err(refused(format!(
                "{name}: a case checks one property, an invariant or a temporal property"
            )));
        }
        let property = invariant.or(temporal).unwrap_or("");
        if fields.command == Command::Tlc
            && (!PROPERTY.is_match(property) || matches!(property, "true" | "false"))
        {
            return Err(refused(format!(
                "{name}: a tlc case names one property, a model definition, as its invariant or \
                 temporal property, not {}",
                Text::from(property).repr()
            )));
        }
        if !fields.recipe.is_empty() && session {
            return Err(refused(format!(
                "{name}: a recipe applies only to a family case, whose command steps under it"
            )));
        }
        for (at, (setting, _)) in fields.settings.iter().enumerate() {
            if fields.settings[..at]
                .iter()
                .any(|(known, _)| known == setting)
            {
                return Err(refused(format!(
                    "{name}: the settings name {} twice",
                    Text::from(setting.as_str()).repr()
                )));
            }
        }
        Ok(Self(fields))
    }

    pub fn fields(&self) -> &Fields {
        &self.0
    }

    /// `invariant` returns `Some` only for a nonempty invariant.
    pub fn invariant(&self) -> Option<&str> {
        set(self.0.invariant.as_ref())
    }

    /// `temporal` returns `Some` only for a nonempty temporal property.
    pub fn temporal(&self) -> Option<&str> {
        set(self.0.temporal.as_ref())
    }

    /// `step` returns `Some` only for a nonempty step.
    pub fn step(&self) -> Option<&str> {
        set(self.0.step.as_ref())
    }
}

impl std::ops::Deref for Case {
    type Target = Fields;

    fn deref(&self) -> &Fields {
        &self.0
    }
}
