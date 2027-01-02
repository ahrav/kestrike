//! Each conversion into the entry's labels and counts maps every source value to its own label or field.

use super::*;
use crate::failover::evidence::NotSole;
use crate::failover::records::VolumeId;
use crate::failover::report::VolumeEntry;
use crate::failover::report::tests::known;
use crate::net::ownership::Shard;
use crate::storage::store::Tally;

#[test]
fn every_alarm_hold_judgment_listing_and_damage_reads_its_own_label() {
    for (alarm, label) in [
        (Alarm::Clear, Watermark::Clear),
        (Alarm::Regression, Watermark::Regression),
        (Alarm::Checkpoint, Watermark::Checkpoint),
        (Alarm::Log, Watermark::Log),
        (Alarm::Namespace, Watermark::Namespace),
    ] {
        assert_eq!(Watermark::from(alarm), label);
    }
    for (hold, label) in [
        (HoldState::Clear, Hold::Clear),
        (HoldState::Held, Hold::Held),
        (HoldState::Pending, Hold::Pending),
        (HoldState::Superseded, Hold::Superseded),
    ] {
        assert_eq!(Hold::from(hold), label);
    }
    for (judgment, label) in [
        (RegistrantJudgment::Sole, Registrants::Sole),
        (RegistrantJudgment::Recorded, Registrants::Recorded),
        (RegistrantJudgment::Ended, Registrants::EndedRegistrant),
        (
            RegistrantJudgment::Refused(NotSole::ForeignRegistrant),
            Registrants::ForeignRegistrant,
        ),
        (
            RegistrantJudgment::Refused(NotSole::DuplicateOwnRecord),
            Registrants::DuplicateOwnRecord,
        ),
    ] {
        assert_eq!(Registrants::from(judgment), label);
    }
    for (checked, label) in [
        (Ok(()), Enumeration::Matches),
        (Err(Mismatch::Foreign("i-0f".into())), Enumeration::Foreign),
        (Err(Mismatch::Duplicate), Enumeration::Duplicate),
        (Err(Mismatch::Missing), Enumeration::Missing),
    ] {
        assert_eq!(Enumeration::from(&checked), label);
    }
    let header = crate::storage::HeaderMismatch::Magic { found: 0 };
    for (damage, label) in [
        (
            UnitDamage::Header {
                unit: 1,
                mismatch: header,
            },
            Damage::Header,
        ),
        (UnitDamage::Chunk { unit: 1 }, Damage::Chunk),
        (UnitDamage::Content { unit: 1 }, Damage::Content),
        (
            UnitDamage::Units {
                recorded: 1,
                named: 2,
            },
            Damage::Units,
        ),
        (UnitDamage::Unread { unit: 1 }, Damage::Unread),
    ] {
        assert_eq!(Damage::from(&damage), label);
    }
}

/// Each outcome sums over the record classes into its own count: a tally of two unknown creates over two classes,
/// five unavailable reads over five, three refused creates over two and one failed log write reads those totals, and
/// a fresh tally reads zero of each.
#[test]
fn the_store_counts_sum_each_outcome_over_its_classes() {
    assert_eq!(
        StoreOutcomes::from(crate::storage::store::tally_tests::distinct()),
        StoreOutcomes {
            unknown: Some(2),
            unavailable: Some(5),
            refused: Some(3),
            log: Some(1),
        }
    );
    let zero = Some(0);
    assert_eq!(
        StoreOutcomes::from(Tally::default()),
        StoreOutcomes {
            unknown: zero,
            unavailable: zero,
            refused: zero,
            log: zero,
        }
    );
}

/// The backlog reads its blocks of the queue bound and its age in whole microseconds, 0 when every block is durable
/// and unavailable when the clock sample failed.
#[test]
fn the_backlog_reads_blocks_of_the_bound_and_its_age_in_microseconds() {
    let backlog = |blocks, age_ns| {
        Backlog::from(SuffixBacklog {
            blocks,
            limit: 4,
            age_ns,
        })
    };
    assert_eq!(
        backlog(2, Some(5_500)),
        Backlog {
            blocks: known(2, 4),
            flush_lag_us: Some(5),
        }
    );
    assert_eq!(backlog(0, Some(0)).flush_lag_us, Some(0));
    assert_eq!(
        backlog(5, Some(5_500)),
        Backlog {
            blocks: Gauge::Unavailable,
            flush_lag_us: Some(5),
        },
        "a count past the bound reads the gauge unavailable and keeps the lag"
    );
    assert_eq!(
        backlog(1, None),
        Backlog {
            blocks: known(1, 4),
            flush_lag_us: None,
        },
        "a failed clock sample loses only the lag"
    );
}

