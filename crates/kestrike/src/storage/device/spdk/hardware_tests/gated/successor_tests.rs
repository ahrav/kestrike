use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use super::super::cell::measure::Stopped;
use super::super::cell::owner::Opened;
use super::super::cell::rules::{Arm, Event, OPENED_WARM};
use super::super::cell::sim::Sim;
use super::commands_tests::{
    FIRST_BOOT, Judged, Raised, SECOND_BOOT, acts, judge, killed, opening, remote,
};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, record, rig, shape, shard_record, tenured_by};
use super::successor::{self, ACTS, Listed, Record, SETTLE_US, Stated, Taking, Words};
use super::takeover::Form;
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Placement, Setup, owner_setup};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT};
use crate::failover::record::{Binding, LocalRecord};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, DeviceStatus, ReservationCommand};

const SUCCESSOR_INSTANCE: &str = "i-0bbbbbbbbbbbbbbb0";
const DETACHED_US: u64 = 1_700_000_000_000_000;

fn former_pair() -> Pair {
    crate::failover::fresh::tests::own()
}

fn former_binding() -> Binding {
    let record = crate::failover::fresh::tests::local_record();
    record.binding().clone()
}

pub(super) fn laid(setup: &mut Setup, pair: Pair) -> LocalRecord {
    let binding = Binding {
        instance: SUCCESSOR_INSTANCE.to_owned(),
        ..former_binding()
    };
    let record = super::authority::record(binding, pair);
    setup.lock.persist_local(&record).unwrap();
    record
}

pub(super) fn local<'s>(setup: &'s Setup, record: &LocalRecord) -> FreshRecords<'s> {
    FreshRecords {
        lock: &setup.lock,
        host: setup.host(),
        metadata: &Placement,
        binding: record.binding().clone(),
        key: record.pair().key,
    }
}

pub(super) fn carried(from: &Setup, to: &Setup) {
    copied(&from.state, &to.state);
}

/// The read of a start with no form.
fn recorded(dir: &std::path::Path, takes: bool, before: u64) -> i32 {
    successor::recorded_as(dir, (takes, None), before)
}

/// `open_restated` writes the open record at the name of start `named` again with `ordinal` as the start it
/// states and every other member as it stood, and returns the start that the record stated.
fn open_restated(dir: &std::path::Path, named: u64, ordinal: u64) -> u64 {
    let name = dir.join(format!("cell-open.{named}"));
    let text = std::fs::read_to_string(&name).unwrap();
    let mut open: serde_json::Value = serde_json::from_str(&text).unwrap();
    let stated = std::mem::replace(&mut open["ordinal"], ordinal.into());
    std::fs::write(&name, format!("{open}\n")).unwrap();
    stated.as_u64().expect("the open record states its start")
}

pub(super) fn copied(from: &std::path::Path, to: &std::path::Path) {
    use std::os::unix::fs::DirBuilderExt;
    let (source, target) = (
        from.join(crate::soak::STORE_DIR),
        to.join(crate::soak::STORE_DIR),
    );
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&target)
        .unwrap();
    for entry in std::fs::read_dir(&source).unwrap() {
        let name = entry.unwrap().file_name();
        std::fs::copy(source.join(&name), target.join(&name)).unwrap();
    }
}

pub(super) fn words(former_session: u64) -> Words {
    let listed = |at_us| Listed {
        at_us,
        volume: former_binding().volume,
        rows: vec![SUCCESSOR_INSTANCE.to_owned()],
    };
    Words {
        former: InstanceId::new(&former_binding().instance).unwrap(),
        session: former_session,
        detached_us: DETACHED_US,
        listings: [
            listed(DETACHED_US + SETTLE_US),
            listed(DETACHED_US + 2 * SETTLE_US),
        ],
    }
}

pub(super) fn taking(words: Option<Words>) -> Taking {
    let wall = Cell::new(DETACHED_US + 3 * SETTLE_US);
    Taking::new(words, Rc::new(move || Some(wall.replace(wall.get() + 1))))
}

struct Former {
    setup: Setup,
    session: u64,
    media: crate::storage::device::sim::Media,
}

fn former(doubled: &mut Doubled, shrinks: bool) -> Former {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = killed(&setup, &mut rig, doubled, shrinks);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    let session = opening(&setup.state, 1).session.unwrap();
    Former {
        media: Rc::clone(&rig.media),
        setup,
        session,
    }
}

struct Succeeded {
    setup: Setup,
    tenured: Tenured,
    judged: Option<Judged>,
    drivers: u32,
}

fn succeeded(
    former: &Former,
    doubled: &mut Doubled,
    arena: &BufferArena<TestPlatform>,
    (taking, pair, record_pair): (&Taking, Pair, Pair),
    judges: bool,
) -> Succeeded {
    let mut setup = owner_setup();
    let record = laid(&mut setup, record_pair);
    carried(&former.setup, &setup);
    succeeded_in(
        setup,
        &record,
        former,
        doubled,
        arena,
        (taking, pair),
        (1, judges),
    )
}

fn succeeded_in<'a>(
    setup: Setup,
    record: &LocalRecord,
    former: &Former,
    doubled: &mut Doubled,
    arena: &'a BufferArena<TestPlatform>,
    (taking, pair): (&Taking, Pair),
    (ordinal, judges): (u64, bool),
) -> Succeeded {
    let (mut rig, drivers): (Sim<'a>, _) = rig(arena);
    rig.media = Rc::clone(&former.media);
    if !(setup.state.join(format!("cell-start.{ordinal}"))).exists() {
        started(&setup, ordinal, BOOTS[usize::from(ordinal > 1)]);
    }
    entered(&setup, ordinal);
    if judges {
        super::super::cell::commands::taken(&setup.state, ordinal, FIRST_BOOT, true).unwrap();
    }
    let requested = AtomicBool::new(false);
    let (dir, ledger) = (setup.state.clone(), former.setup.state.clone());
    let run = || Run {
        pair,
        pattern: super::commands::counted(&acts()),
        local: Some(local(&setup, record)),
        successor: Some(taking),
        ..Run::of(ordinal)
    };
    let (tenured, judged) = match judges {
        false => (tenured_by(&mut rig, doubled, &setup, run()), None),
        true => std::thread::scope(|threads| {
            let client = threads.spawn(|| {
                let _requested = Raised(&requested);
                let mut remote = remote(&dir)?;
                let open = opening(&dir, ordinal);
                let event = (Event::Plain, Arm::Event);
                Ok::<_, String>(judge(&ledger, &mut remote, &open, event))
            });
            let run = Run {
                requested: Some(&requested),
                stops_at_open: false,
                ..run()
            };
            let tenured = tenured_by(&mut rig, doubled, &setup, run);
            (tenured, client.join().unwrap().ok())
        }),
    };
    Succeeded {
        setup,
        tenured,
        judged,
        drivers: drivers.get(),
    }
}

const BOOTS: [&str; 2] = [FIRST_BOOT, SECOND_BOOT];

fn started(setup: &Setup, ordinal: u64, boot: &str) {
    let start = serde_json::json!({
        "run": super::super::cell::sim::RUN,
        "cycle": super::super::cell::sim::CYCLE,
        "ordinal": ordinal,
        "boot_id": boot,
    });
    let name = setup.state.join(format!("cell-start.{ordinal}"));
    std::fs::write(name, format!("{start}\n")).unwrap();
}

fn entered(setup: &Setup, ordinal: u64) {
    let name = setup.state.join(format!("cell-tenure.{ordinal}"));
    std::fs::write(name, "{}\n").unwrap();
}

fn issued_by(doubled: &Doubled, pair: Pair) -> Vec<ReservationCommand> {
    let registry = doubled.registry().borrow();
    let logged = registry.log.iter().zip(&registry.issuers);
    (logged.filter(|(_, by)| **by == pair))
        .map(|(command, _)| *command)
        .collect()
}

pub(super) fn successor_record(setup: &Setup, ordinal: u64) -> (serde_json::Value, Record) {
    let name = successor::record_name(ordinal);
    let text = super::super::cell::state::read(&setup.state, &name).unwrap();
    let text = text.unwrap_or_else(|| panic!("{name} is absent"));
    let value = serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap();
    (value, Record::parse(&text).unwrap())
}

pub(super) fn outcomes(record: &Record) -> Vec<(&str, &str)> {
    (record.acts.iter())
        .map(|(act, _, outcome)| (act.as_str(), outcome.as_str()))
        .collect()
}

fn warm(setup: &Setup, ordinal: u64) -> Result<(), String> {
    let open = record(setup, &format!("cell-open.{ordinal}"));
    match open["open"].as_str() {
        Some("warm") => Ok(()),
        said => Err(format!(
            "the open record says {}",
            said.unwrap_or("nothing")
        )),
    }
}

pub(super) fn played(acts: usize) -> Vec<(&'static str, &'static str)> {
    let outcome = |act: &&'static str| match *act {
        "enroll" => (*act, "seen"),
        act => (act, "ok"),
    };
    ACTS[..acts].iter().map(outcome).collect()
}

