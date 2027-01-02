//! Cases of this build's entry, the table's origin and the capture, over a table of their own that keeps each
//! call in its order and creates an item only where it holds none under the key.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use kestrike::failover::records::Namespace;
use kestrike::failover::report::executable_sha256;
use kestrike::failover::rollout::builds::{Entry, Key};
use kestrike::failover::rollout::capture::{self, Capture, Unwhole};
use kestrike::failover::standbys::Zone;
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{Item, Version, Write};
use kestrike::version::set_text;
use kestrike_aws::Keys;

use super::{Keyed, Unstood, captured, enter, originate, own, seen, stand};

const ZONE: Zone = Zone(1);
const TABLE_ID: &str = "07070707-0707-0707-0707-070707070707";
const CONDITION: &str = "com.amazonaws.dynamodb.v20120810#ConditionalCheckFailedException";
const DENIED: &str = "com.amazon.coral.service#AccessDeniedException";

/// A table of items by key. A create commits at version 1 where the key is absent and is refused by the
/// condition where it stands; any other write fails the case. `puts` holds, for each put in turn, the fault
/// it returns and whether it lands all the same; `gets` the fault of each read in turn; `pages`, where
/// set, the pages the table gives in turn in place of its own keys, two to a page.
#[derive(Default)]
struct Table {
    items: BTreeMap<String, Item>,
    log: Vec<String>,
    puts: VecDeque<(Fault, bool)>,
    gets: VecDeque<Fault>,
    pages: Option<VecDeque<Result<Keys, Fault>>>,
}

