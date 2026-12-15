//! A gap rule returns a [`Fault`] in place of its whole list of gaps where the caller's function gives
//! no inventory entry, where a member the rule computes on is absent or of another kind, or where the
//! computation of a deadline's least bound overflows a double. The rule discards any gaps it found
//! before the fault.

use std::fmt;

use crate::json::Value;
use crate::python::{repr, type_name};
use crate::text::Text;

/// Why a gap rule returns no list of gaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The caller's function gave no `qemu` entry of the inventory; the text is the caller's reason.
    Inventory(Text),
    /// A member that a rule computes on is absent or holds a value of another kind.
    Shape {
        /// The member, from the input's name down, as `the inventory's qemu entry.namespace_cases[2]`.
        member: String,
        /// The repr of a scalar, the type name of a list or a record, or `None` for an absent member.
        found: Option<String>,
        wanted: &'static str,
    },
    /// The computation of the named deadline's least bound overflows a double: the quotient in
    /// minutes, or the added seconds beside float seconds.
    Unbounded { name: &'static str },
}

impl Fault {
    pub(super) fn shape(
        member: impl Into<String>,
        found: Option<&Value>,
        wanted: &'static str,
    ) -> Self {
        Self::Shape {
            member: member.into(),
            found: found.map(|value| match value {
                Value::Array(_) | Value::Object(_) => type_name(value).to_owned(),
                _ => repr(value),
            }),
            wanted,
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inventory(reason) => write!(f, "the inventory's qemu entry is unread: {reason}"),
            Self::Shape {
                member,
                found: Some(found),
                wanted,
            } => write!(f, "{member} holds {found}, where {wanted} is required"),
            Self::Shape {
                member,
                found: None,
                wanted,
            } => write!(f, "{member} is absent, where {wanted} is required"),
            Self::Unbounded { name } => write!(
                f,
                "the computation of the {name} deadline's least bound overflows a double"
            ),
        }
    }
}

impl std::error::Error for Fault {}
