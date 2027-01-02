//! Emitter tests: for each row whose deciding code this tree holds, one injected history through that code produces
//! the row's shared control value and its matched clean history the clean value. The rows read through the owner's
//! entry assert their values in `net::owner_entry_tests`, which compares the entry's values with the rows' control
//! pairs. The rows the owner's duties decide assert theirs beside the duties' tests: `handoff-due`,
//! `publication-stuck` and `command-unanswered` in `host::duties::status_tests`, `enumeration-unlisted` in
//! `host::duties::observed_tests`, and
//! the planned-exit labels of `exit-restarting` in `host::duties::transfer_tests`. `attach-failed` asserts its count
//! in `zone_loop::tests::actuate`. The duties' tests and `attach-failed` judge what the deciding code published with
//! [`super::fired_on_entries`] or [`super::fired_on_parts`].
//! `quorum-unreachable` compares the zone part's blocker counts with its control pair in
//! `zone_loop::tests::unserved`, and `sources-unread` the zone part's four source flags with its control pair in
//! `zone_loop::tests::tick`. `instances-unread` compares the zone part's instance flag with its control pair there,
//! over a tick whose instance listing alone fails, and judges the parts the loop built with
//! [`super::fired_on_parts`].
//! `zone_loop::tests::unfenced` checks the `owner-lost-unfenced` count on each status.
//! `retirement-parked-fresh` and `fresh-refused` assert their recovery parts in `host::recover_tests`, over the
//! fresh first acquisition's own sequence, and `owner-stalled` its served counts in `net::owner_entry_tests`;
//! `host::duties::status_tests` judges that row on the entry a serving tenure's duties published, with the phase
//! its status carries.
//! `status-absent` asserts, in the reconciler service's `runs` tests, one sealed status a tick, the default tick
//! period inside the row's window, and that a run whose second tick fails to publish keeps the first tick's sealed
//! status, which a reader that accepted that status refuses as a duplicate. Those tests re-execute their test binary
//! as a child that calls `run::serve` over fakes; they run no evaluator.

use super::controls::{self, Twin};
use crate::failover::attachments::{InstanceId, check};
use crate::failover::evidence::NotSole;
use crate::failover::records::{Ancestry, MAX_CHAIN, ShardRecord, Suffix};
use crate::failover::report::status::{Builder, Memory, ZonePart};
use crate::failover::report::tests::authority;
use crate::failover::report::{
    Backlog, Detector, Enumeration, ExitOperation, ExitStatus, ExitTracker, Pressure, Recovery,
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, RecoveryTimes,
    Registrants, Retention, StoreOutcomes, Watermark, Withdrawal, producer_missing,
};
use crate::failover::restart::tests::{self as restart_tests, Card, sample, shard_record};
use crate::failover::restart::{Check, Refused};
use crate::failover::serving;
use crate::storage::store::sim::Arm;
use crate::storage::store::{Alarm, Key, Refusal, StoreError, Tally};
use crate::storage::store_tests::{client, other_namespace, seeded, shard};
use crate::storage::{RecoveryPhase, RecoveryReport, RegistrantJudgment, SuffixBacklog};

/// The recovery part a refused attempt of `kind` reads 50 µs after its start, or the completed attempt's.
fn reported(kind: RecoveryKind, refused: Option<&Refused>) -> Recovery {
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(kind, 100);
    match refused {
        Some(refused) => status.refuse(RecoveryRefusal::from(refused)),
        None => status.complete(),
    }
    status.recovery(150)
}

fn twin<T>(fault: T, clean: T) -> Twin<T> {
    Twin { fault, clean }
}

/// The alarm of a client whose read the store double answers below the client's mark after a bump.
fn regressed() -> Alarm {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&read).unwrap();
    owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    assert!(owner.read::<ShardRecord>(key).is_err());
    owner.alarm()
}

/// The alarm of a client whose store instance changes between two reads.
fn moved() -> Alarm {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut reader = client(&store);
    reader.read::<ShardRecord>(key).unwrap();
    store.0.borrow_mut().namespace = other_namespace();
    assert!(reader.read::<ShardRecord>(key).is_err());
    reader.alarm()
}

/// The alarm and the outcomes tally of a client whose `writes` bumps each lose their reply.
fn lost_replies(writes: u64) -> (Alarm, Tally) {
    let store = seeded();
    let mut writer = client(&store);
    let key = Key::Shard(shard());
    for _ in 0..writes {
        let read = writer.read::<ShardRecord>(key).unwrap();
        store.schedule(Arm::Timeout { commit: false });
        assert!(writer.bump(&read).is_err());
    }
    (writer.alarm(), writer.outcomes())
}

fn unsent_writes(writes: u64) -> Tally {
    let store = seeded();
    let mut writer = client(&store);
    let key = Key::Shard(shard());
    for _ in 0..writes {
        let read = writer.read::<ShardRecord>(key).unwrap();
        store.schedule(Arm::Unsent);
        assert!(writer.bump(&read).is_err());
    }
    writer.outcomes()
}

fn failed_reads(reads: u64) -> Tally {
    let store = seeded();
    let mut reader = client(&store);
    let key = Key::Shard(shard());
    for _ in 0..reads {
        store.schedule(Arm::Unavailable);
        assert!(reader.read::<ShardRecord>(key).is_err());
    }
    reader.outcomes()
}

/// `store-regression` and `store-instance-change`: a record the store double returns below the client's mark, and
/// a record of another store instance, raise the client alarms the entry's watermark reads; a clean read of the
/// same record reads `clear`.
#[test]
fn the_store_client_alarm_gives_the_watermark_rows() {
    let key = Key::Shard(shard());
    let clean = |store: &crate::storage::store::sim::Shared| {
        let mut reader = client(store);
        reader.read::<ShardRecord>(key).unwrap();
        Watermark::from(reader.alarm())
    };
    assert_eq!(
        twin(Watermark::from(regressed()), clean(&seeded())),
        controls::store_regression()
    );
    assert_eq!(
        twin(Watermark::from(moved()), clean(&seeded())),
        controls::store_instance_change()
    );
}

