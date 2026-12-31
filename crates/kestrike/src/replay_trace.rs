//! The `net` and `storage` Quint replays share this loader for the ITF traces that `quint run --mbt`
//! writes. [`fixtures!`] builds each replay's table of embedded traces, [`plain`] reads each number
//! of a trace as one integer type, and [`opened`] checks a trace's model digest and length ahead
//! of its first state. Each replay interprets its own model's steps.
//!
//! A trace's number is a single-member `#bigint` object whose text parses as the replay's integer
//! type, or a JSON integer that type represents; [`plain`] refuses every other number as
//! `fixture number`.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The integer type in which a replay reads each number of its traces.
pub(crate) trait Number: Copy + Into<Value> + std::str::FromStr {
    /// `of` returns `value` as `Self` if `value` is a JSON number that `Self` represents.
    fn of(value: &Value) -> Option<Self>;
}

impl Number for u64 {
    fn of(value: &Value) -> Option<Self> {
        value.as_u64()
    }
}

impl Number for i64 {
    fn of(value: &Value) -> Option<Self> {
        value.as_i64()
    }
}

/// `fixtures!` embeds a replay's committed ITF traces at compile time, each under its name. The
/// directory is relative to the file that invokes the macro.
macro_rules! fixtures {
    ($directory:literal; $($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!($directory, "/", $name, ".itf.json")))),*]
    };
}
pub(crate) use fixtures;

/// `written` returns the name of each ITF trace that a tool left in `directory`.
pub(crate) fn written(directory: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(directory).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names
        .filter_map(|name| Some(name.strip_suffix(".itf.json")?.to_owned()))
        .collect()
}

/// `plain` converts ITF big integers in `v` to JSON integers representable by `N`.
///
/// # Errors
///
/// `plain` returns `fixture number` if an object containing `#bigint` has additional members, if
/// the `#bigint` value is not a string that parses as `N`, or if a JSON number is not
/// representable by `N`.
pub(crate) fn plain<N: Number>(v: &mut Value) -> Result<(), String> {
    match v {
        Value::Object(map) if map.contains_key("#bigint") => {
            *v = map["#bigint"]
                .as_str()
                .filter(|_| map.len() == 1)
                .and_then(|text| text.parse::<N>().ok())
                .ok_or("fixture number")?
                .into();
        }
        Value::Number(_) if N::of(v).is_none() => return Err("fixture number".into()),
        Value::Object(map) => map.values_mut().try_for_each(plain::<N>)?,
        Value::Array(list) => list.iter_mut().try_for_each(plain::<N>)?,
        _ => {}
    }
    Ok(())
}

/// `n` panics if `v` has no member `key` or if that member is not a JSON number representable by
/// `N`.
pub(crate) fn n<N: Number>(v: &Value, key: &str) -> N {
    N::of(&v[key]).unwrap()
}

/// In a `Trace` returned by [`opened`], every number of a state is a JSON integer representable by
/// the replay's integer type; `meta` is the trace's metadata object `#meta.<family>`.
pub(crate) struct Trace {
    pub(crate) states: Vec<Value>,
    pub(crate) meta: Value,
}

/// The lowercase hexadecimal SHA-256 of `bytes`.
pub(crate) fn digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `opened` parses the trace `json` of the model family `family` and requires
/// `#meta.<family>.model_sha256` to be the lowercase hexadecimal SHA-256 of `model`. It then uses
/// [`plain`] to convert `#bigint` objects and check JSON numbers for representability by `N`, and
/// requires `#meta.<family>.steps` to be one less than the number of states. The digest check
/// verifies only that the recorded model digest matches the SHA-256 of `model`.
///
/// # Errors
///
/// If `serde_json` rejects `json`, `opened` returns the parser's error before checking the digest.
/// It then returns `fixture model digest` for another digest, the error of [`plain`], `fixture
/// states` if `states` is not an array, and `fixture length` if the array is empty or `steps`
/// differs from its length minus one.
///
/// For a duplicate member named `<name>`, the parser error includes `fixture member <name> repeated`.
pub(crate) fn opened<N: Number>(json: &str, model: &[u8], family: &str) -> Result<Trace, String> {
    let mut trace = parsed(json)?;
    if trace["#meta"][family]["model_sha256"] != digest(model) {
        return Err("fixture model digest".into());
    }
    plain::<N>(&mut trace)?;
    let Value::Array(states) = trace["states"].take() else {
        return Err("fixture states".into());
    };
    let steps = states
        .len()
        .checked_sub(1)
        .and_then(|steps| u64::try_from(steps).ok());
    if steps.is_none() || steps != trace["#meta"][family]["steps"].as_u64() {
        return Err("fixture length".into());
    }
    let meta = trace["#meta"][family].take();
    Ok(Trace { states, meta })
}

/// `edited` panics before calling `edit` if `json` fails to parse or any object repeats a member
/// name.
pub(crate) fn edited(json: &str, edit: impl FnOnce(&mut Value)) -> String {
    let mut trace = parsed(json).unwrap();
    edit(&mut trace);
    trace.to_string()
}

fn parsed(json: &str) -> Result<Value, String> {
    let Unique(value) = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(value)
}

/// Each object in the JSON value has distinct member names.
struct Unique(Value);

impl<'de> serde::Deserialize<'de> for Unique {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(Values)
    }
}

struct Values;

impl<'de> serde::de::Visitor<'de> for Values {
    type Value = Unique;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_str<E>(self, value: &str) -> Result<Unique, E> {
        Ok(Unique(value.into()))
    }

    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(Unique(Value::Null))
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        let mut items = Vec::new();
        while let Some(Unique(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Unique(Value::Array(items)))
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
        let mut members = serde_json::Map::new();
        while let Some(name) = map.next_key::<String>()? {
            let Unique(value) = map.next_value()?;
            if members.contains_key(&name) {
                let repeated = format!("fixture member {name} repeated");
                return Err(serde::de::Error::custom(repeated));
            }
            members.insert(name, value);
        }
        Ok(Unique(Value::Object(members)))
    }
}
