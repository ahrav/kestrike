use super::*;

#[test]
fn the_own_device_behind_a_redrawn_pending_label_that_reached_no_root_rises_again() {
    let (both, own) = formatted();
    let pending = label(LabelState::Pending, own);
    let misread = cut_with(&both, Some(media(MEDIA)));
    let refused = [None, Some(Outcome::NotCommitted(Refusal::Condition))];
    let redrawn = bring_up_after(&misread, (pending, 1), &refused);
    let drawn = redrawn.label.expect("premise: the attempt left a label");
    assert_eq!(drawn.state, LabelState::Pending, "premise: {redrawn:?}");
    assert_ne!(drawn.id, own, "premise: the attempt drew a new ID");
    let ids = crate::storage::volume_fixture::root_formats(&both, 4096);
    assert_eq!(ids, [Some(own), Some(own)], "premise: the own roots stand");
    let run = bring_up_after(&cut_with(&both, None), (Some(drawn), 2), &[]);
    assert_eq!(run.rising, Rising::Live, "{run:?}");
    assert_eq!(
        enrolled(&run),
        own,
        "the own device commits under its own ID"
    );
}
