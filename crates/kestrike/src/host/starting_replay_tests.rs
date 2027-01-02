//! Replays the committed traces of the Starting-order model `quint/starting.qnt` against the supervisor core
//! ([`Core`]), its keeper ([`Unpublished`]), the volume's status cell ([`StatusCell`]) and the host agent's turn.
//! The model's cell corresponds to the status cell's first slot, which holds the replay's entryless statuses. The
//! second slot takes only a status that carries an entry.
//!
//! The core runs under [`policy`], which holds the model's `TRIES` and `BACKOFF`, and takes the model's `now`
//! as its clock's reading. The incarnations are stand-ins: a [`Child`] is the handle of one started
//! incarnation, and it publishes and ends as the trace says. After every step the replay requires the core's
//! answer to be the model's outcome, [`World::check`] to find the model's state, and the payload of the
//! answer to be the model's: the incarnation and the exit label of a start, the incarnation of a publish
//! try and the time of a wake.
//!
//! A refused publish try is an injected refusal: [`World::hand_over`] holds the cell's slots across the try,
//! as a take in progress can hold the status's, and takes nothing. The model refuses a try wherever its
//! scheduler chooses to, so a refusal stands in a trace where no take of the agent could hold the cell: in
//! `abandoned_hand_over` both tries are refused while the predecessor's `Starting` status stays untaken,
//! and a real take that held the cell there would have taken that status.
//!
//! Invariants:
//!
//! - ONE-END: every end reaches the core through [`World::end`], which gives [`Unpublished::end`] the
//!   incarnation of the [`Child`] it takes from the running ones. Each end consumes the running [`Child`]
//!   handle, so each start receives at most one end.
//! - KEEPER-PUBLISHES: a publish try carries the status [`Unpublished::status`] hands out for the incarnation
//!   the core's last [`Output::Publish`] named, and [`World::hand_over`] requires it to be the final status
//!   that incarnation returned unpublished, on a refused try as on an accepted one.
//! - PROJECTED-STATE: [`World::check`] compares with the model's state: the core's state with the fields the
//!   model holds for it (`child` and `served` while it runs, `child` while it stops, `handing`, `triesLeft`
//!   and `until` in a hand-over, `until` in a backoff), its last incarnation, its exit label against
//!   `behind`, which is `none`, `kill` or `leave` and gives the label for `leave` alone, the clock, the
//!   count of incarnations that run, the running incarnation's number and whether it published `Starting`,
//!   the publish try with the caller against `handing`, the cell's untaken status and the agent's row of
//!   the volume, where a status that names no incarnation holds the empty phase, the three history flags and
//!   the two history incarnations (`handed`, `covered`). It reads no `turn`, tells no `kill` from `none` in
//!   `behind`, and reads no `served`, `triesLeft` or `until` outside the states named. `early` and `late` are
//!   the replay's own bookkeeping of what its stand-ins published and of what the agent's turn kept.

use std::collections::BTreeSet;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Exit;
use super::agent::tests::{agent, row_of};
use super::agent::{Agent, Inputs};
use super::link::{Incarnation, Status, StatusCell};
use super::supervise::{Carry, Core, Event, Output, Policy, State, Terms, Unpublished};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::time_namespace::Source;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::replay_trace;

const MODEL: &[u8] = include_bytes!("../../../../quint/starting.qnt");
/// The model's `step`, whose eight choices the replay drives, with the draws of their arguments.
const STEP: &str = "  action step = {
    nondet dt = Set(0, 1).oneOf()
    nondet ok = Set(true, false).oneOf()
    any {tick(dt), announce, serve, take, kill, leave(ok), handOver(ok), stop}
  }";
const STATE: &str = "startingCase::starting::st";
const TRIES: u32 = 2;
const BACKOFF: u64 = 1;
const PID: u32 = 7;
/// The model's text of the two witnesses that read its history incarnations, which [`witnessed`]
/// evaluates on a trace's state.
const WITNESSES: [&str; 2] = [
    "  val witnessStartingBehindHandOver =\n    st.ev.act == \"announce\" and st.handed == st.child - 1 and \
     st.agent == {inc: st.handed, phase: \"Parked\"}\n",
    "  val witnessUntakenReplaced =\n    st.ev.act == \"announce\" and st.covered != 0 and st.covered < st.child\n",
];

macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("starting_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

const FIXTURES: [(&str, &str); 14] = fixtures![
    "kill_restart",
    "hand_over_then_start",
    "abandoned_hand_over",
    "stop_forwarded",
    "stop_in_hand_over",
    "published_leave",
    "stop_at_once",
    "stop_published_leave",
    "step_a",
    "step_b",
    "step_c",
    "step_d",
    "step_e",
    "step_f",
];

/// How the replay steps the core.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    /// Every event reaches the core, and every answer reaches the caller as the core gave it.
    Faithful,
    /// When a tick arrives at or after the backoff's end while a publish try is pending, the driver returns
    /// the start that [`Incarnation::next`] numbers and leaves the core unstepped. This plants an answer of
    /// the driver's; the core takes no transition.
    StartsAheadOfHandOver,
    /// Every event reaches the core, and the driver changes one payload on its way: an answer's on its way to
    /// the caller, or a returned final status's on its way to the keeper. The core's state is the faithful
    /// one.
    Mishands(Payload),
}

/// The payload a [`Driver::Mishands`] changes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Payload {
    /// A wake names a time one microsecond late.
    Wake,
    /// A start carries the exit label `Stopped` where the core gave none, and none where it gave one.
    Label,
    /// A publish try names the incarnation one above the core's.
    Try,
    /// The final status a child returns unpublished reaches the keeper as that child's `Starting` status.
    Kept,
}

