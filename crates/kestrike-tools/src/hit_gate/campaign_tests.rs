use std::sync::LazyLock;

use super::{Arm, Counts, Position, campaign_id, campaign_seed, draw, schedule};
use crate::hit_gate::MAX_RUNS;
use crate::hit_gate::test_support::{CAMPAIGN, CANDIDATE, CELL, DIGEST, MAIN, SEED};
use crate::json::{self, Value};
use crate::text::Text;

pub(crate) static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("campaign_recorded.json")).expect("the recorded file is JSON")
});

pub(crate) fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the object holds {key}")),
        other => panic!("{key} is read from an object, not {other:?}"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("a list, not {other:?}"),
    }
}

pub(crate) fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn number(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a u64"),
        other => panic!("an integer, not {other:?}"),
    }
}

pub(crate) fn numbers(value: &Value) -> Vec<u64> {
    items(value).iter().map(number).collect()
}

fn texts(value: &Value) -> Vec<&str> {
    items(value).iter().map(text).collect()
}

fn counts(null_blocks: u32, blocks: u32, repeats: u32) -> Counts {
    Counts {
        null_blocks,
        blocks,
        repeats,
    }
}

fn recorded_counts(value: &Value) -> Counts {
    let found: Vec<u32> = numbers(value)
        .into_iter()
        .map(|count| u32::try_from(count).expect("a u32 count"))
        .collect();
    let [null_blocks, blocks, repeats] = found[..] else {
        panic!("three counts, not {found:?}");
    };
    let slots = 4 * (u128::from(null_blocks) + u128::from(blocks));
    assert!(
        slots * u128::from(repeats.max(1)) <= u128::from(MAX_RUNS),
        "recorded counts within MAX_RUNS, not {found:?}"
    );
    counts(null_blocks, blocks, repeats)
}

fn total(counts: Counts) -> u64 {
    u64::from(counts.null_blocks) + u64::from(counts.blocks)
}

fn order(seed: &str, cell: [&str; 3], counts: Counts) -> Vec<Position> {
    let [workload, phase, share] = cell.map(Text::from);
    schedule(&Text::from(seed), [&workload, &phase, &share], counts).expect("a UTF-8 key")
}

fn idle(seed: u64, counts: Counts) -> Vec<Position> {
    let share = CELL.2.to_string();
    order(&seed.to_string(), [CELL.0, CELL.1, &share], counts)
}

fn patterns(order: &[Position], blocks: u64) -> Vec<String> {
    (0..blocks)
        .map(|block| {
            let slots = order.iter().filter(|p| p.block == block && p.repeat == 0);
            slots.map(|p| p.arm.name()).collect()
        })
        .collect()
}

fn rows(value: &Value) -> Vec<Position> {
    items(value)
        .iter()
        .map(|row| match items(row) {
            [block, slot, repeat, arm, Value::Bool(null)] => Position {
                block: number(block),
                slot: u8::try_from(number(slot)).expect("a slot below 4"),
                repeat: u32::try_from(number(repeat)).expect("a u32 repeat"),
                arm: match text(arm) {
                    "A" => Arm::A,
                    "B" => Arm::B,
                    other => panic!("an arm A or B, not {other:?}"),
                },
                null: *null,
            },
            other => panic!("a row of five, not {other:?}"),
        })
        .collect()
}

fn recorded_order(name: &str) -> &'static Value {
    member(member(&RECORDED, "orders"), name)
}

