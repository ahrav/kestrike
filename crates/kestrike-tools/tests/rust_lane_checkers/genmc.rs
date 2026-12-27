//! Each GenMC case runs the lane from a [`private_top`](super::private_top) with a cached toolchain
//! under its `Lane`'s home, so the lane's writes under `verification/genmc/packages` stay in the
//! case's scratch directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::classes::SPACE;
use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use regex::Regex;

use super::{
    PLANTED_RECORD, WORD, archive_kept, assert_one_home, assert_unresolved_start_refused, borrowed,
    checkout, cleared, commands, digest, env_dump, exists, holding, home_rows, lane_run,
    linked_start, made, member, names, object, parsed, planted_config, planted_note, private_top,
    read_file, record_cargo, record_launcher, run_file, string, text, token, written,
};
use crate::pre_push_checks::push::{Run, top};
use crate::restart::{bounded, executable};
use crate::rust_lane::Lane;
use crate::rust_lane::cancel::cancel;

const PACKAGE: &str = "verification/genmc/packages";

const NIGHTLY: &str = "nightly-2026-07-27";

const LIMIT: Duration = Duration::from_secs(120);

/// A cached toolchain in the form `verification/genmc/provision.sh` writes, under the `Lane`'s home
/// directory, with the private top and the environment each lane of the case starts in.
struct Toolchain {
    lane: Lane,
    top: PathBuf,
    env: Vec<(&'static str, OsString)>,
    upstream: String,
    binary: PathBuf,
    rustc: PathBuf,
}

impl Toolchain {
    fn run(&self, words: &[&str], more: &[(&'static str, &OsStr)]) -> Run {
        let mut env = borrowed(&self.env);
        env.extend_from_slice(more);
        lane_run(&self.lane, &self.top, words, &env, LIMIT)
    }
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

fn key() -> String {
    keyed(
        std::iter::once(recipe())
            .chain(patches())
            .chain([checkout(super::GENMC_RECORD)]),
    )
}

fn keyed(files: impl Iterator<Item = PathBuf>) -> String {
    let listing: String = files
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
/// them with the stand-in `rustc` of the nightly's sysroot. The private top's `scripts/tool.sh` is a
/// link to the checkout's, which resolves its top through the link, so the lane's starts of
/// `judge-genmc` run the checkout's tool; one start of `judge-genmc options` builds it ahead of the
/// lane runs, whose [`LIMIT`] would otherwise also bound a cold build.
fn genmc_toolchain(key: &str) -> Toolchain {
    genmc_toolchain_running(key, "#!/usr/bin/env bash\nexit 0\n")
}

/// `genmc_toolchain_running` is [`genmc_toolchain`] with `genmc` as the text of the cached `genmc`,
/// which the identity binds by its digest.
fn genmc_toolchain_running(key: &str, genmc: &str) -> Toolchain {
    let lane = Lane::new();
    let mut build = lane.command("bash");
    build
        .args(["scripts/tool.sh", "judge-genmc", "options"])
        .current_dir(top());
    let built = bounded(build, Duration::from_secs(1800));
    assert!(built.status.success(), "{built:?}");
    let top = private_top(&lane);
    let launcher = top.join("scripts/tool.sh");
    fs::remove_file(&launcher).expect("the copied launcher is removed");
    symlink(checkout("scripts/tool.sh"), &launcher).expect("the launcher link is made");
    executable(
        &lane.bin().join("ldd"),
        "#!/usr/bin/env bash\nprintf '\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n' \"$STUB_LDD_LIBLLVM\"\n",
    );
    let home = lane.path("home");
    let prefix = home.join(".cache/kestrike-genmc").join(key);
    made(&prefix.join("build/bin"));
    let binary = prefix.join("build/bin/genmc");
    executable(&binary, genmc);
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
        ("GIT_CEILING_DIRECTORIES", lane.dir().as_os_str().to_owned()),
        ("GENMC_PROFILE", OsString::from("pr")),
        ("STUB_LDD_LIBLLVM", library.into_os_string()),
    ];
    Toolchain {
        lane,
        top,
        env,
        upstream,
        binary,
        rustc,
    }
}

#[test]
fn cancelled_genmc_step_leaves_no_process() {
    let chain = genmc_toolchain(&key());
    let left = cancel(
        &chain.lane,
        "genmc",
        commands().get("genmc"),
        &chain.top,
        &borrowed(&chain.env),
    );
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
/// provisioning failure. The recipe looks up `llvm-config-22`, `clang-22`, `gcc-14` and `g++-14`
/// and then runs `llvm-config-22 --version`; the case plants all four in `bin/`, so the recipe
/// ends at that version check on a host with or without the compilers.
#[test]
fn a_cache_keyed_without_patch_names_is_provisioned_afresh() {
    let mut contents = format!("{NIGHTLY}\n").into_bytes();
    for path in std::iter::once(recipe()).chain(patches()) {
        contents
            .extend(fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display())));
    }
    missed(&hexdigest(&contents)[..16]);
}

#[test]
fn a_cache_keyed_by_the_recipe_and_the_patches_alone_is_provisioned_afresh() {
    missed(&keyed(std::iter::once(recipe()).chain(patches())));
}

fn missed(key: &str) {
    let chain = genmc_toolchain(key);
    executable(
        &chain.lane.bin().join("llvm-config-22"),
        "#!/usr/bin/env bash\necho 'the stand-in llvm-config-22 ran' >&2\nexit 1\n",
    );
    for (name, version) in [("clang-22", "22.1.8"), ("gcc-14", "14"), ("g++-14", "14")] {
        executable(
            &chain.lane.bin().join(name),
            &format!("#!/usr/bin/env bash\necho {version}\n"),
        );
    }
    let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
    let step = chain.run(&["genmc", "pr"], &[("STUB_RUN", run.as_os_str())]);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(
        chain
            .lane
            .read("evidence/provision.txt")
            .contains("the stand-in llvm-config-22 ran"),
        "the missed key reached the recipe's version check"
    );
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
    let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
    chain.run(&["genmc", "pr"], &[("STUB_RUN", run.as_os_str())]);
    assert_eq!(names(&evidence, "genmc-grace2-", ""), Vec::<String>::new());
    assert!(
        !chain
            .lane
            .read("evidence/report.json")
            .contains("outside the pr profile")
    );
}

/// `GENMC_REBUILT` of `crates/kestrike-tools/src/orderings/verdicts.rs` holds the same pattern.
static REBUILT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?m)^{SPACE}*(?:Checking|Compiling) genmc-kernels v"
    ))
    .expect("the pattern compiles")
});

