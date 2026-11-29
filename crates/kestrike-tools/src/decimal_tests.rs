//! The product and the floor quotient of two decimals, each against the value of Python's `Fraction`
//! expression written beside it, over the decimal values of JSON numbers.

use super::Decimal;
use crate::gameday::exact;
use crate::json::parse_strict;

fn number(token: &str) -> Decimal {
    let value = parse_strict(token).unwrap_or_else(|error| panic!("{token}: {error}"));
    exact(&value).unwrap_or_else(|| panic!("{token} is a finite number"))
}

fn floor(dividend: &str, divisor: &str) -> String {
    number(dividend)
        .floor_quotient(&number(divisor))
        .whole_digits()
        .expect("a floor quotient is a whole number")
}

#[test]
fn a_product_is_exact_with_the_sign_of_its_factors() {
    // Fraction(0) * Fraction("1.5") == 0
    assert!(number("0").product(&number("1.5")).is_zero());
    assert!(number("-2.5").product(&number("0")).is_zero());
    // Fraction("-2.5") * 4 == -10
    assert_eq!(number("-2.5").product(&number("4")), number("-10"));
    // Fraction("-1.5") * Fraction("-0.25") == Fraction(3, 8)
    assert_eq!(number("-1.5").product(&number("-0.25")), number("0.375"));
    // 999 * 999 == 998001, a carry out of each row
    assert_eq!(number("999").product(&number("999")), number("998001"));
    // (10 ** 200 + 1) * (10 ** 150 - 1) == 10 ** 350 + 10 ** 150 - 10 ** 200 - 1
    let (a, b) = (format!("1{}1", "0".repeat(199)), "9".repeat(150));
    let power = |zeros: usize| number(&format!("1{}", "0".repeat(zeros)));
    let sum = &(&power(350) + &power(150)) - &(&power(200) + &number("1"));
    assert_eq!(number(&a).product(&number(&b)), sum);
    // Fraction("1e-310") * Fraction("-3e-310") // (Fraction("1e-310") ** 2) == -3
    let tiny = number("1e-310");
    let product = tiny.product(&number("-3e-310"));
    assert!(product < number("0"));
    assert_eq!(product.floor_quotient(&tiny.product(&tiny)), number("-3"));
    // Fraction("1e-310") * Fraction("-3e-310") == Fraction("-3e-620"), below the doubles' range
    assert_eq!(
        product,
        Decimal::literal("-3e-620").expect("a decimal literal")
    );
    // Fraction("1e-310") * Fraction("-3e-310") // (Fraction("1e-310") * Fraction("-1e-310")) == 3
    let negative = tiny.product(&number("-1e-310"));
    assert_eq!(product.floor_quotient(&negative), number("3"));
}

#[test]
fn a_floor_quotient_rounds_toward_minus_infinity() {
    let cases = [
        // Fraction(0) // 3 == 0
        ("0", "3", "0"),
        // Fraction(7) // 2 == 3
        ("7", "2", "3"),
        // Fraction(-7) // 2 == -4
        ("-7", "2", "-4"),
        // Fraction(-6) // 2 == -3
        ("-6", "2", "-3"),
        // Fraction(7) // -2 == -4
        ("7", "-2", "-4"),
        // Fraction(-7) // -2 == 3
        ("-7", "-2", "3"),
        // Fraction("0.3") // Fraction("0.1") == 3, where the doubles give 0.3 // 0.1 == 2.0
        ("0.3", "0.1", "3"),
        // Fraction("-0.05") // 10 == -1
        ("-0.05", "10", "-1"),
        // Fraction(1000) // 37 == 27
        ("1000", "37", "27"),
        // Fraction(-1000) // 37 == -28
        ("-1000", "37", "-28"),
        // Fraction("12.345") // Fraction("-0.37") == -34
        ("12.345", "-0.37", "-34"),
        // Fraction("98765.4321") // Fraction("1.2345") == 80004
        ("98765.4321", "1.2345", "80004"),
    ];
    for (dividend, divisor, quotient) in cases {
        assert_eq!(
            floor(dividend, divisor),
            quotient,
            "{dividend} // {divisor}"
        );
    }
}

#[test]
fn a_floor_quotient_has_every_digit_past_three_hundred() {
    // Fraction("1e10") // Fraction("1e-300") == 10 ** 310
    assert_eq!(floor("1e10", "1e-300"), format!("1{}", "0".repeat(310)));
    // Fraction("-1e10") // Fraction("3e-300") == -(10 ** 310 // 3) - 1
    assert_eq!(floor("-1e10", "3e-300"), format!("-{}4", "3".repeat(309)));
    // 10 ** 400 // 7, the 400 digits of 142857 repeated
    let quotient = floor(&format!("1{}", "0".repeat(400)), "7");
    assert_eq!(quotient, format!("{}1428", "142857".repeat(66)));
    // (10 ** 400 - 1) // (10 ** 200 + 1) == 10 ** 200 - 1, a divisor of 201 digits with no remainder
    let (nines, divisor) = ("9".repeat(400), format!("1{}1", "0".repeat(199)));
    assert_eq!(floor(&nines, &divisor), "9".repeat(200));
    // -(10 ** 400) // (10 ** 200 + 1) == -(10 ** 200), a remainder rounded away from zero
    let power = format!("-1{}", "0".repeat(400));
    assert_eq!(floor(&power, &divisor), format!("-1{}", "0".repeat(200)));
}

#[test]
#[should_panic(expected = "a floor quotient needs a nonzero divisor")]
fn a_floor_quotient_by_zero_panics() {
    number("1").floor_quotient(&number("0"));
}

/// Squaring 1e-300 doubles its exponent each time: the 54th square, 1e-(300 * 2 ** 54), still has an
/// exponent that fits an `i64`, and the 55th square's exponent sum does not.
#[test]
#[should_panic(expected = "a product's exponent fits an i64")]
fn a_product_whose_exponent_passes_an_i64_panics() {
    let mut square = number("1e-300");
    for _ in 0..55 {
        square = square.product(&square);
    }
}

/// The decimal `mantissa * 10 ** exponent`, written as a JSON number.
fn scaled(mantissa: i128, exponent: i32) -> Decimal {
    number(&format!("{mantissa}e{exponent}"))
}

/// Over every small dividend and nonzero divisor at exponents from -2 to 2, the product and the floor
/// quotient agree with `i128` arithmetic on the operands brought to the common exponent -2.
#[test]
fn the_product_and_the_floor_quotient_agree_with_whole_arithmetic_at_each_exponent() {
    let common = |mantissa: i128, exponent: i32| mantissa * 10_i128.pow((exponent + 2) as u32);
    for a in -30_i128..=30 {
        for b in (-12_i128..=12).filter(|b| *b != 0) {
            for (ea, eb) in [(-2, 0), (0, -2), (-1, 1), (2, -2), (1, 1), (-2, -2)] {
                let (x, y) = (scaled(a, ea), scaled(b, eb));
                let (wx, wy) = (common(a, ea), common(b, eb));
                assert_eq!(x.product(&y), scaled(wx * wy, -4), "{a}e{ea} * {b}e{eb}");
                let rounded = wx % wy != 0 && (wx < 0) != (wy < 0);
                let quotient = wx / wy - i128::from(rounded);
                assert_eq!(
                    x.floor_quotient(&y),
                    scaled(quotient, 0),
                    "{a}e{ea} // {b}e{eb}"
                );
            }
        }
    }
}
