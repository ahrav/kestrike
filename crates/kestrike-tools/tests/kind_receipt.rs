#![cfg(target_os = "linux")]

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const USAGE: &str = "usage: kind-receipt check KIND [LOCK-SHA256 LISTING-SHA256] | kind-receipt seed KIND COMMIT LOCK-SHA256 LISTING-SHA256\n";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("kind-receipt-", &root).expect("the scratch directory is made"))
    }

    fn kind(&self, lock: &str, listing: &str) -> [String; 2] {
        let kind = self.0.join("kind");
        fs::create_dir(&kind).unwrap();
        fs::write(kind.join("start-form.lock"), lock).unwrap();
        fs::write(kind.join("closure.txt"), listing).unwrap();
        [hexdigest(lock.as_bytes()), hexdigest(listing.as_bytes())]
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ran(dir: &Path, umask: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("/bin/sh")
        .args([
            "-c",
            "umask \"$1\" && shift && exec \"$@\"",
            "sh",
            umask,
            BINARY,
        ])
        .arg(top)
        .arg("kind-receipt")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("the tool starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn passed() -> (Option<i32>, String, String) {
    (Some(0), String::new(), String::new())
}

fn refused(line: &str) -> (Option<i32>, String, String) {
    (Some(1), String::new(), format!("kind-receipt: {line}\n"))
}

#[test]
fn the_tool_seeds_a_receipt_at_mode_0644_under_each_umask_and_checks_it_by_each_spelling() {
    for umask in ["000", "022", "077"] {
        let scratch = Scratch::new();
        let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
        let seeded = ran(
            &scratch.0,
            umask,
            &["seed", "kind", COMMIT, &lock, &listing],
        );
        assert_eq!(seeded, passed(), "the seeding under a umask of {umask}");
        let seed = scratch.0.join("kind.seed");
        assert_eq!(
            fs::read_to_string(&seed).unwrap(),
            format!("seeded {COMMIT}\n{lock}  start-form.lock\n{listing}  closure.txt\n")
        );
        let mode = fs::metadata(&seed).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o644, "the receipt's mode under a umask of {umask}");
        let whole = scratch.0.join("kind");
        for named in ["kind", "./kind", "kind/", whole.to_str().unwrap()] {
            let checked = ran(&scratch.0, umask, &["check", named]);
            assert_eq!(
                checked,
                passed(),
                "the check of {named} under a umask of {umask}"
            );
        }
        symlink("kind", scratch.0.join("kind-link")).unwrap();
        fs::copy(&seed, scratch.0.join("kind-link.seed")).unwrap();
        for named in ["kind-link", "kind-link/"] {
            let checked = ran(&scratch.0, umask, &["check", named]);
            assert_eq!(checked, refused("kind-link is no directory"), "{named}");
        }
    }
}

#[test]
fn each_refusal_is_one_line_on_standard_error_behind_exit_1() {
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    let seed = ["seed", "kind", COMMIT, lock.as_str(), listing.as_str()];
    assert_eq!(ran(&scratch.0, "022", &seed), passed());
    assert_eq!(
        ran(&scratch.0, "022", &seed),
        refused("kind.seed stands, the receipt of an earlier seeding")
    );
    let check = |row: &str, line: &str| {
        assert_eq!(
            ran(&scratch.0, "022", &["check", "kind"]),
            refused(line),
            "{row}"
        );
    };
    let receipt = scratch.0.join("kind.seed");
    fs::set_permissions(&receipt, Permissions::from_mode(0o664)).unwrap();
    check(
        "a receipt that its group may write",
        "kind.seed has a second name, or its group or others may write it",
    );
    fs::set_permissions(&receipt, Permissions::from_mode(0o644)).unwrap();
    fs::write(scratch.0.join("kind/closure.txt"), "a v1\nc v2\n").unwrap();
    check(
        "the listing replaced",
        "kind.seed is not the receipt of start-form.lock and closure.txt in kind",
    );
    fs::remove_file(scratch.0.join("kind/start-form.lock")).unwrap();
    check("no lock", "kind/start-form.lock is no regular file");
    fs::remove_file(&receipt).unwrap();
    check("no receipt", "kind.seed is no regular file");
}

#[test]
fn arguments_of_another_form_read_the_usage_line_behind_exit_2_and_write_no_entry() {
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    let upper = lock.to_uppercase();
    let rows: [&[&str]; 13] = [
        &[],
        &["check"],
        &["check", "kind", "kind"],
        &["check", "kind", &lock],
        &["check", "kind", &lock, &listing, "more"],
        &["check", "kind", &upper, &listing],
        &["check", "kind", &lock, COMMIT],
        &["verify", "kind"],
        &["seed", "kind", COMMIT, &lock],
        &["seed", "kind", COMMIT, &lock, &listing, "more"],
        &["seed", "kind", &COMMIT[1..], &lock, &listing],
        &["seed", "kind", COMMIT, &upper, &listing],
        &["seed", "kind", COMMIT, &lock, COMMIT],
    ];
    for row in rows {
        let read = ran(&scratch.0, "022", row);
        assert_eq!(read, (Some(2), String::new(), USAGE.to_owned()), "{row:?}");
    }
    let names: Vec<_> = (fs::read_dir(&scratch.0).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kind"]);
}

#[test]
fn a_refusal_that_names_a_kind_whose_name_ends_at_a_line_end_is_one_line() {
    let scratch = Scratch::new();
    fs::create_dir(scratch.0.join("kind\n")).unwrap();
    assert_eq!(
        ran(&scratch.0, "022", &["check", "kind\n"]),
        refused("kind\\n.seed is no regular file")
    );
    let digest = hexdigest(b"x");
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind\n", COMMIT, &digest, &digest]
        ),
        passed(),
        "the tool takes the name with its line end"
    );
    assert!(scratch.0.join("kind\n.seed").is_file());
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind\n", COMMIT, &digest, &digest]
        ),
        refused("kind\\n.seed stands, the receipt of an earlier seeding")
    );
}

