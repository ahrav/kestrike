use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use std::time::Duration;

use super::*;

const PATIENT: Duration = Duration::from_secs(30);

fn read(watch: &Watch) -> Result<(), String> {
    watch.open().map_err(|error| error.to_string())
}

impl Watch {
    pub(in super::super) fn cutoff(&self) -> Instant {
        self.cutoff
    }
}

#[test]
fn a_wait_to_an_instant_ends_at_that_instant_however_late_it_begins() {
    // Each reading of the step records whether the instant had arrived at it.
    let readings = RefCell::new(Vec::new());
    let cutoff = Instant::now() + Duration::from_millis(300);
    let waited = until(cutoff, &|| false, || {
        readings.borrow_mut().push(Instant::now() >= cutoff);
        Ok(None::<u8>)
    });
    assert_eq!(waited.expect("the step gives no error"), None);
    assert!(
        Instant::now() >= cutoff,
        "the wait ended ahead of its instant"
    );
    let readings = readings.into_inner();
    let behind = readings.iter().filter(|arrived| **arrived).count();
    assert!(
        !readings.is_empty() && behind <= 1,
        "the wait reads its step, and once at most from its instant on: {readings:?}"
    );

    let calls = Cell::new(0_u32);
    let patient = Instant::now() + PATIENT;
    let fifth = until(patient, &|| false, || {
        calls.set(calls.get() + 1);
        Ok(Some(calls.get()).filter(|call| *call == 5))
    });
    assert_eq!(
        fifth.expect("the step gives no error"),
        Some(5),
        "the wait reads its step again until the step gives a value"
    );

    let past = Instant::now();
    calls.set(0);
    let late = until(past, &|| false, || {
        calls.set(calls.get() + 1);
        Ok(None::<u8>)
    });
    assert_eq!(late.expect("the step gives no error"), None);
    assert_eq!(
        calls.get(),
        1,
        "a wait that begins at its instant reads its step once"
    );
    let value = until(past, &|| true, || Ok(Some(7_u8)));
    assert_eq!(
        value.expect("the step gives no error"),
        Some(7),
        "a value comes ahead of a passed instant and a stop"
    );
    let refused = || Err::<Option<u8>, _>(io::Error::from_raw_os_error(libc::EINVAL));
    let failed = until(past, &|| true, refused).expect_err("the step's error comes first");
    assert_eq!(failed.raw_os_error(), Some(libc::EINVAL));

    let (begun, far) = (Instant::now(), Instant::now() + Duration::from_secs(600));
    let stopped = until(far, &|| true, || Ok(None::<u8>));
    assert_eq!(stopped.expect("the step gives no error"), None);
    assert!(begun.elapsed() < PATIENT, "a stop ends the wait");
}

#[test]
fn a_call_that_does_not_return_by_its_cutoff_is_left_on_its_thread() {
    let begun = Instant::now();
    let cutoff = begun + Duration::from_millis(200);
    let slow = within(cutoff, &|| false, None, |_| {
        std::thread::sleep(Duration::from_secs(5));
    });
    assert!(matches!(slow, Err(Unfinished::Late)), "{slow:?}");
    let took = begun.elapsed();
    assert!(
        took >= Duration::from_millis(200) && took < Duration::from_secs(4),
        "{took:?}"
    );
    let far = Instant::now() + Duration::from_secs(600);
    let stopped = within(far, &|| true, None, |_| {
        std::thread::sleep(Duration::from_secs(5));
    });
    assert!(matches!(stopped, Err(Unfinished::Stopped)), "{stopped:?}");
    let quick = within(far, &|| false, None, |_| 7_u8);
    assert!(matches!(quick, Ok(7)), "{quick:?}");
    let late = unfinished("its publication", Unfinished::Late);
    assert_eq!(
        late,
        "its publication did not return by the bound the command holds it to, and the command \
         left the call running"
    );
}

#[test]
fn a_call_left_at_its_cutoff_or_at_a_stop_reads_its_watch_as_refusing() {
    let left = "the command left the call at its bound, ahead of the call's next step";
    // The worker reads its watch once the case has sent its word, behind the return of `within`.
    let (told, heard) = mpsc::channel();
    let (word, returned) = mpsc::channel::<()>();
    let cutoff = Instant::now() + Duration::from_millis(100);
    let slow = within(cutoff, &|| false, None, move |watch| {
        let late = returned.recv_timeout(PATIENT).map(|()| read(watch));
        let _ = told.send(late);
    });
    assert!(matches!(slow, Err(Unfinished::Late)), "{slow:?}");
    word.send(()).expect("the worker waits for the word");
    let late = heard.recv_timeout(PATIENT).expect("the worker answers");
    assert_eq!(late, Ok(Err(left.to_owned())));

    // The stop holds once the worker has read its watch, so that reading stands ahead of the
    // command's leaving. The worker's second reading stands behind the return of `within`.
    let (told, heard) = mpsc::channel();
    let (word, returned) = mpsc::channel::<()>();
    let read_once = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&read_once);
    let far = Instant::now() + Duration::from_secs(600);
    let stop = || read_once.load(Ordering::Acquire);
    let stopped = within(far, &stop, None, move |watch| {
        let early = read(watch);
        seen.store(true, Ordering::Release);
        let late = returned.recv_timeout(PATIENT).map(|()| read(watch));
        let _ = told.send((early, late));
    });
    assert!(matches!(stopped, Err(Unfinished::Stopped)), "{stopped:?}");
    word.send(()).expect("the worker waits for the word");
    let (early, late) = heard.recv_timeout(PATIENT).expect("the worker answers");
    assert_eq!(early, Ok(()), "the watch is open while the command waits");
    assert_eq!(late, Ok(Err(left.to_owned())), "the cutoff is 600 s ahead");

    // From its cutoff on a watch refuses ahead of the command's mark.
    let unmarked = |cutoff: Instant| Watch {
        cutoff,
        heard: None,
        left: Arc::new(AtomicBool::new(false)),
    };
    assert_eq!(read(&unmarked(Instant::now())), Err(left.to_owned()));
    assert_eq!(read(&unmarked(far)), Ok(()));
}

#[test]
fn a_signal_the_worker_hears_refuses_its_next_step_while_the_waiter_stays() {
    static HEARD: Interrupt = Interrupt::new();
    let far = Instant::now() + Duration::from_secs(600);
    let answered = within(far, &|| false, Some(&HEARD), |watch| {
        let before = watch.open().map_err(|error| error.to_string());
        HEARD.record(libc::SIGTERM);
        (before, watch.open().map_err(|error| error.to_string()))
    });
    let (before, behind) = answered.expect("the waiter takes the worker's answer");
    assert_eq!(before, Ok(()));
    assert_eq!(
        behind,
        Err("signal 15 arrived ahead of the call's next step".to_owned())
    );
    let deaf = within(far, &|| false, None, |watch| watch.open().is_ok());
    assert!(
        matches!(deaf, Ok(true)),
        "a worker that hears no record: {deaf:?}"
    );
}
