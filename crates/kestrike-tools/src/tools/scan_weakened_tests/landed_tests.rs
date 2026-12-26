use std::fs;
use std::path::Path;

use super::{Row, SOURCE, held, table};
use crate::environ::{Environ, set};
use crate::measurement_frame::tracked_tree::{environ, git, repository};
use crate::paths::tests::Scratch;

const COMMITTED: &str = include_str!("../../../../kestrike/src/failover/rollout_tests/landed.rs");

type Rows<'r> = &'r [(&'r str, [u32; 4])];

const T0: Rows<'static> = &[("Link", [1, 2, 3, 4]), ("Report", [5, 6, 7, 8])];
const T1: Rows<'static> = &[("Link", [1, 9, 3, 4]), ("Report", [5, 6, 7, 8])];
const T2: Rows<'static> = &[("Link", [1, 9, 3, 4]), ("Report", [5, 6, 7, 10])];
const OTHER: Rows<'static> = &[("Link", [11, 12, 13, 14])];

fn listed(rows: Rows<'_>) -> String {
    let row = |(name, [a, b, c, d]): &(&str, [u32; 4])| {
        format!("    (\"{name}\", ({a}, {b}), ({c}, {d})),\n")
    };
    rows.iter().map(row).collect()
}

fn written(table: &str, landed: &str) -> String {
    format!(
        "type Row = (&'static str, (u32, u32), (u32, u32));\n\nconst LANDED: &[Row] = &[\n{landed}];\n\n\
         const TABLE: &[Row] = &[\n{table}];\n"
    )
}

fn file(table: Rows<'_>, landed: Rows<'_>) -> String {
    written(&listed(table), &listed(landed))
}

fn read(rows: Rows<'_>) -> Vec<Row> {
    let mut read: Vec<Row> = (rows.iter())
        .map(|(name, bounds)| ((*name).to_owned(), *bounds))
        .collect();
    read.sort();
    read
}

struct History {
    scratch: Scratch,
    environ: Environ,
}

fn reads(top: &Path) -> Environ {
    let mut environ = environ();
    set(&mut environ, "GIT_DIR", top.join(".git").into());
    environ
}

impl History {
    fn new(label: &str) -> Self {
        let scratch = repository(label, &[("README", b"start")]);
        let environ = reads(&scratch.0);
        Self { scratch, environ }
    }

    fn said(&self, args: &[&str]) -> String {
        let output = git(&self.scratch.0, args).stdout;
        String::from_utf8(output).unwrap().trim().to_owned()
    }

    fn sealed(&self, parents: &[&str]) -> String {
        self.said(&["add", "--all"]);
        let tree = self.said(&["write-tree"]);
        let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
        let mut args: Vec<&str> = identity.to_vec();
        args.extend(["commit-tree", &tree, "-m", "case"]);
        for parent in parents {
            args.extend(["-p", parent]);
        }
        self.said(&args)
    }

    fn commit(&self, text: Option<&str>, parents: &[&str]) -> String {
        let path = self.scratch.0.join(SOURCE);
        match text {
            Some(text) => {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text).unwrap();
            }
            None => drop(fs::remove_file(&path)),
        }
        self.sealed(parents)
    }

    fn judged(&self, head: &str) -> Result<(), String> {
        let judged = held(&self.environ, head).map(drop);
        judged.map_err(|failure| failure.to_string())
    }
}

fn short(commit: &str) -> &str {
    &commit[..12]
}

fn refused(head: &str, reason: &str) -> Result<(), String> {
    Err(format!("{SOURCE} at {}: {reason}", short(head)))
}

const RIGHT: Rows<'static> = &[("Link", [1, 2, 3, 4]), ("Report", [5, 6, 7, 10])];
const NOTE: &str = "\nconst NOTE: u8 = 0;\n";
const CHANGE: &str = "LANDED differs from each TABLE ahead of";

#[test]
fn a_table_moved_twice_on_one_branch_holds_landed_to_the_table_ahead_of_the_second_move() {
    let history = History::new("landed-twice");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let second = history.commit(Some(&file(T1, T0)), &[&first]);
    let third = history.commit(Some(&file(T2, T1)), &[&second]);
    let noted = history.commit(Some(&(file(T2, T1) + NOTE)), &[&third]);
    for head in [&first, &second, &third, &noted] {
        assert_eq!(history.judged(head), Ok(()), "{head}");
    }
    let old = history.commit(Some(&file(T2, T0)), &[&second]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), (3, 4)), \
         LANDED holds (\"Link\", (1, 2), (3, 4))",
        short(&old),
        short(&second)
    );
    assert_eq!(history.judged(&old), refused(&old, &expected));
    let new = history.commit(Some(&file(T2, T2)), &[&second]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Report\", (5, 6), (7, 8)), \
         LANDED holds (\"Report\", (5, 6), (7, 10))",
        short(&new),
        short(&second)
    );
    assert_eq!(history.judged(&new), refused(&new, &expected));
    let late = history.commit(Some(&(file(T2, T0) + NOTE)), &[&third]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), (3, 4)), \
         LANDED holds (\"Link\", (1, 2), (3, 4))",
        short(&third),
        short(&second)
    );
    assert_eq!(history.judged(&late), refused(&late, &expected));
}

