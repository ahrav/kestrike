//! What Quint replays share, each part taken by the replays that need it: the loader for the ITF
//! traces that `quint run --mbt` writes, and the check of the model's `step` declaration.
//! [`fixtures!`] builds a replay's table of embedded traces, [`plain`] reads each number of a trace
//! as one integer type, [`opened`] checks a trace's model digest and length ahead of its first
//! state, and [`step_line`] holds a model's text to the choices that its replay drives. Each replay
//! interprets its own model's steps.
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

/// The lines of `model` outside comments, without the empty ones and without blanks at their ends.
fn live_lines(model: &str) -> Vec<String> {
    let mut parts = model.split("/*");
    let mut live = parts.next().unwrap_or_default().to_owned();
    live.extend(parts.filter_map(|part| Some(part.split_once("*/")?.1)));
    (live.lines())
        .filter_map(|line| Some(line.split("//").next()?.trim_end().to_owned()))
        .filter(|line| !line.is_empty())
        .collect()
}

const OTHER_CHOICES: &str = "the model's step chooses among other actions than the replay drives";

/// `step_line` requires `step`, the declaration of the model's `step` whose choices a replay
/// drives, to stand in `model` as consecutive whole lines outside comments, with another action or
/// the end of the module behind it, and to be the one `action step` there.
///
/// The count of `action step` ignores whitespace and includes comments. An action whose name goes on
/// behind `step`, as `stepWaits` does, is another action and does not count.
///
/// # Errors
///
/// `step_line` returns `Err` for every other `model`.
pub(crate) fn step_line(model: &str, step: &str) -> Result<(), &'static str> {
    let lines = live_lines(model);
    let step: Vec<&str> = step.lines().collect();
    let at = lines.windows(step.len()).position(|run| *run == *step);
    let behind = at.and_then(|at| lines.get(at + step.len()));
    let ends = behind.is_some_and(|line| line == "}" || line.starts_with("  action "));
    let dense: String = model.split_whitespace().collect();
    let goes_on = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let named = (dense.match_indices("actionstep"))
        .filter(|(at, name)| !dense[at + name.len()..].starts_with(goes_on));
    if ends && named.count() == 1 {
        Ok(())
    } else {
        Err(OTHER_CHOICES)
    }
}

/// `wrapped_choice` requires `choice`, the lines that an action named by the model's `step` chooses
/// among or calls, to stand in `model` once as consecutive whole lines outside comments.
///
/// # Errors
///
/// `wrapped_choice` returns `Err` for every other `model`.
pub(crate) fn wrapped_choice(model: &str, choice: &str) -> Result<(), &'static str> {
    let choice: Vec<&str> = choice.lines().collect();
    let lines = live_lines(model);
    let found = lines.windows(choice.len()).filter(|run| **run == *choice);
    if found.count() == 1 {
        Ok(())
    } else {
        Err(OTHER_CHOICES)
    }
}

/// `refuses_a_changed_wrapper` is the control of a replay's [`wrapped_choice`]. For each of
/// `choices` it asserts that `wrapped_choice` refuses the text of `model` that keeps its lines in
/// line comments or in a block comment alone, and the text that holds them twice.
pub(crate) fn refuses_a_changed_wrapper(model: &[u8], choices: &[&str]) {
    let model = std::str::from_utf8(model).unwrap();
    for choice in choices {
        assert_eq!(wrapped_choice(model, choice), Ok(()), "premise: {choice}");
        let lines: Vec<String> = choice.lines().map(|line| format!("//{line}\n")).collect();
        let block = format!("/*\n{choice}\n*/\n    init\n");
        let twice = format!("{choice}\n{choice}");
        for changed in [lines.concat() + "    init\n", block, twice] {
            let text = model.replacen(choice, &changed, 1);
            assert_eq!(
                wrapped_choice(&text, choice),
                Err(OTHER_CHOICES),
                "{changed}"
            );
        }
    }
}

