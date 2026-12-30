use super::tests::fall_back;
use super::tests::{
    Planted, capped_volume, commits, limit_volume, other_encoding_block, other_encoding_volume,
    overlong_volume, owner,
};
use super::{Decided, Fallback, Held, Plant, Verdict, verdict};
use crate::failover::fresh::tests::registrant;
use crate::failover::records::{Ancestry, CoveragePage, NamedCheckpoint, ShardRecord};
use crate::failover::restart::tests::{own, shard_now};
use crate::failover::retire::Target;
use crate::failover::serving::{Cause, Event, State};
use crate::failover::takeover::tests::{c_pair, rewrite};
use crate::host::recover_tests::{Identity, own_holds, restarted_as, tenure};
use crate::host::serve::tests::{
    Wire, attachment, endpoint, host_over, inline, release, restarted, turns, warm_volume,
    warm_volume_with,
};
use crate::host::serve::{BringUp, Custody, bring_up};
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::owner_tests::Mux;
use crate::storage::device::sim::{Fault, Media, SimControl, Stage};
use crate::storage::gate_fixture::{Control, Reserving, Ticking, ZeroClock, arena_with, foreign};
use crate::storage::page_coverage::{Coverage, Interval, page_of};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Key, Read, Refusal, StoreError};
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{acknowledged_invalidation, object_key, row_unit, storage};
use crate::storage::{
    CacheVersion, DeviceStatus, EngineBudget, LoadCause, LoadRefusal, MetadataOutcome,
    PhysicalClock, Readiness, Storage, WarmSource,
};

type Brought<'s, 'a, 'm> = BringUp<'s, 'a, 'm, TestPlatform, Reserving, Mux<'a>>;

/// Each `Host` runs one restart sequence and one `bring_up` over `storage`: the restart fixtures' first host, or the
/// host of [`Host::restarting_as`].
pub(crate) struct Host<'w> {
    store: &'w Shared,
    registry: &'w Control,
    media: &'w Media,
    storage: &'w Storage<TestPlatform>,
    identity: Option<Identity>,
    failing: Option<u32>,
    physical: Box<dyn PhysicalClock>,
    change: fn(&Control),
    owner: Option<crate::net::OwnerConfig>,
}