impl Driver {
    fn step(self, core: &mut Core, event: Event) -> Option<Output> {
        if let (
            Self::StartsAheadOfHandOver,
            State::HandingOver {
                until_us: Some(until_us),
                ..
            },
            Event::Tick { now_us },
        ) = (self, *core.state(), event)
            && now_us >= until_us
        {
            let incarnation = Incarnation::next(core.last(), now_us)?;
            let ended = core.ended();
            let unsettled = core.carry() != Carry::Settled;
            return Some(Output::Start {
                incarnation,
                ended,
                unsettled,
            });
        }
        core.step(event)
    }

    /// The answer as the caller gets it.
    fn handed(self, output: Option<Output>) -> Option<Output> {
        let Self::Mishands(payload) = self else {
            return output;
        };
        Some(match (payload, output?) {
            (Payload::Wake, Output::Wake { at_us }) => Output::Wake { at_us: at_us + 1 },
            (
                Payload::Label,
                Output::Start {
                    incarnation,
                    ended,
                    unsettled,
                },
            ) => Output::Start {
                incarnation,
                ended: ended.xor(Some(Ended::Stopped)),
                unsettled,
            },
            (Payload::Try, Output::Publish { incarnation }) => Output::Publish {
                incarnation: Incarnation::new(incarnation.get() + 1)?,
            },
            (_, output) => output,
        })
    }

    /// The final status `last` that a child returned unpublished, as the keeper gets it.
    fn returned(self, last: Status) -> Status {
        match self {
            Self::Mishands(Payload::Kept) => status(last.incarnation, Phase::Starting, None),
            _ => last,
        }
    }
}

/// The handle of one started incarnation: the incarnation and the exit label its start carried, and whether
/// it has published its `Starting` status.
struct Child {
    incarnation: Incarnation,
    ended: Option<Ended>,
    announced: bool,
}

struct World {
    driver: Driver,
    core: Core,
    keeper: Unpublished,
    cell: StatusCell,
    agent: Agent,
    children: Vec<Child>,
    publish: Option<Incarnation>,
    /// The last answer the caller got in the action at hand, and `None` where the action brought none.
    output: Option<Output>,
    now_us: u64,
    replaced: bool,
    early: bool,
    late: bool,
    /// The incarnation whose final status the cell took from the last accepted publish try, 0 before any.
    handed: u64,
    /// The incarnation of the untaken status the cell held at the last `Starting` publication, 0 where it
    /// held none.
    covered: u64,
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF,
        cap_us: BACKOFF,
        run_behind_us: 0,
        start_us: 0,
        tries: TRIES,
    };
    Policy::new(terms, None).unwrap()
}

fn volume() -> VolumeId {
    VolumeId::new("vol-0123456789abcdef0").unwrap()
}

fn status(incarnation: Incarnation, phase: Phase, ended: Option<Ended>) -> Status {
    let mut status = Status::idle(Shard::new(1).unwrap(), volume(), (PID, incarnation), phase);
    status.ended = ended;
    status.tenure = (phase == Phase::Serving).then(|| {
        (
            ShardGeneration::new(1).unwrap(),
            ActivatedEpoch::new(2).unwrap(),
        )
    });
    status
}

/// The final status of the incarnation, which carries the label of its own exit.
fn parked(incarnation: Incarnation) -> Status {
    status(incarnation, Phase::Starting, None).parked(&Exit::Stopped)
}

fn word(output: Option<Output>) -> &'static str {
    match output {
        Some(Output::Start { .. }) => "Start",
        Some(Output::Publish { .. }) => "Publish",
        Some(Output::Wake { .. }) => "Wake",
        Some(Output::Forward) => "Forward",
        Some(Output::Exit) => "Exit",
        None => "None",
    }
}

fn phase(name: &str) -> Option<Phase> {
    match name {
        "Starting" => Some(Phase::Starting),
        "Serving" => Some(Phase::Serving),
        "Parked" => Some(Phase::Parked),
        _ => None,
    }
}

/// Turns each `{"#bigint": "<digits>"}` under `v` into its number. `field` names the member that holds `v`.
///
/// # Errors
///
/// `plain` refuses, with the name of the member that holds it, an object that holds `#bigint` beside
/// another member, or whose `#bigint` is no text of an unsigned 64-bit number.
fn plain(v: &mut Value, field: &str) -> Result<(), String> {
    match v {
        Value::Object(map) if map.contains_key("#bigint") => {
            let number = map["#bigint"]
                .as_str()
                .and_then(|text| text.parse::<u64>().ok());
            match number {
                Some(number) if map.len() == 1 => *v = number.into(),
                _ => return Err(format!("fixture bigint {field}")),
            }
        }
        Value::Object(map) => map
            .iter_mut()
            .try_for_each(|(key, member)| plain(member, key))?,
        Value::Array(list) => list.iter_mut().try_for_each(|item| plain(item, field))?,
        _ => {}
    }
    Ok(())
}

/// Turns the `#bigint` objects of the trace's record and of each of its states into their numbers
/// ([`plain`]), which is every number the replay reads.
///
/// # Errors
///
/// `plained` returns the refusal of [`plain`], with the state's index behind it for a state.
fn plained(trace: &mut Value) -> Result<(), String> {
    if let Some(record) = trace.get_mut("#meta") {
        plain(record, "#meta")?;
    }
    let states = trace.get_mut("states").and_then(Value::as_array_mut);
    for (i, state) in states.into_iter().flatten().enumerate() {
        plain(state, "states").map_err(|error| format!("{error} at {i}"))?;
    }
    Ok(())
}

