//! Priority selection tests: at odds of zero one order of the chains
//! decides every selection, at odds of one in one the chains run in a
//! round robin, a turn lowers its chain with the hook's odds, a chain's
//! candidates share its turns equally, and a selection is fixed by its
//! root and the sets offered.

use super::choice::{CANDIDATE_LEN, Candidate};
use super::pct::Pct;

/// Selections each share is counted over.
const DRAWS: u64 = 40_000;

/// The candidate `member` of the chain `chain`.
fn candidate(chain: u8, member: u8) -> Candidate {
    let mut bytes = [0; CANDIDATE_LEN];
    bytes[0] = chain;
    bytes[CANDIDATE_LEN - 1] = member;
    Candidate(bytes)
}

/// `count` candidates of `chain`, in their total order.
fn members(chain: u8, count: u8) -> Vec<Candidate> {
    (0..count).map(|member| candidate(chain, member)).collect()
}

/// A candidate's chain: its first byte.
fn first_byte(candidate: &Candidate) -> u64 {
    u64::from(candidate.0[0])
}

/// The candidates of the chains of `chains`, each chain with the count of
/// candidates [`COUNTS`] gives its number.
fn offer(chains: &[u8]) -> Vec<Candidate> {
    let mut chains = chains.to_vec();
    chains.sort_unstable();
    chains
        .iter()
        .flat_map(|&chain| members(chain, COUNTS[usize::from(chain)]))
        .collect()
}

/// Candidate counts of chains 1 to 4: chain 1 offers thirty of the 38.
const COUNTS: [u8; 5] = [0, 30, 1, 5, 2];

/// The chain of the candidate `hook` selects among `runnable`.
fn chain_run(hook: &mut Pct<()>, runnable: &[Candidate]) -> u8 {
    runnable[hook.selects(runnable).expect("a runnable candidate")].0[0]
}

/// Whether `count` of `draws` selections lies within seven standard
/// deviations of the binomial count at probability `share.0 / share.1`:
/// `(count - draws p)^2 <= 49 draws p (1 - p)`, with both sides multiplied
/// by the denominator's square.
fn near(count: u64, draws: u64, share: (u64, u64)) -> bool {
    let (numerator, denominator) = share;
    let off = (count * denominator).abs_diff(draws * numerator);
    off * off <= 49 * draws * numerator * (denominator - numerator)
}

/// At odds of zero the chains hold one order for the run, as PCT's threads
/// hold their priorities between change points: the first chain of the
/// order takes every selection that offers it, whatever its candidate
/// count, the second every selection that offers it without the first,
/// and so on, and each pair offered alone runs the earlier of the two. The
/// root draws the order: over 64 roots each of the four chains leads one.
/// A draw among the candidates would give chain 1 thirty selections in 38,
/// a draw among the chains would give each one in four, and a priority
/// drawn again at each selection would change the chain that leads.
#[test]
fn at_odds_of_zero_one_order_of_the_chains_decides_every_selection() {
    let mut leaders = [false; 5];
    for root in 0..64 {
        let mut hook = Pct::new(root, first_byte, (0, 1), ());
        let mut left = vec![1, 2, 3, 4];
        let mut order = Vec::new();
        while !left.is_empty() {
            let runnable = offer(&left);
            let leader = chain_run(&mut hook, &runnable);
            for _ in 0..200 {
                assert_eq!(chain_run(&mut hook, &runnable), leader, "root {root}");
            }
            left.retain(|&chain| chain != leader);
            order.push(leader);
        }
        for (at, &earlier) in order.iter().enumerate() {
            for &later in &order[at + 1..] {
                let pair = offer(&[earlier, later]);
                assert_eq!(chain_run(&mut hook, &pair), earlier, "root {root}");
            }
        }
        leaders[usize::from(order[0])] = true;
    }
    assert_eq!(leaders, [false, true, true, true, true]);
}

