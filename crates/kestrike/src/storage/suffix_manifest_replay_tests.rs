use super::*;
use crate::failover::planned::machine::{
    Certified, Deadline, Input, Limits, Planned, Position, Published, State as Stage,
    Step as Effect, Then, Transferred, Writes, tests,
};
use crate::failover::planned::request::Kind as Request;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::Resume;
use crate::storage::checkpoint::tests::{
    open_suffix_under_refused_bounds, suffix_step_under_refused_bounds,
};
use crate::storage::checkpoint::{self, SuffixBounds, WriteRefused};
use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
use crate::storage::recovery::checkpoint::SlotLoad;
use crate::storage::recovery::delta::BlockHole;
use crate::storage::recovery::delta_replay::{Hole, SuffixReport};
use crate::storage::store::{Bumped, Key, Outgoing, Read, Version};
use crate::storage::store_tests::{client, seed_shard, stored};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{Session, Storage};

pub(super) const TRACES: [(&str, &str, usize); 4] = [
    (
        "handoffSealed",
        include_str!("suffix_replay_fixtures/handoffSealed.itf.json"),
        16,
    ),
    (
        "appenderWrap",
        include_str!("suffix_replay_fixtures/appenderWrap.itf.json"),
        18,
    ),
    (
        "handoffOnEarlierPublish",
        include_str!("suffix_replay_fixtures/handoffOnEarlierPublish.itf.json"),
        16,
    ),
    (
        "handoffPassUnderWay",
        include_str!("suffix_replay_fixtures/handoffPassUnderWay.itf.json"),
        16,
    ),
];

/// Three of the planned exits that [`RUNS`](super::RUNS) stops at their `stopFills`, each with its last step. The
/// fourth, `handoffLostDuringDrain`, is driven no further than that stop.
const EXITS: [(&str, usize); 3] = [
    ("handoffResumeAdmitsFill", 3),
    ("handoffCutDamageReported", 16),
    ("handoffCutExact", 15),
];

/// The deadline of a planned exit's request, which its owner receives at 0.
const DEADLINE: u32 = 1_000;

/// How the driver hands a tenure over: as the owner and its target do, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Handover {
    Faithful,
    /// A `transfer` withdraws the machine and writes no record.
    Unwritten,
    /// The record a `transfer` committed is read with a cut one above the one it holds.
    AnotherCut,
    /// A `recover` hands the reader each suffix as certified to its start.
    Uncertified,
    /// The report of a `recover` also says that the records which stand at LSN 2 pass the reader's bound.
    Crowded,
    /// The first append hands the log its record under another version than the one the replay holds.
    AnotherVersion,
}

struct Manifest {
    store: Shared,
    client: Client<Shared, MemLog>,
    read: Read<ShardRecord>,
    session: Session,
    set: PossiblyNamed,
    storage: Storage<TestPlatform>,
    bounds: SuffixBounds,
    opened: bool,
    /// The record's owner and standby by the driver's own succession, which the model has no value for: the target and
    /// none from the trace's `transfer` on.
    holders: (Host, Option<Host>),
    /// How far the stored `E` stands above the running tenure's: one from the trace's `transfer` to the target's fence.
    moved: u64,
}

fn attached(layout: Layout, session: &Session) -> Storage<TestPlatform> {
    let mut config = storage_config(4);
    crate::storage::owner_fixture::grow_prefix(&mut config.volume, layout.units);
    let storage = storage_from(
        &config,
        &index_config(&[4], (1, 1), 2),
        TestPlatform::heap(PAGE),
    );
    storage.set_attached_layout(layout).unwrap();
    storage
        .set_attached_pair((session.shard(), session.get()))
        .unwrap();
    storage.set_block_write(BlockWrite::Atomic).unwrap();
    storage
}

/// A store, its client, the shard record as the client's fence left it, and the session that the fence activated.
type Activated = (Shared, Client<Shared, MemLog>, Read<ShardRecord>, Session);

/// A store whose record names an empty checkpoint of session `names`, its client, and the session that the client's
/// fence of that record activates, behind the fenced record as the client read it.
pub(in crate::storage) fn activated(names: u64) -> Result<Activated, String> {
    let store = Shared::new();
    let (_, mut seeded, _) = tenure(0, &[]);
    let seeded = *read(&mut seeded).value();
    let earlier = seeded.checkpoint.map(|named| NamedCheckpoint {
        session: names,
        ..named
    });
    seed_shard(
        &store,
        ShardRecord {
            standby: Some(Host::new(9).unwrap()),
            checkpoint: earlier,
            ..seeded
        },
    );
    let mut client = client(&store);
    let original = client.read(Key::Shard(shard())).unwrap();
    let bumped = fence(&mut client, &original)?;
    let read = bumped.committed().clone();
    let session = Session::activate(bumped).unwrap();
    Ok((store, client, read, session))
}