impl<'w> Host<'w> {
    pub(crate) fn over(
        (store, registry, media): (&'w Shared, &'w Control, &'w Media),
        storage: &'w Storage<TestPlatform>,
    ) -> Self {
        Self {
            store,
            registry,
            media,
            storage,
            identity: None,
            failing: None,
            physical: ScriptedClock::trusted(),
            change: |_| {},
            owner: None,
        }
    }

    /// The restart runs as the host of `identity`, with its pair and its local record, in place of the first host:
    /// the named standby's restart over a record a transfer left naming it owner.
    pub(crate) fn restarting_as(self, identity: Identity) -> Self {
        Self {
            identity: Some(identity),
            ..self
        }
    }

    fn failing(self, unit: u32) -> Self {
        Self {
            failing: Some(unit),
            ..self
        }
    }

    fn clocked(self, physical: Box<dyn PhysicalClock>) -> Self {
        Self { physical, ..self }
    }

    fn changing(self, change: fn(&Control)) -> Self {
        Self { change, ..self }
    }

    /// `putless` sets the host owner's PUT cap to zero.
    fn putless(self) -> Self {
        Self {
            owner: Some(crate::net::put_tests::PUTLESS),
            ..self
        }
    }

    pub(crate) fn run<R>(
        self,
        then: impl FnOnce(
            &mut Brought<'_, '_, '_>,
            &Read<ShardRecord>,
            &SimControl,
            Option<NamedCheckpoint>,
        ) -> R,
    ) -> R {
        let (arena, clock) = (arena_with(16, 9), Ticking::default());
        let world = (self.store, self.registry, self.media);
        let (tenure, control) = match self.identity {
            None => restarted(world, &arena, &clock),
            Some(identity) => {
                let (disk, control) = host_over(self.registry, self.media, identity.pair);
                let device = (disk, &arena, &clock as &dyn crate::storage::ServingClock);
                let recovery = restarted_as(identity, self.store, device, Box::new(ZeroClock));
                (tenure(recovery), control)
            }
        };
        let named = tenure.named().cloned().expect("the restart's read");
        let given = tenure.warm().map(WarmSource::named);
        (self.change)(self.registry);
        let wire = Wire::new();
        let receive = wire.pool();
        let mut budget = EngineBudget::new(1 << 26);
        let mut ticks = turns(&control);
        let failing = self.failing;
        let now_us = || {
            let ready = control.ready(Stage::Execute);
            let candidates = control.candidates(Stage::Execute);
            for (token, candidate) in ready.into_iter().zip(candidates) {
                let [.., high, mid, low] = candidate.0;
                let start = u32::from_be_bytes([0, high, mid, low]);
                if candidate.0[10] == 0 && Some(start) == failing {
                    let status = DeviceStatus::Nvme(0x02 << 1);
                    let _ = control.try_fault(token, Fault::Status(status));
                }
            }
            ticks()
        };
        let mut serving = endpoint(&wire, &receive);
        if let Some(owner) = self.owner {
            serving.config = owner;
        }
        let mut brought = inline(|| {
            bring_up(
                (&HostGate::qualified(), &Source::INITIAL),
                tenure,
                crate::host::Attachment {
                    clock: self.physical,
                    ..attachment(self.storage)
                },
                serving,
                &mut budget,
                None,
                now_us,
                crate::host::serve::tests::unread(&crate::host::link::Link::default()),
            )
        });
        let result = then(&mut brought, &named, &control, given);
        let custody = match brought {
            Ok(owner) => Custody::Owner(Box::new(owner)),
            Err(unbrought) => unbrought.custody,
        };
        drop(release(custody, &control));
        result
    }

    /// One restart of this host over `store` and `media` with its pair holding the shared reservation, its bring-up
    /// over `storage`, and the fallback under a qualified gate over the bring-up's result. Returns the session of the
    /// restarted host's tenure, which is the fence its restart wrote on each coverage page of `store` ahead of the
    /// bring-up, which installs that fencing in its owner, how the load ended, the cause its report names and how
    /// the fallback ended. `storage` is fresh: no volume was attached over it.
    ///
    /// The reservation is `own_holds`: the restart fixture's pair holds it and C's recorded pair is registered. So
    /// `store` is a restart fixture's whose volume record records C's pair, as
    /// `crate::failover::takeover::tests::with_c` builds it. The requirement on `media` is the driver's and not the
    /// reservation's: the host attaches the volume fixture's simulated device over `media` (`host_over`), so `media`
    /// holds at least that device's capacity in bytes.
    ///
    /// # Panics
    ///
    /// When the restart acquires no tenure, as it does over a `store` whose volume record does not record C's exact
    /// pair: the restart refuses C's registration unless the record holds that pair. When the bring-up reaches
    /// `Live`, since a fallback runs only over a bring-up that ended short of it, or ends with no owner in custody,
    /// as it does over a storage that a volume was attached over before.
    pub(crate) fn fallen(
        (store, media): (&Shared, &Media),
        storage: &Storage<TestPlatform>,
        clock: Box<dyn PhysicalClock>,
    ) -> (u64, MetadataOutcome, Option<LoadCause>, Fallback) {
        let registry = own_holds();
        let host = Host::over((store, &registry, media), storage).clocked(clock);
        host.putless().run(|brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("the load reached Live");
            };
            let owner = owner(unbrought);
            let fence = owner.tenure().get();
            let ended = owner.volume_metadata_outcome();
            let cause = owner.recovery_report().warm.cause;
            let fallen = fall_back(
                &HostGate::qualified(),
                unbrought,
                &mut client(store),
                given,
                &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT },
            );
            (fence, ended, cause, fallen)
        })
    }

    pub(crate) fn cold<R>(
        (store, media): (&Shared, &Media),
        storage: &Storage<TestPlatform>,
        clock: Box<dyn PhysicalClock>,
        covered: &[[u8; 32]],
        served: impl FnOnce() -> R,
    ) -> (bool, Readiness, u64, Vec<bool>, R) {
        let registry = own_holds();
        let host = Host::over((store, &registry, media), storage).clocked(clock);
        host.putless().run(|brought, _, _, given| {
            let Ok(owner) = brought else {
                panic!("the start ended short of an owner");
            };
            let (readiness, installed) =
                (owner.readiness(), owner.recovery_report().warm.installed);
            let fencing = owner.coverage_mut().expect("the installed fencing");
            let version = CacheVersion(0);
            let admits = covered.iter().map(|key| fencing.admits(key, version));
            (
                given.is_some(),
                readiness,
                installed,
                admits.collect(),
                served(),
            )
        })
    }
}

fn shard_key() -> Key {
    Key::Shard(crate::storage::store_tests::shard())
}

fn requests(store: &Shared) -> u64 {
    store.0.borrow().requests(&shard_key())
}

fn bumped(before: ShardRecord) -> ShardRecord {
    ShardRecord {
        attempts: before.attempts + 1,
        ..before
    }
}

fn cleared(before: ShardRecord, attempts: u32) -> ShardRecord {
    ShardRecord {
        attempts: before.attempts + attempts,
        checkpoint: None,
        cut: 0,
        ancestry: Ancestry::default(),
        ..before
    }
}

#[test]
fn a_failed_slot_unit_read_beside_a_suffix_past_its_region_holds_on_the_unread_unit() {
    let gate = HostGate::qualified();
    for failed in [true, false] {
        let (store, media) = overlong_volume();
        let registry = own_holds();
        let before = shard_now(&store);
        let named = before.checkpoint.expect("the record names a checkpoint");
        let volume = storage(1);
        let host = Host::over((&store, &registry, &media), &volume);
        let host = match failed {
            true => host.failing(row_unit(named, 0)),
            false => host,
        };
        let (unread, fallen) = host.run(|brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("the overlong suffix loaded");
            };
            let owner = owner(unbrought);
            let warm = owner.recovery_report().warm;
            assert_eq!((warm.suffix_overlong, warm.suffix_missed), (1, 0));
            let reason = owner.open_reason().to_string();
            let account = match failed {
                true => {
                    " unread_units=1 first_unread_unit=1 unread_blocks=0 first_unread_lsn=- \
                     disputed_units=0 disputed_blocks=0"
                }
                false => "",
            };
            assert_eq!(
                reason.split(" second_reads=").next(),
                Some(&format!("LoadRefusal::Unreadable cause=Saved{account}")[..])
            );
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(requests(&store) - at, u64::from(!failed));
            (warm.unread_units, fallen)
        });
        if failed {
            assert_eq!(unread, 1, "the failed read is one slot unit wide");
            assert_eq!(fallen, Fallback::Held(Held::Unread));
            assert_eq!(shard_now(&store), bumped(before));
            continue;
        }
        assert_eq!(unread, 0);
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
        assert_eq!(shard_now(&store), cleared(before, 1));
    }
}

