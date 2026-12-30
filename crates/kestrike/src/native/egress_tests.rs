//! The right to read a port's egress count, over the burst logic on a mock port whose read a case scripts: where the read runs, and what a stop of the port does with one that is asked, under way or answered.
//!
//! The mock port logs each stop as it begins, and the scripted read its begin and its end, so a case reads their order from one log.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::task::Poll;
use std::time::Duration;

use super::burst::{Burst, Link, Port};
use super::burst_tests::{Containment, RECOVERY_DEADLINE, StallClock, watch_on};
use super::egress::EgressReader;
use super::mock::{self, MockPort};
use super::recovery::{RecoveryStage, RecoveryWatch};
use crate::net::Datagrams;

const READ_BEGINS: &str = "the read begins";
const READ_ENDS: &str = "the read ends";
const STOP_BEGINS: &str = "the port's stop begins";

type Log = Arc<Mutex<Vec<&'static str>>>;

/// How the burst's user ends the port's run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// A reset cause at the next service, which a recovery stops and restarts the port for.
    Recovery,
    /// The port taken out of the burst and stopped.
    IntoPort,
    /// The burst dropped with its port inside.
    Drop,
}

const ENDS: [End; 3] = [End::Recovery, End::IntoPort, End::Drop];

/// A burst over a mock port that logs its stops and whose read runs `read`.
fn burst(
    log: &Log,
    watch: RecoveryWatch,
    read: impl Fn() -> Option<u64> + Send + Sync + 'static,
) -> Burst<'static, MockPort> {
    let stops = Arc::clone(log);
    let port = MockPort {
        stall: Some((
            RecoveryStage::Stop,
            Box::new(move || {
                stops.lock().unwrap().push(STOP_BEGINS);
                false
            }),
        )),
        egress: Some(Arc::new(read)),
        ..MockPort::open()
    };
    mock::burst(port, watch)
}

/// Ends the port's run as `end` says, and returns the burst where it still stands.
fn ended(
    mut burst: Burst<'static, MockPort>,
    end: End,
    log: &Log,
) -> Option<Burst<'static, MockPort>> {
    match end {
        End::Recovery => {
            burst.port_mut().reset = true;
            burst.reclaim();
            return Some(burst);
        }
        End::IntoPort => {
            let mut port = burst.into_port();
            port.stop().expect("the mock's stop is proven");
        }
        End::Drop => {
            drop(burst);
            // The mock port's drop stops nothing; a native port's does, where this line stands.
            log.lock().unwrap().push(STOP_BEGINS);
        }
    }
    None
}

/// Runs `reader` on a thread of its own, one answer for each mark on the returned channel, until its sender drops.
fn answering(reader: EgressReader) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (marks, marked) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        while marked.recv().is_ok() {
            reader.answer();
        }
    });
    (marks, thread)
}

/// A read is inside the device's driver while the port's run ends: the stop begins behind the read's end, on each road by which a port is stopped, a failed read's as well as an answered one's. A burst that stops its port at once logs the stop ahead of the read's end, since the read takes 30 ms from the moment the case learns that it began.
#[test]
fn a_stop_begins_behind_the_end_of_a_read_under_way() {
    for (end, count) in ENDS
        .into_iter()
        .flat_map(|end| [(end, Some(5)), (end, None)])
    {
        let log = Log::default();
        let (began, begins) = mpsc::sync_channel(1);
        let within = Arc::clone(&log);
        let mut burst = burst(&log, mock::watch(), move || {
            within.lock().unwrap().push(READ_BEGINS);
            began.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            within.lock().unwrap().push(READ_ENDS);
            count
        });
        let reader = burst.read_apart(|| true).expect("the port reads a count");
        let (marks, thread) = answering(reader);
        assert_eq!(burst.egress_exceeded(), Poll::Pending, "{end:?}: the ask");
        marks.send(()).unwrap();
        begins.recv().unwrap();
        let left = ended(burst, end, &log);
        drop(marks);
        thread.join().unwrap();
        assert_eq!(
            *log.lock().unwrap(),
            [READ_BEGINS, READ_ENDS, STOP_BEGINS],
            "{end:?} beside a read that gives {count:?}"
        );
        assert_eq!(
            left.map(|burst| burst.link()),
            (end == End::Recovery).then_some(Link::Up)
        );
    }
}

/// An ask that the reader has not begun when the port's run ends is withdrawn: the end waits for no reader, and a reader that comes behind it reads nothing. A burst that left the ask standing would have the reader read a port that is stopped or given back.
#[test]
fn a_read_asked_ahead_of_a_stop_and_not_begun_never_begins() {
    for end in ENDS {
        let log = Log::default();
        let within = Arc::clone(&log);
        let mut burst = burst(&log, mock::watch(), move || {
            within.lock().unwrap().push(READ_BEGINS);
            Some(5)
        });
        let reader = burst.read_apart(|| true).expect("the port reads a count");
        assert_eq!(burst.egress_exceeded(), Poll::Pending, "{end:?}: the ask");
        let left = ended(burst, end, &log);
        reader.answer();
        assert_eq!(*log.lock().unwrap(), [STOP_BEGINS], "{end:?}");
        drop(left);
    }
}