fn n(v: &Value, key: &str) -> Result<u64, String> {
    v[key]
        .as_u64()
        .ok_or_else(|| format!("fixture number {key}"))
}

fn flag(v: &Value, key: &str) -> Result<bool, String> {
    v[key]
        .as_bool()
        .ok_or_else(|| format!("fixture flag {key}"))
}

/// The status the model's `cell` or `agent` holds: none where its incarnation is 0, which the model writes
/// with the empty phase.
///
/// # Errors
///
/// `held` refuses a status whose `phase` is absent or no text, an incarnation's status whose phase the
/// model does not name, and a status of no incarnation that holds another phase than the empty one.
fn held(model: &Value) -> Result<Option<(u64, Phase)>, String> {
    let incarnation = n(model, "inc")?;
    let name = model["phase"].as_str().ok_or("fixture phase")?;
    match (incarnation, phase(name)) {
        (0, None) if name.is_empty() => Ok(None),
        (1.., Some(phase)) => Ok(Some((incarnation, phase))),
        _ => Err("fixture phase".into()),
    }
}

/// The exit label the model's `behind` gives the next start: `Stopped` behind a `leave`, and none behind a
/// `kill` and behind no end.
///
/// # Errors
///
/// `behind` refuses a `behind` that is absent or holds another value than the model's three.
fn behind(model: &Value) -> Result<Option<Ended>, String> {
    match model["behind"].as_str() {
        Some("leave") => Ok(Some(Ended::Stopped)),
        Some("none" | "kill") => Ok(None),
        _ => Err("fixture behind".into()),
    }
}

fn recorded_action(act: &str, ev: &Value) -> String {
    match act {
        "tick" => format!("tick({})", ev["dt"]),
        "leave" | "handOver" => format!("{act}({})", ev["ok"]),
        act => act.into(),
    }
}

impl World {
    fn new(driver: Driver) -> Self {
        Self {
            driver,
            core: Core::new(policy(), None, &Source::INITIAL).unwrap(),
            keeper: Unpublished::new(),
            cell: StatusCell::default(),
            agent: agent(),
            children: Vec::new(),
            publish: None,
            output: None,
            now_us: 0,
            replaced: false,
            early: false,
            late: false,
            handed: 0,
            covered: 0,
        }
    }

    fn step(&mut self, event: Event) -> Option<Output> {
        let output = self.driver.step(&mut self.core, event);
        self.answered(output)
    }

    /// Takes the answer as the driver hands it to the caller: a start begins a [`Child`] under the
    /// incarnation and the exit label it carries, and an exit ends the publish try the caller holds.
    fn answered(&mut self, output: Option<Output>) -> Option<Output> {
        let output = self.driver.handed(output);
        match output {
            Some(Output::Start {
                incarnation, ended, ..
            }) => self.children.push(Child {
                incarnation,
                ended,
                announced: false,
            }),
            Some(Output::Exit) => self.publish = None,
            _ => {}
        }
        self.output = output;
        output
    }

    /// At the replay's clock, `end` takes the running incarnation's [`Child`] and passes its end to the core
    /// through [`Unpublished::end`]. `kill` and `leave` both end a child here.
    fn end(
        &mut self,
        label: Option<Ended>,
        unpublished: Option<Box<Status>>,
    ) -> Result<Option<Output>, String> {
        let child = self.children.pop().ok_or("no incarnation runs")?;
        let output = self.keeper.end(
            &mut self.core,
            child.incarnation,
            self.now_us,
            label,
            unpublished,
        );
        let output = self.answered(output);
        self.publish = match output {
            Some(Output::Publish { incarnation }) => Some(incarnation),
            _ => None,
        };
        Ok(output)
    }