#[test]
fn an_authority_that_closed_or_withdrew_behind_a_droppable_refusal_holds() {
    let gate = HostGate::qualified();
    for end in [State::Closed, State::Withdrawn, State::Recovering] {
        let (store, media, _) = warm_volume_with(true);
        let registry = own_holds();
        let before = shard_now(&store);
        let volume = storage(1);
        let host = Host::over((&store, &registry, &media), &volume);
        let fallen = host.run(|brought, read, _, given| {
            let Err(unbrought) = brought else {
                panic!("the damaged load reached Live");
            };
            let hold = Exit::Held {
                recovery: Target::of(read.value()),
            };
            let Custody::Owner(owner) = &mut unbrought.custody else {
                panic!("the bring-up returns its owner");
            };
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::StaleWrite cause=Saved"
            );
            assert_eq!(owner.authority_state(), State::Recovering);
            match end {
                State::Closed => {
                    let _ = owner.authority_event(Event::Close, 500_000);
                }
                State::Withdrawn => {
                    let withdraw = Event::Withdraw(Cause::RecordedHolder);
                    let _ = owner.authority_event(withdraw, 500_000);
                    assert_eq!(owner.authority_report().flip, None);
                }
                _ => {}
            }
            assert_eq!(owner.authority_state(), end);
            let warm = owner.recovery_report().warm;
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
            assert_eq!(warm.cause, Some(LoadCause::Saved));
            assert!(warm.cold_root);
            assert_eq!(unbrought.exit, hold);
            // The decision over this load's account reads the authority's state at the decision.
            let expected = match end {
                State::Recovering => Verdict::Drop,
                _ => Verdict::Hold(Held::Authority),
            };
            let over_account = verdict(unbrought).map(|decided| decided.verdict());
            assert_eq!(over_account, Some(expected), "{end:?}");
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            let issued = u64::from(end == State::Recovering);
            assert_eq!(requests(&store) - at, issued, "{end:?}");
            assert_eq!(unbrought.exit, hold, "{end:?}");
            fallen
        });
        if end == State::Recovering {
            assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
            assert_eq!(shard_now(&store), cleared(before, 1));
            continue;
        }
        assert_eq!(fallen, Fallback::Held(Held::Authority), "{end:?}");
        assert_eq!(shard_now(&store), bumped(before), "{end:?}");
    }
}

#[test]
fn a_fencing_that_a_later_fence_withdrew_holds_on_coverage_under_a_standing_authority() {
    use crate::storage::page_coverage::Withdraw;
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume);
    let fallen = host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let hold = Exit::Held {
            recovery: Target::of(read.value()),
        };
        let Custody::Owner(owner) = &mut unbrought.custody else {
            panic!("the bring-up returns its owner");
        };
        assert!(owner.covered(), "the bring-up installed complete fencing");
        let key = object_key(3);
        let record = *read.value();
        let page = page_of(&key, record.pages);
        let at = Key::Page(record.shard, page);
        let fence = owner.tenure().get() + 2;
        let mut later = client(&store);
        let current = later.read::<CoveragePage>(at).expect("the page");
        let fenced = CoveragePage {
            fence,
            ..current.value().clone()
        };
        later.replace(&current, fenced).expect("a later fence");
        let interval = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
        let fencing = owner.coverage_mut().expect("the installed fencing");
        let mut own = client(&store);
        let withdrawn = (0..4).find_map(|_| fencing.cover_page(&mut own, &[(key, interval)]).err());
        assert_eq!(withdrawn, Some(Withdraw::NewerFence { page, fence }));
        assert!(!owner.covered(), "a withdrawn fencing holds no coverage");
        assert_eq!(owner.authority_state(), State::Recovering);
        let warm = owner.recovery_report().warm;
        assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
        assert_eq!(warm.cause, Some(LoadCause::Saved));
        assert!(warm.cold_root);
        assert_eq!(unbrought.exit, hold);
        // The decision over this load's account reads the owner's coverage at the decision.
        let over_account = verdict(unbrought).map(|decided| decided.verdict());
        assert_eq!(over_account, Some(Verdict::Hold(Held::Coverage)));
        let at = requests(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(requests(&store), at, "a hold issues no shard request");
        assert_eq!(unbrought.exit, hold);
        fallen
    });
    assert_eq!(fallen, Fallback::Held(Held::Coverage));
    assert_eq!(shard_now(&store), bumped(before));
}