#[test]
fn a_merge_that_carries_one_parent_s_table_forward_is_no_change() {
    let history = History::new("landed-merge");
    let start = history.commit(None, &[]);
    let base = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let side = history.commit(Some(&file(T1, T0)), &[&base]);
    let moved = history.commit(Some(&file(T2, T1)), &[&side]);
    let main = history.commit(Some(&(file(T0, OTHER) + NOTE)), &[&base]);
    let carried = history.commit(Some(&file(T2, T1)), &[&main, &moved]);
    assert_eq!(history.judged(&carried), Ok(()));
    let noted = history.commit(Some(&(file(T2, T1) + NOTE)), &[&main, &moved]);
    assert_eq!(history.judged(&noted), Ok(()));
    let first = history.commit(Some(&file(T2, T0)), &[&main, &moved]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), (3, 4)), \
         LANDED holds (\"Link\", (1, 2), (3, 4))",
        short(&moved),
        short(&side)
    );
    assert_eq!(history.judged(&first), refused(&first, &expected));
}

/// Two branches reach one table from different tables. A merge that takes the second branch's file whole is
/// judged on that branch, though the first parent's table is equal; a merge whose file is neither's is judged on
/// the first parent.
#[test]
fn a_merge_of_two_equal_tables_is_judged_on_the_parent_whose_file_it_takes() {
    let history = History::new("landed-equal");
    let start = history.commit(None, &[]);
    let one = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let two = history.commit(Some(&file(RIGHT, OTHER)), &[&start]);
    let left = history.commit(Some(&file(T1, T0)), &[&one]);
    let right = history.commit(Some(&file(T1, RIGHT)), &[&two]);
    for parents in [[&left, &right], [&right, &left]] {
        let parents = parents.map(String::as_str);
        for landed in [T0, RIGHT] {
            let taken = history.commit(Some(&file(T1, landed)), &parents);
            assert_eq!(history.judged(&taken), Ok(()), "{landed:?}");
        }
    }
    let first = history.commit(Some(&(file(T1, T0) + NOTE)), &[&left, &right]);
    assert_eq!(history.judged(&first), Ok(()));
    let second = history.commit(Some(&(file(T1, RIGHT) + NOTE)), &[&left, &right]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Report\", (5, 6), (7, 8)), \
         LANDED holds (\"Report\", (5, 6), (7, 10))",
        short(&left),
        short(&one)
    );
    assert_eq!(history.judged(&second), refused(&second, &expected));
}

