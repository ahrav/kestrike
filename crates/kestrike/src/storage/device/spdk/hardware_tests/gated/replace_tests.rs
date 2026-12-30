use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use super::super::cell::channel::Replied;
use super::super::cell::exercise::{Ended, end_record, open_record, record_name, start_record};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Header, Ledger, Line};
use super::super::cell::measure::{Device, Stopped};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::{OpenRecord, Opened};
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::record::{Binding as Step, IDENTITY, identity};
use super::super::cell::rules::{Answer, Case, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::ops::Plant;
use super::ops_tests::{fill, get, hit, replied, served};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, SEED, record, rig, shape, shard_record, tenured_by};
use super::replace::{
    Fenced, GENERATION, Given, Listed, Played, ROOT_BYTES, SETTLE_US, Spare, acted,
};
use super::sizing::Pattern;
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::failover::attachments::Unlisted;
use crate::failover::loss::{CreateError, Health, ListedLayout, Provider, Receipt};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{
    CoveragePage, Layout, Record, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::restart::LocalSource;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Key, StoreError};

pub(super) const SPARE: &str = "vol-0fedcba9876543210";
const NODES: (&str, &str) = ("nvme1n1", "nvme2n1");

pub(super) struct Cell {
    pub(super) setup: Setup,
    pub(super) base: Base,
    host: (String, String),
}

fn serial(volume: &str) -> String {
    crate::bind::serial_of(volume).unwrap()
}

impl Cell {
    pub(super) fn new() -> Self {
        Self::sized(shape().bytes)
    }