fn hex(bytes: [u8; 16]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn a_successor_takes_the_carried_store_s_volume_warm_and_serves_what_the_former_owner_acknowledged()
{
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let before = doubled.registry().borrow().log.len();
    let arena = shape().arena(TestPlatform::heap(4096));
    let taking = taking(Some(words(former.session)));
    let pair = successor::pair();
    let took = succeeded(&former, &mut doubled, &arena, (&taking, pair, pair), true);
    let tenured = &took.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Warm, OPENED_WARM, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(tenured.ended, None, "{tenured:?}");
    let judged = took.judged.as_ref().expect("the client reached the owner");
    let result = &judged.as_ref().unwrap().0;
    assert!(result["ok"].as_bool().unwrap(), "{result}");
    assert_eq!(result["reason_code"], OPENED_WARM, "{result}");

    warm(&took.setup, 1).unwrap();
    let start = record(&took.setup, "cell-gated.1");
    assert_eq!(
        start.get("recovery"),
        Some(&serde_json::Value::Null),
        "{start}"
    );
    let open = record(&took.setup, "cell-open.1");
    assert_eq!(
        (&open["open"], &open["authority"], &open["coverage"]),
        (&"warm".into(), &"gated".into(), &"store".into()),
        "{open}"
    );
    assert_eq!(
        open["session"].as_u64(),
        Some(former.session + 2),
        "the successor's session is the former's generation at the next attempt: {open}"
    );
    let shard = shard_record(&took.setup);
    assert_eq!(
        (shard.owner, shard.standby),
        (successor::host(), None),
        "the takeover's write names the successor owner and clears the standby"
    );

    let (value, parsed) = successor_record(&took.setup, 1);
    let all = played(6);
    assert_eq!(outcomes(&parsed), all, "{value}");
    assert_eq!(
        (parsed.former, parsed.session),
        (Some(former.session), Some(former.session + 2)),
        "{value}"
    );
    assert_eq!(
        (&value["store"], &value["start"]),
        (&"carried".into(), &"takeover".into())
    );
    assert_eq!(value["settle_us"], 300_000_000_u64, "{value}");
    assert_eq!(value["detached_us"], DETACHED_US, "{value}");
    let taken_on_the_former: Vec<serde_json::Value> = (stored(&former.setup).iter())
        .map(|(name, bytes)| {
            use sha2::Digest;
            let digest = sha2::Sha256::digest(bytes);
            let sha256: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
            serde_json::json!({"name": name, "sha256": sha256})
        })
        .collect();
    assert!(taken_on_the_former.len() >= 3, "{taken_on_the_former:?}");
    assert_eq!(
        value["carried"].as_array(),
        Some(&taken_on_the_former),
        "the record's digests are those of the former owner's files, taken ahead of the \
         successor's first store call: {value}"
    );
    assert_ne!(
        stored(&took.setup),
        stored(&former.setup),
        "premise: the successor's tenure wrote the store it carried"
    );
    assert_eq!(
        value["former"]["instance"],
        former_binding().instance,
        "{value}"
    );
    assert_eq!(
        value["successor"]["instance"], SUCCESSOR_INSTANCE,
        "{value}"
    );
    let (theirs, own) = (hex(former_pair().exhid.bytes()), "02".repeat(16));
    assert_eq!(value["former"]["pair"]["host_id"], theirs, "{value}");
    assert_eq!(value["successor"]["pair"]["host_id"], own, "{value}");
    let reports = value["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 2, "{value}");
    let holders = |report: &serde_json::Value| -> Vec<String> {
        let rows = report["rows"].as_array().unwrap().iter();
        (rows.filter(|row| row["holder"] == true))
            .map(|row| row["host_id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        holders(&reports[0]),
        [theirs],
        "Report #1: the former holds"
    );
    assert_eq!(
        holders(&reports[1]),
        [own.as_str()],
        "Report #2: the successor holds"
    );
    assert_eq!(reports[1]["rows"].as_array().unwrap().len(), 1, "{value}");
    let instants: Vec<u64> = (value["acts"].as_array().unwrap().iter())
        .chain(reports)
        .map(|stamped| stamped["at_us"].as_u64().unwrap())
        .collect();
    assert!(
        instants.windows(2).all(|pair| pair[0] < pair[1]),
        "each act and each Report carries its own reading, in order: {instants:?}"
    );
    assert!(instants[0] >= DETACHED_US + 2 * SETTLE_US, "{instants:?}");
    parsed.held_to(&opening(&took.setup.state, 1)).unwrap();

    let commands = issued_by(&doubled, pair);
    let kinds: Vec<&str> = (commands.iter())
        .map(|command| match command {
            ReservationCommand::Register { .. } => "register",
            ReservationCommand::Report { .. } => "report",
            ReservationCommand::PreemptLineage(_) => "lineage",
            _ => "other",
        })
        .take(4)
        .collect();
    assert_eq!(kinds, ["report", "register", "lineage", "report"]);
    assert!(doubled.registry().borrow().log.len() > before);
    assert_eq!(took.drivers, 1, "one driver for the successor's tenure");
}

fn stored(setup: &Setup) -> Vec<(String, Vec<u8>)> {
    let store = setup.state.join(crate::soak::STORE_DIR);
    let mut held: Vec<(String, Vec<u8>)> = (std::fs::read_dir(&store).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .map(|name| (name.clone(), std::fs::read(store.join(&name)).unwrap()))
        .collect();
    held.sort();
    held
}

struct Refused {
    took: Succeeded,
    former: Former,
    doubled: Doubled,
    before: usize,
}

fn refused_by(
    plant: impl FnOnce(&mut Words, &Taking),
    pairs: (Pair, Pair),
    spoil: impl FnOnce(&Setup),
) -> Refused {
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let mut stated = words(former.session);
    let planted = taking(None);
    plant(&mut stated, &planted);
    let taking = taking(Some(stated));
    taking.unmarked.set(planted.unmarked.get());
    refused_over((former, doubled), &taking, pairs, spoil)
}

fn refused_over(
    (former, mut doubled): (Former, Doubled),
    taking: &Taking,
    (pair, record_pair): (Pair, Pair),
    spoil: impl FnOnce(&Setup),
) -> Refused {
    let before = doubled.registry().borrow().log.len();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut setup = owner_setup();
    let record = laid(&mut setup, record_pair);
    carried(&former.setup, &setup);
    spoil(&setup);
    let stood = (setup.state.join(crate::soak::STORE_DIR).exists()).then(|| stored(&setup));
    let by = (taking, pair);
    let took = succeeded_in(
        setup,
        &record,
        &former,
        &mut doubled,
        &arena,
        by,
        (1, false),
    );
    assert_eq!(took.tenured.open, Opened::Refused, "{:?}", took.tenured);
    assert_eq!(took.tenured.stopped, Stopped::Clean, "{:?}", took.tenured);
    assert_eq!(
        doubled.registry().borrow().log.len(),
        before,
        "the successor issued no reservation command"
    );
    assert_eq!(took.drivers, 0, "the successor started no driver");
    if let Some(stood) = stood.filter(|_| took.tenured.code == successor::CARRIED) {
        assert_eq!(
            stored(&took.setup),
            stood,
            "a refused store stays as it was carried"
        );
        let started = took.setup.state.join("cell-gated.1");
        assert!(!started.exists(), "no start record behind a refused store");
    }
    Refused {
        took,
        former,
        doubled,
        before,
    }
}

fn own() -> (Pair, Pair) {
    (successor::pair(), successor::pair())
}

fn unspoiled(_: &Setup) {}

type Plant<'p> = &'p dyn Fn(&mut Words, &Taking);
type Spoil<'s> = &'s dyn Fn(&Setup);

#[test]
fn listings_nearer_than_the_settle_time_or_naming_the_former_owner_end_at_the_mark_s_refusal() {
    let near = |words: &mut Words, _: &Taking| words.listings[1].at_us -= 1;
    let named = |words: &mut Words, _: &Taking| {
        let former = words.former.as_str().to_owned();
        words.listings[1].rows.push(former);
    };
    let early = |words: &mut Words, _: &Taking| {
        words.listings[0].at_us -= 1;
        words.listings[1].at_us -= 1;
    };
    let plants: [(&str, Plant<'_>); 3] = [("near", &near), ("named", &named), ("detach", &early)];
    for (what, plant) in plants {
        let refused = refused_by(plant, own(), unspoiled);
        let tenured = &refused.took.tenured;
        assert_eq!(
            (tenured.code.as_str(), tenured.reason.as_deref()),
            ("mark", Some("Conflict")),
            "{what}: {tenured:?}"
        );
        let (value, parsed) = successor_record(&refused.took.setup, 1);
        let mut expected = played(6);
        expected[5].1 = "Conflict";
        assert_eq!(outcomes(&parsed), expected, "{what}: {value}");
        assert_eq!(parsed.session, None, "{what}: {value}");
        assert_eq!(parsed.reports.len(), 0, "{what}: {value}");
        let open = record(&refused.took.setup, "cell-open.1");
        assert_eq!(
            (&open["open"], &open["reason_code"]),
            (&"refused".into(), &"mark".into()),
            "{what}: {open}"
        );
        let open = opening(&refused.took.setup.state, 1);
        parsed.held_to(&open).unwrap();
        let mut reported = value.clone();
        let behind = value["acts"][5]["at_us"].as_u64().unwrap() + 1;
        reported["reports"] = serde_json::json!([{"at_us": behind, "bytes": "", "rows": null}]);
        let reported = Record::parse(&format!("{reported}\n")).unwrap();
        assert_eq!(
            reported.held_to(&open),
            Err(
                "the record holds a Report with an act of the mark's sequence not played"
                    .to_owned()
            ),
            "{what}: a refused mark's record holds no Report"
        );
        let stored = shard_record(&refused.took.setup);
        assert_ne!(stored.owner, successor::host(), "{what}: no takeover write");
        assert_eq!(
            refused.before,
            refused.doubled.registry().borrow().log.len()
        );
        assert_eq!(
            refused.former.session,
            opening(&refused.former.setup.state, 1).session.unwrap()
        );
    }
}

#[test]
fn a_takeover_nominated_with_the_mark_skipped_is_refused_unfenced_with_no_device_command() {
    let unmarked = |_: &mut Words, taking: &Taking| taking.unmarked.set(true);
    let refused = refused_by(unmarked, own(), unspoiled);
    let tenured = &refused.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        ("Exit::Stopped", Some("takeover Unfenced")),
        "{tenured:?}"
    );
    let (value, parsed) = successor_record(&refused.took.setup, 1);
    let played = played(5);
    assert_eq!(outcomes(&parsed), played, "{value}");
    let stored = shard_record(&refused.took.setup);
    assert_eq!(
        (stored.standby, stored.owner == successor::host()),
        (Some(successor::host()), false),
        "the designation stands and the takeover wrote nothing"
    );
}

#[test]
fn a_successor_whose_pair_is_the_former_owner_s_is_refused_ahead_of_the_first_device_command() {
    let unplanted = |_: &mut Words, _: &Taking| {};
    let laid_plain = refused_by(unplanted, (successor::pair(), former_pair()), unspoiled);
    let tenured = &laid_plain.took.tenured;
    assert_eq!(tenured.code, "pair", "{tenured:?}");
    let (value, parsed) = successor_record(&laid_plain.took.setup, 1);
    assert_eq!(outcomes(&parsed), [], "{value}");
    assert_eq!(
        stored(&laid_plain.took.setup),
        stored(&laid_plain.former.setup)
    );

    let demanded = refused_by(unplanted, (former_pair(), former_pair()), unspoiled);
    let tenured = &demanded.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        ("enroll", Some("Persist(Key)")),
        "{tenured:?}"
    );
    let (value, parsed) = successor_record(&demanded.took.setup, 1);
    assert_eq!(
        outcomes(&parsed),
        [("attach", "ok"), ("enroll", "Persist(Key)")],
        "{value}"
    );
}

#[test]
fn a_carried_store_that_lacks_a_page_or_is_of_another_tenure_is_refused_with_nothing_written() {
    let unplanted = |_: &mut Words, _: &Taking| {};
    let store = |setup: &Setup| setup.state.join(crate::soak::STORE_DIR);
    let pageless = |setup: &Setup| std::fs::remove_file(store(setup).join("page-1-0")).unwrap();
    let shardless = |setup: &Setup| std::fs::remove_file(store(setup).join("shard-1")).unwrap();
    let storeless = |setup: &Setup| std::fs::remove_dir_all(store(setup)).unwrap();
    let spoils: [(&str, Spoil<'_>, &str); 3] = [
        ("page", &pageless, "coverage page 0 is absent"),
        ("shard", &shardless, "the store holds no shard record"),
        (
            "store",
            &storeless,
            "soak store: the state directory holds no store directory",
        ),
    ];
    for (what, spoil, why) in spoils {
        let refused = refused_by(unplanted, own(), spoil);
        let tenured = &refused.took.tenured;
        assert_eq!(
            (tenured.code.as_str(), tenured.reason.as_deref()),
            ("carried", Some(why)),
            "{what}: {tenured:?}"
        );
        if what == "store" {
            assert!(!store(&refused.took.setup).exists(), "no store is made");
        }
    }
    let fenced_later = |setup: &Setup| {
        use crate::failover::records::CoveragePage;
        use crate::storage::store::Key;
        let (mut client, (shard, _, _)) = crate::soak::gated_client(&setup.lock).unwrap();
        let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
        let raised = CoveragePage {
            fence: read.value().fence + 2,
            ..read.value().clone()
        };
        client.replace(&read, raised).unwrap();
    };
    let refused = refused_by(unplanted, own(), fenced_later);
    let tenured = &refused.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        (
            "carried",
            Some(
                "coverage page 0 is fenced at another session than \
                 KESTRIKE_CELL_FORMER_SESSION states"
            )
        ),
        "a page of another tenure's fence in the copy: {tenured:?}"
    );
    let later = |words: &mut Words, _: &Taking| words.session += 2;
    let elsewhere = |words: &mut Words, _: &Taking| {
        words.former = InstanceId::new("i-0cccccccccccccccc").unwrap();
    };
    let foreign = |words: &mut Words, _: &Taking| {
        words.listings[0].volume = "vol-0aaaaaaaaaaaaaaaa".to_owned();
    };
    let unlisted = |words: &mut Words, _: &Taking| words.listings[1].rows.clear();
    let plants: [(&str, Plant<'_>, &str); 4] = [
        ("session", &later, "KESTRIKE_CELL_FORMER_SESSION"),
        ("instance", &elsewhere, "KESTRIKE_CELL_FORMER_INSTANCE"),
        (
            "volume",
            &foreign,
            "KESTRIKE_CELL_LISTING_FIRST names another volume",
        ),
        (
            "unlisted",
            &unlisted,
            "KESTRIKE_CELL_LISTING_SECOND lists no attachment",
        ),
    ];
    for (what, plant, named) in plants {
        let refused = refused_by(plant, own(), unspoiled);
        let tenured = &refused.took.tenured;
        assert_eq!(tenured.code, "carried", "{what}: {tenured:?}");
        let reason = tenured.reason.as_deref().unwrap();
        assert!(reason.contains(named), "{what}: {reason}");
    }
}

#[test]
fn an_invalidation_the_former_owner_s_coverage_write_dropped_reads_check_2_on_the_successor() {
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, true);
    let arena = shape().arena(TestPlatform::heap(4096));
    let taking = taking(Some(words(former.session)));
    let pair = successor::pair();
    let took = succeeded(&former, &mut doubled, &arena, (&taking, pair, pair), true);
    assert_eq!(took.tenured.open, Opened::Warm, "{:?}", took.tenured);
    let judged = took.judged.expect("the client reached the owner");
    let result = judged.unwrap().0;
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["reason_code"], "check:2", "{result}");
}

fn taken_over() -> (Former, Doubled, Succeeded, LocalRecord) {
    taken_over_at(1, |_| {})
}

fn taken_over_as(given: Option<Form>) -> (Former, Doubled, Succeeded, LocalRecord) {
    taken_over_of(given, 1, |_| {})
}

fn taken_over_at(
    ordinal: u64,
    lay: impl FnOnce(&Setup),
) -> (Former, Doubled, Succeeded, LocalRecord) {
    taken_over_of(None, ordinal, lay)
}

fn taken_over_of(
    given: Option<Form>,
    ordinal: u64,
    lay: impl FnOnce(&Setup),
) -> (Former, Doubled, Succeeded, LocalRecord) {
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let arena = shape().arena(TestPlatform::heap(4096));
    let taking = taking(Some(words(former.session))).armed(given);
    let mut setup = owner_setup();
    let record = laid(&mut setup, successor::pair());
    carried(&former.setup, &setup);
    lay(&setup);
    let by = (&taking, successor::pair());
    let took = succeeded_in(
        setup,
        &record,
        &former,
        &mut doubled,
        &arena,
        by,
        (ordinal, false),
    );
    assert_eq!(took.tenured.open, Opened::Warm, "{:?}", took.tenured);
    assert_eq!(took.tenured.stopped, Stopped::Clean, "{:?}", took.tenured);
    (former, doubled, took, record)
}

#[test]
fn the_former_owner_s_acquire_behind_the_preempt_completes_with_a_reservation_conflict() {
    use crate::failover::fresh::Device;
    use crate::failover::restart::Failed;
    let (_former, doubled, _took, _) = taken_over();
    let own = former_pair();
    let registered = |pair: Pair| {
        let registry = doubled.registry().borrow();
        registry.entries.iter().any(|entry| entry.pair == pair)
    };
    assert!(
        !registered(own),
        "the preempt removed the former owner's registration"
    );
    assert!(registered(successor::pair()));
    let (disk, _control) = crate::host::fencer_tests::host(doubled.registry(), own, 7);
    let arena = crate::storage::gate_fixture::arena();
    let clock = crate::storage::gate_fixture::Ticking::default();
    let mut fencer = crate::host::fencer_tests::fencer_of(disk, own, &arena, &clock);
    fencer.set_host_id(own.exhid).unwrap();
    let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    assert_eq!(fencer.acquire(own), Err(Failed(Some(conflict))));
    let registry = doubled.registry().borrow();
    assert_eq!(
        (registry.log.last(), registry.issuers.last()),
        (
            Some(&ReservationCommand::Acquire { current: own.key }),
            Some(&own)
        ),
        "the table's log holds the refused command"
    );
    assert!(registry.entries.iter().all(|entry| entry.pair != own));
}

#[test]
fn the_record_s_reader_refuses_a_missing_act_another_tenure_and_a_member_out_of_form() {
    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    let text = super::super::cell::state::read(dir, "cell-successor.1")
        .unwrap()
        .unwrap();
    let open = opening(dir, 1);
    Record::parse(&text).unwrap().held_to(&open).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let altered = |alter: &dyn Fn(&mut serde_json::Value)| {
        let mut value = value.clone();
        alter(&mut value);
        format!("{value}\n")
    };
    let unmarked = altered(&|value| drop(value["acts"].as_array_mut().unwrap().pop()));
    let refused = Record::parse(&unmarked)
        .unwrap()
        .held_to(&open)
        .unwrap_err();
    assert!(refused.contains("lacks an act"), "{refused}");
    let another = altered(&|value| {
        let session = value["successor"]["session"].as_u64().unwrap();
        value["successor"]["session"] = (session + 2).into();
    });
    let refused = Record::parse(&another).unwrap().held_to(&open).unwrap_err();
    assert_eq!(
        refused,
        "the record names another tenure than the open record's"
    );
    let unordered = altered(&|value| value["acts"].as_array_mut().unwrap().swap(0, 1));
    assert!(
        Record::parse(&unordered)
            .unwrap_err()
            .contains("in that order")
    );
    let unknown = altered(&|value| value["beside"] = 1.into());
    assert!(
        Record::parse(&unknown)
            .unwrap_err()
            .contains("other members")
    );
    let missing = altered(&|value| drop(value.as_object_mut().unwrap().remove("writers")));
    assert!(
        Record::parse(&missing)
            .unwrap_err()
            .contains("other members")
    );
    let cold = altered(&|value| value["open"] = "cold".into());
    let refused = Record::parse(&cold).unwrap().held_to(&open).unwrap_err();
    assert_eq!(
        refused,
        "the record states another open than the open record"
    );
    let spaced = text.replace("\"form\":1", "\"form\": 1");
    assert!(Record::parse(&spaced).unwrap_err().contains("canonical"));
    let twice = text.replacen("{\"acts\":", "{\"form\":1,\"acts\":", 1);
    assert!(Record::parse(&twice).is_err(), "a member stated twice");
    assert!(Record::parse(text.trim_end()).is_err(), "no line feed");
    let named = |id: serde_json::Value| {
        let text = altered(&|value| value["former"]["instance"] = id.clone());
        Record::parse(&text).map(|record| record.former_instance)
    };
    assert_eq!(named(serde_json::Value::Null), Ok(None));
    for id in ["7", "\"\"", "\"the first host\""] {
        let id: serde_json::Value = serde_json::from_str(id).unwrap();
        let refused = named(id.clone()).unwrap_err();
        assert_eq!(refused, "the former's instance is no instance ID", "{id}");
    }
}

#[test]
fn a_takeover_s_record_whose_two_reports_show_one_holder_is_refused() {
    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    let text = super::super::cell::state::read(dir, "cell-successor.1")
        .unwrap()
        .unwrap();
    let open = opening(dir, 1);
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    let rows = |report: usize| value["reports"][report]["rows"].as_array().unwrap().len();
    assert_eq!(
        (rows(0), rows(1)),
        (1, 1),
        "premise: each Report holds one registrant, so either stands in the other's place"
    );
    assert_ne!(value["former"]["pair"], value["successor"]["pair"]);
    let refused =
        [(0, "former", "successor"), (1, "successor", "former")].map(|(kept, named, renamed)| {
            let mut one = value.clone();
            for member in ["bytes", "rows"] {
                one["reports"][1 - kept][member] = value["reports"][kept][member].clone();
            }
            one[renamed]["pair"] = value[named]["pair"].clone();
            Record::parse(&format!("{one}\n")).unwrap().held_to(&open)
        });
    let one_pair = "the record names one pair as the former owner's and the successor's";
    assert_eq!(
        refused,
        [Err(one_pair.to_owned()), Err(one_pair.to_owned())],
        "both Reports show the former's pair holding, then both the successor's"
    );
}

#[test]
fn a_report_of_reservation_type_zero_in_an_accepted_record_shows_nobody_holding() {
    let untyped = |value: &serde_json::Value, report: usize| {
        let mut zero = value.clone();
        let bytes = value["reports"][report]["bytes"].as_str().unwrap();
        assert_eq!(
            &bytes[8..10],
            "02",
            "premise: Report {report} states Exclusive Access in byte 4"
        );
        zero["reports"][report]["bytes"] = format!("{}00{}", &bytes[..8], &bytes[10..]).into();
        format!("{zero}\n")
    };
    let (former, mut doubled, took, record) = taken_over();
    let dir = &took.setup.state;
    let (value, _) = successor_record(&took.setup, 1);
    let open = opening(dir, 1);
    assert_eq!(
        recorded(dir, true, 0),
        0,
        "premise: the start's read passes the record as the owner wrote it"
    );
    let holder =
        "the Reports show another holder than the former owner first and the successor alone last";
    for report in [0, 1] {
        let line = untyped(&value, report);
        assert_eq!(
            Record::parse(&line).unwrap().held_to(&open),
            Err(holder.to_owned()),
            "type zero in Report {report} alone"
        );
        std::fs::write(dir.join("cell-successor.1"), line).unwrap();
        assert_eq!(recorded(dir, true, 0), 1, "Report {report}");
    }
    std::fs::write(dir.join("cell-successor.1"), format!("{value}\n")).unwrap();

    let again = restarted((&former, &mut doubled, took, &record));
    let dir = &again.setup.state;
    let (value, _) = successor_record(&again.setup, 2);
    assert_eq!(
        recorded(dir, false, 1),
        0,
        "premise: the start's read passes the restart's record as the owner wrote it"
    );
    let line = untyped(&value, 0);
    assert_eq!(
        Record::parse(&line).unwrap().held_to(&opening(dir, 2)),
        Err("the restart's first Report shows the successor's pair holding nothing".to_owned())
    );
    std::fs::write(dir.join("cell-successor.2"), line).unwrap();
    assert_eq!(recorded(dir, false, 1), 1, "the restart");
}

fn restarted(taken: (&Former, &mut Doubled, Succeeded, &LocalRecord)) -> Succeeded {
    restarted_at(taken, 2)
}

fn restarted_at(
    (former, doubled, took, record): (&Former, &mut Doubled, Succeeded, &LocalRecord),
    ordinal: u64,
) -> Succeeded {
    let arena = shape().arena(TestPlatform::heap(4096));
    let restart = taking(None);
    let by = (&restart, successor::pair());
    let start = (ordinal, false);
    succeeded_in(took.setup, record, former, doubled, &arena, by, start)
}

#[test]
fn the_successor_restarts_on_the_store_it_wrote_and_its_record_keeps_its_first_report() {
    let (former, mut doubled, took, record) = taken_over();
    let session = opening(&took.setup.state, 1).session.unwrap();
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Warm, OPENED_WARM, &Stopped::Clean),
        "{tenured:?}"
    );
    let (value, parsed) = successor_record(&again.setup, 2);
    assert!(!parsed.takeover, "{value}");
    assert_eq!(
        (&value["start"], &value["store"]),
        (&"restart".into(), &"own".into())
    );
    assert_eq!(
        parsed.session,
        Some(session + 2),
        "the restart's own bump: {value}"
    );
    let rows = value["reports"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{value}");
    assert_eq!(
        (&rows[0]["holder"], rows[0]["host_id"].as_str()),
        (&true.into(), Some("02".repeat(16).as_str())),
        "the first Report shows the successor's own registration holding: {value}"
    );
    parsed.held_to(&opening(&again.setup.state, 2)).unwrap();
    assert_eq!(again.drivers, 1);
    assert_eq!(
        (&value["behind"], &value["boot_id"], &value["tries"]),
        (
            &serde_json::json!({"boot_id": FIRST_BOOT, "ordinal": 1, "session": session}),
            &SECOND_BOOT.into(),
            &0.into()
        ),
        "the takeover's start with its boot and tenure, the restart's own boot, and no try \
         between the two: {value}"
    );
    let open = opening(&again.setup.state, 2);
    let parted = "the restart names no takeover that its tries alone part from its own start";
    for (member, stated) in [("ordinal", 7), ("ordinal", 2), ("tries", 1)] {
        let mut elsewhere = value.clone();
        match member {
            "tries" => elsewhere["tries"] = stated.into(),
            _ => elsewhere["behind"][member] = stated.into(),
        }
        let elsewhere = Record::parse(&format!("{elsewhere}\n")).unwrap();
        assert_eq!(
            elsewhere.held_to(&open),
            Err(parted.to_owned()),
            "{member} {stated}"
        );
    }
    let mut alone = value.clone();
    alone["behind"] = serde_json::Value::Null;
    alone["boot_id"] = serde_json::Value::Null;
    alone["tries"] = serde_json::Value::Null;
    let alone = Record::parse(&format!("{alone}\n")).unwrap();
    assert!(
        alone.held_to(&open).is_err(),
        "an accepted restart names its takeover"
    );
    let mut halved = value.clone();
    halved["boot_id"] = serde_json::Value::Null;
    assert!(
        Record::parse(&format!("{halved}\n")).is_err(),
        "the takeover's start is stated with the restart's own boot or not at all"
    );
    let dir = &again.setup.state;
    assert_eq!(
        (recorded(dir, false, 0), recorded(dir, false, 2)),
        (1, 1),
        "a start judges the start its launch made: neither a later one's records nor none"
    );
    assert_eq!(
        recorded(dir, false, 1),
        0,
        "a warm restart passes the start's verdict"
    );
    assert_eq!(
        recorded(dir, true, 1),
        1,
        "a restart's record behind a takeover's start"
    );
}

#[test]
fn a_restart_whose_first_report_names_nobody_is_refused_and_its_record_shows_the_empty_report() {
    let (former, mut doubled, took, record) = taken_over();
    {
        let mut registry = doubled.registry().borrow_mut();
        registry.entries.clear();
        registry.rtype = 0;
    }
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Refused Restart(Unheld)"),
        "{tenured:?}"
    );
    let (value, parsed) = successor_record(&again.setup, 2);
    assert_eq!((parsed.reports.len(), parsed.session), (1, None), "{value}");
    assert_eq!(
        value["reports"][0]["rows"],
        serde_json::json!([]),
        "{value}"
    );
    let bytes = value["reports"][0]["bytes"].as_str().unwrap();
    assert_eq!(
        &bytes[10..14],
        "0000",
        "the Report counts no registrant: {value}"
    );
    parsed.held_to(&opening(&again.setup.state, 2)).unwrap();
}

#[test]
fn a_restart_whose_first_report_names_a_second_holder_is_refused() {
    let (former, mut doubled, took, record) = taken_over();
    let again = restarted((&former, &mut doubled, took, &record));
    let open = opening(&again.setup.state, 2);
    let (value, parsed) = successor_record(&again.setup, 2);
    parsed.held_to(&open).unwrap();
    let bytes = value["reports"][0]["bytes"].as_str().unwrap();
    assert_eq!(&bytes[8..14], "020100", "one registrant under type 2");
    let row = &bytes[128..256];
    let beside = |host: &str, key: u64| {
        let mut two = value.clone();
        let raw: String = (key.to_le_bytes().iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let second = format!("{}{raw}{host}{}", &row[..16], &row[64..]);
        let (head, tail) = (&bytes[14..256], &bytes[256..]);
        two["reports"][0]["bytes"] = format!("{}020200{head}{second}{tail}", &bytes[..8]).into();
        let mut rows = value["reports"][0]["rows"].clone();
        let mut other = rows[0].clone();
        other["host_id"] = host.into();
        other["key"] = key.into();
        rows.as_array_mut().unwrap().push(other);
        two["reports"][0]["rows"] = rows;
        Record::parse(&format!("{two}\n")).unwrap().held_to(&open)
    };
    let own = &value["reports"][0]["rows"][0];
    let (host, key) = (
        own["host_id"].as_str().unwrap(),
        own["key"].as_u64().unwrap(),
    );
    assert_eq!(
        beside(host, key),
        Ok(()),
        "one pair through two controllers"
    );
    let two = "the restart's first Report shows another pair holding beside the successor's";
    let other = former_pair();
    assert_eq!(
        beside(&hex(other.exhid.bytes()), other.key.encode()),
        Err(two.to_owned())
    );
}

#[test]
fn a_restart_in_the_state_directory_of_a_host_that_never_took_over_is_refused_ahead_of_the_device()
{
    for carries in [true, false] {
        let mut doubled = Doubled::new();
        let former = former(&mut doubled, false);
        let before = doubled.registry().borrow().log.len();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut setup = owner_setup();
        let record = laid(&mut setup, successor::pair());
        if carries {
            carried(&former.setup, &setup);
        }
        let stood = carries.then(|| stored(&setup));
        let restart = taking(None);
        let by = (&restart, successor::pair());
        let took = succeeded_in(
            setup,
            &record,
            &former,
            &mut doubled,
            &arena,
            by,
            (1, false),
        );
        let tenured = &took.tenured;
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "carried"),
            "{tenured:?}"
        );
        let why = match carries {
            true => "the shard record names no tenure of this host",
            false => "the state directory holds no store directory",
        };
        assert!(
            tenured.reason.as_deref().unwrap().contains(why),
            "{tenured:?}"
        );
        assert_eq!(doubled.registry().borrow().log.len(), before);
        assert_eq!(took.drivers, 0);
        let store = took.setup.state.join(crate::soak::STORE_DIR);
        assert_eq!(store.exists(), carries, "no store is made");
        assert_eq!(stood, carries.then(|| stored(&took.setup)));
    }
}

#[test]
fn a_restart_behind_a_takeover_that_fell_back_is_refused_and_a_cold_open_fails_the_ask_for_warm() {
    let mut doubled = Doubled::new();
    let mut former = former(&mut doubled, false);
    let named = shard_record(&former.setup).checkpoint.unwrap();
    assert!(
        named.units > 1,
        "the premise: the former's checkpoint holds an entry: {named:?}"
    );
    former.media = crate::storage::device::sim::media(shape().bytes + 4096);
    let arena = shape().arena(TestPlatform::heap(4096));
    let taking = taking(Some(words(former.session)));
    let mut setup = owner_setup();
    let record = laid(&mut setup, successor::pair());
    carried(&former.setup, &setup);
    let by = (&taking, successor::pair());
    let took = succeeded_in(
        setup,
        &record,
        &former,
        &mut doubled,
        &arena,
        by,
        (1, false),
    );
    assert_eq!(took.tenured.open, Opened::Refused, "{:?}", took.tenured);
    let first = super::owner_tests::record(&took.setup, "cell-open.1");
    assert_eq!(first["fallback"], "dropped", "{first}");
    let before = doubled.registry().borrow().log.len();
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "carried",
            Some(
                "a restart follows an accepted takeover: start 1 is no accepted takeover of this \
                 run and cycle"
            )
        ),
        "{tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    assert_eq!(again.drivers, 0, "the refused restart starts no driver");

    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    let cold = |name: &str| {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["open"] = "cold".into();
        value["reason_code"] = "opened cold".into();
        if value.get("warm_reads_peak").is_some() {
            value["warm_reads_peak"] = serde_json::Value::Null;
        }
        std::fs::write(dir.join(name), format!("{value}\n")).unwrap();
    };
    cold("cell-open.1");
    cold("cell-successor.1");
    assert_eq!(
        warm(&took.setup, 1),
        Err("the open record says cold".to_owned())
    );
    let text = super::super::cell::state::read(dir, "cell-successor.1").unwrap();
    let held = Record::parse(&text.unwrap())
        .unwrap()
        .held_to(&opening(dir, 1));
    assert_eq!(
        held,
        Err("the open record says cold: a successor's start opens warm".to_owned())
    );
    assert_eq!(recorded(dir, true, 0), 1, "a cold open fails the start");
}

