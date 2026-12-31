//! The replay tests run the committed traces of the tenure model `quint/tenure.qnt` against the `Fencer` sequences
//! of a first acquisition (`Fresh::run`), a same-host restart (`Restart::run`), the resume of a first acquisition
//! behind that restart's `Unheld` refusal (`Fresh::resume`) and a takeover (`Takeover::run`),
//! against `ServingAuthority::admit`, and against the planned transfer's job (`Job::Transfer`), over the shared driver
//! of `replay_driver`.
//!
//! # Attempts
//!
//! A model process is one attempt: one sequence over a `Fencer` of its own, on a thread of its own. Its store
//! requests cross the shared `Proxy`, and its device calls wait on the same channel ([`Parked`]) until the model's
//! step answers them, so each request and each device call falls on the step that names it. Hosts `h1`, `h2` and
//! `h3` are the fixtures' hosts A, C and B. A trace from the model's `reclaimInit` starts with A serving at
//! `E = 1`, a tenure the replay builds from A's own acknowledged bump and a Report of A's pair holding. A restart
//! on a trace from the model's `init` is the start of A behind its first acquisition: the restart sequence and,
//! behind its `Unheld` refusal, `Fresh::resume` over the same fencer, in the order `host::recover` runs them.
//!
//! # Transfer
//!
//! The transfer is an operation of the serving attempt, on a thread of its own: the lane's job over a client whose
//! requests cross the attempt's proxy. The model's `planDrain` leaves the attempt serving. There the replay supplies a
//! checkpoint, clears the fixture's spare to match the model root, and states the standby's limits in the volume
//! record. The job compares those with the limits supplied by the outgoing storage. `transferStart` withdraws the
//! attempt for `Cause::Planned` and starts the job, whose one read is answered and whose shard write is the model's
//! request. The job must end at that write's reply, and its completion is the phase behind `transferReply` or
//! `transferTimeout`.
//!
//! # Device
//!
//! The reservation table is the model's: before a call's commands execute, the attempt's driver double takes the
//! registrants and the holder of the model's state, the state the step starts from, or the state it leaves for the
//! fresh Report, and a call the model fails completes with a failing status. The commands each fencer issued are
//! read back from its double's log.
//!
//! # Comparison
//!
//! After every step the stored shard record's owner and `E` equal the model's, and so does its standby on traces from
//! `reclaimInit`, the store's decisions so far
//! are the model's `decided`, each attempt stands at the
//! request or device call its phase names or ended with the result its phase names, the device events of each
//! attempt are the ones the steps so far name, the attempts whose fencer connected are the model's `deviceActs`,
//! the attempts that issued a Register, an Acquire or a preempt are the ones the model's `fencing` holds, and
//! `ServingAuthority::admit` answers `Ok` for exactly the attempts the model has `active` or `draining` past their
//! fencing boundary: the model gives a draining attempt no command, and the code admits until the withdrawal. A first
//! acquisition is compared from its first `freshWrite`, the step at which `Fresh::run` returns
//! its boundary value; the model's boundary is `freshReport`. A restart on the resume is compared from its
//! `freshWrite` as well, where `Fresh::resume` returns that value; the model's boundary is `resumeReport`.
//! A restart on the lineage arm stands, after its
//! bump's reply, at its Register where the model's process holds `registered` false and at its volume reread
//! where it holds it true: the model and `Restart::run` both register only where Report #1 listed no registration
//! of the own key. At that reread, and at the one behind the Register, the read the restart waits at names the
//! volume the stored shard record holds as active. Each step must be one that the trace's recipe entry for it
//! records, by its event and by the entry's arguments. The section "Replay against the fencer and the serving
//! authority" of `quint/README.md` lists the requests with no model step of their own.

// The tests of this module build in the library's test target, where
// `failover`'s own `unit_test!` would give them to `failover_unit`: the
// Quint check of the model runs the replay there by name.
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::Value;

use super::reconcile_tests::replay_driver::{Asked, Message, Op, Proxy, Reply, Shown, states};
use crate::bind::fixture::ReplayScratch;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::{self, Activated, Refusals};
use crate::failover::identity::Exhid;
use crate::failover::reconcile::{Listing, Reconciler, Settle, StandbyGate};
use crate::failover::records::{
    EventKind, NamedCheckpoint, Record, ShardRecord, StatedLimits, VolumeId,
};
use crate::failover::restart::tests::{self as restart_tests, Plant, Stored};
use crate::failover::restart::{self, Check, Driver as DriverRefusal, Failed, Lineage, Restarted};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Denial, Event, Operation, OwnReport, Readiness, Token};
use crate::failover::takeover::tests as takeover_tests;
use crate::failover::takeover::{self};
use crate::host::HostGate;
use crate::host::fencer::{Fencer, KEEPS_COMMAND, Release};
use crate::host::fencer_tests::{Driving, LOOK_READS};
use crate::host::lane::{Done, Job, Lane};
use crate::storage::activation::RECORD_LEN;
use crate::storage::device::BlockWrite;
use crate::storage::device::connect::ConnectError;
use crate::storage::gate_fixture::{
    Control, arena, bounds_of, cross, deliver, encode_report, limits, registry, reserving_as,
};
use crate::storage::owner_fixture::storage;
use crate::storage::store::sim::{AsReconciler, MemLog, Shared};
use crate::storage::store::{
    Client, Key, Outcome, Outgoing, Read, Store, StoreError, Unavailable, Write,
};
use crate::storage::store_tests::{client, shard};
use crate::storage::volume_fixture::{BUFFER, device_with};
use crate::storage::{
    DeviceStatus, Fenced, LineagePreempt, ReservationCommand, SelfPreempt, ServingAuthority,
    ServingClock, Session,
};

const MODEL: &[u8] = include_bytes!("../../../../quint/tenure.qnt");
macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("tenure_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

/// The replay consumes traces that `tenure_fixtures` regenerates.
const FIXTURES: [(&str, &str); 31] = fixtures![
    "arm_preempt_fails",
    "arm_register_fails",
    "fresh_activates",
    "fresh_reply_lost",
    "fresh_settles_ahead_of_the_late_copy",
    "fresh_settles_behind_the_late_copy",
    "fresh_timeout_then_commit",
    "handoff_refused_restart_commands",
    "handoff_refused_then_restart",
    "handoff_target_commands",
    "handoff_target_reaches_fb",
    "handoff_target_report2_refused",
    "handoff_target_reread_refused",
    "handoff_unknown_then_restart",
    "restart_preempt_fails_then_rerun",
    "restart_reaches_fb",
    "restart_ready_fails_then_rerun",
    "restart_refuses_behind_the_fence",
    "restart_reply_lost_then_rerun",
    "restart_report1_fails",
    "restart_report2_fails",
    "restart_timeout_then_commit",
    "restart_wins_the_race",
    "resume_reaches_fb",
    "takeover_after_redesignation",
    "takeover_crash_registered_then_arm",
    "takeover_crash_then_arm",
    "takeover_reaches_fb",
    "takeover_reply_lost_then_arm",
    "takeover_unnamed_refuses",
    "takeover_wins_the_race",
];

/// Action vocabulary for recipes from `tenure_fixtures`.
const ACTIONS: [&str; 32] = [
    "start",
    "decideAny",
    "decideOf",
    "reply",
    "timeout",
    "settle",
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
    "resumeReport",
    "takeoverStart",
    "takeoverReport1",
    "takeoverPreempt",
    "takeoverCrash",
    "nameStandby",
    "fenceEnd",
    "fenceMark",
    "planDrain",
    "transferStart",
    "transferReply",
    "transferTimeout",
];

/// The events the committed traces must reach, by the name the model's `ev.act` gives each: every event a recipe
/// action records.
const EVENTS: [&str; 32] = [
    "start",
    "nameStandby",
    "restartLineagePreemptFailed",
    "decide",
    "reply",
    "timeout",
    "settle",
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
    "resumeReport",
    "takeoverStart",
    "takeoverReport1",
    "takeoverPreempt",
    "takeoverCrash",
    "fenceEnd",
    "fenceMark",
    "planDrain",
    "transferStart",
    "transferReply",
    "transferTimeout",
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
/// `nameStandby` is the record's standby; the host of `fenceEnd` and `fenceMark` is the host of the attach entry the
/// event numbers; the cause of `observe` is the observation the step records; the flag of `restartPreempt` is what
/// the registrants show, where they show it.
fn named<'a>(entry: &'a str, before: &Value, after: &Value) -> Option<&'a str> {
    let (action, arguments) = call(entry)?;
    let event = var(after, "ev");
    let (act, id) = (event["act"].as_str()?, event["id"].as_u64()?);
    let process = |p: &str| p.parse() == Ok(id);
    let host = |h: &str| host_of(h).ok();
    let bound = match (action, arguments.as_slice()) {
        ("decideAny", arguments) => arguments.is_empty(),
        ("fenceEnd" | "fenceMark", [h]) => entry_host(after, id).ok() == host(h),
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

/// The values of the ITF map `v` by their number. A row that is no pair of a number and a value, and a number that
/// stands twice, refuse the map.
fn rows<'a>(v: &'a Value, what: &str) -> Result<BTreeMap<u64, &'a Value>, String> {
    let mut rows = BTreeMap::new();
    for row in v["#map"].as_array().ok_or(format!("{what} is no map"))? {
        let Some([key, value]) = row.as_array().map(Vec::as_slice) else {
            return Err(format!("{what} holds a row that is no pair"));
        };
        let key = key.as_u64().ok_or(format!("a number of {what}"))?;
        if rows.insert(key, value).is_some() {
            return Err(format!("{what} holds {key} twice"));
        }
    }
    Ok(rows)
}

/// The value the ITF map `v` holds under the number `key`.
fn at<'a>(v: &'a Value, key: u64, what: &str) -> Result<Option<&'a Value>, String> {
    Ok(rows(v, what)?.remove(&key))
}