/// One commit takes the declaration out, with its file or alone, and a later one writes it again. A restored
/// table that differs is held to the table that stood ahead of the removal, and an equal one carries that table
/// forward, so `LANDED` stays the table ahead of its last change.
#[test]
fn a_table_that_a_commit_removes_and_a_later_one_restores_is_held_to_the_table_it_was() {
    let history = History::new("landed-restored");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let second = history.commit(Some(&file(T1, T0)), &[&first]);
    let undeclared = "const LANDED: &[Row] = &[(\"Link\", (1, 2), (3, 4))];\n";
    for gone in [None, Some(undeclared)] {
        let removed = history.commit(gone, &[&second]);
        let idle = history.commit(gone, &[&removed]);
        for ahead in [&removed, &idle] {
            for (table, landed) in [(T2, T1), (T1, T0)] {
                let restored = history.commit(Some(&file(table, landed)), &[ahead]);
                assert_eq!(history.judged(&restored), Ok(()), "{table:?}");
            }
            let stale = history.commit(Some(&file(T2, T0)), &[ahead]);
            let expected = format!(
                "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), \
                 (3, 4)), LANDED holds (\"Link\", (1, 2), (3, 4))",
                short(&stale),
                short(&second)
            );
            assert_eq!(history.judged(&stale), refused(&stale, &expected));
            let own = history.commit(Some(&file(T1, T1)), &[ahead]);
            let expected = format!(
                "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 2), \
                 (3, 4)), LANDED holds (\"Link\", (1, 9), (3, 4))",
                short(&second),
                short(&first)
            );
            assert_eq!(history.judged(&own), refused(&own, &expected));
        }
    }
}

#[test]
fn a_merge_that_changes_the_table_against_each_parent_takes_the_table_of_either() {
    let history = History::new("landed-both");
    let start = history.commit(None, &[]);
    let base = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let left = history.commit(Some(&file(T1, T0)), &[&base]);
    let right = history.commit(Some(&file(RIGHT, T0)), &[&base]);
    for landed in [T1, RIGHT] {
        let merged = history.commit(Some(&file(T2, landed)), &[&left, &right]);
        assert_eq!(history.judged(&merged), Ok(()), "{landed:?}");
    }
    let stale = history.commit(Some(&file(T2, T0)), &[&left, &right]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), (3, 4)), \
         LANDED holds (\"Link\", (1, 2), (3, 4)); the TABLE of {}: LANDED lacks (\"Report\", (5, 6), (7, 10)), \
         LANDED holds (\"Report\", (5, 6), (7, 8))",
        short(&stale),
        short(&left),
        short(&right)
    );
    assert_eq!(history.judged(&stale), refused(&stale, &expected));
}

#[test]
fn each_of_a_row_s_four_bounds_counts_and_compares_as_a_number() {
    let history = History::new("landed-bounds");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    for at in 0..4 {
        let mut link = [1, 2, 3, 4];
        link[at] += 20;
        let [a, b, c, d] = link;
        let head = history.commit(
            Some(&file(T1, &[("Link", link), ("Report", [5, 6, 7, 8])])),
            &[&first],
        );
        let expected = format!(
            "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 2), (3, 4)), \
             LANDED holds (\"Link\", ({a}, {b}), ({c}, {d}))",
            short(&head),
            short(&first)
        );
        assert_eq!(history.judged(&head), refused(&head, &expected), "{at}");
    }
    let wide = written("    (\"Link\", (1, u32::MAX), (3, 4)),\n", &listed(OTHER));
    let wide = history.commit(Some(&wide), &[&start]);
    let spelled = written(&listed(T1), "    (\"Link\", (01, 4294967295), (3, 4)),\n");
    let head = history.commit(Some(&spelled), &[&wide]);
    assert_eq!(history.judged(&head), Ok(()));
}

#[test]
fn a_tip_older_than_the_table_and_the_commit_that_first_writes_it_compare_nothing() {
    let history = History::new("landed-older");
    let start = history.commit(None, &[]);
    assert_eq!(history.judged(&start), Ok(()));
    let older = "const LANDED: &[Row] = &[(\"Link\", (1, 2), (3, 4))];\n";
    let older = history.commit(Some(older), &[&start]);
    assert_eq!(history.judged(&older), Ok(()));
    let first = history.commit(Some(&file(T0, OTHER)), &[&older]);
    assert_eq!(history.judged(&first), Ok(()));
    let alone = history.commit(Some("const TABLE: &[Row] = &[];\n"), &[&first]);
    assert_eq!(
        history.judged(&alone),
        refused(&alone, "it declares TABLE and no LANDED")
    );
}