    pub(super) fn sized(bytes: u64) -> Self {
        let setup = owner_setup();
        let host = setup.host().shown_instance_and_boot().unwrap();
        let base = Base {
            run: RUN.to_owned(),
            cycle: CYCLE,
            device: PathBuf::from("/dev").join(NODES.1),
            bytes,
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

    pub(super) fn started(&self, ordinal: u64) {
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

    pub(super) fn called<T: Send>(
        &self,
        (rig, doubled): (&mut Sim<'_>, &mut Doubled),
        run: Run<'_>,
        client: impl FnOnce(&mut dyn super::super::cell::channel::Call) -> T + Send,
    ) -> (Tenured, T) {
        use super::commands_tests::{Raised, remote};
        let ordinal = run.ordinal;
        self.started(ordinal);
        let requested = std::sync::atomic::AtomicBool::new(false);
        let dir = self.base.state.clone();
        let (tenured, judged) = std::thread::scope(|threads| {
            let client = threads.spawn(|| {
                let _requested = Raised(&requested);
                remote(&dir).map(|mut remote| client(&mut remote))
            });
            let run = Run {
                requested: Some(&requested),
                stops_at_open: false,
                ..run
            };
            let tenured = tenured_by(rig, doubled, &self.setup, run);
            let judged = client.join().unwrap();
            let judged = judged.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
            (tenured, judged)
        });
        self.ended(ordinal, &tenured);
        (tenured, judged)
    }

    pub(super) fn commanded<T: Send>(
        &self,
        (rig, doubled): (&mut Sim<'_>, &mut Doubled),
        (run, workload): (Run<'_>, &[u8]),
        commands: impl FnOnce() -> T + Send,
    ) -> (Tenured, T) {
        self.started(run.ordinal);
        self.serving((rig, doubled), (run, workload), commands)
    }

    /// `serving` is [`Cell::commanded`] behind the write of the start's record: the tenure and ready records of
    /// a start whose record already stands, the owner's tenure, and `commands` beside it once the open record
    /// stands. A case that laid the start record itself calls it, so that the record stands once.
    pub(super) fn serving<T: Send>(
        &self,
        (rig, doubled): (&mut Sim<'_>, &mut Doubled),
        (run, workload): (Run<'_>, &[u8]),
        commands: impl FnOnce() -> T + Send,
    ) -> (Tenured, T) {
        use super::super::cell::commands::readied;
        use super::super::cell::exercise::tenure_record;
        use super::super::cell::tools::sha256_of;
        use super::commands_tests::{Raised, SPAN};
        let ordinal = run.ordinal;
        self.lodge("tenure", ordinal, tenure_record(&self.base, ordinal));
        readied(&self.base, ordinal, &sha256_of(workload)).unwrap();
        let requested = std::sync::atomic::AtomicBool::new(false);
        let open = self.base.state.join(record_name("open", ordinal));
        let (tenured, done) = std::thread::scope(|threads| {
            let client = threads.spawn(|| {
                let _requested = Raised(&requested);
                let begun = std::time::Instant::now();
                while !open.exists() && begun.elapsed() < SPAN {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                commands()
            });
            let run = Run {
                requested: Some(&requested),
                stops_at_open: false,
                ..run
            };
            let tenured = tenured_by(rig, doubled, &self.setup, run);
            (tenured, client.join().unwrap())
        });
        self.ended(ordinal, &tenured);
        (tenured, done)
    }

    pub(super) fn handed_back(&self) {
        std::fs::remove_file(self.base.state.join("mappings")).unwrap();
    }

    pub(super) fn presented(&self, volume: &str) {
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

    pub(super) fn on(&self, volume: &str, ordinal: u64) -> Run<'_> {
        Run {
            local: Some(FreshRecords {
                binding: self.binding(volume),
                ..owner_records(&self.setup)
            }),
            pattern: super::commands::counted(&acts()),
            keys: shape().keys,
            ..Run::of(ordinal)
        }
    }
}

fn spare_device(cell: &Cell) -> Device {
    Device {
        serial: serial(SPARE),
        namespace: NODES.1.to_owned(),
        size: cell.base.bytes + (1 << 20),
        step: Step::Bind,
        bound: None,
        resolved: None,
        boot: cell.host.1.clone(),
    }
}

type Fencing = Box<dyn FnMut() -> Result<Fenced, String>>;

fn listed(at_us: u64) -> Listed {
    Listed {
        at_us,
        rows: Vec::new(),
    }
}

fn settled() -> Fenced {
    Fenced {
        requested_us: 6_000_000,
        listings: [listed(7_000_000), listed(8_000_000)],
        settle_us: SETTLE_US,
    }
}

fn fenced_as<P: Provider>(
    provider: P,
    report: (VolumeId, Health),
    others: usize,
    fenced: Fenced,
) -> Played<P, Fencing> {
    Played {
        report,
        others,
        provider,
        fence: Box::new(move || Ok(fenced.clone())),
    }
}

fn played<P: Provider>(
    provider: P,
    report: (VolumeId, Health),
    others: usize,
) -> Played<P, Fencing> {
    fenced_as(provider, report, others, settled())
}

fn faithful((lost, spare): (VolumeId, VolumeId), units: u64) -> Played<Spare, Fencing> {
    played(Spare::new(spare, units), (lost, Health::Lost), 0)
}

struct Seen {
    node: Result<String, String>,
    root: Result<Vec<u8>, String>,
}

impl Default for Seen {
    fn default() -> Self {
        Self {
            node: Ok(NODES.0.to_owned()),
            root: Ok(vec![0; ROOT_BYTES]),
        }
    }
}

fn act_seen<P: Provider, F: FnMut() -> Result<Fenced, String>>(
    cell: &mut Cell,
    (device, local): (&Device, &LocalRecord),
    seen: &Seen,
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Played<P, F>,
) -> Result<Value, String> {
    let given = Given {
        base: &cell.base,
        host: (&cell.host.0, &cell.host.1),
        device,
        local,
        node: &|_| seen.node.clone(),
        root: &|| seen.root.clone(),
    };
    acted(&mut cell.setup.lock, &given, play)
}

fn act_with<P: Provider, F: FnMut() -> Result<Fenced, String>>(
    cell: &mut Cell,
    play: impl FnOnce((VolumeId, VolumeId), u64) -> Played<P, F>,
) -> Result<Value, String> {
    let (device, local) = (spare_device(cell), cell.local(SPARE));
    act_seen(cell, (&device, &local), &Seen::default(), play)
}

pub(super) fn act(cell: &mut Cell) -> Result<Value, String> {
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

pub(super) fn acts() -> Acts {
    Acts::new(SEED, shape().keys, shape().classes.clone(), &[3, 1]).unwrap()
}

fn requests(acts: &Acts) -> Vec<Request> {
    (acts.steps())
        .map(|act| super::commands_tests::asked(acts, act))
        .collect()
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

pub(super) fn opening_of(base: &Base, ordinal: u64, keys: u64) -> Opening {
    use super::super::cell::exercise::{composed, opening};
    let dir = base.state.as_path();
    let (read, _) = opening(dir, ordinal, base).unwrap().unwrap();
    composed(dir, ordinal, read, base, (SEED, keys)).unwrap()
}

fn opening(cell: &Cell, ordinal: u64) -> Opening {
    opening_of(&cell.base, ordinal, shape().keys)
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

pub(super) fn filled_and_stopped(cell: &Cell, on: (&mut Sim<'_>, &mut Doubled)) -> (Acts, Ledger) {
    let acts = acts();
    let run = Run {
        pattern: super::commands::counted(&acts),
        keys: acts.keys,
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
    let owner = former.owner.get();
    let tenure = |volume: &str, generation: u64, attempts: u64| {
        serde_json::json!({
            "serial": serial(volume),
            "generation": generation,
            "owner": owner,
            "attempts": attempts,
        })
    };
    assert_eq!(value["former"], tenure(&cell.ahead_volume(), 1, 1));
    assert_eq!(value["successor"], tenure(SPARE, 2, 0));
    assert_eq!(
        (&value["report"], &value["observed"], &value["open"]),
        (&"harness".into(), &false.into(), &Value::Null)
    );
    assert_eq!(
        (&value["ordinal"], &value["composition"], &value["reach"]),
        (&2.into(), &"cache".into(), &"shared".into())
    );
    let json = |text: &str| serde_json::from_str::<Value>(text).unwrap();
    let ahead_volume = cell.ahead_volume();
    assert_eq!(
        value["volumes"],
        json(&format!(
            r#"{{"former":"{ahead_volume}","successor":"{SPARE}"}}"#
        ))
    );
    assert_eq!(
        value["nodes"],
        json(r#"{"former":"nvme1n1","successor":"nvme2n1"}"#)
    );
    assert_eq!(value["spare_root"], json(r#"{"bytes":32768,"zero":true}"#));
    assert_eq!(
        value["settle"],
        json(r#"{"requested_us":6000000,"settle_us":1000000}"#)
    );
    assert_eq!(
        names(&value, "played", "play"),
        [
            "qualification",
            "loss-report",
            "provider",
            "spare-health",
            "spare-attachment",
            "peers",
            "era",
            "displaced-listing",
            "displaced-listing"
        ]
    );
    let played = value["played"].as_array().unwrap();
    assert_eq!(
        played[1],
        json(&format!(
            r#"{{"play":"loss-report","volume":"{ahead_volume}","health":"lost","others":0}}"#
        ))
    );
    let receipt: Receipt = stored(&cell, Key::Replacement(former.shard)).unwrap();
    let layout = displaced.layout;
    let (prefix, slots, slot_units, entries) = (
        layout.units,
        layout.slots,
        layout.slot_units,
        layout.entries,
    );
    let units = (shape().bytes + (1 << 20)) / 4096;
    assert_eq!(
        played[2],
        json(&format!(
            r#"{{"play":"provider","token":"{}","volume":"{SPARE}","units":{units},"layout":{{"units":{prefix},"slots":{slots},"slot_units":{slot_units},"entries":{entries}}}}}"#,
            receipt.token()
        ))
    );
    assert_eq!(
        played[3],
        json(&format!(
            r#"{{"play":"spare-health","volume":"{SPARE}","health":"available","stated_by":"harness"}}"#
        ))
    );
    let instance = &cell.host.0;
    assert_eq!(
        played[4],
        json(&format!(
            r#"{{"play":"spare-attachment","volume":"{SPARE}","rows":["{instance}"],"stated_by":"harness"}}"#
        ))
    );
    for (at, reading) in [(7, 7_000_000), (8, 8_000_000)] {
        assert_eq!(
            played[at],
            json(&format!(
                r#"{{"play":"displaced-listing","volume":"{ahead_volume}","at_us":{reading},"rows":[]}}"#
            ))
        );
    }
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
            "host-local-record"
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
    let run = cell.on(SPARE, 2);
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
        played(Spare::new(spare, units), (spare, Health::Lost), 0)
    };
    let refused = act_with(&mut cell, elsewhere).unwrap_err();
    assert!(
        refused.starts_with("the step replacement refused:") && refused.contains("retains"),
        "{refused}"
    );
    assert_eq!(held(&cell), before, "a retained volume leaves every record");

    let beside = |(lost, spare): (VolumeId, VolumeId), units| {
        played(Spare::new(spare, units), (lost, Health::Lost), 1)
    };
    let refused = act_with(&mut cell, beside).unwrap_err();
    assert!(
        refused.starts_with("the step replacement refused:") && refused.contains("holds"),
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
    type Play = fn((VolumeId, VolumeId), u64) -> Played<Planted, Fencing>;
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
        let refused = act_with(&mut cell, play);
        let refused = refused.unwrap_err();
        assert!(
            refused.starts_with("the step create_replacement refused:") && refused.contains(code),
            "{code}: {refused}"
        );
        assert_eq!(shard_record(&cell.setup), former, "{code}");
        assert_eq!(cell_records(&cell), before, "{code}");
    }
}

/// Each row leaves the state directory short of one requirement, and the change is refused with every record of
/// the directory and of the store byte for byte as it stood.
#[test]
fn the_change_is_refused_with_nothing_written_short_of_a_clean_stop_and_a_handed_back_device() {
    type Short = fn(&mut Cell);
    let rows: [(Short, &str); 13] = [
        (
            |cell| cell.lodge("end", 1, end_record(&cell.base, 1, Ended::Failed)),
            "cell-end.1 states no clean stop",
        ),
        (
            |cell| cell.lodge("end", 2, end_record(&cell.base, 2, Ended::Clean)),
            "cell-end.2 stands above the last start 1",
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
                let fixture = OpenRecord {
                    open: Opened::Warm,
                    reason_code: "Open".to_owned(),
                    reason: None,
                    generation: Some(4),
                    session: Some((4 << 32) + 2),
                    owner_file: true,
                    fallback: false,
                    unproven: false,
                    stop: None,
                    cut: None,
                };
                cell.started(2);
                cell.lodge("open", 2, open_record(&cell.base, 2, &fixture));
                cell.lodge("end", 2, end_record(&cell.base, 2, Ended::Clean));
            },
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
            "of another run, cycle or size",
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

/// A coverage page damaged ahead of the change, which the flip leaves unread, refuses the spare's open with no
/// driver started, and the check of a replace reads the refused open. A page past its cap, one of zero bytes
/// and one of whole entries that is one entry over, is refused at the sizing. A page whose file is gone reads
/// as a regression below the store's watermark.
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
        crate::soak::planted(
            &cell.setup.lock,
            Key::Page(shard, 0),
            read.version(),
            long.encode(),
        );
    };
    let over: Damage = |cell| {
        use crate::storage::page_coverage::{ENTRY_LEN, page_len, page_of};
        let record = shard_record(&cell.setup);
        let (cap, pages) = (record.page_cap.get() as usize, record.pages);
        let count = (cap - page_len(0)) / ENTRY_LEN + 1;
        let entry = |at: usize| {
            let mut entry = [0_u8; ENTRY_LEN];
            let key = at as u64 * u64::from(pages.get());
            entry[..8].copy_from_slice(&key.to_le_bytes());
            entry[32..40].copy_from_slice(&1_u64.to_le_bytes());
            entry[40..48].copy_from_slice(&1_u64.to_le_bytes());
            assert_eq!(page_of(entry[..32].try_into().unwrap(), pages), 0);
            entry
        };
        let (mut client, (shard, ..)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
        let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
        let over = CoveragePage {
            saturated: false,
            entries: (0..count).flat_map(entry).collect(),
            ..read.value().clone()
        };
        assert!(page_len(count - 1) <= cap && over.encoded_len() == page_len(count));
        assert!(over.encoded_len() > cap, "one entry over the cap");
        crate::soak::planted(
            &cell.setup.lock,
            Key::Page(shard, 0),
            read.version(),
            over.encode(),
        );
    };
    let missing: Damage = |cell| {
        let store = cell.base.state.join(crate::soak::STORE_DIR);
        std::fs::remove_file(store.join("page-1-0")).unwrap();
    };
    let damages = [
        (long, "sizing-pages"),
        (over, "sizing-pages"),
        (missing, "StoreError::Regression"),
    ];
    for (damage, code) in damages {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        damage(&cell);
        act(&mut cell).unwrap();
        cell.presented(SPARE);
        let (mut spare, drivers) = rig(&arena);
        cell.started(2);
        let run = cell.on(SPARE, 2);
        let tenured = tenured_by(&mut spare, &mut Doubled::new(), &cell.setup, run);
        assert_eq!(tenured.open, Opened::Refused, "{code}: {tenured:?}");
        assert_eq!(tenured.code, code, "{tenured:?}");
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
        let bytes = emptied.encode();
        crate::soak::planted(
            &cell.setup.lock,
            Key::Page(shard, page),
            read.version(),
            bytes,
        );
    }
    drop(client);
    assert!(covering > 0, "premise: the pages held A's invalidations");

    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let (gone, covered, class) = invalidated(&acts);
    let mut asks = vec![fill(gone, covered, class)];
    asks.extend(gets(&acts));
    let run = cell.on(SPARE, 2);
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
    let run = cell.on(SPARE, 2);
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
    let run = cell.on(SPARE, 2);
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
    filled_and_stopped(&cell, (&mut ahead, &mut doubled));
    act(&mut cell).unwrap();
    cell.presented(SPARE);
    let (mut spare, _) = rig(&arena);
    let run = cell.on(SPARE, 2);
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
        let run = cell.on(&former, ordinal);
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
        let run = cell.on(SPARE, 2);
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
                assert_eq!(tenured.code, "Exit::Retire fresh::Check::Acquire");
            }
        }
    }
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
        let refused =
            act_seen(&mut cell, (&device, &local), &Seen::default(), faithful).unwrap_err();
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

/// The fenced flip takes two empty listings of the displaced volume a settle apart, the earlier a settle behind
/// the request. A listing that holds this host's instance, the first or the second, two listings inside one
/// settle and a first listing inside one settle of the request are each refused `Conflict` by the flip, behind
/// the spare's naming and with the tenure ahead still in the shard record.
#[test]
fn the_flip_refuses_a_listing_that_holds_the_host_and_listings_inside_one_settle() {
    type Plant = fn(&str, &mut Fenced);
    let first: Plant = |instance, fenced| fenced.listings[0].rows = vec![instance.to_owned()];
    let second: Plant = |instance, fenced| fenced.listings[1].rows = vec![instance.to_owned()];
    let unsettled: Plant =
        |_, fenced| fenced.listings[1].at_us = fenced.listings[0].at_us + SETTLE_US - 1;
    let early: Plant = |_, fenced| fenced.requested_us = fenced.listings[0].at_us - SETTLE_US + 1;
    for plant in [first, second, unsettled, early] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let (former, before) = (shard_record(&cell.setup), cell_records(&cell));
        let mut fenced = settled();
        plant(&cell.host.0, &mut fenced);
        let refused = act_with(&mut cell, |(lost, spare), units| {
            fenced_as(Spare::new(spare, units), (lost, Health::Lost), 0, fenced)
        });
        let refused = refused.unwrap_err();
        assert!(
            refused.starts_with("the step flip_to refused:") && refused.contains("Conflict"),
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

/// The listings are taken once, behind the displacement's witness and ahead of the flip: at the fence's call the
/// shard record names the spare in its spare slot under the tenure ahead. A step that refuses ahead of the
/// witness leaves the fence unasked. A fence that fails is refused by its own name behind the five steps through
/// `displacement`, with the tenure ahead still in the shard record.
#[test]
fn the_listings_are_taken_once_behind_the_witness_and_not_behind_an_earlier_refusal() {
    use crate::failover::reconcile::Reconciler;
    let cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let former = shard_record(&cell.setup);
    let (lock, spare) = (&cell.setup.lock, VolumeId::new(SPARE).unwrap());
    let asked = std::cell::Cell::new(0);
    let fence = || {
        asked.set(asked.get() + 1);
        let (mut client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
        let named = *client
            .read::<ShardRecord>(Key::Shard(shard))
            .unwrap()
            .value();
        assert_eq!(
            (named.active, named.spare, named.generation),
            (former.active, Some((spare, host)), former.generation)
        );
        Ok(settled())
    };
    let third = VolumeId::new("vol-0aaaaaaaaaaaaaaaa").unwrap();
    let mut refused = Played {
        report: (former.active, Health::Lost),
        others: 0,
        provider: Spare::new(third, 1 << 20),
        fence,
    };
    let (client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
    let mut reconciler = Reconciler::new(client);
    let volumes = (former.active, spare);
    let unchanged = super::replace::changed(&mut reconciler, (shard, host), volumes, &mut refused);
    assert!(unchanged.is_err() && asked.get() == 0, "{unchanged:?}");
    drop(reconciler);

    let cell = Cell::new();
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let former = shard_record(&cell.setup);
    let lock = &cell.setup.lock;
    let asked = std::cell::Cell::new(0);
    let fence = || {
        asked.set(asked.get() + 1);
        let (mut client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
        let named = *client
            .read::<ShardRecord>(Key::Shard(shard))
            .unwrap()
            .value();
        assert_eq!(
            (named.active, named.spare, named.generation),
            (former.active, Some((spare, host)), former.generation)
        );
        Ok(settled())
    };
    let mut plays = Played {
        report: (former.active, Health::Lost),
        others: 0,
        provider: Spare::new(spare, (shape().bytes + (1 << 20)) / 4096),
        fence,
    };
    let (client, (shard, host, _)) = crate::soak::gated_client(lock).unwrap();
    let mut reconciler = Reconciler::new(client);
    let volumes = (former.active, spare);
    let changed = super::replace::changed(&mut reconciler, (shard, host), volumes, &mut plays);
    let changed = changed.unwrap();
    assert_eq!((asked.get(), &changed.fenced), (1, &settled()));
    assert_eq!(changed.behind.generation, former.generation.get() + 1);
    drop(reconciler);

    let mut cell = Cell::new();
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let former = shard_record(&cell.setup);
    let unread = |(lost, spare), units| Played {
        report: (lost, Health::Lost),
        others: 0,
        provider: Spare::new(spare, units),
        fence: || Err::<Fenced, _>("the boot clock".to_owned()),
    };
    let refused = act_with(&mut cell, unread).unwrap_err();
    assert!(
        refused.starts_with("the step displaced-listing refused: the boot clock;")
            && refused.contains(
                "(replacement, create_replacement, record_attach, add_spare, displacement)"
            ),
        "{refused}"
    );
    let named = shard_record(&cell.setup);
    assert_eq!(
        (named.active, named.generation),
        (former.active, former.generation)
    );
}

/// The identity record takes the spare last. A write that fails behind the flip, of the host-local record, of
/// the generation record or of the identity record ahead of its rename, leaves the identity of the volume
/// ahead. The start's admission then refuses the spare's device. So does the act of a start under the event
/// `replace`, which reads a device of another serial than the identity record's as a change of its own: it
/// exits 2 and writes nothing. A second run of the change, with the planted entry gone, is refused for the
/// state the cut left.
#[test]
fn a_change_cut_behind_the_flip_keeps_the_identity_of_the_volume_ahead_and_a_start_refuses_the_spare()
 {
    use super::super::cell::binding::shard_held;
    use super::super::cell::exercise::tenure_record;
    use super::super::cell::measure::{Unclaimed, admitted_by};
    use super::super::cell::replace::slotted;
    let rows = [
        (
            "authority.tmp",
            "the host-local record",
            "the device's kind states no volume ahead of its bind",
            "the shard record names",
        ),
        (
            "cell-generation.2.tmp",
            "cell-generation.2",
            "the device's kind states no volume ahead of its bind",
            "is not that of",
        ),
        (
            "cell-identity.tmp",
            "cell-identity: ",
            "cell-generation.2 stands, and a state directory takes one generation change",
            "cell-generation.2 stands: a cycle takes one change",
        ),
    ];
    for (staging, why, started, again) in rows {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        cell.lodge("tenure", 1, tenure_record(&cell.base, 1));
        let former = identity(&cell.base, &serial(&cell.ahead_volume()), NODES.0);
        let state = cell.base.state.clone();
        let cut = |volumes, units| {
            std::fs::write(state.join(staging), b"x").unwrap();
            faithful(volumes, units)
        };
        let refused = act_with(&mut cell, cut).unwrap_err();
        assert!(
            refused.contains(why) && refused.contains("the cycle is cut"),
            "{staging}: {refused}"
        );
        assert_eq!(
            shard_record(&cell.setup).active.as_str(),
            SPARE,
            "{staging}: the cut stands behind the flip"
        );
        let held_identity = state::read(&cell.base.state, IDENTITY).unwrap().unwrap();
        assert_eq!(held_identity, former, "{staging}");
        let line = identity(&cell.base, &serial(SPARE), NODES.1);
        let admitted = admitted_by(&cell.base.state, &line, Step::Bind, || {
            panic!("a standing identity record takes no claim")
        });
        let refused =
            matches!(&admitted, Err(Unclaimed::Refused(why)) if why.contains("or device"));
        assert!(refused, "{staging}: {admitted:?}");

        let before = held(&cell);
        let read = || shard_held(&cell.setup.lock);
        let ended = std::cell::Cell::new(None);
        let probed = Ok(spare_device(&cell));
        let given = (&cell.base, Event::Replace);
        let unstarted = slotted(probed, given, (true, None), &read, &ended);
        let (exit, told) = ended.take().expect("the start's act ends the start");
        assert!(unstarted.is_err() && exit == 2, "{staging}: {told}");
        assert!(told.contains(started), "{staging}: {told}");
        assert_eq!(held(&cell), before, "{staging}: the start's act wrote");

        std::fs::remove_file(cell.base.state.join(staging)).unwrap();
        let second = act(&mut cell).unwrap_err();
        assert!(second.contains(again), "{staging}: {second}");
        assert_eq!(
            state::read(&cell.base.state, IDENTITY).unwrap(),
            Some(former),
            "{staging}"
        );
    }
}

/// An entry at the staging name of a record the change writes, and a refusal record that a gated open retained,
/// each refuse the change ahead of the store's steps, with every record as it stood.
#[test]
fn a_staging_entry_of_a_record_the_change_writes_refuses_it_ahead_of_the_store_s_steps() {
    let refusal = format!("{}{}", crate::bind::REFUSAL_PREFIX, "0".repeat(64));
    for staging in [
        "authority.tmp",
        "cell-identity.tmp",
        "cell-generation.2.tmp",
        refusal.as_str(),
    ] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        std::fs::write(cell.base.state.join(staging), b"").unwrap();
        let before = held(&cell);
        let refused = act(&mut cell).unwrap_err();
        assert!(refused.contains(staging), "{staging}: {refused}");
        assert_eq!(held(&cell), before, "{staging}");
    }
}

/// A retirement marker that names the soak store refuses the change ahead of the store's client, and the marker
/// and every record stand as they stood.
#[test]
fn a_soak_store_its_retirement_marker_names_refuses_the_change_with_nothing_written() {
    use std::os::unix::fs::MetadataExt;
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let store = std::fs::metadata(cell.base.state.join(crate::soak::STORE_DIR)).unwrap();
    let born = store
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    let marker = format!("{} {}\n", store.ino(), born.unwrap().as_nanos());
    state::publish(&cell.base.state, "soak-store.retiring", marker.as_bytes()).unwrap();
    let before = held(&cell);
    let refused = act(&mut cell).unwrap_err();
    assert_eq!(refused, super::super::cell::owner::MARKED);
    assert_eq!(held(&cell), before);
}

/// The change reads the spare's root area and the node of the volume ahead before its first write. A byte other
/// than zero, a short or failed read and a volume ahead that stands at no node each refuse it with every record
/// as it stood.
#[test]
fn the_change_requires_a_blank_root_area_on_the_spare_and_a_node_of_the_volume_ahead() {
    let mut used = vec![0; ROOT_BYTES];
    used[ROOT_BYTES - 1] = 1;
    let rows = [
        (
            Seen {
                root: Ok(used),
                ..Seen::default()
            },
            "a byte other than zero at 32767",
        ),
        (
            Seen {
                root: Ok(vec![0; ROOT_BYTES - 1]),
                ..Seen::default()
            },
            "read 32767 of 32768 bytes",
        ),
        (
            Seen {
                root: Err("TimedOut".to_owned()),
                ..Seen::default()
            },
            "the spare's root area: TimedOut",
        ),
        (
            Seen {
                node: Err("NotFound".to_owned()),
                ..Seen::default()
            },
            "stands at no block node: NotFound",
        ),
    ];
    for (seen, why) in rows {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let (device, local, before) = (spare_device(&cell), cell.local(SPARE), held(&cell));
        let refused = act_seen(&mut cell, (&device, &local), &seen, faithful).unwrap_err();
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!(held(&cell), before, "{why}");
    }
}

/// The change judges and writes the directory its owner lock holds, whatever path the base's state names. The
/// base's state names a directory beside it that holds a custody mark of this boot and a mappings record, each
/// of which refuses a change that reads it. The change runs whole, its records stand in the lock's directory,
/// and the named directory holds its two entries alone. Under the lock of a directory with no start, a base
/// that names a directory with a clean stop is refused, and both directories stand as they stood.
#[test]
fn the_change_reads_and_writes_the_directory_of_its_owner_lock_whatever_the_base_names() {
    let mut cell = Cell::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
    let aside = cell.base.state.with_extension("aside");
    std::fs::create_dir(&aside).unwrap();
    let mark = super::super::cell::measure::UNSTOPPED;
    state::publish(&aside, mark, cell.host.1.as_bytes()).unwrap();
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&aside.join("mappings")).unwrap();
    let named = Base {
        state: aside.clone(),
        ..cell.base.clone()
    };
    let (device, local) = (spare_device(&cell), cell.local(SPARE));
    let given = Given {
        base: &named,
        host: (&cell.host.0, &cell.host.1),
        device: &device,
        local: &local,
        node: &|_| Ok(NODES.0.to_owned()),
        root: &|| Ok(vec![0; ROOT_BYTES]),
    };
    let value = acted(&mut cell.setup.lock, &given, faithful).unwrap();
    assert_eq!(value, record(&cell.setup, "cell-generation.2"));
    assert_eq!(shard_record(&cell.setup).active.as_str(), SPARE);
    let mut left: Vec<_> = (std::fs::read_dir(&aside).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, [mark, "mappings"]);
    std::fs::remove_dir_all(&aside).unwrap();

    let stopped = Cell::new();
    let (mut ahead, _) = rig(&arena);
    filled_and_stopped(&stopped, (&mut ahead, &mut Doubled::new()));
    let mut unstarted = Cell::new();
    let (device, local) = (spare_device(&stopped), stopped.local(SPARE));
    let given = Given {
        base: &stopped.base,
        host: (&stopped.host.0, &stopped.host.1),
        device: &device,
        local: &local,
        node: &|_| Ok(NODES.0.to_owned()),
        root: &|| Ok(vec![0; ROOT_BYTES]),
    };
    let before = (held(&stopped), held(&unstarted));
    let refused = acted(&mut unstarted.setup.lock, &given, faithful).unwrap_err();
    assert_eq!(refused, "no start of the cycle stands");
    assert_eq!((held(&stopped), held(&unstarted)), before);
}

/// The provider's stand-in lists the one volume it answers creates with, under the layout of the create, and no
/// other volume.
#[test]
fn the_provider_s_stand_in_lists_its_own_volume_alone() {
    let (own, other) = (
        VolumeId::new(SPARE).unwrap(),
        VolumeId::new("vol-0a").unwrap(),
    );
    let layout = Layout {
        units: 312,
        slots: 3,
        slot_units: 5,
        entries: 129,
    };
    let mut spare = Spare::new(own, 77);
    assert_eq!(spare.create("token", layout), Ok(own));
    let listed = ListedLayout {
        units: 77,
        layout: Some(layout),
    };
    assert_eq!(spare.read_volume(own), Ok(listed));
    assert_eq!(spare.read_volume(other), Err(Unlisted));
}

/// The command's listings read the clock behind each settle wait: over a clock that only the wait advances, the
/// request reading and the two listings stand one settle apart, and an unread clock refuses.
#[test]
fn the_command_s_listings_stand_one_settle_apart_behind_the_request_reading() {
    let now = std::cell::Cell::new(10);
    let waits = std::cell::Cell::new(0);
    let wait = |us| {
        now.set(now.get() + us);
        waits.set(waits.get() + 1);
    };
    let fenced = super::replace::timed(&|| Some(now.get()), &wait).unwrap();
    let expected = Fenced {
        requested_us: 10,
        listings: [listed(10 + SETTLE_US), listed(10 + 2 * SETTLE_US)],
        settle_us: SETTLE_US,
    };
    assert_eq!((fenced, waits.get()), (expected, 2));
    let unread = super::replace::timed(&|| None, &|_| {});
    assert_eq!(unread, Err("the boot clock".to_owned()));
}

struct Listing(Result<Vec<super::super::cell::units::Live>, String>);

impl super::super::cell::units::Units for Listing {
    fn active(
        &mut self,
        prefix: &str,
        _: u64,
    ) -> Result<Vec<super::super::cell::units::Live>, String> {
        assert_eq!(prefix, "made-run-1-4-", "the cycle's own units");
        self.0.clone()
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("replace stops no unit")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        unreachable!("replace reads no unit's environment")
    }
}

/// The command's exits ahead of its act, where the case runs in the host's PID namespace. It exits 2 for an
/// event other than `replace`, a missing word of the spare, an unread host identity, a held lifecycle lock, an
/// active unit of the cycle, a full state directory and a device the probe refuses. It exits 1 for a failed
/// listing of the units, a held owner lock, a custody mark of this boot, a standing mappings record and a state
/// directory with no start; the owner lock, the mark and the mappings record refuse ahead of the probe. Each row
/// leaves the state directory's entries as they stood and prints no line.
#[test]
fn replace_exits_2_for_its_words_a_busy_cycle_or_an_unread_device_and_1_for_a_cell_not_at_rest() {
    use super::super::cell::binding::{Host, OwnerLock};
    use super::super::cell::commands::own_euid;
    use super::super::cell::inputs::Reader;
    use super::super::cell::units::Live;
    use super::authority::{ATTACHMENT, INSTANCE, VOLUME};
    use super::commands_tests::custody::Cycle;
    use super::replace::{Reads, replaced_by};
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = crate::bind::fixture::Live::enter();
    let mut cycle = Cycle::new();
    std::fs::remove_file(cycle.state.join("mappings")).unwrap();
    let sample = crate::bind::mappings_tests::sample(None);
    let words = [
        (INSTANCE, sample.instance.as_str()),
        (VOLUME, SPARE),
        (ATTACHMENT, "attach-2"),
        ("EVENT", "replace"),
    ];
    for (name, word) in words {
        cycle.vars.insert(Reader::name(name), word.to_owned());
    }
    let locks = ["bind.lock", "cell-lifecycle.lock"];
    let entries = |cycle: &Cycle| {
        let mut names: Vec<_> = (std::fs::read_dir(&cycle.state).unwrap())
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| !locks.iter().any(|lock| name.as_os_str() == *lock))
            .collect();
        names.sort();
        names
    };
    let probed = std::cell::Cell::new(0);
    let identity = Some((sample.instance.clone(), sample.boot.clone()));
    let run = |cycle: &Cycle, live: Result<Vec<Live>, String>, read: bool, known: bool| {
        let (before, asked) = (entries(cycle), probed.get());
        let probe = |_: &Base, _: &OwnerLock| {
            probed.set(probed.get() + 1);
            match read {
                true => Ok(Device {
                    serial: serial(SPARE),
                    namespace: NODES.1.to_owned(),
                    size: 2 << 30,
                    step: Step::Bind,
                    bound: None,
                    resolved: None,
                    boot: sample.boot.clone(),
                }),
                false => Err("the serial is unreadable".to_owned()),
            }
        };
        let reads = Reads {
            identity: identity.clone().filter(|_| known),
            probe: &probe,
            node: &|_| Ok(NODES.0.to_owned()),
            root: &|_, _, _| Ok(vec![0; ROOT_BYTES]),
            clock: &|| Some(1),
            wait: &|_| {},
        };
        let mut out = Vec::new();
        let caller = (own_euid(), (0, &host));
        let exit = replaced_by(&cycle.var(), caller, |_| Listing(live), &reads, &mut out);
        assert_eq!(entries(cycle), before, "the state directory's entries");
        assert!(out.is_empty(), "no line");
        (exit, probed.get() - asked)
    };
    let idle = || Ok(Vec::new());

    assert_eq!(
        run(&cycle, idle(), false, true),
        (2, 1),
        "the probe refuses the device"
    );
    assert_eq!(run(&cycle, idle(), true, true), (1, 1), "no start stands");
    assert_eq!(
        run(&cycle, idle(), true, false),
        (2, 0),
        "the host's identity is unread"
    );
    let active = Live {
        unit: "made-run-1-4-1".to_owned(),
        state: Some("active".to_owned()),
        named: true,
    };
    assert_eq!(
        run(&cycle, Ok(vec![active]), true, true),
        (2, 0),
        "a unit is active"
    );
    let unlisted = Err("the listing failed".to_owned());
    assert_eq!(
        run(&cycle, unlisted, true, true),
        (1, 0),
        "the units do not list"
    );
    let held = super::super::io2::tenure_tests::lifecycle_once_free(&cycle.state).unwrap();
    assert_eq!(
        run(&cycle, idle(), true, true),
        (2, 0),
        "the lifecycle lock is held"
    );
    drop(held);
    let held = super::super::io2::tenure_tests::acquired_once_free(&cycle.state).unwrap();
    assert_eq!(
        run(&cycle, idle(), false, true),
        (1, 0),
        "the owner lock is held"
    );
    drop(held);
    let mark = super::super::cell::measure::UNSTOPPED;
    state::publish(&cycle.state, mark, sample.boot.as_bytes()).unwrap();
    assert_eq!(
        run(&cycle, idle(), false, true),
        (1, 0),
        "a custody mark of this boot"
    );
    std::fs::remove_file(cycle.state.join(mark)).unwrap();
    sample.write(&cycle.state.join("mappings")).unwrap();
    assert_eq!(
        run(&cycle, idle(), false, true),
        (1, 0),
        "a mappings record stands"
    );
    std::fs::remove_file(cycle.state.join("mappings")).unwrap();
    for (name, word) in [("EVENT", Some("return")), ("EVENT", None), (VOLUME, None)] {
        let kept = cycle.vars.clone();
        match word {
            Some(word) => cycle.vars.insert(Reader::name(name), word.to_owned()),
            None => cycle.vars.remove(&Reader::name(name)),
        };
        assert_eq!(run(&cycle, idle(), true, true), (2, 0), "{name}: {word:?}");
        cycle.vars = kept;
    }
    let room = super::super::cell::exercise::SCAN_ENTRIES - super::replace::RESERVE;
    for filler in entries(&cycle).len()..room {
        std::fs::write(cycle.state.join(format!("filler-{filler}")), b"").unwrap();
    }
    assert_eq!(run(&cycle, idle(), true, true), (1, 1), "the reserve fits");
    std::fs::write(cycle.state.join("filler-past"), b"").unwrap();
    assert_eq!(
        run(&cycle, idle(), true, true),
        (2, 0),
        "the reserve passes the bound"
    );
}

struct Watched<'w> {
    state: &'w std::path::Path,
    text: Vec<u8>,
    free: Vec<bool>,
    broken: bool,
}

impl std::io::Write for Watched<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        use super::super::cell::binding::OwnerLock;
        let cycle = super::super::cell::commands::lifecycle(self.state);
        let owner = OwnerLock::acquire(self.state);
        self.free.push(cycle.is_ok() && owner.is_ok());
        if self.broken {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.text.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The whole command over a cell whose first gated start stopped cleanly, where the case runs in the host's PID
/// namespace. It exits 0 behind one `GENERATION` line that is the lodged record, written with both locks free,
/// and the host-local record binds the spare under the pair a gated open demands. A writer that fails gives
/// exit 1 with the record standing.
#[test]
fn replace_runs_to_exit_0_with_its_generation_line_and_exit_1_where_the_line_does_not_print() {
    use super::super::cell::binding::{Host, OwnerLock};
    use super::super::cell::commands::own_euid;
    use super::super::cell::inputs::Reader;
    use super::authority::{ATTACHMENT, INSTANCE, VOLUME};
    use super::replace::{Reads, replaced_by};
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    for broken in [false, true] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let aside = cell.base.state.with_extension("aside");
        std::fs::create_dir(&aside).unwrap();
        let elsewhere = crate::bind::OwnerLock::acquire(&aside).unwrap();
        drop(std::mem::replace(&mut cell.setup.lock, elsewhere));
        let state = cell.base.state.to_str().unwrap().to_owned();
        let bytes = shape().bytes.to_string();
        let words = [
            ("RUN", RUN),
            ("CYCLE", "1"),
            ("DEVICE", "/dev/nvme2n1"),
            ("BYTES", bytes.as_str()),
            ("STATE", state.as_str()),
            ("LIMIT_S", "160"),
            ("WC_MANIFEST", "/etc/kestrike/wc.json"),
            ("EVENT", "replace"),
            (INSTANCE, cell.host.0.as_str()),
            (VOLUME, SPARE),
            (ATTACHMENT, "attach-2"),
        ];
        let var = |name: &str| {
            let word = words.iter().find(|(short, _)| Reader::name(short) == name);
            word.map(|(_, word)| std::ffi::OsString::from(word))
        };
        let device = spare_device(&cell);
        let now = std::cell::Cell::new(10);
        let reads = Reads {
            identity: Some(cell.host.clone()),
            probe: &|_: &Base, _: &OwnerLock| Ok(device.clone()),
            node: &|_| Ok(NODES.0.to_owned()),
            root: &|_, _, _| Ok(vec![0; ROOT_BYTES]),
            clock: &|| Some(now.get()),
            wait: &|us| now.set(now.get() + us),
        };
        let mut out = Watched {
            state: &cell.base.state,
            text: Vec::new(),
            free: Vec::new(),
            broken,
        };
        let idle = |_: &Base| Sleeping;
        let exit = replaced_by(&var, (own_euid(), (0, &host)), idle, &reads, &mut out);
        let lodged = state::read(&cell.base.state, "cell-generation.2").unwrap();
        let lodged = lodged.expect("the record stands");
        assert_eq!(out.free, [true], "one write, with both locks free");
        match broken {
            true => assert_eq!((exit, out.text.is_empty()), (1, true)),
            false => {
                assert_eq!(exit, 0);
                let text = String::from_utf8(out.text).unwrap();
                assert_eq!(text, format!("\nGENERATION {lodged}"));
                let value: Value = serde_json::from_str(lodged.trim_end()).unwrap();
                assert_eq!(
                    value["settle"],
                    serde_json::json!({"requested_us": 10, "settle_us": SETTLE_US})
                );
            }
        }
        let lock = crate::bind::OwnerLock::acquire(&cell.base.state).unwrap();
        let laid = LocalSource::local(&lock).unwrap();
        assert_eq!(laid.pair(), super::commands::demanded());
        assert_eq!(
            (
                laid.binding().volume.as_str(),
                laid.binding().attachment.as_str()
            ),
            (SPARE, "attach-2")
        );
        drop(lock);
        std::fs::remove_dir_all(&aside).unwrap();
    }
}

struct Sleeping;

impl super::super::cell::units::Units for Sleeping {
    fn active(
        &mut self,
        prefix: &str,
        _: u64,
    ) -> Result<Vec<super::super::cell::units::Live>, String> {
        assert_eq!(prefix, "simulated-1-", "the cycle's own units");
        Ok(Vec::new())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<super::super::cell::units::Stopped, String> {
        unreachable!("replace stops no unit")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        unreachable!("replace reads no unit's environment")
    }
}
