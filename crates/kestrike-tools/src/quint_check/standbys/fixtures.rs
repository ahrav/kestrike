use std::sync::LazyLock;

use super::roots::*;
use super::tables::{RECIPES, RUNS};
use crate::fixtures::{
    self,
    case::{grouped, module},
};
use crate::json::{Integer, Object, Value};
use crate::quint_check::{Declaration, Refusal, Settings, Trace, forms::binding_text};

const DIRECTORY: &str = "crates/kestrike/src/failover/standbys_replay_fixtures";
const DIRECTED_SEED: u64 = 0x5af0;
const SEEDED_STEPS: usize = 24;

struct Spec {
    name: String,
    seed: u64,
    settings: Settings,
    recipe: Vec<&'static str>,
}

type ReplayRecipe = (&'static str, Vec<String>, Option<&'static Settings>);

fn write_backs(op_name: &'static str, lead: &[String]) -> Vec<(&'static str, Vec<String>)> {
    let binder = |requests| op(0, op_name, 1, 3, requests);
    let at_back = chain(&[lead, &binder(2)]);
    let retried = chain(&[&at_back, &acts(&[r#"unknown(0, "lost")"#]), &binder(1)]);
    let name = |what: &str| -> &'static str { format!("{op_name}{what}").leak() };
    let committed = acts(&[r#"unknown(0, "commit")"#]);
    let held = acts(&[r#"unknown(0, "hold")"#, "deliver"]);
    let bumped = acts(&["bump(1)", "request(0)"]);
    vec![
        (name("BackUnknownCommitted"), chain(&[&at_back, &committed])),
        (
            name("BackUnknownLost"),
            chain(&[&at_back, &acts(&[r#"unknown(0, "lost")"#])]),
        ),
        (name("BackHeldDelivered"), chain(&[&at_back, &held])),
        (
            name("BackHeldRefused"),
            chain(&[
                &at_back,
                &acts(&[r#"unknown(0, "hold")"#, "bump(1)", "deliver"]),
            ]),
        ),
        (name("BackRefusedAfterBump"), chain(&[&at_back, &bumped])),
        (
            name("RetryBackUnknownCommitted"),
            chain(&[&retried, &committed]),
        ),
        (name("RetryBackHeldDelivered"), chain(&[&retried, &held])),
        (
            name("RetryBackRefusedAfterBump"),
            chain(&[&retried, &bumped]),
        ),
    ]
}

static WRITE_BACKS: LazyLock<Vec<(&'static str, Vec<String>)>> = LazyLock::new(|| {
    let reserved = reserve(0, 1, 3);
    let attached = chain(&[
        &reserved,
        &op(0, "record", 1, 3, 3),
        &acts(&["attachEnds(1, 3, true)"]),
    ]);
    let mut recipes = write_backs("record", &reserved);
    recipes.extend(write_backs("enroll", &attached));
    recipes
});

static REPLAY: LazyLock<Vec<ReplayRecipe>> = LazyLock::new(|| {
    let record = op(0, "record", 1, 3, 3);
    let enroll = op(0, "enroll", 1, 3, 3);
    let reserved = reserve(0, 1, 3);
    let attach = acts(&["attachEnds(1, 3, true)"]);
    let ends = acts(&["endRead(1, 3)", "endWrite(1, 3)"]);
    vec![
        (
            "designationStale",
            chain(&[
                &DESIGNATED,
                &acts(&["takeover(1)"]),
                &op(0, "designate", 1, 2, 1),
            ]),
            None,
        ),
        (
            "designationAsIs",
            chain(&[&DESIGNATED, &op(0, "designate", 1, 2, 2)]),
            None,
        ),
        (
            "designationUnenrolled",
            chain(&[&reserve(0, 2, 1), &op(0, "designate", 2, 1, 2)]),
            None,
        ),
        (
            "reservationExcluded",
            chain(&[
                &STORM_FREED,
                &reserve(0, 2, 2),
                &acts(&[r#"begin(0, "reserve", 3, 2)"#]),
            ]),
            Some(&*S3),
        ),
        (
            "recordUnknownCommitted",
            chain(&[
                &reserved,
                &op(0, "record", 1, 3, 1),
                &acts(&[r#"unknown(0, "commit")"#]),
            ]),
            Some(&*S2E),
        ),
        (
            "recordHeldDelivered",
            chain(&[
                &reserved,
                &op(0, "record", 1, 3, 1),
                &acts(&[r#"unknown(0, "hold")"#, "deliver"]),
            ]),
            Some(&*S2E),
        ),
        (
            "enrollUnknownLost",
            chain(&[
                &reserved,
                &record,
                &attach,
                &op(0, "enroll", 1, 3, 1),
                &acts(&[r#"unknown(0, "lost")"#]),
            ]),
            Some(&*S2E),
        ),
        (
            "enrollConditionLost",
            chain(&[
                &reserved,
                &record,
                &attach,
                &acts(&[
                    r#"begin(0, "enroll", 1, 3)"#,
                    r#"begin(1, "enroll", 1, 3)"#,
                    "request(0)",
                    "request(1)",
                    "request(0)",
                    "request(1)",
                ]),
            ]),
            Some(&*S2E),
        ),
        ("releaseAbsent", op(0, "release", 1, 1, 0), None),
        (
            "occupiedRefusesHeadroom",
            chain(&[&acts(&["occupy(3)"]), &op(0, "reserve", 1, 3, 2)]),
            Some(&*S2H),
        ),
        (
            "releaseKeptStandby",
            chain(&[
                &DESIGNATED,
                &acts(&["bump(1)", "suspect(1, 2)"]),
                &op(1, "release", 1, 1, 2),
            ]),
            None,
        ),
        (
            "designationStaleByAttempt",
            chain(&[&RESERVED, &acts(&["bump(1)"]), &op(0, "designate", 1, 2, 1)]),
            None,
        ),
        (
            "designationStaleByGeneration",
            chain(&[
                &DESIGNATED,
                &acts(&[
                    r#"begin(0, "designate", 1, 2)"#,
                    "takeover(1)",
                    "flip(1, 1)",
                    "fresh(1)",
                    "request(0)",
                ]),
            ]),
            None,
        ),
        (
            "reserveIneligibleUnacquired",
            chain(&[&acts(&["flip(1, 3)"]), &op(0, "reserve", 1, 2, 2)]),
            None,
        ),
        (
            "releaseHeldDelivered",
            chain(&[
                &RESERVED,
                &acts(&["bump(1)", "lose(2)", "learn(1, 2)"]),
                &op(1, "release", 1, 1, 2),
                &acts(&[r#"unknown(1, "hold")"#, "deliver"]),
            ]),
            None,
        ),
        (
            "endRecordedAttach",
            chain(&[&reserved, &record, &ends]),
            Some(&*S2E),
        ),
        (
            "endEnrolledAttach",
            chain(&[&reserved, &record, &attach, &enroll, &ends]),
            Some(&*S2E),
        ),
        (
            "endFailedAttach",
            chain(&[
                &reserved,
                &record,
                &acts(&[
                    "attachEnds(1, 3, false)",
                    "endRead(1, 3)",
                    "bump(1)",
                    "endWrite(1, 3)",
                ]),
            ]),
            Some(&*S2E),
        ),
        // Host 3 is named behind the decision of its end. The loop reclaims its ended attach, and host 3 attaches
        // and enrolls again under the name.
        (
            "endedStandbyAttachesAgain",
            chain(&[
                &reserved,
                &record,
                &attach,
                &enroll,
                &acts(&["endRead(1, 3)"]),
                &designate(0, 1, 3),
                &acts(&["endWrite(1, 3)", "standbyReclaim(1, 3)"]),
                &record,
                &attach,
                &enroll,
            ]),
            Some(&*S2E),
        ),
        // The end of host 2's attach lands on it as owner beside the enrolled standby 3. The takeover fence detaches
        // and marks host 2, and host 3 takes over.
        (
            "endedOwnerFenced",
            chain(&[&ENDED_OWNER, &acts(&["ownerFence(1)", "takeover(1)"])]),
            None,
        ),
    ]
});

static SPECS: LazyLock<Vec<Spec>> = LazyLock::new(|| {
    let row = |prefix, name, recipe: &'static [String], instance: Option<&Settings>| Spec {
        name: format!("{prefix}_{name}"),
        seed: DIRECTED_SEED,
        settings: instance.cloned().unwrap_or_default(),
        recipe: recipe.iter().map(String::as_str).collect(),
    };
    // The replay drives the release rule outside the model loop’s stuck bound.
    let runs = RUNS
        .iter()
        .filter(|(name, ..)| *name != "renewedEntryKeptWhileRecording")
        .map(|(name, recipe, _, _, instance)| row("run", name, recipe, instance.as_ref()));
    let recipes = RECIPES
        .iter()
        .map(|(name, recipe, _, instance)| row("recipe", name, recipe, instance.as_ref()));
    let replays = REPLAY
        .iter()
        .map(|(name, recipe, instance)| row("replay", name, recipe, *instance));
    let write_backs = WRITE_BACKS
        .iter()
        .map(|(name, recipe)| row("replay", name, recipe, Some(&*S2E)));
    // Seeds 5b03, 5b33 and 5b34 repeat the states of 5b00, 5b30 and 5b31.
    let seeded = [
        (
            Settings::default(),
            (0x5b00..0x5b11)
                .filter(|n| *n != 0x5b03)
                .collect::<Vec<_>>(),
        ),
        (S2H.clone(), (0x5b20..0x5b28).collect()),
        (
            S3.clone(),
            (0x5b30..0x5b3a)
                .filter(|n| !matches!(*n, 0x5b33 | 0x5b34))
                .collect(),
        ),
    ]
    .into_iter()
    .flat_map(|(settings, seeds)| {
        seeds.into_iter().map(move |seed| Spec {
            name: format!("step_{seed:x}"),
            seed,
            settings: settings.clone(),
            recipe: Vec::new(),
        })
    });
    runs.chain(recipes)
        .chain(replays)
        .chain(write_backs)
        .chain(seeded)
        .collect()
});

impl Spec {
    fn own_fields(&self) -> Vec<(&'static str, Value)> {
        let mut settings = Object::new();
        for (key, value) in self.settings.entries() {
            settings.insert(key.as_str(), Value::String(value.as_str().into()));
        }
        let limit = |name: &str| {
            let value = self
                .settings
                .entries()
                .iter()
                .chain(CONSTANTS.entries())
                .find(|(key, _)| key == name)
                .expect("every instance binds the replay limit")
                .1
                .parse::<usize>()
                .expect("the limit is an integer");
            Value::Integer(Integer::from(value))
        };
        let mut limits = Object::new();
        limits.insert("cap", limit("CAP"));
        limits.insert("attach", limit("ATTACH"));
        vec![
            ("settings", Value::Object(settings)),
            ("limits", Value::Object(limits)),
        ]
    }

    fn steps(&self) -> usize {
        if self.recipe.is_empty() {
            SEEDED_STEPS
        } else {
            self.recipe.len()
        }
    }

    fn fixture(&self) -> Result<Trace, Refusal> {
        let mut record = Object::new();
        for (key, value) in self.own_fields() {
            record.insert(key, value);
        }
        record.insert("seed", Value::String(format!("{:#x}", self.seed).into()));
        record.insert("steps", Value::Integer(Integer::from(self.steps())));
        if !self.recipe.is_empty() {
            record.insert(
                "recipe",
                Value::Array(
                    self.recipe
                        .iter()
                        .map(|&step| Value::String(step.into()))
                        .collect(),
                ),
            );
        }
        Trace::new(&self.name, "standbys.qnt", record)
    }

    fn writer(&'static self) -> fixtures::Trace {
        fixtures::Trace::new(
            self.name.clone(),
            self.seed,
            Some(&self.recipe),
            self.steps(),
            |steps, recipe| {
                let mut settings = CONSTANTS.clone();
                for (key, value) in self.settings.entries() {
                    settings.insert(key.clone(), value.clone());
                }
                settings.insert("BOUND".into(), steps.to_string());
                let bindings = binding_text(&settings);
                module("standbysCase", "standbys", &bindings, &grouped(recipe))
            },
            self.own_fields(),
        )
    }
}

/// Returns the ordered standbys trace inventory and metadata used to bind a replay.
pub fn declaration() -> Result<Declaration, Refusal> {
    Declaration::new(
        DIRECTORY,
        "standbys",
        SPECS.iter().map(Spec::fixture).collect::<Result<_, _>>()?,
    )
}

pub fn traces() -> Vec<fixtures::Trace> {
    SPECS.iter().map(Spec::writer).collect()
}
