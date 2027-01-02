//! Cases of this build's entry over a table of their own that keeps each call in its order and creates an
//! item only where it holds none under the key.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use kestrike::failover::records::Namespace;
use kestrike::failover::report::executable_sha256;
use kestrike::failover::rollout::builds::{Entry, Key};
use kestrike::failover::standbys::Zone;
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};
use kestrike::version::set_text;

use super::{Unstood, enter, own, seen, stand};

const ZONE: Zone = Zone(1);
const CONDITION: &str = "com.amazonaws.dynamodb.v20120810#ConditionalCheckFailedException";
const DENIED: &str = "com.amazon.coral.service#AccessDeniedException";

/// A table of items by key. A create commits at version 1 where the key is absent and is refused by the
/// condition where it stands; any other write fails the case. `puts` holds, for each put in turn, the fault
/// it returns and whether it lands all the same; `gets` the fault of each read in turn.
#[derive(Default)]
struct Table {
    items: BTreeMap<String, Item>,
    log: Vec<String>,
    puts: VecDeque<(Fault, bool)>,
    gets: VecDeque<Fault>,
}

impl Table {
    fn with(mut self, key: &str, value: &[u8]) -> Self {
        self.seed(key, value);
        self
    }

    fn seed(&mut self, key: &str, value: &[u8]) {
        let item = Item {
            version: Version::FIRST,
            value: value.to_vec(),
        };
        self.items.insert(key.to_owned(), item);
    }

    fn held(&self, key: &str) -> Option<(u64, &[u8])> {
        let item = self.items.get(key)?;
        Some((item.version.get(), &item.value))
    }
}