fn form(name: &str) -> String {
    format!(
        "it declares {name} in another form than `const {name}: &[Row] = &[(\"Family\", (a, b), (c, d)), ..];` \
         with each bound a decimal u32 or u32::MAX"
    )
}

#[test]
fn a_table_in_another_form_is_refused_at_the_head_and_at_the_commit_ahead_of_the_change() {
    let history = History::new("landed-form");
    let start = history.commit(None, &[]);
    let fixed =
        "const LANDED: &[Row] = &[];\nconst TABLE: [Row; 1] = [(\"Link\", (1, 2), (3, 4))];\n";
    let ahead = history.commit(Some(fixed), &[&start]);
    assert_eq!(history.judged(&ahead), refused(&ahead, &form("TABLE")));
    let head = history.commit(Some(&file(T1, OTHER)), &[&ahead]);
    assert_eq!(history.judged(&head), refused(&ahead, &form("TABLE")));
    let unread = written(&listed(T1), "    (\"Link\", (0x1, 2), (3, 4)),\n");
    let head = history.commit(Some(&unread), &[&start]);
    assert_eq!(history.judged(&head), refused(&head, &form("LANDED")));
}

#[test]
fn a_link_at_the_file_s_path_is_refused_where_its_text_would_read_as_no_table() {
    let history = History::new("landed-link");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let top = &history.scratch.0;
    fs::write(top.join("tables.rs"), file(T1, T1)).unwrap();
    fs::remove_file(top.join(SOURCE)).unwrap();
    std::os::unix::fs::symlink(top.join("tables.rs"), top.join(SOURCE)).unwrap();
    let head = history.sealed(&[&first]);
    let expected = format!("{SOURCE} at {} is not a file", short(&head));
    assert_eq!(history.judged(&head), Err(expected));
}

#[test]
fn a_shallow_clone_that_ends_ahead_of_the_last_change_is_refused_as_unread() {
    let history = History::new("landed-shallow");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let second = history.commit(Some(&file(T1, T0)), &[&first]);
    let head = history.commit(Some(&(file(T1, T0) + NOTE)), &[&second]);
    assert_eq!(history.judged(&head), Ok(()));
    history.said(&["update-ref", "refs/heads/tip", &head]);
    let url = format!("file://{}", history.scratch.0.display());
    let unread = |end: &str| {
        let reason = format!(
            "this clone's history ends at {} with the last change of TABLE unread; fetch the whole history",
            short(end)
        );
        refused(&head, &reason)
    };
    for (depth, expected) in [("1", unread(&head)), ("2", unread(&second)), ("3", Ok(()))] {
        let clone = Scratch::new(&format!("landed-shallow-{depth}"));
        let args = ["clone", "--quiet", "--no-checkout", "--depth", depth];
        let mut args = args.to_vec();
        args.extend(["--branch", "tip", &url, "copy"]);
        git(&clone.0, &args);
        let judged = held(&reads(&clone.0.join("copy")), &head).map(drop);
        assert_eq!(
            judged.map_err(|failure| failure.to_string()),
            expected,
            "{depth}"
        );
    }
}

const NONE_BEHIND: &str =
    "this shallow clone holds no TABLE at or behind it; fetch the whole history";

fn cloned(history: &History, head: &str, depth: &str) -> Result<(), String> {
    history.said(&["update-ref", "refs/heads/tip", head]);
    let url = format!("file://{}", history.scratch.0.display());
    let clone = Scratch::new("landed-clone");
    let args = ["clone", "--quiet", "--no-checkout", "--depth", depth];
    let mut args = args.to_vec();
    args.extend(["--branch", "tip", &url, "copy"]);
    git(&clone.0, &args);
    let judged = held(&reads(&clone.0.join("copy")), head).map(drop);
    judged.map_err(|failure| failure.to_string())
}

