//! The cases of the reader of Cargo's list of targets, over lists written in Cargo's form. The
//! cases under `end_to_end_inputs::` of the test target `tools` hold the same refusals to the
//! list that the host's Cargo prints for a planted workspace.

use std::path::Path;

use super::refusals;

const TOP: &str = "/checkout";

/// A list in the form of `cargo metadata --no-deps`: the package `kestrike` with its library
/// and one binary target for each `(name, path)` of `binaries`, the path from the crate's
/// directory, and a second package that holds a binary of the table's name.
fn listed(binaries: &[(&str, &str)]) -> String {
    let target = |kind: &str, name: &str, path: &str| {
        format!(
            r#"{{"kind":["{kind}"],"name":"{name}","src_path":"{TOP}/crates/kestrike/{path}"}}"#
        )
    };
    let mut targets = vec![target("lib", "kestrike", "src/lib.rs")];
    targets.extend(
        binaries
            .iter()
            .map(|(name, path)| target("bin", name, path)),
    );
    format!(
        r#"{{"packages":[{{"name":"kestrike","targets":[{}]}},{{"name":"other","targets":[{{"kind":["bin"],"name":"kestrike-end-to-end","src_path":"{TOP}/crates/other/src/main.rs"}}]}}],"version":1}}"#,
        targets.join(",")
    )
}

const TABLE: (&str, &str) = (
    "kestrike-end-to-end",
    "benches/end_to_end/kestrike-end-to-end.rs",
);

/// The table at its root draws no line, alone and beside binaries that Cargo finds under the
/// library's sources, whatever another package lists under the table's name. A reader that
/// refused every second binary would fail here.
#[test]
fn the_one_table_at_its_root_draws_no_line_beside_binaries_rooted_under_the_sources() {
    let found = refusals(&listed(&[TABLE]), Path::new(TOP));
    assert_eq!(found, Ok(Vec::new()));
    let beside = [
        ("kestrike-bind", "src/bin/kestrike-bind.rs"),
        TABLE,
        ("kestrike-measure", "src/bin/kestrike-measure.rs"),
        ("kestrike", "src/main.rs"),
    ];
    assert_eq!(refusals(&listed(&beside), Path::new(TOP)), Ok(Vec::new()));
}

/// A second binary is refused by its name and its root where its root is the table's own or
/// stands outside the library's sources: beside the table's root, elsewhere under the crate,
/// and at a path that climbs out of the sources by `..`. Each refusal is its own line, in the
/// list's order, and a binary under the sources between them draws none.
#[test]
fn a_second_binary_on_the_table_s_root_or_rooted_outside_the_sources_is_refused() {
    let second = [
        TABLE,
        ("same", "benches/end_to_end/kestrike-end-to-end.rs"),
        ("kestrike-soak", "src/bin/kestrike-soak.rs"),
        ("beside", "benches/end_to_end/mod.rs"),
        ("tool", "tools/tool.rs"),
        ("climbs", "src/../benches/tool.rs"),
    ];
    let lines = [
        "refused: a second binary, same, has its root at \
         crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs",
        "refused: a second binary root outside crates/kestrike/src: beside at \
         crates/kestrike/benches/end_to_end/mod.rs",
        "refused: a second binary root outside crates/kestrike/src: tool at \
         crates/kestrike/tools/tool.rs",
        "refused: a second binary root outside crates/kestrike/src: climbs at \
         crates/kestrike/src/../benches/tool.rs",
    ];
    assert_eq!(
        refusals(&listed(&second), Path::new(TOP)),
        Ok(lines.map(str::to_owned).to_vec())
    );
}

/// The table's root at another path than its own is refused with the path Cargo lists, under
/// the library's sources as elsewhere, and a top that Cargo spells otherwise leaves the root
/// as Cargo spells it, which is no pass.
#[test]
fn a_table_whose_root_is_another_path_is_refused_with_the_path() {
    let moved = [("kestrike-end-to-end", "src/bin/kestrike-inspect.rs")];
    let line = "refused: the binary target kestrike-end-to-end has its root at \
                crates/kestrike/src/bin/kestrike-inspect.rs, not at \
                crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";
    assert_eq!(
        refusals(&listed(&moved), Path::new(TOP)),
        Ok(vec![line.to_owned()])
    );
    let elsewhere = refusals(&listed(&[TABLE]), Path::new("/another"));
    let line = "refused: the binary target kestrike-end-to-end has its root at \
                /checkout/crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs, not at \
                crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs";
    assert_eq!(elsewhere, Ok(vec![line.to_owned()]));
}

/// A list that does not hold the one table of the one package is a fault and never an empty
/// set of refusals: no table, a table of another package alone, the package twice, a text that
/// is no JSON, and a target with no root.
#[test]
fn a_list_without_the_one_table_of_the_one_package_is_a_fault() {
    let absent = "Cargo lists no binary target kestrike-end-to-end of the package kestrike";
    let top = Path::new(TOP);
    let bare = listed(&[("kestrike-soak", "src/bin/kestrike-soak.rs")]);
    assert_eq!(refusals(&bare, top), Err(absent.to_owned()));
    let other = r#"{"packages":[{"name":"other","targets":[{"kind":["bin"],"name":"kestrike-end-to-end","src_path":"/checkout/crates/other/src/main.rs"}]}]}"#;
    assert_eq!(refusals(other, top), Err(absent.to_owned()));
    let package = r#"{"name":"kestrike","targets":[{"kind":["bin"],"name":"kestrike-end-to-end","src_path":"/checkout/crates/kestrike/benches/end_to_end/kestrike-end-to-end.rs"}]}"#;
    let twice = format!(r#"{{"packages":[{package},{package}]}}"#);
    assert_eq!(refusals(&twice, top), Err(absent.to_owned()));
    let once = format!(r#"{{"packages":[{package}]}}"#);
    assert_eq!(refusals(&once, top), Ok(Vec::new()));
    for unread in [
        "",
        "error: no manifest",
        "[]",
        r#"{"packages":{}}"#,
        r#"{"packages":[{"name":"kestrike","targets":[{"kind":["bin"],"name":"kestrike-end-to-end"}]}]}"#,
        r#"{"packages":[{"name":"kestrike"}]}"#,
    ] {
        let fault = refusals(unread, top).expect_err("a list that is not read is no pass");
        assert!(
            fault.starts_with("Cargo's list of targets is not read: "),
            "{unread}: {fault}"
        );
    }
}
