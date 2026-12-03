//! The replay tests run the committed traces of the tenure model `quint/tenure.qnt` against
//! `ServingAuthority::admit`, with each attempt's session minted by the store client from the attempt's own
//! acknowledged write and its boundary value by `Fenced` from a Report of the model's registrant table.
//!
//! # Attempts
//!
//! A model process is one attempt. Hosts `h1`, `h2` and `h3` are the fixtures' hosts A, C and B. The attempt reads
//! the shard record where the model's process reads it, and at the model's `decide` its own client issues the
//! write the request stands for, `Client::bump` or `Client::take_over`, so the store commits it under the write's
//! own condition. An acknowledged commit activates the attempt's session at `reply`; a lost reply drops the
//! client's answer, and the attempt never holds a session. At the step that puts the attempt in the model's `fb`,
//! `Fenced` judges a Report that shows the model's registrants and holder, the authority is built from the
//! session, its gate crosses on that value, and an own-holder Report submitted at the turn's reading opens its
//! window. A trace from the model's `reclaimInit` starts with A serving at `E = 1`, a tenure built the same way.
//! The fencer's steps between the write and the boundary call nothing here.
//!
//! # Comparison
//!
//! After every step the stored shard record's owner, `E` and standby equal the model's, and
//! `ServingAuthority::admit`, on a serving-clock reading that is the trace's turn, answers `Ok` for exactly the
//! attempts the model has `active` past their fencing boundary. Each step must be one that the trace's recipe
//! entry for it records, by its event and by the entry's arguments. The section "Replay against the serving
//! authority" of `quint/README.md` states what the link leaves out.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use super::detect_route_replay_tests::ReplayScratch;
use super::reconcile_tests::replay_driver::states;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::records::{Record, ShardRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::restart::{self};
use crate::failover::retire::Target;
use crate::failover::serving::{
    Cause, Denial, Event, Machine, Operation, OwnReport, Readiness, Token,
};
use crate::failover::takeover::tests as takeover_tests;
use crate::storage::gate_fixture::{bounds_of, cross, deliver, encode_report, limits};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Bumped, Client, Key, Read, StoreError};
use crate::storage::store_tests::{client, shard};
use crate::storage::{Fenced, ServingAuthority, ServingClock, Session};

