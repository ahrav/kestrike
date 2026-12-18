//! Races of the reconciler's volume steps over one simulated store: the replacement receipt, its create, the
//! attach record, the spare naming, the flip, both retirements, the abandon, `latch`, `release_hold` and the
//! owner's bump.
//!
//! Each step runs in its own thread over a [`Proxy`], so the scheduler decides which request the store receives
//! next. [`pairs`] runs two steps in every order of their requests. [`stalled`] runs one step and places whole steps
//! of a second reconciler, each from a survey of the store as it then stands, between its requests. [`triples`]
//! runs three steps with at most [`Bound::switches`] switches between workers. The arguments of a racing step of
//! [`pairs`] and [`stalled`] come from a survey of an earlier stage of the same history, so each step also runs
//! behind every later step of that history.
//!
//! The plain-loss test checks that every schedule leaves a path to a [`World::serving`] shard.
//! [`Judge::under_hold`] records a shard write that names or activates the receipt's created volume while the
//! receipt reads held, the window `Reconciler::unheld` states.
//!
//! [`Judge`] reads the store after each committed write and holds five rules of `failover::reconcile`:
//!
//! - ONE-TENURE-PER-VOLUME: no shard record version names, in any role, a volume that an earlier version named
//!   active and a later one displaced.
//! - RETIRED-IS-FINAL: once a shard record version stands that names a volume in no role while the volume's record
//!   reads retired, no later version names that volume.
//! - ACTIVE-NOT-RETIRED: the record of the volume the shard record names active reads short of retired.
//! - ACTIVATION-FENCE: a shard write that changes the active volume names one whose record reads unused.
//! - SUPERSESSION-FENCE: a receipt write that replaces the receipt of an earlier replacement commits while the
//!   shard record names the volume that receipt records, or once that volume's record reads retired.

use super::*;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use crate::failover::attachments::{Mismatch, Unlisted};
use crate::failover::loss::ListedLayout;
use crate::failover::reconcile_tests::replay_driver::{Message, Proxy, Reply};
use crate::failover::records::{ERA, Record};
use crate::failover::retire::Trigger;
use crate::failover::sim::{host, layout};
use crate::failover::zone_loop::tests::world::UNITS;
use crate::storage::store::sim::{AsProvisioner, AsReconciler, MemLog, Shared};
use crate::storage::store::{Item, Outcome, Unavailable, Write};
use crate::storage::store_tests::{OWNER, SPARE, record, shard};

/// The host every replacement attaches at.
const THIRD: u64 = 13;

/// The most steps [`forward`] searches from one store for a serving shard.
const FORWARD_DEPTH: usize = 12;

/// One step of a reconciler, or the owner's bump, with the arguments its caller's survey gave it.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// `replacement` for the loss of the named volume.
    Replacement(VolumeId),
    /// `create_replacement` under the stored receipt.
    Create,
    /// `record_attach` of the volume at the host.
    Attach(VolumeId, Host),
    /// `add_spare` of the volume, attached at the host, under the tenure.
    AddSpare(VolumeId, Host, Target),
    /// `flip_to` from the tenure to the named spare.
    Flip(Target, (VolumeId, Host)),
    /// `retire` of the volume.
    Retire(VolumeId),
    /// `retire_spare` of the volume under the tenure.
    RetireSpare(VolumeId, Target),
    /// `retire_spare` of the volume the receipt records, then `abandon` of that receipt with the witness.
    Abandon(Receipt, VolumeId, Target),
    Latch(Request),
    Release(Request),
    /// A retired-state write over a read of the volume record alone, the planted step of the negative control.
    Blind(VolumeId),
    /// The owner's bump of `E`.
    Bump,
}

/// The provider's volumes: one for each create token, numbered by the order of each token's first create.
#[derive(Clone, Debug, Default)]
struct Made(Vec<String>);

impl Made {
    fn volume(&mut self, token: &str) -> VolumeId {
        let at = self.0.iter().position(|held| held == token);
        let at = at.unwrap_or_else(|| {
            self.0.push(token.to_owned());
            self.0.len() - 1
        });
        VolumeId::new(&format!("vol-0c{at:x}")).expect("the name is a volume id")
    }
}

fn listed() -> ListedLayout {
    ListedLayout {
        units: UNITS,
        layout: Some(layout()),
    }
}

/// The provider of a step that runs outside a race.
struct Direct<'a>(&'a mut Made);

impl Provider for Direct<'_> {
    fn create(&mut self, token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        Ok(self.0.volume(token))
    }

    fn read_volume(&mut self, _volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        Ok(listed())
    }
}

fn removal(volume: VolumeId, tenure: Target) -> Retirement {
    let trigger = Trigger::Attachment(Mismatch::Duplicate);
    Retirement::new(volume, Role::Spare, tenure, trigger).expect("the trigger retires")
}

