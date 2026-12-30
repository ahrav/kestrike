use std::collections::BTreeSet;

use super::super::super::command::USAGE;
use super::{CALL_WORDS, OWN_WORDS};

const JUDGE: [&str; 2] = [include_str!("../unit.rs"), include_str!("../figure.rs")];

/// The judge names a refusal's word as the first argument of `refusal` and as the last of `holds`.
fn refused_by(source: &'static str) -> impl Iterator<Item = &'static str> {
    let named = source.split("refusal(\"").skip(1);
    let named = named.filter_map(|call| call.split('"').next());
    let held = source.split(".holds(").skip(1);
    let held = held.filter_map(|call| call.split(")?").next()?.rsplit('"').nth(1));
    named.chain(held)
}

#[test]
fn each_word_by_which_the_judge_refuses_is_the_cache_s_own_or_the_call_s() {
    let words: BTreeSet<&str> = JUDGE.into_iter().flat_map(refused_by).collect();
    let table = USAGE.split("A refusal prints one word").nth(1);
    let rows = table.expect("the judge's table of words").lines().skip(1);
    let rows = rows.take_while(|line| line.starts_with("  "));
    let rows = rows.filter(|line| !line.starts_with("   "));
    let stated: BTreeSet<&str> = rows
        .filter_map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(
        words, stated,
        "the judge's sources refuse by the words of its usage"
    );
    for word in words {
        let held = [OWN_WORDS.contains(&word), CALL_WORDS.contains(&word)];
        assert_eq!(held.iter().filter(|held| **held).count(), 1, "{word}");
    }
}