const MODEL: &[u8] = include_bytes!("../../../../quint/tenure.qnt");
macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("tenure_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

/// The traces `quint/tenure_fixtures.py` writes, one for each of its `RECIPES`.
const FIXTURES: [(&str, &str); 22] = fixtures![
    "arm_preempt_fails",
    "arm_register_fails",
    "fresh_activates",
    "fresh_reply_lost",
    "fresh_timeout_then_commit",
    "restart_preempt_fails_then_rerun",
    "restart_reaches_fb",
    "restart_ready_fails_then_rerun",
    "restart_reply_lost_then_rerun",
    "restart_report1_fails",
    "restart_report2_fails",
    "restart_timeout_then_commit",
    "restart_wins_the_race",
    "takeover_chain_recovers",
    "takeover_crash_registered_then_arm",
    "takeover_crash_then_arm",
    "takeover_paused_refuses_later_holder",
    "takeover_reaches_fb",
    "takeover_reply_lost_then_arm",
    "takeover_stale_designation",
    "takeover_unnamed_refuses",
    "takeover_wins_the_race",
];

/// The actions `quint/tenure_fixtures.py` admits in a recipe, its `ACTIONS`: the recipes the committed traces record
/// must name every one.
const ACTIONS: [&str; 24] = [
    "start",
    "decideAny",
    "decideOf",
    "reply",
    "timeout",
    "command",
    "observe",
    "freshReport",
    "freshWrite",
    "restartRecords",
    "restartReady",
    "restartReport1",
    "restartBump",
    "restartPreempt",
    "restartRegister",
    "restartReread",
    "restartLineagePreempt",
    "restartReport2",
    "restartDeviceFail",
    "takeoverStart",
    "takeoverReport1",
    "takeoverPreempt",
    "takeoverCrash",
    "nameStandby",
];

/// The events the committed traces must reach, by the name the model's `ev.act` gives each: every event a recipe
/// action records.
const EVENTS: [&str; 24] = [
    "start",
    "nameStandby",
    "restartLineagePreemptFailed",
    "decide",
    "reply",
    "timeout",
    "command",
    "observe",
    "freshReport",
    "freshWrite",
    "restartRecords",
    "restartReady",
    "restartReport1",
    "restartBump",
    "restartPreempt",
    "restartRegister",
    "restartReread",
    "restartLineagePreempt",
    "restartReport2",
    "restartDeviceFail",
    "takeoverStart",
    "takeoverReport1",
    "takeoverPreempt",
    "takeoverCrash",
];

/// Whether the recipe action `action` records the event `act`: both decisions record `decide`, a failed device
/// step records the event of the phase it fails in, and every other action records its own name.
fn records(action: &str, act: &str) -> bool {
    match action {
        "decideAny" | "decideOf" => act == "decide",
        "restartDeviceFail" => matches!(act, "restartDeviceFail" | "restartLineagePreemptFailed"),
        own => act == own,
    }
}

/// A recipe entry's action and arguments: `reply(2)` is `reply` with `2`, `observe(1, "planned")` is `observe`
/// with `1` and `planned`, and `decideAny` has none.
fn call(entry: &str) -> Option<(&str, Vec<&str>)> {
    let Some((action, rest)) = entry.split_once('(') else {
        return Some((entry, Vec::new()));
    };
    let arguments = rest.strip_suffix(')')?.split(", ");
    Some((action, arguments.map(|a| a.trim_matches('"')).collect()))
}

/// The cause of the observation the state `st` records for process `id` at its own turn.
fn observed(st: &Value, id: u64) -> Option<&str> {
    let turn = var(st, "turn").as_u64()?;
    let observed = var(st, "observations")["#set"].as_array()?;
    let mut tuples = observed.iter().map(|o| &o["#tup"]);
    let own = tuples.find(|o| o[0].as_u64() == Some(id) && o[2].as_u64() == Some(turn))?;
    own[1].as_str()
}

/// Whether the step from `before` to `after` shows that the preempt of restart `id` unregistered its own key:
/// `None` where the registrants show neither, since the key was not registered or did not hold before the step.
fn unregistered(before: &Value, after: &Value, id: u64) -> Option<bool> {
    let key = at(var(before, "procs"), id, "procs").ok()??["key"].as_str()?;
    let registered = |st: &Value| {
        let keys = var(st, "rc")["regs"]["#set"].as_array()?;
        Some(keys.iter().any(|k| k.as_str() == Some(key)))
    };
    let shows = registered(before)? && var(before, "holder").as_str() == Some(key);
    shows.then(|| registered(after)).flatten().map(|kept| !kept)
}

/// The action the recipe entry `entry` names, when the step from `before` to `after` is one it records: the event
/// is the action's ([`records`]), and each argument is the state's. A process number is the event's process; the
/// host of `start`, `restartRecords` and `takeoverStart` is the host of the process the step starts; the host of
/// `nameStandby` is the record's standby; the cause of `observe` is the observation the step records; the flag of
/// `restartPreempt` is what the registrants show, where they show it.
fn named<'a>(entry: &'a str, before: &Value, after: &Value) -> Option<&'a str> {
    let (action, arguments) = call(entry)?;
    let event = var(after, "ev");
    let (act, id) = (event["act"].as_str()?, event["id"].as_u64()?);
    let process = |p: &str| p.parse() == Ok(id);
    let host = |h: &str| host_of(h).ok();
    let bound = match (action, arguments.as_slice()) {
        ("decideAny", arguments) => arguments.is_empty(),
        ("start" | "restartRecords" | "takeoverStart", [h]) => {
            procs(after).ok()?.get(&id).map(|q| q.host) == host(h)
        }
        ("nameStandby", [h]) => id == 0 && record(after).ok()?.2 == host(h),
        ("observe", [p, cause]) => process(p) && observed(after, id) == Some(*cause),
        ("restartPreempt", [p, flag]) => {
            let shown = unregistered(before, after, id);
            process(p) && shown.is_none_or(|shown| flag.parse() == Ok(shown))
        }
        (_, [p]) => process(p),
        _ => false,
    };
    (records(action, act) && bound).then_some(action)
}

/// The model variable `name` of the trace state `st`.
fn var<'a>(st: &'a Value, name: &str) -> &'a Value {
    &st[format!("coreCase::tenure::{name}")]
}

/// The members of the ITF set `v`.
fn members<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>, String> {
    v["#set"].as_array().ok_or(format!("{what} is no set"))
}

/// The value the ITF map `v` holds under the number `key`.
fn at<'a>(v: &'a Value, key: u64, what: &str) -> Result<Option<&'a Value>, String> {
    let rows = v["#map"].as_array().ok_or(format!("{what} is no map"))?;
    Ok(rows
        .iter()
        .find(|row| row[0].as_u64() == Some(key))
        .map(|row| &row[1]))
}

/// The host a model host name or first-attach key stands for: `h1`, `h2` and `h3` are hosts 0, 1 and 2.
fn host_of(name: &str) -> Result<usize, String> {
    ["h1", "h2", "h3"]
        .iter()
        .position(|host| *host == name)
        .ok_or(format!(
            "the model names {name:?}, which is no host of the replay"
        ))
}

/// One model process: its host, its phase and whether it is a takeover.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Proc {
    host: usize,
    phase: String,
    takeover: bool,
}

