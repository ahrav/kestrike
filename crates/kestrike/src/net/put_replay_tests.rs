//! Replays committed traces of the PUT owner model `quint/put.qnt` against the
//! owner, its storage and the simulated disk and links of the `put_tests`
//! scene, on one thread. The scene's disk reports two queue pairs, so the fill
//! submits one header-page write and two payload writes.
//!
//! Each model step runs its production input: a BEGIN, PREPARE, DATA or CANCEL
//! frame of peer 1, a DATA frame whose body differs from the credited one, an
//! invalidation of the key, the terminal of one of the upload's three write
//! commands, or a successor upload of the same key from peer 0 and its one
//! write's terminal. The model's `lend` runs the fragment's DATA frame, and a
//! true `check` is a model-only step. The replay holds every write command at its submission
//! and ends it only at the model's terminal step, as written or as a device
//! error. Each trace starts on a fresh scene, which stands for state 0: the
//! result `reached` labels state 0 `init`, and the checks start at state 1.
//! After every step the replay requires the replies' projection (each reply's kind, a READY's grant, an ACK's base, an error's status) of what the owner sent each
//! peer, the owner's live upload count, the device's outstanding commands and
//! the key's visibility to match the model state. At the DATA where the
//! model submits the three ranges, the replay attributes the upload's three
//! write commands to their ranges by device offset. After every step the replay derives each
//! range's state from the device's capture and requires the recorded state
//! to match it: `none` while the range has no attributed command,
//! `submitted` while the command is outstanding, `written` once the capture
//! shows the command delivered with `success` true, and `failed` once it
//! shows the command delivered with `success` false. At a
//! trace's end it reads the key back and requires the bytes of the upload the
//! model published. Range 0 writes the header page to the extent's first
//! 4,096-byte unit. Range 1 is the payload write at the next unit and range 2
//! the payload write after it. The replay requires the submission order the
//! model records.
//!
//! The owner checks a DATA frame's body ahead of its credit. `replay` returns
//! `false check at <state>` for a trace that records a false check, before any
//! state replays, and `owed check at <state>` at the first state that records a
//! submitted payload range beside an owed check; [`LENT_AHEAD`] lists those
//! committed traces with their refusals.
//!
//! `plain` takes each number of a trace as a `u64`, from a single-member `#bigint` object whose text parses as a `u64` or from a JSON integer a `u64` represents; once the trace parses and names the model's digest, every other number makes `replay` fail as `fixture number` before any state replays.
//! If `serde_json::from_str` rejects a number token, `replay` returns the parser's error before checking the model digest or calling `plain`.
//!
//! The model's revoked upload ends `Contended` at a new fragment only when
//! the fragment extends the cumulative base, which is when the owner hands
//! payload to the fill; a fragment behind a missing one is credited and
//! acknowledged like any other. The traces `revoked_behind_base` and
//! `revoked_behind_base_failed` hold that schedule.

use std::cell::RefCell;
use std::collections::BTreeSet;

use serde_json::Value;

use super::adapters::boundary;
use super::frame::{Header, Kind, Status};
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, cancel, error, prepare, request, scene};
use crate::oracle::BoundaryEvent;
use crate::replay_trace::{self, Trace, fixtures};
use crate::storage::device::sim::{Captured, Fault};
use crate::storage::owner_fixture::write_tokens;
use crate::storage::{CommandToken, DeviceStatus, IO_UNIT, WorkBudget};

const MODEL: &[u8] = include_bytes!("../../../../quint/put.qnt");
const STATE: &str = "putCase::put::st";
/// The key every trace uploads.
const NAME: u8 = 5;
/// The states `quint/put.qnt` gives a range in `ws`.
const RANGE_STATES: [&str; 4] = ["none", "submitted", "written", "failed"];
/// The values of the model's `stage`.
const STAGES: [&str; 5] = ["idle", "authority", "ready", "draining", "ended"];
/// The values of the model's `succ`.
const SUCCESSORS: [&str; 4] = ["none", "writing", "published", "failed"];

const FIXTURES: [(&str, &str); 25] = fixtures!["put_replay_fixtures";
    "published",
    "out_of_order",
    "header_first_published",
    "header_first_failed_payload",
    "successor",
    "failed_header",
    "failed_payload",
    "cancel_draining",
    "cancel_authority",
    "conflict_ended",
    "conflict_draining",
    "revoked_at_data",
    "revoked_failed",
    "revoked_at_completion",
    "revoked_behind_base",
    "revoked_behind_base_failed",
    "lent_checked_ahead",
    "lent_published",
    "lent_refuted_draining",
    "lent_refuted_behind_written",
    "lent_refuted_ended",
    "lent_failed_payload",
    "step_a",
    "step_b",
    "step_c",
];

/// How the replay maps a model step to production inputs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    /// Every model step runs its production input.
    Faithful,
    /// A terminal the model records as failed completes as written.
    FaultDropped,
    /// The model's invalidation runs nothing.
    InvalidateDropped,
    /// Write commands stay unheld, so the disk ends them at its next tick.
    HoldDropped,
    /// The disk reports one queue pair.
    OnePair,
    /// The terminal of range 1 ends the header's command and the terminal of range 0 ends range 1's command.
    HeaderForPayload,
    /// A true check sends the fragment's DATA frame.
    CheckResends,
    /// The replay runs a trace that records a false check or a payload range submitted beside an owed check.
    Unrefused,
}

/// The model's `ws`: the state of ranges 0, 1 and 2.
///
/// # Errors
///
/// `ws` must be an object whose one member, `#map`, holds an array with one `[key, state]` pair for each of the three keys, 0, 1 and 2, and each `state` must belong to [`RANGE_STATES`]. On failure, the error names `ws` and the malformed value, row or key, or the missing or repeated key.
fn ranges(model: &Value) -> Result<[&str; 3], String> {
    let rows = model["ws"]
        .as_object()
        .filter(|ws| ws.len() == 1)
        .and_then(|ws| ws.get("#map"))
        .and_then(Value::as_array)
        .ok_or_else(|| format!("ws {}", model["ws"]))?;
    let mut states = [None; 3];
    for row in rows {
        let Some([key, state]) = row.as_array().map(Vec::as_slice) else {
            return Err(format!("ws row {row}"));
        };
        let range = key
            .as_u64()
            .filter(|range| *range < 3)
            .ok_or_else(|| format!("ws key {key}"))?;
        let state = state
            .as_str()
            .filter(|state| RANGE_STATES.contains(state))
            .ok_or_else(|| format!("ws state {state}"))?;
        if states[range as usize].replace(state).is_some() {
            return Err(format!("ws key {range} repeated"));
        }
    }
    match states {
        [Some(zero), Some(one), Some(two)] => Ok([zero, one, two]),
        [None, ..] => Err("ws key 0 missing".into()),
        [_, None, _] => Err("ws key 1 missing".into()),
        [.., None] => Err("ws key 2 missing".into()),
    }
}

/// `one_of` requires `model[key]` to be a string in `values`. On failure, the error includes `key` and `model[key]`.
fn one_of<'m>(model: &'m Value, key: &str, values: &[&str]) -> Result<&'m str, String> {
    model[key]
        .as_str()
        .filter(|text| values.contains(text))
        .ok_or_else(|| format!("{key} {}", model[key]))
}

/// The model's `published`: 0 for no upload, 1 for the upload and 2 for its successor.
///
/// # Errors
///
/// `published` requires an integer in `0..=2`. On failure, the error includes the field and the value.
fn published_of(model: &Value) -> Result<u64, String> {
    let published = &model["published"];
    published
        .as_u64()
        .filter(|published| *published <= 2)
        .ok_or_else(|| format!("published {published}"))
}