    fn published(&mut self, phase: Phase) -> Result<&'static str, String> {
        let child = self.children.last_mut().ok_or("no incarnation runs")?;
        match phase {
            Phase::Starting => {
                child.announced = true;
                let untaken = self.cell.hold().map(|untaken| untaken.incarnation.get());
                self.covered = untaken.unwrap_or(0);
            }
            _ => self.early |= !child.announced,
        }
        let status = status(child.incarnation, phase, child.ended);
        if !self.cell.publish(status) {
            return Err("the cell refused a publication with no take in progress".into());
        }
        match self.step(Event::status(&status)) {
            None => Ok("Published"),
            Some(output) => Err(format!("the core answered a status with {output:?}")),
        }
    }

    fn take(&mut self) -> Result<&'static str, String> {
        let status = self.cell.take().ok_or("the cell holds no status")?;
        let inputs = Inputs {
            statuses: &[status],
            ..Inputs::NONE
        };
        let _ = self.agent.turn(self.now_us, inputs);
        let kept = row_of(&self.agent, volume()) == Some((status.run(), status.phase));
        self.late |= !kept;
        Ok(if kept { "Kept" } else { "Dropped" })
    }

    fn leave(&mut self, published: bool) -> Result<&'static str, String> {
        let child = self.children.last().ok_or("no incarnation runs")?;
        self.early |= !child.announced;
        let last = parked(child.incarnation);
        let unpublished = if published {
            if !self.cell.publish(last) {
                return Err("the cell refused a publication with no take in progress".into());
            }
            if let Some(output) = self.step(Event::status(&last)) {
                return Err(format!("the core answered a status with {output:?}"));
            }
            None
        } else {
            Some(Box::new(self.driver.returned(last)))
        };
        self.end(Some(Ended::Stopped), unpublished).map(word)
    }

    fn hand_over(&mut self, accepted: bool) -> Result<&'static str, String> {
        let incarnation = self.publish.ok_or("no publish try is with the caller")?;
        let kept = self.keeper.status(incarnation);
        let status = *kept.ok_or("the keeper holds no status for the publish try")?;
        if status != parked(incarnation) {
            return Err(
                "the keeper handed out another status than the incarnation's final one".into(),
            );
        }
        let published = if accepted {
            let untaken = self.cell.hold().map(|untaken| untaken.incarnation);
            self.replaced |= untaken.is_some_and(|untaken| untaken > status.incarnation);
            let published = self.cell.publish(status);
            if published {
                self.handed = status.incarnation.get();
            }
            published
        } else {
            // An injected refusal: the replay holds the cell's slots across the try and takes nothing.
            let _held = self.cell.hold();
            self.cell.publish(status)
        };
        if published != accepted {
            return Err(format!(
                "the cell answered the publish try with {published}"
            ));
        }
        let output = self.step(Event::Published {
            incarnation,
            accepted,
        });
        self.publish = match output {
            Some(Output::Publish { incarnation }) => Some(incarnation),
            _ => None,
        };
        Ok(match output {
            Some(Output::Wake { .. }) if accepted => "Accepted",
            Some(Output::Wake { .. }) => "Abandoned",
            other => word(other),
        })
    }

    fn act(&mut self, act: &str, ev: &Value) -> Result<&'static str, String> {
        self.output = None;
        match act {
            "tick" => {
                // The model's step ticks by 0 or 1, and every recipe does.
                let now_us = match n(ev, "dt")? {
                    dt @ 0..=1 => self.now_us.checked_add(dt),
                    dt => return Err(format!("fixture tick of {dt}")),
                };
                self.now_us = now_us.ok_or("fixture clock")?;
                let now_us = self.now_us;
                Ok(word(self.step(Event::Tick { now_us })))
            }
            "announce" => self.published(Phase::Starting),
            "serve" => self.published(Phase::Serving),
            "take" => self.take(),
            "kill" => self.end(None, None).map(word),
            "leave" => self.leave(flag(ev, "ok")?),
            "handOver" => self.hand_over(flag(ev, "ok")?),
            "stop" => Ok(word(self.step(Event::Stop))),
            act => Err(format!("unknown action {act}")),
        }
    }

    /// # Errors
    ///
    /// `check` reports the first part of the world that differs from the model's state and the world's value
    /// for that part, or the field of the model's state that is absent or of another type.
    fn check(&self, model: &Value) -> Result<(), String> {
        let incarnation = |key: &str| n(model, key).map(Incarnation::new);
        let sup = model["sup"].as_str().ok_or("supervisor state")?;
        let stands = match *self.core.state() {
            State::Idle => sup == "Idle",
            State::Running {
                incarnation: running,
                served,
                ..
            } => {
                sup == "Running"
                    && Some(running) == incarnation("child")?
                    && flag(model, "served")? == served
            }
            State::HandingOver {
                incarnation: pending,
                tries_left,
                until_us,
            } => {
                sup == "HandingOver"
                    && Some(pending) == incarnation("handing")?
                    && u64::from(tries_left) == n(model, "triesLeft")?
                    && until_us == Some(n(model, "until")?)
            }
            State::Backoff { until_us } => sup == "Backoff" && until_us == Some(n(model, "until")?),
            State::Stopping {
                incarnation: stopping,
            } => sup == "Stopping" && Some(stopping) == incarnation("child")?,
            State::Stopped => sup == "Stopped",
        };
        if !stands {
            return Err(format!("supervisor {:?}", self.core.state()));
        }
        if self.core.last() != incarnation("last")? {
            return Err(format!("last incarnation {:?}", self.core.last()));
        }
        let label = behind(model)?;
        if self.core.ended() != label {
            return Err(format!("exit label {:?}", self.core.ended()));
        }
        if self.now_us != n(model, "now")? {
            return Err(format!("clock {}", self.now_us));
        }
        if self.children.len() as u64 != n(model, "running")? {
            return Err(format!("running incarnations {}", self.children.len()));
        }
        if let Some(child) = self.children.last() {
            let live = (incarnation("child")?, flag(model, "announced")?);
            if live != (Some(child.incarnation), child.announced) {
                let number = child.incarnation.get();
                return Err(format!("child {number} announced {}", child.announced));
            }
        }
        if self.publish != incarnation("handing")? {
            let held = self.publish.map(Incarnation::get);
            return Err(format!("publish try with the caller {held:?}"));
        }
        let untaken = self
            .cell
            .hold()
            .map(|status| (status.incarnation.get(), status.phase));
        if untaken != held(&model["cell"])? || self.cell.waiting() != untaken.is_some() {
            return Err(format!("cell {untaken:?}"));
        }
        let row = row_of(&self.agent, volume()).map(|((_, run), phase)| (run.get(), phase));
        if row != held(&model["agent"])? {
            return Err(format!("agent row {row:?}"));
        }
        let history = [self.replaced, self.early, self.late];
        let recorded = [
            flag(model, "replaced")?,
            flag(model, "early")?,
            flag(model, "late")?,
        ];
        if recorded != history {
            return Err(format!("history {history:?}"));
        }
        let witnessed = [self.handed, self.covered];
        if [n(model, "handed")?, n(model, "covered")?] != witnessed {
            return Err(format!("history incarnations {witnessed:?}"));
        }
        match self.output {
            Some(Output::Start {
                incarnation: started,
                ended,
                ..
            }) if Some(started) != incarnation("child")? || ended != label => {
                let number = started.get();
                Err(format!("start of {number} behind {ended:?}"))
            }
            Some(Output::Wake { at_us }) if at_us != n(model, "until")? => {
                Err(format!("wake at {at_us}"))
            }
            _ => Ok(()),
        }
    }
}

