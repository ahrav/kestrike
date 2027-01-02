//! The owner builds `VolumeEntry` from driver-supplied `Observed` fields and owner state.

use super::coverage_room_tests::acknowledged;
use super::frame::{Kind, Status, parse};
use super::observe_tests::{bound_media, flip};
use super::owner_tenure_tests::{observe, serve_at, shard_at, token, volume_record};
use super::owner_tests::{OWNER, key, payload, wide_key};
use super::put_tests::{Scene, fenced_coverage, request, scene, scene_over, versions};
use crate::failover::attachments::Mismatch;
use crate::failover::records::{CoveragePage, ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::failover::report::tests::known;
use crate::failover::report::{
    Backlog, Captures, Coverage, Enumeration, Gauge, GetRefusals, Hold, Observed, PutRefusals,
    Recovery, RecoveryKind, RecoveryStatus, StoreOutcomes, VolumeEntry, Watermark, Withdrawal,
};
use crate::failover::serving::{Cause, Event};
use crate::sim::round::Actor;
use crate::storage::page_coverage::{Cover, PageReply, PageRequest, Withdraw, key_on, page_of};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Alarm, Client, Key};
use crate::storage::store_tests::{client, seeded};
use crate::storage::{Crc32c, WorkBudget, store_tests};

pub(super) fn viewed(scene: &mut Scene<'_, '_>, volume: VolumeRecord) -> u64 {
    viewed_at(scene, volume, 1)
}

/// [`viewed`] under the tenure of generation 3 at attempt count `attempts`.
fn viewed_at(scene: &mut Scene<'_, '_>, volume: VolumeRecord, attempts: u32) -> u64 {
    serve_at(scene, 3, attempts);
    let token = token(scene);
    let record = shard_at(token, 3, token.epoch.get() / 2);
    observe(scene, Some(record), Some(volume), token.exhid);
    scene.turn * 100
}

pub(super) fn active() -> VolumeRecord {
    volume_record("vol-0a", VolumeState::Active)
}

#[track_caller]
pub(super) fn entry(scene: &Scene<'_, '_>, now: u64, observed: &Observed) -> VolumeEntry {
    let entry = scene.owner.report_entry(now, observed).unwrap();
    assert_eq!(
        entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(entry),
        "the entry encodes and decodes to itself"
    );
    entry
}

pub(super) fn uploads(scene: &mut Scene<'_, '_>) -> (PutRefusals, Option<u32>) {
    let exhid = token(scene).exhid;
    observe(scene, None, None, exhid);
    let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
    (entry.put_refusals, entry.fills_waiting)
}

fn tallied() -> Client<Shared, MemLog> {
    let store = seeded();
    let mut reader = client(&store);
    store.schedule(Arm::Unavailable);
    assert!(
        reader
            .read::<ShardRecord>(Key::Shard(store_tests::shard()))
            .is_err()
    );
    reader
}

fn regressed() -> Client<Shared, MemLog> {
    let key = Key::Shard(store_tests::shard());
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&read).unwrap();
    owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::StaleCurrentRead);
    assert!(owner.read::<ShardRecord>(key).is_err());
    assert_eq!(owner.alarm(), Alarm::Regression);
    owner
}

/// The driver's part fills the enumeration, the watermark, the store counts, the recovery part, the capture counts,
/// the quarantine gauge, `publication_due` and the roll flags. With any one part missing, that field reads
/// unavailable and the others keep their values; an empty part reads every such field unavailable, never zero.
#[test]
fn the_driver_part_fills_its_fields_and_a_missing_part_reads_unavailable() {
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let reader = tallied();
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Restart, now - 50);
        status.connected(118_000);
        status.complete();
        let observed = Observed {
            enumeration: Enumeration::from(&Err(Mismatch::Foreign("i-0f".into()))),
            alarm: Some(reader.alarm()),
            store: Some(reader.outcomes()),
            store_silent: Some(7),
            recovery: Some(status),
            captures: Captures {
                refused: Some(2),
                abandoned: Some(1),
                side_list: false,
            },
            quarantine: Gauge::known(1, 3),
            publication_due: Some(true),
            roll_due: Some(true),
            roll_active: Some(false),
            spent: true,
            unanswered: Some(3),
        };
        let full = entry(&scene, now, &observed);
        assert_eq!(
            (full.connect_us, full.store_silent),
            (Some(118_000), Some(7))
        );
        let none = GetRefusals {
            busy: Some(0),
            peer: Some(0),
            table: Some(0),
            reads: Some(0),
            deadline: Some(0),
            followers: Some(0),
        };
        assert_eq!((full.unanswered, full.get_refusals), (Some(3), none));
        let parts = |entry: &VolumeEntry| {
            (
                entry.enumeration,
                entry.watermark,
                entry.store,
                entry.recovery,
                entry.captures,
                entry.pressure.quarantine,
                entry.publication_due,
                entry.roll_due,
                entry.roll_active,
                entry.spent,
            )
        };
        assert_eq!(
            parts(&full),
            (
                Enumeration::Foreign,
                Watermark::Clear,
                StoreOutcomes {
                    unknown: Some(0),
                    unavailable: Some(1),
                    refused: Some(0),
                    log: Some(0),
                },
                status.recovery(now),
                observed.captures,
                Gauge::known(1, 3),
                Some(true),
                Some(true),
                Some(false),
                true,
            )
        );
        let empty = entry(&scene, now, &Observed::UNAVAILABLE);
        assert_eq!(
            (empty.connect_us, empty.store_silent, empty.unanswered),
            (None, None, None)
        );
        let unavailable = Captures {
            refused: None,
            abandoned: None,
            side_list: false,
        };
        assert_eq!(
            parts(&empty),
            (
                Enumeration::Unavailable,
                Watermark::Unavailable,
                StoreOutcomes::UNAVAILABLE,
                Recovery::UNAVAILABLE,
                unavailable,
                Gauge::Unavailable,
                None,
                None,
                None,
                false,
            )
        );
        // Each row removes one part and names the one field that then reads unavailable; the rest stay at `full`.
        let rows: [(&str, Observed, VolumeEntry); 11] = [
            (
                "enumeration",
                Observed {
                    enumeration: Enumeration::Unavailable,
                    ..observed
                },
                VolumeEntry {
                    enumeration: empty.enumeration,
                    ..full
                },
            ),
            (
                "alarm",
                Observed {
                    alarm: None,
                    ..observed
                },
                VolumeEntry {
                    watermark: empty.watermark,
                    ..full
                },
            ),
            (
                "store",
                Observed {
                    store: None,
                    ..observed
                },
                VolumeEntry {
                    store: empty.store,
                    ..full
                },
            ),
            (
                "recovery",
                Observed {
                    recovery: None,
                    ..observed
                },
                VolumeEntry {
                    recovery: empty.recovery,
                    connect_us: empty.connect_us,
                    ..full
                },
            ),
            (
                "captures",
                Observed {
                    captures: unavailable,
                    ..observed
                },
                VolumeEntry {
                    captures: empty.captures,
                    ..full
                },
            ),
            (
                "quarantine",
                Observed {
                    quarantine: Gauge::Unavailable,
                    ..observed
                },
                VolumeEntry {
                    pressure: crate::failover::report::Pressure {
                        quarantine: empty.pressure.quarantine,
                        ..full.pressure
                    },
                    ..full
                },
            ),
            (
                "publication_due",
                Observed {
                    publication_due: None,
                    ..observed
                },
                VolumeEntry {
                    publication_due: empty.publication_due,
                    ..full
                },
            ),
            (
                "roll_due",
                Observed {
                    roll_due: None,
                    ..observed
                },
                VolumeEntry {
                    roll_due: empty.roll_due,
                    ..full
                },
            ),
            (
                "roll_active",
                Observed {
                    roll_active: None,
                    ..observed
                },
                VolumeEntry {
                    roll_active: empty.roll_active,
                    ..full
                },
            ),
            (
                "spent",
                Observed {
                    spent: false,
                    ..observed
                },
                VolumeEntry {
                    spent: empty.spent,
                    ..full
                },
            ),
            // The count alone is missing, beside a stated `store_silent`: an owner that states a zero for a
            // missing count where the driver's other counts are stated fails this row.
            (
                "unanswered",
                Observed {
                    unanswered: None,
                    ..observed
                },
                VolumeEntry {
                    unanswered: None,
                    ..full
                },
            ),
        ];
        for (part, reduced, expected) in rows {
            assert_eq!(entry(&scene, now, &reduced), expected, "{part} missing");
        }
        assert_eq!(
            (full.registrants, full.hold),
            (None, Some(Hold::Clear)),
            "a tenure served with no reserving gate Report has evaluated no registrant and holds nothing"
        );
    });
}

