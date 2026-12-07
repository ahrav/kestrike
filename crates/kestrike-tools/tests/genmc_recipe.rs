//! Each case starts `bash` on `verification/genmc/provision.sh` over stand-ins in a scratch
//! directory of its own, with only the environment variables the case supplies, and reads what
//! the stand-ins recorded. The recipe's `PATH` is the case's `bin/` alone: it holds the stand-ins
//! and links to the host's `bash`, `dirname`, `mkdir`, `rm`, `env` and `grep`. A start of a command
//! that `PATH` lacks prints the command's name and has status 127; the recipe's `command -v` probe of
//! a missing prerequisite prints nothing and has status 1.

#![cfg(target_os = "linux")]

use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use crate::pre_push_checks::push::{fresh, top};
use crate::process_support::marker;
use crate::restart::{bounded, executable};
use crate::scratch_support::{executable_on, scratch_root};

/// Each start of the recipe has a 60-second monotonic deadline.
const LIMIT: Duration = Duration::from_secs(60);

const STUBS: [(&str, &str); 7] = [
    (
        "llvm-config-22",
        "#!/bin/sh\ncase $1 in --version) echo ${STUB_LLVM:-22.1.8} ;; --cmakedir) echo /llvm/cmake ;; esac\n",
    ),
    ("clang-22", "#!/bin/sh\necho ${STUB_CLANG:-22.1.8}\n"),
    ("gcc-14", "#!/bin/sh\necho ${STUB_CC:-14}\n"),
    ("g++-14", "#!/bin/sh\necho ${STUB_CXX:-14}\n"),
    ("rustc", "#!/bin/sh\necho /nonexistent-sysroot\n"),
    ("git", "#!/bin/sh\nexit 1\n"),
    ("python3", "#!/bin/sh\nexit 1\n"),
];

/// The host programs that the case, the recipe and the `cmake` stand-in start by name.
const LINKED: [&str; 6] = ["bash", "dirname", "mkdir", "rm", "env", "grep"];

/// `new` links each name of `LINKED` to the first match on this fixed search, which leaves the
/// links independent of the test process's `PATH`.
const HOST: &str = "/usr/bin:/bin";

const INSTALLERS: [&str; 4] = ["sudo", "apt-get", "dnf", "rustup"];

/// `grep` has status 1 where no line matches. Any other failure of `env` or `grep` makes the
/// configure call exit 3, which ends the recipe before the build record is written.
const CMAKE: &str = r#"#!/bin/sh
if [ "$1" = --build ]; then printf '%s\n' "$@" > "$STUB_CMAKE_BUILD"; exit 0; fi
printf '%s\n' "$@" > "$STUB_CMAKE_ARGV"
vars=$(env) || exit 3
printf '%s\n' "$vars" | grep -E '^(C|CXX|CPP|LD)FLAGS=|^CMAKE_' > "$STUB_CMAKE_ENV"
[ $? -le 1 ] || exit 3
"#;

/// `base` is the resolved path of a directory the case made by an exclusive `mkdir` of mode 0700,
/// and dropping a `Recipe` removes it. The case leaves `prefix` uncreated.
struct Recipe {
    base: PathBuf,
    bin: PathBuf,
    prefix: PathBuf,
}

impl Recipe {
    /// `new` resolves the scratch root before `fresh`, so `base` is the name `fresh` made and the
    /// name that dropping the `Recipe` removes. `new` builds the `Recipe` before it installs the
    /// stand-ins, so unwinding during installation removes `base`.
    fn new() -> Self {
        let root = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
        let base = fresh(&root, "genmc-recipe-");
        let recipe = Self {
            bin: base.join("bin"),
            prefix: base.join("prefix"),
            base,
        };
        let resolved = fs::canonicalize(&recipe.base).expect("the case's directory resolves");
        assert_eq!(
            resolved, recipe.base,
            "the case's directory resolves to its own name"
        );
        DirBuilder::new()
            .mode(0o700)
            .create(&recipe.bin)
            .expect("the stand-ins' directory is made");
        for (name, body) in STUBS {
            recipe.install(name, body);
        }
        for name in LINKED {
            let host = executable_on(name, OsStr::new(HOST));
            symlink(host, recipe.bin.join(name)).expect("the link is made");
        }
        recipe
    }

    /// A name in `LINKED` stands in `bin/` as a link to a host program, and a write by that name
    /// would reach the program, so `install` panics on such a name before it writes.
    fn install(&self, name: &str, body: &str) {
        assert!(
            !LINKED.contains(&name),
            "{name} is a link to a host program"
        );
        executable(&self.bin.join(name), body);
    }

