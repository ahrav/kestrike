//! Replays committed traces of the buffer-pool model `quint/pool.qnt` against one pool of a heap-backed [`BufferArena`], on one thread.
//!
//! Each model step runs its production call: an acquire or a posting, the end of a handle, a device reference taken as a [`NicHold`], taken raw or taken with the handle's end, a reference returned by a hold's drop or by a raw return, a request for a mutable view, the command table's custody moves, and a posting's completion or unposting.
//! The replay then requires the call's outcome and the buffer it names to equal the step's recorded event, and each buffer's obligation class, incarnation and device reference count, the free stack, the mismatched-return count, the retired count and the ended-hold count to equal the model's state.
//! Model buffer `b` is the pool's buffer `b`, and model incarnation `i` is production incarnation `base + i`: a trace replays with both buffers planted so that the model's last incarnation is `u64::MAX`, and a trace that retires no buffer also replays from incarnation 0.
//! A step on a kept handle, record, posting or hold names its buffer at the incarnation the buffer holds before the call.
//! Each model state must contain exactly two buffer records, ordered by index: 0, then 1.
//!
//! The model's `lent` and `raw` counts are the replay's own holds and outstanding raw references, and its `issued` history stays inside the model, where `safety` checks it as each trace is generated.
//!
//! `plain` takes each number of a trace as an `i64`, from a single-member `#bigint` object whose text parses as an `i64` or from a JSON integer an `i64` represents; every other number makes `replay` fail as `fixture number` before any state replays.
//! If `serde_json::from_str` rejects a number token, `replay` returns the parser's error before checking the model digest or calling `plain`.
//!
//! `bash scripts/tool.sh pool_fixtures --quint QUINT --output DIR` writes the traces with `quint run --mbt`: six directed recipes and six traces of sixteen steps of the model's own `step` under pinned seeds. Each trace names the model's sha256, and a trace of another model text fails before any state replays.
//! The replay is evidence for exactly the schedules these traces record.

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::Value;

use super::super::ledger::EngineBudget;
use super::super::os::HugepageSize;
use super::super::placement::NodeMask;
use super::super::test_platform::TestPlatform;
use super::pool::Held;
use super::{Buffer, BufferArena, BufferConfig, NicHold, PoolKind, PoolSpec, RxPosted};
use crate::replay_trace::{self, Trace, fixtures, n, step_line};

const MODEL: &[u8] = include_bytes!("../../../../../quint/pool.qnt");
/// The model's `step`, whose four choices the replay drives.
const STEP: &str = "  action step = any {acquire, post, some, someRet}";
/// The bodies of `some`, with the choices under it, and of `someRet`, behind each one's name.
const WRAPPED: [(&str, &str); 2] = [
    (
        "some",
        "    nondet b = BUFS.oneOf()
    any {drop(b), lend(b), unlend(b), give(b), handoff(b), view(b), store(b), restore(b), detach(b), discard(b), complete(b),
      unpost(b)}",
    ),
    (
        "someRet",
        "    nondet b = Set(0, 1, 2).oneOf()
    nondet inc = Set(0, 1, 2, 3).oneOf()
    ret(b, inc)",
    ),
];
const STATE: &str = "poolCase::pool::st";
const KIND: PoolKind = PoolKind::ReadResponse;
const LEN: u32 = 4096;
/// The model's last incarnation.
const MODEL_MAX: u64 = 3;
/// The base that puts the model's last incarnation on `u64::MAX`.
const PLANTED: u64 = u64::MAX - MODEL_MAX;
/// The model's obligation classes in the order of the pool's census.
const CLASSES: [&str; 7] = [
    "Free",
    "App",
    "Storage",
    "Quarantined",
    "Posted",
    "Nic",
    "Retired",
];

const FIXTURES: [(&str, &str); 12] = fixtures!["pool_replay_fixtures";
    "heldThroughDrop",
    "olderIncarnation",
    "retire",
    "quarantine",
    "posting",
    "exhausted",
    "step_a",
    "step_b",
    "step_c",
    "step_d",
    "step_e",
    "step_f",
];

