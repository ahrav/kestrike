use super::*;
use crate::decimal::Decimal;
use crate::heap::asked;
use crate::hit_gate::Kind;
use crate::json::Integer;

/// `VALUES` straddles 2⁶⁴ and holds the two largest values below 2¹²⁸.
const VALUES: [u128; 10] = [
    0,
    1,
    2,
    0xffff_fffe,
    u64::MAX as u128 - 1,
    u64::MAX as u128,
    1 << 64,
    (1 << 64) + 1,
    u128::MAX - 1,
    u128::MAX,
];

const SMALL: [u64; 6] = [0, 1, 2, 3, 0x1_0000_0001, u64::MAX];

fn natural(value: u128) -> Natural {
    let high = Natural::from_u64((value >> 64) as u64)
        .and_then(|high| high.shifted(64))
        .expect("two limbs are reserved");
    let low = Natural::from_u64(value as u64).expect("one limb is reserved");
    high.sum(&low).expect("two limbs are reserved")
}

fn wide(value: &Natural) -> u128 {
    assert!(value.limbs.len() <= 2, "{value:?} fits a u128");
    assert_ne!(value.limbs.last(), Some(&0), "{value:?} is in normal form");
    value
        .limbs
        .iter()
        .rev()
        .fold(0, |total, &limb| (total << 64) | u128::from(limb))
}

fn fault(result: Result<Natural, Refusal>) -> Text {
    let refusal = result.expect_err("the operation faults");
    assert_eq!(refusal.kind(), Kind::Fault);
    refusal.sentence().clone()
}

#[test]
fn each_value_reads_back_in_normal_form() {
    for value in VALUES {
        assert_eq!(wide(&natural(value)), value);
    }
    assert_eq!(natural(0), Natural::zero());
    assert!(natural(0).limbs.is_empty());
}

#[test]
fn the_sum_is_the_u128_sum_across_a_limb() {
    for a in VALUES {
        for b in VALUES {
            if let Some(expected) = a.checked_add(b) {
                assert_eq!(
                    wide(&natural(a).sum(&natural(b)).unwrap()),
                    expected,
                    "{a} + {b}"
                );
            }
        }
    }
}

#[test]
fn the_sum_carries_into_a_third_limb() {
    let sum = natural(u128::MAX).sum(&natural(1)).unwrap();
    assert_eq!(sum.limbs, [0, 0, 1]);
    assert_eq!(sum, natural(1).shifted(128).unwrap());
}

#[test]
fn the_difference_is_the_u128_difference_and_a_fault_below_zero() {
    for a in VALUES {
        for b in VALUES {
            let difference = natural(a).difference(&natural(b));
            match a.checked_sub(b) {
                Some(expected) => assert_eq!(wide(&difference.unwrap()), expected, "{a} - {b}"),
                None => assert_eq!(
                    fault(difference),
                    "the integer's difference falls below zero"
                ),
            }
        }
    }
    let third = natural(1).shifted(128).unwrap();
    assert_eq!(wide(&third.difference(&natural(1)).unwrap()), u128::MAX);
}

#[test]
fn the_product_by_a_u64_is_the_u128_product() {
    for a in VALUES {
        for factor in SMALL {
            if let Some(expected) = a.checked_mul(u128::from(factor)) {
                assert_eq!(
                    wide(&natural(a).product(factor).unwrap()),
                    expected,
                    "{a} * {factor}"
                );
            }
        }
    }
    let product = natural(u128::MAX).product(u64::MAX).unwrap();
    assert_eq!(product.limbs, [1, u64::MAX, u64::MAX - 1]);
}

#[test]
fn the_quotient_by_a_u64_is_the_floor_quotient_and_a_fault_by_zero() {
    for a in VALUES {
        for divisor in SMALL {
            let quotient = natural(a).quotient(divisor);
            match a.checked_div(u128::from(divisor)) {
                Some(expected) => assert_eq!(wide(&quotient.unwrap()), expected, "{a} / {divisor}"),
                None => assert_eq!(fault(quotient), "the integer's quotient is by zero"),
            }
        }
    }
    let third = natural(3).shifted(128).unwrap();
    assert_eq!(third.quotient(3).unwrap(), natural(1).shifted(128).unwrap());
}

