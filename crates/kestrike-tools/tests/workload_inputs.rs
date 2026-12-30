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
    // A help word as the one word is answered with the usage text on standard output. The tool
    // that reads a workload file of the word's name ends 2 with
    // `workload-inputs: -h: No such file or directory (os error 2)`.
    for word in ["-h", "--help"] {
        let (code, out, err) = ran(&top, &[word]);
        assert_eq!((code, err.as_str()), (Some(0), ""), "{word}");
        assert!(
            out.starts_with("usage: workload-inputs WORKLOAD\n") && out.ends_with("names.\n"),
            "{word}: {out}"
        );
    }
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

fn git_command(top: &Path, words: &[&str]) -> Command {
    let mut git = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            git.env_remove(name);
        }
    }
    crate::git_support::unmaintained(&mut git)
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
        .stdin(Stdio::null());
    git
}

fn git(top: &Path, words: &[&str]) -> String {
    let output = git_command(top, words).output().expect("git starts");
    let told = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "{words:?}: {told}");
    String::from_utf8(output.stdout)
        .expect("git writes text")
        .trim()
        .to_owned()
}

fn stored(top: &Path, scratch: &Path, bytes: &[u8]) -> String {
    let file = scratch.join("object");
    fs::write(&file, bytes).expect("the object's bytes are written");
    let file = file.to_str().expect("the path is UTF-8");
    git(top, &["hash-object", "-w", file])
}

fn literal_tree(top: &Path, scratch: &Path, entries: &[(&str, &str)]) -> String {
    let mut bytes = Vec::new();
    for (entry, id) in entries {
        bytes.extend_from_slice(entry.as_bytes());
        bytes.push(0);
        let digit = |at: usize| u8::from_str_radix(&id[at..at + 2], 16).expect("an id is hex");
        bytes.extend((0..id.len()).step_by(2).map(digit));
    }
    let file = scratch.join("tree");
    fs::write(&file, bytes).expect("the tree's bytes are written");
    let file = file.to_str().expect("the path is UTF-8");
    git(
        top,
        &["hash-object", "-t", "tree", "-w", "--literally", file],
    )
}

const FIXTURE: &str = "KESTRIKE_TOOLS_WORKLOAD_INPUTS_FIXTURE";

const INHERITED: &str =
    "the_fixture_s_git_reads_its_own_directory_under_git_variables_that_name_another";

#[test]
fn the_fixture_s_git_reads_its_own_directory_under_git_variables_that_name_another() {
    if let Some(top) = crate::restart::started_again(FIXTURE) {
        git(&top, &["init", "--quiet"]);
        fs::write(top.join("kept"), "the fixture's file\n").expect("the file is written");
        git(&top, &["add", "kept"]);
        git(&top, &["commit", "--quiet", "-m", "the fixture's commit"]);
        return;
    }
    let scratch = Scratch::within(scratch_root(), "workload-inputs");
    let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let [top, other] = ["top", "other"].map(|name| {
        let made = root.join(name);
        fs::create_dir(&made).expect("the directory is made");
        made
    });
    git(&other, &["init", "--quiet"]);
    fs::write(other.join("held"), "the second repository's file\n").expect("written");
    git(&other, &["add", "held"]);
    git(&other, &["commit", "--quiet", "-m", "the second commit"]);
    let sentinel = other.join(".git/index");
    let before = fs::read(&sentinel).expect("the second repository holds an index");
    let head = git(&other, &["rev-parse", "HEAD"]);
    let case = crate::case_id(module_path!(), INHERITED);
    crate::restart::expect_child(&top);
    let ran = Command::new(std::env::current_exe().expect("the test executable is known"))
        .args(["--exact", &case, "--test-threads", "1"])
        .env(FIXTURE, &top)
        .env("GIT_DIR", other.join(".git"))
        .env("GIT_INDEX_FILE", &sentinel)
        .output()
        .expect("the test executable starts");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(
        fs::read(&sentinel).expect("the index reads") == before,
        "the fixture's Git wrote the inherited index:\n{said}"
    );
    assert_eq!(
        git(&other, &["rev-parse", "HEAD"]),
        head,
        "the fixture's Git moved the inherited repository's head:\n{said}"
    );
    assert!(
        ran.status.success() && said.contains("test result: ok. 1 passed;"),
        "the started process ran the fixture's three commands:\n{said}"
    );
    assert!(
        !crate::restart::unclaimed(&top),
        "the started process claimed the token of the fixture's directory:\n{said}"
    );
    assert_eq!(
        git(&top, &["log", "-1", "--format=%s"]),
        "the fixture's commit"
    );
}

