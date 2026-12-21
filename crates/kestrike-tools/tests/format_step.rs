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
const OPTION: [&str; 2] = ["--config", "skip_children=true"];

/// The files of a case's tree, each with its text as rustfmt leaves it and with the same text
/// unformatted: a file that declares a module, the module it declares, and a file that no `mod`
/// line names.
const FILES: [(&str, &str, &str); 3] = [
    (
        "parent.rs",
        "mod child;\nfn parent() {}\n",
        "mod child;\nfn  parent( ){}\n",
    ),
    ("child.rs", "fn child() {}\n", "fn  child( ){}\n"),
    ("lone.rs", "fn lone() {}\n", "fn  lone( ){}\n"),
];

/// A directory of the case's own that holds [`FILES`], each formatted; drop removes it.
struct Tree(PathBuf);

impl Tree {
    fn new() -> Self {
        let tree = Self(fresh(scratch_root(), "format-step-"));
        for (name, formatted, _) in FILES {
            tree.write(name, formatted);
        }
        tree
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).expect("the file is written");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("the file reads")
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
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `names` holds where `printed` names the file `name` of [`FILES`] and no other.
fn names(printed: &str, name: &str) -> bool {
    FILES
        .iter()
        .all(|(file, _, _)| printed.contains(file) == (*file == name))
}

/// The first check is the control: without the option rustfmt reaches the child through its
/// parent and reports it, so a rustfmt that ignored the option would fail the checks behind it.
#[test]
fn rustfmt_under_the_option_formats_the_file_it_is_handed_and_no_module_the_file_declares() {
    let tree = Tree::new();
    let (child, formatted, unformatted) = FILES[1];
    tree.write(child, unformatted);
    let (code, printed) = tree.rustfmt(&["--check", "parent.rs"]);
    assert_eq!(code, Some(1), "{printed}");
    assert!(names(&printed, child), "{printed}");

    assert_eq!(
        tree.rustfmt(&[&OPTION[..], &["--check", "parent.rs"]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(
        tree.rustfmt(&[&OPTION[..], &["parent.rs"]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(tree.read(child), unformatted);

    assert_eq!(
        tree.rustfmt(&[&OPTION[..], &[child]].concat()),
        (Some(0), String::new())
    );
    assert_eq!(tree.read(child), formatted);
}

/// The step hands rustfmt every file, so the option changes no verdict: with one file unformatted
/// at a time, rustfmt names that file alone with the option and without it, and with the option it
/// names the file once and formats it.
#[test]
fn rustfmt_over_the_whole_list_gives_one_verdict_with_the_option_and_without_it() {
    let tree = Tree::new();
    let list = FILES.map(|(name, _, _)| name);
    let without = [&["--check"][..], &list[..]].concat();
    let with = [&OPTION[..], &without].concat();
    assert_eq!(tree.rustfmt(&without), (Some(0), String::new()));
    assert_eq!(tree.rustfmt(&with), (Some(0), String::new()));

    for (name, _, unformatted) in FILES {
        tree.write(name, unformatted);
        let (code, printed) = tree.rustfmt(&without);
        assert_eq!(code, Some(1), "{name}: {printed}");
        assert!(names(&printed, name), "{name}: {printed}");
        let (code, printed) = tree.rustfmt(&with);
        assert_eq!(code, Some(1), "{name}: {printed}");
        assert!(names(&printed, name), "{name}: {printed}");
        assert_eq!(printed.matches("Diff in ").count(), 1, "{name}: {printed}");

        assert_eq!(
            tree.rustfmt(&[&OPTION[..], &list[..]].concat()),
            (Some(0), String::new())
        );
        for (file, formatted, _) in FILES {
            assert_eq!(tree.read(file), formatted, "{name}: {file}");
        }
    }
}

/// A command splits the list where it gives `xargs` a count of processes with `-P`.
#[test]
fn each_format_command_that_splits_the_list_over_processes_keeps_the_option() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let option = OPTION.join(" ");
    for guide in ["AGENTS.md", "REVIEW.md"] {
        let text = fs::read_to_string(top.join(guide)).expect("the guide reads");
        let split: Vec<&str> = text
            .lines()
            .filter(|line| line.contains("xargs -0 -P ") && line.contains("rustfmt"))
            .collect();
        assert_eq!(split.len(), 1, "{guide} writes one such command: {split:?}");
        assert!(
            split[0].contains(&format!("rustfmt {option}"))
                || split[0].contains(&format!("rustfmt --check {option}")),
            "{guide}: {}",
            split[0]
        );
    }
}