#[test]
fn a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt() {
    let chain = genmc_toolchain(&key());
    let evidence = chain.lane.path("evidence");
    let run = run_file(&chain.lane, "    Checking genmc-kernels v0.0.0\n");
    let stub: (&str, &OsStr) = ("STUB_RUN", run.as_os_str());
    let listed = chain.run(&["genmc", "pr", "sb_sc", "join-production"], &[stub]);
    assert_eq!(listed.code, Some(0), "{}", listed.stderr);
    assert_eq!(
        names(&evidence, "genmc-", ".argv"),
        ["genmc-join-production.argv", "genmc-sb_sc.argv"]
    );
    let rebuilt = &*REBUILT;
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
    let package = chain.top.join(PACKAGE);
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
            let config = OsString::from(json::line(&config));
            let calls = chain.lane.path(&format!("calls-{}-{key}", arguments.len()));
            let refused = chain.run(
                &words,
                &[
                    stub,
                    ("EVIDENCE", shaped.as_os_str()),
                    ("STUB_CARGO_CONFIG", &config),
                    ("STUB_ENV", calls.as_os_str()),
                ],
            );
            assert_eq!(refused.code, Some(1), "{key} {arguments:?}");
            assert!(read_file(&shaped.join("config.txt")).contains(&format!("build.{key}")));
            assert_eq!(names(&shaped, "check-", ""), Vec::<String>::new());
            assert!(!exists(&elsewhere));
            let logged = read_file(&calls);
            assert!(
                logged.contains("config get")
                    && !logged
                        .lines()
                        .any(|call| call.split_whitespace().any(|word| word == "check")),
                "{key} {arguments:?}: {logged}"
            );
        }
    }
    let full = chain.lane.path("full");
    chain.run(&["genmc", "pr"], &[stub, ("EVIDENCE", full.as_os_str())]);
    let mut cases = chain.lane.command("bash");
    cases
        .args(["scripts/tool.sh", "judge-genmc", "cases", "--profile", "pr"])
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
    cleared(&chain.lane.path("summary.md"));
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
    // The launcher builds the tools ahead of the lane's clearing, so the variable names the lock
    // file that build resolves from without it.
    let lock = top().join("Cargo.lock").display().to_string();
    let ambient: [(&str, &str); 19] = [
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
        ("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false"),
        ("CARGO_RESOLVER_LOCKFILE_PATH", &lock),
        ("CARGO_HOST_RUSTFLAGS", "--cfg x"),
        ("CARGO_HOST_LINKER", "/elsewhere/ld"),
        ("CARGO_UNSTABLE_HOST_CONFIG", "true"),
        ("CARGO_UNSTABLE_TARGET_APPLIES_TO_HOST", "true"),
    ];
    let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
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
    let step = chain.run(&["genmc", "pr"], &env);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = chain.lane.read("evidence/failure.txt");
    assert!(failure.contains("the GenMC judgment refused"), "{failure}");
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
                    "CARGO_HOST_",
                    "CARGO_UNSTABLE_",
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