/// Runs `step` over `store` as a new process of its actor and returns its refusal as text.
fn perform<S: Store>(step: &Step, store: S, provider: &mut impl Provider) -> Result<(), String> {
    let opened = |error: std::io::Error| format!("{error:?}");
    if *step == Step::Bump {
        let mut owner = Client::open(store, MemLog::default()).map_err(opened)?;
        let read = owner.read::<ShardRecord>(Key::Shard(shard()));
        let read = read.map_err(|error| format!("{error:?}"))?;
        let bumped = owner.bump(&read).map(drop);
        return bumped.map_err(|error| format!("{error:?}"));
    }
    let gate = StandbyGate::qualified();
    let client = Client::open(AsReconciler(store), MemLog::default()).map_err(opened)?;
    let mut reconciler = Reconciler::new(client);
    let done = match step {
        Step::Replacement(lost) => reconciler
            .replacement(&gate, shard(), (*lost, Health::Lost), 0, layout())
            .map(drop),
        Step::Create => reconciler
            .create_replacement(&gate, shard(), 0, provider)
            .map(drop),
        Step::Attach(volume, at) => reconciler.record_attach(*volume, *at, ERA).map(drop),
        Step::AddSpare(volume, at, tenure) => {
            let attached = AttachRecorded {
                volume: *volume,
                host: *at,
            };
            reconciler.add_spare(shard(), *tenure, &attached).map(drop)
        }
        Step::Flip(tenure, spare) => reconciler
            .flip_to(&gate, shard(), *tenure, *spare)
            .map(drop),
        Step::Retire(volume) => reconciler.retire(shard(), *volume).map(drop),
        Step::RetireSpare(volume, tenure) => reconciler
            .retire_spare(shard(), &removal(*volume, *tenure))
            .map(drop),
        Step::Abandon(observed, volume, tenure) => reconciler
            .retire_spare(shard(), &removal(*volume, *tenure))
            .and_then(|retired| reconciler.abandon(&gate, shard(), observed, &retired, 0))
            .map(drop),
        Step::Latch(request) => reconciler.latch(&gate, *request).map(drop),
        Step::Release(request) => reconciler
            .release_hold(&OperatorRelease::diagnosed(), *request)
            .map(drop),
        Step::Blind(volume) => {
            let read = reconciler.read::<VolumeRecord>(Key::Volume(*volume));
            let read = read.map_err(ReconcileError::from);
            read.and_then(|read| reconciler.write_retired(&read))
        }
        Step::Bump => Ok(()),
    };
    done.map_err(|error| format!("{error:?}"))
}

fn shard_in(store: &Shared) -> ShardRecord {
    let sim = store.0.borrow();
    let item = sim
        .current(&Key::Shard(shard()))
        .expect("the shard record stands");
    ShardRecord::decode(&item.value).expect("the shard record decodes")
}

fn receipt_in(store: &Shared) -> Option<Receipt> {
    let sim = store.0.borrow();
    let item = sim.current(&Key::Replacement(shard()))?;
    Some(Receipt::decode(&item.value).expect("the receipt decodes"))
}

fn volumes_in(store: &Shared) -> Vec<VolumeRecord> {
    let sim = store.0.borrow();
    let held = sim.keys().filter(|key| matches!(key, Key::Volume(_)));
    held.filter_map(|key| sim.current(key))
        .map(|item| VolumeRecord::decode(&item.value).expect("the volume record decodes"))
        .collect()
}

fn retired_in(volumes: &[VolumeRecord], volume: VolumeId) -> bool {
    let mut held = volumes.iter().filter(|record| record.volume == volume);
    held.any(|record| record.state >= VolumeState::Retired)
}

/// The store, the provider's volumes and the volumes the zone listing reads lost.
#[derive(Clone)]
struct World {
    store: Shared,
    made: Made,
    lost: Vec<VolumeId>,
}

impl World {
    /// A copy that shares nothing with `self`.
    fn fork(&self) -> Self {
        let sim = self.store.0.borrow().clone();
        Self {
            store: Shared(Rc::new(RefCell::new(sim))),
            made: self.made.clone(),
            lost: self.lost.clone(),
        }
    }

    /// The current value of every record, the provider's tokens and the lost volumes: two worlds of one form
    /// take every step to worlds of one form.
    fn form(&self) -> Vec<u8> {
        let sim = self.store.0.borrow();
        let mut form = format!("{:?}{:?}", self.made, self.lost).into_bytes();
        for key in sim.keys() {
            form.extend(format!("|{key:?}=").into_bytes());
            form.extend(
                sim.current(key)
                    .map(|item| item.value.clone())
                    .unwrap_or_default(),
            );
        }
        form
    }
}

/// The rules of the module head, judged after each committed write.
#[derive(Clone)]
struct Judge {
    last: ShardRecord,
    receipt: Option<Receipt>,
    /// The volumes an earlier shard record version named active and a later one displaced.
    displaced: BTreeSet<VolumeId>,
    /// The volumes some shard record version left in no role while their record read retired.
    settled: BTreeSet<VolumeId>,
    broken: Option<String>,
    /// CORRELATED-HOLD's window: the first shard write that named or activated the receipt's created volume
    /// while the receipt read held.
    under_hold: Option<String>,
}

impl Judge {
    fn new(store: &Shared) -> Self {
        Self {
            last: shard_in(store),
            receipt: receipt_in(store),
            displaced: BTreeSet::new(),
            settled: BTreeSet::new(),
            broken: None,
            under_hold: None,
        }
    }

