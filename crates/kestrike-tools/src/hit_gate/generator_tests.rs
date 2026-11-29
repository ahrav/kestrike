//! These cases compare `Generator` outputs with recorded outputs of Python's `random.Random`, read from
//! `campaign_recorded.json`, whose first member names the commit and the interpreter's release.

use super::{Generator, words};
use crate::hit_gate::campaign::tests::{RECORDED, member, numbers, text};
use crate::json::Value;

fn outputs(generator: &mut Generator, count: usize) -> Vec<u64> {
    (0..count).map(|_| u64::from(generator.next())).collect()
}

#[test]
fn the_first_outputs_of_a_cells_key_are_pythons() {
    let mut generator = Generator::keyed("7/request-weighted/idle/0");
    assert_eq!(
        outputs(&mut generator, 3),
        [3_970_332_766, 91_510_436, 4_287_345_796]
    );
}

#[test]
fn each_orders_key_gives_the_recorded_outputs() {
    let Value::Object(orders) = member(&RECORDED, "orders") else {
        panic!("the orders are an object");
    };
    let mut lengths = [false; 4];
    for (name, order) in orders.iter() {
        let key = text(member(order, "key"));
        lengths[key.len() % 4] = true;
        let mut generator = Generator::keyed(key);
        assert_eq!(
            outputs(&mut generator, 3),
            numbers(member(order, "outputs")),
            "{name}"
        );
    }
    assert_eq!(lengths, [true; 4], "the keys cover each length modulo 4");
}

#[test]
fn a_key_of_no_byte_a_leading_nul_or_more_words_than_the_state_gives_pythons_outputs() {
    let keys = member(&RECORDED, "keys");
    for name in ["empty", "leading_nul", "nul", "long"] {
        let case = member(keys, name);
        let key = text(member(case, "key"));
        let mut generator = Generator::keyed(key);
        assert_eq!(
            outputs(&mut generator, 5),
            numbers(member(case, "outputs")),
            "{name}"
        );
    }
    let long = text(member(member(keys, "long"), "key"));
    assert!(
        long.len() + 64 > 624 * 4,
        "the long key holds more words than the state"
    );
    let mut generator = Generator::keyed("");
    let all = outputs(&mut generator, 1300);
    let empty = member(keys, "empty");
    assert_eq!(all[622..626], numbers(member(empty, "outputs_622_to_625")));
    assert_eq!(all[1297..], numbers(member(empty, "outputs_1297_to_1299")));
}

#[test]
fn the_value_zero_gives_the_one_word_zero() {
    assert_eq!(words(b""), [0]);
    assert_eq!(words(&[0, 0, 0, 0, 0]), [0]);
    assert_eq!(words(&[0, 1, 2, 3, 4, 5]), [0x0203_0405, 1]);
    assert_eq!(words(&[0, 0, 0, 0, 1]), [1]);
    let mut generator = Generator::seeded(&words(b""));
    let zero = member(member(&RECORDED, "keys"), "integer_zero");
    assert_eq!(numbers(member(zero, "words")), [0]);
    assert_eq!(outputs(&mut generator, 5), numbers(member(zero, "outputs")));
}

#[test]
fn a_value_below_a_bound_at_each_bit_length_edge_is_pythons() {
    let wide = member(&RECORDED, "wide");
    let mut generator = Generator::keyed(text(member(wide, "key")));
    let values: Vec<u64> = numbers(member(wide, "below"))
        .into_iter()
        .map(|bound| generator.below(bound))
        .collect();
    assert_eq!(values, numbers(member(wide, "values")));
}

#[test]
fn a_shuffle_of_no_item_or_one_draws_nothing_and_of_two_draws() {
    let next_after = |items: &mut [u8]| {
        let mut generator = Generator::keyed("k");
        generator.shuffle(items);
        generator.next()
    };
    let fresh = Generator::keyed("k").next();
    let mut zero = Generator::keyed("k");
    assert_eq!(zero.below(0), 0);
    assert_eq!(zero.next(), fresh, "a bound of 0 draws nothing");
    let mut one = Generator::keyed("k");
    assert_eq!(one.below(1), 0);
    assert_ne!(one.next(), fresh, "control: a bound of 1 draws");
    assert_eq!(next_after(&mut []), fresh);
    assert_eq!(next_after(&mut [1]), fresh);
    assert_ne!(
        next_after(&mut [1, 2]),
        fresh,
        "control: two items draw one value"
    );
}
