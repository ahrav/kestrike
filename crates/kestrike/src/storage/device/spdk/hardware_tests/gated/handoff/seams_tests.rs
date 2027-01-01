use super::{next_start, requests, turned, withdrew};

/// An owner without a handoff gets no request intake and no next start, a serving turn builds no view of itself, and a
/// serving that closes with no drain stays a failed end.
#[test]
fn an_owner_without_a_handoff_takes_nothing_from_the_places_that_ask_for_one() {
    assert!(requests().is_none());
    assert!(next_start().is_none());
    turned(|| unreachable!("a turn's view is built for a handoff alone"));
    assert!(!withdrew());
}
