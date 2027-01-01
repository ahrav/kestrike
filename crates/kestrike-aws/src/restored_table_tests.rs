//! The histories of a store table that goes while a handle has its name open, over `FakeTable`, where a test
//! deletes the table under a name and binds the name to a new one with the rows of a backup. Each case holds the
//! client to one rule: it acknowledges no write on a table other than the one its handle opened.

use std::time::Duration;

use kestrike::failover::reconcile::{ReconcileError, Reconciler};
use kestrike::failover::records::{CoveragePage, Layout, Reach, ShardRecord, VolumeId};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::dynamo::{Dynamo, Exchange, Fault};
use kestrike::storage::store::{
    Alarm, Ask, Bumped, Client as StoreClient, Item, Key, Read, StoreError, Version, Write,
};

use super::{DEADLINE, Log, NAME, coded, lost, metadata_address, record};
use crate::clock::Clock;
use crate::config::Config;
use crate::dynamo::Table;
use crate::fake_table::{Backup, Described, FakeTable, Plant, TABLE_ID};
use crate::loopback::{Manual, origin, service, warmed};

const RESTORED_ID: &str = "3f6e1b52-0c7d-4a89-8e21-5b9d7c4a6f10";
const MINUTE: Duration = Duration::from_secs(60);
const TABLE_THROTTLED: &str =
    "com.amazonaws.dynamodb.v20120810#ProvisionedThroughputExceededException";

type Handle = StoreClient<Dynamo<Table<FakeTable, Manual>>, Log>;

/// One table name, and the clock of the hosts that open it.
#[derive(Clone)]
struct Site {
    name: FakeTable,
    clock: Manual,
}

fn of(shard: u32) -> Shard {
    Shard::new(shard).unwrap()
}

impl Site {
    /// A table with the records of the shards 7 and 8.
    fn new() -> Self {
        let site = Self {
            name: FakeTable::new(),
            clock: Manual::at(origin()),
        };
        let mut maker = site.open(&Log::default());
        for shard in [7, 8] {
            let record = ShardRecord {
                shard: of(shard),
                ..record()
            };
            maker.create_shard(record).unwrap();
        }
        site
    }

    fn table(&self) -> Table<FakeTable, Manual> {
        let role = warmed(metadata_address(), &self.clock);
        let config = Config::new(service(DEADLINE), "us-east-1").unwrap();
        let client = crate::Client::new(config, self.name.clone(), role, self.clock.clone());
        Table::open(client, NAME).unwrap()
    }

    fn open(&self, log: &Log) -> Handle {
        StoreClient::open(Dynamo(self.table()), log.clone()).unwrap()
    }

    fn pass(&self, time: Duration) {
        self.clock.set(self.clock.now() + time);
    }

    /// The table goes, a minute passes, and the rows of `backup` stand under the name in a new table.
    fn restored(&self, backup: &Backup) {
        self.name.delete();
        self.pass(MINUTE);
        self.name.restore(backup, RESTORED_ID);
    }

    fn attempts(&self, shard: u32) -> u32 {
        let mut reader = self.open(&Log::default());
        let read: Result<Read<ShardRecord>, _> = reader.read(Key::Shard(of(shard)));
        read.unwrap().value().attempts
    }
}

fn read(handle: &mut Handle, shard: u32) -> Result<Read<ShardRecord>, StoreError> {
    handle.read(Key::Shard(of(shard)))
}

fn bump(handle: &mut Handle, shard: u32) -> Result<Bumped, StoreError> {
    let read = read(handle, shard)?;
    handle.bump(&read)
}

fn page(handle: &mut Handle, shard: u32) -> Result<Read<CoveragePage>, StoreError> {
    handle.read(Key::Page(of(shard), 0))
}

/// The page of `read` under the next fence.
fn fenced(read: &Read<CoveragePage>) -> CoveragePage {
    let page = read.value().clone();
    CoveragePage {
        fence: page.fence + 1,
        ..page
    }
}

/// The next shard record that the client reads names the store instance as its alarm. Behind that the client answers
/// each call itself and sends nothing more.
fn stopped(site: &Site, handle: &mut Handle) {
    if handle.alarm() == Alarm::Clear {
        assert_eq!(read(handle, 8).err(), Some(StoreError::Namespace));
    }
    assert_eq!(handle.alarm(), Alarm::Namespace);
    let sent = site.name.requests().len();
    assert_eq!(read(handle, 7).err(), Some(StoreError::Withdrawn));
    assert_eq!(bump(handle, 8).err(), Some(StoreError::Withdrawn));
    assert_eq!(site.name.requests().len(), sent);
}

