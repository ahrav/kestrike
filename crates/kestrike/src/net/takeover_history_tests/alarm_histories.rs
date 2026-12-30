//! Five single-shard histories judged by the alarm catalog: a clean warm takeover, a takeover stopped after its
//! compare-and-swap and rerun by its host's restart, a takeover whose compare-and-swap reply is unknown, a takeover
//! over one damaged row unit, and a takeover of a shard whose suffix chain stands at its cap.
//!
//! The test plays the successor's driver. It runs each recovery step through one store client of the successor's
//! process and keeps one `RecoveryStatus` for the volume across the process's attempts. Each served tenure observes
//! its shard view from the store and yields its entry through `Owner::report_entry`, with the driver's part built
//! from that client's alarm, the client's tally gain over the baseline the driver takes at the tenure's start, and
//! the recovery status. The driver holds nothing else, so the rest of the driver's part reads unavailable. The
//! entry is read once the tenure opens its client session and once after it has read every object. An attempt that
//! refuses before any tenure publishes one entry of the driver's own: the volume, the shard, the role the record
//! names and the refused attempt's recovery part.
//! It shares the volume, the shard and the recovery part's source with the entry the fleet harness publishes for a
//! held process (`fleet::hosts`), and reads phase `Recovering` with no ended mark, since the attempt reruns. The world runs no
//! control-plane listing, so every entry's enumeration reads unavailable. Each record is sealed by the host's report
//! writer and accepted by the production reader (`alarm_tests::controls::sealed`), and every row of the catalog is
//! evaluated over the accepted views (`fleet::alarms::fired`).
//!
//! Each history's firings must equal its expected list, one entry per firing, so a missing row, an extra row and a
//! second firing of a row each fail it, and its published records must be the ones its script names. An entry of a
//! served tenure of these five carries no phase and no exit label: `Owner::report_entry` sets neither, the host
//! agent's seal adds both from a status, and a history with no duties holds no status to take them from. So a row
//! that filters on `entries.phase` or reads `entries.ended` reads nothing of their served tenures, `owner-stalled`
//! among them, and their expected lists hold no such row.
//!
//! A sixth history serves the tenure at the full chain under the production serving duties (`host::Duties`) with a
//! capture policy, where the five above hold no duties. The duties run the tenure's open, whose suffix reservation
//! the full chain refuses, and publish each status through their link; the status's entry is the one
//! `Owner::report_entry` builds over `Duties::observed`, and the driver seals each as one report under its
//! status's phase and exit label, as the host agent's seal does. The tenure serves no read, so its reports read
//! phase `serving` at one tenure and one served count and fire `owner-stalled`. While every capture start is
//! refused, the tenure owes its publication and the history fires `chain-at-cap`, `owner-stalled`,
//! `publication-stuck` and `replacement-refused`; its twin, whose capture publishes, fires `chain-at-cap` and
//! `owner-stalled`.
//!
//! The histories of a duties-run tenure over a device that answers, stands behind a stopped process or stalls are
//! in `device`. They seal each status's entry as `Owner::report_entry` built it, with no phase and no exit label,
//! as that module states.

use super::*;
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::report::alarm_tests::controls::{Step as Sealing, host_state, sealed};
use crate::failover::report::alarm_tests::{Fired, catalog};
use crate::failover::report::{
    Captures, Gauge, Observed, Phase, RecordedRole, RecoveryKind, RecoveryOutcome, RecoveryRefusal,
    RecoveryStatus, VolumeEntry,
};
use crate::failover::restart::Failed;
use crate::failover::takeover::{Check, Next};
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, StoreError, Tallied, Tally};

use super::fleet::alarms;

mod device;

/// The successor's process: its store client, the client's tally at the start of its served tenure, its volume's
/// recovery status and the records it published.
struct Driver {
    client: StoreClient<Shared, crate::storage::store::sim::MemLog>,
    /// `None` before the process serves a tenure: no tenure's calls exist to count.
    baseline: Option<Tally>,
    recovery: RecoveryStatus,
    sealed: Vec<Sealing>,
}

impl Driver {
    fn new(world: &World) -> Self {
        Self {
            client: store_client(&world.records),
            baseline: None,
            recovery: RecoveryStatus::NO_ATTEMPT,
            sealed: Vec::new(),
        }
    }

