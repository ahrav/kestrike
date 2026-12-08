use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::text::Text;
use regex::Regex;

use super::{
    checkout, commands, digest, env_dump, exists, lane_run, made, member, parsed, read_file,
    string, written,
};
use crate::pre_push_checks::push::{Run, top, which};
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane::cancel::cancel;

const PACKAGE: &str = "verification/genmc/packages";

const NIGHTLY: &str = "nightly-2026-07-27";

const LIMIT: Duration = Duration::from_secs(120);

/// The lane relinks `genmc-std` and makes a directory `run-<case>` for each case it runs in the
/// checkout's `verification/genmc/packages`, which every case of this file shares, so each case
/// holds `PACKAGES` while it runs the lane there.
static PACKAGES: Mutex<()> = Mutex::new(());

struct Packages {
    link: PathBuf,
    original: Option<PathBuf>,
    _held: MutexGuard<'static, ()>,
}

fn packages() -> Packages {
    let held = PACKAGES.lock().unwrap_or_else(PoisonError::into_inner);
    let link = checkout(&format!("{PACKAGE}/genmc-std"));
    let original = fs::read_link(&link).ok();
    Packages {
        link,
        original,
        _held: held,
    }
}

impl Drop for Packages {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.link);
        if let Some(original) = &self.original {
            let _ = symlink(original, &self.link);
        }
    }
}

/// A cached toolchain in the form `verification/genmc/provision.sh` writes, under the `Lane`'s home
/// directory, with the environment each lane of the case starts in.
struct Toolchain {
    lane: Lane,
    env: Vec<(&'static str, OsString)>,
    upstream: String,
    binary: PathBuf,
    rustc: PathBuf,
}

impl Toolchain {
    fn env(&self) -> Vec<(&'static str, &OsStr)> {
        self.env
            .iter()
            .map(|(name, value)| (*name, value.as_os_str()))
            .collect()
    }