#[test]
fn a_handle_of_the_lost_table_acknowledges_no_write_on_the_restored_one() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    let held = read(&mut former, 7).unwrap();
    let backup = site.name.backup();
    bump(&mut site.open(&Log::default()), 8).unwrap();
    assert_eq!(site.attempts(8), 1);
    site.restored(&backup);
    let row = site.name.item("shard#8").unwrap();
    assert_eq!(row["ver"]["N"], "1", "the acknowledged bump of shard 8");
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    // The next exact-version write is refused ahead of its request.
    let sent = site.name.requests().len();
    assert_eq!(former.bump(&held).err(), Some(StoreError::Namespace));
    assert_eq!(site.name.requests().len(), sent);
    stopped(&site, &mut former);
}

/// A call sends the exact writes of version 1 or the reads of its keys, and answers with the versions it names.
type Call = fn(&mut Table<FakeTable, Manual>, &[String]) -> Vec<Result<u64, Fault>>;

fn exact(keys: &[String]) -> Vec<(String, Write)> {
    let expect = Version::FIRST;
    let write = |key: &String| {
        (
            key.clone(),
            Write::Exact {
                expect,
                value: vec![2],
            },
        )
    };
    keys.iter().map(write).collect()
}

fn asked(
    table: &mut Table<FakeTable, Manual>,
    keys: &[String],
    ask: Ask,
) -> Vec<Result<u64, Fault>> {
    let writes = exact(keys);
    let writes: Vec<_> = writes
        .iter()
        .map(|(key, write)| (key.clone(), write))
        .collect();
    versions(table.write_asked(&writes, ask).0)
}

fn versions(written: Vec<Result<Version, Fault>>) -> Vec<Result<u64, Fault>> {
    written
        .into_iter()
        .map(|version| version.map(Version::get))
        .collect()
}

fn rows(read: Vec<Result<Option<Item>, Fault>>) -> Vec<Result<u64, Fault>> {
    let version = |item: Option<Item>| item.map_or(0, |item| item.version.get());
    read.into_iter().map(|item| item.map(version)).collect()
}

/// Each call that `Table` sends requests for, with the version it answers on the opened table.
const CALLS: [(&str, u64, Call); 8] = [
    ("get", 1, |table, keys| rows(vec![table.get(&keys[0])])),
    ("get_all", 1, |table, keys| rows(table.get_all(keys))),
    ("a create", 1, |table, keys| {
        let absent = format!("{}#absent", keys[0]);
        versions(vec![table.write(&absent, &Write::Create(vec![1]))])
    }),
    ("an exact write", 2, |table, keys| {
        versions(vec![table.write(&keys[0], &exact(keys)[0].1)])
    }),
    ("write_all", 2, |table, keys| {
        let writes = exact(keys);
        let writes: Vec<_> = writes
            .iter()
            .map(|(key, write)| (key.clone(), write))
            .collect();
        versions(table.write_all(&writes))
    }),
    ("a short ask", 2, |table, keys| {
        asked(table, keys, Ask::Short)
    }),
    ("the rest of an ask", 2, |table, keys| {
        asked(table, keys, Ask::Rest)
    }),
    ("a full ask", 2, |table, keys| asked(table, keys, Ask::Full)),
];