#[test]
fn a_bring_up_that_ended_elsewhere_than_the_hold_at_its_tenure_drops_nothing() {
    use crate::failover::report::Withdrawal;
    use crate::net::ownership::ActivatedEpoch;
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume).changing(|registry| {
        registry.borrow_mut().entries =
            vec![registrant(own(), 1, false), registrant(foreign(), 2, true)];
    });
    host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the bring-up reached Live under another holder");
        };
        let target = Target::of(read.value());
        assert_eq!(unbrought.exit, Exit::Retire(target));
        assert!(matches!(unbrought.custody, Custody::Owner(_)));
        // The parked status of the bring-up's request, read here ahead of the custody's release: it names the
        // request's target, and its entry holds the acquired tenure's `(g, 2E)` and what the owner read of its
        // authority behind the Report that withdrew it, the state `withdrawn`, the flip request and that
        // withdrawal's cause.
        let requested = unbrought.requested.expect("the request's parked status");
        let entry = requested.entry.expect("the request's entry");
        let epoch = ActivatedEpoch::new(2 * target.attempts).expect("the tenure's epoch");
        assert_eq!(
            (requested.target, entry.tenure),
            (Some(target), Some((target.generation, epoch)))
        );
        assert_eq!(
            (entry.serving, entry.flip, entry.withdrawal),
            (Some(State::Withdrawn), true, Some(Withdrawal::Report))
        );
        let at = requests(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!((fallen, requests(&store)), (Fallback::Kept, at));
    });
    assert_eq!(shard_now(&store), bumped(before));

    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume);
    host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let target = Target::of(read.value());
        let hold = Exit::Held { recovery: target };
        assert_eq!(unbrought.exit, hold);
        let decided = unbrought.decided().expect("the bring-up's verdict");
        let later = Target {
            attempts: target.attempts + 1,
            ..target
        };
        let exits = [
            Exit::Stopped,
            Exit::Rerun(Rerun::Unwound),
            Exit::Rerun(Rerun::Metadata),
            Exit::Held { recovery: later },
            Exit::Deposed,
            Exit::Retire(target),
            Exit::Fault(String::new()),
        ];
        for exit in exits {
            unbrought.exit = exit.clone();
            unbrought.name(read.clone());
            unbrought.decide(decided.clone());
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!((fallen, requests(&store)), (Fallback::Kept, at), "{exit:?}");
            assert_eq!(unbrought.exit, exit);
            let held = unbrought
                .unpublished
                .as_ref()
                .and_then(|status| status.entry);
            assert!(
                held.is_some_and(|entry| entry.held_load()),
                "{exit:?}: the held status comes back before any request"
            );
        }
        assert_eq!(shard_now(&store), bumped(before));
        unbrought.exit = hold;
        unbrought.name(read.clone());
        unbrought.decide(decided);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    });
    assert_eq!(shard_now(&store), cleared(before, 1));
}

#[test]
fn a_bring_up_that_returned_no_owner_drops_nothing() {
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let issued = volume.issue_cache().expect("the storage's one facade");
    let host = Host::over((&store, &registry, &media), &volume);
    host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the bring-up reached Live over an issued facade");
        };
        assert!(matches!(unbrought.exit, Exit::Fault(_)));
        assert!(matches!(unbrought.custody, Custody::Driver { .. }));
        let hold = Exit::Held {
            recovery: Target::of(read.value()),
        };
        for exit in [unbrought.exit.clone(), hold] {
            unbrought.exit = exit.clone();
            unbrought.name(read.clone());
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!((fallen, requests(&store)), (Fallback::Kept, at), "{exit:?}");
        }
    });
    drop(issued);
    assert_eq!(shard_now(&store), bumped(before));
}

#[test]
fn a_result_whose_owner_moved_out_under_a_verdict_of_drop_releases_its_retained_status() {
    use crate::failover::report::Phase;
    use crate::host::link::Status;
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let issued = volume.issue_cache().expect("the storage's one facade");
    let host = Host::over((&store, &registry, &media), &volume);
    host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the bring-up reached Live over an issued facade");
        };
        assert!(matches!(unbrought.custody, Custody::Driver { .. }));
        let record = read.value();
        unbrought.exit = Exit::Held {
            recovery: Target::of(record),
        };
        unbrought.decide(Decided {
            verdict: Verdict::Drop,
            read: read.clone(),
        });
        let run = crate::host::link::tests::run(4);
        let retained = Status::idle(record.shard, record.active, run, Phase::Held);
        unbrought.withhold(retained);
        let at = requests(&store);
        let recovery = &mut { crate::failover::report::RecoveryStatus::NO_ATTEMPT };
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, recovery);
        assert_eq!((fallen, requests(&store)), (Fallback::Kept, at));
        assert_eq!(
            unbrought.unpublished.take().map(|status| *status),
            Some(retained),
            "no clear was issued, so the retained status awaits its hand-over"
        );
        assert_eq!(
            unbrought.verdict(),
            None,
            "the one attempt took the verdict"
        );
        let again = fall_back(&gate, unbrought, &mut client(&store), given, recovery);
        assert_eq!((again, requests(&store)), (Fallback::Kept, at));
        assert_eq!(unbrought.unpublished, None, "a second call settles nothing");
    });
    drop(issued);
    assert_eq!(shard_now(&store), bumped(before));
}

