use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;

use crate::failover::attachments::Unlisted;
use crate::failover::loss::Health;
use crate::failover::records::{ERA, Host, Reach, VolumeId};
use crate::failover::report::tests as report_tests;
use crate::failover::report::{
    BOOTS, BootAdmission, BuildIdentity, Gauge, HostReport, Reader, ReportKey, VolumeEntry, Writer,
    field_at,
};
use crate::failover::sim::host;
use crate::failover::standbys::Zone as ZoneNumber;
use crate::failover::standbys::tests::report_of;
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::directory::{Directory, DirectoryState, ReconcilerProjection};
use crate::failover::zone_loop::evidence::*;

use super::config::{bounds, config_of};
use super::directory::{directory, instance, listing, report_keys};

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const START: u64 = 1_000 * S;

fn report(writer: u64, sequence: u64) -> HostReport {
    let mut report = report_of(host(writer), Gauge::Unavailable, Gauge::Unavailable);
    report.sequence = sequence;
    report
}

fn listed(number: u64, state: InstanceState, checks: StatusCheck) -> Instance {
    Instance {
        instance: instance(number),
        state,
        system_check: StatusCheck::Ok,
        instance_check: checks,
    }
}

fn running(number: u64) -> Instance {
    listed(number, InstanceState::Running, StatusCheck::Ok)
}

fn stopped(number: u64) -> Instance {
    listed(number, InstanceState::Stopped, StatusCheck::NotApplicable)
}

fn impaired(number: u64) -> Instance {
    listed(number, InstanceState::Running, StatusCheck::Impaired)
}

fn terminated(number: u64) -> Instance {
    listed(
        number,
        InstanceState::Terminated,
        StatusCheck::NotApplicable,
    )
}

/// Distinct tick counts and dwell times let tests detect swapped thresholds.
fn custom_bounds() -> ZoneBounds {
    let mut config = config_of(8);
    config.absent_ticks = 3;
    config.loss_ticks = 4;
    config.stopped_dwell_us = 200 * S;
    config.impaired_dwell_us = 120 * S;
    config.validate().unwrap()
}

fn paced_bounds() -> ZoneBounds {
    let mut config = config_of(8);
    config.report_period_us = 20 * S;
    config.tick_us = 5 * S;
    config.fresh_periods = 4;
    config.silent_periods = 5;
    config.validate().unwrap()
}

struct Zone {
    rule: HostRule,
    directory: Directory<ReconcilerProjection>,
    reports: ReportMemory,
    slots: Slots,
    instances: InstanceMemory,
    tick: u64,
}

/// The slots a reader keeps each host's boots in while it keeps fewer than [`BOOTS`] of them: a boot keeps the slot
/// of its first report.
#[derive(Default)]
struct Slots(BTreeMap<Host, Vec<[u8; 16]>>);

impl Slots {
    fn admission(&mut self, report: &HostReport) -> BootAdmission {
        let boots = self.0.entry(report.writer.host).or_default();
        match boots.iter().position(|&boot| boot == report.writer.boot) {
            Some(slot) => BootAdmission::Kept { slot },
            None => {
                assert!(boots.len() < BOOTS, "a test feeds at most {BOOTS} boots");
                boots.push(report.writer.boot);
                BootAdmission::New {
                    slot: boots.len() - 1,
                }
            }
        }
    }
}

impl Zone {
    fn with(bounds: &ZoneBounds, directory: Directory<ReconcilerProjection>) -> Self {
        let mut reports = ReportMemory::default();
        reports.track(&directory, START);
        Self {
            rule: HostRule::of(bounds),
            directory,
            reports,
            slots: Slots::default(),
            instances: InstanceMemory::new(bounds),
            tick: 0,
        }
    }

    fn of(directory: Directory<ReconcilerProjection>) -> Self {
        Self::with(&bounds(), directory)
    }

    fn new() -> Self {
        Self::of(directory(1, 1))
    }

    fn redirect(&mut self, directory: Directory<ReconcilerProjection>, now_us: u64) {
        self.reports.track(&directory, now_us);
        self.directory = directory;
    }

    fn report(&mut self, sequence: u64, now_us: u64) {
        self.accept(report(1, sequence), now_us);
    }

    fn accept(&mut self, report: HostReport, now_us: u64) {
        let admission = self.slots.admission(&report);
        self.reports.accepted(report, admission, now_us);
    }

    fn observe(
        &mut self,
        listing: Result<&[Instance], Unlisted>,
        now_us: u64,
    ) -> Result<(), Unlisted> {
        self.tick += 1;
        (self.instances).observe(&self.directory, listing, self.tick, now_us)
    }

    fn list(&mut self, listing: Result<&[Instance], Unlisted>, now_us: u64) {
        let failed = listing.is_err();
        assert_eq!(self.observe(listing, now_us).is_err(), failed);
    }

    fn relist(&mut self, listing: &[Instance], now_us: u64) {
        let tick = self.tick;
        (self.instances)
            .observe(&self.directory, Ok(listing), tick, now_us)
            .unwrap();
    }

    fn hold(&mut self, listing: &[Instance], from_us: u64, to_us: u64) {
        let mut now_us = from_us;
        while now_us < to_us {
            self.list(Ok(listing), now_us);
            now_us += TICK;
        }
        self.list(Ok(listing), to_us);
    }

    fn evidence(&self, number: u64) -> InstanceEvidence {
        self.instances.evidence(host(number), self.tick)
    }

    fn verdict(&self, now_us: u64) -> HostEvidence {
        self.verdict_of(1, now_us)
    }

    fn verdict_of(&self, number: u64, now_us: u64) -> HostEvidence {
        self.verdict_by(host_evidence, number, now_us)
    }

    fn verdict_by(&self, verdict: Verdict, number: u64, now_us: u64) -> HostEvidence {
        let state = self.directory.host(host(number)).unwrap().state;
        let silence = self.reports.silence(host(number), now_us);
        verdict(&self.rule, state, silence, self.evidence(number))
    }

    /// `loop_verdict` computes the verdict that `ZoneLoop::verdicts` gives host 1.
    fn loop_verdict(&self, now_us: u64) -> HostEvidence {
        let state = self.directory.host(host(1)).unwrap().state;
        let silence = self.reports.silence(host(1), now_us);
        let answered_us = self.reports.answered_us(host(1), now_us);
        tick_evidence(&self.rule, state, silence, answered_us, self.evidence(1))
    }
}

type Verdict = fn(&HostRule, DirectoryState, Silence, InstanceEvidence) -> HostEvidence;

fn renamed(hosts: u64) -> Directory<ReconcilerProjection> {
    let mut renamed = listing(hosts, 1);
    renamed.version = 2;
    renamed.hosts[0].instance = instance(9);
    let keys = report_keys(&renamed);
    Directory::new(renamed, keys).unwrap()
}

fn silence(advanced: bool, silent_us: u64) -> Silence {
    Silence {
        advanced,
        silent_us,
    }
}

#[test]
fn an_advanced_report_inside_the_fresh_window_is_live() {
    let mut zone = Zone::new();
    zone.report(7, START + S);
    zone.list(Ok(&[running(1)]), START + S);
    assert_eq!(zone.verdict(START + S), HostEvidence::Unknown);
    zone.report(8, START + 10 * S);
    zone.hold(&[running(1)], START + 10 * S, START + 40 * S);
    assert_eq!(zone.verdict(START + 40 * S), HostEvidence::Live);
    zone.list(Ok(&[running(1)]), START + 41 * S);
    assert_eq!(zone.verdict(START + 41 * S), HostEvidence::Unknown);
    zone.report(8, START + 41 * S);
    assert_eq!(zone.verdict(START + 41 * S), HostEvidence::Unknown);
}

#[test]
fn an_earlier_report_of_the_current_boot_extends_no_freshness() {
    let mut zone = Zone::new();
    zone.report(7, START);
    zone.report(8, START + S);
    zone.report(7, START + 50 * S);
    zone.report(8, START + 50 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 50 * S),
        silence(true, 49 * S)
    );
    zone.list(Ok(&[running(1)]), START + 50 * S);
    assert_eq!(zone.verdict(START + 50 * S), HostEvidence::Unknown);
}

#[test]
fn a_new_boot_at_the_same_sequence_is_an_advance() {
    let mut zone = Zone::new();
    zone.report(3, START);
    let mut rebooted = report(1, 3);
    rebooted.writer.boot = [0x5c; 16];
    zone.accept(rebooted.clone(), START + 50 * S);
    zone.list(Ok(&[running(1)]), START + 50 * S);
    assert_eq!(zone.verdict(START + 50 * S), HostEvidence::Live);
}

#[test]
fn a_report_of_a_superseded_boot_is_no_advance_and_the_live_boot_advances_again() {
    let mut zone = Zone::new();
    zone.report(1, START);
    let mut rebooted = report(1, 1);
    rebooted.writer.boot = [0x5c; 16];
    zone.accept(rebooted.clone(), START + S);
    let stamped = silence(true, 49 * S);
    assert_eq!(zone.reports.silence(host(1), START + 50 * S), stamped);
    zone.report(2, START + 50 * S);
    assert_eq!(zone.reports.silence(host(1), START + 50 * S), stamped);
    zone.report(2, START + 55 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 55 * S),
        silence(true, 54 * S)
    );
    rebooted.sequence = 2;
    zone.accept(rebooted.clone(), START + 60 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 60 * S),
        silence(true, 0)
    );
    rebooted.sequence = 3;
    zone.accept(rebooted.clone(), START + 70 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 70 * S),
        silence(true, 0)
    );
    zone.report(3, START + 80 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 80 * S),
        silence(true, 10 * S)
    );
}

/// Each earlier boot holds its own rise since the last stamp, so a rise of another earlier boot leaves it, and
/// every stamp clears them all: a current-boot advance, a promotion and a new boot.
#[test]
fn each_earlier_boot_holds_its_own_rise_until_a_stamp() {
    let mut zone = Zone::new();
    let of_boot = |boot: u8, sequence: u64| {
        let mut report = report(1, sequence);
        report.writer.boot = [boot; 16];
        report
    };
    let held = |zone: &Zone| {
        let latest = zone.reports.latest(host(1)).unwrap();
        (latest.writer.boot[0], latest.sequence)
    };
    let stamped = |zone: &Zone, now_us: u64| zone.reports.silence(host(1), now_us).silent_us;
    zone.accept(of_boot(1, 1), START);
    zone.accept(of_boot(2, 1), START + S);
    zone.accept(of_boot(3, 1), START + 2 * S);
    zone.accept(of_boot(1, 2), START + 10 * S);
    zone.accept(of_boot(2, 2), START + 20 * S);
    assert_eq!(stamped(&zone, START + 20 * S), 18 * S);
    zone.accept(of_boot(1, 3), START + 30 * S);
    assert_eq!((stamped(&zone, START + 30 * S), held(&zone)), (0, (1, 3)));
    zone.accept(of_boot(2, 3), START + 40 * S);
    assert_eq!(
        (stamped(&zone, START + 40 * S), held(&zone)),
        (10 * S, (1, 3))
    );
    zone.accept(of_boot(2, 4), START + 50 * S);
    assert_eq!((stamped(&zone, START + 50 * S), held(&zone)), (0, (2, 4)));
    zone.accept(of_boot(1, 4), START + 60 * S);
    zone.accept(of_boot(4, 1), START + 70 * S);
    assert_eq!((stamped(&zone, START + 70 * S), held(&zone)), (0, (4, 1)));
    zone.accept(of_boot(1, 5), START + 80 * S);
    assert_eq!(
        (stamped(&zone, START + 80 * S), held(&zone)),
        (10 * S, (4, 1))
    );
    zone.accept(of_boot(4, 2), START + 90 * S);
    zone.accept(of_boot(1, 6), START + 100 * S);
    assert_eq!(
        (stamped(&zone, START + 100 * S), held(&zone)),
        (10 * S, (4, 2))
    );
}

/// A report the memory already recorded, of a superseded boot or of the current one, leaves the memory as it was.
/// A recorded earlier boot's first higher sequence marks it returning and keeps the current boot, the held report
/// and the last stamp; repeats of recorded reports keep the mark, and the returning boot's next higher sequence
/// makes it current and holds its report.
#[test]
fn a_report_the_memory_already_recorded_keeps_the_current_boot_and_the_held_report() {
    let mut zone = Zone::new();
    zone.report(1, START);
    let mut rebooted = report(1, 1);
    rebooted.writer.boot = [0x5c; 16];
    zone.accept(rebooted.clone(), START + S);
    zone.report(2, START + 50 * S);
    let first_boot = report(1, 2).writer.boot;
    let held = |zone: &Zone| {
        let latest = zone.reports.latest(host(1));
        latest.map(|report| (report.writer.boot, report.sequence))
    };
    let unchanged = |zone: &Zone| {
        assert_eq!(held(zone), Some(([0x5c; 16], 1)));
        assert_eq!(zone.reports.answered_us(host(1), START + 60 * S), 10 * S);
        assert_eq!(
            zone.reports.silence(host(1), START + 60 * S),
            silence(true, 59 * S)
        );
    };
    unchanged(&zone);
    zone.accept(rebooted, START + 55 * S);
    unchanged(&zone);
    zone.report(1, START + 56 * S);
    unchanged(&zone);
    zone.report(2, START + 57 * S);
    unchanged(&zone);
    zone.report(3, START + 60 * S);
    assert_eq!(held(&zone), Some((first_boot, 3)));
    assert_eq!(
        zone.reports.silence(host(1), START + 60 * S),
        silence(true, 0)
    );
}