    /// The driver's part of an entry: the client's alarm, the client's tally gain over the tenure's baseline and
    /// the volume's recovery status. The driver holds no capture count, possibly-named set, owed publication or
    /// roll flag, so those parts read unavailable.
    fn observed(&self) -> Observed {
        let tally = self.client.outcomes();
        Observed {
            alarm: Some(self.client.alarm()),
            store: self.baseline.map(|baseline| tally.since(&baseline)),
            recovery: Some(self.recovery),
            ..Observed::UNAVAILABLE
        }
    }

    fn publish(&mut self, host: Host, entry: VolumeEntry) {
        self.sealed.push(Sealing::Report {
            host: host.get(),
            state: Box::new(host_state()),
            entries: vec![entry],
        });
    }

    /// Observes the shard view the store holds now and publishes `serving`'s entry through `Owner::report_entry`.
    /// The entry reads no phase and no exit label: `Owner::report_entry` sets neither, and a history with no duties
    /// holds no status to seal them from.
    fn served(&mut self, world: &World, host: Host, serving: &mut Serving<'_>) {
        let mut reads = store_client(&world.records);
        let shard = reads.read::<ShardRecord>(Key::Shard(world.shard));
        let shard = shard.expect("the shard record");
        let active = shard.value().active;
        let volume = reads.read::<VolumeRecord>(Key::Volume(active)).ok();
        let now = serving.time();
        (serving.owner).observe_shard_view(active, Some(&shard), None, volume.as_ref(), None, now);
        let entry = serving.owner.report_entry(now, &self.observed());
        let entry = entry.expect("an entry once the view names the volume");
        assert_eq!(
            (entry.phase, entry.ended),
            (None, None),
            "a served tenure's entry with no status behind it: {entry:?}"
        );
        self.publish(host, entry);
    }

    /// Publishes the entry of an attempt that refused before any tenure: the record's active volume and shard, the
    /// role the record names for `host`, and the refused attempt's recovery part.
    fn refused(&mut self, world: &World, host: Host, refusal: RecoveryRefusal) {
        self.recovery.refuse(refusal);
        let record = restart_tests::shard_now_of(&world.records, world.shard);
        let role = match record.owner == host {
            true => RecordedRole::Owner,
            false => RecordedRole::Standby,
        };
        let entry = VolumeEntry {
            volume: record.active,
            shard: world.shard,
            phase: Some(Phase::Recovering),
            recovery: self.recovery.recovery(0),
            ..crate::failover::report::tests::bare(record.active.as_str(), role)
        };
        self.publish(host, entry);
    }

    /// Completes the driver's running attempt, takes the client's tally as the tenure's baseline, serves `taken`
    /// warm and publishes the tenure's entry once its client session is active and once after it read every object.
    fn serve(&mut self, world: &mut World, host: Host, taken: Restarted) {
        self.recovery.complete();
        self.baseline = Some(self.client.outcomes());
        serve(world, taken, Source::Named, |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "a warm load");
            self.served(world, host, serving);
            serving.read_all(world);
            self.served(world, host, serving);
        });
    }

    /// Every firing of every catalog row over the published records.
    fn fired(&self, catalog: &serde_json::Value) -> Vec<Fired> {
        let (inputs, refused) = sealed(&self.sealed);
        assert_eq!(refused, [], "the reader accepts every published record");
        alarms::fired(catalog, &inputs)
    }
}

/// Starts a takeover attempt on the driver's recovery status and runs `host`'s standby takeover through `driver`'s
/// client, as [`World::takeover`] runs it, with the card stopping at `stop_at` and the store answering the
/// takeover's own calls by `arms`. A takeover that succeeds is fenced; the path returns beside the result.
fn take_over(
    world: &World,
    driver: &mut Driver,
    host: Host,
    (stop_at, arms): (Option<usize>, &[Arm]),
) -> (
    Result<Restarted, Refused>,
    crate::failover::takeover::Takeover<'static>,
) {
    let (mut card, local) = world.host(host);
    card.stop_at = stop_at;
    driver.recovery.start(RecoveryKind::Takeover, 0);
    super::fence_ahead(&world.records, world.shard, host);
    let path = takeover_of(&world.records, host);
    for &arm in arms {
        world.records.schedule(arm);
    }
    let taken = path.run(&mut driver.client, &local, &mut card);
    if let Ok(taken) = &taken {
        world.fence(taken);
    }
    (taken, path)
}