/// The watermark reads the client's alarm and the withdrawal reads the serving machine, two separate sources: a
/// client's regression alarm on a serving tenure reads `watermark = regression` and no withdrawal, a regression
/// withdrawal the test delivers to the machine reads `withdrawal = regression` with no watermark, and both together
/// read both. A `namespace` alarm reads `watermark = namespace`. A clear alarm on a serving tenure reads `clear` and
/// no withdrawal.
#[test]
fn the_client_alarm_reads_the_watermark_beside_the_machine_withdrawal() {
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let with_alarm = |alarm| Observed {
            alarm: Some(alarm),
            ..Observed::UNAVAILABLE
        };
        let clear = entry(&scene, now, &with_alarm(Alarm::Clear));
        assert_eq!(
            (clear.watermark, clear.withdrawal),
            (Watermark::Clear, None)
        );
        let namespace = entry(&scene, now, &with_alarm(Alarm::Namespace));
        assert_eq!(
            (namespace.watermark, namespace.withdrawal),
            (Watermark::Namespace, None)
        );
        let owner = regressed();
        let alarmed = entry(&scene, now, &with_alarm(owner.alarm()));
        assert_eq!(
            (alarmed.watermark, alarmed.withdrawal),
            (Watermark::Regression, None),
            "the alarm alone withdraws nothing"
        );
        scene
            .owner
            .authority_event(Event::Withdraw(Cause::Regression), now);
        let withdrawn = entry(&scene, now, &Observed::UNAVAILABLE);
        assert_eq!(
            (withdrawn.watermark, withdrawn.withdrawal),
            (Watermark::Unavailable, Some(Withdrawal::Regression)),
            "the withdrawal alone raises no watermark"
        );
        let regression = entry(&scene, now, &with_alarm(owner.alarm()));
        assert_eq!(
            (regression.watermark, regression.withdrawal),
            (Watermark::Regression, Some(Withdrawal::Regression))
        );
    });
}

/// Re-reads the coverage page of a key of page 1 in one page job, under a tenure whose one store client fenced every
/// page and stored an acknowledged interval of that key. The store then holds the page as `planted` gives it, above
/// the client's mark, so the job's write is refused and the page re-read. With `latched` the job holds page 0 ahead of
/// it, under a key of that page and planted with that interval, which is not the page's own: the fencing latches that
/// re-read as malformed, and the authority takes no cause from it. The reply of the first key's page is left for the
/// caller, with the client. The two keys are drawn by their pages, since a job holds its pages in page order.
fn reread(
    scene: &mut Scene<'_, '_>,
    now: u64,
    latched: bool,
    planted: impl FnOnce(&CoveragePage) -> CoveragePage,
) -> (Client<Shared, MemLog>, PageReply) {
    let store = store_tests::seeded_under(scene.owner.tenure());
    let (fencing, mut tenure) = fenced_coverage(&store, scene.owner.tenure());
    let keys = [1, 0].map(|page| key_on(page, fencing.pages(), 0));
    let [page, other] = keys.map(|key| page_of(&key, fencing.pages()));
    scene.owner.install_coverage(fencing).unwrap();
    acknowledged(scene, &mut tenure, keys[0], versions(1, 1));
    let stored = store_tests::page(&store, page);
    assert_eq!(stored.fence, scene.owner.tenure().get(), "the own fence");
    let mut pages = vec![(keys[0], page, planted(&stored))];
    if latched {
        assert!(other < page, "a job holds its pages in page order");
        pages.push((keys[1], other, stored));
    }
    let mut budget = WorkBudget::new(1 << 12);
    for (key, page, planted) in &pages {
        store_tests::plant_page(&store, Key::Page(store_tests::shard(), *page), planted);
        (scene.owner)
            .invalidate_interval(key, versions(5, 9), 4, &mut budget)
            .unwrap();
    }
    let mut writes = Vec::new();
    while let Some(write) = scene.owner.cover_begin(None, now).unwrap() {
        writes.push(write);
    }
    let rereads = (PageRequest::run_all(writes, &mut tenure).into_iter())
        .map(
            |refused| match scene.owner.cover_end(refused, &mut Vec::new(), now) {
                Ok(Cover::Next(reread)) => reread,
                ended => panic!("the refused write re-reads its page: {ended:?}"),
            },
        )
        .collect();
    let mut replies = PageRequest::run_all(rereads, &mut tenure).into_iter();
    if latched {
        let malformed = replies.next().unwrap();
        let ended = scene.owner.cover_end(malformed, &mut Vec::new(), now);
        assert_eq!(ended.unwrap_err(), Withdraw::Malformed { page: other });
    }
    assert_eq!(scene.owner.authority_report().withdrawal, None);
    assert_eq!(replies.len(), 1, "the re-read of the planted page is left");
    (tenure, replies.next().unwrap())
}