/// A backlog with no block reads no positive lag, whatever age its source carries, and the entry it fills encodes: a
/// positive age beside no block contradicts the source's own rule that such a backlog's age is 0, so the lag reads
/// unavailable for 1,999 ns and for 999 ns, which rounds to 0 µs, beside a known count of 0 of 4 and beside a count
/// the gauge cannot read; an age of 0 reads 0 µs and an age the clock could not sample reads unavailable.
#[test]
fn a_known_empty_backlog_reads_no_positive_lag_and_encodes() {
    for (limit, age_ns, lag, blocks) in [
        (4, Some(1_999), None, known(0, 4)),
        (4, Some(999), None, known(0, 4)),
        (4, Some(0), Some(0), known(0, 4)),
        (4, None, None, known(0, 4)),
        (0, Some(1_999), None, Gauge::Unavailable),
    ] {
        let suffix = Backlog::from(SuffixBacklog {
            blocks: 0,
            limit,
            age_ns,
        });
        assert_eq!(
            suffix,
            Backlog {
                blocks,
                flush_lag_us: lag,
            },
            "an empty backlog of {limit} aged {age_ns:?} ns"
        );
        let entry = VolumeEntry {
            suffix,
            ..VolumeEntry::unobserved(VolumeId::new("vol-0a").unwrap(), Shard::new(1).unwrap())
        };
        assert_eq!(
            entry.encode().map(|_| ()),
            Ok(()),
            "an empty backlog of {limit} aged {age_ns:?} ns encodes"
        );
    }
}

/// Each recovery time counts from the start of initialization to its own milestone: a report whose attach first
/// ticked at 1,000 reads each milestone's own distance, live at the transition into live among transitions before and
/// after it, a restored attach's retained readiness at its live time, a milestone not yet reached reads unavailable,
/// a milestone out of the recorder's order reads unavailable, and a report with no initialization start reads every
/// time unavailable.
#[test]
fn the_recovery_times_count_each_milestone_from_the_first_tick() {
    use crate::storage::Readiness;
    use crate::storage::Transition;
    let mut report = RecoveryReport::default();
    assert_eq!(RecoveryTimes::of(&report), RecoveryTimes::UNAVAILABLE);
    let phase = |report: &mut RecoveryReport, phase: RecoveryPhase, start, end| {
        let entry = &mut report.phases[phase as usize];
        (entry.start, entry.end) = (Some(start), end);
    };
    phase(
        &mut report,
        RecoveryPhase::Initialization,
        1_000,
        Some(1_300),
    );
    assert_eq!(
        RecoveryTimes::of(&report),
        RecoveryTimes {
            loaded_us: Some(300),
            ..RecoveryTimes::UNAVAILABLE
        },
        "only the load ended"
    );
    let transition = |from, to, at| Some(Transition { from, to, at });
    report.transitions[..3].copy_from_slice(&[
        transition(Readiness::Loaded, Readiness::Replaying, 1_400),
        transition(Readiness::Replaying, Readiness::Live, 1_700),
        transition(Readiness::Live, Readiness::Withheld, 2_600),
    ]);
    phase(&mut report, RecoveryPhase::Replay, 1_400, Some(1_700));
    phase(
        &mut report,
        RecoveryPhase::RetainedReadiness,
        1_700,
        Some(1_700),
    );
    phase(&mut report, RecoveryPhase::FirstSafeHit, 1_900, Some(1_950));
    phase(&mut report, RecoveryPhase::FillReadiness, 2_400, None);
    assert_eq!(
        RecoveryTimes::of(&report),
        RecoveryTimes {
            loaded_us: Some(300),
            live_us: Some(700),
            first_hit_us: Some(900),
            retained_us: Some(700),
            fill_us: Some(1_400),
        }
    );
    // A backward clock step put live and retained readiness before the load's end and the first hit before live:
    // each milestone out of order reads unavailable, and the rest keep their distances.
    let mut stepped = report;
    stepped.transitions[1] = transition(Readiness::Replaying, Readiness::Live, 1_200);
    phase(
        &mut stepped,
        RecoveryPhase::RetainedReadiness,
        1_200,
        Some(1_200),
    );
    assert_eq!(
        RecoveryTimes::of(&stepped),
        RecoveryTimes {
            loaded_us: Some(300),
            first_hit_us: Some(900),
            fill_us: Some(1_400),
            ..RecoveryTimes::UNAVAILABLE
        }
    );
    phase(
        &mut stepped,
        RecoveryPhase::FirstSafeHit,
        1_250,
        Some(1_250),
    );
    phase(&mut stepped, RecoveryPhase::FillReadiness, 1_280, None);
    assert_eq!(
        RecoveryTimes::of(&stepped),
        RecoveryTimes {
            loaded_us: Some(300),
            ..RecoveryTimes::UNAVAILABLE
        },
        "a first hit and a fill before the load's end, with live out of order"
    );
    // Each of the next rows moves one milestone out of order on the full report and leaves the rest in place.
    let full = RecoveryTimes::of(&report);
    let mut unequal = report;
    phase(
        &mut unequal,
        RecoveryPhase::RetainedReadiness,
        1_800,
        Some(1_800),
    );
    assert_eq!(
        RecoveryTimes::of(&unequal),
        RecoveryTimes {
            retained_us: None,
            ..full
        },
        "retained readiness after live"
    );
    let mut early_fill = report;
    phase(&mut early_fill, RecoveryPhase::FillReadiness, 1_500, None);
    assert_eq!(
        RecoveryTimes::of(&early_fill),
        RecoveryTimes {
            fill_us: None,
            ..full
        },
        "a fill after the load's end and before live"
    );
    let mut below = report;
    phase(&mut below, RecoveryPhase::Initialization, 1_000, Some(900));
    assert_eq!(
        RecoveryTimes::of(&below),
        RecoveryTimes {
            loaded_us: None,
            ..full
        },
        "a load's end before its first tick"
    );
    phase(&mut report, RecoveryPhase::FirstSafeHit, 1_600, Some(1_600));
    assert_eq!(
        RecoveryTimes::of(&report).first_hit_us,
        None,
        "a first hit before live"
    );
}