/// Replays one trace and returns the `(action, outcome)` of every state, `init` first.
///
/// # Errors
///
/// `replay` first checks the model digest, the trace's numbers, its length and the recipe length; a number
/// that is no `#bigint` of the form the trace writes is refused with its field's name, and with its state's
/// index where a state holds it. If those
/// checks pass, it reports the index of the first step with a mismatch: an action other than its recipe
/// entry, an outcome other than the model's, a field the step needs that is absent or of another type, or a
/// state or an answer's payload [`World::check`] refuses.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"]["starting"]["model_sha256"] != digest {
        return Err("fixture model digest".into());
    }
    plained(&mut trace)?;
    let states = trace["states"].as_array().ok_or("fixture states")?;
    let steps = n(&trace["#meta"]["starting"], "steps")?;
    if steps.checked_add(1) != Some(states.len() as u64) {
        return Err("fixture length".into());
    }
    let recipe = trace["#meta"]["starting"]["recipe"]
        .as_array()
        .ok_or("fixture recipe")?;
    if !recipe.is_empty() && recipe.len() + 1 != states.len() {
        return Err("fixture recipe length".into());
    }
    let mut world = World::new(driver);
    let mut reached = Vec::new();
    for (i, state) in states.iter().enumerate() {
        let model = &state[STATE];
        let ev = &model["ev"];
        let (act, res) = (
            ev["act"].as_str().ok_or("event action")?,
            ev["res"].as_str().ok_or("event outcome")?,
        );
        if state["mbt::actionTaken"] != act || (i == 0) != (act == "init") {
            return Err(format!("action {i}: the event names another action"));
        }
        if i > 0 {
            if !recipe.is_empty() && recipe[i - 1] != recorded_action(act, ev).as_str() {
                return Err(format!("action {i}: recipe"));
            }
            let outcome = world
                .act(act, ev)
                .map_err(|error| format!("{act} at {i}: {error}"))?;
            if outcome != res {
                return Err(format!("{act} at {i}: {outcome}, recorded {res}"));
            }
        }
        world
            .check(model)
            .map_err(|error| format!("{error} at {i}"))?;
        reached.push((act.to_owned(), res.to_owned()));
    }
    Ok(reached)
}