fn procs(st: &Value) -> Result<BTreeMap<u64, Proc>, String> {
    let rows = var(st, "procs")["#map"]
        .as_array()
        .ok_or("procs is no map")?;
    rows.iter()
        .map(|row| {
            let (id, q) = (row[0].as_u64().ok_or("a process number")?, &row[1]);
            let text = |field: &str| q[field].as_str().ok_or(format!("process {id}'s {field}"));
            let takeover = q["takeover"].as_bool();
            Ok((
                id,
                Proc {
                    host: host_of(text("host")?)?,
                    phase: text("phase")?.to_owned(),
                    takeover: takeover.ok_or(format!("process {id}'s takeover"))?,
                },
            ))
        })
        .collect()
}

/// The model's shard record: its owner, `E` and standby.
fn record(st: &Value) -> Result<(usize, u64, Option<usize>), String> {
    let rec = var(st, "rec");
    let standby = rec["standby"].as_str().ok_or("rec.standby")?;
    Ok((
        host_of(rec["owner"].as_str().ok_or("rec.owner")?)?,
        rec["e"].as_u64().ok_or("rec.e")?,
        (!standby.is_empty())
            .then(|| host_of(standby))
            .transpose()?,
    ))
}

/// The pairs of hosts 0, 1 and 2: A's is the fresh fixture's on a trace from `init`, whose volume enrolls it at
/// the first acquisition, and the restart fixture's otherwise.
fn pairs(fresh: bool) -> [Pair; 3] {
    let own = if fresh {
        fresh_tests::own()
    } else {
        restart_tests::own()
    };
    [own, takeover_tests::c_pair(), takeover_tests::b_pair()]
}

fn host(h: usize) -> crate::failover::records::Host {
    [
        restart_tests::host(),
        takeover_tests::c_host(),
        takeover_tests::b_host(),
    ][h]
}

/// How the replay drives the code: as the model's steps say, or with the one defect a control plants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// The replay delivers no withdrawal at an observation.
    KeepsServing,
    /// The replay delivers an attempt's own-holder Report ahead of its last check that the authority is closed.
    OpensEarly,
}

/// One model process in the replay.
struct Attempt {
    host: usize,
    takeover: bool,
    /// The attempt's own client and the shard record its write conditions on.
    client: Client<Shared, MemLog>,
    read: Option<Read<ShardRecord>>,
    /// The client's answer to the attempt's write, from the store's decision until the reply.
    decided: Option<Result<Bumped, StoreError>>,
    /// The session of the attempt's acknowledged write, until its boundary.
    session: Option<Session>,
    authority: Option<(ServingAuthority, Token)>,
}

/// A serving clock that reads the turn of the trace state the replay stands at.
struct Turn(Rc<Cell<u64>>);

impl ServingClock for Turn {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

struct Replay {
    store: Shared,
    fresh: bool,
    driver: Driver,
    turn: Rc<Cell<u64>>,
    attempts: BTreeMap<u64, Attempt>,
}

impl Replay {
    /// The world of `root`: for `fresh` the fresh fixture's records at `E = 0`; for `serving` the three hosts
    /// enrolled on A's volume, A's own acknowledged bump to `E = 1`, C designated, and A's attempt serving on a
    /// boundary value minted from a Report of A's pair as the one holder.
    fn new(root: &str, driver: Driver) -> Result<Self, String> {
        let fresh = match root {
            "fresh" => true,
            "serving" => false,
            other => return Err(format!("fixture root {other}")),
        };
        let store = if fresh {
            fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record())
        } else {
            restart_tests::store(
                restart_tests::shard_record(0),
                takeover_tests::with_c_and_b(),
            )
        };
        let mut replay = Self {
            store,
            fresh,
            driver,
            turn: Rc::new(Cell::new(0)),
            attempts: BTreeMap::new(),
        };
        if fresh {
            return Ok(replay);
        }
        replay.begin(1, 0, false)?;
        replay.decide(1, true)?;
        replay.reply(1, false)?;
        takeover_tests::designate(&replay.store, Some(takeover_tests::c_host()));
        let holder = Registrant {
            cntlid: 1,
            holder: true,
            pair: pairs(false)[0],
        };
        replay.bound(1, (vec![holder], 2))?;
        Ok(replay)
    }

    /// Starts process `id` of host `h`: its client reads the shard record its write conditions on.
    fn begin(&mut self, id: u64, h: usize, takeover: bool) -> Result<(), String> {
        let mut client = client(&self.store);
        let read = client.read::<ShardRecord>(Key::Shard(shard()));
        let attempt = Attempt {
            host: h,
            takeover,
            client,
            read: Some(read.map_err(|error| format!("attempt {id}'s shard read: {error:?}"))?),
            decided: None,
            session: None,
            authority: None,
        };
        self.attempts.insert(id, attempt);
        Ok(())
    }

