use std::fs;

use super::landed::{SOURCE, UNHELD, landed_command, landed_judgment, table};
use super::report::Refusal;
use crate::measurement_frame::tracked_tree::{commit, environ, repository};

const COMMITTED: &str = include_str!("../../../kestrike/src/failover/rollout_tests/landed.rs");

fn rows(rows: &[(&str, u32)]) -> String {
    rows.iter()
        .map(|(name, version)| {
            format!("    (\"{name}\", ({version}, {version}), ({version}, {version})),\n")
        })
        .collect()
}

fn source(built: &[(&str, u32)], landed: &[(&str, u32)]) -> String {
    format!(
        "type Row = (&'static str, (u32, u32), (u32, u32));\n\nconst LANDED: &[Row] = &[\n{}];\n\nconst TABLE: &[Row] = &[\n{}];\n",
        rows(landed),
        rows(built)
    )
}

fn reasons(refusals: &[Refusal]) -> Vec<String> {
    refusals
        .iter()
        .map(|refusal| {
            assert_eq!(refusal.code, "landed-table");
            refusal.reason.to_string()
        })
        .collect()
}

fn judged(base: Option<&str>, tree: &str) -> (Vec<String>, Option<&'static str>) {
    let (refusals, notice) = landed_judgment(base, tree);
    (reasons(&refusals), notice)
}

#[test]
fn a_moved_table_holds_the_landed_copy_to_the_merge_base_s_table() {
    let base = source(&[("Link", 3), ("Report", 4)], &[("Link", 2), ("Report", 4)]);
    let moved = [("Link", 4), ("Report", 4)];
    let parent = [("Link", 3), ("Report", 4)];
    assert_eq!(
        judged(Some(&base), &source(&moved, &parent)),
        (vec![], None)
    );
    let reordered = [("Report", 4), ("Link", 3)];
    assert_eq!(
        judged(Some(&base), &source(&moved, &reordered)),
        (vec![], None)
    );
    let prefix = format!(
        "{SOURCE}: TABLE differs from the merge base's, so LANDED holds the merge base's TABLE row for row: "
    );
    let refused = |landed: &[(&str, u32)], differences: &str| {
        assert_eq!(
            judged(Some(&base), &source(&moved, landed)),
            (vec![format!("{prefix}{differences}")], None),
            "{landed:?}"
        );
    };
    refused(
        &moved,
        "LANDED lacks (\"Link\", (3, 3), (3, 3)); LANDED holds (\"Link\", (4, 4), (4, 4))",
    );
    refused(
        &[("Link", 2), ("Report", 4)],
        "LANDED lacks (\"Link\", (3, 3), (3, 3)); LANDED holds (\"Link\", (2, 2), (2, 2))",
    );
    refused(
        &[("Link", 3), ("Report", 4), ("Status", 3)],
        "LANDED holds (\"Status\", (3, 3), (3, 3))",
    );
    refused(&[("Report", 4)], "LANDED lacks (\"Link\", (3, 3), (3, 3))");
}

#[test]
fn a_table_that_stands_as_the_merge_base_holds_it_moves_no_rule_over_the_copy() {
    let built = [("Link", 3), ("Report", 4)];
    let base = source(&built, &[("Link", 2), ("Report", 4)]);
    for landed in [&[("Link", 2), ("Report", 4)][..], &[("Link", 9)][..]] {
        assert_eq!(judged(Some(&base), &source(&built, landed)), (vec![], None));
    }
}

#[test]
fn a_merge_base_that_holds_no_written_table_compares_nothing_and_says_so() {
    let tree = source(&[("Link", 4)], &[("Link", 3)]);
    assert_eq!(judged(None, &tree), (vec![], Some(UNHELD)));
    let earlier = "const LANDED: &[Row] = &[\n    (\"Link\", (3, 3), (3, 3)),\n];\n";
    assert_eq!(judged(Some(earlier), &tree), (vec![], Some(UNHELD)));
}

