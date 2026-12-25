use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use super::super::cell::channel::Replied;
use super::super::cell::exercise::{Ended, end_record, record_name, start_record};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Header, Ledger, Line};
use super::super::cell::measure::{Device, Stopped};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::record::{Binding as Step, IDENTITY, identity};
use super::super::cell::rules::{Answer, Case, Composition, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::ops::Plant;
use super::ops_tests::{bytes, fill, get, hit, invalidate, replied, served};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, SEED, record, rig, shape, shard_record, tenured_by};
use super::replace::{GENERATION, Given, Listed, Played, SETTLE_US, Spare, acted};
use super::sizing::Pattern;
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::failover::attachments::Unlisted;
use crate::failover::loss::{CreateError, Health, ListedLayout, Provider, Receipt};
use crate::failover::reconcile::Settle;
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{
    CoveragePage, Layout, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::restart::LocalSource;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Key, StoreError};

const SPARE: &str = "vol-0fedcba9876543210";
const NODES: (&str, &str) = ("nvme1n1", "nvme2n1");

struct Cell {
    setup: Setup,
    base: Base,
    host: (String, String),
}

fn serial(volume: &str) -> String {
    crate::bind::serial_of(volume).unwrap()
}

impl Cell {
    fn new() -> Self {
        let setup = owner_setup();
        let host = setup.host().shown_instance_and_boot().unwrap();
        let base = Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            device: PathBuf::from("/dev").join(NODES.1),
            bytes: shape().bytes,
            state: setup.state.clone(),
            limit_s: 160,
            wc_manifest: PathBuf::new(),
            launch: None,
        };
        let cell = Self { setup, base, host };
        let line = identity(&cell.base, &serial(&cell.ahead_volume()), NODES.0);
        state::publish(&cell.base.state, IDENTITY, line.as_bytes()).unwrap();
        cell
    }

    fn ahead_volume(&self) -> String {
        owner_records(&self.setup).binding.volume
    }

    fn lodge(&self, kind: &str, ordinal: u64, line: String) {
        let name = record_name(kind, ordinal);
        state::publish(&self.base.state, &name, line.as_bytes()).unwrap();
    }

    fn started(&self, ordinal: u64) {
        let clocks = (1_000_000, None, None);
        let line = start_record(&self.base, ordinal, &self.host.1, clocks, true);
        self.lodge("start", ordinal, line);
    }

    fn ended(&self, ordinal: u64, tenured: &Tenured) {
        let clean = tenured.open != Opened::Refused && tenured.stopped == Stopped::Clean;
        let ended = match clean {
            true => Ended::Clean,
            false => Ended::Failed,
        };
        self.lodge("end", ordinal, end_record(&self.base, ordinal, ended));
    }

    fn served(
        &self,
        (rig, doubled): (&mut Sim<'_>, &mut Doubled),
        run: Run<'_>,
        requests: &[Request],
    ) -> (Tenured, Vec<Replied>) {
        let ordinal = run.ordinal;
        self.started(ordinal);
        let plant = Plant::default();
        let (tenured, replies) = served((rig, doubled, &self.setup), run, plant, requests);
        self.ended(ordinal, &tenured);
        (tenured, replied(&replies))
    }

    fn handed_back(&self) {
        std::fs::remove_file(self.base.state.join("mappings")).unwrap();
    }

    fn presented(&self, volume: &str) {
        let mut mappings = crate::bind::mappings_tests::sample(None);
        let nvme = mappings.nvme.as_mut().unwrap();
        (nvme.volume, nvme.serial) = (volume.to_owned(), serial(volume));
        mappings.write(&self.base.state.join("mappings")).unwrap();
    }

    fn binding(&self, volume: &str) -> Binding {
        Binding {
            volume: volume.to_owned(),
            ..owner_records(&self.setup).binding
        }
    }

    fn local(&self, volume: &str) -> LocalRecord {
        let own = crate::failover::fresh::tests::own();
        LocalRecord::fresh(self.binding(volume), own.key, || Some(own.exhid.bytes())).unwrap()
    }

    fn on(&self, volume: &str, ordinal: u64) -> Run<'_> {
        Run {
            local: Some(FreshRecords {
                binding: self.binding(volume),
                ..owner_records(&self.setup)
            }),
            ..Run::of(ordinal)
        }
    }
}

fn spare_device(cell: &Cell) -> Device {
    Device {
        serial: serial(SPARE),
        namespace: NODES.1.to_owned(),
        size: shape().bytes + (1 << 20),
        step: Step::Bind,
        bound: None,
        resolved: None,
        boot: cell.host.1.clone(),
    }
}

fn stepping() -> impl FnMut() -> Option<u64> {
    let mut now = 5_000_000;
    move || {
        now += SETTLE_US;
        Some(now)
    }
}

fn faithful(volumes: (VolumeId, VolumeId), units: u64) -> Result<Played<Spare>, String> {
    Played::timed(volumes, units, &mut stepping(), &mut |_| {})
}

fn act_given<P: Provider>(
    cell: &mut Cell,
    (device, local): (&Device, &LocalRecord),
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Result<Played<P>, String>,
) -> Result<Value, String> {
    let given = Given {
        base: &cell.base,
        host: (&cell.host.0, &cell.host.1),
        device,
        local,
    };
    acted(&mut cell.setup.lock, &given, play)
}

fn act_with<P: Provider>(
    cell: &mut Cell,
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Result<Played<P>, String>,
) -> Result<Value, String> {
    let (device, local) = (spare_device(cell), cell.local(SPARE));
    act_given(cell, (&device, &local), play)
}

