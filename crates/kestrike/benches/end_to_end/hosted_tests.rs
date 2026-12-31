//! The cases of the handle's side of the seam that need no runtime: the handle's counters as
//! the seam's snapshot, the reading of the handle's peer rows, and the reading of a named
//! thread's CPU time from that thread's own clock.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use kestrike::failover::identity::Exhid;
use kestrike::native::Link;
use kestrike::native::hosted::{Counters, PeerRow};
use kestrike::net::ownership::{ActivatedEpoch, Shard, ShardGeneration, Tenure};
use kestrike::net::{
    ActiveSession, AdmissionRefusals, FetchReport, OutcomeCounts, SessionObserved, SessionState,
};

use super::adapter::Snapshot;
use super::client::Port;
use super::hosted::{mapped, shown, thread_cpu_us};

/// The handle's counters stand under their field paths, an array's places numbered from zero,
/// and a member the handle holds as absent gives no name: before a turn has finished the
/// snapshot names the table's three counts, the driver's counts of strangers, of datagrams
/// received and of frames refused as too late, and the count of decided rekeys alone, and never
/// a zero in an engine's count's place, and it holds no count of the port and no instant of a
/// read. The port's six counts and the instant of their read
/// stand as the handle gives them, a zero that a read gave among them, and under no name. The
/// last failure's error number, the link's state and the key epoch have no name, and the count
/// of the polling thread's turns stands as the snapshot's turns and under no name. Each count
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
        link: Link::Lost,
        poll_turns: 54,
        poll_longest_us: Some(55),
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
        (read.port, read.port_read_us, read.turns, read.longest_us),
        (port, Some(45), Some(54), Some(Some(55)))
    );
    // Three counts of the table, the three of the driver's receive, seven and one of the fetch report
    // with its eight outcomes, eight places of one array and 24 of the other, four refusals,
    // the three further counts of the runtime's life, and the count of decided rekeys.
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

/// The most pauses of a millisecond a wait of the case below takes: half a minute.
const PAUSES: u32 = 30_000;

/// A thread of the name `name` that runs until `stop` reads true: one that `works` spins,
/// and another waits parked and wakes twenty times a second to read `stop`.
fn named(name: &str, works: bool, stop: &Arc<AtomicBool>) -> thread::JoinHandle<()> {
    let stop = Arc::clone(stop);
    let body = move || {
        while !stop.load(Ordering::Relaxed) {
            match works {
                true => std::hint::spin_loop(),
                false => thread::park_timeout(Duration::from_millis(50)),
            }
        }
    };
    #[expect(
        clippy::disallowed_methods,
        reason = "the case reads the CPU clocks of threads of its own making, which no simulated code runs"
    )]
    let spawned = thread::Builder::new().name(name.to_owned()).spawn(body);
    spawned.expect("the thread starts")
}

/// The first answer of `read` that `taken` accepts, with a pause of a millisecond between two
/// reads; the case fails where none comes within [`PAUSES`].
fn awaited<T>(what: &str, read: impl Fn() -> T, taken: impl Fn(&T) -> bool) -> T {
    for _ in 0..PAUSES {
        let answer = read();
        if taken(&answer) {
            return answer;
        }
        thread::park_timeout(Duration::from_millis(1));
    }
    panic!("{what} within half a minute");
}

/// THE CPU TIME IS THE NAMED THREAD'S OWN: of two threads the case names, one works and one
/// stands parked, while the case's own thread pauses between its reads. The reading of the
/// working thread's name rises by 20 milliseconds, and over the same time the reading of the
/// parked thread's name rises by under 10. A reading of the calling thread's clock, of the
/// process's clock or of the wall would rise alike under both names, so the parked thread's
/// name would read the worker's 20 milliseconds or more.
///
/// A name that no thread of the process carries gives no reading, and so does a name that
/// two threads carry: a thread carries its maker's name until it takes its own, and the
/// reading is of one thread or of none.
#[test]
fn the_cpu_time_read_is_of_the_named_thread_s_own_clock() {
    const WORKS: &str = "poll-time-works";
    const PARKS: &str = "poll-time-parks";
    let stop = Arc::new(AtomicBool::new(false));
    let mut threads = vec![named(WORKS, true, &stop), named(PARKS, false, &stop)];
    // A thread takes its name as it starts, so a first read can come ahead of the name.
    let named_us = |name| {
        awaited(
            "the thread's name reads",
            || thread_cpu_us(name),
            Option::is_some,
        )
    };
    let (worked_us, parked_us) = (named_us(WORKS), named_us(PARKS));
    let (worked_us, parked_us) = (worked_us.expect("read"), parked_us.expect("read"));
    let risen = |name, from_us: u64| thread_cpu_us(name).map(|now_us| now_us - from_us);
    let worked = awaited(
        "the working thread's clock rises by 20 milliseconds",
        || risen(WORKS, worked_us),
        |rise| rise.is_some_and(|rise| rise >= 20_000),
    );
    let parked = risen(PARKS, parked_us).expect("the parked thread's clock reads");
    assert!(parked < 10_000, "{parked} beside {worked:?}");

    assert_eq!(thread_cpu_us("poll-time-none"), None);
    threads.push(named(PARKS, false, &stop));
    let twice = awaited(
        "a second thread takes the name",
        || thread_cpu_us(PARKS),
        Option::is_none,
    );
    assert_eq!(twice, None);
    stop.store(true, Ordering::Relaxed);
    for thread in threads {
        thread.thread().unpark();
        thread.join().expect("the thread ends");
    }
}