/// Starts a restart attempt, runs the same-host restart `refused`'s next step names through `driver`'s client, marks the driver's recovery
/// status as the lineage arm's when the restart took that arm, fences the tenure and returns it.
fn rerun(
    world: &World,
    driver: &mut Driver,
    host: Host,
    path: &crate::failover::takeover::Takeover<'static>,
    refused: &Refused,
) -> Restarted {
    let Next::Restart(restart) = path.next(refused) else {
        panic!("the refusal continues by the same-host restart: {refused:?}");
    };
    driver.recovery.start(RecoveryKind::Restart, 0);
    let (mut card, local) = world.host(host);
    let restarted = restart
        .run(&mut driver.client, &local, &mut card)
        .expect("the same-host restart");
    if restarted.lineage() {
        driver.recovery.lineage();
    }
    world.fence(&restarted);
    restarted
}

/// Runs the history `name` and returns the rows it must fire, one entry per firing, whether it first publishes a
/// refused attempt's record, and the driver that ran it.
fn history(name: &str) -> (Vec<&'static str>, bool, Driver) {
    let host = c_host();
    match name {
        "clean" => {
            let mut world = World::new(4, false);
            let mut driver = Driver::new(&world);
            let (taken, _) = take_over(&world, &mut driver, host, (None, &[]));
            driver.serve(&mut world, host, taken.expect("the takeover"));
            (Vec::new(), false, driver)
        }
        "stopped after its compare-and-swap" => {
            let mut world = World::new(4, false);
            let mut driver = Driver::new(&world);
            let (refused, path) = take_over(&world, &mut driver, host, (Some(3), &[]));
            let refused = refused.expect_err("the takeover stops at its first Report");
            assert_eq!(refused.check, Check::FirstReport(Failed(None)));
            let record = restart_tests::shard_now(&world.records);
            assert_eq!(record.owner, host, "the compare-and-swap committed");
            driver.refused(&world, host, RecoveryRefusal::from(&refused));
            let restarted = rerun(&world, &mut driver, host, &path, &refused);
            assert!(restarted.lineage(), "the rerun takes the lineage arm");
            driver.serve(&mut world, host, restarted);
            (Vec::new(), true, driver)
        }
        "unknown compare-and-swap" => {
            let mut world = World::new(4, false);
            let mut driver = Driver::new(&world);
            let arms = [Arm::Pass, Arm::Pass, Arm::Timeout { commit: true }];
            let (refused, path) = take_over(&world, &mut driver, host, (None, &arms));
            let refused = refused.expect_err("an unknown reply refuses the takeover");
            assert_eq!(refused.check, Check::TakeOver(StoreError::Unknown));
            let tallied = driver.client.outcomes().total(Tallied::Unknown);
            assert_eq!(tallied, 1, "the client tallied the reply before any tenure");
            driver.refused(&world, host, RecoveryRefusal::from(&refused));
            let restarted = rerun(&world, &mut driver, host, &path, &refused);
            assert!(restarted.lineage(), "the rerun takes the lineage arm");
            driver.serve(&mut world, host, restarted);
            (vec!["unknown-recovery-write"], true, driver)
        }
        "one damaged row unit" => {
            let mut world = World::new(50, false);
            let last = world.objects.last().expect("an object").n;
            let (row, _) = world.units(last);
            let lost = world.on_unit(row);
            assert!(
                !lost.is_empty() && lost.len() < 50,
                "the row unit holds some objects"
            );
            world.corrupt(row);
            let mut driver = Driver::new(&world);
            let (taken, _) = take_over(&world, &mut driver, host, (None, &[]));
            driver.serve(&mut world, host, taken.expect("the takeover"));
            (vec!["retention-damage"], false, driver)
        }
        "a chain at its cap" => {
            let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Full);
            let mut driver = Driver::new(&world);
            let (taken, _) = take_over(&world, &mut driver, host, (None, &[]));
            driver.serve(&mut world, host, taken.expect("the takeover"));
            (vec!["chain-at-cap"], false, driver)
        }
        _ => unreachable!("a named history"),
    }
}

const HISTORIES: [&str; 5] = [
    "clean",
    "stopped after its compare-and-swap",
    "unknown compare-and-swap",
    "one damaged row unit",
    "a chain at its cap",
];

