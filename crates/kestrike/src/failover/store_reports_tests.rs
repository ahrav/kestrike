//! The reader of the hosts' report records over an exchange whose records a case holds in memory, alone and at
//! the end of the road that starts at the host agent's seal: the agent's report seam, the writer's place, the
//! writer, one store and the reader of records, whose bytes a report reader then verifies under the host's key.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use super::{Stored, StoredRecords, Unread};
use crate::failover::records::{Host, Namespace};
use crate::failover::report::{BootAdmission, MAX_LEN, Reader, ReportError, ReportKey, stated};
use crate::failover::zone_loop::sources::ReportSource;
use crate::host::agent::tests::{OWN, agent_reporting_each, host_key};
use crate::host::agent::{Agent, Inputs};
use crate::host::report_writer::{Failure, Named, PACE_US, Place, Sink, Writer, place};
use crate::storage::store::dynamo::{Dynamo, Exchange, Fault, text};
use crate::storage::store::{AT_ONCE, ITEM_LIMIT, Item, Key, Version, Write};

/// One call of the exchange, by the method a holder called and its keys.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Get(String),
    All(Vec<String>),
}

#[derive(Default)]
struct Items {
    held: BTreeMap<String, Item>,
    /// The item keys whose read fails.
    unread: BTreeSet<String>,
    /// The item keys whose read unwinds, and with it a call of `get_all` that carries it.
    unwinds: BTreeSet<String>,
    /// The call of `get_all`, counted from 0, that answers one read fewer than it was asked.
    short: Option<usize>,
    /// The reads one call takes, where a case states it.
    at_once: Option<usize>,
    /// The bytes of room that the buffer of a returned value holds behind the value.
    spare: usize,
    /// The next writes end with no reply and do not reach the table.
    lost: usize,
    calls: Vec<Call>,
}

impl Items {
    fn read(&self, key: &str) -> Result<Option<Item>, Fault> {
        assert!(
            !self.unwinds.contains(key),
            "the read of {key} unwinds, as the case states"
        );
        if self.unread.contains(key) {
            return Err(Fault::Transport);
        }
        Ok(self.held.get(key).map(|item| {
            let mut value = Vec::with_capacity(item.value.len() + self.spare);
            value.extend_from_slice(&item.value);
            let version = item.version;
            Item { version, value }
        }))
    }
}

/// One table that the holders of a case share: a writer through the store class and the reader directly.
#[derive(Clone, Default)]
struct Table(Rc<RefCell<Items>>);

impl Table {
    fn put(&self, host: Host, value: &[u8]) {
        let mut items = self.0.borrow_mut();
        let key = text(&Key::Report(host));
        let next = items
            .held
            .get(&key)
            .map(|item| item.version.next().unwrap());
        let version = next.unwrap_or(Version::FIRST);
        let value = value.to_vec();
        items.held.insert(key, Item { version, value });
    }

    fn record(&self, host: Host) -> Option<Item> {
        (self.0.borrow().held.get(&text(&Key::Report(host)))).cloned()
    }

    fn calls(&self) -> Vec<Call> {
        self.0.borrow().calls.clone()
    }
}

