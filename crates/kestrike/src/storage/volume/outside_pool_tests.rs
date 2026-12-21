//! One test writes `checkpointed`'s pool image and record; the other attaches a supplied image warm and cold.
//!
//! A pool's record is one line of eleven decimal numbers, one space apart: the named checkpoint's slot, session,
//! capture and units, the layout's units, slots, slot units and entries, the count of published keys, the end of the
//! planted suffix or 0 for none, and 1 for a sealed metadata area or 0 for an atomic one.

use super::*;
use crate::storage::device::BlockWrite;
use crate::storage::recovery::delta::{Block, Cause, Record, UNIT_LEN, identity_of};
use crate::storage::recovery::delta_tests::{packed_as, packed_sectored_at};
use crate::storage::recovery::{FormatId, Labeled};
use crate::storage::store_tests::shard;
use crate::storage::volume_fixture::OneBlock;

/// `COUNT` specifies how many keys `checkpointed` publishes.
const COUNT: u8 = 3;
const REMOVED: u8 = 2;
const SUFFIX_END: u64 = 3;

fn held(sealed: bool) -> Option<OneBlock> {
    sealed.then(|| OneBlock::hold(BlockWrite::Sealed))
}

fn sectored(block: Block, records: &[Record]) -> Vec<Box<[u8; UNIT_LEN]>> {
    packed_sectored_at(block, 0, records)
}

fn attached<R>(
    (store, bytes, committed): (&Media, &[u8], bool),
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let label = if committed {
        Labeled::Committed(FormatId(bytes[24..40].try_into().expect("a format ID")))
    } else {
        Labeled::Shared
    };
    relaunched_under(sourced(), (store, 1, true), label, source, body)
}

fn directory(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name).map(std::path::PathBuf::from)
}

fn set(name: &str, value: &str) -> bool {
    std::env::var_os(name).is_some_and(|found| found == value)
}

fn created(path: &std::path::Path, bytes: &[u8]) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .expect("a new file");
    file.write_all(bytes).expect("the file's bytes");
}

struct Pool {
    named: NamedCheckpoint,
    layout: Layout,
    count: u8,
    end: u64,
    sealed: bool,
}

fn recorded(text: &str) -> Pool {
    let line = text.strip_suffix('\n').expect("one line");
    let fields: Vec<u64> = line
        .split(' ')
        .map(|field| field.parse().expect("a decimal number"))
        .collect();
    let [
        slot,
        session,
        capture,
        units,
        prefix,
        slots,
        slot_units,
        entries,
        count,
        end,
        sealed,
    ] = fields[..]
    else {
        panic!("eleven fields: {line}");
    };
    let narrow = |value: u64| u32::try_from(value).expect("a 32-bit field");
    assert!(sealed <= 1, "the area flag: {line}");
    Pool {
        named: NamedCheckpoint {
            slot: narrow(slot),
            session,
            capture: narrow(capture),
            units: narrow(units),
        },
        layout: Layout {
            units: prefix,
            slots: narrow(slots),
            slot_units: narrow(slot_units),
            entries: narrow(entries),
        },
        count: u8::try_from(count).expect("a count of keys"),
        end,
        sealed: sealed == 1,
    }
}

/// Returns the count of differing bytes and the unit of the first.
fn changed(before: &[u8], after: &[u8]) -> (usize, Option<usize>) {
    assert_eq!(before.len(), after.len());
    let differs = |at: &usize| before[*at] != after[*at];
    let count = (0..before.len()).filter(differs).count();
    let first = (0..before.len()).find(differs).map(|at| at / IO_UNIT);
    (count, first)
}

