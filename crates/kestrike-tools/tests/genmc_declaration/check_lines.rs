use kestrike_tools::genmc::case::check_line;
use kestrike_tools::python::str_of;
use kestrike_tools::text::Text;

use super::{EXPECTED, ROOT, array, joined, member, members, object, package, read_repo, string};

/// `falsifier_line` is the line of the `check!(` that carries the `check`th declared message of the
/// case `case`: the nearest line at or above the first line that holds the message as a C string
/// literal, with the kernel's lines split as Python's `str.splitlines` splits them.
fn falsifier_line(case: &str, check: usize) -> usize {
    let declared = member(member(&EXPECTED, "cases"), case);
    let file = joined(package(), string(member(declared, "file")));
    let source = Text::from(read_repo(&file)).splitlines();
    let message = str_of(&array(member(declared, "checks"))[check]);
    let mut quoted = Text::from("c\"");
    quoted.push_text(&message);
    quoted.push_str("\"");
    let at = source
        .iter()
        .position(|line| line.contains(&quoted))
        .unwrap_or_else(|| panic!("{case}: no line holds {message}"));
    let call = Text::from("check!(");
    (0..=at)
        .rev()
        .find(|&index| source[index].contains(&call))
        .map(|index| index + 1)
        .unwrap_or_else(|| panic!("{case}: no check!( at or above line {}", at + 1))
}

#[test]
fn every_declared_check_is_one_live_invocation_of_its_kernel() {
    let mut visited = 0;
    for (name, declared) in members(member(&EXPECTED, "cases")) {
        let checks = object(declared).get("checks").map_or(&[][..], array);
        for (index, message) in checks.iter().enumerate() {
            visited += 1;
            assert_eq!(
                check_line(&ROOT, declared, message).expect("the check has one line"),
                falsifier_line(name, index),
                "{name}: {message:?}"
            );
        }
    }
    assert!(visited > 0);
}