fn act(cell: &mut Cell) -> Result<Value, String> {
    act_with(cell, faithful)
}

fn held(cell: &Cell) -> BTreeMap<String, Vec<u8>> {
    let state = &cell.base.state;
    let (mut held, mut dirs) = (BTreeMap::new(), vec![state.clone()]);
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().map(Result::unwrap) {
            let (path, kind) = (entry.path(), entry.file_type().unwrap());
            let name = path.strip_prefix(state).unwrap().display().to_string();
            if kind.is_dir() {
                held.insert(format!("{name}/"), Vec::new());
                dirs.push(path);
            } else if kind.is_file() && entry.file_name() != "watermark" {
                held.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    held
}

fn stored<R: crate::storage::store::Tracked>(cell: &Cell, key: Key) -> Result<R, StoreError> {
    let (mut client, _) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    client
        .read::<R>(key)
        .map(crate::storage::store::Read::into_value)
}

fn acts() -> Acts {
    Acts::new(SEED, shape().keys, shape().classes.clone(), &[3, 1]).unwrap()
}

fn counted(acts: &Acts) -> Pattern {
    let count = |op| acts.steps().filter(|act| act.op == op).count() as u64;
    Pattern {
        fills: count(Op::Fill),
        invalidations: count(Op::Invalidate),
    }
}

fn requests(acts: &Acts) -> Vec<Request> {
    let asked = |act: super::super::cell::pattern::Act| Request {
        op: act.op,
        key: act.key,
        version: act.version,
        class: acts.class(act.key),
    };
    acts.steps().map(asked).collect()
}

fn gets(acts: &Acts) -> Vec<Request> {
    (0..acts.keys)
        .map(|key| get(key, acts.class(key)))
        .collect()
}

fn ledger(acts: &Acts, session: u64) -> Ledger {
    let line = |(seq, act): (usize, super::super::cell::pattern::Act)| Line {
        seq: seq as u64,
        op: act.op,
        key: act.key,
        version: act.version,
        session,
    };
    Ledger {
        header: Header::new(RUN, CYCLE, SEED, acts.keys),
        lines: acts.steps().enumerate().map(line).collect(),
    }
}

fn opening(cell: &Cell, ordinal: u64) -> Opening {
    let name = record_name("open", ordinal);
    let text = state::read(&cell.base.state, &name).unwrap().unwrap();
    let named = record(&cell.setup, &record_name("gated", ordinal))["checkpoint_named"].as_bool();
    Opening {
        composition: Composition::Cache { named },
        ..Opening::parse(&text).unwrap()
    }
}

fn answered(acts: &Acts, replies: &[Replied]) -> Vec<Answer> {
    let issued = |key: u64, bytes: &[u8]| {
        let mut fills = (acts.steps()).filter(|act| act.key == key && act.op == Op::Fill);
        fills.find(|act| acts.content(key, act.version) == bytes)
    };
    let answer = |(key, replied): (u64, &Replied)| match replied {
        Replied::Miss => Answer::Miss,
        Replied::Hit { bytes, .. } => {
            let version = issued(key, bytes).map_or(0, |act| act.version);
            Answer::hit(acts, key, version, bytes, None)
        }
        other => panic!("key {key}: {other:?}"),
    };
    (0..acts.keys).zip(replies).map(answer).collect()
}

fn judged(
    acts: &Acts,
    (ledger, open): (&Ledger, &Opening),
    answers: &[Answer],
) -> Result<Option<&'static str>, String> {
    let case = Case {
        pattern: acts,
        ledger,
        open,
        clean: true,
        answers,
        event: Event::Replace,
        peer: None,
        boundary: None,
    };
    case.verdict()
}

fn filled_and_stopped(cell: &Cell, on: (&mut Sim<'_>, &mut Doubled)) -> (Acts, Ledger) {
    let acts = acts();
    let run = Run {
        pattern: counted(&acts),
        ..Run::of(1)
    };
    let (tenured, seen) = cell.served(on, run, &requests(&acts));
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "premise: {tenured:?}"
    );
    assert!(
        seen.iter().all(|replied| *replied == Replied::Acked),
        "premise: {seen:?}"
    );
    cell.handed_back();
    let session = record(&cell.setup, "cell-open.1")["session"]
        .as_u64()
        .unwrap();
    let ledger = ledger(&acts, session);
    (acts, ledger)
}

fn invalidated(acts: &Acts) -> (u64, u64, usize) {
    let gone = (0..acts.keys)
        .find(|&key| acts.fate(key) == Fate::Invalidated)
        .unwrap();
    let covered = (acts.steps())
        .find(|act| act.key == gone && act.op == Op::Invalidate)
        .unwrap();
    (gone, covered.version, acts.class(gone))
}

fn names<'v>(value: &'v Value, list: &str, member: &str) -> Vec<&'v str> {
    (value[list].as_array().unwrap().iter())
        .map(|entry| entry[member].as_str().unwrap())
        .collect()
}