/// The description that names another table comes back behind a call, within the next one and ahead of the third.
#[test]
fn each_call_counts_ahead_of_the_change_of_tables_and_is_refused_from_then_on() {
    let refused = Fault::Error("ValidationException".to_owned());
    for (name, version, call) in CALLS {
        for key in [
            "shard#7",
            "volume#vol-0a",
            "page#7#0",
            "standbys#1",
            "replacement#7",
        ] {
            let site = Site::new();
            let keys = [key.to_owned(), "page#9#9".to_owned()];
            for (key, wid) in keys.iter().zip([[1; 16], [2; 16]]) {
                site.name.seed(key, 1, &[1], wid);
            }
            let backup = site.name.backup();
            let mut table = site.table();
            table.write("page#9#0", &Write::Create(vec![1])).unwrap();
            let all = |answer: &[Result<u64, Fault>], want: Result<u64, Fault>| {
                assert!(!answer.is_empty(), "{name} {key}");
                assert!(
                    answer.iter().all(|one| *one == want),
                    "{name} {key}: {answer:?} {want:?}"
                );
            };
            all(&call(&mut table, &keys), Ok(version));
            site.restored(&backup);
            all(&call(&mut table, &keys), Err(Fault::Transport));
            let lagging = Described::Lagging(Some(TABLE_ID.to_owned()));
            for described in [Described::Bound, lagging] {
                site.name.describe(described);
                let (sent, commits) = (site.name.requests().len(), site.name.commits());
                let answer = call(&mut table, &keys);
                assert_eq!(
                    site.name.commits(),
                    commits,
                    "{name} {key}: a write on the other table"
                );
                all(&answer, Err(refused.clone()));
                assert_eq!(site.name.requests().len(), sent, "{name} {key}");
            }
        }
    }
}

#[test]
fn a_handle_that_found_another_table_takes_no_page_of_it_and_writes_none_there() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    let held = page(&mut former, 7).unwrap();
    let held = former.replace(&held, fenced(&held)).unwrap();
    site.restored(&site.name.backup());
    let mut present = site.open(&Log::default());
    let theirs = page(&mut present, 7).unwrap();
    present.replace(&theirs, fenced(&theirs)).unwrap();
    assert_eq!(page(&mut former, 7).err(), Some(StoreError::Unavailable));
    let (sent, commits) = (site.name.requests().len(), site.name.commits());
    let taken = page(&mut former, 7);
    if let Ok(taken) = &taken {
        let _ = former.replace(taken, fenced(taken));
    }
    assert_eq!(site.name.commits(), commits, "a write on the other table");
    assert_eq!(taken.err(), Some(StoreError::Namespace));
    assert_eq!(site.name.requests().len(), sent);
    let over = former.replace(&held, fenced(&held)).err();
    assert_eq!(over, Some(StoreError::Withdrawn));
    stopped(&site, &mut former);
}

/// The second call finds the volume's record under the name and would return it as recorded.
#[test]
fn a_volume_is_not_recorded_by_a_row_that_stands_in_another_table() {
    let site = Site::new();
    let mut former = Reconciler::new(site.open(&Log::default()));
    site.restored(&site.name.backup());
    let volume = VolumeId::new("vol-0c").unwrap();
    let layout = Layout {
        units: 64,
        slots: 3,
        slot_units: 3,
        entries: 64,
    };
    let mut provision = || former.provision(of(7), volume, layout, Reach::Shared).err();
    let unknown = ReconcileError::Store(StoreError::Unknown);
    assert_eq!(provision(), Some(unknown));
    let sent = site.name.requests().len();
    let refused = ReconcileError::Store(StoreError::Namespace);
    assert_eq!(provision(), Some(refused));
    assert_eq!(site.name.requests().len(), sent);
}

#[test]
fn a_handle_that_only_reads_takes_no_row_of_a_table_that_came_behind_a_gap_it_read() {
    let site = Site::new();
    let mut reader = site.open(&Log::default());
    page(&mut reader, 7).unwrap();
    let backup = site.name.backup();
    site.name.delete();
    assert_eq!(page(&mut reader, 7).err(), Some(StoreError::Unavailable));
    site.pass(MINUTE);
    site.name.restore(&backup, RESTORED_ID);
    assert_eq!(page(&mut reader, 7).err(), Some(StoreError::Unavailable));
    assert_eq!(page(&mut reader, 7).err(), Some(StoreError::Namespace));
    stopped(&site, &mut reader);
}

#[test]
fn a_handle_that_wrote_ahead_of_the_restore_acknowledges_no_write_behind_it() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    let backup = site.name.backup();
    bump(&mut former, 7).unwrap();
    let held = read(&mut former, 8).unwrap();
    site.restored(&backup);
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

#[test]
fn a_write_that_arrives_once_another_table_has_the_name_is_not_acknowledged() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    let held = read(&mut former, 8).unwrap();
    let backup = site.name.backup();
    site.name.delete();
    site.pass(MINUTE);
    // Ahead of the write a description still shows the lost table, and behind it the restored one.
    site.name
        .describe(Described::Lagging(Some(TABLE_ID.to_owned())));
    let name = site.name.clone();
    site.name.at_arrival(move || {
        name.restore(&backup, RESTORED_ID);
        name.describe(Described::Bound);
    });
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