/// `retirement-requested`: a recorded force detach withdraws the serving owner with a flip request, which the
/// owner's entry reads; the serving entry before it reads no flip and no withdrawal.
#[test]
fn a_force_detach_gives_the_retirement_request() {
    use crate::failover::report::Observed;
    use crate::net::owner_tenure_tests::{observe, serve_at, shard_at, token, volume_record};
    crate::net::put_tests::scene(&[], |mut scene| {
        serve_at(&mut scene, 3, 1);
        let token = token(&scene);
        let record = shard_at(token, 3, token.epoch.get() / 2);
        let active = volume_record("vol-0a", crate::failover::records::VolumeState::Active);
        observe(&mut scene, Some(record), Some(active), token.exhid);
        let now = scene.turn * 100;
        let serving = scene
            .owner
            .report_entry(now, &Observed::UNAVAILABLE)
            .unwrap();
        let detach = serving::Event::Withdraw(serving::Cause::ForceDetach);
        scene.owner.authority_event(detach, now);
        let withdrawn = scene
            .owner
            .report_entry(now, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!(
            twin(
                (withdrawn.flip, withdrawn.withdrawal),
                (serving.flip, serving.withdrawal)
            ),
            controls::retirement_requested()
        );
    });
}

/// The hold rows and `unknown-recovery-write`: the restart's refusals, run through the recovery status the entry
/// reads, give each row's recovery part, and a restart that reaches its capability gives the completed part. A
/// restart that stops at each of its six device commands holds the volume with that command's check, and each such
/// recovery part, sealed in an owner entry, fires `hold-device` once; those checks are the row's labels.
/// Truncating Report #1 or #2 or exceeding the registrant bound produces `Hold`; each resulting owner entry fires
/// `hold-device` once, and so does the entry of a restart whose driver start read a size other than the recorded
/// one, the row's last label. A foreign registrant's refusal requests the flip and leaves `hold-device` silent. The restart
/// holds `recorded-holder` through a failed step of its lineage arm: the enrolled standby holds at Report #1, the arm
/// preempts it after the own bump, and the standby takes the reservation back before Report #2, which refuses the
/// arm inside its hold. It refuses `Unheld` when its preempt leaves nobody
/// registered, the bump with the store's condition refusal when another client bumps the record during Report #1,
/// and `SuffixOnly` over a record that names a certified suffix and no checkpoint. `record-uncompletable`: it
/// refuses `Named` over a record whose checkpoint lies at the layout's slot count, which gives the row's recovery
/// part, and a page cap below the encoded empty page with the check `coverage` and the next step `hold`, the
/// row's other label. `restart-relaid`: a writer outside the product replaces the volume record during Report #1
/// with one of a slot more, and the reread behind that Report turns the restart down `Records` of the layout's
/// rule with the flip, which gives the row's recovery part.
#[test]
fn the_restart_refusals_give_the_hold_rows() {
    let completed = {
        let store = restart_tests::store(shard_record(4), restart_tests::volume_record());
        restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut Card::new())
            .unwrap();
        reported(RecoveryKind::Restart, None)
    };
    type Setup<'a> = &'a dyn Fn(&crate::storage::store::sim::Shared, &mut Card);
    let refusal = |shard: ShardRecord, volume, setup: Setup| {
        let store = restart_tests::store(shard, volume);
        let mut card = Card::new();
        setup(&store, &mut card);
        restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err()
    };
    let part = |refused: &Refused| reported(RecoveryKind::Restart, Some(refused));
    let run = |setup: Setup| {
        part(&refusal(
            shard_record(4),
            restart_tests::volume_record(),
            setup,
        ))
    };
    let ready = run(&|_, card| card.stop_at = Some(1));
    assert_eq!(twin(ready, completed), controls::hold_device());
    let device = super::row(&super::catalog(), "hold-device");
    let narrow = crate::failover::restart::Restart {
        bounds: crate::failover::bounds::Bounds::new(1, 1, u64::MAX, 100, 100, 0).unwrap(),
        ..restart_tests::restart()
    };
    let unobserved = {
        let store = restart_tests::store(shard_record(4), restart_tests::with_standby());
        let mut card = Card::new();
        card.entries.push(crate::failover::evidence::Registrant {
            holder: false,
            ..restart_tests::holder(restart_tests::standby_pair(), 2)
        });
        let refused = narrow
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert_eq!(refused.check, Check::Unobserved);
        reported(RecoveryKind::Restart, Some(&refused))
    };
    let stop = |at: usize| run(&|_, card| card.stop_at = Some(at));
    let truncated =
        |nth| run(&|_, card| card.fault = Some(restart_tests::Fault::ReportTruncated(nth)));
    let mismatch = crate::failover::restart::Driver::GeometryMismatch;
    let holds = [
        stop(0),
        stop(1),
        stop(2),
        stop(3),
        truncated(1),
        stop(4),
        stop(5),
        truncated(2),
        unobserved,
        run(&|_, card| card.fault = Some(restart_tests::Fault::Start(mismatch))),
    ];
    let mut labels = Vec::new();
    for (at, stopped) in holds.into_iter().enumerate() {
        assert_eq!(
            stopped.next,
            Some(crate::failover::report::RecoveryNext::Hold)
        );
        let entry = crate::failover::report::VolumeEntry {
            recovery: stopped,
            ..controls::owner()
        };
        let steps = [controls::Step::Report {
            host: 1,
            state: Box::new(controls::host_state()),
            entries: vec![entry],
        }];
        let (inputs, refused) = controls::sealed(&steps);
        assert_eq!(refused, []);
        assert_eq!(
            super::evaluate(&device, &inputs, super::Deltas::ResetAware).len(),
            1,
            "hold {at}"
        );
        let super::Input::Record { view, .. } = &inputs[0] else {
            panic!("a report")
        };
        labels.push(view["entries"][0]["recovery"]["check"].clone());
    }
    assert_eq!(&labels, device["condition"]["values"].as_array().unwrap());
    let flipped = run(&|_, card| {
        card.entries.push(crate::failover::evidence::Registrant {
            holder: false,
            ..restart_tests::holder(crate::storage::gate_fixture::foreign(), 2)
        })
    });
    assert_eq!(
        (flipped.check, flipped.next),
        (
            Some(crate::failover::report::RecoveryCheck::NotHolding),
            Some(crate::failover::report::RecoveryNext::Flip)
        )
    );
    let entry = crate::failover::report::VolumeEntry {
        recovery: flipped,
        ..controls::owner()
    };
    assert_eq!(
        super::fired(&device, &[super::report(entry)]),
        [],
        "an observed refusal flips"
    );
    // The volume read, the shard read and the volume reread after Report #1 precede the bump.
    let lost = run(&|store, _| {
        for arm in [
            Arm::Pass,
            Arm::Pass,
            Arm::Pass,
            Arm::Timeout { commit: false },
        ] {
            store.schedule(arm);
        }
    });
    assert_eq!(twin(lost, completed), controls::unknown_recovery_write());
    let holder = refusal(
        shard_record(4),
        restart_tests::with_standby(),
        &|_, card| {
            card.entries = vec![
                crate::failover::evidence::Registrant {
                    holder: false,
                    ..restart_tests::holder(restart_tests::own(), 1)
                },
                restart_tests::holder(restart_tests::standby_pair(), 2),
            ];
            card.after_lineage = Some(Box::new(|entries| {
                for entry in entries.iter_mut() {
                    entry.holder = entry.pair == restart_tests::standby_pair();
                }
                if !entries.iter().any(|entry| entry.holder) {
                    entries.push(restart_tests::holder(restart_tests::standby_pair(), 4));
                }
            }));
        },
    );
    assert_eq!(
        holder.check,
        Check::Lineage(crate::failover::restart::Lineage::Confirm(Box::new(
            Check::RecordedHolder
        )))
    );
    let plain = part(&holder);
    assert_eq!(
        (plain.kind, plain.check, plain.next),
        (
            Some(RecoveryKind::Restart),
            Some(crate::failover::report::RecoveryCheck::RecordedHolder),
            Some(crate::failover::report::RecoveryNext::Hold)
        ),
        "a plain recorded-holder hold keeps kind restart, which hold-recorded-holder's kind filter leaves out"
    );
    assert_ne!(plain, controls::hold_recorded_holder().fault);
    let unheld = refusal(
        shard_record(4),
        restart_tests::volume_record(),
        &|_, card| card.fault = Some(restart_tests::Fault::PreemptUnregisters),
    );
    assert_eq!(unheld.check, Check::Unheld);
    assert_eq!(twin(part(&unheld), completed), controls::hold_no_holder());
    let raced = refusal(
        shard_record(4),
        restart_tests::volume_record(),
        &|store, card| {
            let store = store.clone();
            card.before_report = Some(Box::new(move || {
                let mut other = client(&store);
                let read = other.read::<ShardRecord>(Key::Shard(shard())).unwrap();
                other.bump(&read).unwrap();
            }))
        },
    );
    assert_eq!(
        raced.check,
        Check::Bump(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(twin(part(&raced), completed), controls::hold_store());
    let suffix_only = ShardRecord {
        ancestry: Ancestry::new(&[Suffix {
            session: crate::net::ownership::session_of(shard_record(2).generation.get() as u32, 4),
            start: 0,
            certified: 3,
            end: 3,
        }])
        .unwrap(),
        ..shard_record(2)
    };
    let suffix = refusal(suffix_only, restart_tests::volume_record(), &|_, _| {});
    assert_eq!(suffix.check, Check::SuffixOnly);
    assert_eq!(twin(part(&suffix), completed), controls::suffix_only());
    let outside = restart_tests::named_at_the_slot_count();
    let named = refusal(outside, restart_tests::volume_record(), &|_, _| {});
    assert_eq!(named.check, Check::Named);
    // The park publishes the refusal's part with no age, where every other refusal's entry is dated.
    let parked = Recovery {
        age_us: None,
        ..part(&named)
    };
    assert_eq!(twin(parked, completed), controls::record_uncompletable());
    let narrow = ShardRecord {
        page_cap: restart_tests::below_the_empty_page(),
        ..shard_record(4)
    };
    let capped = part(&refusal(narrow, restart_tests::volume_record(), &|_, _| {}));
    let (coverage, hold) = (RecoveryCheck::Coverage, RecoveryNext::Hold);
    assert_eq!((capped.check, capped.next), (Some(coverage), Some(hold)));
    let replaced = |store: &crate::storage::store::sim::Shared, card: &mut Card| {
        let writer = store.clone();
        card.on_report = Some(Box::new(move || {
            crate::failover::takeover::tests::rewrite_volume(&writer, |volume| {
                volume.layout.slots += 1;
            });
        }));
    };
    let relaid = refusal(shard_record(4), restart_tests::volume_record(), &replaced);
    let layout = StoreError::Successor(crate::failover::records::SuccessorRule::Layout);
    assert_eq!(relaid.check, Check::Records(layout));
    assert_eq!(twin(part(&relaid), completed), controls::restart_relaid());
}

/// `hold-recorded-holder` through the lineage arm's own hold: a handoff target whose Report #1 shows the predecessor's
/// recorded pair holding takes the arm, and a Register or a lineage preempt that completes with a reservation
/// conflict refuses inside the arm, as the refusal of that step, with a hold and no flip. Its recovery part, as
/// published, equals the row's shared control value with kind `lineage`, the kind the zone planner's device-hold
/// guard reads, and fires the row once. The rerun, over the store and the reservation table the refused attempt
/// left, reaches its fencing boundary through the arm; marked as the arm's, as the caller marks a restart that
/// reached it, its recovery part equals the clean value with the same kind, and the row stays silent on it.
#[test]
fn the_lineage_arm_s_failed_steps_give_the_recorded_holder_row() {
    use crate::failover::restart::Lineage;
    let handed = crate::failover::takeover::tests::lineage_on(
        restart_tests::volume_id(),
        (restart_tests::standby_host(), restart_tests::standby_pair()),
        &[(restart_tests::host(), restart_tests::own())],
    );
    let shared = controls::hold_recorded_holder();
    let as_lineage = |recovery: Recovery| Recovery {
        kind: Some(RecoveryKind::Lineage),
        ..recovery
    };
    let expected = twin(as_lineage(shared.fault), as_lineage(shared.clean));
    let entry = |recovery| crate::failover::report::VolumeEntry {
        recovery,
        ..controls::owner()
    };
    let reached = {
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Restart, 100);
        status.lineage();
        status.complete();
        status.recovery(150)
    };
    for fault in [
        restart_tests::Fault::Register(0x83),
        restart_tests::Fault::Preempt(0x83),
    ] {
        let store = restart_tests::store(shard_record(5), handed.clone());
        let mut card = Card::new();
        card.entries = vec![restart_tests::holder(restart_tests::standby_pair(), 1)];
        card.fault = Some(fault);
        let refused = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut card)
            .unwrap_err();
        assert!(
            matches!(
                (fault, &refused.check),
                (
                    restart_tests::Fault::Register(_),
                    Check::Lineage(Lineage::Register(_))
                ) | (
                    restart_tests::Fault::Preempt(_),
                    Check::Lineage(Lineage::Preempt(_))
                )
            ),
            "{fault:?}: {refused:?}"
        );
        let held = reported(RecoveryKind::Restart, Some(&refused));
        let mut rerun_card = Card::new();
        rerun_card.entries = card.entries.clone();
        let rerun = restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut rerun_card)
            .unwrap();
        assert!(rerun.lineage(), "{fault:?}: the rerun takes the arm again");
        assert_eq!(twin(held, reached), expected, "{fault:?}");
        let row = "hold-recorded-holder";
        assert_eq!(super::fired_on_entries(row, &[entry(held)]), 1, "{fault:?}");
        assert_eq!(
            super::fired_on_entries(row, &[entry(reached)]),
            0,
            "{fault:?}"
        );
    }
}

