use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use super::campaign::tests::numbers;
use super::judgment::formatted_id;
use super::safety::tests::SAFETY;
use super::test_support::{
    BUILD, CAMPAIGN, CANDIDATE, CELL, DIGEST, MAIN, RATE, REQUESTS, SEED, document, filled,
    fitting, ids,
};
use super::{Counts, ObligationIds, Refusal, draw, judge, schedule};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

pub(crate) use super::campaign::tests::text as as_text;
pub(crate) use super::statistics::tests::member as at;
use super::statistics::tests::number;

pub(crate) const ADDRESS: [(&str, &str); 2] = [("owner", "10.0.1.5"), ("client", "10.0.1.7")];

pub(crate) fn address(role: &str) -> &'static str {
    ADDRESS
        .iter()
        .find(|(name, _)| *name == role)
        .map(|(_, address)| *address)
        .unwrap_or_else(|| panic!("no address of role {role}"))
}

pub(crate) fn peer(role: &str) -> &'static str {
    address(if role == "owner" { "client" } else { "owner" })
}

fn rekeyed(roles: &mut Value, name: &str) {
    let found = as_object(roles);
    assert!(found.get("client").is_some(), "{roles:?} hold a client");
    assert!(found.get(name).is_none(), "{roles:?} hold no {name}");
    let mut renamed = Object::new();
    for (key, value) in found.iter() {
        if *key == "client" {
            renamed.insert(name, value.clone());
        } else {
            renamed.insert(key.clone(), value.clone());
        }
    }
    *roles = Value::Object(renamed);
}

/// `client_named` writes the key `client` as `name` in the roles of the qualification's profile and
/// in `qualification.interface.roles`. It panics where either object lacks `client` or holds `name`.
pub(crate) fn client_named(document: &mut Value, name: &str) {
    let profile = as_text(at(at(document, "qualification"), "profile")).to_owned();
    let profile = at_mut(at_mut(document, "profiles"), &profile);
    rekeyed(at_mut(profile, "roles"), name);
    let interface = at_mut(at_mut(document, "qualification"), "interface");
    rekeyed(at_mut(interface, "roles"), name);
}