    /// The store decides attempt `id`'s request: its client issues the write, the takeover for the tenure its read
    /// names or the bump, and the write commits exactly when the model's store committed.
    fn decide(&mut self, id: u64, commits: bool) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let read = attempt.read.take().ok_or("the store decides no request")?;
        let written = match attempt.takeover {
            true => {
                let target = Target::of(read.value());
                attempt.client.take_over(&read, target, host(attempt.host))
            }
            false => attempt.client.bump(&read),
        };
        let committed = written.is_ok();
        if committed != commits {
            return Err(format!(
                "the store's write commits {committed}, the model commits {commits}"
            ));
        }
        attempt.decided = Some(written);
        Ok(())
    }

    /// The write's reply reaches attempt `id`: an acknowledged commit activates its session, and a lost reply
    /// drops the client's answer.
    fn reply(&mut self, id: u64, lost: bool) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let decided = attempt.decided.take();
        if lost {
            return Ok(());
        }
        if let Ok(bumped) = decided.ok_or("the reply precedes the decision")? {
            let session = Session::activate(bumped).map_err(|refusal| format!("{refusal:?}"))?;
            attempt.session = Some(session);
        }
        Ok(())
    }

    /// Attempt `id` reaches its fencing boundary on a Report that shows `table`: `Fenced` judges the Report for
    /// the attempt's pair, and the authority built from the attempt's session is brought to serving on it.
    fn bound(&mut self, id: u64, table: (Vec<Registrant>, u8)) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let session = attempt.session.take();
        let session =
            session.ok_or(format!("attempt {id} reaches its boundary with no session"))?;
        let (bounds, pairs) = (bounds_of(limits()), pairs(self.fresh));
        let own = pairs[attempt.host];
        let filler = Registrant {
            cntlid: 0,
            holder: false,
            pair: own,
        };
        let mut entries = vec![filler; limits().registrants() as usize];
        let bytes = encode_report(table.1, &table.0);
        let report = restart::parse(limits(), &bytes, &mut entries)
            .map_err(|refusal| format!("attempt {id}'s Report: {refusal:?}"))?;
        let fenced = match self.fresh {
            true => Fenced::fresh(&report, own, &bounds),
            false => Fenced::restarted(&report, own, &pairs, &bounds),
        };
        let fenced = fenced.map_err(|refusal| format!("attempt {id}'s boundary: {refusal:?}"))?;
        let clock = Box::new(Turn(Rc::clone(&self.turn)));
        let authority =
            ServingAuthority::new(bounds, Machine::new(bounds, &session), clock, session);
        let serving = self.serve(authority, Some(fenced), own)?;
        self.attempts
            .get_mut(&id)
            .ok_or("no such attempt")?
            .authority = Some(serving);
        Ok(())
    }

    /// Brings `authority` from its fencing boundary to serving, as the attach's gate and bootstrap do: the gate
    /// crosses on `fenced`, or on the value the authority carries, then recovered reads and fills open and an
    /// own-holder Report submitted at this turn's reading opens the window. Behind the crossing and behind each
    /// readiness event the authority must refuse a device read, a fill and a reply under the crossing's token.
    fn serve(
        &self,
        mut authority: ServingAuthority,
        fenced: Option<Fenced>,
        own: Pair,
    ) -> Result<(ServingAuthority, Token), String> {
        let token = cross(&mut authority, fenced).ok_or("the gate refuses the boundary value")?;
        let now = self.turn.get();
        let report = Event::OwnHolder(OwnReport {
            pair: own,
            lineage: token.lineage,
            submitted_at: now,
            certified_at: now,
        });
        let mut ready = vec![
            Event::Readiness(Readiness::ReadReady { token }),
            Event::Readiness(Readiness::AllocationReady { token }),
        ];
        if self.driver == Driver::OpensEarly {
            ready.push(report);
        }
        closed(&answers(&authority, token))?;
        for event in ready {
            deliver(&mut authority, event);
            closed(&answers(&authority, token))?;
        }
        deliver(&mut authority, report);
        Ok((authority, token))
    }

    fn stored(&self) -> Result<ShardRecord, String> {
        let key = Key::Shard(shard());
        let item = self.store.0.borrow().current(&key).cloned();
        let item = item.ok_or("the store holds no shard record")?;
        ShardRecord::decode(&item.value).map_err(|error| format!("the shard record: {error:?}"))
    }

    /// The registrant table of the model state `st`: each registered key under its host's pair, the holder marked,
    /// and reservation type 2 while a key holds.
    fn table(&self, st: &Value) -> Result<(Vec<Registrant>, u8), String> {
        let holding = var(st, "holding").as_bool().ok_or("holding")?;
        let holder = var(st, "holder").as_str().ok_or("holder")?;
        let mut keys = BTreeSet::new();
        for key in members(&var(st, "rc")["regs"], "rc.regs")? {
            keys.insert(host_of(key.as_str().ok_or("a registered key")?)?);
        }
        let pairs = pairs(self.fresh);
        let entries = keys.into_iter().map(|h| Registrant {
            cntlid: h as u16 + 1,
            holder: holding && host_of(holder) == Ok(h),
            pair: pairs[h],
        });
        Ok((entries.collect(), if holding { 2 } else { 0 }))
    }

    /// Runs the Rust of the model step from `before` to `after` for the process the step's event names. The
    /// fencer's steps between an attempt's write and its boundary call nothing.
    fn step(&mut self, after: &Value) -> Result<(), String> {
        let event = var(after, "ev");
        let act = event["act"].as_str().ok_or("ev.act")?;
        let id = event["id"].as_u64().ok_or("ev.id")?;
        self.turn.set(var(after, "turn").as_u64().ok_or("turn")?);
        let q = procs(after)?.remove(&id);
        let q = move || q.clone().ok_or(format!("the model holds no process {id}"));
        match act {
            "start" | "restartRecords" | "takeoverStart" => {
                let q = q()?;
                self.begin(id, q.host, q.takeover)
            }
            "nameStandby" => {
                let standby = record(after)?.2.map(host);
                takeover_tests::designate(&self.store, standby);
                Ok(())
            }
            "decide" => {
                let decided = at(var(after, "decided"), id, "decided")?;
                let commits = decided.and_then(Value::as_bool).ok_or("no decision")?;
                self.decide(id, commits)
            }
            "reply" => self.reply(id, false),
            "timeout" => self.reply(id, true),
            "freshReport" | "restartReport2" if at(var(after, "fb"), id, "fb")?.is_some() => {
                self.bound(id, self.table(after)?)
            }
            "freshWrite" | "command" => self.effect(id),
            "observe" => self.observe(id, after),
            "freshReport"
            | "restartReport2"
            | "restartReady"
            | "restartReport1"
            | "restartBump"
            | "restartPreempt"
            | "restartRegister"
            | "restartReread"
            | "restartLineagePreempt"
            | "restartDeviceFail"
            | "restartLineagePreemptFailed"
            | "takeoverReport1"
            | "takeoverPreempt"
            | "takeoverCrash" => Ok(()),
            other => Err(format!("the replay maps no Rust call to {other}")),
        }
    }

    /// What `admit` answers attempt `id` at this turn's reading: `Ok` when it admits a device read, a fill and a
    /// reply under the attempt's token, the denial of the read when it refuses all three.
    fn admits(&self, id: u64) -> Result<Result<(), String>, String> {
        let attempt = self.attempts.get(&id).ok_or("no such attempt")?;
        let Some((authority, token)) = &attempt.authority else {
            return Ok(Err("no boundary value".into()));
        };
        let agreed = agreed(&answers(authority, *token));
        Ok(agreed
            .map_err(|differ| format!("attempt {id}'s {differ}"))?
            .map(|_| ()))
    }

    /// An effect of attempt `id`'s tenure: `admit` must answer `Ok`.
    fn effect(&self, id: u64) -> Result<(), String> {
        self.admits(id)?
            .map_err(|denial| format!("attempt {id}'s effect is refused: {denial}"))
    }

    /// Attempt `id` observes the loss the model's step records and withdraws.
    fn observe(&mut self, id: u64, after: &Value) -> Result<(), String> {
        let fence = u64::MAX;
        let cause = match observed(after, id).ok_or("the step records no observation")? {
            "flipped" => Cause::Flipped,
            "newerFence" => Cause::NewerFence { page: 0, fence },
            "laterTenure" => Cause::LaterTenure,
            "regression" => Cause::Regression,
            "trigger" => Cause::Attachment,
            "planned" => Cause::Planned,
            other => return Err(format!("the replay maps no cause to {other}")),
        };
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let (authority, _) = attempt.authority.as_mut().ok_or("no boundary value")?;
        if self.driver != Driver::KeepsServing {
            deliver(authority, Event::Withdraw(cause));
        }
        Ok(())
    }

    /// Compares the Rust with the model state `st`: the stored record, and for every process what `admit`
    /// answers its attempt.
    fn compare(&self, st: &Value) -> Result<(), String> {
        let (stored, (owner, e, standby)) = (self.stored()?, record(st)?);
        let named = (stored.owner, u64::from(stored.attempts)) == (host(owner), e)
            && (self.fresh || stored.standby == standby.map(host));
        if !named {
            return Err(format!(
                "the store holds {stored:?}, the model {:?}",
                var(st, "rec")
            ));
        }
        let procs = procs(st)?;
        if !procs.keys().eq(self.attempts.keys()) {
            let (model, replay) = (procs.keys(), self.attempts.keys());
            return Err(format!(
                "the model's processes are {model:?}, the attempts {replay:?}"
            ));
        }
        for (id, q) in &procs {
            let fb = at(var(st, "fb"), *id, "fb")?.is_some();
            match (self.admits(*id)?, q.phase == "active" && fb) {
                (Ok(()), true) | (Err(_), false) => {}
                (Ok(()), false) => {
                    let phase = &q.phase;
                    return Err(format!(
                        "attempt {id} is admitted, the model has it {phase}, fb {fb}"
                    ));
                }
                (Err(denial), true) => {
                    return Err(format!(
                        "attempt {id} is refused {denial}, the model admits it"
                    ));
                }
            }
        }
        Ok(())
    }
}

