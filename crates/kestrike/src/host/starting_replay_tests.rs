//! Replays the committed traces of the Starting-order model `quint/starting.qnt` against the supervisor core
//! ([`Core`]), its keeper ([`Unpublished`]), the volume's status cell ([`StatusCell`]) and the host agent's turn.
//!
//! The core runs under [`policy`], which holds the model's `TRIES` and `BACKOFF`, and takes the model's `now`
//! as its clock's reading. The incarnations are stand-ins: a [`Child`] is the handle of one started
//! incarnation, and it publishes and ends as the trace says. After every step the replay requires the core's
//! answer to be the model's outcome and [`World::check`] to find the model's state.
//!
//! Invariants:
//!
//! - ONE-END: every end reaches the core through [`World::end`], which gives [`Unpublished::end`] the
//!   incarnation of the [`Child`] it takes from the running ones. Each end consumes the running [`Child`]
//!   handle, so each start receives at most one end.
//! - KEEPER-PUBLISHES: a publish try carries the status [`Unpublished::status`] hands out for the incarnation
//!   the core's last [`Output::Publish`] named.
//! - PROJECTED-STATE: [`World::check`] compares the core's state, its last incarnation and its exit label, the
//!   count of incarnations that run, the cell's untaken status, the agent's row of the volume, the three
//!   history flags and the two history incarnations (`handed`, `covered`) with the model's state.

use std::collections::BTreeSet;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::Exit;
use super::agent::tests::{agent, row_of};
use super::agent::{Agent, Inputs};
use super::link::{Incarnation, Status, StatusCell};
use super::supervise::{Core, Event, Output, Policy, State, Terms, Unpublished};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::net::ownership::Shard;

const MODEL: &[u8] = include_bytes!("../../../../quint/starting.qnt");
const STATE: &str = "startingCase::starting::st";
const TRIES: u32 = 2;
const BACKOFF: u64 = 1;
const PID: u32 = 7;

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
    /// Every event reaches the core.
    Faithful,
    /// When a tick arrives at or after the backoff's end while a publish try is pending, the driver returns
    /// the start that [`Incarnation::next`] numbers and leaves the core unstepped.
    StartsAheadOfHandOver,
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
            return Some(Output::Start { incarnation, ended });
        }
        core.step(event)
    }
}