pub(crate) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn integer_value(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

pub(crate) fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

pub(crate) fn at_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

pub(crate) fn as_object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn as_object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn weights(q: &Value) -> Vec<u64> {
    numbers(at(at(at(q, "workloads"), CELL.0), "weights"))
}

pub(crate) const LARGE: &str = "large-object";

pub(crate) const OWN: &str = "[3, 1, 0, 2]";

pub(crate) fn three_a_second(q: &mut Value) {
    as_object_mut(q).insert("offered_rate", integer_value(3));
    as_object_mut(at_mut(q, "protocol")).insert("requests", integer_value(5));
}

pub(crate) fn own_plan(q: &mut Value) {
    three_a_second(q);
    let workload = at_mut(at_mut(q, "workloads"), CELL.0);
    assert_ne!(
        *at(workload, "weights"),
        parsed(OWN),
        "the row needs weights other than the manifest's"
    );
    as_object_mut(workload).insert("weights", parsed(OWN));
}

pub(crate) fn recorded_records(samples: &Value) -> Vec<u64> {
    let Value::Array(rows) = at(samples, "samples") else {
        panic!("the recorded samples are listed");
    };
    rows.iter()
        .map(|row| match row {
            Value::Array(fields) => number(&fields[4]),
            other => panic!("a recorded sample is a list, not {other:?}"),
        })
        .collect()
}

pub(crate) fn strata(samples: &str) -> String {
    let mut lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    for (at, name) in [(2, "miss"), (3, "refused"), (4, "error")] {
        lines[at] = lines[at].replace("\"hit\"", &format!("\"{name}\""));
    }
    format!("{}\n", lines.join("\n"))
}

pub(crate) fn printed_as(observed: &mut Object, word: &str, count: &str) {
    let found = as_text(observed.get("detail").expect("the line holds its detail"));
    let from = format!("{word} {REQUESTS} ");
    assert!(
        found.contains(&from),
        "the printed line {found:?} holds {from:?}"
    );
    let detail = found.replacen(&from, &format!("{word} {count} "), 1);
    observed.insert("detail", text(&detail));
}

pub(crate) fn printed_hits(observed: &mut Object, count: u64) {
    printed_as(observed, "hits", &count.to_string());
}

pub(crate) fn body(weights: &[u64], latency: u64, shift: u64) -> String {
    body_under(SEED, weights, latency, shift)
}

/// `body_under` draws each sample's record under `seed`, the seed of the campaign the samples
/// belong to.
fn body_under(seed: u64, weights: &[u64], latency: u64, shift: u64) -> String {
    let mut lines = String::new();
    for i in 0..REQUESTS {
        let t = i * 1_000_000 / RATE;
        let record = draw(seed, i, weights).expect("the weights draw");
        let end = t + latency + (i + shift) % 100;
        lines.push_str(&format!("[{t},{t},{t},{end},{record},\"hit\",0]\n"));
    }
    lines
}

pub(crate) struct Arranged {
    pub(crate) scratch: Scratch,
    pub(crate) document: Value,
}

impl Arranged {
    pub(crate) fn new() -> Self {
        Self::labeled("hit-gate-run")
    }

    pub(crate) fn quoted() -> Self {
        Self::labeled("hit-gate-\"run")
    }

    fn labeled(label: &str) -> Self {
        let scratch = Scratch::new(label);
        let path = scratch.0.to_str().expect("the scratch path is UTF-8");
        assert_eq!(
            Text::from(path).repr().to_string(),
            format!("'{path}'"),
            "the recorded sentences quote the scratch path as it stands"
        );
        Self {
            scratch,
            document: filled(),
        }
    }

    pub(crate) fn own_samples(&self, records: &[u64]) -> String {
        let rows: String = (0_u64..)
            .zip(records)
            .map(|(i, record)| {
                let t = 1000 + i * 1_000_000 / 3;
                format!("[{t},{},{},{},{record},\"hit\",9]\n", t + 1, t + 2, t + 200)
            })
            .collect();
        let header = [
            ("rate", integer_value(3)),
            ("requests", integer_value(5)),
            ("weights", parsed(OWN)),
            ("slots", integer_value(7)),
            ("source", integer_value(3)),
            ("started_unix_ms", integer_value(11)),
        ];
        self.samples_text(200, text("none"), Some(&rows), &header)
    }

    pub(crate) fn large_samples(&self, plan: &str) -> String {
        let spec = at(at(self.q(), "workloads"), plan);
        let weights = numbers(at(spec, "weights"));
        let rows: String = (0..REQUESTS)
            .map(|i| {
                let t = i * 1_000_000 / RATE;
                let record = draw(SEED, i, &weights).expect("the weights draw");
                format!("[{t},{t},{t},{},{record},\"hit\",0]\n", t + 200)
            })
            .collect();
        let header = [
            ("workload", text(LARGE)),
            ("records", at(spec, "records").clone()),
            ("weights", at(spec, "weights").clone()),
        ];
        self.samples_text(200, text("none"), Some(&rows), &header)
    }

    pub(crate) fn dir(&self) -> &Path {
        &self.scratch.0
    }

    pub(crate) fn q(&self) -> &Value {
        at(&self.document, "qualification")
    }

    pub(crate) fn q_mut(&mut self) -> &mut Value {
        at_mut(&mut self.document, "qualification")
    }

    pub(crate) fn samples_text(
        &self,
        latency: u64,
        previous: Value,
        rows: Option<&str>,
        header: &[(&str, Value)],
    ) -> String {
        let spec = at(at(self.q(), "workloads"), CELL.0);
        let mut head = Object::new();
        head.insert("workload", text(CELL.0));
        head.insert("records", at(spec, "records").clone());
        head.insert("weights", at(spec, "weights").clone());
        head.insert("rate", integer_value(RATE));
        head.insert("requests", integer_value(REQUESTS));
        head.insert("seed", integer_value(SEED));
        head.insert("previous", previous);
        head.insert("slots", integer_value(2));
        head.insert("source", integer_value(0));
        head.insert("started_unix_ms", integer_value(0));
        for (key, value) in header {
            head.insert(*key, value.clone());
        }
        let lines = match rows {
            Some(rows) => rows.to_owned(),
            None => body(&weights(at(&document(), "qualification")), latency, 0),
        };
        format!("{}\n{lines}", json::line(&Value::Object(head)))
    }

    pub(crate) fn receipt_path(&self, episode: &str, role: &str) -> PathBuf {
        self.dir().join(format!("{episode}.{role}.json"))
    }

    pub(crate) fn write_run(
        &self,
        episode: &str,
        revision: &str,
        samples: &str,
        count: u64,
        observed: usize,
    ) -> Object {
        let path = self.dir().join(format!("{episode}.samples"));
        fitting(&path, samples.len());
        fs::write(&path, samples).expect("the samples file is written");
        let detail = format!(
            "samples {count} hits {count} sha256 {}",
            python::hexdigest(samples.as_bytes())
        );
        let cell = at(self.q(), "cell");
        let mut receipts = Vec::new();
        for (role, cases) in as_object(at(at(self.q(), "interface"), "roles")).iter() {
            let role = role.to_str().expect("a role's name is UTF-8");
            let Value::Array(cases) = cases else {
                panic!("the role's cases are a list");
            };
            let initial = role.chars().next().expect("a role has a name");
            let mut mappings = Object::new();
            mappings.insert(
                "functions",
                Value::Array(vec![text(&format!("0000:00:1{initial}.0"))]),
            );
            mappings.insert(
                "volume",
                if role == "owner" {
                    text("vol-1")
                } else {
                    Value::Null
                },
            );
            let placed = if role == "owner" { "owner" } else { "client" };
            mappings.insert("address", text(address(placed)));
            let digest = python::hexdigest(role.as_bytes());
            mappings.insert("sha256", text(&digest));
            let mut inputs = Object::new();
            inputs.insert(
                "KESTRIKE_HIT_SAMPLES",
                text(path.to_str().expect("the scratch path is UTF-8")),
            );
            inputs.insert("KESTRIKE_PEER", text(peer(role)));
            let mut line = Object::new();
            line.insert("name", text("hit-gate"));
            line.insert("detail", text(&detail));
            let printed = if python::equal(&cases[0], cell) {
                vec![Value::Object(line); observed]
            } else {
                Vec::new()
            };
            let mut case = Object::new();
            case.insert("id", cases[0].clone());
            case.insert("inputs", Value::Object(inputs));
            case.insert("mappings", Value::Object(mappings));
            case.insert("mappings_after", text(&digest));
            case.insert("observed", Value::Array(printed));
            let mut host = Object::new();
            host.insert("instance", text(&format!("i-{role}")));
            let mut toolchain = Object::new();
            toolchain.insert("rustc", text("1"));
            toolchain.insert("cargo", text("1"));
            let mut build = Object::new();
            for (name, value) in BUILD {
                build.insert(name, text(value));
            }
            let mut hardware = Object::new();
            hardware.insert("role", text(role));
            hardware.insert("episode", text(episode));
            hardware.insert("revision", text(revision));
            hardware.insert("host", Value::Object(host));
            hardware.insert("toolchain", Value::Object(toolchain));
            hardware.insert("dependencies", Value::Array(vec![text("d")]));
            hardware.insert("build_environment", Value::Object(build));
            hardware.insert("cases", Value::Array(vec![Value::Object(case)]));
            let mut receipt = Object::new();
            receipt.insert("hardware", Value::Object(hardware));
            let written = self.receipt_path(episode, role);
            fs::write(&written, json::line(&Value::Object(receipt)))
                .expect("the receipt is written");
            receipts.push(text(written.to_str().expect("the scratch path is UTF-8")));
        }
        let mut run = Object::new();
        run.insert("workload", text(CELL.0));
        run.insert("phase", text(CELL.1));
        run.insert("permille", integer_value(CELL.2));
        run.insert("block", integer_value(0));
        run.insert("slot", integer_value(0));
        run.insert("repeat", integer_value(0));
        run.insert("receipts", Value::Array(receipts));
        run
    }

    pub(crate) fn edit_receipt(&self, episode: &str, role: &str, edit: impl FnOnce(&mut Value)) {
        let path = self.receipt_path(episode, role);
        let mut receipt = parsed(&fs::read_to_string(&path).expect("the receipt reads"));
        edit(at_mut(&mut receipt, "hardware"));
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    }

    pub(crate) fn bind(&self, samples: &str, count: u64, observed: usize) -> (Object, Object) {
        let run = self.write_run(EPISODE, MAIN, samples, count, observed);
        let path = self.receipt_path(EPISODE, "client");
        let receipt = parsed(&fs::read_to_string(path).expect("the receipt reads"));
        (as_object(at(&receipt, "hardware")).clone(), run)
    }
}

pub(crate) const EPISODE: &str = "r0";

/// `escaped_path` returns the text of `dir`, a `/`, `stem`, the surrogates U+DCC3 and U+DCA9, which
/// stand for the two UTF-8 bytes of `é` in a file's name, and `rest`.
pub(crate) fn escaped_path(dir: &Path, stem: &str, rest: &str) -> Value {
    let dir = dir.to_str().expect("the scratch path is UTF-8");
    let mut path = Text::from(format!("{dir}/{stem}"));
    for code in [0xdcc3, 0xdca9] {
        path.push_code_point(code)
            .expect("a surrogate is a code point");
    }
    path.push_str(rest);
    Value::String(path)
}

pub(crate) fn stand_in(
    _platforms: &Value,
    _profile_name: &Text,
    _profile: &Value,
    receipts: &[Value],
    _digest: &Text,
    revision: &Text,
) -> Result<Vec<Text>, Text> {
    let mut revisions: Vec<Value> = Vec::new();
    for receipt in receipts {
        let hardware = match receipt {
            Value::Object(receipt) => receipt.get("hardware"),
            _ => None,
        };
        let Some(Value::Object(hardware)) = hardware else {
            return Err(Text::from("a receipt holds no hardware object"));
        };
        let found = hardware.get("revision").cloned().unwrap_or(Value::Null);
        if matches!(found, Value::Array(_) | Value::Object(_)) {
            return Err(Text::from("a receipt's revision is no key"));
        }
        if !revisions.iter().any(|seen| python::same(seen, &found)) {
            revisions.push(found);
        }
    }
    if revisions.len() == 1 && python::equal(&revisions[0], &Value::String(revision.clone())) {
        return Ok(Vec::new());
    }
    let mut sorted: Vec<Value> = Vec::new();
    for found in revisions {
        let mut at = sorted.len();
        for (place, seen) in sorted.iter().enumerate() {
            match python::less(&found, seen) {
                Some(true) => {
                    at = place;
                    break;
                }
                Some(false) => {}
                None => return Err(Text::from("the receipts' revisions do not sort")),
            }
        }
        sorted.insert(at, found);
    }
    Ok(vec![Text::from(format!(
        "receipts name {}",
        python::repr(&Value::Array(sorted))
    ))])
}

pub(crate) fn written_samples(samples: &[super::Sample]) -> String {
    let rows: Vec<String> = samples
        .iter()
        .map(|s| {
            format!(
                "[{}, {}, {}, {}, {}, \"{}\", {}]",
                s.intended(),
                s.attempted(),
                s.admitted(),
                s.end(),
                s.record(),
                s.stratum().name(),
                s.source()
            )
        })
        .collect();
    format!("[{}]", rows.join(", "))
}

pub(crate) fn assert_samples(samples: &[super::Sample], recorded: &Value, name: &str) {
    assert_eq!(
        *at(recorded, "count"),
        Value::Integer(Integer::from(samples.len())),
        "{name}"
    );
    let written = written_samples(samples);
    assert_eq!(
        python::hexdigest(written.as_bytes()),
        as_text(at(recorded, "sha256")),
        "{name}"
    );
    if let Value::Object(listed) = recorded
        && let Some(rows) = listed.get("samples")
    {
        assert_eq!(parsed(&written), *rows, "{name}");
    }
}

pub(crate) fn sentence(refusal: &super::Refusal, dir: &Path) -> String {
    refusal
        .sentence()
        .to_string()
        .replace(dir.to_str().expect("the scratch path is UTF-8"), "{dir}")
}

pub(crate) fn assert_refusal(found: &super::Refusal, recorded: &Value, dir: &Path, name: &str) {
    match recorded {
        Value::Object(outcome) if outcome.get("refused").is_some() => {
            assert_eq!(found.kind(), super::Kind::Refused, "{name}: {found}");
            assert_eq!(
                sentence(found, dir),
                as_text(at(recorded, "refused")),
                "{name}"
            );
        }
        Value::Object(outcome) if outcome.get("raises").is_some() => {
            assert_eq!(found.kind(), super::Kind::Fault, "{name}: {found}");
        }
        other => panic!("{name}: the gate returned {other:?} where the library refused: {found}"),
    }
}

pub(crate) fn assert_prefix(
    found: &super::Refusal,
    recorded: &Value,
    dir: &Path,
    split: &str,
    own: &str,
    name: &str,
) {
    assert_eq!(found.kind(), super::Kind::Refused, "{name}: {found}");
    let found = sentence(found, dir);
    let gate = as_text(at(recorded, "refused"));
    let (found_head, _) = found
        .split_once(split)
        .expect("the library's sentence holds the split");
    let (gate_head, _) = gate
        .split_once(split)
        .expect("the gate's sentence holds the split");
    assert_eq!(found_head, gate_head, "{name}");
    assert_eq!(found, own, "{name}");
}

pub(crate) static IDS: LazyLock<ObligationIds> = LazyLock::new(ids);

pub(crate) static WEIGHTS: LazyLock<Vec<u64>> =
    LazyLock::new(|| weights(at(&document(), "qualification")));

pub(crate) type Bodies = Mutex<HashMap<(u64, u64), Arc<String>>>;

pub(crate) static BODIES: LazyLock<Bodies> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) const JUDGE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

