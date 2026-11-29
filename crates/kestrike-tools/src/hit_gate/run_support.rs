use std::fs;
use std::path::{Path, PathBuf};

use super::draw;
use super::test_support::{BUILD, CELL, MAIN, RATE, REQUESTS, SEED, document, filled};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::python;
use crate::text::Text;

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

pub(crate) fn text(value: &str) -> Value {
    Value::String(Text::from(value))
}

pub(crate) fn number(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

pub(crate) fn parsed(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|error| panic!("{text}: {error:?}"))
}

pub(crate) fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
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

pub(crate) fn as_text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a case's text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

pub(crate) fn weights(q: &Value) -> Vec<u64> {
    let Value::Array(weights) = at(at(at(q, "workloads"), CELL.0), "weights") else {
        panic!("the workload's weights are a list");
    };
    weights
        .iter()
        .map(|weight| match weight {
            Value::Integer(weight) => weight.to_string().parse().expect("a weight fits a u64"),
            other => panic!("a weight, not {other:?}"),
        })
        .collect()
}

pub(crate) fn body(weights: &[u64], latency: u64, shift: u64) -> String {
    let mut lines = String::new();
    for i in 0..REQUESTS {
        let t = i * 1_000_000 / RATE;
        let record = draw(SEED, i, weights).expect("the weights draw");
        let end = t + latency + (i + shift) % 100;
        lines.push_str(&format!("[{t},{t},{t},{end},{record},\"hit\",0]\n"));
    }
    lines
}

pub(crate) struct Run {
    pub(crate) scratch: Scratch,
    pub(crate) document: Value,
}

impl Run {
    pub(crate) fn new() -> Self {
        Self {
            scratch: Scratch::new("hit-gate-run"),
            document: filled(),
        }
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
        head.insert("rate", number(RATE));
        head.insert("requests", number(REQUESTS));
        head.insert("seed", number(SEED));
        head.insert("previous", previous);
        head.insert("slots", number(2));
        head.insert("source", number(0));
        head.insert("started_unix_ms", number(0));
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
            mappings.insert("address", text(address(role)));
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
        run.insert("permille", number(CELL.2));
        run.insert("block", number(0));
        run.insert("slot", number(0));
        run.insert("repeat", number(0));
        run.insert("receipts", Value::Array(receipts));
        run
    }

    pub(crate) fn edit_receipt(&self, episode: &str, role: &str, edit: impl FnOnce(&mut Value)) {
        let path = self.receipt_path(episode, role);
        let mut receipt = parsed(&fs::read_to_string(&path).expect("the receipt reads"));
        edit(at_mut(&mut receipt, "hardware"));
        fs::write(&path, json::line(&receipt)).expect("the receipt is written");
    }

    pub(crate) fn bind(&self, samples: &str, count: u64) -> (Object, Object) {
        let run = self.write_run(EPISODE, MAIN, samples, count, 1);
        let path = self.receipt_path(EPISODE, "client");
        let receipt = parsed(&fs::read_to_string(path).expect("the receipt reads"));
        (as_object(at(&receipt, "hardware")).clone(), run)
    }
}

pub(crate) const EPISODE: &str = "r0";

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
