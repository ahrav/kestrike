//! A store client over a [`FileLog`] whose whole record loses the log's name during the write.
//!
//! WATERMARK: every admitted client's watermark is one the log holds. The client returns from a read only behind
//! a log write whose marks a load of the log's name reads, and stays withdrawn behind a write the log refuses.

use std::cell::Cell;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::rc::Rc;

use super::store::{Alarm, Client, FileLog, Key, StoreError, Watermark, WatermarkLog};
use super::store_tests::{fresh_directory, seeded, shard};
use crate::bind::record_step::{RecordStep, SCRIPT, Script};
use crate::failover::records::CoveragePage;

/// A client returns to its earlier alarm only behind a log write that made its marks durable under the log's
/// name, so every admitted client's watermark is one the log holds (WATERMARK). The client reads the two pages
/// of the seeded shard, for which it holds no mark, and a raise that brings two new marks records the log whole.
/// Another log's file is renamed over the name during that record, at the record's directory open, behind the
/// writer's own look at the name: the record refuses, both reads answer the log's error, the client stays
/// withdrawn under the log alarm, and the path holds the other log's file, by inode and bytes. The control
/// renames nothing: both reads return their pages, the alarm stays clear, and the path loads the client's
/// watermark.
#[test]
fn a_whole_record_whose_file_lost_the_log_s_name_fails_the_reads_it_raised_for_and_withdraws_the_client()
 {
    let directory = fresh_directory("watermark-lost-name");
    let (path, other) = (directory.join("mark"), directory.join("other"));
    let store = seeded();
    let keys = [0, 1].map(|page| Key::Page(shard(), page));
    let recorded = |at: &PathBuf| {
        let mut log = FileLog::new(at.clone()).unwrap();
        log.record(&Watermark::default()).unwrap();
        log
    };
    let mut seen = Vec::new();
    for renames in [true, false] {
        let mut their = Client::open(store.clone(), recorded(&other)).unwrap();
        their.read::<CoveragePage>(keys[0]).unwrap();
        drop(their);
        let held = (
            std::fs::metadata(&other).unwrap().ino(),
            std::fs::read(&other).unwrap(),
        );
        // The open's reload opens the directory as well, so the rename is scripted behind the open.
        let mut owner = Client::open(store.clone(), recorded(&path)).unwrap();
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
        let reads: Vec<_> = reads.into_iter().map(|read| read.map(|_| ())).collect();
        let alarm = owner.alarm();
        let next = owner.read::<CoveragePage>(keys[0]).map(|_| ());
        let named = (
            std::fs::metadata(&path).unwrap().ino(),
            std::fs::read(&path).unwrap(),
        );
        let loaded = FileLog::new(path.clone()).unwrap().load().unwrap();
        seen.push((
            renames,
            reads,
            alarm,
            next,
            named == held,
            &loaded == owner.watermark(),
        ));
        for name in [&path, &other] {
            std::fs::remove_file(name).ok();
        }
    }
    std::fs::remove_dir_all(&directory).unwrap();
    let (log, withdrawn) = (Err(StoreError::Log), Err(StoreError::Withdrawn));
    assert_eq!(
        seen,
        [
            (true, vec![log, log], Alarm::Log, withdrawn, true, false),
            (
                false,
                vec![Ok(()), Ok(())],
                Alarm::Clear,
                Ok(()),
                false,
                true
            ),
        ],
        "each row: whether another log's file is renamed over the name during the record, the two reads, the \
         alarm behind them, the next read, whether the path holds the other log's file, and whether the path \
         loads the client's watermark"
    );
}
