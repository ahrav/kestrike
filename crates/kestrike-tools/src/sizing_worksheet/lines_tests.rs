use super::{Lines, input_lines};
use crate::heap::limited;
use crate::hit_gate::Refusal;
use crate::hit_gate::test_support::{UNFIT_LIMIT, padded};
use crate::sizing_worksheet::spans::members;
use crate::text::Text;

fn lines(pairs: &[(&str, u64)]) -> Lines {
    pairs
        .iter()
        .map(|(name, line)| (Text::from(*name), *line))
        .collect()
}

fn placed(data: &[u8]) -> Lines {
    input_lines(data).expect("the walk's reservations fit")
}

#[test]
fn each_input_takes_the_line_its_entry_starts_on() {
    let text = "{\n \"record\": \"sizing\",\n \"inputs\": {\n  \"a\": {\"unit\": \"s\"},\n\n  \"b\":\n   {\"unit\": \"ms\"}, \"c\": 1\n },\n \"rows\": {\"a\": {}}\n}\n";
    assert_eq!(
        placed(text.as_bytes()),
        lines(&[("a", 4), ("b", 7), ("c", 7)])
    );
}

#[test]
fn a_byte_order_mark_and_a_carriage_return_start_no_line() {
    let text = "\u{feff}{\"inputs\":\r{\"a\": 1,\r\n\"b\": 2}}";
    assert_eq!(placed(text.as_bytes()), lines(&[("a", 1), ("b", 2)]));
}

#[test]
fn the_last_inputs_member_and_the_last_entry_of_a_name_give_the_lines() {
    let text = "{\"inputs\": {\"a\": 1},\n\"inputs\": {\"a\": 2,\n\"b\": 3,\n\"a\": 4}}";
    assert_eq!(placed(text.as_bytes()), lines(&[("a", 4), ("b", 3)]));
}

#[test]
fn a_text_with_no_inputs_object_gives_no_line() {
    for text in [
        "",
        "   ",
        "[]",
        "{\"rows\": {}}",
        "{\"inputs\": []}",
        "{\"inputs\": {\"a\": 1}",
        "{\"inputs\": {\"a\": 1,}}",
        "{\"inputs\": 3}",
    ] {
        assert_eq!(input_lines(text.as_bytes()), Ok(Lines::new()), "{text:?}");
    }
    assert_eq!(
        input_lines(b"{\"inputs\": {\"a\": \xff}}"),
        Ok(Lines::new())
    );
}

#[test]
fn a_member_whose_value_finds_no_room_is_returned_as_unfit() {
    let sheet = "{\"inputs\": {\"a\": 1,\n\"b\": 2}}";
    let fitting = limited(UNFIT_LIMIT, || input_lines(sheet.as_bytes()));
    assert_eq!(fitting, Ok(lines(&[("a", 1), ("b", 2)])));
    for (name, text) in [
        ("a member of the top object", padded(sheet, "padding")),
        (
            "an entry of the inputs",
            format!("{{\"inputs\": {}}}", padded("{\"a\": 1}", "padding")),
        ),
    ] {
        let refused = limited(UNFIT_LIMIT, || input_lines(text.as_bytes()));
        assert!(
            refused.as_ref().is_err_and(Refusal::is_unfit),
            "{name}: {refused:?}"
        );
        let read = placed(text.as_bytes());
        assert_eq!(read.get(&Text::from("a")), Some(&1), "{name}");
    }
}

#[test]
fn an_inputs_object_whose_pairs_find_no_room_is_returned_as_unfit_behind_a_top_walk_that_fits() {
    const LIMIT: usize = 64 << 10;
    let repeated = "\"a\": 1,\n".repeat(1_500);
    let inner = format!("{{{repeated}\"b\": 2}}");
    let text = format!("{{\"inputs\": {inner}}}");
    let top = limited(LIMIT, || members(&text, 0));
    assert_eq!(
        top.map(|spans| spans.map(|spans| spans.len())),
        Ok(Some(1)),
        "the top object's walk fits under the limit"
    );
    let refused = limited(LIMIT, || input_lines(text.as_bytes()));
    assert!(
        refused.as_ref().is_err_and(Refusal::is_unfit),
        "{refused:?}"
    );
    assert_eq!(
        placed(text.as_bytes()),
        lines(&[("a", 1_500), ("b", 1_501)]),
        "the last entry of a repeated name gives its line"
    );
}
