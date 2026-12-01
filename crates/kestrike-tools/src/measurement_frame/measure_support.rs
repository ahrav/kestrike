use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use super::records::Records;
use super::records_support::{Edit, build, object};
use super::test_support::members;
use super::vocabulary::{COLD, FAMILY, READERS, WARM_ONLY, string as word};
use crate::hit_gate::{Counts, schedule};
use crate::json::{Integer, Object, Value};
use crate::paths::single;
use crate::python::{hexdigest, str_of};
use crate::text::Text;

/// The block count of a full campaign's null and held-out sets, and the horizon of [`scored`].
pub(crate) const HORIZON: u32 = 12;

/// A position's value at its set, arm, block index and slot.
pub(crate) type Valued<'a> = &'a dyn Fn(&str, char, usize, usize) -> Value;

fn whole(count: u64) -> Value {
    Value::Integer(Integer::from(count))
}

fn member<'a>(record: &'a mut Object, key: &str) -> &'a mut Object {
    object(
        record
            .get_mut(key)
            .unwrap_or_else(|| panic!("the record holds {key}")),
    )
}

fn next_version(record: &mut Object) {
    let Some(Value::Integer(version)) = record.get("version") else {
        panic!("the record holds a whole version, not {record:?}");
    };
    let next = Integer::sum([version, &Integer::from(1_u64)]).expect("the next version has digits");
    record.insert("version", Value::Integer(next));
}

pub(crate) fn block_members() -> impl Iterator<Item = &'static str> {
    FAMILY
        .into_iter()
        .filter(|member| !READERS.contains(member))
}

/// The committed records under the next statistics and policy versions: the statistics accept alpha
/// and power and declare the horizon [`HORIZON`], a drift band of 0.1 and `strata`; the policy gives
/// every member of [`block_members`] a smallest effect of 10, F's percentile 0.99, a readiness band of
/// 0.1 over 1 s, a foreground reservation of 0.5 and a campaign authority. `scored` then applies
/// `policy` if supplied.
pub(crate) fn scored(policy: Edit<'_>, strata: &[&str]) -> (Records, Value) {
    let statistics = |document: &mut Value| {
        let record = object(document);
        next_version(record);
        for key in ["familywise_alpha", "power"] {
            member(record, key).insert("status", word("accepted"));
        }
        member(record, "horizon").insert("blocks", whole(u64::from(HORIZON)));
        record.insert("drift_band", Value::Float(0.1));
        let strata = strata.iter().map(|stratum| word(stratum)).collect();
        record.insert("comparison_strata", Value::Array(strata));
    };
    let revised = |document: &mut Value| {
        let record = object(document);
        next_version(record);
        let outcomes = member(record, "outcomes");
        for name in block_members() {
            member(outcomes, name).insert("smallest_effect", Value::Float(10.0));
        }
        member(record, "f").insert("percentile", Value::Float(0.99));
        let readiness = member(record, "readiness");
        readiness.insert("fill_band", Value::Float(0.1));
        readiness.insert("fill_window_s", whole(1));
        record.insert("foreground_reservation", Value::Float(0.5));
        let mut authority = Object::new();
        authority.insert("approver", word("owner"));
        authority.insert("budget_usd", whole(100));
        authority.insert("host_hours", whole(10));
        record.insert("campaign_authority", Value::Object(authority));
        if let Some(policy) = policy {
            policy(document);
        }
    };
    build(None, Some(&statistics), Some(&revised), true)
}

/// A value near 100 whose block contrasts take both signs, so every A/A bound covers zero.
pub(crate) fn noise(_: &str, _: char, i: usize, slot: usize) -> f64 {
    let step = ((7 * i + 3 * slot) % 5) as f64 - 2.0;
    100.0 * (1.0 + 0.001 * step)
}

pub(crate) fn regressing(set: &str, arm: char, i: usize, slot: usize) -> f64 {
    let value = noise(set, arm, i, slot);
    if set == "held-out" && arm == 'B' {
        value * 1.5
    } else {
        value
    }
}

pub(crate) fn outcomes(frame: &Value, x: &Value, cold: bool) -> Value {
    let fields = members(
        members(frame)
            .get("fields")
            .expect("the frame holds fields"),
    );
    let mut table = Object::new();
    for name in block_members().filter(|name| !(cold && WARM_ONLY.contains(name))) {
        let field = members(fields.get(name).expect("the frame holds each read member"));
        let value = match field.get("levels") {
            Some(Value::Array(levels)) => {
                let mut at = Object::new();
                for level in levels {
                    at.insert(str_of(level), x.clone());
                }
                Value::Object(at)
            }
            Some(other) => panic!("the levels of {name} are a list, not {other:?}"),
            None => x.clone(),
        };
        table.insert(name, value);
    }
    Value::Object(table)
}

/// `evidence` creates the file `name` in `directory` holding `data`, and returns its reference: the
/// file's `path` and the SHA-256 of `data`.
///
/// # Panics
///
/// `evidence` panics where `name` is no single file name, where `directory` already holds `name`, and
/// where the create or the write fails. It checks `name` alone; `directory` is its caller's to vouch
/// for.
pub(crate) fn evidence(directory: &Path, name: &str, data: &[u8]) -> Value {
    assert!(
        single(OsStr::new(name)),
        "{name:?} is one file name inside {}",
        directory.display()
    );
    let path = directory.join(name);
    File::create_new(&path)
        .and_then(|mut file| file.write_all(data))
        .unwrap_or_else(|error| panic!("{} is written: {error}", path.display()));
    let mut reference = Object::new();
    reference.insert("path", Value::String(Text::from_os(path.as_os_str())));
    reference.insert("sha256", word(&hexdigest(data)));
    Value::Object(reference)
}