const TURN: &str = "putCase::put::turn";
const OWNER_ORDER: &str = "the owner checks a body ahead of its credit";
const LENT_AHEAD: [(&str, &str); 5] = [
    ("lent_published", "owed check at 4"),
    ("lent_refuted_draining", "false check at 5"),
    ("lent_refuted_behind_written", "false check at 7"),
    ("lent_refuted_ended", "false check at 4"),
    ("lent_failed_payload", "owed check at 4"),
];

fn owing(model: &Value) -> Result<bool, String> {
    let bit = |value: &Value| value.as_u64().filter(|bit| *bit < 2);
    let rows = model["owed"]["#map"].as_array();
    let pairs: Option<Vec<(u64, u64)>> = rows.and_then(|rows| {
        rows.iter()
            .map(|row| Some((bit(&row[0])?, bit(&row[1])?)))
            .collect()
    });
    match pairs.as_deref() {
        Some([(first, one), (second, other)]) if first != second => Ok(one + other > 0),
        _ => Err(format!("owed {}", model["owed"])),
    }
}
/// The ITF writer adds these state members alongside the model variables.
const ENVELOPE: [&str; 3] = ["#meta", "mbt::actionTaken", "mbt::nondetPicks"];

/// `first` checks `st` and `turn` of `state`, state 0 of a trace, against the assignments of `init`
/// in `quint/put.qnt`, and requires the writer's `mbt::actionTaken` label to equal `"init"`. It
/// compares a `#map` field by its rows in any order.
///
/// # Errors
///
/// `first` checks the fields of `st` in `init` array order and returns `<field> <value> at 0` for
/// the first field whose value differs, with `null` for a missing field. It returns `<field> at 0,
/// a field init does not assign` for any other field of `st`, `turn <value> at 0` for a `turn`
/// other than 0, `<member> at 0, a variable init does not assign` for a member of the state other
/// than `st`, `turn` and the writer's members, and `action <label> at 0` for a label other than
/// `init`.
fn first(state: &Value) -> Result<(), String> {
    let zeros = || serde_json::json!({ "#map": [[0, 0], [1, 0]] });
    let init = [
        ("stage", "idle".into()),
        ("credit", zeros()),
        ("data", zeros()),
        ("conflict", false.into()),
        ("revoked", false.into()),
        (
            "ws",
            serde_json::json!({ "#map": [[0, "none"], [1, "none"], [2, "none"]] }),
        ),
        ("order", serde_json::json!([])),
        ("published", 0.into()),
        ("bytes", zeros()),
        ("succ", "none".into()),
        ("sterm", false.into()),
        ("repeated", false.into()),
        ("cancelled", "".into()),
        ("owed", zeros()),
        ("refuted", false.into()),
        (
            "ev",
            serde_json::json!({ "act": "init", "arg": 0, "ok": true, "reply": "", "base": 0 }),
        ),
    ];
    let st = &state[STATE];
    for (field, value) in &init {
        if !same(&st[field], value) {
            return Err(format!("{field} {} at 0", st[field]));
        }
    }
    let assigned = |field: &&String| init.iter().any(|(name, _)| name == field);
    let mut fields = st.as_object().into_iter().flat_map(|st| st.keys());
    if let Some(field) = fields.find(|field| !assigned(field)) {
        return Err(format!("{field} at 0, a field init does not assign"));
    }
    if state[TURN] != 0 {
        return Err(format!("turn {} at 0", state[TURN]));
    }
    let variable = |member: &&String| ![STATE, TURN].contains(&member.as_str());
    let mut members = state.as_object().into_iter().flat_map(|state| state.keys());
    if let Some(member) =
        members.find(|member| variable(member) && !ENVELOPE.contains(&member.as_str()))
    {
        return Err(format!("{member} at 0, a variable init does not assign"));
    }
    if state["mbt::actionTaken"] != "init" {
        return Err(format!("action {} at 0", state["mbt::actionTaken"]));
    }
    Ok(())
}

/// When `wanted` is an object whose only member is a `#map` array, `same` requires `found` to have
/// the same shape and row count and to contain every row in `wanted`. Otherwise, `same` uses
/// `Value` equality.
fn same(found: &Value, wanted: &Value) -> bool {
    let rows = |map: &Value| {
        map.as_object()
            .filter(|map| map.len() == 1)
            .and_then(|map| map.get("#map"))
            .and_then(Value::as_array)
            .cloned()
    };
    match (rows(found), rows(wanted)) {
        (Some(found), Some(wanted)) => {
            found.len() == wanted.len() && wanted.iter().all(|row| found.contains(row))
        }
        (_, Some(_)) => false,
        _ => found == wanted,
    }
}

/// `counted` requires the device's `held` outstanding commands to be the `idle` commands it held
/// at the scene's start and the `expected` commands that state `i` records.
///
/// # Errors
///
/// `counted` returns `outstanding at <i>: <difference>` on a mismatch, where `<difference>` is the
/// signed value of `held - idle`.
fn counted(i: usize, held: usize, idle: usize, expected: usize) -> Result<(), String> {
    let more = held.checked_sub(idle);
    if more == Some(expected) {
        return Ok(());
    }
    let difference = more.map_or_else(|| format!("-{}", idle - held), |more| more.to_string());
    Err(format!("outstanding at {i}: {difference}"))
}

/// The DATA frame of fragment `index` of `object` from `peer`.
fn fragment(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    serial: u64,
    object: &[u8],
    index: u32,
) -> (Header, Vec<u8>) {
    let start = index as usize * FRAGMENT_LEN as usize;
    let body = object[start..(start + FRAGMENT_LEN as usize).min(object.len())].to_vec();
    let total = object.len() as u64;
    let header = scene.frame(peer, Kind::PutData, at, NAME, |header| {
        header.allocation = serial;
        header.metadata_len = 0;
        header.body_len = total as u32;
        header.total = total;
        header.count = FragmentGeometry::fragments(total) as u32;
        header.index = index;
        header.offset = start as u64;
        header.datagram_len = body.len() as u32;
    });
    (header, body)
}

