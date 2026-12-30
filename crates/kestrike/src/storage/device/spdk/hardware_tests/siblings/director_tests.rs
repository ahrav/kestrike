use super::acts::{Kind, SPAN_US};
use super::director::{AGAIN_US, Act, CUTS, Director, Do, Lever, Shown, Step, boot};

fn serving(tenure: u64, since_us: u64) -> Shown {
    Shown {
        tenure,
        serving_since_us: Some(since_us),
    }
}

fn down(tenure: u64) -> Shown {
    Shown {
        tenure,
        serving_since_us: None,
    }
}

fn acts(steps: &[Step]) -> Vec<Act> {
    let act = |step: &Step| match step {
        Step::Act(act) => Some(*act),
        _ => None,
    };
    steps.iter().filter_map(act).collect()
}

#[test]
fn a_boot_holds_ten_acts_of_each_kind_over_both_owners_a_new_process_behind_the_ends_it_carries_and_the_kill_last()
 {
    let steps = boot(2, 5).unwrap();
    assert_eq!(steps.len(), 32, "thirty acts, one new process and the kill");
    assert_eq!(
        steps[16],
        Step::Anew,
        "ahead of the sixth end, which is act 17"
    );
    assert_eq!(steps[31], Step::Kill);
    let acts = acts(&steps);
    for kind in Kind::ALL {
        let owners = |owner: usize| {
            let of = |act: &&Act| act.kind == kind && act.owner == owner;
            acts.iter().filter(of).count()
        };
        assert_eq!((owners(0), owners(1)), (5, 5), "{kind:?}");
    }
    let cuts: Vec<Option<u64>> = acts.iter().map(|act| act.cut).collect();
    let ends: Vec<u64> = cuts.iter().flatten().copied().collect();
    assert_eq!(ends, CUTS);
    let cut_at_an_end = |act: &Act| act.cut.is_some() == (act.kind == Kind::End);
    assert!(acts.iter().all(cut_at_an_end));
    let anew = |steps: &[Step]| steps.iter().filter(|step| **step == Step::Anew).count();
    assert_eq!(anew(&boot(2, 10).unwrap()), 0);
    assert_eq!(
        anew(&boot(2, 3).unwrap()),
        3,
        "ahead of the fourth, seventh and tenth end"
    );
    assert_eq!(anew(&boot(2, 1).unwrap()), 9);
    assert_eq!(
        boot(1, 5).unwrap_err(),
        "the exercise takes two owners or more"
    );
    assert_eq!(
        boot(2, 0).unwrap_err(),
        "the huge pages carry no end of a thread"
    );
}

const SECOND: u64 = 1_000_000;

#[test]
fn the_director_acts_behind_ten_seconds_of_every_owner_and_ends_an_act_once_its_range_serves_again()
{
    let mut director = Director::resumed(boot(2, 5).unwrap(), 0).unwrap();
    let both = [serving(1, SECOND), serving(1, 3 * SECOND)];
    assert_eq!(director.step(13 * SECOND - 1, &both), None);
    assert_eq!(director.step(SECOND + SPAN_US, &[both[0], down(1)]), None);
    let stop = Act {
        kind: Kind::Stop,
        owner: 0,
        cut: None,
    };
    assert_eq!(director.step(13 * SECOND, &both), Some(Do::Act(stop)));
    let stopped = [down(1), both[1]];
    assert_eq!(director.step(14 * SECOND, &stopped), None);
    let again = [serving(2, 15 * SECOND), both[1]];
    assert_eq!(
        director.step(23 * SECOND - 1, &again),
        None,
        "the span behind the act"
    );
    let line = Do::Line {
        act: stop,
        at_us: 13 * SECOND,
        tenure: 1,
        again: true,
    };
    assert_eq!(director.step(23 * SECOND, &again), Some(line));
    assert_eq!(
        director.step(25 * SECOND - 1, &again),
        None,
        "the next tenure's ten seconds"
    );
    let end = Act {
        kind: Kind::End,
        owner: 1,
        cut: Some(1),
    };
    assert_eq!(director.step(25 * SECOND, &again), Some(Do::Act(end)));
    let ended = [again[0], down(1)];
    let late = 25 * SECOND + AGAIN_US;
    assert_eq!(director.step(late - 1, &ended), None);
    let unserved = Do::Line {
        act: end,
        at_us: 25 * SECOND,
        tenure: 1,
        again: false,
    };
    assert_eq!(director.step(late, &ended), Some(unserved));
    assert!(
        director.over(),
        "a range that did not serve again ends the run"
    );
    assert_eq!(director.step(late + SPAN_US, &again), None);
}

