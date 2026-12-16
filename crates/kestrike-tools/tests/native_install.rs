#![cfg(target_os = "linux")]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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
        &["digest-prefixes"],
        &["digest-prefixes", "/a/include", "/a"],
        &[
            "digest-prefixes",
            "/a/include",
            "/a",
            "-I/b/include",
            "-Inative",
        ],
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

/// `digest-prefixes` prints one line: `record ` and the record's prefix where the header digest
/// is taken with the install's prefix replaced by it, and `raw` where it is taken of the raw
/// bytes. A record whose include root is `/include` has the empty prefix, which the line holds
/// behind its space, so no answer of the word is an empty one. A record's prefix that holds a
/// line feed is no line, and the word refuses it with one line at exit 1.
#[test]
fn digest_prefixes_prints_the_record_s_prefix_or_raw_on_one_line() {
    let line = |flags: &str| format!("Target: x86_64-unknown-linux-gnu. Flags: {flags} -Inative");
    let install = "/opt/spdk/include";
    for (includedir, prefix, flags, printed) in [
        (
            install,
            "/opt/spdk",
            "-I/usr/local/include -mrtm",
            "record /usr/local\n",
        ),
        (install, "/opt/spdk", "-I/include -mrtm", "record \n"),
        (
            "/include",
            "",
            "-I/usr/local/include -mrtm",
            "record /usr/local\n",
        ),
        (install, "/opt/spdk", "-I/usr/local/INCLUDE -mrtm", "raw\n"),
        (install, "/opt/spdk ", "-I/usr/local/include -mrtm", "raw\n"),
        (install, "/opt/spdk", "-mrtm", "raw\n"),
    ] {
        let line = line(flags);
        let words = ["digest-prefixes", includedir, prefix, &line].map(OsStr::new);
        let expected = (Some(0), printed.to_owned(), String::new());
        assert_eq!(ran(&words), expected, "{includedir:?} {prefix:?} {flags:?}");
    }
    let line = line("-I/usr\n/local/include");
    let words = ["digest-prefixes", install, "/opt/spdk", &line].map(OsStr::new);
    let refusal = "native-install: the record's prefix `/usr\\n/local` is no line of UTF-8 text\n";
    assert_eq!(ran(&words), (Some(1), String::new(), refusal.to_owned()));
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
