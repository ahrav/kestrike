//! The types the selector's judges share: a listing's targets, the identities a listing judge returns for
//! the run judge, and [`Reported`], a judge's error with the report it had built when it stopped.

use std::collections::BTreeSet;

use super::Error;
use crate::json::{Object, Value};
use crate::text::Text;

/// The code of a judgment that credits its selection or run.
pub const CREDITED: i32 = 0;

/// The code of a selection with no runnable test.
pub const ZERO_SELECTION: i32 = 3;

/// A parsed listing, as [`super::parse_listing`] returns it: each target in the order of its first line,
/// with its test names in listing order.
pub type Listing = Vec<(String, Vec<String>)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub runnable: BTreeSet<String>,
    pub ignored: BTreeSet<String>,
}

/// The identity of each target or Loom module a listing judge reports, in the report's order.
pub type Identities = Vec<(String, Identity)>;

/// `Reported` carries a judge's refusal or fault with the report the judge had built by then; a fault and
/// a refusal that carries none hold an empty report.
#[derive(Clone, Debug, PartialEq)]
pub struct Reported {
    pub error: Error,
    pub report: Object,
}

impl Reported {
    pub fn refused(code: i32, reason: Text, report: &Object) -> Self {
        Self {
            error: Error::Refused(super::Refusal::new(code, reason)),
            report: report.clone(),
        }
    }
}

impl From<Error> for Reported {
    fn from(error: Error) -> Self {
        Self {
            error,
            report: Object::new(),
        }
    }
}

/// Where several entries match `name`, `identity_of` returns the first match's identity.
pub fn identity_of<'a>(identities: &'a Identities, name: &str) -> Option<&'a Identity> {
    identities
        .iter()
        .find(|(target, _)| target == name)
        .map(|(_, identity)| identity)
}

pub fn count(n: usize) -> Value {
    Value::Integer(n.into())
}
