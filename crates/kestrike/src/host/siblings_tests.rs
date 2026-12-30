use super::*;

fn told(siblings: &Siblings, out: bool) {
    let asked = siblings.asked().expect("range 1 owes an answer");
    siblings.say(asked, out);
}

#[test]
fn an_exit_goes_on_behind_the_answer_to_its_own_number_alone() {
    let siblings = Siblings::default();
    assert_eq!(siblings.heard(), Follower::Draining, "nobody asked");
    assert_eq!(siblings.asked(), None);
    for ask in [Ask::Moves, Ask::Restarts, Ask::Moves] {
        siblings.ask(ask);
        let late = siblings.asked().unwrap();
        assert_eq!((late.ask, siblings.heard()), (ask, Follower::Draining));
        siblings.take_back();
        assert_eq!(siblings.asked(), None);
        siblings.say(late, true);
        siblings.ask(ask);
        assert_eq!(
            siblings.heard(),
            Follower::Draining,
            "the answer named the exit before"
        );
        told(&siblings, true);
        assert_eq!(siblings.heard(), Follower::Out);
        siblings.take_back();
        assert_eq!(siblings.heard(), Follower::Draining, "nothing asks");
    }
}

#[test]
fn a_failed_drain_fails_the_exit_and_owes_no_second_answer_to_it() {
    let siblings = Siblings::default();
    siblings.ask(Ask::Restarts);
    told(&siblings, false);
    assert_eq!(siblings.heard(), Follower::Failed);
    assert_eq!(siblings.asked(), None);
    siblings.take_back();
    siblings.ask(Ask::Restarts);
    assert_eq!(siblings.heard(), Follower::Draining);
}

/// OUT-STAYS-OUT: the hold begins with range 1's own answer and ends with the ask, and no failed drain is held.
#[test]
fn range_1_is_held_out_while_the_exit_it_stood_down_for_asks() {
    let siblings = Siblings::default();
    let held = || [0, 1, 2].map(|range| siblings.holds(range));
    assert_eq!(held(), [false; 3]);
    siblings.ask(Ask::Moves);
    assert_eq!(held(), [false; 3], "an ask by itself holds nobody");
    told(&siblings, true);
    assert_eq!(held(), [false, true, false]);
    siblings.take_back();
    assert_eq!(held(), [false; 3]);
    siblings.ask(Ask::Moves);
    assert_eq!(held(), [false; 3], "range 1 was out for the exit before");
    told(&siblings, false);
    assert_eq!(held(), [false; 3], "a failed drain is held nowhere");
}

/// LEAVES-STANDS, and an ask to leave that meets an exit under way: a range 1 that is out stays out for it, and one
/// whose drain failed owes a new answer.
#[test]
fn an_ask_to_leave_keeps_a_range_that_is_out_and_is_never_taken_back() {
    for out in [true, false] {
        let siblings = Siblings::default();
        siblings.ask(Ask::Moves);
        told(&siblings, out);
        siblings.ask(Ask::Leaves);
        let owed = siblings.asked().map(|asked| asked.ask);
        assert_eq!(owed, (!out).then_some(Ask::Leaves));
        siblings.take_back();
        if !out {
            told(&siblings, true);
        }
        assert_eq!((siblings.asked(), siblings.heard()), (None, Follower::Out));
        siblings.take_back();
        assert!(siblings.holds(1));
    }
}