pub(crate) fn rows(latency: u64, shift: u64) -> Arc<String> {
    let mut bodies = BODIES
        .lock()
        .expect("the bodies' lock is held by no panicked case");
    bodies
        .entry((latency, shift))
        .or_insert_with(|| Arc::new(body(&WEIGHTS, latency, shift)))
        .clone()
}

/// `rows_under` shares the cached bodies of [`SEED`] and builds a body of any other seed for its
/// one caller.
fn rows_under(seed: u64, latency: u64, shift: u64) -> Arc<String> {
    if seed == SEED {
        rows(latency, shift)
    } else {
        Arc::new(body_under(seed, &WEIGHTS, latency, shift))
    }
}

pub(crate) fn judged_by(arranged: &Arranged, campaign: &Value) -> Result<Value, Refusal> {
    judge(
        &arranged.document,
        &Text::from(DIGEST),
        &IDS,
        campaign,
        &stand_in,
        None,
        &Text::from(JUDGE),
    )
}

pub(crate) fn receipt_of(arranged: &Arranged, campaign: &Value) -> Value {
    judged_by(arranged, campaign)
        .unwrap_or_else(|refusal| panic!("the judgment refused: {refusal}"))
}

pub(crate) fn q_of(arranged: &Arranged) -> &Object {
    as_object(arranged.q())
}