#[test]
fn the_schedule_is_seeded_null_blocks_first_and_balanced_abba_and_baab() {
    let protocol = counts(3, 5, 2);
    let seven = idle(7, protocol);
    assert_eq!(seven, idle(7, protocol), "one seed fixes one order");
    assert_eq!(seven.len(), 8 * 4 * 2);
    let nulls: Vec<bool> = seven.iter().map(|p| p.null).collect();
    assert_eq!(
        nulls,
        [vec![true; 24], vec![false; 40]].concat(),
        "A/A null blocks come first"
    );
    assert_ne!(seven, idle(8, protocol));
    assert_eq!(
        seven,
        rows(member(recorded_order("seven_two_repeats"), "rows"))
    );
    let eight = member(member(&RECORDED, "campaign"), "seed_eight");
    assert_eq!(patterns(&idle(8, protocol), 8), texts(eight));
    let seeded = items(member(&RECORDED, "seeded"));
    let expected: Vec<(u64, Counts)> = (0..20)
        .flat_map(|seed| [(2, 2), (3, 5), (4, 7)].map(|(n, b)| (seed, counts(n, b, 1))))
        .collect();
    assert_eq!(
        seeded.len(),
        expected.len(),
        "the 60 seeded schedules of the gate's case"
    );
    for (case, &(seed, protocol)) in seeded.iter().zip(&expected) {
        assert_eq!(number(member(case, "seed")), seed);
        assert_eq!(recorded_counts(member(case, "counts")), protocol);
        let order = idle(seed, protocol);
        let found = patterns(&order, total(protocol));
        assert!(
            found.iter().all(|p| p == "ABBA" || p == "BAAB"),
            "{found:?}"
        );
        let (null, compared) = found.split_at(protocol.null_blocks as usize);
        for group in [null, compared] {
            let abba = group.iter().filter(|p| *p == "ABBA").count();
            assert!(abba.abs_diff(group.len() - abba) <= 1, "{seed}: {group:?}");
        }
        assert_eq!(found, texts(member(case, "patterns")), "{seed}");
    }
}

#[test]
fn the_order_for_a_fixed_seed_is_pinned() {
    let order = idle(7, counts(3, 5, 1));
    assert_eq!(
        patterns(&order, 8),
        [
            "BAAB", "ABBA", "ABBA", "BAAB", "BAAB", "ABBA", "ABBA", "ABBA"
        ]
    );
    assert_eq!(order, rows(member(recorded_order("pinned"), "rows")));
}

#[test]
fn the_seed_and_campaign_follow_the_manifest_and_the_revisions() {
    let seed = |digest: &str, main: &str, candidate: &str| {
        campaign_seed(
            &Text::from(digest),
            &Text::from(main),
            &Text::from(candidate),
        )
    };
    let recorded = member(&RECORDED, "campaign");
    assert_eq!(seed(DIGEST, MAIN, CANDIDATE), Some(SEED));
    assert_eq!(number(member(recorded, "seed")), SEED);
    let other_digest = seed(&"e".repeat(64), MAIN, CANDIDATE);
    assert_ne!(other_digest, Some(SEED));
    assert_eq!(other_digest, Some(number(member(recorded, "other_digest"))));
    let other_candidate = seed(DIGEST, MAIN, &"c".repeat(40));
    assert_ne!(other_candidate, Some(SEED));
    assert_eq!(
        other_candidate,
        Some(number(member(recorded, "other_candidate")))
    );
    assert_eq!(campaign_id(SEED), CAMPAIGN);
    assert_eq!(text(member(recorded, "id")), CAMPAIGN);
}

#[test]
fn a_campaign_seed_hashes_the_utf8_bytes_of_texts_outside_ascii() {
    let case = member(member(&RECORDED, "campaign"), "outside_ascii");
    let [digest, main, candidate] =
        ["digest", "main", "candidate"].map(|key| Text::from(text(member(case, key))));
    assert_eq!(
        main.to_str().map(str::len),
        Some(5),
        "a character of 2 bytes and one of 3"
    );
    assert_eq!(
        candidate.to_str().map(str::len),
        Some(8),
        "two characters of 4 bytes"
    );
    let found = campaign_seed(&digest, &main, &candidate);
    assert_eq!(found, Some(number(member(case, "seed"))));
}

#[test]
fn the_draw_and_the_intended_times_are_the_cells() {
    let draws = member(&RECORDED, "draws");
    let seven: Vec<u64> = (0..12)
        .map(|i| draw(7, i, &[1, 1, 1, 1]).expect("a weight sum above 0") as u64)
        .collect();
    assert_eq!(seven, [3, 2, 0, 2, 1, 3, 3, 2, 1, 3, 3, 2]);
    assert_eq!(seven, numbers(member(draws, "seven")));
    let wrapping: Vec<u64> = (0..12)
        .map(|i| draw(u64::MAX - 4, i, &[1, 1, 1, 1]).expect("a weight sum above 0") as u64)
        .collect();
    assert_eq!(
        wrapping,
        [2, 2, 1, 1, 0, 3, 1, 2, 1, 2, 2, 0],
        "seed + i wraps past 2^64"
    );
    assert_eq!(wrapping, numbers(member(draws, "wrapping")));
    let mut one: Vec<usize> = (0..100).filter_map(|i| draw(7, i, &[0, 0, 1, 0])).collect();
    assert_eq!(one.len(), 100);
    one.dedup();
    assert_eq!(one, [2]);
    assert_eq!(numbers(member(draws, "one_weight")), [2]);
}