/// Fences the record `read` for the next tenure, which moves its attempt alone.
fn fence(client: &mut Client<Shared, MemLog>, read: &Read<ShardRecord>) -> Result<Bumped, String> {
    let bumped = client
        .bump(read)
        .map_err(|error| format!("bump: {error:?}"))?;
    let record = *read.value();
    let fenced = ShardRecord {
        attempts: record.attempts + 1,
        ..record
    };
    match *bumped.committed().value() == fenced {
        true => Ok(bumped),
        false => Err("fenced record".into()),
    }
}

impl Manifest {
    fn with_world<T>(&mut self, image: &mut [u8], f: impl FnOnce(&mut World<'_>) -> T) -> T {
        let mut capture = self.storage.pool().capture_lock().unwrap();
        f(&mut World {
            capture: &mut capture,
            image,
            client: &mut self.client,
            possible: &mut self.set,
            own: self.session.target(),
        })
    }

    fn new(uncertified: u64) -> Result<(Self, Vec<u8>), String> {
        let layout = replay_layout();
        let (store, client, read, session) = activated(SESSION - 2)?;
        let storage = attached(layout, &session);
        let named = read.value().checkpoint;
        let holders = (read.value().owner, read.value().standby);
        let set = PossiblyNamed::new((shard(), session.get()), layout, named);
        let bounds = SuffixBounds {
            limits: replay_limits(uncertified),
            step: 3,
            margin: 1,
        };
        let mut world = Self {
            store,
            client,
            read,
            session,
            set,
            storage,
            bounds,
            opened: false,
            holders,
            moved: 0,
        };
        world.open(&[])?;
        assert!(world.opened);
        Ok((world, empty_image(&layout, named.unwrap())))
    }

    fn open(&mut self, ends: &[(u64, u64)]) -> Result<(), String> {
        let tenure = (self.read.clone(), self.session.target());
        let result = open_suffix_under_refused_bounds(
            &mut self.client,
            &mut self.set,
            tenure,
            (&self.storage, ends),
            self.bounds,
        )
        .0;
        let (read, opened) = match result {
            Ok((read, true)) => (read, true),
            Err(WriteRefused::Chain) => {
                let read = self.client.read(Key::Shard(shard()));
                (read.map_err(|error| format!("read: {error:?}"))?, false)
            }
            other => return Err(format!("open: {other:?}")),
        };
        if self.storage.with_suffix(|log| log.is_open()) != Ok(opened) {
            return Err("admission of the log".into());
        }
        (self.read, self.opened) = (read, opened);
        Ok(())
    }

    fn publication_stands(&self) -> bool {
        let record = self.read.value();
        let own = (record.checkpoint).is_some_and(|named| named.session == self.session.get());
        let near = |log: &mut SuffixLog| log.head() - record.cut <= log.exit_reach();
        own && self.storage.with_suffix(near).unwrap()
    }

    /// Holds a `step` to one write of the record, whose version is then `next`, as read and as stored.
    fn wrote_once(&self, next: Option<Version>, step: &str) -> Result<(), String> {
        let committed = Some(stored(&self.store).0);
        match (Some(self.read.version()), committed) == (next, next) {
            true => Ok(()),
            false => Err(format!("version behind {step}")),
        }
    }

    fn suffix_step(&mut self, step: &str) -> Result<(), String> {
        let next = self.read.version().next();
        let tenure = (self.read.clone(), self.session.target());
        let (read, signals) = suffix_step_under_refused_bounds(
            &mut self.client,
            &mut self.set,
            tenure,
            &self.storage,
            self.bounds,
        );
        self.read = read.map_err(|error| format!("suffix step: {error:?}"))?;
        signals.ok_or("suffix step sampled no attached log")?;
        self.wrote_once(next, step)
    }

    /// The write of the withdrawn owner's planned transfer over the record its certify committed, which moves the owner,
    /// the standby and the attempt alone.
    fn transfer(&mut self, target: Host, handover: Handover) -> Result<(), String> {
        let certified = *self.read.value();
        let outgoing = Outgoing::of(&self.session);
        let gate = StandbyGate::qualified();
        let written = (self.client).transfer(&gate, &self.read, &outgoing, target);
        let written = written.map_err(|error| format!("transfer: {error:?}"))?;
        self.read = written.committed().clone();
        let handed = ShardRecord {
            owner: target,
            standby: None,
            attempts: certified.attempts + 1,
            ..certified
        };
        let mut record = *self.read.value();
        record.cut += u64::from(handover == Handover::AnotherCut);
        for (member, stands) in [
            ("cut", record.cut == handed.cut),
            ("suffix chain", record.ancestry == handed.ancestry),
            ("record", record == handed),
        ] {
            if !stands {
                return Err(format!("transferred {member}"));
            }
        }
        Ok(())
    }

    /// Fences the stored record for the next tenure, which moves its attempt alone, and attaches a new storage under
    /// that tenure. The transfer's target reads the record through a client of its own, as the transfer committed it.
    fn activate(&mut self, target: bool) -> Result<(), String> {
        if target {
            self.client = client(&self.store);
            let read = self.client.read(Key::Shard(shard()));
            let read = read.map_err(|error| format!("read: {error:?}"))?;
            if read != self.read {
                return Err("record the target reads".into());
            }
            self.read = read;
        }
        let bumped = fence(&mut self.client, &self.read)?;
        self.read = bumped.committed().clone();
        self.session = Session::activate(bumped).map_err(|error| format!("session: {error:?}"))?;
        let layout = *self.set.layout();
        self.storage = attached(layout, &self.session);
        self.set = PossiblyNamed::new(
            (shard(), self.session.get()),
            layout,
            self.read.value().checkpoint,
        );
        self.opened = false;
        self.moved = 0;
        Ok(())
    }

    /// Opens the tenure's suffix behind a load that installs, with the ends that its report establishes.
    fn reopen(&mut self, report: &SuffixReport) -> Result<(), String> {
        let record = self.read.value();
        let chain = record.ancestry.as_slice().iter();
        let ends: Vec<_> = chain
            .filter_map(|suffix| {
                let read = suffix.start.max(record.cut)..suffix.end;
                let tail = report.tails.iter().find(|tail| read.contains(&tail.lsn))?;
                Some((suffix.session, tail.lsn))
            })
            .collect();
        self.open(&ends)
    }

    fn position(&self) -> Position {
        self.storage
            .with_suffix(|log| Position {
                pending: !log.idle(),
                durable: log.durable(),
                head: log.head(),
            })
            .unwrap()
    }

    /// Certifies through `end` by one write of the record, which a certify at the certified end makes as well.
    fn finish_certify(&mut self, end: u64) -> Result<Certified, String> {
        let next = self.read.version().next();
        self.read = checkpoint::certify(
            &mut self.client,
            &mut self.set,
            (&self.read, self.session.target()),
            end,
        )
        .map_err(|error| format!("certify: {error:?}"))?;
        self.wrote_once(next, "a certify")?;
        self.storage.with_suffix(|log| log.certified(end)).unwrap();
        let record = *self.read.value();
        Ok(Certified::Acknowledged {
            record,
            floor: checkpoint::settled_floor(&self.set, &record),
        })
    }

    fn agree(&self, raw: &Value, after: &State) -> Result<(), String> {
        let (version, record) = stored(&self.store);
        if version != self.read.version() || record != *self.read.value() {
            return Err("held read differs from the store".into());
        }
        if (record.owner, record.standby) != self.holders {
            return Err("record owner and standby".into());
        }
        if record.cut != field(raw, "cut").as_u64().ok_or("model cut")? {
            return Err("checkpoint cut".into());
        }
        if Some(record.checkpoint.is_some()) != field(raw, "named").as_bool() {
            return Err("checkpoint name".into());
        }
        let mut chain = field(raw, "chain")
            .as_array()
            .ok_or("model chain")?
            .iter()
            .map(|suffix| {
                Ok(Suffix {
                    session: session_of(suffix["session"].as_u64().ok_or("model suffix session")?),
                    start: suffix["start"].as_u64().ok_or("model suffix start")?,
                    certified: suffix["certified"]
                        .as_u64()
                        .ok_or("model suffix certified end")?,
                    end: suffix["end"].as_u64().ok_or("model suffix reserved end")?,
                })
            })
            .collect::<Result<Vec<_>, &str>>()?;
        let own = Suffix {
            session: session_of(after.session),
            start: after.start,
            certified: after.certified,
            end: after.reserved,
        };
        chain.extend(self.opened.then_some(own));
        if record.ancestry.as_slice() != chain {
            return Err("record suffix chain".into());
        }
        let tenures = (self.session.get(), 2 * u64::from(record.attempts));
        if tenures != (session_of(after.session), after.session + 2 * self.moved) {
            return Err("session and attempts".into());
        }
        Ok(())
    }
}

fn field<'a>(state: &'a Value, name: &str) -> &'a Value {
    &state[format!("suffixCase::suffix::{name}")]
}

