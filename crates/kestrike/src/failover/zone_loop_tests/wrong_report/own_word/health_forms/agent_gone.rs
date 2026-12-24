use super::super::agent_restart::{PLANNED, leave};
use super::*;

#[test]
fn a_new_agent_declares_a_parked_row_whose_process_is_gone_and_the_agent_that_took_it_never_does() {
    let case = one(parks(Some(30 * SECOND), false), 60);
    let twin = play(FORMS[0], &case);
    assert_eq!(twin.scripted, [(2, 1)]);
    assert_eq!((twin.fell_at(), twin.moved()), (vec![], vec![]));
    let rows = [
        (20, vec![], vec![]),
        (70, vec![960], vec![(1, 2, 1, 1010)]),
        (100, vec![1110], vec![(1, 2, 1, 1160)]),
        (200, vec![1610], vec![(1, 2, 1, 1660)]),
    ];
    for (at, fell, moved) in rows {
        PLANNED.set(vec![leave(at, 2, 1)]);
        let run = play(FORMS[0], &case);
        println!(
            "== a park publishes for 30 s; its agent restarts at step {at}: fell {:?}, moved {:?}",
            run.fell_at(),
            run.moved()
        );
        assert_eq!((run.fell_at(), run.moved()), (fell, moved), "step {at}");
    }
    let case = one(parks(None, false), 60);
    for at in [20, 200] {
        PLANNED.set(vec![leave(at, 2, 1)]);
        let run = play(FORMS[0], &case);
        assert_eq!((run.fell_at(), run.moved()), (vec![], vec![]), "step {at}");
    }
}
