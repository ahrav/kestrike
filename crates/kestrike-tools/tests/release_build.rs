//! The cases run `scripts/release-build.sh` and the kernel crate's build script under the Cargo that
//! runs them, in a scratch checkout whose path holds a space: the script under the repository's
//! `.cargo/config.toml`, a package `guarded` with the kernel crate's build script, profile and
//! record, and a package `flags` whose build script writes the flags Cargo hands it.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python::hexdigest;

use crate::agent_hooks::stable_pins;
use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const PROFILE: &str = "crates/kestrike/profile/aarch64.profdata";
const RECORD: &str = "crates/kestrike/profile/aarch64.json";

/// The script hands the profile on Linux on AArch64 alone.
const GUIDED: bool = cfg!(all(target_arch = "aarch64", target_os = "linux"));

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

struct Checkout {
    root: PathBuf,
    flags: PathBuf,
    _scratch: Scratch,
}

impl Checkout {
    fn new(label: &str) -> Self {
        let scratch = Scratch::within(scratch_root(), label);
        let root = scratch.0.join("check out");
        let top = top();
        let place = |from: &str, to: &str| {
            let to = root.join(to);
            fs::create_dir_all(to.parent().expect("a file has a parent")).expect("a directory");
            fs::copy(top.join(from), to).expect("the file is copied");
        };
        place("scripts/release-build.sh", "scripts/release-build.sh");
        // Cargo reads the configuration of every directory above its working directory, so a
        // scratch checkout below this checkout's top already takes the repository's flags.
        if !scratch.0.starts_with(&top) {
            place(".cargo/config.toml", ".cargo/config.toml");
        }
        place("crates/kestrike/build.rs", "crates/kestrike/build.rs");
        place(PROFILE, PROFILE);
        place(RECORD, RECORD);
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            fs::create_dir_all(path.parent().expect("a file has a parent")).expect("a directory");
            fs::write(path, text).expect("the file is written");
        };
        write(
            "Cargo.toml",
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
        );
        write(
            "Cargo.lock",
            "version = 4\n\n[[package]]\nname = \"flags\"\nversion = \"0.0.0\"\n\n\
             [[package]]\nname = \"guarded\"\nversion = \"0.0.0\"\n",
        );
        for (directory, package) in [("kestrike", "guarded"), ("flags", "flags")] {
            write(
                &format!("crates/{directory}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{package}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n"
                ),
            );
            write(&format!("crates/{directory}/src/lib.rs"), "");
        }
        write(
            "crates/flags/build.rs",
            "fn main() {\n    println!(\"cargo::rerun-if-env-changed=FLAGS\");\n    \
             let flags = std::env::var(\"CARGO_ENCODED_RUSTFLAGS\").unwrap_or_default();\n    \
             std::fs::write(std::env::var(\"FLAGS\").unwrap(), flags).unwrap();\n}\n",
        );
        Self {
            flags: scratch.0.join("flags"),
            root,
            _scratch: scratch,
        }
    }

    /// `command` prepares `program` with the scratch directory, outside the checkout, as its
    /// working directory, a search path led by `first` and by the directory of the Cargo that runs
    /// the cases, and none of the caller's variables that name flags, a profile setting or a target.
    fn command(&self, program: &str, first: Option<&Path>) -> Command {
        let cargo = PathBuf::from(std::env::var_os("CARGO").expect("Cargo names itself"));
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            first
                .map(Path::to_path_buf)
                .into_iter()
                .chain(cargo.parent().map(Path::to_path_buf))
                .chain(std::env::split_paths(&inherited)),
        )
        .expect("a search path");
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", path)
            .env("FLAGS", &self.flags)
            .current_dir(self.root.parent().expect("the checkout has a parent"));
        for name in [
            "HOME",
            "RUSTUP_HOME",
            "CARGO_HOME",
            "RUSTUP_TOOLCHAIN",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command
    }

    /// `script` runs the checkout's `scripts/release-build.sh` with `words` and the variables `set`.
    fn script(&self, words: &[&str], set: &[(&str, &OsString)], first: Option<&Path>) -> Output {
        let mut bash = self.command("bash", first);
        bash.arg(self.root.join("scripts/release-build.sh"))
            .args(words);
        for (name, value) in set {
            bash.env(name, value);
        }
        bash.output().expect("bash starts")
    }

    /// `flags` returns the flags the package `flags` was handed in the last build.
    fn flags(&self) -> Vec<String> {
        let text = fs::read_to_string(&self.flags).expect("the build script wrote the flags");
        match text.is_empty() {
            true => Vec::new(),
            false => text.split('\x1f').map(str::to_owned).collect(),
        }
    }

    fn profile(&self) -> PathBuf {
        self.root.join(PROFILE)
    }

    fn scratch(&self) -> &Path {
        self.root.parent().expect("the checkout has a parent")
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn sorted(mut words: Vec<String>) -> Vec<String> {
    words.sort();
    words
}

/// A script that set the profile's flag in `RUSTFLAGS` alone would lose the target's `+lse`, and
/// one that joined its flags with spaces would split the path at the checkout's space.
#[test]
fn the_script_hands_cargo_the_target_s_flags_and_the_profile_s_path_as_one_word() {
    let checkout = Checkout::new("release-build-flags");
    let word = format!("-Cprofile-use={}", checkout.profile().display());
    let digest = hexdigest(&fs::read(checkout.profile()).expect("the profile reads"));
    // `.cargo/config.toml` gives an AArch64 target these two words and every other target none.
    let target: &[&str] = match cfg!(target_arch = "aarch64") {
        true => &["-C", "target-feature=+lse"],
        false => &[],
    };
    let joined = "target.'cfg(all())'.rustflags=['--cfg', 'joined']";
    let guided: &[&str] = match GUIDED {
        true => &[&word],
        false => &[],
    };
    for (words, added) in [
        (&["--offline"][..], guided),
        (
            &["--offline", "--config", joined][..],
            &[guided, &["--cfg", "joined"]].concat()[..],
        ),
        (
            &["--instrumented", "--offline"][..],
            &["-Cprofile-generate"][..],
        ),
    ] {
        let ran = checkout.script(words, &[], None);
        let stderr = text(&ran.stderr);
        assert_eq!(ran.status.code(), Some(0), "{stderr}");
        let expected: Vec<String> = target
            .iter()
            .chain(added)
            .map(|w| (*w).to_owned())
            .collect();
        let flags = checkout.flags();
        assert_eq!(sorted(flags.clone()), sorted(expected), "{stderr}");
        let named = match GUIDED && words[0] != "--instrumented" {
            true => format!("sha256 {digest}"),
            false => "none".to_owned(),
        };
        let line = stderr.lines().next().unwrap_or_default();
        assert!(
            line.starts_with(&format!("release-build: profile {named}")),
            "{stderr}"
        );
        let in_force: String = flags
            .iter()
            .map(|flag| format!(" {}", flag.replace(' ', "\\ ")))
            .collect();
        assert!(
            line.ends_with(&format!("; flags in force:{in_force}")),
            "{stderr}"
        );
    }
}

/// A script that refused `RUSTFLAGS` alone, or that warned and went on, would start Cargo under
/// each of the other names, and the build would take other flags or other crate hashes than the
/// script's line states.
#[test]
fn the_script_starts_no_cargo_under_a_name_or_a_word_that_changes_the_flags_or_the_crate_hashes() {
    let checkout = Checkout::new("release-build-refusals");
    let bin = checkout.scratch().join("bin");
    fs::create_dir(&bin).expect("a directory");
    let started = bin.join("started");
    crate::stand_in::executable(
        &bin.join("cargo"),
        "#!/bin/sh\necho started >> \"$STARTED\"\n",
    );
    let place = started.clone().into_os_string();
    let run = |words: &[&str], name: &str, value: &str| {
        let value = OsString::from(value);
        let mut set = vec![("STARTED", &place)];
        if !name.is_empty() {
            set.push((name, &value));
        }
        checkout.script(words, &set, Some(&bin))
    };
    let control = run(&[], "", "");
    assert!(started.exists(), "{}", text(&control.stderr));
    fs::remove_file(&started).expect("the record of the start is removed");
    for name in [
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_BUILD_RUSTFLAGS",
        "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
        "CARGO_PROFILE_RELEASE_DEBUG",
        "CARGO_INCREMENTAL",
        "CARGO_BUILD_INCREMENTAL",
        "CARGO_BUILD_TARGET",
    ] {
        for (words, value) in [
            (&[][..], ""),
            (&[][..], "1"),
            (&["--instrumented"][..], "1"),
        ] {
            let ran = run(words, name, value);
            let stderr = text(&ran.stderr);
            assert_eq!(ran.status.code(), Some(2), "{name}: {stderr}");
            let opening = format!("release-build: the environment sets {name}, which ");
            assert!(stderr.starts_with(&opening), "{name}: {stderr}");
            assert_eq!(stderr.lines().count(), 1, "{name}: {stderr}");
            assert!(!started.exists(), "{name}={value} started Cargo");
        }
    }
    for words in [
        &["--target", "aarch64-unknown-linux-gnu"][..],
        &["--target=aarch64-unknown-linux-gnu"][..],
    ] {
        let ran = run(words, "", "");
        let stderr = text(&ran.stderr);
        assert_eq!(ran.status.code(), Some(2), "{words:?}: {stderr}");
        assert!(
            stderr.starts_with("release-build: the words hold --target, which "),
            "{stderr}"
        );
        assert!(!started.exists(), "{words:?} started Cargo");
    }
}

/// `stated` returns the text member `key` of the committed record, read as JSON with no repeated key.
fn stated(key: &str) -> String {
    let record = fs::read_to_string(top().join(RECORD)).expect("the record reads");
    let Ok(Value::Object(record)) = json::parse_unique(&record) else {
        panic!("the record is no JSON object with distinct keys");
    };
    match record.get(key) {
        Some(Value::String(value)) => value.to_str().expect("the value is UTF-8").to_owned(),
        other => panic!("the record's {key} is {other:?}"),
    }
}

/// A guard that compared the paths, the lengths or nothing would build the changed copy, and one
/// with no named trial would leave a pair of two profiles no build.
#[test]
fn a_build_whose_flags_name_other_bytes_ends_at_the_build_script_and_a_named_trial_builds() {
    let checkout = Checkout::new("release-build-guard");
    let committed = fs::read(checkout.profile()).expect("the profile reads");
    let mut changed = committed.clone();
    *changed.last_mut().expect("the profile holds bytes") ^= 1;
    let other = checkout.scratch().join("other.profdata");
    fs::write(&other, &changed).expect("the changed copy is written");
    let build = |profile: Option<&Path>, trial: Option<&str>| {
        let mut cargo = checkout.command("cargo", None);
        cargo
            .current_dir(&checkout.root)
            .args(["build", "--locked", "--offline", "--release"]);
        if let Some(profile) = profile {
            cargo.arg("--config").arg(format!(
                "target.'cfg(all())'.rustflags=[\"-Cprofile-use={}\"]",
                profile.display()
            ));
        }
        if let Some(trial) = trial {
            cargo.env("KESTRIKE_PROFILE_TRIAL", trial);
        }
        let ran = cargo.output().expect("cargo starts");
        (ran.status.code(), text(&ran.stderr))
    };
    let both = format!(
        "the profile {other:?} (sha256 {}) in place of the committed profile {:?} (sha256 {})",
        hexdigest(&changed),
        checkout.profile(),
        hexdigest(&committed)
    );
    let (code, stderr) = build(Some(&other), None);
    assert_eq!(code, Some(101), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "kestrike profile guard: the flags give the build {both}"
        )),
        "{stderr}"
    );
    let (code, stderr) = build(Some(&other), Some("one-byte"));
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "kestrike profile guard: trial one-byte: the build reads {both}"
        )),
        "{stderr}"
    );
    for profile in [Some(checkout.profile()), None] {
        let (code, stderr) = build(profile.as_deref(), None);
        assert_eq!(code, Some(0), "{profile:?}: {stderr}");
        assert!(!stderr.contains("kestrike profile guard"), "{stderr}");
    }
}