fn expect(actual: Effect, expected: Effect) -> Result<(), String> {
    (actual == expected)
        .then_some(())
        .ok_or_else(|| format!("expected {expected:?}, got {actual:?}"))
}

struct Drain {
    plan: Planned,
    target: Host,
    published: Option<ShardRecord>,
    /// The end of a certify that the machine asked for at the stop and the driver has not carried out.
    asked: Option<u64>,
    certified: Option<Certified>,
}

impl Drain {
    fn start(manifest: &Manifest) -> Result<Self, String> {
        let target = manifest.read.value().standby.ok_or("no standby")?;
        let request = tests::request(Request::Transfer { target }, DEADLINE, &manifest.session);
        // The cap stands above the request's deadline, which then binds the machine.
        let mut plan = Planned::requested(
            &request,
            &manifest.session,
            0,
            Deadline::new(2 * u64::from(DEADLINE)).unwrap(),
        )
        .map_err(|error| format!("request: {error:?}"))?;
        // The target runs the owner's configuration, and its pair states so.
        let own = crate::storage::warm_sim::stated(&manifest.storage);
        let limits = Limits {
            own,
            host: target,
            stated: own,
        };
        expect(plan.step(Input::Limits(Some(limits))), Effect::Wait)?;
        expect(
            plan.step(Input::Record(*manifest.read.value())),
            Effect::StopFills,
        )?;
        if manifest.publication_stands() {
            plan = plan.standing();
        } else {
            expect(plan.step(Input::Clock(1)), Effect::Capture)?;
        }
        Ok(Self {
            plan,
            target,
            published: None,
            asked: None,
            certified: None,
        })
    }

