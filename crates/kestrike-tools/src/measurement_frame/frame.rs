//! This module checks the frame record and each of its terms.

use super::comparison::check_comparison;
use super::patterns::SNAKE;
use super::records::{RecordKind, canonical, evidence_problem, fixed, repository_path, retired};
use super::repository::Sources;
use super::sources::source_problem;
use super::values::{VALUES, digest, malformed, text};
use super::vocabulary::{
    ARRIVAL_KEYS, CLASSES, COLD, CONTROLS, ENVELOPE_KEYS, EVIDENCE, FAMILY, FIELD_KEYS, FIXED,
    FLOOR_EXAMPLE, FLOORS, FRAME_KEYS, HEADER, IDENTITY, PARENTS, PROPERTIES, READERS, RETAINED,
    RETIRED, RULES, STAGES, TIMING, UNITS, WARM, string,
};
use crate::hit_gate::{QUANTILES, Refusal, integer};
use crate::json::{self, Integer, Object, Value};
use crate::python::{equal, repr, str_of};
use crate::text::{Text, text};

/// `TERM_KEYS` lists the keys of a stage and of a calibration term in ascending order.
pub const TERM_KEYS: [&str; 4] = ["estimand", "evidence", "sources", "unit"];

const UNITS_WRITTEN: &str = "['attempts', 'bytes', 'bytes/s', 'cpu-s', 'entries', 'gauge', 'lsn', \
                             'ops/s', 'passes', 'ratio', 'requests', 's', 'suffixes', 'units', 'us']";

const PARENTS_WRITTEN: &str = "{'specification': '#91', 'ticket': '#92', 'contract': '#120', \
                               'comparison': '#139'}";

const EVIDENCE_WRITTEN: &str = "('model', 'simulation', 'hardware', 'store')";

const CLASSES_WRITTEN: &str = "{'warm-takeover': 'treatment', 'same-host-restart': 'reported \
                               apart', 'volume-loss-control': 'control'}";

const ENVELOPE_KEYS_WRITTEN: &str = "('n_max', 'e_max', 'volume_size_bytes', 'iops', \
                                     'host_sharing', 'platform_row', 'cpu_family', \
                                     'workload_sha256')";

const HEADER_WRITTEN: &str = "{'rate': ['hardware', 'simulation'], 'locality': ['hardware', \
    'simulation'], 'ticks_per_second': ['simulation'], 'b_pages': ['model', 'hardware', \
    'simulation'], 'k_slots': ['model', 'hardware', 'simulation'], 's_units_per_slot': ['model', \
    'hardware', 'simulation'], 'n_max': ['hardware', 'simulation'], 'e_max': ['hardware', \
    'simulation'], 'device_model': ['hardware'], 'cpu_family': ['hardware'], 'objects_measured': \
    ['hardware', 'simulation'], 'always_miss_saturates': ['hardware', 'simulation'], \
    'volume_size_bytes': ['hardware'], 'iops': ['hardware'], 'host_sharing': ['hardware'], \
    'platform_row': ['hardware'], 'workload_sha256': ['hardware', 'simulation'], 'c_page': \
    ['store']}";

const READERS_WRITTEN: &str = "('hit_latency', 'request_tail')";

const STAGES_WRITTEN: &str = "('detection', 'fresh_host_attachment', 'authority', 'coverage', \
                              'read_decode_install', 'first_correct_recovered_hit', \
                              'full_load_readiness')";

const FLOORS_WRITTEN: &str = "{'quantile': 10, 'edge': 1}";

const FLOOR_EXAMPLE_WRITTEN: &str = "{'requests': 4000, 'kinds': {'p50': 'quantile', 'p90': \
                                     'quantile', 'p99': 'quantile', 'p999': 'edge'}}";

const CONTROLS_WRITTEN: &str = "{'aa': 'null', 'always-miss': 'retention-fails', \
                                'leaked-capacity': 'plateau-fails', 'foreground-hog': \
                                'hit-gate-fails', 'advertised-rate': 'uncredited', \
                                'calibration-drift': 'stable'}";

const IDENTITY_WRITTEN: &str = "('campaign', 'commit', 'patch_sha256', 'cpu_family', 'class', \
                                'field', 'stratum', 'evidence', 'host', 'samples_sha256', 'n_max')";