/// Whether the ITF set `v` of numbers holds `key`.
fn holds(v: &Value, key: u64, what: &str) -> Result<bool, String> {
    Ok(members(v, what)?
        .iter()
        .any(|member| member.as_u64() == Some(key)))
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

/// One model process: its host, its phase, the key it captured for its preempt, for a restart on the lineage arm or
/// on the resume whether its Report #1 listed a registration of its own key, and whether that Report #1 took the
/// resume of a first acquisition.
#[derive(Debug, Clone)]
struct Proc {
    host: usize,
    phase: String,
    prkey: String,
    registered: bool,
    resume: bool,
}

fn procs(st: &Value) -> Result<BTreeMap<u64, Proc>, String> {
    rows(var(st, "procs"), "procs")?
        .into_iter()
        .map(|(id, q)| {
            let text = |field: &str| q[field].as_str().ok_or(format!("process {id}'s {field}"));
            let registered = q["registered"].as_bool();
            let resume = q["resume"].as_bool();
            Ok((
                id,
                Proc {
                    host: host_of(text("host")?)?,
                    phase: text("phase")?.to_owned(),
                    prkey: text("prkey")?.to_owned(),
                    registered: registered.ok_or(format!("process {id}'s registered"))?,
                    resume: resume.ok_or(format!("process {id}'s resume"))?,
                },
            ))
        })
        .collect()
}

/// The host of the model's attach entry `i` in the state `st`.
fn entry_host(st: &Value, i: u64) -> Result<usize, String> {
    let entry = at(&var(st, "rc")["attaches"], i, "rc.attaches")?;
    let entry = entry.ok_or(format!("the model holds no attach entry {i}"))?;
    host_of(entry["host"].as_str().ok_or("an attach entry's host")?)
}

/// The host that the model's pending transfer of process `id` names as its recipient.
fn recipient(st: &Value, id: u64) -> Result<usize, String> {
    let pending = members(var(st, "pending"), "pending")?;
    let own =
        |request: &&Value| request["id"].as_u64() == Some(id) && request["kind"] == "transfer";
    let request = pending.iter().find(own);
    let request = request.ok_or(format!(
        "the model holds no pending transfer of process {id}"
    ))?;
    host_of(request["to"].as_str().ok_or("a pending transfer's to")?)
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

/// For each host, `fenced` returns the state of its newest `rc` attach entry and a boolean indicating the takeover
/// fence's mark. An entry the takeover fence detaches keeps its pair and stays `ended` until the owner drops the pair.
fn fenced(st: &Value) -> Result<Vec<(String, bool)>, String> {
    let mut newest = BTreeMap::new();
    // The rows ascend by entry number, so the last insert for a host is its newest entry.
    for a in rows(&var(st, "rc")["attaches"], "rc.attaches")?.into_values() {
        let h = host_of(a["host"].as_str().ok_or("an attach entry's host")?)?;
        newest.insert(h, a);
    }
    (0..3)
        .map(|h| {
            let a = newest
                .get(&h)
                .ok_or(format!("host {h} has no attach entry"))?;
            let text = |field: &str| a[field].as_str().ok_or(format!("host {h}'s entry {field}"));
            let state = text("state")?;
            let pair = a["pair"]
                .as_bool()
                .ok_or(format!("host {h}'s entry pair"))?;
            let marked = state == "ended" && pair && text("req")? == "deposed";
            Ok((state.to_owned(), marked))
        })
        .collect()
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

fn local(h: usize) -> Stored {
    match h {
        0 => restart_tests::sample(),
        1 => takeover_tests::stored_c(),
        _ => takeover_tests::stored_b(),
    }
}

/// The device events of one attempt, in order: the connect, each reservation command its driver double logged
/// with the host whose key it names, each medium admission with the reservation commands logged before it, and
/// the count of medium commands.
fn events(table: &Control, connected: bool, pairs: [Pair; 3]) -> Vec<String> {
    let table = table.borrow();
    let name = |key: crate::failover::identity::Key| {
        let host = pairs.iter().position(|pair| pair.key == key);
        host.map_or(format!("{key:?}"), |h| format!("h{}", h + 1))
    };
    let mut log: Vec<String> = connected.then(|| "connect".into()).into_iter().collect();
    log.extend(table.log.iter().map(|command| match command {
        ReservationCommand::Register { new } => format!("register {}", name(*new)),
        ReservationCommand::Acquire { current } => format!("acquire {}", name(*current)),
        ReservationCommand::Report { .. } => "report".into(),
        ReservationCommand::PreemptAndAbort(preempt) => {
            format!("preempt {}", name(preempt.pair().key))
        }
        ReservationCommand::PreemptLineage(preempt) => {
            format!("lineage {}", name(preempt.preempted()))
        }
        ReservationCommand::PreemptEnded(preempt) => format!("ended {}", name(preempt.ended())),
    }));
    log.extend(table.admissions.iter().map(|(logged, after)| {
        let medium = if *after { " and a medium command" } else { "" };
        format!("admit after {logged} commands{medium}")
    }));
    log.extend((table.medium > 0).then(|| format!("medium {}", table.medium)));
    log
}

/// The device wait `call` of an attempt, with its device events.
fn asked(call: &'static str, table: &Control, connected: bool, pairs: [Pair; 3]) -> Asked {
    let log = events(table, connected, pairs);
    Asked { call, log }
}

/// The status a device call the model fails completes with.
const FAILING: DeviceStatus = DeviceStatus::Nvme(0x02 << 1);

/// The device half of one attempt: its `Fencer`, with a wait on the replay thread before the connect and before
/// each call that issues a command, and the driver double's events sent after each. The wait's answer sets the
/// table the call's commands execute on and whether the call fails; a failed connect returns its driver unready.
struct Parked<'f, F> {
    fencer: &'f mut F,
    proxy: Proxy,
    table: Control,
    connected: Rc<Cell<bool>>,
    unready: Rc<Cell<bool>>,
    pairs: [Pair; 3],
}

impl<F> Parked<'_, F> {
    fn wait(&self, call: &'static str) -> Result<(), Failed> {
        let wait = asked(call, &self.table, self.connected.get(), self.pairs);
        let shown = self.proxy.device(wait).ok_or(Failed(None))?;
        let mut table = self.table.borrow_mut();
        if let Some((entries, rtype)) = shown.table {
            (table.entries, table.rtype) = (entries, rtype);
        }
        match (shown.fails, self.connected.get()) {
            (true, false) => self.unready.set(true),
            (true, true) => table.fail_after = Some((0, FAILING)),
            (false, _) => {}
        }
        Ok(())
    }

    /// Sends the events the call left and returns the call's `result`.
    fn told<T>(&self, result: T) -> T {
        let done = asked("done", &self.table, self.connected.get(), self.pairs);
        let _ = self.proxy.device(done);
        result
    }
}

impl<F: restart::Device> restart::Device for Parked<'_, F> {
    fn start(&mut self) -> Result<(), DriverRefusal> {
        self.wait("start").map_err(|_| DriverRefusal::LiveQueues)?;
        let started = self.fencer.start();
        self.told(started)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.fencer.ready()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.fencer.set_host_id(exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.wait("report")?;
        let report = self.fencer.report();
        self.told(report)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.wait("preempt")?;
        let preempted = self.fencer.preempt(preempt);
        self.told(preempted)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.wait("register")?;
        let registered = self.fencer.register(own);
        self.told(registered)
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.wait("lineage")?;
        let preempted = self.fencer.preempt_lineage(preempt);
        self.told(preempted)
    }
}

impl<F: takeover::Device> takeover::Device for Parked<'_, F> {
    fn start(&mut self) -> Result<(), DriverRefusal> {
        self.wait("start").map_err(|_| DriverRefusal::LiveQueues)?;
        let started = self.fencer.start();
        self.told(started)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.fencer.ready()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.fencer.set_host_id(exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.wait("report")?;
        let report = self.fencer.report();
        self.told(report)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.wait("register")?;
        let registered = self.fencer.register(own);
        self.told(registered)
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.wait("lineage")?;
        let preempted = self.fencer.preempt(preempt);
        self.told(preempted)
    }
}

impl<F: fresh::Device> fresh::Device for Parked<'_, F> {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.wait("start")?;
        let set = self.fencer.set_host_id(exhid);
        self.told(set)
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.wait("register")?;
        let registered = self.fencer.register(own);
        self.told(registered)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.wait("acquire")?;
        let acquired = self.fencer.acquire(own);
        self.told(acquired)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.wait("report")?;
        let report = self.fencer.report();
        self.told(report)
    }

    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &crate::storage::Session,
    ) -> Result<Option<crate::storage::Unwritten>, Failed> {
        self.wait("write")?;
        self.fencer.look(fenced, units, session)
    }

    fn write(
        &mut self,
        fenced: &Fenced,
        unit: u64,
        bytes: &[u8; RECORD_LEN],
    ) -> Result<(), Failed> {
        let written = self.fencer.write(fenced, unit, bytes);
        self.told(written)
    }

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed> {
        self.fencer.read(fenced, unit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fresh,
    Restart,
    Takeover,
}

/// What a sequence returned at its fencing boundary.
enum Fb {
    Restarted(Box<Restarted>),
    Activated(Box<Activated>),
}

/// How the replay drives the code: as the model's steps say, or with the one defect a control plants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// Each attempt's fencer runs its connect before its sequence starts.
    ConnectsFirst,
    /// The restart's lineage arm registers and preempts before its bump (`Plant::PreemptBeforeBump`).
    PreemptsBeforeBump,
    /// The restart starts its device before its record reads (`Plant::StartBeforeRecords`).
    StartsBeforeRecords,
    /// The restart's lineage arm rereads its shard record before its volume record
    /// (`Plant::ShardRereadBeforeVolume`).
    RereadsShardBeforeVolume,
    /// The fencer's release submits a Report it does not wait for (`KEEPS_COMMAND`).
    KeepsCommand,
    /// The replay delivers no withdrawal at an observation or ahead of a transfer's job.
    KeepsServing,
    /// The transfer's thread reads the active volume's record again behind the job's completion.
    RereadsBehindTransfer,
    /// The replay delivers an attempt's own-holder Report ahead of its last check that the authority is closed.
    OpensEarly,
    /// The replay skips the model's `fenceMark`, so takeover step 1 sees an unmarked fence.
    SkipsMark,
    /// The replay stores this volume as the shard record's active one behind the reply of a lineage arm's bump.
    NamesActive(VolumeId),
}

/// The first word of a restart's result: `fb`, or the model phase its refusal stands for.
fn restarted(result: Result<Restarted, restart::Refused>, fb: &Sender<Fb>) -> String {
    let refused = match result {
        Ok(value) => {
            let _ = fb.send(Fb::Restarted(Box::new(value)));
            return "fb".into();
        }
        Err(refused) => refused,
    };
    let failed = |check: &Check| {
        matches!(
            check,
            Check::Ready(_)
                | Check::HostId(_)
                | Check::FirstReport(_)
                | Check::Preempt(_)
                | Check::SecondReport(_)
                | Check::Lineage(Lineage::Register(_) | Lineage::Preempt(_))
        )
    };
    let phase = match &refused.check {
        Check::Lineage(Lineage::Confirm(inner)) if failed(inner) => "refusedDevice",
        check if failed(check) => "refusedDevice",
        Check::Unheld => "refusedUnheld",
        Check::RecordedHolder => "refusedRecorded",
        Check::NotHolding(_) if refused.flip.is_some() => "refusedForeign",
        _ => "refused",
    };
    let flip = if refused.flip.is_some() {
        "flip"
    } else {
        "hold"
    };
    format!("{phase} {flip} {:?}", refused.check)
}

/// The first word of a first acquisition's or a resume's result: `fb`, or `refused` before its check.
fn activated(result: Result<Activated, fresh::Refused>, fb: &Sender<Fb>) -> String {
    match result {
        Ok(value) => {
            let _ = fb.send(Fb::Activated(Box::new(value)));
            "fb".into()
        }
        Err(refused) => format!("refused {:?}", refused.check),
    }
}

