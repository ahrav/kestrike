use super::{exhaust, exhausted};

#[test]
fn a_recorded_refusal_is_read_once_on_the_thread_that_recorded_it() {
    assert!(!exhausted());
    exhaust();
    let elsewhere = std::thread::spawn(exhausted)
        .join()
        .expect("the thread ends");
    assert!(!elsewhere);
    assert!(exhausted());
    assert!(!exhausted());
}
