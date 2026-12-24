#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn ran(top: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new("timeout")
        .args(["-k", "5", "60", BINARY])
        .arg(top)
        .arg("workload-inputs")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("the tools binary starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn laid(rows: &[(&str, &[u8])]) -> (Scratch, String) {
    let scratch = Scratch::within(scratch_root(), "workload-inputs");
    let top = scratch.0.join("top");
    fs::create_dir_all(top.join("src")).expect("the top is made");
    fs::write(top.join("src/a.rs"), b"fn a() {}\n").expect("the source is written");
    fs::write(top.join("rules.md"), b"the rules\n").expect("the rules are written");
    let stated: Vec<String> = (rows.iter())
        .map(|(path, bytes)| format!(r#"{{"path": "{path}", "sha256": "{}"}}"#, hexdigest(bytes)))
        .collect();
    let text = format!(r#"{{"kind": "nvme", "inputs": [{}]}}"#, stated.join(", "));
    let workload = scratch.0.join("workload.json");
    fs::write(&workload, text).expect("the workload file is written");
    let workload = workload.to_str().expect("the path is UTF-8").to_owned();
    (scratch, workload)
}

#[test]
fn rows_that_hold_their_files_digests_exit_0_with_both_streams_empty() {
    let (scratch, workload) = laid(&[("src/a.rs", b"fn a() {}\n"), ("rules.md", b"the rules\n")]);
    assert_eq!(
        ran(&scratch.0.join("top"), &[&workload]),
        (Some(0), String::new(), String::new())
    );
}

#[test]
fn a_row_off_its_file_or_with_no_file_exits_1_with_its_line_on_standard_output_alone() {
    let rows: [(&str, &[u8]); 3] = [
        ("src/a.rs", b"fn a() {}\n"),
        ("rules.md", b"older rules\n"),
        ("src/gone.rs", b""),
    ];
    let (scratch, workload) = laid(&rows);
    let lines = format!(
        "rules.md: the file holds {}, and the row states {}\n\
         src/gone.rs: no file stands at the path\n",
        hexdigest(b"the rules\n"),
        hexdigest(b"older rules\n")
    );
    assert_eq!(
        ran(&scratch.0.join("top"), &[&workload]),
        (Some(1), lines, String::new())
    );
}

#[test]
fn a_usage_fault_a_refused_workload_file_and_a_linked_input_exit_2_with_one_refusal() {
    let (scratch, workload) = laid(&[("src/link.rs", b"fn a() {}\n")]);
    let top = scratch.0.join("top");
    std::os::unix::fs::symlink("a.rs", top.join("src/link.rs")).expect("the link is made");
    let linked = "workload-inputs: src/link.rs: \"src/link.rs\" is a symbolic link\n";
    assert_eq!(
        ran(&top, &[&workload]),
        (Some(2), String::new(), linked.to_owned())
    );
    for args in [&[][..], &[workload.as_str(), workload.as_str()]] {
        let (code, out, err) = ran(&top, args);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{args:?}");
        assert!(
            err.starts_with("workload-inputs: usage: workload-inputs WORKLOAD\n"),
            "{err}"
        );
    }
    let twice = scratch.0.join("twice.json");
    fs::write(&twice, r#"{"inputs": [], "inputs": []}"#).expect("the file is written");
    let twice = twice.to_str().expect("the path is UTF-8");
    let refused = format!(
        "workload-inputs: {twice}: the workload file is no JSON of single keys: repeated \
         member inputs\n"
    );
    assert_eq!(ran(&top, &[twice]), (Some(2), String::new(), refused));
}

fn git(top: &Path, words: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(top)
        .args([
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
        ])
        .args(words)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    let told = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{words:?}: {told}");
    String::from_utf8(output.stdout)
        .expect("git writes text")
        .trim()
        .to_owned()
}

#[test]
fn the_commit_form_reads_the_workload_and_each_row_s_file_from_the_commit_s_tree() {
    let rows: [(&str, &[u8]); 2] = [("src/a.rs", b"fn a() {}\n"), ("rules.md", b"the rules\n")];
    let (scratch, workload) = laid(&rows);
    let top = scratch.0.join("top");
    fs::copy(&workload, top.join("workload.json")).expect("the workload file is copied");
    git(&top, &["init", "--quiet"]);
    git(&top, &["add", "."]);
    git(&top, &["commit", "--quiet", "-m", "the sealed rows"]);
    let sealed = git(&top, &["rev-parse", "HEAD"]);
    let sound = (Some(0), String::new(), String::new());
    let at = |commit: &str| ran(&top, &["--commit", commit, "workload.json"]);
    assert_eq!(at(&sealed), sound);
    fs::write(top.join("rules.md"), b"newer rules\n").expect("the rules are rewritten");
    assert_eq!(at(&sealed), sound, "the working tree's file is left unread");
    assert_eq!(ran(&top, &[&workload]).0, Some(1));
    git(&top, &["add", "rules.md"]);
    git(&top, &["rm", "--quiet", "src/a.rs"]);
    git(
        &top,
        &[
            "commit",
            "--quiet",
            "-m",
            "the rules move and a source goes",
        ],
    );
    let moved = git(&top, &["rev-parse", "HEAD"]);
    let lines = format!(
        "src/a.rs: no file stands at the path\n\
         rules.md: the file holds {}, and the row states {}\n",
        hexdigest(b"newer rules\n"),
        hexdigest(b"the rules\n")
    );
    assert_eq!(at(&moved), (Some(1), lines, String::new()));
    assert_eq!(at(&sealed), sound);
    let tree = git(&top, &["rev-parse", &format!("{sealed}^{{tree}}")]);
    for (commit, why) in [
        (&sealed[..12], "is no full object id"),
        (tree.as_str(), "the object store holds no commit"),
        ("HEAD", "is no full object id"),
    ] {
        let (code, out, err) = at(commit);
        assert_eq!((code, out.as_str()), (Some(2), ""), "{commit}: {err}");
        assert!(err.contains(why), "{commit}: {err}");
    }
    let (code, out, err) = ran(&top, &["--commit", &sealed, "absent.json"]);
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    assert!(err.contains("holds no file at the path"), "{err}");
    std::os::unix::fs::symlink("workload.json", top.join("linked.json")).expect("the link");
    git(&top, &["add", "linked.json"]);
    git(
        &top,
        &["commit", "--quiet", "-m", "a link to the workload file"],
    );
    let linked = git(&top, &["rev-parse", "HEAD"]);
    let (code, out, err) = ran(&top, &["--commit", &linked, "linked.json"]);
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    assert!(
        err.contains("the commit holds no regular file at the path"),
        "{err}"
    );
}
