use super::{Act, Gate, Heard, WORDS};

fn word(word: &str) -> Heard {
    Heard::Word(word.to_owned())
}

#[test]
fn no_owner_gets_load_ahead_of_its_instant_and_each_gets_it_there() {
    let mut gate = Gate::new(3, &WORDS[..3], 60_000_000);
    for owner in 0..3 {
        assert_eq!(gate.act(1_000), Act::Wait(None), "{owner}");
        gate.heard(owner, word("load"));
    }
    assert_eq!(gate.act(1_000), Act::Wait(Some(59_999_000)));
    assert_eq!(gate.act(59_999_999), Act::Wait(Some(1)));
    assert_eq!(gate.act(60_000_000), Act::Release("load"));
    assert_eq!(gate.act(60_000_001), Act::Wait(None));
}

#[test]
fn a_phase_opens_behind_the_last_owner_s_word_and_the_gate_is_done_behind_the_last_end() {
    let mut gate = Gate::new(2, &WORDS[..3], 0);
    for phase in &WORDS[..3] {
        gate.heard(1, word(phase));
        assert_eq!(gate.act(5), Act::Wait(None), "{phase}");
        gate.heard(0, word(phase));
        assert_eq!(gate.act(5), Act::Release(phase));
    }
    gate.heard(0, Heard::End);
    assert_eq!(gate.act(6), Act::Wait(None));
    gate.heard(1, Heard::End);
    assert_eq!(gate.act(7), Act::Done);
}

#[test]
fn an_early_end_or_another_word_closes_the_gate_once_and_releases_no_later_phase() {
    let ended = |gate: &mut Gate| gate.heard(1, Heard::End);
    let other = |gate: &mut Gate| gate.heard(1, word("refill"));
    let twice = |gate: &mut Gate| gate.heard(0, word("saturation"));
    type Fault = fn(&mut Gate);
    let faults: [(Fault, &str); 3] = [
        (ended, "owner 1 ended its gate behind 1 words"),
        (other, "owner 1 wrote \"refill\" where steady was due"),
        (twice, "owner 0 wrote \"saturation\" where no word was due"),
    ];
    for (fault, why) in faults {
        let mut gate = Gate::new(2, &WORDS[..3], 0);
        (0..2).for_each(|owner| gate.heard(owner, word("load")));
        assert_eq!(gate.act(1), Act::Release("load"));
        gate.heard(0, word("steady"));
        fault(&mut gate);
        assert_eq!(gate.act(2), Act::Close(why.to_owned()));
        gate.heard(1, word("steady"));
        assert_eq!(gate.act(3), Act::Wait(None), "{why}");
        (0..2).for_each(|owner| gate.heard(owner, Heard::End));
        assert_eq!(gate.act(4), Act::Done, "{why}");
    }
}