/// The handle's last call on its own table is recent as the write leaves and old as the reply comes back.
#[test]
fn a_write_that_is_out_while_the_table_changes_is_not_acknowledged() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    let held = read(&mut former, 8).unwrap();
    let (other, backup) = (site.clone(), site.name.backup());
    site.name.at_arrival(move || other.restored(&backup));
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

#[test]
fn a_clock_that_steps_back_lifts_no_refusal() {
    let site = Site::new();
    let mut table = site.table();
    let create = Write::Create(vec![1]);
    let then = site.clock.now();
    table.write("page#9#0", &create).unwrap();
    site.restored(&site.name.backup());
    assert_eq!(table.write("page#9#1", &create), Err(Fault::Transport));
    site.clock.set(then + Duration::from_secs(1));
    let refused = Fault::Error("ValidationException".to_owned());
    assert_eq!(table.write("page#9#2", &create), Err(refused.clone()));
    assert_eq!(table.get("page#9#1"), Err(refused));
}

#[test]
fn a_write_whose_reply_is_lost_with_the_table_is_not_acknowledged_on_the_next_one() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    let held = read(&mut former, 7).unwrap();
    let backup = site.name.backup();
    site.name.plant(lost());
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    assert_eq!(former.alarm(), Alarm::Clear);
    site.restored(&backup);
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

#[test]
fn a_write_left_unknown_is_not_read_back_from_the_restored_table() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    let held = read(&mut former, 7).unwrap();
    site.restored(&site.name.backup());
    site.name.plant(lost());
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    assert_eq!(site.name.item("shard#7").unwrap()["ver"]["N"], "2");
    assert_eq!(read(&mut former, 7).err(), Some(StoreError::Unavailable));
    stopped(&site, &mut former);
}

#[test]
fn a_table_that_is_away_for_a_minute_and_comes_back_as_another_stops_a_handle_that_asked_meanwhile()
{
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    let held = read(&mut former, 8).unwrap();
    let backup = site.name.backup();
    site.name.delete();
    for _ in 0..6 {
        assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
        assert_eq!(read(&mut former, 8).err(), Some(StoreError::Unavailable));
        site.pass(MINUTE / 6);
    }
    site.name.restore(&backup, RESTORED_ID);
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

#[test]
fn a_handle_that_was_told_of_no_table_trusts_no_earlier_reply() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    let held = read(&mut former, 8).unwrap();
    let backup = site.name.backup();
    site.name.delete();
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    site.pass(Duration::from_secs(1));
    site.name.restore(&backup, RESTORED_ID);
    assert_eq!(former.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut former);
}

#[test]
fn a_table_that_is_away_for_a_minute_and_comes_back_as_itself_stops_no_handle() {
    let site = Site::new();
    let mut owner = site.open(&Log::default());
    bump(&mut owner, 7).unwrap();
    // First no reply comes back, and then the table is not active: every call reads that no table has the name.
    for _ in 0..6 {
        site.name.plant(Plant::Lose { apply: false });
        assert_eq!(read(&mut owner, 7).err(), Some(StoreError::Unavailable));
        site.pass(MINUTE / 6);
    }
    let second = bump(&mut owner, 7).unwrap();
    assert_eq!(second.attempt(), 1);
    let rows = site.name.backup();
    site.name.delete();
    for _ in 0..6 {
        let written = owner.bump(second.committed()).err();
        assert_eq!(written, Some(StoreError::Unknown));
        assert_eq!(read(&mut owner, 7).err(), Some(StoreError::Unavailable));
        site.pass(MINUTE / 6);
    }
    site.name.restore(&rows, TABLE_ID);
    assert_eq!(bump(&mut owner, 7).unwrap().attempt(), 2);
    assert_eq!(owner.alarm(), Alarm::Clear);
}

