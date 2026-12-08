//! `judge` reads an extents record and the declared sites alone, so a record judged again gives the
//! same entries as the scan that wrote it. A malformed record ends the judgment with no entry.

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use super::declaration::Site;
use super::refusal::{Class, End, Fault, Refusal};
use super::words::{decode, sufficient, word_value};
use crate::classes::{Class as Codes, compiled};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::{Text, text};

pub const CREDITED: u8 = 0;
pub const MISSING: u8 = 1;
pub const REFUSED: u8 = 2;

/// The limits every scan result carries.
pub const LIMITS: [&str; 2] = [
    "function-level presence: a credited site has a sufficient barrier somewhere in its function's extent, not on any particular path through it",
    "physical clock: barrier presence says nothing about the publication counter's clock ordering, which the platform owner's proof covers",
];

pub static ADDRESS: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A0x[0-9a-f]{1,16}\z"));
pub static SHA256: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[0-9a-f]{64}\z"));

/// The code points that Python 3.9's `repr` escapes as unassigned: those Unicode 13.0 had not
/// assigned, and the noncharacters.
static UNASSIGNED: LazyLock<Codes> = LazyLock::new(|| Codes::new(r"[\p{Cn}\P{age:13.0}]"));

/// `value` as Python 3.9's `repr` writes it: [`python::repr`] with each [`UNASSIGNED`] code point
/// written as its `\u` or `\U` escape.
pub(super) fn repr(value: &Value) -> String {
    python::repr(value)
        .chars()
        .map(|c| match u32::from(c) {
            _ if !UNASSIGNED.contains(c) => c.to_string(),
            code @ ..=0xFFFF => format!("\\u{code:04x}"),
            code => format!("\\U{code:08x}"),
        })
        .collect()
}

/// `Sentence` carries a validation message from `judge`. `Raised` pairs the Python exception class
/// with the tool's statement: for `ValueError`, the message of a word that is no hexadecimal
/// literal; for `KeyError`, the record and the missing key; for `AttributeError` and `TypeError`,
/// the record and the type it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Malformed {
    Sentence(Text),
    Raised(Class, Text),
}

impl Malformed {
    pub fn class(&self) -> Class {
        match self {
            Self::Sentence(_) => Class::ValueError,
            Self::Raised(class, _) => *class,
        }
    }

    /// The scan command treats `ValueError` as a refusal with exit status 2, and every other class
    /// ends it as a fault with exit status 1.
    pub fn end(self) -> End {
        match self {
            Self::Sentence(text) | Self::Raised(Class::ValueError, text) => {
                End::Refused(Refusal::new(text))
            }
            Self::Raised(class, text) => End::Fault(Fault::new(class, text)),
        }
    }
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sentence(sentence) | Self::Raised(_, sentence) => sentence.fmt(f),
        }
    }
}

impl std::error::Error for Malformed {}

/// The exit code and the entries in declaration order of one judgment.
#[derive(Clone, Debug, PartialEq)]
pub struct Judgment {
    code: u8,
    entries: Vec<Value>,
}

impl Judgment {
    /// [`REFUSED`] where an entry is refused, else [`CREDITED`] where every entry passes and at least
    /// one stands, else [`MISSING`].
    pub fn code(&self) -> u8 {
        self.code
    }

    pub fn entries(&self) -> &[Value] {
        &self.entries
    }

    pub fn credited(&self) -> bool {
        self.code == CREDITED
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail,
    Refused,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Refused => "refused",
        }
    }
}

fn member<'a>(
    record: &'a Object,
    whose: impl Fn() -> Text,
    key: &str,
) -> Result<&'a Value, Malformed> {
    record
        .get(key)
        .ok_or_else(|| Malformed::Raised(Class::KeyError, text!(whose(), " holds no member ", key)))
}