/// What `admit` answers a device read, a fill and a reply under one token.
type Answers = [Result<Token, Denial>; 3];

/// What `authority`'s `admit` answers a device read, a fill and a reply under `token` at this turn's reading.
fn answers(authority: &ServingAuthority, token: Token) -> Answers {
    let lineage = token.lineage;
    let operations = [
        Operation::Read,
        Operation::Fill,
        Operation::Reply { lineage },
    ];
    operations.map(|operation| authority.admit(operation, Some(token)))
}

/// What `answers` say together: the read's token when `admit` admits all three operations, the denial of the read
/// when it refuses all three, and an error when the three differ.
fn agreed(answers: &Answers) -> Result<Result<Token, String>, String> {
    match answers {
        [Ok(token), Ok(_), Ok(_)] => Ok(Ok(*token)),
        [Err(_), Err(_), Err(_)] => Ok(Err(format!("{:?}", answers[0]))),
        _ => Err(format!("admissions differ: {answers:?}")),
    }
}

/// The check between an authority's crossing and its window's Report: `admit` must refuse all three operations.
fn closed(answers: &Answers) -> Result<(), String> {
    match agreed(answers) {
        Ok(Err(_)) => Ok(()),
        Ok(Ok(admitted)) => Err(format!("admits {admitted:?} before its window opened")),
        Err(differ) => Err(format!("{differ} before its window opened")),
    }
}

