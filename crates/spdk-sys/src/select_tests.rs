use std::path::{Path, PathBuf};
use std::process::Command;
use std::string::{String, ToString};
use std::vec::Vec;

use crate::select::{
    INCLUDE_ROOT, Install, bindings_only, flags_line, include_root, matching, recorded,
    recorded_sanitizer, sanitizer,
};

const X86: &str = "x86_64-unknown-linux-gnu";
const NATIVE: &str = "x86_64-unknown-linux-gnu-native";
const NATIVE_ASAN: &str = "x86_64-unknown-linux-gnu-native-asan";
const PORTABLE: &str = "x86_64-unknown-linux-gnu-x86-64-v2";
const PORTABLE_ASAN: &str = "x86_64-unknown-linux-gnu-x86-64-v2-asan";
const ARM: &str = "aarch64-unknown-linux-gnu";
const GRAVITON3: &str = "aarch64-unknown-linux-gnu-neoverse-v1";

fn flags(include: &str, march: &str) -> Vec<String> {
    [include, "-include", "rte_config.h", march, "-mrtm"]
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn installs() -> Vec<Install> {
    recorded(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated")).unwrap()
}

fn name(install: &Install) -> String {
    install
        .record
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

fn selected(target: &str, sanitizer: Option<&str>, cflags: &[String]) -> Vec<String> {
    matching(&flags_line(target, sanitizer, cflags), &installs())
        .into_iter()
        .map(name)
        .collect()
}

/// The include root stands for the install's prefix alone, so the same
/// install at another prefix selects the record of its headers, in either
/// configuration.
#[test]
fn a_relocated_install_selects_the_record_of_its_flags_and_sanitizer() {
    for prefix in ["/opt/spdk-asan", "/home/builder/spdk/install", "/usr/local"] {
        let native = flags(&std::format!("-I{prefix}/include"), "-march=native");
        assert_eq!(selected(X86, None, &native), [NATIVE], "{prefix}");
        assert_eq!(
            selected(X86, Some("address"), &native),
            [NATIVE_ASAN],
            "{prefix}"
        );
        let portable = flags(&std::format!("-I{prefix}/include"), "-march=x86-64-v2");
        assert_eq!(selected(X86, None, &portable), [PORTABLE], "{prefix}");
        assert_eq!(
            selected(X86, Some("address"), &portable),
            [PORTABLE_ASAN],
            "{prefix}"
        );
    }
}

/// Selection takes the whole target line: another core, another target, an
/// extra flag or a sanitizer the record does not state selects nothing. The
/// Graviton3 flags select their record without a sanitizer and none with one.
#[test]
fn another_core_target_or_sanitizer_selects_no_record() {
    let mut extra = flags("-I/usr/local/include", "-march=native");
    extra.push("-DNDEBUG".to_string());
    let graviton3: Vec<String> = [
        "-I/usr/local/include",
        "-include",
        "rte_config.h",
        "-mcpu=neoverse-v1",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(selected(ARM, None, &graviton3), [GRAVITON3]);
    for (target, sanitizer, cflags) in [
        (X86, None, flags("-I/usr/local/include", "-march=x86-64-v3")),
        (ARM, Some("address"), graviton3),
        (
            X86,
            Some("thread"),
            flags("-I/usr/local/include", "-march=native"),
        ),
        (
            X86,
            Some("thread"),
            flags("-I/usr/local/include", "-march=x86-64-v2"),
        ),
        (X86, None, extra),
        (
            ARM,
            None,
            flags("-I/opt/spdk-v25.05.1-x86-64-v2/include", "-march=x86-64-v2"),
        ),
    ] {
        assert_eq!(
            selected(target, sanitizer, &cflags),
            Vec::<String>::new(),
            "{target} {sanitizer:?} {cflags:?}"
        );
    }
}

/// A bindings-only build reads the one record its name and target select,
/// and only for a target other than the build host: the host's build
/// checks and links its own install, and a record of another target or
/// under another name holds other bindings.
#[test]
fn a_bindings_only_build_reads_the_named_record_of_a_foreign_target_alone() {
    const GRAVITON4: &str = "aarch64-unknown-linux-gnu-neoverse-v2";
    let installs = installs();
    let read = |record: &str, target: &str, host: &str| -> Vec<String> {
        installs
            .iter()
            .filter(|install| bindings_only(install, record, target, host))
            .map(name)
            .collect()
    };
    for record in [NATIVE, NATIVE_ASAN, PORTABLE, PORTABLE_ASAN] {
        assert_eq!(read(record, X86, ARM), [record]);
        assert_eq!(read(record, X86, X86), [""; 0], "{record} on its host");
        assert_eq!(read(record, ARM, X86), [""; 0], "{record} for {ARM}");
    }
    assert_eq!(read(GRAVITON4, ARM, X86), [GRAVITON4]);
    assert_eq!(read(GRAVITON4, ARM, ARM), [""; 0], "on its host");
    assert_eq!(read(GRAVITON4, X86, ARM), [""; 0], "for {X86}");
    for unnamed in ["", X86, "installs", "x86_64-unknown-linux-gnu-native-"] {
        assert_eq!(read(unnamed, X86, ARM), [""; 0], "`{unnamed}`");
    }
}

/// A bindings-only build compiles what the named record's own build
/// compiles, so it takes the sanitizer from the record's target line: the
/// two ASan records alone state one, and the line reads back as it was formed.
#[test]
fn a_record_states_the_sanitizer_its_target_line_was_formed_with() {
    let installs = installs();
    let sanitized: Vec<(String, &str)> = installs
        .iter()
        .filter_map(|install| Some((name(install), recorded_sanitizer(install)?)))
        .collect();
    assert_eq!(
        sanitized,
        [
            (NATIVE_ASAN.to_string(), "address"),
            (PORTABLE_ASAN.to_string(), "address")
        ]
    );
    let cflags = flags("-I/usr/local/include", "-march=native");
    for sanitizer in [None, Some("address"), Some("thread")] {
        let formed = Install {
            target: flags_line(X86, sanitizer, &cflags),
            ..installs[0].clone()
        };
        assert_eq!(recorded_sanitizer(&formed), sanitizer, "{}", formed.target);
    }
}

/// The build script, compiled as cargo compiles it.
fn build_script() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let script = Path::new(env!("OUT_DIR")).join("bindings-only-build-script");
    let compiled = Command::new(env!("SPDK_SYS_RUSTC"))
        .args(["--edition", "2024", "--cap-lints", "allow", "-o"])
        .arg(&script)
        .arg(manifest.join("build.rs"))
        .env("CARGO_MANIFEST_DIR", manifest)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&compiled.stderr);
    assert!(compiled.status.success(), "build.rs compiles:\n{stderr}");
    script
}

/// The lines `script` hands cargo under a bindings-only build of `record`,
/// run as cargo runs it for an x86-64 target on an aarch64 host.
fn bindings_only_lines(script: &Path, record: &str) -> Vec<String> {
    let run = Command::new(script)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("SPDK_SYS_BINDINGS_ONLY", record)
        .env("TARGET", X86)
        .env("HOST", "aarch64-unknown-linux-gnu")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{record} is read:\n{stderr}");
    let stdout = String::from_utf8(run.stdout).unwrap();
    stdout.lines().map(ToString::to_string).collect()
}

/// A bindings-only build of an ASan record hands cargo the sanitizer's cfg
/// and probe flag, as that record's own build does, and a build of a record
/// with no sanitizer hands it neither. Each links the one library that does
/// not exist and searches no install.
#[test]
fn a_bindings_only_build_emits_the_sanitizer_cfg_of_an_asan_record_alone() {
    const CFG: &str = "cargo::rustc-cfg=spdk_sys_asan";
    const PROBE: &str = "cargo::rustc-env=SPDK_SYS_PROBE_FLAGS=--target=x86_64-unknown-linux-gnu";
    const LIBRARY: &str = "cargo::rustc-link-lib=static=spdk_sys_bindings_only";
    let script = build_script();
    let holds = |lines: &[String], line: &str| lines.iter().any(|held| held == line);
    for (record, sanitizer) in [
        (NATIVE_ASAN, true),
        (PORTABLE_ASAN, true),
        (NATIVE, false),
        (PORTABLE, false),
    ] {
        let lines = bindings_only_lines(&script, record);
        let probe = match sanitizer {
            true => std::format!("{PROBE}\x1f-Zsanitizer=address"),
            false => PROBE.to_string(),
        };
        assert_eq!(holds(&lines, CFG), sanitizer, "{record}: {lines:?}");
        assert!(holds(&lines, &probe), "{record}: {lines:?}");
        let linked: Vec<&String> = lines
            .iter()
            .filter(|line| line.starts_with("cargo::rustc-link-"))
            .collect();
        assert_eq!(linked, [LIBRARY], "{record}");
    }
}

#[test]
fn no_two_records_name_one_install() {
    let installs = installs();
    assert_eq!(installs.len(), 6);
    for install in &installs {
        assert_eq!(
            matching(&install.target, &installs),
            [install],
            "{}",
            install.target
        );
        assert!(
            !install.target.contains(INCLUDE_ROOT),
            "{} records a real include root",
            install.target
        );
    }
    let asan: Vec<_> = installs
        .iter()
        .filter(|install| install.target.contains(" Sanitizer: address. "))
        .map(name)
        .collect();
    assert_eq!(asan, [NATIVE_ASAN, PORTABLE_ASAN]);
}

#[test]
fn the_install_s_flags_open_with_its_include_root_once() {
    let include = "/usr/local/include";
    assert_eq!(
        include_root(&flags("-I/usr/local/include", "-march=native"), include),
        Ok(())
    );
    let mut twice = flags("-I/usr/local/include", "-march=native");
    twice.push("-I/usr/local/include".to_string());
    let mut later = flags("-I/usr/local/include", "-march=native");
    later.insert(0, "-DX".to_string());
    for (cflags, expected) in [
        (
            flags("-I/opt/other/include", "-march=native"),
            "name its include root -I/usr/local/include 0 times",
        ),
        (twice, "2 times"),
        (later, "1 times, and the flags open with Some(\"-DX\")"),
        (Vec::new(), "open with None"),
    ] {
        let reason = include_root(&cflags, include).unwrap_err();
        assert!(reason.contains(expected), "{cflags:?}: {reason}");
    }
}

#[test]
fn an_asan_install_needs_rust_address_and_an_ordinary_install_takes_rust_only_sanitizers() {
    let asan_libs =
        "-L/opt/asan/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lasan -lm";
    let plain_libs =
        "-L/usr/local/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive -lm";
    let asan_rust = ["-Zsanitizer=address", "-Cforce-frame-pointers=yes"]
        .map(String::from)
        .to_vec();
    let plain_rust = ["-Copt-level=1"].map(String::from).to_vec();
    assert_eq!(sanitizer(asan_libs, &asan_rust), Ok(Some("address")));
    assert_eq!(sanitizer(plain_libs, &plain_rust), Ok(None));
    assert_eq!(sanitizer(plain_libs, &[]), Ok(None));
    let native_only = sanitizer(asan_libs, &plain_rust).unwrap_err();
    assert!(native_only.contains("links -lasan") && native_only.contains("no sanitizer"));
    assert_eq!(sanitizer(plain_libs, &asan_rust), Ok(None));
    let split = ["-Z", "sanitizer=address", "-C", "force-frame-pointers=yes"]
        .map(String::from)
        .to_vec();
    assert_eq!(sanitizer(asan_libs, &split), Ok(Some("address")));
    assert_eq!(sanitizer(plain_libs, &split), Ok(None));
    let thread = ["-Zsanitizer=thread".to_string()];
    assert_eq!(sanitizer(plain_libs, &thread), Ok(None));
    let thread = sanitizer(asan_libs, &thread).unwrap_err();
    assert!(thread.contains("[\"thread\"]"), "{thread}");
    let two = sanitizer(asan_libs, &["-Zsanitizer=address,leak".to_string()]).unwrap_err();
    assert!(two.contains("[\"address\", \"leak\"]"), "{two}");
    let twice = sanitizer(
        asan_libs,
        &["-Zsanitizer=address", "-Zsanitizer=address"].map(String::from),
    )
    .unwrap_err();
    assert!(twice.contains("[\"address\", \"address\"]"), "{twice}");
}

/// The `sha256sum` digest of each file, by file name, as the build script takes it.
fn digests(files: &[std::path::PathBuf]) -> Vec<(String, String)> {
    crate::select::sha256sums(files).unwrap()
}

/// A record's lineage lines for `archives`, as the controlled native build writes them.
fn lineage_text(archives: &[(String, String)]) -> String {
    let mut text = std::format!(
        "Target: x. Flags: -Inative\nHeader digest: {}\nOutput: o\nSource: SPDK a DPDK b\nPatches: {}\n\
         Build inputs: {}\nCompilers: GCC: (GNU) 11.5.0\nConfigure: {}\n",
        "1".repeat(64),
        "2".repeat(64),
        "3".repeat(64),
        "4".repeat(64)
    );
    for (name, digest) in archives {
        text.push_str(&std::format!("Archive: {digest}  {name}\n"));
    }
    text
}

fn stand_in_install(root: &Path) -> Vec<PathBuf> {
    let (lib, include) = (root.join("lib"), root.join("include"));
    std::fs::create_dir_all(&lib).unwrap();
    std::fs::create_dir_all(include.join("spdk")).unwrap();
    std::fs::write(
        include.join("spdk/config.h"),
        "#define SPDK_CONFIG_ARCH native\n",
    )
    .unwrap();
    std::fs::write(
        include.join("rte_build_config.h"),
        "#define RTE_MACHINE native\n",
    )
    .unwrap();
    std::fs::write(root.join("x.c"), "int x;\n").unwrap();
    let run = |command: &mut Command| assert!(command.status().unwrap().success());
    run(Command::new("cc")
        .arg("-c")
        .arg(root.join("x.c"))
        .arg("-o")
        .arg(root.join("x.o")));
    ["libspdk_nvme.a", "librte_eal.a", "librte_bus_pci.a"]
        .iter()
        .map(|name| {
            let path = lib.join(name);
            run(Command::new("ar")
                .arg("rcs")
                .arg(&path)
                .arg(root.join("x.o")));
            path
        })
        .collect()
}

fn measured(root: &Path) -> std::process::Output {
    Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh"))
        .arg("measure")
        .args([root.join("lib"), root.join("include"), root.to_path_buf()])
        .output()
        .unwrap()
}

/// In a temporary install, the lineage `native/install.sh measure` takes admits the archives it measured,
/// and one archive changed while the headers stay byte for byte the same is refused, naming that archive; so
/// is a linked archive the record does not list.
#[test]
fn a_changed_archive_under_unchanged_headers_fails_its_lineage() {
    let root = crate::generators_tests::scratch("install-lineage");
    let lib = root.join("lib");
    let archives = stand_in_install(&root);
    let header = root.join("include/spdk/version.h");
    std::fs::write(&header, "#define SPDK_VERSION_MAJOR 25\n").unwrap();
    let measured = measured(&root);
    assert!(
        measured.status.success(),
        "{}",
        std::string::String::from_utf8_lossy(&measured.stderr)
    );
    let record = std::format!(
        "Target: x. Flags: -Inative\nHeader digest: {}\nOutput: o\nSource: SPDK a DPDK b\n{}",
        "1".repeat(64),
        // The temporary install holds no build inputs; the controlled build's record names their digest.
        std::string::String::from_utf8(measured.stdout)
            .unwrap()
            .replace(
                "Build inputs: unrecorded",
                &std::format!("Build inputs: {}", "3".repeat(64))
            )
    );
    let lineage = crate::select::lineage(&record).unwrap().unwrap();
    assert_eq!(
        lineage.archives,
        digests(&archives).into_iter().collect(),
        "the writer's archive lines are the reader's digests"
    );
    let path = Path::new("installs/test");
    assert_eq!(
        crate::select::check_archives(path, &lineage, &digests(&archives)),
        Ok(())
    );
    let headers = std::fs::read(&header).unwrap();
    let mut tampered = std::fs::read(&archives[1]).unwrap();
    tampered.push(0);
    std::fs::write(&archives[1], tampered).unwrap();
    assert_eq!(
        std::fs::read(&header).unwrap(),
        headers,
        "the headers stay identical"
    );
    let refused = crate::select::check_archives(path, &lineage, &digests(&archives)).unwrap_err();
    assert!(
        refused.starts_with("the linked archive librte_eal.a has sha256"),
        "{refused}"
    );
    assert!(
        refused.contains("a changed archive needs a new controlled build record"),
        "{refused}"
    );
    let extra = lib.join("librte_net_ena.a");
    std::fs::write(&extra, "!<arch>\n").unwrap();
    let unlisted = crate::select::check_archives(path, &lineage, &digests(&[extra])).unwrap_err();
    assert_eq!(
        unlisted,
        "installs/test records no digest for the linked archive librte_net_ena.a"
    );
    std::fs::remove_dir_all(&root).unwrap();
}

/// A record without lineage lines parses with none; a partial or malformed lineage refuses the record.
#[test]
fn a_lineage_needs_every_line_once_and_a_digest_per_archive() {
    assert_eq!(
        crate::select::lineage("Target: x\nHeader digest: d\nOutput: o\n"),
        Ok(None)
    );
    let archive = [("librte_eal.a".to_string(), "a".repeat(64))];
    let whole = lineage_text(&archive);
    assert!(crate::select::lineage(&whole).unwrap().is_some());
    for (broken, reason) in [
        (
            whole.replace("Source: SPDK a DPDK b\n", ""),
            "`Source: ` 0 times",
        ),
        (whole.clone() + "Patches: x\n", "`Patches: ` 2 times"),
        (
            whole.replace(&"a".repeat(64), "short"),
            "names no sha256 and file",
        ),
        (
            whole.clone() + &std::format!("Archive: {}  librte_eal.a\n", "b".repeat(64)),
            "repeats an archive",
        ),
        (lineage_text(&[]), "records no `Archive: ` line"),
    ] {
        let refused = crate::select::lineage(&broken).unwrap_err();
        assert!(refused.contains(reason), "{reason}: {refused}");
    }
    assert!(
        crate::select::lineage(&whole.replace("Source: SPDK a DPDK b", "Source: "))
            .unwrap_err()
            .contains("`Source: ` is empty")
    );
    assert!(
        crate::select::lineage(&whole.replace(&"a".repeat(64), &"A".repeat(64)))
            .unwrap_err()
            .contains("names no sha256"),
        "sha256sum prints lowercase digests"
    );
    assert!(!installs().is_empty(), "every checked-in record parses");
}

fn executable(dir: &Path, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, std::format!("#!/usr/bin/env bash\n{body}")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh")
}

fn pinned(name: &str) -> String {
    let text = std::fs::read_to_string(script()).unwrap();
    text.lines()
        .find_map(|line| {
            line.strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('='))
        })
        .unwrap()
        .to_string()
}

/// `build_stubs` stubs the programs `native/install.sh build` invokes through its install step.
/// The `git` stub reports the script's pinned commits, so the build's commit check passes.
fn build_stubs(stub: &Path, configure: &str, make: &str) {
    let (spdk, dpdk) = (pinned("SPDK_COMMIT"), pinned("DPDK_COMMIT"));
    executable(
        stub,
        "git",
        &std::format!(
            "case \"$*\" in\n  clone*) touch \"$(dirname \"$0\")/cloned\"; mkdir -p \"${{@: -1}}\"; \
             cp \"$(dirname \"$0\")/configure\" \"${{@: -1}}/configure\" ;;\n  \
             *dpdk\\ rev-parse*) echo {dpdk} ;;\n  *rev-parse*) echo {spdk} ;;\nesac\n"
        ),
    );
    executable(stub, "configure", configure);
    executable(stub, "make", make);
    executable(stub, "nproc", "echo 1\n");
    executable(stub, "cc", "echo 'stub cc 1.0'\n");
}

/// `native/install.sh build` records the version of the compiler `CC` selects, the one SPDK's
/// `configure` hands to `detect_cc.sh`, in `build-inputs.txt`. The stubs stand in for `git`, `make`
/// and the compilers up to the install step; the build then stops at `measure`, which finds no
/// headers in the empty prefix, after the build inputs are on disk.
#[test]
fn the_build_records_the_version_of_the_compiler_cc_selects() {
    let root = crate::generators_tests::scratch("install-build-inputs");
    let (stub, prefix) = (root.join("stub"), root.join("prefix"));
    std::fs::create_dir(&stub).unwrap();
    let script = script();
    build_stubs(&stub, "", "");
    executable(&stub, "stubclang", "echo 'stub clang 2.0'\n");
    let path = std::format!("{}:{}", stub.display(), std::env::var("PATH").unwrap());
    let built = std::process::Command::new("bash")
        .arg(&script)
        .arg("build")
        .arg(&prefix)
        .env("PATH", path)
        .env("CC", "stubclang")
        .output()
        .unwrap();
    let inputs = std::fs::read_to_string(prefix.join("share/spdk-sys/build-inputs.txt"))
        .unwrap_or_else(|error| {
            std::panic!(
                "{error}: {}",
                std::string::String::from_utf8_lossy(&built.stderr)
            )
        });
    assert!(
        inputs.contains("\ncc stub clang 2.0\n"),
        "the compiler line names the compiler CC selects:\n{inputs}"
    );
    assert!(inputs.contains("\nenv CC=stubclang "), "{inputs}");
    std::fs::remove_dir_all(&root).unwrap();
}

/// `documented_recipe` returns the expected configure options and `DPDKBUILD_FLAGS` and `DPDK_DRIVERS`
/// assignments.
fn documented_recipe() -> (Vec<String>, String, String) {
    let text =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap();
    let (_, rest) = text.split_once("//! ./configure ").unwrap();
    let (block, _) = rest.split_once("//! sudo make install").unwrap();
    let words: Vec<&str> = block
        .lines()
        .flat_map(|line| {
            line.trim_start_matches("//!")
                .trim_end_matches('\\')
                .split_whitespace()
        })
        .collect();
    let make = words.iter().position(|word| *word == "make").unwrap();
    let options: Vec<String> = words[..make]
        .iter()
        .filter(|word| **word != "--prefix=/usr/local")
        .map(|word| word.to_string())
        .collect();
    let flags = words[make + 1].to_string();
    let drivers = words[make + 2..].join(" ").replace('"', "");
    assert!(
        options.iter().all(|option| option.starts_with("--")),
        "{options:?}"
    );
    assert_eq!(flags, "DPDKBUILD_FLAGS=-Denable_driver_sdk=true");
    assert!(drivers.starts_with("DPDK_DRIVERS=bus "), "{drivers}");
    (options, flags, drivers)
}

const CONFIGURE_STUB: &str = "printf '%s\\n' \"$@\" > \"$STUB_WORDS/configure\"\n";
const MAKE_STUB: &str =
    "[ \"${1:-}\" = install ] || printf '%s\\n' \"$@\" > \"$STUB_WORDS/make\"\n";

fn read_if_present(path: &Path) -> Option<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => std::panic!("{}: {error}", path.display()),
    }
}

