//! `judge` reads an extents record and the declared sites alone, so a record judged again gives the
//! same entries as the scan that wrote it. A malformed record ends the judgment with no entry.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use super::declaration::Site;
use super::words::{decode, sufficient, word_value};
use crate::classes::compiled;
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

/// The class of the exception Python raises where an expression of the judgment meets a value of
/// another type or a missing member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    AttributeError,
    KeyError,
    TypeError,
    ValueError,
}

impl Class {
    pub fn name(self) -> &'static str {
        match self {
            Self::AttributeError => "AttributeError",
            Self::KeyError => "KeyError",
            Self::TypeError => "TypeError",
            Self::ValueError => "ValueError",
        }
    }
}

/// `Sentence` carries a validation message from `judge`. `Raised` pairs the Python exception class
/// with a tool message identifying the member that triggered the exception.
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
}

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sentence(sentence) | Self::Raised(_, sentence) => sentence.fmt(f),
        }
    }
}

impl std::error::Error for Malformed {}

/// The exit code, the entries in declaration order and the credited flag of one judgment.
#[derive(Clone, Debug, PartialEq)]
pub struct Judgment {
    code: u8,
    entries: Vec<Value>,
    credited: bool,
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
        self.credited
    }
}

fn text_value(text: &Text) -> Value {
    Value::String(text.clone())
}

fn missing(whose: Text, key: &str) -> Malformed {
    Malformed::Raised(Class::KeyError, text!(whose, " holds no member ", key))
}

fn member<'a>(
    record: &'a Object,
    whose: impl Fn() -> Text,
    key: &str,
) -> Result<&'a Value, Malformed> {
    record.get(key).ok_or_else(|| missing(whose(), key))
}

/// `judge_site` returns a verdict entry for `site`: `refused` when `extent` contains a `refused`
/// member, else `pass` where one of its words is sufficient for the site's order and `fail` where none
/// is.
///
/// `judge_site` checks these conditions in order and stops at the first failure: a non-object
/// `extent`, a missing `size` or `address`, then the shape sentence for a `size` that is no integer
/// above 0, an `address` that is no `0x` text of 1 to 16 lowercase hexadecimal digits or names no
/// multiple of four, then a missing `words` or `calls` member or one that is no array, and `calls` that
/// contain a non-text member. [`word_value`] then reads each word, and a count of words other than a
/// fourth of `size` or a word outside 0 to 2^32 - 1 gives the count sentence.
///
/// # Errors
///
/// [`Malformed`] for the first check that fails.
pub fn judge_site(site: &Site, extent: &Value) -> Result<Value, Malformed> {
    let mut entry = Object::new();
    entry.insert("site", text_value(site.site()));
    entry.insert("symbol", text_value(site.symbol()));
    entry.insert("order", Value::String(Text::from(site.order().name())));
    let whose = || text!("the extent of ", site.site().clone());
    let Value::Object(record) = extent else {
        return Err(Malformed::Raised(
            Class::TypeError,
            text!(
                whose(),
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
        entry.insert("verdict", Value::String(Text::from("refused")));
        entry.insert("reason", reason.clone());
        return Ok(Value::Object(entry));
    }
    let size = member(record, whose, "size")?;
    let address = member(record, whose, "address")?;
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
    let Value::Array(words) = member(record, whose, "words")? else {
        return Err(shape());
    };
    let Value::Array(calls) = member(record, whose, "calls")? else {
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
                    whose(),
                    " holds a word of type ",
                    python::type_name(word),
                    ", not a text"
                ),
            ));
        };
        values.push(
            word_value(word)
                .map_err(|statement| Malformed::Raised(Class::ValueError, statement))?,
        );
    }
    let fits = Integer::from(4 * values.len()) == *bytes;
    let Some(values) = values
        .into_iter()
        .collect::<Option<Vec<u32>>>()
        .filter(|_| fits)
    else {
        return Err(Malformed::Sentence(text!(
            whose(),
            " holds ",
            words.len(),
            " words for ",
            bytes.clone(),
            " bytes"
        )));
    };
    let barriers: Vec<Value> = values
        .iter()
        .enumerate()
        .filter_map(|(index, &word)| {
            let name = decode(word)?;
            let mut barrier = Object::new();
            barrier.insert("offset", Value::Integer(Integer::from(4 * index)));
            barrier.insert("word", Value::String(Text::from(format!("{word:#010x}"))));
            barrier.insert("name", Value::String(Text::from(name)));
            barrier.insert("sufficient", Value::Bool(sufficient(site.order(), word)));
            Some(Value::Object(barrier))
        })
        .collect();
    let credited = barriers.iter().any(|barrier| {
        matches!(barrier, Value::Object(object) if object.get("sufficient") == Some(&Value::Bool(true)))
    });
    let count = barriers.len();
    entry.insert("address", address.clone());
    entry.insert("size", size.clone());
    entry.insert("words", Value::Integer(Integer::from(values.len())));
    entry.insert("barriers", Value::Array(barriers));
    entry.insert("calls", Value::Array(calls.clone()));
    let (verdict, reason) = if credited {
        ("pass", Value::Null)
    } else {
        let reason = text!(
            "no ",
            site.order().name(),
            " barrier among ",
            count,
            " DMB words"
        );
        ("fail", Value::String(reason))
    };
    entry.insert("verdict", Value::String(Text::from(verdict)));
    entry.insert("reason", reason);
    Ok(Value::Object(entry))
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
/// looked up, and the first error of [`judge_site`] in declaration order.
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
    let digest = matches!(record.get("sha256"), Some(Value::String(text))
        if text.to_str().is_some_and(|text| SHA256.is_match(text)));
    if !matches!(machine, Some(Value::String(name)) if *name == "aarch64") || !digest {
        let shown = machine.map_or_else(|| "None".to_owned(), python::repr);
        return Err(Malformed::Sentence(text!(
            "the extents record names machine ",
            shown,
            " and no AArch64 executable digest"
        )));
    }
    let recorded = member(record, || Text::from("the extents record"), "sites")?;
    let absent = {
        let mut absent = Object::new();
        absent.insert(
            "refused",
            Value::String(Text::from("the extents record no extent for the site")),
        );
        Value::Object(absent)
    };
    let mut entries = Vec::with_capacity(sites.len());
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
        entries.push(judge_site(site, extent.unwrap_or(&absent))?);
    }
    let verdicts: BTreeSet<&str> = entries
        .iter()
        .filter_map(|entry| match entry {
            Value::Object(object) => match object.get("verdict") {
                Some(Value::String(verdict)) => verdict.to_str(),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let credited = verdicts.len() == 1 && verdicts.contains("pass");
    let code = if verdicts.contains("refused") {
        REFUSED
    } else if credited {
        CREDITED
    } else {
        MISSING
    };
    Ok(Judgment {
        code,
        entries,
        credited,
    })
}