fn worded(words: &[(&str, &str)]) -> Result<Words, String> {
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let held = words.iter().find(|(word, _)| *word == short)?;
        Some(std::ffi::OsString::from(held.1))
    };
    Words::read(&var)
}

pub(super) const STATED: [(&str, &str); 5] = [
    ("FORMER_INSTANCE", "i-0123456789abcdef0"),
    ("FORMER_SESSION", "4294967298"),
    ("DETACHED_US", "1700000000000000"),
    (
        "LISTING_FIRST",
        "1700000300000000:vol-0123456789abcdef0:i-0bbbbbbbbbbbbbbb0",
    ),
    ("LISTING_SECOND", "1700000600000000:vol-0123456789abcdef0:"),
];

#[test]
fn the_takeover_s_words_read_as_stated_and_a_word_out_of_its_rule_is_refused_by_its_name() {
    let read = worded(&STATED).unwrap();
    assert_eq!(read.former.as_str(), "i-0123456789abcdef0");
    assert_eq!(
        (read.session, read.detached_us),
        (4_294_967_298, 1_700_000_000_000_000)
    );
    let first = Listed {
        at_us: 1_700_000_300_000_000,
        volume: "vol-0123456789abcdef0".to_owned(),
        rows: vec!["i-0bbbbbbbbbbbbbbb0".to_owned()],
    };
    let second = Listed {
        at_us: 1_700_000_600_000_000,
        volume: "vol-0123456789abcdef0".to_owned(),
        rows: Vec::new(),
    };
    assert_eq!(read.listings, [first, second]);
    let var = |name: &str| {
        let held = STATED.iter().find(|(word, _)| name.ends_with(word))?;
        Some(std::ffi::OsString::from(held.1))
    };
    let passed = Words::passed(&var).unwrap();
    let stated = STATED.map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), value.to_owned()));
    assert_eq!(passed, stated);
    assert_eq!(Words::names(), stated.map(|(name, _)| name));
    let number = Some("a whole number of digits alone, at most 18446744073709551615");
    let rows = [
        ("FORMER_INSTANCE", "vol-0123456789abcdef0", None),
        ("FORMER_SESSION", "4294967297", None),
        ("FORMER_SESSION", "2", None),
        ("FORMER_SESSION", "+4294967298", number),
        ("DETACHED_US", "1.7e15", number),
        ("LISTING_FIRST", "1700000300000000", None),
        (
            "LISTING_FIRST",
            ":vol-0123456789abcdef0:i-0bbbbbbbbbbbbbbb0",
            None,
        ),
        (
            "LISTING_FIRST",
            "1700000300000000:i-0bbbbbbbbbbbbbbb0",
            None,
        ),
        (
            "LISTING_FIRST",
            "1700000300000000:volume:i-0bbbbbbbbbbbbbbb0",
            None,
        ),
        (
            "LISTING_SECOND",
            "1700000600000000:vol-0123456789abcdef0:i-0bbbbbbbbbbbbbbb0,",
            None,
        ),
        (
            "LISTING_SECOND",
            "1700000600000000:vol-0123456789abcdef0:i-0bbb bbbb",
            None,
        ),
        ("LISTING_SECOND", "-1:vol-0123456789abcdef0:", None),
    ];
    for (short, value, rule) in rows {
        let mut words = STATED;
        let at = words.iter().position(|(word, _)| *word == short).unwrap();
        words[at].1 = value;
        let name = format!("KESTRIKE_CELL_{short}");
        let refused = match rule {
            Some(rule) => format!("{name}: {value}: {rule}"),
            None => name,
        };
        assert_eq!(worded(&words), Err(refused), "{short}={value}");
    }
    for (at, (short, _)) in STATED.iter().enumerate() {
        let mut words = STATED.to_vec();
        words.remove(at);
        let unset = format!("KESTRIKE_CELL_{short} is not set");
        assert_eq!(worded(&words), Err(unset), "{short} unset");
    }
}

