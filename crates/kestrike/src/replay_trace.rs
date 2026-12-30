//! The Quint replays share this loader for the ITF traces that `quint run --mbt` writes, and the
//! check of the model's `step` declaration. [`fixtures!`] builds each replay's table of embedded
//! traces, [`plain`] reads each number of a trace as one integer type, [`opened`] checks a trace's
//! model digest and length ahead of its first state, and [`step_line`] holds a model's text to the
//! choices that its replay drives. Each replay interprets its own model's steps.
//!
//! A trace's number is a single-member `#bigint` object whose text parses as the replay's integer
//! type, or a JSON integer that type represents; [`plain`] refuses every other number as
//! `fixture number`.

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
    let digest: String = Sha256::digest(model)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"][family]["model_sha256"] != digest {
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

/// `step_line` requires `step`, the declaration of the model's `step` whose choices a replay
/// drives, to stand in `model` as consecutive whole lines and to be the one `action step` there.
///
/// The count of `action step` ignores whitespace and includes comments, so a copy of `step` in a
/// block comment counts as a second match beside a live declaration. The count reads no comment as
/// one: a live declaration whose two words a comment parts is not counted, so a text that holds
/// such a declaration beside a copy of `step` on a comment's lines of its own passes.
///
/// # Errors
///
/// `step_line` returns `Err` for every other `model`.
pub(crate) fn step_line(model: &str, step: &str) -> Result<(), &'static str> {
    let (lines, step): (Vec<&str>, Vec<&str>) = (model.lines().collect(), step.lines().collect());
    let dense: String = model.split_whitespace().collect();
    if lines.windows(step.len()).any(|run| run == step) && dense.matches("actionstep").count() == 1
    {
        Ok(())
    } else {
        Err("the model's step chooses among other actions than the replay drives")
    }
}

/// `refuses_a_grown_step` is the control of a replay's [`step_line`]. It asserts that `step_line`
/// refuses each text of `model` whose `step` holds one more choice, the model's own `init` ahead
/// of its first or behind its last, and each text that keeps `step`, byte for byte, in line
/// comments or in a block comment above that grown declaration, whatever blanks part the grown
/// declaration's two words.
pub(crate) fn refuses_a_grown_step(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    let refused = Err("the model's step chooses among other actions than the replay drives");
    assert!(
        model.contains("\n  action init = ") && !step.contains("init"),
        "premise: the model defines `init`, which its step does not choose"
    );
    for (at, grown) in [("any {", "any {init, "), ("}", ", init}")] {
        let grown = step.replacen(at, grown, 1);
        let text = model.replacen(step, &grown, 1);
        assert_ne!(text, model, "premise: the text holds the declaration");
        assert_eq!(step_line(&text, step), refused);
        let lines: Vec<String> = step.lines().map(|line| format!("//{line}")).collect();
        let block = format!("/*\n{step}\n*/");
        for kept in [lines.join("\n"), block.clone()] {
            let text = model.replacen(step, &format!("{kept}\n{grown}"), 1);
            assert_eq!(step_line(&text, step), refused, "{kept}");
        }
        let verdicts = ["  ", "\t", "\n  "].map(|between| {
            let parted = grown.replacen("action step", &format!("action{between}step"), 1);
            assert_ne!(parted, grown, "premise: the grown step names both words");
            let text = model.replacen(step, &format!("{block}\n{parted}"), 1);
            assert!(text.contains(step), "premise: the declaration stays whole");
            step_line(&text, step)
        });
        assert_eq!(
            verdicts, [refused; 3],
            "the grown step parted by two spaces, by a tab, by a line's end"
        );
    }
}

/// `refuses_a_partial_trace` is the control of a replay's length and of its first state, over the
/// committed trace `json` of the family `family`. It asserts that `replay` refuses the trace cut
/// ahead of its first state at state 0, with the recorded steps lowered to match and the entry of
/// that step taken out of a recipe that names one, and refuses the trace for its length before any
/// state where one state is gone at its end, and where every state is gone beside steps of -1, of
/// 0, of null and of no member.
pub(crate) fn refuses_a_partial_trace<T: PartialEq + std::fmt::Debug>(
    json: &str,
    family: &str,
    replay: impl Fn(&str) -> Result<T, String>,
) {
    let mut second = String::new();
    let cut = edited(json, |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        let steps = states.len() - 1;
        let mut members = states[0].as_object().unwrap().values();
        second = (members.find_map(|member| member["ev"]["act"].as_str()))
            .unwrap()
            .to_owned();
        let meta = &mut trace["#meta"][family];
        meta["steps"] = steps.into();
        if let Some(recipe) = meta["recipe"]
            .as_array_mut()
            .filter(|recipe| !recipe.is_empty())
        {
            recipe.remove(0);
        }
    });
    let refused = format!("action 0: the trace starts at {second}, not at init");
    assert_eq!(replay(&cut), Err(refused));
    let short = edited(json, |trace| {
        trace["states"].as_array_mut().unwrap().pop();
    });
    assert_eq!(replay(&short), Err("fixture length".into()));
    for steps in [Some((-1).into()), Some(0.into()), Some(Value::Null), None] {
        let empty = edited(json, |trace| {
            trace["states"].as_array_mut().unwrap().clear();
            let meta = trace["#meta"][family].as_object_mut().unwrap();
            match steps.clone() {
                Some(steps) => meta.insert("steps".into(), steps),
                None => meta.remove("steps"),
            };
        });
        assert_eq!(replay(&empty), Err("fixture length".into()), "{steps:?}");
    }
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
