#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::native_install::USAGE;
use kestrike_tools::tools::native_install::prefix::LISTED;

use crate::pre_push_checks::push::{fresh, top};
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LIMIT: Duration = Duration::from_secs(60);

struct Case(PathBuf);

impl Case {
    fn new() -> Self {
        let made = fresh(scratch_root(), "native-install-");
        Self(fs::canonicalize(&made).unwrap_or_else(|error| panic!("{}: {error}", made.display())))
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ran(words: &[&OsStr]) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("native-install").args(words);
    let output = bounded(command, LIMIT);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn listed(path: &Path) -> bool {
    let bytes = path.as_os_str().as_bytes();
    bytes.iter().all(|byte| LISTED.as_bytes().contains(byte))
}

#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    for words in [
        &[][..],
        &["arm-part"],
        &["prefix"],
        &["arm-part", "/a", "/b"],
        &["prefix", "/a", "/b"],
        &["patches"],
        &["patches", "/a", "/b"],
        &["archives"],
        &["archives", "/a", "/b"],
        &["apply", "/a", "/b"],
        &["apply", "/a", "/b", "/c", "/d"],
        &["build", "/a"],
        &["--help"],
    ] {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let expected = (Some(2), String::new(), format!("{USAGE}\n"));
        assert_eq!(ran(&words), expected, "{words:?}");
    }
}

#[test]
fn arm_part_prints_the_pair_that_the_install_script_pins_for_neoverse_v3() {
    let case = Case::new();
    let register = case.0.join("midr_el1");
    fs::write(&register, "0x00000000410fd841\n").unwrap();
    let words = [OsStr::new("arm-part"), register.as_os_str()];
    assert_eq!(
        ran(&words),
        (Some(0), "0x41 0xd84\n".to_owned(), String::new())
    );
    let script = fs::read_to_string(top().join("crates/spdk-sys/native/install.sh")).unwrap();
    let pins: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("NEOVERSE_V3="))
        .collect();
    assert_eq!(pins, ["NEOVERSE_V3=\"0x41 0xd84\""]);
    let absent = case.0.join("absent");
    let words = [OsStr::new("arm-part"), absent.as_os_str()];
    assert_eq!(ran(&words), (Some(0), String::new(), String::new()));
    fs::write(&register, "410fd841\n").unwrap();
    let words = [OsStr::new("arm-part"), register.as_os_str()];
    let line = format!(
        "native-install: {} reads `410fd841\\n`, not `0x` followed by 1 to 16 hexadecimal digits\n",
        register.display()
    );
    assert_eq!(ran(&words), (Some(1), String::new(), line));
}

#[test]
fn prefix_prints_the_resolved_path_and_refuses_with_one_line_at_exit_1() {
    let case = Case::new();
    let root = &case.0;
    fs::write(root.join("entry"), "").unwrap();
    let spelled = root.join("./absent");
    let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), spelled.as_os_str()]);
    if !listed(root) {
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
        assert!(
            stderr.starts_with("native-install: ") && stderr.contains(" holds the byte `"),
            "the scratch root {} holds a byte outside the list, so the PREFIX is refused for \
             that byte: {stderr}",
            root.display()
        );
        return;
    }
    let printed = format!("{}/absent\n", root.display());
    assert_eq!((code, stdout, stderr), (Some(0), printed, String::new()));
    let line = format!(
        "native-install: {} is occupied; the controlled build installs into an empty PREFIX\n",
        root.display()
    );
    let words = [OsStr::new("prefix"), root.as_os_str()];
    assert_eq!(ran(&words), (Some(1), String::new(), line));
    let dollar = root.join("a$b");
    let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), dollar.as_os_str()]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let head = format!("native-install: {} holds the byte `$`; ", dollar.display());
    assert!(stderr.starts_with(&head), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}

fn sums(directory: &Path, names: &[&OsStr]) -> String {
    let mut command = Command::new("sha256sum");
    command.arg("--").args(names).current_dir(directory);
    let output = bounded(command, LIMIT);
    assert!(output.status.success(), "sha256sum {names:?}");
    String::from_utf8(output.stdout).expect("sha256sum writes UTF-8")
}