/// The PUT frames the owner sent `peer` since the last call, each as the
/// model names a reply, with a READY's grant and an ACK's base.
fn sent(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<String> {
    scene
        .replies(peer)
        .iter()
        .map(|header| match header.kind {
            Kind::PutAuthority => "AUTHORITY".into(),
            Kind::PutReady => format!("READY {}", header.grant),
            Kind::PutAck => format!("ACK {}", header.index),
            Kind::PutResult => "RESULT".into(),
            Kind::PutError => match error(header) {
                Some(Status::Cancelled) => "Cancelled".into(),
                Some(Status::ConflictingData) => "ConflictingData".into(),
                Some(Status::DeviceError) => "DeviceError".into(),
                Some(Status::Contended) => "Contended".into(),
                status => format!("ERROR {status:?}"),
            },
            kind => format!("{kind:?}"),
        })
        .collect()
}

/// The device start and byte length of write command `token`.
fn device_span(scene: &Scene<'_, '_>, token: CommandToken) -> (u64, u64) {
    scene
        .control
        .capture()
        .events
        .iter()
        .find_map(|event| match *event {
            Captured::Submitted {
                token: found,
                device,
                ..
            } if found == token => Some((device.start(), u64::from(device.byte_len()))),
            _ => None,
        })
        .unwrap()
}

/// The recipe entry of action `act` with the arguments the event `ev`
/// records.
fn recorded(act: &str, ev: &Value, arg: u64) -> String {
    let ok = ev["ok"] == true;
    match act {
        "data" | "lend" | "differ" => format!("{act}({arg})"),
        "check" => format!("check({arg}, {ok})"),
        "terminal" => format!("terminal({arg}, {ok})"),
        "sterminal" => format!("sterminal({ok})"),
        _ => act.to_owned(),
    }
}

/// `ended` returns `None` while write command `token` is outstanding and `Some(success)` once the capture records [`BoundaryEvent::Delivered`] for `token`.
fn ended(scene: &Scene<'_, '_>, token: CommandToken) -> Option<bool> {
    boundary(&scene.control.capture())
        .into_iter()
        .find_map(|event| match event {
            BoundaryEvent::Delivered {
                token: delivered,
                success,
            } if delivered == token.raw() => Some(success),
            _ => None,
        })
}

/// What one replayed upload holds between steps.
struct Replay {
    driver: Driver,
    object: Vec<u8>,
    next: Vec<u8>,
    at: u64,
    serial: u64,
    /// How many of the device's write commands, in submission order, the
    /// replay has attributed.
    seen: usize,
    /// The upload's write commands by model range.
    writes: [Option<CommandToken>; 3],
    successor: Option<CommandToken>,
    /// Whether peer 0 sent raw frames, which spends its client's session.
    raw_peer_0: bool,
}

impl Replay {
    /// Injects `header` from `peer` and polls the owner, leaving the disk
    /// untouched.
    fn deliver(scene: &mut Scene<'_, '_>, peer: usize, header: &Header, body: &[u8]) {
        scene.inject_edited(peer, header, body, |_| {});
        scene.polls(2);
    }

    /// The write commands the device accepted since the last call, held
    /// unless the driver drops the hold.
    fn accepted(&mut self, scene: &Scene<'_, '_>) -> Vec<CommandToken> {
        let new = write_tokens(&scene.control).split_off(self.seen);
        self.seen += new.len();
        if self.driver != Driver::HoldDropped {
            for token in &new {
                scene.control.hold(*token);
            }
        }
        new
    }

    /// Ends `token` as the model's terminal says and runs the turns that
    /// deliver it.
    fn end(&self, scene: &mut Scene<'_, '_>, token: CommandToken, ok: bool) {
        if self.driver != Driver::HoldDropped {
            scene.control.release(token);
            if !ok && self.driver != Driver::FaultDropped {
                scene
                    .control
                    .fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            }
        }
        scene.turns(3);
    }

    /// `step` replays the production input for the transition to `model` and returns the owner's projected replies in peer order `[1, 0]`. `submits` is true exactly when the three ranges move from `none` to `submitted`.
    fn step(
        &mut self,
        scene: &mut Scene<'_, '_>,
        model: &Value,
        arg: u64,
        submits: bool,
    ) -> Result<[Vec<String>; 2], String> {
        let ev = &model["ev"];
        let ok = ev["ok"].as_bool().ok_or("event flag")?;
        match ev["act"].as_str().ok_or("event action")? {
            "begin" => {
                let header = scene.frame(1, Kind::PutBegin, self.at, NAME, |_| {});
                scene.inject(1, &header);
                scene.polls(2);
                let authority = scene.replies(1);
                let [reply] = authority[..] else {
                    return Err(format!("{authority:?}"));
                };
                if reply.kind != Kind::PutAuthority || reply.allocation == 0 {
                    return Err(format!("{reply:?}"));
                }
                self.serial = reply.allocation;
                return Ok([vec!["AUTHORITY".into()], sent(scene, 0)]);
            }
            "prepare" => {
                let header = scene.frame(
                    1,
                    Kind::PutPrepare,
                    self.at,
                    NAME,
                    prepare(self.serial, self.object.len() as u32, 60_000),
                );
                Self::deliver(scene, 1, &header, &[]);
            }
            act @ ("data" | "lend" | "differ" | "check") => {
                let index = u32::try_from(arg)
                    .ok()
                    .filter(|index| *index < 2)
                    .ok_or("no fragment of that number")?;
                if act == "check" && self.driver != Driver::CheckResends {
                    return Ok([sent(scene, 1), sent(scene, 0)]);
                }
                let object = self.object.clone();
                let (header, mut body) = fragment(scene, 1, self.at, self.serial, &object, index);
                if act == "differ" {
                    body[0] ^= 1;
                }
                Self::deliver(scene, 1, &header, &body);
                let new = self.accepted(scene);
                match new[..] {
                    [] if !submits => {}
                    [low, high, page]
                        if submits && model["order"] == serde_json::json!([1, 2, 0]) =>
                    {
                        let spans = [page, low, high].map(|token| device_span(scene, token));
                        let [(page_at, page_len), (low_at, low_len), (high_at, _)] = spans;
                        if page_len != IO_UNIT as u64
                            || low_at != page_at + page_len
                            || high_at != low_at + low_len
                        {
                            return Err(format!("write commands at {spans:?}"));
                        }
                        self.writes = [Some(page), Some(low), Some(high)];
                    }
                    _ => return Err(format!("{} write commands accepted", new.len())),
                }
            }
            "cancel" => {
                let header = scene.frame(1, Kind::PutCancel, self.at, NAME, cancel(self.serial));
                Self::deliver(scene, 1, &header, &[]);
            }
            "invalidate" if self.driver == Driver::InvalidateDropped => {}
            "invalidate" => {
                let ended = scene
                    .owner
                    .invalidate(&key(NAME), 4, &mut WorkBudget::new(1 << 12))
                    .map_err(|error| format!("{error:?}"))?;
                if ended.revoked != Some(self.serial) || ended.removed.is_some() {
                    return Err(format!("{ended:?}"));
                }
            }
            "terminal" => {
                let range = usize::try_from(arg).map_err(|_| "no range of that number")?;
                let range = match (self.driver, range) {
                    (Driver::HeaderForPayload, 0 | 1) => 1 - range,
                    _ => range,
                };
                let slot = self.writes.get(range).ok_or("no range of that number")?;
                let token = slot.ok_or("no write command of that range")?;
                if ended(scene, token).is_some() {
                    return Err("the range's write command has already completed".into());
                }
                self.end(scene, token, ok);
            }
            "sbegin" => {
                self.raw_peer_0 = true;
                let at = request(1, 1);
                let header = scene.frame(0, Kind::PutBegin, at, NAME, |_| {});
                scene.inject(0, &header);
                scene.polls(2);
                let authority = scene.replies(0);
                let [reply] = authority[..] else {
                    return Err(format!("{authority:?}"));
                };
                let serial = reply.allocation;
                if reply.kind != Kind::PutAuthority || serial == 0 || serial == self.serial {
                    return Err(format!("{reply:?}"));
                }
                let header = scene.frame(
                    0,
                    Kind::PutPrepare,
                    at,
                    NAME,
                    prepare(serial, self.next.len() as u32, 60_000),
                );
                Self::deliver(scene, 0, &header, &[]);
                let next = self.next.clone();
                let (header, body) = fragment(scene, 0, at, serial, &next, 0);
                Self::deliver(scene, 0, &header, &body);
                let [token] = self.accepted(scene)[..] else {
                    return Err("the successor's one write command".into());
                };
                self.successor = Some(token);
                let replies = sent(scene, 0);
                if replies != ["READY 1", "ACK 1"] {
                    return Err(format!("{replies:?}"));
                }
                return Ok([sent(scene, 1), vec!["ACK 1".into()]]);
            }
            "sterminal" => {
                let token = self.successor.ok_or("no successor write command")?;
                if ended(scene, token).is_some() {
                    return Err("the successor's write command has already completed".into());
                }
                self.end(scene, token, ok);
            }
            action => return Err(format!("unknown action {action}")),
        }
        Ok([sent(scene, 1), sent(scene, 0)])
    }
}

fn replies(act: &str, reply: &str, base: Option<u64>) -> [Vec<String>; 2] {
    let reply = match (act, reply, base) {
        (_, "", _) => return [vec![], vec![]],
        ("prepare", "READY", _) => "READY 2".into(),
        (_, "ACK", Some(base)) => format!("ACK {base}"),
        (_, reply, _) => reply.to_owned(),
    };
    if matches!(act, "sbegin" | "sterminal") {
        [vec![], vec![reply]]
    } else {
        [vec![reply], vec![]]
    }
}

/// `fields` requires `arg` to be a JSON integer representable as `u64` and `reply` to be a string.
/// For the reply `ACK` it also requires `base` to be such an integer.
fn fields(ev: &Value) -> Result<(u64, &str, Option<u64>), String> {
    let number = |field: &str| {
        let found = &ev[field];
        found
            .as_u64()
            .ok_or_else(|| format!("event {field} {found}"))
    };
    let reply = &ev["reply"];
    let reply = reply.as_str().ok_or(format!("event reply {reply}"))?;
    let base = (reply == "ACK").then(|| number("base")).transpose()?;
    Ok((number("arg")?, reply, base))
}

/// Replays one trace and returns the `(action, reply)` of every state,
/// `init` first.
///
/// # Errors
///
/// A trace that does not parse or whose model digest or length is wrong,
/// or a nonempty recipe with more or fewer entries than the trace has
/// steps; otherwise the first state whose recorded action differs from its
/// event's, whose action and arguments differ from its entry of a nonempty
/// recipe, whose production input fails (an unexpected reply, another
/// number or order of accepted write commands, an invalidation that revokes
/// another serial), or whose production frames, live upload count,
/// outstanding device commands, range states or visibility
/// differ from the model's state, each named with its index; or `read back` when the bytes the key holds at the trace's end are
/// another upload's than the one the model published.
///
/// Once the trace parses and names the model's digest, `replay` requires each number of the trace to be a `#bigint` object of one member whose text parses as a `u64`, or a JSON integer in `u64`; `plain` returns `fixture number` for every other number, before any state replays.
///
/// From state 1 on, `replay` applies the [`fields`] requirements to each event's `arg` and `reply`. It requires `base` only when `reply` is `ACK`.
///
/// From state 1 on, `replay` requires each event's `ok` to be a boolean, the fragment number of a DATA or a differing DATA to be 0 or 1, the range number of a terminal to be 0, 1 or 2, and each terminal, of the upload or of its successor, to end a write command the device has yet to deliver; on failure the error names the state.
///
/// [`first`] checks state 0 in `init` array order and names the first mismatched field.
///
/// Starting at state 1, `replay` requires `ws` to map ranges 0, 1 and 2 exactly once each to members of [`RANGE_STATES`], `stage` to belong to [`STAGES`], `succ` to belong to [`SUCCESSORS`], and `published` to be an integer in `0..=2`. Validation errors identify the state index.
///
/// # Panics
///
/// `replay` propagates panics from scene helpers and production calls, including `Scene::fetch` when a read back fails to complete.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let Trace { states, meta } = replay_trace::opened::<u64>(json, MODEL, "put")?;
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    if !recipe.is_empty() && recipe.len() + 1 != states.len() {
        return Err("fixture recipe length".into());
    }
    first(&states[0])?;
    let refuted = |state: &Value| {
        let ev = &state[STATE]["ev"];
        ev["act"] == "check" && ev["ok"] == false
    };
    if let Some(i) = states.iter().position(refuted)
        && driver != Driver::Unrefused
    {
        return Err(format!("false check at {i}: {OWNER_ORDER}"));
    }
    let result = RefCell::new(None);
    scene(&PRINCIPALS, |mut scene| {
        scene.control.set_apart(driver != Driver::OnePair);
        let mut replay = Replay {
            driver,
            object: payload(2 * FRAGMENT_LEN as usize, 41),
            next: payload(FRAGMENT_LEN as usize, 43),
            at: request(1, 1),
            serial: 0,
            seen: write_tokens(&scene.control).len(),
            writes: [None; 3],
            successor: None,
            raw_peer_0: false,
        };
        let idle = scene.control.outstanding();
        let mut reached = vec![("init".to_owned(), String::new())];
        let mut published = 0;
        let mut previous = ["none"; 3];
        let run = (|| {
            for (i, state) in states.iter().enumerate().skip(1) {
                let model = &state[STATE];
                let ev = &model["ev"];
                let act = ev["act"].as_str().ok_or("event action")?;
                if state["mbt::actionTaken"] != act {
                    return Err(format!("action {i}: the event names another action"));
                }
                let at = |error: String| format!("{error} at {i}");
                let (arg, reply, base) = fields(ev).map_err(at)?;
                if !recipe.is_empty() && recipe[i - 1] != recorded(act, ev, arg).as_str() {
                    return Err(format!("action {i}: recipe"));
                }
                let ws = ranges(model).map_err(at)?;
                let lent_ahead = owing(model).map_err(at)? && ws[1] != "none";
                if lent_ahead && driver != Driver::Unrefused {
                    return Err(format!("owed check at {i}: {OWNER_ORDER}"));
                }
                let submits = previous == ["none"; 3] && ws == ["submitted"; 3];
                previous = ws;
                let frames = replay
                    .step(&mut scene, model, arg, submits)
                    .map_err(|error| format!("{act} at {i}: {error}"))?;
                if frames != replies(act, reply, base) {
                    return Err(format!("{act} at {i}: frames {frames:?}"));
                }
                let stage = one_of(model, "stage", &STAGES).map_err(at)?;
                let writing = one_of(model, "succ", &SUCCESSORS).map_err(at)? == "writing";
                let live = u32::from(matches!(stage, "authority" | "ready" | "draining"))
                    + u32::from(writing);
                if scene.live() != live {
                    return Err(format!("live at {i}: {}", scene.live()));
                }
                let outstanding =
                    ws.iter().filter(|state| **state == "submitted").count() + usize::from(writing);
                counted(i, scene.control.outstanding(), idle, outstanding)?;
                let apart = scene.control.apart_writes();
                if apart != usize::from(replay.writes[0].is_some()) {
                    return Err(format!("writes apart at {i}: {apart}"));
                }
                for (range, recorded) in ws.iter().enumerate() {
                    let found = match replay.writes[range].map(|token| ended(&scene, token)) {
                        None => "none",
                        Some(None) => "submitted",
                        Some(Some(true)) => "written",
                        Some(Some(false)) => "failed",
                    };
                    if found != *recorded {
                        return Err(format!(
                            "range {range} at {i}: {found}, recorded {recorded}"
                        ));
                    }
                }
                published = published_of(model).map_err(at)?;
                if scene.visible(NAME) != (published != 0) {
                    return Err(format!("visible at {i}: {}", scene.visible(NAME)));
                }
                reached.push((act.to_owned(), reply.to_owned()));
            }
            if published != 0 {
                if replay.raw_peer_0 {
                    scene.reopen(0);
                }
                let expected = if published == 1 {
                    &replay.object
                } else {
                    &replay.next
                };
                if scene.fetch(NAME) != *expected {
                    return Err("read back".into());
                }
            }
            Ok(())
        })();
        *result.borrow_mut() = Some(run.map(|()| reached));
    });
    result.into_inner().unwrap()
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

#[test]
fn committed_put_traces_replay_and_reach_every_step_choice() {
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        if LENT_AHEAD.iter().any(|(lent, _)| *lent == name) {
            continue;
        }
        reached.extend(
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}")),
        );
    }
    // `init` and every choice of the model's `step`.
    assert!(
        std::str::from_utf8(MODEL).unwrap().contains(
            "    any {begin, prepare, data(i), lend(i), check(i, ok), differ(i), cancel, invalidate, terminal(w, ok), sbegin, sterminal(ok)}\n"
        ),
        "the model's step chooses among other actions than the replay drives"
    );
    let actions: BTreeSet<&str> = reached.iter().map(|(act, _)| act.as_str()).collect();
    assert_eq!(
        actions,
        BTreeSet::from([
            "begin",
            "cancel",
            "check",
            "data",
            "differ",
            "init",
            "invalidate",
            "lend",
            "prepare",
            "sbegin",
            "sterminal",
            "terminal",
        ])
    );
    for outcome in [
        ("terminal", "RESULT"),
        ("terminal", "Contended"),
        ("terminal", "DeviceError"),
        ("terminal", ""),
        ("data", "Contended"),
        ("lend", "ACK"),
        ("check", ""),
        ("differ", "ConflictingData"),
        ("cancel", "Cancelled"),
        ("sterminal", "RESULT"),
        ("sterminal", "DeviceError"),
    ] {
        assert!(
            reached.contains(&(outcome.0.to_owned(), outcome.1.to_owned())),
            "{outcome:?}"
        );
    }
}

