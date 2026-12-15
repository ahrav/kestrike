#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

/// `modules` reads a line that starts with `pub mod `, `pub(crate) mod ` or `mod ` and ends in
/// `;` as a declaration. The first set holds the names declared on the line immediately following
/// `#[cfg(target_os = "linux")]`; the second set includes all names `modules` recognizes.
fn modules(text: &str) -> (BTreeSet<&str>, BTreeSet<&str>) {
    let (mut linux, mut all) = (BTreeSet::new(), BTreeSet::new());
    let mut gated = false;
    for line in text.lines().map(str::trim) {
        let declared = ["pub mod ", "pub(crate) mod ", "mod "]
            .iter()
            .find_map(|start| line.strip_prefix(start))
            .and_then(|rest| rest.strip_suffix(';'));
        if let Some(name) = declared {
            all.insert(name);
            if gated {
                linux.insert(name);
            }
        }
        gated = line == "#[cfg(target_os = \"linux\")]";
    }
    (linux, all)
}

/// The test treats a `crate::` reference to a Linux-only library module as requiring a Linux gate
/// on the enclosing tool module.
/// The test requires `tools/native_install/mod.rs` to declare a public `run` for non-Linux targets.
#[test]
fn a_module_that_names_a_linux_only_library_module_is_built_on_linux_alone() {
    let source = top().join("crates/kestrike-tools/src");
    let read = |path: PathBuf| {
        fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    };
    let library = read(source.join("lib.rs"));
    let (linux_only, _) = modules(&library);
    assert!(
        linux_only.contains("fis_controller") && !linux_only.contains("tools"),
        "the reader finds the library's Linux gates: {linux_only:?}"
    );
    let tool = source.join("tools/native_install");
    let root = read(tool.join("mod.rs"));
    let (gated, declared) = modules(&root);
    assert_eq!(declared, BTreeSet::from(["command", "prefix", "register"]));
    for module in declared {
        let text = read(tool.join(format!("{module}.rs")));
        let named: BTreeSet<&str> = text
            .split("crate::")
            .skip(1)
            .map(|rest| {
                let end = rest.find(|at: char| !(at.is_ascii_alphanumeric() || at == '_'));
                &rest[..end.unwrap_or(rest.len())]
            })
            .filter(|name| linux_only.contains(name))
            .collect();
        assert!(
            named.is_empty() || gated.contains(module),
            "{module}.rs names {named:?}, which the library builds on Linux alone, and mod.rs \
             builds {module} on every system"
        );
    }
    assert!(
        root.contains("#[cfg(not(target_os = \"linux\"))]\npub fn run("),
        "mod.rs holds no `run` for a system other than Linux:\n{root}"
    );
}

#[test]
fn a_command_line_of_another_form_exits_2_with_the_usage() {
    for words in [
        &[][..],
        &["arm-part"],
        &["prefix"],
        &["arm-part", "/a", "/b"],
        &["prefix", "/a", "/b"],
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

/// `build` of the install script refuses an answer of the word `prefix` that holds a byte outside
/// its own `LISTED`, so the script's list is the tool's.
#[test]
fn the_install_script_holds_the_byte_list_of_the_tool() {
    let script = fs::read_to_string(top().join("crates/spdk-sys/native/install.sh")).unwrap();
    let lists: Vec<&str> = script
        .lines()
        .filter(|line| line.starts_with("LISTED="))
        .collect();
    assert_eq!(lists, [format!("LISTED={LISTED}")]);
}

#[test]
fn prefix_prints_the_resolved_path_and_the_judged_directory_and_refuses_with_one_line_at_exit_1() {
    use std::os::unix::fs::MetadataExt;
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
    let numbers = |directory: &Path| {
        let found = fs::metadata(directory).unwrap();
        format!("{} {}", found.dev(), found.ino())
    };
    let printed = format!("{}/absent\nparent {}\n", root.display(), numbers(root));
    assert_eq!((code, stdout, stderr), (Some(0), printed, String::new()));
    let empty = root.join("empty");
    fs::create_dir(&empty).unwrap();
    let printed = format!("{}\ndirectory {}\n", empty.display(), numbers(&empty));
    let words = [OsStr::new("prefix"), empty.as_os_str()];
    assert_eq!(ran(&words), (Some(0), printed, String::new()));
    let stat = Command::new("stat")
        .args(["-L", "-c", "%d %i", "--"])
        .arg(&empty)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&stat.stdout),
        format!("{}\n", numbers(&empty))
    );
    fs::remove_dir(&empty).unwrap();
    let through = format!("/proc/self/root{}/absent", root.display());
    let line = format!(
        "native-install: {through} passes through /proc, a name the kernel resolves for each \
         process on its own; name PREFIX by a path every process of the build resolves alike\n"
    );
    let words = [OsStr::new("prefix"), OsStr::new(&through)];
    assert_eq!(ran(&words), (Some(1), String::new(), line));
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

/// A process in a user and mount namespace of its own, whose view alone holds a tmpfs with one
/// entry over the directory it was started for. Dropping it kills and reaps the process.
struct Guest(Child);

impl Guest {
    /// `over` returns `None` where the system gives this user no such namespace or no mount in it.
    fn over(directory: &Path) -> Option<Self> {
        let script =
            "mount -t tmpfs tmpfs \"$1\" && : > \"$1/entry\" && echo ready && exec sleep 60";
        let mut child = Command::new("unshare")
            .args([
                "--user",
                "--map-root-user",
                "--mount",
                "sh",
                "-c",
                script,
                "sh",
            ])
            .arg(directory)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let output = child.stdout.take();
        let guest = Guest(child);
        let mut line = String::new();
        let read = BufReader::new(output?).read_line(&mut line);
        (read.is_ok() && line == "ready\n").then_some(guest)
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The kernel follows a link of procfs into its target's view of the file system, while the link's
/// text names a path of the caller's view. Through `/proc/<pid>/root` of a process whose view holds
/// another directory at one path, a PREFIX names that process's directory and resolves by its text
/// to the caller's, so the word refuses it for an existing PREFIX and for the parent of an absent one.
#[test]
fn prefix_refuses_a_spelling_that_the_kernel_resolves_to_another_directory_than_its_text() {
    let case = Case::new();
    let root = &case.0;
    if !listed(root) {
        eprintln!("skipped: the scratch root holds a byte outside the list");
        return;
    }
    let directory = root.join("directory");
    fs::create_dir(&directory).unwrap();
    let Some(guest) = Guest::over(&directory) else {
        eprintln!("skipped: this user starts no process with a mount namespace of its own");
        return;
    };
    let through = format!("/proc/{}/root{}", guest.0.id(), directory.display());
    for spelled in [PathBuf::from(&through), Path::new(&through).join("absent")] {
        let (code, stdout, stderr) = ran(&[OsStr::new("prefix"), spelled.as_os_str()]);
        let shown = spelled.display();
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{shown}: {stderr}");
        let line = format!("native-install: {shown} names another directory than ");
        assert!(stderr.starts_with(&line), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
    }
    assert!(fs::read_dir(&directory).unwrap().next().is_none());
}
