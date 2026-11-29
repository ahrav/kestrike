//! [`check`] refuses a malformed `qualification` at its first failing condition and otherwise returns
//! its open items. [`undeclared`] and [`declared_cells`] require a `qualification` that passed
//! [`check`].

use super::cell::{member, section};
use super::statistics::{fault, shown};
use super::{
    GATED, MAX_CELL_SAMPLES, MAX_REQUESTS, MAX_RUNS, NOMINAL, OPT_LEVEL, ObligationIds, PHASES,
    PROTOCOL_COUNTS, PROTOCOL_KEYS, QUALIFICATION_KEYS, RUN_FIELDS, Refusal, SERVE_MARGIN_S,
    integer, positive,
};
use crate::gameday::exact;
use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Value};
use crate::python::{self, DigitsError, int_digits, is_later_digit, isdigit, repr, repr_float};
use crate::text::{Piece, Text, text};

const PREFIX: &str = "malformed qualification: ";

const SECTIONS: [&str; 7] = [
    "workloads",
    "phases",
    "protocol",
    "pacing",
    "recovery",
    "preservation",
    "interface",
];

const WORKLOAD_KEYS: [&str; 6] = [
    "records",
    "weights",
    "large_object",
    "p90_ms",
    "p99_ms",
    "blocked",
];

const INTERFACE_KEYS: [&str; 7] = [
    "roles",
    "readiness",
    "repeats",
    "run_identity",
    "restoration",
    "class",
    "witness",
];

const SERVE: &str = "KESTRIKE_SERVE_SECONDS";

static NULL: Value = Value::Null;

struct Role<'d> {
    name: &'d Text,
    cases: Vec<&'d Object>,
}

fn id(case: &Object) -> &Value {
    case.get("id")
        .expect("a Role holds only cases that hold an id")
}

fn refuse(message: impl Piece) -> Refusal {
    Refusal::refused(text!(PREFIX, message))
}

fn need(holds: bool, message: impl Piece) -> Result<(), Refusal> {
    if holds { Ok(()) } else { Err(refuse(message)) }
}

fn keys_are(object: &Object, keys: &[&str]) -> bool {
    object.len() == keys.len() && keys.iter().all(|key| object.get(key).is_some())
}

fn keys_within(object: &Object, keys: &[&str]) -> bool {
    object
        .iter()
        .all(|(key, _)| keys.iter().any(|allowed| *key == *allowed))
}

fn filled_text(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::String(text)) if !text.is_empty())
}

/// Python's `left <= right`, `None` where Python raises its type error.
fn at_most(left: &Value, right: &Value) -> Option<bool> {
    Some(python::less(left, right)? || python::equal(left, right))
}

