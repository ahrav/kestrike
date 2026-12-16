#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::native_install::USAGE;
use kestrike_tools::tools::native_install::destinations::{REFUSED_WHEN_SET, REFUSED_WITH_A_VALUE};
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

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("the tool writes UTF-8")
}

fn ran(words: &[&OsStr]) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).arg("native-install").args(words);
    let output = bounded(command, LIMIT);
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
        &["destinations", "/a"],
        &["publish"],
        &["publish", "/a"],
        &["publish", "/a", "/b", "/c"],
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

fn destinations(set: Option<(&str, &str)>) -> (Option<i32>, String, String) {
    let mut command = Command::new(BINARY);
    command.arg(top()).args(["native-install", "destinations"]);
    for name in REFUSED_WITH_A_VALUE.iter().chain(&REFUSED_WHEN_SET) {
        command.env_remove(name);
    }
    if let Some((name, value)) = set {
        command.env(name, value);
    }
    let output = bounded(command, LIMIT);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn destinations_prints_nothing_and_refuses_each_variable_that_can_move_the_installation() {
    let passed = (Some(0), String::new(), String::new());
    assert_eq!(destinations(None), passed);
    let refused = |name: &str| {
        let line = format!(
            "native-install: the environment sets {name}, which can move the installation away \
             from PREFIX; unset it\n"
        );
        (Some(1), String::new(), line)
    };
    for (name, value) in [
        ("DESTDIR", "/elsewhere"),
        ("prefix", "/elsewhere"),
        ("MAKEFLAGS", "DESTDIR=/elsewhere"),
        ("GNUMAKEFLAGS", "-e"),
        ("MAKEFILES", "/elsewhere.mk"),
        ("PIP_ROOT", "/elsewhere"),
        ("PIP_CONFIG_FILE", "/elsewhere.conf"),
    ] {
        assert_eq!(destinations(Some((name, value))), refused(name), "{name}");
        assert_eq!(destinations(Some((name, ""))), passed, "an empty {name}");
    }
    for (name, value) in [
        ("CONFIG_PREFIX", "/elsewhere"),
        ("CONFIG_LIBDIR", "/elsewhere/lib"),
        ("bindir", "/elsewhere/bin"),
        ("libdir", "/elsewhere/lib"),
        ("includedir", "/elsewhere/include"),
    ] {
        assert_eq!(destinations(Some((name, value))), refused(name), "{name}");
        let empty = destinations(Some((name, "")));
        assert_eq!(empty, refused(name), "an empty {name}");
    }
}

fn published(
    setup: &str,
    input: &Path,
    file: &Path,
    beside: &Path,
) -> (Option<i32>, String, String) {
    let mut command = Command::new("bash");
    let script = format!("{setup} && exec \"$@\" < \"$0\"");
    command.args(["-c", &script]).arg(input).arg(BINARY);
    command.arg(top()).args(["native-install", "publish"]);
    command.args([file, beside]);
    let output = bounded(command, LIMIT);
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn mode(file: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(file).unwrap().permissions().mode() & 0o7777
}

fn inode(file: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(file).unwrap().ino()
}

fn entries(directory: &Path) -> usize {
    fs::read_dir(directory).unwrap().count()
}

struct Published {
    _case: Case,
    input: PathBuf,
    file: PathBuf,
    beside: PathBuf,
}

fn publication() -> Published {
    let case = Case::new();
    let (kept, beside) = (case.0.join("kept"), case.0.join("beside"));
    fs::create_dir(&kept).unwrap();
    fs::create_dir(&beside).unwrap();
    let input = case.0.join("input");
    fs::write(&input, "new\n".repeat(1000)).unwrap();
    Published {
        input,
        file: kept.join("file"),
        beside,
        _case: case,
    }
}

#[test]
fn publish_replaces_the_file_by_a_rename_at_its_mode_or_at_0666_less_the_umask() {
    use std::os::unix::fs::PermissionsExt;
    let Published {
        input,
        file,
        beside,
        _case,
    } = publication();
    let passed = (Some(0), String::new(), String::new());
    let new = fs::read(&input).unwrap();
    for (umask, masked) in [("000", 0o666), ("022", 0o644), ("077", 0o600)] {
        let setup = format!("umask {umask}");
        assert_eq!(published(&setup, &input, &file, &beside), passed);
        assert!(fs::read(&file).unwrap() == new, "{umask}");
        assert_eq!(mode(&file), masked, "{umask}");
        fs::write(&file, "old\n").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        let old = inode(&file);
        assert_eq!(published(&setup, &input, &file, &beside), passed);
        assert!(fs::read(&file).unwrap() == new, "{umask}");
        assert_eq!(mode(&file), 0o640, "{umask}");
        assert_ne!(inode(&file), old, "{umask}");
        assert_eq!(entries(&beside), 0, "{umask}");
        fs::remove_file(&file).unwrap();
    }
}

#[test]
fn publish_refuses_with_one_line_and_leaves_the_file_and_no_new_file() {
    let Published {
        input,
        file,
        beside,
        _case,
    } = publication();
    let kept = file.parent().unwrap();
    fs::write(&file, "old\n").unwrap();
    let old = inode(&file);
    let refused = |reason: String| {
        (
            Some(1),
            String::new(),
            format!("native-install: {reason}\n"),
        )
    };
    let shown = file.display();
    assert_eq!(
        published("ulimit -f 1", &input, &file, &beside),
        refused(format!(
            "{shown} cannot be written: File too large (os error 27)"
        ))
    );
    assert_eq!(
        published(":", kept, &file, &beside),
        refused(format!(
            "{shown} cannot be written: reading standard input failed: Is a directory (os \
             error 21)"
        ))
    );
    let absent = beside.join("absent");
    assert_eq!(
        published(":", &input, &file, &absent),
        refused(format!(
            "a file in {} cannot be made: No such file or directory (os error 2)",
            absent.display()
        ))
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "old\n");
    assert_eq!(inode(&file), old);
    let occupied = kept.join("occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("entry"), "entry\n").unwrap();
    let (code, stdout, stderr) = published(":", &input, &occupied, &beside);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    let head = format!(
        "native-install: {} cannot be replaced: ",
        occupied.display()
    );
    assert!(stderr.starts_with(&head), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert_eq!(entries(&occupied), 1);
    assert_eq!(entries(kept), 2);
    assert_eq!(entries(&beside), 0);
}