/// The two predicates of [`WITNESSES`] on one state of a trace, in their order: whether an `announce` is the
/// direct successor's behind an accepted hand-over whose final status the agent's row holds, and whether it
/// replaced an untaken status of an earlier incarnation.
///
/// # Errors
///
/// `witnessed` refuses a state as [`n`] and [`held`] do.
fn witnessed(model: &Value) -> Result<[bool; 2], String> {
    let announce = model["ev"]["act"] == "announce";
    let (child, handed) = (n(model, "child")?, n(model, "handed")?);
    let covered = n(model, "covered")?;
    let row = held(&model["agent"])?;
    let behind_hand_over =
        handed.checked_add(1) == Some(child) && row == Some((handed, Phase::Parked));
    let replaced = covered != 0 && covered < child;
    Ok([announce && behind_hand_over, announce && replaced])
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

#[test]
fn committed_starting_traces_replay_and_reach_every_action_and_outcome() {
    let model = std::str::from_utf8(MODEL).unwrap();
    for constant in [
        format!("  pure val TRIES = {TRIES}\n"),
        format!("  pure val BACKOFF = {BACKOFF}\n"),
    ] {
        assert!(
            model.contains(&constant),
            "the model holds no line {constant:?}"
        );
    }
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps =
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        reached.extend(steps);
    }
    assert_eq!(replay_trace::step_line(model, STEP), Ok(()));
    let reached: Vec<(&str, &str)> = reached
        .iter()
        .map(|(act, res)| (act.as_str(), res.as_str()))
        .collect();
    assert_eq!(
        reached,
        [
            ("announce", "Published"),
            ("handOver", "Abandoned"),
            ("handOver", "Accepted"),
            ("handOver", "Publish"),
            ("init", ""),
            ("kill", "Exit"),
            ("kill", "Wake"),
            ("leave", "Exit"),
            ("leave", "Publish"),
            ("leave", "Wake"),
            ("serve", "Published"),
            ("stop", "Exit"),
            ("stop", "Forward"),
            ("stop", "None"),
            ("take", "Kept"),
            ("tick", "None"),
            ("tick", "Start"),
            ("tick", "Wake"),
        ]
    );
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed declaration in a
/// comment.
#[test]
fn control_a_starting_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// The planted driver starts incarnation 2 at the tick of step 4 of `abandoned_hand_over`, where the first
/// publish try of incarnation 1's final status is pending and the trace records the outcome `None`. The plant
/// is an answer of the driver's and no transition of the core, and the replay stops at the answer, ahead of
/// the state and history comparison; any other trace may show the plant as well.
#[test]
fn control_a_core_that_starts_ahead_of_the_hand_over_diverges_at_the_step_of_its_start() {
    let json = fixture("abandoned_hand_over");
    assert_eq!(
        replay(json, Driver::Faithful).map(|reached| reached.len()),
        Ok(9)
    );
    assert_eq!(
        replay(json, Driver::StartsAheadOfHandOver).unwrap_err(),
        "tick at 4: Start, recorded None"
    );
}

/// Each planted driver leaves the core's state as it is and changes one payload on its way, so the
/// comparison of that payload alone can fail: a wake one microsecond late at the kill of `kill_restart`, an
/// exit label on the first start of that trace, a publish try that names incarnation 2 at the unpublished
/// leave of `hand_over_then_start`, and a `Starting` status in the keeper for the final one of incarnation 1
/// in `abandoned_hand_over`, whose two tries are both refused, so the cell never holds what the keeper
/// handed out.
#[test]
fn control_an_answer_with_a_changed_payload_diverges_at_the_step_that_gives_it() {
    for (name, payload, error) in [
        ("kill_restart", Payload::Wake, "wake at 3 at 5"),
        (
            "kill_restart",
            Payload::Label,
            "start of 1 behind Some(Stopped) at 1",
        ),
        (
            "hand_over_then_start",
            Payload::Try,
            "publish try with the caller Some(2) at 4",
        ),
        (
            "abandoned_hand_over",
            Payload::Kept,
            "handOver at 5: the keeper handed out another status than the incarnation's final one",
        ),
    ] {
        let planted = replay(fixture(name), Driver::Mishands(payload));
        assert_eq!(planted.unwrap_err(), error, "{name}");
    }
}

/// One recipe entry as the action and the event record a trace holds for it.
fn entry(entry: &str) -> (&str, Value) {
    let (act, choice) = entry.split_once('(').unwrap_or((entry, ""));
    let choice = choice.trim_end_matches(')');
    let ev = serde_json::json!({
        "dt": choice.parse::<u64>().unwrap_or(0),
        "ok": choice == "true",
    });
    (act, ev)
}

/// The recipes of the model's two mutants of an early start, driven with no trace beside them on the cell and
/// the agent's turn. A run ends at its first error, and every outcome of each run is compared. The faithful
/// core starts nothing at the second tick, so the second `announce` finds no incarnation and ends the run.
/// Under the driver that starts ahead of the hand-over, the cell takes incarnation 1's accepted final status
/// over incarnation 2's untaken `Starting` status, and on the longer recipe the agent, whose row holds
/// incarnation 2, drops that final status. A recipe that diverges ahead of the plant, with a `take` of the
/// empty cell in the place of the first `announce`, ends there and reports no step behind it.
#[test]
fn control_under_a_start_ahead_of_the_hand_over_the_cell_and_the_agent_show_the_broken_order() {
    let run = |driver: Driver, recipe: &[&str]| {
        let mut world = World::new(driver);
        let mut outcomes = Vec::new();
        for step in recipe {
            let (act, ev) = entry(step);
            let outcome = world.act(act, &ev);
            let ended = outcome.is_err();
            outcomes.push(outcome);
            if ended {
                break;
            }
        }
        (world, outcomes)
    };
    let passed = |outcomes: &[&'static str]| -> Vec<Result<&'static str, String>> {
        outcomes.iter().map(|outcome| Ok(*outcome)).collect()
    };
    let over = [
        "tick(1)",
        "announce",
        "leave(false)",
        "tick(1)",
        "announce",
        "handOver(true)",
    ];
    let (_, faithful) = run(Driver::Faithful, &over);
    let mut ended = passed(&["Start", "Published", "Publish", "None"]);
    ended.push(Err("no incarnation runs".into()));
    assert_eq!(faithful, ended);
    let (world, outcomes) = run(Driver::StartsAheadOfHandOver, &over);
    let started = ["Start", "Published", "Publish", "Start", "Published"];
    assert_eq!(
        outcomes,
        passed(&[&started[..], &["Accepted"][..]].concat())
    );
    assert!(world.replaced);
    let untaken = world
        .cell
        .take()
        .map(|status| (status.incarnation.get(), status.phase));
    assert_eq!(untaken, Some((1, Phase::Parked)));
    let late = [
        "tick(1)",
        "announce",
        "leave(false)",
        "tick(1)",
        "announce",
        "take",
        "handOver(true)",
        "take",
    ];
    let (world, outcomes) = run(Driver::StartsAheadOfHandOver, &late);
    let taken = ["Kept", "Accepted", "Dropped"];
    assert_eq!(outcomes, passed(&[&started[..], &taken[..]].concat()));
    assert!(world.late && !world.replaced);
    let row = row_of(&world.agent, volume()).map(|((_, run), phase)| (run.get(), phase));
    assert_eq!(row, Some((2, Phase::Starting)));
    let mut off = over;
    off[1] = "take";
    let (_, outcomes) = run(Driver::StartsAheadOfHandOver, &off);
    let mut ended = passed(&["Start"]);
    ended.push(Err("the cell holds no status".into()));
    assert_eq!(outcomes, ended);
}

/// The replay's list holds each committed trace once and no other name.
#[test]
fn the_fixture_list_names_every_committed_trace() {
    let directory =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/host/starting_replay_fixtures");
    let committed: BTreeSet<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let listed: BTreeSet<String> = FIXTURES
        .iter()
        .map(|(name, _)| format!("{name}.itf.json"))
        .collect();
    assert_eq!(listed.len(), FIXTURES.len(), "a name stands twice");
    assert_eq!(listed, committed);
}

/// The two witnesses that read the model's history incarnations, evaluated by the model's own text on
/// every state of the committed traces. `witnessStartingBehindHandOver` holds on one state, the
/// successor's `announce` behind the accepted hand-over of `hand_over_then_start`, and
/// `witnessUntakenReplaced` on the three `announce` states whose cell held an earlier incarnation's
/// untaken status. Each is false on the states that its earlier text held on and it does not, a text
/// that read `behind` and the agent's row where the history fields now stand: the `announce` behind the
/// published leave of `published_leave`, where no publish try was accepted, and the `announce` into an
/// empty cell of `step_b` and of `step_e`. The case evaluates the predicates in Rust and holds the
/// model to their text; it runs no Quint.
#[test]
fn each_history_witness_is_false_on_the_states_its_earlier_text_held_on() {
    let model = std::str::from_utf8(MODEL).unwrap();
    for text in WITNESSES {
        assert!(model.contains(text), "the model states no {text:?}");
    }
    let mut held_on = [Vec::new(), Vec::new()];
    let mut earlier = [Vec::new(), Vec::new()];
    for (name, json) in FIXTURES {
        let mut trace: Value = serde_json::from_str(json).unwrap();
        plained(&mut trace).unwrap();
        for (at, state) in trace["states"].as_array().unwrap().iter().enumerate() {
            let model = &state[STATE];
            let holds = witnessed(model).unwrap();
            let announce = model["ev"]["act"] == "announce";
            let row = held(&model["agent"]).unwrap();
            let child = n(model, "child").unwrap();
            let parked_ahead =
                row.is_some_and(|(run, phase)| run + 1 == child && phase == Phase::Parked);
            let held_earlier = [
                announce && model["behind"] == "leave" && parked_ahead,
                announce && row.is_none() && child > 1,
            ];
            for (witness, (holds, held_earlier)) in holds.into_iter().zip(held_earlier).enumerate()
            {
                if holds {
                    held_on[witness].push((name, at));
                } else if held_earlier {
                    earlier[witness].push((name, at));
                }
            }
        }
    }
    assert_eq!(held_on[0], [("hand_over_then_start", 9)]);
    assert_eq!(
        held_on[1],
        [
            ("kill_restart", 8),
            ("abandoned_hand_over", 8),
            ("step_e", 9)
        ]
    );
    assert_eq!(earlier[0], [("published_leave", 7)]);
    assert_eq!(earlier[1], [("step_b", 13), ("step_e", 6)]);
}

#[test]
fn control_a_perturbed_trace_fails_the_replay_at_the_perturbed_state() {
    let perturbed = |name: &str, edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(fixture(name)).unwrap();
        edit(&mut trace);
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    let big = |value: u64| serde_json::json!({"#bigint": value.to_string()});
    for (name, at, field, value, error) in [
        (
            "kill_restart",
            7,
            "child",
            big(3),
            "supervisor Running { incarnation: Incarnation(2), started_us: 2, served: false } at 7",
        ),
        (
            "kill_restart",
            5,
            "until",
            big(3),
            "supervisor Backoff { until_us: Some(2) } at 5",
        ),
        (
            "kill_restart",
            7,
            "last",
            big(1),
            "last incarnation Some(Incarnation(2)) at 7",
        ),
        (
            "kill_restart",
            5,
            "behind",
            "leave".into(),
            "exit label None at 5",
        ),
        (
            "kill_restart",
            5,
            "running",
            big(1),
            "running incarnations 0 at 5",
        ),
        (
            "hand_over_then_start",
            5,
            "triesLeft",
            big(1),
            "supervisor HandingOver { incarnation: Incarnation(1), tries_left: 0, until_us: Some(2) } at 5",
        ),
        (
            "hand_over_then_start",
            6,
            "replaced",
            true.into(),
            "history [false, false, false] at 6",
        ),
        (
            "hand_over_then_start",
            6,
            "handed",
            big(0),
            "history incarnations [1, 0] at 6",
        ),
        (
            "abandoned_hand_over",
            8,
            "covered",
            big(0),
            "history incarnations [0, 1] at 8",
        ),
    ] {
        assert_eq!(
            perturbed(name, &|trace| trace["states"][at][STATE][field] =
                value.clone()),
            error
        );
    }
    let starting = |trace: &mut Value, at: usize, holder: &str| {
        trace["states"][at][STATE][holder]["phase"] = "Serving".into();
    };
    assert_eq!(
        perturbed("kill_restart", &|trace| starting(trace, 2, "cell")),
        "cell Some((1, Starting)) at 2"
    );
    assert_eq!(
        perturbed("kill_restart", &|trace| starting(trace, 9, "agent")),
        "agent row Some((2, Starting)) at 9"
    );
    assert_eq!(
        perturbed(
            "kill_restart",
            &|trace| trace["states"][6][STATE]["ev"]["res"] = "Start".into()
        ),
        "tick at 6: Wake, recorded Start"
    );
    assert_eq!(
        perturbed(
            "kill_restart",
            &|trace| trace["#meta"]["starting"]["model_sha256"] = "0".into()
        ),
        "fixture model digest"
    );
}

#[test]
fn a_trace_off_its_declared_recipe_fails_at_that_action() {
    let off = |edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(fixture("hand_over_then_start")).unwrap();
        edit(&mut trace);
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    for (index, entry, error) in [
        (0, "tick(0)", "action 1: recipe"),
        (3, "leave(true)", "action 4: recipe"),
        (5, "handOver(false)", "action 6: recipe"),
        (6, "serve", "action 7: recipe"),
    ] {
        assert_eq!(
            off(&|trace| trace["#meta"]["starting"]["recipe"][index] = entry.into()),
            error
        );
    }
    let cut = |trace: &mut Value| {
        trace["#meta"]["starting"]["recipe"]
            .as_array_mut()
            .unwrap()
            .pop();
    };
    assert_eq!(off(&cut), "fixture recipe length");
}

/// The status of state 0 that `holder`, the model's `cell` or `agent`, holds in `trace`: one of no
/// incarnation.
fn empty<'a>(trace: &'a mut Value, holder: &str) -> &'a mut Value {
    let status = &mut trace["states"][0][STATE][holder];
    assert_eq!(status["inc"]["#bigint"], "0", "{holder}");
    status
}

