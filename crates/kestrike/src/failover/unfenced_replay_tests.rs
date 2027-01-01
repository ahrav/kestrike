//! The replay checks two directed traces from `quint/unfenced.qnt` against `Reconciler::seal`,
//! `Reconciler::flip_to` and the fresh acquisition, from the model's host loss on.
//!
//! The step's read of the shard, its first page read and the write-back of its receipt are three steps of the model, and
//! with its seal they are one call of `Reconciler::seal`; the first owner's attempt is one `Fresh::run`. The replay
//! compares the page's fence, its count of entries and its version, the generation, the attempts and the flips behind
//! each action that it drives, those that the hooks run inside an acquisition among them. An owner's own acquisition is
//! compared at the end of its `Fresh::run`. That holds for the two compared histories alone.

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::*;

const MODELS: [(&str, &[u8]); 2] = [
    (
        "model_sha256",
        include_bytes!("../../../../quint/unfenced.qnt"),
    ),
    ("loss_sha256", include_bytes!("../../../../quint/loss.qnt")),
];
const TRACES: [(&str, &str); 2] = [
    (
        "loss-unfenced-run-whole",
        include_str!("unfenced_replay_fixtures/run_whole.itf.json"),
    ),
    (
        "loss-unfenced-run-refused-flip-retried",
        include_str!("unfenced_replay_fixtures/run_refused_flip_retried.itf.json"),
    ),
];
const LOSS: &str = "lossHostLoss(1)";