/// Retained readiness is the live time of an attach that reached live over restored bindings, so it reads
/// unavailable while live does: a report whose retained readiness started at 1,700 reads it unavailable with no
/// transition into live, with a transition into live at 1,200 that the load's end at 1,300 leaves out of order, and
/// with a transition into live at 1,800; a first hit and a fill between the load's end and that retained readiness
/// keep their distances while live reads unavailable, and each entry encodes, a codec entry that carries retained
/// readiness with no live time included.
#[test]
fn retained_readiness_reads_unavailable_while_live_does() {
    use crate::storage::Readiness;
    use crate::storage::Transition;
    let mut report = RecoveryReport::default();
    let phase = |report: &mut RecoveryReport, phase: RecoveryPhase, start, end| {
        let entry = &mut report.phases[phase as usize];
        (entry.start, entry.end) = (Some(start), end);
    };
    phase(
        &mut report,
        RecoveryPhase::Initialization,
        1_000,
        Some(1_300),
    );
    phase(
        &mut report,
        RecoveryPhase::RetainedReadiness,
        1_700,
        Some(1_700),
    );
    let loaded = RecoveryTimes {
        loaded_us: Some(300),
        ..RecoveryTimes::UNAVAILABLE
    };
    assert_eq!(
        RecoveryTimes::of(&report),
        loaded,
        "no transition into live"
    );
    report.transitions[0] = Some(Transition {
        from: Readiness::Replaying,
        to: Readiness::Live,
        at: 1_200,
    });
    assert_eq!(
        RecoveryTimes::of(&report),
        loaded,
        "a transition into live before the load's end"
    );
    let encodes = |times: RecoveryTimes| {
        let entry = VolumeEntry {
            times,
            ..VolumeEntry::unobserved(VolumeId::new("vol-0a").unwrap(), Shard::new(1).unwrap())
        };
        entry.encode().map(|bytes| VolumeEntry::decode(&bytes))
    };
    phase(&mut report, RecoveryPhase::FirstSafeHit, 1_500, Some(1_500));
    phase(&mut report, RecoveryPhase::FillReadiness, 1_600, None);
    let before_live = RecoveryTimes {
        first_hit_us: Some(500),
        fill_us: Some(600),
        ..loaded
    };
    assert_eq!(
        RecoveryTimes::of(&report),
        before_live,
        "a first hit and a fill before the retained readiness, live out of order"
    );
    assert!(matches!(encodes(before_live), Ok(Ok(entry)) if entry.times == before_live));
    report.transitions[0] = Some(Transition {
        from: Readiness::Replaying,
        to: Readiness::Live,
        at: 1_800,
    });
    let late_live = RecoveryTimes {
        live_us: Some(800),
        ..loaded
    };
    assert_eq!(
        RecoveryTimes::of(&report),
        late_live,
        "a transition into live after the retained readiness, the first hit and the fill before it"
    );
    assert!(matches!(encodes(late_live), Ok(Ok(entry)) if entry.times == late_live));
    let retained_alone = RecoveryTimes {
        retained_us: Some(700),
        ..loaded
    };
    assert!(
        matches!(encodes(retained_alone), Ok(Ok(entry)) if entry.times == retained_alone),
        "the codec carries retained readiness with no live time"
    );
}

