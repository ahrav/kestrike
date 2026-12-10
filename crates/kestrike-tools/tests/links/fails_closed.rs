use std::fs;

use kestrike_tools::json::{Integer, Value};
use kestrike_tools::links::Outcome;
use kestrike_tools::text::Text;

use super::anchors::{PLANTED, add_anchor};
use super::support::{
    MODEL, REGISTRY, Tree, ended, line_spelling, lines, models_of, object, string,
};

fn first_anchor(tree: &Tree, name: &str, change: impl FnOnce(&mut kestrike_tools::json::Object)) {
    tree.change_row(name, |rows, at| {
        match object(&mut rows[at]).get_mut("anchors") {
            Some(Value::Array(anchors)) => change(object(&mut anchors[0])),
            _ => panic!("the row holds anchors"),
        }
    });
}

fn label(tree: &Tree, name: &str) -> String {
    format!(
        "{REGISTRY}: row {} ({MODEL} action {name})",
        tree.index(name)
    )
}

fn registry_row(plant: impl FnOnce(&Tree) -> String) {
    let tree = Tree::new("closed-registry");
    let refusal = plant(&tree);
    assert_eq!(tree.check(), ended(&refusal));
}

#[test]
fn fails_closed() {
    registry_row(|tree| {
        fs::write(tree.path(REGISTRY), "{not json").expect("the registry is written");
        format!("unreadable {REGISTRY}: expected a key at byte 1")
    });
    registry_row(|tree| {
        fs::write(
            tree.path(REGISTRY),
            format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)),
        )
        .expect("the registry is written");
        format!("unreadable {REGISTRY}: nesting deeper than the reader takes at byte 1000")
    });
    registry_row(|tree| {
        fs::remove_file(tree.path(REGISTRY)).expect("the registry is removed");
        format!("unreadable {REGISTRY}: No such file or directory (os error 2)")
    });
    registry_row(|tree| {
        fs::write(tree.path(REGISTRY), "{\"models\": [], \"rows\": {}}")
            .expect("the registry is written");
        format!("{REGISTRY}: models and rows are not lists")
    });
    registry_row(|tree| {
        let text = kestrike_tools::json::line(&tree.registry());
        let repeated = text.replacen("{\"models\": [", "{\"models\": [], \"models\": [", 1);
        fs::write(tree.path(REGISTRY), repeated).expect("the registry is written");
        format!("unreadable {REGISTRY}: an object repeats ['models']")
    });
    registry_row(|tree| {
        first_anchor(tree, "CAbandon", |anchor| {
            anchor.insert("hash", string("0"))
        });
        format!(
            "{} anchor 0 is not an object with ['path', 'quote'] among ['digest', 'path', 'quote']",
            label(tree, "CAbandon")
        )
    });
    registry_row(|tree| {
        tree.change_row("CBegin", |rows, at| {
            object(&mut rows[at]).remove("note");
        });
        format!(
            "{REGISTRY}: row {} is not an object with ['kind', 'model', 'name', 'note'] among \
             ['abstraction', 'anchors', 'kind', 'model', 'name', 'note']",
            tree.index("CBegin")
        )
    });
    registry_row(|tree| {
        tree.change_row("Done", |rows, at| {
            object(&mut rows[at]).insert("abstraction", string("  "))
        });
        format!("{} has no abstraction text", label(tree, "Done"))
    });
    registry_row(|tree| {
        let digits = format!("1{}", "0".repeat(63));
        let number = Integer::from_digits(false, &digits).expect("10^63 is an integer");
        first_anchor(tree, "CAbandon", |anchor| {
            anchor.insert("digest", Value::Integer(number))
        });
        format!(
            "{} anchor 0 digest is not 64 lowercase hex digits",
            label(tree, "CAbandon")
        )
    });
    registry_row(|tree| {
        let digest = format!("{}G", "0".repeat(63));
        first_anchor(tree, "CAbandon", |anchor| {
            anchor.insert("digest", string(&digest))
        });
        format!(
            "{} anchor 0 digest is not 64 lowercase hex digits",
            label(tree, "CAbandon")
        )
    });
    registry_row(|tree| {
        let mut data = tree.registry();
        let first = models_of(&mut data)[0].clone();
        models_of(&mut data).push(first);
        tree.write_registry(&data);
        format!("{REGISTRY}: model {MODEL} is enrolled twice")
    });
    registry_row(|tree| {
        let mut data = tree.registry();
        let nested = Value::Array(vec![Value::Array(vec![string("action")])]);
        object(&mut models_of(&mut data)[0]).insert("kinds", nested);
        tree.write_registry(&data);
        format!("{REGISTRY}: model 0 kinds are not a list of distinct ['action']")
    });
    tree_row("unreadable", |tree| {
        fs::write(tree.path(MODEL), b"\xff\xfe").expect("the model is written");
        ended("tla/Lifecycle.tla cannot be read: invalid utf-8 sequence of 1 bytes from index 0")
    });
    tree_row("no-header", |tree| {
        fs::write(tree.path(MODEL), "Next == A\n").expect("the model is written");
        ended(
            "'tla/Lifecycle.tla': the TLC runner refuses the model: module line 'Next == A' precedes the module header",
        )
    });
    tree_row("no-next", |tree| {
        tree.edit(MODEL, "\nNext ==\n", "\nStep ==\n");
        lines(&["tla/Lifecycle.tla: the model defines no Next"])
    });
    tree_row("unclosed", |tree| {
        tree.file("file-unclosed");
        add_anchor(tree, PLANTED, "fn x(", None);
        ended(
            "tla/Lifecycle.tla action CAbandon anchor 1: crates/planted/item.rs cannot be read: \
             crates/planted/item.rs:2 opens a block comment that never closes",
        )
    });
    tree_row("undecoded", |tree| {
        tree.file("file-undecoded");
        add_anchor(tree, PLANTED, "fn x(", None);
        let head =
            "tla/Lifecycle.tla action CAbandon anchor 1: crates/planted/item.rs cannot be read: ";
        let tail = " is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0";
        let path = line_spelling(&tree.path(PLANTED));
        Outcome::Ended(Text::join(
            "",
            [&Text::from(head), &path, &Text::from(tail)],
        ))
    });
    super::support::passing_control("closed-control");
}

