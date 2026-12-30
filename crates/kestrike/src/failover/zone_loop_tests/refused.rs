use crate::failover::report::{READS, ReportError, SecondOwnerRefusal};
use crate::failover::sim::host;
use crate::failover::zone_loop::observe::{RefusedChange, RefusedReports};
use crate::failover::zone_loop::sources::Unreachable;

use super::observe::{Fixture, S, START};

const KEPT: &str = "the loop keeps the last report it accepted from the host";
const UNVERIFIED: &str = "not verified under the report key the directory holds for that host";
const VERIFIED: &str = "verified under the report key the directory holds for that host";

fn refused(number: u64, kind: &str, verified: &str) -> String {
    format!("report of host {number}: refused ({kind}), {verified}; {KEPT}")
}

fn ended(number: u64) -> String {
    format!("report of host {number}: this tick's read of it refused none")
}

fn forged_tag(fixture: &mut Fixture, number: u64) -> Vec<u8> {
    let mut bytes = fixture.sealed(number, &[]);
    *bytes.last_mut().unwrap() ^= 1;
    bytes
}

fn other_schema(fixture: &mut Fixture, number: u64) -> Vec<u8> {
    let mut bytes = fixture.sealed(number, &[]);
    bytes[4..6].copy_from_slice(&(READS.1 + 1).to_be_bytes());
    bytes
}

fn listed_and_lines(
    fixture: &mut Fixture,
    named: &mut RefusedReports,
    step: u64,
) -> (Vec<u64>, Vec<String>) {
    let observation = fixture.observe(START + step * 10 * S);
    let listed = (observation.refused.iter())
        .map(|(host, _)| host.get())
        .collect();
    let lines = named.changes(&observation);
    (listed, lines.iter().map(ToString::to_string).collect())
}

#[test]
fn a_tag_refusal_and_a_schema_refusal_on_two_hosts_name_each_host_with_its_own_refusal() {
    let found = READS.1 + 1;
    let schema = format!("Schema {{ found: {found} }}");
    for (tagged, other) in [(1, 3), (3, 1)] {
        let mut fixture = Fixture::new(3, 1);
        fixture.publish(2, &[]);
        let bytes = forged_tag(&mut fixture, tagged);
        fixture.world.reports.insert(host(tagged), bytes);
        let bytes = other_schema(&mut fixture, other);
        fixture.world.reports.insert(host(other), bytes);
        let observation = fixture.observe(START);
        let mut listed = vec![
            (host(tagged), ReportError::Tag),
            (host(other), ReportError::Schema { found }),
        ];
        listed.sort_by_key(|(host, _)| *host);
        assert_eq!(observation.refused, listed);
        let lines: Vec<String> = (RefusedReports::default().changes(&observation).iter())
            .map(ToString::to_string)
            .collect();
        let mut expected = vec![
            (tagged, refused(tagged, "Tag", UNVERIFIED)),
            (other, refused(other, &schema, UNVERIFIED)),
        ];
        expected.sort();
        let expected: Vec<String> = expected.into_iter().map(|(_, line)| line).collect();
        assert_eq!(lines, expected, "the tag refusal on host {tagged}");
    }
}

#[test]
fn a_refusal_behind_the_tag_s_check_names_the_host_as_verified() {
    let second = ReportError::SecondOwner(SecondOwnerRefusal::Order);
    for (error, kind) in [
        (ReportError::Flag, "Flag"),
        (ReportError::Field, "Field"),
        (second, "SecondOwner(Order)"),
    ] {
        let line = RefusedChange::Refused(host(3), error).to_string();
        assert_eq!(line, refused(3, kind, VERIFIED));
    }
}

#[test]
fn a_refusal_that_stands_names_its_host_once_over_ten_ticks() {
    for sealed_anew in [false, true] {
        let mut fixture = Fixture::new(2, 1);
        let mut named = RefusedReports::default();
        let bytes = forged_tag(&mut fixture, 2);
        fixture.world.reports.insert(host(2), bytes);
        let mut lines = Vec::new();
        for step in 0..10 {
            fixture.publish(1, &[]);
            if sealed_anew {
                let bytes = forged_tag(&mut fixture, 2);
                fixture.world.reports.insert(host(2), bytes);
            }
            let (listed, said) = listed_and_lines(&mut fixture, &mut named, step);
            assert_eq!(listed, [2], "step {step}");
            lines.push(said);
        }
        let mut expected = vec![Vec::new(); 10];
        expected[0] = vec![refused(2, "Tag", UNVERIFIED)];
        assert_eq!(
            lines, expected,
            "a new refused report each tick: {sealed_anew}"
        );
    }
}