    fn fail(&mut self, rule: &str, detail: String) {
        self.broken.get_or_insert(format!("{rule}: {detail}"));
    }

    fn commit(&mut self, store: &Shared, key: &Key) {
        let now = shard_in(store);
        let volumes = volumes_in(store);
        if matches!(key, Key::Shard(_)) {
            if let Some(back) = self.displaced.iter().find(|&&volume| named(&now, volume)) {
                self.fail("ONE-TENURE-PER-VOLUME", format!("{back:?} in {now:?}"));
            }
            if let Some(back) = self.settled.iter().find(|&&volume| named(&now, volume)) {
                self.fail("RETIRED-IS-FINAL", format!("{back:?} in {now:?}"));
            }
            if now.active != self.last.active {
                self.displaced.insert(self.last.active);
                let mut held = volumes.iter().filter(|record| record.volume == now.active);
                if !held.any(|record| unused(record, now.owner)) {
                    self.fail("ACTIVATION-FENCE", format!("{now:?} over {volumes:?}"));
                }
            }
            let left = volumes.iter().filter(|record| !named(&now, record.volume));
            let left = left.filter(|record| record.state >= VolumeState::Retired);
            self.settled.extend(left.map(|record| record.volume));
            let held = receipt_in(store).filter(|receipt| receipt.held);
            if let Some(Phase::Created(made)) = held.map(|receipt| receipt.phase) {
                let names =
                    |record: &ShardRecord| record.spare.is_some_and(|spare| spare.0 == made);
                if now.active == made && self.last.active != made {
                    self.under_hold
                        .get_or_insert(format!("flip to {}", made.as_str()));
                } else if names(&now) && !names(&self.last) {
                    self.under_hold
                        .get_or_insert(format!("naming of {}", made.as_str()));
                }
            }
            self.last = now;
        }
        if retired_in(&volumes, now.active) {
            self.fail("ACTIVE-NOT-RETIRED", format!("{:?}", now.active));
        }
        if matches!(key, Key::Replacement(_)) {
            let next = receipt_in(store);
            if let (Some(earlier), Some(later)) = (&self.receipt, &next)
                && earlier.request != later.request
                && let Phase::Created(made) = earlier.phase
                && !named(&now, made)
                && !retired_in(&volumes, made)
            {
                self.fail("SUPERSESSION-FENCE", format!("{made:?} under {later:?}"));
            }
            self.receipt = next;
        }
    }
}

/// A store that shows each committed write to the judge.
#[derive(Clone)]
struct Watched {
    store: Shared,
    judge: Rc<RefCell<Judge>>,
}

impl Store for Watched {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.store.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        if matches!(outcome, Outcome::Committed(_)) {
            self.judge.borrow_mut().commit(&self.store, key);
        }
        outcome
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.store.namespace()
    }
}

impl World {
    /// Runs `step` whole, with no request of another actor between its own, under the judge.
    fn whole(&mut self, step: &Step, judge: &Rc<RefCell<Judge>>) -> Result<(), String> {
        let store = Watched {
            store: self.store.clone(),
            judge: judge.clone(),
        };
        perform(step, store, &mut Direct(&mut self.made))
    }
}

impl World {
    /// `surveyed` returns reconciler steps for the store's current records, and the owner's bump. With `every`
    /// the result can include `Step::RetireSpare`, `Step::Retire`, `Step::Flip` and `Step::AddSpare` for volumes
    /// outside `self.lost`.
    fn surveyed(&self, every: bool) -> Vec<Step> {
        let now = shard_in(&self.store);
        let tenure = Target::of(&now);
        let volumes = volumes_in(&self.store);
        let lost = |volume: VolumeId| self.lost.contains(&volume);
        let mut steps = Vec::new();
        if lost(now.active) {
            steps.push(Step::Replacement(now.active));
        }
        let receipt = receipt_in(&self.store);
        let created = match receipt.as_ref().map(|receipt| receipt.phase) {
            Some(Phase::Open | Phase::Issued) => {
                steps.push(Step::Create);
                None
            }
            Some(Phase::Created(volume)) => Some(volume),
            None => None,
        };
        if let (Some(receipt), Some(volume)) = (&receipt, created) {
            if lost(volume) {
                steps.push(Step::Abandon(receipt.clone(), volume, tenure));
            } else if !retired_in(&volumes, volume) && now.active != volume {
                steps.push(Step::Attach(volume, host(THIRD)));
                steps.push(Step::AddSpare(volume, host(THIRD), tenure));
            }
        }
        if let Some(spare) = now.spare {
            let dead = lost(spare.0) || retired_in(&volumes, spare.0);
            if (lost(now.active) || every) && !dead {
                steps.push(Step::Flip(tenure, spare));
            }
            if dead || every {
                steps.push(Step::RetireSpare(spare.0, tenure));
            }
        }
        for record in &volumes {
            let volume = record.volume;
            let ours = record.shard == Some(shard()) && now.active != volume;
            let due = receipt
                .as_ref()
                .is_some_and(|receipt| next_generation(&now, receipt.request));
            let live = !lost(volume) && !retired_in(&volumes, volume);
            let pending = created == Some(volume) && due && live;
            if every && pending {
                steps.push(Step::RetireSpare(volume, tenure));
            }
            let spare = now.spare.is_some_and(|spare| spare.0 == volume);
            let settled = retired_in(&volumes, volume);
            if ours && spare == settled && (every || !pending) {
                steps.push(Step::Retire(volume));
            }
            let at = record
                .events
                .first()
                .map_or(host(THIRD), |event| event.host);
            let naming = Step::AddSpare(volume, at, tenure);
            if every && ours && !steps.contains(&naming) {
                steps.push(naming);
            }
        }
        match receipt_in(&self.store) {
            Some(receipt) if receipt.held => steps.push(Step::Release(receipt.request)),
            Some(receipt) if every && !receipt.released => steps.push(Step::Latch(receipt.request)),
            Some(_) | None => {}
        }
        steps.push(Step::Bump);
        steps
    }