struct Sealer {
    writer: Writer,
    elapsed_us: u64,
}

const KEY: [u8; 32] = [0x2d; 32];

impl Sealer {
    fn new() -> Self {
        let period = NonZeroU64::new(TICK).unwrap();
        Self {
            writer: Writer::new(host(1), &KEY, period).unwrap(),
            elapsed_us: 0,
        }
    }

    fn seal(&mut self, sealed_at_us: u64) -> Vec<u8> {
        let build = BuildIdentity {
            era: ERA,
            digest: None,
        };
        let state = report_tests::unobserved(build, report_tests::unavailable_headroom());
        let bytes = self.writer.seal(&state, &[], sealed_at_us, self.elapsed_us);
        self.elapsed_us += TICK;
        bytes.unwrap()
    }
}

/// The boot nonce in the header of the sealed report `sealed`: the 16 bytes after the magic (4), the schema (2) and
/// the writer host (8).
pub(crate) fn sealed_boot(sealed: &[u8]) -> [u8; 16] {
    field_at(sealed, 14)
}

fn intake(reader: &mut Reader, reports: &mut ReportMemory, bytes: &[u8], now_us: u64) {
    let accepted = reader.accept_boot(bytes, |_| Some(ReportKey::derive(&KEY)));
    let (report, admission) = accepted.unwrap();
    reports.accepted(report, admission, now_us);
}

#[test]
fn a_delayed_report_of_another_boot_stamps_once_and_the_live_boot_stamps_again() {
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    let mut reader = Reader::default();
    let (mut live, mut stale) = (Sealer::new(), Sealer::new());
    let old = stale.seal(1_000);
    intake(&mut reader, &mut reports, &live.seal(2_000), START + S);
    intake(&mut reader, &mut reports, &live.seal(2_001), START + 10 * S);
    assert_eq!(
        reports.silence(host(1), START + 20 * S),
        silence(true, 10 * S)
    );
    assert_eq!(
        reports.gap_us(host(1)),
        Some(9 * S),
        "the live boot's advance"
    );
    intake(&mut reader, &mut reports, &old, START + 20 * S);
    assert_eq!(reports.silence(host(1), START + 20 * S), silence(true, 0));
    assert_eq!(reports.gap_us(host(1)), None, "the stale boot's report");
    intake(&mut reader, &mut reports, &live.seal(2_002), START + 30 * S);
    assert_eq!(
        reports.silence(host(1), START + 30 * S),
        silence(true, 10 * S)
    );
    intake(&mut reader, &mut reports, &live.seal(2_003), START + 40 * S);
    assert_eq!(reports.silence(host(1), START + 40 * S), silence(true, 0));
}

/// Reports from the current boot keep the host live past the silent window and the impaired dwell even when
/// reports from the earlier boot arrive between them.
#[test]
fn reports_alternating_between_two_recorded_boots_keep_the_host_live() {
    let mut zone = Zone::new();
    let mut reader = Reader::default();
    let (mut earlier, mut current) = (Sealer::new(), Sealer::new());
    intake(&mut reader, &mut zone.reports, &earlier.seal(1_000), START);
    intake(
        &mut reader,
        &mut zone.reports,
        &current.seal(2_000),
        START + S,
    );
    let mut now_us = START + S;
    for period in 1..=20 {
        now_us = START + period * TICK;
        let delayed = earlier.seal(1_000 + period);
        intake(&mut reader, &mut zone.reports, &delayed, now_us);
        now_us += S;
        let live = current.seal(2_000 + period);
        intake(&mut reader, &mut zone.reports, &live, now_us);
        zone.list(Ok(&[impaired(1)]), now_us);
    }
    assert_eq!(zone.verdict(now_us), HostEvidence::Live);
    assert_eq!(zone.reports.silence(host(1), now_us), silence(true, 0));
}

/// Once a third boot becomes current, alternating reports from the two earlier boots keep the last advance within
/// `TICK`, and the host reads live in the raw verdict and in the loop's.
#[test]
fn two_earlier_boots_that_alternate_keep_the_running_host_live() {
    let mut zone = Zone::new();
    let mut reader = Reader::default();
    let (mut backlog, mut running, mut stray) = (Sealer::new(), Sealer::new(), Sealer::new());
    intake(&mut reader, &mut zone.reports, &backlog.seal(1_000), START);
    let first = running.seal(2_000);
    intake(&mut reader, &mut zone.reports, &first, START + S);
    let stray = stray.seal(500);
    intake(&mut reader, &mut zone.reports, &stray, START + 2 * S);
    let mut now_us = START + 2 * S;
    for period in 1..=20 {
        now_us = START + period * TICK;
        let delayed = backlog.seal(1_000 + period);
        intake(&mut reader, &mut zone.reports, &delayed, now_us);
        now_us += S;
        let live = running.seal(2_000 + period);
        intake(&mut reader, &mut zone.reports, &live, now_us);
        zone.list(Ok(&[impaired(1)]), now_us);
    }
    let silent_us = zone.reports.silence(host(1), now_us).silent_us;
    assert!(silent_us <= TICK, "the last stamp is {silent_us} us old");
    assert_eq!(zone.verdict(now_us), HostEvidence::Live);
    assert_eq!(zone.loop_verdict(now_us), HostEvidence::Live);
}

/// After five boots the latest report is the fifth boot's, the boot its sealed bytes name, though that boot took
/// the slot of the boot that was current. Delayed higher sequences of the boots the reader still keeps stamp no
/// advance and leave that report latest, so a terminated instance never reads `Conflict` and reads lost once the
/// last advance is past the silent window.
#[test]
fn a_delayed_report_of_a_boot_the_reader_keeps_stamps_no_advance() {
    let mut zone = Zone::new();
    let mut reader = Reader::default();
    let mut boots: Vec<Sealer> = (0..5).map(|_| Sealer::new()).collect();
    let order = [(1, 2_000), (2, 3_000), (3, 4_000), (0, 1_000), (4, 5_000)];
    let mut now_us = START;
    let mut last_boot = [0; 16];
    for (boot, sealed_at_us) in order {
        let bytes = boots[boot].seal(sealed_at_us);
        last_boot = sealed_boot(&bytes);
        intake(&mut reader, &mut zone.reports, &bytes, now_us);
        now_us += S;
    }
    let last = now_us - S;
    let held = |zone: &Zone| zone.reports.latest(host(1)).unwrap().writer.boot;
    assert_eq!(held(&zone), last_boot);
    zone.hold(&[terminated(1)], last, last + 50 * S);
    let delayed = [(1, 2_010), (2, 3_010), (3, 4_010)];
    for (window, (boot, sealed_at_us)) in (1..).zip(delayed) {
        let at = last + window * 55 * S;
        zone.hold(&[terminated(1)], at - 5 * S, at);
        let bytes = boots[boot].seal(sealed_at_us);
        intake(&mut reader, &mut zone.reports, &bytes, at);
        assert_eq!(
            zone.reports.silence(host(1), at),
            silence(true, at - last),
            "the delayed report of boot {boot} stamped an advance"
        );
        assert_eq!(held(&zone), last_boot);
        assert_ne!(zone.verdict(at), HostEvidence::Conflict);
        assert_ne!(zone.loop_verdict(at), HostEvidence::Conflict);
    }
    assert_eq!(zone.verdict(last + 165 * S), HostEvidence::Lost);
}

/// A memory that restarts beside a reader that keeps its boots, as on a directory that names another instance,
/// takes the first report as its baseline, and the later delayed reports of the boots the reader keeps stamp no
/// advance, so the terminated instance reads lost a silent window after the baseline.
#[test]
fn a_restarted_memory_stamps_no_boot_the_reader_keeps() {
    let mut zone = Zone::new();
    let mut reader = Reader::default();
    let mut boots: Vec<Sealer> = (0..3).map(|_| Sealer::new()).collect();
    for (boot, sealer) in (0u64..).zip(boots.iter_mut()) {
        let bytes = sealer.seal(1_000 * (boot + 1));
        intake(&mut reader, &mut zone.reports, &bytes, START + boot * S);
    }
    zone.redirect(renamed(1), START + 3 * S);
    for (boot, sealer) in (0u64..).zip(boots.iter_mut()) {
        let bytes = sealer.seal(1_000 * (boot + 1) + 10);
        intake(
            &mut reader,
            &mut zone.reports,
            &bytes,
            START + (boot + 1) * TICK,
        );
    }
    let baseline = START + TICK;
    assert_eq!(
        zone.reports.silence(host(1), START + 3 * TICK),
        silence(false, 2 * TICK)
    );
    let lost = baseline + 61 * S;
    zone.hold(&[terminated(9)], START + 3 * TICK, lost);
    assert_eq!(zone.verdict(lost), HostEvidence::Lost);
    assert_eq!(zone.loop_verdict(lost), HostEvidence::Unknown);
    let answered = START + 3 * TICK + 61 * S;
    zone.hold(&[terminated(9)], lost, answered);
    assert_eq!(zone.loop_verdict(answered), HostEvidence::Lost);
}

#[test]
fn a_boot_beyond_the_recorded_boots_drops_the_oldest() {
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    let mut reader = Reader::default();
    let mut sealers: Vec<Sealer> = (0..=BOOTS).map(|_| Sealer::new()).collect();
    let mut now = START;
    for (boot, sealer) in (0u64..).zip(sealers.iter_mut()) {
        now += TICK;
        intake(&mut reader, &mut reports, &sealer.seal(1_000 + boot), now);
    }
    assert_eq!(reports.silence(host(1), now), silence(true, 0));
    now += TICK;
    let first = sealers[0].seal(9_000);
    intake(&mut reader, &mut reports, &first, now);
    assert_eq!(reports.silence(host(1), now), silence(true, 0));
    now += TICK;
    let latest = sealers[BOOTS].seal(9_001);
    intake(&mut reader, &mut reports, &latest, now);
    assert_eq!(reports.silence(host(1), now), silence(true, TICK));
    now += TICK;
    let latest = sealers[BOOTS].seal(9_002);
    intake(&mut reader, &mut reports, &latest, now);
    assert_eq!(reports.silence(host(1), now), silence(true, 0));
}

#[test]
fn a_late_first_report_restarts_the_silent_window() {
    let mut zone = Zone::new();
    let late = START + 200 * S;
    zone.hold(&[terminated(1)], late - 10 * S, late);
    assert_eq!(zone.verdict(late), HostEvidence::Lost);
    zone.report(1, late);
    assert_eq!(zone.reports.silence(host(1), late), silence(false, 0));
    assert_eq!(zone.verdict(late), HostEvidence::Unknown);
    zone.hold(&[terminated(1)], late, late + 60 * S);
    assert_eq!(zone.verdict(late + 60 * S), HostEvidence::Unknown);
    zone.list(Ok(&[terminated(1)]), late + 61 * S);
    assert_eq!(zone.verdict(late + 61 * S), HostEvidence::Lost);
    zone.report(2, late + 62 * S);
    zone.list(Ok(&[terminated(1)]), late + 62 * S);
    assert_eq!(zone.verdict(late + 62 * S), HostEvidence::Conflict);
}

/// A delayed report of a superseded boot raises that boot's sequence high-water and leaves the latest report the
/// current boot's, the one whose advance the silence reads, so the advance stamp and the report it belongs to stay
/// paired.
#[test]
fn a_superseded_boot_s_report_leaves_the_current_boot_s_report_latest() {
    let mut zone = Zone::new();
    zone.report(1, START);
    let mut rebooted = report(1, 1);
    rebooted.writer.boot = [0x5c; 16];
    zone.accept(rebooted.clone(), START + S);
    let stamped = zone.reports.silence(host(1), START + 10 * S);
    let mut delayed = report(1, 7);
    delayed.host.detector.self_suspect_us = Some(9);
    zone.accept(delayed.clone(), START + 10 * S);
    let latest = zone.reports.latest(host(1)).unwrap();
    assert_eq!((latest.writer.boot, latest.sequence), ([0x5c; 16], 1));
    assert_eq!(zone.reports.silence(host(1), START + 10 * S), stamped);
}

/// A late report of a boot the memory never recorded becomes the current boot, and the boot that keeps advancing
/// takes the current place back on its second rise with no current-boot advance between, so the latest report
/// and the silence follow the running boot again.
#[test]
fn the_boot_that_keeps_advancing_becomes_current_again() {
    let mut zone = Zone::new();
    zone.report(1, START);
    let mut running = report(1, 1);
    running.writer.boot = [0x5c; 16];
    zone.accept(running.clone(), START + S);
    let mut stray = report(1, 9);
    stray.writer.boot = [0x7d; 16];
    zone.accept(stray.clone(), START + 2 * S);
    running.sequence = 2;
    zone.accept(running.clone(), START + 40 * S);
    assert_eq!(
        zone.reports.latest(host(1)).unwrap().writer.boot,
        [0x7d; 16],
        "one rise is a contender"
    );
    running.sequence = 3;
    zone.accept(running.clone(), START + 50 * S);
    let latest = zone.reports.latest(host(1)).unwrap();
    assert_eq!((latest.writer.boot, latest.sequence), ([0x5c; 16], 3));
    assert_eq!(zone.reports.silence(host(1), START + 50 * S).silent_us, 0);
}

