//! A terminal page ends one token chain. No prefix, gap, repeated key or incomplete item list is a pass.

use super::vectors::record;
use super::{HEADER, item, page, refusal, run};

const OTHER: &str = r#"{"pk":{"S":"volume#vol-a"},"val":{"B":"YQ=="}}"#;

#[test]
fn the_complete_chain_lists_the_place_shards_and_other_kinds() {
    let mut wide = record(5, 0);
    wide[9] = 8;
    let first = page("null", Some("one"), &[OTHER, &item("shard#8", &wide)]);
    let middle = page(r#""one""#, Some("two"), &[]);
    let last = page(
        r#""two""#,
        None,
        &[
            &item("shard#7", &record(3, 0)),
            &OTHER.replace("vol-a", "vol-b"),
            &OTHER.replace("volume#vol-a", "standbys#west"),
        ],
    );
    let result = run(&format!("{HEADER}{first}{middle}{last}"));
    assert_eq!(result.status.code(), Some(0), "{:?}", result.stderr);
    let rows = String::from_utf8(result.stdout).unwrap();
    for line in [
        "region: us-east-1",
        "table: zone-table",
        "kind=volume count=2",
        "kind=standbys count=1",
    ] {
        assert!(
            rows.lines().any(|row| row == line),
            "missing {line} in {rows}"
        );
    }
    assert_eq!(
        rows.lines().last(),
        Some("all shard records are shared: 2; by the format: 2")
    );
    assert_eq!(
        rows.lines().filter(|row| row.starts_with("key=")).count(),
        2
    );
}

#[test]
fn no_record_is_distinct_from_an_all_shared_table() {
    for items in [vec![], vec![OTHER]] {
        refusal(
            &format!("{HEADER}{}", page("null", None, &items)),
            3,
            "no shard record was seen",
        );
    }
}

#[test]
fn a_cut_inside_the_last_page_is_not_a_closed_chain() {
    let first = page("null", Some("one"), &[&item("shard#7", &record(2, 0))]);
    let cut = "{\"input\":\"one\",\"count\":1,\"reply\":{\"Items\":[{\"pk\":";
    for ending in ["", "\n"] {
        refusal(
            &format!("{HEADER}{first}{cut}{ending}"),
            4,
            "cut or malformed capture",
        );
    }
}

#[test]
fn each_run_needs_a_first_and_a_terminal_page() {
    let shard = item("shard#7", &record(2, 0));
    let first = page("null", Some("a"), &[&shard]);
    let last = page(r#""a""#, None, &[]);
    for pages in [
        String::new(),
        first.clone(),
        last.clone(),
        format!("{first}{last}{last}"),
    ] {
        refusal(&format!("{HEADER}{pages}"), 5, "page chain");
    }
}

#[test]
fn removing_a_middle_page_leaves_a_gap_even_if_both_ends_are_present() {
    let first = page("null", Some("a"), &[&item("shard#7", &record(2, 0))]);
    let last = page(r#""b""#, None, &[]);
    refusal(&format!("{HEADER}{first}{last}"), 5, "page chain");
}

#[test]
fn repeating_an_empty_middle_page_is_not_a_complete_run() {
    let first = page("null", Some("a"), &[&item("shard#7", &record(2, 0))]);
    let middle = page(r#""a""#, Some("b"), &[]);
    let last = page(r#""b""#, None, &[]);
    refusal(
        &format!("{HEADER}{first}{middle}{middle}{last}"),
        5,
        "page chain",
    );
}

#[test]
fn a_token_cannot_recur_even_if_every_adjacent_pair_matches() {
    let first = page("null", Some("a"), &[&item("shard#7", &record(2, 0))]);
    let cycle = page(r#""a""#, Some("a"), &[]);
    let last = page(r#""a""#, None, &[]);
    refusal(&format!("{HEADER}{first}{cycle}{last}"), 5, "page chain");
}

#[test]
fn an_unfollowable_service_continuation_is_not_a_terminal_page() {
    let one = page("null", None, &[&item("shard#7", &record(2, 0))]);
    for extra in [
        r#""LastEvaluatedKey":{"pk":{"S":"shard#7"}},"#,
        r#""NextToken":"","#,
        r#""NextToken":null,"#,
    ] {
        let marked = one.replace("\"Items\":", &format!("{extra}\"Items\":"));
        refusal(&format!("{HEADER}{marked}"), 5, "page chain");
    }
}

#[test]
fn each_response_must_keep_its_count_and_its_items_array() {
    let one = page("null", None, &[&item("shard#7", &record(2, 0))]);
    for lost in [
        one.replace("\"count\":1", "\"count\":2"),
        one.replace("\"Items\"", "\"Dropped\""),
    ] {
        refusal(&format!("{HEADER}{lost}"), 13, "page items");
    }
}

#[test]
fn a_page_cannot_hide_an_unidentified_item_beside_a_shared_shard() {
    for bad in [
        "null",
        "{}",
        r#"{"pk":{"N":"7"}}"#,
        r#"{"pk":{"S":"volume#z","N":"7"}}"#,
    ] {
        let one = page("null", None, &[&item("shard#7", &record(2, 0)), bad]);
        refusal(&format!("{HEADER}{one}"), 13, "page items");
    }
}

#[test]
fn a_capture_requires_one_unambiguous_place_and_one_input_token_per_page() {
    let one = page("null", None, &[&item("shard#7", &record(2, 0))]);
    for header in [
        "{}\n",
        "{\"region\":\"\",\"table\":\"a-table\"}\n",
        "{\"region\":\"here\",\"table\":\"one\",\"table\":\"two\"}\n",
    ] {
        refusal(&format!("{header}{one}"), 4, "cut or malformed capture");
    }
    refusal(
        &format!("{HEADER}{}", one.replace("\"input\":null,", "")),
        5,
        "page chain",
    );
}

#[test]
fn a_key_cannot_stand_twice_even_across_pages_or_outside_shards() {
    let shard = item("shard#7", &record(2, 0));
    for repeated in [shard.as_str(), OTHER] {
        let first = page("null", Some("a"), &[&shard, OTHER]);
        let last = page(r#""a""#, None, &[repeated]);
        refusal(&format!("{HEADER}{first}{last}"), 12, "duplicate key");
    }
}
