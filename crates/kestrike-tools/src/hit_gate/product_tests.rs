//! The product of a decimal and a whole number against its exact value, each recorded from Python's
//! `Fraction(str(x)) * n` under Python 3.9.25 (`python3 -I`).

use crate::decimal::Decimal;

fn decimal(value: f64) -> Decimal {
    Decimal::from_float(value).expect("a finite float")
}

/// A whole product's digits, a product with a fraction against the decimal of its float's shortest form
/// (which Python's `repr` of that fraction's float spells exactly), and a zero factor or operand giving
/// zero with no sign.
#[test]
fn a_product_by_a_whole_number_is_exact() {
    let whole: [(f64, u32, &str); 7] = [
        (0.05, 1000, "50"),
        (0.2, 1000, "200"),
        (1.0, 1000, "1000"),
        (-2.5, 4, "-10"),
        (0.0, 7, "0"),
        (1.5, 0, "0"),
        (-2.5, 0, "0"),
    ];
    for (value, factor, expected) in whole {
        let product = &decimal(value) * factor;
        assert_eq!(
            product.whole_digits().as_deref(),
            Some(expected),
            "{value} * {factor}"
        );
        if expected == "0" {
            assert_eq!(product, decimal(0.0), "{value} * {factor} has no sign");
        }
    }
    let largest = &decimal(f64::MAX) * u32::MAX;
    let digits = largest.whole_digits().expect("the product is whole");
    assert_eq!(digits.len(), 318);
    assert!(digits.starts_with("77210332206796702594650315"), "{digits}");
    assert!(digits[26..].bytes().all(|digit| digit == b'0'), "{digits}");
    let fractional: [(f64, u32, f64); 3] = [
        (0.0001, 3, 0.0003),
        (123.456, u32::MAX, 530_239_482_371.52),
        (5e-324, 10, 5e-323),
    ];
    for (value, factor, expected) in fractional {
        assert_eq!(
            &decimal(value) * factor,
            decimal(expected),
            "{value} * {factor}"
        );
    }
    let product = &decimal(1.000_000_000_000_000_2) * 11;
    assert_eq!(&product - &decimal(11.0), decimal(2.2e-15));
    assert_ne!(product, decimal(11.000_000_000_000_002));
}