    /// Stops mutations and seals. Over the position that the log then holds the machine asks for its certify at the head
    /// where the trace's stop, `after`, finds every block durable, and waits where one is pending.
    fn seal(&mut self, manifest: &Manifest, after: &State) -> Result<(), String> {
        let stop = match self.published.take() {
            Some(record) => Input::Published(Published::Acknowledged(record)),
            None if self.plan.skips_capture() => Input::Clock(1),
            None => return Err("no Publish outcome".into()),
        };
        expect(self.plan.step(stop), Effect::StopMutations)?;
        expect(self.plan.step(Input::Clock(2)), Effect::Seal)?;
        expect(
            self.plan.step(Input::Coverage {
                acknowledgeable: false,
            }),
            Effect::Wait,
        )?;
        manifest.storage.with_suffix(|log| log.seal_cut()).unwrap();
        let settled = after.pending.is_empty();
        self.asked = settled.then_some(after.lsn_head);
        let next = self
            .asked
            .map_or(Effect::Wait, |end| Effect::Certify { end });
        expect(self.plan.step(Input::Suffix(manifest.position())), next)
    }

    /// Takes the drain back to service at the request's deadline. The log and the record are told of nothing.
    fn resume(mut self) -> Result<(), String> {
        let deadline = u64::from(DEADLINE);
        if self.plan.deadline_at() != deadline {
            return Err("deadline of the machine".into());
        }
        let resumed = self.plan.step(Input::Clock(deadline));
        expect(resumed, Effect::Resume(Resume::Deadline))?;
        match self.plan.state() == Stage::Resumed(Resume::Deadline) {
            true => Ok(()),
            false => Err("state of the resumed machine".into()),
        }
    }

    fn certify(&mut self, manifest: &mut Manifest) -> Result<(), String> {
        let position = manifest.position();
        expect(
            self.plan.step(Input::Suffix(position)),
            Effect::Certify { end: position.head },
        )?;
        self.certified = Some(manifest.finish_certify(position.head)?);
        Ok(())
    }

    fn withdraw(&mut self, manifest: &mut Manifest) -> Result<(), String> {
        if let Some(end) = self.asked.take() {
            self.certified = Some(manifest.finish_certify(end)?);
        }
        let certified = self.certified.take().ok_or("no certify outcome")?;
        expect(self.plan.step(Input::Writes(Writes::Ended)), Effect::Wait)?;
        expect(
            self.plan.step(Input::Certified(certified)),
            Effect::Withdraw(Then::Transfer {
                target: self.target,
            }),
        )
    }

    /// Carries out the machine's certify where the stop asked for it, the withdrawal and the transfer's write.
    fn transfer(&mut self, manifest: &mut Manifest, handover: Handover) -> Result<(), String> {
        self.withdraw(manifest)?;
        if handover != Handover::Unwritten {
            manifest.transfer(self.target, handover)?;
        }
        (manifest.holders, manifest.moved) = ((self.target, None), 1);
        let written = Input::Transfer(Transferred::Acknowledged);
        expect(self.plan.step(written), Effect::Exit)
    }
}

fn transferred(drain: &Option<Drain>) -> bool {
    (drain.as_ref()).is_some_and(|drain| drain.plan.state() == Stage::Transferred)
}

/// The destinations among which [`loaded`]'s reader routes the entries.
pub(in crate::storage) const DESTINATIONS: usize = 4;

/// What the slot reader loads from `image`, a prefix of `layout`: the checkpoint that `named` names, with the suffixes
/// that stand beside it from its cut on, for a reader of `session` under `limits`.
pub(in crate::storage) fn loaded(
    image: &[u8],
    layout: &Layout,
    named: (NamedCheckpoint, u64, &[Suffix]),
    session: u64,
    limits: LoadLimits,
) -> Result<SlotLoad, String> {
    use crate::storage::checkpoint::SlotReader;
    use crate::storage::checkpoint::tests::{Inline, drive};
    use crate::storage::recovery::checkpoint_tests::routing;

    let mut reader = SlotReader::new(
        Crc32c::detect(),
        layout,
        shard(),
        named,
        session,
        (limits, &EngineBudget::unlimited()),
        routing(DESTINATIONS),
    )
    .map_err(|error| format!("reader: {error:?}"))?;
    drive(&mut reader, image, |_| 0);
    Ok(Inline::load(reader))
}

/// Compares the model's phase with those that the driver's state stands for. The machine has one state for the model's
/// `fillsStopped` and `published`, since the driver hands it a Publish's outcome at the stop of mutations.
fn phase(drain: &Option<Drain>, lost: bool, refused: bool, st: &State) -> Result<(), String> {
    let phases: &[&str] = match drain.as_ref().map(|drain| drain.plan.state()) {
        Some(Stage::FillsStopped) => &["fillsStopped", "published"],
        Some(Stage::Sealed) => &["sealed"],
        Some(Stage::Transferred) => &["transferred"],
        Some(_) => &[],
        None if lost => &["lost"],
        None if refused => &["refused"],
        None => &["serving"],
    };
    match phases.contains(&st.phase.as_str()) {
        true => Ok(()),
        false => Err("phase".into()),
    }
}