#[test]
fn archives_and_patches_print_the_lines_and_the_digest_of_the_host_s_sha256sum() {
    let case = Case::new();
    let lib = case.0.join("lib");
    let patches = case.0.join("root/patches");
    fs::create_dir_all(&lib).unwrap();
    fs::create_dir_all(&patches).unwrap();
    let ordered = ["-lead.a", "a\nb.a", "a b.a", "a\\b.a", "libB.a", "liba.a"];
    for (at, name) in ordered.iter().rev().enumerate() {
        fs::write(lib.join(name), format!("archive {at}")).unwrap();
    }
    fs::write(lib.join(".hidden.a"), "hidden").unwrap();
    fs::write(lib.join("liba.so"), "shared").unwrap();
    let names: Vec<&OsStr> = ordered.iter().map(OsStr::new).collect();
    let expected = sums(&lib, &names);
    assert_eq!(expected.lines().count(), ordered.len(), "{expected}");
    let printed = ran(&[OsStr::new("archives"), lib.as_os_str()]);
    assert_eq!(printed, (Some(0), expected, String::new()));
    let ordered = [
        "patches/-lead.patch",
        "patches/0001 a.patch",
        "patches/0002-b.patch",
    ];
    for (at, name) in ordered.iter().rev().enumerate() {
        fs::write(case.0.join("root").join(name), format!("patch {at}")).unwrap();
    }
    let names: Vec<&OsStr> = ordered.iter().map(OsStr::new).collect();
    let lines = sums(&case.0.join("root"), &names);
    assert_eq!(lines.lines().count(), ordered.len(), "{lines}");
    let digest = format!("{}\n", hexdigest(lines.as_bytes()));
    let root = case.0.join("root");
    let printed = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!(printed, (Some(0), digest, String::new()));
}

fn quiet(command: &mut Command) -> &mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
}

fn git(tree: &Path, words: &[&str]) {
    let mut command = Command::new("git");
    quiet(command.arg("-C").arg(tree).args(words));
    let output = bounded(command, LIMIT);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {words:?}: {stderr}");
}

fn applied(
    directory: &Path,
    root: &Path,
    copy: &Path,
    tree: &Path,
) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).args(["native-install", "apply"]);
    quiet(command.args([root, copy, tree]).current_dir(directory));
    let output = bounded(command, LIMIT);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn change(from: &str, to: &str) -> String {
    format!("--- a/file\n+++ b/file\n@@ -1 +1 @@\n-{from}\n+{to}\n")
}

#[test]
fn apply_applies_a_copy_of_each_patch_in_byte_order_and_prints_the_digest_of_the_copies() {
    let case = Case::new();
    let (root, tree) = (case.0.join("root"), case.0.join("tree"));
    let file = tree.join("file");
    fs::create_dir_all(root.join("patches")).unwrap();
    fs::create_dir(&tree).unwrap();
    git(&tree, &["init", "--quiet"]);
    fs::write(&file, "one\n").unwrap();
    git(&tree, &["add", "file"]);
    let set = [
        ("0002-second.patch", change("two", "three")),
        ("0001-first.patch", change("one", "two")),
    ];
    for (name, patch) in &set {
        fs::write(root.join("patches").join(name), patch).unwrap();
    }
    let (code, digest, stderr) = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let copy = case.0.join("copy");
    let first = applied(&case.0, &root, &copy, &tree);
    assert_eq!(first, (Some(0), digest.clone(), String::new()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");
    git(&tree, &["diff", "--quiet"]);
    for (name, patch) in &set {
        let copied = fs::read_to_string(copy.join("patches").join(name)).unwrap();
        assert_eq!(&copied, patch, "{name}");
    }
    let again = applied(&case.0, &root, &copy, &tree);
    let line = format!(
        "native-install: {} cannot be made: File exists (os error 17)\n",
        copy.display()
    );
    assert_eq!(again, (Some(1), String::new(), line));
    let other = case.0.join("other");
    let (code, stdout, stderr) = applied(&case.0, &root, &other, &tree);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let head = format!("native-install: git -C {} apply --index ", tree.display());
    assert!(stderr.starts_with(&head), "{stderr}");
    assert!(
        stderr.contains("/other/patches/0001-first.patch: "),
        "{stderr}"
    );
    assert!(other.join("patches/0002-second.patch").is_file());
    assert_eq!(fs::read_to_string(&file).unwrap(), "three\n");
    fs::remove_file(root.join("patches/0001-first.patch")).unwrap();
    fs::write(
        root.join("patches/0002-second.patch"),
        change("three", "four"),
    )
    .unwrap();
    let (code, later, stderr) = ran(&[OsStr::new("patches"), root.as_os_str()]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_ne!(later, digest);
    let relative = applied(&case.0, &root, Path::new("relative"), &tree);
    assert_eq!(relative, (Some(0), later, String::new()));
    assert_eq!(fs::read_to_string(&file).unwrap(), "four\n");
    assert!(case.0.join("relative/patches/0002-second.patch").is_file());
}