fn reboot_is_unknown(verdict: Verdict) -> bool {
    let mut zone = Zone::new();
    zone.report(1, START);
    zone.report(2, START + 10 * S);
    zone.list(Ok(&[running(1)]), START + 100 * S);
    zone.verdict_by(verdict, 1, START + 100 * S) == HostEvidence::Unknown
}

#[test]
fn a_rebooting_host_with_a_running_instance_is_unknown() {
    assert!(reboot_is_unknown(host_evidence));
}

#[test]
fn negative_control_a_verdict_on_silence_alone_fails_the_reboot_case() {
    fn silence_alone(
        rule: &HostRule,
        state: DirectoryState,
        silence: Silence,
        instance: InstanceEvidence,
    ) -> HostEvidence {
        match silence.silent_us > 60 * S {
            true => HostEvidence::Lost,
            false => host_evidence(rule, state, silence, instance),
        }
    }
    assert!(!reboot_is_unknown(silence_alone));
}

#[test]
fn a_terminated_instance_is_lost_when_silent_and_a_conflict_when_reporting() {
    let mut zone = Zone::new();
    zone.report(1, START);
    zone.report(2, START + S);
    zone.list(Ok(&[terminated(1)]), START + 2 * S);
    assert_eq!(zone.verdict(START + 2 * S), HostEvidence::Conflict);
    zone.hold(&[terminated(1)], START + 2 * S, START + 40 * S);
    assert_eq!(zone.verdict(START + 40 * S), HostEvidence::Unknown);
    zone.hold(&[terminated(1)], START + 40 * S, START + 61 * S);
    assert_eq!(zone.verdict(START + 61 * S), HostEvidence::Unknown);
    zone.list(Ok(&[terminated(1)]), START + 62 * S);
    assert_eq!(zone.verdict(START + 62 * S), HostEvidence::Lost);
}

#[test]
fn stopped_and_impaired_instances_are_lost_only_past_their_dwells() {
    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], START + 100 * S, START + 399 * S);
    assert_eq!(zone.verdict(START + 399 * S), HostEvidence::Unknown);
    zone.list(Ok(&[stopped(1)]), START + 400 * S);
    assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Lost);
    zone.list(Ok(&[running(1)]), START + 410 * S);
    zone.list(Ok(&[stopped(1)]), START + 420 * S);
    assert_eq!(zone.verdict(START + 420 * S), HostEvidence::Unknown);

    let mut zone = Zone::new();
    zone.hold(&[impaired(1)], START + 100 * S, START + 279 * S);
    assert_eq!(zone.verdict(START + 279 * S), HostEvidence::Unknown);
    zone.list(Ok(&[impaired(1)]), START + 280 * S);
    assert_eq!(zone.verdict(START + 280 * S), HostEvidence::Lost);
    zone.list(Ok(&[running(1)]), START + 290 * S);
    zone.list(Ok(&[impaired(1)]), START + 300 * S);
    assert_eq!(zone.verdict(START + 300 * S), HostEvidence::Unknown);

    // The impaired dwell of an instance that was stopped before starts at its first impaired listing.
    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], START + 100 * S, START + 200 * S);
    zone.hold(&[impaired(1)], START + 210 * S, START + 389 * S);
    assert_eq!(zone.verdict(START + 389 * S), HostEvidence::Unknown);
    zone.list(Ok(&[impaired(1)]), START + 390 * S);
    assert_eq!(zone.verdict(START + 390 * S), HostEvidence::Lost);
}

#[test]
fn the_stopped_dwell_spans_stopping_then_stopped_and_restarts_on_a_second_stop() {
    let mut zone = Zone::new();
    let stopping = [listed(
        1,
        InstanceState::Stopping,
        StatusCheck::NotApplicable,
    )];
    zone.hold(&stopping, START + 100 * S, START + 150 * S);
    zone.hold(&[stopped(1)], START + 160 * S, START + 399 * S);
    assert_eq!(zone.verdict(START + 399 * S), HostEvidence::Unknown);
    zone.list(Ok(&[stopped(1)]), START + 400 * S);
    assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Lost);
    zone.list(Ok(&stopping), START + 410 * S);
    let restarted = InstanceEvidence::Listed {
        state: InstanceState::Stopping,
        checks: StatusCheck::NotApplicable,
        stopped_us: 0,
        impaired_us: 0,
    };
    assert_eq!(zone.evidence(1), restarted);
    assert_eq!(zone.verdict(START + 410 * S), HostEvidence::Unknown);
}

#[test]
fn either_status_check_impaired_starts_the_impaired_dwell() {
    let ok = StatusCheck::Ok;
    let bad = StatusCheck::Impaired;
    for (system_check, instance_check) in [(bad, ok), (ok, bad)] {
        let sick = Instance {
            instance: instance(1),
            state: InstanceState::Running,
            system_check,
            instance_check,
        };
        assert_eq!(sick.checks(), StatusCheck::Impaired);
        let mut zone = Zone::new();
        zone.hold(&[sick], START + 100 * S, START + 280 * S);
        assert_eq!(zone.verdict(START + 280 * S), HostEvidence::Lost);
    }
    let folds = [
        (ok, ok, ok),
        (ok, StatusCheck::Initializing, StatusCheck::Initializing),
        (
            StatusCheck::InsufficientData,
            ok,
            StatusCheck::InsufficientData,
        ),
        (bad, bad, bad),
    ];
    for (system_check, instance_check, checks) in folds {
        let seen = Instance {
            instance: instance(1),
            state: InstanceState::Running,
            system_check,
            instance_check,
        };
        assert_eq!(seen.checks(), checks);
    }
}

#[test]
fn a_failed_listing_restarts_every_dwell() {
    let mut zone = Zone::new();
    let sick = [listed(1, InstanceState::Stopped, StatusCheck::Impaired)];
    zone.hold(&sick, START + 100 * S, START + 380 * S);
    zone.list(Err(Unlisted), START + 390 * S);
    assert_eq!(zone.verdict(START + 390 * S), HostEvidence::Unknown);
    zone.list(Ok(&sick), START + 400 * S);
    assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Unknown);
    zone.hold(&sick, START + 400 * S, START + 579 * S);
    assert_eq!(zone.verdict(START + 579 * S), HostEvidence::Unknown);
    zone.list(Ok(&sick), START + 580 * S);
    assert_eq!(zone.verdict(START + 580 * S), HostEvidence::Lost);
}

#[test]
fn recurring_listing_failures_hold_a_stopped_host_unknown_until_a_clean_dwell() {
    let mut zone = Zone::new();
    let mut now = START + 100 * S;
    for _ in 0..20 {
        zone.hold(&[stopped(1)], now, now + 200 * S);
        assert_eq!(zone.verdict(now + 200 * S), HostEvidence::Unknown);
        zone.list(Err(Unlisted), now + 210 * S);
        now += 220 * S;
    }
    zone.hold(&[stopped(1)], now, now + 300 * S);
    assert_eq!(zone.verdict(now + 300 * S), HostEvidence::Lost);
}

#[test]
fn a_directory_naming_another_instance_restarts_its_dwells() {
    let mut zone = Zone::new();
    let stopped_one = [listed(1, InstanceState::Stopped, StatusCheck::Ok)];
    zone.hold(&stopped_one, START + 100 * S, START + 390 * S);
    zone.redirect(renamed(1), START + 390 * S);
    let stopped_nine = [listed(9, InstanceState::Stopped, StatusCheck::Ok)];
    zone.list(Ok(&stopped_nine), START + 400 * S);
    let first = InstanceEvidence::Listed {
        state: InstanceState::Stopped,
        checks: StatusCheck::Ok,
        stopped_us: 0,
        impaired_us: 0,
    };
    assert_eq!(zone.evidence(1), first);
    zone.hold(&stopped_nine, START + 400 * S, START + 460 * S);
    assert_eq!(zone.verdict(START + 460 * S), HostEvidence::Unknown);
    zone.hold(&stopped_nine, START + 460 * S, START + 700 * S);
    assert_eq!(zone.verdict(START + 700 * S), HostEvidence::Lost);
}

#[test]
fn a_listing_gap_restarts_dwells_and_a_tick_without_a_listing_has_no_evidence() {
    let gap = 2 * TICK;
    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], START + 100 * S, START + 380 * S);
    zone.list(Ok(&[stopped(1)]), START + 380 * S + gap);
    assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Lost);

    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], START + 100 * S, START + 380 * S);
    zone.list(Ok(&[stopped(1)]), START + 380 * S + gap + 1);
    assert_eq!(zone.verdict(START + 400 * S + 1), HostEvidence::Unknown);

    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], START + 100 * S, START + 400 * S);
    assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Lost);
    zone.tick += 1;
    assert_eq!(zone.evidence(1), InstanceEvidence::Unlisted);
    assert_eq!(zone.verdict(START + 410 * S), HostEvidence::Unknown);
}

/// A complete listing continues the dwells and absence counts of the previous one only when it comes at most
/// `LISTING_GAP_TICKS` numbered ticks and at most `LISTING_GAP_TICKS` tick periods of loop time after it. A listing
/// three numbered ticks on restarts them however little loop time passed, and so does a listing whose loop time
/// precedes the previous one's.
#[test]
fn a_listing_past_the_numbered_gap_or_back_in_time_restarts_dwells_and_counts() {
    let first = START + 20 * S + S / 2;
    let mut zone = Zone::new();
    zone.list(Ok(&[]), first);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });
    zone.tick += LISTING_GAP_TICKS;
    zone.list(Ok(&[]), START + 40 * S + S / 10);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });

    let mut zone = Zone::new();
    zone.list(Ok(&[]), first);
    zone.tick += LISTING_GAP_TICKS - 1;
    zone.list(Ok(&[]), first + 2 * TICK);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 2 });

    let stopped_us = |zone: &Zone| match zone.evidence(1) {
        InstanceEvidence::Listed { stopped_us, .. } => stopped_us,
        other => panic!("{other:?}"),
    };
    let mut zone = Zone::new();
    zone.list(Ok(&[stopped(1)]), START + 100 * S);
    zone.list(Ok(&[stopped(1)]), START + 95 * S);
    zone.list(Ok(&[stopped(1)]), START + 115 * S);
    assert_eq!(stopped_us(&zone), 20 * S);
    zone.list(Ok(&[]), START + 120 * S);
    zone.list(Ok(&[]), START + 110 * S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });

    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&error), 1, first).unwrap();
    let late = START + 40 * S + S / 10;
    memory
        .observe(Ok(&error), 1 + LISTING_GAP_TICKS + 1, late)
        .unwrap();
    assert_eq!(memory.health(volume(1), 4), Some(Health::Impaired));
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&error), 1, first).unwrap();
    memory
        .observe(Ok(&error), 1 + LISTING_GAP_TICKS, late)
        .unwrap();
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&error), 1, first).unwrap();
    memory.observe(Ok(&error), 2, first - S).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
}

#[test]
fn a_second_listing_in_one_tick_counts_no_further_absence() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[]), now);
    zone.relist(&[], now);
    zone.relist(&[], now + S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });
    assert_eq!(zone.verdict(now + S), HostEvidence::Unknown);
    zone.list(Ok(&[]), now + TICK);
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Lost);
    zone.relist(&[running(1)], now + TICK);
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Unknown);
}

#[test]
fn a_renamed_host_waits_the_silent_window_again() {
    let mut zone = Zone::new();
    zone.report(1, START);
    zone.report(2, START + S);
    zone.redirect(renamed(1), START + 500 * S);
    zone.list(Ok(&[]), START + 500 * S);
    zone.list(Ok(&[]), START + 510 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 510 * S),
        silence(false, 10 * S)
    );
    assert_eq!(zone.verdict(START + 510 * S), HostEvidence::Unknown);
}

#[test]
fn an_instance_absent_from_consecutive_complete_listings_is_lost_when_silent() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[]), now);
    assert_eq!(zone.verdict(now), HostEvidence::Unknown);
    zone.list(Err(Unlisted), now + S);
    zone.list(Ok(&[]), now + 2 * S);
    assert_eq!(zone.verdict(now + 2 * S), HostEvidence::Unknown);
    zone.list(Ok(&[]), now + 3 * S);
    assert_eq!(zone.verdict(now + 3 * S), HostEvidence::Lost);
}

#[test]
fn a_listing_that_shows_the_instance_restarts_its_absence_count() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[running(1)]), now);
    zone.list(Ok(&[]), now + TICK);
    let once = InstanceEvidence::Absent { ticks: 1 };
    assert_eq!(zone.evidence(1), once);
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Unknown);
    zone.list(Ok(&[]), now + 2 * TICK);
    assert_eq!(zone.verdict(now + 2 * TICK), HostEvidence::Lost);
    zone.list(Ok(&[running(1)]), now + 3 * TICK);
    zone.list(Ok(&[]), now + 4 * TICK);
    assert_eq!(zone.evidence(1), once);
    assert_eq!(zone.verdict(now + 4 * TICK), HostEvidence::Unknown);

    let mut zone = Zone::new();
    zone.hold(&[stopped(1)], now, now + 290 * S);
    zone.list(Ok(&[]), now + 300 * S);
    assert_eq!(zone.evidence(1), once);
    assert_eq!(zone.verdict(now + 300 * S), HostEvidence::Unknown);
}