#[test]
fn a_process_that_starts_anew_goes_on_behind_the_acts_its_boot_recorded() {
    let steady = [serving(1, 0), serving(1, 0)];
    let first = |acts: usize| {
        let mut director = Director::resumed(boot(2, 5).unwrap(), acts).unwrap();
        director.step(SPAN_US, &steady)
    };
    let stop = Act {
        kind: Kind::Stop,
        owner: 0,
        cut: None,
    };
    assert_eq!(first(0), Some(Do::Act(stop)));
    let sixth = Act {
        kind: Kind::End,
        owner: 0,
        cut: Some(CUTS[5]),
    };
    assert_eq!(
        first(16),
        Some(Do::Act(sixth)),
        "the new process plays no second planned end"
    );
    assert_eq!(first(15), Some(Do::Act(Act { owner: 1, ..stop })));
    assert_eq!(first(30), Some(Do::Kill));
    let past = Director::resumed(boot(2, 5).unwrap(), 31).err();
    assert_eq!(
        past.as_deref(),
        Some("the boot's record holds 31 acts, past its order")
    );
    let mut director = Director::resumed(boot(2, 5).unwrap(), 15).unwrap();
    let act = director.step(SPAN_US, &steady);
    assert!(matches!(act, Some(Do::Act(_))));
    let again = [serving(1, 0), serving(2, SPAN_US + SECOND)];
    let line = director.step(2 * SPAN_US, &again);
    assert!(
        matches!(line, Some(Do::Line { again: true, .. })),
        "{line:?}"
    );
    assert_eq!(director.step(3 * SPAN_US, &again), Some(Do::Anew));
    assert!(director.over());
}

#[test]
fn a_lever_carries_each_act_to_its_owner_and_shows_how_far_the_owner_s_tenures_came() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (lever, word) = (Lever::default(), AtomicBool::new(false));
    assert_eq!(lever.shown(), Shown::default());
    assert_eq!(lever.began(), 1);
    assert_eq!(lever.shown(), down(1));
    lever.serves(7 * SECOND);
    lever.serves(9 * SECOND);
    assert_eq!(
        lever.shown(),
        serving(1, 7 * SECOND),
        "the tenure's first hit"
    );
    let act = |kind: Kind, cut: Option<u64>| Act {
        kind,
        owner: 0,
        cut,
    };
    lever.act(act(Kind::Stop, None), &word);
    assert!(
        word.load(Ordering::Acquire),
        "a stop is the owner's stop word"
    );
    assert_eq!((lever.lost(), lever.cut()), (false, None));
    word.store(false, Ordering::Release);
    lever.act(act(Kind::End, Some(13)), &word);
    assert_eq!(
        (lever.cut(), lever.cut()),
        (Some(13), None),
        "the owner takes a cut once"
    );
    lever.act(act(Kind::Loss, None), &word);
    assert!(lever.lost() && !word.load(Ordering::Acquire));
    lever.halted();
    assert_eq!(lever.shown(), down(1));
    assert!(lever.lost(), "the loss stands until the incarnation ended");
    lever.act(act(Kind::End, Some(2)), &word);
    lever.ended();
    assert_eq!((lever.lost(), lever.cut()), (false, None));
    assert_eq!(lever.began(), 2);
    lever.serves(0);
    assert_eq!(
        lever.shown(),
        serving(2, 1),
        "an instant of zero still reads as serving"
    );
}
