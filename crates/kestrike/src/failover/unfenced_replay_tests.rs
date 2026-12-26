//! The replay checks two directed traces from `quint/unfenced.qnt` against `Reconciler::seal`,
//! `Reconciler::flip_to` and the fresh acquisition, from the model's host loss on.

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

fn states(case: &str, text: &str) -> Vec<Value> {
    let mut trace: Value = serde_json::from_str(text).unwrap();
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
}

impl Side {
    fn agrees(&self, state: &Value) {
        let at = &state["ex"]["note"];
        let (ex, record) = (&state["ex"], &state["unfenced::L::st"]["shards"]["1"]);
        let page = page_now(&self.store);
        let number = |value: &Value| value.as_u64().unwrap();
        assert_eq!(page.fence, fence_of(number(&ex["page"]["fence"])), "{at}");
        let entries = decode_entries(&page.entries).unwrap().len();
        let held = ex["page"]["entries"].as_array().unwrap().len();
        assert_eq!(entries, held, "{at}");
        let moved = versions(&self.store)[1] - self.base.0;
        assert_eq!(moved, number(&ex["page"]["ver"]) - self.base.1, "{at}");
        let now = shard_now(&self.store);
        assert_eq!(now.generation.get(), number(&record["g"]) + 1, "{at}");
        let own = number(&ex["ten"]["g"]) == number(&record["g"]);
        let attempts = if own { number(&ex["ten"]["e"]) } else { 0 };
        assert_eq!(u64::from(now.attempts), attempts, "{at}");
        assert_eq!(self.flips, ex["exits"].as_array().unwrap().len(), "{at}");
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
            (("loop", _), "page", "") if next == Some("seal") => {}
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

fn replay(case: &str, text: &str) {
    let states = states(case, text);
    let (store, _raised) = replaced();
    let mut seed = client(&store);
    let page = seed.read::<CoveragePage>(page_key()).unwrap();
    let uncovered = CoveragePage {
        entries: encode_entries(&[]),
        ..page.value().clone()
    };
    seed.replace(&page, uncovered).unwrap();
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
    }));
    let mut host = Host::new();
    let mut successor = None;
    let of = |state: &Value, who: u64| note(state).who == ("owner", who);
    let mut at = 0;
    while at < states.len() {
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
                    assert!(host.acquire(hook).is_err());
                }
                other => panic!("the replay has no end {other:?} of an attempt"),
            }
            side.borrow().agrees(&states[end]);
            at = end + 1;
        } else if of(state, 3) && successor.is_none() {
            let serves = |state: &Value| state["ex"]["owners"]["3"]["pc"] == "serve";
            at += states[at..]
                .iter()
                .position(serves)
                .expect("a serving successor");
            successor = Some(succeed(&store));
            side.borrow().agrees(&states[at]);
            at += 1;
        } else if of(state, 3) {
            if note(state).pc == "cover" {
                let (owner, _) = successor.as_mut().unwrap();
                assert_eq!(invalidate(&store, owner, LATER), Ok(Progress::Done));
                side.borrow().agrees(state);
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
}

#[test]
fn the_model_s_two_directed_runs_replay_against_the_seal_and_the_flip() {
    for (case, text) in TRACES {
        replay(case, text);
    }
}
