//! A store client over a [`FileLog`] whose whole record loses the log's name during the write.
//!
//! WATERMARK: every admitted client's watermark is one the log holds. A read that raises a durable mark, one of
//! a shard record or of a page, returns only behind a log write whose marks a load of the log's name reads. A
//! read that raises none needs no write and returns without one, also beside a write that the log refuses for
//! the other keys of its batch. The client stays withdrawn behind a write the log refuses.

use std::cell::Cell;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;

use super::store::sim::Shared;
use super::store::{
    Alarm, Client, FileLog, Key, Outcome, Regression, Store, StoreError, Version, Watermark,
    WatermarkLog, Write,
};
use super::store_tests::{PAGES, fresh_directory, seeded, shard};
use crate::bind::record_step::{RecordStep, SCRIPT, Script};
use crate::failover::records::{CoveragePage, Record};

/// Writes the page `key` of `store` once for each version from `from` to `to`, with no client: the page stands
/// at `from` ahead of the call and at `to` behind it.
fn rewritten(store: &Shared, key: Key, from: u64, to: u64) {
    let mut raw = store.clone();
    for expect in from..to {
        let write = Write::Exact {
            expect: Version::new(expect).unwrap(),
            value: CoveragePage::default().encode(),
        };
        assert_eq!(
            raw.write(&key, &write),
            Outcome::Committed(Version::new(expect + 1).unwrap()),
            "premise: the page is rewritten at {expect}"
        );
    }
}

/// A client returns to its earlier alarm only behind a log write that made its marks durable under the log's
/// name, so every admitted client's watermark is one the log holds (WATERMARK). The store's shard has three
/// pages: page 0 at version 7, which the client reads and so acknowledges under a mark its log holds, and then
/// at 8; page 1 at 1; page 2 at 2. The client reads the three in one batch. It holds no mark for two of them,
/// and a raise that brings two new marks records the log whole. Another log's file, which holds page 0 at 3,
/// is renamed over the name during that record, at the record's directory open, behind the writer's own look
/// at the name. The record refuses: the three reads answer the log's error, the client stays withdrawn under
/// the log alarm, and the path holds the other log's file, by inode and bytes, with its one mark. The control
/// renames nothing: the reads return the three pages at 8, 1 and 2, the alarm stays clear, and the file at the
/// path lists those three marks. Each row reads the answers and the file right behind the batch, ahead of any
/// further call of the client, against the versions this comment states.
///
/// Behind the refusal the name holds neither the mark the client acknowledged, 7, nor the one it read, 8, and
/// the log at the name loads. A new client opens over it clear and takes page 0 at version 5 from a store that
/// holds it there, below the 7 that the withdrawn client had acknowledged: the refusal kept that client from
/// admitting a mark its log does not hold, and it is no repair of the log. In the control the same open
/// refuses that page as a regression below the 8 the log holds.
#[test]
fn a_whole_record_whose_file_lost_the_log_s_name_fails_the_reads_it_raised_for_and_withdraws_the_client()
 {
    let directory = fresh_directory("watermark-lost-name");
    let (path, other) = (directory.join("mark"), directory.join("other"));
    PAGES.set(3);
    let keys = [0, 1, 2].map(|page| Key::Page(shard(), page));
    let recorded = |at: &PathBuf| {
        let mut log = FileLog::new(at.clone()).unwrap();
        log.record(&Watermark::default()).unwrap();
        log
    };
    let mut seen = Vec::new();
    for renames in [true, false] {
        let store = seeded();
        rewritten(&store, keys[0], 1, 3);
        rewritten(&store, keys[2], 1, 2);
        let mut their = Client::open(store.clone(), recorded(&other)).unwrap();
        their.read::<CoveragePage>(keys[0]).unwrap();
        drop(their);
        let held = (
            std::fs::metadata(&other).unwrap().ino(),
            std::fs::read(&other).unwrap(),
        );
        rewritten(&store, keys[0], 3, 7);
        // The open's reload opens the directory as well, so the rename is scripted behind the open.
        let mut owner = Client::open(store.clone(), recorded(&path)).unwrap();
        let acknowledged = owner.read::<CoveragePage>(keys[0]);
        let acknowledged = acknowledged.map(|read| read.version().get());
        rewritten(&store, keys[0], 7, 8);
        let renamed = Rc::new(Cell::new(false));
        let (flag, from, to) = (Rc::clone(&renamed), other.clone(), path.clone());
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if renames && step == RecordStep::DirectoryOpen && !flag.replace(true) {
                    std::fs::rename(&from, &to).unwrap();
                }
            }),
        }));
        let reads = owner.read_all::<CoveragePage>(&keys);
        SCRIPT.set(None);
        assert_eq!(renamed.get(), renames, "the rename point was reached");
        let reads = reads
            .into_iter()
            .map(|read| read.map(|read| read.version().get()));
        let reads: Vec<_> = reads.collect();
        let named = (
            std::fs::metadata(&path).unwrap().ino(),
            std::fs::read(&path).unwrap(),
        );
        let listed = Watermark::listed(&named.1).unwrap();
        let alarm = owner.alarm();
        let next = owner.read::<CoveragePage>(keys[0]).map(|_| ());
        let older = seeded();
        rewritten(&older, keys[0], 1, 5);
        let mut new = Client::open(older, FileLog::new(path.clone()).unwrap()).unwrap();
        let opened = (
            new.alarm(),
            new.read::<CoveragePage>(keys[0])
                .map(|read| read.version().get()),
        );
        seen.push((
            renames,
            acknowledged,
            reads,
            (named == held, listed),
            (alarm, next),
            opened,
        ));
        for name in [&path, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let (log, withdrawn) = (Err(StoreError::Log), Err(StoreError::Withdrawn));
    let marks = |held: &[(u16, u64)]| {
        let head = format!("format 3, marks: {}", held.len());
        let lines = held.iter().map(|(page, version)| {
            format!("page {}#{page}: version {version}, fence 0", shard().get())
        });
        std::iter::once(head).chain(lines).collect::<Vec<_>>()
    };
    let below = Regression::Value(keys[0]);
    assert_eq!(
        seen,
        [
            (
                true,
                Ok(7),
                vec![log, log, log],
                (true, marks(&[(0, 3)])),
                (Alarm::Log, withdrawn),
                (Alarm::Clear, Ok(5)),
            ),
            (
                false,
                Ok(7),
                vec![Ok(8), Ok(1), Ok(2)],
                (false, marks(&[(0, 8), (1, 1), (2, 2)])),
                (Alarm::Clear, Ok(())),
                (Alarm::Clear, Err(StoreError::Regression(below))),
            ),
        ],
        "each row: whether another log's file is renamed over the name during the record; the version the \
         client acknowledged for page 0 ahead of the batch; the version of each read of the batch; whether the \
         path holds the other log's file, and the marks the file at the path lists; the alarm behind the batch \
         and the next read; and, for a new client over the path and a store that holds page 0 at version 5, \
         its alarm at its open and its read of that page"
    );
}
