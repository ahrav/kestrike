use super::*;
use crate::heap::{asked, limited, refusals};
use crate::measurement_frame::numbers_support::word;
use crate::measurement_frame::power_support::{double, hex, rows, sentence};
use crate::measurement_frame::test_support::items;

fn values(row: &crate::json::Value) -> Vec<f64> {
    items(row).iter().map(double).collect()
}

const SQUARE_FAULT: &str = "a deviation's square is past the largest double";
const QUOTIENT_FAULT: &str = "the integer's quotient is past the largest double";
const NEGATIVE_FAULT: &str = "the sum of squared deviations is negative";

#[test]
fn each_recorded_list_gives_the_recorded_median_on_every_host() {
    for entry in rows("median") {
        let [given, expected] = items(entry) else {
            panic!("values and their median, not {entry:?}");
        };
        let got = median(&values(given)).expect("a recorded median");
        assert_eq!(hex(got), hex(double(expected)), "{entry:?}");
    }
}

#[test]
fn each_recorded_list_gives_the_recorded_deviation_on_every_host() {
    let recorded = rows("stdev");
    assert!(
        recorded
            .iter()
            .any(|entry| items(&items(entry)[0]).len() == 4096)
    );
    for entry in recorded {
        let [given, expected] = items(entry) else {
            panic!("values and their deviation, not {entry:?}");
        };
        let got = stdev(&values(given)).expect("a recorded deviation");
        assert_eq!(hex(got), hex(double(expected)), "{entry:?}");
    }
}

#[test]
fn a_square_by_pow_gives_the_recorded_bits_where_the_product_differs() {
    for entry in rows("square") {
        let [x, by_pow, by_product] = items(entry) else {
            panic!("a value and its two squares, not {entry:?}");
        };
        let x = double(x);
        let product = std::hint::black_box(x) * std::hint::black_box(x);
        assert_eq!(hex(product), hex(double(by_product)), "{entry:?}");
        assert_ne!(hex(product), hex(double(by_pow)), "{entry:?}");
        assert_eq!(hex(square(x)), hex(double(by_pow)), "{entry:?}");
        assert_eq!(hex(square(-x)), hex(double(by_pow)), "{entry:?}");
    }
    let x = double(&items(&rows("square")[0])[0]);
    let recorded = rows("stdev")
        .iter()
        .find(|entry| values(&items(entry)[0]) == [0.0, 2.0 * x])
        .expect("the deviation of 0 and twice the input is recorded");
    let expected = double(&items(recorded)[1]);
    assert_eq!(hex(stdev(&[0.0, 2.0 * x]).unwrap()), hex(expected));
    let product = std::hint::black_box(x) * std::hint::black_box(x);
    assert_ne!(hex((2.0 * product).sqrt()), hex(expected));
}

/// Each row names a function of this file or of the power's tests, and its class is the one the script
/// raises for its operands; a row of any other name fails the case.
#[test]
fn each_input_on_which_the_script_raises_is_a_fault() {
    let mut seen = 0;
    for entry in rows("raises") {
        let [name, arguments, class] = items(entry) else {
            panic!("a function, its arguments and a class, not {entry:?}");
        };
        let given = || values(arguments);
        let (fault, expected, raised) = match word(name) {
            "median" => (
                sentence(median(&given())),
                "the median takes at least one value",
                "StatisticsError",
            ),
            "stdev" => {
                let (expected, raised) = match given().first().map(|x| hex(*x)).as_deref() {
                    None | Some("3ff0000000000000") => {
                        ("the deviation takes at least two values", "StatisticsError")
                    }
                    Some("5fef06d5a4bf631f") => (QUOTIENT_FAULT, "OverflowError"),
                    Some("0000000000000000") => (NEGATIVE_FAULT, "AssertionError"),
                    Some(_) => (SQUARE_FAULT, "OverflowError"),
                };
                (sentence(stdev(&given())), expected, raised)
            }
            "sign_power" | "floor_powers" | "pilot_floor" | "lgamma" => continue,
            _ => panic!("a row of a known function, not {entry:?}"),
        };
        assert_eq!(fault, expected, "{entry:?}");
        assert_eq!(word(class), raised, "{entry:?}");
        seen += 1;
    }
    assert_eq!(seen, 7);
}

#[test]
fn a_nan_median_value_and_a_nonfinite_deviation_value_are_faults_where_the_interpreter_gives_a_value()
 {
    let mut seen = 0;
    for entry in rows("differences") {
        let [name, arguments, value] = items(entry) else {
            panic!("a function, its arguments and the interpreter's value, not {entry:?}");
        };
        let value = double(value);
        let (fault, expected) = match word(name) {
            "median" => {
                assert!(value.is_finite(), "{entry:?}");
                (
                    sentence(median(&values(arguments))),
                    "a value of the median is NaN",
                )
            }
            "stdev" => {
                assert!(value.is_nan(), "{entry:?}");
                (
                    sentence(stdev(&values(arguments))),
                    "a value of the deviation is no finite number",
                )
            }
            "lgamma" => continue,
            _ => panic!("a row of a known function, not {entry:?}"),
        };
        assert_eq!(fault, expected, "{entry:?}");
        seen += 1;
    }
    assert_eq!(seen, 3);
}