/// `recovery-stuck`: a running takeover reads its age from its start, one microsecond past the row's threshold on
/// the control and at the threshold on the clean twin.
#[test]
fn a_running_takeover_reads_its_age() {
    let catalog = super::catalog();
    let row = super::row(&catalog, "recovery-stuck");
    let threshold = row["condition"]["value"].as_u64().unwrap();
    let mut status = RecoveryStatus::NO_ATTEMPT;
    status.start(RecoveryKind::Takeover, 1_000);
    let at = |past: u64| status.recovery(1_000 + threshold + past);
    let history = |fault| {
        controls::history(
            &row,
            if fault {
                "recovery_stuck"
            } else {
                "recovery_stuck.clean"
            },
        )
    };
    for (fault, past) in [(true, 1), (false, 0)] {
        let controls::Step::Report { entries, .. } = &history(fault)[0] else {
            panic!("a report row")
        };
        assert_eq!(entries[0].recovery, at(past), "fault {fault}");
    }
}

/// `load-refused`: the load guard refuses limits whose payload area is empty before it reads an entry, the refusal
/// the owner's entry carries from an unloadable metadata outcome; valid limits over no entry load.
#[test]
fn the_load_guard_gives_the_load_refusal() {
    use crate::storage::{EngineBudget, LoadLimits, load_guard};
    let budget = EngineBudget::unlimited();
    let limits = LoadLimits {
        payload_start: 0,
        payload_end: 100,
        reserve_units: 1,
        slot_count: 8,
        n_max: 8,
        record_chunk_len: 8192,
        extents: 1,
        tails: false,
    };
    let empty = LoadLimits {
        payload_end: 0,
        ..limits
    };
    let refused = load_guard(&[], empty, &budget).err();
    let loaded = load_guard(&[], limits, &budget).err();
    assert_eq!(twin(refused, loaded), controls::load_refused());
}

/// `enumeration-foreign` and `registrant-foreign`: a listing that names an instance outside the admitted set, and
/// a Report whose holder is foreign, give the foreign labels; the listing of the own instance alone and a sole
/// registrant give the clean ones.
#[test]
fn the_listing_check_and_the_registrant_judgment_give_the_foreign_rows() {
    let own = InstanceId::new("i-00000000000000001").unwrap();
    let listed = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
    let foreign = Enumeration::from(&check(
        &listed(&[own.as_str(), "i-0000000000000000f"]),
        &own,
        [],
    ));
    let matches = Enumeration::from(&check(&listed(&[own.as_str()]), &own, []));
    assert_eq!(twin(foreign, matches), controls::enumeration_foreign());
    let trigger = serving::ReportTrigger::new(NotSole::ForeignHolder).unwrap();
    let holder = (
        Some(Registrants::from(RegistrantJudgment::Refused(
            NotSole::ForeignHolder,
        ))),
        Some(Withdrawal::from(serving::Cause::Report(trigger))),
    );
    let sole = (Some(Registrants::from(RegistrantJudgment::Sole)), None);
    assert_eq!(twin(holder, sole), controls::registrant_foreign());
}

/// `registrant-ended`: the `Ended` judgment converts to the row's fault label and the `Sole` judgment to its clean
/// one. The serving authority's Reports give both judgments, and through them both labels, in
/// `storage::volume::authority_tests::a_registrant_recorded_for_an_ended_attach_reads_ended`.
#[test]
fn the_registrant_judgment_gives_the_ended_row() {
    let ended = Some(Registrants::from(RegistrantJudgment::Ended));
    let sole = Some(Registrants::from(RegistrantJudgment::Sole));
    assert_eq!(twin(ended, sole), controls::registrant_ended());
}

/// `retention-damage` and `first-hit-slow`: a warm load with one slot unit whose content check failed, and a first
/// safe hit one microsecond past the row's threshold from the attach's first tick, give the account and the time
/// the entry reads; the intact load and the hit at the threshold give the clean twins.
#[test]
fn the_recovery_report_gives_the_retention_and_first_hit_rows() {
    use crate::storage::checkpoint::UnitDamage;
    let mut report = RecoveryReport {
        held_units: 48,
        ..RecoveryReport::default()
    };
    report.warm.installed = 12;
    let intact = Retention::of(&report);
    report.warm.installed = 11;
    report.warm.failed_units = 1;
    report.warm.first_damage = Some(UnitDamage::Content { unit: 3 });
    let damaged = Retention::of(&report);
    assert_eq!(
        twin(Some(damaged), Some(intact)),
        controls::retention_damage()
    );
    let catalog = super::catalog();
    let row = super::row(&catalog, "first-hit-slow");
    let threshold = row["condition"]["value"].as_u64().unwrap();
    let hit = |past: u64| {
        let mut report = RecoveryReport::default();
        report.phases[RecoveryPhase::Initialization as usize].start = Some(500);
        report.phases[RecoveryPhase::FirstSafeHit as usize].start = Some(500 + threshold + past);
        RecoveryTimes::of(&report).first_hit_us
    };
    for (fault, past) in [(true, 1), (false, 0)] {
        let name = if fault {
            "first_hit_slow"
        } else {
            "first_hit_slow.clean"
        };
        let controls::Step::Report { entries, .. } = &controls::history(&row, name)[0] else {
            panic!("a report row")
        };
        assert_eq!(entries[0].times.first_hit_us, hit(past), "fault {fault}");
    }
}

/// `chain-at-cap`: a shard record whose ancestry holds `MAX_CHAIN` suffixes reads a full ancestry gauge, and one
/// with one suffix reads one of `MAX_CHAIN`.
#[test]
fn the_recorded_ancestry_gives_the_chain_row() {
    let suffix = |at: u64| Suffix {
        session: crate::net::ownership::session_of(1, 2),
        start: at * 4,
        certified: at * 4 + 3,
        end: at * 4 + 3,
    };
    let with = |n: u64| ShardRecord {
        ancestry: Ancestry::new(&(0..n).map(suffix).collect::<Vec<_>>()).unwrap(),
        ..crate::storage::store_tests::record()
    };
    let gauge = |n: u64| Pressure::recorded(Some(&with(n)), None, false).ancestry;
    assert_eq!(
        twin(gauge(MAX_CHAIN as u64), gauge(1)),
        controls::chain_at_cap()
    );
}

/// `exit-restarting`: an exit request the target refuses as stale restarts, and one whose successor record arrives
/// while the authority is withdrawn exits. The refusal's labels `restarting-refused-target` and
/// `restarting-refused-volume` have no production producer on this tree: retirement admission's stale refusal
/// (`retire::Retirement::admit`) reaches no owner's tracker, so this test drives [`ExitTracker::refused`] itself and
/// compares its value with the label. For each cause of the refusal, the tracker's last exit, in the base owner
/// entry, reads the cause's label as published and fires the row once; the exited request's entry leaves the row
/// silent. The shared control reads `restarting-transfer-refused`, which the planned exit's real code produces
/// (`host::duties::transfer_tests`).
#[test]
fn the_exit_tracker_gives_the_restarting_row() {
    use crate::failover::report::{Restart, VolumeEntry};
    use crate::failover::retire::Stale;
    use crate::host::agent::tests::sealed_behind;
    let record = |generation: u64| ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
        ..crate::storage::store_tests::record()
    };
    let tracked = record(3);
    let operation = ExitOperation::new([0xA1; 16]).unwrap();
    let serving = authority(serving::State::Serving, 2, None);
    let withdrawn = authority(serving::State::Withdrawn, 2, Some(serving::Cause::Planned));
    let received = || {
        let mut tracker = ExitTracker::new(tracked.shard, tracked.owner);
        tracker.received(operation, &serving);
        tracker
    };
    let entry = |tracker: &ExitTracker| VolumeEntry {
        exit: tracker.last(),
        ..controls::owner()
    };
    let status = |tracker: &ExitTracker| tracker.last().unwrap().status;
    let row = "exit-restarting";
    for (stale, label) in [
        (Stale::Target, "restarting-refused-target"),
        (Stale::Volume, "restarting-refused-volume"),
    ] {
        let mut refused = received();
        refused.refused(operation, stale);
        assert_eq!(
            status(&refused),
            ExitStatus::Restarting(Restart::Refused(stale)),
            "{label}"
        );
        let sealed = sealed_behind(entry(&refused));
        assert_eq!(super::signal_on_entry(row, sealed[1]), label);
        assert_eq!(super::fired_on_entries(row, &sealed), 1, "{label}");
    }
    let mut exited = received();
    exited.observe(&withdrawn, Some(&record(4)));
    assert_eq!(status(&exited), controls::exit_restarting().clean);
    let sealed = sealed_behind(entry(&exited));
    assert_eq!(super::signal_on_entry(row, sealed[1]), "exited");
    assert_eq!(super::fired_on_entries(row, &sealed), 0);
}

/// `exit-stuck`: an exit request whose authority withdrew, with the shard record still naming the tenure it was
/// received at, stands at `waiting` for as long as no successor record arrives; the successor record exits it.
#[test]
fn the_exit_tracker_gives_the_stuck_row() {
    let record = |generation: u64| ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
        ..crate::storage::store_tests::record()
    };
    let tracked = record(3);
    let operation = ExitOperation::new([0xB2; 16]).unwrap();
    let serving = authority(serving::State::Serving, 2, None);
    let withdrawn = authority(serving::State::Withdrawn, 2, Some(serving::Cause::Planned));
    let status = |tracker: &ExitTracker| tracker.last().unwrap().status;
    let withdrawn_exit = || {
        let mut tracker = ExitTracker::new(tracked.shard, tracked.owner);
        tracker.received(operation, &serving);
        tracker.observe(&withdrawn, None);
        assert_eq!(status(&tracker), ExitStatus::Withdrawn);
        tracker
    };
    let mut stuck = withdrawn_exit();
    for _ in 0..3 {
        stuck.observe(&withdrawn, Some(&tracked));
    }
    let mut completed = withdrawn_exit();
    completed.observe(&withdrawn, Some(&tracked));
    completed.observe(&withdrawn, Some(&record(4)));
    assert_eq!(
        twin(status(&stuck), status(&completed)),
        controls::exit_stuck()
    );
}

