//! When a restart or takeover reaches the selected volume read, `Aged` returns the record from before the latest
//! enrollment. The store retains the current version.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::failover::records::{ERA, EventKind, Record, RecordedPair, VolumeRecord};
use crate::failover::restart::tests::{self as restart_tests, shard_now, volume_id};
use crate::failover::takeover::tests::{
    Card, b_host, b_pair, c_host, c_pair, holder_of, holds_registered, lineage, marked, marked_for,
    shard_record, stored_c, takeover_of,
};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::shard;

/// `Aged` returns `kept` as the item of volume read number `at`, counted from 1, and includes that read in `reads`.
struct Aged {
    inner: Shared,
    at: usize,
    kept: Item,
    reads: Rc<Cell<usize>>,
}

impl Store for Aged {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let Key::Volume(_) = key {
            self.reads.set(self.reads.get() + 1);
            if self.reads.get() == self.at {
                return Ok(Some(self.kept.clone()));
            }
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

type Table = Rc<RefCell<crate::failover::takeover::tests::Reservation>>;

/// `world` returns a store whose volume record enrolls C and B, the item from before the later of the two
/// enrollments, and the reservation table. With `own_last`, C enrolled behind B and the earlier item holds B alone;
/// otherwise B enrolled behind C and the earlier item holds C alone. With `registered`, the table lists C and B
/// beside the holder A; otherwise it lists A alone.
fn world(own_last: bool, registered: bool, fenced: bool) -> (Shared, Item, Table) {
    let (earlier, later) = match own_last {
        true => ((b_host(), b_pair()), (c_host(), c_pair())),
        false => ((c_host(), c_pair()), (b_host(), b_pair())),
    };
    let fence_b = |volume: VolumeRecord, holds_b: bool| match fenced && holds_b {
        true => marked_for(volume, b_host()),
        false => volume,
    };
    let first = match fenced {
        true => marked(lineage(&[earlier])),
        false => lineage(&[earlier]),
    };
    let first = fence_b(first, own_last);
    let mut both = first.clone();
    let attach = both.push(EventKind::Attach, later.0, ERA).unwrap();
    both.pairs.push(RecordedPair {
        host: later.0,
        pair: later.1,
        attach,
        limits: None,
    });
    let store = restart_tests::store(shard_record(), first);
    let key = Key::Volume(volume_id());
    let before = store.0.borrow().current(&key).cloned().unwrap();
    let mut writer = crate::storage::store_tests::client(&store);
    let read = writer.read::<VolumeRecord>(key).unwrap();
    let read = writer.replace(&read, both.clone()).unwrap();
    if fenced && !own_last {
        writer.replace(&read, fence_b(both.clone(), true)).unwrap();
    }
    assert_eq!(
        VolumeRecord::decode(&before.value).map(|record| record.pairs.len() + 1),
        Ok(both.pairs.len())
    );
    let others: &[_] = match registered {
        true => &[c_pair(), b_pair()],
        false => &[],
    };
    (
        store,
        before,
        holds_registered(restart_tests::own(), others),
    )
}

fn aged(store: &Shared, kept: &Item, at: usize) -> (Client<Aged, MemLog>, Rc<Cell<usize>>) {
    let reads = Rc::new(Cell::new(0));
    let aged = Aged {
        inner: store.clone(),
        at,
        kept: kept.clone(),
        reads: Rc::clone(&reads),
    };
    (Client::open(aged, MemLog::default()).unwrap(), reads)
}

fn holder(table: &Table) -> &'static str {
    let table = table.borrow();
    match table.entries.iter().find(|entry| entry.holder) {
        None => "nobody",
        Some(entry) if entry.pair == restart_tests::own() => "A",
        Some(entry) if entry.pair == c_pair() => "C",
        Some(entry) if entry.pair == b_pair() => "B",
        Some(_) => "other",
    }
}

/// `restart_row` runs A's same-host restart. At `at = 0`, the store serves every volume read; otherwise, `Aged`
/// returns the earlier item if the restart reaches volume read `at`.
fn restart_row(own_last: bool, registered: bool, at: usize) -> String {
    let (store, before, table) = world(own_last, registered, false);
    let (mut client, reads) = aged(&store, &before, at);
    let mut card = Card::new(restart_tests::own(), &table);
    let path = restart_tests::restart_of(shard(), holder_of(restart_tests::host()));
    let result = path.run(&mut client, &restart_tests::sample(), &mut card);
    let record = shard_now(&store);
    let outcome = match result {
        Ok(_) => "admitted".to_owned(),
        Err(refused) => format!(
            "refused {:?} flip {}",
            refused.check,
            refused.flip.is_some()
        ),
    };
    format!(
        "restart-A own_last={own_last} registered={registered} at={at} reads={} {outcome} | E {} holder {} \
         commands {:?}",
        reads.get(),
        record.attempts,
        holder(&table),
        card.log
    )
}

/// `takeover_row` runs C's takeover with the earlier item at volume read `at`, then C's restart with the earlier
/// item at its volume read `behind`. With `stopped`, the takeover's device fails at its first command, so the
/// takeover ends behind its compare-and-swap with A holding.
fn takeover_row(
    (own_last, registered): (bool, bool),
    (at, stopped): (usize, bool),
    behind: usize,
) -> String {
    let (store, before, table) = world(own_last, registered, true);
    let (mut client, reads) = aged(&store, &before, at);
    let mut card = Card::new(c_pair(), &table);
    card.stop_at = stopped.then_some(0);
    let result = takeover_of(&store, c_host()).run(&mut client, &stored_c(), &mut card);
    let record = shard_now(&store);
    let committed = record.owner == c_host();
    let (outcome, restarts) = match result {
        Ok(_) => ("admitted".to_owned(), false),
        Err(refused) => (
            format!(
                "refused {:?} recovery {}",
                refused.check,
                refused.recovery.is_some()
            ),
            refused.recovery.is_some(),
        ),
    };
    let held = holder(&table);
    let rerun = if restarts {
        let mut card = Card::new(c_pair(), &table);
        let (mut client, reads) = aged(&store, &before, behind);
        let path = restart_tests::restart_of(shard(), holder_of(c_host()));
        let result = path.run(&mut client, &stored_c(), &mut card);
        let record = shard_now(&store);
        let outcome = match result {
            Ok(_) => "admitted".to_owned(),
            Err(refused) => format!(
                "refused {:?} flip {}",
                refused.check,
                refused.flip.is_some()
            ),
        };
        format!(
            " | restart-C behind={behind} reads={} {outcome} E {} holder {} commands {:?}",
            reads.get(),
            record.attempts,
            holder(&table),
            card.log
        )
    } else {
        String::new()
    };
    format!(
        "takeover-C own_last={own_last} registered={registered} at={at} stopped={stopped} reads={} {outcome} | \
         cas {committed} E {} holder {held} commands {:?}{rerun}",
        reads.get(),
        record.attempts,
        card.log
    )
}

const REGRESSED: &str = "refused Records(Regression(Value(Volume(";
const REREAD: &str = "refused Lineage(Reread(Regression(Value(Volume(";

fn check(wrong: &mut Vec<String>, row: String, parts: &[&str]) {
    println!("ROW {row}");
    if !parts.iter().all(|part| row.contains(part)) {
        wrong.push(format!("{row} lacks {parts:?}"));
    }
}

/// Each sequence opens one client, so its second and third volume reads are checked against the version its first
/// read returned.
#[test]
fn an_earlier_volume_record_behind_the_restart_s_first_read_refuses_it_as_a_regression_with_no_flip()
 {
    let mut wrong = Vec::new();
    for own_last in [false, true] {
        for registered in [true, false] {
            for at in 0..=3 {
                let parts: &[&str] = match at {
                    2 => &[REGRESSED, "flip false | E 4 holder A"],
                    3 => &[REGRESSED, "flip false | E 5 holder A"],
                    _ => &[" admitted | E 5 holder A"],
                };
                check(&mut wrong, restart_row(own_last, registered, at), parts);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn an_earlier_volume_record_behind_a_takeover_s_first_read_refuses_it_and_its_restart_completes_it()
{
    let mut wrong = Vec::new();
    for own_last in [false, true] {
        for registered in [true, false] {
            for at in 0..=3 {
                let row = takeover_row((own_last, registered), (at, false), 0);
                let parts: &[&str] = match (own_last, at) {
                    (true, 1) => &["refused Volume(Events) recovery false | cas false E 4"],
                    (_, 2 | 3) => &[
                        REGRESSED,
                        "recovery true | cas true E 5",
                        "restart-C behind=0",
                        " admitted E 6 holder C",
                    ],
                    _ => &[" admitted | cas true E 5 holder C"],
                };
                check(&mut wrong, row, parts);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A successor's restart opens a new client, whose first volume read sets the mark its later reads are checked
/// against.
#[test]
fn an_earlier_volume_record_behind_a_successor_s_restart_s_first_read_requests_no_flip() {
    let mut wrong = Vec::new();
    for own_last in [false, true] {
        for registered in [true, false] {
            for behind in 0..=3 {
                let row = takeover_row((own_last, registered), (0, true), behind);
                let stopped = "refused Driver(LiveQueues) recovery true | cas true E 5 holder A";
                let parts: &[&str] = match (own_last, behind) {
                    (true, 1) => &[stopped, "refused Volume(Events) flip true E 5 holder A"],
                    (_, 2) => &[stopped, REGRESSED, "flip false E 5 holder A"],
                    (_, 3) => &[stopped, REREAD, "flip false E 6 holder A"],
                    _ => &[stopped, " admitted E 6 holder C"],
                };
                check(&mut wrong, row, parts);
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
