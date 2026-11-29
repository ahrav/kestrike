//! The loop's verdict on a host whose accepted reports come from several boots, through `ZoneLoop::observe`'s
//! report reader and report memory.

use core::num::NonZeroU64;

use crate::failover::report::Writer;
use crate::failover::sim::host;
use crate::failover::zone_loop::evidence::{HostEvidence, InstanceState, StatusCheck};

use super::config::REPORT_PERIOD_US;
use super::directory::host_key;
use super::observe::{Fixture, S, START, host_state};

const TICK: u64 = 10 * S;

/// One boot of host 1 that publishes its reports to the fixture's report source.
struct Boot {
    writer: Writer,
    elapsed_us: u64,
}

impl Boot {
    fn new() -> Self {
        let period = NonZeroU64::new(REPORT_PERIOD_US).unwrap();
        Self {
            writer: Writer::new(host(1), &host_key(1), period).unwrap(),
            elapsed_us: 0,
        }
    }

    fn publish(&mut self, fixture: &mut Fixture, sealed_at_us: u64) {
        let state = host_state();
        let sealed = self.writer.seal(&state, &[], sealed_at_us, self.elapsed_us);
        self.elapsed_us += REPORT_PERIOD_US;
        fixture.world.reports.insert(host(1), sealed.unwrap());
    }
}

fn instance_of(fixture: &mut Fixture, state: InstanceState, checks: StatusCheck) {
    let listed = &mut fixture.world.instances[0];
    (listed.state, listed.instance_check) = (state, checks);
}

/// The loop's verdict on host 1 at `now_us`, and the boot of the report it holds for the host.
fn observe(fixture: &mut Fixture, now_us: u64) -> (HostEvidence, Option<[u8; 16]>) {
    let observation = fixture.observe(now_us);
    let zone = observation.zone.unwrap();
    let view = zone.hosts.iter().find(|view| view.entry.host == host(1));
    let view = view.unwrap();
    (
        view.verdict,
        view.report.as_ref().map(|report| report.writer.boot),
    )
}

/// A running boot whose reports alternate with the delayed reports of an earlier boot, after a stray report of a
/// third boot took the current place, reads live past the silent window and the impaired dwell.
#[test]
fn two_earlier_boots_that_alternate_keep_the_running_host_live_in_the_loop() {
    let mut fixture = Fixture::new(1, 1);
    instance_of(&mut fixture, InstanceState::Running, StatusCheck::Impaired);
    let (mut backlog, mut running, mut stray) = (Boot::new(), Boot::new(), Boot::new());
    backlog.publish(&mut fixture, 1_000);
    observe(&mut fixture, START);
    running.publish(&mut fixture, 2_000);
    observe(&mut fixture, START + S);
    stray.publish(&mut fixture, 500);
    observe(&mut fixture, START + 2 * S);
    let mut seen = (HostEvidence::Unknown, None);
    for period in 1..=20 {
        backlog.publish(&mut fixture, 1_000 + period);
        observe(&mut fixture, START + period * TICK);
        running.publish(&mut fixture, 2_000 + period);
        seen = observe(&mut fixture, START + period * TICK + S);
    }
    assert_eq!(seen.0, HostEvidence::Live);
}

/// After five boots, the delayed higher sequences of three boots the reader still keeps leave the last boot's report
/// the loop's, and the terminated instance never reads `Conflict`.
#[test]
fn a_delayed_report_of_a_boot_the_reader_keeps_reads_no_conflict_in_the_loop() {
    let mut fixture = Fixture::new(1, 1);
    let mut boots: Vec<Boot> = (0..5).map(|_| Boot::new()).collect();
    let order = [(1, 2_000), (2, 3_000), (3, 4_000), (0, 1_000), (4, 5_000)];
    let mut now_us = START;
    for (boot, sealed_at_us) in order {
        boots[boot].publish(&mut fixture, sealed_at_us);
        observe(&mut fixture, now_us);
        now_us += S;
    }
    let last = now_us - S;
    let (_, last_boot) = observe(&mut fixture, last);
    instance_of(
        &mut fixture,
        InstanceState::Terminated,
        StatusCheck::NotApplicable,
    );
    let delayed = [(1, 2_010), (2, 3_010), (3, 4_010)];
    let mut at = last;
    for (window, (boot, sealed_at_us)) in (1..).zip(delayed) {
        while at + 5 * S < last + window * 55 * S {
            at += 5 * S;
            observe(&mut fixture, at);
        }
        at = last + window * 55 * S;
        boots[boot].publish(&mut fixture, sealed_at_us);
        let (verdict, held) = observe(&mut fixture, at);
        assert_ne!(
            verdict,
            HostEvidence::Conflict,
            "boot {boot} at {window} windows"
        );
        assert_eq!(held, last_boot, "boot {boot} at {window} windows");
    }
    let lost = last + 165 * S + 61 * S;
    while at < lost {
        at += 5 * S;
        observe(&mut fixture, at.min(lost));
    }
    assert_eq!(observe(&mut fixture, lost).0, HostEvidence::Lost);
}