/// A page the tenure re-reads under its own fence lacks an interval that the tenure's acknowledged write stored. The
/// tenure's one store client, which fenced every page, admits that page, since it stands above the client's mark, so
/// the regression is the fencing's and the client's alarm stays clear. The owner withdraws the tenure for it through
/// `cover_end`, and through `cover_evidence`, which the duties call for each reply left behind one that ended the page
/// job. The entry then reads the withdrawal `regression` beside a `clear` watermark, which no row on the client's alarm
/// reads, and one paging row fires for it.
#[test]
fn a_withdrawal_by_the_fencing_s_regression_is_paged() {
    use crate::failover::report::alarm_tests::{report_firings, report_rows_firing};
    for evidence in [false, true] {
        scene(&[], |mut scene| {
            let now = viewed(&mut scene, active());
            let (tenure, reply) = reread(&mut scene, now, evidence, |stored| CoveragePage {
                entries: Vec::new(),
                ..*stored
            });
            if evidence {
                scene.owner.cover_evidence(&reply, now);
            } else {
                let ended = scene.owner.cover_end(reply, &mut Vec::new(), now);
                assert!(ended.is_err(), "{ended:?}");
            }
            let observed = Observed {
                alarm: Some(tenure.alarm()),
                ..Observed::UNAVAILABLE
            };
            let left = entry(&scene, now, &observed);
            assert_eq!(
                (left.withdrawal, left.watermark),
                (Some(Withdrawal::Regression), Watermark::Clear),
                "through cover_evidence: {evidence}"
            );
            let (_, steps) = report_rows_firing(left);
            let (firing, at) = report_firings(&steps);
            let fired: Vec<_> = (firing.iter())
                .map(|fired| (&*fired.row, fired.severity, &*fired.series, fired.at_us))
                .collect();
            assert_eq!(
                fired,
                [("withdrawn-regression", "page", r#"1/7/"vol-0a""#, at[0])],
                "one paging row fires for the withdrawal, through cover_evidence: {evidence}"
            );
        });
    }
}

/// Five re-reads that show no regression, each with the client's alarm clear, and `withdrawn-regression` fires on none
/// of them. The page as the tenure stored it, left behind a malformed one, gives the authority no cause through
/// `cover_evidence`. A page under the same fence that keeps the stored interval and holds one more apart from it is a
/// stronger page: `cover_end` takes it as the page's known value, `cover_evidence` takes no cause from it, and the
/// tenure stands on both roads. A page under a later activated fence withdraws the tenure through `cover_end` and, left
/// behind a malformed one, through `cover_evidence`, and the entry reads `newer-fence` on both roads.
#[test]
fn a_re_read_that_shows_no_regression_leaves_the_regression_row_silent() {
    use crate::failover::report::alarm_tests::report_rows_firing;
    use crate::storage::page_coverage::{decode_entries, encode_entries};
    type Planted = fn(&CoveragePage) -> CoveragePage;
    let stronger: Planted = |stored| {
        let mut entries = decode_entries(&stored.entries).unwrap();
        let [(key, _)] = entries[..] else {
            panic!("the one acknowledged interval: {entries:?}");
        };
        entries.push((key, versions(20, 30)));
        CoveragePage {
            entries: encode_entries(&entries),
            ..stored.clone()
        }
    };
    let later: Planted = |stored| CoveragePage {
        fence: stored.fence + (2 << 32),
        ..stored.clone()
    };
    let newer = Some(Withdrawal::NewerFence);
    let rows: [(&str, Planted, Option<Withdrawal>, bool); 5] = [
        ("stored", CoveragePage::clone, None, true),
        ("stronger", stronger, None, false),
        ("stronger", stronger, None, true),
        ("later fence", later, newer, false),
        ("later fence", later, newer, true),
    ];
    for (what, planted, withdrawal, latched) in rows {
        scene(&[], |mut scene| {
            let now = viewed(&mut scene, active());
            let (tenure, reply) = reread(&mut scene, now, latched, planted);
            if latched {
                scene.owner.cover_evidence(&reply, now);
            } else {
                let ended = scene.owner.cover_end(reply, &mut Vec::new(), now);
                let taken = match ended {
                    Ok(Cover::Rebased) => withdrawal.is_none(),
                    Err(Withdraw::NewerFence { .. }) => withdrawal.is_some(),
                    _ => false,
                };
                assert!(taken, "{what}: {ended:?}");
            }
            let observed = Observed {
                alarm: Some(tenure.alarm()),
                ..Observed::UNAVAILABLE
            };
            let left = entry(&scene, now, &observed);
            assert_eq!(
                (left.withdrawal, left.watermark),
                (withdrawal, Watermark::Clear),
                "{what}, through cover_evidence: {latched}"
            );
            let (firing, _) = report_rows_firing(left);
            assert!(
                firing.iter().all(|(id, _)| id != "withdrawn-regression"),
                "{what}, through cover_evidence: {latched}: {firing:?}"
            );
        });
    }
}

#[test]
fn the_flip_bit_reads_a_retirement_trigger_and_stays_clear_for_a_planned_exit() {
    for (cause, withdrawal, flip) in [
        (Cause::Attachment, Withdrawal::Attachment, true),
        (Cause::Regression, Withdrawal::Regression, false),
        (Cause::Planned, Withdrawal::Planned, false),
    ] {
        scene(&[], |mut scene| {
            let now = viewed(&mut scene, active());
            let serving = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_eq!((serving.withdrawal, serving.flip), (None, false));
            scene.owner.authority_event(Event::Withdraw(cause), now);
            let withdrawn = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_eq!(
                (withdrawn.serving, withdrawn.withdrawal, withdrawn.flip),
                (
                    Some(crate::failover::serving::State::Withdrawn),
                    Some(withdrawal),
                    flip
                ),
                "{cause:?}"
            );
        });
    }
}

/// `roll_due`, `roll_active` and `publication_due` each read the driver's flag of that name, and the builder derives
/// none of them: the driver's part carries no suffix signal, so `roll_due` reads set with no handoff signal (a
/// tenure with no free checkpoint slot, or a stage refused for placement) and `publication_due` reads set with no
/// sampled publication bit (a tenure whose suffix reservation was refused). Each row sets one flag alone, or none,
/// so a builder that fills one field from another flag fails the row where the two differ.
#[test]
fn the_roll_flags_come_from_the_driver_alone() {
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        for (publication, due, active) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (false, false, false),
        ] {
            let observed = Observed {
                publication_due: Some(publication),
                roll_due: Some(due),
                roll_active: Some(active),
                ..Observed::UNAVAILABLE
            };
            let entry = entry(&scene, now, &observed);
            assert_eq!(
                (entry.roll_due, entry.roll_active, entry.publication_due),
                (Some(due), Some(active), Some(publication)),
            );
        }
    });
}

/// A driver's quarantine gauge whose count exceeds its limit reads unavailable and the entry still encodes, while a
/// gauge within its limit reads as given.
#[test]
fn an_over_limit_quarantine_gauge_reads_unavailable() {
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let with = |quarantine| Observed {
            quarantine,
            ..Observed::UNAVAILABLE
        };
        let over = Gauge::Known {
            used: 4,
            limit: std::num::NonZeroU64::new(3).unwrap(),
        };
        let base = entry(&scene, now, &Observed::UNAVAILABLE);
        assert_eq!(entry(&scene, now, &with(over)), base);
        let within = entry(&scene, now, &with(Gauge::known(1, 3)));
        assert_eq!(within.pressure.quarantine, Gauge::known(1, 3));
    });
}