impl Exchange for Table {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let mut items = self.0.borrow_mut();
        items.calls.push(Call::Get(key.to_owned()));
        items.read(key)
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        let mut items = self.0.borrow_mut();
        let all = |call: &&Call| matches!(call, Call::All(_));
        let short = items.short == Some(items.calls.iter().filter(all).count());
        items.calls.push(Call::All(keys.to_vec()));
        let mut answers: Vec<_> = keys.iter().map(|key| items.read(key)).collect();
        if short {
            answers.pop();
        }
        answers
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        let mut items = self.0.borrow_mut();
        if items.lost > 0 {
            items.lost -= 1;
            return Err(Fault::Transport);
        }
        let version = match (write, items.held.get(key)) {
            (Write::Create(_), None) => Version::FIRST,
            (Write::Exact { expect, .. }, Some(item)) if item.version == *expect => {
                expect.next().unwrap()
            }
            _ => return Err(Fault::Error("ConditionalCheckFailedException".to_owned())),
        };
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        let value = value.clone();
        items.held.insert(key.to_owned(), Item { version, value });
        Ok(version)
    }

    fn at_once(&self) -> usize {
        self.0.borrow().at_once.unwrap_or(AT_ONCE)
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([1; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

fn host(number: u64) -> Host {
    Host::new(number).unwrap()
}

fn records(table: &Table) -> StoredRecords<Table> {
    StoredRecords::new(table.clone())
}

fn keys(of: impl IntoIterator<Item = u64>) -> Vec<String> {
    of.into_iter()
        .map(|host| format!("report#{host}"))
        .collect()
}

/// The reader of records carries no `ReportSource`, so no zone loop takes it as its report source. The case does
/// not compile where `StoredRecords` implements the trait: the call below then has two impls to choose from.
#[test]
fn the_reader_of_records_is_no_report_source() {
    trait Carries<Which> {
        fn carried() -> bool;
    }
    impl<T> Carries<()> for T {
        fn carried() -> bool {
            false
        }
    }
    impl<T: ReportSource> Carries<u8> for T {
        fn carried() -> bool {
            true
        }
    }
    assert!(!<StoredRecords<Table> as Carries<_>>::carried());
}

/// RECORD-PER-HOST: four hosts, of which one has no record and one's read fails. Each has its answer at its
/// place, and the failed read is that host's alone, with the exchange's fault. A reader that fails every host
/// of a call in which one read failed fails the first and the third answer.
#[test]
fn each_host_has_its_record_at_its_place_and_a_failed_read_is_that_host_s_alone() {
    let table = Table::default();
    table.put(host(1), b"the first host's record");
    table.put(host(2), b"a record no read returns");
    table.put(host(3), b"the third host's record");
    (table.0.borrow_mut().unread).insert("report#2".to_owned());
    let mut records = records(&table);
    let answers = records.read(&[host(1), host(2), host(3), host(4)]);
    let read = |record: &[u8]| Ok(Some(record.to_vec()));
    let expected = [
        read(b"the first host's record"),
        Err(Unread::Fault(Fault::Transport)),
        read(b"the third host's record"),
        Ok(None),
    ];
    assert_eq!(answers, expected);
    assert_eq!(table.calls(), [Call::All(keys(1..=4))]);
    // A caller with no host asks with an empty list, which sends nothing.
    assert_eq!(records.read(&[]), []);
    assert_eq!(table.calls().len(), 1);
}

/// LOST-BY-CALL: the reads of forty hosts go out in calls of sixteen, sixteen and eight, in the hosts' order.
/// An exchange that takes fewer reads a call is asked for that many, one that states more is asked for
/// sixteen, and one that states one read, or none, is asked for each read by a call of `get`.
#[test]
fn the_reads_go_out_at_most_sixteen_to_a_call_in_the_hosts_order() {
    let hosts: Vec<Host> = (1..=40).map(host).collect();
    let keys = keys(1..=40);
    for (at_once, size) in [(None, 16), (Some(4), 4), (Some(100), 16)] {
        let table = Table::default();
        table.0.borrow_mut().at_once = at_once;
        assert_eq!(
            records(&table).read(&hosts),
            vec![Ok(None); 40],
            "{at_once:?}"
        );
        let calls: Vec<Call> = (keys.chunks(size))
            .map(|keys| Call::All(keys.to_vec()))
            .collect();
        assert_eq!(table.calls(), calls, "{at_once:?}");
    }
    for at_once in [1, 0] {
        let table = Table::default();
        table.0.borrow_mut().at_once = Some(at_once);
        assert_eq!(
            records(&table).read(&hosts),
            vec![Ok(None); 40],
            "{at_once}"
        );
        let calls: Vec<Call> = keys.iter().cloned().map(Call::Get).collect();
        assert_eq!(table.calls(), calls, "{at_once}");
    }
}

/// RECORD-AS-READ: each answer is the record as that call's read found it. Behind a newer record the reader
/// answers the newer one, a failed read is not answered from the read before it, and the next read answers the
/// record again. A reader that keeps a host's first answer returns the older record behind the newer one at the
/// second call.
#[test]
fn an_answer_is_the_record_as_this_call_read_it_and_never_an_earlier_one() {
    let table = Table::default();
    let own = host(7);
    let mut records = records(&table);
    table.put(own, b"older");
    assert_eq!(records.read(&[own]), [Ok(Some(b"older".to_vec()))]);
    table.put(own, b"newer");
    assert_eq!(records.read(&[own]), [Ok(Some(b"newer".to_vec()))]);
    (table.0.borrow_mut().unread).insert("report#7".to_owned());
    assert_eq!(records.read(&[own]), [Err(Unread::Fault(Fault::Transport))]);
    table.0.borrow_mut().unread.clear();
    assert_eq!(records.read(&[own]), [Ok(Some(b"newer".to_vec()))]);
}

/// RECORD-PER-HOST: a record of a report's longest length is answered as the exchange returned it. A longer one
/// is answered by its first `MAX_LEN + 1` bytes in a buffer of that size, whatever room the exchange's buffer
/// held: a reader that cuts the exchange's buffer in place answers the same bytes and keeps the room.
#[test]
fn a_record_above_the_longest_report_is_answered_by_a_fresh_prefix_and_its_buffer_is_let_go() {
    let table = Table::default();
    let bytes = |length: usize| -> Vec<u8> { (0..length).map(|at| (at % 251) as u8).collect() };
    let lengths = [MAX_LEN, MAX_LEN + 1, MAX_LEN + 500, ITEM_LIMIT];
    for (at, length) in lengths.into_iter().enumerate() {
        table.put(host(at as u64 + 1), &bytes(length));
    }
    table.0.borrow_mut().spare = 4096;
    let answers = records(&table).read(&[host(1), host(2), host(3), host(4)]);
    let answers: Vec<Vec<u8>> = answers
        .into_iter()
        .map(|answer| answer.unwrap().unwrap())
        .collect();
    assert_eq!(answers[0], bytes(MAX_LEN));
    for answer in &answers[1..] {
        assert_eq!(*answer, bytes(MAX_LEN + 1));
        assert_eq!(answer.capacity(), MAX_LEN + 1);
    }
}

/// LOST-BY-CALL: an exchange that sends one read at a time is asked for each read by a call of its own, so a read
/// that unwinds costs its own host alone: the hosts on both sides of it have their records.
#[test]
fn a_read_that_unwinds_costs_its_own_host_where_the_exchange_sends_one_read_at_a_time() {
    let table = Table::default();
    let hosts: Vec<Host> = (1..=5).map(host).collect();
    for host in &hosts {
        table.put(*host, b"read");
    }
    table.0.borrow_mut().at_once = Some(1);
    (table.0.borrow_mut().unwinds).insert("report#3".to_owned());
    (table.0.borrow_mut().unread).insert("report#4".to_owned());
    let read: Stored = Ok(Some(b"read".to_vec()));
    let expected = [
        read.clone(),
        read.clone(),
        Err(Unread::Unwound),
        Err(Unread::Fault(Fault::Transport)),
        read,
    ];
    assert_eq!(records(&table).read(&hosts), expected);
    let calls: Vec<Call> = keys(1..=5).into_iter().map(Call::Get).collect();
    assert_eq!(table.calls(), calls);
}

/// LOST-BY-CALL: forty hosts in three calls of an exchange that takes sixteen reads at once. The first call
/// unwinds at one of its reads and the third answers one read fewer than it was asked: each is lost whole, for
/// its own hosts and for no other, and the call between them answers its sixteen records. An exchange of that
/// width whose `get_all` sends its reads one behind the other loses the first call's fifteen good reads in the
/// same way.
#[test]
fn a_call_lost_whole_costs_the_hosts_of_that_call_and_the_call_behind_it_answers() {
    let table = Table::default();
    let hosts: Vec<Host> = (1..=40).map(host).collect();
    for host in &hosts {
        table.put(*host, b"read");
    }
    (table.0.borrow_mut().unwinds).insert("report#2".to_owned());
    table.0.borrow_mut().short = Some(2);
    let mut expected: Vec<Stored> = vec![Err(Unread::Unwound); 16];
    expected.extend(vec![Ok(Some(b"read".to_vec())); 16]);
    expected.extend(vec![Err(Unread::Miscounted); 8]);
    let mut records = records(&table);
    assert_eq!(records.read(&hosts), expected);
    let calls = [keys(1..=16), keys(17..=32), keys(33..=40)].map(Call::All);
    assert_eq!(table.calls(), calls);
    // The reader keeps nothing of a lost call: the next call of it reads every host again.
    table.0.borrow_mut().unwinds.clear();
    table.0.borrow_mut().short = None;
    assert_eq!(records.read(&hosts), vec![Ok(Some(b"read".to_vec())); 40]);
}

/// The report period of the agents of the road's cases, and the second of the history's clock.
const PERIOD_US: u64 = 1_000_000;

/// A host agent of the fixture host with its writer's end of the road: each turn stands one report period
/// behind the one before, seals a report and hands it to the sink as the agent's outputs hand a report over.
struct Sealing {
    agent: Agent,
    now_us: u64,
    sink: Sink,
}

impl Sealing {
    fn new() -> (Self, Place) {
        let (sink, place) = place();
        let agent = agent_reporting_each(PERIOD_US);
        let sealing = Self {
            agent,
            now_us: 0,
            sink,
        };
        (sealing, place)
    }

    fn turn(&mut self) -> Vec<u8> {
        let out = self.agent.turn(self.now_us, Inputs::NONE);
        self.now_us += PERIOD_US;
        out.deliver(&mut self.sink);
        out.report.expect("the agent seals a report at each period")
    }
}

/// What a report reader makes of `bytes` at the place of `host`: the sequence and the boot's admission of a
/// report it accepts under the report key that stands for that host.
fn read_as(
    reader: &mut Reader,
    host: Host,
    bytes: &[u8],
) -> Result<(u64, BootAdmission), ReportError> {
    let own = |writer: Host| (writer == host).then(|| ReportKey::derive(&host_key(host)));
    let accepted = reader.accept_boot(bytes, own);
    accepted.map(|(report, admission)| (report.sequence, admission))
}

/// The one answer of `records` for `host`, which a case states is a record's bytes.
fn answer(records: &mut StoredRecords<Table>, host: Host) -> Vec<u8> {
    let [answer] = <[_; 1]>::try_from(records.read(&[host])).unwrap();
    answer.unwrap().expect("the host has a record")
}

/// The host, the store and the reads of the history's case under one clock, which the case steps.
struct History {
    now_us: u64,
    sealing: Sealing,
    /// The seals the host made, the one at place `k` on second `k`.
    made: Vec<Vec<u8>>,
    table: Table,
    /// The times of the reads of the record that are still to come, rising.
    reads: VecDeque<u64>,
    /// Each read made: its time, the second on which the host made the seal that the record held, and the second
    /// of the host's newest seal at that time.
    read: Vec<(u64, usize, usize)>,
}

impl History {
    /// Steps the clock to `to_us`. On the way the host seals on each whole second and delivers the seal, and
    /// each read that is due reads the record through the reader of records, in the order of their times.
    fn step(&mut self, to_us: u64) {
        loop {
            let seal_us = self.made.len() as u64 * PERIOD_US;
            let read_us = self.reads.front().copied().filter(|at| *at < seal_us);
            let next_us = read_us.unwrap_or(seal_us);
            if next_us > to_us {
                break;
            }
            if read_us.is_none() {
                let seal = self.sealing.turn();
                self.made.push(seal);
                continue;
            }
            self.reads.pop_front();
            let record = answer(&mut records(&self.table), host(OWN));
            let held = self.made.iter().position(|seal| *seal == record);
            let held = held.expect("the record is a seal of the host");
            self.read.push((next_us, held, self.made.len() - 1));
        }
        self.now_us = to_us;
    }
}

/// The store as the history's writer reaches it: each call takes the time the case scripted for it, and the
/// clock is stepped to the call's end ahead of its answer, so a write commits at its end and a read returns the
/// record of its end. A write that the script loses ends with no reply and reaches no store.
struct Slow {
    history: Rc<RefCell<History>>,
    /// For each call to come, its length and whether it is such a lost write.
    script: Rc<RefCell<VecDeque<(u64, bool)>>>,
}

impl Slow {
    /// Steps the clock to the end of the next scripted call and returns the table and whether the call is lost.
    fn ended(&self) -> (Table, bool) {
        let scripted = self.script.borrow_mut().pop_front();
        let (took_us, lost) = scripted.expect("the case scripted the call");
        let mut history = self.history.borrow_mut();
        let end_us = history.now_us + took_us;
        history.step(end_us);
        (history.table.clone(), lost)
    }
}

impl Exchange for Slow {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.ended().0.get(key)
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        match self.ended() {
            (_, true) => Err(Fault::Transport),
            (mut table, false) => table.write(key, write),
        }
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([1; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// WRITER-LAG of `host::report_writer`, as a history under a clock that the case steps. The host seals on each
/// whole second. Its writer runs rounds of four seconds: a settling read and a write of 0.80 s each, which
/// commits; one pace of rest; a write that ends after 0.40 s with no reply and commits nothing; one pace of
/// rest. No call takes a second, no read fails and one write in two commits. A read of the record through the
/// reader of records at 5.70 s returns the seal that the host made at 0, while the host's newest seal is of 5;
/// the reads at 9.70 s and 13.70 s return the seals of 4 and of 8, while the newest are of 9 and of 13. So each
/// read shows an advance over the one before, and each returns a seal that the host has followed by five
/// newer ones: the record is late, evenly, and a text that bounds the time by a sum of the writer's pace and
/// the store's deadlines is false for this history.
#[test]
fn the_record_is_late_by_a_time_nothing_bounds_while_each_read_shows_an_advance() {
    assert_eq!(
        PACE_US, PERIOD_US,
        "the history's rounds take the pace as one second"
    );
    let own = host(OWN);
    let (sealing, place) = Sealing::new();
    let history = Rc::new(RefCell::new(History {
        now_us: 0,
        sealing,
        made: Vec::new(),
        table: Table::default(),
        reads: [5_700_000, 9_700_000, 13_700_000].into(),
        read: Vec::new(),
    }));
    let script = Rc::new(RefCell::new(VecDeque::new()));
    let slow = Slow {
        history: Rc::clone(&history),
        script: Rc::clone(&script),
    };
    let mut writer = Writer::new(Dynamo(slow), own);
    let rest = |history: &RefCell<History>| {
        let rested_us = history.borrow().now_us + PACE_US;
        history.borrow_mut().step(rested_us);
    };
    for round in 0..4 {
        let begins_us = round * 4 * PERIOD_US;
        history.borrow_mut().step(begins_us + 190_000);
        script.borrow_mut().extend([(800_000, false); 2]);
        assert_eq!(writer.attempt(&place), [], "round {round}");
        assert_eq!(history.borrow().now_us, begins_us + 1_790_000);
        rest(&history);
        script.borrow_mut().push_back((400_000, true));
        let unknown = Named::Failed(own, Failure::Unknown);
        assert_eq!(writer.attempt(&place), [unknown], "round {round}");
        rest(&history);
    }
    let read = [(5_700_000, 0, 5), (9_700_000, 4, 9), (13_700_000, 8, 13)];
    assert_eq!(history.borrow().read, read);
    let counts = writer.counts();
    assert_eq!((counts.written, counts.unknown, counts.unread), (4, 4, 0));
}

/// The road's two ends joined: a report that the host agent sealed goes through the agent's report seam, the
/// writer's place and the writer into one store, and the reader of records answers it byte for byte; a report
/// reader that holds the host's report key accepts those bytes. Beside it stand a host with no record, a host
/// whose read fails, and a host whose record's seal does not hold under its key. While the writer's writes end
/// unknown the record stands as it was, and the commit behind them carries the seal the writer took last. A
/// writer that ended leaves a write in flight that takes no newer seal's place. The case ends at the report
/// reader's check of one seal: it runs no zone loop, no survey and no second run of a reader.
#[test]
fn a_report_the_host_agent_sealed_is_the_record_s_bytes_and_verifies_under_the_host_s_key() {
    let own = host(OWN);
    let (bare, unreached, forged) = (host(2), host(3), host(4));
    let table = Table::default();
    let (mut sealing, place) = Sealing::new();
    let mut writer = Writer::new(Dynamo(table.clone()), own);
    let mut records = records(&table);
    let mut reader = Reader::default();

    let first = sealing.turn();
    assert_eq!(writer.attempt(&place), []);
    let another_key = [0xEE; 32];
    let period = core::num::NonZeroU64::new(PERIOD_US).unwrap();
    let mut forger = crate::failover::report::Writer::new(forged, &another_key, period).unwrap();
    let unsealed = {
        use crate::failover::report::tests::{unavailable_headroom, unobserved};
        let state = unobserved(crate::host::agent::tests::BUILD, unavailable_headroom());
        forger.seal(&state, &[], 1, 0).unwrap()
    };
    table.put(forged, &unsealed);
    table.put(unreached, &first);
    (table.0.borrow_mut().unread).insert(text(&Key::Report(unreached)));
    let answers = records.read(&[own, bare, unreached, forged]);
    let expected = [
        Ok(Some(first.clone())),
        Ok(None),
        Err(Unread::Fault(Fault::Transport)),
        Ok(Some(unsealed.clone())),
    ];
    assert_eq!(answers, expected);
    let new = |slot| BootAdmission::New { slot };
    let kept = |slot| BootAdmission::Kept { slot };
    assert_eq!(read_as(&mut reader, own, &first), Ok((1, new(0))));
    assert_eq!(
        read_as(&mut reader, forged, &unsealed),
        Err(ReportError::Tag)
    );

    let second = sealing.turn();
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(answer(&mut records, own), second);
    assert_eq!(read_as(&mut reader, own, &second), Ok((2, kept(0))));

    // Two writes in a row end unknown and reach no store: the record stands as it was.
    table.0.borrow_mut().lost = 2;
    for round in 0..2 {
        sealing.turn();
        let named = writer.attempt(&place);
        assert_eq!(named.len(), usize::from(round == 0), "{named:?}");
        assert_eq!(answer(&mut records, own), second, "round {round}");
    }
    let fifth = sealing.turn();
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(answer(&mut records, own), fifth);
    assert_eq!(read_as(&mut reader, own, &fifth), Ok((5, kept(0))));

    // The writer ends with a write in flight on the version it knew, and a new boot's writer runs.
    let knew = table.record(own).unwrap().version;
    let in_flight = Write::Exact {
        expect: knew,
        value: sealing.turn(),
    };
    let ended = stated(&fifth).unwrap().0.boot;
    drop((writer, sealing, place));
    let (mut sealing, place) = Sealing::new();
    let mut writer = Writer::new(Dynamo(table.clone()), own);
    let started = sealing.turn();
    let left = Named::Boot {
        host: own,
        other: Some(ended),
        changes: 1,
    };
    assert_eq!(writer.attempt(&place), [left]);
    let refused = Fault::Error("ConditionalCheckFailedException".to_owned());
    assert_eq!(table.clone().write("report#1", &in_flight), Err(refused));
    assert_eq!(answer(&mut records, own), started);
    assert_eq!(read_as(&mut reader, own, &started), Ok((1, new(1))));
}