/// Bash passes dotted names to child processes. `${!CARGO_HOST_@}` and `${!CARGO_UNSTABLE_@}` expand
/// only to shell identifiers, so the dotted entries survive `unset`.
#[test]
fn the_genmc_lane_refuses_a_host_or_unstable_override_that_its_unset_leaves_in_the_environment() {
    for name in ["CARGO_HOST_A.B", "CARGO_UNSTABLE_A.B"] {
        let chain = genmc_toolchain(&key());
        let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
        let ran = chain.run(
            &["genmc", "pr"],
            &[(name, OsStr::new("1")), ("STUB_RUN", run.as_os_str())],
        );
        assert_eq!(ran.code, Some(1), "{name}: {}", ran.stderr);
        assert_eq!(
            chain.lane.read("evidence/failure.txt"),
            format!(
                "ambient compiler, flag, target, profile or lock file overrides survived clearing: \
                 {name} \n"
            ),
        );
        assert!(
            !exists(&chain.lane.path("evidence/cargo-config.json")),
            "{name}: the lane recorded the cargo configuration"
        );
    }
}

/// The lane's four pins match the filter of its survivor read, so a `grep` that exits 1 there
/// gave no complete read, as one that exits 2. The stand-in reads its input and prints nothing.
#[test]
fn the_genmc_lane_ends_at_a_grep_that_exits_1_or_2_on_its_survivor_read() {
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for exit in [1, 2] {
        let chain = genmc_toolchain(&key());
        executable(
            &chain.lane.bin().join("grep"),
            &format!(
                "#!/bin/bash\ncase \" $* \" in\n  *\" -zaE \"*) cat > /dev/null; exit {exit} ;;\nesac\n\
                 PATH=${{PATH#*:}} exec grep \"$@\"\n"
            ),
        );
        let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
        let ran = chain.run(
            &["genmc", "pr"],
            &[
                ("CARGO_UNSTABLE_A.B", OsStr::new("1")),
                ("STUB_RUN", run.as_os_str()),
            ],
        );
        ended.push((
            exit,
            ran.code,
            chain.lane.read("evidence/failure.txt"),
            exists(&chain.lane.path("evidence/cargo-config.json")),
        ));
        expected.push((
            exit,
            Some(1),
            "the lane could not read its environment for the check of the overrides that survive \
             clearing\n"
                .to_owned(),
            false,
        ));
    }
    assert_eq!(ended, expected);
}