/// A, the volume ahead, takes the pattern at generation 1 and stops cleanly. The change then runs with the cell's
/// own plays, and the spare's tenure starts on a blank medium. The spare opens cold at generation 2, every key
/// misses, and a fill at the version A invalidated answers `Refused`: the store's coverage pages carried the
/// invalidation across the flip.
#[test]
fn a_fill_at_a_version_the_volume_ahead_invalidated_is_refused_on_the_spare_at_the_next_generation()
{
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let former = shard_record(&cell.setup);
    assert_eq!(
        (former.generation.get(), former.attempts),
        (1, 1),
        "premise"
    );

    let value = act(&mut cell).unwrap();

    let named = shard_record(&cell.setup);
    assert_eq!(
        (
            named.active.as_str(),
            named.generation.get(),
            named.attempts
        ),
        (SPARE, 2, 0)
    );
    assert_eq!((named.owner, named.spare), (former.owner, None));
    let displaced: VolumeRecord = stored(&cell, Key::Volume(former.active)).unwrap();
    assert_eq!(displaced.state, VolumeState::Retired);
    assert_eq!(value, record(&cell.setup, "cell-generation.2"));
    let tenure = |volume: &str, generation: u64, attempts: u64| serde_json::json!({"serial": serial(volume), "generation": generation, "attempts": attempts});
    assert_eq!(value["former"], tenure(&cell.ahead_volume(), 1, 1));
    assert_eq!(value["successor"], tenure(SPARE, 2, 0));
    assert_eq!(
        (
            &value["report"],
            &value["ordinal"],
            &value["former_attached"]
        ),
        (&"harness".into(), &2.into(), &true.into())
    );
    assert_eq!(
        names(&value, "played", "play"),
        [
            "loss-report",
            "provider",
            "displaced-listing",
            "displaced-listing"
        ]
    );
    assert_eq!(
        names(&value, "acts", "act"),
        [
            "replacement",
            "create_replacement",
            "record_attach",
            "add_spare",
            "displacement",
            "flip_to",
            "retire",
            "host-local-record",
            "identity"
        ]
    );
    let identified = state::read(&cell.base.state, IDENTITY).unwrap();
    assert_eq!(
        identified,
        Some(identity(&cell.base, &serial(SPARE), NODES.1))
    );
    assert_eq!(LocalSource::local(&cell.setup.lock), Ok(cell.local(SPARE)));

    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let (gone, covered, class) = invalidated(&acts);
    let mut asks = gets(&acts);
    asks.extend([
        fill(gone, covered, class),
        get(gone, class),
        fill(gone, covered + 1, class),
        get(gone, class),
    ]);
    let run = Run {
        pattern: counted(&acts),
        ..cell.on(SPARE, 2)
    };
    let (tenured, seen) = cell.served((&mut spare, &mut Doubled::new()), run, &asks);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "{tenured:?}"
    );
    let open = record(&cell.setup, "cell-open.2");
    assert_eq!(
        (&open["generation"], &open["session"]),
        (&2.into(), &((2_u64 << 32) + 2).into())
    );
    let (read, behind) = seen.split_at(acts.keys as usize);
    assert!(
        read.iter().all(|replied| *replied == Replied::Miss),
        "{read:?}"
    );
    assert_eq!(
        behind[..3],
        [Replied::Refused, Replied::Miss, Replied::Acked]
    );
    assert_eq!(hit(&behind[3]), Some(&acts.content(gone, covered + 1)[..]));
    let answers = answered(&acts, read);
    assert_eq!(
        judged(&acts, (&ledger, &opening(&cell, 2)), &answers),
        Ok(None)
    );
}

fn played<P: Provider>(provider: P, report: (VolumeId, Health), others: usize) -> Played<P> {
    let listed = |at_us| Listed {
        at_us,
        rows: Vec::new(),
    };
    Played {
        report,
        others,
        provider,
        listings: [listed(7_000_000), listed(8_000_000)],
        timing: Settle {
            requested: 6_000_000,
            settle: SETTLE_US,
        },
    }
}

fn cell_records(cell: &Cell) -> BTreeMap<String, Vec<u8>> {
    let store = format!("{}/", crate::soak::STORE_DIR);
    let mut held = held(cell);
    held.retain(|name, _| !name.starts_with(&store));
    held
}

/// A report that names another volume than the active one makes the product retain, and a report beside one other
/// impaired volume makes it hold the receipt. Each run ends refused with no volume record of the spare, and the
/// state directory's own records stand byte for byte.
#[test]
fn a_report_of_another_volume_or_beside_an_impaired_volume_is_refused_and_provisions_nothing() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let (former, before) = (shard_record(&cell.setup), held(&cell));
    let spare = VolumeId::new(SPARE).unwrap();

    let elsewhere = |(_, spare): (VolumeId, VolumeId), units| {
        Ok(played(Spare::new(spare, units), (spare, Health::Lost), 0))
    };
    let refused = act_with(&mut cell, elsewhere).unwrap_err();
    assert!(
        refused.starts_with("the product's step replacement:") && refused.contains("retains"),
        "{refused}"
    );
    assert_eq!(held(&cell), before, "a retained volume leaves every record");

    let beside = |(lost, spare): (VolumeId, VolumeId), units| {
        Ok(played(Spare::new(spare, units), (lost, Health::Lost), 1))
    };
    let refused = act_with(&mut cell, beside).unwrap_err();
    assert!(
        refused.starts_with("the product's step replacement:") && refused.contains("holds"),
        "{refused}"
    );
    let receipt: Receipt = stored(&cell, Key::Replacement(former.shard)).unwrap();
    assert!(receipt.held, "{receipt:?}");
    assert_eq!(
        stored::<VolumeRecord>(&cell, Key::Volume(spare)),
        Err(StoreError::Absent)
    );
    assert_eq!(shard_record(&cell.setup), former);
    let mut after = held(&cell);
    after.remove(&format!("{}/replacement-1", crate::soak::STORE_DIR));
    assert_eq!(after, before, "the held receipt is the one record added");
    let stood = held(&cell);
    let again = act(&mut cell).unwrap_err();
    assert!(again.contains("a replacement receipt stands"), "{again}");
    assert_eq!(held(&cell), stood, "a second run behind a held receipt");
}