#[test]
fn a_host_the_directory_adds_waits_the_silent_window_from_its_tracking() {
    let mut zone = Zone::new();
    let added = START + 1_000 * S;
    zone.redirect(directory(2, 1), added);
    zone.hold(&[running(1)], added, added + 10 * S);
    assert_eq!(zone.verdict_of(2, added + 10 * S), HostEvidence::Unknown);
    zone.hold(&[running(1)], added + 10 * S, added + 60 * S);
    assert_eq!(zone.verdict_of(2, added + 60 * S), HostEvidence::Unknown);
    zone.list(Ok(&[running(1)]), added + 61 * S);
    assert_eq!(zone.verdict_of(2, added + 61 * S), HostEvidence::Lost);
}

#[test]
fn a_re_tracked_host_keeps_its_baseline_and_its_reports() {
    let mut zone = Zone::new();
    zone.report(1, START + S);
    zone.redirect(directory(1, 1), START + 10 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 10 * S),
        silence(false, 9 * S)
    );
    zone.report(2, START + 20 * S);
    zone.redirect(directory(1, 1), START + 30 * S);
    assert_eq!(
        zone.reports.silence(host(1), START + 30 * S),
        silence(true, 10 * S)
    );
}

#[test]
fn a_host_of_another_zone_has_no_instance_or_report_evidence() {
    let mut foreign = listing(2, 1);
    foreign.hosts[1].placement.zone = ZoneNumber(2);
    let keys = report_keys(&foreign);
    let mut zone = Zone::of(Directory::new(foreign, keys).unwrap());
    let now = START + 900 * S;
    zone.hold(&[running(1), running(2)], START, now - TICK);
    zone.accept(report(2, 1), now - TICK);
    zone.accept(report(2, 2), now);
    zone.list(Ok(&[running(1), running(2)]), now);
    assert_eq!(zone.evidence(2), InstanceEvidence::Unlisted);
    assert_eq!(zone.reports.silence(host(2), now), silence(false, 0));
    assert_eq!(zone.verdict_of(2, now), HostEvidence::Unknown);
}

#[test]
fn each_host_is_judged_by_its_own_instance_in_any_listing_order() {
    for listing in [[terminated(2), running(1)], [running(1), terminated(2)]] {
        let mut zone = Zone::of(directory(2, 1));
        zone.list(Ok(&listing), START + 100 * S);
        assert_eq!(zone.verdict_of(1, START + 100 * S), HostEvidence::Unknown);
        assert_eq!(zone.verdict_of(2, START + 100 * S), HostEvidence::Lost);
    }
}

#[test]
fn differing_rows_for_a_tracked_instance_make_the_listing_unusable_in_either_order() {
    for conflict in [[terminated(1), stopped(1)], [stopped(1), terminated(1)]] {
        let mut zone = Zone::of(directory(2, 1));
        zone.hold(&[stopped(1), stopped(2)], START + 100 * S, START + 390 * S);
        let mut listing = conflict.to_vec();
        listing.push(stopped(2));
        assert_eq!(zone.observe(Ok(&listing), START + 400 * S), Err(Unlisted));
        assert_eq!(zone.evidence(1), InstanceEvidence::Unlisted);
        assert_eq!(zone.evidence(2), InstanceEvidence::Unlisted);
        assert_eq!(zone.verdict(START + 400 * S), HostEvidence::Unknown);
        zone.list(Ok(&[stopped(1), stopped(2)]), START + 410 * S);
        let restarted = InstanceEvidence::Listed {
            state: InstanceState::Stopped,
            checks: StatusCheck::NotApplicable,
            stopped_us: 0,
            impaired_us: 0,
        };
        assert_eq!(zone.evidence(2), restarted);
        assert_eq!(zone.verdict_of(2, START + 410 * S), HostEvidence::Unknown);
    }
    let mut zone = Zone::new();
    zone.list(Ok(&[terminated(1), terminated(1)]), START + 100 * S);
    assert_eq!(zone.verdict(START + 100 * S), HostEvidence::Lost);
    for untracked in [[running(7), terminated(7)], [terminated(7), running(7)]] {
        let mut zone = Zone::new();
        let mut listing = untracked.to_vec();
        listing.push(terminated(1));
        zone.list(Ok(&listing), START + 100 * S);
        assert_eq!(zone.verdict(START + 100 * S), HostEvidence::Lost);
    }
}

#[test]
fn a_failed_listing_gives_unknown_at_any_silence_and_beside_a_fresh_report() {
    for silent in [100, 10_000, 1_000_000] {
        let mut zone = Zone::new();
        let now = START + silent * S;
        zone.list(Ok(&[terminated(1)]), now - TICK);
        assert_eq!(zone.verdict(now - TICK), HostEvidence::Lost);
        zone.list(Err(Unlisted), now);
        assert_eq!(zone.verdict(now), HostEvidence::Unknown);
    }

    let mut zone = Zone::new();
    zone.list(Ok(&[running(1)]), START + S);
    zone.report(40, START + S);
    assert_eq!(zone.verdict(START + S), HostEvidence::Unknown);
    zone.report(41, START + 2 * S);
    zone.list(Ok(&[running(1)]), START + 2 * S);
    assert_eq!(zone.verdict(START + 2 * S), HostEvidence::Live);
    zone.report(42, START + 3 * S);
    zone.list(Err(Unlisted), START + 3 * S);
    assert_eq!(zone.verdict(START + 3 * S), HostEvidence::Unknown);
}

#[test]
fn configured_dwells_and_counts_decide_the_verdicts() {
    let custom = custom_bounds();
    let mut zone = Zone::with(&custom, directory(1, 1));
    zone.hold(&[stopped(1)], START + 100 * S, START + 299 * S);
    assert_eq!(zone.verdict(START + 299 * S), HostEvidence::Unknown);
    zone.list(Ok(&[stopped(1)]), START + 300 * S);
    assert_eq!(zone.verdict(START + 300 * S), HostEvidence::Lost);

    let mut zone = Zone::with(&custom, directory(1, 1));
    zone.hold(&[impaired(1)], START + 100 * S, START + 219 * S);
    assert_eq!(zone.verdict(START + 219 * S), HostEvidence::Unknown);
    zone.list(Ok(&[impaired(1)]), START + 220 * S);
    assert_eq!(zone.verdict(START + 220 * S), HostEvidence::Lost);

    let mut zone = Zone::with(&custom, directory(1, 1));
    zone.hold(&[], START + 100 * S, START + 110 * S);
    assert_eq!(zone.verdict(START + 110 * S), HostEvidence::Unknown);
    zone.list(Ok(&[]), START + 120 * S);
    assert_eq!(zone.verdict(START + 120 * S), HostEvidence::Lost);

    let mut memory = VolumeMemory::new(&custom);
    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    for tick in 0..3 {
        observe(&mut memory, &error, tick);
        assert_eq!(memory.health(volume(1), tick), Some(Health::Impaired));
    }
    observe(&mut memory, &error, 3);
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
}

#[test]
fn configured_report_windows_and_listing_gap_decide_the_verdicts() {
    let paced = paced_bounds();
    let step = 5 * S;
    let mut zone = Zone::with(&paced, directory(1, 1));
    zone.report(1, START);
    zone.report(2, START + step);
    zone.list(Ok(&[running(1)]), START + step + 80 * S);
    assert_eq!(zone.verdict(START + step + 80 * S), HostEvidence::Live);
    assert_eq!(
        zone.verdict(START + step + 80 * S + 1),
        HostEvidence::Unknown
    );
    zone.list(Ok(&[terminated(1)]), START + step + 100 * S);
    assert_eq!(zone.verdict(START + step + 100 * S), HostEvidence::Unknown);
    assert_eq!(zone.verdict(START + step + 100 * S + 1), HostEvidence::Lost);

    let mut zone = Zone::with(&paced, directory(1, 1));
    zone.list(Ok(&[]), START + 200 * S);
    zone.list(Ok(&[]), START + 200 * S + 2 * step);
    assert_eq!(zone.verdict(START + 200 * S + 2 * step), HostEvidence::Lost);
    let mut zone = Zone::with(&paced, directory(1, 1));
    zone.list(Ok(&[]), START + 200 * S);
    zone.list(Ok(&[]), START + 200 * S + 2 * step + 1);
    assert_eq!(
        zone.verdict(START + 200 * S + 2 * step + 1),
        HostEvidence::Unknown
    );

    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    let mut memory = VolumeMemory::new(&paced);
    memory.observe(Ok(&error), 1, START).unwrap();
    memory.observe(Ok(&error), 2, START + 2 * step).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Lost));
    let mut memory = VolumeMemory::new(&paced);
    memory.observe(Ok(&error), 1, START).unwrap();
    memory.observe(Ok(&error), 2, START + 2 * step + 1).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
}

const STATES: [InstanceState; 6] = [
    InstanceState::Pending,
    InstanceState::Running,
    InstanceState::Stopping,
    InstanceState::Stopped,
    InstanceState::ShuttingDown,
    InstanceState::Terminated,
];
const CHECKS: [StatusCheck; 5] = [
    StatusCheck::Ok,
    StatusCheck::Impaired,
    StatusCheck::InsufficientData,
    StatusCheck::Initializing,
    StatusCheck::NotApplicable,
];
const SILENT: Silence = Silence {
    advanced: true,
    silent_us: u64::MAX,
};
const FRESH: Silence = Silence {
    advanced: true,
    silent_us: 0,
};

#[test]
fn every_instance_state_and_check_gives_its_verdict_when_silent_and_when_fresh() {
    let rule = HostRule::of(&bounds());
    let config = bounds().config().clone();
    let judge = |silence, instance| host_evidence(&rule, DirectoryState::Active, silence, instance);
    for state in STATES {
        for checks in CHECKS {
            let ended = matches!(
                state,
                InstanceState::ShuttingDown | InstanceState::Terminated
            );
            let stopping = matches!(state, InstanceState::Stopping | InstanceState::Stopped);
            let impaired = checks == StatusCheck::Impaired;
            let at = |stopped_us, impaired_us| InstanceEvidence::Listed {
                state,
                checks,
                stopped_us,
                impaired_us,
            };
            let short = at(config.stopped_dwell_us - 1, config.impaired_dwell_us - 1);
            let dwelt = at(config.stopped_dwell_us, config.impaired_dwell_us);
            let lost_short = match ended {
                true => HostEvidence::Lost,
                false => HostEvidence::Unknown,
            };
            assert_eq!(judge(SILENT, short), lost_short, "{state:?} {checks:?}");
            let lost_dwelt = match ended || stopping || impaired {
                true => HostEvidence::Lost,
                false => HostEvidence::Unknown,
            };
            assert_eq!(judge(SILENT, dwelt), lost_dwelt, "{state:?} {checks:?}");
            let conflict = match ended || stopping {
                true => HostEvidence::Conflict,
                false => HostEvidence::Live,
            };
            assert_eq!(judge(FRESH, dwelt), conflict, "{state:?} {checks:?}");
            assert_eq!(judge(FRESH, short), conflict, "{state:?} {checks:?}");
        }
    }
    for ticks in [1, 2] {
        let absent = InstanceEvidence::Absent { ticks };
        assert_eq!(judge(FRESH, absent), HostEvidence::Conflict);
    }
    let once = InstanceEvidence::Absent { ticks: 1 };
    assert_eq!(judge(SILENT, once), HostEvidence::Unknown);
    let twice = InstanceEvidence::Absent { ticks: 2 };
    assert_eq!(judge(SILENT, twice), HostEvidence::Lost);
    let none = InstanceEvidence::Absent { ticks: 0 };
    for silence in [FRESH, SILENT] {
        for instance in [InstanceEvidence::Unlisted, none] {
            assert_eq!(judge(silence, instance), HostEvidence::Unknown);
        }
    }
}

#[test]
fn a_zero_absence_count_acts_as_one() {
    let rule = HostRule::new(30 * S, 60 * S, 300 * S, 180 * S, 0);
    let judge = |silence, ticks| {
        let absent = InstanceEvidence::Absent { ticks };
        host_evidence(&rule, DirectoryState::Active, silence, absent)
    };
    assert_eq!(judge(SILENT, 0), HostEvidence::Unknown);
    assert_eq!(judge(FRESH, 0), HostEvidence::Unknown);
    assert_eq!(judge(SILENT, 1), HostEvidence::Lost);
    assert_eq!(judge(FRESH, 1), HostEvidence::Conflict);
}

#[test]
fn a_retired_host_is_lost_and_silence_without_instance_evidence_never_is() {
    let rule = HostRule::of(&bounds());
    let retired = host_evidence(
        &rule,
        DirectoryState::Retired,
        FRESH,
        InstanceEvidence::Unlisted,
    );
    assert_eq!(retired, HostEvidence::Lost);
    let mut quiet = vec![
        InstanceEvidence::Unlisted,
        InstanceEvidence::Absent { ticks: 1 },
    ];
    for state in [InstanceState::Pending, InstanceState::Running] {
        for checks in CHECKS
            .into_iter()
            .filter(|&checks| checks != StatusCheck::Impaired)
        {
            quiet.push(InstanceEvidence::Listed {
                state,
                checks,
                stopped_us: u64::MAX,
                impaired_us: u64::MAX,
            });
        }
    }
    for state in [DirectoryState::Active, DirectoryState::Draining] {
        for &instance in &quiet {
            assert_eq!(
                host_evidence(&rule, state, SILENT, instance),
                HostEvidence::Unknown
            );
        }
    }
    let ended = InstanceEvidence::Listed {
        state: InstanceState::Terminated,
        checks: StatusCheck::NotApplicable,
        stopped_us: 0,
        impaired_us: 0,
    };
    let serving = InstanceEvidence::Listed {
        state: InstanceState::Running,
        checks: StatusCheck::Ok,
        stopped_us: 0,
        impaired_us: 0,
    };
    let draining =
        |silence, instance| host_evidence(&rule, DirectoryState::Draining, silence, instance);
    assert_eq!(draining(SILENT, ended), HostEvidence::Lost);
    assert_eq!(draining(FRESH, ended), HostEvidence::Conflict);
    assert_eq!(draining(FRESH, serving), HostEvidence::Live);
}