#[test]
fn a_read_of_another_tenure_volume_or_of_no_checkpoint_drops_nothing() {
    use crate::failover::records::VolumeId;
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let earlier = client(&store)
        .read::<ShardRecord>(shard_key())
        .expect("the record ahead of the bump");
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume);
    host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let own = *read.value();
        assert_eq!(*earlier.value(), before);
        assert_eq!(own, bumped(before));
        let elsewhere = |edit: fn(ShardRecord) -> ShardRecord| {
            let (other, _) = warm_volume();
            rewrite(&other, |_| edit(own));
            client(&other)
                .read::<ShardRecord>(shard_key())
                .expect("the edited record")
        };
        let unnamed = elsewhere(|record| cleared(record, 0));
        let moved = elsewhere(|record| ShardRecord {
            active: VolumeId::new("vol-0c").unwrap(),
            ..record
        });
        assert_ne!(moved.value().active, own.active);
        let reads = [
            ("an earlier tenure", earlier.clone()),
            ("no checkpoint", unnamed),
            ("another active volume", moved),
        ];
        for (row, foreign) in reads {
            unbrought.name(foreign.clone());
            assert_eq!(verdict(unbrought), None, "{row}: no verdict over the read");
            // A stored drop bound to the foreign read reaches the fallback's own check of the read's tenure.
            unbrought.decide(Decided {
                verdict: Verdict::Drop,
                read: foreign,
            });
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!((fallen, requests(&store)), (Fallback::Kept, at), "{row}");
            assert_eq!(shard_now(&store), own, "{row}");
        }
        unbrought.name(read.clone());
        let decided = verdict(unbrought).expect("a verdict over the tenure's own read");
        assert_eq!(decided.verdict(), Verdict::Drop);
        unbrought.decide(decided);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    });
    assert_eq!(shard_now(&store), cleared(before, 1));
}

#[test]
fn a_failed_read_of_a_suffix_block_alone_records_no_cause_and_holds_on_the_cause() {
    let gate = HostGate::qualified();
    let ((store, media), block) = other_encoding_block();
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume).failing(block);
    let fallen = host.run(|brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live");
        };
        let owner = owner(unbrought);
        let lsn = block - crate::storage::warm_sim::block_unit(0);
        assert_eq!(
            owner.open_reason().to_string(),
            format!(
                "LoadRefusal::Unreadable unread_units=0 first_unread_unit=- unread_blocks=1 \
                 first_unread_lsn={lsn} disputed_units=0 disputed_blocks=0 second_reads=0 first_unit_read=- \
                 first_lsn_read=Nvme(4)"
            ),
            "the one block of the suffix fails its read, which the load issues once"
        );
        let warm = owner.recovery_report().warm;
        assert_eq!(warm.cause, None);
        let counts = (warm.unread_units, warm.suffix_missed, warm.suffix_overlong);
        assert_eq!(counts, (0, 1, 0));
        let at = requests(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(requests(&store), at, "a hold issues no shard request");
        fallen
    });
    assert_eq!(fallen, Fallback::Held(Held::Cause));
    assert_eq!(shard_now(&store), bumped(before));
}

/// A decision planted to drop passes a load that holds. Over a load refused under an untrusted clock it
/// reaches the arm that clears, which holds on the record: the cause `Clock` is one the record of a cleared
/// checkpoint holds no code for. Over an unread unit it clears.
#[test]
fn negative_control_a_planted_decision_passes_a_load_that_holds_to_the_arm_that_clears() {
    let gate = HostGate::qualified();
    for plant in [None, Some(Plant::ReadsVariant)] {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let volume = storage(1);
        let _planted = plant.map(Planted::new);
        let host = Host::over((&store, &registry, &media), &volume);
        let fallen = host
            .clocked(ScriptedClock::untrusted())
            .run(|brought, _, _, given| {
                let Err(unbrought) = brought else {
                    panic!("the load reached Live under an untrusted clock");
                };
                let owner = owner(unbrought);
                assert_eq!(
                    owner.open_reason().to_string(),
                    "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot"
                );
                fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                })
            });
        match plant {
            None => assert_eq!(fallen, Fallback::Held(Held::Cause)),
            Some(_) => assert_eq!(fallen, Fallback::Held(Held::Record)),
        }
    }
    for plant in [None, Some(Plant::IgnoresUnread)] {
        let (store, media) = overlong_volume();
        let registry = own_holds();
        let named = shard_now(&store).checkpoint.expect("a named checkpoint");
        let volume = storage(1);
        let _planted = plant.map(Planted::new);
        let host = Host::over((&store, &registry, &media), &volume);
        let fallen = host
            .failing(row_unit(named, 0))
            .run(|brought, _, _, given| {
                let Err(unbrought) = brought else {
                    panic!("the overlong suffix loaded");
                };
                let owner = owner(unbrought);
                assert_eq!(owner.recovery_report().warm.unread_units, 1);
                fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                })
            });
        match plant {
            None => assert_eq!(fallen, Fallback::Held(Held::Unread)),
            Some(_) => assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}"),
        }
    }
}