#[test]
fn a_restore_to_another_name_stops_no_handle_of_the_first_and_every_handle_of_the_second() {
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    let copy = Site {
        name: FakeTable::with_id(RESTORED_ID),
        clock: site.clock.clone(),
    };
    copy.name.restore(&site.name.backup(), RESTORED_ID);
    site.pass(MINUTE);
    assert_eq!(bump(&mut former, 7).unwrap().attempt(), 1);
    assert_eq!(former.alarm(), Alarm::Clear);
    let mut on_the_copy = copy.open(&Log::default());
    assert_eq!(read(&mut on_the_copy, 7).err(), Some(StoreError::Namespace));
    stopped(&copy, &mut on_the_copy);
}

#[test]
fn a_handle_opened_behind_the_restore_with_no_watermark_acknowledges_nothing() {
    let site = Site::new();
    let backup = site.name.backup();
    site.restored(&backup);
    let mut behind = site.open(&Log::default());
    assert_eq!(read(&mut behind, 7).err(), Some(StoreError::Namespace));
    stopped(&site, &mut behind);
    // The description at the open can still show the lost table. The one behind the first write does not.
    site.name
        .describe(Described::Lagging(Some(TABLE_ID.to_owned())));
    let mut lagged = site.open(&Log::default());
    let held = read(&mut lagged, 7).unwrap();
    site.name.describe(Described::Bound);
    assert_eq!(lagged.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut lagged);
}

#[test]
fn a_handle_opened_behind_the_restore_over_its_watermark_acknowledges_nothing() {
    let site = Site::new();
    let log = Log::default();
    let backup = site.name.backup();
    bump(&mut site.open(&log), 7).unwrap();
    site.restored(&backup);
    let mut behind = site.open(&log);
    assert_eq!(read(&mut behind, 7).err(), Some(StoreError::Namespace));
    stopped(&site, &mut behind);
    site.name
        .describe(Described::Lagging(Some(TABLE_ID.to_owned())));
    let mut lagged = site.open(&log);
    assert!(matches!(
        read(&mut lagged, 7),
        Err(StoreError::Regression(_))
    ));
    assert_eq!(lagged.alarm(), Alarm::Regression);
    // Shard 8 has no mark on this host.
    let mut lagged = site.open(&log);
    let held = read(&mut lagged, 8).unwrap();
    site.name.describe(Described::Bound);
    assert_eq!(lagged.bump(&held).err(), Some(StoreError::Unknown));
    stopped(&site, &mut lagged);
}

#[test]
fn no_restore_gives_one_session_number_to_two_tenures() {
    let site = Site::new();
    let mut standby = site.open(&Log::default());
    read(&mut standby, 7).unwrap();
    let backup = site.name.backup();
    let first = bump(&mut site.open(&Log::default()), 7).unwrap();
    let session = |bumped: &Bumped| (bumped.shard(), bumped.generation(), bumped.attempt());
    let issued = session(&first);
    site.restored(&backup);
    assert_eq!(site.name.item("shard#7").unwrap()["ver"]["N"], "1");
    let again = bump(&mut standby, 7);
    assert_ne!(again.as_ref().ok().map(session), Some(issued));
    assert_eq!(again.err(), Some(StoreError::Unknown));
    stopped(&site, &mut standby);
    let mut behind = site.open(&Log::default());
    assert_eq!(bump(&mut behind, 7).err(), Some(StoreError::Namespace));
    stopped(&site, &mut behind);
}

#[test]
fn a_throttled_table_stops_no_handle() {
    let site = Site::new();
    let mut owner = site.open(&Log::default());
    bump(&mut owner, 7).unwrap();
    let held = read(&mut owner, 7).unwrap();
    for _ in 0..6 {
        site.pass(MINUTE);
        site.name.plant(coded(400, TABLE_THROTTLED));
        assert_eq!(owner.bump(&held).err(), Some(StoreError::Unknown));
        site.name.plant(coded(400, TABLE_THROTTLED));
        assert_eq!(read(&mut owner, 7).err(), Some(StoreError::Unavailable));
    }
    let second = owner.bump(&held).unwrap();
    assert_eq!(second.attempt(), 1);
    // A throttled description leaves the write in doubt and the handle admitted.
    site.pass(MINUTE);
    site.name.describe(Described::Throttled);
    let third = owner.bump(second.committed()).err();
    assert_eq!(third, Some(StoreError::Unknown));
    assert_eq!(owner.alarm(), Alarm::Clear);
    site.name.describe(Described::Bound);
    assert_eq!(site.attempts(7), 3);
    assert_eq!(bump(&mut owner, 7).unwrap().attempt(), 3);
    assert_eq!(owner.alarm(), Alarm::Clear);
}