#[test]
fn the_shift_is_the_u128_shift_across_a_limb() {
    for a in VALUES {
        for bits in [0, 1, 31, 63, 64, 65, 127] {
            if a.leading_zeros() >= bits {
                assert_eq!(
                    wide(&natural(a).shifted(u64::from(bits)).unwrap()),
                    a << bits,
                    "{a} << {bits}"
                );
            }
        }
    }
    let shifted = natural(u128::MAX).shifted(65).unwrap();
    assert_eq!(shifted.limbs, [0, u64::MAX - 1, u64::MAX, 1]);
    assert_eq!(natural(0).shifted(u64::MAX).unwrap(), Natural::zero());
}

#[test]
fn the_order_is_the_u128_order() {
    for a in VALUES {
        for b in VALUES {
            assert_eq!(natural(a).cmp(&natural(b)), a.cmp(&b), "{a} against {b}");
        }
    }
    assert!(natural(1).shifted(128).unwrap() > natural(u128::MAX));
}

#[test]
fn a_shift_whose_limbs_the_allocator_refuses_is_a_fault() {
    let one = natural(1);
    let (refused, bytes) = asked(|| one.shifted(1 << 63));
    assert_eq!(fault(refused), RESERVATION);
    assert!(
        bytes >= 1 << 60,
        "the shift asked the allocator for {bytes} bytes"
    );
    let (granted, bytes) = asked(|| one.shifted(1 << 10));
    assert_eq!(granted.unwrap().limbs.len(), 17);
    assert!(
        bytes < 1 << 10,
        "the shift asked the allocator for {bytes} bytes"
    );
}

fn decimal(value: &Natural) -> Decimal {
    let limb = Decimal::from_integer(&Integer::from(u64::MAX));
    let base = &limb + &Decimal::from_integer(&Integer::from(1u64));
    value.limbs.iter().rev().fold(
        Decimal::from_integer(&Integer::from(0u64)),
        |total, &limb| &total.product(&base) + &Decimal::from_integer(&Integer::from(limb)),
    )
}

fn operands() -> Vec<Natural> {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut values: Vec<Natural> = [3, 4, 17, 64, 65, 70]
        .into_iter()
        .map(|count| normal((0..count).map(|_| next()).collect()))
        .collect();
    values.push(normal([vec![0; 69], vec![1]].concat()));
    values.push(normal(vec![u64::MAX; 70]));
    values
}

#[test]
fn each_operation_on_many_limbs_is_the_exact_decimal_operation() {
    let values = operands();
    let exact: Vec<Decimal> = values.iter().map(decimal).collect();
    let two = Decimal::from_integer(&Integer::from(2u64));
    let powers: Vec<(u64, Decimal)> = [63, 64, 65, 4095, 4096, 4097]
        .into_iter()
        .map(|bits| {
            let power = (0..bits).fold(Decimal::from_integer(&Integer::from(1u64)), |value, _| {
                value.product(&two)
            });
            (bits, power)
        })
        .collect();
    for (a, x) in values.iter().zip(&exact) {
        for (b, y) in values.iter().zip(&exact) {
            assert_eq!(decimal(&a.sum(b).unwrap()), x + y);
            assert_eq!(a.cmp(b), x.cmp(y));
            if a >= b {
                assert_eq!(decimal(&a.difference(b).unwrap()), x - y);
            }
        }
        for factor in [u64::MAX, 0x8000_0000_0000_0001, 3] {
            let expected = x.product(&Decimal::from_integer(&Integer::from(factor)));
            assert_eq!(decimal(&a.product(factor).unwrap()), expected);
            let divisor = Decimal::from_integer(&Integer::from(factor));
            assert_eq!(
                decimal(&a.quotient(factor).unwrap()),
                x.floor_quotient(&divisor)
            );
        }
        for (bits, power) in &powers {
            assert_eq!(
                decimal(&a.shifted(*bits).unwrap()),
                x.product(power),
                "{bits}"
            );
        }
    }
}