/// The rows of `fired`, one entry per firing, sorted.
fn listed(fired: &[Fired]) -> Vec<String> {
    let mut rows: Vec<String> = fired.iter().map(|fired| fired.row.clone()).collect();
    rows.sort_unstable();
    rows
}

/// Each history's sealed entries fire exactly its expected rows, once each: a clean takeover and a takeover stopped
/// after its compare-and-swap, whose host's restart takes the lineage arm and serves, fire none; an unknown
/// compare-and-swap reply fires `unknown-recovery-write` on the refused attempt's record, a damaged row unit
/// `retention-damage` once for the tenure across its two entries, and a suffix chain at its cap `chain-at-cap`. A
/// rerun history seals the refused attempt's entry, with no tenure, and then two completed entries of one served
/// tenure, and every other history those two. Each served entry carries the driver's part as the driver holds it:
/// the unknown replies of the tenure's own store calls, so the unknown compare-and-swap reply, which the client
/// tallied before the tenure, reads in neither served entry, and unavailable capture counts, quarantine gauge,
/// publication signal and roll flags.
#[test]
fn each_single_shard_history_fires_exactly_its_expected_alarm_rows() {
    let shipped = catalog();
    for name in HISTORIES {
        let (expected, rerun, driver) = history(name);
        let fired = listed(&driver.fired(&shipped));
        // Each record holds one entry: a refused attempt's with no tenure, then two completed ones of one tenure.
        let entries: Vec<&VolumeEntry> = (driver.sealed.iter())
            .map(|record| match record {
                Sealing::Report { entries, .. } if entries.len() == 1 => &entries[0],
                other => panic!("{name}: a record other than a one-entry report: {other:?}"),
            })
            .collect();
        let published: Vec<_> = (entries.iter())
            .map(|entry| (entry.recovery.outcome, entry.tenure))
            .collect();
        let (attempt, served) = published.split_at(usize::from(rerun));
        assert_eq!(
            attempt,
            vec![(Some(RecoveryOutcome::Refused), None); usize::from(rerun)],
            "{name}"
        );
        let tenure = served.first().and_then(|(_, tenure)| *tenure);
        assert!(tenure.is_some(), "{name}: the served tenure");
        assert_eq!(
            served,
            [(Some(RecoveryOutcome::Completed), tenure); 2],
            "{name}"
        );
        for entry in &entries[usize::from(rerun)..] {
            // The tenure makes no call through the driver's client, so its tally gains nothing.
            assert_eq!(entry.store.unknown, Some(0), "{name}: the tenure's calls");
            let captures = Captures {
                refused: None,
                abandoned: None,
                side_list: false,
            };
            assert_eq!(entry.captures, captures, "{name}");
            assert_eq!(entry.pressure.quarantine, Gauge::Unavailable, "{name}");
            let roll = (entry.publication_due, entry.roll_due, entry.roll_active);
            assert_eq!(roll, (None, None, None), "{name}: the signal and the flags");
        }
        assert_eq!(fired, expected, "{name}: the fired rows");
        if rerun && !expected.is_empty() {
            let (inputs, _) = sealed(&driver.sealed[..1]);
            let first = listed(&alarms::fired(&shipped, &inputs));
            assert_eq!(
                first, expected,
                "{name}: the refused attempt's record fires the row"
            );
        }
    }
}

/// The production serving duties of a single-shard tenure, over the world's store.
type Served<'w> = crate::host::Duties<'w, Shared, crate::storage::store::sim::MemLog, TestPlatform>;