#[test]
fn a_refusal_of_another_kind_names_its_host_again_a_duplicate_among_them() {
    let mut fixture = Fixture::new(1, 1);
    let mut named = RefusedReports::default();
    let first = fixture.sealed(1, &[]);
    let second = fixture.sealed(1, &[]);
    let tagged = forged_tag(&mut fixture, 1);
    let schemed = other_schema(&mut fixture, 1);
    let schema = format!("Schema {{ found: {} }}", READS.1 + 1);
    let reads = [
        (first.clone(), vec![]),
        (second, vec![]),
        (first.clone(), vec![refused(1, "Duplicate", VERIFIED)]),
        (first, vec![]),
        (tagged.clone(), vec![refused(1, "Tag", UNVERIFIED)]),
        (tagged, vec![]),
        (schemed, vec![refused(1, &schema, UNVERIFIED)]),
    ];
    for (step, (bytes, expected)) in (0..).zip(reads) {
        fixture.world.reports.insert(host(1), bytes);
        let (listed, lines) = listed_and_lines(&mut fixture, &mut named, step);
        assert_eq!(lines, expected, "step {step}");
        assert_eq!(listed.len(), usize::from(step >= 2), "step {step}");
    }
}

#[test]
fn a_refusal_that_ends_names_its_host_once_on_the_first_answered_read_that_refuses_none() {
    let none: Vec<String> = Vec::new();
    for end in ["accepted", "repeat", "no report"] {
        let mut fixture = Fixture::new(1, 1);
        let mut named = RefusedReports::default();
        let accepted = fixture.sealed(1, &[]);
        fixture.world.reports.insert(host(1), accepted.clone());
        assert_eq!(
            listed_and_lines(&mut fixture, &mut named, 0).1,
            none,
            "{end}"
        );
        let bytes = forged_tag(&mut fixture, 1);
        fixture.world.reports.insert(host(1), bytes);
        let began = vec![refused(1, "Tag", UNVERIFIED)];
        assert_eq!(
            listed_and_lines(&mut fixture, &mut named, 1).1,
            began,
            "{end}"
        );
        assert_eq!(
            listed_and_lines(&mut fixture, &mut named, 2).1,
            none,
            "{end}"
        );
        match end {
            "accepted" => fixture.publish(1, &[]),
            "repeat" => drop(fixture.world.reports.insert(host(1), accepted)),
            _ => drop(fixture.world.reports.remove(&host(1))),
        }
        let closing = listed_and_lines(&mut fixture, &mut named, 3);
        assert_eq!(closing, (vec![], vec![ended(1)]), "{end}");
        for step in 4..8 {
            let said = listed_and_lines(&mut fixture, &mut named, step).1;
            assert_eq!(said, none, "{end}: step {step}");
        }
    }
}

#[test]
fn a_host_that_is_silent_or_unreachable_is_named_on_no_tick() {
    let mut fixture = Fixture::new(3, 1);
    let mut named = RefusedReports::default();
    fixture.world.faults.reports.insert(host(3));
    for step in 0..10 {
        fixture.publish(1, &[]);
        let said = listed_and_lines(&mut fixture, &mut named, step);
        assert_eq!(said, (vec![], vec![]), "step {step}");
    }
}

/// An unanswered report read and a tick that ends at the directory both preserve the host's refusal.
#[test]
fn a_refusal_stands_through_an_unanswered_read_and_a_tick_that_reads_no_directory() {
    let none: Vec<String> = Vec::new();
    let mut fixture = Fixture::new(2, 1);
    let mut named = RefusedReports::default();
    let bytes = forged_tag(&mut fixture, 2);
    fixture.world.reports.insert(host(2), bytes);
    let began = vec![refused(2, "Tag", UNVERIFIED)];
    assert_eq!(listed_and_lines(&mut fixture, &mut named, 0).1, began);
    fixture.world.faults.reports.insert(host(2));
    assert_eq!(
        listed_and_lines(&mut fixture, &mut named, 1),
        (vec![], none.clone())
    );
    fixture.world.faults.reports.clear();
    let unread = (fixture.zone).observe(Err(Unreachable), &mut fixture.world, START + 20 * S);
    assert!(unread.zone.is_err());
    assert_eq!(named.changes(&unread), []);
    assert_eq!(
        listed_and_lines(&mut fixture, &mut named, 3),
        (vec![2], none.clone())
    );
    fixture.publish(2, &[]);
    assert_eq!(
        listed_and_lines(&mut fixture, &mut named, 4),
        (vec![], vec![ended(2)])
    );
}

#[test]
fn a_host_the_directory_no_longer_lists_drops_out_with_no_line() {
    let mut wide = Fixture::new(3, 1);
    let mut narrow = Fixture::new(2, 1);
    let mut named = RefusedReports::default();
    let bytes = forged_tag(&mut wide, 3);
    wide.world.reports.insert(host(3), bytes);
    let began = vec![refused(3, "Tag", UNVERIFIED)];
    assert_eq!(listed_and_lines(&mut wide, &mut named, 0).1, began);
    assert_eq!(listed_and_lines(&mut narrow, &mut named, 1).1, [""; 0]);
    assert_eq!(listed_and_lines(&mut wide, &mut named, 2).1, began);
}