#[test]
fn a_median_of_no_value_is_a_fault_and_of_one_is_that_value() {
    assert_eq!(sentence(median(&[])), "the median takes at least one value");
    assert_eq!(hex(median(&[-0.0]).unwrap()), hex(-0.0));
}

#[test]
fn a_nan_among_the_medians_values_is_a_fault() {
    for given in [[f64::NAN, 1.0, 2.0], [1.0, 2.0, f64::NAN]] {
        assert_eq!(sentence(median(&given)), "a value of the median is NaN");
    }
    assert_eq!(median(&[f64::INFINITY, 1.0, 2.0]).unwrap(), 2.0);
}

#[test]
fn a_deviation_of_fewer_than_two_values_is_a_fault() {
    for given in [&[][..], &[1.0][..]] {
        assert_eq!(
            sentence(stdev(given)),
            "the deviation takes at least two values"
        );
    }
    assert_eq!(stdev(&[1.0, 1.0]).unwrap(), 0.0);
}

#[test]
fn a_value_of_the_deviation_that_is_no_finite_number_is_a_fault() {
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(
            sentence(stdev(&[bad, 1.0])),
            "a value of the deviation is no finite number"
        );
    }
    assert!(
        stdev(&[f64::MAX, 1.0]).is_err_and(
            |fault| fault.to_string() == "a deviation's square is past the largest double"
        )
    );
}

#[test]
fn a_deviation_whose_square_is_past_the_largest_double_is_a_fault() {
    assert_eq!(
        sentence(stdev(&[1e155, -1e155])),
        "a deviation's square is past the largest double"
    );
    assert!(stdev(&[1e153, -1e153]).unwrap().is_finite());
}

#[test]
fn a_variance_past_the_largest_double_is_a_fault() {
    assert_eq!(
        sentence(stdev(&[1.3e154, -1.3e154])),
        "the integer's quotient is past the largest double"
    );
    assert!(stdev(&[9e153, -9e153]).unwrap().is_finite());
}

fn natural(value: u64) -> Natural {
    Natural::from_u64(value).unwrap()
}

#[test]
fn a_negative_sum_of_squared_deviations_is_a_fault() {
    assert_eq!(sentence(stdev(&[0.0, f64::from_bits(1)])), NEGATIVE_FAULT);
    assert_eq!(hex(stdev(&[0.0, f64::from_bits(2)]).unwrap()), hex(0.0));
    assert_eq!(
        sentence(variance(&Natural::zero(), &natural(1), 2, 2)),
        NEGATIVE_FAULT
    );
    assert_eq!(
        variance(&Natural::zero(), &Natural::zero(), 2, 2).unwrap(),
        0.0
    );
    let u = natural(1).shifted(538).unwrap();
    assert_eq!(sentence(variance(&natural(1), &u, 2, 2)), NEGATIVE_FAULT);
    assert!(variance(&natural(1), &natural(1).shifted(537).unwrap(), 2, 2).is_ok());
}

#[test]
fn a_count_whose_product_with_the_count_below_passes_2_to_the_64_is_a_fault() {
    let last = 1u64 << 32;
    assert_eq!(divisor(last).unwrap(), last * (last - 1));
    assert_eq!(
        sentence(divisor(last + 1)),
        "the deviation's count of values exceeds 2^32"
    );
}

#[test]
fn the_median_asks_the_allocator_for_one_index_buffer_alone() {
    let given: Vec<f64> = (0..4096u32)
        .map(|i| f64::from(i.wrapping_mul(2_654_435_761) % 4096))
        .collect();
    let (got, bytes) = asked(|| median(&given));
    assert_eq!(got.unwrap(), 2047.5);
    assert_eq!(bytes, given.len() * std::mem::size_of::<usize>());
}

/// Where the allocator refuses the room for the median's index buffer and grants the sentence, the
/// median is a fault that names the copy and answers for the refused reservation: thirty-two
/// values take 128 bytes of indexes or more, which a limit of 64 bytes refuses, and the sentence
/// takes 57. Where
/// the limit refuses every request, the median is the marked fault: it makes two requests, for the
/// buffer and for the first bytes of the fault's sentence, and the limit refuses both.
#[test]
fn a_median_whose_buffer_and_sentence_find_no_room_is_the_marked_fault() {
    let given = [1.0; 32];
    let worded = limited(64, || median(&given)).expect_err("the buffer finds no room");
    assert_eq!(
        (worded.found_no_room(), worded.to_string()),
        (
            true,
            "the median's copy exceeds the memory the allocator grants".to_owned()
        )
    );
    let (got, asks) = limited(0, || refusals(|| median(&given)));
    assert_eq!(got, Err(Refusal::unfit()));
    assert_eq!(asks, 2, "requests the limit refused");
}
