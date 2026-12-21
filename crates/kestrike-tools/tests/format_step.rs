//! The format step and the rustfmt it starts.
//!
//! `AGENTS.md` writes the step that formats the checkout's Rust files and `REVIEW.md` the step
//! that checks the tracked ones. Each hands its list of files to several rustfmt processes at
//! once, with the option `skip_children=true`. Without the option rustfmt also formats each module
//! a file it is handed declares, so two processes could read and write one file. rustfmt lists the
//! option as unstable and takes it from `--config` on a stable toolchain. The cases hold the
//! rustfmt that the host's `PATH` names to that reading, and hold the two commands to the option.
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;

/// The option that holds rustfmt to the files it is handed.
const OPTION: &str = "skip_children=true";

/// A file that declares one module and is formatted as it stands.
const PARENT: &str = "mod child;\n";

/// The declared module as a case writes it, and as rustfmt formats it.
const CHILD: (&str, &str) = ("fn  child( ){}\n", "fn child() {}\n");

/// A directory of the case's own that holds `parent.rs` and an unformatted `child.rs`; drop
/// removes it.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        let tree = Self(fresh(scratch_root(), "format-step-"));
        fs::write(tree.0.join("parent.rs"), PARENT).expect("the parent is written");
        fs::write(tree.0.join("child.rs"), CHILD.0).expect("the child is written");
        tree
    }

    /// `rustfmt` runs the host's rustfmt in the tree with `args` and returns its exit code and
    /// its standard output.
    fn rustfmt(&self, args: &[&str]) -> (Option<i32>, String) {
        let output = Command::new("timeout")
            .args(["-k", "5", "60", "rustfmt"])
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("rustfmt starts");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    }

    fn child(&self) -> String {
        fs::read_to_string(self.0.join("child.rs")).expect("the child reads")
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The first check is the control: without the option rustfmt reaches the child through its
/// parent and reports it, so a rustfmt that ignored the option would fail the checks behind it.
#[test]
fn rustfmt_under_the_option_formats_the_file_it_is_handed_and_no_module_the_file_declares() {
    let tree = Tree::new();
    let (code, printed) = tree.rustfmt(&["--check", "parent.rs"]);
    assert_eq!(code, Some(1), "{printed}");
    assert!(printed.contains("child.rs"), "{printed}");

    let option = ["--config", OPTION];
    assert_eq!(
        tree.rustfmt(&[&option[..], &["--check", "parent.rs"]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(
        tree.rustfmt(&[&option[..], &["parent.rs"]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(tree.child(), CHILD.0);

    assert_eq!(
        tree.rustfmt(&[&option[..], &["child.rs"]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(tree.child(), CHILD.1);
}

/// A command splits the list where it gives `xargs` a count of processes with `-P`.
#[test]
fn each_format_command_that_splits_the_list_over_processes_keeps_the_option() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for guide in ["AGENTS.md", "REVIEW.md"] {
        let text = fs::read_to_string(top.join(guide)).expect("the guide reads");
        let split: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("xargs -0 -P ") && line.contains("rustfmt"))
            .collect();
        assert_eq!(split.len(), 1, "{guide} writes one such command: {split:?}");
        assert!(
            split[0].contains(&format!("rustfmt --config {OPTION}"))
                || split[0].contains(&format!("rustfmt --check --config {OPTION}")),
            "{guide}: {}",
            split[0]
        );
    }
}
