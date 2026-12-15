//! Each recorded row holds a listing, its architecture and its declared callees with the walk's
//! judgment or refusal sentence. A row can supply the listing as a committed fixture's name.

use std::fs;
use std::path::Path;
use std::rc::Rc;
use std::sync::LazyLock;

use super::End;
use super::recorded_support::{object, text};
use super::walk::judge_extent;
use crate::json::{self, Value};
use crate::text::Text;

const SOURCE: &str = include_str!("walk_recorded.json");
static RECORD: LazyLock<Value> = LazyLock::new(|| json::parse_unique(SOURCE).unwrap());

pub(super) fn fixture(name: &str) -> Text {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/tag-compare/fixtures")
        .join(format!("{name}.txt"));
    Text::from(fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}")))
}

fn callees(value: &Value) -> Rc<[(Text, usize)]> {
    let Value::Array(pairs) = value else {
        panic!("a list of callees: {value:?}")
    };
    pairs
        .iter()
        .map(|pair| {
            let Value::Array(pair) = pair else {
                panic!("a pair: {pair:?}")
            };
            let count = match &pair[1] {
                Value::Bool(flag) => usize::from(*flag),
                Value::Integer(count) => count.to_string().parse().unwrap(),
                other => panic!("a count: {other:?}"),
            };
            (text(&pair[0]).clone(), count)
        })
        .collect()
}

fn reason(end: &End) -> String {
    match end {
        End::Refused(sentence) => sentence.to_string(),
        End::Raised { class, statement } if statement.is_empty() => format!("{class:?}"),
        End::Raised { statement, .. } => statement.clone(),
    }
}

#[test]
fn every_recorded_listing_gets_its_recorded_judgment() {
    let head = object(object(&RECORD).get("recorded").unwrap());
    let Some(Value::Array(rows)) = object(&RECORD).get("rows") else {
        panic!("the record holds rows")
    };
    assert_eq!(head.get("rows"), Some(&Value::Integer(rows.len().into())));
    assert!(rows.len() >= 180, "{} rows", rows.len());
    for (at, row) in rows.iter().enumerate() {
        let row = object(row);
        let arch = match text(row.get("arch").unwrap()).to_str().unwrap() {
            "x86-64" => "x86-64",
            "aarch64" => "aarch64",
            other => panic!("row {at}: architecture {other}"),
        };
        let listing = match (row.get("fixture"), row.get("text")) {
            (Some(name), None) => fixture(text(name).to_str().unwrap()),
            (None, Some(listing)) => text(listing).clone(),
            _ => panic!("row {at} names a fixture or a text"),
        };
        let judged = judge_extent(arch, &listing, &callees(row.get("callees").unwrap()));
        match (row.get("judged"), row.get("refused")) {
            (Some(expected), None) => assert_eq!(
                json::indented_by_nonfinite(&Value::Object(judged.unwrap()), 2),
                json::indented_by_nonfinite(expected, 2),
                "row {at}: {listing}"
            ),
            (None, Some(sentence)) => assert_eq!(
                judged.as_ref().map_err(reason).err().as_deref(),
                text(sentence).to_str(),
                "row {at}: {listing}"
            ),
            _ => panic!("row {at} holds a judgment or a refusal"),
        }
    }
}

#[test]
fn a_listing_with_a_lone_surrogate_is_refused_by_the_walk() {
    let mut codes: Vec<u32> = " 0:      \tret".chars().map(u32::from).collect();
    codes.push(0xD800);
    let listing = Text::from_code_points(codes).unwrap();
    let judged = judge_extent("aarch64", &listing, &Rc::from(Vec::new()));
    assert_eq!(
        judged.as_ref().map_err(reason).err().as_deref(),
        Some("a disassembly that holds a lone surrogate")
    );
}

#[test]
fn an_aarch64_dup_past_the_list_bound_is_refused_with_the_range_sentence() {
    let range = Some("an integer outside the range the tool computes on");
    for (instruction, lanes, refused) in [
        ("dup", "18446744073709551616", true),
        ("dup", "65537", true),
        ("dup", "65536", false),
        ("orr", "65537", true),
        ("orr", "65536", false),
    ] {
        let operand = if instruction == "dup" { "w8" } else { "#0x1" };
        let listing = Text::from(format!(
            " 0:      \t{instruction}\tv0.{lanes}b, {operand}\n 4:      \tret\n"
        ));
        let judged = judge_extent("aarch64", &listing, &Rc::from(Vec::new()));
        let sentence = judged.as_ref().map_err(reason).err();
        if refused {
            assert_eq!(sentence.as_deref(), range, "{instruction} {lanes}");
        } else if instruction == "dup" {
            assert!(judged.is_ok(), "{instruction} {lanes}: {sentence:?}");
        } else {
            assert_eq!(sentence.as_deref(), Some("list index out of range"));
        }
    }
}

#[test]
fn a_forward_jump_to_an_earlier_row_is_refused() {
    let listing = Text::from(" 4:      \tnop\n 0:      \tb\t0x4 <f+0x4>\n");
    let judged = judge_extent("aarch64", &listing, &Rc::from(Vec::new()));
    assert_eq!(
        judged.as_ref().map_err(reason).err().as_deref(),
        Some("a branch at 0x0 to 0x4, which an earlier row of the listing starts")
    );
}

#[test]
fn a_list_count_below_the_signed_64_bit_minimum_raises_overflow_error() {
    let listing = Text::from(" 0:\tmov\tv0.1180591620717411303424b, v1.16b\n 4:\tret\n");
    assert_eq!(
        judge_extent("aarch64", &listing, &Rc::from(Vec::new())).err(),
        Some(End::Raised {
            class: super::Class::OverflowError,
            statement: "cannot fit 'int' into an index-sized integer".into(),
        })
    );
}

#[test]
fn a_register_write_past_the_longest_list_is_refused() {
    let mut machine = super::machine::Machine::new("aarch64", Rc::from(Vec::new()));
    let longest = super::machine::LONGEST as usize;
    let fits = vec![super::NONE; longest];
    let over = vec![super::NONE; longest + 1];
    assert_eq!(
        machine.write(&Text::from(format!("v0.{longest}b")), &fits),
        Ok(())
    );
    assert_eq!(
        machine.write(&Text::from(format!("v1.{}b", longest + 1)), &over),
        Err(End::range())
    );
}

#[test]
fn an_unmodeled_destination_escapes_a_code_point_unicode_13_leaves_unassigned() {
    let mut machine = super::machine::Machine::new("aarch64", Rc::from(Vec::new()));
    assert_eq!(
        machine.write(&Text::from("\u{378}"), &[]),
        Err(End::Refused("an unmodeled destination '\\u0378'".into()))
    );
}

#[test]
fn an_address_operand_that_holds_a_lone_surrogate_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let machine = super::machine::Machine::new("aarch64", Rc::from(Vec::new()));
    let operand = Text::from_os(std::ffi::OsStr::from_bytes(b"[x0, \xff]"));
    assert_eq!(
        machine.address(&operand).err(),
        Some(End::Refused(
            "a disassembly that holds a lone surrogate".into()
        ))
    );
}
