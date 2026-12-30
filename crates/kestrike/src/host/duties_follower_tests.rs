//! The duties of a range that follows the volume's leading shard, over a tenure that [`Restart::follow`] opened and
//! the serving loop runs. `shard()` is the follower, on the fixture's warm volume, and `leader()` the leading shard
//! whose name the volume's record carries.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use super::tests::{TEST_VIEW_US, periods, records, rewrite};
use super::view_tests::{Listing, clean_listing, rewrite_volume};
use super::{Duties, Open};
use crate::failover::evidence::NotSole;
use crate::failover::fresh::tests::registrant;
use crate::failover::identity::Split;
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{EventKind, Follow, ShardRecord, VolumeRecord};
use crate::failover::restart::Restart;
use crate::failover::restart::tests::{own, restart_of, shard_now, volume_id};
use crate::failover::serving::{Cause, ReportTrigger, State};
use crate::failover::takeover::tests::{b_pair, c_host, instance_of, with_c_and_b};
use crate::host::fencer::Release;
use crate::host::fencer_tests::fencer_of;
use crate::host::lane::tests::bounds;
use crate::host::lane::{Lane, Plane};
use crate::host::plan::SplitVolumes;
use crate::host::recover_tests::own_holds;
use crate::host::serve::loop_tests::{
    Short, Stage, TRUSTED, staged, staged_over, staged_reading_by,
};
use crate::host::serve::tests::warm_volume;
use crate::host::siblings::Siblings;
use crate::host::{Exit, HostGate, Rerun, Tenure};
use crate::net::ownership::Shard;
use crate::storage::device::BlockWrite;
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::Control;
use crate::storage::store::sim::{MemLog, Recorder, Request, Shared};
use crate::storage::store::{Client, Item, Key, Leading, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::{client as store_client, seed_shard, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, stating, storage};
use crate::storage::{AuthorityReport, ReservationCommand, ServingAuthority, Session};

fn leader() -> Shard {
    Shard::new(shard().get() + 1).unwrap()
}

fn ranged(leader: Shard, record: ShardRecord, index: u8, under: u32) -> ShardRecord {
    ShardRecord {
        spare: None,
        standby: None,
        follow: Some(Follow {
            leader,
            range: Split::new(2, index).unwrap(),
            under,
        }),
        ..record
    }
}

/// The fixture's warm volume split over two shards: `shard()` keeps its checkpoint and media as range 1, and the
/// leading shard, which the volume's record names, stands at `E` 6 behind this host's bump.
fn split_volume((store, media): (Shared, Media)) -> ((Shared, Media), Leading) {
    rewrite(&store, Key::Shard(shard()), |record| {
        ranged(leader(), record, 1, 5)
    });
    let whole = ShardRecord {
        shard: leader(),
        attempts: 5,
        checkpoint: None,
        cut: 0,
        ancestry: Default::default(),
        ..shard_now(&store)
    };
    seed_shard(&store, ranged(leader(), whole, 0, 0));
    rewrite_volume(&store, |held| held.shard = Some(leader()));
    let mut client = store_client(&store);
    let read = client.read::<ShardRecord>(Key::Shard(leader())).unwrap();
    let session = Session::activate(client.bump(&read).unwrap()).unwrap();
    ((store, media), Leading::of(&session))
}

/// A stage whose tenure is a follower's, opened through the gate over this host's own driver.
fn staged_follower<R>(body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    staged_follower_over(warm_volume(), |staged| {
        body(staged.expect("the follower reaches `Live`"))
    })
}

fn staged_follower_over<R>(
    volume: (Shared, Media),
    body: impl for<'w> FnOnce(Result<Stage<'w>, Short>) -> R,
) -> R {
    let _split = SplitVolumes::admitted();
    let (volume, leading) = split_volume(volume);
    let store = volume.0.clone();
    staged_reading_by(
        (own_holds(), own(), false),
        volume,
        (|| storage(1), 0, TRUSTED),
        move |disk, arena, clock, serving| {
            let mut fencer = fencer_of(disk, own(), arena, clock);
            let opening: Restart<'_> = restart_of(leader(), records().holder);
            let opened = opening
                .follow(
                    &mut store_client(&store),
                    (shard(), &leading),
                    own(),
                    &mut fencer,
                )
                .unwrap();
            let Release::Driver(disk) = fencer.release() else {
                panic!("the fencer gives its driver back");
            };
            let named = Some(opened.read().clone());
            let (authority, fencing) = ServingAuthority::restarted(opening.bounds, serving, opened);
            Tenure {
                authority,
                fencing,
                disk,
                arena,
                lineage: false,
                enrolled: None,
                named,
            }
        },
        body,
    )
}