/// `judge_site` returns a verdict entry for `site`: `refused` when `extent` contains a `refused`
/// member, else `pass` where one of its words is sufficient for the site's order and `fail` where none
/// is.
///
/// `judge_site` checks these conditions in order and stops at the first failure: an `extent` that
/// is no object (`TypeError`); a missing `size`, then a missing `address` (`KeyError`); the shape
/// sentence for a `size` that is no integer above 0 or an `address` that is no `0x` text of 1 to 16
/// lowercase hexadecimal digits or names no multiple of four; a missing `words` (`KeyError`), then
/// the shape sentence for `words` that are no array; a missing `calls` (`KeyError`), then the shape
/// sentence for `calls` that are no array of texts; each word in order, a word that is no text
/// (`TypeError`) or that [`word_value`] refuses (`ValueError`); and the count sentence for a count of
/// words other than a fourth of `size` or a word outside 0 to 2^32 - 1. `extent` nests within
/// [`crate::json::MAX_DEPTH`] levels, since the entry copies its members by recursion.
///
/// # Errors
///
/// [`Malformed`] for the first check that fails.
pub fn judge_site(site: &Site, extent: &Value) -> Result<Value, Malformed> {
    judged_site(site, extent).map(|(_, entry)| Value::Object(entry))
}

fn judged_site(site: &Site, extent: &Value) -> Result<(Verdict, Object), Malformed> {
    let mut entry = Object::new();
    entry.insert("site", Value::String(site.site().clone()));
    entry.insert("symbol", Value::String(site.symbol().clone()));
    entry.insert("order", Value::String(Text::from(site.order().name())));
    let whose = || text!("the extent of ", site.site());
    let named = || text!("the extent of ", site.site().repr());
    let Value::Object(record) = extent else {
        return Err(Malformed::Raised(
            Class::TypeError,
            text!(
                named(),
                " is a ",
                python::type_name(extent),
                ", not an object"
            ),
        ));
    };
    if let Some(reason) = record.get("refused") {
        for key in ["extents", "address", "size"] {
            if let Some(value) = record.get(key) {
                entry.insert(key, value.clone());
            }
        }
        entry.insert(
            "verdict",
            Value::String(Text::from(Verdict::Refused.name())),
        );
        entry.insert("reason", reason.clone());
        return Ok((Verdict::Refused, entry));
    }
    let size = member(record, named, "size")?;
    let address = member(record, named, "address")?;
    let shape = || {
        Malformed::Sentence(text!(
            whose(),
            " has no four-byte-aligned hex address, positive integer size and lists of words and call names"
        ))
    };
    let Value::Integer(bytes) = size else {
        return Err(shape());
    };
    if *bytes <= Integer::from(0u64) {
        return Err(shape());
    }
    let Some(digits) = (match address {
        Value::String(text) => text.to_str().filter(|text| ADDRESS.is_match(text)),
        _ => None,
    }) else {
        return Err(shape());
    };
    let at =
        u64::from_str_radix(&digits[2..], 16).expect("an ADDRESS match holds 1 to 16 hex digits");
    if at % 4 != 0 {
        return Err(shape());
    }
    let Value::Array(words) = member(record, named, "words")? else {
        return Err(shape());
    };
    let Value::Array(calls) = member(record, named, "calls")? else {
        return Err(shape());
    };
    if !calls.iter().all(|name| matches!(name, Value::String(_))) {
        return Err(shape());
    }
    let mut values = Vec::with_capacity(words.len());
    for word in words {
        let Value::String(word) = word else {
            return Err(Malformed::Raised(
                Class::TypeError,
                text!(
                    named(),
                    " holds a word of type ",
                    python::type_name(word),
                    ", not a text"
                ),
            ));
        };
        values.push(word_value(word).map_err(|statement| {
            Malformed::Raised(Class::ValueError, text!(named(), ": ", statement))
        })?);
    }
    let count = || {
        Malformed::Sentence(text!(
            whose(),
            " holds ",
            words.len(),
            " words for ",
            bytes,
            " bytes"
        ))
    };
    if Integer::from(4 * values.len()) != *bytes {
        return Err(count());
    }
    let Some(values) = values.into_iter().collect::<Option<Vec<u32>>>() else {
        return Err(count());
    };
    let mut credited = false;
    let barriers: Vec<Value> = values
        .iter()
        .enumerate()
        .filter_map(|(index, &word)| {
            let name = decode(word)?;
            let enough = sufficient(site.order(), word);
            credited |= enough;
            let mut barrier = Object::new();
            barrier.insert("offset", Value::Integer(Integer::from(4 * index)));
            barrier.insert("word", Value::String(Text::from(format!("{word:#010x}"))));
            barrier.insert("name", Value::String(Text::from(name)));
            barrier.insert("sufficient", Value::Bool(enough));
            Some(Value::Object(barrier))
        })
        .collect();
    let count = barriers.len();
    entry.insert("address", address.clone());
    entry.insert("size", size.clone());
    entry.insert("words", Value::Integer(Integer::from(values.len())));
    entry.insert("barriers", Value::Array(barriers));
    entry.insert("calls", Value::Array(calls.clone()));
    let (verdict, reason) = if credited {
        (Verdict::Pass, Value::Null)
    } else {
        let reason = text!(
            "no ",
            site.order().name(),
            " barrier among ",
            count,
            " DMB words"
        );
        (Verdict::Fail, Value::String(reason))
    };
    entry.insert("verdict", Value::String(Text::from(verdict.name())));
    entry.insert("reason", reason);
    Ok((verdict, entry))
}