/// One attempt of host `h`: the sequence of `kind` over a fencer of its own, whose result string opens with `fb`
/// or the model phase its refusal stands for. A takeover runs for the nomination `target`. The value a sequence
/// returns at its fencing boundary goes to `fb`, and the fencer's release is the attempt's last device wait.
fn attempt(
    (fresh, kind, h): (bool, Kind, usize),
    target: Target,
    driver: Driver,
    fb: Sender<Fb>,
) -> impl FnOnce(Proxy) -> String + Send + 'static {
    move |proxy| {
        let pairs = pairs(fresh);
        let table = registry();
        let (disk, control) = device_with(7, BUFFER);
        let disk = reserving_as(disk, &table, pairs[h], h as u16 + 1);
        let (arena, clock) = (arena(), Driving::new(&control, []));
        let (connected, unready) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let connect = {
            let (connected, unready) = (Rc::clone(&connected), Rc::clone(&unready));
            move || {
                connected.set(true);
                match unready.get() {
                    true => Err(ConnectError::Controller(Box::new(disk))),
                    false => Ok((disk, pairs[h])),
                }
            }
        };
        KEEPS_COMMAND.with(|keeps| keeps.set(driver == Driver::KeepsCommand));
        let mut fencer = Fencer::new(&HostGate::qualified(), connect, limits(), &arena, &clock);
        if driver == Driver::ConnectsFirst {
            let _ = restart::Device::start(&mut fencer);
        }
        let mut device = Parked {
            fencer: &mut fencer,
            proxy: proxy.clone(),
            table: Rc::clone(&table),
            connected: Rc::clone(&connected),
            unready,
            pairs,
        };
        let mut client = Client::open(proxy.clone(), MemLog::default()).unwrap();
        let holder = takeover_tests::holder_of(host(h));
        let sequence = restart_tests::restart_of(shard(), holder);
        let plant = match driver {
            Driver::PreemptsBeforeBump => Some(Plant::PreemptBeforeBump),
            Driver::StartsBeforeRecords => Some(Plant::StartBeforeRecords),
            Driver::RereadsShardBeforeVolume => Some(Plant::ShardRereadBeforeVolume),
            _ => None,
        };
        let result = match kind {
            // A restart on a trace from `init` is the start of the fresh fixture's host behind its first
            // acquisition, in the order `host::recover` runs it: the restart sequence and, behind its `Unheld`
            // refusal, `Fresh::resume` over the same client and fencer. A hold of the resume's admission leaves
            // the restart's refusal as the result.
            Kind::Restart if fresh => {
                let log = fresh_tests::Log::default();
                let mut records = fresh_tests::holding(&log, fresh_tests::local_record());
                let holder = fresh_tests::holder();
                let sequence = restart_tests::restart_of(shard(), holder);
                match sequence.run(&mut client, &records, &mut device) {
                    Err(unheld) if unheld.check == Check::Unheld => {
                        let path = fresh_tests::fresh_of(shard(), holder);
                        let (mut plane, mut refusals) = (fresh_tests::plane(), Refusals::default());
                        let resumed = path.resume(
                            &mut client,
                            &mut plane,
                            &mut records,
                            &mut device,
                            &mut refusals,
                        );
                        match resumed {
                            Ok(result) => activated(result, &fb),
                            Err(_) => restarted(Err(unheld), &fb),
                        }
                    }
                    result => restarted(result, &fb),
                }
            }
            Kind::Restart => {
                let mut run = || restarted(sequence.run(&mut client, &local(h), &mut device), &fb);
                match plant {
                    Some(plant) => restart_tests::with_plant(plant, run),
                    None => run(),
                }
            }
            Kind::Takeover => {
                let taken = takeover_tests::takeover(target, host(h));
                match taken.run(&mut client, &local(h), &mut device) {
                    Ok(value) => {
                        let _ = fb.send(Fb::Restarted(Box::new(value)));
                        "fb".into()
                    }
                    Err(refused) => format!("refused {:?}", refused.check),
                }
            }
            Kind::Fresh => {
                let log = fresh_tests::Log::default();
                let path = fresh_tests::fresh_of(shard(), fresh_tests::holder());
                let mut records = fresh_tests::records(&log);
                let mut plane = fresh_tests::plane();
                let mut refusals = Refusals::default();
                let ran = path.run(
                    &mut client,
                    &mut plane,
                    &mut records,
                    &mut device,
                    &mut refusals,
                );
                activated(ran, &fb)
            }
        };
        let call = match fencer.release() {
            Release::Driver(_) => "driver",
            Release::Outstanding(_) => "outstanding",
            Release::Unconnected => "unconnected",
            Release::Refused => unreachable!("the attempt's connect returns no attach error"),
        };
        let _ = proxy.device(asked(call, &table, connected.get(), pairs));
        result
    }
}

/// The withdrawn owner's transfer of `read` to `target` as the inline lane's job. The result string opens with the
/// model phase that [`Client::transfer`]'s result stands for; a refusal ahead of the shard write names none. With
/// `rereads` the thread reads the active volume's record once more behind the job.
fn transfer(
    read: Read<ShardRecord>,
    outgoing: Outgoing,
    target: crate::failover::records::Host,
    rereads: bool,
) -> impl FnOnce(Proxy) -> String + Send + 'static {
    move |proxy| {
        let (volume, mut again) = (Key::Volume(read.value().active), proxy.clone());
        let storage = storage(8);
        let client = Client::open(proxy, MemLog::default()).unwrap();
        let mut lane = Lane::inline(client, &storage);
        let job = Job::Transfer {
            gate: StandbyGate::qualified(),
            read,
            outgoing,
            target,
            own: storage.stated_limits(BlockWrite::Atomic),
        };
        lane.submit(job).expect("an idle lane takes the job");
        let Some(Done::Transfer { transferred, .. }) = lane.poll() else {
            return "no completion".into();
        };
        if rereads {
            let _ = again.read(&volume);
        }
        match transferred {
            Ok(_) => "transferred".into(),
            Err(StoreError::Refused(_)) => "transferRefused".into(),
            Err(StoreError::Unknown) => "transferUnknown".into(),
            Err(other) => format!("{other:?}"),
        }
    }
}

/// A serving clock that reads the turn of the trace state the replay stands at.
struct Turn(Rc<Cell<u64>>);

impl ServingClock for Turn {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// One model process in the replay.
struct Attempt {
    kind: Kind,
    host: usize,
    /// The running sequence, or the attempt's transfer; `None` for the serving attempt a trace from `reclaimInit`
    /// starts with, and once the operation ended or its process stopped.
    op: Option<Op>,
    fb: Receiver<Fb>,
    /// The device events the steps so far name, and the events the attempt's driver double sent last.
    expect: Vec<String>,
    seen: Vec<String>,
    /// The keys of the sequence's reads the replay answered.
    read: BTreeSet<Key>,
    /// The shard write the model holds as this attempt's request, and the store's outcome once it decided it.
    write: Option<(Key, Write)>,
    outcome: Option<Outcome>,
    /// Whether the write's reply reached the sequence, and whether the lineage arm's reread has its step.
    replied: bool,
    arm: bool,
    reread: bool,
    /// What the sequence returned and its fencer's release, or what the transfer's job returned and `no release`.
    ended: Option<(String, &'static str)>,
    authority: Option<(ServingAuthority, Token)>,
    /// The turn of the step at which the attempt's sequence returned its boundary value.
    bounded: Option<u64>,
    /// The attempt took the model's `planDrain` and has not been withdrawn.
    drains: bool,
}

impl Attempt {
    fn new(kind: Kind, host: usize, op: Option<Op>, fb: Receiver<Fb>) -> Self {
        Self {
            kind,
            host,
            op,
            fb,
            expect: Vec::new(),
            seen: Vec::new(),
            read: BTreeSet::new(),
            write: None,
            outcome: None,
            replied: false,
            arm: false,
            reread: false,
            ended: None,
            authority: None,
            bounded: None,
            drains: false,
        }
    }

    /// Whether the running operation is the attempt's transfer: a sequence returns the boundary value as it ends, so an
    /// attempt that holds one runs no sequence.
    fn transfers(&self) -> bool {
        self.op.is_some() && self.authority.is_some()
    }

    /// Where the attempt stands: the kind of the request or the device call its operation waits at, the first word
    /// of its result, `serving` for the root's attempt with no transfer, or `stopped`.
    fn stands(&self) -> String {
        match (&self.op, &self.ended) {
            (Some(op), _) => match op.pending() {
                Message::Read(_) => "read".into(),
                Message::Write(..) => "write".into(),
                Message::Device(asked) => asked.call.into(),
                Message::Call(..) | Message::Done(_) => "result".into(),
            },
            (None, Some((result, _))) => result.split(' ').next().unwrap_or_default().into(),
            (None, None) if self.authority.is_some() => "serving".into(),
            (None, None) => "stopped".into(),
        }
    }
}

struct Replay {
    store: Shared,
    fresh: bool,
    driver: Driver,
    turn: Rc<Cell<u64>>,
    /// The store's own decisions, by the process whose request it decided last.
    decided: BTreeMap<u64, bool>,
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
            decided: BTreeMap::new(),
            attempts: BTreeMap::new(),
        };
        if fresh {
            return Ok(replay);
        }
        let mut seed = client(&replay.store);
        let read = seed
            .read::<ShardRecord>(Key::Shard(shard()))
            .map_err(|error| format!("the root's shard read: {error:?}"))?;
        let bumped = seed
            .bump(&read)
            .map_err(|error| format!("the root's bump: {error:?}"))?;
        replay.decided.insert(1, true);
        let session = Session::activate(bumped).map_err(|error| format!("{error:?}"))?;
        takeover_tests::designate(&replay.store, Some(takeover_tests::c_host()));
        let (bounds, own) = (bounds_of(limits()), pairs(false)[0]);
        let holder = Registrant {
            cntlid: 1,
            holder: true,
            pair: own,
        };
        let mut entries = vec![holder; limits().registrants() as usize];
        let report = restart::parse(limits(), &encode_report(2, &[holder]), &mut entries)
            .map_err(|refusal| format!("the root's Report: {refusal:?}"))?;
        let fenced = Fenced::fresh(&report, own, &bounds)
            .map_err(|refusal| format!("the root's boundary: {refusal:?}"))?;
        let machine = crate::failover::serving::Machine::new(bounds, &session);
        let clock = Box::new(Turn(Rc::clone(&replay.turn)));
        let authority = ServingAuthority::new(bounds, machine, clock, session);
        let mut root = Attempt::new(Kind::Fresh, 0, None, channel().1);
        root.authority = Some(replay.serve(authority, Some(fenced), own)?);
        replay.attempts.insert(1, root);
        Ok(replay)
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

