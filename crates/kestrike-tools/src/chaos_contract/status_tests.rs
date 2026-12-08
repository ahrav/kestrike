use super::bar;
use crate::chaos_contract::run::Reading;

#[test]
fn bar_is_the_exact_integer_ceiling_of_three_decided_runs_per_broken_run() {
    let group = |held: usize, broken: usize| {
        let mut group = vec![Reading::Held; held];
        group.extend(vec![Reading::Broken; broken]);
        group.push(Reading::Undecided);
        group
    };
    assert_eq!(bar(&group(1, 1)), 6);
    assert_eq!(bar(&group(1, 2)), 5);
    assert_eq!(bar(&group(0, 3)), 3);
    assert_eq!(bar(&group(2, 3)), 5);
    assert_eq!(bar(&group(4, 3)), 7);
    assert_eq!(bar(&group(3, 4)), 6);
    assert_eq!(bar(&group(2, 5)), 5);
}
