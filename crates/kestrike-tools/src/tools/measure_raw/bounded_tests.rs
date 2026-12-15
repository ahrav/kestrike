use std::sync::mpsc;
use std::time::Duration;

use super::*;

const PATIENT: Duration = Duration::from_secs(30);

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
    let (told, heard) = mpsc::channel();
    let cutoff = Instant::now() + Duration::from_millis(100);
    let slow = within(cutoff, &|| false, None, move |watch| {
        let early = watch.open().map_err(|error| error.to_string());
        std::thread::sleep(Duration::from_millis(400));
        let _ = told.send((early, watch.open().map_err(|error| error.to_string())));
    });
    assert!(matches!(slow, Err(Unfinished::Late)), "{slow:?}");
    let (early, late) = heard.recv_timeout(PATIENT).expect("the worker answers");
    assert_eq!(early, Ok(()), "the watch is open ahead of the cutoff");
    assert_eq!(late, Err(left.to_owned()));

    let (told, heard) = mpsc::channel();
    let far = Instant::now() + Duration::from_secs(600);
    let stopped = within(far, &|| true, None, move |watch| {
        std::thread::sleep(Duration::from_millis(300));
        let _ = told.send(watch.open().map_err(|error| error.to_string()));
    });
    assert!(matches!(stopped, Err(Unfinished::Stopped)), "{stopped:?}");
    let late = heard.recv_timeout(PATIENT).expect("the worker answers");
    assert_eq!(late, Err(left.to_owned()), "the cutoff is 600 s ahead");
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
