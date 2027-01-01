//! The tool's table of programs against the list that the inspector holds of them: the two state
//! one rule, the seven programs a release ships, and the kernel crate does not depend on this one.

use std::path::Path;

use super::PACKAGES;
use crate::rust_text::code_text;

/// The inspector's source, whose module `built` inside `formats` declares the list `PROGRAMS`.
const INSPECTOR_SOURCE: &str = include_str!("../../../../kestrike/src/bin/kestrike-inspect.rs");

/// The list `PROGRAMS` by which `kestrike-inspect formats built` refuses a record of other outputs
/// is the programs of [`PACKAGES`] in the order of their names' bytes, name by name. The
/// inspector's side is read as source text with its comments blanked: the one declaration
/// `const PROGRAMS: [&str; 7] = [` and the string literals up to its `];`. An inspector whose
/// list lacked a program of the table, named one more or named one otherwise would refuse the
/// record of each build the tool makes, or read as a release one that lacks a program.
#[test]
fn the_inspector_s_list_of_a_release_s_programs_is_the_tool_s_table_in_the_order_of_the_names() {
    let mut programs: Vec<&str> = PACKAGES
        .iter()
        .flat_map(|(_, programs)| programs.iter().copied())
        .collect();
    programs.sort_unstable();
    let path = Path::new("crates/kestrike/src/bin/kestrike-inspect.rs");
    let code = code_text(INSPECTOR_SOURCE, path).expect("each comment of the file closes");
    let opening = "const PROGRAMS: [&str; 7] = [";
    let declared: Vec<&str> = code.split(opening).skip(1).collect();
    let [behind] = declared.as_slice() else {
        panic!(
            "the inspector declares `{opening}` {} times outside its comments, not once",
            declared.len()
        );
    };
    let (list, _) = behind.split_once("];").expect("the list closes");
    let listed: Vec<&str> = list
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            let name = item
                .strip_prefix('"')
                .and_then(|item| item.strip_suffix('"'));
            name.unwrap_or_else(|| panic!("an item of the list is no string literal: {item}"))
        })
        .collect();
    assert_eq!(listed, programs);
}