const RETIRED_WRITTEN: &str = "{'names': ['c7', 'mq-3', 'tau'], 'prefixes': ['bind', 'currency']}";

const PROPERTIES_WRITTEN: &str = "['P-N-341', 'P-N-343', 'P-N-344']";

const JUDGE: &str = "scripts/hit-gate.py";

/// The envelope pins `e_max` to 2²⁸ extent rows.
const E_MAX: u64 = 1 << 28;

fn need(condition: bool, message: impl FnOnce() -> Text) -> Result<(), Refusal> {
    if condition {
        Ok(())
    } else {
        Err(malformed(&message()))
    }
}

fn said(message: &str) -> impl FnOnce() -> Text + '_ {
    move || Text::from(message)
}

fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&Value::Null)
}

fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn in_order<'a>(object: &Object, keys: impl ExactSizeIterator<Item = &'a str>) -> bool {
    object.len() == keys.len() && object.iter().zip(keys).all(|((key, _), name)| *key == name)
}

fn strings(texts: &[&str]) -> Value {
    Value::Array(texts.iter().map(|text| string(text)).collect())
}

fn listed(texts: impl IntoIterator<Item = Text>) -> String {
    repr(&Value::Array(
        texts.into_iter().map(Value::String).collect(),
    ))
}

/// `check_term` requires `term` to hold every key of [`TERM_KEYS`] and only keys of `keys`. It then
/// checks the unit, estimand, and evidence kinds, refuses a timing unit paired with simulation
/// evidence, requires one source for each kind and checks each source in document order with
/// [`source_problem`].
///
/// The check of a source can start Git, the lister's build, the lister and the Python command of
/// `sources`, on the conditions [`resolve`](super::resolve) states. The root of `sources` must be
/// an absolute, resolved path, as [`repository_path`] requires, and `term` must satisfy the JSON
/// reader's nesting limit of [`json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `check_term` returns a [`malformed`] refusal for the first failed check and propagates a fault
/// from [`source_problem`].
pub fn check_term(
    sources: &mut Sources,
    name: &Text,
    term: &Value,
    keys: &[&str],
) -> Result<(), Refusal> {
    checked_term(sources, name, term, keys).map(|_| ())
}

fn checked_term<'a>(
    sources: &mut Sources,
    name: &Text,
    term: &'a Value,
    keys: &[&str],
) -> Result<&'a Object, Refusal> {
    let members = object(term).filter(|members| {
        members
            .iter()
            .all(|(key, _)| keys.iter().any(|known| key == known))
            && TERM_KEYS.iter().all(|key| members.get(key).is_some())
    });
    let Some(members) = members else {
        return Err(malformed(&text!(
            name,
            " has other keys than ",
            listed(sorted(keys).into_iter().map(Text::from)),
            " or lacks one"
        )));
    };
    let unit = at(members, "unit");
    let known = match unit {
        Value::String(unit) => UNITS.iter().any(|known| unit == known).then_some(unit),
        _ => None,
    };
    let Some(unit) = known.filter(|_| text(at(members, "estimand"))) else {
        return Err(malformed(&text!(
            name,
            " unit ",
            repr(unit),
            " is not one of ",
            UNITS_WRITTEN,
            " or its estimand is empty"
        )));
    };
    let evidence = kinds(at(members, "evidence"));
    let Some(evidence) = evidence else {
        return Err(malformed(&text!(
            name,
            " evidence kinds are empty, repeated or undeclared"
        )));
    };
    let simulated = evidence.iter().any(|kind| **kind == "simulation");
    need(
        !(TIMING.iter().any(|timing| unit == timing) && simulated),
        || {
            text!(
                name,
                " is a timing in ",
                unit,
                ", yet admits simulation evidence, which never supplies one"
            )
        },
    )?;
    let named = object(at(members, "sources")).filter(|named| {
        named.len() == evidence.len() && evidence.iter().all(|kind| named.get_text(kind).is_some())
    });
    let Some(named) = named else {
        return Err(malformed(&text!(
            name,
            " does not name one source per evidence kind"
        )));
    };
    for (kind, source) in named.iter() {
        if let Some(problem) = source_problem(sources, source)? {
            return Err(malformed(&text!(name, " ", kind, " source: ", problem)));
        }
    }
    Ok(members)
}