/// Serves the tenure of C's clean takeover of `world`'s shard under the production serving duties, with a capture
/// policy whose starts admit at most `slot_bound` storage slots and a link whose statuses come every `status_us`
/// microseconds, and runs `body` over the tenure's world, the tenure, its duties, their link and the driver. The
/// duties take the fleet's periods over the world's bounds and the world's suffix bounds, and they carry the
/// driver's recovery status, which reads the completed takeover. Returns the driver with what `body` returned.
fn serve_under_duties<R>(
    mut world: World,
    (slot_bound, status_us): (usize, u64),
    body: impl for<'t, 'w> FnOnce(
        &'t mut World,
        &'t mut Serving<'w>,
        Served<'w>,
        &'static crate::host::Link,
        &'t mut Driver,
    ) -> R,
) -> (Driver, R) {
    use crate::host::duties::capture_tests::policy_bounded;
    use crate::host::duties::step_tests::NEVER;
    let host = c_host();
    let mut driver = Driver::new(&world);
    let (taken, _) = take_over(&world, &mut driver, host, (None, &[]));
    driver.recovery.complete();
    let link: &'static crate::host::Link = Box::leak(Box::default());
    let linked = crate::host::duties::Linked {
        link,
        run: crate::host::link::tests::run(1),
        status_us,
        recovery: Some(driver.recovery),
        ended: None,
    };
    let taken = taken.expect("the takeover");
    let played = serve(
        &mut world,
        taken,
        Source::Named,
        |world, serving, outcome| {
            assert_eq!(outcome, MetadataOutcome::Open, "a warm load");
            // The capture's helpers run on this thread, so a pass takes the same turns in every run.
            let _inline = Inline::set();
            let log = crate::storage::store::sim::MemLog::default();
            let client = StoreClient::open(world.records.clone(), log);
            let periods = super::fleet::duty_periods(&world.bounds);
            let duties = capturing_duties(
                serving,
                host,
                client.expect("the duties' store client"),
                (periods, policy_bounded(NEVER, slot_bound)),
            );
            body(world, serving, duties.linked(linked), link, &mut driver)
        },
    );
    (driver, played)
}

/// Serves the tenure of C's takeover of a shard whose chain stands at its cap under the production serving duties,
/// with a capture policy whose starts admit at most `slot_bound` storage slots and a link, until `limit` statuses
/// carried an entry. The tenure's clock moves, so its authority reports as a fleet tenure's does, and the duties
/// take the fleet's periods and the world's suffix bounds. They publish a status every [`STATUS_VIEWS`] view
/// periods. The driver seals each status's entry as one report of C, under the status's phase and exit label as
/// the host agent seals it. Returns the driver, whether the tenure's log was open at the end and how many suffixes
/// the stored record named then.
fn duties_at_a_full_chain(slot_bound: usize, limit: usize) -> (Driver, bool, usize) {
    let host = c_host();
    let (mut world, _) = suffixed(1, Suffix::Certified, Chain::Full);
    world.set_moving_clock(honest(0));
    let status_us = STATUS_VIEWS * super::fleet::DUTY_VIEW_US;
    let (driver, ended) = serve_under_duties(
        world,
        (slot_bound, status_us),
        |world, serving, mut duties, link, driver| {
            let mut collected = false;
            while driver.sealed.len() < limit {
                let now = serving.step();
                let exit = duties.turn(&mut serving.owner, now);
                assert_eq!(exit, None, "the tenure keeps serving");
                if let Some(status) = link.status.take() {
                    // A status with no entry behind the first collected entry would join two runs of reports into
                    // one window, so the case fails on one.
                    assert!(
                        status.entry.is_some() || !collected,
                        "a published status with no entry behind the first entry"
                    );
                    let Some(entry) = status.entry else {
                        continue;
                    };
                    collected = true;
                    // The host agent seals a status's entry, one of the status's tenure, volume and shard, under the
                    // status's phase and exit label (`Agent::seal`).
                    assert_eq!(
                        (entry.tenure, entry.volume, entry.shard),
                        (status.tenure, status.volume, status.shard),
                        "the entry is its status's"
                    );
                    let entry = VolumeEntry {
                        phase: Some(status.phase),
                        ended: status.ended,
                        ..entry
                    };
                    driver.publish(host, entry);
                }
            }
            let open = serving.storage.with_suffix(|log| log.is_open()) == Ok(true);
            let record = restart_tests::shard_now_of(&world.records, world.shard);
            (open, record.ancestry.as_slice().len())
        },
    );
    (driver, ended.0, ended.1)
}

/// The status period of [`duties_at_a_full_chain`], in view periods. The row's window counts reports, and the
/// capture pass of this world, its walk, its paced unit writes and its Publish, outlasts six view periods: with a
/// status every view period the twin reads the publication owed on seven reports and fires the row. At four view
/// periods a status the pass ends inside the window.
const STATUS_VIEWS: u64 = 4;