/// `store-unknown-rate`: three writes whose replies the store double loses raise the client's unknown tally to the
/// row's count, which the entry's store outcomes read; two leave it one short.
#[test]
fn lost_write_replies_give_the_unknown_rate() {
    let catalog = super::catalog();
    let row = super::row(&catalog, "store-unknown-rate");
    let count = row["condition"]["at_least"].as_u64().unwrap();
    let unknown = |writes| StoreOutcomes::from(lost_replies(writes).1).unknown;
    for (fault, writes) in [(true, count), (false, count - 1)] {
        let name = if fault {
            "store_unknown_rate"
        } else {
            "store_unknown_rate.clean"
        };
        let history = controls::history(&row, name);
        let controls::Step::Report { entries, .. } = history.last().unwrap() else {
            panic!("a report row")
        };
        assert_eq!(entries[0].store.unknown, unknown(writes), "fault {fault}");
    }
}

#[test]
fn unsent_writes_and_failed_reads_give_the_refused_and_unavailable_rates() {
    let catalog = super::catalog();
    let refused = |writes| StoreOutcomes::from(unsent_writes(writes)).refused;
    let unavailable = |reads| StoreOutcomes::from(failed_reads(reads)).unavailable;
    for (id, name) in [
        ("store-refused-rate", "store_refused_rate"),
        ("store-unavailable-rate", "store_unavailable_rate"),
    ] {
        let row = super::row(&catalog, id);
        let count = row["condition"]["at_least"].as_u64().unwrap();
        for (fault, requests) in [(true, count), (false, count - 1)] {
            let name = if fault {
                name.to_owned()
            } else {
                format!("{name}.clean")
            };
            let history = controls::history(&row, &name);
            let controls::Step::Report { entries, .. } = history.last().unwrap() else {
                panic!("a report row")
            };
            let (held, given) = match id {
                "store-refused-rate" => (entries[0].store.refused, refused(requests)),
                _ => (entries[0].store.unavailable, unavailable(requests)),
            };
            assert_eq!(held, given, "{id}, fault {fault}");
        }
    }
}

/// `suffix-backlog-full`, `self-suspect-host` and `producer-missing`: a suffix backlog at its queue bound, a
/// detector tick that returned a repair demand, and one of two assigned volumes without a fresh entry give the
/// control values; a short backlog, a tick with no repair demand and every assigned volume fresh give the clean.
#[test]
fn the_backlog_the_detector_and_the_producer_count_give_their_rows() {
    let backlog = |blocks: u64| {
        Backlog::from(SuffixBacklog {
            blocks,
            limit: 16,
            age_ns: Some(5_000),
        })
        .blocks
    };
    assert_eq!(
        twin(backlog(16), backlog(2)),
        controls::suffix_backlog_full()
    );
    let detector = |left: u64| {
        let census = crate::failover::detect::host::WatchCensus {
            tracked: 3,
            suspected: 2,
            suspect_left: Some(left),
            nominations: 0,
        };
        Detector::of(&census).self_suspect_us
    };
    assert_eq!(
        twin(detector(5_000_000), detector(0)),
        controls::self_suspect_host()
    );
    assert_eq!(
        twin(
            producer_missing([true, false]),
            producer_missing([true, true])
        ),
        controls::producer_missing()
    );
}

/// One status part the builder gives from one tick's inputs: the survey's zone-wide status, its host views with
/// each one's silence, its shard rows with their records, the store client's alarm and tally, and the memory the
/// loop carries.
struct Tick<'a> {
    status: crate::failover::zone_loop::status::ZoneStatus,
    hosts: Vec<(crate::failover::zone_loop::observe::HostView, bool)>,
    shards: Vec<(
        crate::failover::zone_loop::status::ShardStatus,
        Option<crate::failover::zone_loop::observe::ShardRecords>,
    )>,
    store: (crate::storage::store::Alarm, crate::storage::store::Tally),
    memory: &'a mut Memory,
    /// The loop time of the tick.
    now_us: u64,
}

/// The fresh window the builder emitters run under.
const FRESH_US: u64 = 1_000;
/// The attach stuck bound the builder emitters run under.
const STUCK_US: u64 = 1_000;

impl Tick<'_> {
    fn part(self) -> ZonePart {
        let bounds = crate::failover::bounds::Bounds::new(8, 2, 100, 10, 20, 5).unwrap();
        let store = (self.store.0, &self.store.1);
        let zone = crate::failover::standbys::Zone(1);
        let clock = crate::failover::report::status::Clock {
            now_us: self.now_us,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let hosts = self.hosts.iter().map(|(view, silent)| (view, *silent));
        let mut builder = Builder::new(
            (zone, &self.status),
            hosts,
            self.memory,
            &bounds,
            store,
            clock,
        );
        for (row, records) in &self.shards {
            builder.shard(row, records.as_ref(), false);
        }
        builder.finish()
    }
}

mod survey {
    use crate::failover::loss::{Health, Phase, Receipt, Request};
    use crate::failover::records::ShardRecord;
    use crate::failover::report::HostReport;
    use crate::failover::sim::host;
    use crate::failover::zone_loop::evidence::{HostEvidence, VolumeJudgement};
    use crate::failover::zone_loop::observe::{Completeness, HostView, ShardRecords};
    use crate::failover::zone_loop::status::{
        Holds, ShardState, ShardStatus, VerdictCounts, ZoneStatus,
    };
    use crate::net::ownership::{Shard, ShardGeneration};
    use crate::storage::store_tests::record;

    pub(super) fn zone(census: Option<usize>) -> ZoneStatus {
        ZoneStatus {
            shards: Vec::new(),
            census,
            cap: 64,
            cap_below: None,
            inflight: Some(0),
            holders: Some(Vec::new()),
            holds: Holds::default(),
            verdicts: Some(VerdictCounts::default()),
            complete: Completeness {
                reports: true,
                instances: true,
                volumes: true,
                store: true,
            },
            unnamed: Some(0),
            unjudged: 0,
            gate: None,
            owed: 0,
            tick: 1,
            started_us: 0,
        }
    }

    pub(super) fn row(
        state: ShardState,
        blocker: Option<crate::failover::zone_loop::status::Blocker>,
        overdue: bool,
    ) -> ShardStatus {
        ShardStatus {
            shard: Shard::new(1).unwrap(),
            state,
            blocker,
            limit: None,
            target: None,
            closed: None,
            exposure_us: Some(1),
            overdue,
            unserved: None,
            moved: None,
        }
    }

    pub(super) fn view(number: u64, verdict: HostEvidence, report: Option<HostReport>) -> HostView {
        HostView {
            entry: crate::failover::zone_loop::tests::directory::entry(number, 0),
            verdict,
            answered: true,
            read: true,
            report: report.map(std::sync::Arc::new),
            advanced_us: None,
            preceded_us: None,
            unhealthy: 0,
            down: verdict == HostEvidence::Lost,
            held_us: 0,
            gap_us: None,
            over_us: 0,
            stated: None,
            last_stated: None,
        }
    }

    /// Shard 1's records owned by host 11 with `change` applied, on the restart fixture's volume.
    pub(super) fn records(change: impl FnOnce(&mut ShardRecords)) -> ShardRecords {
        let mut records = ShardRecords {
            receipt_version: None,
            record: ShardRecord {
                shard: Shard::new(1).unwrap(),
                owner: host(11),
                attempts: 1,
                spare: None,
                standby: None,
                ..record()
            },
            active: crate::failover::restart::tests::volume_record(),
            spare: None,
            receipt: None,
            replacement: None,
            page_zero: None,
            entries: Vec::new(),
            held: false,
            unsent: false,
            unformatted: false,
            judgement: VolumeJudgement {
                health: Some(Health::Available),
                others: 0,
                complete: true,
                streak: 0,
                confirmed: false,
            },
        };
        change(&mut records);
        records
    }

    /// A receipt of the replacement after `record`'s generation, held or not.
    pub(super) fn receipt(record: &ShardRecord, held: bool) -> Receipt {
        Receipt {
            request: Request {
                namespace: record.namespace,
                shard: record.shard,
                generation: ShardGeneration::new(record.generation.get() + 1).unwrap(),
            },
            layout: crate::failover::sim::layout(),
            attempt: 1,
            phase: Phase::Open,
            held,
            released: false,
            fence: None,
            cause: crate::failover::loss::Cause::Loss,
            judged: None,
        }
    }
}

#[test]
fn need_fresh_fires_on_three_statuses_of_the_zone_s_count_whichever_shard_holds_the_need() {
    use crate::failover::report::status::need_at;
    use crate::failover::standbys::Need;
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::status::{ShardState, ShardStatus};
    use crate::net::ownership::Shard;
    let part = |needing: &[u32]| {
        let shards = [1, 2].map(|number| {
            let shard = Shard::new(number).unwrap();
            let (state, owner) = match needing.contains(&number) {
                true => (ShardState::NoCandidate, 11),
                false => (ShardState::Protected, 12),
            };
            let row = ShardStatus {
                shard,
                ..survey::row(state, None, false)
            };
            let records = survey::records(|records| {
                records.record.shard = shard;
                records.record.owner = crate::failover::sim::host(owner);
            });
            (row, Some(records))
        });
        let mut memory = Memory::default();
        Tick {
            status: survey::zone(Some(0)),
            hosts: vec![
                (survey::view(11, HostEvidence::Lost, None), false),
                (survey::view(12, HostEvidence::Live, None), false),
            ],
            shards: shards.to_vec(),
            store: (
                crate::storage::store::Alarm::Clear,
                crate::storage::store::Tally::default(),
            ),
            memory: &mut memory,
            now_us: 5,
        }
        .part()
    };
    let counted = |parts: &[ZonePart]| -> Vec<u32> {
        let fresh = need_at(Need::Fresh);
        parts.iter().map(|part| part.needs[fresh]).collect()
    };
    let alone = [part(&[1]), part(&[1]), part(&[])];
    assert_eq!(counted(&alone), [1, 1, 0]);
    assert_eq!(super::fired_on_parts("need-fresh", &alone), 0);
    let beside = [part(&[1]), part(&[1]), part(&[2])];
    assert_eq!(counted(&beside), [1, 1, 1]);
    assert_eq!(super::fired_on_parts("need-fresh", &beside), 1);
}