impl Table {
    /// A table that gives `pages` in turn in place of its own keys.
    fn paged<const N: usize>(pages: [Result<Keys, Fault>; N]) -> Self {
        Self {
            pages: Some(VecDeque::from(pages)),
            ..Self::default()
        }
    }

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

impl Keyed for Table {
    fn keys(&mut self, behind: Option<&str>) -> Result<Keys, Fault> {
        self.log.push(format!("Scan {}", behind.unwrap_or("-")));
        if let Some(pages) = &mut self.pages {
            return pages.pop_front().expect("a page the case planted");
        }
        let keys = self.items.keys();
        let mut keys = keys.filter(|key| behind.is_none_or(|behind| key.as_str() > behind));
        let page: Vec<String> = keys.by_ref().take(2).cloned().collect();
        let next = keys.next().and(page.last().cloned());
        Ok(Keys { keys: page, next })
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

/// The act makes the origin of a table that holds no record: it reads every page of the table's keys, then
/// leaves its own build's entry standing, then creates the origin, the two lines written here with the
/// table's TableId, and reads it back. Made again over the same table it finds both standing and writes
/// over neither. An act that made the origin ahead of its reading, or without its own entry, would send
/// another sequence.
#[test]
fn the_act_reads_every_page_then_leaves_its_entry_and_the_origin_standing_in_a_table_with_no_record()
 {
    let entry = entry(0xe6);
    let key = pk(0xe6);
    let earlier = entry_of_another_build();
    let mut table = Table::default()
        .with(&earlier.0, &earlier.1)
        .with(&pk(0x01), b"a")
        .with(&pk(0x02), b"b");
    let line = format!(
        "build origin build#origin: stands for TableId {TABLE_ID}; pages of keys read: 2, none with a record"
    );
    assert_eq!(originate(&mut table, &entry, TABLE_ID), Ok(line));
    let scans = ["Scan -".to_owned(), format!("Scan {}", pk(0x01))];
    let made = [
        format!("PutItem {key}"),
        format!("GetItem {key}"),
        "PutItem build#origin".to_owned(),
        "GetItem build#origin".to_owned(),
    ];
    assert_eq!(table.log, [&scans[..], &made[..]].concat());
    let origin = format!("build-origin=1\ntable-id={TABLE_ID}\n");
    assert_eq!(table.held("build#origin"), Some((1, origin.as_bytes())));
    assert_eq!(table.held(&key), Some((1, &*entry.encode())));
    assert!(originate(&mut table, &entry, TABLE_ID).is_ok());
    assert_eq!(table.held("build#origin"), Some((1, origin.as_bytes())));
    assert_eq!(table.items.len(), 5);
    let restored = "8c2b0d9e-6f1a-4c3e-9b7d-2a5e4f6c1d03";
    let refused = originate(&mut table, &entry, restored);
    assert_eq!(
        refused,
        Err("build origin build#origin: the store holds other bytes under this key, and nothing was written \
             over them"
            .to_owned())
    );
    assert_eq!(table.held("build#origin"), Some((1, origin.as_bytes())));
}

/// The key and the value of an entry that another build left.
fn entry_of_another_build() -> (String, Vec<u8>) {
    (pk(0x00), entry(0x00).encode())
}

/// The act makes nothing for a table that holds a record: a shard record, a volume record, a coverage page,
/// a census, a receipt or an item of no known key, on the first page or on the last. The table sees the
/// reads of its keys and no put, and the line names the item. An act that read the first page alone, or
/// took an item it does not know for no record, would make an origin for a store that holds records.
#[test]
fn the_act_makes_nothing_for_a_table_that_holds_a_record_on_any_page() {
    let entry = entry(0xe7);
    for record in [
        "shard#7",
        "volume#vol-0a",
        "page#7#0",
        "standbys#1",
        "replacement#7",
        "unknown",
        "build",
    ] {
        for entries in [0u8, 3] {
            let mut table = Table::default().with(record, b"r");
            for byte in 0..entries {
                table.seed(&pk(byte), b"e");
            }
            let line = format!(
                "build origin: not made: the table holds the item {record}, which is no build entry, and an \
                 origin says that its table held no record when it was made"
            );
            assert_eq!(
                originate(&mut table, &entry, TABLE_ID),
                Err(line),
                "{record}"
            );
            assert!(
                table.log.iter().all(|call| call.starts_with("Scan ")),
                "{:?}",
                table.log
            );
            assert_eq!(table.items.len(), 1 + usize::from(entries), "{record}");
        }
    }
}

/// A page that holds no key and names a key to go on from does not end the table: the act reads on behind
/// it, finds the record on the page behind and makes nothing. A page that is not read ends the act by its
/// number, with no put. An act that took the empty page, or the pages ahead of the failed one, for the
/// whole table would make the origin.
#[test]
fn the_act_reads_on_behind_an_empty_page_that_names_a_key_and_makes_nothing_behind_a_page_it_did_not_read()
 {
    let entry = entry(0xe8);
    let page = |keys: &[&str], next: Option<&str>| {
        Ok(Keys {
            keys: keys.iter().map(|key| (*key).to_owned()).collect(),
            next: next.map(str::to_owned),
        })
    };
    let mut table = Table::paged([page(&[], Some("a")), page(&["shard#7"], None)]);
    let refused = originate(&mut table, &entry, TABLE_ID);
    assert!(refused.is_err_and(|line| line.contains("holds the item shard#7")));
    assert_eq!(table.log, ["Scan -", "Scan a"]);

    let empty = [page(&[], Some("a")), page(&[], Some("b")), page(&[], None)];
    let mut table = Table::paged(empty);
    let made = originate(&mut table, &entry, TABLE_ID);
    assert!(made.is_ok_and(|line| line.contains("pages of keys read: 3, none with a record")));
    assert_eq!(table.log[..3], ["Scan -", "Scan a", "Scan b"]);

    let mut table = Table::paged([page(&[], Some("a")), Err(Fault::Transport)]);
    assert_eq!(
        originate(&mut table, &entry, TABLE_ID),
        Err("build origin: not made: page 2 of the table's keys was not read: Scan returned Transport".to_owned())
    );
    assert_eq!(table.log, ["Scan -", "Scan a"]);
    assert!(table.items.is_empty());

    let mut table = Table::default();
    table
        .puts
        .push_back((Fault::Error(DENIED.to_owned()), false));
    let refused = originate(&mut table, &entry, TABLE_ID);
    assert!(
        refused.is_err_and(|line| line.contains("not put: PutItem returned AccessDeniedException"))
    );
    assert_eq!(
        table.log,
        ["Scan -".to_owned(), format!("PutItem {}", pk(0xe8))]
    );
    assert!(table.items.is_empty());
}

/// The capture of a table of two entries, the origin and two records is one reading that the kernel's
/// reader takes as whole: the table's name and TableId, the stamps of the first and the last page from the
/// wall clock it was given, and each `build#` item with its version and bytes, read by one `GetItem` behind
/// its page. The capture asks the table for no write.
#[test]
fn the_capture_of_a_table_reads_whole_with_each_build_item_and_the_stamps_of_its_pages() {
    let (first, second) = (entry(0x11), entry(0x22));
    let origin = format!("build-origin=1\ntable-id={TABLE_ID}\n");
    let mut table = Table::default()
        .with(&pk(0x11), &first.encode())
        .with(&pk(0x22), &second.encode())
        .with("build#origin", origin.as_bytes())
        .with("shard#7", b"s")
        .with("volume#vol-0a", b"v");
    let mut seconds = [0u64, 61, 3_600].into_iter();
    let wall = || UNIX_EPOCH + Duration::from_secs(seconds.next().unwrap());
    let text = captured(&mut table, ("kestrike-store", TABLE_ID), wall).unwrap();
    let expected = Capture {
        table: "kestrike-store".to_owned(),
        table_id: TABLE_ID.to_owned(),
        read: ("19700101T000000Z".to_owned(), "19700101T010000Z".to_owned()),
        items: vec![
            (pk(0x11), 1, first.encode()),
            (pk(0x22), 1, second.encode()),
            ("build#origin".to_owned(), 1, origin.into_bytes()),
        ],
    };
    assert_eq!(capture::read(&text), Ok(expected));
    let listed = capture::list(&text);
    assert!(listed.whole, "{listed:?}");
    assert_eq!(listed.lines[2], "entries=2");
    let calls = [
        "Scan -".to_owned(),
        format!("GetItem {}", pk(0x11)),
        format!("GetItem {}", pk(0x22)),
        format!("Scan {}", pk(0x22)),
        "GetItem build#origin".to_owned(),
        "Scan shard#7".to_owned(),
    ];
    assert_eq!(table.log, calls);
    assert!(
        text.contains(
            "\npage=3 behind=73686172642337 next=- keys=1 builds=0 read=19700101T010000Z\n"
        )
    );
    assert!(text.ends_with("\nend pages=3 keys=5 builds=3\n"), "{text}");
}

/// A capture is returned whole or not at all: a page or an item that was not read ends it with the line that
/// names it. An entry that was listed by its page and gone at its read stands in the capture as gone, and
/// the reader refuses that capture by its line. An empty page that names a key is one page of the capture.
#[test]
fn a_capture_with_a_page_or_an_item_not_read_is_not_returned_and_a_gone_item_makes_it_not_whole() {
    let wall = || UNIX_EPOCH;
    let mut table = Table::default().with(&pk(0x11), b"e");
    table.gets.push_back(Fault::Transport);
    assert_eq!(
        captured(&mut table, ("t", TABLE_ID), wall),
        Err(format!(
            "build capture: the item {} was not read: GetItem returned Transport",
            pk(0x11)
        ))
    );
    let page = |keys: &[String], next: Option<&str>| {
        Ok(Keys {
            keys: keys.to_vec(),
            next: next.map(str::to_owned),
        })
    };
    let mut table = Table::paged([page(&[], Some("a")), Err(Fault::Unsent)]);
    assert_eq!(
        captured(&mut table, ("t", TABLE_ID), wall),
        Err(
            "build capture: page 2 of the table's keys was not read: Scan returned Unsent"
                .to_owned()
        )
    );
    let mut table = Table::paged([page(&[], Some("a")), page(&[pk(0x11)], None)]);
    let text = captured(&mut table, ("t", TABLE_ID), wall).unwrap();
    assert_eq!(capture::read(&text), Err(Unwhole::Gone(5)), "{text}");
    assert!(text.ends_with("\nend pages=2 keys=1 builds=1\n"), "{text}");
    let mut table =
        Table::paged([page(&[], Some("a")), page(&[pk(0x11)], None)]).with(&pk(0x11), b"e");
    let text = captured(&mut table, ("t", TABLE_ID), wall).unwrap();
    assert_eq!(
        capture::read(&text).map(|capture| capture.items.len()),
        Ok(1),
        "{text}"
    );
}