    /// Answers attempt `id`'s requests that have no model step of their own until it stands at one that has, or
    /// ended: the shard write the model holds as its request until that write's reply, the lineage arm's two
    /// reads after its bump's reply until `restartReread`, and a device wait before a call. A sequence must stand
    /// at a device call only after its volume and shard reads were answered. A sequence that returned its boundary
    /// value must have released its driver, and its authority is brought to serving.
    fn settle(&mut self, id: u64) -> Result<(), String> {
        loop {
            let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
            let Some(op) = attempt.op.as_mut() else {
                return Ok(());
            };
            let reply = match op.pending() {
                Message::Read(_) if attempt.arm && attempt.replied && !attempt.reread => {
                    return Ok(());
                }
                Message::Read(key) => {
                    attempt.read.insert(*key);
                    Reply::Read(self.store.clone().read(key))
                }
                Message::Write(Key::Shard(_), _) if !attempt.replied => return Ok(()),
                Message::Write(key, write) => Reply::Write(self.store.clone().write(key, write)),
                Message::Device(asked) => {
                    attempt.seen.clone_from(&asked.log);
                    match asked.call {
                        "done" => {}
                        call @ ("driver" | "outstanding" | "unconnected") => {
                            attempt.ended = Some((String::new(), call));
                        }
                        call => {
                            let read = |record: fn(&Key) -> bool| attempt.read.iter().any(record);
                            let records = read(|key| matches!(key, Key::Volume(_)))
                                && read(|key| matches!(key, Key::Shard(_)));
                            if !records {
                                return Err(format!(
                                    "attempt {id} stands at its device's {call} before its volume and shard reads"
                                ));
                            }
                            return Ok(());
                        }
                    }
                    Reply::Device(Shown::default())
                }
                Message::Call(..) => return Err("the sequence calls a provider".into()),
                Message::Done(result) => {
                    let released = attempt.ended.as_ref().map_or("no release", |ended| ended.1);
                    attempt.ended = Some((result.clone(), released));
                    let op = attempt.op.take().ok_or("the sequence ended twice")?;
                    op.finish()?;
                    return self.bounded(id);
                }
            };
            op.answer(reply)?;
        }
    }

    /// Takes the boundary value attempt `id`'s sequence returned, when it returned one, and brings the authority
    /// built from it to serving.
    fn bounded(&mut self, id: u64) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let Ok(value) = attempt.fb.try_recv() else {
            return Ok(());
        };
        if attempt.ended.as_ref().map(|ended| ended.1) != Some("driver") {
            return Err(format!(
                "attempt {id} reached its boundary and its fencer released {:?}",
                attempt.ended
            ));
        }
        let (bounds, own) = (bounds_of(limits()), pairs(self.fresh)[attempt.host]);
        let clock = Box::new(Turn(Rc::clone(&self.turn)));
        let authority = match value {
            Fb::Restarted(value) => ServingAuthority::restarted(bounds, clock, *value).0,
            Fb::Activated(value) => ServingAuthority::activated(bounds, clock, *value).0,
        };
        let serving = self.serve(authority, None, own)?;
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        (attempt.authority, attempt.bounded) = (Some(serving), Some(self.turn.get()));
        Ok(())
    }

    /// Starts process `id` of host `h` as a sequence of `kind`, a takeover for the nomination the stored record
    /// holds, and takes the shard write a first acquisition or a takeover issues as the model's request.
    fn begin(&mut self, id: u64, kind: Kind, h: usize) -> Result<(), String> {
        let target = Target::of(&self.stored()?);
        let (value, fb) = channel();
        let op = Op::start(attempt((self.fresh, kind, h), target, self.driver, value))?;
        self.attempts
            .insert(id, Attempt::new(kind, h, Some(op), fb));
        self.settle(id)?;
        if kind != Kind::Restart {
            self.submit(id)?;
        }
        Ok(())
    }