/// The handle of one started incarnation: the incarnation its start carried, and whether it has published its
/// `Starting` status.
struct Child {
    incarnation: Incarnation,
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

fn status(incarnation: Incarnation, phase: Phase) -> Status {
    Status::idle(Shard::new(1).unwrap(), volume(), (PID, incarnation), phase)
}

fn parked(incarnation: Incarnation) -> Status {
    status(incarnation, Phase::Starting).parked(&Exit::Stopped)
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

fn plain(v: &mut Value) {
    match v {
        Value::Object(map) if map.contains_key("#bigint") => {
            *v = map["#bigint"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
                .into();
        }
        Value::Object(map) => map.values_mut().for_each(plain),
        Value::Array(list) => list.iter_mut().for_each(plain),
        _ => {}
    }
}

fn n(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap()
}

fn held(model: &Value) -> Option<(u64, Phase)> {
    let incarnation = n(model, "inc");
    (incarnation != 0).then(|| {
        (
            incarnation,
            phase(model["phase"].as_str().unwrap()).unwrap(),
        )
    })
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
            core: Core::new(policy(), None),
            keeper: Unpublished::new(),
            cell: StatusCell::default(),
            agent: agent(),
            children: Vec::new(),
            publish: None,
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
        if let Some(Output::Start { incarnation, .. }) = output {
            self.children.push(Child {
                incarnation,
                announced: false,
            });
        }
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
        let status = status(child.incarnation, phase);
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
            Some(Box::new(last))
        };
        self.end(Some(Ended::Stopped), unpublished).map(word)
    }

    fn hand_over(&mut self, accepted: bool) -> Result<&'static str, String> {
        let incarnation = self.publish.ok_or("no publish try is with the caller")?;
        let kept = self.keeper.status(incarnation);
        let status = *kept.ok_or("the keeper holds no status for the publish try")?;
        let published = if accepted {
            let untaken = self.cell.hold().map(|untaken| untaken.incarnation);
            self.replaced |= untaken.is_some_and(|untaken| untaken > status.incarnation);
            let published = self.cell.publish(status);
            if published {
                self.handed = status.incarnation.get();
            }
            published
        } else {
            let _taking = self.cell.hold();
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
        match act {
            "tick" => {
                self.now_us += n(ev, "dt");
                let now_us = self.now_us;
                Ok(word(self.step(Event::Tick { now_us })))
            }
            "announce" => self.published(Phase::Starting),
            "serve" => self.published(Phase::Serving),
            "take" => self.take(),
            "kill" => self.end(None, None).map(word),
            "leave" => self.leave(ev["ok"] == true),
            "handOver" => self.hand_over(ev["ok"] == true),
            "stop" => Ok(word(self.step(Event::Stop))),
            act => Err(format!("unknown action {act}")),
        }
    }

    /// # Errors
    ///
    /// `check` reports the first part of the world that differs from the model's state and the world's value
    /// for that part.
    fn check(&self, model: &Value) -> Result<(), String> {
        let incarnation = |key: &str| Incarnation::new(n(model, key));
        let sup = model["sup"].as_str().ok_or("supervisor state")?;
        let stands = match *self.core.state() {
            State::Idle => sup == "Idle",
            State::Running {
                incarnation: running,
                served,
                ..
            } => {
                sup == "Running"
                    && Some(running) == incarnation("child")
                    && model["served"] == served
            }
            State::HandingOver {
                incarnation: pending,
                tries_left,
                until_us,
            } => {
                sup == "HandingOver"
                    && Some(pending) == incarnation("handing")
                    && u64::from(tries_left) == n(model, "triesLeft")
                    && until_us == Some(n(model, "until"))
            }
            State::Backoff { until_us } => sup == "Backoff" && until_us == Some(n(model, "until")),
            State::Stopping {
                incarnation: stopping,
            } => sup == "Stopping" && Some(stopping) == incarnation("child"),
            State::Stopped => sup == "Stopped",
        };
        if !stands {
            return Err(format!("supervisor {:?}", self.core.state()));
        }
        if self.core.last() != incarnation("last") {
            return Err(format!("last incarnation {:?}", self.core.last()));
        }
        let label = (model["behind"] == "leave").then_some(Ended::Stopped);
        if self.core.ended() != label {
            return Err(format!("exit label {:?}", self.core.ended()));
        }
        if self.now_us != n(model, "now") {
            return Err(format!("clock {}", self.now_us));
        }
        if self.children.len() as u64 != n(model, "running") {
            return Err(format!("running incarnations {}", self.children.len()));
        }
        let untaken = self
            .cell
            .hold()
            .map(|status| (status.incarnation.get(), status.phase));
        if untaken != held(&model["cell"]) || self.cell.waiting() != untaken.is_some() {
            return Err(format!("cell {untaken:?}"));
        }
        let row = row_of(&self.agent, volume()).map(|((_, run), phase)| (run.get(), phase));
        if row != held(&model["agent"]) {
            return Err(format!("agent row {row:?}"));
        }
        let history = [self.replaced, self.early, self.late];
        if ["replaced", "early", "late"].map(|flag| model[flag] == true) != history {
            return Err(format!("history {history:?}"));
        }
        let witnessed = [self.handed, self.covered];
        if [n(model, "handed"), n(model, "covered")] != witnessed {
            return Err(format!("history incarnations {witnessed:?}"));
        }
        Ok(())
    }
}

/// Replays one trace and returns the `(action, outcome)` of every state, `init` first.
///
/// # Errors
///
/// `replay` first checks the model digest, the trace length and the recipe length. If those checks pass, it
/// reports the index of the first step with a mismatch: an action other than its recipe entry, an outcome
/// other than the model's, or a state [`World::check`] refuses.
fn replay(json: &str, driver: Driver) -> Result<Vec<(String, String)>, String> {
    let mut trace: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if trace["#meta"]["starting"]["model_sha256"] != digest {
        return Err("fixture model digest".into());
    }
    plain(&mut trace);
    let states = trace["states"].as_array().ok_or("fixture states")?;
    if states.len() as u64 != n(&trace["#meta"]["starting"], "steps") + 1 {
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
    assert!(
        model.contains(
            "    any {tick(dt), announce, serve, take, kill, leave(ok), handOver(ok), stop}\n"
        ),
        "the model's step chooses among other actions than the replay drives"
    );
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

/// The planted core starts incarnation 2 at the tick of step 4 of `abandoned_hand_over`, where the first
/// publish try of incarnation 1's final status is pending and the trace records the outcome `None`. Every
/// other trace replays under the plant as it does without it.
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
    let none = FIXTURES
        .iter()
        .filter(|(name, _)| *name != "abandoned_hand_over");
    for (name, json) in none {
        let planted = replay(json, Driver::StartsAheadOfHandOver);
        assert_eq!(planted, replay(json, Driver::Faithful), "{name}");
    }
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
