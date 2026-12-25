use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use super::super::cell::measure::Stopped;
use super::super::cell::owner::Opened;
use super::super::cell::rules::{Arm, Event, OPENED_WARM};
use super::super::cell::sim::Sim;
use super::commands_tests::{FIRST_BOOT, Judged, Raised, acts, judge, killed, opening, remote};
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, record, rig, shape, shard_record, tenured_by};
use super::successor::{self, ACTS, Listed, Record, SETTLE_US, Taking, Words};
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

fn laid(setup: &mut Setup, pair: Pair) -> LocalRecord {
    let binding = Binding {
        instance: SUCCESSOR_INSTANCE.to_owned(),
        ..former_binding()
    };
    let record = super::authority::record(binding, pair);
    setup.lock.persist_local(&record).unwrap();
    record
}

fn local<'s>(setup: &'s Setup, record: &LocalRecord) -> FreshRecords<'s> {
    FreshRecords {
        lock: &setup.lock,
        host: setup.host(),
        metadata: &Placement,
        binding: record.binding().clone(),
        key: record.pair().key,
    }
}

fn carried(from: &Setup, to: &Setup) {
    use std::os::unix::fs::DirBuilderExt;
    let (source, target) = (
        from.state.join(crate::soak::STORE_DIR),
        to.state.join(crate::soak::STORE_DIR),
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

fn words(former_session: u64) -> Words {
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

fn taking(words: Option<Words>) -> Taking {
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

fn issued_by(doubled: &Doubled, pair: Pair) -> Vec<ReservationCommand> {
    let registry = doubled.registry().borrow();
    let logged = registry.log.iter().zip(&registry.issuers);
    (logged.filter(|(_, by)| **by == pair))
        .map(|(command, _)| *command)
        .collect()
}

fn successor_record(setup: &Setup, ordinal: u64) -> (serde_json::Value, Record) {
    let name = successor::record_name(ordinal);
    let text = super::super::cell::state::read(&setup.state, &name).unwrap();
    let text = text.unwrap_or_else(|| panic!("{name} is absent"));
    let value = serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap();
    (value, Record::parse(&text).unwrap())
}

fn outcomes(record: &Record) -> Vec<(&str, &str)> {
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

fn played(acts: usize) -> Vec<(&'static str, &'static str)> {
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
    let stored = shard_record(&took.setup);
    assert_eq!(
        (stored.owner, stored.standby),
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
    (pair, record_pair): (Pair, Pair),
    spoil: impl FnOnce(&Setup),
) -> Refused {
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let before = doubled.registry().borrow().log.len();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut stated = words(former.session);
    let planted = taking(None);
    plant(&mut stated, &planted);
    let taking = taking(Some(stated));
    taking.unmarked.set(planted.unmarked.get());
    let mut setup = owner_setup();
    let record = laid(&mut setup, record_pair);
    carried(&former.setup, &setup);
    spoil(&setup);
    let stood = (setup.state.join(crate::soak::STORE_DIR).exists()).then(|| stored(&setup));
    let by = (&taking, pair);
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
        parsed
            .held_to(&opening(&refused.took.setup.state, 1))
            .unwrap();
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
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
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
}

fn restarted(
    (former, doubled, took, record): (&Former, &mut Doubled, Succeeded, &LocalRecord),
) -> Succeeded {
    let arena = shape().arena(TestPlatform::heap(4096));
    let restart = taking(None);
    let by = (&restart, successor::pair());
    succeeded_in(took.setup, record, former, doubled, &arena, by, (2, false))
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
    let dir = &again.setup.state;
    for ordinal in [1, 2] {
        std::fs::write(dir.join(format!("cell-start.{ordinal}")), "{}\n").unwrap();
    }
    assert_eq!(
        successor::recorded(dir, false),
        0,
        "a warm restart passes the start's verdict"
    );
    assert_eq!(
        successor::recorded(dir, true),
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
fn a_successor_that_opens_cold_though_the_former_owner_s_device_holds_the_checkpoint_fails_the_ask_for_warm()
 {
    let mut doubled = Doubled::new();
    let mut former = former(&mut doubled, false);
    assert!(shard_record(&former.setup).checkpoint.is_some());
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
    let again = restarted((&former, &mut doubled, took, &record));
    let tenured = &again.tenured;
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened cold"),
        "{tenured:?}"
    );
    assert_eq!(
        warm(&again.setup, 2),
        Err("the open record says cold".to_owned())
    );
    let dir = &again.setup.state;
    let text = super::super::cell::state::read(dir, "cell-successor.2").unwrap();
    let held = Record::parse(&text.unwrap())
        .unwrap()
        .held_to(&opening(dir, 2));
    assert_eq!(
        held,
        Err("the open record says cold: a successor's start opens warm".to_owned())
    );
    for ordinal in [1, 2] {
        std::fs::write(dir.join(format!("cell-start.{ordinal}")), "{}\n").unwrap();
    }
    assert_eq!(
        successor::recorded(dir, false),
        1,
        "a cold open fails the start"
    );
}

fn worded(words: &[(&str, &str)]) -> Result<Words, String> {
    let var = |name: &str| {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let held = words.iter().find(|(word, _)| *word == short)?;
        Some(std::ffi::OsString::from(held.1))
    };
    Words::read(&var)
}

const STATED: [(&str, &str); 5] = [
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
    let rows = [
        ("FORMER_INSTANCE", "vol-0123456789abcdef0"),
        ("FORMER_SESSION", "4294967297"),
        ("FORMER_SESSION", "2"),
        ("FORMER_SESSION", "+4294967298"),
        ("DETACHED_US", "1.7e15"),
        ("LISTING_FIRST", "1700000300000000"),
        (
            "LISTING_FIRST",
            ":vol-0123456789abcdef0:i-0bbbbbbbbbbbbbbb0",
        ),
        ("LISTING_FIRST", "1700000300000000:i-0bbbbbbbbbbbbbbb0"),
        (
            "LISTING_FIRST",
            "1700000300000000:volume:i-0bbbbbbbbbbbbbbb0",
        ),
        (
            "LISTING_SECOND",
            "1700000600000000:vol-0123456789abcdef0:i-0bbbbbbbbbbbbbbb0,",
        ),
        (
            "LISTING_SECOND",
            "1700000600000000:vol-0123456789abcdef0:i-0bbb bbbb",
        ),
        ("LISTING_SECOND", "-1:vol-0123456789abcdef0:"),
    ];
    for (short, value) in rows {
        let mut words = STATED;
        let at = words.iter().position(|(word, _)| *word == short).unwrap();
        words[at].1 = value;
        let name = format!("KESTRIKE_CELL_{short}");
        assert_eq!(worded(&words), Err(name), "{short}={value}");
    }
    for (at, (short, _)) in STATED.iter().enumerate() {
        let mut words = STATED.to_vec();
        words.remove(at);
        let name = format!("KESTRIKE_CELL_{short}");
        assert_eq!(worded(&words), Err(name), "{short} unset");
    }
}

#[test]
fn the_start_s_read_of_the_record_exits_1_where_the_reader_refuses_it_behind_an_accepted_open() {
    let (_former, _doubled, took, _) = taken_over();
    let dir = &took.setup.state;
    std::fs::write(dir.join("cell-start.1"), "{}\n").unwrap();
    assert_eq!(successor::recorded(dir, true), 0);
    assert_eq!(
        successor::recorded(dir, false),
        1,
        "a takeover's record behind a restart"
    );
    let name = dir.join("cell-successor.1");
    let text = std::fs::read_to_string(&name).unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    drop(value["acts"].as_array_mut().unwrap().pop());
    std::fs::write(&name, format!("{value}\n")).unwrap();
    assert_eq!(
        successor::recorded(dir, true),
        1,
        "a record with no mark act"
    );
    std::fs::remove_file(&name).unwrap();
    assert_eq!(successor::recorded(dir, true), 1, "no record");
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
    let unparsed: [(&str, Alter); 10] = [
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
    ];
    for (what, alter) in unparsed {
        let mut altered = value.clone();
        alter(&mut altered);
        assert!(Record::parse(&format!("{altered}\n")).is_err(), "{what}");
    }
    let unheld: [(&str, Alter); 12] = [
        ("enroll", |value| value["acts"][1]["outcome"] = "ok".into()),
        ("mark ahead", |value| value["acts"][5]["at_us"] = 1.into()),
        ("mark stale", |value| {
            let second = value["listings"][1]["at_us"].as_u64().unwrap();
            value["acts"][5]["at_us"] = (second + 900_000_001).into();
        }),
        ("report", |value| value["reports"][0]["at_us"] = 1.into()),
        ("holder", |value| {
            value["former"]["pair"]["host_id"] = "03".repeat(16).into()
        }),
        ("former key", |value| {
            value["former"]["pair"]["key"] = 7.into()
        }),
        ("own key", |value| {
            value["successor"]["pair"]["key"] = 7.into()
        }),
        ("alone", |value| {
            value["successor"]["pair"]["host_id"] = "03".repeat(16).into()
        }),
        ("run", |value| value["run"] = "another".into()),
        ("cycle", |value| value["cycle"] = 2.into()),
        ("reason_code", |value| {
            value["reason_code"] = "opened cold".into()
        }),
        ("reports", |value| value["reports"] = serde_json::json!([])),
    ];
    for (what, alter) in unheld {
        let mut altered = value.clone();
        alter(&mut altered);
        let parsed = Record::parse(&format!("{altered}\n")).unwrap();
        assert!(parsed.held_to(&open).is_err(), "{what}");
    }
    std::fs::write(dir.join("cell-start.1"), "{}\n").unwrap();
    let mut other = value.clone();
    other["ordinal"] = 2.into();
    std::fs::write(dir.join("cell-successor.1"), format!("{other}\n")).unwrap();
    assert_eq!(
        successor::recorded(dir, true),
        1,
        "a record of another start"
    );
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