type Make = fn() -> Storage<TestPlatform>;

/// No clear goes out without a record. A verdict of drop, stored over a load refused under an untrusted
/// clock whose own account holds for the cause, reaches the arm that clears beside the cause `Clock`, which
/// the record of a cleared checkpoint holds no code for: the fallback calls no writer, issues no request to
/// the store, on the shard record or on another key, notes nothing in the recovery status and ends held on
/// the record, and the shard record keeps its checkpoint behind the restart's bump. A fallback that decided
/// again would hold on the cause.
#[test]
fn a_drop_whose_cause_the_record_cannot_hold_sends_no_clear_and_ends_held_on_the_record() {
    let gate = HostGate::qualified();
    let (store, media) = warm_volume();
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume);
    let mut calls = 0;
    let mut recovery = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
    let fallen = host
        .clocked(ScriptedClock::untrusted())
        .run(|brought, _, _, given| {
            let Err(unbrought) = brought else {
                panic!("the load reached Live under an untrusted clock");
            };
            let warm = owner(unbrought).recovery_report().warm;
            assert_eq!(warm.cause, Some(LoadCause::Clock));
            let decided = unbrought.decided().expect("the bring-up's verdict");
            assert_eq!(
                decided.verdict(),
                Verdict::Hold(Held::Cause),
                "the load's own account"
            );
            unbrought.decide(Decided {
                verdict: Verdict::Drop,
                ..decided
            });
            let mut keep = |_: &crate::bind::DropRecord| {
                calls += 1;
                Ok(())
            };
            let mut client = client(&store);
            // The requests the store has taken on the shard record and on every key.
            let asked = || (requests(&store), store.0.borrow().asked());
            let at = asked();
            let clearing = (&mut recovery, &mut keep as super::KeepDrop<'_>);
            let fallen = super::fall_back(&gate, unbrought, &mut client, given, clearing);
            assert_eq!(asked(), at, "no clear is sent: no request to the store");
            fallen
        });
    assert_eq!(fallen, Fallback::Held(Held::Record));
    assert_eq!(calls, 0, "no record is made, so no writer is called");
    assert_eq!(recovery.fallen_back(), None);
    assert_eq!(shard_now(&store), bumped(before));
}

#[test]
fn a_load_refused_by_this_storages_own_limits_records_no_cause_and_holds() {
    use crate::storage::warm_sim::{insertion_steps_left, storage_of};
    let gate = HostGate::qualified();
    let rows: [(LoadRefusal, Make); 3] = [
        (LoadRefusal::Limits, || storage_of(64, [1, 0])),
        (LoadRefusal::Limits, || storage_of(64, [0, 1])),
        (LoadRefusal::Slot, || {
            let storage = storage(1);
            insertion_steps_left(&storage, 1);
            storage
        }),
    ];
    for (at, (refusal, make)) in rows.into_iter().enumerate() {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let before = shard_now(&store);
        let volume = make();
        let host = Host::over((&store, &registry, &media), &volume);
        let fallen = host.run(|brought, read, _, given| {
            let Err(unbrought) = brought else {
                panic!("row {at}: the load reached Live");
            };
            let hold = Exit::Held {
                recovery: Target::of(read.value()),
            };
            let (exit, owner) = (&unbrought.exit, owner(unbrought));
            assert_eq!(*exit, hold, "row {at}");
            let outcome = MetadataOutcome::Unloadable(refusal);
            assert_eq!(owner.volume_metadata_outcome(), outcome, "row {at}");
            let warm = owner.recovery_report().warm;
            assert_eq!(warm.cause, None, "row {at}");
            let bare = format!("LoadRefusal::{refusal:?}");
            assert_eq!(owner.open_reason().to_string(), bare, "row {at}");
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
            assert!(warm.cold_root && owner.covered(), "row {at}");
            assert_eq!(owner.authority_state(), State::Recovering, "row {at}");
            let requested = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(requests(&store), requested, "row {at}");
            fallen
        });
        assert_eq!(fallen, Fallback::Held(Held::Cause), "row {at}");
        assert_eq!(shard_now(&store), bumped(before), "row {at}");
    }
    let controls: [Make; 2] = [
        || storage_of(64, [4, 0]),
        || {
            let storage = storage(1);
            insertion_steps_left(&storage, 4);
            storage
        },
    ];
    for (at, make) in controls.into_iter().enumerate() {
        let (store, media) = warm_volume();
        let registry = own_holds();
        let volume = make();
        Host::over((&store, &registry, &media), &volume).run(|brought, _, _, _| {
            let Ok(owner) = brought else {
                panic!("control {at}: a load at its limit ended short of Live");
            };
            assert_eq!(owner.recovery_report().warm.installed, 4, "control {at}");
        });
    }
}

type Volume = fn() -> (Shared, Media);