    /// Whether the shard record names an active volume that the listing reads available and whose record reads
    /// short of retired.
    fn serving(&self) -> bool {
        let now = shard_in(&self.store);
        !self.lost.contains(&now.active) && !retired_in(&volumes_in(&self.store), now.active)
    }

    fn rejected(&self) -> bool {
        let receipt = receipt_in(&self.store);
        let created = receipt.and_then(|receipt| match receipt.phase {
            Phase::Created(volume) => Some(volume),
            Phase::Open | Phase::Issued => None,
        });
        created.is_some_and(|volume| {
            !self.lost.contains(&volume) && retired_in(&volumes_in(&self.store), volume)
        })
    }
}

/// The fewest whole steps of one reconciler, each from a survey of the store as it then stands, that bring `from`
/// to a [`World::serving`] shard, or `None` when no sequence of [`FORWARD_DEPTH`] steps does. `known` holds the
/// answer for each form already searched.
fn forward(from: &World, known: &mut BTreeMap<Vec<u8>, Option<usize>>) -> Option<usize> {
    let start = from.form();
    if let Some(&answer) = known.get(&start) {
        return answer;
    }
    let mut seen = BTreeSet::from([start.clone()]);
    let mut queue = VecDeque::from([(from.fork(), 0)]);
    let mut answer = None;
    while let Some((world, depth)) = queue.pop_front() {
        if world.serving() {
            answer = Some(depth);
            break;
        }
        if depth == FORWARD_DEPTH {
            continue;
        }
        for step in world.surveyed(false) {
            if step == Step::Bump {
                continue;
            }
            let mut next = world.fork();
            let _ = perform(&step, next.store.clone(), &mut Direct(&mut next.made));
            if seen.insert(next.form()) {
                queue.push_back((next, depth + 1));
            }
        }
    }
    known.insert(start, answer);
    answer
}

fn tenure_text(tenure: &Target) -> String {
    let (generation, owner) = (tenure.generation.get(), tenure.owner.get());
    format!("g{generation}/h{owner}/E{}", tenure.attempts)
}

/// The step in short text.
fn show(step: &Step) -> String {
    match step {
        Step::Replacement(lost) => format!("replacement({})", lost.as_str()),
        Step::Create => "create".to_owned(),
        Step::Attach(volume, at) => format!("attach({} h{})", volume.as_str(), at.get()),
        Step::AddSpare(volume, _, tenure) => {
            format!("add_spare({} {})", volume.as_str(), tenure_text(tenure))
        }
        Step::Flip(tenure, spare) => format!("flip({} {})", spare.0.as_str(), tenure_text(tenure)),
        Step::Retire(volume) => format!("retire({})", volume.as_str()),
        Step::RetireSpare(volume, tenure) => {
            format!("retire_spare({} {})", volume.as_str(), tenure_text(tenure))
        }
        Step::Abandon(observed, volume, tenure) => {
            let attempt = observed.attempt;
            format!(
                "abandon({} attempt {attempt} {})",
                volume.as_str(),
                tenure_text(tenure)
            )
        }
        Step::Latch(request) => format!("latch(g{})", request.generation.get()),
        Step::Release(request) => format!("release(g{})", request.generation.get()),
        Step::Blind(volume) => format!("blind({})", volume.as_str()),
        Step::Bump => "bump".to_owned(),
    }
}

/// One stage of a history: the world behind the history's steps so far, the judge that watched them, and every
/// step that a survey of this stage or of an earlier one gave.
struct Stage {
    name: String,
    world: World,
    judge: Judge,
    steps: Vec<Step>,
    /// `own` holds, for each step of this stage's survey, its index in `steps`.
    own: Vec<usize>,
}

fn kind(step: &Step) -> &'static str {
    match step {
        Step::Replacement(_) => "replacement",
        Step::Create => "create",
        Step::Attach(..) => "attach",
        Step::AddSpare(..) => "add_spare",
        Step::Flip(..) => "flip",
        Step::Retire(_) => "retire",
        Step::RetireSpare(..) => "retire_spare",
        Step::Abandon(..) => "abandon",
        Step::Latch(_) => "latch",
        Step::Release(_) => "release",
        Step::Blind(_) => "blind",
        Step::Bump => "bump",
    }
}

/// A provider whose create reaches no answer, which leaves the receipt issued.
struct Silent;

impl Provider for Silent {
    fn create(&mut self, _token: &str, _layout: Layout) -> Result<VolumeId, CreateError> {
        Err(CreateError::Unknown)
    }
}