/// The stand-in `env` answers the lane's `env -0` with the environment it was given, less the
/// record of one pin or with that record a second time, and starts the host's `env` for every
/// other call. The lane ends ahead of its record of Cargo's configuration and of any case.
#[test]
fn the_genmc_lane_requires_each_of_its_four_pins_once_in_the_environment_its_children_get() {
    let pins = [
        "RUSTUP_TOOLCHAIN",
        "RUSTC",
        "RUSTC_WRAPPER",
        "RUSTC_WORKSPACE_WRAPPER",
    ];
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for pin in pins {
        let absent = format!("/usr/bin/env -0 | PATH=${{PATH#*:}} grep -zav '^{pin}='");
        let twice = format!("/usr/bin/env -0\nprintf '{pin}=%s\\0' \"${pin}\"");
        for (held, count) in [(absent, 0), (twice, 2)] {
            let chain = genmc_toolchain(&key());
            executable(
                &chain.lane.bin().join("env"),
                &format!("#!/bin/bash\n[ \"$*\" = -0 ] || exec /usr/bin/env \"$@\"\n{held}\n"),
            );
            let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
            let ran = chain.run(&["genmc", "pr"], &[("STUB_RUN", run.as_os_str())]);
            ended.push((
                pin,
                count,
                ran.code,
                chain.lane.read("evidence/failure.txt"),
                exists(&chain.lane.path("evidence/cargo-config.json")),
                names(&chain.lane.path("evidence"), "genmc-", ""),
            ));
            expected.push((
                pin,
                count,
                Some(1),
                format!(
                    "the environment of the lane's children holds the lane's pin of {pin} {count} \
                     times, where the lane exported it once\n"
                ),
                false,
                Vec::new(),
            ));
        }
    }
    assert_eq!(ended, expected);
}