/// The retention account copies each loss count of the warm report into its own field and the allocator's held
/// units beside them.
#[test]
fn the_retention_account_reads_each_loss_count_in_its_own_field() {
    let mut report = RecoveryReport {
        held_units: 7,
        ..RecoveryReport::default()
    };
    let warm = &mut report.warm;
    warm.failed_units = 1;
    warm.unread_units = 2;
    warm.disputed_units = 12;
    warm.disputed_blocks = 13;
    warm.first_damage = Some(UnitDamage::Chunk { unit: 3 });
    warm.suffix_damage = 4;
    warm.suffix_tails = 5;
    warm.suffix_dropped = 6;
    warm.suffix_unread = 8;
    warm.suffix_wide = 15;
    warm.slot_superseded = 9;
    warm.slot_withheld = 10;
    warm.installed = 41;
    warm.omitted = 11;
    warm.expired = 14;
    assert_eq!(
        Retention::of(&report),
        Retention {
            first_damage: Some(Damage::Chunk),
            installed: Some(41),
            omitted: Some(11),
            expired: Some(14),
            held_units: 7,
            failed_units: 1,
            unread_units: 2,
            disputed_units: Some(12),
            disputed_blocks: Some(13),
            suffix_damage: 4,
            suffix_tails: 5,
            suffix_dropped: 6,
            suffix_unread: 8,
            suffix_wide: Some(15),
            slot_superseded: 9,
            slot_withheld: 10,
        }
    );
}

#[test]
fn the_retention_account_reads_the_omitted_and_the_expired_entries_apart_and_expired_stops_at_4_294_967_294()
 {
    let rows: [(u64, u64, u32); 6] = [
        (0, 0, 0),
        (11, 12, 12),
        (0, 5, 5),
        (7, 0, 0),
        (u64::MAX, 4_294_967_294, 4_294_967_294),
        (3, 4_294_967_295, 4_294_967_294),
    ];
    for (omitted, expired, sealed) in rows {
        let mut report = RecoveryReport::default();
        (report.warm.omitted, report.warm.expired) = (omitted, expired);
        let account = Retention::of(&report);
        assert_eq!(
            (account.omitted, account.expired),
            (Some(omitted), Some(u64::from(sealed))),
            "{omitted} and {expired}"
        );
    }
    let mut report = RecoveryReport::default();
    report.warm.expired = u64::MAX;
    assert_eq!(Retention::of(&report).expired, Some(4_294_967_294));
}

/// A read defect is a header or chunk mismatch, and a first extent's key mismatch, which the owner answers missing,
/// counts among the header mismatches: with five header mismatches, two of them a first extent's key mismatch, and
/// three chunk mismatches, eight reads count, beside reads that ended short, cancelled, timed out, failed at the
/// device or complete, which count none. No other count of the report's commands counts either: the read commands
/// submitted, refused, done, waited, ahead, quarantined and stale, the bytes validated and the write and metadata
/// commands, a failed metadata command among them, each stand above zero, so a count that took one of them in or
/// out would not read eight. Two header mismatches that are both a first extent's key mismatch, another key's
/// record at the extent, a read that the device answered from another extent or a fingerprint's collision alike,
/// count two. The failed read commands and the quarantined commands hold values that no mismatch count holds, so
/// a count that took either in the place of the chunk mismatches would not read eight.
#[test]
fn read_defects_count_each_header_and_chunk_mismatch_a_first_extent_key_mismatch_among_them() {
    let reads = VolumeReport {
        header_mismatch: 5,
        lookup_false_positives: 2,
        chunk_mismatch: 3,
        short: 1,
        cancelled: 1,
        timed_out: 2,
        reads_failed: 11,
        complete: 4,
        complete_earlier: 1,
        reads_submitted: 40,
        reads_refused: 1,
        reads_done: 30,
        reads_waited: 2,
        reads_ahead: 6,
        quarantines: 13,
        stale: 1,
        validated_bytes: 4096,
        writes_submitted: 9,
        writes_refused: 1,
        writes_done: 7,
        writes_failed: 2,
        metadata_submitted: 6,
        metadata_refused: 1,
        metadata_done: 4,
        metadata_failed: 2,
        ..VolumeReport::default()
    };
    assert_eq!(read_defects(&reads), 8);
    let first_extents = VolumeReport {
        header_mismatch: 2,
        lookup_false_positives: 2,
        ..VolumeReport::default()
    };
    assert_eq!(read_defects(&first_extents), 2);
}

