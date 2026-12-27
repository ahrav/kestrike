use super::*;

fn outcomes(swept: &Swept) -> Vec<(u64, bool, Option<usize>, bool)> {
    let rows = swept.rows.iter();
    rows.map(|row| (row.round, row.named, row.prefix, row.dropped))
        .collect()
}

#[test]
fn a_cold_tenure_cut_at_every_round_restarts_under_another_index_key_pair_as_under_its_own() {
    let cold = || swept(6, 0, 1, PLAIN, Base::Dropped);
    let same = made((tight, tight), Wrote::Writer, cold);
    unmarked("one pair", &same);
    let rekeyed = made((tight, tight_rekeyed), Wrote::Writer, cold);
    unmarked("another pair", &rekeyed);
    assert_eq!(outcomes(&rekeyed), outcomes(&same));
    let named = same.rows.iter().filter(|row| row.named).count();
    assert!(
        named > 0 && named < same.cuts,
        "premise: cuts ahead of the first named checkpoint and behind it: {named} of {}",
        same.cuts
    );
}
