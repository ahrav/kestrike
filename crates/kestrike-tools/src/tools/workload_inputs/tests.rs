use std::fs;
use std::io;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use super::{
    INPUT_MAX_BYTES, Row, USAGE, WORKLOAD_MAX_BYTES, committed, committed_of, differing, judged,
    rows,
};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

fn workload(inputs: &str) -> String {
    format!(r#"{{"kind": "nvme", "inputs": {inputs}, "seeds": [1]}}"#)
}

fn row(path: &str, bytes: &[u8]) -> String {
    format!(r#"{{"path": "{path}", "sha256": "{}"}}"#, hexdigest(bytes))
}

#[test]
fn rows_are_objects_of_a_normal_path_and_a_lowercase_digest_each_path_once() {
    let digest = hexdigest(b"a");
    let read = rows(workload(&format!("[{}, {}]", row("a/b.rs", b"a"), row("c", b"a"))).as_bytes());
    let stated = |path: &str| Row {
        path: path.to_owned(),
        sha256: digest.clone(),
    };
    assert_eq!(read, Ok(vec![stated("a/b.rs"), stated("c")]));
    assert_eq!(rows(workload("[]").as_bytes()), Ok(Vec::new()));
    let form = "inputs[0] is no object of the two strings path and sha256";
    let upper = digest.to_uppercase();
    let short = &digest[..63];
    let refusals = [
        (b"\xff".to_vec(), "the workload file is no UTF-8: "),
        (
            b"{".to_vec(),
            "the workload file is no JSON of single keys: ",
        ),
        (
            br#"{"inputs": [], "inputs": []}"#.to_vec(),
            "the workload file is no JSON of single keys: repeated member inputs",
        ),
        (b"[]".to_vec(), "the workload file holds no JSON object"),
        (
            br#"{"kind": "nvme"}"#.to_vec(),
            "the workload file holds no array inputs",
        ),
        (
            br#"{"inputs": {}}"#.to_vec(),
            "the workload file holds no array inputs",
        ),
        (workload("[3]").into_bytes(), form),
        (workload(r#"[{"path": "a"}]"#).into_bytes(), form),
        (
            workload(&format!(r#"[{{"path": 1, "sha256": "{digest}"}}]"#)).into_bytes(),
            form,
        ),
        (
            workload(&format!(
                r#"[{{"path": "a", "sha256": "{digest}", "size": 1}}]"#
            ))
            .into_bytes(),
            form,
        ),
        (
            workload(&format!(r#"[{{"path": "a", "sha256": "{upper}"}}]"#)).into_bytes(),
            "inputs[0].sha256 ",
        ),
        (
            workload(&format!(r#"[{{"path": "a", "sha256": "{short}"}}]"#)).into_bytes(),
            "inputs[0].sha256 ",
        ),
        (
            workload(&format!("[{}, {}]", row("a", b"a"), row("a", b"b"))).into_bytes(),
            "inputs states the path \"a\" twice",
        ),
    ];
    for (bytes, opening) in refusals {
        let refused = rows(&bytes).expect_err("the workload file is refused");
        assert!(refused.starts_with(opening), "{opening}: {refused}");
    }
    for path in [
        "", "/a", "a/", "a//b", "./a", "a/../b", "..", "a\\nb", "a\\u0000",
    ] {
        let text = workload(&format!(r#"[{{"path": "{path}", "sha256": "{digest}"}}]"#));
        let refused = rows(text.as_bytes()).expect_err("the path is refused");
        assert!(
            refused.starts_with("inputs[0].path ")
                && refused.ends_with(" is no path of normal components below the top"),
            "{path:?}: {refused}"
        );
    }
}

fn planted(files: &[(&str, &[u8])]) -> Scratch {
    let scratch = Scratch::new("workload-inputs");
    for (path, bytes) in files {
        let file = scratch.0.join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(file, bytes).expect("the file is written");
    }
    scratch
}

fn listed(top: &Path, inputs: &str) -> Result<Vec<String>, String> {
    differing(
        top,
        &rows(workload(inputs).as_bytes()).expect("the rows read"),
    )
}

#[test]
fn a_row_whose_file_differs_or_is_absent_is_one_line_and_every_other_row_none() {
    let tree = planted(&[("src/a.rs", b"fn a() {}\n"), ("b.md", b"b\n")]);
    let held = format!(
        "[{}, {}]",
        row("src/a.rs", b"fn a() {}\n"),
        row("b.md", b"b\n")
    );
    assert_eq!(listed(&tree.0, &held), Ok(Vec::new()));
    let moved = format!(
        "[{}, {}, {}, {}]",
        row("src/a.rs", b"fn a() {}"),
        row("b.md", b"b\n"),
        row("src/gone.rs", b""),
        row("b.md/below", b"")
    );
    let lines = [
        format!(
            "src/a.rs: the file holds {}, and the row states {}",
            hexdigest(b"fn a() {}\n"),
            hexdigest(b"fn a() {}")
        ),
        "src/gone.rs: no file stands at the path".to_owned(),
        "b.md/below: no file stands at the path".to_owned(),
    ];
    assert_eq!(listed(&tree.0, &moved), Ok(lines.to_vec()));
}

#[test]
fn a_link_a_directory_or_a_file_past_the_limit_at_a_row_s_path_ends_the_check() {
    let tree = planted(&[("src/a.rs", b"a\n"), ("held/b.rs", b"b\n")]);
    std::os::unix::fs::symlink("a.rs", tree.0.join("src/link.rs")).expect("the link is made");
    std::os::unix::fs::symlink("held", tree.0.join("linked")).expect("the link is made");
    for (path, reason) in [
        (
            "src/link.rs",
            "src/link.rs: \"src/link.rs\" is a symbolic link",
        ),
        ("linked/b.rs", "linked/b.rs: \"linked\" is a symbolic link"),
        ("src", "src: [Errno 21] Is a directory"),
    ] {
        let refused = listed(&tree.0, &format!("[{}]", row(path, b"a\n")));
        assert_eq!(refused, Err(reason.to_owned()), "{path}");
    }
    let long = tree.0.join("long.bin");
    let file = fs::File::create(&long).expect("the file is made");
    file.set_len(INPUT_MAX_BYTES + 1)
        .expect("the file is sized");
    let refused = listed(&tree.0, &format!("[{}]", row("long.bin", b"")));
    let limit = format!("long.bin: it holds more than {INPUT_MAX_BYTES} bytes");
    assert_eq!(refused, Err(limit));
}

#[test]
fn the_workload_file_is_read_under_its_limit_and_its_refusals_name_it() {
    let tree = planted(&[("src/a.rs", b"a\n")]);
    let file = tree.0.join("workload.json");
    fs::write(&file, workload(&format!("[{}]", row("src/a.rs", b"a\n")))).expect("written");
    assert_eq!(judged(&tree.0, &file), Ok(Vec::new()));
    let shown = file.display();
    fs::write(&file, "[]").expect("written");
    let refused = format!("{shown}: the workload file holds no JSON object");
    assert_eq!(judged(&tree.0, &file), Err(refused));
    let padded = " ".repeat(usize::try_from(WORKLOAD_MAX_BYTES).expect("a length") + 1);
    fs::write(&file, padded).expect("written");
    let refused = format!("{shown}: it holds more than {WORKLOAD_MAX_BYTES} bytes");
    assert_eq!(judged(&tree.0, &file), Err(refused));
    let absent = tree.0.join("absent.json");
    let refused = judged(&tree.0, &absent).expect_err("an absent workload file");
    assert!(
        refused.starts_with(&format!("{}: ", absent.display())),
        "{refused}"
    );
    for stated in ["more than 1048576 bytes", "more than 67108864 bytes"] {
        assert!(USAGE.contains(stated), "{stated}");
    }
}

#[test]
fn a_constant_outside_json_and_a_top_that_is_no_directory_end_the_check() {
    let tree = planted(&[("src/a.rs", b"a\n")]);
    let sound = workload(&format!("[{}]", row("src/a.rs", b"a\n")));
    assert_eq!(rows(sound.as_bytes()).map(|rows| rows.len()), Ok(1));
    for constant in ["NaN", "Infinity", "-Infinity"] {
        let other = sound.replacen("[1]", &format!("[{constant}]"), 1);
        assert_ne!(other, sound);
        let refused = rows(other.as_bytes()).expect_err(constant);
        assert!(
            refused.starts_with("the workload file is no JSON the measuring tools read: "),
            "{constant}: {refused}"
        );
    }
    let file = tree.0.join("workload.json");
    fs::write(&file, &sound).expect("written");
    assert_eq!(judged(&tree.0, &file), Ok(Vec::new()));
    for top in [tree.0.join("absent"), tree.0.join("src/a.rs")] {
        let refused = format!("the top {} is no directory that reads", top.display());
        assert_eq!(judged(&top, &file), Err(refused));
    }
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const LISTED: &str = "89abcdef0123456789abcdef0123456789abcdef";

fn stand_in(script: &str) -> impl Fn(&[&str], bool) -> io::Result<Child> + '_ {
    move |args, _| {
        Command::new("sh")
            .args(["-c", script, "git"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }
}

fn scripted(marker: &Path, kind: &str) -> String {
    let text = workload("[]");
    format!(
        "case $1 in rev-parse) case $4 in *:*) printf '{LISTED}\\n';; *) printf '{COMMIT}\\n';; \
         esac;; ls-tree) printf '100644 blob {LISTED}\\tw.json\\0';; cat-file) case $2 in -t) \
         printf '{kind}';; -s) : > '{marker}'; printf '{size}\\n';; blob) printf '%s' \
         '{text}';; esac;; esac",
        marker = marker.display(),
        size = text.len(),
    )
}

#[test]
fn a_listing_within_its_byte_bound_is_read_and_one_byte_more_ends_the_check_ahead_of_a_blob() {
    let scratch = Scratch::new("workload-inputs");
    let marker = scratch.0.join("sized");
    let script = scripted(&marker, "blob\\n");
    let start = stand_in(&script);
    let record = format!("100644 blob {LISTED}\tw.json\0");
    let most = u64::try_from(record.len()).expect("a record's length");
    let above = committed_of(&start, COMMIT, "w.json", most - 1).expect_err("one byte more");
    let bound = format!("Git wrote more than {} bytes to standard output", most - 1);
    assert!(above.contains(&bound), "{above}");
    assert!(
        !marker.exists(),
        "a blob's size is asked behind the refusal"
    );
    assert_eq!(committed_of(&start, COMMIT, "w.json", most), Ok(Vec::new()));
    assert!(marker.exists(), "the sound run asks the blob's size");
}

#[test]
fn a_listed_object_that_git_states_as_no_blob_ends_the_check_ahead_of_its_size() {
    let scratch = Scratch::new("workload-inputs");
    for kind in ["tag\\n", "tree\\n", "commit\\n", "", "blob", "blob\\n\\n"] {
        let marker = scratch.0.join("sized");
        let script = scripted(&marker, kind);
        let refused = committed(&stand_in(&script), COMMIT, "w.json").expect_err(kind);
        assert_eq!(
            refused, "w.json: the object that the commit lists at the path is no blob",
            "{kind}"
        );
        assert!(!marker.exists(), "{kind}: the size is asked of no blob");
    }
    let marker = scratch.0.join("sized");
    let script = scripted(&marker, "blob\\n");
    assert_eq!(
        committed(&stand_in(&script), COMMIT, "w.json"),
        Ok(Vec::new())
    );
}