/// How the replay maps a model step to production calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    /// Every model action runs its production call.
    Faithful,
    /// A matched raw return runs nothing, so the device keeps its reference.
    ReturnDropped,
    /// A mismatched return to buffer 0 or 1 names the buffer's current incarnation.
    StaleNamesCurrent,
    /// The model's `drop` forgets the handle and releases nothing.
    DropForgotten,
}

/// The handles, custody records, postings and holds the replay keeps for the pool's two buffers.
#[derive(Default)]
struct Kept<'a> {
    handles: [Option<Buffer<'a>>; 2],
    stored: [Option<Held<'a>>; 2],
    posted: [Option<RxPosted<'a>>; 2],
    lent: [Vec<NicHold<'a>>; 2],
}

/// Replays one trace with model incarnation `i` as production incarnation `base + i` and returns the `(action, outcome)` of every state, `init` first.
///
/// # Errors
///
/// The replay reports an error when a step on a kept handle, record, posting or hold names an incarnation that differs from the buffer's pre-call incarnation. Each model state must contain exactly two buffer records, ordered by index: 0, then 1.
///
/// A matched `ret` requires an outstanding raw reference beyond those owned by `kept.lent`.
///
/// A trace that fails to parse or whose model digest or length is wrong; a step that names a handle, record, posting or hold the replay does not keep; otherwise the first step whose action name, outcome, named buffer and incarnation, buffer classes and incarnations, reference counts, free stack or counters differ from the model's state, named with its index.
///
/// A `ret` whose buffer number does not fit a `u32` pool index fails before its call.
///
/// Replay rejects a `someRet` buffer outside `0..=2` at the `ret` state. A negative incarnation passes the range check when its sum with the base fits in `u64`.
///
/// A trace number that `plain` cannot take as an `i64` fails the trace as `fixture number` before any state replays.
/// If `serde_json::from_str` rejects a number token, `replay` returns the parser's error before checking the model digest or calling `plain`.
///
/// `replay` requires state 0 to record `init`, and the sum of the base and each incarnation that a state's event or buffer records to fit a `u64`; on failure the error names the state.
///
/// # Panics
///
/// `replay` panics if a field read by `n` is missing or has a non-integer value, or if `as_i64` returns `None` for a model `stack` entry. A `drop`, `lend`, `give`, `unlend`, `handoff`, `view`, `store`, `restore`, `detach`, `discard`, `complete` or `unpost` panics for a buffer number outside `0..=1`. `view` catches panics from `bytes_mut`; `replay` propagates other production-call panics.
fn replay(json: &str, base: u64, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let Trace { states, .. } = replay_trace::opened::<i64>(json, MODEL, "pool")?;
    let pools = [PoolSpec {
        kind: KIND,
        count: 2,
        buffer_len: LEN,
    }];
    let validated = BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: NodeMask::from_nodes(&[0]).unwrap(),
        pools: &pools,
    }
    .validate()
    .unwrap();
    let arena = BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap();
    let pools = arena.pools();
    for index in 0..2 {
        pools.set_incarnation(KIND, index, base);
    }
    let mut kept = Kept::default();
    let mut counts = Vec::new();
    let mut reached = Vec::new();
    let planted = |inc: i64| base.checked_add_signed(inc);
    for (i, state) in states.iter().enumerate() {
        let model = &state[STATE];
        let ev = &model["ev"];
        let (act, res) = (
            ev["act"].as_str().ok_or("event action")?,
            ev["res"].as_str().ok_or("event outcome")?,
        );
        if i == 0 && act != "init" {
            return Err(format!("action 0: the trace starts at {act}, not at init"));
        }
        // A trace of the model's `step` names the action, or `someRet`, which draws a raw return's arguments.
        let taken = state["mbt::actionTaken"].as_str().ok_or("action taken")?;
        if taken != act && (taken, act) != ("someRet", "ret") {
            return Err(format!("action {i}: the event names another action"));
        }
        let (b, inc) = (n::<i64>(ev, "buf"), n::<i64>(ev, "inc"));
        let incarnation =
            planted(inc).ok_or_else(|| format!("{act} at {i}: incarnation {inc} overflows"))?;
        let at = b as usize;
        let missing = |what: &str| format!("premise at {i}: no {what} for buffer {b}");
        // A step on a kept handle, record, posting or hold names its buffer at the incarnation the buffer holds before the call.
        let before = pools.snapshot(KIND).get(at).map(|record| record.1);
        if !matches!(act, "acquire" | "post" | "ret")
            && let Some(before) = before.filter(|before| *before != incarnation)
        {
            return Err(format!(
                "{act} at {i}: buffer {b} at {}",
                before.wrapping_sub(base)
            ));
        }
        // The buffer and incarnation a step's production call named, where the call names one.
        let mut named = None;
        let outcome: String = match act {
            "init" if i == 0 => String::new(),
            "acquire" => match arena.acquire(KIND) {
                Ok(buffer) => {
                    let (index, current) = buffer.identity();
                    named = Some((i64::from(index), current));
                    if kept.handles[index as usize].replace(buffer).is_some() {
                        return Err(format!("acquire at {i}: buffer {index} has a handle"));
                    }
                    String::new()
                }
                Err(_) => "Exhausted".into(),
            },
            "post" => match arena.post(KIND) {
                Ok(posting) => {
                    let index = posting
                        .offset()
                        .checked_sub(validated.start(KIND))
                        .map(|bytes| bytes / LEN as usize)
                        .filter(|index| *index < kept.posted.len())
                        .ok_or(format!("post at {i}: a posting outside the pool"))?;
                    named = Some((index as i64, pools.snapshot(KIND)[index].1));
                    if kept.posted[index].replace(posting).is_some() {
                        return Err(format!("post at {i}: buffer {index} has a posting"));
                    }
                    String::new()
                }
                Err(_) => "Exhausted".into(),
            },
            "drop" => {
                let handle = kept.handles[at].take().ok_or_else(|| missing("handle"))?;
                if driver == Driver::DropForgotten {
                    std::mem::forget(handle);
                } else {
                    drop(handle);
                }
                String::new()
            }
            "lend" | "give" => {
                let handle = kept.handles[at].as_ref().ok_or_else(|| missing("handle"))?;
                let hold = handle
                    .source(0..LEN as usize)
                    .ok_or("source range")?
                    .hold()
                    .map_err(|error| format!("{act} at {i}: {error:?}"))?;
                let (_, index, current) = if act == "lend" {
                    let identity = hold.identity();
                    kept.lent[at].push(hold);
                    identity
                } else {
                    hold.into_raw()
                };
                named = Some((i64::from(index), current));
                String::new()
            }
            "unlend" => {
                drop(kept.lent[at].pop().ok_or_else(|| missing("hold"))?);
                String::new()
            }
            "handoff" => {
                let handle = kept.handles[at].take().ok_or_else(|| missing("handle"))?;
                let (_, index, current) = handle
                    .into_device()
                    .map_err(|(_, error)| format!("handoff at {i}: {error:?}"))?;
                named = Some((i64::from(index), current));
                String::new()
            }
            "ret" if driver == Driver::ReturnDropped && res == "Matched" => res.into(),
            "ret" => {
                // For `b` in `0..2`, `nic_return` targets the record the reference check reads. Indices `2..=u32::MAX` remain outside the pool.
                let index = u32::try_from(b)
                    .map_err(|_| format!("ret at {i}: buffer {b} does not fit a pool index"))?;
                if taken == "someRet" && !(0..=2).contains(&b) {
                    return Err(format!("ret at {i}: the model's step draws no buffer {b}"));
                }
                let sent = match before {
                    Some(current) if driver == Driver::StaleNamesCurrent && res == "Mismatched" => {
                        current
                    }
                    _ => incarnation,
                };
                if before == Some(sent) {
                    pools.device_counts_into(KIND, &mut counts);
                    let (references, holds) = (usize::from(counts[at]), kept.lent[at].len());
                    if (1..=holds).contains(&references) {
                        return Err(format!(
                            "ret at {i}: buffer {b} has {references} references and {holds} kept holds"
                        ));
                    }
                }
                // SAFETY: a return names a live reference when it names the buffer's current incarnation while the buffer's count is positive, and the check above passes such a return only when the count exceeds the holds in `kept.lent`. The replay takes every device reference of this pool with `hold` and keeps the hold, hands it over with `into_raw`, or hands it over with `into_device`, so a count above the kept holds is a handed-over reference the device has yet to return, and this call is that reference's only return.
                if unsafe { arena.nic_return(KIND, index, sent) } {
                    "Matched".into()
                } else {
                    "Mismatched".into()
                }
            }
            "view" => {
                let handle = kept.handles[at].as_mut().ok_or_else(|| missing("handle"))?;
                let viewed = catch_unwind(AssertUnwindSafe(|| {
                    handle.bytes_mut();
                }));
                if viewed.is_ok() { "Viewed" } else { "Refused" }.into()
            }
            "store" => {
                let handle = kept.handles[at].take().ok_or_else(|| missing("handle"))?;
                kept.stored[at] = Some(handle.into_storage());
                String::new()
            }
            "restore" => {
                let held = kept.stored[at].take().ok_or_else(|| missing("record"))?;
                kept.handles[at] = Some(held.into_buffer(pools));
                String::new()
            }
            "detach" => {
                kept.stored[at]
                    .as_ref()
                    .ok_or_else(|| missing("record"))?
                    .detach(pools);
                String::new()
            }
            "discard" => {
                kept.stored[at]
                    .take()
                    .ok_or_else(|| missing("record"))?
                    .free(pools);
                String::new()
            }
            "complete" => {
                let posting = kept.posted[at].take().ok_or_else(|| missing("posting"))?;
                // SAFETY: no device ever received the posting's address, so nothing else reaches the buffer's bytes.
                kept.handles[at] = Some(unsafe { posting.complete() });
                String::new()
            }
            "unpost" => {
                let posting = kept.posted[at].take().ok_or_else(|| missing("posting"))?;
                // SAFETY: no device ever received the posting's address.
                unsafe { posting.unpost() };
                String::new()
            }
            action => return Err(format!("action {i}: unknown action {action}")),
        };
        if outcome != res {
            return Err(format!("{act} at {i}: {outcome}, recorded {res}"));
        }
        if named.is_some_and(|named| named != (b, incarnation)) {
            return Err(format!("{act} at {i}: named {named:?}"));
        }
        let snapshot = pools.snapshot(KIND);
        pools.device_counts_into(KIND, &mut counts);
        let rows = model["bufs"]["#map"].as_array().ok_or("model buffers")?;
        let indices: Vec<Option<u64>> = rows.iter().map(|row| row[0].as_u64()).collect();
        if indices != [Some(0), Some(1)] {
            return Err(format!("buffers at {i}: the model names {indices:?}"));
        }
        for (index, row) in rows.iter().enumerate() {
            let buffer = &row[1];
            let class = CLASSES
                .iter()
                .position(|class| buffer["set"] == *class)
                .ok_or("buffer class")?;
            let inc = n::<i64>(buffer, "inc");
            let expected = (
                class,
                planted(inc)
                    .ok_or_else(|| format!("buffer {index} at {i}: incarnation {inc} overflows"))?,
                n::<i64>(buffer, "nic"),
            );
            let seen = (
                snapshot[index].0,
                snapshot[index].1,
                i64::from(counts[index]),
            );
            if seen != expected {
                return Err(format!(
                    "buffer {index} at {i}: {} at {} with {} references",
                    CLASSES[seen.0],
                    seen.1.wrapping_sub(base),
                    seen.2
                ));
            }
        }
        let stack: Vec<i64> = pools.free_stack(KIND).into_iter().map(i64::from).collect();
        let expected: Vec<i64> = model["stack"]
            .as_array()
            .ok_or("free stack")?
            .iter()
            .map(|index| index.as_i64().unwrap())
            .collect();
        if stack != expected {
            return Err(format!("free stack at {i}: {stack:?}"));
        }
        let report = arena.report(KIND);
        let counters = (
            report.mismatched as i64,
            i64::from(report.retired),
            pools.holds_ended(KIND) as i64,
        );
        if counters
            != (
                n::<i64>(model, "mismatched"),
                n::<i64>(model, "retired"),
                n::<i64>(model, "ended"),
            )
        {
            return Err(format!("counters at {i}: {counters:?}"));
        }
        reached.push((act.to_owned(), res.to_owned()));
    }
    Ok(reached)
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

/// Whether a state of the trace holds a buffer in the model's class `Retired`, which only planted incarnations reach.
///
/// # Panics
///
/// If the text is no JSON or holds no `states` array, or if a state it reads, each one up to the first that holds such a buffer, holds no array of buffer rows.
fn retires(json: &str) -> bool {
    let trace: Value = serde_json::from_str(json).unwrap();
    trace["states"].as_array().unwrap().iter().any(|state| {
        let rows = state[STATE]["bufs"]["#map"].as_array().unwrap();
        rows.iter().any(|row| row[1]["set"] == "Retired")
    })
}

#[test]
fn committed_pool_traces_replay_and_reach_every_step_choice() {
    let mut reached = BTreeSet::new();
    let mut retiring = Vec::new();
    for (name, json) in FIXTURES {
        let planted = replay(json, PLANTED, Driver::Faithful)
            .unwrap_or_else(|error| panic!("{name}, planted: {error}"));
        if retires(json) {
            retiring.push(name);
        } else {
            assert_eq!(
                replay(json, 0, Driver::Faithful),
                Ok(planted.clone()),
                "{name}, unplanted"
            );
        }
        reached.extend(planted);
    }
    assert_eq!(
        retiring,
        ["retire"],
        "the traces that retire a buffer and so replay from the planted incarnation alone"
    );
    // `init` and every choice of the model's `step`: `acquire`, `post`, each action `some` chooses among and the raw return `someRet` draws.
    let model = std::str::from_utf8(MODEL).unwrap();
    assert_eq!(step_line(model, STEP), Ok(()));
    assert_eq!(
        WRAPPED.map(|body| replay_trace::wrapped_choice(model, body)),
        [Ok(()); WRAPPED.len()]
    );
    let actions: BTreeSet<&str> = reached.iter().map(|(act, _)| act.as_str()).collect();
    assert_eq!(
        actions,
        BTreeSet::from([
            "acquire", "complete", "detach", "discard", "drop", "give", "handoff", "init", "lend",
            "post", "restore", "ret", "store", "unlend", "unpost", "view",
        ])
    );
    let outcomes: BTreeSet<(&str, &str)> = reached
        .iter()
        .filter(|(_, res)| !res.is_empty())
        .map(|(act, res)| (act.as_str(), res.as_str()))
        .collect();
    assert_eq!(
        outcomes,
        BTreeSet::from([
            ("acquire", "Exhausted"),
            ("post", "Exhausted"),
            ("ret", "Matched"),
            ("ret", "Mismatched"),
            ("view", "Refused"),
            ("view", "Viewed"),
        ])
    );
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed
/// declaration in a comment.
#[test]
fn negative_control_a_pool_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// A text of the model that keeps the body of `some` or of `someRet` in a comment or in another action alone, or whose named action holds it twice or with another line, is refused.
#[test]
fn negative_control_a_pool_model_whose_choices_under_some_are_a_comment_is_refused() {
    replay_trace::refuses_a_changed_wrapper(MODEL, &WRAPPED);
}

/// Each wrong driver changes the production side of one model step, and the replay refuses it at the first state the difference shows in: a dropped return through the buffer's reference count at the return's own state, a stale return that names the current incarnation through the return's own outcome, and a forgotten handle through the buffer's class at the drop's own state.
#[test]
fn negative_control_a_wrong_pool_driver_fails_at_the_step_it_changes() {
    // heldThroughDrop: acquire, give(0), give(0), drop(0), acquire, ret(0, 0) at 6.
    assert_eq!(
        replay(fixture("heldThroughDrop"), 0, Driver::ReturnDropped).unwrap_err(),
        "buffer 0 at 6: Nic at 0 with 2 references"
    );
    // olderIncarnation: ..., acquire at 5 takes buffer 0 at incarnation 1, give(0), ret(0, 0) at 7 is mismatched.
    for base in [0, PLANTED] {
        assert_eq!(
            replay(fixture("olderIncarnation"), base, Driver::StaleNamesCurrent).unwrap_err(),
            "ret at 7: Matched, recorded Mismatched"
        );
    }
    // posting: post, complete(0), lend(0), drop(0) at 4, which the model leaves `Nic` and a forgotten handle leaves `App`.
    assert_eq!(
        replay(fixture("posting"), PLANTED, Driver::DropForgotten).unwrap_err(),
        "buffer 0 at 4: App at 0 with 1 references"
    );
}

/// In `posting`, `drop(0)` at state 4 leaves buffer 0's sole device reference in the kept hold. The matched `ret` replaces the `unlend(0)` that releases that hold at state 5.
fn posting_returned(buffer: i64) -> String {
    let mut trace: Value = serde_json::from_str(fixture("posting")).unwrap();
    let state = &mut trace["states"][5];
    state["mbt::actionTaken"] = "ret".into();
    state[STATE]["ev"]["act"] = "ret".into();
    state[STATE]["ev"]["res"] = "Matched".into();
    state[STATE]["ev"]["buf"] = serde_json::json!({ "#bigint": buffer.to_string() });
    trace.to_string()
}

#[test]
fn negative_control_a_raw_return_of_a_held_reference_fails_before_the_call() {
    // A matched `ret` requires an outstanding raw reference beyond those owned by `kept.lent`.
    let trace = posting_returned(0);
    for base in [0, PLANTED] {
        assert_eq!(
            replay(&trace, base, Driver::Faithful),
            Err("ret at 5: buffer 0 has 1 references and 1 kept holds".into())
        );
    }
}

#[test]
fn negative_control_a_raw_return_of_an_oversized_buffer_number_fails_before_the_call() {
    let oversized = [1_i64 << 32, -(1_i64 << 32)];
    let step_c = fixture("step_c");
    for buffer in oversized {
        let mut trace: Value = serde_json::from_str(step_c).unwrap();
        trace["states"][6][STATE]["ev"]["buf"] =
            serde_json::json!({ "#bigint": buffer.to_string() });
        let trace = trace.to_string();
        for base in [0, PLANTED] {
            assert_eq!(
                replay(&trace, base, Driver::Faithful),
                Err(format!(
                    "ret at 6: buffer {buffer} does not fit a pool index"
                )),
                "buffer {buffer} at base {base}"
            );
        }
    }
    for buffer in oversized {
        let trace = posting_returned(buffer);
        for base in [0, PLANTED] {
            assert_eq!(
                replay(&trace, base, Driver::Faithful),
                Err(format!(
                    "ret at 5: buffer {buffer} does not fit a pool index"
                ))
            );
        }
    }
    let largest = posting_returned(i64::from(u32::MAX));
    assert_eq!(
        replay(&largest, 0, Driver::Faithful),
        Err("ret at 5: Mismatched, recorded Matched".into())
    );
}

#[test]
fn negative_control_a_seeded_raw_return_outside_the_models_draw_fails_at_its_state() {
    // State 6 of step_c records a `someRet` of buffer 2 at incarnation 0 with the outcome `Mismatched`.
    let drawn = |field: &str, value: i64| {
        let mut trace: Value = serde_json::from_str(fixture("step_c")).unwrap();
        trace["states"][6][STATE]["ev"][field] =
            serde_json::json!({ "#bigint": value.to_string() });
        replay(&trace.to_string(), 0, Driver::Faithful)
    };
    for buffer in [3, i64::from(u32::MAX)] {
        assert_eq!(
            drawn("buf", buffer),
            Err(format!(
                "ret at 6: the model's step draws no buffer {buffer}"
            ))
        );
    }
    assert!(drawn("buf", 2).is_ok(), "the recorded draw replays");
}

/// A trace altered in one state's recorded field fails at that state, through the comparison that reads the field; a stale model digest or a missing state fails the trace before any state replays.
#[test]
fn negative_control_an_altered_pool_trace_fails_at_the_altered_state() {
    let json = fixture("heldThroughDrop");
    let altered = |at: usize, edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(json).unwrap();
        edit(&mut trace["states"][at]);
        replay(&trace.to_string(), 0, Driver::Faithful).unwrap_err()
    };
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    // State 4 is the drop of a handle whose buffer the device holds twice: the buffer stays off the free stack as `Nic`.
    assert_eq!(
        altered(4, &|state| state[STATE]["bufs"]["#map"][0][1]["set"] =
            "Free".into()),
        "buffer 0 at 4: Nic at 0 with 2 references"
    );
    assert_eq!(
        altered(4, &|state| state[STATE]["stack"] =
            serde_json::json!([number(1), number(0)])),
        "free stack at 4: [1]"
    );
    assert_eq!(
        altered(6, &|state| state[STATE]["ev"]["res"] = "Mismatched".into()),
        "ret at 6: Matched, recorded Mismatched"
    );
    assert_eq!(
        altered(7, &|state| state[STATE]["ended"] = number(0)),
        "counters at 7: (0, 0, 1)"
    );
    assert_eq!(
        altered(8, &|state| state[STATE]["ev"]["inc"] = number(0)),
        "acquire at 8: named Some((0, 1))"
    );
    // State 4's `drop` ends the handle of buffer 0 at incarnation 0.
    assert_eq!(
        altered(4, &|state| state[STATE]["ev"]["inc"] = number(1)),
        "drop at 4: buffer 0 at 0"
    );
    assert_eq!(
        altered(4, &|state| state[STATE]["bufs"]["#map"] =
            serde_json::json!([])),
        "buffers at 4: the model names []"
    );
    assert_eq!(
        altered(3, &|state| state["mbt::actionTaken"] = "lend".into()),
        "action 3: the event names another action"
    );
    let stale = json.replacen(r#""model_sha256":""#, r#""model_sha256":"0"#, 1);
    assert_eq!(
        replay(&stale, 0, Driver::Faithful).unwrap_err(),
        "fixture model digest"
    );
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["states"].as_array_mut().unwrap().pop();
    assert_eq!(
        replay(&trace.to_string(), 0, Driver::Faithful).unwrap_err(),
        "fixture length"
    );
    for steps in [Some((-1).into()), Some(Value::Null), None] {
        let mut trace: Value = serde_json::from_str(json).unwrap();
        trace["states"] = serde_json::json!([]);
        let meta = trace["#meta"]["pool"].as_object_mut().unwrap();
        match steps.clone() {
            Some(steps) => meta.insert("steps".into(), steps),
            None => meta.remove("steps"),
        };
        assert_eq!(
            replay(&trace.to_string(), 0, Driver::Faithful),
            Err("fixture length".into()),
            "{steps:?}"
        );
    }
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["#meta"]["pool"]["steps"] = serde_json::json!({ "#bigint": "x" });
    assert_eq!(
        replay(&trace.to_string(), 0, Driver::Faithful),
        Err("fixture number".into())
    );
}

fn edited(
    name: &str,
    base: u64,
    edit: impl FnOnce(&mut Value),
) -> Result<Vec<(String, String)>, String> {
    replay(
        &replay_trace::edited(fixture(name), edit),
        base,
        Driver::Faithful,
    )
}

/// Whether a trace retires a buffer is read from its buffers' classes. A trace that retires none and holds the word `Retired` in its metadata alone, the trace's own and its last state's, reads as not retiring, the reading on which `committed_pool_traces_replay_and_reach_every_step_choice` replays a trace from incarnation 0 as well. The state's note puts the word into the text of the states, behind `init` and in the last of them, where a search of that text would find it.
#[test]
fn a_trace_that_names_retired_in_its_metadata_alone_reads_as_not_retiring() {
    let mut trace: Value = serde_json::from_str(fixture("heldThroughDrop")).unwrap();
    trace["#meta"]["pool"]["note"] = "Retired".into();
    assert!(
        trace["#meta"].to_string().contains("Retired"),
        "premise: the trace's own metadata holds the word"
    );
    let last = trace["states"].as_array().unwrap().len() - 1;
    assert_ne!(last, 0, "premise: the last state is not `init`");
    trace["states"][last]["#meta"]["note"] = "Retired".into();
    assert!(
        trace["states"][last].to_string().contains("Retired"),
        "premise: the last state's text holds the word"
    );
    assert!(!retires(&trace.to_string()));
    assert!(retires(fixture("retire")));
}

/// A trace that retires no buffer and holds the word `Retired` in a further member of one buffer's record, beside that buffer's class, reads as not retiring: the class alone is read, where a search of a state's record, down to the buffer's own, would find the word. The record is one of the trace's last state, behind `init`.
#[test]
fn a_trace_that_names_retired_beside_a_buffers_class_reads_as_not_retiring() {
    let mut trace: Value = serde_json::from_str(fixture("heldThroughDrop")).unwrap();
    let last = trace["states"].as_array().unwrap().len() - 1;
    assert_ne!(last, 0, "premise: the last state is not `init`");
    let buffer = &mut trace["states"][last][STATE]["bufs"]["#map"][0][1];
    assert_eq!(buffer["set"], "App", "premise: the buffer's class");
    buffer["note"] = "Retired".into();
    assert!(
        buffer.to_string().contains("Retired"),
        "premise: the buffer's record holds the word"
    );
    assert!(!retires(&trace.to_string()));
}

#[test]
fn negative_control_an_incarnation_past_the_last_fails_at_its_state() {
    let number = |value: i64| serde_json::json!({ "#bigint": value.to_string() });
    let event = edited("step_c", PLANTED, |trace| {
        trace["states"][6][STATE]["ev"]["inc"] = number(4);
    });
    assert_eq!(event, Err("ret at 6: incarnation 4 overflows".into()));
    let buffer = edited("heldThroughDrop", PLANTED, |trace| {
        trace["states"][4][STATE]["bufs"]["#map"][0][1]["inc"] = number(4);
    });
    assert_eq!(buffer, Err("buffer 0 at 4: incarnation 4 overflows".into()));
}

#[test]
fn negative_control_a_negative_incarnation_fails_only_where_its_sum_with_the_base_does_not_fit() {
    let returned = |base: u64| {
        edited("step_c", base, |trace| {
            trace["states"][6][STATE]["ev"]["inc"] = serde_json::json!({ "#bigint": "-1" });
        })
    };
    let reached = replay(fixture("step_c"), PLANTED, Driver::Faithful).unwrap();
    assert_eq!(returned(PLANTED), Ok(reached));
    assert_eq!(
        returned(0),
        Err("ret at 6: incarnation -1 overflows".into())
    );
}

#[test]
fn negative_control_a_trace_that_starts_past_init_fails_at_its_first_state() {
    let cut = edited("heldThroughDrop", 0, |trace| {
        let states = trace["states"].as_array_mut().unwrap();
        states.remove(0);
        let steps = states.len() - 1;
        trace["#meta"]["pool"]["steps"] = steps.into();
    });
    assert_eq!(
        cut,
        Err("action 0: the trace starts at acquire, not at init".into())
    );
}

#[test]
fn negative_control_a_number_in_another_form_than_the_models_fails_the_trace() {
    for buffer in [
        serde_json::json!({ "#bigint": "0", "extra": "0" }),
        serde_json::json!({ "#bigint": "9223372036854775808" }),
        serde_json::json!(u64::MAX),
        serde_json::json!(1.5),
    ] {
        let replayed = edited("heldThroughDrop", 0, |trace| {
            trace["states"][2][STATE]["ev"]["buf"] = buffer.clone();
        });
        assert_eq!(replayed, Err("fixture number".into()), "{buffer}");
    }
    // Replay accepts i64::MAX as a fixture number but rejects it as a pool index.
    let largest = edited("step_c", 0, |trace| {
        trace["states"][6][STATE]["ev"]["buf"] =
            serde_json::json!({ "#bigint": i64::MAX.to_string() });
    });
    assert_eq!(
        largest,
        Err("ret at 6: buffer 9223372036854775807 does not fit a pool index".into())
    );
}
