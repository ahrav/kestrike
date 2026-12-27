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

fn taken_over_at(
    ordinal: u64,
    lay: impl FnOnce(&Setup),
) -> (Former, Doubled, Succeeded, LocalRecord) {
    let mut doubled = Doubled::new();
    let former = former(&mut doubled, false);
    let arena = shape().arena(TestPlatform::heap(4096));
    let taking = taking(Some(words(former.session)));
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
