//! Each case substitutes an earlier version of the volume record for one volume read of a serving owner's view,
//! while the store retains the current version. The client applies watermarks only to the shard record and the
//! coverage pages, so the owner's poll accepts the earlier volume record.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::tests::{periods, records};
use super::view_tests::{Events, Listing, clean_listing, rewrite_volume};
use super::{Duties, Open};
use crate::failover::fresh::tests::registrant;
use crate::failover::records::VolumeRecord;
use crate::failover::restart::tests::{own, volume_id};
use crate::failover::serving::Cause;
use crate::failover::takeover::tests::{b_host, b_pair, c_pair, instance_of, with_c_and_b};
use crate::host::lane::tests::bounds;
use crate::host::lane::{Lane, Plane};
use crate::host::serve::loop_tests::{Stage, staged};
use crate::host::{Exit, HostGate, Rerun};
use crate::storage::ReservationCommand;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::client as store_client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::layout;

/// `Counted` includes the read served from `kept` in `volume_reads`.
#[derive(Clone)]
struct Counted {
    inner: Shared,
    volume_reads: Rc<Cell<usize>>,
    volume_writes: Rc<Cell<usize>>,
    kept: Rc<RefCell<Option<Item>>>,
    served: Rc<Cell<bool>>,
}

impl Store for Counted {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let Key::Volume(_) = key {
            self.volume_reads.set(self.volume_reads.get() + 1);
            if let Some(item) = self.kept.borrow_mut().take() {
                self.served.set(true);
                return Ok(Some(item));
            }
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if let Key::Volume(_) = key {
            self.volume_writes.set(self.volume_writes.get() + 1);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

type Staged<'w> = Duties<'w, Counted, MemLog, TestPlatform>;

fn duties_over<'w>(stage: &Stage<'w>, listed: bool) -> (Staged<'w>, Counted, Option<Listing>) {
    let store = Counted {
        inner: stage.store.clone(),
        volume_reads: Rc::default(),
        volume_writes: Rc::default(),
        kept: Rc::default(),
        served: Rc::default(),
    };
    let listing = listed.then(|| Listing::new(&Events::default()));
    let plane = listing.clone().map(|listing| Plane(Box::new(listing)));
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(
            Client::open(store.clone(), MemLog::default()).unwrap(),
            stage.storage,
        ),
        records(),
        plane,
        bounds(),
        periods(),
    );
    (duties, store, listing)
}

/// `enroll_b` replaces the volume record with one that holds B's attach entry and B's enrolled pair.
fn enroll_b(store: &Shared) {
    let mut client = store_client(store);
    let read = client
        .read::<VolumeRecord>(Key::Volume(volume_id()))
        .unwrap();
    let next = VolumeRecord {
        layout: layout(),
        ..with_c_and_b()
    };
    client.replace(&read, next).unwrap();
}

fn current(store: &Shared) -> Item {
    let key = Key::Volume(volume_id());
    store.0.borrow().current(&key).cloned().unwrap()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    Current,
    /// The sim store's `StaleCurrentRead` arm on the view's volume read, whose previous version lacks B.
    Volume,
    /// The same arm on a previous version that holds the current version's bytes.
    Same,
    /// The item from before B's enrollment, returned for one volume read after a later write of the current bytes.
    Older,
    /// The same arm on the view's shard read, which the watermark covers.
    Shard,
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    exit: &'static str,
    withdrawal: Option<Cause>,
    flip: bool,
    volume_writes: usize,
    ended_preempts: usize,
}

fn exit_name(exit: &Exit) -> &'static str {
    match exit {
        Exit::Stopped => "stopped",
        Exit::Retire(_) => "retire",
        Exit::Rerun(Rerun::Withdrawn) => "rerun-withdrawn",
        Exit::Rerun(_) => "rerun-other",
        Exit::Deposed => "deposed",
        _ => "other",
    }
}

fn ended_preempts(registry: &crate::storage::gate_fixture::Control) -> usize {
    (registry.borrow().log.iter())
        .filter(|command| matches!(command, ReservationCommand::PreemptEnded(_)))
        .count()
}