/// The status rows: each control's injected survey row, record, host view or store outcome, through the status
/// builder, gives the row's shared control value, and the matched clean input gives the clean value. The survey's
/// own states reach these inputs in `zone_loop::tests::tick`, which compares its parts with the same controls.
#[test]
fn the_status_builder_gives_the_status_rows() {
    use crate::failover::report::status::{
        CLASSES, Class, RECEIPTS, REFUSED, ReceiptCount, Refused, STANDBYS, Standby, StoreState,
    };
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::status::{Blocker, ShardState};
    let slot = |table: &[Standby], value| table.iter().position(|v| *v == value).unwrap();
    let store = (
        crate::storage::store::Alarm::Clear,
        crate::storage::store::Tally::default(),
    );
    let part = |status, hosts, shards| {
        let mut memory = Memory::default();
        Tick {
            status,
            hosts,
            shards,
            store,
            memory: &mut memory,
            now_us: 5,
        }
        .part()
    };
    let owner = || vec![(survey::view(11, HostEvidence::Live, None), false)];
    let one = |row, records| part(survey::zone(Some(0)), owner(), vec![(row, records)]);
    let past = |overdue| {
        one(survey::row(ShardState::NoCandidate, None, overdue), None).standby
            [slot(STANDBYS, Standby::Past)]
    };
    assert_eq!(
        twin(past(true), past(false)),
        controls::no_standby_past_target()
    );
    // One shard that reads enrolling on two ticks over one memory, the second `later_us` after the first.
    let enrolling_past = |later_us: u64| {
        let enrolling = ShardState::Enrolling {
            need: crate::failover::standbys::Need::Standby,
            phase: crate::failover::zone_loop::status::EnrollPhase::Reserved,
            host: crate::failover::sim::host(12),
        };
        let mut memory = Memory::default();
        let mut tick = |now_us: u64| {
            Tick {
                status: survey::zone(Some(0)),
                hosts: owner(),
                shards: vec![(survey::row(enrolling, None, false), None)],
                store,
                memory: &mut memory,
                now_us,
            }
            .part()
            .enrolling_past
        };
        assert_eq!(tick(5), 0, "the enrollment's first tick");
        tick(5 + later_us)
    };
    assert_eq!(
        twin(enrolling_past(STUCK_US + 1), enrolling_past(STUCK_US)),
        controls::enrolling_past_stuck_bound()
    );
    let blocked_by = |blocker: Blocker, given: Blocker| {
        one(
            survey::row(ShardState::NoCandidate, Some(given), false),
            None,
        )
        .blockers[blocker.position()]
    };
    let full = Blocker::CensusFull;
    assert_eq!(
        twin(blocked_by(full, full), blocked_by(full, Blocker::Headroom)),
        controls::census_refused_full()
    );
    let closed = Blocker::AttachClosed;
    assert_eq!(
        twin(
            blocked_by(closed, closed),
            blocked_by(closed, Blocker::Headroom)
        ),
        controls::attach_closed()
    );
    let exhausted = Blocker::ReplacementExhausted;
    assert_eq!(
        twin(
            blocked_by(exhausted, exhausted),
            blocked_by(exhausted, Blocker::Headroom)
        ),
        controls::replacement_exhausted()
    );
    let below = |below: bool| {
        let mut status = survey::zone(Some(0));
        status.cap_below = below
            .then_some(crate::failover::zone_loop::config::CapBelowShards { cap: 1, shards: 3 });
        part(status, Vec::new(), Vec::new()).flags.cap_below
    };
    assert_eq!(
        twin(below(true), below(false)),
        controls::census_cap_below_shards()
    );
    let protected = survey::row(ShardState::Protected, None, false);
    let held = |held: bool| {
        let records = survey::records(|r| r.receipt = Some(survey::receipt(&r.record, held)));
        one(protected, Some(records)).receipts[RECEIPTS
            .iter()
            .position(|r| *r == ReceiptCount::Held)
            .unwrap()]
    };
    assert_eq!(twin(held(true), held(false)), controls::replacement_held());
    let issued = |phase: crate::failover::loss::Phase| {
        let records = survey::records(|r| {
            let receipt = survey::receipt(&r.record, false);
            r.receipt = Some(crate::failover::loss::Receipt { phase, ..receipt });
        });
        one(protected, Some(records)).receipts[RECEIPTS
            .iter()
            .position(|r| *r == ReceiptCount::Issued)
            .unwrap()]
    };
    assert_eq!(
        twin(
            issued(crate::failover::loss::Phase::Issued),
            issued(crate::failover::loss::Phase::Open)
        ),
        controls::replacement_issued()
    );
    let lost = |health| {
        let records = survey::records(|r| r.judgement.health = Some(health));
        one(protected, Some(records)).volumes
            [crate::failover::report::status::health_at(Some(crate::failover::loss::Health::Lost))]
    };
    use crate::failover::loss::Health;
    assert_eq!(
        twin(lost(Health::Lost), lost(Health::Available)),
        controls::volume_lost()
    );
    let unnamed = |count: u32| {
        let mut status = survey::zone(Some(0));
        status.unnamed = Some(count);
        part(status, Vec::new(), Vec::new()).unnamed_volumes
    };
    assert_eq!(twin(unnamed(1), unnamed(0)), controls::volume_unnamed());
    let unjudged = |health| {
        let records = survey::records(|r| r.judgement.health = health);
        let part = one(protected, Some(records));
        assert!(part.flags.volumes);
        part.volumes[crate::failover::report::status::health_at(None)]
    };
    assert_eq!(
        twin(unjudged(None), unjudged(Some(Health::Available))),
        controls::volume_unjudged()
    );
    let mut unread = survey::zone(Some(0));
    unread.unnamed = None;
    assert_eq!(
        part(unread, Vec::new(), Vec::new()).unnamed_volumes,
        None,
        "a tick that could not count reads unavailable"
    );
    let class =
        |part: &ZonePart, class| part.classes[CLASSES.iter().position(|c| *c == class).unwrap()];
    let impaired = one(
        survey::row(ShardState::VolumeImpaired, None, false),
        Some(survey::records(|_| {})),
    );
    let fresh = one(
        survey::row(ShardState::Initial, None, false),
        Some(survey::records(|_| {})),
    );
    assert_eq!(
        twin(
            class(&impaired, Class::Blocked),
            class(&fresh, Class::Blocked)
        ),
        controls::shard_blocked()
    );
    let unread = survey::row(
        ShardState::Unobserved(crate::failover::zone_loop::observe::Source::Directory),
        None,
        false,
    );
    let silent = one(unread, None);
    assert_eq!(
        twin(class(&silent, Class::Silent), class(&fresh, Class::Silent)),
        controls::shard_silent()
    );
    let recovering = |refusal| {
        let mut entry = super::controls::owner();
        (entry.serving, entry.refusal) = (Some(State::Serving), refusal);
        let host = crate::failover::sim::host(11);
        let none = crate::failover::report::Gauge::Unavailable;
        let report = crate::failover::standbys::tests::report_of(host, none, none);
        let hosts = vec![(survey::view(11, HostEvidence::Live, Some(report)), false)];
        let records = survey::records(|r| r.entries = vec![(host, entry)]);
        let shards = vec![(protected, Some(records))];
        let part = part(survey::zone(Some(0)), hosts, shards);
        class(&part, Class::Recovering)
    };
    let refused = crate::failover::report::Refusal::Admission;
    assert_eq!(
        twin(recovering(Some(refused)), recovering(None)),
        controls::shard_recovering()
    );
    let unavailable = crate::storage::store::StoreError::Unavailable;
    let store_down = ShardState::Unobserved(crate::failover::zone_loop::observe::Source::Store(
        unavailable,
    ));
    let at = Blocker::StoreUnavailable.position();
    let down = one(
        survey::row(store_down, Some(Blocker::StoreUnavailable), false),
        None,
    )
    .blockers[at];
    assert_eq!(
        twin([down, down], [down, fresh.blockers[at]]),
        controls::store_unread()
    );
    let need = |verdict| {
        let hosts = vec![(survey::view(11, verdict, None), false)];
        let shards = vec![(
            survey::row(ShardState::NoCandidate, None, false),
            Some(survey::records(|_| {})),
        )];
        part(survey::zone(Some(0)), hosts, shards).needs
            [crate::failover::report::status::need_at(crate::failover::standbys::Need::Fresh)]
    };
    assert_eq!(
        twin(need(HostEvidence::Lost), need(HostEvidence::Live)),
        controls::need_fresh()
    );
    let census = |len| {
        let mut status = survey::zone(Some(len));
        status.cap_below = Some(crate::failover::zone_loop::config::CapBelowShards {
            cap: 64,
            shards: 70,
        });
        let part = part(status, Vec::new(), Vec::new());
        assert!(part.flags.cap_below);
        part.census
    };
    assert_eq!(twin(census(58), census(57)), controls::census_near_cap());
    let suspect = |left: u64| {
        let mut report = crate::failover::standbys::tests::report_of(
            crate::failover::sim::host(12),
            crate::failover::report::Gauge::Unavailable,
            crate::failover::report::Gauge::Unavailable,
        );
        report.host.detector.self_suspect_us = Some(left);
        let hosts = vec![(survey::view(12, HostEvidence::Live, Some(report)), false)];
        part(survey::zone(Some(0)), hosts, Vec::new())
            .hosts
            .self_suspect
    };
    assert_eq!(
        twin(suspect(5_000_000), suspect(0)),
        controls::self_suspect_zone()
    );
    let silent_hosts = |silent: bool| {
        let hosts = (1..=3)
            .map(|n| (survey::view(n, HostEvidence::Live, None), silent && n == 2))
            .collect();
        part(survey::zone(Some(0)), hosts, Vec::new()).hosts.silent
    };
    assert_eq!(
        twin(silent_hosts(true), silent_hosts(false)),
        controls::host_silent()
    );
    let budgets = |attempts: u32, generation: u64| {
        let records = survey::records(|r| {
            r.record.attempts = attempts;
            r.record.generation = crate::net::ownership::ShardGeneration::new(generation).unwrap();
        });
        one(protected, Some(records)).budgets
    };
    let tenth = |limit: u64| (limit * 9).div_ceil(10);
    let attempts = tenth(u64::from(crate::failover::records::ATTEMPTS_MAX));
    let generation = tenth(u64::from(u32::MAX) - 1);
    let (high, low) = (
        budgets(u32::try_from(attempts).unwrap(), generation),
        budgets(u32::try_from(attempts - 1).unwrap(), generation - 1),
    );
    assert_eq!(
        twin(high.attempts, low.attempts),
        controls::budget_attempts()
    );
    assert_eq!(
        twin(high.generation, low.generation),
        controls::budget_generation()
    );
    let refusals = |error: Option<crate::failover::report::ReportError>, kind: Refused| {
        let mut memory = Memory::default();
        let at = REFUSED.iter().position(|r| *r == kind).unwrap();
        let first = Tick {
            status: survey::zone(Some(0)),
            hosts: Vec::new(),
            shards: Vec::new(),
            store,
            memory: &mut memory,
            now_us: 5,
        }
        .part();
        if let Some(error) = error {
            memory.events.refused(error);
        }
        let second = Tick {
            status: survey::zone(Some(0)),
            hosts: Vec::new(),
            shards: Vec::new(),
            store,
            memory: &mut memory,
            now_us: 5,
        }
        .part();
        [first.events.refused[at], second.events.refused[at]]
    };
    use crate::failover::report::ReportError;
    assert_eq!(
        twin(
            refusals(Some(ReportError::Tag), Refused::Tag),
            refusals(None, Refused::Tag)
        ),
        controls::report_forged()
    );
    let schema = Some(ReportError::Schema { found: 2 });
    assert_eq!(
        twin(
            refusals(schema, Refused::Schema),
            refusals(None, Refused::Schema)
        ),
        controls::report_schema()
    );
    assert_eq!(
        twin(
            refusals(Some(ReportError::Flag), Refused::Flag),
            refusals(None, Refused::Flag)
        ),
        controls::report_label()
    );
    let stale = |serving| {
        let mut entry = super::controls::owner();
        entry.serving = Some(serving);
        let mut report = crate::failover::standbys::tests::report_of(
            crate::failover::sim::host(12),
            crate::failover::report::Gauge::Unavailable,
            crate::failover::report::Gauge::Unavailable,
        );
        report.entries = vec![entry];
        let hosts = vec![
            (survey::view(11, HostEvidence::Live, None), false),
            (survey::view(12, HostEvidence::Live, Some(report)), false),
        ];
        let records = survey::records(|r| r.record.attempts = 2);
        let mut memory = Memory::default();
        let mut tick = |now_us| {
            Tick {
                status: survey::zone(Some(0)),
                hosts: hosts.clone(),
                shards: vec![(protected, Some(records.clone()))],
                store,
                memory: &mut memory,
                now_us,
            }
            .part()
        };
        let first = tick(5).stale_serving;
        assert_eq!(
            first, 0,
            "a stale entry counts once it outlasts the fresh window"
        );
        tick(6 + FRESH_US).stale_serving
    };
    use crate::failover::serving::State;
    assert_eq!(
        twin(stale(State::Serving), stale(State::Withdrawn)),
        controls::stale_serving()
    );
    let alarm = |alarm| StoreState::of(alarm, &crate::storage::store::Tally::default()).alarm;
    let clear = client(&seeded()).alarm();
    assert_eq!(
        twin(alarm(regressed()), alarm(clear)),
        controls::store_regression_reconciler()
    );
    assert_eq!(
        twin(alarm(moved()), alarm(clear)),
        controls::store_instance_change_reconciler()
    );
}

