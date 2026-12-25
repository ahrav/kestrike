//! The case of the handle's side of the seam that needs no runtime: the names of the handle's
//! counters.

use kestrike::native::hosted::Counters;
use kestrike::net::{AdmissionRefusals, FetchReport, OutcomeCounts};

use super::hosted::named;

/// The handle's counters stand under their field paths, an array's places numbered from zero,
/// and a member the handle holds as absent gives no name: before a turn has finished the
/// snapshot names the table's three counts alone, and never a zero in an engine's count's
/// place. Each count below is another number, so two members named in each other's place show.
#[test]
fn the_handle_s_counters_stand_under_their_field_paths_and_an_absent_member_has_no_name() {
    let table = Counters {
        fetch: None,
        refusals: None,
        entries_in_use: 3,
        busy: 4,
        late_results: 5,
        bw_in_allowance_exceeded: None,
        bw_out_allowance_exceeded: None,
        pps_allowance_exceeded: None,
        conntrack_allowance_exceeded: None,
        linklocal_allowance_exceeded: None,
        rx_missed: None,
        port_read_us: None,
        failed_polls: None,
        last_failure: None,
        port_resets: None,
        port_recoveries: None,
    };
    let names = named(&table);
    let listed: Vec<(&str, u64)> = names
        .iter()
        .map(|(name, count)| (&name[..], *count))
        .collect();
    assert_eq!(
        listed,
        [("busy", 4), ("entries_in_use", 3), ("late_results", 5)]
    );

    let outcomes = OutcomeCounts {
        complete: 20,
        missing: 21,
        pressure: 22,
        failed: 23,
        incomplete: 24,
        timed_out: 25,
        cancelled: 26,
        session_ended: 27,
    };
    let fetch = FetchReport {
        get_retries: 10,
        ack_retries: 11,
        gap_acks: 12,
        parked_answers: 13,
        reordered: 14,
        dropped: 15,
        data_pressure: 16,
        outcomes,
        gets_per_datagram: std::array::from_fn(|at| 100 + at as u64),
        first_send_us: 17,
        first_sends: std::array::from_fn(|at| 200 + at as u64),
    };
    let refusals = AdmissionRefusals {
        no_session: 30,
        receive_pressure: 31,
        request_pressure: 32,
        unrouted: 33,
    };
    let names = named(&Counters {
        fetch: Some(fetch),
        refusals: Some(refusals),
        ..table
    });
    // Three counts of the table, seven and one of the fetch report with its eight outcomes,
    // eight places of one array and 24 of the other, and four refusals.
    assert_eq!(names.len(), 3 + 7 + 1 + 8 + 8 + 24 + 4);
    for (name, count) in [
        ("fetch.get_retries", 10),
        ("fetch.ack_retries", 11),
        ("fetch.gap_acks", 12),
        ("fetch.parked_answers", 13),
        ("fetch.reordered", 14),
        ("fetch.dropped", 15),
        ("fetch.data_pressure", 16),
        ("fetch.first_send_us", 17),
        ("fetch.outcomes.complete", 20),
        ("fetch.outcomes.missing", 21),
        ("fetch.outcomes.pressure", 22),
        ("fetch.outcomes.failed", 23),
        ("fetch.outcomes.incomplete", 24),
        ("fetch.outcomes.timed_out", 25),
        ("fetch.outcomes.cancelled", 26),
        ("fetch.outcomes.session_ended", 27),
        ("fetch.gets_per_datagram.0", 100),
        ("fetch.gets_per_datagram.7", 107),
        ("fetch.first_sends.0", 200),
        ("fetch.first_sends.23", 223),
        ("refusals.no_session", 30),
        ("refusals.receive_pressure", 31),
        ("refusals.request_pressure", 32),
        ("refusals.unrouted", 33),
        ("entries_in_use", 3),
    ] {
        assert_eq!(names.get(name), Some(&count), "{name}");
    }
}