/// `served` counts the attach's complete reads and `read_defects` its reads that failed their identity or checksum
/// check: a fresh attach reads zero of both, one complete read raises `served` by one and records the first-hit
/// time, and a read of the record after one payload byte flipped raises `read_defects` by one. That defective read
/// completes nothing, so the entries on its two sides read one served count, the `owner-stalled` row's control
/// pair, and the entries on the two sides of the complete read its clean twin's. A header that fails its check
/// at the first extent counts as well. A first extent's key mismatch, which the owner answers missing, counts
/// among the failed reads, and a fingerprint's collision counts as one:
/// `a_first_extent_key_mismatch_answers_missing_and_counts_one_read_defect` reads both.
#[test]
fn the_attach_reads_give_served_and_read_defects() {
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let fresh = entry(&scene, now, &Observed::UNAVAILABLE);
        assert_eq!((fresh.served, fresh.read_defects), (Some(0), Some(0)));
        assert_eq!(fresh.times.first_hit_us, None, "no read completed yet");
        assert_eq!(
            (fresh.retention, fresh.load_refusal),
            (None, None),
            "a cold attach decides no warm load"
        );
        let name = 1;
        assert_eq!(
            scene.read(0, name, 0).0,
            Some(super::fetch::Outcome::Complete)
        );
        let served = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
        assert_eq!((served.served, served.read_defects), (Some(1), Some(0)));
        assert_eq!(
            served.times,
            crate::failover::report::RecoveryTimes::of(&scene.owner.recovery_report())
        );
        assert!(
            served.times.first_hit_us.is_some(),
            "the first complete read at Live records the first hit"
        );
        flip(scene.storage, &scene.control, 300);
        assert_ne!(
            scene.read(0, name, 0).0,
            Some(super::fetch::Outcome::Complete)
        );
        let defective = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
        assert_eq!(
            (
                defective.served,
                defective.read_defects,
                scene.owner.volume_report().chunk_mismatch
            ),
            (Some(1), Some(1), 1),
            "the flipped payload fails its checksum"
        );
        let defects = |entries: [&VolumeEntry; 2]| entries.map(|entry| entry.read_defects.unwrap());
        let read_defect = crate::failover::report::alarm_tests::controls::read_defect();
        assert_eq!(
            defects([&fresh, &defective]),
            read_defect.fault,
            "read-defect"
        );
        assert_eq!(defects([&fresh, &served]), read_defect.clean, "read-defect");
        let completed = |entries: [&VolumeEntry; 2]| entries.map(|entry| entry.served.unwrap());
        let stalled = crate::failover::report::alarm_tests::controls::owner_stalled();
        assert_eq!(
            completed([&served, &defective]),
            stalled.fault,
            "owner-stalled"
        );
        assert_eq!(completed([&fresh, &served]), stalled.clean, "owner-stalled");
    });
    // A flipped allocation byte of the record header fails the first extent's header check for a cause other than
    // its key. It counts, as a first extent's key mismatch, which the read answers `Missing`, does, and a
    // fingerprint's collision counts as one.
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        flip(scene.storage, &scene.control, 48);
        assert_ne!(scene.read(0, 1, 0).0, Some(super::fetch::Outcome::Complete));
        let report = scene.owner.volume_report();
        let entry = entry(&scene, now, &Observed::UNAVAILABLE);
        assert_eq!(
            (
                entry.read_defects,
                report.header_mismatch,
                report.lookup_false_positives
            ),
            (Some(1), 1, 0),
            "a header failure other than the key counts"
        );
    });
}

/// How a GET reaches a first extent whose header names another key than the one it asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Foreign {
    /// Another key's whole record stands at the resident object's first extent, as a write the device acknowledged
    /// and did not keep leaves it. The GET asks for the resident key.
    Record,
    /// A collision of made keys: one hash pass gives the stranger key the resident key's word, so the stranger's
    /// lookup reaches the resident object. The GET asks for the stranger key, under which nothing was published.
    Collision,
}

/// The key of [`Foreign::Collision`]'s GET.
const STRANGER: u8 = 2;

/// A hash pass under which the stranger key takes the word of key 1, the scene's resident, and every other key a
/// word of its own.
fn one_word(name: &[u8; 32]) -> u64 {
    super::missing_collision_tests::shared_word(name, key(STRANGER), key(1))
}

/// Publishes an object of `body` under key `name` through a local fill and returns its record's range on the
/// device. Each turn offers the fill the bytes it has not taken, none once it took them all, so a segment
/// whose submit was refused is offered again.
fn publish_local(scene: &mut Scene<'_, '_>, name: u8, body: &[u8]) -> std::ops::Range<usize> {
    let mut fill = crate::storage::owner_fixture::reserve(scene.storage, &key(name), 0, body.len())
        .expect("a fill");
    let mut taken = 0;
    while !scene.owner.fill_progress(&fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        taken += (scene.owner)
            .receive_fill(&mut fill, &body[taken..], &mut budget)
            .unwrap_or(0);
        scene.turns(1);
        assert!(scene.turn < 10_000, "the fill finished its writes");
    }
    let lease = (scene.owner)
        .publish_fill(fill, u64::MAX, 2, &mut WorkBudget::new(1024))
        .expect("the object publishes");
    let mut facts = Vec::new();
    scene.storage.slot_facts_into(&mut facts).unwrap();
    facts[lease.id().slot_index()].media().unwrap()
}

/// Publishes a second object of the resident's length and writes its record over the resident's first extent on
/// the device, so the index still names the resident and the extent holds the other key's whole record.
fn overwrite_resident(scene: &mut Scene<'_, '_>) {
    let resident = bound_media(scene.storage);
    let other = publish_local(scene, 3, &payload(1000, 2));
    assert_eq!(
        other.len(),
        resident.len(),
        "premise: the two records fill one length of units"
    );
    let record = scene.control.device(other.start, other.len());
    scene.control.write_device(resident.start, &record);
}