/// A trace that lacks a field the replay reads, or holds it under another type, fails with that field's name
/// at its state, and reads as no agreement: a history flag that is absent or null, a number that is absent, a
/// phase the model does not name, a `behind` that is absent, null or another word than the model's three, a
/// status of no incarnation that holds a phase or lacks its empty one, a `#bigint` beside another member or
/// of no number, and the choice of a `leave` or a `handOver` in a seeded trace, which no recipe holds. A
/// tick of a seeded trace by another amount than the model's 0 or 1 fails with that amount: a tick of 2
/// under a stopped supervisor, with the clock of every later state moved to it, and a tick the clock could
/// not take. A trace whose step count is the largest number fails on its length, and one whose running
/// incarnation's `announced` differs fails at that state.
#[test]
fn control_a_trace_that_lacks_or_mistypes_a_field_fails_with_that_field_s_name() {
    let broken = |name: &str, edit: &dyn Fn(&mut Value)| {
        let mut trace: Value = serde_json::from_str(fixture(name)).unwrap();
        edit(&mut trace);
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    let without = |at: usize, field: &'static str| {
        move |trace: &mut Value| {
            let state = trace["states"][at][STATE].as_object_mut().unwrap();
            assert!(state.remove(field).is_some(), "{field}");
        }
    };
    let with = |at: usize, field: &'static str, value: Value| {
        move |trace: &mut Value| trace["states"][at][STATE][field] = value.clone()
    };
    assert_eq!(
        broken("kill_restart", &without(2, "early")),
        "fixture flag early at 2"
    );
    assert_eq!(
        broken("kill_restart", &with(0, "late", Value::Null)),
        "fixture flag late at 0"
    );
    assert_eq!(
        broken("kill_restart", &without(3, "now")),
        "fixture number now at 3"
    );
    assert_eq!(
        broken("kill_restart", &with(2, "announced", false.into())),
        "child 1 announced true at 2"
    );
    assert_eq!(
        broken("kill_restart", &|trace| {
            trace["states"][2][STATE]["cell"]["phase"] = "Gone".into();
        }),
        "fixture phase at 2"
    );
    assert_eq!(
        broken("kill_restart", &without(0, "behind")),
        "fixture behind at 0"
    );
    for (at, word) in [(0, Value::Null), (5, "Kill".into()), (5, "".into())] {
        assert_eq!(
            broken("kill_restart", &with(at, "behind", word.clone())),
            format!("fixture behind at {at}"),
            "{word}"
        );
    }
    for holder in ["cell", "agent"] {
        assert_eq!(
            broken("kill_restart", &|trace| {
                empty(trace, holder)["phase"] = "Parked".into();
            }),
            "fixture phase at 0",
            "{holder}"
        );
        assert_eq!(
            broken("kill_restart", &|trace| {
                let status = empty(trace, holder).as_object_mut().unwrap();
                assert!(status.remove("phase").is_some());
            }),
            "fixture phase at 0",
            "{holder}"
        );
    }
    for bigint in [
        serde_json::json!({"#bigint": "1", "extra": true}),
        serde_json::json!({"#bigint": "one"}),
        serde_json::json!({"#bigint": 1}),
    ] {
        assert_eq!(
            broken("kill_restart", &with(1, "child", bigint.clone())),
            "fixture bigint child at 1",
            "{bigint}"
        );
    }
    assert_eq!(
        broken("kill_restart", &|trace| {
            let cell = &mut trace["states"][2][STATE]["cell"];
            cell["inc"] = serde_json::json!({"#bigint": "-1"});
        }),
        "fixture bigint inc at 2"
    );
    let ticked = |at: usize, dt: u64| {
        move |trace: &mut Value| {
            let big = |value: u64| serde_json::json!({"#bigint": value.to_string()});
            let states = trace["states"].as_array_mut().unwrap();
            let ev = &mut states[at][STATE]["ev"];
            assert_eq!(ev["act"], "tick");
            assert_eq!(ev["dt"], big(1));
            ev["dt"] = big(dt);
            for state in &mut states[at..] {
                let model = &mut state[STATE];
                assert_eq!(model["sup"], "Stopped");
                let now: u64 = model["now"]["#bigint"].as_str().unwrap().parse().unwrap();
                model["now"] = big(now.wrapping_add(dt - 1));
            }
        }
    };
    assert_eq!(
        broken("step_a", &ticked(14, 2)),
        "tick at 14: fixture tick of 2"
    );
    assert_eq!(
        broken("step_a", &ticked(14, u64::MAX)),
        format!("tick at 14: fixture tick of {}", u64::MAX)
    );
    assert_eq!(
        broken("kill_restart", &|trace| {
            trace["#meta"]["starting"]["steps"] = u64::MAX.into();
            trace["states"] = Value::Array(Vec::new());
        }),
        "fixture length"
    );
    assert_eq!(
        broken("kill_restart", &|trace| {
            trace["#meta"]["starting"]["steps"] = "9".into();
        }),
        "fixture number steps"
    );
    let seeded = FIXTURES.iter().filter_map(|(name, json)| {
        let trace: Value = serde_json::from_str(json).unwrap();
        let states = trace["states"].as_array().unwrap();
        let chooses = |state: &Value| {
            let act = state[STATE]["ev"]["act"].as_str().unwrap();
            ["leave", "handOver"].contains(&act).then(|| act.to_owned())
        };
        let seeded = trace["#meta"]["starting"]["recipe"] == serde_json::json!([]);
        let at = states.iter().position(|state| chooses(state).is_some())?;
        seeded.then(|| (*name, at, chooses(&states[at]).unwrap()))
    });
    let (name, at, act) = seeded.into_iter().next().expect("a seeded trace chooses");
    assert_eq!(
        broken(name, &|trace| {
            let ev = trace["states"][at][STATE]["ev"].as_object_mut().unwrap();
            assert!(ev.remove("ok").is_some());
        }),
        format!("{act} at {at}: fixture flag ok")
    );
}