/// A name that loses its table answers for none for `BETWEEN` at the least, and a description lags by `LAG_MS` at the
/// most. ONE-TABLE rests on both. Neither is taken from `STANDS`, so a longer `STANDS` breaks the case.
const BETWEEN: Duration = Duration::from_millis(5_100);
const LAG_MS: u64 = 5_000;

/// What stood under the name from each time on.
struct Names(Vec<(Duration, Option<String>)>);

impl Names {
    fn at(&self, time: Duration) -> Option<String> {
        let stood = self.0.iter().rev().find(|(from, _)| *from <= time);
        stood.and_then(|(_, table)| table.clone())
    }
}

#[test]
fn random_histories_of_one_name_acknowledge_writes_on_the_opened_table_alone() {
    let (mut acknowledged, mut stops) = (0, 0);
    for seed in 1..=200_u64 {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut draw = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) % below
        };
        let site = Site::new();
        let now = || site.clock.boot().unwrap();
        let mut names = Names(vec![(Duration::ZERO, site.name.bound())]);
        let (mut backup, mut rows) = (site.name.backup(), site.name.backup());
        // A handle, the table it opened and whether it has written or read that no table has the name.
        let open = || (site.open(&Log::default()), site.name.bound(), false);
        let mut handles = [open(), open()];
        for step in 0..60 {
            let told = names.at(now() - Duration::from_millis(draw(LAG_MS + 1)));
            site.name.describe(Described::Lagging(told));
            let at = usize::from(draw(2) == 1);
            let shard = 7 + u32::from(draw(2) == 1);
            let (handle, opened, asks) = &mut handles[at];
            match draw(12) {
                0..=4 => {
                    let (held, written) = if draw(2) == 1 {
                        let held = page(handle, shard);
                        let write = |held| handle.replace(held, fenced(held)).is_ok();
                        (held.is_ok(), held.as_ref().is_ok_and(write))
                    } else {
                        let held = read(handle, shard);
                        let write = |held| handle.bump(held).is_ok();
                        (held.is_ok(), held.as_ref().is_ok_and(write))
                    };
                    if (*asks && held) || written {
                        assert_eq!(site.name.bound(), *opened, "seed {seed}, step {step}");
                    }
                    acknowledged += u32::from(written);
                    *asks |= held || site.name.bound().is_none();
                }
                5 | 6 => {
                    if let Ok(held) = read(handle, shard) {
                        *asks = true;
                        let answer = [coded(400, TABLE_THROTTLED), lost()];
                        site.name.plant(answer[usize::from(draw(2) == 1)].clone());
                        assert_eq!(handle.bump(&held).err(), Some(StoreError::Unknown));
                    }
                }
                7 if site.name.bound().is_some() => backup = site.name.backup(),
                8 if site.name.bound().is_some() => {
                    rows = site.name.backup();
                    site.name.delete();
                    names.0.push((now(), None));
                }
                9 if site.name.bound().is_none()
                    && now() - names.0.last().unwrap().0 >= BETWEEN =>
                {
                    let table = format!("{:08x}{}", names.0.len(), &RESTORED_ID[8..]);
                    site.name.restore(&backup, &table);
                    names.0.push((now(), Some(table)));
                }
                // The table comes back as itself, with its rows.
                10 if site.name.bound().is_none() => {
                    let itself = names.0[names.0.len() - 2].1.clone();
                    site.name.restore(&rows, itself.as_deref().unwrap());
                    names.0.push((now(), itself));
                }
                _ => site.pass(Duration::from_millis(draw(4_000))),
            }
            let (handle, opened, _) = &handles[at];
            if names
                .0
                .iter()
                .flat_map(|(_, table)| table)
                .all(|table| table == TABLE_ID)
            {
                assert_eq!(handle.alarm(), Alarm::Clear, "seed {seed}, step {step}");
            }
            if handle.alarm() != Alarm::Clear && site.name.bound().is_some() {
                stops += 1;
                let settled = now() - names.0.last().unwrap().0 > Duration::from_millis(LAG_MS);
                if settled && site.name.bound() != *opened {
                    site.name.describe(Described::Bound);
                    handles[at] = open();
                    // The rows that the new table took from the backup name the lost one.
                    let behind = bump(&mut handles[at].0, shard).err();
                    assert_eq!(
                        behind,
                        Some(StoreError::Namespace),
                        "seed {seed}, step {step}"
                    );
                }
            }
        }
    }
    assert!(acknowledged > 500 && stops > 100, "{acknowledged} {stops}");
}