/// What one replayed trace reached: its root, the event of each step, and the action its recipe names for it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Replayed {
    root: String,
    acts: Vec<String>,
    recipe: Vec<String>,
}

/// Replays the trace `json` under `driver`. A step that is not one the recipe's entry for it records, by its event
/// or by an argument ([`named`]), fails, and so does a recipe that names another number of actions than the trace
/// has steps.
fn replay(json: &str, driver: Driver) -> Result<Replayed, String> {
    let (states, meta) = states(json, MODEL, "tenure")?;
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    let root = meta["root"].as_str().ok_or("fixture root")?;
    let mut replay = Replay::new(root, driver)?;
    replay
        .compare(&states[0])
        .map_err(|error| format!("init: {error}"))?;
    let mut replayed = Replayed {
        root: root.to_owned(),
        ..Replayed::default()
    };
    for (step, st) in states.iter().enumerate().skip(1) {
        let act = var(st, "ev")["act"].as_str().ok_or("ev.act")?;
        let recorded = |()| {
            let entry = recipe.get(step - 1).and_then(Value::as_str);
            let entry = entry.ok_or("fixture recipe")?;
            let action = named(entry, &states[step - 1], st);
            Ok(action
                .ok_or(format!("the recipe names {entry}"))?
                .to_owned())
        };
        let action = replay
            .step(st)
            .and_then(|()| replay.compare(st))
            .and_then(recorded)
            .map_err(|error| format!("{act} at {step}: {error}"))?;
        replayed.acts.push(act.to_owned());
        replayed.recipe.push(action);
    }
    if recipe.len() != replayed.recipe.len() {
        return Err("fixture recipe".into());
    }
    Ok(replayed)
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

/// Every committed trace replays. Together the traces start from both roots, their recipes name every action the
/// generator admits in a recipe, each decision action by its own name, and they reach every event those actions
/// record.
#[test]
fn committed_tenure_traces_replay_and_reach_every_mapped_action() {
    let (mut roots, mut reached, mut named) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut failed = Vec::new();
    for (name, trace) in FIXTURES {
        match replay(trace, Driver::Faithful) {
            Ok(replayed) => {
                roots.insert(replayed.root);
                reached.extend(replayed.acts);
                named.extend(replayed.recipe);
            }
            Err(error) => failed.push(format!("{name}: {error}")),
        }
    }
    assert_eq!(failed, Vec::<String>::new());
    let set =
        |names: &[&str]| -> BTreeSet<String> { names.iter().map(|n| (*n).to_owned()).collect() };
    assert_eq!(roots, set(&["fresh", "serving"]));
    assert_eq!(named, set(&ACTIONS));
    assert_eq!(reached, set(&EVENTS));
}

#[test]
#[ignore = "generated tenure traces; the quint lane runs it with Quint on PATH"]
fn generated_tenure_traces_replay() {
    let traces = ReplayScratch::run("tenure", "tenure_fixtures.py", &["--timeout", "0"]);
    let mut actions = 0;
    for (name, committed) in FIXTURES {
        let generated = traces.trace(name);
        assert_eq!(
            serde_json::from_str::<Value>(&generated).unwrap(),
            serde_json::from_str::<Value>(committed).unwrap(),
            "{name}: the committed trace differs from the model's"
        );
        let replayed =
            replay(&generated, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        actions += replayed.acts.len();
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        FIXTURES.len()
    );
}

#[test]
fn the_fixture_list_names_every_committed_trace() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/failover/tenure_replay_fixtures");
    let committed: BTreeSet<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let listed: BTreeSet<String> = FIXTURES
        .iter()
        .map(|(name, _)| format!("{name}.itf.json"))
        .collect();
    assert_eq!(committed, listed);
}

fn number(n: u64) -> Value {
    serde_json::json!({ "#bigint": n.to_string() })
}

/// The variable `name` of state `index` of the trace `trace`.
fn state<'a>(trace: &'a mut Value, index: usize, name: &str) -> &'a mut Value {
    &mut trace["states"][index][format!("coreCase::tenure::{name}")]
}

