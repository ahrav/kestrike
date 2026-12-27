use super::*;
use crate::failover::report::alarm_tests::Input;

fn blocked(report: &Report) -> (usize, Vec<(usize, u64, u64)>) {
    let (inputs, refused) = alarms::inputs(&report.alarm_log);
    assert_eq!(refused, 0, "the readers accept every sealed record");
    let (mut statuses, mut blocked) = (0, Vec::new());
    for input in &inputs {
        let Input::Record { source, view, .. } = input else {
            continue;
        };
        if *source != "status" {
            continue;
        }
        statuses += 1;
        for part in view["zones"].as_array().expect("a status's zones") {
            let zone = part["zone"].as_u64().expect("a zone");
            let count = part["classes"]["blocked"].as_u64().expect("a count");
            if count > 0 {
                blocked.push((statuses, zone, count));
            }
        }
    }
    (statuses, blocked)
}

#[test]
fn no_status_of_a_healthy_wave_a_lone_owner_loss_or_a_zone_s_return_reads_a_shard_blocked() {
    type Make = fn(u64) -> Config;
    let histories: [(&str, Make); 3] = [
        ("a healthy wave", Config::wave),
        ("an owner loss beside a live standby", Config::reenroll),
        ("a zone's return", Config::zone_loss),
    ];
    for (name, config) in histories {
        for root in [1, 2, 3] {
            let report = run_shared(&config(root)).expect("a run inside the limits");
            assert_eq!(report.credit(), Verdict::Pass, "{name}, root {root}");
            let (statuses, blocked) = blocked(&report);
            assert!(statuses > 0, "{name}, root {root}");
            assert_eq!(blocked, [], "{name}, root {root}: of {statuses} statuses");
        }
    }
}
