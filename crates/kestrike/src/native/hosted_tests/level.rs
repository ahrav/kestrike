//! The start succeeds when the third count reaches the first count minus the environment's share.

use super::*;

/// The third count reaches the level (1,024 - 1 = 1,023) even though its 8-page rise from the second count falls short of the 9 backing pages.
#[cfg_attr(
    miri,
    ignore = "the packet layout comes from a native size computation"
)]
#[test]
fn a_third_count_at_the_level_ends_a_start_at_zero_though_it_rose_by_fewer_pages_than_the_backing()
{
    let keys = ["backing", "share", "second", "third", "stayed", "ok"];
    let expected = [
        "9",
        "2048kB:1,1048576kB:0",
        "2048kB:1015,1048576kB:0",
        "2048kB:1023,1048576kB:0",
        "2048kB:1,1048576kB:0",
        "true",
    ];
    for step in ["serve", "start-fail"] {
        let state = scratch("level-rise");
        let counts = [1024, 1015, 1014, 1015, 1023].map(free);
        let (shown, reason) = run_heard(step, &state, &counts);
        let end = record(&state, "end");
        let _ = std::fs::remove_dir_all(&state);
        assert!(shown.ok, "{step}: {reason:?}");
        assert_eq!(keys.map(|key| value(&end, key)), expected, "{step}");
    }
}