#[test]
fn invalid_rust_bytes_report_the_cited_and_resolved_spellings_on_one_line() {
    for (split, escaped) in [('\n', "\\n"), ('\r', "\\r")] {
        let mut tree = Tree::new("decode-paths");
        let moved = tree.scratch.0.join("root's native spelling");
        fs::rename(&tree.root, &moved).unwrap();
        tree.root = moved;
        let cited = format!("docs/cited{split}line.rs");
        let resolved = tree.path(&format!("docs/resolved{split}line.rs"));
        let mut target = fs::File::create_new(&resolved).expect("the new Rust file opens");
        std::io::Write::write_all(&mut target, b"\xff").expect("invalid UTF-8 is written");
        drop(target);
        std::os::unix::fs::symlink(&resolved, tree.path(&cited)).unwrap();
        let label = add_anchor(&tree, &cited, "fn x(", None);
        let Outcome::Ended(line) = tree.check() else {
            panic!("the decode fails")
        };
        assert!(!line.code_points().any(|point| matches!(point, 10 | 13)));
        let resolved = Text::from_os(resolved.as_os_str()).repr();
        assert!(resolved.contains(&format!("resolved{escaped}line.rs")));
        assert_eq!(
            line,
            Text::from(format!(
                "{label}: 'docs/cited{escaped}line.rs' cannot be read: {resolved} is not UTF-8: invalid utf-8 sequence of 1 bytes from index 0"
            ))
        );
    }
}

#[test]
fn an_unclosed_comment_in_a_named_anchor_reports_one_line() {
    let tree = Tree::new("unclosed-path");
    let cited = "docs/unclosed\ncomment.rs";
    std::io::Write::write_all(&mut fs::File::create_new(tree.path(cited)).unwrap(), b"/*").unwrap();
    add_anchor(&tree, cited, "fn x(", None);
    tree.change_row("CAbandon", |rows, at| {
        object(&mut rows[at]).insert("name", string("CAbandon\ncontinued"))
    });
    assert_eq!(
        tree.check(),
        ended(
            "'tla/Lifecycle.tla action CAbandon\\ncontinued anchor 1': 'docs/unclosed\\ncomment.rs' cannot be read: 'docs/unclosed\\ncomment.rs':1 opens a block comment that never closes"
        )
    );
}