#[test]
fn under_an_untrusted_recovery_clock_a_limit_the_stage_selects_keeps_its_cause_and_drops() {
    let gate = HostGate::qualified();
    let limit = Some(LoadCause::Limit);
    let rows: [(Volume, &str, Option<LoadCause>, &str); 3] = [
        (
            limit_volume,
            "LoadRefusal::StaleWrite cause=Limit",
            limit,
            "LoadRefusal::StaleWrite cause=Limit",
        ),
        (
            other_encoding_volume,
            "LoadRefusal::OtherEncoding cause=Limit",
            limit,
            "LoadRefusal::OtherEncoding cause=Limit",
        ),
        (
            capped_volume,
            "LoadRefusal::Unrestorable cause=Limit",
            Some(LoadCause::Clock),
            "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot",
        ),
    ];
    for (make, trusted, cause, untrusted) in rows {
        for trust in [true, false] {
            let clock = || match trust {
                true => ScriptedClock::trusted(),
                false => ScriptedClock::untrusted(),
            };
            let (cause, reason) = match trust {
                true => (limit, trusted),
                false => (cause, untrusted),
            };
            let row = format!("{reason}, a trusted clock {trust}");
            let (store, media) = make();
            let registry = own_holds();
            let before = shard_now(&store);
            let world = (&store, &registry, &media);
            let volume = storage(1);
            let fallen = Host::over(world, &volume)
                .clocked(clock())
                .run(|brought, _, _, given| {
                    let Err(unbrought) = brought else {
                        panic!("{row}: the load reached Live");
                    };
                    let owner = owner(unbrought);
                    assert_eq!(owner.open_reason().to_string(), reason, "{row}");
                    let warm = owner.recovery_report().warm;
                    assert_eq!(warm.cause, cause, "{row}");
                    let counts = (warm.unread_units, warm.suffix_missed, warm.suffix_overlong);
                    assert_eq!(counts, (0, 0, 0), "{row}");
                    let at = commits(&store);
                    let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                        crate::failover::report::RecoveryStatus::NO_ATTEMPT
                    });
                    let dropped = usize::from(cause == limit);
                    assert_eq!(commits(&store) - at, dropped, "{row}");
                    fallen
                });
            if cause != limit {
                assert_eq!(fallen, Fallback::Held(Held::Cause), "{row}");
                assert_eq!(shard_now(&store), bumped(before), "{row}");
                continue;
            }
            assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
            let volume = storage(1);
            Host::over(world, &volume)
                .clocked(clock())
                .run(|brought, _, _, _| {
                    let Ok(owner) = brought else {
                        panic!("{row}: the cold incarnation ended short of Live");
                    };
                    assert_eq!(owner.readiness(), Readiness::Live, "{row}");
                    assert_eq!(owner.recovery_report().warm.installed, 0, "{row}");
                });
            assert_eq!(shard_now(&store), cleared(before, 2), "{row}");
        }
    }
}

#[test]
fn a_stored_deadline_past_the_local_clocks_last_second_reads_clock_and_holds() {
    use crate::storage::warm_sim::{SECOND, cold_tenure, storage_sampled, wall};
    let gate = HostGate::qualified();
    let (store, media, deadline) = cold_tenure();
    let registry = own_holds();
    let world = (&store, &registry, &media);
    let ordinary = 200 * SECOND + SECOND / 10;
    let clamped = (u64::from(u32::MAX) + 100) * SECOND + SECOND / 10;
    let rows = [
        (clamped, 5 * SECOND, false),
        (clamped, 6 * SECOND / 10, false),
        (ordinary, 5 * SECOND, true),
    ];
    for (sample, left, restores) in rows {
        let before = shard_now(&store);
        let volume = storage_sampled(sample);
        let reading = wall(deadline - left, (0, 0));
        let host = Host::over(world, &volume).clocked(reading);
        let fallen = host.run(|brought, _, _, given| {
            let unbrought = match brought {
                Ok(owner) => {
                    assert_eq!(owner.readiness(), Readiness::Live);
                    assert_eq!(owner.recovery_report().warm.installed, 1);
                    return None;
                }
                Err(unbrought) => unbrought,
            };
            let owner = owner(unbrought);
            assert_eq!(
                owner.open_reason().to_string(),
                "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=Overflow"
            );
            let warm = owner.recovery_report().warm;
            assert_eq!(warm.cause, Some(LoadCause::Clock));
            assert_eq!((warm.unread_units, warm.suffix_missed), (0, 0));
            assert!(warm.cold_root && owner.covered());
            let at = requests(&store);
            let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                crate::failover::report::RecoveryStatus::NO_ATTEMPT
            });
            assert_eq!(requests(&store), at, "a hold issues no shard request");
            Some(fallen)
        });
        let held = (!restores).then_some(Fallback::Held(Held::Cause));
        assert_eq!(fallen, held, "{left} ns of life at sample {sample}");
        assert_eq!(
            shard_now(&store),
            bumped(before),
            "the checkpoint stays named"
        );
    }
}

