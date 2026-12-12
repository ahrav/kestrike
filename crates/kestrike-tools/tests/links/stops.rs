use std::fs;

use kestrike_tools::links::Outcome;

use super::anchors::{PLANTED, add_anchor};
use super::support::{MODEL, MODEL_PROBES, Tree, ended, lines, string};

#[test]
fn a_model_path_with_a_nul_reads_as_outside_the_tree() {
    let tree = Tree::new("nul");
    tree.enroll(string("tla/\u{0}.tla"), false);
    let refusal = "tla/\u{0}.tla: an enrolled model must be named tla/<file> and lie in tla/ of the tree, where \
                   the TLC runner reads its models";
    assert_eq!(tree.check(), lines(&[refusal]));
    let control = Tree::new("nul-control");
    control.enroll(string("tla/Absent.tla"), false);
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

/// The line that ends the check at a model that is no UTF-8 holds the enrolled path as the
/// registry writes it, a line feed or a carriage return included, with no quotes around it.
#[test]
fn an_unread_model_whose_name_holds_a_line_break_ends_the_check_with_the_name_as_written() {
    for split in ['\n', '\r'] {
        let tree = Tree::new("model-break");
        let path = format!("tla/Bro{split}ken.tla");
        fs::write(tree.path(&path), b"\xff").expect("the model is written");
        tree.enroll(string(&path), true);
        assert_eq!(
            tree.check(),
            ended(&format!(
                "{path} cannot be read: invalid utf-8 sequence of 1 bytes from index 0"
            ))
        );
    }
}

fn cited_file(label: &str) -> (Tree, String) {
    let mut tree = Tree::new(label);
    tree.file("file-unclosed");
    let at = add_anchor(&tree, PLANTED, "fn x(", None);
    (tree, at)
}

/// Reading the cited file produces an unclosed-block-comment diagnostic, so `Stopped` at the last
/// call shows that the probe precedes the read.
#[test]
fn a_probe_that_says_stop_at_any_of_its_calls_stops_the_check_there() {
    let calls = MODEL_PROBES + 1;
    for at in 1..=calls {
        let (tree, _) = cited_file("stop-each");
        let mut asked = 0_usize;
        let outcome = tree.check_with(&mut || {
            asked += 1;
            asked == at
        });
        assert_eq!((outcome, asked), (Outcome::Stopped, at), "{at}");
    }
    let (full, at) = cited_file("stop-each-control");
    let line = format!(
        "{at}: {PLANTED} cannot be read: {PLANTED}:2 opens a block comment that never closes"
    );
    assert_eq!(full.probed(), (ended(&line), calls));
}

#[test]
fn the_probe_is_asked_after_the_registry_s_read_and_before_each_step_of_a_model() {
    let tree = Tree::new("probe-count");
    assert_eq!(tree.probed(), (lines(&[]), MODEL_PROBES));
}