/// At depth 2, history ends at `removed`, which deleted the table. At depth 3, the clone holds `first`
/// and gives the verdict of the whole history.
#[test]
fn a_shallow_clone_that_holds_no_table_behind_a_removal_is_refused_and_compares_nothing() {
    let history = History::new("landed-shallow-removed");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let removed = history.commit(None, &[&first]);
    let head = history.commit(Some(&file(T1, OTHER)), &[&removed]);
    let whole = history.judged(&head);
    assert!(matches!(&whole, Err(reason) if reason.contains(CHANGE)));
    assert_eq!(cloned(&history, &head, "2"), refused(&removed, NONE_BEHIND));
    assert_eq!(cloned(&history, &head, "3"), whole);
}

/// At depth 3, the first-parent path ends at `emptied`, so the check refuses `bare` with `NONE_BEHIND`.
/// The whole history carries the table of `moved` through `bare` and refuses the head's `LANDED`.
#[test]
fn a_shallow_clone_is_refused_at_a_merge_parent_that_has_no_table_behind_it() {
    let history = History::new("landed-shallow-merge");
    let start = history.commit(None, &[]);
    let oldest = history.commit(Some(&file(T2, OTHER)), &[&start]);
    let moved = history.commit(Some(&file(T1, T2)), &[&oldest]);
    let undeclared = "const LANDED: &[Row] = &[(\"Link\", (1, 2), (3, 4))];\n";
    let emptied = history.commit(Some(undeclared), &[&moved]);
    let bare = history.commit(Some(&format!("{undeclared}{NOTE}")), &[&emptied]);
    let base = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let side = history.commit(Some(&file(T1, T0)), &[&base]);
    let head = history.commit(Some(&(file(T1, T0) + NOTE)), &[&bare, &side]);
    let whole = history.judged(&head);
    assert!(matches!(&whole, Err(reason) if reason.contains(CHANGE)));
    assert_eq!(cloned(&history, &head, "3"), refused(&bare, NONE_BEHIND));
}

#[test]
fn a_declaration_inside_a_comment_or_a_literal_declares_no_table() {
    let row = "(\"Probe\", (9, 9), (9, 9))";
    for text in [
        format!("// const TABLE: &[Row] = &[{row}];\n"),
        format!("/* const TABLE: &[Row] = &[{row}]; */\n"),
        format!("/// const TABLE: &[Row] = &[{row}];\nfn f() {{}}\n"),
        "const NOTE: &str = \"const TABLE: &[Row] = &[];\";\n".to_owned(),
        format!("const NOTE: &str = r#\"const TABLE: &[Row] = &[{row}];\"#;\n"),
        "fn f() -> usize { TABLE.len() }\n".to_owned(),
    ] {
        assert_eq!(table(&text, "TABLE"), Ok(None), "{text}");
    }
    let text = format!(
        "/// const TABLE: &[Row] = &[{row}];\nconst TABLE: &[Row] = &[\n    // {row}, ];\n    \
         (\"Link\", (1, 2), (3, 4)), /* ]; */\n];\n"
    );
    let expected = read(&[("Link", [1, 2, 3, 4])]);
    assert_eq!(table(&text, "TABLE"), Ok(Some(expected)));
}

