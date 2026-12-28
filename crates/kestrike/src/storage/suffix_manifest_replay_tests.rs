use super::*;
use crate::failover::planned::machine::{
    Certified, Deadline, Input, Planned, Position, Published, State as Stage, Step as Effect, Then,
    tests,
};
use crate::failover::planned::request::Kind as Request;
use crate::failover::records::{Host, ShardRecord};
use crate::storage::checkpoint::tests::{
    land, open_suffix_under_refused_bounds, suffix_step_under_refused_bounds,
};
use crate::storage::checkpoint::{
    self, PossiblyNamed, StagedCheckpoint, SuffixBounds, WriteRefused,
};
use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
use crate::storage::recovery::checkpoint::Checkpoint;
use crate::storage::recovery::delta_replay::SuffixReport;
use crate::storage::recovery::{Capture, CaptureEpoch, SideCap};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, Read};
use crate::storage::store_tests::{client, record, seed_shard, stored};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{EngineBudget, Session, Storage};

pub(super) const TRACES: [(&str, &str, usize); 2] = [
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
];

struct Manifest {
    store: Shared,
    client: Client<Shared, MemLog>,
    read: Read<ShardRecord>,
    session: Session,
    set: PossiblyNamed,
    storage: Storage<TestPlatform>,
    bounds: SuffixBounds,
    capture: u32,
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

impl Manifest {
    fn new(uncertified: u64, image: &mut [u8]) -> Self {
        let store = Shared::new();
        let layout = replay_layout();
        seed_shard(
            &store,
            ShardRecord {
                standby: Some(Host::new(9).unwrap()),
                ..record()
            },
        );
        let mut client = client(&store);
        let original = client.read(Key::Shard(shard())).unwrap();
        let bumped = client.bump(&original).unwrap();
        let read = bumped.committed().clone();
        let session = Session::activate(bumped).unwrap();
        let storage = attached(layout, &session);
        let set = PossiblyNamed::new((shard(), session.get()), layout, None);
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
            capture: 0,
            opened: false,
        };
        world.publish(image, 0, &[]).unwrap();
        world.open(&[]).unwrap();
        assert!(world.opened);
        world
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

    fn publish(&mut self, image: &mut [u8], cut: u64, rows: &[CaptureEntry]) -> Result<(), String> {
        let epoch = CaptureEpoch::default();
        let mut capture = Capture::at_counter(u64::from(self.capture));
        let cap = SideCap {
            entries: 1,
            words: 1,
        };
        self.capture = capture.start((1, epoch), 1, 0, 1, true, cap).unwrap();
        capture.cut_at(cut);
        capture.advance(1).unwrap();
        let tenure = (shard(), self.session.get());
        let proof = capture.intact(tenure, epoch).unwrap();
        let checkpoint = Checkpoint {
            shard: shard(),
            session: tenure.1,
            capture: self.capture,
        };
        let mut stage = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut self.set,
            (checkpoint, rows),
            &EngineBudget::unlimited(),
        )
        .map_err(|error| format!("stage: {error:?}"))?;
        land(self.set.layout(), &mut stage, image);
        let own = (self.session.target(), self.read.value().checkpoint);
        self.read = checkpoint::publish(
            &mut self.client,
            &mut self.set,
            &self.read,
            own,
            (&proof, epoch),
            &mut stage,
        )
        .map_err(|error| format!("publish: {error:?}"))?;
        Ok(())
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
        expect(plan.step(Input::Clock(1)), Effect::Capture)?;
        Ok(Self {
            plan,
            target,
            published: None,
            certified: None,
        })
    }

    fn seal(&mut self, manifest: &Manifest) -> Result<(), String> {
        let record = self.published.take().ok_or("no Publish outcome")?;
        let published = Published::Acknowledged(record);
        expect(
            self.plan.step(Input::Published(published)),
            Effect::StopMutations,
        )?;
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
        expect(
            self.plan.step(Input::Certified(certified)),
            Effect::Withdraw(Then::Transfer {
                target: self.target,
            }),
        )
    }
}

