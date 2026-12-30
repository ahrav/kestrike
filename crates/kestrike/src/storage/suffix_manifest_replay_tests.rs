use super::*;
use crate::failover::planned::machine::{
    Certified, Deadline, Input, Planned, Position, Published, State as Stage, Step as Effect, Then,
    Writes, tests,
};
use crate::failover::planned::request::Kind as Request;
use crate::failover::records::{Host, ShardRecord};
use crate::storage::checkpoint::tests::{
    open_suffix_under_refused_bounds, suffix_step_under_refused_bounds,
};
use crate::storage::checkpoint::{self, SuffixBounds, WriteRefused};
use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
use crate::storage::recovery::GuardedLoad;
use crate::storage::recovery::checkpoint::SlotLoad;
use crate::storage::recovery::delta_replay::SuffixReport;
use crate::storage::store::{Key, Read};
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

struct Manifest {
    store: Shared,
    client: Client<Shared, MemLog>,
    read: Read<ShardRecord>,
    session: Session,
    set: PossiblyNamed,
    storage: Storage<TestPlatform>,
    bounds: SuffixBounds,
    opened: bool,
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

/// A store whose record names an empty checkpoint of session `names`, its client, and the session that the client's bump
/// of that record activates, behind the bumped record as the client read it.
pub(in crate::storage) fn activated(
    names: u64,
) -> (Shared, Client<Shared, MemLog>, Read<ShardRecord>, Session) {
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
    let bumped = client.bump(&original).unwrap();
    let read = bumped.committed().clone();
    let session = Session::activate(bumped).unwrap();
    (store, client, read, session)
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

    fn new(uncertified: u64) -> (Self, Vec<u8>) {
        let layout = replay_layout();
        let (store, client, read, session) = activated(SESSION - 2);
        let storage = attached(layout, &session);
        let named = read.value().checkpoint;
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
        };
        world.open(&[]).unwrap();
        assert!(world.opened);
        (world, empty_image(&layout, named.unwrap()))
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
        (self.read, self.opened) = (read, opened);
        Ok(())
    }

    fn publication_stands(&self) -> bool {
        let record = self.read.value();
        let own = (record.checkpoint).is_some_and(|named| named.session == self.session.get());
        let near = |log: &mut SuffixLog| log.head() - record.cut <= log.exit_reach();
        own && self.storage.with_suffix(near).unwrap()
    }

    fn suffix_step(&mut self) -> Result<(), String> {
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
        Ok(())
    }

    fn restart(&mut self, report: &SuffixReport) -> Result<(), String> {
        let record = self.read.value();
        let chain = record.ancestry.as_slice().iter();
        let ends: Vec<_> = chain
            .filter_map(|suffix| {
                let read = suffix.start.max(record.cut)..suffix.end;
                let tail = report.tails.iter().find(|tail| read.contains(&tail.lsn))?;
                Some((suffix.session, tail.lsn))
            })
            .collect();
        let bumped = self
            .client
            .bump(&self.read)
            .map_err(|error| format!("bump: {error:?}"))?;
        self.read = bumped.committed().clone();
        self.session = Session::activate(bumped).map_err(|error| format!("session: {error:?}"))?;
        let layout = *self.set.layout();
        self.storage = attached(layout, &self.session);
        self.set = PossiblyNamed::new(
            (shard(), self.session.get()),
            layout,
            self.read.value().checkpoint,
        );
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

    fn finish_certify(&mut self, end: u64) -> Result<Certified, String> {
        self.read = checkpoint::certify(
            &mut self.client,
            &mut self.set,
            (&self.read, self.session.target()),
            end,
        )
        .map_err(|error| format!("certify: {error:?}"))?;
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
    certified: Option<Certified>,
}

impl Drain {
    fn start(manifest: &Manifest) -> Result<Self, String> {
        let target = manifest.read.value().standby.ok_or("no standby")?;
        let request = tests::request(Request::Transfer { target }, 1_000, &manifest.session);
        let mut plan = Planned::requested(
            &request,
            &manifest.session,
            0,
            Deadline::new(1_000).unwrap(),
        )
        .map_err(|error| format!("request: {error:?}"))?;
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
            certified: None,
        })
    }