/// A count read ahead of a recovery and not yet taken is not given behind it: the first call behind the recovery asks anew, and its answer is the restarted port's count.
#[test]
fn a_count_read_ahead_of_a_recovery_is_not_given_behind_it() {
    let (log, count) = (Log::default(), Arc::new(AtomicU64::new(5)));
    let reads = Arc::clone(&count);
    let mut burst = burst(&log, mock::watch(), move || {
        Some(reads.load(Ordering::SeqCst))
    });
    let reader = burst.read_apart(|| true).expect("the port reads a count");
    assert_eq!(burst.egress_exceeded(), Poll::Pending);
    reader.answer();
    let mut burst = ended(burst, End::Recovery, &log).expect("the recovery keeps the burst");
    count.store(9, Ordering::SeqCst);
    assert_eq!(
        burst.egress_exceeded(),
        Poll::Pending,
        "the count of 5 is dropped"
    );
    reader.answer();
    assert_eq!(burst.egress_exceeded(), Poll::Ready(Some(9)));
}

/// A read that outlives the watch's deadline: the watchdog asks to contain while the thread waits for the read, both in a recovery and where the port is taken out of the burst. The recovery then leaves the link lost with its port never stopped, where every buffer stays held; the port taken out is handed over behind the read's end.
#[test]
fn a_read_that_outlives_the_watch_s_deadline_has_the_host_contained() {
    for end in [End::Recovery, End::IntoPort] {
        let (clock, containment) = (StallClock::default(), Arc::new(Containment::default()));
        let log = Log::default();
        let (began, begins) = mpsc::sync_channel(1);
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let within = Arc::clone(&log);
        let mut burst = burst(&log, watch_on(&clock, &containment), move || {
            began.send(()).unwrap();
            let _ = released.lock().unwrap().recv();
            within.lock().unwrap().push(READ_ENDS);
            None
        });
        let reader = burst.read_apart(|| true).expect("the port reads a count");
        let (marks, thread) = answering(reader);
        assert_eq!(burst.egress_exceeded(), Poll::Pending);
        marks.send(()).unwrap();
        begins.recv().unwrap();
        let watched = Arc::clone(&containment);
        let stalled = std::thread::spawn(move || {
            clock.timing(RECOVERY_DEADLINE);
            clock.expire(RECOVERY_DEADLINE);
            watched.wait_requested();
            release.send(()).unwrap();
        });
        let left = ended(burst, end, &log);
        stalled.join().unwrap();
        drop(marks);
        thread.join().unwrap();
        assert_eq!(containment.count(), 1, "{end:?}");
        let seen = left.map(|mut burst| (burst.link(), burst.egress_exceeded()));
        let (stops, lost): (&[_], _) = match end {
            End::Recovery => (&[READ_ENDS], Some((Link::Lost, Poll::Ready(None)))),
            _ => (&[READ_ENDS, STOP_BEGINS], None),
        };
        assert_eq!(*log.lock().unwrap(), stops, "{end:?}");
        assert_eq!(seen, lost, "a lost link asks for no read");
    }
}

/// A mark that found no room is made again by the next look, and by no later one once it stood: an ask whose one mark was lost would stand unread for good.
#[test]
fn a_mark_that_found_no_room_is_made_again() {
    let log = Log::default();
    let mut burst = burst(&log, mock::watch(), || Some(5));
    let (marks, marked) = mpsc::sync_channel(1);
    marks.send(()).unwrap();
    let reader = burst
        .read_apart(move || marks.try_send(()).is_ok())
        .expect("the port reads a count");
    assert_eq!(
        burst.egress_exceeded(),
        Poll::Pending,
        "the mark found the channel full"
    );
    marked.recv().unwrap();
    assert_eq!(burst.egress_exceeded(), Poll::Pending);
    assert_eq!(marked.try_recv(), Ok(()), "the second look left the mark");
    assert_eq!(burst.egress_exceeded(), Poll::Pending);
    assert!(marked.try_recv().is_err(), "a mark that stood is made once");
    reader.answer();
    assert_eq!(burst.egress_exceeded(), Poll::Ready(Some(5)));
}

/// A burst whose port's read was lent to no thread gives no count and never makes the read itself, and a port that reads no count lends none.
#[test]
fn a_burst_that_lent_its_read_to_no_thread_gives_no_count() {
    let log = Log::default();
    let within = Arc::clone(&log);
    let mut unlent = burst(&log, mock::watch(), move || {
        within.lock().unwrap().push(READ_BEGINS);
        Some(5)
    });
    assert_eq!(unlent.egress_exceeded(), Poll::Ready(None));
    assert_eq!(
        *log.lock().unwrap(),
        [""; 0],
        "the polling thread makes no read"
    );
    unlent.port_mut().egress = None;
    assert!(unlent.read_apart(|| true).is_none());
}

/// A read that unwinds gives no count, and the right to read comes back with it: the next ask is answered.
#[test]
fn a_read_that_unwinds_gives_no_count_and_the_next_one_is_made() {
    let (log, reads) = (Log::default(), AtomicU64::new(0));
    let mut burst = burst(&log, mock::watch(), move || {
        let read = reads.fetch_add(1, Ordering::SeqCst);
        assert!(read > 0, "the first read unwinds");
        Some(read)
    });
    let reader = burst.read_apart(|| true).expect("the port reads a count");
    let answers = [(); 2].map(|()| {
        assert_eq!(burst.egress_exceeded(), Poll::Pending);
        reader.answer();
        burst.egress_exceeded()
    });
    assert_eq!(answers, [Poll::Ready(None), Poll::Ready(Some(1))]);
}