/// `judge` expects `extents` to be a record whose `machine` is `aarch64`, whose `sha256` is 64
/// lowercase hexadecimal digits and whose `sites` maps a site's name to its extent record. For a
/// missing or Python-falsy extent, `judge` marks the site refused with
/// `the extents record no extent for the site`.
///
/// # Errors
///
/// `judge` returns [`Malformed`] for a non-object `extents`, an invalid `machine` or `sha256` (both
/// yield `Malformed::Sentence`), a missing `sites` member, a `sites` that is no object once a site is
/// looked up, and the first error of [`judge_site`] in declaration order. `extents` nests within
/// [`crate::json::MAX_DEPTH`] levels, since the machine sentence writes `machine` by recursion.
pub fn judge(extents: &Value, sites: &[Site]) -> Result<Judgment, Malformed> {
    let Value::Object(record) = extents else {
        return Err(Malformed::Raised(
            Class::AttributeError,
            text!(
                "the extents record is a ",
                python::type_name(extents),
                ", not an object"
            ),
        ));
    };
    let machine = record.get("machine");
    let named = matches!(machine, Some(Value::String(name)) if *name == "aarch64");
    if !named
        || !matches!(record.get("sha256"), Some(Value::String(text))
            if text.to_str().is_some_and(|text| SHA256.is_match(text)))
    {
        let shown = match machine {
            None => "None".to_owned(),
            Some(Value::String(name)) => {
                let first = Text::from_code_points(name.code_points().take(64))
                    .expect("the code points of a text form a text");
                let first = repr(&Value::String(first));
                if name.len() > 64 {
                    format!("{first} of {} characters", name.len())
                } else {
                    first
                }
            }
            Some(value) => {
                let whole = repr(value);
                let count = whole.chars().count();
                if count > 64 {
                    let first: String = whole.chars().take(64).collect();
                    format!("{first} of {count} characters")
                } else {
                    whole
                }
            }
        };
        return Err(Malformed::Sentence(text!(
            "the extents record names machine ",
            shown,
            " and no AArch64 executable digest"
        )));
    }
    let recorded = member(record, || Text::from("the extents record"), "sites")?;
    let mut absent = Object::new();
    absent.insert(
        "refused",
        Value::String(Text::from("the extents record no extent for the site")),
    );
    let absent = Value::Object(absent);
    let mut entries = Vec::with_capacity(sites.len());
    let mut verdicts = Vec::with_capacity(sites.len());
    for site in sites {
        let Value::Object(by_site) = recorded else {
            return Err(Malformed::Raised(
                Class::AttributeError,
                text!(
                    "the extents record's sites are a ",
                    python::type_name(recorded),
                    ", not an object"
                ),
            ));
        };
        let extent = by_site
            .get_text(site.site())
            .filter(|extent| python::truthy(extent));
        let (verdict, entry) = judged_site(site, extent.unwrap_or(&absent))?;
        verdicts.push(verdict);
        entries.push(Value::Object(entry));
    }
    let code = if verdicts.contains(&Verdict::Refused) {
        REFUSED
    } else if !verdicts.is_empty() && verdicts.iter().all(|verdict| *verdict == Verdict::Pass) {
        CREDITED
    } else {
        MISSING
    };
    Ok(Judgment { code, entries })
}