#[test]
fn each_recorded_order_equals_the_scripts_rows() {
    let Value::Object(orders) = member(&RECORDED, "orders") else {
        panic!("the orders are an object");
    };
    assert_eq!(orders.len(), 12);
    for (name, case) in orders.iter() {
        let protocol = recorded_counts(member(case, "counts"));
        let cell: [&str; 3] = texts(member(case, "cell")).try_into().expect("three parts");
        let seed = text(member(case, "seed"));
        let key = text(member(case, "key"));
        assert_eq!(key, format!("{seed}/{}", cell.join("/")), "{name}");
        let found = order(seed, cell, protocol);
        assert_eq!(found, rows(member(case, "rows")), "{name}");
        let shown = patterns(&found, total(protocol));
        let expected = texts(member(case, "patterns"));
        assert_eq!(shown, expected, "{name}");
    }
}

#[test]
fn a_draw_skips_weights_of_zero_sums_past_64_bits_and_gives_none_for_no_weight() {
    let draws = member(&RECORDED, "draws");
    for name in ["zeros", "above_u64", "three", "two_to_64"] {
        let case = member(draws, name);
        let weights = numbers(member(case, "weights"));
        let seed = number(member(case, "seed"));
        let found: Vec<u64> = (0..40)
            .map(|i| draw(seed, i, &weights).expect("a weight sum above 0") as u64)
            .collect();
        assert_eq!(found, numbers(member(case, "indices")), "{name}");
    }
    assert!(
        numbers(member(member(draws, "above_u64"), "weights"))
            .iter()
            .map(|&w| u128::from(w))
            .sum::<u128>()
            > 1 << 64
    );
    assert_eq!(draw(7, 0, &[]), None);
    assert_eq!(draw(7, 0, &[0, 0]), None);
    assert_eq!(
        draw(7, 0, &[0, 1]),
        Some(1),
        "control: a weight above 0 draws"
    );
    for name in ["empty", "sum_zero"] {
        assert_eq!(
            text(member(member(draws, name), "raises")),
            "ZeroDivisionError"
        );
    }
}

#[test]
fn a_campaign_id_writes_sixteen_hex_digits_from_zero_to_the_largest_seed() {
    let recorded = member(&RECORDED, "campaign");
    assert_eq!(campaign_id(0), "hit-gate-0000000000000000");
    assert_eq!(campaign_id(0), text(member(recorded, "id_zero")));
    assert_eq!(campaign_id(u64::MAX), "hit-gate-ffffffffffffffff");
    assert_eq!(campaign_id(u64::MAX), text(member(recorded, "id_largest")));
}

#[test]
fn a_text_with_a_lone_surrogate_gives_no_seed_and_no_order() {
    let lone = Text::from_code_points([0xd800]).expect("a code point");
    let (main, candidate) = (Text::from(MAIN), Text::from(CANDIDATE));
    assert_eq!(campaign_seed(&lone, &main, &candidate), None);
    assert_eq!(campaign_seed(&Text::from(DIGEST), &lone, &candidate), None);
    assert_eq!(campaign_seed(&Text::from(DIGEST), &main, &lone), None);
    let [workload, phase] = [CELL.0, CELL.1].map(Text::from);
    let share = Text::from("0");
    assert_eq!(
        schedule(&lone, [&workload, &phase, &share], counts(2, 2, 1)),
        None
    );
    assert_eq!(
        schedule(
            &Text::from("7"),
            [&workload, &lone, &share],
            counts(2, 2, 1)
        ),
        None
    );
    let control = schedule(
        &Text::from("7"),
        [&workload, &phase, &share],
        counts(2, 2, 1),
    );
    assert_eq!(
        control.map(|order| order.len()),
        Some(16),
        "control: a UTF-8 key orders"
    );
    let recorded = member(&RECORDED, "campaign");
    for name in ["surrogate_seed", "surrogate_order"] {
        assert_eq!(
            text(member(member(recorded, name), "raises")),
            "UnicodeEncodeError"
        );
    }
}
