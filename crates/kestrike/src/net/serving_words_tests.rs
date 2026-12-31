//! Each ordering test raises SIGTERM on the registering thread: behind a registration, ahead of one, and inside
//! one between its clear and its read.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::serving::{CLEARED, Serving, StopWord};

const ORDERS: &str = "net::serving_words_tests::a_word_reads_set_behind_a_sigterm_at_each_order_with_its_registration";
const TABLE: &str =
    "net::serving_words_tests::a_full_table_refuses_a_word_and_a_dropped_word_frees_its_place";
const DEADLINE: Duration = Duration::from_secs(30);

fn raised() {
    // SAFETY: A live `Serving` guard has installed the handler for SIGTERM when `raised` signals the calling
    // thread.
    assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
}

fn set(word: &StopWord) -> bool {
    word.flag().load(Ordering::SeqCst)
}

#[test]
fn a_word_reads_set_behind_a_sigterm_at_each_order_with_its_registration() {
    crate::exact_child::run(ORDERS, DEADLINE, || {
        let guard = Serving::installed();
        let earlier = StopWord::registered().expect("a free place");
        let unset = !set(&earlier);
        raised();
        let later = StopWord::registered().expect("a free place");
        let (behind, ahead) = (set(&earlier), set(&later));
        drop(guard);
        // The second `Serving` guard clears the request left by the first SIGTERM.
        let guard = Serving::installed();
        let fresh = StopWord::registered().expect("a free place");
        let cleared = !set(&fresh);
        CLEARED.set(Some(raised));
        let inside = StopWord::registered().expect("a free place");
        CLEARED.set(None);
        let within = set(&inside);
        drop(guard);
        assert!(unset, "premise: a word registered ahead of every signal");
        assert!(behind, "the handler ran behind the registration");
        assert!(ahead, "the handler ran ahead of the registration");
        assert!(
            cleared,
            "a registration under a cleared request clears its place"
        );
        assert!(within, "the handler ran between the clear and the read");
    });
}

#[test]
fn a_full_table_refuses_a_word_and_a_dropped_word_frees_its_place() {
    crate::exact_child::run(TABLE, DEADLINE, || {
        let mut held: Vec<StopWord> = (0..64).map_while(|_| StopWord::registered().ok()).collect();
        let refused = StopWord::registered()
            .map(|_| ())
            .map_err(|refused| (refused.kind(), refused.raw_os_error()));
        let count = held.len();
        held.pop()
            .expect("a held word")
            .flag()
            .store(true, Ordering::SeqCst);
        let freed = StopWord::registered();
        assert_eq!(count, 16);
        assert_eq!(refused, Err((std::io::ErrorKind::Other, None)));
        assert_eq!(
            freed.as_ref().map(set).ok(),
            Some(false),
            "the freed place, cleared"
        );
    });
}