/// `budget-lsn` fires when the zone's maximum shard chain end reaches `ceil(9 * (LSN_LIMIT + 1) / 10)`, and stays
/// silent one LSN below. Each shard's cut and certified end lie below its reserved end, which the row reads.
#[test]
fn the_records_next_lsn_gives_the_lsn_budget_row() {
    use crate::failover::records::{NamedCheckpoint, Record};
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::status::ShardState;
    let edge = ((crate::storage::LSN_LIMIT + 1) * 9).div_ceil(10);
    let shard_at = |number: u32, end: u64| {
        let records = survey::records(|r| {
            r.record.shard = crate::net::ownership::Shard::new(number).unwrap();
            let generation = u32::try_from(r.record.generation.get()).unwrap();
            let session = crate::net::ownership::session_of(generation, 2);
            r.record.checkpoint = Some(NamedCheckpoint {
                slot: 0,
                session,
                capture: 1,
                units: 1,
            });
            r.record.cut = end - 8;
            r.record.ancestry = Ancestry::new(&[Suffix {
                session,
                start: end - 8,
                certified: end - 8,
                end,
            }])
            .unwrap();
        });
        let record = &records.record;
        assert_eq!(ShardRecord::decode(&record.encode()).as_ref(), Ok(record));
        let mut row = survey::row(ShardState::Protected, None, false);
        row.shard = record.shard;
        (row, Some(records))
    };
    let built = |store: bool, shards| {
        let mut memory = Memory::default();
        let mut status = survey::zone(Some(0));
        status.complete.store = store;
        if !store {
            status.unnamed = None;
        }
        Tick {
            status,
            hosts: vec![(survey::view(11, HostEvidence::Live, None), false)],
            shards,
            store: (
                crate::storage::store::Alarm::Clear,
                crate::storage::store::Tally::default(),
            ),
            memory: &mut memory,
            now_us: 5,
        }
        .part()
    };
    let part = |ends: &[u64]| {
        let shards = ends.iter().zip(1..);
        built(
            true,
            shards.map(|(&end, number)| shard_at(number, end)).collect(),
        )
    };
    let (fault, clean) = (part(&[edge - 1_000, edge]), part(&[edge - 1_000, edge - 1]));
    assert_eq!(
        twin(fault.budgets.lsn, clean.budgets.lsn),
        controls::budget_lsn()
    );
    let fired = |parts: &[ZonePart]| super::fired_on_parts("budget-lsn", parts);
    assert_eq!(fired(std::slice::from_ref(&fault)), 1, "at the edge");
    assert_eq!(fired(std::slice::from_ref(&clean)), 0, "one LSN below");
    let unread = part(&[]);
    assert_eq!(
        unread.budgets.lsn,
        crate::failover::report::Members::Unavailable,
        "a tick that read no record reads the budget unavailable"
    );
    assert_eq!(
        fired(std::slice::from_ref(&unread)),
        0,
        "an unavailable budget leaves the row silent"
    );
    let budgets = fault.budgets;
    let again = [fault.clone(), unread, fault.clone(), clean, fault];
    assert_eq!(
        fired(&again),
        3,
        "an unavailable tick and a tick below the edge each end a run"
    );
    let store_down = crate::failover::zone_loop::observe::Source::Store(StoreError::Unavailable);
    let blocked = crate::failover::zone_loop::status::Blocker::StoreUnavailable;
    let mut failed = survey::row(ShardState::Unobserved(store_down), Some(blocked), false);
    failed.shard = crate::net::ownership::Shard::new(2).unwrap();
    let (row, read) = shard_at(1, edge);
    let read = read.map(|mut records| {
        records.judgement.complete = false;
        records
    });
    let partial = built(false, vec![(row, read), (failed, None)]);
    assert!(!partial.flags.store, "the tick's store flag reads false");
    assert_eq!(
        (
            partial.blockers[blocked.position()],
            partial.unnamed_volumes
        ),
        (1, None),
        "the failed shard read is counted as its blocker and leaves the unnamed count unavailable"
    );
    assert_eq!(
        partial.budgets, budgets,
        "a shard read at the edge beside a shard whose read failed keeps its three budgets"
    );
    assert_eq!(
        partial.budgets.lsn,
        controls::budget_lsn().fault,
        "a shard read at the edge beside a shard whose read failed keeps its next LSN"
    );
    assert_eq!(
        fired(std::slice::from_ref(&partial)),
        1,
        "a tick at the edge whose store flag reads false raises the row"
    );
    let limit = crate::storage::LSN_LIMIT + 1;
    let (row, read) = shard_at(1, limit);
    let read = read.map(|mut records| {
        let last = records.record.ancestry.as_slice()[0];
        let past = Suffix {
            end: limit + 8,
            ..last
        };
        records.record.ancestry = Ancestry::new(&[past]).unwrap();
        records
    });
    let past = built(true, vec![(row, read)]);
    assert_eq!(
        past.budgets.lsn,
        crate::failover::report::Members::Known {
            used: (1 << 48) - 1,
            limit: (1 << 48) - 1
        },
        "a chain that ends past the limit reads the limit"
    );
    assert_eq!(
        fired(std::slice::from_ref(&past)),
        1,
        "a chain that ends past the limit raises the row"
    );
    let (row, read) = shard_at(1, (1 << 32) + 8);
    let crossed = built(true, vec![(row, read)]);
    assert_eq!(
        crossed.budgets.lsn,
        crate::failover::report::Members::Known {
            used: (1 << 32) + 8,
            limit: (1 << 48) - 1
        },
        "a chain that ends past 2^32 - 1 reads its own next LSN"
    );
    assert_eq!(
        fired(std::slice::from_ref(&crossed)),
        0,
        "a chain that ends just past 2^32 - 1 stands below nine tenths of the limit"
    );
}