/// One GET of key `name` by client 0, driven to its outcome as [`Scene::read`] drives one: the outcome, the bytes
/// handed out, and the status of each ERROR frame the owner sent toward the client on the way, as the wire
/// carried it. The client ends `Missing` for the owner's `Missing` and for its `Expired` alike, so the wire's
/// status tells an owner that answers the one from an owner that answers the other.
fn read_seeing(
    scene: &mut Scene<'_, '_>,
    name: u8,
) -> (Option<super::fetch::Outcome>, Vec<u8>, Vec<u16>) {
    let crc = Crc32c::detect();
    let id = scene.clients[0]
        .get(key(name), 0, 1 << 20, scene.turn * 100, 30_000_000)
        .unwrap();
    let mut bytes = Vec::new();
    // Each ERROR frame's sequence number and status. A frame stands on the link from the owner's poll until the
    // client takes it, so its sequence number counts it once however many turns read it there.
    let mut errors: Vec<(u64, u16)> = Vec::new();
    for _ in 0..4_000 {
        scene.turn_then(
            &mut [(Actor::Client(0), &mut |clients, _, now| {
                let _ = clients[0].poll(now);
            })],
            &mut |_, nets| {
                nets[0].borrow_mut().retain(0, |frame| {
                    if let Ok(frame) = parse(crc, frame, false) {
                        let header = frame.header();
                        let error = (header.sequence, header.status);
                        if header.kind == Kind::Error && !errors.contains(&error) {
                            errors.push(error);
                        }
                    }
                    true
                });
            },
        );
        while let Some(fragment) = scene.clients[0].take(id) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if scene.clients[0].outcome(id).is_some() {
            break;
        }
    }
    let outcome = scene.clients[0].outcome(id);
    if outcome.is_some() {
        assert!(scene.clients[0].retire(id));
    }
    let statuses = errors.into_iter().map(|(_, status)| status).collect();
    (outcome, bytes, statuses)
}

/// What one GET of [`a_first_extent_key_mismatch_answers_missing_and_counts_one_read_defect`] showed: the outcome,
/// the status of each ERROR frame the owner sent toward the client on the way, the count of bytes handed out and
/// the entry's `served` behind the GET, in that order.
type Got = (Option<super::fetch::Outcome>, Vec<u16>, usize, Option<u64>);

/// What one scene of [`a_first_extent_key_mismatch_answers_missing_and_counts_one_read_defect`] showed over three
/// GETs behind a complete one: the plain GET, of a key that reaches no record, and the first and the second
/// foreign GET, which reach the first extent that names another key; and over the refill behind them.
#[derive(Debug, Clone, PartialEq)]
struct Missed {
    /// What each GET showed.
    gets: [Got; 3],
    /// `read_defects` of the fresh entry, which stands behind the complete GET, and of the entry behind each GET.
    defects: [Option<u64>; 4],
    /// Behind the second foreign GET: the volume's header, first-extent key and chunk mismatches.
    mismatches: (u64, u64, u64),
    /// Behind the second foreign GET: the owner's count of lookup false positives.
    false_positives: u64,
    /// Firings of the shipped `read-defect` row over sealed reports of the entries on the two sides of the plain
    /// GET, and of those on the two sides of the first foreign GET.
    fired: [usize; 2],
    /// Behind a local refill of the foreign GETs' key: the outcome of a further GET of it, whether it handed out
    /// the refill's bytes, and the entry's `served` and `read_defects` behind it.
    refilled: (
        Option<super::fetch::Outcome>,
        bool,
        Option<u64>,
        Option<u64>,
    ),
}

/// An owner that withholds its reads answers a GET of a resident key `Missing`. That answer says nothing of what the
/// volume holds, so it stands out of `missed`, and `served` stays as well. One GET that a lookup missed counts ahead of
/// the withhold, and `missed` stays at one under the withhold and behind its end in the same tenure, while the owner's
/// count of `Missing` frames rises to two. The same steps run ahead of it with no such GET: `missed` stays at zero
/// while the count of frames rises to one, so an entry that took that count where `missed` is zero would read one.
#[test]
fn gets_answered_under_a_withhold_stand_out_of_missed() {
    use super::fetch::Outcome;
    use crate::failover::withhold::{M_US, W_US};
    struct Clock(std::rc::Rc<std::cell::Cell<u64>>);
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(self.0.get())
        }
    }
    for missed in [0, 1] {
        let storage = crate::storage::owner_fixture::storage(8);
        scene_over(storage, OWNER, &[], |mut scene| {
            viewed(&mut scene, active());
            let whole = scene.read(0, 1, 0).0;
            assert_eq!(
                whole,
                Some(Outcome::Complete),
                "premise: the resident reads whole"
            );
            if missed == 1 {
                assert_eq!(
                    scene.read(0, 3, 0).0,
                    Some(Outcome::Missing),
                    "premise: a lookup of a key with no object misses"
                );
            }
            let fresh = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
            assert_eq!((fresh.withheld, fresh.missed), (false, Some(missed)));
            let time = std::rc::Rc::new(std::cell::Cell::new(0));
            (scene.owner).set_serving_clock(Box::new(Clock(std::rc::Rc::clone(&time))));
            let now = scene.turn * 100;
            (scene.owner).authority_event(Event::Refresh { at: 0 }, now);
            (scene.owner).authority_event(Event::ReadFailed { sent_at: 1 }, now);
            time.set(W_US + 1);
            let peer = Event::Peer {
                read_at: Some(M_US + 2),
            };
            (scene.owner).authority_event(peer, now);
            assert!(
                scene.owner.authority_report().withheld,
                "premise: the owner withholds"
            );
            let (outcome, bytes, statuses) = read_seeing(&mut scene, 1);
            assert_eq!(
                (outcome, bytes.len(), statuses),
                (Some(Outcome::Missing), 0, vec![Status::Missing as u16]),
                "premise: the withheld GET of the resident is answered missing"
            );
            let under = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
            assert_eq!((under.withheld, under.served), (true, fresh.served));
            assert_eq!(
                under.missed,
                Some(missed),
                "a withheld answer is no miss of the cache"
            );
            let now = scene.turn * 100;
            (scene.owner).authority_event(Event::Refresh { at: W_US + 1 }, now);
            let behind = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_eq!((behind.withheld, behind.tenure), (false, fresh.tenure));
            assert_eq!(
                (
                    behind.missed,
                    scene.owner.serve_report().errors_of(Status::Missing)
                ),
                (Some(missed), missed + 1),
                "the withheld answer stands out of the count behind the withhold as well"
            );
        });
    }
}