struct Built {
    success: bool,
    cloned: bool,
    configure: Option<Vec<String>>,
    make: Option<Vec<String>>,
    inputs: Option<String>,
    prefix: PathBuf,
    stderr: String,
}

/// The script reads `MIDR_EL1` from a fixed sysfs path, so `built` sources the script and rebinds
/// that variable before it calls `build`. `None` leaves the path naming no file, as on x86-64.
fn built(root: &Path, case: &str, midr: Option<&[u8]>) -> Built {
    let (stub, dir) = (root.join("stub"), root.join(case));
    std::fs::create_dir(&dir).unwrap();
    let register = dir.join("midr_el1");
    if let Some(midr) = midr {
        std::fs::write(&register, midr).unwrap();
    }
    let cloned = stub.join("cloned");
    assert!(read_if_present(&cloned).is_none(), "an earlier case cloned");
    let prefix = dir.join("prefix");
    let path = std::format!("{}:{}", stub.display(), std::env::var("PATH").unwrap());
    let output = Command::new("bash")
        .args([
            "-c",
            r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
        ])
        .arg(script())
        .arg(&register)
        .arg(&prefix)
        .env("PATH", path)
        .env("STUB_WORDS", &dir)
        // Under this locale's collation the bracket range `a-f` admits `é`. A host without the locale
        // runs Bash in the C locale, where `[a-f]` and `[abcdef]` both match only ASCII `a` through `f`.
        .env("LC_ALL", "en_US.UTF-8")
        .env_remove("CC")
        .env_remove("CFLAGS")
        .env_remove("LDFLAGS")
        .output()
        .unwrap();
    let words = |name: &str| {
        read_if_present(&dir.join(name))
            .map(|text| text.lines().map(ToString::to_string).collect::<Vec<_>>())
    };
    let built = Built {
        success: output.status.success(),
        cloned: read_if_present(&cloned).is_some(),
        configure: words("configure"),
        make: words("make"),
        inputs: read_if_present(&prefix.join("share/spdk-sys/build-inputs.txt")),
        prefix,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    if built.cloned {
        std::fs::remove_file(&cloned).unwrap();
    }
    built
}

/// `native/install.sh build` appends `-Dplatform=v2` to `DPDKBUILD_FLAGS` when the MIDR_EL1 file holds
/// implementer 0x41 and part 0xd84, at any variant and revision. Part `0xd4f`, part `0xd40`, part
/// `0xd85`, part `0xd84` from another implementer, and a host with a missing `MIDR_EL1` file each give
/// `configure` and `make` the pinned words, and `build-inputs.txt` records the words `make` received.
/// A malformed `MIDR_EL1` file stops the build before `git clone`.
#[test]
fn the_build_appends_dpdk_s_v2_platform_for_arm_part_0xd84_alone() {
    assert_eq!(
        pinned("DPDK_COMMIT"),
        "cf36799c473a686fa14fde9af97f917a2125d3d5",
        "NEOVERSE_V3_PLATFORM names a platform of config/arm/meson.build at this DPDK commit; read \
         that file at the new commit, then update the platform and this value"
    );
    let bound = Command::new("bash")
        .args(["-c", r#"source "$0" normalize && printf %s "$MIDR_EL1""#])
        .arg(script())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&bound.stdout),
        "/sys/devices/system/cpu/cpu0/regs/identification/midr_el1"
    );
    let (options, flags, drivers) = documented_recipe();
    let root = crate::generators_tests::scratch("install-platform");
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let hosts: [(&str, Option<&[u8]>, bool); 7] = [
        ("neoverse-v3", Some(b"0x00000000410fd841\n"), true),
        ("neoverse-v3-r1p2", Some(b"0x00000000411fd842\n"), true),
        ("neoverse-v2", Some(b"0x00000000410fd4f1\n"), false),
        ("neoverse-v1", Some(b"0x00000000411fd401\n"), false),
        ("part-0xd85", Some(b"0x00000000410fd851\n"), false),
        ("implementer-0x48", Some(b"0x00000000480fd841\n"), false),
        ("no-register", None, false),
    ];
    for (case, midr, platform) in hosts {
        let built = built(&root, case, midr);
        let flags = if platform {
            std::format!("{flags} -Dplatform=v2")
        } else {
            flags.clone()
        };
        let configure: Vec<String> = options
            .iter()
            .cloned()
            .chain([std::format!("--prefix={}", built.prefix.display())])
            .collect();
        assert_eq!(
            built.configure.as_ref(),
            Some(&configure),
            "{case}: {}",
            built.stderr
        );
        let make = ["-j1".to_string(), flags.clone(), drivers.clone()];
        assert_eq!(built.make.as_deref(), Some(&make[..]), "{case}");
        let mut inputs: String = configure
            .iter()
            .map(|option| std::format!("configure {option}\n"))
            .collect();
        inputs.push_str(&std::format!(
            "make {flags}\nmake {drivers}\ncc stub cc 1.0\nenv CC= CFLAGS= LDFLAGS=\n"
        ));
        assert_eq!(built.inputs.as_deref(), Some(inputs.as_str()), "{case}");
    }
    let malformed: [(&str, &[u8]); 7] = [
        ("no-0x", b"410fd841\n"),
        ("empty", b""),
        ("two-lines", b"0x00000000410fd841\n0x00000000410fd841\n"),
        ("seventeen-digits", b"0x100000000410fd841\n"),
        ("a-second-word", b"0x00000000410fd841 x\n"),
        ("a-nul-byte", b"0x0000000041\x000fd841\n"),
        ("a-letter-outside-ascii", "0x41\u{e9}fd841\n".as_bytes()),
    ];
    for (case, midr) in malformed {
        let built = built(&root, case, Some(midr));
        assert!(!built.success, "{case}: the build exited 0");
        assert!(
            built
                .stderr
                .contains("not `0x` followed by 1 to 16 hexadecimal digits"),
            "{case}: {}",
            built.stderr
        );
        assert!(!built.cloned, "{case}: the refused build cloned");
        assert_eq!(
            (built.configure, built.make, built.inputs),
            (None, None, None),
            "{case}"
        );
        assert!(
            !built.prefix.exists(),
            "{case}: the refused build made its prefix"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// `native/install.sh measure` prints the SHA-256 of the build inputs that the build of part 0xd84
/// records. `measure` prints `stale` for each build-input variation listed below.
#[test]
fn measure_reads_the_build_inputs_of_a_part_0xd84_build_as_current() {
    let (options, flags, drivers) = documented_recipe();
    let root = crate::generators_tests::scratch("install-platform-inputs");
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    build_stubs(&stub, CONFIGURE_STUB, MAKE_STUB);
    let recorded = built(&root, "neoverse-v3", Some(b"0x00000000410fd841\n"))
        .inputs
        .unwrap();
    let platform = std::format!("make {flags} -Dplatform=v2\n");
    let driver_line = std::format!("make {drivers}\n");
    let option_line = std::format!("configure {}\n", options[0]);
    for line in [&platform, &driver_line, &option_line] {
        assert_eq!(recorded.matches(line.as_str()).count(), 1, "{recorded}");
    }
    let install = root.join("install");
    stand_in_install(&install);
    let inputs = install.join("share/spdk-sys/build-inputs.txt");
    std::fs::create_dir_all(inputs.parent().unwrap()).unwrap();
    let altered = |line: &str, by: &str| recorded.replace(line, by);
    for (name, text, stale) in [
        ("as the build recorded them", recorded.clone(), false),
        (
            "under the generic platform",
            altered(
                &platform,
                &std::format!("make {flags} -Dplatform=generic\n"),
            ),
            true,
        ),
        (
            "with an option behind the platform",
            altered(
                &platform,
                &std::format!("make {flags} -Dplatform=v2 -Dmax_lcores=4\n"),
            ),
            true,
        ),
        (
            "with a NUL byte behind the platform",
            altered(&platform, &std::format!("make {flags} -Dplatform=v2\0x\n")),
            true,
        ),
        (
            "with the platform alone",
            altered(&platform, "make DPDKBUILD_FLAGS=-Dplatform=v2\n"),
            true,
        ),
        ("without the driver line", altered(&driver_line, ""), true),
        (
            "with the platform on the driver line",
            altered(
                &driver_line,
                &std::format!("make {drivers} -Dplatform=v2\n"),
            ),
            true,
        ),
        (
            "with the platform on a configure line",
            altered(
                &option_line,
                &std::format!("configure {} -Dplatform=v2\n", options[0]),
            ),
            true,
        ),
    ] {
        std::fs::write(&inputs, &text).unwrap();
        let measured = measured(&install);
        let stdout = String::from_utf8_lossy(&measured.stdout);
        assert!(
            measured.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&measured.stderr)
        );
        let expected = if stale {
            "stale".to_string()
        } else {
            digests(std::slice::from_ref(&inputs))[0].1.clone()
        };
        let values: Vec<&str> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("Build inputs: "))
            .collect();
        assert_eq!(values, [expected.as_str()], "{name}: {stdout}");
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// `native/install.sh` runs from `crates/spdk-sys`, so a relative PREFIX, LIBDIR, INCLUDEDIR or DIR would
/// resolve against that directory and, for `build`, reach SPDK's `configure` from the build tree; a
/// `--prefix` or `--libdir` among the configure options would move the installation away from the PREFIX
/// the build then measures; and `measure` hashes every archive under `PREFIX/lib`, so an occupied PREFIX
/// would lend an earlier install's archives to this build's lineage. The script refuses each before it
/// clones, measures or writes anything.
#[test]
fn a_relative_path_a_destination_override_or_an_occupied_prefix_is_refused_before_any_work() {
    let root = crate::generators_tests::scratch("install-refusals");
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    let marker = root.join("git-ran");
    {
        use std::os::unix::fs::PermissionsExt;
        let git = stub.join("git");
        std::fs::write(
            &git,
            std::format!("#!/usr/bin/env bash\ntouch {}\nexit 1\n", marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh");
    let path = std::format!("{}:{}", stub.display(), std::env::var("PATH").unwrap());
    for (args, reason) in [
        (
            &["build", "opt/spdk", "--target-arch=x86-64-v2"][..],
            "is relative; name an absolute path",
        ),
        (
            &["record", "opt/spdk"],
            "is relative; name an absolute path",
        ),
        (
            &["measure", "/abs/lib", "include", "/abs/dir"],
            "is relative; name an absolute path",
        ),
        (
            &["build", "/opt/spdk", "--enable-asan", "--prefix=/elsewhere"],
            "the configure option --prefix=/elsewhere moves the installation away from PREFIX",
        ),
        (
            &["build", "/opt/spdk", "--libdir=/elsewhere/lib"],
            "the configure option --libdir=/elsewhere/lib moves the installation away from PREFIX",
        ),
    ] {
        let refused = std::process::Command::new("bash")
            .arg(&script)
            .args(args)
            .env("PATH", &path)
            .output()
            .unwrap();
        let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
        assert!(!refused.status.success(), "{args:?}: {stderr}");
        assert!(stderr.contains(reason), "{args:?}: {stderr}");
    }
    let occupied = root.join("occupied");
    std::fs::create_dir_all(occupied.join("lib")).unwrap();
    std::fs::write(occupied.join("lib/librte_net_stale.a"), "!<arch>\n").unwrap();
    let refused = std::process::Command::new("bash")
        .arg(&script)
        .arg("build")
        .arg(&occupied)
        .env("PATH", &path)
        .output()
        .unwrap();
    let stderr = std::string::String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "{stderr}");
    assert!(
        stderr.contains(&std::format!(
            "{} is occupied; the controlled build installs into an empty PREFIX",
            occupied.display()
        )),
        "{stderr}"
    );
    assert!(!marker.exists(), "a refused build reached git clone");
    std::fs::remove_dir_all(&root).unwrap();
}

/// What `native/install.sh build` finds when it lists a PREFIX.
enum Listing {
    /// An empty listing: the build proceeds to `git clone`.
    Empty,
    /// A listing with an entry: the build stops and reports PREFIX as occupied.
    Entry,
    /// On `ls` failure, the build stops and reports PREFIX with this error text.
    Failed(&'static str),
    /// The lookup of PREFIX ends at this entry of the scratch root: the build stops and reports both paths.
    Unresolved(&'static str),
    /// PREFIX holds a `.` or `..` component: the build stops and reports PREFIX.
    Dotted,
}

/// `measure` hashes every archive under `PREFIX/lib`, so an empty starting PREFIX keeps earlier installs'
/// archives out of this build's lineage.
/// `native/install.sh build` reaches `git clone` with a PREFIX that is absent, an empty directory or a link
/// to an empty directory.
/// Before `git clone` the build refuses as occupied a PREFIX that holds a hidden entry alone or an entry
/// whose name is one line feed, and a link to an absent target.
/// The build reports the PREFIX path and the `ls` error for a self-referential link.
/// If mode 0300 prevents `ls` from reading PREFIX, the build reports the permission error.
/// If `ls` reads the mode 0300 PREFIX, as under root, it lists `lib` and the build reports PREFIX as occupied.
/// The build reports a PREFIX whose path runs through a self-referential link or an executable file.
/// If mode 0600 denies the search of a directory, the build reports a PREFIX under that directory.
/// If the user searches the mode 0600 directory, as root does, the build reaches `git clone`.
/// A `..` behind a missing component names no entry until `mkdir -p` makes that component, and then
/// names the directory above it. The build refuses a PREFIX with a `.` or `..` component before
/// `git clone`.
#[test]
fn the_build_clones_into_an_absent_or_empty_prefix_and_refuses_an_entry_or_a_failed_listing_or_lookup()
 {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let root = crate::generators_tests::scratch("install-prefix");
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    executable(&stub, "git", "touch \"$(dirname \"$0\")/cloned\"\nexit 1\n");
    let cloned = stub.join("cloned");
    std::fs::create_dir(root.join("empty")).unwrap();
    symlink("empty", root.join("link-to-empty")).unwrap();
    std::fs::create_dir(root.join("hidden-entry")).unwrap();
    std::fs::write(root.join("hidden-entry/.keep"), "").unwrap();
    std::fs::create_dir(root.join("line-feed-name")).unwrap();
    std::fs::write(root.join("line-feed-name").join("\n"), "").unwrap();
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    let closed = root.join("mode-0300");
    std::fs::create_dir_all(closed.join("lib")).unwrap();
    std::fs::write(closed.join("lib/librte_net_stale.a"), "!<arch>\n").unwrap();
    let unsearched = root.join("mode-0600");
    std::fs::create_dir(&unsearched).unwrap();
    let path = std::format!("{}:{}", stub.display(), std::env::var("PATH").unwrap());
    // The stub's `git clone` fails, so a build that reaches it exits nonzero as a refused build does.
    let built = |prefix: &Path| {
        let output = Command::new("bash")
            .arg(script())
            .arg("build")
            .arg(prefix)
            .env("PATH", &path)
            // The rows name the errors of `ls` as the C locale words them.
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        let reached = read_if_present(&cloned).is_some();
        if reached {
            std::fs::remove_file(&cloned).unwrap();
        }
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(!output.status.success(), "{}: {stderr}", prefix.display());
        (reached, stderr)
    };
    let judged = |prefix: &Path, listing: Listing, (reached, stderr): (bool, String)| {
        let prefix = prefix.display();
        let refusal = match listing {
            Listing::Empty => {
                assert!(reached, "{prefix}: {stderr}");
                assert!(!stderr.contains("install.sh:"), "{prefix}: {stderr}");
                return;
            }
            Listing::Entry => std::vec![std::format!(
                "install.sh: {prefix} is occupied; the controlled build installs into an empty PREFIX"
            )],
            Listing::Failed(error) => std::vec![
                std::format!("install.sh: {prefix} cannot be listed (ls: "),
                std::format!(
                    ": {error}); the controlled build installs into a PREFIX it lists as empty"
                ),
            ],
            Listing::Unresolved(ancestor) => std::vec![std::format!(
                "install.sh: {prefix} cannot be looked up: {} stands in its path and is no directory this \
                 user can search",
                root.join(ancestor).display()
            )],
            Listing::Dotted => std::vec![std::format!(
                "install.sh: {prefix} holds a `.` or `..` component; name PREFIX without one"
            )],
        };
        assert!(!reached, "{prefix}: the refused build reached git clone");
        for part in refusal {
            assert!(stderr.contains(&part), "{prefix}: {stderr}");
        }
    };
    for (name, listing) in [
        ("absent", Listing::Empty),
        ("empty", Listing::Empty),
        ("link-to-empty", Listing::Empty),
        ("hidden-entry", Listing::Entry),
        ("line-feed-name", Listing::Entry),
        ("link-to-nothing", Listing::Entry),
        (
            "link-to-itself",
            Listing::Failed("Too many levels of symbolic links"),
        ),
        (
            "link-to-itself/under",
            Listing::Unresolved("link-to-itself"),
        ),
        ("stub/git/under", Listing::Unresolved("stub/git")),
        // An ancestor name cut at its trailing line feed would name the searchable directory above it.
        (
            "line-feed-name/\n/under",
            Listing::Unresolved("line-feed-name/\n"),
        ),
        ("missing/../hidden-entry", Listing::Dotted),
        ("empty/.", Listing::Dotted),
    ] {
        let prefix = root.join(name);
        judged(&prefix, listing, built(&prefix));
    }
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o300)).unwrap();
    let listing = match std::fs::read_dir(&closed) {
        Ok(_) => Listing::Entry,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            Listing::Failed("Permission denied")
        }
        Err(error) => std::panic!("{}: {error}", closed.display()),
    };
    let build = built(&closed);
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o700)).unwrap();
    judged(&closed, listing, build);
    let kept: Vec<_> = std::fs::read_dir(&closed)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(kept, ["lib"]);
    assert_eq!(
        std::fs::read_to_string(closed.join("lib/librte_net_stale.a")).unwrap(),
        "!<arch>\n"
    );
    let under = unsearched.join("under");
    std::fs::set_permissions(&unsearched, std::fs::Permissions::from_mode(0o600)).unwrap();
    let listing = match std::fs::symlink_metadata(&under) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Listing::Empty,
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            Listing::Unresolved("mode-0600")
        }
        other => std::panic!("{}: {other:?}", under.display()),
    };
    let build = built(&under);
    std::fs::set_permissions(&unsearched, std::fs::Permissions::from_mode(0o700)).unwrap();
    judged(&under, listing, build);
    assert!(std::fs::read_dir(&unsearched).unwrap().next().is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

/// `native/install.sh build` stops before `git clone` when the path of MIDR_EL1 runs through a
/// self-referential link or an executable file, and reports the register's path with that entry.
/// A register that is a self-referential link exists, so the build reports the failed read.
#[test]
fn the_build_stops_before_it_clones_when_the_lookup_or_the_read_of_midr_el1_fails() {
    let root = crate::generators_tests::scratch("install-register");
    let stub = root.join("stub");
    std::fs::create_dir(&stub).unwrap();
    executable(&stub, "git", "touch \"$(dirname \"$0\")/cloned\"\nexit 1\n");
    std::os::unix::fs::symlink("link-to-itself", root.join("link-to-itself")).unwrap();
    let path = std::format!("{}:{}", stub.display(), std::env::var("PATH").unwrap());
    let unresolved = |name: &str, ancestor: &str| {
        std::format!(
            "install.sh: {} cannot be looked up: {} stands in its path and is no directory this user can \
             search",
            root.join(name).display(),
            root.join(ancestor).display()
        )
    };
    for (name, reason) in [
        (
            "link-to-itself/midr_el1",
            unresolved("link-to-itself/midr_el1", "link-to-itself"),
        ),
        (
            "stub/git/midr_el1",
            unresolved("stub/git/midr_el1", "stub/git"),
        ),
        (
            "link-to-itself",
            std::format!(
                "install.sh: reading {} failed",
                root.join("link-to-itself").display()
            ),
        ),
    ] {
        let prefix = root.join("prefix");
        let output = Command::new("bash")
            .args([
                "-c",
                r#"source "$0" normalize && MIDR_EL1=$1 && build "$2""#,
            ])
            .arg(script())
            .arg(root.join(name))
            .arg(&prefix)
            .env("PATH", &path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{name}: {stderr}");
        assert!(stderr.contains(&reason), "{name}: {stderr}");
        assert!(
            read_if_present(&stub.join("cloned")).is_none(),
            "{name}: the refused build reached git clone"
        );
        assert!(
            !prefix.exists(),
            "{name}: the refused build made its prefix"
        );
    }
    std::fs::remove_dir_all(&root).unwrap();
}

/// `native/install.sh record` checks the controlled build's `build.txt` for exactly one nonempty `Source`
/// line, the line `select::lineage` requires once, and holds an install to the include-root rule its
/// readers apply (`select::include_root`, `scripts/rust-lane.sh`): the flags open with `-I<includedir>`
/// and name it once. Either failure refuses the install before anything is measured or written.
#[test]
fn record_checks_the_build_s_source_line_and_the_include_root_before_measuring() {
    let root = crate::generators_tests::scratch("install-record");
    let (pc, share) = (root.join("lib/pkgconfig"), root.join("share/spdk-sys"));
    std::fs::create_dir_all(&pc).unwrap();
    std::fs::create_dir_all(&share).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("native/install.sh");
    let record = || {
        let refused = std::process::Command::new("bash")
            .arg(&script)
            .arg("record")
            .arg(&root)
            .output()
            .unwrap();
        assert!(!refused.status.success());
        std::string::String::from_utf8(refused.stderr).unwrap()
    };
    for (build, reason) in [
        ("Patches: p\n", "names its Source 0 times"),
        (
            "Source: SPDK a DPDK b\nSource: SPDK a DPDK b\n",
            "names its Source 2 times",
        ),
        ("Source: \nPatches: p\n", "names an empty Source"),
    ] {
        std::fs::write(share.join("build.txt"), build).unwrap();
        let stderr = record();
        assert!(stderr.contains(reason), "{build:?}: {stderr}");
    }
    std::fs::write(share.join("build.txt"), "Source: SPDK a DPDK b\n").unwrap();
    for name in ["libdpdk", "spdk_nvme", "spdk_env_dpdk"] {
        std::fs::write(
            pc.join(std::format!("{name}.pc")),
            std::format!(
                "prefix={0}\nincludedir=${{prefix}}/include\nlibdir=${{prefix}}/lib\nName: {name}\n\
                 Description: {name}\nVersion: 1\nCflags: -I{0}/elsewhere -I${{includedir}} -mcpu=stub\n\
                 Libs: -L${{libdir}}\n",
                root.display()
            ),
        )
        .unwrap();
    }
    let stderr = record();
    assert!(
        stderr.contains(&std::format!(
            "the install's flags open with -I{0}/elsewhere, not its include root -I{0}/include",
            root.display()
        )),
        "{stderr}"
    );
    std::fs::remove_dir_all(&root).unwrap();
}