#[test]
fn a_takeover_and_a_limit_drop_on_one_read_version_commit_exactly_one() {
    let gate = HostGate::qualified();
    {
        for takeover_first in [true, false] {
            let row = format!("takeover first {takeover_first}");
            let (store, media) = limit_volume();
            let registry = own_holds();
            let before = shard_now(&store);
            let volume = storage(1);
            let host = Host::over((&store, &registry, &media), &volume);
            host.run(|brought, read, _, given| {
                let Err(unbrought) = brought else {
                    panic!("{row}: the load reached Live");
                };
                let target = Target::of(read.value());
                let successor = read.value().standby.expect("the named standby");
                let mut standby = client(&store);
                let current = standby
                    .read::<ShardRecord>(shard_key())
                    .expect("the record");
                assert_eq!(current.version(), read.version(), "{row}");
                let at = commits(&store);
                if takeover_first {
                    let taken = standby.take_over(&current, target, successor);
                    assert!(taken.is_ok(), "{row}: {taken:?}");
                }
                let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
                    crate::failover::report::RecoveryStatus::NO_ATTEMPT
                });
                if !takeover_first {
                    let taken = standby.take_over(&current, target, successor);
                    let refused = StoreError::Refused(Refusal::Condition);
                    assert_eq!(taken.err(), Some(refused), "{row}");
                    assert!(matches!(fallen, Fallback::Dropped(_)), "{row}: {fallen:?}");
                } else {
                    let refused = StoreError::Refused(Refusal::Condition);
                    assert_eq!(fallen, Fallback::Refused(refused), "{row}");
                }
                assert_eq!(commits(&store), at + 1, "{row}: one write commits");
            });
            let after = shard_now(&store);
            if takeover_first {
                let kept = (after.checkpoint, after.cut, after.ancestry);
                assert_eq!(kept, (before.checkpoint, before.cut, before.ancestry));
                assert_eq!(after.attempts, before.attempts + 2, "{row}");
                assert_eq!(Some(after.owner), before.standby, "{row}");
            } else {
                assert_eq!(after, cleared(before, 1), "{row}");
            }
        }
    }
}

fn coverage_ahead_of_the_cold_fence(premature: bool) -> Result<(), String> {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let gate = HostGate::qualified();
    let record = shard_now(&store);
    acknowledged_invalidation(&store, object_key(1));
    let sampled: Vec<CoveragePage> = (0..record.pages.get())
        .map(|page| {
            let at = Key::Page(record.shard, page);
            let read = client(&store).read::<CoveragePage>(at);
            read.expect("the page").value().clone()
        })
        .collect();
    let sampled = Coverage::of_pages(record.pages, &sampled);
    let version = CacheVersion(0);
    if !sampled.excludes(&object_key(1), version) || sampled.excludes(&object_key(2), version) {
        return Err("the sample holds the first invalidation alone".to_owned());
    }
    acknowledged_invalidation(&store, object_key(2));
    let world = (&store, &registry, &media);
    let volume = storage(1);
    let fallen = Host::over(world, &volume).run(|brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        })
    });
    if !matches!(fallen, Fallback::Dropped(_)) {
        return Err(format!("the fallback ended {fallen:?}"));
    }
    let volume = storage(1);
    Host::over(world, &volume).run(|brought, _, _, _| {
        let Ok(owner) = brought else {
            panic!("the cold incarnation ended short of Live");
        };
        let fencing = owner.coverage_mut().expect("the installed fencing");
        if premature {
            fencing.replace_coverage(sampled);
        }
        if fencing.admits(&object_key(1), version) {
            return Err("the cold incarnation admits the earlier covered fill".to_owned());
        }
        if fencing.admits(&object_key(2), version) {
            return Err("the cold incarnation admits a fill its fence covers".to_owned());
        }
        match fencing.admits(&object_key(3), version) {
            true => Ok(()),
            false => Err("the cold incarnation refuses an uncovered key".to_owned()),
        }
    })
}

#[test]
fn an_invalidation_acknowledged_after_a_coverage_sample_and_before_the_cold_fence_blocks_a_fill() {
    assert_eq!(coverage_ahead_of_the_cold_fence(false), Ok(()));
}

#[test]
fn negative_control_a_coverage_sampled_ahead_of_the_cold_fence_admits_a_fill_the_fence_covers() {
    assert_eq!(
        coverage_ahead_of_the_cold_fence(true),
        Err("the cold incarnation admits a fill its fence covers".to_owned())
    );
}

#[test]
fn a_bring_up_that_held_before_its_load_ended_holds_on_the_outcome() {
    let gate = HostGate::qualified();
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let before = shard_now(&store);
    let volume = storage(1);
    let host = Host::over((&store, &registry, &media), &volume).changing(|registry| {
        registry.borrow_mut().entries =
            vec![registrant(own(), 1, false), registrant(c_pair(), 2, true)];
    });
    let (outcome, fallen) = host.run(|brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the bring-up reached Live under a recorded holder");
        };
        let hold = Exit::Held {
            recovery: Target::of(read.value()),
        };
        assert_eq!(unbrought.exit, hold);
        let owner = owner(unbrought);
        let outcome = owner.volume_metadata_outcome();
        let at = requests(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given, &mut {
            crate::failover::report::RecoveryStatus::NO_ATTEMPT
        });
        assert_eq!(requests(&store), at, "a hold issues no shard request");
        (outcome, fallen)
    });
    assert_eq!(outcome, MetadataOutcome::Bootstrapping);
    assert_eq!(fallen, Fallback::Held(Held::Outcome));
    assert_eq!(shard_now(&store), bumped(before));
}

#[path = "fallback_moved_prefix_tests.rs"]
mod moved_prefix;