/// Loads the stored record's checkpoint, with its suffixes for every `name` but `base`, and compares the entries with
/// the model's set `name` and with those that `appender` holds under their ids. The load of a `recover` counts damage
/// exactly where the model reports it: one hole, at the model's first damaged block, whose payload fails its checksum,
/// with every other block read. It is refused for that hole alone, and every other load is whole. A load over suffixes
/// certified to their end reports no tail, and the one that reads them as certified to their start takes that hole for
/// its tail.
fn compare_rows(
    (manifest, appender): (&Manifest, &Replay),
    image: &[u8],
    state: &Value,
    name: &str,
    handover: Handover,
) -> Result<SlotLoad, String> {
    use crate::storage::checkpoint::tests::load_limits;
    use crate::storage::recovery::GuardedLoad;

    let record = manifest.read.value();
    let named = record.checkpoint.ok_or("no named checkpoint")?;
    let mut suffixes = match name {
        "base" => Vec::new(),
        _ => record.ancestry.as_slice().to_vec(),
    };
    let recovers = name == "recovered";
    let departs = recovers && handover == Handover::Uncertified;
    if departs {
        (suffixes.iter_mut()).for_each(|suffix| suffix.certified = suffix.start);
    }
    let certified = suffixes.iter().all(|suffix| suffix.certified == suffix.end);
    let named = (named, record.cut, &*suffixes);
    let session = manifest.session.get();
    let mut slot = loaded(image, manifest.set.layout(), named, session, load_limits(3))?;
    if recovers && handover == Handover::Crowded {
        slot.suffix.crowded = Some(2);
    }
    let region = field(state, "region").as_object().ok_or("model region")?;
    let damaged = (region.values()).filter(|block| block["damaged"] == true);
    let read = damaged.filter_map(|block| block["lsn"].as_u64().filter(|&lsn| lsn >= record.cut));
    let damage = field(state, "damage").as_bool().ok_or("model damage")?;
    let reported = recovers && damage;
    let report = &slot.suffix;
    let cause = BlockHole::Chunk;
    let hole = read.min().filter(|_| reported);
    let hole = Vec::from_iter(hole.map(|lsn| Hole { lsn, cause }));
    let tails: &[Hole] = if departs { &hole } else { &[] };
    if (certified || departs) && report.tails != tails {
        return Err(format!("tails {:?}", report.tails));
    }
    if reported == report.damage.is_empty() {
        return Err("damage".into());
    }
    if let Some(lsn) = report.crowded {
        return Err(format!("crowded at LSN {lsn}"));
    }
    let others = report.unread.len() + report.other.len();
    if report.damage != hole || others != 0 || slot.installable() == reported {
        let found = (&report.damage, &report.unread, &report.other);
        return Err(format!("holes {found:?}"));
    }
    if slot.damage.is_some() || slot.slot_withheld != 0 || slot.suffix.withheld > 0 {
        return Err("load has slot damage or withheld entries".into());
    }
    let GuardedLoad::Warm(entries) = slot.load() else {
        return Err("load refused".into());
    };
    let actual: BTreeSet<_> = entries
        .iter()
        .map(|entry| {
            (
                entry.key,
                (entry.allocation >> 32) + 1,
                delta::span(entry.extents[0]).0,
            )
        })
        .collect();
    let expected = field(state, name)
        .as_array()
        .ok_or("model entries")?
        .iter()
        .map(|entry| {
            let key = entry["key"]
                .as_u64()
                .and_then(|key| u8::try_from(key).ok())
                .ok_or("model key")?;
            let id = entry["id"].as_u64().ok_or("model id")?;
            let unit = entry["unit"].as_u64().ok_or("model unit")?;
            Ok(([key; 32], id, unit))
        })
        .collect::<Result<BTreeSet<_>, &str>>()?;
    let appended =
        |entry: &CaptureEntry| appender.entries.get(&((entry.allocation >> 32) + 1)) == Some(entry);
    (actual == expected && entries.len() == expected.len() && entries.iter().all(appended))
        .then_some(slot)
        .ok_or_else(|| format!("loaded {name} differs"))
}

pub(super) fn replay(trace: (&str, &str, usize)) -> Result<usize, String> {
    driven(trace, Handover::Faithful)
}

