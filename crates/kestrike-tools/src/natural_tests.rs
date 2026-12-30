use super::*;
use crate::decimal::Decimal;
use crate::heap::{asked, limited, refusals};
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

/// A shift by 2^63 bits asks for 2^57 limbs, 2^60 bytes, which the allocator itself refuses: the
/// shift returns the marked fault, which holds no sentence.
#[test]
fn a_shift_whose_limbs_the_allocator_refuses_is_a_fault() {
    let one = natural(1);
    let (refused, bytes) = asked(|| one.shifted(1 << 63));
    let refusal = refused.expect_err("the limbs find no room");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert!(refusal.is_unfit(), "{refusal:?}");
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

/// A one-limb value shifted by 1,022 limbs under a limit below the room of its 1,024 limbs: the one
/// request is that room, the limit refuses it, and the shift returns the marked fault with nothing
/// more asked. Under a limit of 0 the same holds.
#[test]
fn a_shift_whose_limbs_a_limit_refuses_is_the_marked_fault_and_asks_no_more() {
    let one = natural(1);
    for limit in [4096, 0] {
        let ((shifted, turned_back), bytes) =
            limited(limit, || asked(|| refusals(|| one.shifted(64 * 1022))));
        let refusal = shifted.expect_err("the limbs find no room");
        assert!(refusal.is_unfit(), "{limit}: {refusal:?}");
        assert_eq!(turned_back, 1, "{limit}: requests the limit refused");
        assert_eq!(bytes, 1024 * size_of::<u64>(), "{limit}: bytes asked");
    }
    assert_eq!(one.shifted(64 * 1022).unwrap().limbs.len(), 1023);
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

#[test]
fn the_product_of_two_is_the_u128_product_across_a_limb() {
    for a in VALUES {
        for b in VALUES {
            if let Some(expected) = a.checked_mul(b) {
                let product = natural(a).times(&natural(b)).unwrap();
                assert_eq!(wide(&product), expected, "{a} * {b}");
            }
        }
    }
    let square = natural(u128::MAX).times(&natural(u128::MAX)).unwrap();
    assert_eq!(square.limbs, [1, 0, u64::MAX - 1, u64::MAX]);
    assert_eq!(
        natural(0).times(&natural(u128::MAX)).unwrap(),
        Natural::zero()
    );
}

#[test]
fn the_product_of_two_on_many_limbs_is_the_exact_decimal_product() {
    let values = operands();
    for a in &values {
        for b in &values {
            assert_eq!(
                decimal(&a.times(b).unwrap()),
                decimal(a).product(&decimal(b))
            );
        }
    }
}

fn double(result: Result<f64, Refusal>) -> u64 {
    result.expect("the quotient is a double").to_bits()
}

/// `VALUES` and seven integers at or beside a rounding midpoint give `value as f64`, and a left shift by
/// `bits` with an exponent of `-bits` gives the same double.
#[test]
fn the_nearest_double_of_an_integer_is_the_u128_conversion() {
    let ties = [
        (1u128 << 53) + 1,
        (1 << 53) + 3,
        (1 << 54) + 2,
        (1 << 54) + 3,
        (1 << 127) + (1 << 74),
        (1 << 127) + (1 << 74) + 1,
        (1 << 127) + (3 << 74),
    ];
    for value in VALUES.into_iter().chain(ties) {
        let expected = (value as f64).to_bits();
        assert_eq!(double(natural(value).nearest(1, 0)), expected, "{value}");
        for bits in [1, 64, 65, 200, 1000] {
            let carried = natural(value).shifted(bits).unwrap();
            let got = double(carried.nearest(1, -(bits as i64)));
            assert_eq!(got, expected, "{value} << {bits}");
        }
        let above = natural(value)
            .shifted(300)
            .unwrap()
            .sum(&natural(1))
            .unwrap();
        let midpoint = [
            (1u128 << 53) + 1,
            (1 << 53) + 3,
            (1 << 54) + 2,
            (1 << 127) + (1 << 74),
            (1 << 127) + (3 << 74),
        ]
        .contains(&value);
        let rounded = value as f64;
        let beside = if value == 0 {
            2f64.powi(-300).to_bits()
        } else if midpoint && (rounded as u128) < value {
            rounded.to_bits() + 1
        } else {
            rounded.to_bits()
        };
        assert_eq!(
            double(above.nearest(1, -300)),
            beside,
            "{value} and 2^-300 above it"
        );
    }
}

#[test]
fn the_nearest_double_rounds_a_quotient_at_a_tie_to_even_and_beside_one_to_the_nearer() {
    let tie = (1u64 << 53) + 1;
    let exact = natural(u128::from(tie) * 3);
    assert_eq!(double(exact.nearest(3, 0)), (2f64.powi(53)).to_bits());
    let above = exact.sum(&natural(1)).unwrap();
    assert_eq!(double(above.nearest(3, 0)), (2f64.powi(53) + 2.0).to_bits());
    let below = exact.difference(&natural(1)).unwrap();
    assert_eq!(double(below.nearest(3, 0)), (2f64.powi(53)).to_bits());
    let odd = natural(u128::from(tie + 2) * 3);
    assert_eq!(double(odd.nearest(3, 0)), (2f64.powi(53) + 4.0).to_bits());
    assert_eq!(double(natural(1).nearest(3, 0)), (1.0f64 / 3.0).to_bits());
    assert_eq!(double(natural(2).nearest(3, -1)), (1.0f64 / 3.0).to_bits());
    assert_eq!(double(natural(0).nearest(7, 5000)), 0);
}

#[test]
fn the_nearest_double_of_a_subnormal_quotient_keeps_the_least_bit_of_2_to_the_minus_1074() {
    assert_eq!(double(natural(1).nearest(1, -1074)), 1);
    assert_eq!(double(natural(1).nearest(1, -1075)), 0);
    assert_eq!(double(natural(3).nearest(1, -1075)), 2);
    assert_eq!(double(natural(3).nearest(1, -1076)), 1);
    assert_eq!(double(natural(1).nearest(3, -1073)), 1);
    assert_eq!(double(natural(1).nearest(3, -1074)), 0);
    assert_eq!(double(natural(1).nearest(1, -5000)), 0);
    let least_normal = f64::MIN_POSITIVE.to_bits();
    assert_eq!(
        double(natural((1 << 53) - 1).nearest(1, -1075)),
        least_normal
    );
    assert_eq!(
        double(natural((1 << 53) - 3).nearest(1, -1075)),
        least_normal - 2
    );
    assert_eq!(
        double(natural((1 << 52) - 1).nearest(1, -1074)),
        least_normal - 1
    );
}

#[test]
fn a_quotient_that_rounds_to_2_to_the_1024_is_a_fault_and_one_below_is_the_largest_double() {
    let sentence = "the integer's quotient is past the largest double";
    let past = [
        natural(1).nearest(1, 1024),
        natural((1 << 54) - 1).nearest(1, 970),
        natural(((1 << 54) - 1) * 5).nearest(5, 970),
    ];
    for result in past {
        let refusal = result.expect_err("the quotient is past the largest double");
        assert_eq!(refusal.kind(), Kind::Fault);
        assert_eq!(refusal.sentence().clone(), sentence);
    }
    let below = natural((1 << 55) - 3).nearest(1, 969);
    assert_eq!(double(below), f64::MAX.to_bits());
    assert_eq!(
        double(natural(1).nearest(1, 1023)),
        2f64.powi(1023).to_bits()
    );
    let by_zero = natural(1).nearest(0, 0).expect_err("the divisor is 0");
    assert_eq!(
        by_zero.sentence().clone(),
        "the integer's quotient is by zero"
    );
}

/// `against` returns the exact ordering of `value * 2^exponent` relative to
/// `(numerator / divisor) * 2^power` for a positive `divisor`.
fn against(
    value: &Natural,
    exponent: i64,
    numerator: &Natural,
    divisor: u64,
    power: i64,
) -> Ordering {
    let left = value.product(divisor).unwrap();
    let shift = exponent - power;
    if shift >= 0 {
        left.shifted(shift as u64).unwrap().cmp(numerator)
    } else {
        left.cmp(&numerator.shifted(shift.unsigned_abs()).unwrap())
    }
}

/// Sampled numerators of up to five limbs, at powers that put the quotient below 2^999 and into the
/// subnormal range, give a double within half a unit of the exact quotient on both sides, with an even
/// mantissa at a midpoint.
#[test]
fn the_nearest_double_is_within_half_a_unit_of_the_exact_quotient() {
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..4000 {
        let count = 1 + round % 5;
        let numerator = normal((0..count).map(|_| next()).collect());
        let divisor = match round % 3 {
            0 => next() | 1,
            1 => next() >> (next() % 64) | 1,
            _ => 3,
        };
        let length = numerator.limbs.len() as i64 * 64;
        let power = (next() % 2200) as i64 - 1200 - length;
        let got = numerator
            .nearest(divisor, power)
            .expect("a quotient below 2^999 is a double");
        let bits = got.to_bits();
        let field = (bits >> 52) as i64;
        let (mantissa, least) = if field == 0 {
            (bits, -1074)
        } else {
            (bits & ((1 << 52) - 1) | 1 << 52, field - 1075)
        };
        let high = natural(u128::from(2 * mantissa + 1));
        let low = if mantissa == 1 << 52 && field > 1 {
            (natural(u128::from(4 * mantissa - 1)), least - 2)
        } else {
            (
                natural(u128::from((2 * mantissa).saturating_sub(1))),
                least - 1,
            )
        };
        let up = against(&high, least - 1, &numerator, divisor, power);
        let down = against(&low.0, low.1, &numerator, divisor, power);
        let even = mantissa % 2 == 0;
        assert!(
            up == Ordering::Greater || up == Ordering::Equal && even,
            "{numerator:?} / {divisor} * 2^{power} gives {got:e} below half a unit under it"
        );
        assert!(
            down == Ordering::Less || down == Ordering::Equal && even || mantissa == 0,
            "{numerator:?} / {divisor} * 2^{power} gives {got:e} above half a unit over it"
        );
    }
}

#[test]
fn a_quotient_at_half_the_least_subnormal_rounds_to_0_and_one_above_it_to_the_least_subnormal() {
    let half = Natural::from_u64(1).unwrap().shifted(191).unwrap();
    let above = half.sum(&Natural::from_u64(1).unwrap()).unwrap();
    assert_eq!(half.nearest(1, -1266).unwrap().to_bits(), 0);
    assert_eq!(above.nearest(1, -1266).unwrap().to_bits(), 1);
    assert_eq!(half.nearest(1, -1265).unwrap().to_bits(), 1);
}