fn whole(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

fn count(value: &Value) -> Option<u64> {
    match value {
        Value::Integer(integer) => Some(
            integer
                .to_string()
                .parse()
                .expect("an admitted count fits a u64"),
        ),
        _ => None,
    }
}

pub fn check(document: &Value, ids: &ObligationIds) -> Result<Vec<Text>, Refusal> {
    let Value::Object(top) = document else {
        return Err(fault(format!(
            "the manifest is no object: {}",
            shown(document)
        )));
    };
    let q = match top.get("qualification") {
        Some(Value::Object(q)) if keys_are(q, &QUALIFICATION_KEYS) => q,
        _ => return Err(refuse("keys")),
    };
    need(
        SECTIONS
            .iter()
            .all(|key| matches!(q.get(key), Some(Value::Object(_)))),
        "sections are objects",
    )?;
    let profile = profile(top, q)?;
    let roles_object = match profile.get("roles") {
        Some(Value::Object(roles)) => roles,
        Some(other) => {
            return Err(fault(format!(
                "profile.roles is no object: {}",
                shown(other)
            )));
        }
        None => return Err(fault("profile.roles is missing".to_owned())),
    };
    let roles = roles(roles_object)?;
    let cell = field(q, "cell");
    need(
        roles
            .iter()
            .flat_map(|role| &role.cases)
            .any(|case| python::same(cell, id(case))),
        "the cell is no case of the profile",
    )?;
    workloads(part(q, "workloads"))?;
    let rate = field(q, "offered_rate");
    need(
        matches!(rate, Value::Null)
            || integer(
                rate,
                Some(&Integer::from(1_u64)),
                Some(&Integer::from(1_000_000_u64)),
            ),
        "offered_rate",
    )?;
    let min_hits = field(q, "min_hits");
    need(
        integer(min_hits, Some(&Integer::from(100_000_u64)), None),
        "min_hits below 100,000",
    )?;
    need(
        match field(q, "build_environment") {
            Value::Null => true,
            Value::Object(build) => {
                build
                    .iter()
                    .all(|(_, value)| matches!(value, Value::String(_)))
                    && build.get(OPT_LEVEL).is_some_and(python::truthy)
            }
            _ => false,
        },
        text!("build_environment must pin ", OPT_LEVEL),
    )?;
    phases(part(q, "phases"))?;
    let protocol = protocol(
        part(q, "protocol"),
        count(min_hits).expect("min_hits is an integer"),
    )?;
    serving(roles_object, &roles, cell, protocol.requests, count(rate))?;
    pacing(part(q, "pacing"))?;
    let recovery = part(q, "recovery");
    recovered(recovery)?;
    let preservation = part(q, "preservation");
    preserved(preservation, ids)?;
    interface(part(q, "interface"), &roles, cell)?;
    open_items(top, profile, q)
}

fn field<'q>(object: &'q Object, key: &str) -> &'q Value {
    object.get(key).expect("the checked keys stand")
}

fn part<'q>(q: &'q Object, key: &str) -> &'q Object {
    match field(q, key) {
        Value::Object(section) => section,
        _ => unreachable!("each of SECTIONS is an object once the check tested it"),
    }
}

fn profile<'d>(top: &'d Object, q: &Object) -> Result<&'d Object, Refusal> {
    let profiles = match top.get("profiles") {
        Some(Value::Object(profiles)) => profiles,
        Some(other) => {
            return Err(fault(format!("profiles is no object: {}", shown(other))));
        }
        None => return Err(fault("profiles is missing".to_owned())),
    };
    let name = field(q, "profile");
    let found = match name {
        Value::Array(_) | Value::Object(_) => {
            return Err(fault(format!(
                "qualification.profile is no profile name: {}",
                shown(name)
            )));
        }
        Value::String(name) => profiles.get_text(name),
        _ => None,
    };
    match found {
        Some(Value::Object(profile)) => Ok(profile),
        _ => Err(refuse(text!("profile ", repr(name), " is not declared"))),
    }
}

fn roles(roles: &Object) -> Result<Vec<Role<'_>>, Refusal> {
    roles
        .iter()
        .enumerate()
        .map(|(at, (name, spec))| {
            let path = format!("profile.roles[{at}]");
            let Value::Object(spec) = spec else {
                return Err(fault(format!("{path} is no object: {}", shown(spec))));
            };
            let cases: &[Value] = match spec.get("cases") {
                Some(Value::Array(cases)) => cases,
                Some(Value::Object(cases)) if cases.is_empty() => &[],
                Some(Value::String(cases)) if cases.is_empty() => &[],
                Some(Value::Object(_) | Value::String(_)) => {
                    return Err(fault(format!("{path}.cases[0] is no object: str")));
                }
                Some(other) => {
                    return Err(fault(format!(
                        "{path}.cases holds no members: {}",
                        shown(other)
                    )));
                }
                None => return Err(fault(format!("{path}.cases is missing"))),
            };
            let cases = cases
                .iter()
                .enumerate()
                .map(|(index, case)| match case {
                    Value::Object(case) if case.get("id").is_some() => Ok(case),
                    Value::Object(_) => Err(fault(format!("{path}.cases[{index}].id is missing"))),
                    other => Err(fault(format!(
                        "{path}.cases[{index}] is no object: {}",
                        shown(other)
                    ))),
                })
                .collect::<Result<_, _>>()?;
            Ok(Role { name, cases })
        })
        .collect()
}