/// `run` serves the stage's tenure, enrolls B, and aims `aim` at the next view once the duties stand idle: at
/// once when `settled` is false, and behind three further volume reads and a cleared deferral when it is true.
/// With `registered`, the table lists C and B beside the holder A; otherwise it lists A alone. With `listed`, the
/// duties read a listing that shows the instances of A, C and B.
fn run(aim: Aim, listed: bool, settled: bool, registered: bool) -> Row {
    staged(|mut stage| {
        let (mut duties, counted, listing) = duties_over(&stage, listed);
        let (store, registry) = (stage.store.clone(), stage.registry.clone());
        let reads = Rc::clone(&counted.volume_reads);
        let armed = Cell::new(None::<usize>);
        let mut phase = 0;
        let mut enrolled_at = 0;
        let mut before = None;
        let (mut withdrawal, mut flip) = (None, false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if armed.get().is_some_and(|at| reads.get() >= at + 6) {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let idle = duties.open == Open::Opened && duties.viewing.is_none();
                let clear = !owner.authority_report().pending;
                match phase {
                    0 if idle => {
                        before = Some(current(&store));
                        enroll_b(&store);
                        registry.borrow_mut().entries = match registered {
                            true => vec![
                                registrant(own(), 1, true),
                                registrant(c_pair(), 2, false),
                                registrant(b_pair(), 3, false),
                            ],
                            false => vec![registrant(own(), 1, true)],
                        };
                        if let Some(listing) = &listing {
                            let mut shown = clean_listing();
                            shown.push(instance_of(b_host()).as_str().to_owned());
                            listing.set(Ok(shown));
                        }
                        if matches!(aim, Aim::Same | Aim::Older) {
                            rewrite_volume(&store, |_| {});
                        }
                        enrolled_at = reads.get();
                        phase = 1;
                    }
                    1 if idle && (!settled || (reads.get() >= enrolled_at + 3 && clear)) => {
                        match aim {
                            Aim::Current => {}
                            Aim::Volume | Aim::Same => store.schedule(Arm::StaleCurrentRead),
                            Aim::Older => *counted.kept.borrow_mut() = before.take(),
                            Aim::Shard => {
                                store.schedule(Arm::Pass);
                                store.schedule(Arm::StaleCurrentRead);
                            }
                        }
                        armed.set(Some(reads.get()));
                        phase = 2;
                    }
                    _ => {}
                }
                let exit = duties.turn(owner, now);
                let report = owner.authority_report();
                withdrawal = withdrawal.or(report.withdrawal);
                flip |= report.flip.is_some();
                exit
            },
        );
        assert!(armed.get().is_some(), "the aim was set");
        assert_eq!(aim == Aim::Older, counted.served.get(), "{aim:?}");
        Row {
            exit: exit_name(&served.exit),
            withdrawal,
            flip,
            volume_writes: counted.volume_writes.get(),
            ended_preempts: ended_preempts(&registry),
        }
    })
}

const FOREIGN: &str = "Some(Report(ReportTrigger(ForeignRegistrant)))";

fn rows(aim: Aim, registered: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for listed in [false, true] {
        for settled in [false, true] {
            let row = run(aim, listed, settled, registered);
            println!(
                "ROW aim={aim:?} registered={registered} listed={listed} settled={settled} {row:?}"
            );
            assert_eq!((row.volume_writes, row.ended_preempts), (0, 0));
            rows.push(row);
        }
    }
    rows
}

/// The table lists C and B beside the holder A, and the earlier record lacks B's pair. The poll judges the Report
/// against that record and ends the tenure `Retire` with a flip request, at once and behind a settled view, with
/// and without a listing.
#[test]
fn an_earlier_volume_record_that_lacks_a_listed_registrant_s_pair_retires_the_serving_owner() {
    for aim in [Aim::Volume, Aim::Older] {
        for row in rows(aim, true) {
            let withdrawal = format!("{:?}", row.withdrawal);
            assert_eq!((row.exit, row.flip), ("retire", true), "{aim:?}");
            assert_eq!(withdrawal, FOREIGN, "{aim:?}");
        }
    }
}

/// The owner stays in service on an earlier record in three forms: one that holds the current bytes at a lower
/// version, one that lacks the pair of an enrolled host the table omits, and the current record.
#[test]
fn an_earlier_volume_record_whose_pairs_cover_the_report_keeps_the_owner_serving() {
    let kept = [
        (Aim::Current, true),
        (Aim::Current, false),
        (Aim::Same, true),
        (Aim::Same, false),
        (Aim::Volume, false),
        (Aim::Older, false),
    ];
    for (aim, registered) in kept {
        for row in rows(aim, registered) {
            assert_eq!(
                (row.exit, row.withdrawal, row.flip),
                ("stopped", None, false)
            );
        }
    }
}

/// The control: the same arm on the view's shard read withdraws the tenure under `Cause::Regression`, which reruns
/// with no flip request.
#[test]
fn the_same_arm_on_the_shard_read_reruns_the_tenure_as_a_regression() {
    for registered in [true, false] {
        for row in rows(Aim::Shard, registered) {
            let regressed = ("rerun-withdrawn", Some(Cause::Regression), false);
            assert_eq!((row.exit, row.withdrawal, row.flip), regressed);
        }
    }
}