fn volume(n: u8) -> VolumeId {
    VolumeId::new(&format!("vol-{n:02x}")).unwrap()
}

fn condition(state: ListedVolumeState, status: VolumeStatus) -> VolumeCondition {
    VolumeCondition { state, status }
}

fn named(volumes: &[u8]) -> BTreeSet<VolumeId> {
    volumes.iter().map(|&n| volume(n)).collect()
}

fn at(tick: u64) -> u64 {
    START + tick * TICK
}

fn observe(memory: &mut VolumeMemory, listing: &[(VolumeId, VolumeCondition)], tick: u64) {
    memory.observe(Ok(listing), tick, at(tick)).unwrap();
}

#[test]
fn a_volume_is_lost_only_after_consecutive_complete_error_observations() {
    let mut memory = VolumeMemory::new(&bounds());
    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    observe(&mut memory, &error, 0);
    assert_eq!(memory.health(volume(1), 0), Some(Health::Impaired));
    assert_eq!(memory.observe(Err(Unlisted), 1, at(1)), Err(Unlisted));
    assert_eq!(memory.health(volume(1), 1), None);
    observe(&mut memory, &error, 2);
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
    observe(&mut memory, &error, 3);
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
    let unsure = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::InsufficientData),
    )];
    observe(&mut memory, &unsure, 4);
    assert_eq!(memory.health(volume(1), 4), Some(Health::Lost));
    observe(&mut memory, &error, 5);
    assert_eq!(memory.health(volume(1), 5), Some(Health::Lost));
    observe(&mut memory, &[], 6);
    observe(&mut memory, &error, 7);
    assert_eq!(memory.health(volume(1), 7), Some(Health::Impaired));
    observe(&mut memory, &error, 10);
    assert_eq!(memory.health(volume(1), 10), Some(Health::Impaired));
    assert_eq!(memory.health(volume(1), 11), None);
}

#[test]
fn a_second_listing_in_one_tick_extends_no_error_run() {
    let mut memory = VolumeMemory::new(&bounds());
    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    observe(&mut memory, &error, 0);
    memory.observe(Ok(&error), 0, at(0)).unwrap();
    memory.observe(Ok(&error), 0, at(0) + S).unwrap();
    assert_eq!(memory.health(volume(1), 0), Some(Health::Impaired));
    assert_eq!(memory.error_views(volume(1), 0), Some(1));
    observe(&mut memory, &error, 1);
    assert_eq!(memory.error_views(volume(1), 1), Some(2));
    assert_eq!(memory.health(volume(1), 1), Some(Health::Lost));
    let serving = [(
        volume(1),
        condition(ListedVolumeState::InUse, VolumeStatus::Ok),
    )];
    assert!(memory.erring(volume(1), 1));
    memory.observe(Ok(&serving), 1, at(1) + S).unwrap();
    assert_eq!(memory.health(volume(1), 1), Some(Health::Available));
    assert!(!memory.erring(volume(1), 1));
    assert_eq!(memory.error_views(volume(1), 1), Some(0));
    memory.observe(Ok(&error), 1, at(1) + 2 * S).unwrap();
    assert_eq!(memory.health(volume(1), 1), Some(Health::Impaired));
    assert!(!memory.erring(volume(1), 1));
    assert_eq!(memory.error_views(volume(1), 1), Some(1));
    observe(&mut memory, &error, 2);
    assert!(memory.erring(volume(1), 2));
    assert_eq!(memory.error_views(volume(1), 2), Some(1));
}

#[test]
fn a_failed_listing_and_a_gap_each_start_the_run_of_error_views_again_whatever_the_status_reads() {
    for status in [
        VolumeStatus::Ok,
        VolumeStatus::Impaired,
        VolumeStatus::InsufficientData,
    ] {
        let mut memory = VolumeMemory::new(&bounds());
        let error = [(volume(1), condition(ListedVolumeState::Error, status))];
        observe(&mut memory, &error, 0);
        observe(&mut memory, &error, 1);
        assert_eq!(
            memory.error_views(volume(1), 1),
            Some(2),
            "{status:?}: two ticks"
        );
        assert_eq!(memory.observe(Err(Unlisted), 2, at(2)), Err(Unlisted));
        assert_eq!(
            memory.error_views(volume(1), 2),
            None,
            "{status:?}: a failed listing"
        );
        observe(&mut memory, &error, 3);
        assert_eq!(
            memory.error_views(volume(1), 3),
            Some(1),
            "{status:?}: behind the failed listing"
        );
        let far = 4 + LISTING_GAP_TICKS;
        observe(&mut memory, &error, far);
        assert_eq!(
            memory.error_views(volume(1), far),
            Some(1),
            "{status:?}: behind a gap"
        );
        observe(&mut memory, &[], far + 1);
        assert_eq!(
            memory.error_views(volume(1), far + 1),
            None,
            "{status:?}: a whole listing without the volume"
        );
    }
}

#[test]
fn a_valued_contrary_observation_breaks_an_error_run() {
    let mut memory = VolumeMemory::new(&bounds());
    let error = (
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    );
    let serving = (
        volume(1),
        condition(ListedVolumeState::InUse, VolumeStatus::Ok),
    );
    let impaired = (
        volume(1),
        condition(ListedVolumeState::InUse, VolumeStatus::Impaired),
    );
    observe(&mut memory, &[error], 0);
    observe(&mut memory, &[serving], 1);
    observe(&mut memory, &[error], 2);
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
    observe(&mut memory, &[error], 3);
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
    observe(&mut memory, &[impaired], 4);
    observe(&mut memory, &[error], 5);
    assert_eq!(memory.health(volume(1), 5), Some(Health::Impaired));
}

#[test]
fn a_listing_in_state_error_extends_the_run_under_every_status_and_a_valueless_one_in_another_state_ends_it()
 {
    let statuses = [
        VolumeStatus::Ok,
        VolumeStatus::Warning,
        VolumeStatus::Impaired,
        VolumeStatus::InsufficientData,
    ];
    let error = |status| [(volume(1), condition(ListedVolumeState::Error, status))];
    for first in statuses {
        for second in statuses {
            let case = format!("{first:?} then {second:?}");
            let mut memory = VolumeMemory::new(&bounds());
            observe(&mut memory, &error(first), 0);
            assert_eq!(
                memory.health(volume(1), 0),
                Some(Health::Impaired),
                "{case}"
            );
            assert!(memory.erring(volume(1), 0), "{case}");
            observe(&mut memory, &error(second), 1);
            assert_eq!(memory.health(volume(1), 1), Some(Health::Lost), "{case}");
        }
    }
    for state in [
        ListedVolumeState::Creating,
        ListedVolumeState::Available,
        ListedVolumeState::InUse,
        ListedVolumeState::Deleting,
        ListedVolumeState::Deleted,
    ] {
        let valueless = [(volume(1), condition(state, VolumeStatus::InsufficientData))];
        let mut memory = VolumeMemory::new(&bounds());
        observe(&mut memory, &error(VolumeStatus::InsufficientData), 0);
        observe(&mut memory, &error(VolumeStatus::InsufficientData), 1);
        assert_eq!(memory.health(volume(1), 1), Some(Health::Lost), "{state:?}");
        observe(&mut memory, &valueless, 2);
        assert_eq!(memory.health(volume(1), 2), None, "{state:?}");
        assert!(!memory.erring(volume(1), 2), "{state:?}");
        observe(&mut memory, &error(VolumeStatus::InsufficientData), 3);
        assert_eq!(
            memory.health(volume(1), 3),
            Some(Health::Impaired),
            "{state:?}"
        );
    }
}

#[test]
fn a_second_volume_in_state_error_with_no_status_value_counts_beside_a_loss_and_keeps_the_view_complete()
 {
    let unvalued = |state| condition(state, VolumeStatus::InsufficientData);
    let lost = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let beside = |second| [(volume(1), lost), (volume(2), second)];
    let mut memory = VolumeMemory::new(&bounds());
    observe(&mut memory, &beside(unvalued(ListedVolumeState::Error)), 0);
    let first = memory.judge(volume(1), &named(&[1, 2]), 0);
    assert_eq!(
        (first.health, first.others, first.complete),
        (Some(Health::Impaired), 1, true)
    );
    observe(&mut memory, &beside(unvalued(ListedVolumeState::Error)), 1);
    for (own, other) in [(1, 2), (2, 1)] {
        let judged = memory.judge(volume(own), &named(&[own, other]), 1);
        assert_eq!(
            (judged.health, judged.others, judged.complete),
            (Some(Health::Lost), 1, true),
            "{own}"
        );
    }
    observe(&mut memory, &beside(unvalued(ListedVolumeState::InUse)), 2);
    let judged = memory.judge(volume(1), &named(&[1, 2]), 2);
    assert_eq!(
        (judged.health, judged.others, judged.complete),
        (Some(Health::Lost), 0, false)
    );
}

#[test]
fn one_error_observation_is_never_lost_whatever_the_loss_count() {
    for status in [
        VolumeStatus::Ok,
        VolumeStatus::Warning,
        VolumeStatus::Impaired,
        VolumeStatus::InsufficientData,
    ] {
        let error = Some(condition(ListedVolumeState::Error, status));
        for loss_ticks in [0, 1, 2] {
            assert_eq!(volume_health(error, 0, loss_ticks), Some(Health::Impaired));
            assert_eq!(volume_health(error, 1, loss_ticks), Some(Health::Impaired));
            assert_eq!(volume_health(error, 2, loss_ticks), Some(Health::Lost));
        }
        assert_eq!(volume_health(error, 2, 3), Some(Health::Impaired));
        assert_eq!(volume_health(error, 3, 3), Some(Health::Lost));
    }
}

#[test]
fn volume_status_and_state_map_to_health() {
    let states = [
        ListedVolumeState::Creating,
        ListedVolumeState::Available,
        ListedVolumeState::InUse,
        ListedVolumeState::Deleting,
        ListedVolumeState::Deleted,
        ListedVolumeState::Error,
    ];
    let statuses = [
        VolumeStatus::Ok,
        VolumeStatus::Warning,
        VolumeStatus::Impaired,
        VolumeStatus::InsufficientData,
    ];
    for state in states {
        for status in statuses {
            for errors in [0, 1, 2, 9] {
                let serving = matches!(
                    state,
                    ListedVolumeState::Available | ListedVolumeState::InUse
                );
                let expected = if state == ListedVolumeState::Error {
                    Some(match errors >= 2 {
                        true => Health::Lost,
                        false => Health::Impaired,
                    })
                } else if status == VolumeStatus::InsufficientData {
                    None
                } else if serving && status == VolumeStatus::Ok {
                    Some(Health::Available)
                } else {
                    Some(Health::Impaired)
                };
                let health = volume_health(Some(condition(state, status)), errors, 2);
                assert_eq!(health, expected, "{state:?} {status:?} {errors}");
            }
        }
    }
    let pinned = [
        (
            ListedVolumeState::InUse,
            VolumeStatus::Ok,
            Some(Health::Available),
        ),
        (
            ListedVolumeState::Available,
            VolumeStatus::Warning,
            Some(Health::Impaired),
        ),
        (
            ListedVolumeState::Creating,
            VolumeStatus::Ok,
            Some(Health::Impaired),
        ),
        (
            ListedVolumeState::Deleted,
            VolumeStatus::Ok,
            Some(Health::Impaired),
        ),
        (
            ListedVolumeState::Error,
            VolumeStatus::Ok,
            Some(Health::Impaired),
        ),
        (
            ListedVolumeState::Error,
            VolumeStatus::InsufficientData,
            Some(Health::Impaired),
        ),
        (
            ListedVolumeState::Deleting,
            VolumeStatus::InsufficientData,
            None,
        ),
    ];
    for (state, status, health) in pinned {
        assert_eq!(volume_health(Some(condition(state, status)), 1, 2), health);
    }
    let error = Some(condition(ListedVolumeState::Error, VolumeStatus::Ok));
    assert_eq!(volume_health(error, 2, 2), Some(Health::Lost));
    let unvalued = Some(condition(
        ListedVolumeState::Error,
        VolumeStatus::InsufficientData,
    ));
    assert_eq!(volume_health(unvalued, 2, 2), Some(Health::Lost));
    assert_eq!(volume_health(None, 5, 2), None);
}