#[test]
fn a_seeding_under_a_file_size_limit_of_no_byte_ends_with_exit_1_and_one_line() {
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut command = Command::new(BINARY);
    command
        .arg(top)
        .arg("kind-receipt")
        .args(["seed", "kind", COMMIT, &lock, &listing])
        .current_dir(&scratch.0);
    crate::pre_push_checks::file_size::started(&mut command, libc::SIG_DFL, Some(0));
    let output = command.output().expect("the tool starts");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).as_ref(),
            String::from_utf8_lossy(&output.stderr).as_ref()
        ),
        (Some(1), "", "kind-receipt: kind.seed: FileTooLarge\n"),
        "the tool started with SIGXFSZ at its default action"
    );
    assert!(
        fs::symlink_metadata(scratch.0.join("kind.seed")).is_err(),
        "the refused seeding links no receipt"
    );
    let names: Vec<_> = (fs::read_dir(&scratch.0).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["kind"], "the refused seeding leaves no staged file");
    assert_eq!(
        ran(
            &scratch.0,
            "022",
            &["seed", "kind", COMMIT, &lock, &listing]
        ),
        passed(),
        "the same seeding with no file size limit"
    );
}

#[test]
fn a_refusal_or_a_usage_line_that_cannot_be_written_ends_with_exit_120() {
    let scratch = Scratch::new();
    scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rows: [(&[&str], i32); 2] = [(&["check", "kind"], 1), (&["verify", "kind"], 2)];
    for (args, written) in rows {
        let started = |full: bool| {
            let mut command = Command::new(BINARY);
            command
                .arg(&top)
                .arg("kind-receipt")
                .args(args)
                .current_dir(&scratch.0);
            if full {
                let sink = fs::OpenOptions::new().write(true).open("/dev/full");
                command.stderr(sink.expect("/dev/full opens for writing"));
            }
            command.output().expect("the tool starts").status.code()
        };
        assert_eq!(started(false), Some(written), "{args:?}: its line written");
        assert_eq!(started(true), Some(120), "{args:?}: standard error is full");
    }
}

#[test]
fn each_start_of_the_tool_in_the_cell_s_recipe_runs_the_built_tool_with_the_words_it_takes() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let recipe = fs::read_to_string(top.join(cell).join("start-commit-recipe.md")).unwrap();
    let mut starts: Vec<&str> = (recipe.lines())
        .map(str::trim)
        .filter(|line| line.contains("scripts/tool.sh\" kind-receipt "))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let seeds = |line: &&str| line.contains(" kind-receipt seed ");
    let (seeding, checks): (Vec<&str>, Vec<&str>) = starts.into_iter().partition(seeds);
    assert_eq!(seeding.len(), 1, "the recipe's one form of a seeding");
    assert_eq!(
        checks.len(),
        2,
        "a publishing block's form of a check and the reader's: {checks:?}"
    );
    let scratch = Scratch::new();
    let [lock, listing] = scratch.kind("adapted-lock\n", "a v1\nb v1\n");
    fs::create_dir(scratch.0.join("scripts")).unwrap();
    let launcher = "#!/bin/bash\nexec \"$BUILT_TOOLS\" \"$TOP_LEVEL\" \"$@\"\n";
    fs::write(scratch.0.join("scripts/tool.sh"), launcher).unwrap();
    let kind = scratch.0.join("kind");
    let started = |line: &str| {
        let named = "root=\"$ROOT\" kind=\"$KIND\" held=\"$KIND\" head=\"$HEAD\"\n";
        let summed = "whole=\"$LOCK  -\" listed=\"$LISTING  -\"\n";
        let output = Command::new("bash")
            .args(["-c", &["set -e\n", named, summed, line, "\n"].concat()])
            .env("BUILT_TOOLS", BINARY)
            .env("TOP_LEVEL", &top)
            .env("ROOT", &scratch.0)
            .env("KIND", &kind)
            .env("HEAD", COMMIT)
            .env("LOCK", &lock)
            .env("LISTING", &listing)
            .env("CARGO_RESOLVER_LOCKFILE_PATH", "/elsewhere/Cargo.lock")
            .current_dir(&scratch.0)
            .output()
            .expect("bash starts");
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
        (
            output.status.code(),
            text(output.stdout),
            text(output.stderr),
        )
    };
    assert_eq!(started(seeding[0]), passed(), "{}", seeding[0]);
    assert_eq!(
        fs::read_to_string(scratch.0.join("kind.seed")).unwrap(),
        format!("seeded {COMMIT}\n{lock}  start-form.lock\n{listing}  closure.txt\n")
    );
    for check in &checks {
        assert_eq!(started(check), passed(), "{check}");
    }
    fs::write(kind.join("closure.txt"), "a v1\nc v2\n").unwrap();
    let refusal = format!(
        "{} is not the receipt of start-form.lock and closure.txt in {}",
        scratch.0.join("kind.seed").display(),
        kind.display()
    );
    for check in &checks {
        assert_eq!(started(check), refused(&refusal), "{check}");
    }
}