/// The stages of one history. The shard starts under its first volume, attached at the owner, which the listing
/// reads lost. Each word of `script` is the kind of the surveyed step the history makes next, or one of four
/// events: `issue` is a create whose provider call reaches no answer, `lose-created` is the listing reading the
/// receipt's created volume lost, `lose-active` is the listing reading the active volume lost, and `spare`
/// provisions a second volume for the shard, records its attach and names it spare.
fn history(script: &[&str], every: bool) -> Vec<Stage> {
    let store = Shared::new();
    let unspared = ShardRecord {
        spare: None,
        ..record()
    };
    let provisioner = Client::open(AsProvisioner(store.clone()), MemLog::default());
    let mut provisioner = Reconciler::new(provisioner.expect("the store opens"));
    provisioner
        .create_shard(unspared)
        .expect("the shard is created");
    let first = Client::open(AsReconciler(store.clone()), MemLog::default());
    let mut first = Reconciler::new(first.expect("the store opens"));
    let active = record().active;
    first
        .provision(active, layout())
        .expect("the first volume is provisioned");
    let attached = first.record_attach(active, host(OWNER), ERA);
    attached.expect("the first volume's attach is recorded");
    let judge = Rc::new(RefCell::new(Judge::new(&store)));
    let mut world = World {
        store,
        made: Made::default(),
        lost: vec![active],
    };
    let mut stages: Vec<Stage> = Vec::new();
    let mut name = String::from("lost");
    for word in script.iter().copied().map(Some).chain([None]) {
        let mut steps = stages.last().map(|stage| stage.steps.clone());
        let mut steps = steps.take().unwrap_or_default();
        let mut own = Vec::new();
        for step in world.surveyed(every) {
            if !steps.contains(&step) {
                steps.push(step.clone());
            }
            own.extend(steps.iter().position(|held| *held == step));
        }
        stages.push(Stage {
            name: name.clone(),
            world: world.fork(),
            judge: judge.borrow().clone(),
            steps,
            own,
        });
        let Some(word) = word else { break };
        match word {
            "issue" => {
                let issued = perform(&Step::Create, world.store.clone(), &mut Silent);
                assert!(issued.is_err(), "{name}: {issued:?}");
            }
            "lose-created" => {
                let receipt = receipt_in(&world.store).expect("a receipt stands");
                let Phase::Created(volume) = receipt.phase else {
                    panic!("{name}: {receipt:?}")
                };
                world.lost.push(volume);
            }
            "lose-active" => world.lost.push(shard_in(&world.store).active),
            "spare" => {
                let second = VolumeId::new("vol-0b").expect("the name is a volume id");
                let mut second_of = Reconciler::new(
                    Client::open(AsReconciler(world.store.clone()), MemLog::default())
                        .expect("the store opens"),
                );
                let provisioned = second_of.provision_for(shard(), second, layout());
                provisioned.expect("the second volume is provisioned");
                let attached = second_of.record_attach(second, host(SPARE), ERA);
                let attached = attached.expect("the second volume's attach is recorded");
                let tenure = Target::of(&shard_in(&world.store));
                let named = second_of.add_spare(shard(), tenure, &attached);
                named.expect("the second volume is named spare");
            }
            _ => {
                let surveyed = world.surveyed(false);
                let step = surveyed.iter().find(|step| kind(step) == word);
                let step = step.unwrap_or_else(|| panic!("{name}: no {word} in {surveyed:?}"));
                let done = world.whole(step, &judge);
                assert_eq!(done, Ok(()), "{name}: {step:?}");
            }
        }
        name = format!("{name} {word}");
        assert_eq!(judge.borrow().broken, None, "{name}");
    }
    stages
}

/// A script of steps in its own thread, as the scheduler holds it: the request it waits on, when it has one.
struct Worker {
    calls: Receiver<Message>,
    /// `None` once the worker is stopped.
    replies: Option<Sender<Reply>>,
    pending: Option<Message>,
    thread: JoinHandle<Vec<Result<(), String>>>,
}

impl Worker {
    fn start(script: Vec<Step>) -> Self {
        let (calls, taken) = channel();
        let (replies, answered) = channel();
        let thread = std::thread::spawn(move || {
            let proxy = Proxy::new(calls, answered).listing(listed());
            let steps = script.iter();
            steps
                .map(|step| perform(step, proxy.clone(), &mut proxy.clone()))
                .collect()
        });
        let mut worker = Self {
            calls: taken,
            replies: Some(replies),
            pending: None,
            thread,
        };
        worker.wait();
        worker
    }

    /// Waits for the worker's next request. The channel closes when its script returned, which leaves none.
    fn wait(&mut self) {
        self.pending = self.calls.recv().ok();
    }

    fn writes(&self) -> bool {
        matches!(self.pending, Some(Message::Write(..)))
    }