fn sorted<'a>(keys: &[&'a str]) -> Vec<&'a str> {
    let mut sorted = keys.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    sorted
}

/// `kinds` returns the evidence kinds of a nonempty list of distinct texts drawn from [`EVIDENCE`].
fn kinds(evidence: &Value) -> Option<Vec<&Text>> {
    let Value::Array(members) = evidence else {
        return None;
    };
    let mut kinds: Vec<&Text> = Vec::with_capacity(members.len().min(EVIDENCE.len()));
    for member in members {
        let Value::String(kind) = member else {
            return None;
        };
        if !EVIDENCE.iter().any(|known| kind == known) || kinds.contains(&kind) {
            return None;
        }
        kinds.push(kind);
    }
    (!kinds.is_empty()).then_some(kinds)
}

/// `check_frame` checks the frame's conditions in order, [`check_term`] over each field, stage and
/// calibration term, and [`check_comparison`] over the fields with the stages laid over them, a
/// stage of a field's name at the field's place. It returns the open items: one for each null of
/// the envelope in its order, then one for the population.
///
/// The caller must supply a `qualification` that passed the hit gate's check. The frame pins its
/// digest and compares its `recovery` counts. `check_frame` reads the population manifest the frame
/// names and can start the children of [`check_term`], whose precondition on the root of `sources`
/// it shares. `document` and `qualification` must satisfy the JSON reader's nesting limit of
/// [`json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `check_frame` returns a [`malformed`] refusal for the first failed check, and a fault where
/// `qualification` holds no object under `recovery`. It propagates the faults of [`check_term`],
/// [`check_comparison`], [`evidence_problem`] and [`fixed`].
pub fn check_frame(
    sources: &mut Sources,
    document: &Value,
    qualification: &Value,
) -> Result<Vec<Text>, Refusal> {
    let frame = object(document).filter(|frame| {
        keys_are(frame, &FRAME_KEYS)
            && equal(at(frame, "record"), &string("frame"))
            && integer(at(frame, "version"), Some(&Integer::from(1_u64)), None)
    });
    let Some(frame) = frame else {
        return Err(malformed(&Text::from("frame keys, record name or version")));
    };
    need(parented(at(frame, "parent")), || {
        text!(
            "the parent does not pin ",
            PARENTS_WRITTEN,
            " by their body SHA-256 under a stated digest rule"
        )
    })?;
    let evidence = object(at(frame, "evidence")).is_some_and(|evidence| {
        keys_are(evidence, &EVIDENCE) && evidence.iter().all(|(_, meaning)| text(meaning))
    });
    need(evidence, || {
        text!("the evidence kinds are not ", EVIDENCE_WRITTEN)
    })?;
    need(classed(at(frame, "classes")), || {
        text!(
            "the classes are not ",
            CLASSES_WRITTEN,
            ", of which only ",
            COLD,
            " is cold"
        )
    })?;
    let envelope = object(at(frame, "envelope"))
        .filter(|envelope| in_order(envelope, ENVELOPE_KEYS.iter().copied()));
    let Some(envelope) = envelope else {
        return Err(malformed(&text!(
            "the envelope keys are not ",
            ENVELOPE_KEYS_WRITTEN
        )));
    };
    let e_max = at(envelope, "e_max");
    need(
        integer(e_max, None, None) && equal(e_max, &Value::Integer(Integer::from(E_MAX))),
        || text!("e_max ", repr(e_max), " is not 2^28 extent rows"),
    )?;
    let recovery = object(qualification)
        .and_then(|qualification| qualification.get("recovery"))
        .and_then(object)
        .ok_or_else(|| {
            Refusal::fault(Text::from(
                "the qualification holds no object under recovery",
            ))
        })?;
    let (n_max, e_max_of) = (at(recovery, "n_max"), at(recovery, "e_max"));
    need(
        equal(
            &Value::Array(vec![at(envelope, "n_max").clone(), e_max.clone()]),
            &Value::Array(vec![n_max.clone(), e_max_of.clone()]),
        ),
        || {
            text!(
                "the envelope's n_max and e_max differ from the qualification's ",
                str_of(n_max),
                " and ",
                str_of(e_max_of)
            )
        },
    )?;
    let mut bad = Vec::new();
    for (key, value) in envelope.iter() {
        if matches!(value, Value::Null) {
            continue;
        }
        let test = key
            .to_str()
            .and_then(|key| VALUES.get(key))
            .ok_or_else(|| Refusal::fault(text!("no value test holds the key ", key.repr())))?;
        if !test(value) {
            bad.push(key.clone());
        }
    }
    need(bad.is_empty(), || {
        text!(
            "envelope values ",
            listed(bad.iter().cloned()),
            " are off their types"
        )
    })?;
    need(equal(at(frame, "header"), &HEADER), || {
        text!("the header is not ", HEADER_WRITTEN)
    })?;
    let manifest =
        object(at(frame, "population")).and_then(|population| population.get("manifest"));
    let Some(manifest) = manifest else {
        return Err(malformed(&Text::from(
            "the population is no object with a manifest",
        )));
    };
    let workload = at(envelope, "workload_sha256");
    match manifest {
        Value::Null => need(
            matches!(workload, Value::Null),
            said(
                "the envelope declares a workload_sha256 without a population manifest that holds it",
            ),
        )?,
        _ => check_population(sources, manifest, workload)?,
    }
    need(
        arrived(at(frame, "arrival")),
        said("the arrival section is off its keys, terminal outcomes or censoring rule"),
    )?;
    let fields = check_terms(sources, frame)?;
    check_tables(frame, fields)?;
    let mut expected = Object::new();
    expected.insert("judge", string(JUDGE));
    expected.insert("qualification_sha256", string(&canonical(qualification)));
    let expected = Value::Object(expected);
    need(equal(at(frame, "hit_gate"), &expected), || {
        text!("the frame pins another hit gate than ", repr(&expected))
    })?;
    let found = fixed(RecordKind::Frame, document)?;
    let pinned = FIXED[RecordKind::Frame as usize].1;
    need(found == pinned, || {
        text!(
            "the frame changes content this script fixes: it hashes to ",
            found,
            ", not ",
            pinned
        )
    })?;
    let mut items: Vec<Text> = envelope
        .iter()
        .filter(|(_, value)| matches!(value, Value::Null))
        .map(|(key, _)| text!("the envelope declares no ", key))
        .collect();
    items.push(Text::from(if matches!(manifest, Value::Null) {
        "the frame names no frozen population manifest"
    } else {
        "no check here validates the population manifest's contents against its manifest fields"
    }));
    Ok(items)
}

