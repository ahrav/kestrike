//! Both architectures read each recorded operand, including operands taken from listings for the other architecture.

use super::recorded_support::*;
use super::*;
use crate::json::Value;
use crate::text::Text;

fn operands() -> impl Iterator<Item = (&'static Text, &'static Value)> {
    let data = rows("operands", 441);
    data.iter().map(|r| (text(field(r, "text")), r))
}

#[test]
fn element_sizes() {
    for (s, r) in operands() {
        assert_eq!(element(s), num(field(r, "element")), "{s:?}");
    }
}

#[test]
fn lane_byte_ranges() {
    for (s, r) in operands() {
        outcome(
            lane(s),
            field(r, "lane"),
            |v| {
                optional(v, |v| {
                    let [offset, size] = tuple(v);
                    (num(offset), num(size))
                })
            },
            s,
            Reader::Lane,
        );
    }
}

#[test]
fn register_names_and_widths() {
    for (s, r) in operands() {
        for (i, arch) in ["x86-64", "aarch64"].iter().enumerate() {
            outcome(
                register(arch, s),
                &tuple::<2>(field(r, "register"))[i],
                |v| {
                    optional(v, |v| {
                        let [name, size] = tuple(v);
                        (string(name).into(), num(size))
                    })
                },
                s,
                Reader::Register(arch),
            );
        }
    }
}

#[test]
fn operand_list_boundaries() {
    let check = |s, v| {
        assert_eq!(
            split_operands(s),
            array(v).iter().map(text).cloned().collect::<Vec<_>>(),
            "{s:?}"
        )
    };
    for (s, r) in operands() {
        check(s, field(r, "split"));
    }
    let lists = rows("lists", 342);
    for row in lists {
        let [input, expected] = tuple(row);
        check(text(input), expected);
    }
}

#[test]
fn immediate_values() {
    for (s, r) in operands() {
        outcome(
            immediate(s),
            field(r, "immediate"),
            |v| optional(v, num),
            s,
            Reader::Immediate,
        );
    }
}

#[test]
fn signed_values_and_refusals() {
    for (s, r) in operands() {
        for (i, negative) in [false, true].into_iter().enumerate() {
            outcome(
                signed(s, negative),
                &tuple::<2>(field(r, "signed"))[i],
                num,
                s,
                Reader::Signed(field(r, "immediate"), negative),
            );
        }
    }
}

#[test]
fn unrecognized_architecture_uses_each_readers_default() {
    for r in rows("arch_fallback", 1) {
        let [arch, operand, expected, mem] = tuple(r);
        let arch = string(arch);
        let operand = text(operand);
        let [name, width] = tuple(expected);
        assert_eq!(
            register(arch, operand),
            Ok(Some((string(name).into(), num(width))))
        );
        assert_eq!(Value::Bool(memory(arch, operand)), *mem);
    }
}

#[test]
fn memory_operands() {
    for (s, r) in operands() {
        for (i, arch) in ["x86-64", "aarch64"].iter().enumerate() {
            assert_eq!(
                Value::Bool(memory(arch, s)),
                tuple::<2>(field(r, "memory"))[i],
                "{arch}: {s:?}"
            );
        }
    }
}

fn location(v: &Value) -> Option<Location> {
    optional(v, |v| match array(v) {
        [kind, i, offset] if string(kind) == "arg" => {
            let input = usize::try_from(num(i)).unwrap();
            assert!(input < INPUTS.len());
            Location::Argument {
                input,
                offset: num(offset),
            }
        }
        [kind, n] if string(kind) == "stack" => Location::Stack(num(n)),
        [kind] if string(kind) == "const" => Location::Const,
        [kind] if string(kind) == "selected" => Location::Selected,
        _ => panic!("invalid location: {v:?}"),
    })
}

#[test]
#[should_panic(expected = "invalid location")]
fn a_stack_location_has_only_its_offset() {
    location(&crate::json::parse(r#"["stack",-6,99]"#).unwrap());
}

#[test]
fn location_offsets() {
    let places = rows("locations", 11);
    assert_eq!(
        places
            .iter()
            .filter(|r| matches!(&tuple::<3>(r)[2], Value::Object(_)))
            .count(),
        2
    );
    for row in places {
        let [ptr, disp, expected] = tuple(row);
        outcome(
            locate(location(ptr), num(disp)),
            expected,
            location,
            &Text::from(format!("{row:?}")),
            Reader::Location(ptr, disp),
        );
    }
}