    fn run(&self, words: &[&str], more: &[(&'static str, &OsStr)]) -> Run {
        let mut env = self.env();
        env.extend_from_slice(more);
        lane_run(&self.lane, top(), words, &env, LIMIT)
    }
}

fn text(value: impl Into<String>) -> Value {
    Value::String(Text::from(value.into()))
}

fn object(members: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn patches() -> Vec<PathBuf> {
    let directory = checkout("verification/genmc/patches");
    let mut found: Vec<PathBuf> = fs::read_dir(&directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
        .map(|entry| entry.expect("the entry is listed").path())
        .filter(|path| path.extension() == Some(OsStr::new("patch")))
        .collect();
    found.sort();
    found
}

fn recipe() -> PathBuf {
    checkout("verification/genmc/provision.sh")
}

/// `key` is the cache key the lane derives: the first 16 digits of the digest of the nightly's name
/// and `sha256sum`'s lines for the recipe and each patch.
fn key() -> String {
    let listing: String = std::iter::once(recipe())
        .chain(patches())
        .map(|path| {
            let relative = path
                .strip_prefix(top())
                .expect("the file lies in the checkout");
            format!("{}  {}\n", digest(&path), relative.display())
        })
        .collect();
    hexdigest(format!("{NIGHTLY}\n{listing}").as_bytes())[..16].to_owned()
}

/// The entry `key` of the cache under the `Lane`'s home holds a `genmc` that exits 0, a `genmc-std`
/// of one source file, a `libLLVM` that the stand-in `ldd` names and an `identity.json` that binds
/// them with the stand-in `rustc` of the nightly's sysroot.
fn genmc_toolchain(key: &str) -> Toolchain {
    let lane = Lane::new();
    executable(
        &lane.bin().join("ldd"),
        "#!/usr/bin/env bash\nprintf '\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n' \"$STUB_LDD_LIBLLVM\"\n",
    );
    let home = lane.path("home");
    let prefix = home.join(".cache/kestrike-genmc").join(key);
    made(&prefix.join("build/bin"));
    let binary = prefix.join("build/bin/genmc");
    executable(&binary, "#!/usr/bin/env bash\nexit 0\n");
    let std = prefix.join("genmc-std");
    made(&std.join("src"));
    written(&std.join("src/lib.rs"), "pub use std::*;\n");
    let tree = hexdigest(format!("src/lib.rs\0{}\n", digest(&std.join("src/lib.rs"))).as_bytes());
    let library = prefix.join("lib64/libLLVM.so.22.1");
    made(&prefix.join("lib64"));
    written(&library, "libLLVM\n");
    let sysroot = lane.path(&format!(
        "rust/toolchains/{NIGHTLY}-x86_64-unknown-linux-gnu"
    ));
    made(&sysroot.join("bin"));
    let expected = parsed(&checkout("verification/genmc/expected.json"));
    let declared = member(&expected, "rustc");
    let (release, commit, llvm) = (
        string(member(declared, "release")),
        string(member(declared, "commit")),
        string(member(declared, "llvm")),
    );
    let rustc = sysroot.join("bin/rustc");
    executable(
        &rustc,
        &format!(
            "#!/usr/bin/env bash\ncat <<'VV'\nrustc {release} ({} 2026-07-26)\nbinary: rustc\ncommit-hash: {commit}\ncommit-date: 2026-07-26\nhost: x86_64-unknown-linux-gnu\nrelease: {release}\nLLVM version: {llvm}\nVV\n",
            &commit[..9]
        ),
    );
    let mut rust = match declared {
        Value::Object(object) => object.clone(),
        other => panic!("{other:?} is no object"),
    };
    rust.insert("name", text(NIGHTLY));
    rust.insert("toolchain", text(sysroot.display().to_string()));
    rust.insert("sha256", text(digest(&rustc)));
    let mut patched = Object::new();
    for path in patches() {
        let name = path.file_name().expect("a patch has a name");
        patched.insert(name.to_string_lossy().into_owned(), text(digest(&path)));
    }
    let upstream = string(member(&expected, "upstream"));
    let file = |path: &Path, key: &str, value: String| {
        object(vec![
            ("path", text(path.display().to_string())),
            (key, text(value)),
        ])
    };
    let identity = object(vec![
        ("upstream", text(upstream.clone())),
        ("llvm", member(&expected, "llvm").clone()),
        ("clang", text("clang version 22.1.8")),
        ("rustc", Value::Object(rust)),
        ("cxx", text("g++ (GCC) 14.2.1 20250110 (Red Hat 14.2.1-7)")),
        ("patches", Value::Object(patched)),
        ("recipe", text(digest(&recipe()))),
        ("binary", file(&binary, "sha256", digest(&binary))),
        ("genmc_std", file(&std, "tree", tree)),
        ("libllvm", file(&library, "sha256", digest(&library))),
    ]);
    written(&prefix.join("identity.json"), json::line(&identity));
    let env = vec![
        ("HOME", home.into_os_string()),
        ("GENMC_PROFILE", OsString::from("pr")),
        ("STUB_LDD_LIBLLVM", library.into_os_string()),
    ];
    Toolchain {
        lane,
        env,
        upstream,
        binary,
        rustc,
    }
}

/// `names` returns the UTF-8 entry names in `directory` that start with `prefix` and end with
/// `suffix`, in sorted order, and an empty vector when `fs::read_dir` reports `NotFound`.
fn names(directory: &Path, prefix: &str, suffix: &str) -> Vec<String> {
    let listing = match fs::read_dir(directory) {
        Ok(listing) => listing,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => panic!("{}: {error}", directory.display()),
    };
    let mut found: Vec<String> = listing
        .map(|entry| entry.expect("the entry is listed").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.starts_with(prefix) && name.ends_with(suffix))
        .collect();
    found.sort();
    found
}

fn run_file(chain: &Toolchain, line: &str) -> PathBuf {
    let run = chain.lane.path("run");
    written(&run, line);
    run
}

#[test]
fn cancelled_genmc_step_leaves_no_process() {
    let chain = genmc_toolchain(&key());
    let held = packages();
    let left = cancel(
        &chain.lane,
        "genmc",
        commands().get("genmc"),
        top(),
        &chain.env(),
    );
    drop(held);
    assert_eq!(left, Vec::new());
    assert_eq!(chain.lane.read("evidence/exit.txt"), "143\n");
    let pins = chain.lane.read("evidence/pins.txt");
    let named = format!(
        "- GenMC {}; genmc sha256 {}",
        chain.upstream,
        digest(&chain.binary)
    );
    assert!(pins.contains(&named), "{pins}");
}

/// The fixture key digests `NIGHTLY`, a newline, the recipe bytes and the patch bytes. The lane
/// includes the patch names in its key, so the fixture key misses and the lane reports a
/// provisioning failure.
#[test]
fn a_cache_keyed_without_patch_names_is_provisioned_afresh() {
    let mut contents = format!("{NIGHTLY}\n").into_bytes();
    for path in std::iter::once(recipe()).chain(patches()) {
        contents
            .extend(fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())));
    }
    let chain = genmc_toolchain(&hexdigest(&contents)[..16]);
    let run = run_file(&chain, "    Checking kernels v0.0.0\n");
    let held = packages();
    let step = chain.run(&["genmc", "pr"], &[("STUB_RUN", run.as_os_str())]);
    drop(held);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        chain
            .lane
            .read("evidence/failure.txt")
            .contains("provision failed")
    );
}

#[test]
fn a_narrower_genmc_profile_leaves_no_output_of_a_wider_one() {
    let chain = genmc_toolchain(&key());
    let evidence = chain.lane.path("evidence");
    made(&evidence);
    for name in [
        "genmc-grace2-seq.txt",
        "genmc-grace2-seq.exit",
        "genmc-grace2-weakpin.dot",
    ] {
        written(&evidence.join(name), "stale\n");
    }
    let run = run_file(&chain, "    Checking kernels v0.0.0\n");
    let held = packages();
    chain.run(&["genmc", "pr"], &[("STUB_RUN", run.as_os_str())]);
    drop(held);
    assert_eq!(names(&evidence, "genmc-grace2-", ""), Vec::<String>::new());
    assert!(
        !chain
            .lane
            .read("evidence/report.json")
            .contains("outside the pr profile")
    );
}

/// `GENMC_REBUILT` of `crates/kestrike-tools/src/orderings/verdicts.rs` holds the same pattern.
const REBUILT: &str = r"(?m)^\s*(?:Checking|Compiling) genmc-kernels v";

fn genmc_json(value: &Value) -> OsString {
    OsString::from(json::line(value))
}

#[test]
fn a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt() {
    let chain = genmc_toolchain(&key());
    let evidence = chain.lane.path("evidence");
    let run = run_file(&chain, "    Checking genmc-kernels v0.0.0\n");
    let stub: (&str, &OsStr) = ("STUB_RUN", run.as_os_str());
    let _held = packages();
    let listed = chain.run(&["genmc", "pr", "sb_sc", "join-production"], &[stub]);
    assert_eq!(listed.code, Some(0), "{}", listed.stderr);
    assert_eq!(
        names(&evidence, "genmc-", ".argv"),
        ["genmc-join-production.argv", "genmc-sb_sc.argv"]
    );
    let rebuilt = Regex::new(REBUILT).expect("the pattern compiles");
    for case in ["sb_sc", "join-production"] {
        let log = evidence.join(format!("check-{case}.txt"));
        assert!(
            log.is_file() && rebuilt.is_match(&read_file(&log)),
            "{case} leaves the rebuild evidence run reads"
        );
    }
    for name in ["receipt.json", "report.json", "credit.json", "exit.txt"] {
        assert!(!exists(&evidence.join(name)), "{name}");
    }
    let package = checkout(PACKAGE);
    let refusals: [(&[&str], &str); 5] = [
        (
            &["grace2-seq"],
            "grace2-seq is no GenMC case of the pr profile",
        ),
        (
            &["join-production\nzzz"],
            "join-production\nzzz is no GenMC case of the pr profile",
        ),
        (
            &["join-production\n../escape"],
            "join-production\n../escape is no GenMC case",
        ),
        (
            &[" join-production"],
            " join-production is no GenMC case of the pr profile",
        ),
        (
            &["join-production", "join-production"],
            "join-production is named more than once",
        ),
    ];
    for (index, (arguments, refused_with)) in refusals.iter().enumerate() {
        let fresh = chain.lane.path(&format!("refused-{index}"));
        let standing = |argument: &&str| exists(&package.join(format!("run-{argument}")));
        let before: Vec<bool> = arguments.iter().map(standing).collect();
        let mut words = vec!["genmc", "pr", "sb_sc"];
        words.extend_from_slice(arguments);
        let refused = chain.run(&words, &[stub, ("EVIDENCE", fresh.as_os_str())]);
        assert_eq!(refused.code, Some(1), "{arguments:?}");
        assert!(
            read_file(&fresh.join("failure.txt")).contains(refused_with),
            "{arguments:?}"
        );
        assert_eq!(arguments.iter().map(standing).collect::<Vec<_>>(), before);
        let mut left = names(&fresh, "check-", "");
        left.extend(names(&fresh, "genmc-", ""));
        assert_eq!(left, Vec::<String>::new(), "{arguments:?}");
    }
    let elsewhere = chain.lane.path("elsewhere");
    for key in ["target-dir", "build-dir"] {
        let config = object(vec![(
            "build",
            object(vec![(key, text(elsewhere.display().to_string()))]),
        )]);
        for arguments in [&["sb_sc"][..], &[]] {
            let shaped = chain
                .lane
                .path(&format!("shaped-{}-{key}", arguments.len()));
            let mut words = vec!["genmc", "pr"];
            words.extend_from_slice(arguments);
            let config = genmc_json(&config);
            let refused = chain.run(
                &words,
                &[
                    stub,
                    ("EVIDENCE", shaped.as_os_str()),
                    ("STUB_CARGO_CONFIG", &config),
                ],
            );
            assert_eq!(refused.code, Some(1), "{key} {arguments:?}");
            assert!(read_file(&shaped.join("config.txt")).contains(&format!("build.{key}")));
            assert_eq!(names(&shaped, "check-", ""), Vec::<String>::new());
            assert!(!exists(&elsewhere));
        }
    }
    let full = chain.lane.path("full");
    chain.run(&["genmc", "pr"], &[stub, ("EVIDENCE", full.as_os_str())]);
    let mut cases = Command::new(which("python3"));
    cases
        .args(["scripts/judge-genmc.py", "cases", "--profile", "pr"])
        .current_dir(top());
    let cases = bounded(cases, LIMIT);
    assert!(cases.status.success(), "{cases:?}");
    let mut profile: Vec<String> = String::from_utf8(cases.stdout)
        .expect("the cases are UTF-8")
        .split_whitespace()
        .map(|case| format!("genmc-{case}.argv"))
        .collect();
    profile.sort();
    assert_eq!(names(&full, "genmc-", ".argv"), profile);
    assert!(
        full.join("receipt.json").is_file(),
        "a full-profile run writes its receipt"
    );
    assert!(
        full.join("exit.txt").is_file(),
        "a full-profile run records the judgment's exit"
    );
    fs::write(full.join("credit.json"), "{\"refusals\": []}").expect("the credit is written");
    match fs::remove_file(chain.lane.path("summary.md")) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => panic!("summary.md: {error}"),
        _ => {}
    }
    let partial = chain.run(
        &["genmc", "pr", "sb_sc"],
        &[stub, ("EVIDENCE", full.as_os_str())],
    );
    assert_eq!(partial.code, Some(0), "{}", partial.stderr);
    assert_eq!(names(&full, "genmc-", ".argv"), ["genmc-sb_sc.argv"]);
    for name in ["receipt.json", "report.json", "credit.json", "exit.txt"] {
        assert!(
            !exists(&full.join(name)),
            "a case-list run keeps the {name} of an earlier full-profile run"
        );
    }
    let summary = chain.run(
        &["summary", "genmc", "pr"],
        &[stub, ("EVIDENCE", full.as_os_str())],
    );
    assert_eq!(summary.code, Some(0), "{}", summary.stderr);
    assert!(
        chain
            .lane
            .read("summary.md")
            .contains("### GenMC pr profile: red")
    );
}

#[test]
fn the_genmc_lane_builds_its_cases_under_the_pinned_compiler_only() {
    let chain = genmc_toolchain(&key());
    let ambient: [(&str, &str); 13] = [
        ("RUSTC", "/elsewhere/rustc"),
        ("RUSTC_WRAPPER", "sccache"),
        ("RUSTC_WORKSPACE_WRAPPER", "sccache"),
        ("CARGO_BUILD_RUSTC", "/elsewhere/rustc"),
        ("CARGO_BUILD_RUSTC_WRAPPER", "sccache"),
        ("CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "sccache"),
        ("CARGO_BUILD_TARGET", "aarch64-unknown-linux-gnu"),
        ("RUSTFLAGS", "--cfg x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fx"),
        ("CARGO_BUILD_RUSTFLAGS", "--cfg x"),
        ("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS", "--cfg x"),
        (
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER",
            "/elsewhere/ld",
        ),
        ("CARGO_TARGET_DIR", "/elsewhere/target"),
    ];
    let ambient: Vec<(&str, &str)> = ambient
        .into_iter()
        .chain([("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false")])
        .collect();
    let run = run_file(&chain, "    Checking kernels v0.0.0\n");
    let dump = chain.lane.path("cargo-env-dump.txt");
    let mut env: Vec<(&str, &OsStr)> = ambient
        .iter()
        .map(|(name, value)| (*name, OsStr::new(*value)))
        .collect();
    env.extend([
        ("CARGO_BUILD_JOBS", OsStr::new("4")),
        ("STUB_RUN", run.as_os_str()),
        ("STUB_ENV_DUMP", dump.as_os_str()),
    ]);
    let held = packages();
    let step = chain.run(&["genmc", "pr"], &env);
    drop(held);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        chain
            .lane
            .read("evidence/failure.txt")
            .contains("the GenMC judgment refused")
    );
    let received = env_dump(&dump);
    let rustc = chain.rustc.display().to_string();
    let pinned: [(&str, &str); 5] = [
        ("RUSTUP_TOOLCHAIN", NIGHTLY),
        ("RUSTC", &rustc),
        ("RUSTC_WRAPPER", ""),
        ("RUSTC_WORKSPACE_WRAPPER", ""),
        ("CARGO_BUILD_JOBS", "4"),
    ];
    let survived: Vec<(&String, &String)> = received
        .iter()
        .filter(|(name, _)| !pinned.iter().any(|(pin, _)| pin == name))
        .filter(|(name, _)| {
            ambient.iter().any(|(set, _)| set == name)
                || [
                    "RUSTC",
                    "CARGO_TARGET_",
                    "CARGO_PROFILE_",
                    "CARGO_BUILD_RUSTC",
                ]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        })
        .collect();
    assert_eq!(survived, Vec::<(&String, &String)>::new());
    for (name, value) in pinned {
        assert_eq!(
            received.get(name).map(String::as_str),
            Some(value),
            "{name}"
        );
    }
    assert_eq!(
        parsed(&chain.lane.path("evidence/cargo-config.json")),
        Value::Object(Object::new()),
        "the lane recorded the cargo configuration"
    );
    for name in ["sb_sc", "wrap_falsifier"] {
        let recorded = chain.lane.read(&format!("evidence/genmc-{name}.env"));
        let expected = [
            format!("CASE={name}"),
            format!("RUSTUP_TOOLCHAIN={NIGHTLY}"),
            format!("RUSTC={rustc}"),
            "RUSTC_WRAPPER=".to_owned(),
            "RUSTC_WORKSPACE_WRAPPER=".to_owned(),
        ];
        assert_eq!(recorded.lines().collect::<Vec<_>>(), expected, "{name}");
    }
}