pub(crate) fn counts(q: &Object) -> Counts {
    let protocol = q.get("protocol").expect("a protocol");
    let count = |key: &str| u32::try_from(number(at(protocol, key))).expect("a u32 count");
    Counts {
        null_blocks: count("null_blocks"),
        blocks: count("blocks"),
        repeats: count("repeats"),
    }
}

pub(crate) fn positions(arranged: &Arranged) -> Vec<crate::hit_gate::Position> {
    positions_under(arranged, SEED)
}

pub(crate) fn positions_under(arranged: &Arranged, seed: u64) -> Vec<crate::hit_gate::Position> {
    let share = Text::from(CELL.2.to_string());
    let cell = [&Text::from(CELL.0), &Text::from(CELL.1), &share];
    schedule(&Text::from(seed.to_string()), cell, counts(q_of(arranged))).expect("a UTF-8 key")
}

pub(crate) fn episode(arranged: &Arranged, campaign: &str, coordinates: [u64; 3]) -> String {
    let template = as_text(at(at(arranged.q(), "interface"), "run_identity"));
    let cell = (Text::from(CELL.0), Text::from(CELL.1), CELL.2);
    formatted_id(
        &Text::from(template),
        &Text::from(campaign),
        &cell,
        coordinates,
    )
    .unwrap_or_else(|refusal| panic!("the template formats a run's id: {refusal}"))
    .to_string()
}