#[test]
fn the_start_s_read_of_the_record_exits_1_where_the_reader_refuses_it_behind_an_accepted_open() {
    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    assert_eq!(recorded(dir, true, 0), 0);
    // The judged start's own open record states another start than its name, and nothing else changed.
    assert_eq!(open_restated(dir, 1, 3), 1);
    assert_eq!(recorded(dir, true, 0), 1, "cell-open.1 states start 3");
    open_restated(dir, 1, 1);
    assert_eq!(
        recorded(dir, true, 0),
        0,
        "cell-open.1 states start 1 again"
    );
    assert_eq!(
        recorded(dir, false, 0),
        1,
        "a takeover's record behind a restart"
    );
    let name = dir.join("cell-successor.1");
    let text = std::fs::read_to_string(&name).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    // A second Report that lists nobody has no holder that differs from a pair that the record lacks.
    let mut unnamed = value.clone();
    unnamed["successor"]["pair"] = serde_json::Value::Null;
    unnamed["reports"][1]["rows"] = serde_json::json!([]);
    let nobody = crate::storage::gate_fixture::encode_report(2, &[]);
    unnamed["reports"][1]["bytes"] = super::super::cell::tools::hex(&nobody).into();
    std::fs::write(&name, format!("{unnamed}\n")).unwrap();
    assert_eq!(recorded(dir, true, 0), 1, "no pair and no holder");
    drop(value["acts"].as_array_mut().unwrap().pop());
    std::fs::write(&name, format!("{value}\n")).unwrap();
    assert_eq!(recorded(dir, true, 0), 1, "a record with no mark act");
    std::fs::remove_file(&name).unwrap();
    assert_eq!(recorded(dir, true, 0), 1, "no record");
}

#[test]
fn a_store_with_no_volume_record_or_with_an_entry_of_the_successor_is_refused_as_carried() {
    let unplanted = |_: &mut Words, _: &Taking| {};
    let volumeless = |setup: &Setup| {
        let store = setup.state.join(crate::soak::STORE_DIR);
        let volume = format!("volume-{}", former_binding().volume);
        std::fs::remove_file(store.join(volume)).unwrap();
    };
    let refused = refused_by(unplanted, own(), volumeless);
    let tenured = &refused.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        (
            "carried",
            Some("the store holds no record of the bound volume")
        ),
        "{tenured:?}"
    );

    let near = |words: &mut Words, _: &Taking| words.listings[1].at_us -= 1;
    let Refused {
        took,
        former,
        mut doubled,
        before,
    } = refused_by(near, own(), unspoiled);
    assert_eq!(took.tenured.code, "mark", "{:?}", took.tenured);
    let stood = stored(&took.setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let again = taking(Some(words(former.session)));
    let record = laid_in(&took.setup);
    let by = (&again, successor::pair());
    let second = succeeded_in(
        took.setup,
        &record,
        &former,
        &mut doubled,
        &arena,
        by,
        (2, false),
    );
    let tenured = &second.tenured;
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "carried",
            Some("the volume record holds an entry of this host")
        ),
        "no act runs a second time: {tenured:?}"
    );
    assert_eq!(stored(&second.setup), stood);
    assert_eq!(doubled.registry().borrow().log.len(), before);
    assert_eq!(second.drivers, 0);
}

