use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::process::Stdio;

use kestrike_tools::json::Value;

use super::{BINARY, PASS, check, command, os, run, text};
use crate::links::support::{ALL, REGISTRY, Tree, object, string};

/// `passing` returns a tree whose stand-in answers every request in a passing check.
fn passing(label: &str) -> Tree {
    let mut tree = Tree::new(label);
    tree.models("runner", &ALL);
    tree
}

#[test]
fn a_pass_prints_its_line_on_standard_output_and_exits_0() {
    let tree = passing("tool-pass");
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    assert_eq!(text(&output.stderr), "");
    tree.asked();
}

#[test]
fn each_refusal_goes_to_standard_error_behind_the_prefix_and_exits_2() {
    let mut tree = Tree::new("tool-refused");
    tree.change_row("Done", |rows, at| {
        for name in ["Planted", "Second"] {
            let mut row = rows[at].clone();
            object(&mut row).insert("model", string("tla/NotEnrolled.tla"));
            object(&mut row).insert("name", string(name));
            rows.push(row);
        }
    });
    tree.models("runner", &ALL);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(
        text(&output.stderr),
        "model-links: tla/NotEnrolled.tla action Planted: the row's model is not enrolled\n\
         model-links: tla/NotEnrolled.tla action Second: the row's model is not enrolled\n"
    );
    tree.asked();
}

#[test]
fn an_unreadable_registry_ends_the_check_with_one_line_and_exit_2() {
    let tree = Tree::new("tool-unreadable");
    fs::remove_file(tree.path(REGISTRY)).expect("the registry is removed");
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    assert_eq!(
        text(&output.stderr),
        "model-links: unreadable verification/models/links.json: No such file or directory (os \
         error 2)\n"
    );
    tree.unstarted();
}

#[test]
fn the_root_is_read_from_root_its_prefix_and_its_equals_form_and_is_the_top_without_it() {
    for (label, form) in [
        ("tool-root", 0),
        ("tool-root-equals", 1),
        ("tool-root-prefix", 2),
    ] {
        let tree = passing(label);
        let root = tree.root.clone().into_os_string();
        let mut equals = os("--root=");
        equals.push(&root);
        let args: Vec<&OsStr> = match form {
            0 => vec!["check".as_ref(), "--root".as_ref(), &root],
            1 => vec!["check".as_ref(), &equals],
            _ => vec!["check".as_ref(), "--ro".as_ref(), &root],
        };
        let output = run(&tree, &tree.scratch.0, &args);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: {}",
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout), PASS, "{label}");
        tree.asked();
    }
    let tree = passing("tool-top");
    let output = run(&tree, &tree.root, &["check".as_ref()]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), PASS);
    tree.asked();
    let control = passing("tool-top-control");
    let output = run(&control, &control.scratch.0, &["check".as_ref()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(
        text(&output.stderr).starts_with("model-links: unreadable verification/models/links.json"),
        "{}",
        text(&output.stderr)
    );
    control.unstarted();
}

#[test]
fn a_missing_and_an_unknown_command_word_exit_2_with_the_usage() {
    let tree = Tree::new("tool-words");
    for (args, error) in [
        (
            &[][..],
            "model-links: error: the following arguments are required: command\n",
        ),
        (
            &["nope"][..],
            "model-links: error: argument command: invalid choice: 'nope' (choose from 'check')\n",
        ),
    ] {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        let output = run(&tree, &tree.root, &args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(text(&output.stdout), "", "{args:?}");
        assert_eq!(
            text(&output.stderr),
            format!("usage: model-links [-h] {{check}} ...\n{error}"),
            "{args:?}"
        );
    }
    tree.unstarted();
}

#[test]
fn help_prints_the_usage_and_the_help_text_on_standard_output() {
    let tree = Tree::new("tool-help");
    let output = run(&tree, &tree.root, &["-h".as_ref()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(text(&output.stderr), "");
    let help = text(&output.stdout);
    assert!(
        help.starts_with(
            "usage: model-links [-h] {check} ...\n\nCheck that each action of an enrolled TLA+ \
             model names its code site or a declared abstraction.\n"
        ),
        "{help}"
    );
    assert!(
        help.contains("\nA pass shows that at the checked tree"),
        "{help}"
    );
    assert!(
        help.ends_with("optional arguments:\n  -h, --help  show this help message and exit\n"),
        "{help}"
    );
    let output = run(&tree, &tree.root, &["check".as_ref(), "-h".as_ref()]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        text(&output.stdout),
        "usage: model-links check [-h] [--root ROOT]\n\noptional arguments:\n  -h, --help   show \
         this help message and exit\n  --root ROOT\n"
    );
    tree.unstarted();
}

/// When `--root` resolves through a link loop, the tool writes one line to standard error and exits 2.
#[test]
fn cyclic_root() {
    let tree = Tree::new("tool-cycle");
    symlink("cycle2", tree.path("cycle")).expect("the first link is made");
    symlink("cycle", tree.path("cycle2")).expect("the second link is made");
    let cycle = tree.path("cycle").into_os_string();
    let output = run(
        &tree,
        &tree.scratch.0,
        &["check".as_ref(), "--root".as_ref(), &cycle],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(text(&output.stdout), "");
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].starts_with("model-links: the root cannot be resolved: symlink loop from "),
        "{lines:?}"
    );
    tree.unstarted();
}

/// A full device under either stream ends the tool with 120. With the null device in its place the
/// pass exits 0 and the unreadable registry exits 2.
#[test]
fn a_line_that_cannot_be_written_exits_120() {
    let device = |path: &str| {
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .expect("the device opens")
    };
    for (label, stream, code) in [("tool-full-out", "out", 0), ("tool-full-err", "err", 2)] {
        for (path, expected) in [("/dev/full", 120), ("/dev/null", code)] {
            let tree = passing(label);
            if stream == "err" {
                fs::remove_file(tree.path(REGISTRY)).expect("the registry is removed");
            }
            tree.write_answers();
            let root = tree.root.clone().into_os_string();
            let mut started = command(
                &tree,
                &tree.scratch.0,
                &["check".as_ref(), "--root".as_ref(), &root],
            );
            let (out, err) = if stream == "out" {
                (Stdio::from(device(path)), Stdio::null())
            } else {
                (Stdio::null(), Stdio::from(device(path)))
            };
            let status = started
                .stdout(out)
                .stderr(err)
                .status()
                .unwrap_or_else(|error| panic!("{BINARY}: {error}"));
            assert_eq!(status.code(), Some(expected), "{label} on {path}");
        }
    }
}

#[test]
fn a_registry_value_of_another_shape_is_one_line() {
    let tree = Tree::new("tool-shape");
    let mut data = tree.registry();
    object(&mut data).insert("rows", Value::Object(kestrike_tools::json::Object::new()));
    tree.write_registry(&data);
    let output = check(&tree);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        text(&output.stderr),
        "model-links: verification/models/links.json: models and rows are not lists\n"
    );
    tree.unstarted();
}