#[test]
fn a_declared_table_in_another_form_is_refused_and_never_read_as_absent() {
    for text in [
        "const TABLE: [Row; 1] = [(\"Link\", (1, 2), (3, 4))];",
        "static TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4))];",
        "static mut TABLE: &[Row] = &[];",
        "const TABLE: &[Row] = ROWS;",
        "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4))]",
        "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4))",
        "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3))];",
        "const TABLE: &[Row] = &[(\"Link\", (1, 2, 3), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (0x1, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (1u32, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (1, 4294967296), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (1, u32::MIN), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (-1, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4)) (\"Report\", (5, 6), (7, 8))];",
        "const TABLE: &[Row] = &[(Link, (1, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(\"\", (1, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(\"Li\\x6ek\", (1, 2), (3, 4))];",
        "const TABLE: &[Row] = &[(r\"Link\", (1, 2), (3, 4))];",
    ] {
        assert_eq!(table(text, "TABLE"), Err(form("TABLE")), "{text}");
    }
    let twice = "const TABLE: &[Row] = &[];\nmod inner { const TABLE: &[Row] = &[]; }";
    let reason = "it declares TABLE more than once".to_owned();
    assert_eq!(table(twice, "TABLE"), Err(reason));
    let repeated = "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4)), (\"Report\", (5, 6), (7, 8)), \
                    (\"Link\", (9, 9), (9, 9))];";
    let reason = "its table TABLE names the family Link more than once".to_owned();
    assert_eq!(table(repeated, "TABLE"), Err(reason));
    let reason = "it holds a comment that never closes".to_owned();
    assert_eq!(table("/* const TABLE", "TABLE"), Err(reason));
}

#[test]
fn a_table_reads_the_same_rows_on_one_line_wrapped_and_behind_a_visibility() {
    let expected = read(&[("Era", [2, u32::MAX, 2, 2]), ("Link", [1, 2, 3, 4])]);
    for text in [
        "const TABLE: &[Row] = &[(\"Link\", (1, 2), (3, 4)), (\"Era\", (2, u32::MAX), (2, 2))];",
        "pub(super) const TABLE: &[Row] = &[\n    (\n        \"Link\",\n        (1, 2),\n        (\n            \
         3,\n            4,\n        ),\n    ),\n    (\"Era\", (2, 4294967295), (02, 2)),\n];",
        "const TABLE:&[Row]=&[(\"Era\",(2,u32 :: MAX),(2,2)),(\"Link\",(1,2),(3,4))];",
    ] {
        assert_eq!(table(text, "TABLE"), Ok(Some(expected.clone())), "{text}");
    }
    let empty = "const TABLE: &[Row] = &[];";
    assert_eq!(table(empty, "TABLE"), Ok(Some(Vec::new())));
    assert_eq!(table(empty, "LANDED"), Ok(None));
}

#[test]
fn the_checkout_s_own_file_declares_both_tables_in_the_form_the_reader_reads() {
    for name in ["TABLE", "LANDED"] {
        let rows = table(COMMITTED, name).unwrap();
        let rows = rows.unwrap_or_else(|| panic!("{name} is declared"));
        assert!(
            rows.iter().any(|(family, _)| family == "ShardRecord"),
            "{name}"
        );
    }
}

#[test]
fn the_refusal_names_the_parent_of_the_last_change_where_that_parent_left_the_file_as_it_stood() {
    let history = History::new("landed-parent");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let second = history.commit(Some(&file(T1, T0)), &[&first]);
    let idle = history.commit(Some(&file(T1, T0)), &[&second]);
    assert_ne!(idle, second);
    let moved = history.commit(Some(&file(T2, T0)), &[&idle]);
    let expected = format!(
        "{CHANGE} {}, the last change of TABLE; the TABLE of {}: LANDED lacks (\"Link\", (1, 9), (3, 4)), \
         LANDED holds (\"Link\", (1, 2), (3, 4))",
        short(&moved),
        short(&idle)
    );
    assert_eq!(history.judged(&moved), refused(&moved, &expected));
    let held = history.commit(Some(&file(T2, T1)), &[&idle]);
    assert_eq!(history.judged(&held), Ok(()));
}