fn driven((_, json, steps): (&str, &str, usize), handover: Handover) -> Result<usize, String> {
    let trace = parsed(json, "suffix", first_module())?;
    if trace["states"].as_array().map(Vec::len) != steps.checked_add(1) {
        return Err("fixture length".into());
    }
    let uncertified = trace["#meta"]["suffix"]["uncertified"]
        .as_u64()
        .ok_or("fixture uncertified limit")?;
    let (mut manifest, mut image) =
        Manifest::new(uncertified).map_err(|error| format!("state 0: {error}"))?;
    let written = match handover {
        Handover::AnotherVersion => Driver::AnotherVersion(0),
        _ => Driver::Faithful,
    };
    let mut appender = Replay::new(written, uncertified);
    let mut drain: Option<Drain> = None;
    let (mut lost, mut refused) = (false, false);
    let mut ahead = 0;
    let mut before = State::read(&trace, 0)?;
    manifest.agree(&trace["states"][0], &before)?;
    manifest.with_world(&mut image, |world| appender.logged(world, &before))?;
    phase(&drain, lost, refused, &before).map_err(|error| format!("state 0: {error}"))?;
    for i in 1..=steps {
        let at = |error: String| format!("state {i}: {error}");
        let raw = &trace["states"][i];
        let (action, arguments) = declared(&trace, i).map_err(at)?;
        let mut after = State::read(&trace, i).map_err(at)?;
        let target = action == "recover" && transferred(&drain);
        // The transfer's write raises `E` once and the target's fence once more, where the model raises its session at
        // the recovery alone.
        ahead += if target { 2 } else { 0 };
        after.session += ahead;
        let event = match target {
            true => "handoffRecover",
            false => action,
        };
        if after.ev != event {
            return Err(at(format!("expected event {event}, got {}", after.ev)));
        }
        let mut effect = || -> Result<(), String> {
            if !manifest.opened {
                return Err("step behind a refused open".into());
            }
            match action {
                "stopFills" if drain.is_none() => drain = Some(Drain::start(&manifest)?),
                "stopMutations" => {
                    let drain = drain.as_mut().ok_or("no drain to seal")?;
                    drain.seal(&manifest, &after)?;
                }
                "resumeDrain" => drain.take().ok_or("no drain to resume")?.resume()?,
                "certify" if let Some(drain) = &mut drain => match drain.plan.state() {
                    Stage::Sealed => drain.certify(&mut manifest)?,
                    // The owner's elective step is `suffix_step`. Behind its bounds check that step also extends the
                    // reserved end, in the same write.
                    _ => drop(manifest.finish_certify(manifest.position().durable)?),
                },
                "transfer" => {
                    let drain = drain.as_mut().ok_or("no drain to withdraw")?;
                    drain.transfer(&mut manifest, handover)?;
                    let _ = compare_rows((&manifest, &appender), &image, raw, "live", handover)?;
                }
                "corrupt" => {
                    let unit = arguments.parse::<usize>().ok();
                    let unit = unit.filter(|&unit| unit < BLOCKS as usize);
                    let unit = unit.ok_or("corrupt unit")?;
                    let first = image.len() / IO_UNIT - BLOCKS as usize;
                    image[(first + unit) * IO_UNIT + IO_UNIT / 2] ^= 1;
                }
                "certify" => manifest.suffix_step("a certify")?,
                "extend" => manifest.suffix_step("an extend")?,
                "lose" if manifest.storage.with_suffix(|log| log.idle()).unwrap() => {
                    let closes = |log: &mut SuffixLog| {
                        log.close();
                        !log.is_open()
                    };
                    if manifest.storage.with_suffix(closes) != Ok(true) {
                        return Err("log of a lost tenure".into());
                    }
                    lost = true;
                }
                "recover" if lost || target => {
                    manifest.activate(target)?;
                    let held = (&manifest, &appender);
                    let load = compare_rows(held, &image, raw, "recovered", handover)?;
                    refused = !load.installable();
                    if !refused {
                        manifest.reopen(&load.suffix)?;
                        let admitted = after.start + manifest.bounds.step == after.reserved;
                        if manifest.opened != admitted {
                            return Err("reservation of the successor".into());
                        }
                    }
                    appender.appended = 0;
                    (drain, lost) = (None, false);
                }
                _ => {
                    let admitted = drain.as_ref().is_none_or(|drain| match drain.plan.state() {
                        Stage::FillsStopped => true,
                        Stage::Sealed => action == "complete",
                        _ => false,
                    });
                    if lost || !admitted {
                        return Err("append or medium step outside the traced window".into());
                    }
                    let step = Step::parse(action, arguments, &raw["mbt::nondetPicks"])
                        .ok_or("unsupported action or arguments")?;
                    manifest.with_world(&mut image, |world| {
                        appender.act(world, step, (&before, &after))
                    })?;
                    if matches!(action, "publish" | "publishPass") {
                        manifest.read = read(&mut manifest.client);
                        let held = (&manifest, &appender);
                        let _ = compare_rows(held, &image, raw, "base", handover)?;
                        if let Some(drain) = &mut drain {
                            drain.published = Some(*manifest.read.value());
                        }
                    }
                }
            }
            manifest.agree(raw, &after)?;
            phase(&drain, lost, refused, &after)?;
            if refused || !manifest.opened {
                manifest.with_world(&mut image, |world| appender.landed_units(world, &after))?;
            }
            if refused {
                let live = field(raw, "live").as_array().map(Vec::len);
                if live != Some(0) || *field(raw, "owed") != 0 {
                    return Err("live set or ends of a refused load".into());
                }
                // The driver opens no log behind such a load. The closed one is its premise, and the model's positions,
                // reservation and capacity have no counterpart.
                let closed = manifest.storage.with_suffix(|log| !log.is_open());
                return (closed == Ok(true))
                    .then_some(())
                    .ok_or_else(|| "log behind a refused load".into());
            }
            if !manifest.opened {
                let log = |log: &mut SuffixLog| (log.is_open(), log.head(), log.durable());
                let placed = manifest.storage.with_suffix(log).unwrap();
                let model = (false, after.lsn_head, after.durable);
                return (placed == model)
                    .then_some(())
                    .ok_or_else(|| "log of a refused open".into());
            }
            manifest.with_world(&mut image, |world| appender.logged(world, &after))
        };
        effect().map_err(at)?;
        before = after;
    }
    if manifest.opened {
        let read = |world: &mut World<'_>| appender.drained(world, before);
        let read = manifest.with_world(&mut image, read);
        read.map_err(|error| format!("state {steps}: {error}"))?;
    }
    Ok(steps)
}