pub(crate) type Replace<'a> = &'a dyn Fn(&Arranged, usize, Value) -> Option<String>;

pub(crate) fn campaign_with(
    arranged: &Arranged,
    b_us: u64,
    unchained: Option<usize>,
    replaced: Option<Replace<'_>>,
) -> Value {
    campaign_under(arranged, CANDIDATE, SEED, b_us, unchained, replaced)
}

/// `campaign_under` writes the runs of [`CELL`]'s schedule under `seed` into `arranged`'s scratch
/// directory and returns their campaign, whose id is `seed`'s and whose candidate is `candidate`.
/// `seed` is the seed [`super::campaign_seed`] gives for the manifest digest the campaign is
/// judged under, [`MAIN`] and `candidate`. The samples `replaced` returns for a run stand as given.
pub(crate) fn campaign_under(
    arranged: &Arranged,
    candidate: &str,
    seed: u64,
    b_us: u64,
    unchained: Option<usize>,
    replaced: Option<Replace<'_>>,
) -> Value {
    let q = arranged.q();
    assert_eq!(
        (
            weights(q),
            number(at(at(q, "protocol"), "requests")),
            number(at(q, "offered_rate"))
        ),
        (WEIGHTS.clone(), REQUESTS, RATE),
        "the campaign builder writes the samples of the committed weights, REQUESTS and RATE"
    );
    let id = super::campaign_id(seed);
    let mut runs = Vec::new();
    let mut previous = text("none");
    for (index, position) in positions_under(arranged, seed).into_iter().enumerate() {
        let main = position.null || position.arm == crate::hit_gate::Arm::A;
        let written = replaced.and_then(|replace| replace(arranged, index, previous.clone()));
        let written = written.unwrap_or_else(|| {
            let latency = if main { 200 } else { b_us };
            let named = if unchained == Some(index) {
                text("none")
            } else {
                previous.clone()
            };
            let shift = u64::try_from(index).expect("an index fits a u64");
            let lines = rows_under(seed, latency, shift);
            let header = [("seed", integer_value(seed))];
            arranged.samples_text(latency, named, Some(&lines), &header)
        });
        let coordinates = [
            position.block,
            u64::from(position.slot),
            u64::from(position.repeat),
        ];
        let run_id = episode(arranged, &id, coordinates);
        let revision = if main { MAIN } else { candidate };
        let mut run = arranged.write_run(&run_id, revision, &written, REQUESTS, 1);
        for (key, value) in ["block", "slot", "repeat"].into_iter().zip(coordinates) {
            run.insert(key, integer_value(value));
        }
        runs.push(Value::Object(run));
        previous = text(&python::hexdigest(written.as_bytes()));
    }
    campaign_named(runs, &id, candidate)
}

pub(crate) fn campaign_of(runs: Vec<Value>) -> Value {
    campaign_named(runs, CAMPAIGN, CANDIDATE)
}

/// `campaign_named` returns a campaign object containing `runs`. Its safety manifest carries `id` in
/// its dedicated tag and in each created resource's campaign tag.
fn campaign_named(runs: Vec<Value>, id: &str, candidate: &str) -> Value {
    let mut safety = SAFETY.clone();
    as_object_mut(at_mut(&mut safety, "tag")).insert("value", text(id));
    if let Value::Array(resources) = at_mut(&mut safety, "resources") {
        for resource in resources {
            as_object_mut(at_mut(resource, "tags")).insert("kestrike-campaign", text(id));
        }
    }
    let mut campaign = Object::new();
    campaign.insert("campaign", text(id));
    campaign.insert("main", text(MAIN));
    campaign.insert("candidate", text(candidate));
    campaign.insert("safety", safety);
    campaign.insert("runs", Value::Array(runs));
    Value::Object(campaign)
}

pub(crate) fn campaign(arranged: &Arranged) -> Value {
    campaign_with(arranged, 200, None, None)
}