#[test]
fn absent_pairs_sum_the_five_clock_causes_and_leave_a_passed_live_deadline_uncounted() {
    use crate::storage::portable::Absent;
    let causes = [
        (Absent::Untrusted, 1),
        (Absent::WidthExceeded, 2),
        (Absent::EarliestZero, 4),
        (Absent::MonotonicUnavailable, 8),
        (Absent::LiveDeadlinePassed, 16),
        (Absent::Overflow, 32),
    ];
    let mut absent = AbsentCounts::default();
    for (cause, times) in causes {
        for _ in 0..times {
            absent.count(cause);
        }
    }
    assert_eq!(absent.total(), 63);
    assert_eq!(absent_pairs(&absent), 1 + 2 + 4 + 8 + 32);
    assert_eq!(absent_pairs(&AbsentCounts::default()), 0);
    for (cause, times) in causes {
        let mut one = AbsentCounts::default();
        for _ in 0..times {
            one.count(cause);
        }
        let counted = if cause == Absent::LiveDeadlinePassed {
            0
        } else {
            times
        };
        assert_eq!(absent_pairs(&one), counted, "{cause:?}");
    }
}

#[test]
fn the_retention_account_s_disputed_counts_stop_at_65_534() {
    let rows: [(u32, u64, u16, u16); 5] = [
        (0, 0, 0, 0),
        (1, 2, 1, 2),
        (65_534, 65_533, 65_534, 65_533),
        (65_535, 65_536, 65_534, 65_534),
        (u32::MAX, u64::MAX, 65_534, 65_534),
    ];
    for (units, blocks, sealed_units, sealed_blocks) in rows {
        let mut report = RecoveryReport::default();
        report.warm.disputed_units = units;
        report.warm.disputed_blocks = blocks;
        let account = Retention::of(&report);
        assert_eq!(
            (account.disputed_units, account.disputed_blocks),
            (Some(sealed_units), Some(sealed_blocks)),
            "{units} {blocks}"
        );
    }
}

#[test]
fn each_refused_put_counts_at_one_cause_and_a_cause_with_no_place_counts_in_other() {
    let puts = PutReport {
        begun: 1 << 40,
        refused_live: 0b1111,
        refused_peer_share: 1,
        refused_global_cap: 1 << 1,
        refused_get_backlog: 1 << 2,
        refused_lane_guard: 1 << 3,
        refused_namespace: 1 << 4,
        refused_fill_slots: 1 << 5,
        refused_in_progress: 1 << 6,
        refused_other: 1 << 7,
        run_wait_refused: 1 << 8,
        reserve_refused: (1 << 20) - (1 << 9),
        refused_journal: 1 << 9,
        reserve_refused_history_full: 1 << 10,
        refused_class: 1 << 11,
        reserve_refused_slots: 1 << 12,
        reserve_refused_payload: 1 << 13,
        reserve_refused_retired: 1 << 14,
        reserve_refused_clean_reserve: 1 << 15,
        reserve_refused_writes_failed: 1 << 16,
        reserve_refused_bootstrapping: 1 << 17,
        reserve_refused_history_unready: 1 << 18,
        record_refused: 1 << 21,
        failed_other: 1 << 41,
        cancelled: 1 << 42,
        failed_publish: 1 << 43,
        ..PutReport::default()
    };
    let expected = PutRefusals {
        client: Some(1),
        journal: Some((1 << 9) + (1 << 10) + (1 << 21)),
        class: Some(1 << 11),
        slots: Some(1 << 12),
        runs: Some((1 << 8) + (1 << 13)),
        retired: Some(1 << 14),
        other: Some(0b1111_1110 + (0b1_1111 << 15)),
    };
    assert_eq!(PutRefusals::of(&puts), expected);
    let none = PutRefusals::of(&PutReport::default());
    assert_eq!((none.journal, none.other), (Some(0), Some(0)));
    let most = PutRefusals::of(&PutReport {
        refused_journal: u64::MAX,
        reserve_refused: u64::MAX,
        reserve_refused_history_full: u64::MAX,
        refused_live: u64::MAX,
        ..PutReport::default()
    });
    let wide = Some(u32::MAX - 1);
    assert_eq!((most.journal, most.other), (wide, wide));
}