fn tree_row(label: &str, plant: impl FnOnce(&mut Tree) -> Outcome) {
    let mut tree = Tree::new(label);
    let expected = plant(&mut tree);
    assert_eq!(tree.check(), expected, "{label}");
}

#[test]
fn each_shape_rule_of_the_registry_ends_the_check_alone() {
    registry_row(|tree| {
        let mut text = fs::read(tree.path(REGISTRY)).expect("the registry reads");
        let at = text
            .windows(5)
            .position(|window| window == b"tla/I")
            .expect("the registry names Identity");
        text[at + 4] = 0xff;
        fs::write(tree.path(REGISTRY), text).expect("the registry is written");
        let offset = at + 4;
        format!("unreadable {REGISTRY}: invalid utf-8 sequence of 1 bytes from index {offset}")
    });
    for digest in [
        "0".repeat(63),
        "0".repeat(65),
        format!("{}A", "0".repeat(63)),
    ] {
        registry_row(|tree| {
            first_anchor(tree, "CAbandon", |anchor| {
                anchor.insert("digest", string(&digest))
            });
            format!(
                "{} anchor 0 digest is not 64 lowercase hex digits",
                label(tree, "CAbandon")
            )
        });
    }
    let tree = Tree::new("digest-control");
    let digest = format!("{}abcdef", "0123456789".repeat(5)) + "12345678";
    first_anchor(&tree, "CAbandon", |anchor| {
        anchor.insert("digest", string(&digest))
    });
    assert_eq!(
        tree.check(),
        lines(&[
            "tla/Lifecycle.tla action CAbandon anchor 0: a digest needs a Rust item, and \
             docs/anchors.txt is no Rust file"
        ]),
        "a digest of 64 lowercase hex digits passes the registry"
    );
    registry_row(|tree| {
        let text = "{\"rows\": [], \"models\": [], \"rows\": [], \"models\": []}";
        fs::write(tree.path(REGISTRY), text).expect("the registry is written");
        format!("unreadable {REGISTRY}: an object repeats ['models', 'rows']")
    });
    registry_row(|tree| {
        fs::write(tree.path(REGISTRY), "[]").expect("the registry is written");
        format!(
            "{REGISTRY}: the registry is not an object with ['models', 'rows'] among ['models', 'rows']"
        )
    });
    registry_row(|tree| {
        let mut data = tree.registry();
        models_of(&mut data)[0] = string("tla/Lifecycle.tla");
        tree.write_registry(&data);
        format!(
            "{REGISTRY}: model 0 is not an object with ['kinds', 'path'] among ['kinds', 'path']"
        )
    });
    for (kinds, at) in [
        (Value::Array(Vec::new()), 0),
        (Value::Array(vec![string("action"), string("action")]), 0),
        (Value::Array(vec![string("state")]), 0),
        (string("action"), 0),
    ] {
        registry_row(|tree| {
            let mut data = tree.registry();
            object(&mut models_of(&mut data)[at]).insert("kinds", kinds);
            tree.write_registry(&data);
            format!("{REGISTRY}: model {at} kinds are not a list of distinct ['action']")
        });
    }
    registry_row(|tree| {
        let mut data = tree.registry();
        object(&mut models_of(&mut data)[1]).insert("path", string(" \t"));
        tree.write_registry(&data);
        format!("{REGISTRY}: model 1 has no path text")
    });
    for key in ["model", "kind", "name", "note"] {
        registry_row(|tree| {
            let at = tree.index("CSend");
            tree.change_row("CSend", |rows, at| {
                object(&mut rows[at]).insert(key, Value::Null)
            });
            format!("{REGISTRY}: row {at} has no {key} text")
        });
    }
    registry_row(|tree| {
        tree.change_row("CBegin", |rows, at| {
            object(&mut rows[at]).insert("anchors", string("docs/anchors.txt"))
        });
        format!("{} anchors are not a non-empty list", label(tree, "CBegin"))
    });
    for key in ["path", "quote"] {
        registry_row(|tree| {
            first_anchor(tree, "CBegin", |anchor| anchor.insert(key, string("")));
            format!("{} anchor 0 has no {key} text", label(tree, "CBegin"))
        });
    }
    super::support::passing_control("shape-control");
}