/// The startup file gives `RUSTC` and `RUSTUP_TOOLCHAIN` the attribute that writes each assigned
/// value in upper case, in the lane's own shell. The lane's `unset` drops the attribute, so each
/// case's record holds the compiler and the toolchain as the lane wrote them.
#[test]
fn the_genmc_lane_exports_its_pins_as_written_over_an_attribute_a_startup_file_gave_them() {
    let chain = genmc_toolchain(&key());
    let startup = chain.lane.path("startup.sh");
    written(&startup, "declare -u RUSTC RUSTUP_TOOLCHAIN\n");
    let run = run_file(&chain.lane, "    Checking kernels v0.0.0\n");
    let step = chain.run(
        &["genmc", "pr"],
        &[
            ("BASH_ENV", startup.as_os_str()),
            ("STUB_RUN", run.as_os_str()),
        ],
    );
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    let failure = chain.lane.read("evidence/failure.txt");
    assert!(failure.contains("the GenMC judgment refused"), "{failure}");
    let rustc = chain.rustc.display().to_string();
    assert_ne!(rustc, rustc.to_uppercase(), "the path holds a letter");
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

#[test]
fn a_token_and_a_credentialed_proxy_of_the_merged_configuration_reach_no_genmc_evidence() {
    let chain = genmc_toolchain(&key());
    let evidence = chain.lane.path("evidence");
    let run = run_file(&chain.lane, "    Checking genmc-kernels v0.0.0\n");
    let (config, note) = (planted_config(), planted_note());
    let ran = chain.run(
        &["genmc", "pr", "sb_sc"],
        &[
            ("STUB_RUN", run.as_os_str()),
            ("STUB_CARGO_CONFIG", OsStr::new(&config)),
            ("STUB_CARGO_NOTE", OsStr::new(&note)),
        ],
    );
    assert_eq!(ran.code, Some(0), "{}", ran.stderr);
    assert_eq!(
        read_file(&evidence.join("cargo-config.json")),
        PLANTED_RECORD
    );
    assert_eq!(names(&evidence, "genmc-", ".argv"), ["genmc-sb_sc.argv"]);
    assert_eq!(holding(&evidence, WORD), Vec::<PathBuf>::new());
    assert!(!ran.stdout.contains(WORD), "{}", ran.stdout);
    assert!(!ran.stderr.contains(WORD), "{}", ran.stderr);
}

#[test]
fn a_configuration_read_that_fails_leaves_no_record_of_an_earlier_run_in_the_evidence() {
    for words in [&["genmc", "pr", "sb_sc"][..], &["genmc", "pr"]] {
        let chain = genmc_toolchain(&key());
        let evidence = chain.lane.path("evidence");
        made(&evidence);
        written(
            &evidence.join("cargo-config.json"),
            format!("{{\"registry\":{{\"token\":\"{}\"}}}}\n", token("earlier")),
        );
        written(&evidence.join("exit.txt"), "0\n");
        let note = planted_note();
        let ran = chain.run(
            words,
            &[
                ("STUB_CARGO_CONFIG_EXIT", OsStr::new("101")),
                ("STUB_CARGO_NOTE", OsStr::new(&note)),
            ],
        );
        assert_eq!(ran.code, Some(1), "{words:?}: {}", ran.stderr);
        let failure = read_file(&evidence.join("failure.txt"));
        assert!(
            failure.contains("cargo-config record") && failure.contains(" exited 101; "),
            "{words:?}: {failure}"
        );
        for name in ["cargo-config.json", "exit.txt"] {
            assert!(!exists(&evidence.join(name)), "{words:?}: {name}");
        }
        assert_eq!(holding(&evidence, WORD), Vec::<PathBuf>::new());
        assert!(!ran.stdout.contains(WORD), "{}", ran.stdout);
        assert!(!ran.stderr.contains(WORD), "{}", ran.stderr);
    }
}

#[test]
fn the_genmc_lane_refuses_an_evidence_path_that_is_a_link_or_holds_a_parent_step() {
    let chain = genmc_toolchain(&key());
    archive_kept(&chain.lane, "genmc", |evidence| {
        chain.run(&["genmc", "pr", "sb_sc"], &[("EVIDENCE", evidence)])
    });
}

/// GenMC builds the package its manifest names in that package's directory. This `genmc` starts
/// Cargo there, so each case's run directory is a place the lane's Cargo starts in.
const BUILDING: &str =
    "#!/usr/bin/env bash\ncd -- \"$(dirname -- \"${@: -1}\")\" && exec cargo build\n";

/// The lane starts the launcher and each case's `cargo check` in its starting directory, reads
/// the Cargo configuration in `kernels` and has GenMC build in each run directory. The lane
/// starts in a link, so the home a relative `CARGO_HOME` is anchored to is the physical one.
#[test]
fn the_genmc_lane_gives_every_start_of_the_launcher_and_of_cargo_one_cargo_home() {
    let chain = genmc_toolchain_running(&key(), BUILDING);
    let log = chain.lane.path("starts.txt");
    record_launcher(&chain.top, top(), &log);
    record_cargo(&chain.lane, &log);
    let (link, physical) = linked_start(&chain.lane, &chain.top);
    let run = run_file(&chain.lane, "    Checking genmc-kernels v0.0.0\n");
    let package = physical.join(PACKAGE);
    let places = [
        ("launcher", physical.clone()),
        ("cargo", physical.clone()),
        ("cargo", package.join("kernels")),
        ("cargo", package.join("run-join-production")),
        ("cargo", package.join("run-sb_sc")),
    ];
    for (given, read) in home_rows(&chain.lane, &physical) {
        let row = format!("CARGO_HOME={given:?}");
        cleared(&log);
        let mut env = borrowed(&chain.env);
        env.extend([
            ("STUB_RUN", run.as_os_str()),
            ("CARGO_HOME", OsStr::new(&given)),
            ("PWD", link.as_os_str()),
        ]);
        let step = lane_run(
            &chain.lane,
            &link,
            &["genmc", "pr", "sb_sc", "join-production"],
            &env,
            LIMIT,
        );
        assert_eq!(step.code, Some(0), "{row}: {}", step.stderr);
        for case in ["sb_sc", "join-production"] {
            assert_eq!(
                chain.lane.read(&format!("evidence/genmc-{case}.exit")),
                "0\n",
                "{row}: the build of {case} in its run directory"
            );
        }
        assert_one_home(&log, &places, &read, &row);
    }
}

#[test]
fn the_genmc_lane_refuses_a_relative_cargo_home_where_its_starting_directory_does_not_resolve() {
    assert_unresolved_start_refused(&Lane::new(), &["genmc", "pr"]);
}