struct Planted {
    stand: Spare,
    mistagged: bool,
}

impl Provider for Planted {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        self.stand.create(token, layout)
    }

    fn read_volume(&mut self, volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        let listed = self.stand.read_volume(volume)?;
        let other = |layout: Layout| Layout {
            slots: layout.slots + 1,
            ..layout
        };
        Ok(ListedLayout {
            layout: match self.mistagged {
                true => listed.layout.map(other),
                false => listed.layout,
            },
            ..listed
        })
    }
}

#[test]
fn a_provider_that_answers_another_volume_than_the_spare_or_lists_another_layout_is_refused() {
    type Play = fn((VolumeId, VolumeId), u64) -> Played<Planted>;
    fn planted(volume: VolumeId, units: u64, mistagged: bool) -> Planted {
        Planted {
            stand: Spare::new(volume, units),
            mistagged,
        }
    }
    let ahead_again: Play =
        |(lost, _), units| played(planted(lost, units, false), (lost, Health::Lost), 0);
    let mistagged: Play =
        |(lost, spare), units| played(planted(spare, units, true), (lost, Health::Lost), 0);
    let third: Play = |(lost, _), units| {
        let third = VolumeId::new("vol-0aaaaaaaaaaaaaaaa").unwrap();
        played(planted(third, units, false), (lost, Health::Lost), 0)
    };
    let rows = [
        (ahead_again, "Conflict"),
        (mistagged, "Layout"),
        (third, "the cell's spare is"),
    ];
    for (play, code) in rows {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let (former, before) = (shard_record(&cell.setup), cell_records(&cell));
        let refused = act_with(&mut cell, |volumes, units| Ok(play(volumes, units)));
        let refused = refused.unwrap_err();
        assert!(
            refused.starts_with("the product's step create_replacement:") && refused.contains(code),
            "{code}: {refused}"
        );
        assert_eq!(shard_record(&cell.setup), former, "{code}");
        assert_eq!(cell_records(&cell), before, "{code}");
    }
}

/// The fenced flip takes two empty listings of the displaced volume a settle apart. A listing that holds this
/// host's instance, as a read of the control plane would while the volume stays attached, and two listings
/// inside one settle are each refused `Conflict` by the flip, behind the spare's naming and with the tenure
/// ahead still in the shard record.
#[test]
fn the_flip_refuses_a_listing_that_holds_the_host_and_listings_inside_one_settle() {
    type Play = fn(&str, (VolumeId, VolumeId), u64) -> Played<Spare>;
    let attached: Play = |instance, (lost, spare), units| {
        let mut played = played(Spare::new(spare, units), (lost, Health::Lost), 0);
        played.listings[1].rows = vec![instance.to_owned()];
        played
    };
    let unsettled: Play = |_, (lost, spare), units| {
        let mut played = played(Spare::new(spare, units), (lost, Health::Lost), 0);
        played.listings[1].at_us = played.listings[0].at_us + SETTLE_US - 1;
        played
    };
    for play in [attached, unsettled] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let (former, before) = (shard_record(&cell.setup), cell_records(&cell));
        let instance = cell.host.0.clone();
        let refused = act_with(&mut cell, |volumes, units| {
            Ok(play(&instance, volumes, units))
        });
        let refused = refused.unwrap_err();
        assert!(
            refused.starts_with("the product's step flip_to:") && refused.contains("Conflict"),
            "{refused}"
        );
        assert!(refused.contains("add_spare, displacement"), "{refused}");
        let named = shard_record(&cell.setup);
        assert_eq!(
            (named.active, named.generation, named.attempts),
            (former.active, former.generation, former.attempts)
        );
        assert_eq!(cell_records(&cell), before);
        let stood = held(&cell);
        let again = act(&mut cell).unwrap_err();
        assert!(again.contains("with spare Some"), "{again}");
        assert_eq!(held(&cell), stood, "a second run behind a cut one");
    }
}

/// Each row leaves the state directory short of one requirement, and the change is refused with every record of
/// the directory and of the store byte for byte as it stood.
#[test]
fn the_change_is_refused_with_nothing_written_short_of_a_clean_stop_and_a_handed_back_device() {
    type Short = fn(&mut Cell);
    let rows: [(Short, &str); 11] = [
        (
            |cell| cell.lodge("end", 1, end_record(&cell.base, 1, Ended::Failed)),
            "cell-end.1 states no clean stop",
        ),
        (
            |cell| std::fs::remove_file(cell.base.state.join("cell-end.1")).unwrap(),
            "cell-end.1 states no clean stop",
        ),
        (
            |cell| cell.started(2),
            "cell-open.2 states no accepted open of the gated owner",
        ),
        (
            |cell| {
                let mark = super::super::cell::measure::UNSTOPPED;
                state::publish(&cell.base.state, mark, cell.host.1.as_bytes()).unwrap();
            },
            "unproven in this boot",
        ),
        (
            |cell| cell.presented(&cell.ahead_volume()),
            "a mappings record stands",
        ),
        (
            |cell| cell.lodge(GENERATION, 2, "{}\n".to_owned()),
            "cell-generation.2 stands",
        ),
        (
            |cell| std::fs::remove_file(cell.base.state.join("authority")).unwrap(),
            "the host-local record: Absent",
        ),
        (
            |cell| {
                let elsewhere = Binding {
                    instance: "i-0fedcba9876543210".to_owned(),
                    ..cell.binding(&cell.ahead_volume())
                };
                let own = crate::failover::fresh::tests::own();
                let record = LocalRecord::fresh(elsewhere, own.key, || Some(own.exhid.bytes()));
                cell.setup.lock.persist_local(&record.unwrap()).unwrap();
            },
            "and this host is",
        ),
        (
            |cell| {
                let line = identity(&cell.base, "vol0aaaaaaaaaaaaaaaa", NODES.0);
                state::publish(&cell.base.state, IDENTITY, line.as_bytes()).unwrap();
            },
            "is not that of",
        ),
        (
            |cell| {
                let later = Base {
                    cycle: CYCLE + 1,
                    ..cell.base.clone()
                };
                let line = identity(&later, &serial(&cell.ahead_volume()), NODES.0);
                state::publish(&cell.base.state, IDENTITY, line.as_bytes()).unwrap();
            },
            "of another run, cycle, size or device",
        ),
        (
            |cell| {
                let store = cell.base.state.join(crate::soak::STORE_DIR);
                std::fs::remove_dir_all(store).unwrap();
            },
            "the soak store's directory: NotFound",
        ),
    ];
    for (short, why) in rows {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        short(&mut cell);
        let before = held(&cell);
        let refused = act(&mut cell).unwrap_err();
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!(held(&cell), before, "{why}");
    }
}

