//! Both architectures read each recorded operand, including operands taken from listings for the other architecture.

use super::recorded_support::*;
use super::*;
use crate::json::Value;
use crate::text::Text;

fn operands() -> impl Iterator<Item = (&'static Text, &'static Value)> {
    let data = rows("operands");
    assert_eq!(data.len(), 417);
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
            |v| optional(v, |v| (num(&array(v)[0]), num(&array(v)[1]))),
            s,
        );
    }
}

#[test]
fn register_names_and_widths() {
    for (s, r) in operands() {
        for (i, arch) in ["x86-64", "aarch64"].iter().enumerate() {
            outcome(
                register(arch, s),
                &array(field(r, "register"))[i],
                |v| optional(v, |v| (string(&array(v)[0]).into(), num(&array(v)[1]))),
                s,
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
    let lists = rows("lists");
    assert_eq!(lists.len(), 384);
    for row in lists {
        let a = array(row);
        check(text(&a[0]), &a[1]);
    }
}

#[test]
fn immediate_values() {
    for (s, r) in operands() {
        outcome(immediate(s), field(r, "immediate"), |v| optional(v, num), s);
    }
}

#[test]
fn signed_values_and_refusals() {
    for (s, r) in operands() {
        for (i, negative) in [false, true].into_iter().enumerate() {
            outcome(signed(s, negative), &array(field(r, "signed"))[i], num, s);
        }
    }
}

#[test]
fn memory_operands() {
    for (s, r) in operands() {
        for (i, arch) in ["x86-64", "aarch64"].iter().enumerate() {
            assert_eq!(
                Value::Bool(memory(arch, s)),
                array(field(r, "memory"))[i],
                "{arch}: {s:?}"
            );
        }
    }
}

fn location(v: &Value) -> Option<Location> {
    optional(v, |v| {
        let a = array(v);
        match string(&a[0]) {
            "arg" => Location::Argument {
                input: num(&a[1]).try_into().unwrap(),
                offset: num(&a[2]),
            },
            "stack" => Location::Stack(num(&a[1])),
            "const" => Location::Const,
            "selected" => Location::Selected,
            kind => panic!("unknown location: {kind}"),
        }
    })
}

#[test]
fn location_offsets() {
    for row in rows("locations") {
        let a = array(row);
        outcome(
            locate(location(&a[0]), num(&a[1])),
            &a[2],
            location,
            &Text::from(format!("{row:?}")),
        );
    }
}