#[test]
fn a_volume_without_a_value_makes_the_zone_view_incomplete() {
    let listing = [
        (
            volume(1),
            condition(ListedVolumeState::InUse, VolumeStatus::Ok),
        ),
        (
            volume(2),
            condition(ListedVolumeState::InUse, VolumeStatus::Impaired),
        ),
        (
            volume(3),
            condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData),
        ),
    ];
    let mut memory = VolumeMemory::new(&bounds());
    observe(&mut memory, &listing, 0);
    let judged = memory.judge(volume(1), &named(&[1, 2, 3, 4]), 0);
    assert_eq!(
        judged,
        VolumeJudgement {
            health: Some(Health::Available),
            others: 1,
            complete: false,
            streak: 0,
            confirmed: false,
        }
    );
    assert!(!memory.judge(volume(1), &named(&[1, 2, 3]), 0).complete);
    let whole = memory.judge(volume(1), &named(&[1, 2]), 0);
    assert!(whole.complete);
    assert_eq!(whole.others, 1);
    let skipped = memory.judge(volume(1), &named(&[1, 2]), 1);
    assert_eq!((skipped.health, skipped.complete), (None, false));

    let mut memory = VolumeMemory::new(&bounds());
    observe(&mut memory, &listing, 0);
    assert_eq!(memory.observe(Err(Unlisted), 1, at(1)), Err(Unlisted));
    let failed = memory.judge(volume(1), &named(&[1, 2]), 1);
    assert_eq!((failed.health, failed.complete), (None, false));
    let sole = memory.judge(volume(1), &named(&[1]), 1);
    assert_eq!((sole.health, sole.complete), (None, false));
}

#[test]
fn a_lost_volume_counts_other_lost_volumes_and_not_itself() {
    let mut memory = VolumeMemory::new(&bounds());
    let listing = [
        (
            volume(1),
            condition(ListedVolumeState::Error, VolumeStatus::Impaired),
        ),
        (
            volume(2),
            condition(ListedVolumeState::Error, VolumeStatus::Impaired),
        ),
        (
            volume(3),
            condition(ListedVolumeState::InUse, VolumeStatus::Ok),
        ),
    ];
    observe(&mut memory, &listing, 0);
    observe(&mut memory, &listing, 1);
    let all = named(&[1, 2, 3]);
    let judged = memory.judge(volume(1), &all, 1);
    assert_eq!(
        judged,
        VolumeJudgement {
            health: Some(Health::Lost),
            others: 1,
            complete: true,
            streak: 0,
            confirmed: false,
        }
    );
    assert_eq!(memory.judge(volume(3), &all, 1).others, 2);
    assert_eq!(memory.judge(volume(1), &named(&[1]), 1).others, 0);
}

#[test]
fn a_lost_volume_is_judged_against_each_kind_of_neighbor() {
    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let neighbors = [
        (None, 0, false),
        (
            Some(condition(
                ListedVolumeState::InUse,
                VolumeStatus::InsufficientData,
            )),
            0,
            false,
        ),
        (
            Some(condition(ListedVolumeState::Creating, VolumeStatus::Ok)),
            1,
            true,
        ),
        (
            Some(condition(ListedVolumeState::Deleted, VolumeStatus::Ok)),
            1,
            true,
        ),
        (
            Some(condition(
                ListedVolumeState::Available,
                VolumeStatus::Impaired,
            )),
            1,
            true,
        ),
        (
            Some(condition(ListedVolumeState::Available, VolumeStatus::Ok)),
            0,
            true,
        ),
    ];
    for (neighbor, others, complete) in neighbors {
        let mut memory = VolumeMemory::new(&bounds());
        let mut listing = vec![(volume(1), error)];
        listing.extend(neighbor.map(|neighbor| (volume(2), neighbor)));
        observe(&mut memory, &listing, 0);
        observe(&mut memory, &listing, 1);
        let judged = memory.judge(volume(1), &named(&[1, 2]), 1);
        let expected = VolumeJudgement {
            health: Some(Health::Lost),
            others,
            complete,
            streak: 0,
            confirmed: false,
        };
        assert_eq!(judged, expected, "{neighbor:?}");
    }
}

#[test]
fn differing_rows_for_one_volume_make_the_listing_unusable_in_either_order() {
    let error = (
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    );
    let serving = (
        volume(1),
        condition(ListedVolumeState::InUse, VolumeStatus::Ok),
    );
    let other = (
        volume(2),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    );
    for conflict in [[serving, error], [error, serving]] {
        let mut memory = VolumeMemory::new(&bounds());
        observe(&mut memory, &[error, other], 0);
        let mut listing = conflict.to_vec();
        listing.push(other);
        assert_eq!(memory.observe(Ok(&listing), 1, at(1)), Err(Unlisted));
        let judged = memory.judge(volume(1), &named(&[1, 2]), 1);
        assert_eq!((judged.health, judged.complete), (None, false));
        assert_eq!(memory.health(volume(2), 1), None);
        observe(&mut memory, &[error, other], 2);
        assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
        assert_eq!(memory.health(volume(2), 2), Some(Health::Impaired));
    }
    let mut memory = VolumeMemory::new(&bounds());
    observe(&mut memory, &[error, error], 0);
    assert_eq!(memory.health(volume(1), 0), Some(Health::Impaired));
    observe(&mut memory, &[error], 1);
    assert_eq!(memory.health(volume(1), 1), Some(Health::Lost));
}

#[test]
fn report_memory_drops_the_hosts_the_directory_leaves_out() {
    let mut reports = ReportMemory::default();
    reports.track(&directory(2, 1), START);
    let mut slots = Slots::default();
    for sequence in [1, 2] {
        for writer in [1, 2] {
            let report = report(writer, sequence);
            let admission = slots.admission(&report);
            reports.accepted(report, admission, START + (sequence - 1) * S);
        }
    }
    reports.track(&directory(1, 1), START + S);
    assert!(reports.silence(host(1), START + S).advanced);
    assert_eq!(reports.silence(host(2), START + 100 * S), silence(false, 0));
}

#[test]
fn report_memory_holds_no_report_of_an_instance_the_directory_replaced() {
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    reports.accepted(report(1, 1), BootAdmission::New { slot: 0 }, START);
    assert_eq!(reports.latest(host(1)).map(|held| held.sequence), Some(1));
    let mut renamed = listing(1, 1);
    renamed.hosts[0].instance = instance(9);
    let keys = report_keys(&renamed);
    let renamed = Directory::<ReconcilerProjection>::new(renamed, keys).unwrap();
    reports.track(&renamed, START + S);
    assert!(reports.latest(host(1)).is_none());
}

/// A report whose entries are the waits of `volumes`, each in phase `Standby`.
fn waiting(sequence: u64, volumes: impl Iterator<Item = usize>) -> HostReport {
    use crate::failover::report::{Phase, RecordedRole};
    let wait = |at: usize| VolumeEntry {
        phase: Some(Phase::Standby),
        named: Some(true),
        ..report_tests::bare(&format!("vol-{at:x}"), RecordedRole::Standby)
    };
    HostReport {
        entries: volumes.map(wait).collect(),
        ..report(1, sequence)
    }
}

fn waited(reports: &ReportMemory, at: usize) -> Option<u64> {
    let entry = &waiting(1, at..=at).entries[0];
    reports.waited(host(1), entry.shard, entry.volume)
}

#[test]
fn a_report_that_promotes_no_boot_stamps_its_wait_entries() {
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    let first = report(1, 1).writer.boot;
    reports.accepted(report(1, 1), BootAdmission::New { slot: 0 }, START);
    let mut second = report(1, 1);
    second.writer.boot = [0x5c; 16];
    reports.accepted(second, BootAdmission::New { slot: 1 }, START + S);
    let older = waiting(2, 1..=1);
    assert_eq!(older.writer.boot, first);
    reports.accepted(
        older.clone(),
        BootAdmission::Kept { slot: 0 },
        START + 2 * S,
    );
    let held = reports.latest(host(1)).map(|held| held.writer.boot);
    assert_eq!(
        held,
        Some([0x5c; 16]),
        "the second boot's report stays held"
    );
    let behind_second = silence(true, S);
    assert_eq!(
        reports.silence(host(1), START + 2 * S),
        behind_second,
        "the older boot's report stamps no advance"
    );
    assert_eq!(waited(&reports, 1), Some(START + 2 * S));
    assert_eq!(reports.taken_us(host(1)), Some(START + 2 * S));
    reports.accepted(older, BootAdmission::Kept { slot: 0 }, START + 3 * S);
    assert_eq!(
        (reports.taken_us(host(1)), waited(&reports, 1)),
        (Some(START + 2 * S), Some(START + 2 * S)),
        "a sequence the slot holds is not recorded"
    );
}

/// The second report holds `MAX_ENTRIES` other waits. A memory that keeps the latest `MAX_ENTRIES` stamps drops
/// the first report's stamp, 10 s old, on the second.
#[test]
fn a_wait_stamp_leaves_by_its_age_behind_the_host_s_last_report_alone() {
    use crate::failover::report::MAX_ENTRIES;
    let bound = 93 * S;
    let mut reports = ReportMemory::default();
    reports.track(&directory(2, 1), START);
    reports.accepted(waiting(1, 0..=0), BootAdmission::New { slot: 0 }, START);
    let kept = BootAdmission::Kept { slot: 0 };
    reports.accepted(waiting(2, 1..=MAX_ENTRIES), kept, START + TICK);
    reports.expire_waits(bound);
    assert_eq!(waited(&reports, 0), Some(START));
    assert_eq!(waited(&reports, MAX_ENTRIES), Some(START + TICK));
    reports.expire_waits(bound);
    reports.accepted(waiting(3, 1..=1), kept, START + bound);
    reports.expire_waits(bound);
    assert_eq!(waited(&reports, 0), Some(START), "at the bound");
    let other = BootAdmission::New { slot: 0 };
    reports.accepted(report(2, 1), other, START + bound + 1);
    reports.expire_waits(bound);
    assert_eq!(reports.taken_us(host(2)), Some(START + bound + 1));
    assert_eq!(waited(&reports, 0), Some(START), "behind host 2's report");
    reports.accepted(waiting(4, 1..=1), kept, START + bound + 1);
    assert_eq!(waited(&reports, 0), Some(START), "until the caller expires");
    reports.expire_waits(bound);
    assert_eq!(waited(&reports, 0), None, "past the bound");
    assert_eq!(waited(&reports, 2), Some(START + TICK));
    assert_eq!(waited(&reports, 1), Some(START + bound + 1));
}

#[test]
fn the_unhealthy_count_runs_over_promoted_reports_of_one_boot_and_ends_at_one_that_reads_otherwise()
{
    use crate::failover::report::Health;
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    let sealed = |sequence: u64, health: Option<Health>| {
        let mut report = report(1, sequence);
        report.host.health = health;
        report
    };
    let unhealthy = Some(Health::Unhealthy);
    let kept = BootAdmission::Kept { slot: 0 };
    let count = |reports: &ReportMemory| reports.unhealthy(host(1));
    reports.accepted(sealed(1, unhealthy), BootAdmission::New { slot: 0 }, START);
    reports.accepted(sealed(2, unhealthy), kept, START + S);
    assert_eq!(count(&reports), 2);
    reports.accepted(sealed(2, unhealthy), kept, START + 2 * S);
    assert_eq!(count(&reports), 2, "a repeated sequence");
    let mut risen = sealed(1, Some(Health::Healthy));
    risen.writer.boot = [0x5c; 16];
    reports.accepted(risen, BootAdmission::Kept { slot: 1 }, START + 3 * S);
    assert_eq!(reports.latest(host(1)).map(|held| held.sequence), Some(2));
    assert_eq!(count(&reports), 2, "a report that promotes no boot");
    reports.unanswered(host(1), START + 4 * S);
    assert_eq!(count(&reports), 2, "a failed read");
    reports.accepted(sealed(3, unhealthy), kept, START + 5 * S);
    assert_eq!(count(&reports), 3);
    reports.accepted(sealed(4, Some(Health::Healthy)), kept, START + 6 * S);
    assert_eq!(count(&reports), 0, "a healthy report");
    reports.accepted(sealed(5, unhealthy), kept, START + 7 * S);
    reports.accepted(sealed(6, None), kept, START + 8 * S);
    assert_eq!(count(&reports), 0, "a report with no health bit");
    reports.accepted(sealed(7, unhealthy), kept, START + 9 * S);
    reports.accepted(sealed(8, unhealthy), kept, START + 10 * S);
    assert_eq!(count(&reports), 2);
    let mut rebooted = sealed(1, unhealthy);
    rebooted.writer.boot = [0x6d; 16];
    reports.accepted(rebooted, BootAdmission::New { slot: 2 }, START + 11 * S);
    assert_eq!(count(&reports), 1, "a new boot");
    let of_boot = |boot: u8, sequence: u64| {
        let mut report = sealed(sequence, unhealthy);
        report.writer.boot = [boot; 16];
        report
    };
    reports.accepted(
        of_boot(0x6d, 2),
        BootAdmission::Kept { slot: 2 },
        START + 12 * S,
    );
    assert_eq!(count(&reports), 2);
    reports.accepted(
        of_boot(0x5c, 2),
        BootAdmission::Kept { slot: 1 },
        START + 13 * S,
    );
    assert_eq!(count(&reports), 2, "a kept boot's first rise");
    reports.accepted(
        of_boot(0x5c, 3),
        BootAdmission::Kept { slot: 1 },
        START + 14 * S,
    );
    assert_eq!(count(&reports), 1, "a kept boot that becomes current");
    assert_eq!(reports.unhealthy(host(2)), 0, "an untracked host");
}