fn plain(value: &mut Value) {
    match value {
        Value::Object(map) if map.contains_key("#bigint") => {
            *value = map["#bigint"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
                .into();
        }
        Value::Object(map) if map.contains_key("#set") => {
            *value = map["#set"].take();
            plain(value);
        }
        Value::Object(map) if map.contains_key("#map") => {
            let pairs = map["#map"].take();
            let key = |key: &Value| match key["#bigint"].as_str().or(key.as_str()) {
                Some(key) => key.to_owned(),
                None => key.to_string(),
            };
            let entry = |pair: &Value| (key(&pair[0]), pair[1].clone());
            *value = Value::Object(pairs.as_array().unwrap().iter().map(entry).collect());
            plain(value);
        }
        Value::Object(map) => map.values_mut().for_each(plain),
        Value::Array(list) => list.iter_mut().for_each(plain),
        _ => {}
    }
}

fn states(case: &str, mut trace: Value) -> Vec<Value> {
    let meta = trace["#meta"]["replay"].clone();
    assert_eq!(meta["case"], case);
    for (member, model) in MODELS {
        let digest: String = (Sha256::digest(model).iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(meta[member], digest, "{case}: {member}");
    }
    let recipe = meta["recipe"].as_array().unwrap();
    let lost = recipe.iter().position(|action| action == LOSS).unwrap();
    let mut states = trace["states"].take();
    assert_eq!(states.as_array().unwrap().len(), recipe.len() + 1, "{case}");
    plain(&mut states);
    states.as_array().unwrap()[lost + 1..].to_vec()
}

fn fence_of(model: u64) -> u64 {
    match model {
        0 => 0,
        model => ((model / 8 + 1) << 32) | (model % 8),
    }
}

struct Note<'s> {
    who: (&'s str, u64),
    pc: &'s str,
    res: &'s str,
}

fn note(state: &Value) -> Note<'_> {
    let note = &state["ex"]["note"];
    let text = |member: &str| note[member].as_str().unwrap();
    Note {
        who: (text("act"), note["who"].as_u64().unwrap()),
        pc: text("pc"),
        res: text("res"),
    }
}

struct Side {
    store: Shared,
    plane: Plane,
    kept: Option<Displacement>,
    base: (u64, u64),
    flips: usize,
    fault: Option<String>,
}

impl Side {
    fn agrees(&mut self, state: &Value) {
        let at = &state["ex"]["note"];
        let (ex, record) = (&state["ex"], &state["unfenced::L::st"]["shards"]["1"]);
        let page = page_now(&self.store);
        let number = |value: &Value| value.as_u64().unwrap();
        let now = shard_now(&self.store);
        let own = number(&ex["ten"]["g"]) == number(&record["g"]);
        let attempts = if own { number(&ex["ten"]["e"]) } else { 0 };
        let compared = [
            ("fence", page.fence, fence_of(number(&ex["page"]["fence"]))),
            (
                "entries",
                decode_entries(&page.entries).unwrap().len() as u64,
                ex["page"]["entries"].as_array().unwrap().len() as u64,
            ),
            (
                "page version",
                versions(&self.store)[1] - self.base.0,
                number(&ex["page"]["ver"]) - self.base.1,
            ),
            ("generation", now.generation.get(), number(&record["g"]) + 1),
            ("attempts", u64::from(now.attempts), attempts),
            (
                "flips",
                self.flips as u64,
                ex["exits"].as_array().unwrap().len() as u64,
            ),
        ];
        for (name, stored, modeled) in compared {
            if stored != modeled {
                let fault = format!("{name} stored {stored}, modeled {modeled} at {at}");
                self.fault.get_or_insert(fault);
            }
        }
    }

    fn step(&mut self, state: &Value) {
        let Note { who, pc, res } = note(state);
        let next = state["ex"]["loops"][who.1.to_string()]["pc"].as_str();
        match (who, pc, res) {
            (("owner", 1), "cover", "ok") => {
                let mut old = client(&self.store);
                let page = old.read::<CoveragePage>(page_key()).unwrap();
                let covered = CoveragePage {
                    entries: encode_entries(&[entry(OLD)]),
                    ..page.value().clone()
                };
                old.replace(&page, covered).unwrap();
            }
            (("owner", 1), ..) | (("loop", _), "idle" | "shard" | "detach", "" | "begin") => {}
            (("loop", _), "page", "") if next == Some("back") => {}
            (("loop", _), "back", "") => {}
            (("loop", _), "page", "") | (("loop", _), "seal", "ok") => {
                assert_eq!(seal(&self.store), Ok(PageZero::Sealed));
            }
            (("leave", 2), ..) => {
                self.plane.listed.remove(&holder().volume);
            }
            (("loop", _), "first" | "second", "") => {
                assert_eq!(self.plane.attachments(&holder().volume), Ok(Vec::new()));
            }
            (("loop", _), "again", "") => self.kept = Some(witness(&self.store).unwrap()),
            (("loop", _), "flip", "ok") => {
                flips(&self.store, &self.kept.take().unwrap());
                self.flips += 1;
            }
            (("loop", _), "flip", "condition") => {
                let refused = flip(&self.store, &self.kept.take().unwrap());
                assert_eq!(refused, Err(ReconcileError::Stale));
            }
            other => panic!("the replay has no step for {other:?}"),
        }
        self.agrees(state);
    }
}

fn played(states: &[Value], side: &Rc<RefCell<Side>>) -> Box<dyn FnOnce()> {
    let (states, side) = (states.to_vec(), side.clone());
    Box::new(move || {
        states
            .iter()
            .for_each(|state| side.borrow_mut().step(state))
    })
}

fn replay(case: &str, trace: Value) -> Result<(), String> {
    let states = states(case, trace);
    let (store, _raised) = replaced();
    use crate::storage::store::{Tracked, Write};
    let uncovered = CoveragePage {
        entries: encode_entries(&[]),
        ..page_now(&store)
    };
    let expect = store.0.borrow().current(&page_key()).unwrap().version;
    let value = uncovered.encoded(&page_key()).unwrap();
    let planted = store
        .clone()
        .write(&page_key(), &Write::Exact { expect, value });
    assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
    let base = (
        versions(&store)[1],
        states[0]["ex"]["page"]["ver"].as_u64().unwrap(),
    );
    let side = Rc::new(RefCell::new(Side {
        store: store.clone(),
        plane: plane(),
        kept: None,
        base,
        flips: 0,
        fault: None,
    }));
    let mut host = Host::new();
    let mut successor = None;
    let of = |state: &Value, who: u64| note(state).who == ("owner", who);
    let mut at = 0;
    while at < states.len() {
        if let Some(fault) = side.borrow_mut().fault.take() {
            return Err(fault);
        }
        let state = &states[at];
        if of(state, 2) {
            let rests = |state: &Value| {
                matches!(
                    state["ex"]["owners"]["2"]["pc"].as_str(),
                    Some("idle" | "out")
                )
            };
            let ends = |state: &Value| of(state, 2) && rests(state);
            let bumps = |state: &Value| of(state, 2) && note(state).pc == "bump";
            let end = at
                + states[at..]
                    .iter()
                    .position(ends)
                    .expect("an ended attempt");
            let bump = at + states[at..end].iter().position(bumps).expect("a bump");
            let others = |from: usize, to: usize| {
                let own = states[from..to].iter().filter(|state| !of(state, 2));
                own.cloned().collect::<Vec<_>>()
            };
            let ahead = played(&others(at, bump), &side);
            host.card.on = Some(("host", played(&others(bump, end), &side)));
            let hook = hooked(&store, Key::Shard(shard()), Point::BeforeWrite, ahead);
            match note(&states[end]).res {
                "newer" => assert_eq!(host.acquire(hook).unwrap_err(), sealed_refusal()),
                "device" => {
                    host.card.fail = Some("report");
                    let refused = host.acquire(hook).unwrap_err();
                    assert!(matches!(refused.check, Check::Report(_)), "{refused:?}");
                }
                other => panic!("the replay has no end {other:?} of an attempt"),
            }
            side.borrow_mut().agrees(&states[end]);
            at = end + 1;
        } else if of(state, 3) && successor.is_none() {
            let serves = |state: &Value| state["ex"]["owners"]["3"]["pc"] == "serve";
            at += states[at..]
                .iter()
                .position(serves)
                .expect("a serving successor");
            successor = Some(succeed(&store));
            side.borrow_mut().agrees(&states[at]);
            at += 1;
        } else if of(state, 3) {
            if note(state).pc == "cover" {
                let (owner, _) = successor.as_mut().unwrap();
                assert_eq!(invalidate(&store, owner, LATER), Ok(Progress::Done));
                side.borrow_mut().agrees(state);
            }
            at += 1;
        } else {
            side.borrow_mut().step(state);
            at += 1;
        }
    }
    let last = &states[states.len() - 1]["unfenced::L::st"]["shards"]["1"];
    assert_eq!(last["g"], 3, "{case}: the run ends behind the exit's flip");
    assert_eq!(side.borrow().flips, 1);
    match side.borrow_mut().fault.take() {
        Some(fault) => Err(fault),
        None => Ok(()),
    }
}

#[test]
fn the_model_s_two_directed_runs_replay_against_the_seal_and_the_flip() {
    for (case, text) in TRACES {
        let trace = serde_json::from_str(text).unwrap();
        assert_eq!(replay(case, trace), Ok(()), "{case}");
    }
}

#[test]
fn negative_control_a_trace_whose_seal_is_the_generation_s_own_value_fails_the_replay_at_the_seal()
{
    let (case, text) = TRACES[0];
    let mut trace: Value = serde_json::from_str(text).unwrap();
    let states = trace["states"].as_array_mut().unwrap();
    let sealed = |state: &&mut Value| {
        let note = &state["ex"]["note"];
        note["pc"] == "seal" && note["res"] == "ok"
    };
    let state = states.iter_mut().find(sealed).unwrap();
    assert_eq!(state["ex"]["page"]["fence"]["#bigint"], "24");
    state["ex"]["page"]["fence"]["#bigint"] = "16".into();
    let fault = replay(case, trace).unwrap_err();
    let wanted = "fence stored 17179869184, modeled 12884901888 at ";
    assert!(fault.starts_with(wanted), "{fault}");
}
