//! A difference belongs to one reader: its witness is the count, literal or offset used by that operation.

use super::recorded_support::{array, field, integer, num, string, tuple};
use crate::classes::compiled;
use crate::json::{Integer, MAX_INTEGER_DIGITS, Value};
use crate::python::{DIGIT, ascii_digits};
use crate::text::{Text, strip_str};
use regex::Regex;
use std::sync::LazyLock;

pub(super) enum Reader<'a> {
    Lane,
    Register(&'a str),
    Immediate,
    Signed(&'a Value, bool),
    Location(&'a Value, &'a Value),
}

impl Reader<'_> {
    fn vector(&self, input: &Text) -> (String, String, usize) {
        static LANE: LazyLock<Regex> =
            LazyLock::new(|| compiled(&format!(r"\Av({0}+)\.([bhsd])\[({0}+)\]\z", *DIGIT)));
        static SHAPE: LazyLock<Regex> =
            LazyLock::new(|| compiled(&format!(r"\Av({0}+)\.({0}+)([bhsd])\z", *DIGIT)));
        let operand = strip_str(input.to_str().unwrap()).to_ascii_lowercase();
        let (c, count, unit) = match self {
            Self::Lane => (LANE.captures(&operand).expect("lane witness"), 3, 2),
            Self::Register(arch) if *arch != "x86-64" => (
                SHAPE
                    .captures(&operand)
                    .expect("vector arrangement witness"),
                2,
                3,
            ),
            _ => panic!("only a lane or vector arrangement has a count witness"),
        };
        let size = match &c[unit] {
            "b" => 1,
            "h" => 2,
            "s" => 4,
            "d" => 8,
            _ => unreachable!(),
        };
        (format!("v{}", &c[1]), ascii_digits(&c[count]), size)
    }

    pub(super) fn check_raise(&self, input: &Text) {
        assert!(
            self.vector(input).1.len() > MAX_INTEGER_DIGITS,
            "raise requires an over-limit count"
        );
    }

    pub(super) fn range(&self, input: &Text, python: &Value) -> bool {
        let n = match self {
            Self::Immediate => integer(python),
            Self::Signed(literal, negative) => {
                let lit = integer(if matches!(literal, Value::Object(_)) {
                    field(literal, "python")
                } else {
                    literal
                });
                let result = integer(python);
                if *negative {
                    assert_eq!(Integer::sum([lit, result]).unwrap(), 0u64.into());
                } else {
                    assert_eq!(lit, result);
                }
                if lit.to_string().parse::<i128>().is_err() {
                    return true;
                }
                result
            }
            Self::Lane | Self::Register(_) => {
                let (name, digits, size) = self.vector(input);
                assert!(digits.len() <= MAX_INTEGER_DIGITS);
                let count = Integer::from_digits(false, &digits).unwrap();
                let [first, second] = tuple(python);
                let scaled = match self {
                    Self::Lane => {
                        assert_eq!(num(second), size as i128);
                        integer(first)
                    }
                    _ => {
                        assert_eq!(string(first), name);
                        integer(second)
                    }
                };
                assert_eq!(
                    *scaled,
                    Integer::sum(std::iter::repeat_n(&count, size)).unwrap()
                );
                scaled
            }
            Self::Location(pointer, disp) => {
                let (offset, result) = match (array(pointer), array(python)) {
                    ([a, i, x], [b, j, y]) if string(a) == "arg" => {
                        assert_eq!(a, b);
                        assert_eq!(i, j);
                        assert!(matches!(num(i), 0 | 1));
                        (x, y)
                    }
                    ([a, x], [b, y]) if string(a) == "stack" => {
                        assert_eq!(a, b);
                        (x, y)
                    }
                    _ => panic!("location witness must preserve the pointer shape"),
                };
                let sum = Integer::sum([integer(offset), integer(disp)]).unwrap();
                assert_eq!(integer(result), &sum);
                integer(result)
            }
        };
        n.to_string().parse::<i128>().is_err()
    }
}