#[test]
fn a_last_change_with_a_parent_that_declares_no_table_compares_nothing_and_names_that_parent() {
    let history = History::new("landed-unread");
    let start = history.commit(None, &[]);
    let older = "const LANDED: &[Row] = &[(\"Link\", (1, 2), (3, 4))];\n";
    let landing = history.commit(Some(older), &[&start]);
    let branch = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let noticed = |head: &str, unread: &str| {
        let notice = format!(
            "{SOURCE} at {}: LANDED is compared with no TABLE, because {} ahead of {}, the last change of \
             TABLE, declares none",
            short(head),
            short(unread),
            short(head)
        );
        let judged = held(&history.environ, head);
        assert_eq!(
            judged.map_err(|failure| failure.to_string()),
            Ok(Some(notice))
        );
    };
    for landed in [T0, T1, OTHER] {
        let joined = history.commit(Some(&file(T2, landed)), &[&branch, &landing]);
        noticed(&joined, &landing);
    }
    let joined = history.commit(Some(&file(T2, T1)), &[&start, &branch]);
    noticed(&joined, &start);
    let held_head = history.commit(Some(&file(T2, T0)), &[&branch]);
    assert_eq!(
        held(&history.environ, &held_head).map_err(|failure| failure.to_string()),
        Ok(None)
    );
}

#[test]
fn a_prefixed_raw_literal_stays_one_literal_whatever_text_it_holds() {
    let row = "(\"Link\", (1, 2), (3, 4))";
    let rows = read(&[("Link", [1, 2, 3, 4])]);
    let closed = "it holds a comment that never closes".to_owned();
    for (open, close) in [
        ("br\"", "\""),
        ("cr\"", "\""),
        ("br#\"", "\"#"),
        ("cr#\"", "\"#"),
    ] {
        let literal = format!("const NOTE: &[u8] = {open}const TABLE: &[Row] = &[];{close};\n");
        assert_eq!(table(&literal, "TABLE"), Ok(None), "{open}");
        let above = format!("{literal}const TABLE: &[Row] = &[{row}];\n");
        assert_eq!(table(&above, "TABLE"), Ok(Some(rows.clone())), "{open}");
        let commented = format!("{literal}// const TABLE: &[Row] = &[{row}];\n");
        assert_eq!(table(&commented, "TABLE"), Ok(None), "{open}");
        let unclosed = format!("{literal}/* const TABLE");
        assert_eq!(table(&unclosed, "TABLE"), Err(closed.clone()), "{open}");
    }
}

#[test]
fn a_raw_identifier_declares_the_table_and_a_longer_name_declares_another() {
    for name in ["TABLE", "LANDED"] {
        for item in ["const", "static", "static mut"] {
            let text = format!("{item} r#{name}: &[Row] = &[];");
            assert_eq!(table(&text, name), Err(form(name)), "{text}");
        }
        let twice = format!("const {name}: &[Row] = &[];\nconst r#{name}: &[Row] = &[];");
        let reason = format!("it declares {name} more than once");
        assert_eq!(table(&twice, name), Err(reason));
    }
    let longer = "const TABLE\u{c9}: &[Row] = &[(\"Probe\", (9, 9), (9, 9))];\n";
    assert_eq!(table(longer, "TABLE"), Ok(None));
    let beside = format!("{longer}const TABLE: &[Row] = &[];\n");
    assert_eq!(table(&beside, "TABLE"), Ok(Some(Vec::new())));
}

#[test]
fn a_listed_file_whose_object_the_repository_lacks_is_refused_at_the_head_and_ahead_of_the_change()
{
    let history = History::new("landed-missing");
    let start = history.commit(None, &[]);
    let first = history.commit(Some(&file(T0, OTHER)), &[&start]);
    let entry = format!("100644,{},{SOURCE}", "1234567890".repeat(4));
    history.said(&["update-index", "--add", "--cacheinfo", &entry]);
    let tree = history.said(&["write-tree", "--missing-ok"]);
    let identity = ["-c", "user.name=case", "-c", "user.email=case@example.com"];
    let mut args = identity.to_vec();
    args.extend(["commit-tree", &tree, "-m", "case", "-p", &first]);
    let lost = history.said(&args);
    let reason = "the repository lacks the object of the file";
    assert_eq!(history.judged(&lost), refused(&lost, reason));
    let head = history.commit(Some(&file(T1, T0)), &[&lost]);
    assert_eq!(history.judged(&head), refused(&lost, reason));
}