fn compare_rows(
    manifest: &Manifest,
    image: &[u8],
    state: &Value,
    name: &str,
) -> Result<SuffixReport, String> {
    use crate::storage::checkpoint::SlotReader;
    use crate::storage::checkpoint::tests::{Inline, drive, load_limits};
    use crate::storage::recovery::GuardedLoad;
    use crate::storage::recovery::checkpoint_tests::routing;

    let record = manifest.read.value();
    let named = record.checkpoint.ok_or("no named checkpoint")?;
    let mut reader = SlotReader::new(
        Crc32c::detect(),
        manifest.set.layout(),
        shard(),
        (named, record.cut, record.ancestry.as_slice()),
        manifest.session.get(),
        (load_limits(3), &EngineBudget::unlimited()),
        routing(4),
    )
    .map_err(|error| format!("reader: {error:?}"))?;
    drive(&mut reader, image, |_| 0);
    let slot = Inline::load(reader);
    let GuardedLoad::Warm(entries) = slot.load() else {
        return Err("load refused".into());
    };
    if slot.damage.is_some()
        || !slot.installable()
        || slot.slot_withheld != 0
        || !slot.suffix.withheld.is_empty()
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

pub(super) fn replay((name, json, steps): (&str, &str, usize)) -> Result<usize, String> {
    let trace = parsed(json, "suffix", MODEL)?;
    if trace["states"].as_array().map(Vec::len) != steps.checked_add(1) {
        return Err("fixture length".into());
    }
    let uncertified = trace["#meta"]["suffix"]["uncertified"]
        .as_u64()
        .ok_or("fixture uncertified limit")?;
    let mut image = vec![UNWRITTEN; replay_layout().units as usize * IO_UNIT];
    let mut manifest = Manifest::new(uncertified, &mut image);
    let mut appender = Replay::new(Driver::Faithful, uncertified);
    let mut drain: Option<Drain> = None;
    let mut lost = false;
    let mut before = State::read(&trace, 0)?;
    manifest.agree(&trace["states"][0], &before)?;
    manifest
        .storage
        .with_suffix(|log| {
            appender.agree(
                &mut World {
                    log,
                    image: &mut image,
                },
                &before,
            )
        })
        .unwrap()?;
    for i in 1..=steps {
        let at = |error: String| format!("state {i}: {error}");
        let raw = &trace["states"][i];
        let (action, arguments) = declared(&trace, i).map_err(at)?;
        let after = State::read(&trace, i).map_err(at)?;
        if after.ev != action {
            return Err(at(format!("expected event {action}, got {}", after.ev)));
        }
        let mut effect = || -> Result<(), String> {
            if !manifest.opened {
                return Err("step behind a refused open".into());
            }
            match action {
                "publish" => {
                    let cut = manifest.storage.with_suffix(|log| log.seal_cut()).unwrap();
                    let rows = appender.entries.values().cloned().collect::<Vec<_>>();
                    manifest.publish(&mut image, cut, &rows)?;
                    let _ = compare_rows(&manifest, &image, raw, "base")?;
                    if let Some(drain) = &mut drain {
                        drain.published = Some(*manifest.read.value());
                    }
                }
                "stopFills" if name == "handoffSealed" && drain.is_none() => {
                    drain = Some(Drain::start(&manifest)?)
                }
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
                "recover" if lost => {
                    let report = compare_rows(&manifest, &image, raw, "recovered")?;
                    manifest.restart(&report)?;
                    if manifest.opened != (after.start + manifest.bounds.step == after.reserved) {
                        return Err("reservation of the successor".into());
                    }
                    appender.appended = 0;
                    lost = false;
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
                    manifest
                        .storage
                        .with_suffix(|log| {
                            appender.act(
                                &mut World {
                                    log,
                                    image: &mut image,
                                },
                                step,
                                (&before, &after),
                            )
                        })
                        .unwrap()?;
                }
            }
            manifest.agree(raw, &after)?;
            if !manifest.opened {
                let log = |log: &mut SuffixLog| (log.is_open(), log.head(), log.durable());
                let placed = manifest.storage.with_suffix(log).unwrap();
                let model = (after.start < after.reserved, after.lsn_head, after.durable);
                return (placed == model)
                    .then_some(())
                    .ok_or_else(|| "log of a refused open".into());
            }
            manifest
                .storage
                .with_suffix(|log| {
                    appender.agree(
                        &mut World {
                            log,
                            image: &mut image,
                        },
                        &after,
                    )
                })
                .unwrap()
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
    let failure =
        tests::with_plant(tests::Plant::TransferBeforeCertify, || replay(TRACES[0])).unwrap_err();
    assert!(
        failure.starts_with("state 15: expected Certify { end: 3 }, got Withdraw(Transfer"),
        "{failure}"
    );
}

#[test]
fn a_withdrawal_over_the_removal_pending_at_the_stop_disagrees_at_the_stop() {
    let failure =
        tests::with_plant(tests::Plant::PendingReadsSettled, || replay(TRACES[0])).unwrap_err();
    assert_eq!(failure, "state 13: expected Wait, got Certify { end: 2 }");
}

#[test]
fn an_altered_manifest_trace_fails_at_the_state_and_the_component_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(usize, &str, Edit); 6] = [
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
    ];
    for (at, error, edit) in rows {
        let (name, json, steps) = TRACES[at];
        let failure = replay((name, &altered(json, edit), steps)).unwrap_err();
        assert_eq!(failure, error, "{name}");
    }
}
