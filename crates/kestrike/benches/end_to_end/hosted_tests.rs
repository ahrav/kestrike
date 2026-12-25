//! The case of the handle's side of the seam that needs no runtime: the handle's counters as
//! the seam's snapshot.

use std::collections::BTreeMap;

use kestrike::native::hosted::Counters;
use kestrike::net::{AdmissionRefusals, FetchReport, OutcomeCounts};

use super::adapter::Snapshot;
use super::client::Port;
use super::hosted::mapped;

/// The handle's counters stand under their field paths, an array's places numbered from zero,
/// and a member the handle holds as absent gives no name: before a turn has finished the
/// snapshot names the table's three counts alone, and never a zero in an engine's count's
/// place, and it holds no count of the port and no instant of a read. The port's six counts
/// and the instant of their read stand as the handle gives them, a zero that a read gave
/// among them, and under no name. The last failure's error number has no name, and no count
/// of turns stands. Each count below is another number, so two members named in each other's
/// place show.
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
    let three = [("busy", 4), ("entries_in_use", 3), ("late_results", 5)];
    let absent = Snapshot {
        counters: BTreeMap::from(three.map(|(name, count)| (name.to_owned(), count))),
        ..Snapshot::default()
    };
    assert_eq!(mapped(&table), absent);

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
    let read = mapped(&Counters {
        fetch: Some(fetch),
        refusals: Some(refusals),
        bw_in_allowance_exceeded: Some(40),
        bw_out_allowance_exceeded: Some(41),
        pps_allowance_exceeded: Some(42),
        conntrack_allowance_exceeded: Some(43),
        linklocal_allowance_exceeded: Some(0),
        rx_missed: Some(44),
        port_read_us: Some(45),
        failed_polls: Some(50),
        last_failure: Some(Some(51)),
        port_resets: Some(52),
        port_recoveries: Some(53),
        ..table
    });
    let port = Port {
        bw_in_allowance_exceeded: Some(40),
        bw_out_allowance_exceeded: Some(41),
        pps_allowance_exceeded: Some(42),
        conntrack_allowance_exceeded: Some(43),
        linklocal_allowance_exceeded: Some(0),
        rx_missed_frames: Some(44),
    };
    assert_eq!(
        (read.port, read.port_read_us, read.turns),
        (port, Some(45), None)
    );
    // Three counts of the table, seven and one of the fetch report with its eight outcomes,
    // eight places of one array and 24 of the other, four refusals, and the three further
    // counts of the runtime's life.
    let names = read.counters;
    assert_eq!(names.len(), 3 + 7 + 1 + 8 + 8 + 24 + 4 + 3);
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
        ("failed_polls", 50),
        ("port_resets", 52),
        ("port_recoveries", 53),
    ] {
        assert_eq!(names.get(name), Some(&count), "{name}");
    }
}