/// The build script has no dependency, so its digests come from its own function: a padding that
/// is wrong at a block's edge would name a profile by another digest than SHA-256's. A guard that
/// read the bytes alone would pass the committed profile under a compiler whose crate hashes the
/// profile's names do not hold.
#[test]
fn the_guard_refuses_another_compiler_and_names_each_profile_by_its_sha256() {
    let checkout = Checkout::new("release-build-compiler");
    let guard = checkout.scratch().join("guard");
    let built = checkout
        .command("rustc", None)
        .args(["--edition", "2024", "-o"])
        .arg(&guard)
        .arg(checkout.root.join("crates/kestrike/build.rs"))
        .output()
        .expect("rustc starts");
    assert!(built.status.success(), "{}", text(&built.stderr));
    let compiler = |name: &str, line: &str| {
        let path = checkout.scratch().join(name);
        crate::stand_in::executable(&path, &format!("#!/bin/sh\necho '{line}'\n"));
        path
    };
    let recorded = stated("compiler");
    let (same, other) = (
        compiler("recorded", &recorded),
        compiler("other", "rustc 0.0.0 (000000000 2000-01-01)"),
    );
    let run = |rustc: &Path, profile: &Path| {
        let flags = format!(
            "-C\x1ftarget-feature=+lse\x1f-C\x1fprofile-use={}",
            profile.display()
        );
        let ran = checkout
            .command(guard.to_str().expect("the scratch path is UTF-8"), None)
            .env("CARGO_MANIFEST_DIR", checkout.root.join("crates/kestrike"))
            .env("RUSTC", rustc)
            .env("CARGO_ENCODED_RUSTFLAGS", flags)
            .output()
            .expect("the build script starts");
        (ran.status.code(), text(&ran.stderr))
    };
    assert_eq!(run(&same, &checkout.profile()), (Some(0), String::new()));
    let (code, stderr) = run(&other, &checkout.profile());
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "recorded under {recorded:?}, under the compiler \"rustc 0.0.0 (000000000 2000-01-01)\""
        )),
        "{stderr}"
    );
    let made = checkout.scratch().join("made.profdata");
    for length in [0, 1, 55, 56, 63, 64, 119, 120, 1000] {
        let bytes = vec![b'k'; length];
        fs::write(&made, &bytes).expect("the made profile is written");
        let (code, stderr) = run(&same, &made);
        assert_eq!(code, Some(1), "{length}: {stderr}");
        assert!(
            stderr.contains(&format!("{made:?} (sha256 {})", hexdigest(&bytes))),
            "{length}: {stderr}"
        );
    }
}

/// A toolchain step that moves the pin and leaves the profile, and a profile committed without its
/// record's digest, fail here.
#[test]
fn the_committed_profile_has_the_bytes_and_the_pinned_compiler_its_record_states() {
    let top = top();
    let profile = fs::read(top.join(PROFILE)).expect("the profile reads");
    assert_eq!(stated("sha256"), hexdigest(&profile));
    assert!(profile.len() <= 4 << 20, "{} bytes", profile.len());
    let workflow = fs::read_to_string(top.join(".github/workflows/agent-checks.yml"))
        .expect("the workflow reads");
    let [pin] = stable_pins(&workflow).try_into().expect("one pin");
    let compiler = stated("compiler");
    assert!(
        compiler.starts_with(&format!("rustc {pin} (")),
        "{compiler}"
    );
}