    /// `provision` starts `bash` of `bin/` on the recipe, with the prefix as its argument and
    /// `base` as its working directory. The child's environment is `PATH`, `NIGHTLY`, `HOME` and
    /// `vars`.
    fn provision(&self, vars: &[(&str, &OsStr)]) -> Output {
        let path = std::env::join_paths([&self.bin]);
        let path = path.unwrap_or_else(|error| panic!("{}: {error}", self.bin.display()));
        let mut command = Command::new("bash");
        command
            .arg(top().join("verification/genmc/provision.sh"))
            .arg(&self.prefix)
            .env_clear()
            .env("PATH", path)
            .env("NIGHTLY", "nightly-2026-07-27")
            .env("HOME", &self.base)
            .envs(vars.iter().copied())
            .current_dir(&self.base);
        bounded(command, LIMIT)
    }
}

impl Drop for Recipe {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.base);
        if !std::thread::panicking() {
            removed.expect("the case's directory is removed");
        }
    }
}

fn shown(ran: &Output) -> String {
    let stdout = String::from_utf8_lossy(&ran.stdout);
    let stderr = String::from_utf8_lossy(&ran.stderr);
    format!("{}; stdout: {stdout}; stderr: {stderr}", ran.status)
}

fn read(path: &Path, ran: &Output) -> Vec<u8> {
    let read = marker(path);
    read.unwrap_or_else(|error| panic!("{}: {error}; {}", path.display(), shown(ran)))
}

/// `lines` gives an empty file no line and `"\n"` one empty line.
fn lines(bytes: &[u8]) -> Vec<OsString> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let line = |line: &[u8]| OsStr::from_bytes(line).to_owned();
    body.split(|byte| *byte == b'\n').map(line).collect()
}

fn joined(text: &str, path: &Path) -> OsString {
    let mut joined = OsString::from(text);
    joined.push(path);
    joined
}