fn laid_in(setup: &Setup) -> LocalRecord {
    use crate::failover::restart::LocalSource;
    LocalSource::local(&setup.lock).unwrap()
}

#[test]
fn a_successor_s_own_store_is_no_carried_store_of_the_former_owner_s_tenure() {
    let (former, mut doubled, took, record) = taken_over();
    let before = doubled.registry().borrow().log.len();
    let stood = stored(&took.setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let again = taking(Some(words(former.session)));
    let by = (&again, successor::pair());
    let second = succeeded_in(
        took.setup,
        &record,
        &former,
        &mut doubled,
        &arena,
        by,
        (2, false),
    );
    let tenured = &second.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "carried"),
        "{tenured:?}"
    );
    let reason = tenured.reason.as_deref().unwrap();
    assert!(reason.contains("KESTRIKE_CELL_FORMER_SESSION"), "{reason}");
    assert_eq!(stored(&second.setup), stood);
    assert_eq!(doubled.registry().borrow().log.len(), before);
}

#[test]
fn the_reader_holds_each_member_of_the_record_to_its_form() {
    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    let text = super::super::cell::state::read(dir, "cell-successor.1")
        .unwrap()
        .unwrap();
    let open = opening(dir, 1);
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    type Alter = fn(&mut serde_json::Value);
    let unparsed: [(&str, Alter); 17] = [
        ("rows", |value| {
            value["reports"][0]["rows"] = serde_json::json!([])
        }),
        ("form", |value| value["form"] = 2.into()),
        ("start", |value| value["start"] = "flip".into()),
        ("store", |value| value["store"] = "own".into()),
        ("zone_loop", |value| {
            value["zone_loop"] = "the zone loop ran".into()
        }),
        ("waits", |value| value["waits"] = "one call".into()),
        ("settle_us", |value| value["settle_us"] = 1.into()),
        ("listings", |value| {
            drop(value["listings"].as_array_mut().unwrap().pop())
        }),
        ("bytes", |value| value["reports"][0]["bytes"] = "0G".into()),
        ("reports", |value| {
            let third = value["reports"][0].clone();
            value["reports"].as_array_mut().unwrap().push(third);
        }),
        ("carried order", |value| {
            value["carried"].as_array_mut().unwrap().swap(0, 1)
        }),
        ("carried twice", |value| {
            let first = value["carried"][0].clone();
            value["carried"].as_array_mut().unwrap().insert(0, first);
        }),
        ("sha256", |value| {
            value["carried"][0]["sha256"] = "A".repeat(64).into()
        }),
        ("carried member", |value| {
            value["carried"][0]["bytes"] = 1.into()
        }),
        ("read", |value| value["acts"][0]["act"] = "read".into()),
        ("instances", |value| {
            value["listings"][0]["instances"] = serde_json::json!([1])
        }),
        ("volume", |value| value["listings"][1]["volume"] = 1.into()),
    ];
    for (what, alter) in unparsed {
        let mut altered = value.clone();
        alter(&mut altered);
        assert!(Record::parse(&format!("{altered}\n")).is_err(), "{what}");
    }
    const HOLDER: &str = "the Reports show another holder";
    const READING: &str = "states no reading, or one below the reading before it";
    const MARK: &str = "the mark stands ahead of its second listing or more than 900 s behind it";
    const SETTLE: &str = "nearer than the settle time";
    const DIGEST: &str = "holds no digest of the carried store";
    let unheld: [(&str, Alter, &str); 20] = [
        (
            "enroll",
            |value| value["acts"][1]["outcome"] = "ok".into(),
            "lacks an act",
        ),
        (
            "mark ahead",
            |value| {
                let marked = value["acts"][5]["at_us"].as_u64().unwrap();
                value["listings"][1]["at_us"] = (marked + 1).into();
            },
            MARK,
        ),
        (
            "mark stale",
            |value| {
                let earlier = |reading: &mut serde_json::Value| {
                    *reading = (reading.as_u64().unwrap() - 700_000_000).into();
                };
                earlier(&mut value["detached_us"]);
                earlier(&mut value["listings"][0]["at_us"]);
                earlier(&mut value["listings"][1]["at_us"]);
            },
            MARK,
        ),
        (
            "report",
            |value| value["reports"][0]["at_us"] = 1.into(),
            READING,
        ),
        (
            "holder",
            |value| value["former"]["pair"]["host_id"] = "03".repeat(16).into(),
            HOLDER,
        ),
        (
            "former key",
            |value| value["former"]["pair"]["key"] = 7.into(),
            HOLDER,
        ),
        (
            "own key",
            |value| value["successor"]["pair"]["key"] = 7.into(),
            HOLDER,
        ),
        (
            "alone",
            |value| value["successor"]["pair"]["host_id"] = "03".repeat(16).into(),
            HOLDER,
        ),
        (
            "run",
            |value| value["run"] = "another".into(),
            "another run or cycle",
        ),
        (
            "cycle",
            |value| value["cycle"] = 2.into(),
            "another run or cycle",
        ),
        (
            "reason_code",
            |value| value["reason_code"] = "opened cold".into(),
            "states another open",
        ),
        (
            "reports",
            |value| value["reports"] = serde_json::json!([]),
            "holds no Report",
        ),
        (
            "act unread",
            |value| value["acts"][0]["at_us"] = serde_json::Value::Null,
            READING,
        ),
        (
            "act falls",
            |value| {
                let before = value["acts"][1]["at_us"].as_u64().unwrap();
                value["acts"][2]["at_us"] = (before - 1).into();
            },
            READING,
        ),
        (
            "report unread",
            |value| value["reports"][1]["at_us"] = serde_json::Value::Null,
            READING,
        ),
        (
            "report falls",
            |value| {
                let before = value["reports"][0]["at_us"].as_u64().unwrap();
                value["reports"][1]["at_us"] = (before - 1).into();
            },
            READING,
        ),
        (
            "detach near",
            |value| {
                let detached = value["detached_us"].as_u64().unwrap();
                value["detached_us"] = (detached + 1).into();
            },
            SETTLE,
        ),
        (
            "listings near",
            |value| {
                let first = value["listings"][0]["at_us"].as_u64().unwrap();
                value["listings"][0]["at_us"] = (first + 1).into();
            },
            SETTLE,
        ),
        (
            "no digest",
            |value| value["carried"] = serde_json::json!([]),
            DIGEST,
        ),
        (
            "digests unread",
            |value| value["carried"] = serde_json::Value::Null,
            DIGEST,
        ),
    ];
    for (what, alter, why) in unheld {
        let mut altered = value.clone();
        alter(&mut altered);
        let parsed = Record::parse(&format!("{altered}\n")).unwrap();
        let refused = parsed.held_to(&open).unwrap_err();
        assert!(refused.contains(why), "{what}: {refused}");
    }
    let mut other = value.clone();
    other["ordinal"] = 2.into();
    std::fs::write(dir.join("cell-successor.1"), format!("{other}\n")).unwrap();
    assert_eq!(recorded(dir, true, 0), 1, "a record of another start");
}

#[test]
fn the_launch_s_owner_names_the_successor_s_case_and_hands_its_unit_the_takeover_s_words() {
    use super::super::cell::binding::{Binder, Host};
    use super::super::cell::commands::Owner;
    use super::super::cell::measure::Steps;
    let setup = owner_setup();
    let inner = super::commands::ebs(Binder::new(Host::system(), setup.state.clone()), None);
    let inner = inner.unwrap();
    let words = vec![(
        "KESTRIKE_CELL_FORMER_SESSION".to_owned(),
        "4294967298".to_owned(),
    )];
    let owner = successor::Succeeding {
        inner: &*inner,
        case: successor::OWNER_CASE,
        passed: words.clone(),
    };
    assert_eq!(
        owner.case(),
        "storage::device::spdk::hardware_tests::gated::commands::successor_owner"
    );
    assert_eq!(
        successor::RESTART_CASE,
        "storage::device::spdk::hardware_tests::gated::commands::successor_restart_owner"
    );
    let mut passed = inner.passed();
    passed.extend(words);
    assert_eq!(owner.passed(), passed);
    let mut names = inner.read_names();
    names.extend(Words::names());
    assert_eq!(owner.read_names(), names);
    assert_eq!(owner.state_dir(), inner.state_dir());
    assert_eq!(owner.waits_behind_its_bind(), inner.waits_behind_its_bind());
}

#[test]
fn listings_of_the_future_in_nanoseconds_or_long_past_are_refused_ahead_of_the_end_of_the_owner_s_attach()
 {
    const AHEAD: u64 = 4 * SETTLE_US;
    let future = |words: &mut Words, _: &Taking| {
        words.detached_us += AHEAD;
        words.listings[0].at_us += AHEAD;
        words.listings[1].at_us += AHEAD;
    };
    let nanoseconds = |words: &mut Words, _: &Taking| {
        words.detached_us *= 1_000;
        words.listings[0].at_us *= 1_000;
        words.listings[1].at_us *= 1_000;
    };
    let past = |words: &mut Words, _: &Taking| {
        words.detached_us -= 1_000_000_000;
        words.listings[0].at_us -= 1_000_000_000;
        words.listings[1].at_us -= 1_000_000_000;
    };
    let plants: [(&str, Plant<'_>); 3] = [
        ("future", &future),
        ("nanoseconds", &nanoseconds),
        ("past", &past),
    ];
    for (what, plant) in plants {
        let refused = refused_by(plant, own(), unspoiled);
        let tenured = &refused.took.tenured;
        let why =
            "the second listing lies ahead of this host's reading or more than 900 s behind it";
        assert_eq!(
            (tenured.code.as_str(), tenured.reason.as_deref()),
            ("mark", Some(why)),
            "{what}: {tenured:?}"
        );
        let (value, parsed) = successor_record(&refused.took.setup, 1);
        assert_eq!(outcomes(&parsed), played(4), "{what}: {value}");
        let stored = shard_record(&refused.took.setup);
        assert_ne!(stored.owner, successor::host(), "{what}: no takeover write");
    }
}

#[test]
fn a_carried_store_whose_shard_record_names_no_checkpoint_of_the_former_tenure_is_refused() {
    let mut doubled = Doubled::new();
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let run = Run {
        stopped: true,
        ..Run::of(1)
    };
    let stopped = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(stopped.open, Opened::Refused, "{stopped:?}");
    let held = shard_record(&setup);
    assert_eq!(
        held.checkpoint, None,
        "premise: no checkpoint is named ahead of the first publish"
    );
    let generation = u32::try_from(held.generation.get()).unwrap();
    let session = crate::net::ownership::session_of(generation, held.attempts * 2);
    let former = Former {
        media: Rc::clone(&rig.media),
        setup,
        session,
    };
    let taking = taking(Some(words(session)));
    let refused = refused_over((former, doubled), &taking, own(), unspoiled);
    let tenured = &refused.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        (
            "carried",
            Some(
                "the shard record names no checkpoint of the tenure \
                 KESTRIKE_CELL_FORMER_SESSION states"
            )
        ),
        "{tenured:?}"
    );
}

#[test]
fn a_store_read_that_fails_ahead_of_an_act_is_recorded_as_read_and_ends_the_case_under_it() {
    // The store client's refusal of a record that it read and that then reads absent.
    const GONE: &str = "Store(Regression(Value(Shard(Shard(1)))))";
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let store = Rc::new(std::cell::RefCell::new(None::<std::path::PathBuf>));
    let (seen, calls) = (Rc::clone(&store), Cell::new(0_u64));
    let wall = move || {
        let call = calls.replace(calls.get() + 1);
        if let (0, Some(store)) = (call, seen.borrow().as_ref()) {
            std::fs::remove_file(store.join("shard-1")).unwrap();
        }
        Some(DETACHED_US + 3 * SETTLE_US + call)
    };
    let taking = Taking::new(Some(words(former.session)), Rc::new(wall));
    let located = |setup: &Setup| {
        *store.borrow_mut() = Some(setup.state.join(crate::soak::STORE_DIR));
    };
    let refused = refused_over((former, doubled), &taking, own(), located);
    let tenured = &refused.took.tenured;
    assert_eq!(
        (tenured.code.as_str(), tenured.reason.as_deref()),
        ("read", Some(GONE)),
        "the shard record went behind the attach's write: {tenured:?}"
    );
    let (value, parsed) = successor_record(&refused.took.setup, 1);
    assert_eq!(
        outcomes(&parsed),
        [("attach", "ok"), ("read", GONE)],
        "the failed read stands as the record's last entry, under its own name: {value}"
    );
    parsed
        .held_to(&opening(&refused.took.setup.state, 1))
        .unwrap();
}