/// Each wrong driver drops one thing the model's step stands for, and the
/// replay refuses it through its frame comparison at the step where
/// production then answers otherwise than the model.
#[test]
fn negative_control_a_driver_that_drops_a_fault_an_invalidation_or_a_hold_fails_the_replay() {
    assert_eq!(
        replay(fixture("failed_header"), Driver::FaultDropped).unwrap_err(),
        r#"terminal at 7: frames [["RESULT"], []]"#
    );
    assert_eq!(
        replay(fixture("revoked_at_completion"), Driver::InvalidateDropped).unwrap_err(),
        r#"terminal at 8: frames [["RESULT"], []]"#
    );
    assert_eq!(
        replay(fixture("published"), Driver::HoldDropped).unwrap_err(),
        r#"terminal at 6: frames [["RESULT"], []]"#
    );
    assert_eq!(
        replay(fixture("published"), Driver::OnePair).unwrap_err(),
        "data at 4: 2 write commands accepted"
    );
}

#[test]
fn a_trace_with_a_false_check_or_a_write_beside_an_owed_check_is_not_replayed_over_the_owner() {
    for (name, refusal) in LENT_AHEAD {
        assert_eq!(
            replay(fixture(name), Driver::Faithful),
            Err(format!("{refusal}: {OWNER_ORDER}")),
            "{name}"
        );
    }
    let events = |name: &str| -> Vec<(String, bool)> {
        let trace: Value = serde_json::from_str(fixture(name)).unwrap();
        let states = trace["states"].as_array().unwrap();
        let event = |state: &Value| {
            let ev = &state[STATE]["ev"];
            (ev["act"].as_str().unwrap().to_owned(), ev["ok"] == true)
        };
        states.iter().map(event).collect()
    };
    let check = |ok: bool| ("check".to_owned(), ok);
    for (name, refusal) in LENT_AHEAD {
        let events = events(name);
        let at = events.iter().position(|event| *event == check(false));
        assert_eq!(
            at.is_some(),
            refusal.starts_with("false check"),
            "{name}: a trace that records a false check is refused as one"
        );
        if let Some(at) = at {
            assert_eq!(refusal, format!("false check at {at}"), "{name}");
        }
    }
    for (name, _) in FIXTURES {
        let lent = LENT_AHEAD.iter().any(|(lent, _)| *lent == name);
        assert!(
            lent || !events(name).contains(&check(false)),
            "{name}: a trace the owner replays records a false check"
        );
    }
    assert!(
        events("lent_checked_ahead").contains(&check(true)),
        "the owner replays no trace with a true check"
    );
    assert_eq!(
        replay(fixture("lent_refuted_ended"), Driver::Unrefused),
        Err("check at 4: frames [[], []]".into()),
        "the owner sends no reply and ends no upload at a false check"
    );
    assert_eq!(
        replay(fixture("lent_published"), Driver::Unrefused),
        Err("lend at 4: 3 write commands accepted".into()),
        "the owner submits the header's command with the payload's"
    );
}