/// `store-unknown-rate-reconciler`: three writes whose replies the store double loses raise the reconciler client's
/// unknown tally, which the status reads, to the row's count; two leave it one short.
#[test]
fn lost_write_replies_give_the_reconciler_unknown_rate() {
    use crate::failover::report::status::StoreState;
    let catalog = super::catalog();
    let row = super::row(&catalog, "store-unknown-rate-reconciler");
    let count = row["condition"]["at_least"].as_u64().unwrap();
    let unknown = |writes| {
        let (alarm, tally) = lost_replies(writes);
        StoreState::of(alarm, &tally).outcomes[0]
    };
    for (fault, writes) in [(true, count), (false, count - 1)] {
        let name = if fault {
            "store_unknown_rate_reconciler"
        } else {
            "store_unknown_rate_reconciler.clean"
        };
        let history = controls::history(&row, name);
        let controls::Step::Status(parts) = history.last().unwrap() else {
            panic!("a status row")
        };
        assert_eq!(parts[0].store.outcomes[0], unknown(writes), "fault {fault}");
    }
}

/// `hold-recorded-holder` under the lineage arm: a handoff target's restart whose Register fails after its own bump
/// reads kind `lineage` with check `recorded-holder`, the held refusal the row names, and a completed restart reads
/// the clean value. The row's `entries.recovery.kind` filter keeps a restart's plain recorded-holder hold, kind
/// `restart`, out of it.
#[test]
fn a_failed_step_of_the_lineage_arm_gives_the_recorded_holder_row() {
    let handed = crate::failover::takeover::tests::lineage_on(
        restart_tests::volume_id(),
        (restart_tests::standby_host(), restart_tests::standby_pair()),
        &[(restart_tests::host(), restart_tests::own())],
    );
    let store = restart_tests::store(shard_record(5), handed);
    let mut card = Card::new();
    card.entries = vec![restart_tests::holder(restart_tests::standby_pair(), 1)];
    card.fault = Some(restart_tests::Fault::Register(0x83));
    let refused = restart_tests::restart()
        .run(&mut client(&store), &sample(), &mut card)
        .unwrap_err();
    assert!(matches!(refused.check, Check::Lineage(_)), "{refused:?}");
    let completed = {
        let store = restart_tests::store(shard_record(4), restart_tests::volume_record());
        restart_tests::restart()
            .run(&mut client(&store), &sample(), &mut Card::new())
            .unwrap();
        reported(RecoveryKind::Restart, None)
    };
    let fault = reported(RecoveryKind::Restart, Some(&refused));
    assert_eq!(fault.kind, Some(RecoveryKind::Lineage));
    assert_eq!(twin(fault, completed), controls::hold_recorded_holder());
}

/// `withdrawn-unverified`: the serving machine's lapsed-deferral cause reads the `unverified` withdrawal label, and a
/// serving owner reads none.
#[test]
fn a_lapsed_deferral_gives_the_unverified_withdrawal_row() {
    let fault = Some(Withdrawal::from(serving::Cause::Unverified));
    assert_eq!(twin(fault, None), controls::withdrawn_unverified());
}

/// `withdrawn-regression`: the two causes for which a coverage page withdraws the serving machine read the row's label
/// and the label of its clean twin.
#[test]
fn a_coverage_page_s_two_causes_give_the_withdrawn_regression_row() {
    let fault = Some(Withdrawal::from(serving::Cause::Regression));
    let newer = serving::Cause::NewerFence { page: 0, fence: 9 };
    let clean = Some(Withdrawal::from(newer));
    assert_eq!(twin(fault, clean), controls::withdrawn_regression());
}

/// `owner-attach-ended`, `fresh-held-zone-host`, `fresh-held-operator` and `warm-up-unended`: the status builder
/// counts a shard whose record names an owner whose attach of the active volume reads ended, and carries the survey's
/// zone host, operator and warm-up holds; the clean inputs read zero and the holds clear.
#[test]
fn the_status_builder_gives_the_owner_ended_and_held_fresh_rows() {
    use crate::failover::records::{ERA, EventKind};
    use crate::failover::zone_loop::evidence::HostEvidence;
    use crate::failover::zone_loop::status::ShardState;
    let store = (
        crate::storage::store::Alarm::Clear,
        crate::storage::store::Tally::default(),
    );
    let part = |status, shards| {
        let mut memory = Memory::default();
        let hosts = vec![(survey::view(11, HostEvidence::Live, None), false)];
        Tick {
            status,
            hosts,
            shards,
            store,
            memory: &mut memory,
            now_us: 5,
        }
        .part()
    };
    let attached = survey::records(|records| {
        records.record.active = records.active.volume;
        records
            .active
            .push(EventKind::Attach, records.record.owner, ERA);
    });
    let mut ended = attached.clone();
    ended.active.push(EventKind::Ended, ended.record.owner, ERA);
    let row = survey::row(ShardState::Protected, None, false);
    let owners = |records| part(survey::zone(Some(1)), vec![(row, Some(records))]).owners_ended;
    let mut elsewhere = ended.clone();
    elsewhere.record.active = crate::failover::records::VolumeId::new("vol-0f").unwrap();
    assert_ne!(elsewhere.record.active, elsewhere.active.volume);
    assert_eq!(
        owners(elsewhere),
        0,
        "an ended attach on a volume the record does not name active"
    );
    assert_eq!(
        twin(owners(ended), owners(attached)),
        controls::owner_attach_ended()
    );
    let held = |zone_host: bool, operator: bool| {
        let mut status = survey::zone(Some(0));
        status.holds.zone_host = zone_host;
        status.holds.operator = operator;
        let flags = part(status, Vec::new()).flags;
        (flags.zone_host, flags.operator)
    };
    assert_eq!(
        twin(held(true, false).0, held(false, false).0),
        controls::fresh_held_zone_host()
    );
    assert_eq!(
        twin(held(false, true).1, held(false, false).1),
        controls::fresh_held_operator()
    );
    let warm = |warm_up: bool| {
        let mut status = survey::zone(Some(0));
        status.holds.warm_up = warm_up;
        part(status, Vec::new()).flags.warm_up
    };
    assert_eq!(twin(warm(true), warm(false)), controls::warm_up_unended());
}