#[test]
fn a_restart_wants_the_accepted_takeover_s_record_of_the_start_before_and_its_verdict_both_boots() {
    let (former, mut doubled, took, record) = taken_over();
    std::fs::remove_file(took.setup.state.join("cell-successor.1")).unwrap();
    let before = doubled.registry().borrow().log.len();
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "carried",
            Some("a restart follows an accepted takeover: cell-successor.1 is absent")
        ),
        "{tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    assert_eq!(again.drivers, 0);
    let (value, parsed) = successor_record(&again.setup, 2);
    assert_eq!(
        (&value["behind"], &value["boot_id"], &parsed.behind),
        (&serde_json::Value::Null, &serde_json::Value::Null, &None),
        "{value}"
    );

    let (former, mut doubled, took, record) = taken_over();
    {
        use crate::failover::records::ShardRecord;
        use crate::storage::store::Key;
        let (mut client, (shard, _, _)) = crate::soak::gated_client(&took.setup.lock).unwrap();
        let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        client.bump(&read).unwrap();
    }
    let before = doubled.registry().borrow().log.len();
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "carried",
            Some(
                "a restart follows an accepted takeover: the shard record names another tenure \
                 than the takeover's record"
            )
        ),
        "the store moved on behind the takeover's record: {tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    assert_eq!(again.drivers, 0);

    let (former, mut doubled, took, record) = taken_over();
    let again = restarted((&former, &mut doubled, took, &record));
    assert_eq!(again.tenured.open, Opened::Warm, "{:?}", again.tenured);
    let dir = &again.setup.state;
    assert_eq!(recorded(dir, false, 1), 0);
    started(&again.setup, 2, FIRST_BOOT);
    assert_eq!(
        recorded(dir, false, 1),
        1,
        "the restart's start record states another boot than its record"
    );
    started(&again.setup, 2, SECOND_BOOT);
    started(&again.setup, 1, SECOND_BOOT);
    assert_eq!(
        recorded(dir, false, 1),
        1,
        "the takeover's start record states another boot than the restart's record"
    );
    started(&again.setup, 1, FIRST_BOOT);
    assert_eq!(recorded(dir, false, 1), 0);
    let elsewhere = serde_json::json!({
        "run": super::super::cell::sim::RUN,
        "cycle": super::super::cell::sim::CYCLE + 1,
        "ordinal": 1,
        "boot_id": FIRST_BOOT,
    });
    std::fs::write(dir.join("cell-start.1"), format!("{elsewhere}\n")).unwrap();
    assert_eq!(
        recorded(dir, false, 1),
        1,
        "the takeover's start record is of another cycle"
    );
    started(&again.setup, 1, FIRST_BOOT);
    let name = dir.join("cell-successor.1");
    let text = std::fs::read_to_string(&name).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    value["ordinal"] = 3.into();
    std::fs::write(&name, format!("{value}\n")).unwrap();
    assert_eq!(
        recorded(dir, false, 1),
        1,
        "the record at the takeover's name states another start"
    );
    value["ordinal"] = 1.into();
    std::fs::write(&name, format!("{value}\n")).unwrap();
    assert_eq!(recorded(dir, false, 1), 0);
    // The judgment reads two open records by their names: the takeover's, behind the restart, and the
    // restart's own. Each is held to the start that its name states: the takeover's open record under
    // another ordinal, and the restart's, with nothing else changed, fail the judgment.
    for named in [1, 2] {
        assert_eq!(open_restated(dir, named, 3), named);
        assert_eq!(
            recorded(dir, false, 1),
            1,
            "cell-open.{named} states start 3"
        );
        open_restated(dir, named, named);
        assert_eq!(
            recorded(dir, false, 1),
            0,
            "cell-open.{named} states its own start again"
        );
    }
    drop(value["acts"].as_array_mut().unwrap().pop());
    std::fs::write(&name, format!("{value}\n")).unwrap();
    assert_eq!(
        recorded(dir, false, 1),
        1,
        "the takeover's record behind the restart no longer holds"
    );
}

#[test]
fn a_carried_store_with_a_link_a_file_past_a_record_s_size_or_too_many_files_is_refused() {
    let unplanted = |_: &mut Words, _: &Taking| {};
    let store = |setup: &Setup| setup.state.join(crate::soak::STORE_DIR);
    let linked = |setup: &Setup| {
        std::os::unix::fs::symlink("shard-1", store(setup).join("beside")).unwrap();
    };
    let long = |setup: &Setup| {
        std::fs::write(store(setup).join("beside"), vec![0_u8; (1 << 20) + 1]).unwrap();
    };
    let many = |setup: &Setup| {
        for file in 0..4096 {
            std::fs::write(store(setup).join(format!("beside-{file}")), "").unwrap();
        }
    };
    let turned = |setup: &Setup| {
        std::fs::rename(store(setup), setup.state.join("beside")).unwrap();
        std::os::unix::fs::symlink("beside", store(setup)).unwrap();
    };
    let spoils: [(&str, Spoil<'_>, &str); 4] = [
        ("link", &linked, "the store's beside: "),
        (
            "a link at the store's own name",
            &turned,
            "the store directory: ",
        ),
        (
            "long",
            &long,
            "the store's beside passes a record file's size",
        ),
        (
            "many",
            &many,
            "the store directory holds more than 4096 files",
        ),
    ];
    for (what, spoil, why) in spoils {
        let refused = refused_by(unplanted, own(), spoil);
        let tenured = &refused.took.tenured;
        assert_eq!(tenured.code, "carried", "{what}: {tenured:?}");
        let reason = tenured.reason.as_deref().unwrap();
        assert!(reason.starts_with(why), "{what}: {reason}");
        let (value, _) = successor_record(&refused.took.setup, 1);
        assert_eq!(
            value["carried"],
            serde_json::Value::Null,
            "{what}: a store that was not read whole states no digest: {value}"
        );
    }
}

/// The bound of a listing at half a record is the pending record's alone. A start with no form takes over a store whose
/// rows pass it: its own record states each file, fits a record file and is read back.
#[test]
fn a_start_with_no_form_takes_over_a_store_whose_listing_passes_half_a_record() {
    let limit = super::super::cell::state::TEXT_LIMIT;
    let files = std::cell::Cell::new(0);
    let (_former, _doubled, took, _) = taken_over_at(1, |setup| {
        let store = setup.state.join(crate::soak::STORE_DIR);
        for file in 0..2048 {
            std::fs::write(store.join(format!("{file:0>168}")), "").unwrap();
        }
        files.set(std::fs::read_dir(store).unwrap().count());
    });
    let (value, record) = successor_record(&took.setup, 1);
    let (listed, whole) = (value["carried"].to_string(), value.to_string());
    assert!(listed.len() > limit / 2 && whole.len() < limit);
    assert_eq!(record.carried, Some(files.get()));
    assert_eq!(recorded(&took.setup.state, true, 0), 0);
}

#[test]
fn a_restart_admits_the_start_records_a_refused_bind_left_and_no_start_that_entered_a_tenure() {
    let tried = |setup: &Setup| {
        started(setup, 1, FIRST_BOOT);
        started(setup, 2, FIRST_BOOT);
    };
    let (former, mut doubled, took, record) = taken_over_at(2, tried);
    let dir = took.setup.state.clone();
    assert_eq!(
        recorded(&dir, true, 1),
        0,
        "a takeover behind a start record with no tenure passes its start's verdict"
    );
    let session = opening(&dir, 2).session.unwrap();
    started(&took.setup, 3, SECOND_BOOT);
    started(&took.setup, 4, SECOND_BOOT);
    let again = restarted_at((&former, &mut doubled, took, &record), 5);
    let tenured = &again.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Warm, OPENED_WARM, &Stopped::Clean),
        "two start records with no tenure and no open stand between: {tenured:?}"
    );
    let (value, parsed) = successor_record(&again.setup, 5);
    assert_eq!(
        (&value["behind"], &value["boot_id"], &value["tries"]),
        (
            &serde_json::json!({"boot_id": FIRST_BOOT, "ordinal": 2, "session": session}),
            &SECOND_BOOT.into(),
            &2.into()
        ),
        "{value}"
    );
    parsed.held_to(&opening(&dir, 5)).unwrap();
    assert_eq!(recorded(&dir, false, 4), 0);

    type Lay = fn(&Setup);
    let forms: [(&str, Lay, &str); 4] = [
        (
            "a tenure and no open",
            |setup| {
                started(setup, 2, SECOND_BOOT);
                entered(setup, 2);
            },
            "cell-successor.2 is absent",
        ),
        (
            "an open and no tenure",
            |setup| {
                started(setup, 2, SECOND_BOOT);
                std::fs::write(setup.state.join("cell-open.2"), "{}\n").unwrap();
            },
            "start 2 left an open record and entered no tenure",
        ),
        ("no start record", |_| {}, "cell-start.2 is absent"),
        (
            "a start record of another cycle",
            |setup| {
                let elsewhere = serde_json::json!({
                    "run": super::super::cell::sim::RUN,
                    "cycle": super::super::cell::sim::CYCLE + 1,
                    "ordinal": 2,
                    "boot_id": SECOND_BOOT,
                });
                let name = setup.state.join("cell-start.2");
                std::fs::write(name, format!("{elsewhere}\n")).unwrap();
            },
            "cell-start.2 states no boot of this start",
        ),
    ];
    for (what, lay, why) in forms {
        let (former, mut doubled, took, record) = taken_over();
        lay(&took.setup);
        let before = doubled.registry().borrow().log.len();
        let again = restarted_at((&former, &mut doubled, took, &record), 3);
        let tenured = &again.tenured;
        let reason = format!("a restart follows an accepted takeover: {why}");
        assert_eq!(
            (
                tenured.open,
                tenured.code.as_str(),
                tenured.reason.as_deref()
            ),
            (Opened::Refused, "carried", Some(reason.as_str())),
            "{what}: {tenured:?}"
        );
        assert_eq!(doubled.registry().borrow().log.len(), before, "{what}");
        assert_eq!(again.drivers, 0, "{what}");
    }
}

/// `restart_behind` is the restart at start 3 of a successor whose accepted takeover is start 1, behind what
/// `lay` leaves in its state directory for start 2. It returns the restart with the count of device commands
/// that it issued.
fn restart_behind(lay: impl FnOnce(&Setup)) -> (Succeeded, usize) {
    restart_at(3, lay)
}

/// `restart_at` is the restart at start `ordinal` of a successor whose accepted takeover is start 1, behind
/// what `lay` leaves in its state directory for the starts between the two. It returns the restart with the
/// count of device commands that it issued.
fn restart_at(ordinal: u64, lay: impl FnOnce(&Setup)) -> (Succeeded, usize) {
    let (former, mut doubled, took, record) = taken_over();
    lay(&took.setup);
    let before = doubled.registry().borrow().log.len();
    let again = restarted_at((&former, &mut doubled, took, &record), ordinal);
    let issued = doubled.registry().borrow().log.len() - before;
    (again, issued)
}

/// `refused_behind` holds a restart at start 3 to the refusal of one that follows no accepted takeover, as
/// [`refused_at`] states it.
fn refused_behind(restart: &(Succeeded, usize), why: &str, what: &str) {
    refused_at(restart, 3, why, what);
}

/// `refused_at` holds a restart at start `ordinal` to the refusal of one that follows no accepted takeover,
/// for the reason `why`: a refused open under the code `carried`, no device command and no driver, and a
/// record that names no takeover and counts no try. The record is a restart's own, of the start `ordinal`,
/// and states that refused open; its members `behind`, `boot_id` and `tries` stand and are null. A takeover's
/// record holds none of the three, so a comparison that read an absent member as null would pass one.
fn refused_at((again, issued): &(Succeeded, usize), ordinal: u64, why: &str, what: &str) {
    let tenured = &again.tenured;
    let reason = format!("a restart follows an accepted takeover: {why}");
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (Opened::Refused, "carried", Some(reason.as_str())),
        "{what}: {tenured:?}"
    );
    assert_eq!((*issued, again.drivers), (0, 0), "{what}");
    let (value, parsed) = successor_record(&again.setup, ordinal);
    assert_eq!(
        (&value["tries"], &parsed.behind),
        (&serde_json::Value::Null, &None),
        "{what}: {value}"
    );
    assert_eq!(
        (value["start"].as_str(), parsed.takeover, parsed.ordinal),
        (Some("restart"), false, ordinal),
        "{what}: a restart's record of the requested start: {value}"
    );
    assert_eq!(
        (parsed.open.as_str(), parsed.reason_code.as_str()),
        ("refused", "carried"),
        "{what}: {value}"
    );
    let members = value.as_object().expect("the record is one object");
    for member in ["behind", "boot_id", "tries"] {
        assert_eq!(
            members.get(member),
            Some(&serde_json::Value::Null),
            "{what}: the member {member} stands and is null: {value}"
        );
    }
}