fn descriptions(site: &Site) -> usize {
    let requests = site.name.requests();
    (requests.iter())
        .filter(|(action, _)| action == "DescribeTable")
        .count()
}

#[test]
fn a_handle_that_goes_on_reading_asks_for_one_description_at_its_first_write() {
    let site = Site::new();
    let mut owner = site.open(&Log::default());
    let at_the_open = descriptions(&site);
    for _ in 0..40 {
        bump(&mut owner, 7).unwrap();
        // The pace at which a serving owner reads its records.
        site.pass(Duration::from_millis(2_500));
        read(&mut owner, 7).unwrap();
        site.pass(Duration::from_millis(2_500));
    }
    assert_eq!(descriptions(&site), at_the_open + 1);
    site.pass(MINUTE);
    bump(&mut owner, 7).unwrap();
    assert_eq!(descriptions(&site), at_the_open + 2);
}

/// What ONE-TABLE rests on: nothing that the service answers shows a handle that was silent through the whole restore
/// that a description still shows the lost table.
#[test]
fn limit_a_description_that_lags_a_whole_restore_lets_a_silent_handle_write_on_the_restored_table()
{
    let site = Site::new();
    let mut former = site.open(&Log::default());
    bump(&mut former, 7).unwrap();
    site.restored(&site.name.backup());
    site.name
        .describe(Described::Lagging(Some(TABLE_ID.to_owned())));
    assert!(bump(&mut former, 8).is_ok());
    assert_eq!(site.name.bound().as_deref(), Some(RESTORED_ID));
}

#[test]
fn a_handle_that_only_reads_asks_for_one_description_behind_a_gap_and_for_none_otherwise() {
    let site = Site::new();
    let mut reader = site.open(&Log::default());
    let at_the_open = descriptions(&site);
    let slow = |reader: &mut Handle| {
        for _ in 0..5 {
            site.pass(MINUTE);
            page(reader, 7).unwrap();
        }
    };
    slow(&mut reader);
    assert_eq!(descriptions(&site), at_the_open);
    let rows = site.name.backup();
    site.name.delete();
    assert_eq!(page(&mut reader, 7).err(), Some(StoreError::Unavailable));
    site.name.restore(&rows, TABLE_ID);
    slow(&mut reader);
    assert_eq!(descriptions(&site), at_the_open + 1);
}

/// The description that showed a reader its own table behind a gap certified a read, and the first write asks again.
#[test]
fn the_first_write_of_a_handle_asks_for_a_description_also_right_behind_a_gap_it_read() {
    let site = Site::new();
    let mut reader = site.open(&Log::default());
    let rows = site.name.backup();
    site.name.delete();
    assert_eq!(page(&mut reader, 7).err(), Some(StoreError::Unavailable));
    site.name.restore(&rows, TABLE_ID);
    let held = page(&mut reader, 7).unwrap();
    site.name.describe(Described::Throttled);
    let asked = descriptions(&site);
    let written = reader.replace(&held, fenced(&held)).err();
    assert_eq!(written, Some(StoreError::Unknown));
    assert_eq!(descriptions(&site), asked + 1);
    assert_eq!(reader.alarm(), Alarm::Clear);
}

/// A handle that sent no write and read no gap asks for no description, so nothing shows it the other table.
#[test]
fn limit_a_handle_that_sent_no_write_and_read_no_gap_reads_the_restored_table() {
    let site = Site::new();
    let mut reader = site.open(&Log::default());
    page(&mut reader, 7).unwrap();
    site.restored(&site.name.backup());
    let taken = page(&mut reader, 7).unwrap();
    assert_eq!(site.name.bound().as_deref(), Some(RESTORED_ID));
    // Its first write finds the other table, and nothing of the handle counts from then on.
    let written = reader.replace(&taken, fenced(&taken)).err();
    assert_eq!(written, Some(StoreError::Unknown));
    stopped(&site, &mut reader);
}
