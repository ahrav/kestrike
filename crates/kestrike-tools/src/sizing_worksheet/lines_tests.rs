use super::{Lines, input_lines};
use crate::text::Text;

fn lines(pairs: &[(&str, u64)]) -> Lines {
    pairs
        .iter()
        .map(|(name, line)| (Text::from(*name), *line))
        .collect()
}

#[test]
fn each_input_takes_the_line_its_entry_starts_on() {
    let text = "{\n \"record\": \"sizing\",\n \"inputs\": {\n  \"a\": {\"unit\": \"s\"},\n\n  \"b\":\n   {\"unit\": \"ms\"}, \"c\": 1\n },\n \"rows\": {\"a\": {}}\n}\n";
    assert_eq!(
        input_lines(text.as_bytes()),
        lines(&[("a", 4), ("b", 7), ("c", 7)])
    );
}

#[test]
fn a_byte_order_mark_and_a_carriage_return_start_no_line() {
    let text = "\u{feff}{\"inputs\":\r{\"a\": 1,\r\n\"b\": 2}}";
    assert_eq!(input_lines(text.as_bytes()), lines(&[("a", 1), ("b", 2)]));
}

#[test]
fn the_last_inputs_member_and_the_last_entry_of_a_name_give_the_lines() {
    let text = "{\"inputs\": {\"a\": 1},\n\"inputs\": {\"a\": 2,\n\"b\": 3,\n\"a\": 4}}";
    assert_eq!(input_lines(text.as_bytes()), lines(&[("a", 4), ("b", 3)]));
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
        "{\"inputs\": 3}",
    ] {
        assert_eq!(input_lines(text.as_bytes()), Lines::new(), "{text:?}");
    }
    assert_eq!(input_lines(b"{\"inputs\": {\"a\": \xff}}"), Lines::new());
}