    /// Gives the pending request to the store, shows a committed write to the judge, and answers the worker. With
    /// `lose` a write's answer is an unknown outcome.
    fn serve(&mut self, world: &mut World, judge: &Rc<RefCell<Judge>>, lose: bool) {
        let call = self.pending.take().expect("the worker waits on a request");
        let reply = match call {
            Message::Read(key) => Reply::Read(world.store.read(&key)),
            Message::Write(key, write) => {
                let outcome = world.store.write(&key, &write);
                if matches!(outcome, Outcome::Committed(_)) {
                    judge.borrow_mut().commit(&world.store, &key);
                }
                Reply::Write(if lose { Outcome::Unknown } else { outcome })
            }
            Message::Call(token, _) => Reply::Call(Ok(world.made.volume(&token))),
            Message::Device(_) | Message::Done(_) => {
                unreachable!("a step sends store requests and provider creates only")
            }
        };
        let replies = self.replies.as_ref().expect("the worker is not stopped");
        replies.send(reply).expect("the worker takes the answer");
        self.wait();
    }

    /// Stops the worker: the store receives none of its requests from here on, and each of them ends as the
    /// [`Proxy`] ends a request whose answering thread is gone.
    fn stop(&mut self) {
        self.pending = None;
        self.replies = None;
        while self.calls.recv().is_ok() {}
    }

    fn returned(self) -> Vec<Result<(), String>> {
        self.thread.join().expect("the worker's script returns")
    }
}

/// One choice of the scheduler.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    /// The store receives the worker's pending request.
    Serve(usize),
    /// The store receives the worker's pending write and the worker reads an unknown outcome.
    Lose(usize),
    /// The worker stops ahead of its pending request.
    Stop(usize),
    /// A second reconciler runs whole the surveyed step of this index.
    Whole(usize),
}

/// The bounds of one race: the unknown outcomes and stops it may hold, and the whole surveyed steps it may place
/// between the workers' requests.
#[derive(Clone, Copy)]
struct Bound {
    /// The value of `every` in each [`World::surveyed`] call that gives a racing or a whole step.
    every: bool,
    faults: usize,
    wholes: usize,
    /// A `Serve`, `Lose` or `Stop` pick counts as a switch when it selects another worker than the last such pick
    /// and the previously selected worker still has a pending request. Each race permits at most `switches` such
    /// picks.
    switches: usize,
}

/// What one schedule showed.
struct Raced {
    told: String,
    broken: Option<String>,
    under_hold: Option<String>,
    /// The fewest whole steps from the schedule's end to a serving shard.
    forward: Option<usize>,
    /// [`World::rejected`] at the schedule's end.
    rejected: bool,
}

type Known = BTreeMap<Vec<u8>, Option<usize>>;

/// Runs one schedule of `scripts` from `stage`. `path` holds the picks made so far with the count of choices each
/// had; picks beyond it take the first choice and are appended. Behind the race each step that read an unknown
/// outcome or an unavailable store runs again whole, as its caller's retry.
fn race(
    stage: &Stage,
    scripts: &[Vec<Step>],
    bound: Bound,
    path: &mut Vec<(usize, usize)>,
    known: &mut Known,
) -> Raced {
    let mut world = stage.world.fork();
    let judge = Rc::new(RefCell::new(stage.judge.clone()));
    let mut workers: Vec<Worker> = scripts.iter().cloned().map(Worker::start).collect();
    let Bound {
        mut faults,
        mut wholes,
        mut switches,
        every,
    } = bound;
    let mut told = String::new();
    let mut last = None;
    let mut at = 0;
    loop {
        let mut choices = Vec::new();
        let held = last.filter(|&who: &usize| workers[who].pending.is_some());
        for (who, worker) in workers.iter().enumerate() {
            if worker.pending.is_none() || (switches == 0 && held.is_some_and(|held| held != who)) {
                continue;
            }
            choices.push(Pick::Serve(who));
            if faults > 0 && worker.writes() {
                choices.push(Pick::Lose(who));
            }
            if faults > 0 {
                choices.push(Pick::Stop(who));
            }
        }
        if choices.is_empty() {
            break;
        }
        let surveyed = match wholes {
            0 => Vec::new(),
            _ => world.surveyed(every),
        };
        choices.extend((0..surveyed.len()).map(Pick::Whole));
        if at == path.len() {
            path.push((0, choices.len()));
        }
        let pick = choices[path[at].0];
        at += 1;
        if let Pick::Serve(who) | Pick::Lose(who) | Pick::Stop(who) = pick {
            switches -= usize::from(held.is_some_and(|held| held != who));
            last = Some(who);
        }
        match pick {
            Pick::Serve(who) => {
                told.push_str(&format!("{who}"));
                workers[who].serve(&mut world, &judge, false);
            }
            Pick::Lose(who) => {
                faults -= 1;
                told.push_str(&format!(" lose{who} "));
                workers[who].serve(&mut world, &judge, true);
            }
            Pick::Stop(who) => {
                faults -= 1;
                told.push_str(&format!(" stop{who} "));
                workers[who].stop();
            }
            Pick::Whole(index) => {
                wholes -= 1;
                let done = world.whole(&surveyed[index], &judge);
                told.push_str(&format!(" [{} {done:?}] ", show(&surveyed[index])));
            }
        }
    }
    let results: Vec<_> = workers.into_iter().map(Worker::returned).collect();
    for (script, results) in scripts.iter().zip(&results) {
        for (step, result) in script.iter().zip(results) {
            let again = matches!(result, Err(told) if told.contains("Unknown") || told.contains("Unavailable"));
            if again {
                let done = world.whole(step, &judge);
                told.push_str(&format!(" again [{} {done:?}] ", show(step)));
            }
        }
    }
    told.push_str(&format!(" => {results:?}"));
    let broken = judge.borrow().broken.clone();
    let under_hold = judge.borrow().under_hold.clone();
    Raced {
        told,
        broken,
        under_hold,
        forward: forward(&world, known),
        rejected: world.rejected(),
    }
}