/// A GET parked behind a running fill ends `Missing` at the wake pass that visits it once the owner withholds its
/// reads, and stands out of `missed` as a GET turned away at its admission does. One GET that a lookup missed counts
/// ahead of the withhold, and `missed` stays at one under the withhold and behind its end, while the owner's count of
/// `Missing` frames rises to two.
#[test]
fn a_parked_get_that_a_withhold_ends_stands_out_of_missed() {
    use super::owner_tests::PRINCIPALS;
    use super::put_tests::ready_upload;
    use crate::failover::withhold::{M_US, W_US};
    struct Clock;
    impl crate::storage::ServingClock for Clock {
        fn now_us(&self) -> Option<u64> {
            Some(W_US + 1)
        }
    }
    scene(&PRINCIPALS, |mut scene| {
        scene.owner.set_serving_clock(Box::new(Clock));
        let errors = |scene: &mut Scene<'_, '_>| -> Vec<u16> {
            let sent = scene.sent(0);
            let errors = sent.iter().filter(|reply| reply.kind == Kind::Error);
            errors.map(|reply| reply.status).collect()
        };
        let missed = |scene: &mut Scene<'_, '_>| {
            let exhid = token(scene).exhid;
            observe(scene, None, None, exhid);
            let entry = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
            (entry.withheld, entry.missed)
        };
        let miss = scene.get(0, request(0, 1), 3);
        scene.inject(0, &miss);
        scene.turns(4);
        assert_eq!(
            errors(&mut scene),
            [Status::Missing as u16],
            "premise: a lookup of a key with no object misses"
        );
        assert_eq!(missed(&mut scene), (false, Some(1)));
        let object = payload(2 * super::FRAGMENT_LEN as usize, 47);
        ready_upload(&mut scene, &object);
        let get = scene.get(0, request(1, 1), 5);
        scene.inject(0, &get);
        scene.turns(4);
        let parked = scene.owner.parked_count();
        assert_eq!(parked, 1, "premise: the GET parks on the upload");
        let peer = Event::Peer {
            read_at: Some(M_US + 2),
        };
        for event in [
            Event::Refresh { at: 0 },
            Event::ReadFailed { sent_at: 1 },
            peer,
        ] {
            scene.owner.authority_event(event, scene.turn * 100);
        }
        scene.turns(20);
        assert_eq!(
            errors(&mut scene),
            [Status::Missing as u16],
            "premise: the withhold ends the parked GET"
        );
        assert_eq!(missed(&mut scene), (true, Some(1)));
        let refresh = Event::Refresh { at: W_US + 1 };
        scene.owner.authority_event(refresh, scene.turn * 100);
        assert_eq!(missed(&mut scene), (false, Some(1)));
        let answers = scene.owner.serve_report().errors_of(Status::Missing);
        assert_eq!(answers, 2, "the miss and the withheld answer");
    });
}

/// A GET whose lookup reaches a first extent that names another key answers `Missing` with no byte and counts one
/// read defect, for another key's whole record at the resident's first extent and for a collision of made keys
/// alike. For each such GET, as for the plain GET, the owner's one ERROR frame toward the client carries `Missing`
/// on the wire, which the client's outcome alone does not show: the client ends `Missing` for the owner's
/// `Expired` as well. A GET of the resident key completes first in each scene, so `served` stands at one: it
/// stays there and `read_defects` rises by one for each such GET, by two for two, and the volume's and the owner's
/// counts of lookup false positives rise with it. The entries on the two sides of the first foreign GET are the
/// `read-defect` row's control pair, a rise from a known reading of one tenure, and the shipped row fires once
/// over them as sealed reports. The entries on the two sides of the plain GET, of a key that reaches no record,
/// which the client sees as the same miss, are the clean twin, and the row stays silent over them. Behind the
/// two foreign GETs the caller's refill of their key publishes, and a further GET of it completes with the
/// refill's bytes: `served` rises by one and `read_defects` stays at two, so a record refilled behind a miss
/// counts no further read. Both scenes run before either is judged, so a failure shows both.
#[test]
fn a_first_extent_key_mismatch_answers_missing_and_counts_one_read_defect() {
    use super::fetch::Outcome;
    use crate::failover::report::alarm_tests::{controls, fired_on_entries};
    let seen = [Foreign::Record, Foreign::Collision].map(|foreign| {
        let mut storage = crate::storage::owner_fixture::storage(8);
        if foreign == Foreign::Collision {
            storage.install_hasher(crate::index::KeyHasher::with_seam(one_word));
        }
        let mut seen = None;
        scene_over(storage, OWNER, &[], |mut scene| {
            viewed(&mut scene, active());
            assert_eq!(
                scene.read(0, 1, 0).0,
                Some(Outcome::Complete),
                "premise: the resident reads whole"
            );
            let fresh = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
            let get = |scene: &mut Scene<'_, '_>, name| {
                let (outcome, bytes, statuses) = read_seeing(scene, name);
                let behind = entry(scene, scene.turn * 100, &Observed::UNAVAILABLE);
                ((outcome, statuses, bytes.len(), behind.served), behind)
            };
            let (plain, missed) = get(&mut scene, 9);
            let asked = match foreign {
                Foreign::Record => {
                    overwrite_resident(&mut scene);
                    1
                }
                Foreign::Collision => STRANGER,
            };
            let (first, one) = get(&mut scene, asked);
            let (second, two) = get(&mut scene, asked);
            let volume = scene.owner.volume_report();
            let false_positives = scene.owner.report().false_positives;
            let refill = payload(1000, 4);
            publish_local(&mut scene, asked, &refill);
            let (outcome, bytes) = scene.read(0, asked, 0);
            let healed = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
            seen = Some(Missed {
                gets: [plain, first, second],
                defects: [fresh, missed, one, two].map(|entry| entry.read_defects),
                mismatches: (
                    volume.header_mismatch,
                    volume.lookup_false_positives,
                    volume.chunk_mismatch,
                ),
                false_positives,
                fired: [
                    fired_on_entries("read-defect", &[fresh, missed]),
                    fired_on_entries("read-defect", &[missed, one]),
                ],
                refilled: (outcome, bytes == refill, healed.served, healed.read_defects),
            });
        });
        (foreign, seen.expect("the scene ran"))
    });
    let expected = Missed {
        gets: std::array::from_fn(|_| {
            (
                Some(Outcome::Missing),
                vec![Status::Missing as u16],
                0,
                Some(1),
            )
        }),
        defects: [Some(0), Some(0), Some(1), Some(2)],
        mismatches: (2, 2, 0),
        false_positives: 2,
        fired: [0, 1],
        refilled: (Some(Outcome::Complete), true, Some(2), Some(2)),
    };
    let read_defect = controls::read_defect();
    let sides = |get: usize| [expected.defects[get], expected.defects[get + 1]].map(Option::unwrap);
    assert_eq!(
        (sides(1), sides(0)),
        (read_defect.fault, read_defect.clean),
        "the counts on the two sides of the first foreign GET are the row's control pair, and those on the two \
         sides of the plain GET its clean twin"
    );
    assert_eq!(
        seen,
        [
            (Foreign::Record, expected.clone()),
            (Foreign::Collision, expected)
        ]
    );
}

/// A volume record with `MAX_ATTACHED` live attaches reads a full attach gauge, and one with two live attaches reads
/// two of three.
#[test]
fn the_attach_gauge_reads_the_live_attaches_of_the_own_volume_record() {
    use crate::failover::takeover::tests::{b_host, b_pair, c_host, c_pair, lineage};
    for (successors, live) in [(2, 3), (1, 2)] {
        scene(&[], |mut scene| {
            let hosts = [(c_host(), c_pair()), (b_host(), b_pair())];
            let record = VolumeRecord {
                volume: VolumeId::new("vol-0a").unwrap(),
                ..lineage(&hosts[..successors])
            };
            let now = viewed(&mut scene, record);
            let entry = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_eq!(
                entry.attaches,
                Gauge::known(live, 3),
                "{successors} successors"
            );
        });
    }
}