fn parented(parent: &Value) -> bool {
    let Some(parent) = object(parent) else {
        return false;
    };
    parent.len() == PARENTS.len() + 1
        && text(at(parent, "digest"))
        && PARENTS.iter().all(|(key, issue)| {
            object(at(parent, key)).is_some_and(|pin| {
                equal(at(pin, "issue"), &string(issue))
                    && digest(at(pin, "body_sha256"))
                    && keys_are(pin, &["issue", "body_sha256"])
            })
        })
}

fn classed(classes: &Value) -> bool {
    let Some(classes) = object(classes) else {
        return false;
    };
    in_order(classes, CLASSES.iter().map(|(name, _)| *name))
        && classes
            .iter()
            .zip(CLASSES)
            .all(|((name, class), (_, role))| class_of(class, *name == COLD, role))
}

fn class_of(class: &Value, cold: bool, role: &str) -> bool {
    object(class).is_some_and(|class| {
        keys_are(class, &["cold", "meaning", "role"])
            && matches!(at(class, "cold"), Value::Bool(found) if *found == cold)
            && equal(at(class, "role"), &string(role))
            && text(at(class, "meaning"))
    })
}

fn check_population(sources: &Sources, manifest: &Value, workload: &Value) -> Result<(), Refusal> {
    let named = object(manifest)
        .filter(|manifest| keys_are(manifest, &["path", "sha256"]))
        .and_then(|manifest| match manifest.get("path") {
            Some(Value::String(path)) if !path.is_empty() => Some((manifest, path)),
            _ => None,
        });
    let Some((manifest, path)) = named else {
        return Err(malformed(&Text::from(
            "the population manifest names no file by a path string",
        )));
    };
    let problem = match repository_path(sources.root(), path) {
        Err(problem) => Some(problem),
        Ok(target) => {
            let mut reference = manifest.clone();
            reference.insert("path", Value::String(Text::from_os(target.as_os_str())));
            evidence_problem(
                &Value::Object(reference),
                &Text::from("population manifest"),
            )?
            .err()
        }
    };
    if let Some(problem) = problem {
        return Err(malformed(&text!(
            "the population manifest does not resolve: ",
            problem
        )));
    }
    need(
        equal(workload, at(manifest, "sha256")),
        said("the population manifest's digest is not the envelope's workload_sha256"),
    )
}