#[test]
fn negative_control_a_driver_that_ends_the_header_s_command_for_a_payload_s_or_sends_a_frame_at_a_check_fails_the_replay()
 {
    let trace: Value = serde_json::from_str(fixture("published")).unwrap();
    let ev = &trace["states"][6][STATE]["ev"];
    assert_eq!(
        (&ev["act"], &ev["arg"], &ev["ok"]),
        (
            &"terminal".into(),
            &serde_json::json!({ "#bigint": "1" }),
            &true.into()
        )
    );
    assert_eq!(
        replay(fixture("published"), Driver::HeaderForPayload).unwrap_err(),
        "range 0 at 6: written, recorded submitted"
    );
    let trace: Value = serde_json::from_str(fixture("lent_checked_ahead")).unwrap();
    let ev = &trace["states"][4][STATE]["ev"];
    assert_eq!(
        (&ev["act"], &ev["ok"], &ev["reply"]),
        (&"check".into(), &true.into(), &"".into())
    );
    assert_eq!(
        replay(fixture("lent_checked_ahead"), Driver::CheckResends).unwrap_err(),
        r#"check at 4: frames [["ACK 1"], []]"#
    );
}

/// A trace whose two ranges exchange their recorded states keeps the count
/// of outstanding commands and fails at the range whose command the device
/// already delivered.
#[test]
fn negative_control_exchanged_range_states_fail_at_the_delivered_range() {
    // out_of_order: ..., terminal(0, true) at 5 leaves range 0 written and
    // range 1 submitted.
    let mut trace: Value = serde_json::from_str(fixture("out_of_order")).unwrap();
    let ws = trace["states"][5][STATE]["ws"]["#map"].clone();
    assert_eq!(
        (&ws[0][1], &ws[1][1]),
        (&"written".into(), &"submitted".into())
    );
    trace["states"][5][STATE]["ws"]["#map"][0][1] = ws[1][1].clone();
    trace["states"][5][STATE]["ws"]["#map"][1][1] = ws[0][1].clone();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "range 0 at 5: written, recorded submitted"
    );
}

#[test]
fn negative_control_a_dropped_fault_of_a_draining_upload_fails_at_the_failed_range() {
    let trace: Value = serde_json::from_str(fixture("conflict_draining")).unwrap();
    let ev = &trace["states"][7][STATE]["ev"];
    assert_eq!(
        (&ev["act"], &ev["arg"], &ev["ok"], &ev["reply"]),
        (
            &"terminal".into(),
            &serde_json::json!({ "#bigint": "1" }),
            &false.into(),
            &"".into()
        )
    );
    assert_eq!(
        replay(fixture("conflict_draining"), Driver::FaultDropped).unwrap_err(),
        "range 1 at 7: written, recorded failed"
    );
}

