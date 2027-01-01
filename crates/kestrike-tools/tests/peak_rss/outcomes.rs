//! The runner leaves libtest's log of a test program as that program's outcome record.

use super::*;
use kestrike_tools::selector::{
    Reported, judge_ordinary, judge_run, parse_listing, parse_summaries, read, recorded,
};
use kestrike_tools::text::Text;
use std::borrow::Cow;

const PROGRAM: &str = "noisy-0123456789abcdef";

const NOISY: &str = r#"use std::process::Command;

extern "C" {
    fn write(descriptor: i32, bytes: *const u8, count: usize) -> isize;
}

fn raw(descriptor: i32, bytes: &[u8]) {
    assert_eq!(unsafe { write(descriptor, bytes.as_ptr(), bytes.len()) }, bytes.len() as isize);
}

#[test]
fn quiet() {}

#[test]
#[should_panic]
fn panics() {
    panic!("as the case states")
}

#[test]
IGNORED
fn waits() {}

#[test]
fn writes_to_both_streams() {
    raw(1, b"out");
    raw(2, b"err");
    let child = Command::new("/bin/sh")
        .args(["-c", "printf childout; printf childerr >&2"])
        .status()
        .expect("the shell starts");
    assert!(child.success());
}
"#;

/// `noisy` compiles [`NOISY`] as a libtest program named as Cargo names a test executable. The
/// compile runs through [`bounded`], which starts the compiler at the head of a process group of
/// its own and, past [`LIMIT`], kills that group: a compiler that never returns fails the case
/// there.
fn noisy(dir: &Path) -> std::path::PathBuf {
    let (source, program) = (dir.join("noisy.rs"), dir.join("deps").join(PROGRAM));
    fs::create_dir(dir.join("deps")).expect("the directory is made");
    let attribute = concat!("#[ig", "nore = \"a reason\"]");
    fs::write(&source, NOISY.replace("IGNORED", attribute)).expect("the source is written");
    let rustc = crate::plant_runner::roots::pinned_cargo().with_file_name("rustc");
    let mut compile = Command::new(&rustc);
    compile
        .args(["--edition", "2021", "--test", "-o"])
        .arg(&program)
        .arg(&source)
        .envs(crate::plant_runner::roots::toolchain());
    let built = bounded(compile, LIMIT);
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    program
}

/// `listed` is what `program` lists for `words`, parsed. The program runs through [`bounded`] under
/// [`LIMIT`], so a program that never returns fails its case there.
fn listed(program: &Path, words: &[&str], source: &str) -> Vec<(String, Vec<String>)> {
    let mut listing = Command::new(program);
    listing.args(words);
    let out = bounded(listing, LIMIT);
    assert!(out.status.success(), "{out:?}");
    let header = format!("     Running unittests noisy.rs ({})\n", program.display());
    let text = header + &String::from_utf8(out.stdout).expect("a listing is UTF-8");
    parse_listing(&Text::from(text), source).expect("the listing parses")
}

fn reason(refused: Reported) -> String {
    refused.error.to_string()
}

/// One test thread prints a case's name ahead of the case, so the bytes the case and its child write
/// to the two streams stand between the name and its `ok`. The record's four lines are libtest's.
#[test]
fn a_case_that_writes_to_both_streams_breaks_its_line_of_the_text_and_no_line_of_the_record() {
    let dir = files();
    let program = noisy(&dir.0);
    let records = dir.0.join("records");
    fs::create_dir(&records).expect("the directory is made");
    let mut cmd = launcher(&dir.0, "/bin/sh");
    cmd.args(["-c", "exec \"$@\" 2>&1", "sh", "./runner", "run"])
        .arg(&program)
        .arg("--test-threads=1")
        .env("PATH", &dir.0)
        .env("PEAK_RSS_OUTCOMES", &records);
    let out = run(cmd);
    let printed = String::from_utf8(out.stdout).expect("the run prints UTF-8");
    assert_eq!(out.status.code(), Some(0), "{printed}");
    let broken = "test writes_to_both_streams ... outerrchildoutchilderrok\n";
    assert!(printed.contains(broken), "{printed}");
    let header = format!("     Running unittests noisy.rs ({})\n", program.display());
    let text = Text::from(header + &printed);

    let inventory =
        r#"{"ordinary": {"noisy": {"targets": ["noisy"], "ignored": {"noisy": ["waits"]}}}}"#;
    let inventory = crate_json::parse(inventory).expect("the inventory is JSON");
    let (list, ignored) = (
        listed(&program, &["--list"], "--list"),
        listed(&program, &["--list", "--ignored"], "--ignored"),
    );
    let krate = [Text::from("noisy")];
    let (report, identities) = judge_ordinary(&inventory, &krate, &[], &list, &ignored, None, None)
        .unwrap_or_else(|refused| panic!("{}", reason(refused)));
    let zero = crate_json::Integer::from(0u64);

    let mut summaries = parse_summaries(&text).expect("the run's text parses");
    let on_text = judge_run(report.clone(), &identities, &summaries, &zero, true);
    assert_eq!(
        on_text.map_err(reason),
        Err("noisy reports 2 executed outcomes for a summary of 3".to_owned())
    );

    let names: Vec<_> = fs::read_dir(&records)
        .expect("the directory lists")
        .map(|entry| entry.expect("an entry").file_name())
        .map(|name| name.into_string().expect("a name"))
        .collect();
    let [name] = &names[..] else {
        panic!("one record, not {names:?}");
    };
    let start = name
        .strip_prefix("noisy-0123456789abcdef.")
        .and_then(|rest| rest.strip_suffix(".outcomes"))
        .unwrap_or_else(|| panic!("{name}"));
    assert!(
        !start.is_empty() && start.bytes().all(|byte| byte.is_ascii_digit()),
        "{name}"
    );
    assert_eq!(
        fs::read_to_string(records.join(name)).expect("the record reads"),
        "ok panics\nok quiet\nignored: a reason waits\nok writes_to_both_streams\n"
    );
    let inputs = |path: &Path| read(path).map(Cow::Owned);
    let unread = recorded(&text, &mut summaries, &|_| false, &records, &inputs);
    assert_eq!(
        unread.map_err(|error| error.to_string()),
        Ok(vec![("noisy".to_owned(), 1)])
    );
    let on_record = judge_run(report, &identities, &summaries, &zero, true);
    assert!(on_record.is_ok(), "{:?}", on_record.map_err(reason));
}