/// Held INVALIDATEs at the hold bound read a full invalidation gauge, and a saturated coverage page reads one
/// saturated page of the page count. With no hold and no saturated page both gauges read zero.
#[test]
fn held_invalidations_and_saturated_pages_fill_their_gauges() {
    let bound = super::owner::INVALIDATIONS;
    store_tests::PAGE_CAP.with(|cap| cap.set(409_600));
    for loaded in [true, false] {
        scene(&[], |mut scene| {
            let now = viewed(&mut scene, active());
            assert_eq!(
                entry(&scene, now, &Observed::UNAVAILABLE).coverage,
                Coverage::UNAVAILABLE,
                "no coverage before the fencing"
            );
            let store = store_tests::seeded_under(scene.owner.tenure());
            if loaded {
                let page = Key::Page(store_tests::shard(), 1);
                let mut writer = client(&store);
                let read = writer
                    .read::<crate::failover::records::CoveragePage>(page)
                    .unwrap();
                let saturated = crate::failover::records::CoveragePage {
                    saturated: true,
                    ..read.value().clone()
                };
                writer.replace(&read, saturated).unwrap();
            }
            let (fencing, _) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let mut held = 0;
            if loaded {
                for name in 0..=u16::MAX {
                    let mut budget = WorkBudget::new(1 << 12);
                    let removal = (scene.owner).invalidate_interval(
                        &wide_key(name),
                        versions(3, 5),
                        4,
                        &mut budget,
                    );
                    held += usize::from(matches!(removal, Ok(Some(_))));
                    if held == bound {
                        break;
                    }
                }
                assert_eq!(held, bound, "the hold fills");
            }
            let entry = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_eq!(
                (entry.invalidations, entry.coverage.saturated),
                (
                    Gauge::known(held as u64, bound as u64),
                    Gauge::known(u64::from(loaded), 2)
                ),
                "loaded: {loaded}"
            );
            use crate::failover::report::alarm_tests::controls;
            let (backlog, saturated) = (
                controls::mutation_backlog_full(),
                controls::coverage_saturated(),
            );
            assert_eq!(
                (entry.invalidations, entry.coverage.saturated),
                (backlog.pick(loaded), saturated.pick(loaded)),
                "mutation-backlog-full and coverage-saturated"
            );
            let mut reader = client(&store);
            let largest = (0..2)
                .map(|page| {
                    let key = Key::Page(store_tests::shard(), page);
                    let read = reader.read::<crate::failover::records::CoveragePage>(key);
                    read.unwrap().value().encoded_len() as u64
                })
                .max()
                .unwrap();
            let capacity = store_tests::stored(&store).1.page_cap.get();
            assert_eq!(
                entry.coverage.largest,
                Gauge::known(largest, u64::from(capacity)),
                "the largest stored page of the shard record's page capacity"
            );
            assert_eq!(
                entry.suffix,
                Backlog::UNAVAILABLE,
                "a cold tenure opens no suffix"
            );
        });
    }
}

/// An open suffix log gives the entry its backlog through the storage: an idle log reads no block of its queue bound
/// and a lag of 0, and a pending block reads one block and its age at the next clock sample in whole microseconds.
#[test]
fn an_open_suffix_log_gives_the_entry_its_backlog() {
    use crate::failover::records::Suffix;
    use crate::storage::checkpoint::SuffixLimits;
    scene(&[], |mut scene| {
        let now = viewed(&mut scene, active());
        let limits = SuffixLimits {
            flush_ns: 0,
            queue_blocks: 8,
            oldest_ns: 1 << 40,
            uncertified: 16,
            rest_ns: 50_000_000,
        };
        let own = Suffix {
            session: 7,
            start: 0,
            certified: 0,
            end: 16,
        };
        let identity = (
            crate::storage::record::Crc32c::detect(),
            store_tests::shard(),
        );
        let layout = crate::failover::sim::layout();
        let opened = scene
            .storage
            .with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
        assert_eq!(opened, Ok(true));
        assert_eq!(
            entry(&scene, now, &Observed::UNAVAILABLE).suffix,
            Backlog {
                blocks: known(0, 8),
                flush_lag_us: Some(0),
            },
            "an idle log"
        );
        assert!(matches!(scene.storage.probe_append(1_000), Some(Ok(_))));
        crate::storage::owner_fixture::set_clock(scene.storage, &[Some(3_500)]);
        assert_eq!(
            entry(&scene, now, &Observed::UNAVAILABLE).suffix,
            Backlog {
                blocks: known(1, 8),
                flush_lag_us: Some(2),
            },
            "a pending block aged 2500 ns"
        );
    });
}

/// The entry's recovery times take their origin from the attach's first tick. An owner closed before its first poll
/// reads every time unavailable after a later poll, though its recovery report stamps the load at the recorder's
/// time 0, and an owner polled before its close reads that time.
#[test]
fn an_owner_closed_before_its_first_poll_reads_no_recovery_time() {
    use crate::failover::report::RecoveryTimes;
    for polled in [false, true] {
        super::put_tests::scene_unformatted(|mut scene| {
            if polled {
                scene.owner.poll(0);
            }
            let _ = scene.owner.close(0);
            let exhid = crate::failover::identity::Exhid::new([0x44; 16]).unwrap();
            observe(
                &mut scene,
                Some(store_tests::record()),
                Some(active()),
                exhid,
            );
            scene.owner.poll(500);
            let stamped = RecoveryTimes::of(&scene.owner.recovery_report());
            assert_eq!(stamped.loaded_us, Some(0), "polled {polled}");
            let expected = if polled {
                stamped
            } else {
                RecoveryTimes::UNAVAILABLE
            };
            assert_eq!(
                entry(&scene, 600, &Observed::UNAVAILABLE).times,
                expected,
                "polled {polled}"
            );
        });
    }
}

