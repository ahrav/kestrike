//! The store's report source over an exchange whose records a case holds in memory, alone and at the end of the
//! road that starts at the host agent's seal: the agent's report seam, the writer's place, the writer, one
//! store, the source and the reader the zone loop accepts reports with.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use super::{Noting, PANICKED, StoreReports};
use crate::failover::records::{Host, Namespace};
use crate::failover::report::{BootAdmission, MAX_LEN, Reader, ReportError, ReportKey, stated};
use crate::failover::zone_loop::sources::{ReportSource, Unreachable};
use crate::host::agent::tests::{OWN, agent_reporting_each, host_key};
use crate::host::agent::{Agent, Inputs};
use crate::host::report_writer::{Named, Place, Sink, Writer, place};
use crate::storage::store::dynamo::{Dynamo, Exchange, Fault, text};
use crate::storage::store::{AT_ONCE, Item, Key, Version, Write};

#[derive(Default)]
struct Items {
    held: BTreeMap<String, Item>,
    /// The item keys whose read fails.
    unread: BTreeSet<String>,
    /// The item keys whose call of the exchange panics.
    panics: BTreeSet<String>,
    /// A call answers one read fewer than it was asked.
    short: bool,
    /// The reads one call takes, where a case states it.
    at_once: Option<usize>,
    /// The next writes end with no reply and do not reach the table.
    lost: usize,
    /// The keys of each call of `get_all`.
    calls: Vec<Vec<String>>,
}

/// One table that the holders of a case share: a writer through the store class and the source directly.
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
}