/// `refuses_a_grown_step` is the control of a replay's [`step_line`]. It asserts that `step_line`
/// refuses each text of `model` whose `step` holds one more choice, the model's own `init` ahead of
/// its first or behind its last, whatever blanks or comment part the declaration's two words, by
/// itself and below a copy of `step` in line comments or in a block comment, the text whose `step`
/// goes on behind its last line, and the text that keeps `step` whole below another `action step`.
/// It takes the text that keeps `step` below an action whose longer name begins with `step`.
pub(crate) fn refuses_a_grown_step(model: &[u8], step: &str) {
    let model = std::str::from_utf8(model).unwrap();
    assert!(
        model.contains("\n  action init = ") && !step.contains("init"),
        "premise: the model defines `init`, which its step does not choose"
    );
    let refused = |live: &str| {
        let text = model.replacen(step, live, 1);
        assert_ne!(text, model, "premise: the text holds the declaration");
        assert_eq!(step_line(&text, step), Err(OTHER_CHOICES), "{live}");
    };
    let lines: Vec<String> = step.lines().map(|line| format!("//{line}\n")).collect();
    let copies = [String::new(), lines.concat(), format!("/*\n{step}\n*/\n")];
    let (ahead, choices) = step.split_once("any {").expect("premise: `step` chooses");
    let mut depth = 1;
    let closes = |c: char| {
        depth += i32::from(c == '{') - i32::from(c == '}');
        depth == 0
    };
    let end = choices.find(closes).expect("premise: the choice ends");
    let (choices, behind) = choices.split_at(end);
    let ends_in_comma = choices.trim_end().ends_with(',');
    let last = if ends_in_comma { "init" } else { ", init" };
    for grown in [
        format!("{ahead}any {{init, {choices}{behind}"),
        format!("{ahead}any {{{choices}{last}{behind}"),
    ] {
        for between in [" ", "  ", "\t", "\n  ", " /**/ "] {
            let live = grown.replacen("action step", &format!("action{between}step"), 1);
            for copy in &copies {
                refused(&format!("{copy}{live}"));
            }
        }
    }
    refused(&format!("{step}\n    .then(init)"));
    refused(&format!("  action step = init\n{step}"));
    let longer = format!("  action stepped = init\n{step}");
    let text = model.replacen(step, &longer, 1);
    assert_eq!(step_line(&text, step), Ok(()), "{longer}");
}

/// `refuses_a_partial_trace` is the control of a replay that opens its trace through [`opened`] with
/// `i64`s and refuses a first state other than `init`. `json` is a committed trace of the family
/// `family` with no recipe to compare, whose states hold the model's record under the name `state`.
/// It asserts that `replay` refuses the trace cut ahead of its first state at state 0, where the
/// recorded steps are lowered to match, and refuses for the length alone the same cut beside the
/// steps as recorded, a trace short of its last state, and steps of -1, of 0, of null and of no
/// member, each with every state kept, with the first alone and with none. The first state alone
/// fits steps of 0: `replay` returns `init` and no other action of it.
pub(crate) fn refuses_a_partial_trace(
    json: &str,
    (family, state): (&str, &str),
    replay: impl Fn(&str) -> Result<Vec<(String, String)>, String>,
) {
    let replayed = |edit: &dyn Fn(&mut Vec<Value>, &mut Value)| {
        replay(&edited(json, |trace| {
            let mut states = trace["states"].take();
            edit(states.as_array_mut().unwrap(), &mut trace["#meta"][family]);
            trace["states"] = states;
        }))
    };
    let length = || Err("fixture length".to_owned());
    let trace = parsed(json).unwrap();
    let second = trace["states"][1][state]["ev"]["act"].as_str().unwrap();
    assert_eq!(
        replayed(&|states, meta| {
            states.remove(0);
            meta["steps"] = (states.len() - 1).into();
        }),
        Err(format!(
            "action 0: the trace starts at {second}, not at init"
        ))
    );
    assert_eq!(replayed(&|states, _| drop(states.remove(0))), length());
    assert_eq!(replayed(&|states, _| drop(states.pop())), length());
    for steps in [Some((-1).into()), Some(0.into()), Some(Value::Null), None] {
        for kept in [usize::MAX, 1, 0] {
            let expected = match kept == 1 && steps == Some(0.into()) {
                true => Ok(vec![("init".to_owned(), String::new())]),
                false => length(),
            };
            assert_eq!(
                replayed(&|states, meta| {
                    states.truncate(kept);
                    let meta = meta.as_object_mut().unwrap();
                    match steps.clone() {
                        Some(steps) => meta.insert("steps".into(), steps),
                        None => meta.remove("steps"),
                    };
                }),
                expected,
                "steps {steps:?}, states kept: {kept}"
            );
        }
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