impl Exchange for Table {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.log.push(format!("GetItem {key}"));
        match self.gets.pop_front() {
            Some(fault) => Err(fault),
            None => Ok(self.items.get(key).cloned()),
        }
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.log.push(format!("PutItem {key}"));
        let Write::Create(value) = write else {
            panic!("a write over the item {key}");
        };
        let planted = self.puts.pop_front();
        let lands = planted.as_ref().is_none_or(|(_, lands)| *lands);
        if self.items.contains_key(key) {
            return Err(planted.map_or(Fault::Error(CONDITION.to_owned()), |(fault, _)| fault));
        }
        if lands {
            self.seed(key, value);
        }
        planted.map_or(Ok(Version::FIRST), |(fault, _)| Err(fault))
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// The SHA-256 of this test executable's file, read by its path, in lowercase hexadecimal digits.
fn own_digest() -> String {
    let digest = executable_sha256(&std::env::current_exe().unwrap()).unwrap();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The entry of a build whose executable's digest is 32 bytes of `byte`, in zone 1.
fn entry(byte: u8) -> Entry {
    Entry::declared(Key::new(ZONE, "reconciler", [byte; 32]).unwrap(), None)
}

fn pk(byte: u8) -> String {
    format!("build#1#reconciler#{}", format!("{byte:02x}").repeat(32))
}

/// This build's entry names the zone, the reconciler's kind and the digest of the file at the path of the
/// executable that runs, and its value is the head written here and the set `set_text` writes for that
/// digest. A start that took the digest of another file, or another kind or zone, would put another key.
#[test]
fn this_build_s_entry_is_keyed_by_the_digest_of_the_executable_that_runs() {
    let digest = own_digest();
    let entry = own(ZONE).unwrap();
    assert_eq!(
        entry.key().to_string(),
        format!("build#1#reconciler#{digest}")
    );
    let value = String::from_utf8(entry.encode()).unwrap();
    let head = "build-entry=1\nkind=reconciler\nzone=1\nrevision=unrecorded\n";
    assert_eq!(value, format!("{head}{}", set_text(entry.key().digest())));
    assert!(
        value.contains(&format!("\nexecutable-sha256={digest}\n")),
        "{value}"
    );
}

/// A start over a table without its entry creates it and reads it back, in that order and with no other
/// call, and the item stands at version 1 with the entry's bytes. The next start of the same build meets
/// the condition, reads the same bytes and goes on; the item is not written again. A start that went on
/// behind its put alone, or that wrote over the item, would send another sequence or leave another version.
#[test]
fn a_start_creates_its_entry_and_reads_it_back_and_the_next_start_meets_the_condition_and_reads_it()
{
    let entry = entry(0xa1);
    let key = pk(0xa1);
    let mut table = Table::default();
    let line = format!("build entry {key}: stands");
    assert_eq!(enter(&mut table, &entry), Ok(line.clone()));
    let calls = [format!("PutItem {key}"), format!("GetItem {key}")];
    assert_eq!(table.log, calls);
    assert_eq!(table.held(&key), Some((1, &*entry.encode())));
    assert_eq!(enter(&mut table, &entry), Ok(line));
    assert_eq!(table.log, [calls.clone(), calls].concat());
    assert_eq!(table.held(&key), Some((1, &*entry.encode())));
    assert_eq!(table.items.len(), 1);
}

/// A put with no answer, a throttled, a denied, a rejected and an unsent put, and a put that ends with a
/// code of the service's own fault, each end the start with the line that names the entry, and the table
/// saw that one put and no other call: no read, and no write of anything else. Where the put landed all the
/// same, the next start meets the condition, reads its bytes back and goes on; where it did not, the next
/// start's create commits. A start that went on behind an unanswered put would have read or written more.
#[test]
fn a_put_that_is_not_answered_or_is_refused_ends_the_start_by_the_entry_s_name_with_no_other_call()
{
    let entry = entry(0xb2);
    let key = pk(0xb2);
    let coded = |code: &str| Fault::Error(code.to_owned());
    let faults = [
        (Fault::Transport, "Transport"),
        (
            coded("com.amazonaws.dynamodb.v20120810#ThrottlingException"),
            "ThrottlingException",
        ),
        (coded(DENIED), "AccessDeniedException"),
        (
            coded("com.amazon.coral.validate#ValidationException"),
            "ValidationException",
        ),
        (Fault::Unsent, "Unsent"),
        (coded("InternalServerError"), "InternalServerError"),
    ];
    for (fault, word) in faults {
        for lands in [false, true] {
            let mut table = Table::default();
            table.puts.push_back((fault.clone(), lands));
            let line = format!(
                "build entry {key}: not put: PutItem returned {word}, and nothing else was written"
            );
            assert_eq!(enter(&mut table, &entry), Err(line), "{word}");
            assert_eq!(table.log, [format!("PutItem {key}")], "{word}");
            assert_eq!(table.held(&key).is_some(), lands, "{word}");
            let again = enter(&mut table, &entry);
            assert_eq!(again, Ok(format!("build entry {key}: stands")), "{word}");
            assert_eq!(table.held(&key), Some((1, &*entry.encode())), "{word}");
        }
    }
}

/// An entry that stands with other bytes under the start's key ends the start by the key's name: behind
/// the refused condition the read back shows bytes that are not the start's, and the item is as it was. So
/// does a read back that fails or finds no item. A start that took a refused condition for its own entry
/// would go on beside an entry that states another set.
#[test]
fn an_entry_that_stands_with_other_bytes_ends_the_start_and_is_not_written_over() {
    let entry = entry(0xc3);
    let key = pk(0xc3);
    let other = b"build-entry=1\nkind=reconciler\nzone=1\nrevision=unrecorded\n";
    let mut table = Table::default().with(&key, other);
    let line = format!(
        "build entry {key}: the store holds other bytes under this key, and nothing was written over them"
    );
    assert_eq!(enter(&mut table, &entry), Err(line));
    assert_eq!(
        table.log,
        [format!("PutItem {key}"), format!("GetItem {key}")]
    );
    assert_eq!(table.held(&key), Some((1, &other[..])));

    let mut table = Table::default();
    table.gets.push_back(Fault::Transport);
    let line = format!(
        "build entry {key}: not read back: GetItem returned Transport, and nothing else was written"
    );
    assert_eq!(enter(&mut table, &entry), Err(line));
    let mut table = Table::default();
    table
        .puts
        .push_back((Fault::Error(CONDITION.to_owned()), false));
    assert_eq!(
        stand(&mut table, &key, &entry.encode()),
        Err(Unstood::Absent)
    );
    assert_eq!(
        Unstood::Absent.line("build entry k"),
        "build entry k: the store holds no item under this key behind its put, and nothing else was written"
    );
}

/// A table that two starts share, each call of which waits for its turn in `order`, a list of the starts'
/// numbers.
struct Turn {
    shared: Arc<(Mutex<(Table, usize)>, Condvar)>,
    order: Vec<usize>,
    start: usize,
}

impl Turn {
    fn call<T>(&self, call: impl FnOnce(&mut Table) -> T) -> T {
        let (held, turned) = &*self.shared;
        let mut held = held.lock().unwrap();
        while self.order[held.1] != self.start {
            let (waited, bound) = turned.wait_timeout(held, Duration::from_secs(10)).unwrap();
            assert!(
                !bound.timed_out(),
                "a start made another sequence of calls than one put and one read"
            );
            held = waited;
        }
        let answer = call(&mut held.0);
        held.1 += 1;
        turned.notify_all();
        answer
    }
}

impl Exchange for Turn {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.call(|table| table.get(key))
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.call(|table| table.write(key, write))
    }

    fn namespace(&self) -> Namespace {
        Namespace::new([7; 16]).unwrap()
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// Two starts in the same moment, of one build and of two builds, in each of the six orders of their two
/// puts and two reads: both go on, each entry stands at version 1 with its build's bytes, and every write
/// the table saw was a create, since the table fails the case on any other. Of one build's two puts one
/// commits and the other meets the condition. A start that wrote its entry without the condition would
/// write over the other start's item.
#[test]
fn two_starts_in_the_same_moment_each_go_on_with_their_entry_at_version_1_in_every_order_of_their_calls()
 {
    let orders = [
        [0, 0, 1, 1],
        [0, 1, 0, 1],
        [0, 1, 1, 0],
        [1, 0, 0, 1],
        [1, 0, 1, 0],
        [1, 1, 0, 0],
    ];
    for second in [0xd4, 0xd5] {
        for order in orders {
            let shared = Arc::new((Mutex::new((Table::default(), 0)), Condvar::new()));
            let builds = [0xd4, second];
            let starts: Vec<_> = (builds.iter().enumerate())
                .map(|(start, byte)| {
                    let mut turn = Turn {
                        shared: Arc::clone(&shared),
                        order: order.to_vec(),
                        start,
                    };
                    let entry = entry(*byte);
                    std::thread::spawn(move || enter(&mut turn, &entry))
                })
                .collect();
            for (start, byte) in starts.into_iter().zip(builds) {
                let line = format!("build entry {}: stands", pk(byte));
                assert_eq!(start.join().unwrap(), Ok(line), "{order:?}");
            }
            let (table, calls) = &*shared.0.lock().unwrap();
            assert_eq!(*calls, 4, "{order:?}");
            for byte in builds {
                let value = entry(byte).encode();
                assert_eq!(table.held(&pk(byte)), Some((1, &*value)), "{order:?}");
            }
            let items = if second == 0xd4 { 1 } else { 2 };
            assert_eq!(table.items.len(), items, "{order:?}");
            let puts = table.log.iter().filter(|call| call.starts_with("PutItem "));
            assert_eq!(puts.count(), 2, "{order:?}");
        }
    }
}

/// `run`'s read of its entry is one `GetItem` of this build's key and nothing else, and its line says what
/// the read found: the entry stands, is absent, holds other bytes, or was not read. A read that put the
/// entry, or a line that said `stands` of other bytes, would differ here.
#[test]
fn the_run_s_one_read_says_whether_its_entry_stands_is_absent_holds_other_bytes_or_was_not_read() {
    let key = format!("build#1#reconciler#{}", own_digest());
    let value = own(ZONE).unwrap().encode();
    let cases: [(Table, &str); 4] = [
        (Table::default().with(&key, &value), "stands"),
        (
            Table::default(),
            "absent, so the store's list of builds does not name this build; builds-enter puts it",
        ),
        (
            Table::default().with(&key, b"other"),
            "the store holds other bytes under this key",
        ),
        (
            {
                let mut table = Table::default().with(&key, &value);
                table.gets.push_back(Fault::Error(DENIED.to_owned()));
                table
            },
            "not read: GetItem returned AccessDeniedException",
        ),
    ];
    for (mut table, says) in cases {
        let items = table.items.clone();
        assert_eq!(seen(&mut table, ZONE), format!("build entry {key}: {says}"));
        assert_eq!(table.log, [format!("GetItem {key}")], "{says}");
        assert_eq!(table.items, items, "{says}");
    }
}