/// At odds of one in one each selection sends its chain behind every
/// other, so four chains that stay runnable each run once in the first
/// four selections and then again in that order, the round robin of a
/// time-sharing scheduler. A chain that is not offered keeps its place: the
/// other three take turns among themselves, and the chain runs first when
/// it is offered again. Standing priorities would run one chain at every
/// selection, and a draw among the chains would repeat a chain inside a
/// round with probability 29 in 32.
#[test]
fn at_odds_of_one_in_one_the_chains_run_in_a_round_robin() {
    for root in 0..64 {
        let mut hook = Pct::new(root, first_byte, (1, 1), ());
        let all = offer(&[1, 2, 3, 4]);
        let round: Vec<u8> = (0..4).map(|_| chain_run(&mut hook, &all)).collect();
        let mut seen = round.clone();
        seen.sort_unstable();
        assert_eq!(seen, [1, 2, 3, 4], "root {root}: {round:?}");
        for turn in 0..400 {
            assert_eq!(chain_run(&mut hook, &all), round[turn % 4], "root {root}");
        }
        // The last round ended with `round[3]`, so `round[0]` is next.
        let rest = offer(&round[1..]);
        for turn in 0..6 {
            assert_eq!(
                chain_run(&mut hook, &rest),
                round[1 + turn % 3],
                "root {root}"
            );
        }
        assert_eq!(chain_run(&mut hook, &all), round[0], "root {root}");
    }
}

/// A lowered chain stands below every chain that was never lowered, as
/// PCT's changed thread stands below every initial priority: two chains
/// that took turns at odds of one in one both give way to a third at the
/// first selection that offers it, and the two then keep their turns
/// behind it. A lowering that drew the chain a new priority would let one
/// of the two keep the selection for some roots.
#[test]
fn a_chain_never_lowered_runs_ahead_of_every_lowered_chain() {
    for root in 0..64 {
        let mut hook = Pct::new(root, first_byte, (1, 1), ());
        let two = offer(&[1, 2]);
        let pair: Vec<u8> = (0..10).map(|_| chain_run(&mut hook, &two)).collect();
        assert_ne!(pair[8], pair[9], "root {root}");
        let three = offer(&[1, 2, 3]);
        assert_eq!(chain_run(&mut hook, &three), 3, "root {root}");
        assert_eq!(chain_run(&mut hook, &three), pair[8], "root {root}");
        assert_eq!(chain_run(&mut hook, &three), pair[9], "root {root}");
    }
}

/// A turn lowers its chain with the hook's odds. Of two chains that stay
/// runnable the one that ran runs again until a selection lowers it, so at
/// odds of one in four the chain changes after one selection in four. Odds
/// the hook ignored would change it never or always, and odds taken the
/// other way round three times in four.
#[test]
fn a_selection_lowers_its_chain_with_the_hook_s_odds() {
    let mut hook = Pct::new(47, first_byte, (1, 4), ());
    let two = offer(&[2, 3]);
    let mut last = chain_run(&mut hook, &two);
    let mut changes = 0;
    for _ in 0..DRAWS {
        let chain = chain_run(&mut hook, &two);
        changes += u64::from(chain != last);
        last = chain;
    }
    assert!(near(changes, DRAWS, (1, 4)), "{changes}");
}

/// The chain that leads takes every selection at odds of zero, and each of
/// its five candidates one fifth of them. A selection of the chain's first
/// candidate would give that one all of them.
#[test]
fn the_candidates_of_a_chain_share_its_turns_equally() {
    let mut hook = Pct::new(43, first_byte, (0, 1), ());
    let runnable = [members(1, 5), members(2, 5)].concat();
    let mut counts = [0u64; 10];
    for _ in 0..DRAWS {
        counts[hook.selects(&runnable).expect("a runnable candidate")] += 1;
    }
    let leader = if counts[0] > 0 { 0 } else { 5 };
    assert_eq!(counts[5 - leader..10 - leader], [0; 5]);
    for (member, &count) in counts[leader..leader + 5].iter().enumerate() {
        assert!(near(count, DRAWS, (1, 5)), "candidate {member}: {count}");
    }
}

/// One root selects one candidate at each selection of one sequence of
/// sets, two roots differ, and an empty set selects nothing and counts as
/// no selection: the selections behind it are those of the sequence
/// without it.
#[test]
fn a_selection_is_fixed_by_its_root_and_the_sets_offered() {
    let all = offer(&[1, 2, 3, 4]);
    let selections = |root: u64, empty_at: Option<usize>| -> Vec<usize> {
        let mut hook = Pct::new(root, first_byte, (1, 2), ());
        (0..1000)
            .map(|at| {
                if empty_at == Some(at) {
                    assert_eq!(hook.selects(&[]), None);
                }
                hook.selects(&all).expect("a runnable candidate")
            })
            .collect()
    };
    let first = selections(7, None);
    assert_eq!(first, selections(7, None));
    assert_eq!(first, selections(7, Some(500)));
    assert_ne!(first, selections(8, None));
    assert!(first.iter().any(|selection| *selection != first[0]));
}