    /// Takes the shard write attempt `id` stands at as the request the model holds for it.
    fn submit(&mut self, id: u64) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let Some(op) = attempt.op.as_ref() else {
            return Ok(());
        };
        let write = op.write_of(&Key::Shard(shard()))?.clone();
        attempt.write = Some((Key::Shard(shard()), write));
        Ok(())
    }

    /// The store decides attempt `id`'s request: the write applies under its own condition, and commits exactly
    /// when the model's store committed.
    fn decide(&mut self, id: u64, commits: bool) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let (key, write) = attempt.write.take().ok_or("the store decides no request")?;
        let outcome = self.store.clone().write(&key, &write);
        let committed = matches!(outcome, Outcome::Committed(_));
        if committed != commits {
            return Err(format!(
                "the store's write commits {committed}, the model commits {commits}"
            ));
        }
        attempt.outcome = Some(outcome);
        self.decided.insert(id, committed);
        Ok(())
    }

    /// The write's reply reaches attempt `id`'s sequence: the store's outcome, or `Unknown` for a lost reply. The
    /// shard write is the transfer job's last request, so the job must end at its reply.
    fn reply(&mut self, id: u64, lost: bool) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let outcome = match lost {
            true => Outcome::Unknown,
            false => attempt.outcome.ok_or("the reply precedes the decision")?,
        };
        let op = attempt.op.as_mut().ok_or("the sequence ended")?;
        op.write_of(&Key::Shard(shard()))?;
        attempt.replied = true;
        op.answer(Reply::Write(outcome))?;
        let ended = matches!(op.pending(), Message::Done(_));
        if attempt.transfers() && !ended {
            return Err("the transfer's job goes on behind its shard write".into());
        }
        let silent = lost && attempt.kind == Kind::Fresh && self.stored()?.attempts == 0;
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let op = attempt.op.as_mut().ok_or("the sequence ended")?;
        while silent && matches!(op.pending(), Message::Read(_)) {
            op.answer(Reply::Read(Err(Unavailable)))?;
        }
        if let (true, Driver::NamesActive(active)) = (attempt.arm, self.driver) {
            takeover_tests::rewrite(&self.store, |record| ShardRecord { active, ..record });
        }
        self.settle(id)
    }

    /// Attempt `id` receives `Outcome::Unknown` while its bump write remains pending at the store. The settling read
    /// returns the stored record, and the sequence continues as attempt `next` at its second bump.
    fn settle_bump(&mut self, id: u64, next: u64) -> Result<(), String> {
        let key = Key::Shard(shard());
        let read = self.store.clone().read(&key);
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let mut op = attempt.op.take().ok_or("the sequence ended")?;
        op.write_of(&key)?;
        op.answer(Reply::Write(Outcome::Unknown))?;
        let Message::Read(volume @ Key::Volume(_)) = op.pending() else {
            return Err("the settlement opens with no volume read".into());
        };
        let held = self.store.clone().read(volume);
        op.answer(Reply::Read(held))?;
        op.read_of(&key)?;
        op.answer(Reply::Read(read))?;
        let fb = std::mem::replace(&mut attempt.fb, channel().1);
        attempt.ended = Some(("refused".into(), "unconnected"));
        let mut resumed = Attempt::new(attempt.kind, attempt.host, Some(op), fb);
        resumed.read.clone_from(&attempt.read);
        self.attempts.insert(next, resumed);
        self.submit(next)
    }

    /// Answers attempt `id`'s wait before the device call `call` with the table of `st`, or the table its driver
    /// double holds for `None`, and names the device events the call leaves.
    fn device(
        &mut self,
        id: u64,
        call: &'static str,
        st: Option<&Value>,
        fails: bool,
        leaves: &[String],
    ) -> Result<(), String> {
        let table = st.map(|st| self.table(st)).transpose()?;
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let stands = attempt.stands();
        let op = attempt.op.as_mut().ok_or(format!("stands at {stands}"))?;
        if op.asked()?.call != call {
            return Err(format!(
                "stands at its device's {stands}, the step calls {call}"
            ));
        }
        attempt.expect.extend_from_slice(leaves);
        op.answer(Reply::Device(Shown { table, fails }))?;
        self.settle(id)
    }

    /// Runs the Rust of the model step from `before` to `after` for the process the step's event names.
    fn step(&mut self, before: &Value, after: &Value) -> Result<(), String> {
        let event = var(after, "ev");
        let act = event["act"].as_str().ok_or("ev.act")?;
        let id = event["id"].as_u64().ok_or("ev.id")?;
        self.turn.set(var(after, "turn").as_u64().ok_or("turn")?);
        let q = procs(after)?.remove(&id);
        let q = move || q.clone().ok_or(format!("the model holds no process {id}"));
        let own = |q: &Proc| format!("h{}", q.host + 1);
        let stands = |replay: &Self| replay.attempts.get(&id).map(Attempt::stands);
        let one = |event: String| [event];
        match act {
            "start" => self.begin(id, Kind::Fresh, q()?.host),
            "restartRecords" => self.begin(id, Kind::Restart, q()?.host),
            "takeoverStart" => self.begin(id, Kind::Takeover, q()?.host),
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
            "reply" | "transferReply" => self.reply(id, false),
            "timeout" | "transferTimeout" => self.reply(id, true),
            "planDrain" => self.drain(id),
            "transferStart" if observed(after, id) != Some("planned") => {
                Err("the transfer starts behind no planned withdrawal".into())
            }
            "transferStart" => {
                self.observe(id, after)?;
                self.hand_over(id, recipient(after, id)?)
            }
            "settle" => {
                let next = procs(after)?.keys().max().copied();
                self.settle_bump(id, next.ok_or("the model holds no process")?)
            }
            "restartBump" => self.submit(id),
            "restartReady" => self.device(id, "start", None, false, &one("connect".into())),
            "restartReport1" => {
                let phase = q()?.phase;
                self.attempts.get_mut(&id).ok_or("no such attempt")?.arm =
                    phase == "reportedHolder";
                self.device(id, "report", Some(before), false, &one("report".into()))?;
                // Behind the restart's refusal the resume's admission takes a Report of its own, over the same table.
                match phase.as_str() {
                    "reportedUnheld" => {
                        self.device(id, "report", Some(before), false, &one("report".into()))
                    }
                    _ => Ok(()),
                }
            }
            "restartPreempt" => {
                let leaves = one(format!("preempt {}", own(&q()?)));
                self.device(id, "preempt", Some(before), false, &leaves)
            }
            "restartRegister" if stands(self).as_deref() != Some("register") => Ok(()),
            "restartRegister" => {
                let leaves = one(format!("register {}", own(&q()?)));
                self.device(id, "register", Some(before), false, &leaves)
            }
            "restartReread" => {
                self.attempts.get_mut(&id).ok_or("no such attempt")?.reread = true;
                self.settle(id)
            }
            "restartLineagePreempt" | "takeoverPreempt" => {
                let leaves = one(format!("lineage {}", q()?.prkey));
                self.device(id, "lineage", Some(before), false, &leaves)
            }
            "restartReport2" => {
                self.device(id, "report", Some(before), false, &one("report".into()))
            }
            "resumeReport" => {
                let leaves = one(format!("acquire {}", own(&q()?)));
                self.device(id, "acquire", Some(before), false, &leaves)?;
                self.device(id, "report", Some(after), false, &one("report".into()))
            }
            "restartDeviceFail" | "restartLineagePreemptFailed" => {
                let q = q()?;
                let (call, leaves): (&'static str, String) = match stands(self).as_deref() {
                    Some("start") => ("start", "connect".into()),
                    Some("report") => ("report", "report".into()),
                    Some("preempt") => ("preempt", format!("preempt {}", own(&q))),
                    Some("register") => ("register", format!("register {}", own(&q))),
                    Some("lineage") => ("lineage", format!("lineage {}", q.prkey)),
                    other => return Err(format!("no device call to fail: it stands at {other:?}")),
                };
                self.device(id, call, Some(before), true, &one(leaves))
            }
            "takeoverReport1" => {
                self.device(id, "start", None, false, &one("connect".into()))?;
                self.device(id, "report", Some(before), false, &one("report".into()))?;
                if stands(self).as_deref() != Some("register") {
                    return Ok(());
                }
                let leaves = one(format!("register {}", own(&q()?)));
                self.device(id, "register", Some(before), false, &leaves)
            }
            "takeoverCrash" => {
                self.attempts.get_mut(&id).ok_or("no such attempt")?.op = None;
                Ok(())
            }
            "freshReport" => {
                let own = own(&q()?);
                self.device(id, "start", None, false, &one("connect".into()))?;
                self.device(
                    id,
                    "register",
                    Some(before),
                    false,
                    &one(format!("register {own}")),
                )?;
                self.device(id, "acquire", None, false, &one(format!("acquire {own}")))?;
                self.device(id, "report", Some(after), false, &one("report".into()))
            }
            "freshWrite" if stands(self).as_deref() == Some("write") => {
                // The medium admission follows every reservation command the steps so far name: a first
                // acquisition's Register, Acquire and Report, and ahead of them on the resume the restart's Report #1
                // and the admission's Report.
                let attempt = self.attempts.get(&id).ok_or("no such attempt")?;
                let issued = attempt.expect.iter().filter(|event| *event != "connect");
                let issued = issued.count();
                let admitted = format!("admit after {issued} commands and a medium command");
                let mut leaves = vec![format!("admit after {issued} commands")];
                leaves.extend(std::iter::repeat_n(admitted, LOOK_READS + 1));
                leaves.push(format!("medium {}", LOOK_READS + 2));
                self.device(id, "write", None, false, &leaves)
            }
            "freshWrite" | "command" => self.effect(id),
            "observe" => self.observe(id, after),
            "fenceEnd" => self.fence(entry_host(after, id)?, false),
            "fenceMark" if self.driver == Driver::SkipsMark => Ok(()),
            "fenceMark" => self.fence(entry_host(after, id)?, true),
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
        attempt.drains = false;
        let (authority, _) = attempt.authority.as_mut().ok_or("no boundary value")?;
        if self.driver != Driver::KeepsServing {
            deliver(authority, Event::Withdraw(cause));
        }
        Ok(())
    }

    /// Attempt `id` drains and goes on serving. The stored records take what the transfer's job reads: a checkpoint
    /// of the attempt's session and no spare in the shard record, and the outgoing storage's limits, with the start
    /// admitted, for the standby's pair.
    fn drain(&mut self, id: u64) -> Result<(), String> {
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        attempt.drains = true;
        let (authority, _) = attempt.authority.as_ref().ok_or("no boundary value")?;
        let checkpoint = Some(NamedCheckpoint {
            slot: 1,
            session: authority.session().get(),
            capture: 1,
            units: 1,
        });
        takeover_tests::rewrite(&self.store, |record| ShardRecord {
            checkpoint,
            spare: None,
            ..record
        });
        let own = storage(8).stated_limits(BlockWrite::Atomic);
        let own = own.ok_or("the storage states no limits")?;
        let limits = Some(StatedLimits {
            admitted: true,
            ..own
        });
        let standby = self.stored()?.standby;
        takeover_tests::rewrite_volume(&self.store, |volume| {
            let pairs = volume.pairs.iter_mut();
            for pair in pairs.filter(|pair| standby == Some(pair.host)) {
                pair.limits = limits;
            }
        });
        Ok(())
    }

    /// Starts attempt `id`'s transfer to the standby the stored record names, answers the job's read of the active
    /// volume's record, its one request ahead of the shard write, and takes that write as the model's request. The
    /// record that the write proposes names `to`, the recipient of the model's pending transfer, as its owner.
    fn hand_over(&mut self, id: u64, to: usize) -> Result<(), String> {
        let read = client(&self.store)
            .read::<ShardRecord>(Key::Shard(shard()))
            .map_err(|error| format!("the transfer's shard read: {error:?}"))?;
        let target = read.value().standby;
        let target = target.ok_or("the stored record names no standby")?;
        let volume = Key::Volume(read.value().active);
        let rereads = self.driver == Driver::RereadsBehindTransfer;
        let attempt = self.attempts.get_mut(&id).ok_or("no such attempt")?;
        let (authority, _) = attempt.authority.as_ref().ok_or("no boundary value")?;
        let outgoing = Outgoing::of(authority.session());
        let mut op = Op::start(transfer(read, outgoing, target, rereads))?;
        op.read_of(&volume)?;
        op.answer(Reply::Read(self.store.clone().read(&volume)))?;
        attempt.op = Some(op);
        self.submit(id)?;
        let write = self.attempts.get(&id).and_then(|a| a.write.as_ref());
        let Some((_, Write::Exact { value, .. })) = write else {
            return Err("the transfer's job issues no conditional shard write".into());
        };
        let proposed = ShardRecord::decode(value)
            .map_err(|error| format!("the transfer's proposed record: {error:?}"))?;
        if proposed.owner != host(to) {
            let owner = (0..3).find(|h| host(*h) == proposed.owner);
            let owner = owner.map_or(format!("{:?}", proposed.owner), |h| format!("h{}", h + 1));
            return Err(format!(
                "the job's write hands the shard to {owner}, the model's pending transfer to h{}",
                to + 1
            ));
        }
        Ok(())
    }

    /// `fence` replays the model's `fenceEnd` and `fenceMark` of host `h`, the record-named owner or another host
    /// of the set, through the reconciler: the witness of that host's events (`Reconciler::deposition`), then its
    /// end (`Reconciler::end_deposed`) or, over two settled listings that omit its instance, its mark
    /// (`Reconciler::mark_deposed`).
    fn fence(&mut self, h: usize, mark: bool) -> Result<(), String> {
        let gate = StandbyGate::qualified();
        let client = Client::open(AsReconciler(self.store.clone()), MemLog::default())
            .map_err(|error| format!("the reconciler's client: {error:?}"))?;
        let mut reconciler = Reconciler::new(client);
        let record = self.stored()?;
        let standby = record.standby.ok_or("the stored record names no standby")?;
        let witness = reconciler
            .deposition(
                &gate,
                shard(),
                Target::of(&record),
                standby,
                host(h),
                &[],
                &[],
            )
            .map_err(|error| format!("the fence's witness: {error:?}"))?;
        let written = if mark {
            let listings = [1, 2].map(|at| Listing { at, instances: &[] });
            let timing = Settle {
                requested: 0,
                settle: 1,
            };
            let newest = || Ok(takeover_tests::standby_rows(&self.store, shard()));
            reconciler.mark_deposed(&gate, &witness, &[], &listings, &[], timing, newest)
        } else {
            let lookup = Some(takeover_tests::instance_of(host(h)));
            let instance = takeover_tests::instance_of(standby);
            let peers = [0, 1, 2].map(|h| crate::failover::attachments::Peer {
                host: host(h),
                instance: takeover_tests::instance_of(host(h)),
            });
            let shown = [instance.as_str().to_owned()];
            reconciler.end_deposed(&gate, &witness, lookup, &peers, &shown, (&[], &[]))
        };
        written.map_err(|error| format!("the fence's write: {error:?}"))
    }

    /// Each pair describes a host's latest entry, looking past any fence mark, and whether that mark stands.
    fn entries(&self) -> Result<Vec<(String, bool)>, String> {
        let volume = takeover_tests::volume_now(&self.store);
        (0..3)
            .map(|h| {
                let (_, entry) = volume.latest_entry(host(h)).ok_or("a host with no entry")?;
                let state = match entry.kind {
                    EventKind::Attach => "live",
                    EventKind::Ended => "ended",
                    EventKind::Gone => "gone",
                    kind => return Err(format!("host {h}'s latest entry is {kind:?}")),
                };
                Ok((state.to_owned(), volume.deposed(host(h)).is_some()))
            })
            .collect()
    }

    /// Where the model's phase puts an attempt: the stands it admits. A shard write is the transfer's in the phase
    /// `transferring` alone, and a sequence's in each other phase that waits at one. An attempt is `draining` from its
    /// `planDrain` to its withdrawal and in no other phase there.
    fn phase(q: &Proc, fb: bool, attempt: &Attempt) -> Result<&'static [&'static str], String> {
        let transfers = attempt.transfers();
        let runs = attempt.op.is_some() && !transfers;
        Ok(match (attempt.kind, q.phase.as_str()) {
            (_, phase) if attempt.drains && phase != "draining" => {
                return Err(format!("the attempt drains, the model has it {phase}"));
            }
            (_, "reread") | (Kind::Takeover, "reported") => &["lineage"],
            (_, "sent" | "reported" | "reportedHolder" | "reportedUnheld") if runs => &["write"],
            (_, "transferring") if transfers => &["write"],
            (_, "ended") => &["stopped"],
            (_, "active") if fb && runs => &["write"],
            (_, "active") if fb => &["fb", "serving"],
            (_, "withdrawn") => &["fb", "serving"],
            (_, "draining") if attempt.drains => &["fb", "serving"],
            (Kind::Fresh, "active") | (Kind::Takeover, "bumped") | (_, "records") => &["start"],
            (_, "ready" | "preempted") => &["report"],
            (Kind::Restart, "bumped") if q.resume && !q.registered => &["register"],
            (Kind::Restart, "bumped" | "registered") if q.resume => &["acquire"],
            (Kind::Restart, "bumped") if attempt.arm && q.registered => &["read"],
            (Kind::Restart, "bumped") if attempt.arm => &["register"],
            (Kind::Restart, "bumped") => &["preempt"],
            (_, "registered") => &["read"],
            (_, "refused") => &["refused"],
            (_, "refusedDevice") => &["refusedDevice"],
            (_, "refusedUnheld") => &["refusedUnheld"],
            (_, "refusedRecorded") => &["refusedRecorded"],
            (_, "refusedForeign") => &["refusedForeign"],
            (_, "transferred") => &["transferred"],
            (_, "transferRefused") => &["transferRefused"],
            (_, "transferUnknown") => &["transferUnknown"],
            (kind, phase) => return Err(format!("the replay maps no stand to {kind:?} {phase}")),
        })
    }

    /// Compares the Rust with the model state `st`: the stored record, and for every process where its attempt
    /// stands, its device events, whether its fencer connected and fenced, and what `admit` answers it. A restart
    /// that stands at `read` must also wait at a read of the volume the stored shard record holds as active, a key
    /// the replay takes from the store and not from `st`.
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
        if !self.fresh {
            let (written, model) = (self.entries()?, fenced(st)?);
            if written != model {
                return Err(format!(
                    "the volume record's entries are {written:?}, the model's {model:?}"
                ));
            }
        }
        let procs = procs(st)?;
        if !procs.keys().eq(self.attempts.keys()) {
            let (model, replay) = (procs.keys(), self.attempts.keys());
            return Err(format!(
                "the model's processes are {model:?}, the attempts {replay:?}"
            ));
        }
        for (id, q) in &procs {
            let attempt = &self.attempts[id];
            let reached = at(var(st, "fb"), *id, "fb")?;
            let past = |turn: &Value| turn.as_u64().is_some_and(|turn| turn <= self.turn.get());
            if let Some(turn) = reached.filter(|turn| !past(turn)) {
                return Err(format!("fb holds {turn} for attempt {id}"));
            }
            let fb = reached.is_some();
            let (stands, admitted) = (attempt.stands(), Self::phase(q, fb, attempt)?);
            if !admitted.contains(&stands.as_str()) {
                let phase = &q.phase;
                return Err(format!(
                    "attempt {id} stands at {stands}, the model's {phase} at {admitted:?}"
                ));
            }
            // A restart's and a takeover's `fb` row holds the turn at which the sequence returned its boundary value,
            // and no row ahead of it. A first acquisition and a restart on the resume are left out: `Fresh::run` and
            // `Fresh::resume` return their boundary value at the first `freshWrite`, one step behind the model's
            // `freshReport` and `resumeReport`.
            let (model, now) = (reached.and_then(Value::as_u64), self.turn.get());
            if attempt.kind != Kind::Fresh && !q.resume && model != attempt.bounded {
                let takeover = attempt.kind == Kind::Takeover;
                let kind = if takeover { "takeover" } else { "restart" };
                let own = match attempt.bounded {
                    Some(at) => format!("took its fencing boundary at turn {at}"),
                    None => format!("has no fencing boundary at turn {now}"),
                };
                return Err(format!("{kind} {id} {own}, fb holds {model:?}"));
            }
            if let (Some(op), "read") = (&attempt.op, stands.as_str()) {
                let (volume, phase) = (Key::Volume(stored.active), &q.phase);
                op.read_of(&volume).map_err(|other| {
                    format!("attempt {id} stands at read in the model's {phase} and {other}, the stored record names {volume:?}")
                })?;
            }
            let held = attempt
                .ended
                .as_ref()
                .is_some_and(|ended| ended.0.contains(" hold "));
            if q.phase == "refusedDevice" && !held {
                return Err(format!(
                    "attempt {id}'s device failure requests a flip: {:?}",
                    attempt.ended
                ));
            }
            if attempt.seen != attempt.expect {
                let (seen, expect) = (&attempt.seen, &attempt.expect);
                return Err(format!(
                    "attempt {id}'s device events are {seen:?}, the steps name {expect:?}"
                ));
            }
            // The root's attempt runs no device sequence, so its double logged no event. The model holds its connect
            // and its fencing in every phase, also behind its withdrawal and its transfer.
            let root = attempt.authority.is_some() && attempt.seen.is_empty();
            let connected = root || attempt.seen.first().is_some_and(|event| event == "connect");
            if connected != holds(var(st, "deviceActs"), *id, "deviceActs")? {
                return Err(format!(
                    "attempt {id}'s fencer connected: {connected}, and the model differs"
                ));
            }
            let fences = |event: &String| event != "connect" && event != "report";
            let fenced = root || attempt.seen.iter().any(fences);
            match (fenced, holds(var(st, "fencing"), *id, "fencing")?) {
                (true, false) => {
                    return Err(format!(
                        "attempt {id} issued a fencing command the model's fencing lacks"
                    ));
                }
                (false, true) => {
                    return Err(format!(
                        "the model's fencing holds attempt {id}, which issued no fencing command"
                    ));
                }
                _ => {}
            }
            let first = (attempt.kind == Kind::Fresh || q.resume)
                && attempt.op.is_some()
                && !attempt.transfers();
            let enabled = matches!(q.phase.as_str(), "active" | "draining") && fb && !first;
            match (self.admits(*id)?, enabled) {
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
        let event = var(st, "ev");
        let commanded = event["id"].as_u64().filter(|_| event["act"] == "command");
        let phase = commanded
            .and_then(|id| procs.get(&id))
            .map(|q| q.phase.as_str());
        if let (Some(id), Some(phase)) = (commanded, phase.filter(|phase| *phase != "active")) {
            return Err(format!(
                "the model commands attempt {id}, which it has {phase}"
            ));
        }
        let decided = rows(var(st, "decided"), "decided")?;
        let model = decided.iter().map(|(id, commits)| (id, commits.as_bool()));
        if !model.eq(self
            .decided
            .iter()
            .map(|(id, commits)| (id, Some(*commits))))
        {
            return Err(format!(
                "the store decided {:?}, the model {decided:?}",
                self.decided
            ));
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

/// What one replayed trace reached: its root, the event of each step, the action its recipe names for it, and for each
/// attempt, in the order of the process numbers, its host and what its last operation returned, empty for one that
/// returned nothing.
#[derive(Debug, Default, PartialEq, Eq)]
struct Replayed {
    root: String,
    acts: Vec<String>,
    recipe: Vec<String>,
    ends: Vec<(usize, String)>,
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
    for (step, pair) in states.windows(2).enumerate() {
        let step = step + 1;
        let act = var(&pair[1], "ev")["act"].as_str().ok_or("ev.act")?;
        let recorded = |()| {
            let entry = recipe.get(step - 1).and_then(Value::as_str);
            let entry = entry.ok_or("fixture recipe")?;
            let action = named(entry, &pair[0], &pair[1]);
            Ok(action
                .ok_or(format!("the recipe names {entry}"))?
                .to_owned())
        };
        let action = replay
            .step(&pair[0], &pair[1])
            .and_then(|()| replay.compare(&pair[1]))
            .and_then(recorded)
            .map_err(|error| format!("{act} at {step}: {error}"))?;
        replayed.acts.push(act.to_owned());
        replayed.recipe.push(action);
    }
    if recipe.len() != replayed.recipe.len() {
        return Err("fixture recipe".into());
    }
    let ends = replay.attempts.into_values().map(|attempt| {
        let returned = attempt.ended.map_or(String::new(), |ended| ended.0);
        (attempt.host, returned)
    });
    replayed.ends = ends.collect();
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

/// Quint makes each recipe's trace again, and the committed fixture must equal it byte for byte.
#[test]
#[ignore = "generated tenure traces; the quint lane runs it with Quint on PATH"]
fn generated_tenure_traces_replay() {
    let traces = ReplayScratch::tool("tenure", "tenure_fixtures", &["--timeout", "0"]);
    let mut actions = 0;
    for (name, committed) in FIXTURES {
        let generated = traces.trace(name);
        assert!(
            generated == committed,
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

/// Each handoff trace holds the outgoing owner's transfer and one restart behind it. The trace ends at its witness's
/// event, with the transfer's outcome, the restart's host and the restart's result that part it from the other six: the
/// target or the outgoing owner at the fencing boundary, each again behind an effect of the new tenure, and the
/// target's arm refused over its own ended entry, at its volume reread and behind its second Report. The case evaluates
/// no predicate of the model.
#[test]
fn each_handoff_trace_ends_at_the_step_that_reaches_its_witness() {
    let (reread, confirm) = (
        "refused hold Local(Ended)",
        "refused hold Lineage(Confirm(Local(Ended)))",
    );
    let (handed, refused, unknown) = ("transferred", "transferRefused", "transferUnknown");
    let (own, target) = (0, 1);
    #[rustfmt::skip]
    let ends = [
        ("handoff_target_reaches_fb", "restartReport2", handed, target, "fb"),
        ("handoff_target_commands", "command", handed, target, "fb"),
        ("handoff_unknown_then_restart", "restartReport2", unknown, own, "fb"),
        ("handoff_refused_then_restart", "restartReport2", refused, own, "fb"),
        ("handoff_refused_restart_commands", "command", refused, own, "fb"),
        ("handoff_target_reread_refused", "restartReread", handed, target, reread),
        ("handoff_target_report2_refused", "restartReport2", handed, target, confirm),
    ];
    for (name, act, transfer, host, result) in ends {
        let replayed = replay(fixture(name), Driver::Faithful).unwrap();
        assert_eq!(replayed.acts.last().unwrap(), act, "{name}");
        let ends = [(own, transfer.to_owned()), (host, result.to_owned())];
        assert_eq!(replayed.ends, ends, "{name}");
    }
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

fn without(set: &mut Value, key: u64) {
    let members = set["#set"].as_array_mut().unwrap();
    members.retain(|member| *member != number(key));
}

fn with(set: &mut Value, key: u64) {
    set["#set"].as_array_mut().unwrap().push(number(key));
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

/// A trace with one step dropped fails at the step that follows the gap: with the owner's mark dropped the third
/// host's end finds the owner unmarked, with the third host's mark dropped the takeover's start finds that host
/// unmarked, with the store's decision dropped the reply finds no outcome, with the preempt dropped Report #2's
/// step finds the sequence at its preempt, and with Report #2's step dropped the first effect finds no boundary
/// value. The same removal with the step count left as it was is refused before the replay.
#[test]
fn negative_control_a_trace_with_a_step_dropped_fails_the_tenure_replay() {
    let name = "takeover_reaches_fb";
    let unmarked = concat!(
        "fenceEnd at 2: the volume record's entries are ",
        "[(\"ended\", false), (\"live\", false), (\"ended\", false)], ",
        "the model's [(\"ended\", true), (\"live\", false), (\"ended\", false)]",
    );
    assert_eq!(dropped(name, 2).unwrap_err(), unmarked);
    let third = concat!(
        "takeoverStart at 4: the volume record's entries are ",
        "[(\"ended\", true), (\"live\", false), (\"ended\", false)], ",
        "the model's [(\"ended\", true), (\"live\", false), (\"ended\", true)]",
    );
    assert_eq!(dropped(name, 4).unwrap_err(), third);
    assert_eq!(
        dropped(name, 6).unwrap_err(),
        "reply at 6: the reply precedes the decision"
    );
    assert_eq!(
        dropped(name, 9).unwrap_err(),
        "restartReport2 at 9: stands at its device's lineage, the step calls report"
    );
    assert_eq!(
        dropped(name, 10).unwrap_err(),
        "command at 10: attempt 2's effect is refused: no boundary value"
    );
    let short = altered(name, |trace| {
        trace["states"].as_array_mut().unwrap().remove(6);
    });
    assert_eq!(short.unwrap_err(), "fixture length");
}

/// Each part of a trace that the replay compares or shows the code, altered alone, fails the replay. A compared
/// part fails at the altered state: the end and the mark of the owner and of the third host, the record, the
/// decision, `deviceActs`, `fencing`, `fb`, a phase, the event's action and process, the observation's cause, and
/// the action, the process, the host and the cause the recipe names for a step, a fence step's host among them. The table a Report shows and the holder the boundary's Report shows are compared at no state
/// of their own: the step that starts from the altered state shows them to its Report, and the replay fails at
/// that step. The recipe's length, the root and the digest fail the trace as a whole. A restart's preempt whose
/// recipe flag differs from what the registrants show fails at the preempt. On a handoff trace, a transfer's start
/// whose recipe entry names another process fails at the start, and another model's digest fails the trace.
#[test]
fn negative_control_an_altered_tenure_trace_fails_at_the_altered_state() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit, &str); 28] = [
        (
            "the fence's end",
            |t| row(&mut state(t, 1, "rc")["attaches"], 1)["state"] = "live".into(),
            "fenceEnd at 1: the volume record's entries are [(\"ended\", false), ",
        ),
        (
            "the fence's mark",
            |t| row(&mut state(t, 2, "rc")["attaches"], 1)["req"] = "landed".into(),
            "fenceMark at 2: the volume record's entries are [(\"ended\", true), ",
        ),
        (
            "the third host's end",
            |t| row(&mut state(t, 3, "rc")["attaches"], 3)["state"] = "live".into(),
            "fenceEnd at 3: the volume record's entries are [(\"ended\", true), (\"live\", false), (\"ended\", false)], ",
        ),
        (
            "the third host's mark",
            |t| row(&mut state(t, 4, "rc")["attaches"], 3)["req"] = "landed".into(),
            "fenceMark at 4: the volume record's entries are [(\"ended\", true), (\"live\", false), (\"ended\", true)], ",
        ),
        (
            "the fence step the recipe names",
            |t| t["#meta"]["tenure"]["recipe"][0] = "fenceMark(\"h1\")".into(),
            "fenceEnd at 1: the recipe names fenceMark(\"h1\")",
        ),
        (
            "the host the recipe names for a fence step",
            |t| t["#meta"]["tenure"]["recipe"][2] = "fenceEnd(\"h1\")".into(),
            "fenceEnd at 3: the recipe names fenceEnd(\"h1\")",
        ),
        (
            "the record",
            |t| state(t, 7, "rec")["e"] = number(3),
            "reply at 7: the store holds ",
        ),
        (
            "the decision",
            |t| *row(state(t, 6, "decided"), 2) = false.into(),
            "decide at 6: the store's write commits true, the model commits false",
        ),
        (
            "deviceActs",
            |t| without(state(t, 8, "deviceActs"), 2),
            "takeoverReport1 at 8: attempt 2's fencer connected: true, and the model differs",
        ),
        (
            "fencing",
            |t| without(state(t, 9, "fencing"), 2),
            "takeoverPreempt at 9: attempt 2 issued a fencing command the model's fencing lacks",
        ),
        (
            "fb",
            |t| {
                state(t, 10, "fb")["#map"]
                    .as_array_mut()
                    .unwrap()
                    .truncate(1)
            },
            "restartReport2 at 10: the replay maps no stand to Takeover active",
        ),
        (
            "a phase at a result",
            |t| row(state(t, 10, "procs"), 2)["phase"] = "refused".into(),
            "restartReport2 at 10: attempt 2 stands at fb, the model's refused at [\"refused\"]",
        ),
        (
            "a phase at an admission",
            |t| row(state(t, 11, "procs"), 2)["phase"] = "withdrawn".into(),
            "command at 11: attempt 2 is admitted, the model has it withdrawn, fb true",
        ),
        (
            "a drain where the trace has none",
            |t| row(state(t, 14, "procs"), 2)["phase"] = "draining".into(),
            "command at 14: the replay maps no stand to Takeover draining",
        ),
        (
            "the table a Report shows",
            |t| *state(t, 7, "holding") = false.into(),
            "takeoverReport1 at 8: attempt 2 stands at refused, the model's reported at [\"lineage\"]",
        ),
        (
            "the holder the boundary's Report shows",
            |t| *state(t, 9, "holder") = "h1".into(),
            "restartReport2 at 10: attempt 2 stands at refused, the model's active at [\"fb\", \"serving\"]",
        ),
        (
            "the action",
            |t| state(t, 10, "ev")["act"] = "restartReread".into(),
            "restartReread at 10: attempt 2 stands at report, the model's active at [\"write\"]",
        ),
        (
            "an action outside the map",
            |t| state(t, 10, "ev")["act"] = "reportPoll".into(),
            "reportPoll at 10: the replay maps no Rust call to reportPoll",
        ),
        (
            "the process",
            |t| state(t, 8, "ev")["id"] = number(1),
            "takeoverReport1 at 8: stands at serving",
        ),
        (
            "the observation's process",
            |t| state(t, 13, "ev")["id"] = number(2),
            "observe at 13: the step records no observation",
        ),
        (
            "the cause",
            |t| state(t, 13, "observations")["#set"][0]["#tup"][1] = "unknown".into(),
            "observe at 13: the replay maps no cause to unknown",
        ),
        (
            "the action the recipe names for a step",
            |t| t["#meta"]["tenure"]["recipe"][5] = "reply(2)".into(),
            "decide at 6: the recipe names reply(2)",
        ),
        (
            "the process the recipe names for a step",
            |t| t["#meta"]["tenure"]["recipe"][6] = "reply(1)".into(),
            "reply at 7: the recipe names reply(1)",
        ),
        (
            "the host the recipe names for a started process",
            |t| t["#meta"]["tenure"]["recipe"][4] = "takeoverStart(\"h3\")".into(),
            "takeoverStart at 5: the recipe names takeoverStart(\"h3\")",
        ),
        (
            "the cause the recipe names for an observation",
            |t| t["#meta"]["tenure"]["recipe"][12] = "observe(1, \"flipped\")".into(),
            "observe at 13: the recipe names observe(1, \"flipped\")",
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
    let flag: Edit = |t| {
        t["#meta"]["tenure"]["recipe"][7] = "restartPreempt(2, true)".into();
    };
    let process: Edit = |t| t["#meta"]["tenure"]["recipe"][1] = "transferStart(2)".into();
    let digest: Edit = |t| t["#meta"]["tenure"]["model_sha256"] = "0".into();
    let others = [
        (
            "restart_reaches_fb",
            flag,
            "restartPreempt at 8: the recipe names restartPreempt(2, true)",
        ),
        (
            "handoff_target_reaches_fb",
            process,
            "transferStart at 2: the recipe names transferStart(2)",
        ),
        ("handoff_target_reaches_fb", digest, "fixture model digest"),
    ];
    for (trace, edit, expected) in others {
        assert_eq!(altered(trace, edit).unwrap_err(), expected, "{trace}");
    }
}

/// The transfer's steps are compared at the step that takes them. With the store's decision dropped the reply finds no
/// outcome, and with the reply dropped the next step finds the job at its write. The record's owner at the commit, the
/// decision at its step and one step later, the phase and the withdrawal's cause at the transfer's start, the phase of
/// the acknowledged transfer, and a row of `fb` cut to its key or written twice, each altered alone, fail at the
/// altered state. So do a row of `fb` one step ahead of the restart's boundary value or with another turn at that
/// step, the pending transfer's recipient, a command of the draining attempt, and the phase `active` at the drain.
/// The last seven rows alter the model's outcome at a selected step of each handoff trace: the restart's result, the
/// store's decision on the refused and on the late transfer, and the process's phase after an admitted command.
#[test]
fn negative_control_a_handoff_trace_with_a_step_dropped_or_altered_fails_the_tenure_replay() {
    let name = "handoff_target_reaches_fb";
    assert_eq!(
        dropped(name, 3).unwrap_err(),
        "transferReply at 3: the reply precedes the decision"
    );
    assert_eq!(
        dropped(name, 4).unwrap_err(),
        "restartRecords at 4: attempt 1 stands at write, the model's transferred at [\"transferred\"]"
    );
    type Edit = fn(&mut Value);
    let cases: [(Edit, &str); 10] = [
        (
            |t| row(state(t, 2, "procs"), 1)["phase"] = "active".into(),
            "transferStart at 2: attempt 1 stands at write, the model's active at [\"fb\", \"serving\"]",
        ),
        (
            |t| state(t, 2, "observations")["#set"][0]["#tup"][1] = "trigger".into(),
            "transferStart at 2: the transfer starts behind no planned withdrawal",
        ),
        (
            |t| *row(state(t, 4, "decided"), 1) = false.into(),
            "transferReply at 4: the store decided {1: true}, the model ",
        ),
        (
            |t| {
                state(t, 1, "fb")["#map"][0].as_array_mut().unwrap().pop();
            },
            "planDrain at 1: fb holds a row that is no pair",
        ),
        (
            |t| {
                let rows = state(t, 1, "fb")["#map"].as_array_mut().unwrap();
                rows.push(rows[0].clone());
            },
            "planDrain at 1: fb holds 1 twice",
        ),
        (
            |t| {
                let rows = state(t, 13, "fb")["#map"].as_array_mut().unwrap();
                rows.push(vec![number(2), Value::Null].into());
            },
            "restartLineagePreempt at 13: fb holds null for attempt 2",
        ),
        (
            |t| {
                let rows = state(t, 13, "fb")["#map"].as_array_mut().unwrap();
                rows.push(vec![number(2), number(14)].into());
            },
            "restartLineagePreempt at 13: fb holds 14 for attempt 2",
        ),
        (
            |t| state(t, 3, "rec")["owner"] = "h1".into(),
            "decide at 3: the store holds ",
        ),
        (
            |t| *row(state(t, 3, "decided"), 1) = false.into(),
            "decide at 3: the store's write commits true, the model commits false",
        ),
        (
            |t| row(state(t, 4, "procs"), 1)["phase"] = "transferRefused".into(),
            "transferReply at 4: attempt 1 stands at transferred, the model's transferRefused at [\"transferRefused\"]",
        ),
    ];
    for (edit, expected) in cases {
        let error = altered(name, edit).unwrap_err();
        assert!(error.starts_with(expected), "{error}");
    }
    fn phase(t: &mut Value, index: usize, phase: &str) {
        row(state(t, index, "procs"), 2)["phase"] = phase.into();
    }
    let others: [(&str, Edit, &str); 12] = [
        (
            name,
            |t| {
                let rows = state(t, 13, "fb")["#map"].as_array_mut().unwrap();
                rows.push(vec![number(2), number(13)].into());
            },
            "restartLineagePreempt at 13: restart 2 has no fencing boundary at turn 13",
        ),
        (
            name,
            |t| *row(state(t, 14, "fb"), 2) = number(12),
            "restartReport2 at 14: restart 2 took its fencing boundary at turn 14, fb holds Some(12)",
        ),
        (
            "handoff_refused_then_restart",
            |t| state(t, 2, "pending")["#set"][0]["to"] = "h3".into(),
            "transferStart at 2: the job's write hands the shard to h2, the model's pending transfer to h3",
        ),
        (
            name,
            |t| {
                let states = t["states"].as_array_mut().unwrap();
                let mut commanded = states[1].clone();
                commanded["coreCase::tenure::ev"]["act"] = "command".into();
                states.insert(2, commanded);
                let meta = &mut t["#meta"]["tenure"];
                let recipe = meta["recipe"].as_array_mut().unwrap();
                recipe.insert(1, "command(1)".into());
                meta["steps"] = (meta["steps"].as_u64().unwrap() + 1).into();
            },
            "command at 2: the model commands attempt 1, which it has draining",
        ),
        (
            name,
            |t| row(state(t, 1, "procs"), 1)["phase"] = "active".into(),
            "planDrain at 1: the attempt drains, the model has it active",
        ),
        (
            name,
            |t| phase(t, 14, "refused"),
            "restartReport2 at 14: attempt 2 stands at fb, the model's refused at [\"refused\"]",
        ),
        (
            "handoff_target_commands",
            |t| phase(t, 15, "refused"),
            "command at 15: attempt 2 stands at fb, the model's refused at [\"refused\"]",
        ),
        (
            "handoff_unknown_then_restart",
            |t| *row(state(t, 9, "decided"), 1) = true.into(),
            "decide at 9: the store's write commits false, the model commits true",
        ),
        (
            "handoff_refused_then_restart",
            |t| *row(state(t, 4, "decided"), 1) = true.into(),
            "decide at 4: the store's write commits false, the model commits true",
        ),
        (
            "handoff_refused_restart_commands",
            |t| phase(t, 14, "refused"),
            "command at 14: attempt 2 stands at fb, the model's refused at [\"refused\"]",
        ),
        (
            "handoff_target_reread_refused",
            |t| {
                phase(t, 14, "active");
                let rows = state(t, 14, "fb")["#map"].as_array_mut().unwrap();
                rows.push(vec![number(2), number(14)].into());
            },
            "restartReread at 14: attempt 2 stands at refused, the model's active at [",
        ),
        (
            "handoff_target_report2_refused",
            |t| {
                phase(t, 16, "active");
                let rows = state(t, 16, "fb")["#map"].as_array_mut().unwrap();
                rows.push(vec![number(2), number(16)].into());
            },
            "restartReport2 at 16: attempt 2 stands at refused, the model's active at [",
        ),
    ];
    for (trace, edit, expected) in others {
        let error = altered(trace, edit).unwrap_err();
        assert!(error.starts_with(expected), "{trace}: {error}");
    }
}

/// The arm's Register falls where the model's `restartRegister` issues it, and nowhere else. On the trace whose
/// restart finds its own key registered by its host's stopped takeover the model issues none, and on the trace
/// whose takeover stopped before its Register it issues one. Each of the two, with the other's reading written
/// into its states, fails: at the bump's reply where the process's `registered` alone is altered, since the
/// sequence stands at the call the Report it took decides, and at the Register's step where `fencing` alone is.
#[test]
fn negative_control_a_register_the_model_places_elsewhere_fails_the_tenure_replay() {
    let (listed, unlisted) = (
        "takeover_crash_registered_then_arm",
        "takeover_crash_then_arm",
    );
    let registered = |trace: &mut Value, index: usize, value: bool| {
        row(state(trace, index, "procs"), 3)["registered"] = value.into();
    };
    assert_eq!(
        altered(listed, |trace| registered(trace, 15, false)).unwrap_err(),
        "reply at 15: attempt 3 stands at read, the model's bumped at [\"register\"]"
    );
    assert_eq!(
        altered(unlisted, |trace| registered(trace, 14, true)).unwrap_err(),
        "reply at 14: attempt 3 stands at register, the model's bumped at [\"read\"]"
    );
    assert_eq!(
        altered(listed, |trace| with(state(trace, 16, "fencing"), 3)).unwrap_err(),
        "restartRegister at 16: the model's fencing holds attempt 3, which issued no fencing command"
    );
    assert_eq!(
        altered(unlisted, |trace| without(state(trace, 15, "fencing"), 3)).unwrap_err(),
        "restartRegister at 15: attempt 3 issued a fencing command the model's fencing lacks"
    );
}

/// The resume falls where the model's `restartReport1` admits it, and its Register where the model's
/// `restartRegister` issues one. The trace of the resume fails with the model's refusal written into its Report #1,
/// at that step, where `Fresh::resume` has gone on to its own Report, and with a registration listed at its bump's
/// reply, at that reply, where the sequence stands at its Register.
#[test]
fn negative_control_a_resume_the_model_refuses_or_registers_elsewhere_fails_the_tenure_replay() {
    fn process(trace: &mut Value, index: usize) -> &mut Value {
        row(state(trace, index, "procs"), 2)
    }
    let name = "resume_reaches_fb";
    assert_eq!(
        altered(name, |trace| process(trace, 6)["phase"] =
            "refusedUnheld".into())
        .unwrap_err(),
        "restartReport1 at 6: attempt 2 stands at report, the model's refusedUnheld at [\"refusedUnheld\"]"
    );
    assert_eq!(
        altered(name, |trace| process(trace, 9)["registered"] = true.into()).unwrap_err(),
        "reply at 9: attempt 2 stands at register, the model's bumped at [\"acquire\"]"
    );
}

/// A fencer that connects before its sequence starts fails where the attempt's first device events reach the
/// replay: at a restart's record read, and at the end of a takeover the model gives no device act.
#[test]
fn negative_control_a_fencer_that_connects_before_its_records_fails_the_tenure_replay() {
    let connects = |name| replay(fixture(name), Driver::ConnectsFirst).unwrap_err();
    assert_eq!(
        connects("restart_reaches_fb"),
        "restartRecords at 2: attempt 2's device events are [\"connect\"], the steps name []"
    );
    assert_eq!(
        connects("takeover_reply_lost_then_arm"),
        "timeout at 7: attempt 2's device events are [\"connect\"], the steps name []"
    );
}

/// A restart that starts its device before its record reads, the early start planted inside `Restart::run`, fails at
/// the step of those reads: the sequence stands at its connect and the replay answered neither read.
#[test]
fn negative_control_a_restart_that_starts_before_its_records_fails_the_tenure_replay() {
    let early = replay(fixture("restart_reaches_fb"), Driver::StartsBeforeRecords);
    assert_eq!(
        early.unwrap_err(),
        "restartRecords at 2: attempt 2 stands at its device's start before its volume and shard reads"
    );
}

/// A lineage arm that rereads its shard record before its volume record, by the shard reread planted inside
/// `Restart::run` ahead of the volume reread, fails where its sequence first waits at a read, the stand the model's
/// phase admits: the read names the shard record where the volume the stored record holds as active is due. Where
/// the arm's Report #1 listed the own key and the arm issues no Register, that is the bump's reply, in the model's
/// `bumped`; where the arm issues a Register it is the Register's step, in the model's `registered`.
#[test]
fn negative_control_an_arm_that_rereads_its_shard_record_first_fails_the_tenure_replay() {
    let shard_first = |name| replay(fixture(name), Driver::RereadsShardBeforeVolume).unwrap_err();
    assert_eq!(
        shard_first("takeover_crash_registered_then_arm"),
        format!(
            "reply at 15: attempt 3 stands at read in the model's bumped and the operation reads Shard(Shard(7)), the stored record names Volume({:?})",
            restart_tests::volume_id()
        )
    );
    assert_eq!(
        shard_first("takeover_crash_then_arm"),
        format!(
            "restartRegister at 15: attempt 3 stands at read in the model's registered and the operation reads Shard(Shard(7)), the stored record names Volume({:?})",
            restart_tests::volume_id()
        )
    );
}

/// A second volume stored as the active one behind the arm's bump reply fails the replay at that reply: the arm
/// waits at the read of the volume it restarted on, and the stored record names the second. A comparison that
/// accepts any volume key, or one that reads the fixture's volume in the stored one's place, passes there, and the
/// replay then fails at `restartReread`, where the arm's shard reread refuses.
#[test]
fn negative_control_a_second_volume_stored_as_active_fails_the_tenure_replay() {
    let second = VolumeId::new("vol-0c").unwrap();
    let named = replay(
        fixture("takeover_crash_registered_then_arm"),
        Driver::NamesActive(second),
    );
    assert_eq!(
        named.unwrap_err(),
        format!(
            "reply at 15: attempt 3 stands at read in the model's bumped and the operation reads Volume({:?}), the stored record names Volume({second:?})",
            restart_tests::volume_id()
        )
    );
}

/// A lineage arm that registers before its bump fails at Report #1's step, where the model's attempt stands at
/// its bump.
#[test]
fn negative_control_an_arm_that_registers_before_its_bump_fails_the_tenure_replay() {
    let early = replay(
        fixture("takeover_reply_lost_then_arm"),
        Driver::PreemptsBeforeBump,
    );
    assert_eq!(
        early.unwrap_err(),
        "restartReport1 at 10: attempt 3 stands at register, the model's reportedHolder at [\"write\"]"
    );
}

/// A fencer released with a command outstanding fails at the step that reaches the fencing boundary.
#[test]
fn negative_control_a_release_that_keeps_a_command_fails_at_the_fencing_boundary() {
    let kept = replay(fixture("restart_reaches_fb"), Driver::KeepsCommand).unwrap_err();
    assert_eq!(
        kept,
        "restartReport2 at 9: attempt 2 reached its boundary and its fencer released Some((\"fb\", \"outstanding\"))"
    );
}

/// An owner that is not withdrawn at its observation is still admitted where the model has it withdrawn.
#[test]
fn negative_control_an_observation_that_withdraws_nothing_fails_at_the_observation() {
    let serving = replay(fixture("takeover_reaches_fb"), Driver::KeepsServing).unwrap_err();
    assert_eq!(
        serving,
        "observe at 13: attempt 1 is admitted, the model has it withdrawn, fb true"
    );
}

/// A transfer's job that starts over an authority still serving fails at the start: the attempt is admitted where the
/// model has it transferring.
#[test]
fn negative_control_a_transfer_started_with_no_withdrawal_fails_at_its_start() {
    let serving = replay(fixture("handoff_target_reaches_fb"), Driver::KeepsServing);
    assert_eq!(
        serving.unwrap_err(),
        "transferStart at 2: attempt 1 is admitted, the model has it transferring, fb true"
    );
}

/// A transfer's thread that sends one more request behind the job's completion fails at the step that returns the
/// shard write's outcome, acknowledged, refused or unknown.
#[test]
fn negative_control_a_transfer_that_goes_on_behind_its_shard_write_fails_at_its_reply() {
    for (name, reply) in [
        ("handoff_target_reaches_fb", "transferReply at 4"),
        ("handoff_refused_then_restart", "transferReply at 5"),
        ("handoff_unknown_then_restart", "transferTimeout at 3"),
    ] {
        let error = replay(fixture(name), Driver::RereadsBehindTransfer).unwrap_err();
        let behind = "the transfer's job goes on behind its shard write";
        assert_eq!(error, format!("{reply}: {behind}"), "{name}");
    }
}

#[test]
fn negative_control_a_fence_with_its_mark_skipped_fails_at_the_mark() {
    let unmarked = replay(fixture("takeover_reaches_fb"), Driver::SkipsMark).unwrap_err();
    assert_eq!(
        unmarked,
        concat!(
            "fenceMark at 2: the volume record's entries are ",
            "[(\"ended\", false), (\"live\", false), (\"live\", false)], ",
            "the model's [(\"ended\", true), (\"live\", false), (\"live\", false)]",
        )
    );
}

/// An own-holder Report delivered ahead of the last check opens the window under it: the replay fails at the
/// boundary's step, in the tenure a trace from `reclaimInit` starts with and at a first acquisition's first
/// `freshWrite`, the step at which `Fresh::run` returns its boundary value.
#[test]
fn negative_control_a_window_opened_ahead_of_the_check_fails_at_the_boundary() {
    let serving = Replay::new("serving", Driver::OpensEarly).err().unwrap();
    assert!(serving.starts_with("admits Token"), "{serving}");
    assert!(serving.ends_with(" before its window opened"), "{serving}");
    let fresh = replay(fixture("fresh_activates"), Driver::OpensEarly).unwrap_err();
    assert!(
        fresh.starts_with("freshWrite at 5: admits Token"),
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
