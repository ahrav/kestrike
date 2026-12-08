use std::fs;

use kestrike_tools::links::Outcome;

use super::anchors::add_anchor;
use super::support::{ALL, MODEL, Tree, ended, lines, string};

#[test]
fn a_model_path_with_a_nul_reads_as_outside_the_tree() {
    let mut tree = Tree::new("nul");
    tree.enroll(string("tla/\u{0}.tla"), false);
    tree.models("runner", &ALL);
    let refusal = "tla/\u{0}.tla: an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
                   tla/check.py reads its models";
    assert_eq!(tree.check(), lines(&[refusal]));
    let mut control = Tree::new("nul-control");
    control.enroll(string("tla/Absent.tla"), false);
    control.models("runner", &ALL);
    assert_eq!(
        control.check(),
        ended("tla/Absent.tla cannot be read: No such file or directory (os error 2)")
    );
}

#[test]
fn a_model_without_next_before_one_that_is_no_utf8_gives_the_second_line_alone() {
    let tree = Tree::new("two-faults");
    tree.edit(MODEL, "\nNext ==\n", "\nStep ==\n");
    fs::write(tree.path("tla/Identity.tla"), b"\xff").expect("the model is written");
    assert_eq!(
        tree.check(),
        ended("tla/Identity.tla cannot be read: invalid utf-8 sequence of 1 bytes from index 0")
    );
}

fn cited_file(tree: &mut Tree) {
    tree.file("file-item");
    add_anchor(tree, "crates/planted/item.rs", "fn braces(", None);
}

#[test]
fn a_probe_that_says_stop_at_any_of_its_calls_stops_the_check_there() {
    let calls = 1 + 3 * ALL.len() + 1;
    for at in 1..=calls {
        let mut tree = Tree::new("stop-each");
        cited_file(&mut tree);
        let mut asked = 0_usize;
        let outcome = tree.check_with(&mut || {
            asked += 1;
            asked == at
        });
        assert_eq!((outcome, asked), (Outcome::Stopped, at), "{at}");
    }
    let mut full = Tree::new("stop-each-control");
    cited_file(&mut full);
    assert_eq!(full.probed(), (lines(&[]), calls));
}

#[test]
fn the_probe_is_asked_after_the_registry_s_read_and_before_each_step_of_a_model() {
    let mut tree = Tree::new("probe-count");
    tree.models("runner", &ALL);
    assert_eq!(tree.probed(), (lines(&[]), 1 + 3 * ALL.len()));
}