/// Takeover 1 is accepted. Start 2 then opened and served an operation with its endings record armed, and
/// the directory lost that start's tenure record and open record: its start record and `cell-endings.2`
/// stand. The entry proves, by its name, an owner that entered start 2, so start 2 is no try that a refused
/// bind left. The restart at start 3 is refused by the entry's name ahead of its count of tries, whatever
/// the entry holds: a whole line, nothing, a cut line or a directory. The record's own reader takes each of
/// the first three as what the row calls it.
#[test]
fn a_restart_is_refused_where_a_start_between_it_and_its_takeover_left_an_endings_entry() {
    use super::endings_tests::{taken, whole_line};
    let unentered = "cell-endings.2 stands with no tenure record of its start";
    let whole = whole_line(2);
    let rows = [
        ("whole", &whole[..], (1, false)),
        ("empty", &b""[..], (0, false)),
        ("cut", &whole[..17], (0, true)),
    ];
    for (what, held, read) in rows {
        let restart = restart_behind(|setup| {
            started(setup, 2, SECOND_BOOT);
            std::fs::write(setup.state.join("cell-endings.2"), held).unwrap();
            let lines = taken(&setup.state, 2);
            assert_eq!(lines, Ok(Some(read)), "the record's reader: {what}");
        });
        refused_behind(&restart, unentered, what);
    }
    let restart = restart_behind(|setup| {
        started(setup, 2, SECOND_BOOT);
        std::fs::create_dir(setup.state.join("cell-endings.2")).unwrap();
    });
    refused_behind(&restart, unentered, "a directory");
}

/// The same history at the command. Start 1 left its start and tenure records and an accepted open, as an
/// accepted takeover does, and start 2 its start record and `cell-endings.2`, with no open record. The command
/// `successor_restart` is a gated start, and a gated start asks the lookup of the start it stands behind ahead
/// of its launch. So the restart is refused there by the entry's name with exit 2: it launches no owner and
/// leaves no record of start 3, and the owner's refusal under the code `carried`, which the case above reads
/// from the owner's own restart, is not reached. A lookup that passed the entry over would answer start 1, and
/// the command would launch. The refusal ahead of the launch runs at every host. The command asks the host's PID
/// namespace ahead of its state directory, so its own rows run only where the process stands in that namespace.
#[test]
fn a_restart_s_command_is_refused_ahead_of_its_launch_where_an_endings_entry_stands_with_no_open_record_of_its_start()
 {
    use super::super::cell::exercise::{Exercise, composing, tenure_record};
    use super::super::cell::rules::Composition;
    use super::commands_tests::{Lingering, custody, opened_at};
    let _words = composing(Composition::Cache { named: None });
    let unopened = "cell-endings.2 stands with no open record of its start";
    let mut cycle = custody::Cycle::new();
    cycle.manifested();
    cycle.started(1);
    opened_at(&cycle, 1, true);
    let tenure = tenure_record(&cycle.base(), 1);
    std::fs::write(cycle.state.join("cell-tenure.1"), tenure).unwrap();
    cycle.started(2);
    std::fs::write(cycle.state.join("cell-endings.2"), b"").unwrap();
    let digest = super::super::cell::tools::sha256_of(custody::WORKLOAD);
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let plain = super::instants::Given::default();
    assert_eq!(
        super::commands::ahead_of_launch(&exercise, &digest, &plain),
        Err(unopened.to_owned()),
        "the restart's own refusal ahead of its launch"
    );
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the restart's command needs the host's PID namespace");
        return;
    }
    let launched = Cell::new(0);
    let launch: super::commands::Launch<'_, Lingering> = &|_, _, _, _, _, _| {
        launched.set(launched.get() + 1);
        0
    };
    let units = |_: &super::super::cell::inputs::Base| Lingering {
        ran: Vec::new(),
        stopped: Vec::new(),
        unit: String::new(),
    };
    let caller = (super::super::cell::commands::own_euid(), (0, &host));
    let exit = successor::start_over(&cycle.var(), false, caller, units, launch);
    assert_eq!(
        (exit, launched.get()),
        (2, 0),
        "the command exits 2 and launches no owner"
    );
    let third = std::fs::symlink_metadata(cycle.state.join("cell-start.3"));
    assert_eq!(
        third.map(drop).map_err(|error| error.kind()),
        Err(std::io::ErrorKind::NotFound),
        "no record of start 3"
    );
}

/// The same history with another record of start 2's owner as the one that survives, alone and empty: the
/// ready record behind its accepted open, the took record of an owner that held the device when it was cut,
/// the end record of one that ended, or the loaded record of one that was cut ahead of its open record. Each
/// proves an entered owner of start 2 by its name and refuses the
/// restart by that name.
#[test]
fn a_restart_is_refused_by_each_record_that_the_owner_of_a_start_between_left() {
    for kind in ["ready", "took", "end", "loaded"] {
        let name = format!("cell-{kind}.2");
        let restart = restart_behind(|setup| {
            started(setup, 2, SECOND_BOOT);
            std::fs::write(setup.state.join(&name), b"").unwrap();
        });
        let unentered = format!("{name} stands with no tenure record of its start");
        refused_behind(&restart, &unentered, kind);
    }
}

/// Takeover 1 is accepted. Start 2 left its start record and a ready entry, alone and empty, and start 3 its
/// start record alone, a try that a refused bind left. The restart at start 4 passes start 3 and is refused
/// for start 2 by the ready entry's name: the search holds each start between the restart and its takeover
/// to the names, and not the start right ahead of the restart alone.
#[test]
fn a_restart_is_refused_by_a_ready_entry_of_a_start_behind_a_try_that_it_passes() {
    let restart = restart_at(4, |setup| {
        started(setup, 2, SECOND_BOOT);
        std::fs::write(setup.state.join("cell-ready.2"), b"").unwrap();
        started(setup, 3, SECOND_BOOT);
    });
    let unentered = "cell-ready.2 stands with no tenure record of its start";
    refused_at(&restart, 4, unentered, "a ready entry behind a try");
}

/// Controls on directories that lost no record. Start 2 with its tenure record and its open record beside
/// its ready and endings records is a tenure that left no takeover's record, and the restart is refused as
/// before. Its open record states start 2, as the owner of that start writes it, and the cell's own reader
/// takes it at its name: a directory whose open record of start 2 stated another start would be no history
/// that lost no record. Start 2 with its start record alone is a try that a refused bind left: the restart
/// is admitted and counts it.
#[test]
fn a_restart_answers_as_before_where_the_start_between_lost_no_record() {
    let whole = restart_behind(|setup| {
        started(setup, 2, SECOND_BOOT);
        entered(setup, 2);
        let open = std::fs::read(setup.state.join("cell-open.1")).unwrap();
        std::fs::write(setup.state.join("cell-open.2"), open).unwrap();
        assert_eq!(open_restated(&setup.state, 2, 2), 1);
        let base = super::commands_tests::based(&setup.state);
        let read = super::super::cell::exercise::opening(&setup.state, 2, &base);
        let read = read.map(|read| read.map(|(open, _)| open.open));
        assert_eq!(read, Ok(Some(Opened::Warm)), "the open record of start 2");
        for kind in ["ready", "endings"] {
            std::fs::write(setup.state.join(format!("cell-{kind}.2")), b"{}\n").unwrap();
        }
    });
    refused_behind(&whole, "cell-successor.2 is absent", "an entered tenure");
    let (tried, _) = restart_behind(|setup| started(setup, 2, SECOND_BOOT));
    assert_eq!(tried.tenured.open, Opened::Warm, "{:?}", tried.tenured);
    let (value, _) = successor_record(&tried.setup, 3);
    assert_eq!(
        (&value["behind"]["ordinal"], &value["tries"]),
        (&1.into(), &1.into()),
        "one try stands between the takeover and the restart: {value}"
    );
}

const FORMS: [Form; 2] = [Form::Foreign, Form::Refused];

/// The line that `taking` writes for a start 1 of the run `run` with no tenure and the open `open`.
fn lined(taking: &Taking, (open, code): (&str, &str)) -> String {
    taking.line(&Stated {
        run: "run",
        cycle: 7,
        ordinal: 1,
        instance: SUCCESSOR_INSTANCE,
        pair: successor::pair(),
        open,
        code,
        session: None,
    })
}

/// The record of a start with no form whose open was refused at the mark, with no act and no Report.
const PLAYED_LINE: &str = concat!(
    r#"{"acts":[],"carried":null,"cycle":7,"detached_us":1700000000000000,"form":1,"former":null,"listings":[{"at_us":1700000300000000,"instances":["i-0bbbbbbbbbbbbbbb0"],"volume":"vol-0123456789abcdef0"},{"at_us":1700000600000000,"instances":["i-0bbbbbbbbbbbbbbb0"],"volume":"vol-0123456789abcdef0"}],"open":"refused","ordinal":1,"reason_code":"mark","reports":[],"run":"run","settle_us":300000000,"start":"takeover","store":"carried","successor":{"attempts":null,"generation":null,"host":2,"instance":"i-0bbbbbbbbbbbbbbb0","pair":{"host_id":"02020202020202020202020202020202","key":4294967298},"session":null},"waits":"the enrollment ran in a first call of the product's wait and the takeover in a second one, as a standby's process that was started again between the two","writers":"one host at a time wrote the store: the former owner's directory was copied and no two hosts wrote one store","zone_loop":"the harness established the mark this takeover starts from: it played the zone loop's record writes through the product's reconciler behind the provider's detach and both listings, with no attach recorded ahead of the attach, no end ahead of the detach, no live nomination, no fresh listing of its own and no host report read. The last listing that the product takes behind its read of the volume record is the second listing given again, so the exercise shows nothing of an attach between the two: the caller holds every attachment of the volume and lists them once more behind this act"}"#,
    "\n"
);

/// The record of a start with no form is one fixed text, byte for byte. A start armed `foreign` or `refused` parts from
/// it in three members alone: the sentence on its mark, held here by its count of bytes and its digest, the sentence on
/// the store's writers, held here by its text, and `detach` with its one value. Rejected: a writer that states the
/// played mark for such a start, one that states the played mark's writers for it, and one that leaves the member out.
#[test]
fn a_made_mark_s_record_parts_from_a_played_one_in_its_two_sentences_and_the_member_detach_alone() {
    assert_eq!(successor::MADE.len(), 456);
    let digest = super::super::cell::tools::sha256_of(successor::MADE.as_bytes());
    assert_eq!(&digest[..12], "80fd482372dc");
    let writers = "no two hosts wrote one store: the former owner's directory was copied while the former served";
    let open = ("refused", "mark");
    let taking = |form| self::taking(Some(words((1 << 32) | 2))).armed(form);
    let unarmed = self::taking(Some(words((1 << 32) | 2)));
    assert_eq!(lined(&unarmed, open), PLAYED_LINE);
    assert_eq!(lined(&taking(None), open), PLAYED_LINE);
    for form in FORMS {
        let line = lined(&taking(Some(form)), open);
        let mut value: serde_json::Value = serde_json::from_str(PLAYED_LINE.trim_end()).unwrap();
        value["zone_loop"] = successor::MADE.into();
        value["writers"] = writers.into();
        value["detach"] = "none".into();
        assert_eq!(line, format!("{value}\n"), "{form:?}");
        assert!(Record::parse(&line).unwrap().made, "{form:?}");
        assert!(!line.contains(successor::PLAYED), "{form:?}");
        assert!(!line.contains(successor::WRITERS), "{form:?}");
        let restart: serde_json::Value =
            serde_json::from_str(&lined(&self::taking(None).armed(Some(form)), open)).unwrap();
        assert_eq!(restart["start"], "restart");
        assert_eq!(restart.get("detach"), None, "{form:?}: a restart");
    }
}