/// `wave-halted`: the builder carries the deploy gate's state and reason as the loop's last deploy phase left them,
/// so a gate halted past its progress bound reads `halted` and a verifying gate the clean value.
#[test]
fn the_status_builder_gives_the_wave_halted_row() {
    use crate::failover::rollout::{GateReading, Reason, State};
    let gate = |state, reason| {
        let mut status = survey::zone(Some(0));
        status.gate = Some(GateReading {
            state,
            reason,
            hold_alarm: false,
            unreleased: 0,
            transfers: 0,
            moves: 0,
            rebuilt: true,
            halt: None,
            abandoned: Vec::new(),
            abandoned_omitted: 0,
            abandoned_rows: 0,
            release: None,
        });
        let bounds = crate::failover::bounds::Bounds::new(8, 2, 100, 10, 20, 5).unwrap();
        let tally = crate::storage::store::Tally::default();
        let clock = crate::failover::report::status::Clock {
            now_us: 5,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let mut memory = Memory::default();
        let builder = Builder::new(
            (crate::failover::standbys::Zone(1), &status),
            std::iter::empty(),
            &mut memory,
            &bounds,
            (crate::storage::store::Alarm::Clear, &tally),
            clock,
        );
        let part = builder.finish();
        (part.gate_state.unwrap(), part.gate_reason)
    };
    let halted = gate(State::Halted, Some(Reason::ProgressUnverified));
    let verifying = gate(State::Verifying, None);
    assert_eq!(twin(halted, verifying), controls::wave_halted());
}

#[test]
fn the_status_builder_gives_the_wave_held_row() {
    use crate::failover::rollout::{GateReading, Reason, State};
    let alarm = |hold_alarm| {
        let mut status = survey::zone(Some(0));
        status.gate = Some(GateReading {
            state: State::Held,
            reason: Some(Reason::Authorization),
            hold_alarm,
            unreleased: 0,
            transfers: 0,
            moves: 0,
            rebuilt: true,
            halt: None,
            abandoned: Vec::new(),
            abandoned_omitted: 0,
            abandoned_rows: 0,
            release: None,
        });
        let bounds = crate::failover::bounds::Bounds::new(8, 2, 100, 10, 20, 5).unwrap();
        let tally = crate::storage::store::Tally::default();
        let clock = crate::failover::report::status::Clock {
            now_us: 5,
            fresh_us: FRESH_US,
            stuck_us: STUCK_US,
        };
        let mut memory = Memory::default();
        let builder = Builder::new(
            (crate::failover::standbys::Zone(1), &status),
            std::iter::empty(),
            &mut memory,
            &bounds,
            (crate::storage::store::Alarm::Clear, &tally),
            clock,
        );
        builder.finish().gate_hold_alarm
    };
    assert_eq!(twin(alarm(true), alarm(false)), controls::wave_held());
}

/// `owner-ended-fault` and `metadata-unsupported`: the labels the report derives give each row's control pair. An
/// incarnation that ended on a fault reads the label `fault` and one that ended for a rerun the clean twin's, and
/// an attach that found a block of another encoding version, which this build reads as foreign, reads
/// `unsupported` where one that opened reads the clean twin's. A request to retire reads `retire`, the value
/// `retirement-parked-fresh` names. The label is the exit of the owner's last incarnation, and the next
/// incarnation carries it on every status it publishes, so the entry that reads `fault` beside phase `serving` is
/// the successor's: `owner-ended-fault` reads the label and no phase, fires once on that serving entry however
/// many reports hold it, and stays silent on the successor of a rerun.
#[test]
fn an_incarnation_s_exit_and_the_attach_s_outcome_give_the_owner_state_rows() {
    use crate::failover::report::{Ended, Metadata, Phase, VolumeEntry};
    use crate::host::{Exit, Rerun};
    use crate::storage::{MetadataOutcome, Slot};
    let label = |exit: &Exit| Some(Ended::from(exit));
    let fault = label(&Exit::Fault("a refused root area".to_owned()));
    let rerun = label(&Exit::Rerun(Rerun::Unwound));
    assert_eq!(twin(fault, rerun), controls::owner_ended_fault());
    let ended = |ended| VolumeEntry {
        ended,
        phase: Some(Phase::Serving),
        ..controls::owner()
    };
    assert_eq!(
        super::fired_on_entries("owner-ended-fault", &[ended(fault); 3]),
        1,
        "the serving successor of a faulted incarnation"
    );
    assert_eq!(
        super::fired_on_entries("owner-ended-fault", &[ended(rerun); 3]),
        0
    );
    let request = Exit::Retire(crate::failover::retire::Target::of(&shard_record(4)));
    assert_eq!(
        super::signal_on_entry("retirement-parked-fresh", ended(label(&request))),
        serde_json::json!("retire")
    );
    let refused = MetadataOutcome::Unsupported {
        slot: Slot::A,
        version: 0x8003,
    };
    let metadata = |outcome: &MetadataOutcome| Some(Metadata::from(outcome));
    assert_eq!(
        twin(metadata(&refused), metadata(&MetadataOutcome::Open)),
        controls::metadata_unsupported()
    );
}

#[test]
fn the_recovery_report_gives_the_two_disputed_rows() {
    use crate::storage::checkpoint::UnitDamage;
    let mut report = RecoveryReport {
        held_units: 48,
        ..RecoveryReport::default()
    };
    report.warm.installed = 12;
    let mut unit = report;
    unit.warm.unread_units = 1;
    unit.warm.first_damage = Some(UnitDamage::Unread { unit: 3 });
    let failed = Retention::of(&unit);
    unit.warm.disputed_units = 1;
    assert_eq!(
        twin(Some(Retention::of(&unit)), Some(failed)),
        controls::unit_disputed()
    );
    let mut block = report;
    block.warm.suffix_unread = 1;
    let failed = Retention::of(&block);
    block.warm.disputed_blocks = 1;
    assert_eq!(
        twin(Some(Retention::of(&block)), Some(failed)),
        controls::block_disputed()
    );
}

#[test]
fn the_owner_s_drops_under_version_give_the_frames_row() {
    use crate::net::{DropReason, OwnerReport};
    let counted = |lone: u64, packed: u64| {
        let mut report = OwnerReport::default();
        report.dropped_by[DropReason::Version as usize] = lone;
        report.packed_dropped_by[DropReason::Version as usize] = packed;
        report.other_version_frames()
    };
    assert_eq!(
        twin(
            [counted(2, 1), counted(2, 2)],
            [counted(2, 1), counted(2, 1)]
        ),
        controls::frames_other_version()
    );
}

#[test]
fn the_volume_s_command_errors_give_the_two_failed_rows_and_stand_at_254() {
    use crate::failover::report::command_errors;
    let counted = |errors: [u64; 2]| errors.map(command_errors);
    let rows = twin(counted([0, 1]), counted([0, 0]));
    assert_eq!(rows, controls::read_failed_byte());
    assert_eq!(rows, controls::write_failed_byte());
    let most = [253, 254, 255, 256, u64::MAX].map(command_errors);
    assert_eq!(most, [253, 254, 254, 254, 254]);
}

#[test]
fn the_wide_count_of_a_volume_s_counter_gives_the_three_wide_rows_and_stands_at_4_294_967_294() {
    use crate::failover::report::wide_count;
    let counted = |counts: [u64; 2]| counts.map(wide_count);
    let rows = twin(counted([0, 1]), counted([0, 0]));
    assert_eq!(rows, controls::read_failed());
    assert_eq!(rows, controls::write_failed());
    assert_eq!(rows, controls::holds_refused());
    let most = [255, 4_294_967_293, 4_294_967_294, 4_294_967_295, u64::MAX].map(wide_count);
    assert_eq!(
        most,
        [
            255,
            4_294_967_293,
            4_294_967_294,
            4_294_967_294,
            4_294_967_294
        ]
    );
}

#[test]
fn a_domain_whose_free_slots_stand_at_their_floor_gives_the_slot_bound_row() {
    use crate::failover::report::Holdings;
    use crate::storage::DomainReport;
    let read = crate::storage::owner_fixture::storage(8).domain_report();
    let held = |free_slots: usize, free_units: u64| {
        Holdings::of(&DomainReport {
            members: 131_008,
            free_slots,
            min_free_slots: 64,
            free_units,
            used_units: 1_000_000 - free_units,
            ..read.expect("a storage with watermarks")
        })
    };
    assert_eq!(
        twin(held(64, 100_000), held(64, 99_999)),
        controls::volume_slot_bound()
    );
    let floors = [0, 63, 64, 65].map(|free_slots| held(free_slots, 100_000).slots_floor);
    assert_eq!(floors, [Some(true), Some(true), Some(true), Some(false)]);
}

#[test]
fn the_cell_s_count_of_frames_of_another_link_version_gives_the_statuses_row() {
    let cell = crate::host::link::StatusCell::default();
    let counted = |frames: u64| {
        (0..frames).for_each(|_| cell.count_other_version());
        cell.take_other_version()
    };
    let first = counted(3);
    assert_eq!(
        twin([first, first + counted(1)], [first, first + counted(0)]),
        controls::statuses_other_version()
    );
}

#[test]
fn the_cell_s_run_of_starts_that_sent_no_status_gives_the_unstarted_row() {
    let ended = |starts: u32| {
        let cell = crate::host::link::StatusCell::default();
        (0..starts).for_each(|_| cell.start_ended_unsent());
        u64::from(cell.unstarted())
    };
    assert_eq!(twin(ended(3), ended(2)), controls::owner_unstarted());
}

#[derive(Clone, Copy)]
enum Period {
    Unsent(usize),
    Sent(usize),
    Quiet,
    Unknown,
    Boot,
}

fn unstarted_firings(periods: &[Period]) -> Vec<(usize, &'static str)> {
    use crate::host::agent::Inputs;
    use crate::host::agent::tests::{REPORT_US, agent, reader_key};
    use crate::host::link::StatusCell;
    let mut agent_of_boot = agent();
    let mut cells = [StatusCell::default(), StatusCell::default()];
    let mut reader = crate::failover::report::Reader::default();
    let mut elapsed = 0;
    let mut inputs = Vec::new();
    for (at, period) in periods.iter().enumerate() {
        match *period {
            Period::Unsent(owner) => cells[owner].start_ended_unsent(),
            Period::Sent(owner) => cells[owner].start_sent(),
            Period::Quiet | Period::Unknown => {}
            Period::Boot => {
                agent_of_boot = agent();
                cells = [StatusCell::default(), StatusCell::default()];
                elapsed = 0;
            }
        }
        let counted = cells.iter().filter(|cell| cell.unstarted()).count() as u64;
        let at_us = at as u64;
        let out = agent_of_boot.turn(
            elapsed,
            Inputs {
                unstarted_owners: (!matches!(period, Period::Unknown)).then_some(counted),
                wall_us: at_us + 1,
                ..Inputs::NONE
            },
        );
        elapsed += REPORT_US;
        let report = reader.accept(&out.report.expect("a report each period"), reader_key);
        inputs.push(super::Input::Record {
            at_us,
            source: "report",
            view: crate::failover::report::tests::view(&report.unwrap()),
        });
    }
    let row = super::row(&super::catalog(), "owner-unstarted");
    (super::evaluate(&row, &inputs, super::Deltas::ResetAware).iter())
        .map(|fired| (fired.at_us as usize, fired.severity))
        .collect()
}

#[test]
fn a_third_start_in_a_row_that_sent_no_status_tickets_its_host_and_a_boot_clears_it() {
    use Period::{Boot, Quiet, Sent, Unknown, Unsent};
    let ticket = |at: usize| (at, "ticket");
    assert_eq!(unstarted_firings(&[Unsent(0), Sent(0), Quiet]), []);
    assert_eq!(
        unstarted_firings(&[Unsent(0), Unsent(0), Sent(0), Quiet]),
        []
    );
    let refused = [Quiet, Unsent(0), Unsent(0), Unsent(0), Unsent(0), Unsent(0)];
    assert_eq!(unstarted_firings(&refused), [ticket(3)]);
    let booted = [
        Unsent(0),
        Unsent(0),
        Unsent(0),
        Boot,
        Quiet,
        Unsent(0),
        Unsent(0),
        Unsent(0),
    ];
    assert_eq!(unstarted_firings(&booted[..7]), [ticket(2)]);
    assert_eq!(unstarted_firings(&booted), [ticket(2), ticket(7)]);
    let second = [
        Unsent(0),
        Unsent(0),
        Unsent(0),
        Unsent(1),
        Unsent(1),
        Unsent(1),
        Quiet,
    ];
    assert_eq!(unstarted_firings(&second), [ticket(2), ticket(5)]);
    let again = [
        Unsent(0),
        Unsent(0),
        Unsent(0),
        Sent(0),
        Unsent(0),
        Unsent(0),
        Unsent(0),
    ];
    assert_eq!(unstarted_firings(&again), [ticket(2), ticket(6)]);
    let unknown = [Unsent(0), Unsent(0), Unknown, Unknown];
    assert_eq!(unstarted_firings(&unknown), []);
}