    fn seal(&mut self, manifest: &Manifest) -> Result<(), String> {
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
        expect(
            self.plan.step(Input::Suffix(manifest.position())),
            Effect::Wait,
        )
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

    fn withdraw(&mut self) -> Result<(), String> {
        let certified = self.certified.take().ok_or("no certify outcome")?;
        expect(self.plan.step(Input::Writes(Writes::Ended)), Effect::Wait)?;
        expect(
            self.plan.step(Input::Certified(certified)),
            Effect::Withdraw(Then::Transfer {
                target: self.target,
            }),
        )
    }
}

fn withdrawn(drain: &Option<Drain>) -> bool {
    (drain.as_ref()).is_some_and(|drain| drain.plan.state() == Stage::Withdrawn)
}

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
        routing(4),
    )
    .map_err(|error| format!("reader: {error:?}"))?;
    drive(&mut reader, image, |_| 0);
    Ok(Inline::load(reader))
}

fn compare_rows(
    manifest: &Manifest,
    image: &[u8],
    state: &Value,
    name: &str,
) -> Result<SuffixReport, String> {
    let record = manifest.read.value();
    let named = record.checkpoint.ok_or("no named checkpoint")?;
    let suffixes = match name {
        "base" => &[],
        _ => record.ancestry.as_slice(),
    };
    let named = (named, record.cut, suffixes);
    // The next tenure's reader makes the load of a `recover`, and an activation adds two to the session.
    let next = if name == "recovered" { 2 } else { 0 };
    let session = manifest.session.get() + next;
    let slot = loaded(image, manifest.set.layout(), named, session, load_limits(3))?;
    let GuardedLoad::Warm(entries) = slot.load() else {
        return Err("load refused".into());
    };
    if slot.damage.is_some()
        || !slot.installable()
        || slot.slot_withheld != 0
        || slot.suffix.withheld > 0
    {
        return Err("load has damage or withheld entries".into());
    }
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
    (actual == expected && entries.len() == expected.len())
        .then_some(slot.suffix)
        .ok_or_else(|| format!("loaded {name} differs"))
}

pub(super) fn replay((_, json, steps): (&str, &str, usize)) -> Result<usize, String> {
    let trace = parsed(json, "suffix", first_module())?;
    if trace["states"].as_array().map(Vec::len) != steps.checked_add(1) {
        return Err("fixture length".into());
    }
    let uncertified = trace["#meta"]["suffix"]["uncertified"]
        .as_u64()
        .ok_or("fixture uncertified limit")?;
    let (mut manifest, mut image) = Manifest::new(uncertified);
    let mut appender = Replay::new(Driver::Faithful, uncertified);
    let mut drain: Option<Drain> = None;
    let mut lost = false;
    let mut before = State::read(&trace, 0)?;
    manifest.agree(&trace["states"][0], &before)?;
    manifest.with_world(&mut image, |world| appender.logged(world, &before))?;
    for i in 1..=steps {
        let at = |error: String| format!("state {i}: {error}");
        let raw = &trace["states"][i];
        let (action, arguments) = declared(&trace, i).map_err(at)?;
        let after = State::read(&trace, i).map_err(at)?;
        let event = match action {
            "recover" if withdrawn(&drain) => "handoffRecover",
            _ => action,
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
                "stopMutations" => drain.as_mut().ok_or("no drain to seal")?.seal(&manifest)?,
                "certify" if drain.is_some() => drain.as_mut().unwrap().certify(&mut manifest)?,
                "transfer" => {
                    drain.as_mut().ok_or("no drain to withdraw")?.withdraw()?;
                    let _ = compare_rows(&manifest, &image, raw, "live")?;
                }
                "certify" | "extend" => manifest.suffix_step()?,
                "lose" if manifest.storage.with_suffix(|log| log.idle()).unwrap() => {
                    manifest.storage.with_suffix(|log| log.close()).unwrap();
                    lost = true;
                }
                "recover" if lost || withdrawn(&drain) => {
                    let report = compare_rows(&manifest, &image, raw, "recovered")?;
                    manifest.restart(&report)?;
                    if manifest.opened != (after.start + manifest.bounds.step == after.reserved) {
                        return Err("reservation of the successor".into());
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
                        let _ = compare_rows(&manifest, &image, raw, "base")?;
                        if let Some(drain) = &mut drain {
                            drain.published = Some(*manifest.read.value());
                        }
                    }
                }
            }
            manifest.agree(raw, &after)?;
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
    let rows: [(usize, &str, Edit); 8] = [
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