/// A second run of the change is refused by the record of the first, and with that record taken away by the
/// device's serial, which is the identity record's by then. The store's own requirement refuses a third road:
/// its shard record names the spare active, and its receipt stands.
#[test]
fn the_change_runs_once_in_a_cycle() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let former = shard_record(&cell.setup);
    act(&mut cell).unwrap();

    let before = held(&cell);
    let refused = act(&mut cell).unwrap_err();
    assert!(refused.contains("cell-generation.2 stands"), "{refused}");
    assert_eq!(held(&cell), before);

    std::fs::remove_file(cell.base.state.join("cell-generation.2")).unwrap();
    let before = held(&cell);
    let refused = act(&mut cell).unwrap_err();
    assert!(refused.contains("it is the volume ahead"), "{refused}");
    assert_eq!(held(&cell), before);

    let (client, (shard, host, _)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    let mut reconciler = crate::failover::reconcile::Reconciler::new(client);
    let spare = VolumeId::new(SPARE).unwrap();
    let mut again = played(Spare::new(spare, 1 << 20), (former.active, Health::Lost), 0);
    let volumes = (former.active, spare);
    let unchanged = super::replace::changed(&mut reconciler, (shard, host), volumes, &mut again);
    drop(reconciler);
    let unmet =
        matches!(&unchanged, Err(super::replace::Unchanged::Unmet(why)) if why.contains(SPARE));
    assert!(unmet, "{unchanged:?}");
    assert_eq!(held(&cell), before);
}

/// A coverage page damaged ahead of the change, which the flip leaves unread, refuses the spare's open at its
/// sizing: no driver starts, and the check of a replace reads the refused open.
#[test]
fn a_coverage_page_missing_or_past_its_cap_at_the_change_refuses_the_spare_s_open() {
    type Damage = fn(&Cell);
    let long: Damage = |cell| {
        let cap = shard_record(&cell.setup).page_cap.get() as usize;
        let (mut client, (shard, ..)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
        let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
        let long = CoveragePage {
            saturated: false,
            entries: vec![0; cap],
            ..read.value().clone()
        };
        client.replace(&read, long).unwrap();
    };
    let missing: Damage = |cell| {
        let store = cell.base.state.join(crate::soak::STORE_DIR);
        std::fs::remove_file(store.join("page-1-0")).unwrap();
    };
    for (damage, code) in [(long, "sizing-pages"), (missing, "StoreError::")] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        damage(&cell);
        act(&mut cell).unwrap();
        cell.presented(SPARE);
        let (mut spare, drivers) = rig(&arena);
        cell.started(2);
        let run = Run {
            pattern: counted(&acts),
            ..cell.on(SPARE, 2)
        };
        let tenured = tenured_by(&mut spare, &mut Doubled::new(), &cell.setup, run);
        assert_eq!(tenured.open, Opened::Refused, "{code}: {tenured:?}");
        assert!(tenured.code.starts_with(code), "{code}: {tenured:?}");
        assert_eq!(drivers.get(), 0, "{code}");
        let open = opening(&cell, 2);
        assert_eq!(
            judged(&acts, (&ledger, &open), &[]),
            Ok(Some("open")),
            "{code}"
        );
    }
}

/// The planted loss: the coverage pages are emptied between the flip and the spare's open. The spare then
/// acknowledges the fill at the version A invalidated and answers it as a hit, and the check reads rule 2.
#[test]
fn an_invalidation_lost_across_the_change_admits_the_covered_fill_and_fails_rule_2() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    act(&mut cell).unwrap();
    let pages = shard_record(&cell.setup).pages.get();
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    let mut covering = 0;
    for page in 0..pages {
        let read = client.read::<CoveragePage>(Key::Page(shard, page)).unwrap();
        covering += read.value().entries.len();
        let emptied = CoveragePage {
            entries: Vec::new(),
            ..read.value().clone()
        };
        client.replace(&read, emptied).unwrap();
    }
    drop(client);
    assert!(covering > 0, "premise: the pages held A's invalidations");

    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let (gone, covered, class) = invalidated(&acts);
    let mut asks = vec![fill(gone, covered, class)];
    asks.extend(gets(&acts));
    let run = Run {
        pattern: counted(&acts),
        ..cell.on(SPARE, 2)
    };
    let (tenured, seen) = cell.served((&mut spare, &mut Doubled::new()), run, &asks);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    assert_eq!(seen[0], Replied::Acked, "the covered fill is admitted");
    assert_eq!(
        hit(&seen[1 + gone as usize]),
        Some(&acts.content(gone, covered)[..])
    );
    let answers = answered(&acts, &seen[1..]);
    let open = opening(&cell, 2);
    assert_eq!(judged(&acts, (&ledger, &open), &answers), Ok(Some("2")));
}