/// The reader takes each of the two pairings whole and says which one it read: the sentence on the mark and the sentence
/// on the store's writers of one kind, with the member or without it. It refuses each crossing of them, a sentence on
/// the writers beside the other kind's mark among them, another value of the member, and the member in a restart's
/// record.
#[test]
fn the_reader_admits_the_two_whole_pairings_of_the_two_sentences_and_the_member_detach_alone() {
    let open = ("refused", "mark");
    let line = lined(&taking(Some(words((1 << 32) | 2))), open);
    let value: serde_json::Value = serde_json::from_str(&line).unwrap();
    let read = |(mark, writers): (&str, &str), detach: Option<serde_json::Value>| {
        let mut value = value.clone();
        value["zone_loop"] = mark.into();
        value["writers"] = writers.into();
        if let Some(detach) = detach {
            value["detach"] = detach;
        }
        Record::parse(&format!("{value}\n")).map(|record| record.made)
    };
    let played = (successor::PLAYED, successor::WRITERS);
    let made = (successor::MADE, successor::MADE_WRITERS);
    let none = || Some("none".into());
    assert_eq!(read(played, None), Ok(false));
    assert_eq!(read(made, none()), Ok(true));
    let crossed = Err("zone_loop states another sentence".to_owned());
    assert_eq!(read(played, none()), crossed);
    assert_eq!(read(made, None), crossed);
    let crossed = Err("writers states another sentence".to_owned());
    assert_eq!(read((played.0, made.1), None), crossed);
    assert_eq!(read((made.0, played.1), none()), crossed);
    let another = Err("detach states another word than none".to_owned());
    assert_eq!(read(made, Some("".into())), another);
    assert_eq!(read(made, Some("provider".into())), another);
    let untold = Err("detach is no text".to_owned());
    assert_eq!(read(made, Some(serde_json::Value::Null)), untold);
    assert_eq!(read(played, Some(serde_json::Value::Null)), untold);

    let line = lined(&taking(None), open);
    assert!(!Record::parse(&line).unwrap().made);
    let mut restart: serde_json::Value = serde_json::from_str(&line).unwrap();
    restart["detach"] = "none".into();
    let refused = Record::parse(&format!("{restart}\n")).unwrap_err();
    assert!(refused.contains("other members"), "{refused}");
}

/// A takeover on a made mark, over a former whose registration holds. Its record is the one that its open record
/// stands beside, and the start's own read takes it for the start's form alone. A played mark's record passes for a start
/// of no form alone.
#[test]
fn a_start_s_read_of_its_record_takes_the_mark_that_its_form_gives_and_no_other() {
    for given in [None, Some(Form::Foreign), Some(Form::Refused)] {
        let (_former, _doubled, took, _) = taken_over_as(given);
        let dir = &took.setup.state;
        let (value, parsed) = successor_record(&took.setup, 1);
        assert_eq!(parsed.made, given.is_some(), "{value}");
        assert_eq!(outcomes(&parsed), played(6), "{value}");
        parsed.held_to(&opening(dir, 1)).unwrap();
        for form in [None, Some(Form::Foreign), Some(Form::Refused)] {
            let expected = i32::from(form.is_some() != given.is_some());
            let read = successor::recorded_as(dir, (true, form), 0);
            assert_eq!(read, expected, "a record of {given:?} read as {form:?}");
        }
    }
}

/// A start armed `foreign` or `refused` whose open is refused, here at the mark, states the made mark as well: the
/// record says what the exercise was given, whatever became of it.
#[test]
fn a_refused_start_on_a_made_mark_states_the_made_mark() {
    for form in FORMS {
        let mut doubled = Doubled::new();
        let former = former(&mut doubled, false);
        let mut near = words(former.session);
        near.listings[1].at_us -= 1;
        let taking = taking(Some(near)).armed(Some(form));
        let refused = refused_over((former, doubled), &taking, own(), unspoiled);
        assert_eq!(refused.took.tenured.code, "mark", "{form:?}");
        let (value, parsed) = successor_record(&refused.took.setup, 1);
        assert!(parsed.made, "{value}");
        assert_eq!(value["open"], "refused", "{value}");
        assert_eq!(value["zone_loop"], successor::MADE, "{value}");
        parsed
            .held_to(&opening(&refused.took.setup.state, 1))
            .unwrap();
    }
}

/// A restart stands behind a takeover of the provider's detach and behind no takeover on a made mark: it is refused
/// ahead of the device, and its record names no takeover. The other side is the restart that `restarted` makes behind a
/// start of no form.
#[test]
fn a_restart_behind_a_takeover_on_a_made_mark_is_refused_ahead_of_the_device() {
    let (former, mut doubled, took, record) = taken_over_as(Some(Form::Foreign));
    let before = doubled.registry().borrow().log.len();
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    let why = "a restart follows an accepted takeover: start 1 took over on a mark that the exercise made, and no \
               restart stands behind one";
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (Opened::Refused, "carried", Some(why)),
        "{tenured:?}"
    );
    assert_eq!(doubled.registry().borrow().log.len(), before);
    assert_eq!(again.drivers, 0);
    let (value, parsed) = successor_record(&again.setup, 2);
    assert_eq!(parsed.behind, None, "{value}");
    let (former, mut doubled, took, record) = taken_over_as(None);
    let again = restarted((&former, &mut doubled, took, &record));
    assert_eq!(again.tenured.open, Opened::Warm, "{:?}", again.tenured);
}

/// The start over a launch that leaves the records of a takeover: it exits 0 where the record states the mark that the
/// start's word gives and 1 elsewhere, and hands the word to its owner's unit. A start that read its record as one of no
/// form would fail every armed start behind its accepted open. The start needs the host's PID namespace, and the case
/// returns with no row where the process runs in another one.
#[test]
fn an_armed_start_takes_the_record_of_a_made_mark_behind_its_launch_and_hands_its_unit_the_word() {
    use super::commands_tests::{Lingering, custody};
    let host = super::super::cell::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: an admitted start needs the host's PID namespace");
        return;
    }
    let takeover = |given: Option<Form>| {
        let (_former, _doubled, took, _) = taken_over_as(given);
        took.setup
    };
    let left = [None, Some(Form::Foreign)].map(|given| (given, takeover(given)));
    for word in [None, Some(Form::Foreign), Some(Form::Refused)] {
        for (given, from) in &left {
            let mut cycle = custody::Cycle::new();
            cycle.manifested();
            let stated = STATED.map(|(short, value)| (short, value.to_owned()));
            let armed = word.map(|word| ("TAKEOVER", word.word().to_owned()));
            let words = stated.into_iter().chain(armed);
            cycle
                .vars
                .extend(words.map(|(short, value)| (format!("KESTRIKE_CELL_{short}"), value)));
            let to = cycle.state.clone();
            let handed = std::cell::RefCell::new(Vec::new());
            let launch: super::commands::Launch<'_, Lingering> = &|_, _, _, _, owner, _| {
                handed.borrow_mut().extend(owner.passed());
                for kind in ["start", "open", "successor"] {
                    let name = format!("cell-{kind}.1");
                    std::fs::copy(from.state.join(&name), to.join(&name)).unwrap();
                }
                0
            };
            let units = |_: &super::super::cell::inputs::Base| Lingering {
                ran: Vec::new(),
                stopped: Vec::new(),
                unit: String::new(),
            };
            let caller = (super::super::cell::commands::own_euid(), (0, &host));
            let exit = successor::start_over(&cycle.var(), true, caller, units, launch);
            let expected = i32::from(word.is_some() != given.is_some());
            assert_eq!(exit, expected, "{word:?} over a record of {given:?}");
            let handed = handed.take();
            let passed = handed
                .iter()
                .find(|(name, _)| name == "KESTRIKE_CELL_TAKEOVER");
            let passed = passed.map(|(_, value)| value.as_str());
            assert_eq!(passed, word.map(Form::word));
        }
    }
}

/// The owner's command takes the mark from the word: `foreign` and `refused` give the made one and no word the played
/// one. The word `self` fits neither pairing, since that form's successor is the former's own host, and a restart takes
/// no word. Each refusal stands ahead of the takeover's five words.
#[test]
fn the_owner_s_command_takes_its_mark_from_the_word_and_refuses_self_and_a_restart_s_word() {
    let read = |word: &'static str, takes: bool| {
        let var = move |name: &str| {
            let short = name.strip_prefix("KESTRIKE_CELL_")?;
            if short == "TAKEOVER" {
                return Some(std::ffi::OsString::from(word));
            }
            assert!(
                matches!(word, "" | "foreign" | "refused") && takes,
                "{word}: a refusal reads {short}"
            );
            let held = STATED.iter().find(|(name, _)| *name == short)?;
            Some(std::ffi::OsString::from(held.1))
        };
        let taking = successor::taking_of(&var, takes)?;
        let line = lined(&taking, ("refused", "host"));
        Record::parse(&line).map(|record| record.made)
    };
    assert_eq!(read("", true), Ok(false));
    assert_eq!(read("foreign", true), Ok(true));
    assert_eq!(read("refused", true), Ok(true));
    assert_eq!(read("", false), Ok(false));
    let own = "KESTRIKE_CELL_TAKEOVER: self: the successor of this form is the former's own host";
    assert_eq!(read("self", true), Err(own.to_owned()));
    for word in ["self", "foreign", "refused"] {
        let restart = format!(
            "KESTRIKE_CELL_TAKEOVER: {word}: the second host's restart takes no form of a takeover"
        );
        assert_eq!(read(word, false), Err(restart));
    }
}

/// The second host's start, its owner and `successor` take no made mark beside an instant that either of its two readers
/// would hold, whichever variable names it: a start that took both would hold its own tenure and state a former that
/// served. A state of the write path is held under the event arm alone, the default, and a point and a crash's instant,
/// of a write or of a capture pass, under each arm. The instant `late` is no held one, and no start of a form runs under
/// it, so it is refused with them. A stream arms no hold and passes. The start and
/// `successor` end with 2 there and ask for no word beyond the
/// four that name the form, the arm and the instant, where an admitted pairing takes them on to the exercise's words.
#[test]
fn a_made_mark_stands_beside_no_held_instant_at_the_second_host() {
    use super::commands_tests::Lingering;
    let host = super::super::cell::binding::Host::system();
    let full = |short: &str| format!("KESTRIKE_CELL_{short}");
    let read = |form: Form, words: &[(&'static str, &'static str)]| {
        let asked = std::cell::RefCell::new(Vec::new());
        let var = |name: &str| {
            asked.borrow_mut().push(name.to_owned());
            let named = |(short, _): &&(&str, &str)| name == full(short);
            let form = [("TAKEOVER", form.word())];
            let held = form.iter().chain(words).chain(&STATED).find(named)?;
            Some(std::ffi::OsString::from(held.1))
        };
        let taken = successor::taking_of(&var, true).map(drop);
        assert_eq!(successor::unjoined(&var, form), taken, "{words:?}");
        let caller = (super::super::cell::commands::own_euid(), (0, &host));
        let launch: super::commands::Launch<'_, Lingering> =
            &|_, _, _, _, _, _| unreachable!("a start with no exercise");
        let units = |_: &super::super::cell::inputs::Base| unreachable!("no exercise");
        let start = || successor::start_over(&var, true, caller, units, launch);
        let successor = || super::takeover::successor_command(&var);
        let names = ["TAKEOVER", "ARM", "INSTANT", "POINT"].map(full);
        let commands: [Box<dyn FnOnce() -> i32>; 2] = [Box::new(start), Box::new(successor)];
        for command in commands {
            asked.borrow_mut().clear();
            assert_eq!(command(), 2, "{words:?}");
            let beyond = asked.borrow().iter().any(|name| !names.contains(name));
            assert_eq!(beyond, taken.is_ok(), "{words:?}: {asked:?}");
        }
        taken
    };
    let states = super::instant::Instant::ALL.map(|state| ("INSTANT", state.name()));
    let points = super::instant::Instant::POINTS.map(|point| ("POINT", point.name()));
    let crashes = [
        "late",
        "payload-write-outstanding",
        "suffix-write-outstanding",
        "walk-done",
        "unit-written",
        "units-verified",
        "publish-submitted",
        "publish-committed",
    ];
    let crashes = crashes.map(|word| ("INSTANT", word));
    let (event, control) = (("ARM", "event"), ("ARM", "control"));
    for form in FORMS {
        let word = form.word();
        let why = format!(
            "KESTRIKE_CELL_TAKEOVER: {word}: the second host's takeover stands beside no held instant and not beside late"
        );
        for state in states {
            assert_eq!(read(form, &[state]), Err(why.clone()));
            assert_eq!(read(form, &[state, event]), Err(why.clone()));
            assert_eq!(read(form, &[state, control]), Ok(()));
        }
        for held in points.into_iter().chain(crashes) {
            assert_eq!(read(form, &[held]), Err(why.clone()));
            assert_eq!(read(form, &[held, control]), Err(why.clone()));
        }
        assert_eq!(read(form, &[("INSTANT", "streaming")]), Ok(()));
        assert_eq!(read(form, &[("INSTANT", "")]), Ok(()));
    }
}