/// What every schedule of one race showed.
#[derive(Default)]
struct Explored {
    schedules: u64,
    broken: u64,
    first: Option<(String, String)>,
    /// `under_hold` counts the schedules with a [`Judge::under_hold`] write, and `flips_under_hold` those whose
    /// write was a flip.
    under_hold: u64,
    flips_under_hold: u64,
    /// `stuck` counts the schedules whose `forward` is `None`, and `rejected` those of them that end
    /// [`World::rejected`].
    stuck: u64,
    rejected: u64,
    /// The most whole steps a schedule's end needed to reach a serving shard.
    farthest: usize,
}

impl Explored {
    fn merge(&mut self, other: Self) {
        self.schedules += other.schedules;
        self.broken += other.broken;
        self.under_hold += other.under_hold;
        self.flips_under_hold += other.flips_under_hold;
        self.stuck += other.stuck;
        self.rejected += other.rejected;
        self.farthest = self.farthest.max(other.farthest);
        if self.first.is_none() {
            self.first = other.first;
        }
    }
}

/// Runs every schedule of `scripts` from `stage` within `bound`, depth first over the picks.
fn explore(stage: &Stage, scripts: &[Vec<Step>], bound: Bound, known: &mut Known) -> Explored {
    let label: Vec<String> = scripts.iter().flatten().map(show).collect();
    let label = format!("{:?} {label:?}", stage.name);
    let mut explored = Explored::default();
    let mut path = Vec::new();
    loop {
        let raced = race(stage, scripts, bound, &mut path, known);
        explored.schedules += 1;
        if let Some(write) = raced.under_hold {
            explored.under_hold += 1;
            explored.flips_under_hold += u64::from(write.starts_with("flip"));
        }
        if let Some(rule) = raced.broken {
            explored.broken += 1;
            let first = || (format!("{label}: {}", raced.told), rule);
            explored.first.get_or_insert_with(first);
        }
        match raced.forward {
            Some(steps) => explored.farthest = explored.farthest.max(steps),
            None => {
                explored.stuck += 1;
                explored.rejected += u64::from(raced.rejected);
            }
        }
        // The next schedule: the last pick that has a later choice takes it, and the picks after it are dropped.
        while let Some((pick, choices)) = path.pop() {
            if pick + 1 < choices {
                path.push((pick + 1, choices));
                break;
            }
        }
        if path.is_empty() {
            return explored;
        }
    }
}

/// The histories the races start from. The first handles the loss of the first volume whole and then the loss of
/// its replacement. The second leaves a receipt issued. The listing reads a replacement lost after its naming in
/// the third history and before its attach record in the fourth, and in each the next attempt replaces the lost
/// volume. The last three name a second volume spare beside a receipt's created volume, which a flip or a spare's
/// removal leaves outside the shard record's roles while a later replacement starts.
const HISTORIES: [&[&str]; 7] = [
    &[
        "replacement",
        "create",
        "attach",
        "add_spare",
        "flip",
        "retire",
        "lose-active",
        "replacement",
        "create",
        "attach",
        "add_spare",
        "flip",
        "retire",
    ],
    &["replacement", "issue", "create"],
    &[
        "replacement",
        "create",
        "attach",
        "add_spare",
        "lose-created",
        "abandon",
        "create",
        "attach",
        "add_spare",
        "flip",
        "retire",
    ],
    &[
        "replacement",
        "create",
        "lose-created",
        "abandon",
        "create",
        "attach",
        "add_spare",
        "flip",
    ],
    &[
        "spare",
        "replacement",
        "create",
        "flip",
        "retire",
        "retire",
        "lose-active",
        "replacement",
        "create",
        "attach",
        "add_spare",
        "flip",
        "retire",
    ],
    &[
        "spare",
        "replacement",
        "create",
        "flip",
        "attach",
        "add_spare",
        "lose-active",
    ],
    &[
        "replacement",
        "create",
        "attach",
        "add_spare",
        "flip",
        "retire",
        "spare",
        "lose-active",
    ],
];

/// One race: the history and its stage, the steps of that stage that race, one a worker, and the bound.
#[derive(Clone)]
struct Job {
    history: usize,
    stage: usize,
    steps: Vec<usize>,
    bound: Bound,
}

fn histories(every: bool) -> Vec<Vec<Stage>> {
    let scripts = HISTORIES.iter();
    scripts.map(|script| history(script, every)).collect()
}