/// The value the ITF map `map` holds under the number `key`.
fn row(map: &mut Value, key: u64) -> &mut Value {
    let rows = map["#map"].as_array_mut().unwrap();
    let row = rows.iter_mut().find(|row| row[0] == number(key)).unwrap();
    &mut row[1]
}

/// The committed trace `name` after `edit`, replayed faithfully.
fn altered(name: &str, edit: impl FnOnce(&mut Value)) -> Result<Replayed, String> {
    let mut trace: Value = serde_json::from_str(fixture(name)).unwrap();
    edit(&mut trace);
    replay(&trace.to_string(), Driver::Faithful)
}

/// The trace `name` with state `index` removed and its step count lowered to match, replayed faithfully.
fn dropped(name: &str, index: usize) -> Result<Replayed, String> {
    altered(name, |trace| {
        trace["states"].as_array_mut().unwrap().remove(index);
        let steps = trace["#meta"]["tenure"]["steps"].as_u64().unwrap();
        trace["#meta"]["tenure"]["steps"] = (steps - 1).into();
    })
}

/// A trace with one step dropped fails at the step that follows the gap: with the store's decision dropped the
/// reply finds no answer, and with Report #2's step dropped the first effect finds no boundary value. The same
/// removal with the step count left as it was is refused before the replay.
#[test]
fn negative_control_a_trace_with_a_step_dropped_fails_the_tenure_replay() {
    let name = "takeover_reaches_fb";
    assert_eq!(
        dropped(name, 2).unwrap_err(),
        "reply at 2: the reply precedes the decision"
    );
    assert_eq!(
        dropped(name, 6).unwrap_err(),
        "command at 6: attempt 2's effect is refused: no boundary value"
    );
    let short = altered(name, |trace| {
        trace["states"].as_array_mut().unwrap().remove(2);
    });
    assert_eq!(short.unwrap_err(), "fixture length");
}

