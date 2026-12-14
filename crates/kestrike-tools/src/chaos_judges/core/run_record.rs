//! A run record owns the validated bytes from its one evidence read. Each top-level field
//! has a byte range and a cache for the value a judge requests. An override holds its
//! caller's object and resolves every field from that object.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;

use crate::json::{Object, Text, Value};
use crate::tools::chaos_validate_contract::fallible;

use super::super::decode;
use super::super::forms::{ParseError, scanned, utf8};
use super::super::{INVALID, Verdict, parse_within};
use super::{RECORD_LEVELS, unparsed};

#[derive(Debug)]
struct Field {
    name: Text,
    range: Range<usize>,
    value: OnceCell<Value>,
}

/// The positions of validated fields in `bytes`, sorted by their decoded name.
#[derive(Debug)]
pub(super) struct Index {
    bytes: Vec<u8>,
    fields: Vec<Field>,
}

impl Index {
    fn lookup(&self, name: &[u8]) -> Result<Option<&Value>, Verdict> {
        let Ok(at) = self
            .fields
            .binary_search_by(|f| f.name.as_bytes().cmp(name))
        else {
            return Ok(None);
        };
        let field = &self.fields[at];
        if let Some(value) = field.value.get() {
            return Ok(Some(value));
        }
        let value =
            parse_within(&self.bytes[field.range.clone()], RECORD_LEVELS - 1).map_err(refused)?;
        Ok(Some(field.value.get_or_init(|| value)))
    }
}

/// An evidence file or the object installed for the duration of a judgement.
#[derive(Debug)]
pub(super) enum Record {
    Indexed(Index),
    View(Object),
}

/// The receipt and the infallible profile, mode and defect accessors read these fields.
const HEADER: &[&str] = &[
    "scenario",
    "mode",
    "defect",
    "system_build",
    "harness",
    "run_id",
    "started",
    "profiles",
];

fn refused(error: ParseError) -> Verdict {
    unparsed("run.json", &error)
}

impl Record {
    pub(super) fn read(bytes: Vec<u8>) -> Result<Self, Verdict> {
        let text = utf8(&bytes).map_err(refused)?;
        let spans =
            decode::members(text, RECORD_LEVELS).map_err(|fault| refused(scanned(text, fault)))?;
        let Some(spans) = spans else {
            return Err(Verdict::new(INVALID, "run.json is not a JSON object"));
        };
        let mut fields = Vec::new();
        fallible(|| fields.try_reserve_exact(spans.len()))
            .map_err(|_| refused(scanned(text, decode::Fault::Memory)))?;
        for (key, range) in spans {
            let Value::String(name) = parse_within(&bytes[key], RECORD_LEVELS).map_err(refused)?
            else {
                unreachable!("the object scanner recorded a quoted member name");
            };
            fields.push(Field {
                name,
                range,
                value: OnceCell::new(),
            });
        }
        fields.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let record = Self::Indexed(Index { bytes, fields });
        for key in HEADER {
            record.field(key)?;
        }
        Ok(record)
    }

    pub(super) fn get(&self, name: &Text) -> Result<Option<&Value>, Verdict> {
        match self {
            Self::View(object) => Ok(object.get_text(name)),
            Self::Indexed(index) => index.lookup(name.as_bytes()),
        }
    }

    pub(super) fn field(&self, name: &str) -> Result<&Value, Verdict> {
        Ok(match self {
            Self::View(object) => object.get(name),
            Self::Indexed(index) => index.lookup(name.as_bytes())?,
        }
        .unwrap_or(&Value::Null))
    }

    pub(super) fn header(&self, name: &str) -> &Value {
        assert!(
            HEADER.contains(&name),
            "a header field is decoded when the record opens"
        );
        self.field(name)
            .expect("the header was decoded when the record opened")
    }

    pub(super) fn whole(&self) -> Result<Cow<'_, Object>, Verdict> {
        match self {
            Self::View(object) => Ok(Cow::Borrowed(object)),
            Self::Indexed(index) => {
                match parse_within(&index.bytes, RECORD_LEVELS).map_err(refused)? {
                    Value::Object(object) => Ok(Cow::Owned(object)),
                    _ => unreachable!("an indexed record is a validated object"),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "run_record_tests.rs"]
mod tests;