/// Entry counts restart with the tenure: an incarnation whose attach served one complete read and failed one checksum
/// reads `served = 1` and `read_defects = 1`, and the next incarnation over the same media, a new attach serving a
/// later attempt of the generation, reads zero of both under its own tenure before its first read.
#[test]
fn a_relaunched_tenure_starts_its_counts_at_zero() {
    use super::restart::{MANIFEST, Run, restart_scene};
    restart_scene(
        MANIFEST,
        |Run {
             mut scene,
             mut life,
             mut fresh,
             ..
         }| {
            viewed_at(&mut scene, active(), 1);
            assert_eq!(scene.read(0, 1, 0).0, Some(super::fetch::Outcome::Complete));
            flip(scene.storage, &scene.control, 300);
            assert_ne!(scene.read(0, 1, 0).0, Some(super::fetch::Outcome::Complete));
            scene.refresh(0);
            scene.begin(0, request(1, 9), 7);
            let busy = scene.get(0, request(1, 10), 1);
            scene.inject(0, &busy);
            scene.polls(2);
            let first = entry(&scene, scene.turn * 100, &Observed::UNAVAILABLE);
            assert_eq!((first.served, first.read_defects), (Some(1), Some(1)));
            let refused = |busy| GetRefusals {
                busy: Some(busy),
                peer: Some(0),
                table: Some(0),
                reads: Some(0),
                deadline: Some(0),
                followers: Some(0),
            };
            assert_eq!(first.get_refusals, refused(1));
            super::restart_tests::kill(&mut life, scene);
            life.dead_mut(0)
                .dispose(crate::storage::device::sim::QuiesceMode::AllReturned)
                .unwrap();
            let mut scene = super::restart_tests::relaunch(&mut life, fresh.remove(0));
            let now = viewed_at(&mut scene, active(), 2);
            let next = entry(&scene, now, &Observed::UNAVAILABLE);
            assert_ne!(
                next.tenure, first.tenure,
                "the relaunch serves a new tenure"
            );
            assert_eq!((next.served, next.read_defects), (Some(0), Some(0)));
            assert_eq!(next.get_refusals, refused(0));
            assert_eq!(crate::host::serve::refusal_line(&scene.owner), None);
        },
    );
}

/// `checkpoint-stale`: the owner ages the checkpoint its shard record names from the tenure's first read of a
/// record that names it, on its turn clock, and a later read that names the same checkpoint under another ancestry
/// keeps that start. The entry it builds one microsecond past the row's number reads the age the row's control
/// holds and fires the row once; the entry at the number reads the clean twin's age and fires nothing. A turn on
/// which the capture duty found that checkpoint current restarts the age: the entry that fired behind the first
/// read fires nothing, the entries one microsecond past the number and at it, counted from that turn, read the
/// control's and the twin's ages, and a call that names another checkpoint moves no start. Behind a record that
/// names no checkpoint the entry reads no age, however long the tenure has run, and the row stays silent: it reads
/// a named checkpoint alone.
#[test]
fn a_checkpoint_named_past_the_rows_number_gives_the_checkpoint_stale_row_and_at_it_its_twin() {
    use crate::failover::records::{Ancestry, NamedCheckpoint, Suffix};
    use crate::failover::report::alarm_tests::{catalog, controls, fired_on_entries, row};
    let row = row(&catalog(), "checkpoint-stale");
    let number = row["condition"]["value"].as_u64().unwrap();
    let held = |name: &str| {
        let controls::Step::Report { entries, .. } = &controls::history(&row, name)[0] else {
            panic!("a report row")
        };
        entries[0].checkpoint_age_us
    };
    scene(&[], |mut scene| {
        serve_at(&mut scene, 3, 1);
        let token = token(&scene);
        let named = NamedCheckpoint {
            slot: 1,
            session: (3 << 32) | 2,
            capture: 4,
            units: 8,
        };
        let record = ShardRecord {
            checkpoint: Some(named),
            ..shard_at(token, 3, token.epoch.get() / 2)
        };
        // The record is first read three turns after the tenure serves. Two turns later the tenure reads the
        // record a suffix step left: the same checkpoint under another ancestry. The age counts from the first read
        // and from no other point.
        scene.turn += 3;
        observe(&mut scene, Some(record), Some(active()), token.exhid);
        let read_at = scene.turn * 100;
        let suffix = Suffix {
            session: named.session,
            start: 8,
            certified: 9,
            end: 16,
        };
        let stepped = ShardRecord {
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            ..record
        };
        scene.turn += 2;
        observe(&mut scene, Some(stepped), Some(active()), token.exhid);
        let past = entry(&scene, read_at + number + 1, &Observed::UNAVAILABLE);
        assert_eq!(past.checkpoint_age_us, held("checkpoint_stale"));
        assert_eq!(fired_on_entries("checkpoint-stale", &[past]), 1);
        let at = entry(&scene, read_at + number, &Observed::UNAVAILABLE);
        assert_eq!(at.checkpoint_age_us, held("checkpoint_stale.clean"));
        assert_eq!(fired_on_entries("checkpoint-stale", &[at]), 0);
        // The capture duty finds the checkpoint current a third of the number behind the first read, and the age
        // counts from that turn. A call that names the checkpoint's next capture finds no such checkpoint in the
        // view and moves nothing.
        let current_at = read_at + number / 3;
        scene.owner.checkpoint_current(named, current_at);
        let other = NamedCheckpoint {
            capture: named.capture + 1,
            ..named
        };
        scene
            .owner
            .checkpoint_current(other, current_at + number / 3);
        let early = entry(&scene, read_at + number + 1, &Observed::UNAVAILABLE);
        assert_eq!(early.checkpoint_age_us, Some(number + 1 - number / 3));
        assert_eq!(fired_on_entries("checkpoint-stale", &[early]), 0);
        let past = entry(&scene, current_at + number + 1, &Observed::UNAVAILABLE);
        assert_eq!(past.checkpoint_age_us, held("checkpoint_stale"));
        assert_eq!(fired_on_entries("checkpoint-stale", &[past]), 1);
        let at = entry(&scene, current_at + number, &Observed::UNAVAILABLE);
        assert_eq!(at.checkpoint_age_us, held("checkpoint_stale.clean"));
        assert_eq!(fired_on_entries("checkpoint-stale", &[at]), 0);
        let unnamed = shard_at(token, 3, token.epoch.get() / 2);
        observe(&mut scene, Some(unnamed), Some(active()), token.exhid);
        let bare = entry(&scene, read_at + 2 * number, &Observed::UNAVAILABLE);
        assert_eq!((bare.checkpoint, bare.checkpoint_age_us), (None, None));
        assert_eq!(fired_on_entries("checkpoint-stale", &[bare]), 0);
    });
}

#[test]
fn an_entry_counts_a_begin_refused_at_the_client_s_share_at_client_and_at_no_other_cause() {
    let none = PutRefusals {
        journal: Some(0),
        class: Some(0),
        slots: Some(0),
        runs: Some(0),
        retired: Some(0),
        client: Some(0),
        other: Some(0),
    };
    super::put_tests::scene_with(OWNER, &super::owner_tests::PRINCIPALS, |mut scene| {
        assert_eq!(uploads(&mut scene), (none, Some(0)));
        let mut begin = |at: u16, name: u8| {
            let frame = scene.frame(
                1,
                Kind::PutBegin,
                super::put_tests::request(at, 1),
                name,
                |_| {},
            );
            scene.one(1, &frame).kind
        };
        assert_eq!(
            (begin(1, 5), begin(0, 6)),
            (Kind::PutAuthority, Kind::PutError)
        );
        assert_eq!(scene.owner.put_report().refused_peer_share, 1);
        let refused = PutRefusals {
            client: Some(1),
            ..none
        };
        assert_eq!(uploads(&mut scene), (refused, Some(0)));
    });
}