/// Each compared part of a trace, altered alone, fails the replay at the altered state: the record, the decision,
/// `fb`, a phase, the holder the boundary's Report shows, the event's action and process, the observation's
/// cause, the action, the process, the host and the cause the recipe names for a step, the recipe's length, and
/// the trace's root and digest. A restart's preempt whose recipe flag differs from what the registrants show fails
/// at the preempt.
#[test]
fn negative_control_an_altered_tenure_trace_fails_at_the_altered_state() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit, &str); 15] = [
        (
            "the record",
            |t| state(t, 3, "rec")["e"] = number(3),
            "reply at 3: the store holds ",
        ),
        (
            "the decision",
            |t| *row(state(t, 2, "decided"), 2) = false.into(),
            "decide at 2: the store's write commits true, the model commits false",
        ),
        (
            "fb",
            |t| {
                for index in 6..=7 {
                    let fb = state(t, index, "fb")["#map"].as_array_mut().unwrap();
                    fb.truncate(1);
                }
            },
            "command at 7: attempt 2's effect is refused: no boundary value",
        ),
        (
            "a phase",
            |t| row(state(t, 7, "procs"), 2)["phase"] = "withdrawn".into(),
            "command at 7: attempt 2 is admitted, the model has it withdrawn, fb true",
        ),
        (
            "the holder the boundary's Report shows",
            |t| *state(t, 6, "holder") = "h1".into(),
            "restartReport2 at 6: attempt 2's boundary: ",
        ),
        (
            "an action outside the map",
            |t| state(t, 6, "ev")["act"] = "reportPoll".into(),
            "reportPoll at 6: the replay maps no Rust call to reportPoll",
        ),
        (
            "the process",
            |t| state(t, 9, "ev")["id"] = number(2),
            "observe at 9: the step records no observation",
        ),
        (
            "the cause",
            |t| state(t, 9, "observations")["#set"][0]["#tup"][1] = "unknown".into(),
            "observe at 9: the replay maps no cause to unknown",
        ),
        (
            "the action the recipe names for a step",
            |t| t["#meta"]["tenure"]["recipe"][1] = "reply(2)".into(),
            "decide at 2: the recipe names reply(2)",
        ),
        (
            "the process the recipe names for a step",
            |t| t["#meta"]["tenure"]["recipe"][2] = "reply(1)".into(),
            "reply at 3: the recipe names reply(1)",
        ),
        (
            "the host the recipe names for a started process",
            |t| t["#meta"]["tenure"]["recipe"][0] = "takeoverStart(\"h3\")".into(),
            "takeoverStart at 1: the recipe names takeoverStart(\"h3\")",
        ),
        (
            "the cause the recipe names for an observation",
            |t| t["#meta"]["tenure"]["recipe"][8] = "observe(1, \"flipped\")".into(),
            "observe at 9: the recipe names observe(1, \"flipped\")",
        ),
        (
            "the recipe's length",
            |t| {
                let recipe = t["#meta"]["tenure"]["recipe"].as_array_mut().unwrap();
                recipe.push("command(2)".into());
            },
            "fixture recipe",
        ),
        (
            "the root",
            |t| t["#meta"]["tenure"]["root"] = "other".into(),
            "fixture root other",
        ),
        (
            "the digest",
            |t| t["#meta"]["tenure"]["model_sha256"] = "0".into(),
            "fixture model digest",
        ),
    ];
    for (name, edit, expected) in cases {
        let error = altered("takeover_reaches_fb", edit).unwrap_err();
        assert!(error.starts_with(expected), "{name}: {error}");
    }
    let flag = altered("restart_reaches_fb", |t| {
        t["#meta"]["tenure"]["recipe"][7] = "restartPreempt(2, true)".into();
    });
    assert_eq!(
        flag.unwrap_err(),
        "restartPreempt at 8: the recipe names restartPreempt(2, true)"
    );
}

/// An owner that is not withdrawn at its observation is still admitted where the model has it withdrawn.
#[test]
fn negative_control_an_observation_that_withdraws_nothing_fails_at_the_observation() {
    let serving = replay(fixture("takeover_reaches_fb"), Driver::KeepsServing).unwrap_err();
    assert_eq!(
        serving,
        "observe at 9: attempt 1 is admitted, the model has it withdrawn, fb true"
    );
}

/// An own-holder Report delivered ahead of the last check opens the window under it: the replay fails at the
/// boundary's step, in the tenure a trace from `reclaimInit` starts with and at a first acquisition's `freshReport`.
#[test]
fn negative_control_a_window_opened_ahead_of_the_check_fails_at_the_boundary() {
    let serving = Replay::new("serving", Driver::OpensEarly).err().unwrap();
    assert!(serving.starts_with("admits Token"), "{serving}");
    assert!(serving.ends_with(" before its window opened"), "{serving}");
    let fresh = replay(fixture("fresh_activates"), Driver::OpensEarly).unwrap_err();
    assert!(
        fresh.starts_with("freshReport at 4: admits Token"),
        "{fresh}"
    );
    assert!(fresh.ends_with(" before its window opened"), "{fresh}");
}

/// The check itself, on answers the replay cannot make the machine give: it fails when `admit` answers `Ok` for
/// all three operations, and when it answers `Ok` for one of them alone, whichever the one.
#[test]
fn negative_control_an_operation_admitted_before_the_window_fails_the_check() {
    let mut replay = Replay::new("serving", Driver::Faithful).unwrap();
    let attempt = replay.attempts.get_mut(&1).unwrap();
    let (authority, token) = attempt.authority.as_mut().unwrap();
    let open = answers(authority, *token);
    assert_eq!(
        closed(&open).unwrap_err(),
        format!("admits {token:?} before its window opened")
    );
    deliver(authority, Event::Withdraw(Cause::Planned));
    let refused = answers(authority, *token);
    assert_eq!(closed(&refused), Ok(()));
    for one in 0..3 {
        let mut answers = refused;
        answers[one] = open[one];
        assert_eq!(
            closed(&answers).unwrap_err(),
            format!("admissions differ: {answers:?} before its window opened")
        );
    }
}