#[test]
fn manifest_traces_replay_through_their_last_state() {
    for trace in TRACES {
        replay(trace).unwrap_or_else(|error| panic!("{}: {error}", trace.0));
    }
}

#[test]
fn withdrawal_instead_of_certification_disagrees_before_transfer() {
    let drained = "state 14: expected Certify { end: 3 }, got Withdraw(Transfer";
    for (at, expected) in [
        (
            0,
            "state 15: expected Certify { end: 3 }, got Withdraw(Transfer",
        ),
        (2, drained),
        (3, drained),
    ] {
        let planted = || replay(TRACES[at]);
        let failure = tests::with_plant(tests::Plant::TransferBeforeCertify, planted).unwrap_err();
        assert!(failure.starts_with(expected), "{}: {failure}", TRACES[at].0);
    }
}

#[test]
fn a_withdrawal_over_the_removal_pending_at_the_stop_disagrees_at_the_stop() {
    let stopped = "state 12: expected Wait, got Certify { end: 2 }";
    for (at, expected) in [
        (0, "state 13: expected Wait, got Certify { end: 2 }"),
        (2, stopped),
        (3, stopped),
    ] {
        let planted = || replay(TRACES[at]);
        let failure = tests::with_plant(tests::Plant::PendingReadsSettled, planted).unwrap_err();
        assert_eq!(failure, expected, "{}", TRACES[at].0);
    }
}

#[test]
fn an_altered_manifest_trace_fails_at_the_state_and_the_component_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(usize, &str, Edit); 9] = [
        (2, "state 16: region unit 0", |trace| {
            *region(trace, 16, 0) = region(trace, 16, 3).clone();
        }),
        (1, "state 8: checkpoint cut", |trace| {
            *var(trace, 8, "cut") = int(1);
        }),
        (1, "state 8: checkpoint name", |trace| {
            *var(trace, 8, "named") = false.into();
        }),
        (1, "state 8: loaded base differs", |trace| {
            var(trace, 8, "base")["#set"][0]["id"] = int(3);
        }),
        (1, "state 18: loaded recovered differs", |trace| {
            var(trace, 18, "recovered")["#set"][0]["unit"] = int(3);
        }),
        (1, "state 18: record suffix chain", |trace| {
            var(trace, 18, "chain")[1]["certified"] = int(4);
        }),
        (0, "state 16: loaded live differs", |trace| {
            var(trace, 16, "live")["#set"][0]["key"] = int(1);
        }),
        (2, "state 15: loaded live differs", |trace| {
            var(trace, 15, "live")["#set"][0]["id"] = int(1);
        }),
        (3, "state 11: loaded base differs", |trace| {
            var(trace, 11, "base")["#set"][0]["id"] = int(2);
        }),
    ];
    for (at, error, edit) in rows {
        let (name, json, steps) = TRACES[at];
        let failure = replay((name, &altered(json, edit), steps)).unwrap_err();
        assert_eq!(failure, error, "{name}");
    }
}

fn exit(name: &str, handover: Handover, edit: impl FnOnce(&mut Value)) -> Result<usize, String> {
    let run = run(name);
    driven((run.name, &altered(run.json, edit), run.steps), handover)
}

#[test]
fn planned_exits_replay_through_a_resume_a_whole_suffix_and_a_damaged_one() {
    for (name, steps) in EXITS {
        let run = run(name);
        assert_eq!(replay((name, run.json, run.steps)), Ok(steps), "{name}");
    }
}