/// Rule 4 passes the open the change gives and fails two planted opens over the same ledger and answers: one at
/// the generation ahead under a later session, and a warm one. A store that starts again gives the spare
/// generation 1 under the session of A's own lines, which the check's history guard refuses ahead of its rules.
#[test]
fn an_open_at_the_generation_ahead_a_warm_open_and_a_store_that_starts_again_fail_the_check() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    act(&mut cell).unwrap();
    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let run = Run {
        pattern: counted(&acts),
        ..cell.on(SPARE, 2)
    };
    let (_, seen) = cell.served((&mut spare, &mut Doubled::new()), run, &gets(&acts));
    let (passed, answers) = (opening(&cell, 2), answered(&acts, &seen));
    assert_eq!(judged(&acts, (&ledger, &passed), &answers), Ok(None));
    let session = ledger.lines[0].session;
    let level = Opening {
        generation: Some(session >> 32),
        session: Some(session + 2),
        ..passed.clone()
    };
    assert_eq!(judged(&acts, (&ledger, &level), &answers), Ok(Some("4")));
    let warm = Opening {
        open: Opened::Warm,
        reason_code: super::super::cell::rules::OPENED_WARM.to_owned(),
        ..passed
    };
    assert_eq!(judged(&acts, (&ledger, &warm), &answers), Ok(Some("4")));

    let mut cell = Cell::new();
    let (mut ahead, _) = rig(&arena);
    let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    std::fs::remove_dir_all(cell.base.state.join(crate::soak::STORE_DIR)).unwrap();
    let local = cell.local(SPARE);
    cell.setup.lock.persist_local(&local).unwrap();
    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let run = Run {
        pattern: counted(&acts),
        ..cell.on(SPARE, 2)
    };
    let (tenured, seen) = cell.served((&mut spare, &mut Doubled::new()), run, &gets(&acts));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let again = opening(&cell, 2);
    assert_eq!((again.generation, again.session), (Some(1), Some(session)));
    let refused = judged(&acts, (&ledger, &again), &answered(&acts, &seen)).unwrap_err();
    assert_eq!(
        refused,
        "a pattern line under the judged open's session, at a check of a replace"
    );
}

/// The volume ahead is presented again behind the change and the spare's tenure. Under the spare's host-local
/// record its start is refused `local`; with its own record laid again the role read finds its volume record
/// retired and the start ends `Exit::Retired`. Neither start runs a driver, sends a reservation command, writes a
/// store record or changes a byte of the medium.
#[test]
fn the_volume_ahead_presented_again_is_refused_with_no_driver_and_no_command() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, drivers) = rig(&arena);
    let mut doubled = Doubled::new();
    let (acts, _) = filled_and_stopped(&cell, (&mut ahead, &mut doubled));
    act(&mut cell).unwrap();
    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let run = Run {
        pattern: counted(&acts),
        ..cell.on(SPARE, 2)
    };
    let (tenured, _) = cell.served((&mut spare, &mut Doubled::new()), run, &[]);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "premise: {tenured:?}"
    );
    cell.handed_back();

    let former = cell.ahead_volume();
    cell.presented(&former);
    let store = |cell: &Cell| {
        let mut held = held(cell);
        held.retain(|name, _| name.starts_with(crate::soak::STORE_DIR));
        held
    };
    let (records, medium) = (store(&cell), ahead.media.borrow().clone());
    let (made, sent) = (drivers.get(), doubled.registry.borrow().log.len());
    for (ordinal, code) in [(3, "local"), (4, "Exit::Retired")] {
        if code != "local" {
            let local = cell.local(&former);
            cell.setup.lock.persist_local(&local).unwrap();
        }
        cell.started(ordinal);
        let run = Run {
            pattern: counted(&acts),
            ..cell.on(&former, ordinal)
        };
        let tenured = tenured_by(&mut ahead, &mut doubled, &cell.setup, run);
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code, &Stopped::Clean),
            "{tenured:?}"
        );
        assert_eq!(store(&cell), records, "{code}: the store's records");
        assert_eq!(
            (drivers.get(), doubled.registry.borrow().log.len()),
            (made, sent),
            "{code}: drivers and reservation commands"
        );
        assert!(*ahead.media.borrow() == medium, "{code}: the medium");
    }
    let open = record(&cell.setup, "cell-open.4");
    assert_eq!(
        (&open["reason_code"], &open["generation"]),
        (&"Exit::Retired".into(), &2.into()),
        "the refused open states the tenure the shard record names at its role read"
    );
}

