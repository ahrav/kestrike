//! The class judgment's cases read the lifted record, the lifted context and the judged evidence
//! from `class_recorded.json`. The lifted pair lifts every owner gate of the recorded context and
//! record, and its check reads [`WIDE_ROWS`]. `world` applies a case's edits to a fresh copy of the
//! record, the context members, the evidence and its identities.

use std::sync::LazyLock;

use super::context_support::{apply, context_of};
use super::{Context, Evidence, LaneEntry, TERMS, Table};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::items;
use crate::text::Text;

/// `WIDE_ROWS` extends [`ROWS`](super::ROWS) by `first_safe_hit` under `safety` and `containment`.
pub(crate) const WIDE_ROWS: Table = &[
    ("retention", &TERMS),
    (
        "progress",
        &[
            "first_safe_hit",
            "full_load_readiness",
            "cold_refill",
            "origin_excess",
            "hit_latency",
            "fill_latency",
            "l_data_ratio",
            "candidate_validation",
            "activation_cpu",
        ],
    ),
    ("conservation", &["peak_ram", "engine_charge"]),
    ("safety", &["first_safe_hit"]),
    ("containment", &["first_safe_hit"]),
];

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("class_recorded.json"))
        .expect("the recorded class judgment is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded class judgment is an object, not {other:?}"),
    }
});

pub(crate) fn recorded() -> &'static Object {
    &RECORDED
}

/// Each case's `ctx` reads [`WIDE_ROWS`].
pub(crate) struct World {
    pub(crate) record: Object,
    pub(crate) ctx: Context,
    pub(crate) evidence: Evidence,
    pub(crate) ids: Object,
}

fn taken(object: &mut Object, key: &str) -> Value {
    object
        .remove(key)
        .unwrap_or_else(|| panic!("the recorded world holds {key}"))
}

fn an_object(value: Value, what: &str) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn text(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        other => panic!("a text, not {other:?}"),
    }
}

/// `lanes` reads an array of lane objects with `job`, `module` and `entry` members, where a `null`
/// module stands for none.
fn lanes(value: &Value) -> Vec<LaneEntry> {
    items(value)
        .iter()
        .map(|lane| {
            let lane = match lane {
                Value::Object(lane) => lane,
                other => panic!("a lane is an object, not {other:?}"),
            };
            let held = |key: &str| {
                lane.get(key)
                    .unwrap_or_else(|| panic!("a lane holds {key}"))
            };
            LaneEntry {
                job: text(held("job")),
                module: match held("module") {
                    Value::Null => None,
                    module => Some(text(module)),
                },
                entry: held("entry").clone(),
            }
        })
        .collect()
}

/// `world` applies `edits` in order, each as [`apply`] reads it, to a fresh copy of the recorded
/// world, an object of the lifted `record` and `ctx` members, the judged `evidence` and its `ids`.
pub(crate) fn world(edits: &[Value]) -> World {
    let mut world = RECORDED
        .get("world")
        .expect("the recorded class judgment holds its world")
        .clone();
    for edit in edits {
        apply(&mut world, items(edit));
    }
    let mut world = an_object(world, "the world");
    let mut ctx = context_of(taken(&mut world, "ctx"));
    ctx.rows = WIDE_ROWS;
    let mut evidence = an_object(taken(&mut world, "evidence"), "the evidence");
    let evidence = Evidence {
        lanes: lanes(&taken(&mut evidence, "lanes")),
        packages: an_object(taken(&mut evidence, "packages"), "the packages"),
        comparisons: an_object(taken(&mut evidence, "comparisons"), "the comparisons"),
        sizing: evidence.remove("sizing"),
    };
    World {
        record: an_object(taken(&mut world, "record"), "the record"),
        ctx,
        evidence,
        ids: an_object(taken(&mut world, "ids"), "the identities"),
    }
}

pub(crate) fn lifted() -> (Object, Context) {
    let World { record, ctx, .. } = world(&[]);
    (record, ctx)
}
