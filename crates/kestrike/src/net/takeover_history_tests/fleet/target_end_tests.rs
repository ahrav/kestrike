//! When the handoff target ends before serving, the gated run fires `wave-halted` and the scripted run fires
//! `need-fresh`.

use std::collections::BTreeMap;

use super::super::ROUND_US;
use super::handoff_faults::HandoffFault;
use super::volume_tests::passing;
use super::*;
use crate::failover::report::alarm_tests::catalog;
use crate::failover::rollout::State;

struct Seen {
    rows: Vec<(String, &'static str, u64, usize)>,
    last: Option<(State, Option<String>)>,
    taken: Vec<(u32, u64)>,
    from: Option<u64>,
}

fn seen(name: &str, config: &Config) -> Seen {
    let report = passing(config);
    let mut last = None;
    for (round, zone, state, reason) in &report.waves.states {
        let read = (*state, reason.clone());
        if last.as_ref() != Some(&read) {
            println!("{name}\tgate\t{round}\t{zone}\t{state:?}\t{reason:?}");
        }
        last = Some(read);
    }
    for transfer in &report.waves.transfers {
        println!(
            "{name}\ttransfer\t{}\t{}\t{}\t{:?}\t{:?}\t{:?}",
            transfer.round,
            transfer.from,
            transfer.to,
            transfer.handed,
            transfer.stopped.map(|(round, _)| round),
            transfer.recovered
        );
    }
    for chosen in &report.recon.designations {
        println!(
            "{name}\tdesignation\t{}\t{}\t{}\t{:?}\t{}",
            chosen.round, chosen.shard, chosen.host, chosen.repair, chosen.attached
        );
    }
    for attempt in &report.hosts.takeovers {
        println!(
            "{name}\ttakeover\t{}\t{}\t{:?}",
            attempt.shard, attempt.host, attempt.refused
        );
    }
    for park in &report.hosts.parks {
        println!(
            "{name}\tpark\t{}\t{}\t{:?}",
            park.shard, park.host, park.exit
        );
    }
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "{name}");
    let mut rows: BTreeMap<String, (&'static str, u64, usize)> = BTreeMap::new();
    for fired in alarms::fired(&catalog(), &inputs) {
        let row = rows
            .entry(fired.row)
            .or_insert((fired.severity, fired.at_us, 0));
        row.1 = row.1.min(fired.at_us);
        row.2 += 1;
    }
    let mut rows: Vec<(String, &'static str, u64, usize)> = (rows.into_iter())
        .map(|(row, (severity, at_us, count))| (row, severity, at_us / ROUND_US, count))
        .collect();
    rows.sort_by_key(|(_, _, round, _)| *round);
    for (row, severity, round, count) in &rows {
        println!("{name}\trow\t{round}\t{row}\t{severity}\t{count}");
    }
    let taken = (report.hosts.takeovers.iter())
        .filter(|attempt| attempt.refused.is_none())
        .map(|attempt| (attempt.shard, attempt.host))
        .collect();
    Seen {
        rows,
        last,
        taken,
        from: report.waves.transfers.first().map(|transfer| transfer.from),
    }
}

fn ids(seen: &Seen) -> Vec<&str> {
    let mut ids: Vec<&str> = seen.rows.iter().map(|(row, ..)| row.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn a_gated_handoff_to_an_ended_target_pages_the_halt_and_its_outgoing_owner_takes_the_shard_back() {
    let planned = seen("planned-ended", &Config::planned_handoff_ended(1));
    assert_eq!(
        ids(&planned),
        [
            "owner-attach-ended",
            "owner-stalled",
            "producer-missing",
            "shard-silent",
            "wave-halted"
        ]
    );
    let halted = (State::Halted, Some("Takeover".to_owned()));
    assert_eq!(planned.last, Some(halted));
    let from = planned.from.expect("the admitted transfer");
    assert!(planned.taken.iter().all(|(_, host)| *host == from));
    assert_eq!(planned.taken.len(), 1);
    let scripted = seen("scripted-ended", &Config::handoff_ended(1));
    assert_eq!(
        ids(&scripted),
        [
            "need-fresh",
            "owner-attach-ended",
            "owner-stalled",
            "producer-missing",
            "shard-silent"
        ]
    );
    seen("planned", &Config::planned_handoff(1));
    seen(
        "target-dies",
        &Config::handoff_fault(1, HandoffFault::TargetDies),
    );
}