/// A stage whose tenure is the leading shard's: `shard()` keeps the fixture's warm volume as range 0, by the restart.
fn staged_leader<R>(body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    let _split = SplitVolumes::admitted();
    let (store, media) = warm_volume();
    rewrite(&store, Key::Shard(shard()), |record| {
        ranged(shard(), record, 0, 0)
    });
    staged_over((store, media), body)
}

/// A recorder over the stage's store that returns no value for the record `dark` names.
#[derive(Clone)]
struct Records {
    inner: Recorder,
    dark: Rc<Cell<Option<Key>>>,
}

impl Store for Records {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let item = self.inner.read(key);
        match self.dark.get() == Some(*key) {
            true => Err(Unavailable),
            false => item,
        }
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

/// How a tenure stood when its run ended, `spans` view periods behind the change unless a duty ended it first.
struct Ran {
    exit: Exit,
    report: AuthorityReport,
    unobserved: u64,
    /// The records each request behind the change read or wrote, `true` for a write.
    requests: Vec<(bool, Key)>,
    ended_preempts: usize,
}

/// Serves `stage` until its open settled and a view is adopted, applies `change`, and serves on.
fn ran(
    mut stage: Stage<'_>,
    spans: u64,
    change: impl Fn(&Shared, &Control, &Listing, &Cell<Option<Key>>),
) -> Ran {
    let listing = Listing::new(&Arc::new(Mutex::new(Vec::new())));
    let records_store = Records {
        inner: Recorder::new(&stage.store),
        dark: Rc::default(),
    };
    let client = Client::open(records_store.clone(), MemLog::default()).unwrap();
    let duties = Duties::new(
        (&HostGate::qualified(), StandbyGate::qualified()),
        Lane::inline(client, stage.storage),
        records(),
        Some(Plane(Box::new(listing.clone()))),
        bounds(),
        periods(),
    );
    let siblings = Siblings::default();
    let follows = stage
        .owner
        .as_ref()
        .is_some_and(|owner| owner.followee().is_some());
    let mut duties = match follows {
        true => duties,
        false => duties.beside(&siblings, 0),
    };
    let (store, registry) = (stage.store.clone(), stage.registry.clone());
    let (mut changed, mut last) = (None, None);
    let (served, _) = stage.serve_until(
        |_, _, _| {},
        |owner, now| {
            if duties.open == Open::Opened && duties.viewing.is_none() && changed.is_none() {
                records_store.inner.take();
                change(&store, &registry, &listing, &records_store.dark);
                duties.listing_at = now;
                changed = Some(now);
            }
            // Range 1 answers each ask of an owner that leads.
            if let Some(asked) = siblings.asked() {
                siblings.say(asked, true);
            }
            let exit = duties.turn(owner, now);
            last = Some((owner.authority_report(), duties.unobserved()));
            let over = changed.is_some_and(|at| now >= at + spans * TEST_VIEW_US);
            exit.or(over.then_some(Exit::Stopped))
        },
    );
    assert!(changed.is_some(), "the open settled: {:?}", served.exit);
    let (report, unobserved) = last.unwrap();
    let requests = (records_store.inner.take().into_iter())
        .filter_map(|request| match request {
            Request::Read(key) => Some((false, key)),
            Request::Write(key, _) => Some((true, key)),
            Request::Device(_) => None,
        })
        .collect();
    let ended_preempts = (registry.borrow().log.iter())
        .filter(|command| matches!(command, ReservationCommand::PreemptEnded(_)))
        .count();
    Ran {
        exit: served.exit,
        report,
        unobserved,
        requests,
        ended_preempts,
    }
}

/// A follower serves on over a volume record that names its leading shard, and admits a standby that enrolls there:
/// B's pair joins the pairs its own Report is judged against, so no deferral of B stands. Each view reads the
/// volume's record, then the leading shard's, then the range's own.
#[test]
fn a_follower_serves_on_and_admits_a_standby_from_the_volume_record_of_its_leading_shard() {
    let ran = staged_follower(|stage| {
        ran(stage, 8, |store, registry, _, _| {
            let named = |held: &mut VolumeRecord| {
                *held = stating(VolumeRecord {
                    layout: layout(),
                    shard: Some(leader()),
                    ..with_c_and_b()
                });
            };
            rewrite_volume(store, named);
            let b = registrant(b_pair(), 3, false);
            registry.borrow_mut().entries.push(b);
        })
    });
    assert_eq!(ran.exit, Exit::Stopped);
    let report = ran.report;
    assert_eq!(
        (report.state, report.withdrawal, report.flip, report.pending),
        (State::Serving, None, None, false)
    );
    let views: Vec<Key> = (ran.requests.iter())
        .filter(|(write, _)| !write)
        .map(|(_, key)| *key)
        .collect();
    let view = [
        Key::Volume(volume_id()),
        Key::Shard(leader()),
        Key::Shard(shard()),
    ];
    assert!(views.len() >= 6 * view.len(), "{views:?}");
    assert!(
        views.windows(3).filter(|read| *read == view).count() >= 6,
        "each view reads the three records in order: {views:?}"
    );
    assert!(!ran.requests.contains(&(true, Key::Volume(volume_id()))));
}

/// What ends a follower, and how. A leading shard that left the tenure the range was followed under deposes it, as
/// the range's own later tenure does. What one owner of a whole volume parks on with a flip request ends a follower
/// withdrawn, for the same cause and with no request: the leading shard's owner alone asks for the flip.
#[test]
fn a_follower_ends_with_its_leading_tenure_and_requests_no_flip() {
    type Change = fn(&Shared, &Control, &Listing, &Cell<Option<Key>>);
    let withdrawn = Exit::Rerun(Rerun::Withdrawn);
    let rows: [(&str, Change, Exit, Cause); 6] = [
        (
            "the leading shard is taken over",
            |store, _, _, _| {
                rewrite(store, Key::Shard(leader()), |record: ShardRecord| {
                    ShardRecord {
                        owner: c_host(),
                        attempts: record.attempts + 1,
                        ..record
                    }
                });
            },
            Exit::Deposed,
            Cause::Flipped,
        ),
        (
            "the leading shard's owner started again",
            |store, _, _, _| {
                rewrite(store, Key::Shard(leader()), |record: ShardRecord| {
                    ShardRecord {
                        attempts: record.attempts + 1,
                        ..record
                    }
                });
            },
            Exit::Deposed,
            Cause::Flipped,
        ),
        (
            "the range has a later tenure",
            |store, _, _, _| {
                rewrite(store, Key::Shard(shard()), |record: ShardRecord| {
                    ShardRecord {
                        attempts: record.attempts + 1,
                        ..record
                    }
                });
            },
            Exit::Deposed,
            Cause::Flipped,
        ),
        (
            "the volume's record names a third shard",
            |store, _, _, _| rewrite_volume(store, |held| held.shard = Shard::new(99)),
            withdrawn.clone(),
            Cause::RestartCheck,
        ),
        (
            "a foreign attachment is listed",
            |_, _, listing, _| {
                let mut listed = clean_listing();
                listed.push("i-0eeeeeeeeeeeeeee0".to_owned());
                listing.set(Ok(listed));
            },
            withdrawn.clone(),
            Cause::Attachment,
        ),
        (
            "an unrecorded pair registers",
            |_, registry, _, _| {
                registry.borrow_mut().entries.push(registrant(
                    crate::storage::gate_fixture::foreign(),
                    7,
                    false,
                ));
            },
            withdrawn,
            Cause::Report(ReportTrigger::new(NotSole::ForeignRegistrant).unwrap()),
        ),
    ];
    for (name, change, exit, cause) in rows {
        let ran = staged_follower(|stage| ran(stage, 8, change));
        assert_eq!(ran.exit, exit, "{name}");
        assert_eq!(
            (ran.report.state, ran.report.withdrawal, ran.report.flip),
            (State::Withdrawn, Some(cause), None),
            "{name}"
        );
        assert!(
            ran.requests.iter().all(|(write, _)| !write),
            "{name}: {:?}",
            ran.requests
        );
    }
}

/// A leading shard's record that returns no value is no observation: the follower serves on, each poll counts as
/// unobserved, and the pairs of the volume's record beside it are not taken. A standby that registers meanwhile
/// stands deferred until a view holds both records.
#[test]
fn a_follower_without_its_leading_shard_s_record_observes_nothing_and_serves_on() {
    let change = |store: &Shared, registry: &Control, _: &Listing, dark: &Cell<Option<Key>>| {
        rewrite_volume(store, |held| {
            *held = stating(VolumeRecord {
                layout: layout(),
                shard: Some(leader()),
                ..with_c_and_b()
            });
        });
        registry
            .borrow_mut()
            .entries
            .push(registrant(b_pair(), 3, false));
        dark.set(Some(Key::Shard(leader())));
    };
    let ran = staged_follower(|stage| ran(stage, 8, change));
    assert_eq!(ran.exit, Exit::Stopped);
    assert_eq!(
        (ran.report.state, ran.report.withdrawal),
        (State::Serving, None)
    );
    assert!(ran.unobserved >= 6, "{}", ran.unobserved);
    assert!(
        ran.report.pending,
        "B's pair waits for a view with both records"
    );
}

/// The leading shard's owner alone reclaims. Over a volume record that ended C's attach beside C's registration, one
/// owner of a whole volume preempts C's key and then drops its pair, the owner of range 0 does the same, and a
/// follower does neither.
#[test]
fn a_follower_preempts_no_ended_key_and_drops_no_pair() {
    let end_c = |store: &Shared| {
        rewrite_volume(store, |held| {
            let seq = held.live(c_host()).expect("C's live attach");
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            let entry = entry.expect("C's entry");
            (entry.kind, entry.instance) = (EventKind::Ended, Some(instance_of(c_host())));
        });
    };
    let unnamed = |store: &Shared| {
        rewrite(store, Key::Shard(shard()), |record: ShardRecord| {
            ShardRecord {
                standby: None,
                ..record
            }
        });
        end_c(store);
    };
    let dropped = (true, Key::Volume(volume_id()));
    let owners = [
        staged(|stage| ran(stage, 12, |store, _, _, _| unnamed(store))),
        staged_leader(|stage| ran(stage, 12, |store, _, _, _| unnamed(store))),
    ];
    for (at, owner) in owners.iter().enumerate() {
        assert_eq!(
            (&owner.exit, owner.ended_preempts),
            (&Exit::Stopped, 1),
            "{at}"
        );
        assert!(
            owner.requests.contains(&dropped),
            "{at}: {:?}",
            owner.requests
        );
    }

    let follower = staged_follower(|stage| ran(stage, 12, |store, _, _, _| end_c(store)));
    assert_eq!(
        (&follower.exit, follower.ended_preempts),
        (&Exit::Stopped, 0)
    );
    assert_eq!(follower.report.state, State::Serving);
    assert!(
        !follower.requests.contains(&dropped),
        "{:?}",
        follower.requests
    );
    assert_eq!(follower.report.flip, None);
}

/// A range whose roots another build wrote: one owner of a whole volume parks on it with a flip request, and a
/// follower holds at its own tenure with none.
#[test]
fn a_follower_over_a_foreign_format_holds_and_requests_no_flip() {
    let sealed = {
        let _facts = crate::storage::volume_fixture::OneBlock::hold(BlockWrite::Sealed);
        warm_volume()
    };
    let store = sealed.0.clone();
    let (exit, outcome) = staged_follower_over(sealed, |staged| match staged {
        Ok(_) => panic!("the bring-up reads a foreign root"),
        Err(short) => short,
    });
    let foreign = matches!(
        outcome,
        Some(crate::storage::MetadataOutcome::ForeignFormat { .. })
    );
    assert!(foreign, "{outcome:?}");
    let recovery = crate::failover::retire::Target::of(&shard_now(&store));
    assert_eq!(exit, Exit::Held { recovery });
}

/// The range's own record that returns no value is no observation either: the volume's record beside it names the
/// leading shard, and the follower reads that name as no other shard's.
#[test]
fn a_follower_without_its_own_record_observes_nothing_and_serves_on() {
    let ran = staged_follower(|stage| {
        ran(stage, 8, |_, _, _, dark| {
            dark.set(Some(Key::Shard(shard())))
        })
    });
    assert_eq!(ran.exit, Exit::Stopped);
    assert_eq!(
        (ran.report.state, ran.report.withdrawal),
        (State::Serving, None)
    );
    assert!(ran.unobserved >= 6, "{}", ran.unobserved);
}

/// The owner of range 0 asks for the flip of the split volume, as one owner of a whole volume does.
#[test]
fn the_owner_of_range_0_requests_the_flip_that_a_follower_leaves_to_it() {
    let ran = staged_leader(|stage| {
        ran(stage, 8, |_, _, listing, _| {
            let mut listed = clean_listing();
            listed.push("i-0eeeeeeeeeeeeeee0".to_owned());
            listing.set(Ok(listed));
        })
    });
    let flip = ran.report.flip.expect("the retirement requests a flip");
    assert_eq!(ran.exit, Exit::Retire(flip));
    assert_eq!(ran.report.withdrawal, Some(Cause::Attachment));
}