/// A report that takes no baseline and stamps no advance leaves the held report as it was, so the held report and
/// the stamp the silence reads stay those of one accepted report. Three direct calls stamp nothing: a slot at or
/// above [`BOOTS`], the sequence the slot already holds for the boot, and a kept admission of another boot on the
/// current slot.
#[test]
fn a_report_that_stamps_nothing_leaves_the_held_report() {
    let first = report(1, 1);
    let mut repeat = first.clone();
    repeat.host.detector.self_suspect_us = Some(9);
    let mut other = repeat.clone();
    other.writer.boot = [0x5c; 16];
    let beyond = BootAdmission::New { slot: BOOTS };
    let kept = BootAdmission::Kept { slot: 0 };
    let unstamped = [
        ("a slot at or above BOOTS", repeat.clone(), beyond),
        ("the sequence the slot holds", repeat, kept),
        ("another boot kept on the current slot", other, kept),
    ];
    for (path, arrived, admission) in unstamped {
        let mut reports = ReportMemory::default();
        reports.track(&directory(1, 1), START);
        reports.accepted(first.clone(), BootAdmission::New { slot: 0 }, START);
        reports.accepted(arrived, admission, START + S);
        assert_eq!(**reports.latest(host(1)).unwrap(), first, "{path}");
        let stamped = reports.silence(host(1), START + S);
        assert_eq!(stamped, silence(false, S), "{path}");
    }
}

#[test]
fn judging_every_volume_at_once_leaves_each_shards_own_volumes_out() {
    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let listing = [
        (volume(1), error),
        (
            volume(2),
            condition(ListedVolumeState::InUse, VolumeStatus::Ok),
        ),
        (
            volume(3),
            condition(ListedVolumeState::InUse, VolumeStatus::Warning),
        ),
        (
            volume(4),
            condition(ListedVolumeState::InUse, VolumeStatus::InsufficientData),
        ),
        (
            volume(5),
            condition(ListedVolumeState::Creating, VolumeStatus::Ok),
        ),
    ];
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&listing), 0, at(0)).unwrap();
    memory.observe(Ok(&listing), 1, at(1)).unwrap();
    let judged = |health, others, complete| VolumeJudgement {
        health,
        others,
        complete,
        streak: 0,
        confirmed: false,
    };
    let own = |volumes: &[u8]| named(volumes);
    let subjects = [
        (volume(1), own(&[1]), Reach::Shared),
        (volume(1), own(&[1, 5]), Reach::Shared),
        (volume(4), own(&[4]), Reach::Shared),
        (volume(2), own(&[2]), Reach::Shared),
        (volume(7), own(&[7]), Reach::Shared),
    ];
    let expected = [
        judged(Some(Health::Lost), 2, false),
        judged(Some(Health::Lost), 1, false),
        judged(None, 3, true),
        judged(Some(Health::Available), 3, false),
        judged(None, 3, false),
    ];
    let set = named(&[1, 2, 3, 4, 5]);
    assert_eq!(memory.judge_each(&subjects, &set, 1), expected);
    let alone = memory.judge(volume(4), &named(&[4]), 1);
    assert_eq!(alone, judged(None, 0, true));
    let peer = memory.judge(volume(2), &named(&[2, 4]), 1);
    assert_eq!(peer, judged(Some(Health::Available), 0, false));
    assert_eq!(memory.observe(Err(Unlisted), 2, at(2)), Err(Unlisted));
    let failed = memory.judge_each(&[(volume(2), own(&[2]), Reach::Shared)], &named(&[2]), 2);
    assert_eq!(failed, [judged(None, 0, false)]);
}

#[test]
fn a_failed_volume_with_no_status_counts_as_known_and_impaired_for_an_attached_subject_alone() {
    let in_use = |status| condition(ListedVolumeState::InUse, status);
    let unvalued = condition(ListedVolumeState::Error, VolumeStatus::InsufficientData);
    let listing = [
        (volume(1), unvalued),
        (volume(2), in_use(VolumeStatus::Ok)),
        (volume(3), in_use(VolumeStatus::Impaired)),
        (volume(4), in_use(VolumeStatus::InsufficientData)),
        (volume(6), unvalued),
    ];
    let mut memory = VolumeMemory::new(&bounds());
    memory.observe(Ok(&listing), 0, at(0)).unwrap();
    memory.observe(Ok(&listing), 1, at(1)).unwrap();
    let (attached, shared, instance) = (Reach::Attached, Reach::Shared, Reach::Instance);
    let (known, unknown): (&[u8], &[u8]) = (&[1, 2, 3, 6], &[1, 2, 3, 4, 6]);
    let sound = Some(Health::Available);
    for (set, subject, own, reach, health, others, complete) in [
        (known, 2, &[2][..], attached, sound, 3, true),
        (known, 2, &[2], shared, sound, 1, false),
        (known, 2, &[2], instance, sound, 1, false),
        (known, 1, &[1], attached, None, 2, true),
        (known, 1, &[1], shared, None, 1, false),
        (known, 1, &[1, 6], attached, None, 1, true),
        (unknown, 2, &[2], attached, sound, 3, false),
        (unknown, 4, &[4], attached, None, 3, true),
    ] {
        let subjects = [(volume(subject), named(own), reach)];
        let expected = VolumeJudgement {
            health,
            others,
            complete,
            streak: 0,
            confirmed: false,
        };
        let judged = memory.judge_each(&subjects, &named(set), 1);
        assert_eq!(
            judged,
            [expected],
            "{set:?}: {subject} with {own:?} at {reach:?}"
        );
    }
}

#[test]
fn an_adverse_relist_in_one_tick_starts_no_count() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[running(1)]), now);
    zone.relist(&[], now + S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 0 });
    zone.list(Ok(&[]), now + TICK);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Unknown);
    zone.list(Ok(&[]), now + 2 * TICK);
    assert_eq!(zone.verdict(now + 2 * TICK), HostEvidence::Lost);

    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let serving = condition(ListedVolumeState::InUse, VolumeStatus::Ok);
    let mut memory = VolumeMemory::new(&bounds());
    memory
        .observe(Ok(&[(volume(1), serving)]), 1, at(1))
        .unwrap();
    memory
        .observe(Ok(&[(volume(1), error)]), 1, at(1) + S)
        .unwrap();
    assert_eq!(memory.health(volume(1), 1), Some(Health::Impaired));
    memory.observe(Ok(&[(volume(1), error)]), 2, at(2)).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
    memory.observe(Ok(&[(volume(1), error)]), 3, at(3)).unwrap();
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
}

/// A second listing inside a tick keeps an absence count or an error run above one as it stands, a contrary
/// second listing ends it, and the next tick's listing counts from there.
#[test]
fn a_repeat_inside_a_tick_keeps_a_count_above_one_and_a_contrary_repeat_ends_it() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[]), now);
    zone.list(Ok(&[]), now + TICK);
    zone.relist(&[], now + TICK + S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 2 });
    zone.relist(&[running(1)], now + TICK + 2 * S);
    zone.list(Ok(&[]), now + 2 * TICK);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });

    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    let serving = [(
        volume(1),
        condition(ListedVolumeState::InUse, VolumeStatus::Ok),
    )];
    let mut memory = VolumeMemory::new(&custom_bounds());
    for tick in 0..4 {
        observe(&mut memory, &error, tick);
    }
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
    memory.observe(Ok(&error), 3, at(3) + S).unwrap();
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
    memory.observe(Ok(&serving), 3, at(3) + 2 * S).unwrap();
    observe(&mut memory, &error, 4);
    assert!(memory.erring(volume(1), 4));
    assert_eq!(memory.health(volume(1), 4), Some(Health::Impaired));
}

/// A failed listing and a listing with two differing rows for one volume leave their own tick without a complete
/// listing at once: a judgement on that tick reads no health and an incomplete view, even with the judged volume
/// the only one named.
#[test]
fn a_failed_or_conflicting_listing_leaves_its_own_tick_incomplete_at_once() {
    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let serving = condition(ListedVolumeState::InUse, VolumeStatus::Ok);
    let conflicting = [(volume(1), error), (volume(1), serving)];
    for listing in [Err(Unlisted), Ok(&conflicting[..])] {
        let mut memory = VolumeMemory::new(&bounds());
        observe(&mut memory, &[(volume(1), error)], 0);
        assert!(memory.judge(volume(1), &named(&[1]), 0).complete);
        assert_eq!(memory.observe(listing, 0, at(0) + S), Err(Unlisted));
        let judged = memory.judge(volume(1), &named(&[1]), 0);
        assert_eq!(
            (judged.health, judged.complete),
            (None, false),
            "{listing:?}"
        );
        assert_eq!(memory.unavailable(0).count(), 0);
    }
}

/// A listing whose tick number precedes the previous listing's restarts the dwells, the absence counts and the
/// error runs.
#[test]
fn a_listing_of_an_earlier_tick_restarts_dwells_and_counts() {
    let mut zone = Zone::new();
    zone.tick = 3;
    zone.relist(&[], START + 100 * S);
    zone.tick = 2;
    zone.relist(&[], START + 100 * S + TICK);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });

    let error = [(
        volume(1),
        condition(ListedVolumeState::Error, VolumeStatus::Impaired),
    )];
    let mut memory = VolumeMemory::new(&bounds());
    observe(&mut memory, &error, 3);
    memory.observe(Ok(&error), 2, at(4)).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
}

/// Only the first complete listing in a tick can count toward an instance absence or a volume error run. A later
/// `Err(Unlisted)` in that tick leaves the tick spent.
#[test]
fn a_listing_after_a_failed_one_in_a_spent_tick_starts_no_count() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Ok(&[running(1)]), now);
    let failed = (zone.instances).observe(&zone.directory, Err(Unlisted), zone.tick, now + S);
    assert_eq!(failed, Err(Unlisted));
    zone.relist(&[], now + 2 * S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 0 });
    zone.list(Ok(&[]), now + TICK);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Unknown);
    zone.list(Ok(&[]), now + 2 * TICK);
    assert_eq!(zone.verdict(now + 2 * TICK), HostEvidence::Lost);

    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let serving = condition(ListedVolumeState::InUse, VolumeStatus::Ok);
    let mut memory = VolumeMemory::new(&bounds());
    memory
        .observe(Ok(&[(volume(1), serving)]), 1, at(1))
        .unwrap();
    assert_eq!(memory.observe(Err(Unlisted), 1, at(1) + S), Err(Unlisted));
    memory
        .observe(Ok(&[(volume(1), error)]), 1, at(1) + 2 * S)
        .unwrap();
    assert_eq!(memory.health(volume(1), 1), Some(Health::Impaired));
    memory.observe(Ok(&[(volume(1), error)]), 2, at(2)).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Impaired));
    memory.observe(Ok(&[(volume(1), error)]), 3, at(3)).unwrap();
    assert_eq!(memory.health(volume(1), 3), Some(Health::Lost));
}

#[test]
fn the_first_complete_listing_of_a_tick_counts_after_a_failed_one() {
    let mut zone = Zone::new();
    let now = START + 100 * S;
    zone.list(Err(Unlisted), now);
    zone.relist(&[], now + S);
    assert_eq!(zone.evidence(1), InstanceEvidence::Absent { ticks: 1 });
    zone.list(Ok(&[]), now + TICK);
    assert_eq!(zone.verdict(now + TICK), HostEvidence::Lost);

    let error = condition(ListedVolumeState::Error, VolumeStatus::Impaired);
    let mut memory = VolumeMemory::new(&bounds());
    assert_eq!(memory.observe(Err(Unlisted), 1, at(1)), Err(Unlisted));
    memory
        .observe(Ok(&[(volume(1), error)]), 1, at(1) + S)
        .unwrap();
    assert_eq!(memory.health(volume(1), 1), Some(Health::Impaired));
    memory.observe(Ok(&[(volume(1), error)]), 2, at(2)).unwrap();
    assert_eq!(memory.health(volume(1), 2), Some(Health::Lost));
}

#[test]
fn the_answered_window_holds_loss_to_its_configured_bound() {
    let rule = HostRule::new(80 * S, 100 * S, 300 * S, 180 * S, 2);
    let terminated = InstanceEvidence::Listed {
        state: InstanceState::Terminated,
        checks: StatusCheck::Ok,
        stopped_us: 0,
        impaired_us: 0,
    };
    let silent = silence(true, 500 * S);
    for state in [DirectoryState::Active, DirectoryState::Draining] {
        assert_eq!(
            host_evidence(&rule, state, silent, terminated),
            HostEvidence::Lost
        );
        let at = |answered_us| tick_evidence(&rule, state, silent, answered_us, terminated);
        assert_eq!(at(0), HostEvidence::Unknown, "{state:?}");
        assert_eq!(at(100 * S), HostEvidence::Unknown, "{state:?}");
        assert_eq!(at(100 * S + 1), HostEvidence::Lost, "{state:?}");
    }
    let retired = |answered_us| {
        tick_evidence(
            &rule,
            DirectoryState::Retired,
            silent,
            answered_us,
            terminated,
        )
    };
    assert_eq!(
        (retired(0), retired(100 * S)),
        (HostEvidence::Lost, HostEvidence::Lost)
    );
    let fresh = silence(true, 10 * S);
    let live = tick_evidence(&rule, DirectoryState::Active, fresh, 0, terminated);
    assert_eq!(live, HostEvidence::Conflict);
}

