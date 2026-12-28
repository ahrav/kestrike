use super::{counts, dealt};

fn cases(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// Seven cases over three shards: the first shard takes the first, fourth and seventh case, the
/// second the second and fifth, the third the third and sixth. Each case stands in one shard,
/// which a deal that cuts the listing into equal runs and drops the rest would not give.
#[test]
fn seven_cases_over_three_shards_stand_once_each_in_turns() {
    let listing = cases(&["a", "b", "c", "d", "e", "f", "g"]);
    assert_eq!(
        dealt(&listing, 3),
        [vec!["a", "d", "g"], vec!["b", "e"], vec!["c", "f"]]
    );
}

/// Two cases asked into five shards give two shards of one case, and no shard without a case,
/// which would start the executable with `--exact` and no name behind it.
#[test]
fn fewer_cases_than_shards_give_each_case_a_shard_and_no_empty_one() {
    assert_eq!(dealt(&cases(&["a", "b"]), 5), [vec!["a"], vec!["b"]]);
    assert!(dealt(&[], 4).is_empty());
}

/// The counts are those of the last result line: a case that starts its own test executable
/// again prints that process's result line into the output ahead of the shard's own.
#[test]
fn the_counts_are_the_three_of_the_last_result_line() {
    let output = b"test a ... ok\n\
        test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\n\
        test b ... FAILED\n\n\
        test result: FAILED. 12 passed; 3 failed; 4 ignored; 0 measured; 5 filtered out; finished in 1.50s\n\n";
    assert_eq!(counts(output), Some([12, 3, 4]));
    assert_eq!(counts(b"running 2 tests\ntest a ... ok\n"), None);
}