fn workloads(workloads: &Object) -> Result<(), Refusal> {
    need(
        workloads.get(NOMINAL).is_some(),
        text!("workloads must include ", NOMINAL),
    )?;
    for (name, workload) in workloads.iter() {
        let Value::Object(workload) = workload else {
            return Err(refuse(text!("workload ", name)));
        };
        let pair = |record: &Value| {
            matches!(record, Value::Array(pair) if pair.len() == 2
                && pair.iter().all(|value| integer(value, None, None)))
        };
        let records = match workload.get("records") {
            Some(Value::Array(records)) if !records.is_empty() && records.iter().all(pair) => {
                records
            }
            _ => return Err(refuse(text!("workload ", name, " records"))),
        };
        need(
            matches!(workload.get("weights"), Some(Value::Array(weights))
                if weights.len() == records.len()
                    && weights.iter().all(|weight| integer(weight, None, None))
                    && weights.iter().any(python::truthy)),
            text!("workload ", name, " weights"),
        )?;
        let large = match workload.get("large_object") {
            None | Some(Value::Bool(false)) => false,
            Some(Value::Bool(true)) if *name != NOMINAL => true,
            Some(_) => return Err(refuse(text!("workload ", name, " large_object"))),
        };
        let ceiling = if large { 5.0 } else { 3.0 };
        let within = |key: &str, bound: f64| {
            workload.get(key).is_some_and(|value| {
                positive(value)
                    && at_most(value, &Value::Float(bound)).expect("two numbers are ordered")
            })
        };
        need(
            within("p90_ms", 1.0),
            text!("workload ", name, " p90_ms over 1.0"),
        )?;
        need(
            within("p99_ms", ceiling),
            text!("workload ", name, " p99_ms over ", repr_float(ceiling)),
        )?;
        need(
            keys_within(workload, &WORKLOAD_KEYS)
                && matches!(workload.get("blocked"), None | Some(Value::String(_))),
            text!("workload ", name, " keys"),
        )?;
    }
    Ok(())
}

fn phases(phases: &Object) -> Result<(), Refusal> {
    let tuple = PHASES.map(|phase| format!("'{phase}'")).join(", ");
    need(
        phases.len() == PHASES.len()
            && phases
                .iter()
                .zip(PHASES)
                .all(|((name, _), phase)| *name == phase),
        format!("phases ({tuple})"),
    )?;
    for (name, phase) in phases.iter() {
        let blocked = match phase {
            Value::Object(phase) if keys_within(phase, &["blocked"]) => {
                match phase.get("blocked") {
                    None => None,
                    Some(Value::String(blocked)) => Some(blocked),
                    Some(_) => return Err(refuse(text!("phase ", name))),
                }
            }
            _ => return Err(refuse(text!("phase ", name))),
        };
        need(
            *name == "idle" || blocked.is_some_and(|blocked| !blocked.is_empty()),
            text!(
                "phase ",
                name,
                " is unblocked, but only the idle phase's activity interval, the whole run, is bound"
            ),
        )?;
    }
    Ok(())
}

struct Protocol {
    requests: Option<u64>,
}