/// The spare's modeled registrant table holds a registrant and holder of an earlier cycle when the spare's
/// tenure starts. Under the fixture pair the fresh sequence's Register and Acquire repeat what the table holds,
/// the Report shows the pair sole and holding, and the spare opens. Under another pair the Acquire meets the
/// foreign holder: the open is refused behind the bump, which leaves `E = 1` at the new generation.
#[test]
fn a_registration_of_an_earlier_cycle_on_the_spare_opens_under_the_fixture_pair_and_refuses_under_another()
 {
    use crate::failover::evidence::Registrant;
    let own = crate::failover::fresh::tests::own();
    let foreign = crate::storage::gate_fixture::foreign();
    for (pair, opens) in [(own, true), (foreign, false)] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        act(&mut cell).unwrap();
        cell.presented(SPARE);
        let (mut spare, drivers) = rig(&arena);
        let mut doubled = Doubled::new();
        let earlier = Registrant {
            cntlid: 20,
            holder: true,
            pair,
        };
        (doubled.registry.borrow_mut().entries).push(earlier);
        doubled.registry.borrow_mut().rtype = 2;
        cell.started(2);
        let run = Run {
            pattern: counted(&acts),
            ..cell.on(SPARE, 2)
        };
        let tenured = tenured_by(&mut spare, &mut doubled, &cell.setup, run);
        let named = shard_record(&cell.setup);
        assert_eq!(
            (named.generation.get(), named.attempts),
            (2, 1),
            "{tenured:?}"
        );
        let held: Vec<_> = (doubled.registry.borrow().entries.iter())
            .map(|entry| (entry.pair, entry.holder))
            .collect();
        match opens {
            true => {
                assert_eq!(
                    (tenured.open, tenured.code.as_str()),
                    (Opened::Cold, "opened fresh"),
                    "{tenured:?}"
                );
                assert_eq!(
                    held,
                    [(own, true)],
                    "one registrant, as the earlier cycle left it"
                );
            }
            false => {
                assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
                assert_eq!(
                    drivers.get(),
                    1,
                    "the fencer's driver ran the refused Acquire"
                );
                assert_eq!(held, [(foreign, true), (own, false)]);
                let open = opening(&cell, 2);
                assert_eq!(judged(&acts, (&ledger, &open), &[]), Ok(Some("open")));
                eprintln!(
                    "the refused open's code under another pair: {}",
                    tenured.code
                );
            }
        }
    }
}

struct Listing(Vec<super::super::cell::units::Live>);

impl super::super::cell::units::Units for Listing {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<super::super::cell::units::Live>, String> {
        Ok(self.0.clone())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("replace stops no unit")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        unreachable!("replace reads no unit's environment")
    }
}