#[test]
fn the_runner_hands_a_log_to_a_hashed_name_outside_the_manifest_s_own_harnesses_alone() {
    let dir = files();
    let records = dir.0.join("records");
    fs::create_dir(&records).expect("the directory is made");
    fs::write(
        dir.0.join("Cargo.toml"),
        "[package]\nname = \"member\"\n\n[[test]]\nname = \"own\"\nharness = false\n",
    )
    .expect("the manifest is written");
    let words = "#!/bin/sh\nprintf '%s\\n' \"${PEAK_RSS_OUTCOMES-unset}\" \"$@\"\nexit 3\n";
    for name in ["kestrike-0123abcf", "own-4567", "rust_out"] {
        executable(&dir.0.join(name), words);
    }
    for (name, manifest, logged) in [
        ("kestrike-0123abcf", true, true),
        ("own-4567", true, false),
        ("own-4567", false, true),
        ("rust_out", true, false),
    ] {
        let mut cmd = command(&dir.0, &["run", name, "--", "--test-threads=4"]);
        cmd.env("PEAK_RSS_OUTCOMES", &records);
        if manifest {
            cmd.env("CARGO_MANIFEST_PATH", dir.0.join("Cargo.toml"));
        }
        let out = run(cmd);
        let printed = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(3), "{name}: {out:?}");
        let (given, tail) = ("unset\n--logfile\n/", "/log\n--\n--test-threads=4\n");
        let given = printed.starts_with(given) && printed.ends_with(tail);
        assert_eq!(given, logged, "{name}: {printed}");
        assert!(
            logged || printed == "unset\n--\n--test-threads=4\n",
            "{name}: {printed}"
        );
        let missing = format!("peak-rss: no outcome record of {name} in PEAK_RSS_OUTCOMES=");
        let said = String::from_utf8_lossy(&out.stderr);
        assert_eq!(said.starts_with(&missing), logged, "{name}: {said}");
        let cause = ": No such file or directory\n";
        assert_eq!(said.ends_with(cause), logged, "{name}: {said}");
        let left = fs::read_dir(&records).expect("the directory lists").count();
        assert_eq!(left, 0, "{name}");
    }
}

#[test]
fn the_runner_gives_the_named_target_s_program_its_test_threads_and_no_other_program() {
    let dir = files();
    let words = "#!/bin/sh\nprintf '%s\\n' \"${PEAK_RSS_THREADS-unset}\" \"$@\"\n";
    for name in [
        "tools-0123abcf",
        "tools_extra-0123abcf",
        "extra-tools-0123abcf",
        "tools",
    ] {
        executable(&dir.0.join(name), words);
    }
    for (name, setting, records, given) in [
        ("tools-0123abcf", "tools=8", true, true),
        ("tools-0123abcf", "tools=8", false, false),
        ("tools-0123abcf", "", true, false),
        ("tools_extra-0123abcf", "tools=8", true, false),
        ("extra-tools-0123abcf", "tools=8", true, false),
        ("tools", "tools=8", true, false),
    ] {
        let mut cmd = command(&dir.0, &["run", name, "last"]);
        cmd.env("PEAK_RSS_THREADS", setting);
        if records {
            cmd.env("PEAK_RSS_OUTCOMES", &dir.0);
        }
        let out = run(cmd);
        let printed = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{name}: {out:?}");
        assert!(printed.starts_with("unset\n"), "{name}: {printed}");
        let tail = "\n--test-threads\n8\nlast\n";
        assert_eq!(printed.ends_with(tail), given, "{name}: {printed}");
        assert_eq!(
            printed.contains("--test-threads"),
            given,
            "{name}: {printed}"
        );
    }
}