fn arrived(arrival: &Value) -> bool {
    let censoring = object(&RULES).map_or(&Value::Null, |rules| at(rules, "censoring"));
    object(arrival).is_some_and(|arrival| {
        keys_are(arrival, &ARRIVAL_KEYS)
            && equal(
                at(arrival, "terminal"),
                &strings(&["timeout", "refused", "error"]),
            )
            && equal(at(arrival, "censoring"), censoring)
            && arrival
                .iter()
                .all(|(key, value)| *key == "terminal" || *key == "censoring" || text(value))
    })
}

fn check_terms<'a>(sources: &mut Sources, frame: &'a Object) -> Result<&'a Object, Refusal> {
    let Some(fields) = object(at(frame, "fields")) else {
        return Err(malformed(&Text::from("the fields are no object")));
    };
    let mut missing: Vec<&str> = WARM
        .iter()
        .chain(FAMILY.iter())
        .copied()
        .filter(|name| fields.get(name).is_none())
        .collect();
    missing = sorted(&missing);
    need(missing.is_empty(), || {
        text!(
            "fields lack ",
            listed(missing.iter().map(|name| Text::from(*name)))
        )
    })?;
    for (name, field) in fields.iter() {
        need(SNAKE.fullmatch(name), || {
            text!("field name ", name.repr(), " is not lower snake case")
        })?;
        let field = checked_term(sources, name, field, &FIELD_KEYS)?;
        let direction = at(field, "direction");
        need(
            equal(direction, &string("lower")) || equal(direction, &string("higher")),
            || text!(name, " direction is not lower or higher"),
        )?;
        let reader = READERS.iter().any(|reader| name == reader);
        let read = equal(
            &Value::Bool(field.get("samples").is_some()),
            &Value::Bool(reader),
        ) && (!reader
            || (equal(at(field, "samples"), &string("hit-gate"))
                && equal(at(field, "unit"), &string("us"))
                && equal(at(field, "evidence"), &strings(&["hardware"]))));
        need(read, || {
            text!(
                name,
                " names a samples reader other than the hit gate's for ",
                READERS_WRITTEN,
                " on hardware in us"
            )
        })?;
    }
    let levels = object(at(fields, RETAINED)).map_or(&Value::Null, |field| at(field, "levels"));
    need(equal(levels, &levels_of()), || {
        text!(RETAINED, " levels are not [50, 90, 99]")
    })?;
    let stages =
        object(at(frame, "stages")).filter(|stages| in_order(stages, STAGES.iter().copied()));
    let Some(stages) = stages else {
        return Err(malformed(&text!("the stages are not ", STAGES_WRITTEN)));
    };
    for (name, stage) in stages.iter() {
        let stage = checked_term(sources, name, stage, &TERM_KEYS)?;
        need(equal(at(stage, "unit"), &string("s")), || {
            text!("stage ", name, " is not in seconds")
        })?;
    }
    let calibration =
        object(at(frame, "calibration")).filter(|calibration| !calibration.is_empty());
    let Some(calibration) = calibration else {
        return Err(malformed(&Text::from(
            "the calibration declares no C2 terms",
        )));
    };
    for (name, term) in calibration.iter() {
        need(SNAKE.fullmatch(name), || {
            text!("calibration term ", name.repr(), " is not lower snake case")
        })?;
        let term = checked_term(sources, name, term, &TERM_KEYS)?;
        need(equal(at(term, "evidence"), &strings(&["hardware"])), || {
            text!(
                "calibration term ",
                name,
                " is measured on other evidence than hardware"
            )
        })?;
    }
    let mut terms = fields.clone();
    for (name, stage) in stages.iter() {
        terms.insert(name.clone(), stage.clone());
    }
    check_comparison(at(frame, "comparison"), &terms)?;
    Ok(fields)
}

