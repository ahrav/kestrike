//! When a restart or takeover reaches the selected volume read, `Aged` returns the record from before the latest
//! enrollment. The store retains the current version.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::failover::records::{Record, VolumeRecord};
use crate::failover::restart::tests::{self as restart_tests, shard_now, volume_id};
use crate::failover::takeover::tests::{
    Card, b_host, b_pair, c_host, c_pair, holder_of, holds_registered, lineage, shard_record,
    stored_c, takeover_of, with_c, with_c_and_b,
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
}

type Table = Rc<RefCell<crate::failover::takeover::tests::Reservation>>;

/// `world` returns a store whose volume record enrolls C and B, the item from before the later of the two
/// enrollments, and the reservation table. With `own_last`, C enrolled behind B and the earlier item holds B alone;
/// otherwise B enrolled behind C and the earlier item holds C alone. With `registered`, the table lists C and B
/// beside the holder A; otherwise it lists A alone.
fn world(own_last: bool, registered: bool) -> (Shared, Item, Table) {
    let (first, both) = match own_last {
        true => (
            lineage(&[(b_host(), b_pair())]),
            lineage(&[(b_host(), b_pair()), (c_host(), c_pair())]),
        ),
        false => (with_c(), with_c_and_b()),
    };
    let store = restart_tests::store(shard_record(), first);
    let key = Key::Volume(volume_id());
    let before = store.0.borrow().current(&key).cloned().unwrap();
    let next = Write::Exact {
        expect: before.version,
        value: both.encode(),
    };
    let written = store.clone().write(&key, &next);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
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
    let (store, before, table) = world(own_last, registered);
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
    let (store, before, table) = world(own_last, registered);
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

/// A's restart takes three volume reads. With C and B registered beside the holder, the earlier record at the read
/// behind Report #1 or Report #2 refuses the restart with a flip request; at its first read, and in every read
/// where the table lists A alone, the restart is admitted.
#[test]
fn an_earlier_volume_record_refuses_the_owner_s_restart_with_a_flip_where_the_table_lists_a_pair_it_lacks()
 {
    for own_last in [false, true] {
        for registered in [true, false] {
            for at in 0..=3 {
                let row = restart_row(own_last, registered, at);
                println!("ROW {row}");
                let refusal = match (registered, at) {
                    (true, 2) => Some("refused NotHolding(ForeignRegistrant) flip true | E 4"),
                    (true, 3) => Some("refused NotSole(ForeignRegistrant) flip true | E 5"),
                    _ => None,
                };
                match refusal {
                    Some(refusal) => assert!(row.contains(refusal), "{row}"),
                    None => assert!(row.contains(" admitted | E 5 holder A"), "{row}"),
                }
            }
        }
    }
}

/// C's takeover requests no flip on the earlier record. Where the record lacks B's pair and B is registered, it
/// refuses behind its compare-and-swap. Where the record lacks C's own enrollment, it refuses `Volume(Events)`: at
/// its first read ahead of the compare-and-swap, with no write, and at a later read behind it. C's restart on the
/// store's own reads then completes each takeover that committed its write.
#[test]
fn an_earlier_volume_record_refuses_a_takeover_with_no_flip_and_its_restart_completes_it() {
    for own_last in [false, true] {
        for registered in [true, false] {
            for at in 0..=3 {
                let row = takeover_row((own_last, registered), (at, false), 0);
                println!("ROW {row}");
                let refused = match (own_last, registered, at) {
                    (true, _, 1) => Some("refused Volume(Events) recovery false | cas false E 4"),
                    (true, _, 2 | 3) => Some("refused Volume(Events) recovery true | cas true E 5"),
                    (false, true, 2) => Some("refused Holder(Registrants(ForeignRegistrant))"),
                    (false, true, 3) => Some("refused NotSole(ForeignRegistrant) recovery true"),
                    _ => None,
                };
                match refused {
                    None => assert!(row.contains(" admitted | cas true E 5 holder C"), "{row}"),
                    Some(refused) => {
                        assert!(row.contains(refused), "{row}");
                        let rerun = row.contains("restart-C behind=0");
                        assert_eq!(rerun, at != 1, "{row}");
                        assert!(at == 1 || row.contains(" admitted E 6 holder C"), "{row}");
                    }
                }
            }
        }
    }
}

/// C's takeover commits its write and stops at its first device command, and C's restart takes the lineage arm.
/// The earlier record that lacks C's own enrollment refuses that restart `Volume(Events)` with a flip request at
/// its first and second volume reads, with A alone in the table as well. The record that lacks B's pair refuses it
/// with a flip request at the read behind Report #1 where B is registered.
#[test]
fn an_earlier_volume_record_refuses_a_successor_s_restart_with_a_flip_request() {
    for own_last in [false, true] {
        for registered in [true, false] {
            for behind in 0..=3 {
                let row = takeover_row((own_last, registered), (0, true), behind);
                println!("ROW {row}");
                assert!(
                    row.contains(
                        "refused Driver(LiveQueues) recovery true | cas true E 5 holder A"
                    )
                );
                let refused = match (own_last, registered, behind) {
                    (true, _, 1 | 2) => Some("refused Volume(Events) flip true E 5 holder A"),
                    (false, true, 2) => {
                        Some("refused NotHolding(ForeignHolder) flip true E 5 holder A")
                    }
                    _ => None,
                };
                match refused {
                    Some(refused) => assert!(row.contains(refused), "{row}"),
                    None => assert!(row.contains(" admitted E 6 holder C"), "{row}"),
                }
            }
        }
    }
}