/// Runs `jobs` on the host's processors and returns what all of them showed.
fn run(jobs: &[Job]) -> Explored {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let total = std::sync::Mutex::new(Explored::default());
    let threads = std::thread::available_parallelism().map_or(2, |count| count.get().max(4) - 2);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let held = [histories(false), histories(true)];
                let mut known = Known::new();
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(at) else { break };
                    let stage = &held[usize::from(job.bound.every)][job.history][job.stage];
                    let racing = job
                        .steps
                        .iter()
                        .map(|&step| vec![stage.steps[step].clone()]);
                    let scripts: Vec<Vec<Step>> = racing.collect();
                    let explored = explore(stage, &scripts, job.bound, &mut known);
                    total.lock().expect("no job panicked").merge(explored);
                }
            });
        }
    });
    total.into_inner().expect("no job panicked")
}

/// Every pair of steps of every stage of every history, a step beside itself included.
fn pairs(bound: Bound) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (history, stages) in histories(bound.every).iter().enumerate() {
        for (stage, held) in stages.iter().enumerate() {
            for one in 0..held.steps.len() {
                let others = one..held.steps.len();
                jobs.extend(others.map(|other| Job {
                    history,
                    stage,
                    steps: vec![one, other],
                    bound,
                }));
            }
        }
    }
    jobs
}

/// Every step of every stage of every history as the one worker of a race.
fn stalled(bound: Bound) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (history, stages) in histories(bound.every).iter().enumerate() {
        for (stage, held) in stages.iter().enumerate() {
            jobs.extend((0..held.steps.len()).map(|one| Job {
                history,
                stage,
                steps: vec![one],
                bound,
            }));
        }
    }
    jobs
}

/// Every three steps of each stage's own survey, a step beside itself included.
fn triples(bound: Bound) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (history, stages) in histories(bound.every).iter().enumerate() {
        for (stage, held) in stages.iter().enumerate() {
            for (at, &one) in held.own.iter().enumerate() {
                for (beyond, &other) in held.own.iter().enumerate().skip(at) {
                    let thirds = held.own.iter().skip(beyond);
                    jobs.extend(thirds.map(|&third| Job {
                        history,
                        stage,
                        steps: vec![one, other, third],
                        bound,
                    }));
                }
            }
        }
    }
    jobs
}

const WHOLE: Bound = Bound {
    every: true,
    faults: 0,
    wholes: 0,
    switches: usize::MAX,
};

/// Two steps of two reconcilers, in every order of their requests, break no rule. Each schedule's end reaches a
/// serving shard by whole steps, or holds a rejected replacement. Some schedule flips under a hold latched behind
/// the flip's receipt read, the window `Reconciler::unheld` states.
#[test]
fn every_pair_of_volume_steps_keeps_the_volume_rules_in_every_order_of_their_requests() {
    let explored = run(&pairs(WHOLE));
    assert_eq!(explored.broken, 0, "{:?}", explored.first);
    assert!(explored.stuck > 0 && explored.stuck == explored.rejected);
    assert!(explored.flips_under_hold > 0);
}

/// Without the steps a loop takes on an attachment mismatch or a correlated impairment, every schedule's end
/// reaches a serving shard by whole steps, and no shard write lands under a hold.
#[test]
fn the_steps_of_a_plain_loss_leave_every_schedule_a_way_to_a_serving_shard() {
    let plain = Bound {
        every: false,
        ..WHOLE
    };
    let mut explored = run(&pairs(plain));
    explored.merge(run(&stalled(Bound { wholes: 2, ..plain })));
    assert_eq!(explored.broken, 0, "{:?}", explored.first);
    assert_eq!((explored.stuck, explored.under_hold), (0, 0));
    assert!(explored.farthest > 0);
}

/// One step, with whole steps of a second reconciler placed between its requests, breaks no rule.
#[test]
fn a_stalled_volume_step_keeps_the_volume_rules_beside_whole_steps_of_a_second_reconciler() {
    let explored = run(&stalled(Bound { wholes: 2, ..WHOLE }));
    assert_eq!(explored.broken, 0, "{:?}", explored.first);
    assert_eq!(explored.stuck, explored.rejected);
}

/// Three steps of one stage's survey, with one switch between their workers, break no rule.
#[test]
fn every_three_volume_steps_keep_the_volume_rules_within_one_switch() {
    let explored = run(&triples(Bound {
        switches: 1,
        ..WHOLE
    }));
    assert_eq!(explored.broken, 0, "{:?}", explored.first);
}

/// A retired-state write that reads no shard record, raced against the flip to the same volume, breaks
/// ACTIVE-NOT-RETIRED or ACTIVATION-FENCE in some order of their requests.
#[test]
fn negative_control_a_retirement_that_reads_no_shard_record_breaks_a_volume_rule() {
    let stages = history(HISTORIES[0], true);
    let named = stages
        .iter()
        .find(|stage| stage.name.ends_with("add_spare"));
    let named = named.expect("the history names a spare");
    let flip = named.steps.iter().find(|step| kind(step) == "flip");
    let flip = flip
        .expect("the survey of a named spare gives the flip")
        .clone();
    let Step::Flip(_, (spare, _)) = flip else {
        panic!("{flip:?}")
    };
    let scripts = [vec![Step::Blind(spare)], vec![flip]];
    let explored = explore(named, &scripts, WHOLE, &mut Known::new());
    let (_, rule) = explored.first.expect("some order breaks a rule");
    assert!(rule.starts_with("ACTIV"), "{rule}");
}