/// The entries `driver` sealed, one a report.
fn sealed_entries(driver: &Driver) -> Vec<VolumeEntry> {
    (driver.sealed.iter())
        .map(|record| match record {
            Sealing::Report { entries, .. } if entries.len() == 1 => entries[0],
            other => panic!("a record other than a one-entry report: {other:?}"),
        })
        .collect()
}

/// The serving plateau the sealed `entries` of a duties-run tenure hold, read from what each status sampled: every
/// entry reads phase `serving` with no exit label, the owner's role, one tenure and a served count of zero. The
/// tenure serves no read, so the count stays at zero, and the entries are a baseline and at least the window of
/// `owner-stalled` of flat reports.
fn plateau(entries: &[VolumeEntry]) {
    use crate::failover::report::alarm_tests::window_of;
    let first = entries.first().expect("a sealed entry");
    assert!(first.tenure.is_some(), "{first:?}");
    for entry in entries {
        let sampled = (entry.phase, entry.ended, entry.role);
        let serving = (Some(Phase::Serving), None, Some(RecordedRole::Owner));
        assert_eq!(sampled, serving, "{entry:?}");
        let counted = (entry.tenure, entry.served);
        assert_eq!(counted, (first.tenure, Some(0)), "{entry:?}");
    }
    assert!(entries.len() > window_of("owner-stalled"), "{entries:?}");
}

/// A tenure the production serving duties run at a full chain owes the Publish that reopens its log. While every
/// capture start is refused, each status reports `publication_due` as true, full ancestry, and an unavailable
/// suffix backlog, and the history fires `chain-at-cap`, `owner-stalled`, `publication-stuck` and
/// `replacement-refused`, once each. Its twin,
/// whose capture publishes, opens its log over a record that names the tenure's suffix alone and fires
/// `chain-at-cap` once, on the reports before the Publish, `owner-stalled` once and no `publication-stuck`.
/// Neither tenure serves a read, so the sealed entries of each hold the serving [`plateau`] that `owner-stalled`
/// reads.
#[test]
fn a_duties_run_tenure_at_a_full_chain_fires_publication_stuck_while_its_publication_is_held() {
    use crate::failover::records::MAX_CHAIN;
    use crate::failover::report::alarm_tests::{fired_on_entries, window_of};
    let shipped = catalog();
    // Twice the window of `publication-stuck`, and no fewer entries than a baseline and the window of
    // `owner-stalled`.
    let limit = (2 * window_of("publication-stuck") + 4).max(window_of("owner-stalled") + 1);
    let (held, open, chain) = duties_at_a_full_chain(1, limit);
    assert_eq!((open, chain), (false, MAX_CHAIN), "the held publication");
    let entries = sealed_entries(&held);
    plateau(&entries);
    assert_eq!(
        listed(&held.fired(&shipped)),
        [
            "chain-at-cap",
            "owner-stalled",
            "publication-stuck",
            "replacement-refused"
        ],
        "the held publication"
    );
    for entry in &entries {
        let read = (
            entry.publication_due,
            entry.pressure.ancestry,
            entry.suffix.blocks,
        );
        let owed = (Some(true), Gauge::known(4, 4), Gauge::Unavailable);
        assert_eq!(read, owed, "{entry:?}");
    }
    let refused = entries.last().and_then(|entry| entry.captures.refused);
    assert!(
        refused >= Some(1),
        "the capture starts are refused: {refused:?}"
    );
    let (published, open, chain) = duties_at_a_full_chain(1 << 12, limit);
    assert_eq!((open, chain), (true, 1), "the committed publication");
    let entries = sealed_entries(&published);
    let owed = (entries.iter()).take_while(|entry| entry.publication_due == Some(true));
    let owed = owed.count();
    assert!(
        (1..window_of("publication-stuck")).contains(&owed),
        "the Publish commits inside the window: {owed}"
    );
    for entry in &entries[owed..] {
        assert_eq!(entry.publication_due, Some(false), "{entry:?}");
    }
    // The full chain is reported on the statuses that still owe the Publish alone, so `chain-at-cap` has fired by
    // then; the whole list below holds it to that one firing.
    let ahead = fired_on_entries("chain-at-cap", &entries[..owed]);
    assert_eq!(ahead, 1, "{entries:?}");
    plateau(&entries);
    assert_eq!(
        listed(&published.fired(&shipped)),
        ["chain-at-cap", "owner-stalled"],
        "the committed publication"
    );
}