/// `entry` gives the type of the entry at `path` itself, a link included, and `None` where the
/// lookup finds no entry; any other lookup error panics.
fn entry(path: &Path) -> Option<fs::FileType> {
    match fs::symlink_metadata(path) {
        Ok(status) => Some(status.file_type()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn recorder(name: &str) -> String {
    format!("#!/bin/sh\necho {name} >> \"$STUB_CALLS\"\nexit 1\n")
}

/// `unnamed` rejects standard error that holds bash's or dash's message for a failed command
/// lookup, or `No such file or directory`. A program missing inside a command substitution of a
/// `[` test leaves such a line while the recipe exits 1.
fn unnamed(ran: &Output, row: &str) {
    let stderr = String::from_utf8_lossy(&ran.stderr);
    for missing in [
        "command not found",
        ": not found",
        "No such file or directory",
    ] {
        assert!(!stderr.contains(missing), "{row}: {}", shown(ran));
    }
}

fn refused(ran: &Output, row: &str) {
    assert_eq!(ran.status.code(), Some(1), "{row}: {}", shown(ran));
    unnamed(ran, row);
}

#[test]
fn the_checker_is_configured_without_ambient_compiler_flags() {
    let recipe = Recipe::new();
    let (base, bin, prefix) = (&recipe.base, &recipe.bin, &recipe.prefix);
    let commit = "9f6c4c0772d0c42b325681581acc6a0f3eb9b5f7";
    let git = format!("#!/bin/sh\ncase \" $* \" in *\" rev-parse \"*) echo {commit} ;; esac\n");
    recipe.install("git", &git);
    recipe.install("cmake", CMAKE);
    let argv = base.join("cmake.argv");
    let env = base.join("cmake.env");
    let build = base.join("cmake.build");
    let ambient = [
        ("CFLAGS", "-O0"),
        ("CXXFLAGS", "-fsanitize=address -DNDEBUG"),
        ("CPPFLAGS", "-DTRACE"),
        ("LDFLAGS", "-Wl,-z,now"),
        ("CMAKE_TOOLCHAIN_FILE", "/elsewhere/toolchain.cmake"),
    ];
    let mut vars: Vec<(&str, &OsStr)> = ambient
        .iter()
        .map(|(name, value)| (*name, OsStr::new(value)))
        .collect();
    vars.extend([
        ("STUB_CMAKE_ARGV", argv.as_os_str()),
        ("STUB_CMAKE_ENV", env.as_os_str()),
        ("STUB_CMAKE_BUILD", build.as_os_str()),
    ]);
    let ran = recipe.provision(&vars);
    unnamed(&ran, "the configure run");
    let configure = lines(&read(&argv, &ran));
    let first = [
        OsString::from("-S"),
        prefix.join("src").into_os_string(),
        OsString::from("-B"),
        prefix.join("build").into_os_string(),
    ];
    assert_eq!(configure.get(..4), Some(&first[..]), "{configure:?}");
    let held = [
        OsString::from("-DCMAKE_BUILD_TYPE=RelWithDebInfo"),
        joined("-DCMAKE_C_COMPILER=", &bin.join("gcc-14")),
        joined("-DCMAKE_CXX_COMPILER=", &bin.join("g++-14")),
        OsString::from("-DCMAKE_PREFIX_PATH=/llvm/cmake;/nonexistent-sysroot/bin"),
        joined("-DCLANGPATH=", &bin.join("clang-22")),
        OsString::from("-DCMAKE_C_FLAGS="),
        OsString::from("-DCMAKE_CXX_FLAGS="),
        OsString::from("-DCMAKE_EXE_LINKER_FLAGS="),
        OsString::from("-DCMAKE_SHARED_LINKER_FLAGS="),
        OsString::from("-DCMAKE_MODULE_LINKER_FLAGS="),
        OsString::from("-DENABLE_RUST=ON"),
    ];
    for argument in &held {
        assert!(
            configure.contains(argument),
            "{argument:?} in {configure:?}"
        );
    }
    // `first` and `held` hold scratch paths, which may contain a caller's value.
    let unexpected: Vec<&OsString> = configure
        .iter()
        .filter(|argument| !first.contains(argument) && !held.contains(argument))
        .collect();
    for (_, value) in ambient {
        let carried = |argument: &&OsString| {
            let argument = argument.as_bytes();
            argument
                .windows(value.len())
                .any(|part| part == value.as_bytes())
        };
        assert!(!unexpected.iter().any(carried), "{value} in {configure:?}");
    }
    let recorded = read(&env, &ran);
    assert_eq!(String::from_utf8_lossy(&recorded), "", "{}", shown(&ran));
    let built = [
        OsString::from("--build"),
        prefix.join("build").into_os_string(),
        OsString::from("--parallel"),
        OsString::from("2"),
    ];
    let building = lines(&read(&build, &ran));
    assert_eq!(building, built, "{}", shown(&ran));
}

#[test]
fn wrong_prerequisite_versions_fail_before_fetching_source() {
    let recipe = Recipe::new();
    let calls = recipe.base.join("calls");
    for name in std::iter::once("git").chain(INSTALLERS) {
        recipe.install(name, &recorder(name));
    }
    for (variable, value) in [
        ("STUB_LLVM", "22.1.7"),
        ("STUB_CLANG", "22.1.7"),
        ("STUB_CC", "13"),
        ("STUB_CXX", "15"),
    ] {
        let vars = [
            (variable, OsStr::new(value)),
            ("STUB_CALLS", calls.as_os_str()),
        ];
        let ran = recipe.provision(&vars);
        refused(&ran, variable);
        assert!(
            entry(&calls).is_none(),
            "{variable}: provision changed prerequisites or fetched before checking versions"
        );
    }
    let ran = recipe.provision(&[("STUB_CALLS", calls.as_os_str())]);
    refused(&ran, "every version right");
    assert_eq!(String::from_utf8_lossy(&read(&calls, &ran)), "git\n");
}

#[test]
fn missing_llvm_fails_without_installing_packages() {
    let making =
        "#!/bin/sh\ncase $1 in init) for last; do :; done; mkdir -p \"$last\" ;; esac\nexit 1\n";
    for (row, llvm) in [("llvm-config-22", true), ("no llvm-config-22", false)] {
        let recipe = Recipe::new();
        recipe.install("git", making);
        for name in INSTALLERS {
            recipe.install(name, &recorder(name));
        }
        if !llvm {
            let stand_in = recipe.bin.join("llvm-config-22");
            fs::remove_file(stand_in).expect("the stand-in is removed");
        }
        let calls = recipe.base.join("calls");
        let ran = recipe.provision(&[("STUB_CALLS", calls.as_os_str())]);
        refused(&ran, row);
        let src = entry(&recipe.prefix.join("src")).map(|kind| kind.is_dir());
        assert_eq!(src, llvm.then_some(true), "{row}: {}", shown(&ran));
        assert!(
            entry(&calls).is_none(),
            "{row}: an installer ran; {}",
            shown(&ran)
        );
    }
}

#[test]
fn a_stand_in_named_for_a_host_link_is_refused() {
    let recipe = Recipe::new();
    let link = recipe.bin.join("bash");
    let decoy = recipe.base.join("decoy");
    fs::write(&decoy, "decoy\n").expect("the decoy is written");
    fs::remove_file(&link).expect("the host link is removed");
    symlink(&decoy, &link).expect("the link to the decoy is made");
    let written = catch_unwind(AssertUnwindSafe(|| recipe.install("bash", "#!/bin/sh\n")));
    let refusal = written.expect_err("a stand-in named bash is written");
    let refusal = refusal.downcast_ref::<String>().map(String::as_str);
    assert_eq!(refusal, Some("bash is a link to a host program"));
    assert_eq!(fs::read_link(&link).expect("the link reads"), decoy);
    assert_eq!(fs::read(&decoy).expect("the decoy reads"), b"decoy\n");
}