/// The command's exits ahead of its act, where the case runs in the host's PID namespace: 2 for an event other
/// than `replace`, a missing word of the spare, a held lifecycle lock, an active unit of the cycle and a device
/// the probe refuses; 1 for a held owner lock and for a state directory with no start. Each leaves the state
/// directory with the entries it had and prints no line.
#[test]
fn replace_exits_2_for_its_words_a_busy_cycle_or_an_unread_device_and_1_for_a_held_owner_lock() {
    use super::super::cell::binding::{Host, OwnerLock};
    use super::super::cell::commands::{lifecycle, own_euid};
    use super::super::cell::inputs::Reader;
    use super::super::cell::units::Live;
    use super::authority::{ATTACHMENT, INSTANCE, VOLUME};
    use super::commands_tests::custody::Cycle;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let mut cycle = Cycle::new();
    std::fs::remove_file(cycle.state.join("mappings")).unwrap();
    let instance = crate::bind::mappings_tests::sample(None).instance;
    let words = [
        (INSTANCE, instance.as_str()),
        (VOLUME, SPARE),
        (ATTACHMENT, "attach-2"),
        ("EVENT", "replace"),
    ];
    for (name, word) in words {
        cycle.vars.insert(Reader::name(name), word.to_owned());
    }
    let entries = |cycle: &Cycle| {
        let mut names: Vec<_> = (std::fs::read_dir(&cycle.state).unwrap())
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let boot = crate::bind::mappings_tests::sample(None).boot;
    let run = |cycle: &Cycle, live: Vec<Live>, read: bool| {
        let before = entries(cycle);
        let mut out = Vec::new();
        let caller = (own_euid(), (0, &host));
        let units = |_: &Base| Listing(live);
        let probe = |_: &Base, _: &OwnerLock| match read {
            true => Ok(Device {
                serial: serial(SPARE),
                namespace: NODES.1.to_owned(),
                size: 2 << 30,
                step: Step::Bind,
                bound: None,
                resolved: None,
                boot: boot.clone(),
            }),
            false => Err("the serial is unreadable".to_owned()),
        };
        let exit = super::replace::replaced_by(&cycle.var(), caller, units, probe, &mut out);
        let mut after = entries(cycle);
        after.retain(|name| name != "bind.lock" && name != "cell-lifecycle.lock");
        let mut before = before;
        before.retain(|name| name != "bind.lock" && name != "cell-lifecycle.lock");
        assert_eq!(after, before, "the state directory's entries");
        assert!(out.is_empty(), "no line");
        exit
    };

    assert_eq!(
        run(&cycle, Vec::new(), false),
        2,
        "the probe refuses the device"
    );
    assert_eq!(run(&cycle, Vec::new(), true), 1, "no start stands");
    let active = Live {
        unit: "made-run-1-4-1.service".to_owned(),
        state: Some("active".to_owned()),
        named: true,
    };
    assert_eq!(
        run(&cycle, vec![active], true),
        2,
        "a unit of the cycle is active"
    );
    let held = lifecycle(&cycle.state).unwrap();
    assert_eq!(
        run(&cycle, Vec::new(), true),
        2,
        "the lifecycle lock is held"
    );
    drop(held);
    let held = OwnerLock::acquire(&cycle.state).unwrap();
    assert_eq!(run(&cycle, Vec::new(), true), 1, "the owner lock is held");
    drop(held);
    for (name, word) in [("EVENT", Some("return")), ("EVENT", None), (VOLUME, None)] {
        let kept = cycle.vars.clone();
        match word {
            Some(word) => cycle.vars.insert(Reader::name(name), word.to_owned()),
            None => cycle.vars.remove(&Reader::name(name)),
        };
        assert_eq!(run(&cycle, Vec::new(), true), 2, "{name}: {word:?}");
        cycle.vars = kept;
    }
    let room = super::super::cell::exercise::SCAN_ENTRIES - super::replace::RESERVE;
    let locks = ["bind.lock", "cell-lifecycle.lock"];
    let counted = (entries(&cycle).iter())
        .filter(|name| !locks.iter().any(|lock| name.as_os_str() == *lock))
        .count();
    for filler in counted..room {
        std::fs::write(cycle.state.join(format!("filler-{filler}")), b"").unwrap();
    }
    assert_eq!(run(&cycle, Vec::new(), true), 1, "the reserve fits");
    std::fs::write(cycle.state.join("filler-past"), b"").unwrap();
    assert_eq!(
        run(&cycle, Vec::new(), true),
        2,
        "the reserve passes the scan's bound"
    );
}

/// The command's own plays: the loss of the volume ahead alone, the spare from the provider, and two empty
/// listings whose readings stand one settle apart behind the request's reading.
#[test]
fn the_command_s_plays_report_the_volume_ahead_lost_alone_and_list_it_empty_a_settle_apart() {
    let (lost, spare) = (
        VolumeId::new("vol-0a").unwrap(),
        VolumeId::new(SPARE).unwrap(),
    );
    let mut waited = Vec::new();
    let mut readings = [10, 20, 30].into_iter();
    let played = Played::timed((lost, spare), 77, &mut || readings.next(), &mut |us| {
        waited.push(us)
    });
    let played = played.unwrap();
    assert_eq!((played.report, played.others), ((lost, Health::Lost), 0));
    assert_eq!(played.provider, Spare::new(spare, 77));
    let listed = |at_us| Listed {
        at_us,
        rows: Vec::new(),
    };
    assert_eq!(played.listings, [listed(20), listed(30)]);
    let timing = Settle {
        requested: 10,
        settle: SETTLE_US,
    };
    assert_eq!(
        (played.timing, waited),
        (timing, vec![SETTLE_US, SETTLE_US])
    );
    let unread = Played::timed((lost, spare), 77, &mut || None, &mut |_| {});
    assert_eq!(unread.err().as_deref(), Some("the boot clock"));
}

/// The spare is the device whose serial is the `VOLUME` word's and differs from the identity record's, whatever
/// node either volume stands at. Each row presents another device or another host's record, and the change is
/// refused with every record as it stood.
#[test]
fn the_change_takes_the_spare_by_its_device_s_serial_and_this_host_s_instance() {
    type Given = fn(&Cell) -> (Device, LocalRecord);
    let renamed: Given = |cell| {
        let device = Device {
            serial: serial(&cell.ahead_volume()),
            namespace: "nvme3n1".to_owned(),
            ..spare_device(cell)
        };
        (device, cell.local(SPARE))
    };
    let third: Given = |cell| {
        let device = Device {
            serial: "vol0aaaaaaaaaaaaaaaa".to_owned(),
            ..spare_device(cell)
        };
        (device, cell.local(SPARE))
    };
    let short: Given = |cell| {
        let device = Device {
            size: shape().bytes,
            ..spare_device(cell)
        };
        (device, cell.local(SPARE))
    };
    let elsewhere: Given = |cell| {
        let binding = Binding {
            instance: "i-0fedcba9876543210".to_owned(),
            ..cell.binding(SPARE)
        };
        let own = crate::failover::fresh::tests::own();
        let local = LocalRecord::fresh(binding, own.key, || Some(own.exhid.bytes()));
        (spare_device(cell), local.unwrap())
    };
    let rows = [
        (renamed, "it is the volume ahead"),
        (third, "is not that of"),
        (short, "KESTRIKE_CELL_BYTES"),
        (elsewhere, "KESTRIKE_CELL_INSTANCE"),
    ];
    for (given, why) in rows {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let ((device, local), before) = (given(&cell), held(&cell));
        let refused = act_given(&mut cell, (&device, &local), faithful).unwrap_err();
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!(held(&cell), before, "{why}");
    }
}

/// The store's steps start for the host the shard record names owner. Asked for another host, `changed` reads
/// the requirement unmet and the store's records stand.
#[test]
fn the_store_s_steps_start_for_the_host_the_shard_record_names_owner_alone() {
    let cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let (former, before) = (shard_record(&cell.setup), held(&cell));
    let (client, (shard, host, _)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    let mut reconciler = crate::failover::reconcile::Reconciler::new(client);
    let other = crate::failover::records::Host::new(host.get() + 1).unwrap();
    let spare = VolumeId::new(SPARE).unwrap();
    let mut plays = played(Spare::new(spare, 1 << 20), (former.active, Health::Lost), 0);
    let volumes = (former.active, spare);
    let unchanged = super::replace::changed(&mut reconciler, (shard, other), volumes, &mut plays);
    drop(reconciler);
    let stated = format!("under host {}", host.get());
    let unmet =
        matches!(&unchanged, Err(super::replace::Unchanged::Unmet(why)) if why.contains(&stated));
    assert!(unmet, "{unchanged:?}");
    assert_eq!(held(&cell), before);
}