fn protocol(protocol: &Object, min_hits: u64) -> Result<Protocol, Refusal> {
    need(keys_are(protocol, &PROTOCOL_KEYS), "protocol keys")?;
    let one = Integer::from(1_u64);
    let cap = Integer::from(MAX_CELL_SAMPLES);
    need(
        PROTOCOL_COUNTS.iter().all(|key| {
            let value = field(protocol, key);
            matches!(value, Value::Null) || integer(value, Some(&one), Some(&cap))
        }),
        "protocol counts",
    )?;
    let declared = |key: &str| count(field(protocol, key));
    let null_blocks = declared("null_blocks");
    let blocks = declared("blocks");
    let requests = declared("requests");
    need(
        [null_blocks, blocks]
            .iter()
            .all(|declared| declared.is_none_or(|count| count >= 2)),
        "protocol null_blocks and blocks are at least 2",
    )?;
    let non_hits = field(protocol, "max_non_hits");
    need(
        matches!(non_hits, Value::Null) || integer(non_hits, None, Some(&cap)),
        "protocol max_non_hits",
    )?;
    need(
        requests.is_none_or(|requests| requests <= MAX_REQUESTS),
        "protocol requests over the cell's bound",
    )?;
    if let (Some(null_blocks), Some(blocks), Some(repeats)) =
        (null_blocks, blocks, declared("repeats"))
    {
        let [null_blocks, blocks, repeats] = [null_blocks, blocks, repeats].map(u128::from);
        let requests = requests.map(u128::from);
        let runs = 4 * (null_blocks + blocks) * repeats;
        need(
            runs <= u128::from(MAX_RUNS),
            format!("a cell of {runs} runs exceeds {MAX_RUNS}"),
        )?;
        need(
            requests.is_none_or(|requests| runs * requests <= u128::from(MAX_CELL_SAMPLES)),
            format!("a cell's samples exceed {MAX_CELL_SAMPLES}"),
        )?;
        need(
            requests.is_none_or(|requests| 2 * blocks * repeats * requests >= u128::from(min_hits)),
            "the candidate blocks cannot reach min_hits",
        )?;
        need(
            match (requests, declared("position_hits")) {
                (Some(requests), Some(hits)) => u128::from(hits) <= repeats * requests,
                _ => true,
            },
            "a block position cannot reach position_hits",
        )?;
    }
    let coverage = field(protocol, "band_coverage");
    need(
        matches!(coverage, Value::Null)
            || (positive(coverage) && python::less(coverage, &whole(1)) == Some(true)),
        "protocol band_coverage",
    )?;
    need(
        matches!(coverage, Value::Null)
            || null_blocks.is_none_or(|null_blocks| {
                let share = exact(coverage).expect("a positive coverage is a finite number");
                let factor = u32::try_from(null_blocks + 1)
                    .expect("null_blocks is at most MAX_CELL_SAMPLES");
                &share * factor <= exact(&whole(null_blocks)).expect("an integer is exact")
            }),
        "protocol null_blocks too few for band_coverage",
    )?;
    need(
        matches!(field(protocol, "tolerance_ms"), Value::Object(tolerances)
            if keys_are(tolerances, &GATED)
                && tolerances
                    .iter()
                    .all(|(_, value)| matches!(value, Value::Null) || positive(value))),
        "protocol tolerance_ms",
    )?;
    Ok(Protocol { requests })
}