/// `OUTSIDE_POOL_WRITE` selects the directory where the test creates `pool.img` (media) and `pool.txt` (record) for
/// `checkpointed(COUNT)`.
#[test]
fn outside_probe_writes_a_pool() {
    let Some(directory) = directory("OUTSIDE_POOL_WRITE") else {
        return;
    };
    let sealed = set("OUTSIDE_POOL_AREA", "sealed");
    let _facts = held(sealed);
    let (store, entries, named, layout, session, _) = checkpointed(COUNT);
    assert_eq!(entries.len(), usize::from(COUNT));
    let stray = set("OUTSIDE_POOL_SUFFIX", "2");
    let end = if stray || set("OUTSIDE_POOL_SUFFIX", "1") {
        let removed = entries
            .iter()
            .find(|entry| entry.key == key(REMOVED))
            .expect("the key was captured");
        let block = Block {
            shard: shard(),
            session,
            lsn: 0,
        };
        let mut identity = identity_of(removed);
        if stray {
            identity.version += 1;
        }
        let records = [Record::Remove {
            identity,
            cause: Cause::Invalidate,
        }];
        let blocks = if sealed {
            sectored(block, &records)
        } else {
            packed_as(block, &records)
        };
        assert_eq!(blocks.len(), 1);
        plant_suffix(&store, &layout, 0, &blocks);
        SUFFIX_END
    } else {
        0
    };
    let NamedCheckpoint {
        slot,
        session,
        capture,
        units,
    } = named;
    let Layout {
        units: prefix,
        slots,
        slot_units,
        entries: rows,
    } = layout;
    let line = format!(
        "{slot} {session} {capture} {units} {prefix} {slots} {slot_units} {rows} {COUNT} {end} {}\n",
        u8::from(sealed)
    );
    let pool = recorded(&line);
    assert_eq!((pool.named, pool.layout), (named, layout));
    created(&directory.join("pool.img"), &store.borrow());
    created(&directory.join("pool.txt"), line.as_bytes());
    println!(
        "OUTSIDE wrote bytes={} record={}",
        store.borrow().len(),
        line.trim_end()
    );
}

#[test]
fn outside_probe_opens_a_pool() {
    let Some(directory) = directory("OUTSIDE_POOL_READ") else {
        return;
    };
    let bytes = std::fs::read(directory.join("pool.img")).expect("the pool's media");
    let text = std::fs::read_to_string(directory.join("pool.txt")).expect("the pool's record");
    let pool = recorded(&text);
    let (named, count) = (pool.named, pool.count);
    let layout = if set("OUTSIDE_POOL_LAYOUT", "own") {
        super::layout(2)
    } else {
        pool.layout
    };
    let _facts = held(pool.sealed);
    let committed = set("OUTSIDE_POOL_LABEL", "committed");
    println!(
        "OUTSIDE read bytes={} fixture={} record={}",
        bytes.len(),
        crate::storage::volume_fixture::MEDIA,
        text.trim_end()
    );
    let ancestry = if pool.end > 0 {
        vec![Suffix {
            session: named.session,
            start: 0,
            certified: 0,
            end: pool.end,
        }]
    } else {
        Vec::new()
    };
    let warm: Media = Rc::new(std::cell::RefCell::new(bytes.clone()));
    attached(
        (&warm, &bytes, committed),
        |session| {
            WarmSource::new(
                &manifest(named, 0, &ancestry, session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            let report = volume.recovery_report().warm;
            println!("OUTSIDE report {report:?}");
            println!(
                "OUTSIDE warm outcome={:?} readiness={:?} installed={} omitted={} failed_units={} unread_units={} \
                 suffix_tails={} suffix_damage={} resident={} writes={}",
                volume.metadata_outcome(),
                volume.readiness(),
                report.installed,
                report.omitted,
                report.failed_units,
                report.unread_units,
                report.suffix_tails,
                report.suffix_damage,
                resident(storage),
                writes(control)
            );
            if volume.readiness() != State::Loaded {
                return;
            }
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let (mut whole, mut missing, mut other) = (0, 0, 0);
            for n in 1..=count {
                match lookup(&mut reader, &key(n), 4) {
                    Ok(lease) => {
                        let delivered = read_back(volume, control, &lease);
                        let expected = [&key(n)[..4], &[n; 40][..]].concat();
                        if delivered.status == ReadStatus::Complete && delivered.bytes == expected {
                            whole += 1;
                        } else {
                            println!("OUTSIDE warm key={n} status={:?}", delivered.status);
                            other += 1;
                        }
                    }
                    Err(LookupError::Missing) => missing += 1,
                    Err(refused) => {
                        println!("OUTSIDE warm key={n} refused={refused:?}");
                        other += 1;
                    }
                }
            }
            println!("OUTSIDE warm keys={count} whole={whole} missing={missing} other={other}");
        },
    );
    println!("OUTSIDE warm changed={:?}", changed(&bytes, &warm.borrow()));
    let cold: Media = Rc::new(std::cell::RefCell::new(bytes.clone()));
    attached(
        (&cold, &bytes, committed),
        |_| None,
        |storage, volume, control| {
            load(volume, control);
            println!(
                "OUTSIDE cold outcome={:?} readiness={:?} resident={} writes={}",
                volume.metadata_outcome(),
                volume.readiness(),
                resident(storage),
                writes(control)
            );
        },
    );
    println!("OUTSIDE cold changed={:?}", changed(&bytes, &cold.borrow()));
}