/// The comparison part of a campaign: its `contrast`, `revision`, `baseline` where one is given, a
/// calibration on host `h1` and the blocks [`Comparison::blocks`] adds. Every evidence file it names
/// stands under `directory`, and its runs count from 1 across the calls of [`Comparison::blocks`].
/// [`evidence`] creates each file exclusively: `new` panics where `directory` already holds
/// `calibration-start` or `calibration-end`, and [`Comparison::blocks`] where it holds the `run-<k>`
/// it creates.
pub(crate) struct Comparison<'a> {
    directory: &'a Path,
    frame: &'a Value,
    seed: Text,
    runs: u64,
    value: Object,
}

impl<'a> Comparison<'a> {
    /// `new` writes the calibration's evidence files `calibration-start` and `calibration-end`, and
    /// assigns each term in the frame's `calibration` a value of 100 at `start` and 101 at `end`.
    /// `seed` determines each block's order; `measure` checks the blocks against the seed its caller
    /// passes, the campaign's id.
    pub(crate) fn new(
        directory: &'a Path,
        frame: &'a Value,
        seed: &Text,
        contrast: &str,
        revision: Value,
        baseline: Option<Value>,
    ) -> Self {
        let mut value = Object::new();
        value.insert("contrast", word(contrast));
        value.insert("revision", revision);
        if let Some(baseline) = baseline {
            value.insert("baseline", baseline);
        }
        let terms = members(
            members(frame)
                .get("calibration")
                .expect("the frame holds terms"),
        );
        let mut calibration = Object::new();
        for (phase, at) in [("start", 100.0), ("end", 101.0)] {
            let mut values = Object::new();
            for (term, _) in terms.iter() {
                let mut entry = Object::new();
                entry.insert("value", Value::Float(at));
                entry.insert("uncertainty", Value::Float(1.0));
                values.insert(term.clone(), Value::Object(entry));
            }
            let mut entry = Object::new();
            entry.insert("host", word("h1"));
            entry.insert("volumes", Value::Array(vec![word("vol-cal")]));
            let name = format!("calibration-{phase}");
            entry.insert("evidence", evidence(directory, &name, phase.as_bytes()));
            entry.insert("values", Value::Object(values));
            calibration.insert(phase, Value::Object(entry));
        }
        value.insert("calibration", Value::Object(calibration));
        value.insert("blocks", Value::Array(Vec::new()));
        Self {
            directory,
            frame,
            seed: seed.clone(),
            runs: 0,
            value,
        }
    }

    /// `blocks` adds `n` blocks of `set`, `class` and `posture` on host `h1`, block `i` in the order of
    /// slots `4i` to `4i + 3` of [`schedule`] under the seed and the cell (set, class, posture). Each
    /// position takes the next run `run-<k>`, an evidence file of that name holding `k` and a newline,
    /// and [`outcomes`] at `value(set, arm, i, slot)`, with `cold` true when `class` is [`COLD`] or the
    /// contrast is `"class"`. Each call schedules its own `n` blocks from index 0, so one call adds the
    /// whole group of its set, class and posture: blocks of one cell split over two calls need not
    /// stand in the seeded order of the group they form.
    ///
    /// # Panics
    ///
    /// `blocks` panics where `class` is not [`COLD`] and the part holds no `contrast`, ahead of any
    /// run it counts or file it writes.
    pub(crate) fn blocks(
        &mut self,
        set: &str,
        n: u32,
        value: Valued<'_>,
        class: &str,
        posture: &str,
    ) {
        let cell = [set, class, posture].map(Text::from);
        let counts = Counts {
            null_blocks: 0,
            blocks: n,
            repeats: 1,
        };
        let plan = schedule(&self.seed, [&cell[0], &cell[1], &cell[2]], counts)
            .expect("the seed and the cell hold no lone surrogate");
        let cold = class == COLD || {
            let contrast = self
                .value
                .get("contrast")
                .unwrap_or_else(|| panic!("the campaign part holds a contrast for {class}"));
            *contrast == word("class")
        };
        for (i, slots) in plan.as_chunks::<4>().0.iter().enumerate() {
            let order: String = slots.iter().map(|slot| slot.arm.name()).collect();
            let mut positions = Vec::new();
            for (slot, arm) in order.chars().enumerate() {
                self.runs += 1;
                let run = format!("run-{}", self.runs);
                let data = format!("{}\n", self.runs);
                let mut position = Object::new();
                position.insert("arm", Value::String(Text::from(arm.to_string())));
                position.insert("run", word(&run));
                position.insert("evidence", evidence(self.directory, &run, data.as_bytes()));
                let x = value(set, arm, i, slot);
                position.insert("outcomes", outcomes(self.frame, &x, cold));
                positions.push(Value::Object(position));
            }
            let mut block = Object::new();
            block.insert("set", word(set));
            block.insert("class", word(class));
            block.insert("posture", word(posture));
            block.insert("order", word(&order));
            block.insert("hosts", Value::Array(vec![word("h1")]));
            block.insert("volumes", Value::Array(vec![word("vol-h1")]));
            block.insert("positions", Value::Array(positions));
            match self.value.get_mut("blocks") {
                Some(Value::Array(blocks)) => blocks.push(Value::Object(block)),
                other => panic!("the campaign holds a list of blocks, not {other:?}"),
            }
        }
    }

    pub(crate) fn full(&mut self, value: Valued<'_>, class: &str, posture: &str) {
        for (set, n) in [("null", HORIZON), ("pilot", 3), ("held-out", HORIZON)] {
            self.blocks(set, n, value, class, posture);
        }
    }

    pub(crate) fn campaign_mut(&mut self) -> &mut Object {
        &mut self.value
    }

    pub(crate) fn value(self) -> Value {
        Value::Object(self.value)
    }
}