fn serving(
    roles_object: &Object,
    roles: &[Role<'_>],
    cell: &Value,
    requests: Option<u64>,
    rate: Option<u64>,
) -> Result<(), Refusal> {
    let env = match roles_object.get("owner") {
        None => None,
        Some(Value::Object(owner)) => match owner.get("env") {
            None => None,
            Some(Value::Object(env)) => Some(env),
            Some(other) => {
                return Err(fault(format!(
                    "profile.roles.owner.env is no object: {}",
                    shown(other)
                )));
            }
        },
        Some(other) => {
            return Err(fault(format!(
                "profile.roles.owner is no object: {}",
                shown(other)
            )));
        }
    };
    let seconds = match env.and_then(|env| env.get(SERVE)) {
        Some(Value::String(serve))
            if isdigit(serve.code_points()) && !serve.code_points().any(is_later_digit) =>
        {
            let digits = serve.to_str().expect("a text of digits is UTF-8");
            Some(int_digits(digits).map_err(|error| {
                let path = format!("profile.roles.owner.env.{SERVE}");
                fault(match error {
                    DigitsError::TooMany(count) => format!(
                        "{path} holds {count} digits, past the limit of {MAX_INTEGER_DIGITS}"
                    ),
                    DigitsError::NotDecimal(_) | DigitsError::Empty => {
                        format!("{path} holds a digit that is no decimal digit")
                    }
                })
            })?)
        }
        _ => None,
    };
    let margin = Integer::from(SERVE_MARGIN_S);
    let seconds = match seconds {
        Some(seconds) if seconds > margin => seconds,
        _ => {
            return Err(refuse(format!(
                "the owner role declares no {SERVE} above {SERVE_MARGIN_S}"
            )));
        }
    };
    let case = roles
        .iter()
        .flat_map(|role| &role.cases)
        .find(|case| python::equal(id(case), cell))
        .ok_or_else(|| {
            fault("no case of profile.roles has an id equal to qualification.cell".to_owned())
        })?;
    let deadline = case
        .get("deadline")
        .ok_or_else(|| fault("the deadline of the cell's case is missing".to_owned()))?;
    let ends = match Integer::sum([&seconds, &margin]) {
        Some(end) => at_most(&Value::Integer(end), deadline),
        None => match deadline {
            Value::Float(deadline) => Some(*deadline == f64::INFINITY),
            Value::Integer(_) | Value::Bool(_) => Some(false),
            _ => None,
        },
    }
    .ok_or_else(|| {
        fault(format!(
            "the deadline of the cell's case is no number: {}",
            shown(deadline)
        ))
    })?;
    need(
        ends,
        "the owner's serving window and the close tail outlast the cell's deadline",
    )?;
    need(
        match (requests, rate) {
            (Some(requests), Some(rate)) => {
                window(&seconds, rate).is_none_or(|window| u128::from(requests) <= window)
            }
            _ => true,
        },
        format!(
            "a run's requests at the offered rate leave less than {SERVE_MARGIN_S} s of the owner's serving window"
        ),
    )
}

fn window(seconds: &Integer, rate: u64) -> Option<u128> {
    seconds
        .to_string()
        .parse::<u128>()
        .ok()?
        .checked_sub(u128::from(SERVE_MARGIN_S))?
        .checked_mul(u128::from(rate))
}

fn pacing(pacing: &Object) -> Result<(), Refusal> {
    let publish = matches!(pacing.get("phase"), Some(Value::String(phase)) if *phase == "publish");
    let one = Integer::from(1_u64);
    let ladder = match pacing.get("ladder_permille") {
        Some(Value::Array(ladder)) if !ladder.is_empty() => ladder
            .iter()
            .map(|share| match share {
                Value::Integer(value) if integer(share, Some(&one), None) => Some(value),
                _ => None,
            })
            .collect::<Option<Vec<_>>>(),
        _ => None,
    };
    need(
        publish
            && ladder.is_some_and(|ladder| {
                ladder.windows(2).all(|pair| pair[1] < pair[0])
                    && *ladder[0] <= Integer::from(100_u64)
            }),
        "pacing ladder",
    )
}

fn recovered(recovery: &Object) -> Result<(), Refusal> {
    let get = |key: &str| recovery.get(key).unwrap_or(&NULL);
    let (first, target) = (get("first_hit_s"), get("target_s"));
    let bounded = |value: &Value, bound: &Value| {
        positive(value) && at_most(value, bound).expect("two numbers are ordered")
    };
    need(
        python::equal(get("e_max"), &whole(1 << 28))
            && bounded(first, &whole(15))
            && bounded(target, first),
        "recovery bounds",
    )?;
    let n_max = get("n_max");
    need(
        matches!(n_max, Value::Null) || integer(n_max, Some(&Integer::from(1_u64)), None),
        "recovery n_max",
    )?;
    need(
        matches!(get("loss_causes"), Value::Array(causes)
            if causes.iter().all(|cause| filled_text(Some(cause)))),
        "recovery loss_causes",
    )?;
    need(
        filled_text(recovery.get("blocked")),
        "recovery is unblocked, but no case prints a receipt-bound recovery record",
    )
}

fn preserved(preservation: &Object, ids: &ObligationIds) -> Result<(), Refusal> {
    let obligation = preservation.get("obligation").unwrap_or(&NULL);
    let listed = match obligation {
        Value::Array(_) | Value::Object(_) => false,
        scalar => ids.contains(scalar)?,
    };
    need(listed, "preservation names no catalog obligation")?;
    need(
        matches!(preservation.get("qualified"), Some(Value::Bool(_)))
            && filled_text(preservation.get("handoff")),
        "preservation",
    )
}

fn interface(interface: &Object, roles: &[Role<'_>], cell: &Value) -> Result<(), Refusal> {
    need(
        keys_are(interface, &INTERFACE_KEYS)
            && INTERFACE_KEYS[1..]
                .iter()
                .all(|key| filled_text(interface.get(key))),
        "interface keys",
    )?;
    let mut declared = Object::new();
    for role in roles {
        let ids = role.cases.iter().map(|case| id(case).clone()).collect();
        declared.insert(role.name.clone(), Value::Array(ids));
    }
    need(
        python::equal(field(interface, "roles"), &Value::Object(declared)),
        "interface roles differ from the profile's roles and cases",
    )?;
    let text_of = |key: &str| match field(interface, key) {
        Value::String(text) => text,
        _ => unreachable!("each interface key but roles holds a text once the check tested it"),
    };
    let identity = text_of("run_identity");
    need(
        RUN_FIELDS
            .iter()
            .all(|name| identity.contains(&Text::from(format!("{{{name}}}")))),
        "run_identity fields",
    )?;
    need(
        witnessed(roles, cell, text_of("witness"))?,
        "the cell declares no interface witness",
    )
}

fn witnessed(roles: &[Role<'_>], cell: &Value, witness: &Text) -> Result<bool, Refusal> {
    for (at, role) in roles.iter().enumerate() {
        for (index, case) in role.cases.iter().enumerate() {
            if !python::equal(id(case), cell) {
                continue;
            }
            let path = format!("profile.roles[{at}].cases[{index}].witnesses");
            let witnesses = match case.get("witnesses") {
                Some(Value::Array(witnesses)) => witnesses,
                Some(other) => return Err(fault(format!("{path} is no list: {}", shown(other)))),
                None => return Err(fault(format!("{path} is missing"))),
            };
            for (number, member) in witnesses.iter().enumerate() {
                match member {
                    Value::String(text) if text.contains(witness) => return Ok(true),
                    Value::String(_) => {}
                    other => {
                        return Err(fault(format!(
                            "{path}[{number}] is no text: {}",
                            shown(other)
                        )));
                    }
                }
            }
        }
    }
    Ok(false)
}

fn open_items(top: &Object, profile: &Object, q: &Object) -> Result<Vec<Text>, Refusal> {
    let rows = match profile.get("platforms") {
        Some(Value::Object(rows)) => rows,
        Some(other) => {
            return Err(fault(format!(
                "profile.platforms is no object: {}",
                shown(other)
            )));
        }
        None => return Err(fault("profile.platforms is missing".to_owned())),
    };
    let mut items = Vec::new();
    for (at, (row, disposition)) in rows.iter().enumerate() {
        if !matches!(disposition, Value::String(disposition) if *disposition == "runs") {
            continue;
        }
        let platforms = match top.get("platforms") {
            Some(Value::Object(platforms)) => platforms,
            Some(other) => {
                return Err(fault(format!("platforms is no object: {}", shown(other))));
            }
            None => return Err(fault("platforms is missing".to_owned())),
        };
        let path = format!("the row of platforms that profile.platforms names at {at}");
        let supported = match platforms.get_text(row) {
            Some(Value::Object(entry)) => entry
                .get("supported")
                .ok_or_else(|| fault(format!("{path} holds no supported")))?,
            Some(other) => return Err(fault(format!("{path} is no object: {}", shown(other)))),
            None => return Err(fault(format!("{path} is missing"))),
        };
        if !python::truthy(supported) {
            items.push(text!("platform row ", row, " is unsupported"));
        }
    }
    for (name, workload) in part(q, "workloads").iter() {
        if let Value::Object(workload) = workload
            && let Some(Value::String(blocked)) = workload.get("blocked")
            && !blocked.is_empty()
        {
            items.push(text!("workload ", name, " is blocked: ", blocked));
        }
    }
    for (name, phase) in part(q, "phases").iter() {
        if let Value::Object(phase) = phase
            && let Some(Value::String(blocked)) = phase.get("blocked")
            && !blocked.is_empty()
        {
            items.push(text!("phase ", name, " is blocked: ", blocked));
        }
    }
    items.extend(undeclared_in(q)?);
    let recovery = part(q, "recovery");
    match recovery.get("n_max") {
        Some(Value::Null) => items.push(Text::from("the recovery manifest declares no n_max")),
        Some(_) => {}
        None => return Err(fault("qualification.recovery.n_max is missing".to_owned())),
    }
    items.push(text!(
        "recovery is blocked: ",
        python::str_of(field(recovery, "blocked"))
    ));
    let preservation = part(q, "preservation");
    if matches!(field(preservation, "qualified"), Value::Bool(false)) {
        let obligation = preservation
            .get("obligation")
            .ok_or_else(|| fault("qualification.preservation.obligation is missing".to_owned()))?;
        items.push(text!(
            "preservation ",
            python::str_of(obligation),
            " is unqualified: ",
            python::str_of(field(preservation, "handoff"))
        ));
    }
    Ok(items)
}

pub fn undeclared(q: &Value) -> Result<Vec<Text>, Refusal> {
    match q {
        Value::Object(q) => undeclared_in(q),
        other => Err(fault(format!(
            "qualification is no object: {}",
            shown(other)
        ))),
    }
}

fn undeclared_in(q: &Object) -> Result<Vec<Text>, Refusal> {
    let protocol = member(q, "protocol", "qualification")?;
    let mut items = Vec::new();
    if matches!(member(q, "offered_rate", "qualification")?, Value::Null) {
        items.push(Text::from("the workload manifest declares no offered_rate"));
    }
    if matches!(
        member(q, "build_environment", "qualification")?,
        Value::Null
    ) {
        items.push(Text::from(
            "the qualification declares no build_environment, so no build profile is pinned",
        ));
    }
    let Value::Object(protocol) = protocol else {
        return Err(fault(format!(
            "qualification.protocol is no object: {}",
            shown(protocol)
        )));
    };
    for key in PROTOCOL_COUNTS
        .iter()
        .chain(&["max_non_hits", "band_coverage"])
    {
        if matches!(
            member(protocol, key, "qualification.protocol")?,
            Value::Null
        ) {
            items.push(text!("the protocol declares no ", *key));
        }
    }
    for (name, value) in section(protocol, "tolerance_ms", "qualification.protocol")?.iter() {
        if matches!(value, Value::Null) {
            items.push(text!("the protocol declares no ", name, " tolerance"));
        }
    }
    Ok(items)
}

pub fn declared_cells(q: &Value) -> Result<Vec<(Text, Text, u64)>, Refusal> {
    let Value::Object(q) = q else {
        return Err(fault(format!("qualification is no object: {}", shown(q))));
    };
    let pacing = section(q, "pacing", "qualification")?;
    let ladder = member(pacing, "ladder_permille", "qualification.pacing")?;
    let publish = member(pacing, "phase", "qualification.pacing")?;
    let workloads = section(q, "workloads", "qualification")?;
    let Value::String(publish) = publish else {
        return Err(fault(format!(
            "qualification.pacing.phase is no text: {}",
            shown(publish)
        )));
    };
    let Value::Array(ladder) = ladder else {
        return Err(fault(format!(
            "qualification.pacing.ladder_permille is no list: {}",
            shown(ladder)
        )));
    };
    let shares = ladder
        .iter()
        .map(|share| match share {
            Value::Integer(_) if integer(share, None, None) => Ok(count(share).expect("an integer")),
            other => Err(fault(format!(
                "qualification.pacing.ladder_permille holds a share that is no integer from 0 to {}: {}",
                u64::MAX,
                shown(other)
            ))),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut cells = Vec::new();
    for (name, _) in workloads.iter() {
        for phase in PHASES.into_iter().filter(|phase| *publish != *phase) {
            cells.push((name.clone(), Text::from(phase), 0));
        }
    }
    for share in shares {
        for (name, _) in workloads.iter() {
            cells.push((name.clone(), publish.clone(), share));
        }
    }
    Ok(cells)
}

pub fn revisions(main: &Value, candidate: &Value) -> bool {
    matches!((main, candidate), (Value::String(main), Value::String(candidate))
        if !main.is_empty() && !candidate.is_empty() && main != candidate)
}

#[cfg(test)]
#[path = "qualification_tests.rs"]
mod tests;