#[test]
fn the_commit_form_refuses_a_tag_of_a_blob_s_size_in_the_place_of_a_listed_file() {
    let content = [b'a'; 400];
    let rows: [(&str, &[u8]); 1] = [("a.rs", &content)];
    let (scratch, workload) = laid(&rows);
    let top = scratch.0.join("top");
    git(&top, &["init", "--quiet"]);
    let blob = stored(&top, &scratch.0, &content);
    let listed = stored(
        &top,
        &scratch.0,
        &fs::read(&workload).expect("the workload file reads"),
    );
    git(&top, &["tag", "-a", "-m", "x", "first0", &blob]);
    let short: usize = git(&top, &["cat-file", "-s", "refs/tags/first0"])
        .parse()
        .expect("a size");
    let message = "x".repeat(content.len() - short + 1);
    git(&top, &["tag", "-a", "-m", &message, "padded", &blob]);
    let tag = git(&top, &["rev-parse", "refs/tags/padded"]);
    assert_eq!(git(&top, &["cat-file", "-t", &tag]), "tag");
    assert_eq!(
        git(&top, &["cat-file", "-s", &tag]),
        content.len().to_string(),
        "the tag has the size of the blob it names"
    );
    let commit_of = |file: &str| {
        let entries = [("100644 a.rs", file), ("100644 workload.json", &listed)];
        let root = literal_tree(&top, &scratch.0, &entries);
        git(&top, &["commit-tree", "-m", "a tree", &root])
    };
    let at = |commit: &str| ran(&top, &["--commit", commit, "workload.json"]);
    assert_eq!(
        at(&commit_of(&blob)),
        (Some(0), String::new(), String::new())
    );
    let (code, out, err) = at(&commit_of(&tag));
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    assert!(
        err.contains("a.rs: the object that the commit lists at the path is no blob"),
        "{err}"
    );
}

#[test]
fn the_commit_form_gives_exit_2_for_a_root_entry_named_as_a_path_below_a_directory() {
    let (scratch, workload) = laid(&[("src/b.rs", b"fn b() {}\n")]);
    let top = scratch.0.join("top");
    git(&top, &["init", "--quiet"]);
    let below = stored(&top, &scratch.0, b"fn a() {}\n");
    let slashed = stored(&top, &scratch.0, b"fn b() {}\n");
    let listed = stored(
        &top,
        &scratch.0,
        &fs::read(&workload).expect("the workload file reads"),
    );
    let tree = |entries: &[(&str, &str)]| literal_tree(&top, &scratch.0, entries);
    let commit_of = |root: &str| git(&top, &["commit-tree", "-m", "a tree", root]);
    let whole = tree(&[("100644 a.rs", &below), ("100644 b.rs", &slashed)]);
    let sound = commit_of(&tree(&[
        ("40000 src", &whole),
        ("100644 workload.json", &listed),
    ]));
    let alone = tree(&[("100644 a.rs", &below)]);
    let malformed = commit_of(&tree(&[
        ("40000 src", &alone),
        ("100644 src/b.rs", &slashed),
        ("100644 workload.json", &listed),
    ]));
    let found = |commit: &str| {
        git_command(&top, &["cat-file", "-e", &format!("{commit}:src/b.rs")])
            .stderr(Stdio::null())
            .status()
            .expect("git starts")
            .success()
    };
    assert!(found(&sound), "Git finds src/b.rs in the sound commit");
    assert!(!found(&malformed), "Git finds no src/b.rs in the commit");
    let at = |commit: &str| ran(&top, &["--commit", commit, "workload.json"]);
    assert_eq!(at(&sound), (Some(0), String::new(), String::new()));
    let (code, out, err) = at(&malformed);
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
    assert!(
        err.starts_with(&format!(
            "workload-inputs: git rev-parse --verify --default {malformed}:src/b.rs: "
        )),
        "{err}"
    );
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
    fs::write(top.join("workload.json"), b"no JSON").expect("the checkout's copy is rewritten");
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