impl Exchange for Table {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.get_all(&[key.to_owned()]).remove(0)
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        let mut items = self.0.borrow_mut();
        items.calls.push(keys.to_vec());
        let panics = keys.iter().any(|key| items.panics.contains(key));
        assert!(!panics, "the exchange's call panics, as the case states");
        let read = |key: &String| match items.unread.contains(key) {
            true => Err(Fault::Transport),
            false => Ok(items.held.get(key).cloned()),
        };
        let mut answers: Vec<_> = keys.iter().map(read).collect();
        if items.short {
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

/// What a source told its holder.
#[derive(Default)]
struct Told {
    calls: Vec<u64>,
    failed: Vec<(String, Fault)>,
}

impl Noting for Told {
    fn called(&mut self, reads: u64) {
        self.calls.push(reads);
    }

    fn failed(&mut self, key: &str, fault: &Fault) {
        self.failed.push((key.to_owned(), fault.clone()));
    }
}

fn host(number: u64) -> Host {
    Host::new(number).unwrap()
}

fn source(table: &Table) -> StoreReports<Table, Told> {
    StoreReports::new(table.clone(), Told::default())
}

/// ANSWER-PER-HOST: four hosts, of which one has no record and one's read fails. Each has its answer at its
/// place, and the failed read is that host's alone. A source that answers `Unreachable` for every host of a
/// call in which one read failed fails the first and the third answer.
#[test]
fn each_host_has_its_answer_at_its_place_and_a_failed_read_is_that_host_s_alone() {
    let table = Table::default();
    table.put(host(1), b"the first host's record");
    table.put(host(2), b"a record no read returns");
    table.put(host(3), b"the third host's record");
    (table.0.borrow_mut().unread).insert("report#2".to_owned());
    let mut source = source(&table);
    let answers = source.latest(&[host(1), host(2), host(3), host(4)]);
    let read = |record: &[u8]| Ok(Some(record.to_vec()));
    let expected = [
        read(b"the first host's record"),
        Err(Unreachable),
        read(b"the third host's record"),
        Ok(None),
    ];
    assert_eq!(answers, expected);
    let failed = [("report#2".to_owned(), Fault::Transport)];
    assert_eq!(source.noting.failed, failed);
    assert_eq!(source.noting.calls, [4]);
    // A zone that lists no host is asked with an empty list, which sends nothing.
    assert_eq!(source.latest(&[]), []);
    assert_eq!(table.0.borrow().calls.len(), 1);
}

/// ANSWER-PER-HOST: the reads of forty hosts go out in calls of sixteen, sixteen and eight, in the hosts'
/// order. An exchange that takes fewer reads a call is asked for that many, and one that states more is asked
/// for sixteen.
#[test]
fn the_reads_go_out_at_most_sixteen_to_a_call_in_the_hosts_order() {
    let hosts: Vec<Host> = (1..=40).map(host).collect();
    let keys: Vec<String> = (1..=40).map(|host| format!("report#{host}")).collect();
    for (at_once, size) in [(None, 16), (Some(4), 4), (Some(100), 16), (Some(0), 1)] {
        let table = Table::default();
        table.0.borrow_mut().at_once = at_once;
        let mut source = source(&table);
        assert_eq!(source.latest(&hosts), vec![Ok(None); 40], "{at_once:?}");
        let calls: Vec<Vec<String>> = keys.chunks(size).map(<[String]>::to_vec).collect();
        assert_eq!(table.0.borrow().calls, calls, "{at_once:?}");
        let reads: Vec<u64> = calls.iter().map(|call| call.len() as u64).collect();
        assert_eq!(source.noting.calls, reads, "{at_once:?}");
    }
}

/// RECORD-AS-READ: each answer is the record as that call's read found it. Behind a newer record the source
/// answers the newer one, a failed read is `Unreachable` and is not answered from the read before it, and the
/// next read answers the record again. A source that keeps a host's first answer returns the older report
/// behind the newer one at the second call.
#[test]
fn an_answer_is_the_record_as_this_call_read_it_and_never_an_earlier_one() {
    let table = Table::default();
    let own = host(7);
    let mut source = source(&table);
    table.put(own, b"older");
    assert_eq!(source.latest(&[own]), [Ok(Some(b"older".to_vec()))]);
    table.put(own, b"newer");
    assert_eq!(source.latest(&[own]), [Ok(Some(b"newer".to_vec()))]);
    (table.0.borrow_mut().unread).insert("report#7".to_owned());
    assert_eq!(source.latest(&[own]), [Err(Unreachable)]);
    table.0.borrow_mut().unread.clear();
    assert_eq!(source.latest(&[own]), [Ok(Some(b"newer".to_vec()))]);
}

/// ANSWER-PER-HOST: a record of a report's longest length is answered whole, and a longer one is cut one byte
/// past it, so its reader refuses it by its length.
#[test]
fn a_record_longer_than_the_longest_report_is_cut_one_byte_past_it() {
    let table = Table::default();
    table.put(host(1), &vec![1; MAX_LEN]);
    table.put(host(2), &vec![2; MAX_LEN + 1]);
    table.put(host(3), &vec![3; MAX_LEN + 500]);
    let answers = source(&table).latest(&[host(1), host(2), host(3)]);
    let lengths: Vec<usize> = (answers.iter())
        .map(|answer| answer.as_ref().unwrap().as_ref().unwrap().len())
        .collect();
    assert_eq!(lengths, [MAX_LEN, MAX_LEN + 1, MAX_LEN + 1]);
}

/// ANSWER-PER-HOST: of twenty hosts in two calls, the second call panics, or answers one read fewer than it
/// was asked. The sixteen answers of the first call stand, and each host of the second reads `Unreachable`
/// with the call's fault told for it.
#[test]
fn a_call_that_panics_or_answers_another_count_reads_unreachable_for_its_hosts_alone() {
    let hosts: Vec<Host> = (1..=20).map(host).collect();
    let mut expected = vec![Ok(Some(b"read".to_vec())); 16];
    expected.extend(vec![Err(Unreachable); 4]);
    let faults = [
        (Fault::Error(PANICKED.to_owned()), true),
        (Fault::Transport, false),
    ];
    for (fault, panics) in faults {
        let table = Table::default();
        for host in &hosts {
            table.put(*host, b"read");
        }
        let mut source = source(&table);
        assert_eq!(source.latest(&hosts), vec![Ok(Some(b"read".to_vec())); 20]);
        match panics {
            true => drop((table.0.borrow_mut().panics).insert("report#18".to_owned())),
            false => table.0.borrow_mut().short = true,
        }
        let answers = source.latest(&hosts);
        if panics {
            assert_eq!(answers, expected);
        } else {
            // Each call answered short, so every host of both calls reads `Unreachable`.
            assert_eq!(answers, vec![Err(Unreachable); 20]);
        }
        let told: Vec<String> = (source.noting.failed.iter())
            .map(|(key, told)| {
                assert_eq!(*told, fault, "{key}");
                key.clone()
            })
            .collect();
        let of = if panics { 17..=20 } else { 1..=20 };
        let keys: Vec<String> = of.map(|host| format!("report#{host}")).collect();
        assert_eq!(told, keys);
    }
}

/// The report period of the agents of the road's case.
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

/// What the zone loop's reader makes of `bytes` at the place of `host`: the sequence and the boot's admission
/// of a report it accepts under the report key the directory holds for that host, as `ZoneLoop::intake` asks.
fn read_as(
    reader: &mut Reader,
    host: Host,
    bytes: &[u8],
) -> Result<(u64, BootAdmission), ReportError> {
    let own = |writer: Host| (writer == host).then(|| ReportKey::derive(&host_key(host)));
    let accepted = reader.accept_boot(bytes, own);
    accepted.map(|(report, admission)| (report.sequence, admission))
}

/// The one answer of `source` for `host`, which a case states is a record's bytes.
fn answer(source: &mut StoreReports<Table, Told>, host: Host) -> Vec<u8> {
    let [answer] = <[_; 1]>::try_from(source.latest(&[host])).unwrap();
    answer.unwrap().expect("the host has a record")
}

/// The road's two ends joined: a report that the host agent sealed goes through the agent's report seam, the
/// writer's place and the writer into one store, and the store's source answers it to the loop's reader,
/// which accepts it under the host's report key. Beside it stand a host with no record, a host whose read
/// fails, and a host whose record's seal does not hold. While the writer's writes end unknown, the reader
/// sees no advance, and the commit behind them carries the newest seal. A writer that ended leaves a write in
/// flight that takes no newer seal's place, and an older seal put in the record's place is turned down as a
/// duplicate.
#[test]
fn a_report_the_host_agent_sealed_reaches_the_loop_s_reader_through_the_writer_the_store_and_the_source()
 {
    let own = host(OWN);
    let (bare, unreached, forged) = (host(2), host(3), host(4));
    let table = Table::default();
    let (mut sealing, place) = Sealing::new();
    let mut writer = Writer::new(Dynamo(table.clone()), own);
    let mut source = source(&table);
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
    let answers = source.latest(&[own, bare, unreached, forged]);
    let expected = [
        Ok(Some(first.clone())),
        Ok(None),
        Err(Unreachable),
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
    assert_eq!(answer(&mut source, own), second);
    assert_eq!(read_as(&mut reader, own, &second), Ok((2, kept(0))));

    // Two writes in a row end unknown and reach no store: the record stands, and the reader sees no advance.
    table.0.borrow_mut().lost = 2;
    for round in 0..2 {
        sealing.turn();
        let named = writer.attempt(&place);
        assert_eq!(named.len(), usize::from(round == 0), "{named:?}");
        let read = answer(&mut source, own);
        assert_eq!(read, second, "round {round}");
        assert_eq!(
            read_as(&mut reader, own, &read),
            Err(ReportError::Duplicate)
        );
    }
    let fifth = sealing.turn();
    assert_eq!(writer.attempt(&place), []);
    assert_eq!(answer(&mut source, own), fifth);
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
    assert_eq!(answer(&mut source, own), started);
    assert_eq!(read_as(&mut reader, own, &started), Ok((1, new(1))));

    // Another hand puts an older seal of the host in the record's place. The loop's reader turns it down as
    // a duplicate, and the running writer names the record of the other boot and replaces it.
    table.put(own, &second);
    let read = answer(&mut source, own);
    assert_eq!(
        read_as(&mut reader, own, &read),
        Err(ReportError::Duplicate)
    );
    let next = sealing.turn();
    assert_eq!(writer.attempt(&place), []);
    let rival = Named::Rival {
        host: own,
        other: Some(ended),
        changes: 2,
    };
    assert_eq!(writer.attempt(&place), [rival]);
    assert_eq!(answer(&mut source, own), next);
    assert_eq!(read_as(&mut reader, own, &next), Ok((2, kept(1))));
    let told: Vec<&str> = (source.noting.failed.iter())
        .map(|(key, _)| key.as_str())
        .collect();
    assert_eq!(told, ["report#3"]);
}