#[test]
fn negative_control_a_published_upload_whose_header_range_reads_failed_fails_at_its_state() {
    let mut trace: Value = serde_json::from_str(fixture("published")).unwrap();
    let model = &mut trace["states"][8][STATE];
    assert_eq!(model["published"], serde_json::json!({ "#bigint": "1" }));
    let state = &mut model["ws"]["#map"][0][1];
    assert_eq!(*state, "written");
    *state = "failed".into();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("range 0 at 8: written, recorded failed".into())
    );
}

#[test]
fn negative_control_a_range_state_other_than_its_write_commands_fails_at_its_state() {
    let rows = [
        (
            "published",
            8,
            0,
            "written",
            "none",
            "range 0 at 8: written, recorded none",
        ),
        (
            "failed_header",
            7,
            0,
            "failed",
            "written",
            "range 0 at 7: failed, recorded written",
        ),
        (
            "header_first_failed_payload",
            7,
            2,
            "failed",
            "written",
            "range 2 at 7: failed, recorded written",
        ),
        (
            "cancel_authority",
            1,
            1,
            "none",
            "written",
            "range 1 at 1: none, recorded written",
        ),
        (
            "cancel_authority",
            2,
            0,
            "none",
            "failed",
            "range 0 at 2: none, recorded failed",
        ),
        (
            "revoked_at_completion",
            6,
            1,
            "written",
            "failed",
            "range 1 at 6: written, recorded failed",
        ),
        (
            "revoked_at_completion",
            7,
            1,
            "written",
            "none",
            "range 1 at 7: written, recorded none",
        ),
    ];
    let replayed = rows.map(|(name, at, range, recorded, altered, _)| {
        let mut trace: Value = serde_json::from_str(fixture(name)).unwrap();
        let state = &mut trace["states"][at][STATE]["ws"]["#map"][range][1];
        assert_eq!(*state, recorded, "{name} at {at}");
        *state = altered.into();
        replay(&trace.to_string(), Driver::Faithful)
    });
    assert_eq!(replayed, rows.map(|row| Err(row.5.to_owned())));
}