fn levels_of() -> Value {
    Value::Array(
        [50_u64, 90, 99]
            .into_iter()
            .map(|level| Value::Integer(Integer::from(level)))
            .collect(),
    )
}

fn quantiles() -> Value {
    let mut quantiles = Object::new();
    for (name, (numerator, denominator)) in QUANTILES {
        quantiles.insert(name, string(&format!("{numerator}/{denominator}")));
    }
    Value::Object(quantiles)
}

fn controlled(controls: &Value) -> bool {
    let rows: Option<Vec<(&Text, &Object)>> = object(controls)
        .filter(|controls| controls.len() == CONTROLS.len())
        .and_then(|controls| {
            controls
                .iter()
                .map(|(name, control)| object(control).map(|control| (name, control)))
                .collect()
        });
    let Some(rows) = rows else {
        return false;
    };
    let mut found = Object::new();
    for (name, control) in &rows {
        found.insert((*name).clone(), at(control, "expected").clone());
    }
    let mut expected = Object::new();
    for (name, outcome) in CONTROLS {
        expected.insert(name, string(outcome));
    }
    equal(&Value::Object(found), &Value::Object(expected))
        && rows.iter().all(|(_, control)| text(at(control, "meaning")))
}

fn check_tables(frame: &Object, fields: &Object) -> Result<(), Refusal> {
    let floors = object(at(frame, "floors")).filter(|floors| {
        keys_are(floors, &["edge", "example", "quantile", "quantiles"])
            && object(&FLOORS).is_some_and(|counts| {
                counts.iter().all(|(key, count)| {
                    let found = floors.get_text(key).unwrap_or(&Value::Null);
                    integer(found, None, None) && equal(found, count)
                })
            })
    });
    let Some(floors) = floors else {
        return Err(malformed(&text!(
            "the floors are not ",
            FLOORS_WRITTEN,
            " expected exceedances"
        )));
    };
    need(
        equal(at(floors, "quantiles"), &quantiles()),
        said("the quantiles are not p50, p90, p99 and p999 at 1/2, 9/10, 99/100 and 999/1000"),
    )?;
    need(
        json::line_sorted(at(floors, "example")) == json::line_sorted(&FLOOR_EXAMPLE),
        || text!("the floor example is not ", FLOOR_EXAMPLE_WRITTEN),
    )?;
    need(controlled(at(frame, "controls")), || {
        text!("the controls are not ", CONTROLS_WRITTEN)
    })?;
    let discipline = object(at(frame, "discipline")).is_some_and(|discipline| {
        equal(at(discipline, "identity"), &strings(&IDENTITY))
            && discipline
                .iter()
                .all(|(key, value)| *key == "identity" || text(value))
    });
    need(discipline, || {
        text!("the run identity is not ", IDENTITY_WRITTEN)
    })?;
    need(equal(at(frame, "retired"), &RETIRED), || {
        text!("the retired axes are not ", RETIRED_WRITTEN)
    })?;
    let mut hits = Vec::new();
    for (name, _) in fields.iter() {
        let name_of = name
            .to_str()
            .ok_or_else(|| Refusal::fault(text!("the field name ", name.repr(), " is no UTF-8")))?;
        if retired(name_of) {
            hits.push(name.clone());
        }
    }
    need(hits.is_empty(), || {
        text!("retired axes ", listed(hits.iter().cloned()))
    })?;
    let properties =
        object(at(frame, "properties")).is_some_and(|properties| keys_are(properties, &PROPERTIES));
    need(properties, || {
        text!("the property map is not ", PROPERTIES_WRITTEN)
    })
}

#[cfg(test)]
#[path = "frame_tests.rs"]
mod tests;