#[test]
fn a_departed_exit_fails_at_the_resume_the_transfer_and_the_damaged_load() {
    let ignored = || exit("handoffResumeAdmitsFill", Handover::Faithful, |_| {});
    let drained = tests::with_plant(tests::Plant::DeadlineIgnored, ignored);
    let waits = "state 2: expected Resume(Deadline), got Wait";
    assert_eq!(drained.unwrap_err(), waits);
    let unwritten = exit("handoffCutExact", Handover::Unwritten, |_| {});
    assert_eq!(unwritten.unwrap_err(), "state 14: record owner and standby");
    let moved = exit("handoffCutExact", Handover::AnotherCut, |_| {});
    assert_eq!(moved.unwrap_err(), "state 14: transferred cut");
    let uncertified = exit("handoffCutDamageReported", Handover::Uncertified, |_| {});
    assert_eq!(uncertified.unwrap_err(), "state 16: damage");
    let whole = |trace: &mut Value| region(trace, 16, 2)["damaged"] = false.into();
    let untailed = exit("handoffCutDamageReported", Handover::Uncertified, whole);
    let tail = "state 16: tails [Hole { lsn: 2, cause: Chunk }]";
    assert_eq!(untailed.unwrap_err(), tail);
    let crowded = exit("handoffCutDamageReported", Handover::Crowded, |_| {});
    assert_eq!(crowded.unwrap_err(), "state 16: crowded at LSN 2");
    let another = exit("handoffResumeAdmitsFill", Handover::AnotherVersion, |_| {});
    let unread = "state 3: block 0 left unread: front block";
    assert_eq!(another.unwrap_err(), unread);
}

#[test]
fn an_altered_exit_trace_fails_at_the_state_and_the_component_it_changes() {
    type Edit = fn(&mut Value);
    const WAITED: &str = "state 13: expected Wait, got Certify { end: 3 }";
    const HOLE: &str = "state 16: holes ([Hole { lsn: 2, cause: Chunk }], [], [])";
    const REFUSED: &str = "state 16: live set or ends of a refused load";
    let (exact, reported) = ("handoffCutExact", "handoffCutDamageReported");
    let rows: [(&str, &str, Edit); 25] = [
        (
            "handoffResumeAdmitsFill",
            "state 1: region unit 3",
            |trace| {
                region(trace, 1, 3)["damaged"] = true.into();
            },
        ),
        (
            "handoffResumeAdmitsFill",
            "state 1: region unit 3",
            |trace| {
                region(trace, 1, 3)["command"] = int(0);
            },
        ),
        (exact, "state 11: region unit 2", |trace| {
            region(trace, 11, 2)["command"] = int(1);
        }),
        (exact, "state 15: model damage", |trace| {
            *var(trace, 15, "damage") = "false".into();
        }),
        (reported, "state 15: corrupt unit", |trace| {
            trace["#meta"]["suffix"]["recipe"][14] = "corrupt(4)".into();
        }),
        (reported, "state 15: region unit 2", |trace| {
            region(trace, 15, 2)["session"] = int(4);
        }),
        ("handoffResumeAdmitsFill", "state 0: phase", |trace| {
            *var(trace, 0, "phase") = "lost".into();
        }),
        ("handoffResumeAdmitsFill", "state 1: phase", |trace| {
            *var(trace, 1, "phase") = "serving".into();
        }),
        ("handoffResumeAdmitsFill", "state 2: phase", |trace| {
            *var(trace, 2, "phase") = "fillsStopped".into();
        }),
        (exact, "state 13: phase", |trace| {
            *var(trace, 13, "phase") = "published".into();
        }),
        (exact, WAITED, |trace| {
            *var(trace, 13, "pending") = var(trace, 10, "pending").clone();
        }),
        (exact, "state 14: phase", |trace| {
            *var(trace, 14, "phase") = "sealed".into();
        }),
        (exact, "state 15: reservation of the successor", |trace| {
            *var(trace, 15, "reserved") = int(5);
        }),
        (exact, "state 15: record suffix chain", |trace| {
            *var(trace, 15, "session") = int(2);
        }),
        (exact, "state 15: damage", |trace| {
            *var(trace, 15, "damage") = true.into();
        }),
        (exact, "state 15: capacity", |trace| {
            *var(trace, 15, "capacity") = int(7);
        }),
        (reported, "state 15: region unit 2", |trace| {
            region(trace, 15, 2)["damaged"] = false.into();
        }),
        (reported, "state 16: damage", |trace| {
            *var(trace, 16, "damage") = false.into();
        }),
        (reported, HOLE, |trace| {
            region(trace, 16, 2)["damaged"] = false.into();
        }),
        (reported, "state 16: loaded recovered differs", |trace| {
            *var(trace, 16, "recovered") = var(trace, 15, "live").clone();
        }),
        (reported, REFUSED, |trace| {
            *var(trace, 16, "live") = var(trace, 16, "recovered").clone();
        }),
        (reported, REFUSED, |trace| {
            *var(trace, 16, "owed") = int(1);
        }),
        (reported, "state 16: region unit 0", |trace| {
            *region(trace, 16, 0) = region(trace, 16, 3).clone();
        }),
        (reported, "state 16: session and attempts", |trace| {
            *var(trace, 16, "session") = int(5);
        }),
        (reported, "state 16: phase", |trace| {
            *var(trace, 16, "phase") = "serving".into();
        }),
    ];
    for (name, error, edit) in rows {
        let failure = exit(name, Handover::Faithful, edit).unwrap_err();
        assert_eq!(failure, error, "{name}");
    }
}