/// A trace altered in one recorded field fails through the comparison that
/// reads the field: at the altered state for a reply, a base, a stage, a
/// range, a visibility or the action label, and at the read back for the
/// last state's published upload; a stale model digest, a missing state or
/// a recipe of another length fails the trace before any state replays, and
/// a recipe entry with another argument fails at its state.
#[test]
fn negative_control_an_altered_trace_fails_at_the_altered_state() {
    let json = fixture("successor");
    let edited = |edit: &dyn Fn(&mut Value)| {
        replay(&replay_trace::edited(json, edit), Driver::Faithful).unwrap_err()
    };
    assert_eq!(
        edited(&|trace| trace["states"][10][STATE]["ev"]["reply"] = "RESULT".into()),
        r#"terminal at 10: frames [["Contended"], []]"#
    );
    assert_eq!(
        edited(
            &|trace| trace["states"][3][STATE]["ev"]["base"] = serde_json::json!({"#bigint": "2"})
        ),
        r#"data at 3: frames [["ACK 1"], []]"#
    );
    assert_eq!(
        edited(&|trace| trace["states"][8][STATE]["stage"] = "ended".into()),
        "live at 8: 1"
    );
    assert_eq!(
        edited(
            &|trace| trace["states"][7][STATE]["published"] = serde_json::json!({"#bigint": "0"})
        ),
        "visible at 7: true"
    );
    assert_eq!(
        edited(&|trace| trace["states"][8][STATE]["ws"]["#map"][1][1] = "submitted".into()),
        "outstanding at 8: 2"
    );
    assert_eq!(
        edited(
            &|trace| trace["states"][10][STATE]["published"] = serde_json::json!({"#bigint": "1"})
        ),
        "read back"
    );
    assert_eq!(
        edited(&|trace| trace["states"][5]["mbt::actionTaken"] = "cancel".into()),
        "action 5: the event names another action"
    );
    // The second frame list carries the successor's replies.
    assert_eq!(
        edited(&|trace| trace["states"][7][STATE]["ev"]["reply"] = "DeviceError".into()),
        r#"sterminal at 7: frames [[], ["RESULT"]]"#
    );
    assert_eq!(
        edited(&|trace| trace["#meta"]["put"]["model_sha256"] = "0".into()),
        "fixture model digest"
    );
    assert_eq!(
        edited(&|trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        "fixture length"
    );
    assert_eq!(
        edited(&|trace| {
            trace["states"].as_array_mut().unwrap().pop();
            trace["#meta"]["put"]["steps"] = 9.into();
        }),
        "fixture recipe length"
    );
    assert_eq!(
        edited(&|trace| trace["#meta"]["put"]["recipe"][2] = "data(1)".into()),
        "action 3: recipe"
    );
    assert_eq!(
        edited(&|trace| trace["#meta"]["put"]["recipe"][9] = "terminal(0, false)".into()),
        "action 10: recipe"
    );
}

#[test]
fn negative_control_a_value_outside_the_models_fails_by_its_field() {
    let edited = |edit: &dyn Fn(&mut Value)| {
        let trace = replay_trace::edited(fixture("successor"), |trace| {
            edit(&mut trace["states"][9][STATE])
        });
        replay(&trace, Driver::Faithful)
    };
    let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
    assert_eq!(
        edited(&|state| state["ws"]["#map"][1][0] = number(3)),
        Err("ws key 3 at 9".into())
    );
    assert_eq!(
        edited(&|state| {
            state["ws"]["#map"].as_array_mut().unwrap().pop();
        }),
        Err("ws key 2 missing at 9".into())
    );
    assert_eq!(
        edited(&|state| {
            state["ws"]["#map"].as_array_mut().unwrap().remove(1);
        }),
        Err("ws key 1 missing at 9".into())
    );
    assert_eq!(
        edited(&|state| {
            state["ws"]["#map"].as_array_mut().unwrap().remove(0);
        }),
        Err("ws key 0 missing at 9".into())
    );
    assert_eq!(
        edited(&|state| {
            let row = serde_json::json!([number(0), "written"]);
            state["ws"]["#map"].as_array_mut().unwrap().push(row);
        }),
        Err("ws key 0 repeated at 9".into())
    );
    // A repeated key fails whatever state its second row names.
    assert_eq!(
        edited(&|state| {
            let row = serde_json::json!([number(0), "failed"]);
            state["ws"]["#map"].as_array_mut().unwrap().push(row);
        }),
        Err("ws key 0 repeated at 9".into())
    );
    assert_eq!(
        edited(&|state| state["ws"]["#map"][1][0] = "1".into()),
        Err(r#"ws key "1" at 9"#.into())
    );
    assert_eq!(
        edited(&|state| {
            state["ws"]["#map"][0] = serde_json::json!([number(0), "written", number(0)]);
        }),
        Err(r#"ws row [0,"written",0] at 9"#.into())
    );
    assert_eq!(
        edited(&|state| state["ws"] = serde_json::json!({ "#set": [] })),
        Err(r##"ws {"#set":[]} at 9"##.into())
    );
    assert_eq!(
        edited(&|state| state["ws"]["#set"] = serde_json::json!([])),
        Err(r##"ws {"#map":[[0,"submitted"],[1,"written"],[2,"written"]],"#set":[]} at 9"##.into())
    );
    assert_eq!(
        edited(&|state| state["ws"]["#map"][0][1] = "done".into()),
        Err(r#"ws state "done" at 9"#.into())
    );
    assert_eq!(
        edited(&|state| state["published"] = number(3)),
        Err("published 3 at 9".into())
    );
    assert_eq!(
        edited(&|state| state["stage"] = "closed".into()),
        Err(r#"stage "closed" at 9"#.into())
    );
    assert_eq!(
        edited(&|state| state["succ"] = "stored".into()),
        Err(r#"succ "stored" at 9"#.into())
    );
    // `ws` state names, `stage` names, and `succ` names are case-sensitive.
    for (state, error) in [
        (Value::Null, "ws state null at 9"),
        ("Written".into(), r#"ws state "Written" at 9"#),
    ] {
        assert_eq!(
            edited(&|model| model["ws"]["#map"][0][1] = state.clone()),
            Err(error.into())
        );
    }
    for (field, value, error) in [
        ("published", Value::Null, "published null at 9"),
        ("stage", Value::Null, "stage null at 9"),
        ("stage", "Ended".into(), r#"stage "Ended" at 9"#),
        ("succ", Value::Null, "succ null at 9"),
        ("succ", "Published".into(), r#"succ "Published" at 9"#),
    ] {
        assert_eq!(
            edited(&|model| model[field] = value.clone()),
            Err(error.into())
        );
    }
}

/// The read back checks the publication recorded in the final model state.
#[test]
fn negative_control_a_last_state_that_records_the_successors_publication_fails_at_the_read_back() {
    let mut trace: Value = serde_json::from_str(fixture("published")).unwrap();
    let published = &mut trace["states"][8][STATE]["published"];
    assert_eq!(*published, serde_json::json!({ "#bigint": "1" }));
    *published = serde_json::json!({ "#bigint": "2" });
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("read back".into())
    );
}

/// Replay requires `ConflictingData` when a DATA supplies a different body for fragment 1 while the gap remains open.
#[test]
fn a_differing_data_for_a_fragment_held_behind_a_gap_ends_the_upload() {
    let mut trace: Value = serde_json::from_str(fixture("step_a")).unwrap();
    let state = &mut trace["states"][5];
    assert_eq!(state[STATE]["ev"]["act"], "cancel");
    state["mbt::actionTaken"] = "differ".into();
    let model = &mut state[STATE];
    model["ev"]["act"] = "differ".into();
    model["ev"]["arg"] = serde_json::json!({ "#bigint": "1" });
    model["ev"]["reply"] = "ConflictingData".into();
    model["conflict"] = true.into();
    model["cancelled"] = "".into();
    let reached = replay(&trace.to_string(), Driver::Faithful).unwrap();
    assert_eq!(
        reached.last(),
        Some(&("differ".to_owned(), "ConflictingData".to_owned()))
    );
}

#[test]
fn negative_control_a_first_state_with_another_publication_fails_at_state_0() {
    // State 0 must record `published` as 0, the model's initial value.
    let first = |published: Option<Value>| {
        let mut trace: Value = serde_json::from_str(fixture("successor")).unwrap();
        trace["states"].as_array_mut().unwrap().truncate(1);
        trace["#meta"]["put"]["steps"] = 0.into();
        trace["#meta"]["put"]["recipe"] = serde_json::json!([]);
        let state = trace["states"][0][STATE].as_object_mut().unwrap();
        match published {
            Some(value) => state.insert("published".into(), value),
            None => state.remove("published"),
        };
        replay(&trace.to_string(), Driver::Faithful)
    };
    let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
    assert_eq!(
        first(Some(number(0))),
        Ok(vec![("init".to_owned(), String::new())])
    );
    assert_eq!(first(Some(number(1))), Err("published 1 at 0".into()));
    assert_eq!(first(Some(number(3))), Err("published 3 at 0".into()));
    assert_eq!(first(None), Err("published null at 0".into()));
}

#[test]
fn negative_control_a_first_state_other_than_init_fails_at_its_field() {
    let first = |edit: &dyn Fn(&mut Value)| {
        let trace =
            replay_trace::edited(fixture("published"), |trace| edit(&mut trace["states"][0]));
        replay(&trace, Driver::Faithful)
    };
    let fields = [
        "stage",
        "credit",
        "data",
        "conflict",
        "revoked",
        "ws",
        "order",
        "published",
        "bytes",
        "succ",
        "sterm",
        "repeated",
        "cancelled",
        "owed",
        "refuted",
        "ev",
    ];
    for field in fields {
        assert_eq!(
            first(&|state| state[STATE][field] = "other".into()),
            Err(format!("{field} \"other\" at 0")),
            "{field}"
        );
    }
    let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
    let one = number(1);
    assert_eq!(
        first(&|state| state[STATE]["credit"]["#map"][1][1] = one.clone()),
        Err(r##"credit {"#map":[[0,0],[1,1]]} at 0"##.into())
    );
    assert_eq!(
        first(&|state| state[STATE]["ws"]["#map"][0][1] = "submitted".into()),
        Err(r##"ws {"#map":[[0,"submitted"],[1,"none"],[2,"none"]]} at 0"##.into())
    );
    assert_eq!(
        first(&|state| state[STATE]["order"] = serde_json::json!([one.clone(), number(0)])),
        Err("order [1,0] at 0".into())
    );
    assert_eq!(
        first(&|state| state[STATE]["ev"]["arg"] = one.clone()),
        Err(r#"ev {"act":"init","arg":1,"base":0,"ok":true,"reply":""} at 0"#.into())
    );
    assert_eq!(
        first(&|state| state[STATE]["extra"] = false.into()),
        Err("extra at 0, a field init does not assign".into())
    );
    assert_eq!(
        first(&|state| state[TURN] = one.clone()),
        Err("turn 1 at 0".into())
    );
    assert_eq!(
        first(&|state| state["putCase::put::other"] = false.into()),
        Err("putCase::put::other at 0, a variable init does not assign".into())
    );
    assert_eq!(
        first(&|state| state["mbt::actionTaken"] = "begin".into()),
        Err(r#"action "begin" at 0"#.into())
    );
    assert_eq!(
        first(&|state| {
            state.as_object_mut().unwrap().remove("mbt::actionTaken");
        }),
        Err("action null at 0".into())
    );
    let reversed = first(&|state| {
        for field in ["credit", "data", "ws", "bytes"] {
            state[STATE][field]["#map"]
                .as_array_mut()
                .unwrap()
                .reverse();
        }
    });
    assert!(reversed.is_ok(), "{reversed:?}");
    assert_eq!(
        first(&|state| {
            let rows = state[STATE]["credit"]["#map"].as_array_mut().unwrap();
            rows[1] = rows[0].clone();
        }),
        Err(r##"credit {"#map":[[0,0],[0,0]]} at 0"##.into())
    );
    assert_eq!(
        first(&|state| {
            let rows = state[STATE]["credit"]["#map"].as_array_mut().unwrap();
            rows.push(rows[0].clone());
        }),
        Err(r##"credit {"#map":[[0,0],[1,0],[0,0]]} at 0"##.into())
    );
    assert_eq!(
        first(&|state| {
            let rows = state[STATE]["credit"]["#map"].as_array_mut().unwrap();
            rows.push(serde_json::json!([number(2), number(0)]));
        }),
        Err(r##"credit {"#map":[[0,0],[1,0],[2,0]]} at 0"##.into())
    );
    assert_eq!(
        first(&|state| state[STATE]["credit"]["extra"] = false.into()),
        Err(r##"credit {"#map":[[0,0],[1,0]],"extra":false} at 0"##.into())
    );
}

#[test]
fn negative_control_fewer_outstanding_commands_than_at_the_scene_s_start_fail_by_their_signed_count()
 {
    assert_eq!(counted(3, 0, 1, 0), Err("outstanding at 3: -1".into()));
    assert_eq!(counted(3, 1, 3, 1), Err("outstanding at 3: -2".into()));
    assert_eq!(counted(8, 3, 2, 0), Err("outstanding at 8: 1".into()));
    assert_eq!(counted(8, 3, 2, 1), Ok(()));
    assert_eq!(counted(8, 2, 2, 0), Ok(()));
}

#[test]
fn negative_control_an_event_field_of_another_form_fails_at_its_state() {
    let edited = |name: &str, edit: &dyn Fn(&mut serde_json::Map<String, Value>)| {
        let at = |trace: &mut Value, state: usize| {
            edit(trace["states"][state][STATE]["ev"].as_object_mut().unwrap());
        };
        let first = replay_trace::edited(fixture(name), |trace| at(trace, 1));
        let acked = replay_trace::edited(fixture(name), |trace| at(trace, 3));
        [first, acked].map(|trace| replay(&trace, Driver::Faithful))
    };
    let refused = |field: &str, value: &str| {
        [1, 3].map(|state| Err(format!("event {field} {value} at {state}")))
    };
    for name in ["published", "step_a"] {
        let without = edited(name, &|ev| drop(ev.remove("arg")));
        assert_eq!(without, refused("arg", "null"), "{name}");
        let worded = edited(name, &|ev| drop(ev.insert("arg".into(), "0".into())));
        assert_eq!(worded, refused("arg", "\"0\""), "{name}");
        let numbered = edited(name, &|ev| drop(ev.insert("reply".into(), 7.into())));
        assert_eq!(numbered, refused("reply", "7"), "{name}");
        let committed = replay(fixture(name), Driver::Faithful);
        let [unacked, acked] = edited(name, &|ev| drop(ev.remove("base")));
        assert_eq!(unacked, committed, "{name}");
        assert_eq!(acked, Err("event base null at 3".into()), "{name}");
    }
}

#[test]
fn negative_control_a_number_outside_the_model_fails_the_replay() {
    let edited = |name: &str, edit: &dyn Fn(&mut Value)| {
        replay(&replay_trace::edited(fixture(name), edit), Driver::Faithful)
    };
    for steps in [Some(u64::MAX.into()), Some(Value::Null), None] {
        let emptied = edited("step_a", &|trace| {
            trace["states"] = serde_json::json!([]);
            let meta = trace["#meta"]["put"].as_object_mut().unwrap();
            match steps.clone() {
                Some(steps) => meta.insert("steps".into(), steps),
                None => meta.remove("steps"),
            };
        });
        assert_eq!(emptied, Err("fixture length".into()), "{steps:?}");
    }
    assert_eq!(
        edited("step_a", &|trace| {
            trace["#meta"]["put"]["steps"] = serde_json::json!({ "#bigint": "-5" });
        }),
        Err("fixture number".into())
    );
    assert_eq!(
        edited("step_a", &|trace| trace["states"] = Value::Null),
        Err("fixture states".into())
    );
    assert_eq!(
        edited("step_a", &|trace| trace["#meta"]["put"]["recipe"] =
            Value::Null),
        Err("fixture recipe".into())
    );
    let unparsed = r#"{"states":1e}"#;
    assert_eq!(
        replay(unparsed, Driver::Faithful),
        Err(serde_json::from_str::<Value>(unparsed)
            .unwrap_err()
            .to_string())
    );
    let zero = r##"{"#bigint":"0"}"##;
    let repeated = fixture("step_a").replacen(zero, r##"{"#bigint":"-5","#bigint":"0"}"##, 1);
    assert_ne!(repeated, fixture("step_a"));
    let refused = replay(&repeated, Driver::Faithful).unwrap_err();
    assert!(
        refused.starts_with("fixture member #bigint repeated"),
        "{refused}"
    );
    let twice = fixture("step_a").replacen(r#""steps":"#, r#""steps":0,"steps":"#, 1);
    assert_ne!(twice, fixture("step_a"));
    let refused = replay(&twice, Driver::Faithful).unwrap_err();
    assert!(
        refused.starts_with("fixture member steps repeated"),
        "{refused}"
    );
    // Truncating the first edited DATA argument to 32 bits would yield fragment number 1.
    for fragment in [(1_u64 << 32) + 1, 2, u64::from(u32::MAX), u64::MAX] {
        assert_eq!(
            edited("step_a", &|trace| {
                trace["states"][3][STATE]["ev"]["arg"] =
                    serde_json::json!({ "#bigint": fragment.to_string() });
            }),
            Err("data at 3: no fragment of that number".into()),
            "{fragment}"
        );
    }
    // Matching the recipe entry to the edited terminal action isolates the range check.
    assert_eq!(
        edited("published", &|trace| {
            trace["states"][6][STATE]["ev"]["arg"] = serde_json::json!({ "#bigint": "3" });
            trace["#meta"]["put"]["recipe"][5] = "terminal(3, true)".into();
        }),
        Err("terminal at 6: no range of that number".into())
    );
}

#[test]
fn negative_control_a_differing_data_outside_the_upload_fails_by_name() {
    let mut trace: Value = serde_json::from_str(fixture("conflict_ended")).unwrap();
    assert_eq!(trace["states"][4][STATE]["ev"]["act"], "differ");
    trace["states"][4][STATE]["ev"]["arg"] = serde_json::json!({ "#bigint": "2" });
    trace["#meta"]["put"]["recipe"][3] = "differ(2)".into();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("differ at 4: no fragment of that number".into())
    );
}

#[test]
fn negative_control_a_number_in_another_form_than_the_models_fails_the_trace() {
    for fragment in [
        serde_json::json!({ "#bigint": "1", "extra": "1" }),
        serde_json::json!({ "#bigint": "18446744073709551616" }),
        serde_json::json!(-1),
        serde_json::json!(1.5),
    ] {
        let mut trace: Value = serde_json::from_str(fixture("step_a")).unwrap();
        trace["states"][3][STATE]["ev"]["arg"] = fragment.clone();
        assert_eq!(
            replay(&trace.to_string(), Driver::Faithful),
            Err("fixture number".into()),
            "{fragment}"
        );
    }
}

#[test]
fn negative_control_a_repeated_terminal_fails_at_its_second_state() {
    let mut trace: Value = serde_json::from_str(fixture("out_of_order")).unwrap();
    let terminal = trace["states"][5].clone();
    assert_eq!(terminal[STATE]["ev"]["act"], "terminal");
    let states = trace["states"].as_array_mut().unwrap();
    states.insert(6, terminal);
    let steps = states.len() - 1;
    let meta = &mut trace["#meta"]["put"];
    meta["steps"] = steps.into();
    let entry = meta["recipe"][4].clone();
    meta["recipe"].as_array_mut().unwrap().insert(5, entry);
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("terminal at 6: the range's write command has already completed".into())
    );
}

#[test]
fn negative_control_a_repeated_successor_terminal_fails_at_its_second_state() {
    let mut trace: Value = serde_json::from_str(fixture("revoked_at_data")).unwrap();
    let terminal = trace["states"][8].clone();
    assert_eq!(terminal[STATE]["ev"]["act"], "sterminal");
    let states = trace["states"].as_array_mut().unwrap();
    states.push(terminal);
    let steps = states.len() - 1;
    let meta = &mut trace["#meta"]["put"];
    meta["steps"] = steps.into();
    let recipe = meta["recipe"].as_array_mut().unwrap();
    recipe.push("sterminal(false)".into());
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful),
        Err("sterminal at 9: the successor's write command has already completed".into())
    );
}
