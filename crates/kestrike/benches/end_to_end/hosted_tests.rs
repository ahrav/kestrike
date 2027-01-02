//! The cases of the handle's side of the seam that need no runtime: the handle's counters as
//! the seam's snapshot, and the reading of the handle's peer rows.

use std::collections::BTreeMap;

use kestrike::failover::identity::Exhid;
use kestrike::native::Link;
use kestrike::native::hosted::{Counters, PeerRow};
use kestrike::net::driver::{InvalidateRefusals, PutRefusals};
use kestrike::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};
use kestrike::net::{
    ActiveSession, AdmissionRefusals, FetchReport, OutcomeCounts, SessionObserved, SessionState,
};

use super::adapter::Snapshot;
use super::client::Port;
use super::hosted::{mapped, shown};

/// The handle's counters stand under their field paths, an array's places numbered from zero,
/// and a member the handle holds as absent gives no name: before a turn has finished the
/// snapshot names the table's three counts, the driver's counts of strangers, of datagrams
/// received and of frames refused as too late, and the count of decided rekeys alone, and never
/// a zero in an engine's count's place, and it holds no count of the port and no instant of a
/// read. The port's six counts and the instant of their read
/// stand as the handle gives them, a zero that a read gave among them, and under no name. The
/// last failure's error number, the link's state and the key epoch have no name, and the count
/// of the polling thread's turns and its longest turn stand as the snapshot's own two and under
/// no name. The driver's counts of the puts and the invalidates that an engine refused and of
/// the puts' waits for a source slot stand above zero in the second snapshot and give no name
/// there either: the count of the names is the count without them, and the whole second
/// snapshot is the snapshot of the same counters with the three absent, so a name that holds
/// one of the three in another count's place shows. Each count
/// below is another number, so two members named in each other's place show.
#[test]
fn the_handle_s_counters_stand_under_their_field_paths_and_an_absent_member_has_no_name() {
    let table = Counters {
        fetch: None,
        refusals: None,
        entries_in_use: 3,
        busy: 4,
        late_results: 5,
        strangers: 6,
        received: 60,
        stale: 61,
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
        link: Link::Up,
        poll_turns: 7,
        poll_longest_us: None,
        key_epoch: 8,
        rekeys_decided: 9,
        put_refusals: None,
        invalidate_refusals: None,
        put_source_waits: None,
    };
    let five = [
        ("busy", 4),
        ("entries_in_use", 3),
        ("late_results", 5),
        ("strangers", 6),
        ("received", 60),
        ("stale", 61),
        ("rekeys_decided", 9),
    ];
    let absent = Snapshot {
        counters: BTreeMap::from(five.map(|(name, count)| (name.to_owned(), count))),
        turns: Some(7),
        longest_us: Some(None),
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
    let populated = Counters {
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
        link: Link::Lost,
        poll_turns: 54,
        poll_longest_us: Some(55),
        put_refusals: Some(PutRefusals {
            no_session: 70,
            request_pressure: 71,
            unrouted: 72,
        }),
        invalidate_refusals: Some(InvalidateRefusals {
            no_session: 80,
            request_pressure: 81,
            unrouted: 82,
            request_numbers_spent: 83,
        }),
        put_source_waits: Some(90),
        ..table
    };
    let read = mapped(&populated);
    // THE THREE ARE LEFT OUT WHOLE: the snapshot of the populated counters is the snapshot of the same counters with the three members absent, in every name and every other member, so no name of the seam stands for one of the three.
    let without = Counters {
        put_refusals: None,
        invalidate_refusals: None,
        put_source_waits: None,
        ..populated
    };
    assert_eq!(
        read,
        mapped(&without),
        "the snapshot of the populated counters beside that of the same counters with the three absent"
    );
    let port = Port {
        bw_in_allowance_exceeded: Some(40),
        bw_out_allowance_exceeded: Some(41),
        pps_allowance_exceeded: Some(42),
        conntrack_allowance_exceeded: Some(43),
        linklocal_allowance_exceeded: Some(0),
        rx_missed_frames: Some(44),
    };
    assert_eq!(
        (read.port, read.port_read_us, read.turns, read.longest_us),
        (port, Some(45), Some(54), Some(Some(55)))
    );
    // Three counts of the table, the three of the driver's receive, seven and one of the fetch report
    // with its eight outcomes, eight places of one array and 24 of the other, four refusals,
    // the three further counts of the runtime's life, and the count of decided rekeys; the
    // driver's three counts of refused puts and invalidates, present above zero, add no name.
    let names = read.counters;
    assert_eq!(names.len(), 3 + 3 + 7 + 1 + 8 + 8 + 24 + 4 + 3 + 1);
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
        ("strangers", 6),
        ("received", 60),
        ("stale", 61),
        ("failed_polls", 50),
        ("port_resets", 52),
        ("port_recoveries", 53),
        ("rekeys_decided", 9),
    ] {
        assert_eq!(names.get(name), Some(&count), "{name}");
    }
}

/// The peer rows show an active session where any row holds one, in whatever place it stands,
/// and show none where no row does; no row is no answer and never a session that is not
/// active. A reader of the first row alone answers the rows whose session stands behind the
/// first otherwise, and a reader of the last row alone the rows whose session stands ahead of
/// the last.
#[test]
fn a_session_that_any_peer_row_holds_shows_as_active_and_no_row_shows_nothing() {
    let idle = PeerRow {
        slot: 0,
        admitted: false,
        fault: None,
        session: SessionObserved {
            state: SessionState::Opening,
            activations: 0,
            active: None,
        },
        other_version: None,
    };
    let declared = (
        Shard::new(1),
        ShardGeneration::new(2),
        ActivatedEpoch::new(4),
    );
    let (Some(shard), Some(generation), Some(epoch)) = declared else {
        panic!("a shard and a generation above zero and an even epoch are each one its type takes")
    };
    let host = Exhid::new([6; 16]).expect("an identity of sixteen bytes that are not all zero");
    let tenure = Tenure {
        generation,
        epoch,
        host,
    };
    let session = SessionObserved {
        state: SessionState::Active,
        activations: 1,
        active: Some(ActiveSession {
            owner_nonce: [5; 16],
            shard,
            tenure,
        }),
    };
    let active = PeerRow {
        admitted: true,
        session,
        ..idle
    };
    for (rows, answer) in [
        (&[][..], None),
        (&[idle][..], Some(false)),
        (&[idle, idle][..], Some(false)),
        (&[idle, active][..], Some(true)),
        (&[active, idle][..], Some(true)),
        (&[idle, idle, active][..], Some(true)),
    ] {
        assert_eq!(shown(rows), answer, "{} rows", rows.len());
    }
}