#[test]
fn a_table_that_is_no_list_of_rows_is_refused_on_either_side() {
    let whole = source(&[("Link", 4)], &[("Link", 3)]);
    let only_landed = "const LANDED: &[Row] = &[];\n";
    assert_eq!(
        judged(Some(&whole), only_landed),
        (
            vec![format!("{SOURCE}: the tree holds no table TABLE")],
            None
        )
    );
    let only_table = "const TABLE: &[Row] = &[];\n";
    assert_eq!(
        judged(Some(&whole), only_table),
        (
            vec![format!("{SOURCE}: the tree holds no table LANDED")],
            None
        )
    );
    let torn = |text: &str, reason: &str| {
        let tree = format!("const LANDED: &[Row] = &[];\nconst TABLE: &[Row] = &[{text}");
        assert_eq!(
            judged(Some(&whole), &tree),
            (vec![format!("{SOURCE}: the tree: {reason}")], None),
            "{text}"
        );
        let base = format!("const TABLE: &[Row] = &[{text}");
        assert_eq!(
            judged(Some(&base), &whole),
            (vec![format!("{SOURCE}: the merge base: {reason}")], None),
            "{text}"
        );
    };
    torn("(\"Link\", (4, 4), (4, 4)),", "its table TABLE has no end");
    torn(
        "(\"Link\", (4, 4), (4, 4))];\nconst TABLE: &[Row] = &[];",
        "it holds the table TABLE twice",
    );
    torn(
        "(\"Link\", (4, 4), (4, 4)) (\"Report\", (5, 5), (5, 5))];",
        "its table TABLE holds two rows with no comma between",
    );
    for (row, shown) in [
        ("(\"Link\", (4, 4), (4)),", "(\"Link\",(4,4),(4)),"),
        ("(\"Link\", (4, x), (4, 4)),", "(\"Link\",(4,x),(4,4)),"),
        ("(\"\", (4, 4), (4, 4)),", "(\"\",(4,4),(4,4)),"),
        ("(\"Link2\", (4, 4), (4, 4)),", "(\"Link2\",(4,4),(4,4)),"),
        (
            "// a row\n(\"Link\", (4, 4), (4, 4)),",
            "//arow(\"Link\",(4,4),(4,4)),",
        ),
        ("(Link, (4, 4), (4, 4)),", "(Link,(4,4),(4,4)),"),
    ] {
        let reason = format!("its table TABLE holds no row at `{shown}`");
        torn(&format!("{row}];"), &reason);
    }
}

#[test]
fn a_row_reads_the_same_on_one_line_and_on_several_with_or_without_its_last_comma() {
    let read = |text: &str| table(&format!("const TABLE: &[Row] = &[{text}];"), "TABLE");
    let row = |name: &str, values: [&str; 4]| (name.to_owned(), values.map(str::to_owned));
    let era = row("AttachmentEra", ["2", "u32::MAX", "2", "2"]);
    let link = row("Link", ["4", "4", "4", "4"]);
    let expected = Ok(Some(vec![era, link]));
    let one_line = "(\"Link\", (4, 4), (4, 4)), (\"AttachmentEra\", (2, u32::MAX), (2, 2))";
    assert_eq!(read(one_line), expected);
    let wrapped = "\n    (\n        \"Link\",\n        (4, 4),\n        (4, 4)\n    ),\n    (\"AttachmentEra\", (2, u32::MAX), (2, 2)),\n";
    assert_eq!(read(wrapped), expected);
    assert_eq!(read(""), Ok(Some(Vec::new())));
    assert_eq!(table("const LANDED: &[Row] = &[];", "TABLE"), Ok(None));
}

#[test]
fn the_committed_tables_read_as_rows_and_agree_with_themselves_as_a_base() {
    let built = table(COMMITTED, "TABLE")
        .unwrap()
        .expect("the written table");
    let landed = table(COMMITTED, "LANDED")
        .unwrap()
        .expect("the landed copy");
    assert_eq!((built.len(), landed.len()), (21, 21));
    assert_eq!(judged(Some(COMMITTED), COMMITTED), (vec![], None));
}

#[test]
fn the_command_reads_the_merge_base_s_file_from_git_and_the_tree_s_from_the_checkout() {
    let base = source(&[("Link", 3)], &[("Link", 2)]);
    let scratch = repository("landed-base", &[(SOURCE, base.as_bytes())]);
    let top = &scratch.0;
    let fork = commit(top, "fork");
    let run = |base: Option<&str>| {
        let (refusals, notice) = landed_command(top, &environ(), base).unwrap();
        (reasons(&refusals), notice)
    };
    assert_eq!(run(Some(&fork)), (vec![], None));
    assert_eq!(run(None), (vec![], None));
    let write = |text: &str| fs::write(top.join(SOURCE), text).unwrap();
    write(&source(&[("Link", 4)], &[("Link", 3)]));
    assert_eq!(run(Some(&fork)), (vec![], None));
    write(&source(&[("Link", 4)], &[("Link", 4)]));
    let (refused, notice) = run(Some(&fork));
    assert_eq!((refused.len(), notice), (1, None));
    assert!(refused[0].ends_with(
        "LANDED lacks (\"Link\", (3, 3), (3, 3)); LANDED holds (\"Link\", (4, 4), (4, 4))"
    ));
    assert_eq!(run(None), (vec![], None));
    let head = commit(top, "head");
    fs::remove_file(top.join(SOURCE)).unwrap();
    assert_eq!(run(Some(&head)), (vec![], None));
    let bare = repository("landed-none", &[("README", b"none")]);
    let first = commit(&bare.0, "first");
    fs::create_dir_all(bare.0.join(SOURCE).parent().unwrap()).unwrap();
    fs::write(bare.0.join(SOURCE), source(&[("Link", 4)], &[("Link", 3)])).unwrap();
    let (refusals, notice) = landed_command(&bare.0, &environ(), Some(&first)).unwrap();
    assert_eq!((reasons(&refusals), notice), (vec![], Some(UNHELD)));
}
