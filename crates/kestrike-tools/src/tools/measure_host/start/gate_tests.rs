use super::{Act, FILLS, Gate, Heard, WORDS, stepped};
use crate::measure::samples::PHASES;

const CELL: &str =
    include_str!("../../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/phases.rs");
const COMPOSED: &str = include_str!(
    "../../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/run.rs"
);

fn word(word: &str) -> Heard {
    Heard::Word(word.to_owned())
}

fn opened(gate: &mut Gate, owners: usize, phase: &'static str, now_us: u64) {
    for owner in 0..owners {
        assert_eq!(gate.act(now_us), Act::Send(owner, phase));
        assert_eq!(gate.act(now_us), Act::Wait(None), "one word at a time");
        gate.heard(owner, Heard::Took);
    }
}

#[test]
fn the_words_are_the_cell_s_phases_in_their_order() {
    let line = format!("pub(crate) const PHASES: [&str; 5] = {WORDS:?};");
    assert_eq!(CELL.lines().filter(|held| **held == *line).count(), 1);
    assert_eq!(PHASES.map(|phase| phase.word()), WORDS);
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
    opened(&mut gate, 3, "load", 60_000_000);
    assert_eq!(gate.act(60_000_001), Act::Wait(None));
    assert_eq!(gate.opened(), [("load", 60_000_000)]);
}

#[test]
fn a_phase_opens_behind_the_last_owner_s_word_and_the_gate_is_done_behind_the_last_end() {
    for words in [&WORDS[..3], &WORDS[..]] {
        let mut gate = Gate::new(2, words, 0);
        for phase in words {
            gate.heard(1, word(phase));
            assert_eq!(gate.act(5), Act::Wait(None), "{phase}");
            gate.heard(0, word(phase));
            opened(&mut gate, 2, phase, 5);
        }
        gate.heard(0, Heard::End);
        assert_eq!(gate.act(6), Act::Wait(None));
        gate.heard(1, Heard::End);
        assert_eq!(gate.act(7), Act::Done);
        assert_eq!(gate.opened().len(), words.len());
    }
}

#[test]
fn an_end_closes_the_gate_ahead_of_its_owner_s_last_word_and_not_behind_it() {
    for words in [&WORDS[..3], &WORDS[..]] {
        for sent in 0..=words.len() {
            let mut gate = Gate::new(2, words, 0);
            for phase in &words[..sent] {
                (0..2).for_each(|owner| gate.heard(owner, word(phase)));
                opened(&mut gate, 2, phase, 1);
            }
            if let Some(due) = words.get(sent) {
                gate.heard(1, word(due));
            }
            gate.heard(1, Heard::End);
            let closed = matches!(gate.act(2), Act::Close(_));
            assert_eq!(closed, sent < words.len(), "{sent} of {words:?}");
        }
    }
    let mut gate = Gate::new(2, &WORDS[..1], 0);
    (0..2).for_each(|owner| gate.heard(owner, word("load")));
    assert_eq!(gate.act(1), Act::Send(0, "load"));
    gate.heard(0, Heard::End);
    assert_eq!(gate.act(2), Act::Wait(None), "the word's own answer is due");
    gate.heard(0, Heard::Took);
    assert_eq!(gate.act(3), Act::Send(1, "load"));
}

#[test]
fn an_early_end_another_word_or_a_fault_closes_the_gate_once_and_sends_no_word_behind_it() {
    let ended = |gate: &mut Gate| gate.heard(1, Heard::End);
    let other = |gate: &mut Gate| gate.heard(1, word("refill"));
    let twice = |gate: &mut Gate| gate.heard(0, word("saturation"));
    let fault = |gate: &mut Gate| gate.heard(1, Heard::Fault("is cut".to_owned()));
    type Fault = fn(&mut Gate);
    let faults: [(Fault, &str); 4] = [
        (ended, "owner 1 ended its gate behind 1 words"),
        (other, "owner 1 wrote \"refill\" where steady was due"),
        (twice, "owner 0 wrote \"saturation\" where no word was due"),
        (fault, "owner 1 is cut"),
    ];
    for (fault, why) in faults {
        let mut gate = Gate::new(2, &WORDS[..3], 0);
        (0..2).for_each(|owner| gate.heard(owner, word("load")));
        opened(&mut gate, 2, "load", 1);
        gate.heard(0, word("steady"));
        fault(&mut gate);
        gate.close("a later reason".to_owned());
        assert_eq!(gate.act(2), Act::Close(why.to_owned()));
        gate.heard(1, word("steady"));
        assert_eq!(gate.act(3), Act::Wait(None), "{why}");
        (0..2).for_each(|owner| gate.heard(owner, Heard::End));
        assert_eq!(gate.act(4), Act::Done, "{why}");
    }
}