/// The run of complete views keeps a repeat's value within a tick, extends on the next tick, restarts after a gap
/// or a change of active volume, and confirms a loss after `needed` views. A confirmation carries to the next tick
/// of the same lost volume while each judgement reads it lost; one first earned on a tick does not survive an
/// incomplete repeat of that tick, and a judgement that reads the volume not lost ends a carried one for the tick.
#[test]
fn a_view_run_counts_numbered_ticks_of_one_active_volume() {
    let a = VolumeId::new("vol-0a").unwrap();
    let b = VolumeId::new("vol-0b").unwrap();
    let run = |active, tick, views, confirmed, entered| ViewRun {
        active,
        tick,
        views,
        confirmed,
        entered,
    };
    let next =
        |prior, active, tick, complete, lost| ViewRun::next(prior, active, tick, complete, lost, 2);
    let one = run(Some(a), 5, 1, false, false);
    assert_eq!(next(None, a, 5, true, false), one, "a first view");
    assert_eq!(
        next(Some(one), a, 5, true, false).views,
        1,
        "a repeat inside the tick"
    );
    let two = run(Some(a), 6, 2, true, false);
    assert_eq!(next(Some(one), a, 6, true, true), two, "the next tick");
    assert_eq!(
        next(Some(one), a, 6, true, false),
        run(Some(a), 6, 2, false, false),
        "a full run, not lost"
    );
    assert_eq!(
        next(Some(one), a, 7, true, true),
        run(Some(a), 7, 1, false, false),
        "after a gap"
    );
    let incomplete = run(Some(a), 6, 0, false, false);
    assert_eq!(
        next(Some(one), a, 6, false, true),
        incomplete,
        "an incomplete view"
    );
    let zero = run(Some(a), 5, 0, false, false);
    assert_eq!(
        next(Some(zero), a, 5, true, false).views,
        0,
        "a complete retry after an incomplete call"
    );
    let unjudged = Some(ViewRun::unjudged(5));
    assert_eq!(
        next(unjudged, a, 5, true, false).views,
        0,
        "a retry after an unjudged call"
    );
    assert_eq!(
        next(unjudged, a, 6, true, false).views,
        1,
        "after an unjudged tick"
    );
    assert_eq!(
        next(Some(one), b, 5, true, false).views,
        0,
        "another volume inside the tick"
    );
    assert_eq!(
        next(Some(one), b, 6, true, true),
        run(Some(b), 6, 1, false, false),
        "another volume"
    );
    let earned = next(Some(two), a, 6, false, true);
    assert_eq!(
        earned,
        run(Some(a), 6, 0, false, false),
        "earned on the tick, then incomplete"
    );
    assert_eq!(
        next(Some(two), a, 6, true, true),
        two,
        "a complete repeat keeps it"
    );
    let carried = next(Some(two), a, 7, false, true);
    assert_eq!(
        carried,
        run(Some(a), 7, 0, true, true),
        "carried to the next tick"
    );
    assert_eq!(
        next(Some(carried), a, 7, false, true),
        carried,
        "an incomplete repeat of a carried tick"
    );
    assert!(
        !next(Some(two), a, 7, false, false).confirmed,
        "no longer lost"
    );
    assert!(!next(Some(two), a, 8, false, true).confirmed, "after a gap");
    assert!(
        !next(Some(two), b, 7, false, true).confirmed,
        "another volume"
    );
    let broken = next(Some(two), a, 7, true, false);
    assert_eq!(
        broken,
        run(Some(a), 7, 3, false, false),
        "not lost ends the carried confirmation"
    );
    assert_eq!(
        next(Some(broken), a, 7, false, true),
        run(Some(a), 7, 0, false, false),
        "lost again on the tick, incomplete"
    );
    assert!(
        next(Some(broken), a, 7, true, true).confirmed,
        "lost again on the tick, complete past the run"
    );
    let saturated = run(Some(a), 5, u32::MAX, true, false);
    assert_eq!(next(Some(saturated), a, 6, true, true).views, u32::MAX);
    let refused = ViewRun::unjudged(two.tick);
    assert_eq!(
        next(Some(refused), a, 6, true, true).views,
        0,
        "a retry after a failed directory read"
    );
    assert_eq!(
        next(Some(refused), a, 7, true, true),
        run(Some(a), 7, 1, false, false)
    );
}

/// `instance_down` reads an ended instance as down at once, a stopping or stopped one from its dwell on, and an
/// absence from `absent_ticks` listings on; a running instance, impaired or not, no evidence and a shorter absence or
/// stop read not down.
#[test]
fn instance_down_reads_each_instance_evidence_at_its_threshold() {
    let rule = HostRule::of(&bounds());
    let config = bounds().config().clone();
    let listed = |state, checks, stopped_us| InstanceEvidence::Listed {
        state,
        checks,
        stopped_us,
        impaired_us: config.impaired_dwell_us,
    };
    let dwell = config.stopped_dwell_us;
    let cases = [
        (InstanceEvidence::Unlisted, false),
        (InstanceEvidence::Absent { ticks: 0 }, false),
        (
            InstanceEvidence::Absent {
                ticks: config.absent_ticks - 1,
            },
            false,
        ),
        (
            InstanceEvidence::Absent {
                ticks: config.absent_ticks,
            },
            true,
        ),
        (listed(InstanceState::Running, StatusCheck::Ok, 0), false),
        (
            listed(InstanceState::Running, StatusCheck::Impaired, 0),
            false,
        ),
        (
            listed(InstanceState::Terminated, StatusCheck::NotApplicable, 0),
            true,
        ),
        (
            listed(InstanceState::ShuttingDown, StatusCheck::NotApplicable, 0),
            true,
        ),
        (
            listed(
                InstanceState::Stopped,
                StatusCheck::NotApplicable,
                dwell - 1,
            ),
            false,
        ),
        (
            listed(InstanceState::Stopped, StatusCheck::NotApplicable, dwell),
            true,
        ),
        (
            listed(
                InstanceState::Stopping,
                StatusCheck::NotApplicable,
                dwell - 1,
            ),
            false,
        ),
        (
            listed(InstanceState::Stopping, StatusCheck::NotApplicable, dwell),
            true,
        ),
    ];
    for (evidence, down) in cases {
        assert_eq!(instance_down(&rule, evidence), down, "{evidence:?}");
    }
}

/// `answers_no_probe` reads a down instance as answering no probe whatever its report, and a running instance from
/// the tick its checks have been impaired for `impaired_dwell_us` while its report has been silent past `silent_us`
/// with no unanswered read inside `silent_us`. Impaired checks under a publishing report, a silent report under
/// passing checks, and each value one step short of its threshold leave the host able to answer.
#[test]
fn answers_no_probe_reads_a_down_instance_or_dwelt_impairment_under_a_silent_report() {
    let rule = HostRule::of(&bounds());
    let config = bounds().config().clone();
    let (dwell, silent) = (config.impaired_dwell_us, bounds().silent_us());
    let running = |checks, impaired_us| InstanceEvidence::Listed {
        state: InstanceState::Running,
        checks,
        stopped_us: 0,
        impaired_us,
    };
    let terminated = InstanceEvidence::Listed {
        state: InstanceState::Terminated,
        checks: StatusCheck::NotApplicable,
        stopped_us: 0,
        impaired_us: 0,
    };
    let quiet = |advanced, silent_us| Silence {
        advanced,
        silent_us,
    };
    let impaired = running(StatusCheck::Impaired, dwell);
    let cases = [
        (terminated, quiet(true, 0), 0, true),
        (impaired, quiet(true, silent + 1), silent + 1, true),
        (impaired, quiet(false, silent + 1), silent + 1, true),
        (impaired, quiet(true, silent), silent + 1, false),
        (impaired, quiet(true, silent + 1), silent, false),
        (impaired, quiet(true, 0), 0, false),
        (
            running(StatusCheck::Impaired, dwell - 1),
            quiet(true, silent + 1),
            silent + 1,
            false,
        ),
        (
            running(StatusCheck::Ok, dwell),
            quiet(true, silent + 1),
            silent + 1,
            false,
        ),
        (
            InstanceEvidence::Unlisted,
            quiet(true, silent + 1),
            silent + 1,
            false,
        ),
    ];
    for (instance, silence, answered_us, expected) in cases {
        assert_eq!(
            answers_no_probe(&rule, silence, answered_us, instance),
            expected,
            "{instance:?} {silence:?} answered {answered_us}"
        );
    }
}

#[test]
fn a_rekeyed_host_s_statement_is_carried_for_one_fresh_window_or_until_its_next_report() {
    let fresh = 30 * S;
    let mut reports = ReportMemory::default();
    reports.track(&directory(1, 1), START);
    let mut stating = report(1, 1);
    stating.host.instance = Some(instance(7));
    reports.accepted(stating, BootAdmission::New { slot: 0 }, START);
    assert_eq!(reports.stated(host(1), START, fresh), Some(instance(7)));
    reports.forget(host(1));
    reports.track(&directory(1, 1), START + 10 * S);
    assert!(reports.latest(host(1)).is_none());
    let once = reports.stated(host(1), START + 10 * S, fresh);
    assert_eq!(once, Some(instance(7)));
    // The first key change clears the held report. A second key change inside the fresh window keeps the
    // carried statement.
    reports.forget(host(1));
    reports.track(&directory(1, 1), START + 10 * S);
    let carried = |at: u64| reports.stated(host(1), START + at * S, fresh);
    assert_eq!(
        [carried(10), carried(30), carried(31)],
        [Some(instance(7)), Some(instance(7)), None]
    );
    let mut next = report(1, 2);
    next.host.instance = Some(instance(8));
    reports.accepted(next, BootAdmission::New { slot: 0 }, START + 20 * S);
    let stated = reports.stated(host(1), START + 20 * S, fresh);
    assert_eq!(stated, Some(instance(8)));
}

fn early_end(number: u32, at: u8, metadata: crate::failover::report::Metadata) -> VolumeEntry {
    use crate::failover::report::{Ended, Phase, RecordedRole};
    VolumeEntry {
        role: Some(RecordedRole::Owner),
        metadata: Some(metadata),
        phase: Some(Phase::Recovering),
        ended: Some(Ended::Held),
        ..VolumeEntry::unobserved(
            volume(at),
            crate::net::ownership::Shard::new(number).unwrap(),
        )
    }
}

#[test]
fn an_unformatted_hold_is_kept_for_its_shard_and_volume_until_a_labelled_entry_of_that_volume_reads_otherwise()
 {
    use crate::failover::report::{Metadata, Phase, RecordedRole};
    let kept = BootAdmission::Kept { slot: 0 };
    let sealed = |sequence: u64, entries: Vec<VolumeEntry>| HostReport {
        entries,
        ..report(1, sequence)
    };
    let pair = |number: u32, at: u8| {
        let shard = crate::net::ownership::Shard::new(number).unwrap();
        (shard, volume(at))
    };
    let mut reports = ReportMemory::default();
    reports.track(&directory(2, 1), START);
    let held = early_end(1, 1, Metadata::Unformatted);
    reports.accepted(sealed(1, vec![held]), BootAdmission::New { slot: 0 }, START);
    assert_eq!(reports.unformatted(host(1)), [pair(1, 1)]);
    assert!(reports.unformatted(host(2)).is_empty(), "another host");

    reports.accepted(sealed(2, Vec::new()), kept, START + S);
    assert_eq!(
        reports.unformatted(host(1)),
        [pair(1, 1)],
        "a report with no entry"
    );
    let starting = VolumeEntry {
        phase: Some(Phase::Starting),
        metadata: None,
        ended: None,
        ..held
    };
    reports.accepted(sealed(3, vec![starting]), kept, START + 2 * S);
    assert_eq!(
        reports.unformatted(host(1)),
        [pair(1, 1)],
        "an entry of the volume with no metadata label"
    );
    let open = |number: u32, at: u8| VolumeEntry {
        phase: Some(Phase::Serving),
        ended: None,
        ..early_end(number, at, Metadata::Open)
    };
    reports.accepted(sealed(4, vec![open(1, 2)]), kept, START + 3 * S);
    assert_eq!(
        reports.unformatted(host(1)),
        [pair(1, 1)],
        "an open entry of another volume"
    );
    reports.accepted(sealed(5, vec![open(1, 1)]), kept, START + 4 * S);
    assert!(reports.unformatted(host(1)).is_empty(), "the volume opened");

    let others: [fn(&mut VolumeEntry); 4] = [
        |entry| entry.metadata = Some(Metadata::Unsupported),
        |entry| entry.metadata = Some(Metadata::ForeignFormat),
        |entry| entry.role = Some(RecordedRole::Standby),
        |entry| entry.ended = None,
    ];
    for (at, change) in others.into_iter().enumerate() {
        let mut other = held;
        change(&mut other);
        let sequence = 6 + at as u64;
        reports.accepted(sealed(sequence, vec![other]), kept, START + 5 * S);
        assert!(reports.unformatted(host(1)).is_empty(), "entry {at}");
    }

    reports.accepted(sealed(10, vec![held]), kept, START + 6 * S);
    let next = early_end(1, 2, Metadata::Unformatted);
    let beside = early_end(2, 3, Metadata::Unformatted);
    reports.accepted(sealed(11, vec![next, beside]), kept, START + 7 * S);
    assert_eq!(
        reports.unformatted(host(1)),
        [pair(1, 2), pair(2, 3)],
        "a hold on the shard's next volume replaces the first"
    );
    let mut renamed = listing(2, 1);
    renamed.hosts[0].instance = instance(9);
    let keys = report_keys(&renamed);
    let renamed = Directory::<ReconcilerProjection>::new(renamed, keys).unwrap();
    reports.track(&renamed, START + 8 * S);
    assert!(reports.unformatted(host(1)).is_empty(), "another instance");
}