#[test]
fn a_word_that_one_owner_does_not_take_reaches_no_owner_behind_it_and_opens_no_phase() {
    for (at, why) in [
        (0, "owner 0 takes no word load behind 0 others: cut"),
        (1, "owner 1 takes no word load behind 1 others: cut"),
        (2, "owner 2 takes no word load behind 2 others: cut"),
    ] {
        let mut gate = Gate::new(3, &WORDS[..3], 0);
        (0..3).for_each(|owner| gate.heard(owner, word("load")));
        for owner in 0..at {
            assert_eq!(gate.act(1), Act::Send(owner, "load"));
            gate.heard(owner, Heard::Took);
        }
        assert_eq!(gate.act(1), Act::Send(at, "load"));
        gate.heard(at, Heard::Untaken("cut".to_owned()));
        assert_eq!(gate.act(2), Act::Close(why.to_owned()));
        assert_eq!(gate.act(3), Act::Wait(None));
        (0..3).for_each(|owner| gate.heard(owner, Heard::End));
        assert_eq!(gate.act(4), Act::Done);
        assert_eq!(gate.opened(), []);
    }
}

/// The composed measure stops at a word where its run calls `stepped` or `waited` with it.
#[test]
fn the_words_of_a_filled_run_are_the_stops_of_the_composed_measure_in_their_order() {
    let stop = |line: &'static str| {
        let call = ["self.stepped(rig, tenure, \"", "self.waited(\""];
        let word = call.iter().find_map(|call| line.split_once(call))?.1;
        word.split_once('"').map(|(word, _)| word)
    };
    let stops: Vec<&str> = COMPOSED.lines().filter_map(stop).collect();
    assert_eq!(stops, stepped(&WORDS[..3], true));
    assert_eq!(
        stepped(&WORDS[..3], true),
        ["load", "fills-load", "fills-back", "steady", "saturation"]
    );
    assert_eq!(stepped(&WORDS, false), WORDS);
    assert_eq!(FILLS, ["fills-load", "fills-back"]);
}

fn filled(owners: usize) -> Gate {
    Gate::new(owners, &stepped(&WORDS[..3], true), 0)
}

#[test]
fn owners_that_write_fills_back_are_released_at_it_and_owners_that_pass_it_over_are_asked_for_none()
{
    for back in [true, false] {
        let mut gate = filled(2);
        let words = stepped(&WORDS[..3], true);
        let said = words.iter().filter(|word| back || **word != "fills-back");
        for phase in said.clone() {
            (0..2).for_each(|owner| gate.heard(owner, word(phase)));
            opened(&mut gate, 2, phase, 5);
        }
        (0..2).for_each(|owner| gate.heard(owner, Heard::End));
        assert_eq!(gate.act(6), Act::Done, "{back}");
        let opened: Vec<&str> = gate.opened().iter().map(|(word, _)| *word).collect();
        assert_eq!(opened, said.copied().collect::<Vec<_>>(), "{back}");
    }
}

#[test]
fn owners_that_part_at_fills_back_and_a_word_of_fills_that_is_not_due_close_the_gate() {
    type Said = (usize, &'static str);
    let parted: [(&[Said], &str); 4] = [
        (
            &[(0, "fills-back"), (1, "steady")],
            "owner 1 wrote \"steady\" where fills-back was due",
        ),
        (
            &[(0, "steady"), (1, "fills-back")],
            "owner 1 wrote \"fills-back\" where steady was due",
        ),
        (
            &[(0, "saturation")],
            "owner 0 wrote \"saturation\" where fills-back was due",
        ),
        (
            &[(0, "steady"), (1, "steady"), (0, "fills-back")],
            "owner 0 wrote \"fills-back\" where no word was due",
        ),
    ];
    for (said, why) in parted {
        let mut gate = filled(2);
        for phase in ["load", "fills-load"] {
            (0..2).for_each(|owner| gate.heard(owner, word(phase)));
            opened(&mut gate, 2, phase, 1);
        }
        said.iter()
            .for_each(|(owner, said)| gate.heard(*owner, word(said)));
        assert_eq!(gate.act(2), Act::Close(why.to_owned()));
    }
    let mut gate = Gate::new(2, &WORDS[..3], 0);
    (0..2).for_each(|owner| gate.heard(owner, word("load")));
    opened(&mut gate, 2, "load", 1);
    gate.heard(0, word("fills-load"));
    let why = "owner 0 wrote \"fills-load\" where steady was due";
    assert_eq!(
        gate.act(2),
        Act::Close(why.to_owned()),
        "a run that names no phase of fills"
    );
}
